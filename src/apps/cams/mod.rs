//! Watches network cameras: records them, recognises people, vehicles and animals, and tells the team. All of it on this computer.

mod clip;
mod files;
mod follow;
mod look;
mod pages;
#[cfg(test)]
mod pretend;
mod scene;
mod stream;
#[cfg(test)]
mod tests;
mod watch;

pub use files::after_restart;
pub use pages::MENU;
pub use watch::run_cameras;

use crate::auth::{Role, User};
use crate::db::{require, Writer};
use crate::error::{AppError, Result};
use crate::fetched::{self, Fetch, Part};
use crate::input::{clock_minutes, required, text};
use crate::{alerts, now_ms, App};
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use follow::Visitor;
use look::{Eyes, KINDS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Notify;
use watch::Live;

const CAMERAS: &str = "cams_cameras";
const SIGHTS: &str = "cams_sights";
/// An area is made of fields on the picture: this many next to each other, and on top of each other.
const FIELDS: (usize, usize) = (16, 9);
const MOST_AREAS: usize = 10;
const MOST_CAMERAS: usize = 64;

#[derive(Default)]
pub struct Engine {
    eyes: RwLock<Option<Eyes>>,
    fetch: Fetch,
    /// The cameras that run now.
    lives: Mutex<HashMap<u64, Arc<Live>>>,
    /// When the team last heard about each camera.
    told: Mutex<HashMap<u64, u64>>,
    wake: Notify,
    workers: AtomicUsize,
    is_over: AtomicBool,
}

impl Engine {
    fn lives(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Arc<Live>>> { self.lives.lock().unwrap_or_else(|e| e.into_inner()) }
    fn live(&self, id: u64) -> Option<Arc<Live>> { self.lives().get(&id).cloned() }

    /// What recognises things. Nothing until its file is downloaded.
    fn eyes(&self, app: &App) -> Option<Eyes> {
        if let Some(e) = self.eyes.read().unwrap_or_else(|e| e.into_inner()).clone() { return Some(e) }
        let skill = skill(app);
        let file = fetched::folder(app).join(skill.file);
        if !file.exists() { return None }
        let mut place = self.eyes.write().unwrap_or_else(|e| e.into_inner());
        if place.is_none() {
            *place = Some(look::open(&file, skill.side).unwrap_or_else(|e| { eprintln!("cameras: {e}"); Arc::new(|_, _| vec![]) }));
        }
        place.clone()
    }
    fn can_see(&self, app: &App) -> bool { self.eyes.read().is_ok_and(|e| e.is_some()) || fetched::are_here(app, &parts(app)) }
}

fn skill(app: &App) -> look::Skill { if app.config.cams.is_quick { look::QUICK } else { look::EXACT } }
fn parts(app: &App) -> Vec<Part> { let s = skill(app); vec![Part { name: s.file.into(), from: s.from.into(), print: s.print }] }

/// Ends live pictures and recordings.
pub fn stop(app: &App) { app.apps.cams.is_over.store(true, Ordering::Relaxed); app.apps.cams.wake.notify_one(); }

/// Saves the clips that are being written. Waits a few seconds at most.
pub fn save_now(app: &App) {
    stop(app);
    let engine = &app.apps.cams;
    for _ in 0..50 { if engine.workers.load(Ordering::Relaxed) == 0 { break } std::thread::sleep(Duration::from_millis(100)); }
}

/// A part of the picture that has a name. Only what stands in one of them counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Area { pub name: String, /** Which fields belong to it, row by row from the top left. */ pub fields: Vec<usize> }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Camera {
    pub id: u64,
    pub name: String,
    pub address: String,
    pub user: String,
    pub password: String,
    /// What is noted, and what the team hears about at once.
    pub finds: Vec<String>,
    pub alerts: Vec<String>,
    /// In percent.
    pub sure: u32,
    /// The team hears about it between these times. Empty means always.
    pub from: String,
    pub to: String,
    /// Minutes of silence after a message.
    pub pause: u32,
    /// Keeps everything, not only visits.
    pub records: bool,
    pub is_on: bool,
    pub areas: Vec<Area>,
    pub created: u64,
    /// Grows when something changes that needs a new connection.
    pub version: u64,
}

impl Default for Camera {
    fn default() -> Self { Self { id: 0, name: String::new(), address: String::new(), user: String::new(), password: String::new(), finds: ["person", "car", "truck", "dog", "cat"].map(String::from).into(), alerts: vec!["person".into()], sure: 50, from: String::new(), to: String::new(), pause: 5, records: false, is_on: true, areas: vec![], created: 0, version: 0 } }
}

impl Camera {
    /// The area where something stands: what touches the ground counts, not its head.
    fn area(&self, at: &scene::Place) -> Option<&str> {
        let x = ((at[0] + at[2]) / 2.0 * FIELDS.0 as f32) as usize;
        let y = ((at[3] - 0.01).max(0.0) * FIELDS.1 as f32) as usize;
        let field = y.min(FIELDS.1 - 1) * FIELDS.0 + x.min(FIELDS.0 - 1);
        self.areas.iter().find(|a| a.fields.contains(&field)).map(|a| a.name.as_str())
    }

    fn wants(&self, v: &Visitor) -> bool {
        v.sure * 100.0 >= self.sure as f32 && KINDS.iter().any(|k| k.0 == v.kind && self.finds.iter().any(|f| f == k.1)) && (self.areas.is_empty() || self.area(&v.at).is_some())
    }

    /// Whether the team hears about it at this minute of the day.
    fn tells(&self, kind: &str, minute: u64) -> bool {
        let is_time = match (clock_minutes(&self.from), clock_minutes(&self.to)) { (Some(a), Some(b)) if a < b => (a..b).contains(&minute), (Some(a), Some(b)) if a > b => minute >= a || minute < b, _ => true };
        is_time && self.alerts.iter().any(|a| a == kind)
    }

    /// Without its password.
    fn shown(&self, app: &App) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        if let Some(o) = v.as_object_mut() { o.remove("password"); o.insert("has_password".into(), json!(!self.password.is_empty())); o.remove("version"); }
        let (state, since) = app.apps.cams.live(self.id).map_or((watch::State::Broken("Switched off".into()), 0), |l| l.state());
        v["state"] = match state { watch::State::Starting => json!("starting"), watch::State::Fine { .. } => json!("fine"), watch::State::Broken(_) => json!("broken") };
        if let watch::State::Broken(why) = state { v["problem"] = json!(why); }
        v["since"] = json!(since);
        v
    }
}

/// Somebody or something that came by.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sight {
    pub id: u64,
    pub camera: u64,
    pub kind: String,
    pub area: String,
    pub sure: u32,
    /// How many were there at the same time.
    pub most: u32,
    pub from: u64,
    /// 0 while it is still there.
    pub to: u64,
    pub has_clip: bool,
    /// Stays until somebody removes it.
    pub is_kept: bool,
}

pub fn create_tables(_: &Writer) -> Result<()> { Ok(()) }

// ---- Rules ----

/// "%40" is a way to write "@" in an address.
fn plain(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match b.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) { Some(c) => { out.push(c); i += 3; } None => { out.push(b[i]); i += 1; } }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn kinds(all: &[String]) -> Result<Vec<String>> {
    if let Some(bad) = all.iter().find(|k| !KINDS.iter().any(|x| x.1 == **k)) { return Err(AppError::invalid(format!("Cameras can't look for \"{bad}\""))) }
    Ok(KINDS.iter().filter(|k| all.iter().any(|a| a == k.1)).map(|k| k.1.to_owned()).collect())
}

/// Checks what somebody typed. `old` keeps its password when the new one is empty.
fn clean(new: Camera, old: Option<&Camera>) -> Result<Camera> {
    let name = required(&new.name, "Name", 80)?;
    let address = required(&new.address, "Address", 500)?;
    let mut url = url::Url::parse(&address).ok().filter(|u| matches!(u.scheme(), "rtsp" | "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())).ok_or_else(|| AppError::invalid("The address begins with rtsp://, or with http:// for single pictures"))?;
    let (mut user, mut password) = (text(&new.user, "User name", 100)?, text(&new.password, "Password", 200)?);
    // Many manuals write the name and the password into the address. There they would be seen by everyone.
    if !url.username().is_empty() {
        (user, password) = (plain(url.username()), plain(url.password().unwrap_or_default()));
        let _ = url.set_username("");
        let _ = url.set_password(None);
    } else if password.is_empty() {
        // A password only goes to the camera it was typed for.
        if let Some(old) = old.filter(|o| o.user == user && url::Url::parse(&o.address).is_ok_and(|o| (o.host_str(), o.port()) == (url.host_str(), url.port()))) { password = old.password.clone(); }
    }
    let (from, to) = (text(&new.from, "From", 5)?, text(&new.to, "Until", 5)?);
    if from.is_empty() != to.is_empty() || (!from.is_empty() && (clock_minutes(&from).is_none() || clock_minutes(&to).is_none())) { return Err(AppError::invalid("Write both times like 22:00, or leave both empty")) }
    if !(10..=95).contains(&new.sure) { return Err(AppError::invalid("How sure has to be from 10 to 95 percent")) }
    if new.pause > 1440 { return Err(AppError::invalid("The pause can be 1440 minutes at most")) }
    let finds = kinds(&new.finds)?;
    let alerts = kinds(&new.alerts)?.into_iter().filter(|a| finds.contains(a)).collect();
    if new.areas.len() > MOST_AREAS { return Err(AppError::invalid(format!("A camera can have {MOST_AREAS} areas"))) }
    let areas = new.areas.into_iter().map(|a| {
        let mut fields = a.fields;
        fields.sort_unstable();
        fields.dedup();
        if fields.is_empty() || fields.iter().any(|f| *f >= FIELDS.0 * FIELDS.1) { return Err(AppError::invalid("Choose at least one field of the picture")) }
        Ok(Area { name: required(&a.name, "Name", 40)?, fields })
    }).collect::<Result<_>>()?;
    Ok(Camera { id: 0, name, address: url.to_string(), user, password, finds, alerts, sure: new.sure, from, to, pause: new.pause, records: new.records, is_on: new.is_on, areas, created: 0, version: 0 })
}

fn create(app: &App, user: &User, new: Camera) -> Result<Camera> {
    user.need(Role::Admin)?;
    let new = clean(new, None)?;
    let new = app.db.write(|w| {
        if w.list::<Camera>(CAMERAS)?.len() >= MOST_CAMERAS { return Err(AppError::invalid(format!("There can be {MOST_CAMERAS} cameras"))) }
        let new = Camera { id: w.next_id(CAMERAS)?, created: now_ms(), version: 1, ..new };
        w.put(CAMERAS, new.id, &new)?;
        Ok(new)
    })?;
    app.apps.cams.wake.notify_one();
    Ok(new)
}

fn change(app: &App, user: &User, id: u64, edit: impl FnOnce(Camera) -> Camera) -> Result<Camera> {
    user.need(Role::Admin)?;
    let new = app.db.write(|w| {
        let old: Camera = require(w.get(CAMERAS, id)?, "Camera")?;
        let new = Camera { id, created: old.created, version: old.version + 1, ..clean(edit(Camera { password: String::new(), ..old.clone() }), Some(&old))? };
        w.put(CAMERAS, id, &new)?;
        Ok(new)
    })?;
    app.apps.cams.wake.notify_one();
    Ok(new)
}

/// With everything it recorded.
fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Admin)?;
    app.db.write(|w| {
        if !w.delete(CAMERAS, id)? { return Err(AppError::not_found("Camera")) }
        for s in w.list::<Sight>(SIGHTS)?.iter().filter(|s| s.camera == id) { w.delete(SIGHTS, s.id)?; }
        Ok(())
    })?;
    app.apps.cams.wake.notify_one();
    files::remove_camera(app, id);
    Ok(())
}

fn keep(app: &App, user: &User, id: u64, is_kept: bool) -> Result<Sight> {
    user.need(Role::Editor)?;
    app.db.write(|w| { let s = Sight { is_kept, ..require(w.get(SIGHTS, id)?, "Visit")? }; w.put(SIGHTS, id, &s)?; Ok(s) })
}

fn forget(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    let s: Sight = app.db.write(|w| { let s = require(w.get(SIGHTS, id)?, "Visit")?; w.delete(SIGHTS, id)?; Ok(s) })?;
    files::remove(app, &s);
    Ok(())
}

/// Recordings of cameras that are gone. A camera can still write for a moment after it was removed.
pub fn forget_old(app: &App) -> Result<()> {
    let all: Vec<Camera> = app.db.read(|r| r.list(CAMERAS))?;
    for f in std::fs::read_dir(files::folder(app)).into_iter().flatten().flatten() {
        if let Some(id) = f.file_name().to_str().and_then(|n| n.parse().ok()).filter(|id| !all.iter().any(|c| c.id == *id)) { files::remove_camera(app, id); }
    }
    Ok(())
}

/// Which visits to show. Empty fields show all.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Filter { camera: String, kind: String, day: String, kept: String }

impl Filter {
    /// The newest first.
    fn find(&self, app: &App) -> Result<Vec<Sight>> {
        let day = crate::input::date(&self.day, "Day")?.map(|d| d.start_ms(&app.config)..d.plus_days(1).start_ms(&app.config));
        let mut all: Vec<Sight> = app.db.read(|r| r.list(SIGHTS))?;
        all.retain(|s| (self.camera.is_empty() || s.camera.to_string() == self.camera) && (self.kind.is_empty() || s.kind == self.kind) && (self.kept.is_empty() || s.is_kept) && day.as_ref().is_none_or(|d| d.contains(&s.from)));
        all.sort_by_key(|s| std::cmp::Reverse((s.from, s.id)));
        Ok(all)
    }
}

// ---- For programs ----

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/cameras", get(list).post(add))
        .route("/api/cameras/{id}", get(show).put(replace).delete(delete))
        .route("/api/visits", get(visits))
        .route("/api/visits/{id}", get(visit).put(mark).delete(drop_visit))
        .merge(pages::routes())
}

async fn list(State(app): State<App>, _user: User) -> Result<Json<Vec<Value>>> { let all: Vec<Camera> = app.db.read(|r| r.list(CAMERAS))?; Ok(Json(all.iter().map(|c| c.shown(&app)).collect())) }
async fn add(State(app): State<App>, user: User, Json(new): Json<Camera>) -> Result<Json<Value>> { let c = create(&app, &user, new)?; Ok(Json(c.shown(&app))) }
async fn show(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Json<Value>> { let c: Camera = app.db.read(|r| require(r.get(CAMERAS, id)?, "Camera"))?; Ok(Json(c.shown(&app))) }
/// Changes the fields that are sent.
async fn replace(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Value>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    let old: Camera = app.db.read(|r| require(r.get(CAMERAS, id)?, "Camera"))?;
    let mut all = serde_json::to_value(Camera { password: String::new(), ..old })?;
    if let (Some(all), Some(new)) = (all.as_object_mut(), new.as_object()) { all.extend(new.clone()); }
    let new: Camera = serde_json::from_value(all).map_err(|e| AppError::invalid(e.to_string()))?;
    let c = change(&app, &user, id, |_| new)?;
    Ok(Json(c.shown(&app)))
}
async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { remove(&app, &user, id)?; Ok(Json(json!({ "ok": true }))) }
async fn visits(State(app): State<App>, _user: User, Query(f): Query<Filter>) -> Result<Json<Vec<Sight>>> { let mut all = f.find(&app)?; all.truncate(1000); Ok(Json(all)) }
async fn visit(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Json<Sight>> { app.db.read(|r| require(r.get(SIGHTS, id)?, "Visit")).map(Json) }
#[derive(Deserialize)]
struct Mark { is_kept: bool }
async fn mark(State(app): State<App>, user: User, Path(id): Path<u64>, Json(m): Json<Mark>) -> Result<Json<Sight>> { keep(&app, &user, id, m.is_kept).map(Json) }
async fn drop_visit(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { forget(&app, &user, id)?; Ok(Json(json!({ "ok": true }))) }

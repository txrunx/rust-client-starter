//! Parts for 3D printing and cutting: built from steps with named sizes, checked, drawn and saved as files. All of it on this computer.

mod check;
mod drawing;
mod files;
mod formula;
mod pages;
pub mod shape;
#[cfg(test)]
mod tests;
mod view;
mod write;

pub use pages::MENU;
pub use write::after_restart;

use crate::ai::Ai;
use crate::auth::{random_token, Role, User};
use crate::config::{self, Config};
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{email, required, text};
use crate::jobs::Jobs;
use crate::{alerts, now_ms, App};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use shape::{Size, Solid, Step, MOST_STEPS};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

const PARTS: &str = "cad_parts";
const ASKS: &str = "cad_asks";
const USES: &str = "cad_uses";
const ONLY: u64 = 1;
const MOST_SIZES: usize = 40;
/// Built parts that are kept in memory.
const KEPT: usize = 24;
/// Open requests, so that nobody can fill the disk.
const MOST_OPEN: usize = 1000;

pub struct Engine {
    ai: Ai,
    writers: Arc<Jobs>,
    solids: Mutex<Vec<(u64, Arc<Solid>)>>,
    /// Parts that are built or drawn at the same time.
    benches: Semaphore,
}

impl Engine {
    pub fn new(config: &Config) -> Self { Self { ai: Ai::new(&config.ai), writers: Jobs::new(2), solids: Mutex::default(), benches: Semaphore::new(2) } }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub id: u64,
    pub name: String,
    pub note: String,
    pub sizes: Vec<Size>,
    pub steps: Vec<Step>,
    pub material: String,
    /// How much of the inside is filled, in percent.
    pub filled: f64,
    pub updated: u64,
    pub is_writing: bool,
    pub problem: String,
    /// The AI wrote it, and nobody has changed it since.
    pub is_unchecked: bool,
    /// The secret in the address for customers.
    pub link: Option<String>,
    pub shows_price: bool,
    pub gives_files: bool,
}

/// A customer wants a part.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub id: u64,
    pub part: u64,
    pub name: String,
    pub sizes: Vec<(String, String)>,
    pub person: String,
    pub email: String,
    pub pieces: u32,
    pub message: String,
    /// What the page showed for one, in the currency from the settings.
    pub price: Option<f64>,
    pub at: u64,
    pub is_done: bool,
}

pub struct Draft { pub id: String, pub name: String, pub about: String, pub sizes: Vec<Size>, pub steps: Vec<Step> }

/// Parts to begin with.
pub fn drafts() -> Vec<Draft> {
    let all: Vec<Value> = serde_json::from_str(include_str!("drafts.json")).unwrap_or_default();
    let word = |d: &Value, key: &str| d[key].as_str().unwrap_or("").to_owned();
    all.iter().map(|d| Draft { id: word(d, "id"), name: word(d, "name"), about: word(d, "about"), sizes: serde_json::from_value(d["sizes"].clone()).unwrap_or_default(), steps: serde_json::from_value(d["steps"].clone()).unwrap_or_default() }).collect()
}

pub fn create_tables(_: &Writer) -> Result<()> { Ok(()) }

// ---- Building ----

/// Builds a part, or takes it from memory.
async fn solid(app: &App, sizes: &[Size], steps: &[Step]) -> Result<Arc<Solid>> {
    let mut hasher = DefaultHasher::new();
    serde_json::to_string(&(sizes, steps)).map_err(AppError::internal)?.hash(&mut hasher);
    let (key, engine) = (hasher.finish(), &app.apps.cad);
    let find = || {
        let mut all = engine.solids.lock().unwrap_or_else(|e| e.into_inner());
        let at = all.iter().position(|s| s.0 == key)?;
        // The ones that are used stay at the end, and the first one goes when there are too many.
        let found = all.remove(at);
        all.push(found.clone());
        Some(found.1)
    };
    if let Some(found) = find() { return Ok(found) }
    let _bench = engine.benches.acquire().await.map_err(AppError::internal)?;
    if let Some(found) = find() { return Ok(found) }
    let (sizes, steps) = (sizes.to_vec(), steps.to_vec());
    let built = tokio::task::spawn_blocking(move || shape::build(&sizes, &steps)).await.map_err(|_| AppError::invalid("This part can't be built. Change a size a little"))?;
    let built = Arc::new(built.map_err(AppError::invalid)?);
    let mut all = engine.solids.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() >= KEPT { all.remove(0); }
    all.push((key, built.clone()));
    Ok(built)
}

/// Work with a built part that takes a moment.
async fn draw<T: Send + 'static>(app: &App, solid: Arc<Solid>, work: impl FnOnce(&Solid) -> T + Send + 'static) -> Result<T> {
    let _bench = app.apps.cad.benches.acquire().await.map_err(AppError::internal)?;
    tokio::task::spawn_blocking(move || work(&solid)).await.map_err(AppError::internal)
}

fn material<'a>(app: &'a App, name: &str) -> &'a config::Material { let all = &app.config.cad.materials; all.iter().find(|m| m.name == name).unwrap_or(&all[0]) }

fn cost_of(app: &App, p: &Part, solid: &Solid) -> check::Cost { let m = material(app, &p.material); check::cost(solid, m.density, m.price, p.filled, &app.config.cad) }

// ---- Changing ----

fn clean_sizes(sizes: Vec<Size>) -> Result<Vec<Size>> {
    if sizes.len() > MOST_SIZES { return Err(AppError::invalid(format!("{MOST_SIZES} sizes at most"))) }
    sizes.into_iter().map(|s| {
        let name = formula::name(&s.name).map_err(AppError::invalid)?;
        let limit = |v: &str, label: &str| -> Result<String> { let v = text(v, label, 20)?.replace(',', "."); if v.is_empty() || v.parse::<f64>().is_ok_and(f64::is_finite) { Ok(v) } else { Err(AppError::invalid(format!("{name}: {label} has to be a number"))) } };
        let (low, high) = (limit(&s.low, "smallest")?, limit(&s.high, "largest")?);
        if low.is_empty() != high.is_empty() { return Err(AppError::invalid(format!("{name}: write the smallest and the largest, or neither"))) }
        if low.parse::<f64>().unwrap_or(0.0) > high.parse::<f64>().unwrap_or(0.0) { return Err(AppError::invalid(format!("{name}: the smallest is more than the largest"))) }
        Ok(Size { value: required(&s.value, &format!("The value of {name}"), 200)?, note: text(&s.note, "The note", 200)?, low, high, name })
    }).collect()
}

fn clean_step(s: Step) -> Result<Step> {
    for v in [&s.width, &s.depth, &s.height, &s.across, &s.inner, &s.top, &s.corner, &s.sides, &s.x, &s.y, &s.z, &s.angle, &s.count, &s.gap, &s.count_up, &s.gap_up] { text(v, "A size", 200)?; }
    Ok(Step { name: text(&s.name, "Name", 60)?, text: text(&s.text, "The text", 4000)?, head: if ["flat", "round"].contains(&s.head.as_str()) { s.head } else { String::new() }, ..s })
}

fn clean_steps(steps: Vec<Step>) -> Result<Vec<Step>> {
    if steps.len() > MOST_STEPS { return Err(AppError::invalid(format!("{MOST_STEPS} steps at most"))) }
    let steps = steps.into_iter().enumerate().map(|(n, s)| Ok(Step { id: n as u64 + 1, ..clean_step(s)? })).collect::<Result<Vec<_>>>()?;
    Ok(steps)
}

fn load(app: &App, id: u64) -> Result<Part> { app.db.read(|r| require(r.get::<Part>(PARTS, id)?, "Part")) }

/// Saves a changed part, but only when it can be built. `was` is what the change was made to.
async fn save(app: &App, user: &User, was: &Part, new: Part) -> Result<Part> {
    user.need(Role::Editor)?;
    if was.is_writing { return Err(AppError::conflict("The AI is working on this part. Wait a moment")) }
    let new = Part { name: required(&new.name, "Name", 120)?, note: text(&new.note, "Note", 1000)?, sizes: clean_sizes(new.sizes)?, steps: clean_steps(new.steps)?, problem: String::new(), is_unchecked: false, ..new };
    if !(0.0..=100.0).contains(&new.filled) { return Err(AppError::invalid("Filled has to be 0 to 100 %")) }
    if !app.config.cad.materials.iter().any(|m| m.name == new.material) { return Err(AppError::invalid("Choose one of the materials")) }
    solid(app, &new.sizes, &new.steps).await?;
    app.db.write(|w| {
        let now = require(w.get::<Part>(PARTS, new.id)?, "Part")?;
        if now.updated != was.updated || now.is_writing { return Err(AppError::conflict("Someone else has changed this part in the meantime. Open it again")) }
        // Always later than before, so that two quick changes are two changes.
        let new = Part { updated: now_ms().max(was.updated + 1), ..new.clone() };
        w.put(PARTS, new.id, &new)?;
        Ok(new)
    })
}

async fn create(app: &App, user: &User, new: Part) -> Result<Part> {
    user.need(Role::Editor)?;
    let new = Part { name: required(&new.name, "Name", 120)?, note: text(&new.note, "Note", 1000)?, sizes: clean_sizes(new.sizes)?, steps: clean_steps(new.steps)?, material: material(app, &new.material).name.clone(), filled: if new.filled > 0.0 && new.filled <= 100.0 { new.filled } else { 20.0 }, updated: now_ms(), link: None, is_writing: false, problem: String::new(), is_unchecked: false, ..new };
    solid(app, &new.sizes, &new.steps).await?;
    app.db.write(|w| { let new = Part { id: w.next_id(PARTS)?, ..new.clone() }; w.put(PARTS, new.id, &new)?; Ok(new) })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| if w.delete(PARTS, id)? { Ok(()) } else { Err(AppError::not_found("Part")) })
}

// ---- Customers ----

fn by_link(app: &App, token: &str) -> Result<Part> { app.db.read(|r| require(r.list::<Part>(PARTS)?.into_iter().find(|p| p.link.as_deref() == Some(token)), "Part")) }

/// The part with the sizes that a customer has chosen. Only sizes with limits can be chosen.
fn with_choices(p: &Part, chosen: &[(String, String)]) -> Result<Part> {
    let mut p = p.clone();
    for s in p.sizes.iter_mut().filter(|s| !s.low.is_empty()) {
        let Some((_, value)) = chosen.iter().find(|c| c.0 == s.name) else { continue };
        let (low, high) = (s.low.parse::<f64>().unwrap_or(0.0), s.high.parse::<f64>().unwrap_or(0.0));
        let value = value.trim().replace(',', ".").parse::<f64>().ok().filter(|v| (low..=high).contains(v)).ok_or_else(|| AppError::invalid(format!("{} has to be from {} to {}", spoken(&s.name), s.low, s.high)))?;
        s.value = shape::short(value);
    }
    Ok(p)
}

/// What a customer has chosen, built. Sizes that are fine alone can still make no part together.
async fn build_choice(app: &App, kept: &Part, chosen: &[(String, String)]) -> Result<(Part, Arc<Solid>)> {
    let p = with_choices(kept, chosen)?;
    let usual = solid(app, &kept.sizes, &kept.steps).await?.pieces;
    match solid(app, &p.sizes, &p.steps).await {
        Ok(s) if s.pieces <= usual => Ok((p, s)),
        Err(e) if e.status != StatusCode::UNPROCESSABLE_ENTITY => Err(e),
        _ => Err(AppError::invalid("These sizes don't go together. Try others")),
    }
}

/// "wall_thickness" -> "Wall thickness"
fn spoken(name: &str) -> String { let t = name.replace('_', " "); let mut c = t.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str()) }

async fn ask_for(app: &App, p: &Part, chosen: &[(String, String)], ask: Ask) -> Result<()> {
    let (p, built) = build_choice(app, p, chosen).await?;
    let ask = Ask {
        part: p.id, name: p.name.clone(), at: now_ms(), is_done: false,
        sizes: p.sizes.iter().filter(|s| !s.low.is_empty()).map(|s| (s.name.clone(), s.value.clone())).collect(),
        person: required(&ask.person, "Your name", 120)?, email: email(&required(&ask.email, "Email", 200)?)?, message: text(&ask.message, "Message", 2000)?,
        pieces: ask.pieces, price: p.shows_price.then(|| cost_of(app, &p, &built).price), ..ask
    };
    if !(1..=100_000).contains(&ask.pieces) { return Err(AppError::invalid("Number of pieces: write a whole number")) }
    app.db.write(|w| {
        if w.list::<Ask>(ASKS)?.iter().filter(|a| !a.is_done).count() >= MOST_OPEN { return Err(AppError::invalid("We can't take more requests at the moment. Please try again later")) }
        let id = w.next_id(ASKS)?;
        w.put(ASKS, id, &Ask { id, ..ask.clone() })
    })?;
    alerts::send(app, "part_asked", format!("{} asks for {} × {}", ask.person, ask.pieces, ask.name));
    Ok(())
}

fn asks(r: &Reader) -> Result<Vec<Ask>> { let mut all = r.list::<Ask>(ASKS)?; all.sort_by_key(|a| (a.is_done, std::cmp::Reverse(a.at))); Ok(all) }

// ---- For programs ----

async fn list(State(app): State<App>, _user: User) -> Result<Json<Vec<Part>>> { app.db.read(|r| r.list::<Part>(PARTS)).map(Json) }

#[derive(Default, Deserialize)]
#[serde(default)]
struct New { draft: String, wish: String, #[serde(flatten)] part: Part }

/// From steps, from a draft, or with "wish" by the AI.
async fn add(State(app): State<App>, user: User, Json(new): Json<New>) -> Result<Json<Part>> {
    if !new.wish.is_empty() { return write::begin(&app, &user, &new.part.name, &new.wish).map(|p| Json(p.0)) }
    let part = if new.draft.is_empty() { new.part } else { let d = require(drafts().into_iter().find(|d| d.id == new.draft), "Draft")?; Part { sizes: d.sizes, steps: d.steps, ..new.part } };
    create(&app, &user, part).await.map(Json)
}

async fn show(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Json<Part>> { load(&app, id).map(Json) }

#[derive(Default, Deserialize)]
#[serde(default)]
struct Change { name: Option<String>, note: Option<String>, material: Option<String>, filled: Option<f64>, sizes: Option<Vec<Size>>, steps: Option<Vec<Step>> }

async fn replace(State(app): State<App>, user: User, Path(id): Path<u64>, Json(c): Json<Change>) -> Result<Json<Part>> {
    let was = load(&app, id)?;
    let p = was.clone();
    save(&app, &user, &was, Part { name: c.name.unwrap_or(p.name), note: c.note.unwrap_or(p.note), material: c.material.unwrap_or(p.material), filled: c.filled.unwrap_or(p.filled), sizes: c.sizes.unwrap_or(p.sizes), steps: c.steps.unwrap_or(p.steps), ..p }).await.map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<StatusCode> { remove(&app, &user, id)?; Ok(StatusCode::NO_CONTENT) }

/// Its size and weight, what it costs, and what to look out for.
async fn checked(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let p = load(&app, id)?;
    let s = solid(&app, &p.sizes, &p.steps).await?;
    let c = cost_of(&app, &p, &s);
    let notes: Vec<Value> = if s.sides.is_empty() { vec![] } else { check::notes(&s, &app.config.cad).into_iter().map(|n| json!({ "is_good": n.mood == check::Mood::Good, "text": n.text })).collect() };
    Ok(Json(json!({ "size_mm": s.size(), "volume_mm3": s.volume, "grams": c.grams, "hours": c.hours, "price": c.price, "currency": app.config.cad.currency, "openings": s.openings, "is_flat": s.outline.is_some(), "notes": notes })))
}

async fn ask_list(State(app): State<App>, user: User) -> Result<Json<Vec<Ask>>> { user.need(Role::Editor)?; app.db.read(asks).map(Json) }

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/parts", get(list).post(add))
        .route("/api/parts/{id}", get(show).put(replace).delete(delete))
        .route("/api/parts/{id}/check", get(checked))
        .route("/api/part-requests", get(ask_list))
        .merge(pages::routes())
}

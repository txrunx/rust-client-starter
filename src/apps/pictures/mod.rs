//! The same look for many pictures: a recipe has steps, and a set runs it over photos. All of it on this computer.

mod brush;
mod draw;
mod pages;
mod prompt;
mod server;
mod steps;
#[cfg(test)]
mod tests;
mod tools;

pub use pages::MENU;

use crate::auth::{Role, User};
use crate::config;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::fetched::rename;
use crate::input::{required, text};
use crate::uploads::{self, Sent};
use crate::{alerts, now_ms, App};
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use image::{ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use steps::{Back, Facts, Hands, Kind, Step};
use tokio::sync::Notify;
use tools::{Skill, Tools};

const RECIPES: &str = "picture_recipes";
const SETS: &str = "picture_sets";
const TRIES: u8 = 2;
const MOST_STEPS: usize = 20;
const MOST_VERSIONS: u32 = 8;
/// The largest photo that can be added, in megabytes, and its longest side when it is kept.
const MOST_PHOTO: usize = 40;
const PHOTO_SIDE: u32 = 4000;

#[derive(Default)]
pub struct Engine {
    tools: Tools,
    wake: Notify,
    /// The set and picture that is made now, and how far it is, from 0 to 1. Taking it out stops the work.
    far: Mutex<Option<(u64, u64, f32)>>,
}

impl Engine {
    fn far(&self) -> std::sync::MutexGuard<'_, Option<(u64, u64, f32)>> { self.far.lock().unwrap_or_else(|e| e.into_inner()) }
    fn percent(&self, set: u64, shot: u64) -> Option<u32> { self.far().filter(|f| (f.0, f.1) == (set, shot)).map(|f| (f.2 * 100.0) as u32) }
    fn goes_on(&self, far: f32) -> bool { self.far().as_mut().map(|f| f.2 = far).is_some() }
    /// Stops the work on this set, or on one of its pictures.
    fn stop(&self, set: u64, shot: Option<u64>) { let mut far = self.far(); if far.is_some_and(|f| f.0 == set && shot.is_none_or(|s| s == f.1)) { *far = None; } }
}

/// Belongs to the whole team.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
    pub id: u64,
    pub name: String,
    pub steps: Vec<Step>,
    /// Larger files that lose nothing, and can have clear parts.
    pub png: bool,
    pub updated: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage { #[default] Waiting, Done, Failed }

/// What a person thinks of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict { #[default] Open, Good, Bad }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Photo { pub id: u64, pub name: String }

/// A picture that is made. `photo` is 0 when it is made from words only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub id: u64,
    pub photo: u64,
    pub seed: u64,
    pub stage: Stage,
    pub problem: String,
    pub verdict: Verdict,
    pub width: u32,
    pub height: u32,
    /// When it was made.
    pub made: u64,
    tries: u8,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Set {
    pub id: u64,
    pub name: String,
    pub owner: u64,
    /// Everyone who is signed in sees it, and editors can change it.
    pub shared: bool,
    pub added: u64,
    /// What is on the photos, for the painter.
    pub about: String,
    /// As it was when the set began.
    pub recipe: Recipe,
    pub photos: Vec<Photo>,
    pub shots: Vec<Shot>,
}

impl Set {
    fn is_seen_by(&self, user: &User) -> bool { self.shared || self.owner == user.id }
    fn waiting(&self) -> usize { self.shots.iter().filter(|s| s.stage == Stage::Waiting).count() }
    fn shot(&self, id: u64) -> Result<&Shot> { require(self.shots.iter().find(|s| s.id == id), "Picture") }
    fn photo_name(&self, shot: &Shot) -> &str { self.photos.iter().find(|p| p.id == shot.photo).map_or(&self.name, |p| crate::export::stem(&p.name)) }
    fn kind(&self) -> (&'static str, &'static str) { if self.recipe.png { ("png", "image/png") } else { ("jpg", "image/jpeg") } }
    /// Different for each version of the same photo.
    fn file_name(&self, shot: &Shot) -> String {
        let n = self.shots.iter().filter(|s| s.photo == shot.photo && s.id < shot.id).count();
        let name = self.photo_name(shot);
        if n == 0 { format!("{name}.{}", self.kind().0) } else { format!("{name}-{}.{}", n + 1, self.kind().0) }
    }
}

pub fn create_tables(_: &Writer) -> Result<()> { Ok(()) }

fn folder(app: &App) -> PathBuf { app.config.server.data_file.parent().unwrap_or(std::path::Path::new(".")).join("pictures") }
fn photo_file(app: &App, set: u64, photo: u64) -> PathBuf { folder(app).join(format!("photo-{set}-{photo}.jpg")) }
fn shot_file(app: &App, set: u64, shot: u64) -> PathBuf { folder(app).join(format!("shot-{set}-{shot}")) }
fn small_file(app: &App, set: u64, shot: u64) -> PathBuf { folder(app).join(format!("small-{set}-{shot}.jpg")) }
/// Backgrounds and logos of a recipe, and the copies that belong to a set.
fn own_file(app: &App, recipe: u64, step: u64) -> PathBuf { folder(app).join(format!("recipe-{recipe}-{step}.png")) }
fn copy_file(app: &App, set: u64, step: u64) -> PathBuf { folder(app).join(format!("set-{set}-{step}.png")) }

fn erase_file(path: PathBuf) -> Result<()> { match std::fs::remove_file(path) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(AppError::internal(e)), _ => Ok(()) } }

// ---- Recipes ----

fn recipe(app: &App, id: u64) -> Result<Recipe> { app.db.read(|r| require(r.get::<Recipe>(RECIPES, id)?, "Recipe")) }

fn checked(step: Step) -> Result<Step> {
    let between = |v: u32, from: u32, to: u32, what: &str| if (from..=to).contains(&v) { Ok(()) } else { Err(AppError::invalid(format!("{what} must be {from} to {to}"))) };
    let s = Step { text: text(&step.text, "Text", 1000)?, ..step };
    if s.paints() && s.text.is_empty() { return Err(AppError::invalid("Describe what the AI should paint")) }
    if s.kind == Kind::Words {
        let strange = crate::letters::unknown(&s.text);
        if !strange.is_empty() { return Err(AppError::invalid(format!("These letters can't be drawn: {strange}"))) }
    }
    if matches!(s.kind, Kind::Frame | Kind::Make) {
        between(s.width, 64, 4000, "Width")?;
        between(s.height, 64, 4000, "Height")?;
    }
    if draw::color(&s.color).is_none() || draw::color(&s.color2).is_none() { return Err(AppError::invalid("Write colours like #2563eb")) }
    between(s.fill, 5, 100, "Size of the thing")?;
    between(s.across, 0, 100, "Place from left to right")?;
    between(s.down, 0, 100, "Place from top to bottom")?;
    between(s.size, 1, 60, "Size")?;
    between(s.change, 5, 100, "How much changes")?;
    if !matches!(s.times, 2 | 4) { return Err(AppError::invalid("Pictures can become 2 or 4 times larger")) }
    if [s.bright, s.contrast, s.vivid, s.warm].iter().any(|v| !(-100..=100).contains(v)) { return Err(AppError::invalid("Light and colours go from -100 to 100")) }
    Ok(s)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct NewRecipe { name: String, steps: Vec<Step>, png: bool }

fn create_recipe(app: &App, user: &User, new: NewRecipe) -> Result<Recipe> {
    user.need(Role::Editor)?;
    let name = required(&new.name, "Name", 120)?;
    if new.steps.len() > MOST_STEPS { return Err(AppError::invalid(format!("A recipe can have {MOST_STEPS} steps at most"))) }
    let steps = new.steps.into_iter().enumerate().map(|(n, s)| checked(Step { id: n as u64 + 1, photo: 0, ..s })).collect::<Result<Vec<_>>>()?;
    check_order(&steps)?;
    app.db.write(|w| {
        let recipe = Recipe { id: w.next_id(RECIPES)?, name, steps, png: new.png, updated: now_ms() };
        w.put(RECIPES, recipe.id, &recipe)?;
        Ok(recipe)
    })
}

/// A picture from words replaces everything before it, so it can only be first.
fn check_order(steps: &[Step]) -> Result<()> { if steps.iter().skip(1).any(|s| s.kind == Kind::Make) { Err(AppError::invalid("A picture from words can only be the first step")) } else { Ok(()) } }

fn change_recipe<T>(app: &App, user: &User, id: u64, f: impl FnOnce(&mut Recipe) -> Result<T>) -> Result<T> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut recipe = require(w.get::<Recipe>(RECIPES, id)?, "Recipe")?;
        let done = f(&mut recipe)?;
        check_order(&recipe.steps)?;
        recipe.updated = now_ms();
        w.put(RECIPES, id, &recipe)?;
        Ok(done)
    })
}

fn place_of(recipe: &Recipe, step: u64) -> Result<usize> { require(recipe.steps.iter().position(|s| s.id == step), "Step") }

fn add_step(app: &App, user: &User, id: u64, step: Step) -> Result<u64> {
    change_recipe(app, user, id, |r| {
        if r.steps.len() >= MOST_STEPS { return Err(AppError::invalid(format!("A recipe can have {MOST_STEPS} steps at most"))) }
        let new = r.steps.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        r.steps.push(Step { id: new, photo: 0, ..step });
        Ok(new)
    })
}

/// A background or a logo. Clear parts stay clear.
fn own_photo(sent: &Sent) -> Result<Vec<u8>> {
    let bytes = read_photo(sent)?;
    let photo = crate::picture::open_clear(&bytes).map_err(|e| AppError::invalid(format!("{e}. Use a JPG or PNG picture")))?;
    let (w, h) = photo.dimensions();
    let share = (3000.0 / w.max(h) as f32).min(1.0);
    encoded(&draw::resize(&photo, ((w as f32 * share) as u32).max(1), ((h as f32 * share) as u32).max(1)), true).map_err(AppError::internal)
}

fn read_photo(sent: &Sent) -> Result<Vec<u8>> {
    if std::fs::metadata(&sent.path).map_err(AppError::internal)?.len() > (MOST_PHOTO as u64) << 20 { return Err(AppError::invalid(format!("{} is larger than {MOST_PHOTO} MB", sent.name))) }
    std::fs::read(&sent.path).map_err(AppError::internal)
}

fn save_step(app: &App, user: &User, id: u64, step: u64, new: Step, photo: Option<&Sent>) -> Result<()> {
    user.need(Role::Editor)?;
    let new = checked(new)?;
    let bytes = photo.map(own_photo).transpose()?;
    change_recipe(app, user, id, |r| {
        let at = place_of(r, step)?;
        let mut kept = r.steps[at].photo;
        if let Some(bytes) = &bytes {
            std::fs::create_dir_all(folder(app)).map_err(AppError::internal)?;
            std::fs::write(own_file(app, id, step), bytes).map_err(AppError::internal)?;
            kept = now_ms();
        }
        if kept == 0 && (new.kind == Kind::Logo || (new.kind == Kind::Frame && new.back == Back::Photo)) { return Err(AppError::invalid("Choose a picture for this step")) }
        r.steps[at] = Step { id: step, kind: r.steps[at].kind, photo: kept, ..new };
        Ok(())
    })
}

fn move_step(app: &App, user: &User, id: u64, step: u64, up: bool) -> Result<()> {
    change_recipe(app, user, id, |r| {
        let at = place_of(r, step)?;
        let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < r.steps.len()) };
        if let Some(to) = to { r.steps.swap(at, to); }
        Ok(())
    })
}

fn delete_step(app: &App, user: &User, id: u64, step: u64) -> Result<()> {
    change_recipe(app, user, id, |r| { let at = place_of(r, step)?; r.steps.remove(at); Ok(()) })?;
    erase_file(own_file(app, id, step))
}

/// Sets that were made with it stay.
fn delete_recipe(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    let old = app.db.write(|w| { let old = require(w.get::<Recipe>(RECIPES, id)?, "Recipe")?; w.delete(RECIPES, id)?; Ok(old) })?;
    for s in old.steps { erase_file(own_file(app, id, s.id))?; }
    Ok(())
}

// ---- Sets ----

fn sets(r: &Reader, user: &User) -> Result<Vec<Set>> { Ok(r.list::<Set>(SETS)?.into_iter().filter(|s| s.is_seen_by(user)).rev().collect()) }
fn see(app: &App, user: &User, id: u64) -> Result<Set> { app.db.read(|r| require(r.get::<Set>(SETS, id)?.filter(|s| s.is_seen_by(user)), "Set")) }
fn change<T>(app: &App, user: &User, id: u64, f: impl FnOnce(&mut Set) -> Result<T>) -> Result<T> {
    app.db.write(|w| {
        let mut set = require(w.get::<Set>(SETS, id)?.filter(|s| s.is_seen_by(user)), "Set")?;
        user.need(Role::Editor)?;
        let done = f(&mut set)?;
        w.put(SETS, id, &set)?;
        Ok(done)
    })
}

/// What can't be done yet with these steps, in words for the person.
fn missing(app: &App, recipe: &Recipe) -> Option<&'static str> {
    let has = |skill| app.apps.pictures.tools.is_on(app, skill);
    if recipe.steps.is_empty() { return Some("This recipe has no steps yet") }
    if recipe.steps.iter().any(|s| s.kind == Kind::Cut) && !has(Skill::Cutting) { return Some("The files for cutting things out are missing. An admin can get them under Picture setup") }
    if recipe.steps.iter().any(|s| s.kind == Kind::Larger) && !has(Skill::Growing) { return Some("The files for larger pictures are missing. An admin can get them under Picture setup") }
    if recipe.steps.iter().any(Step::paints) && !has(Skill::Painting) { return Some("The files for painting are missing. An admin can get them under Picture setup") }
    if recipe.steps.iter().any(|s| s.photo == 0 && (s.kind == Kind::Logo || (s.kind == Kind::Frame && s.back == Back::Photo))) { return Some("A step still needs its logo or background picture") }
    None
}

#[derive(Debug, Clone, Default)]
struct NewSet { recipe: u64, name: String, about: String, versions: u32, shared: bool }

fn seed() -> Result<u64> { let mut b = [0; 8]; getrandom::fill(&mut b).map_err(AppError::internal)?; Ok(u64::from_le_bytes(b) >> 32) }

fn create(app: &App, user: &User, new: &NewSet, files: &[Sent]) -> Result<Set> {
    user.need(Role::Editor)?;
    let recipe = recipe(app, new.recipe)?;
    if let Some(why) = missing(app, &recipe) { return Err(AppError::invalid(why)) }
    let from_words = recipe.steps[0].kind == Kind::Make;
    if !from_words && files.is_empty() { return Err(AppError::invalid("Choose a photo")) }
    let most = app.config.pictures.most_photos;
    if files.len() > most { return Err(AppError::invalid(format!("A set can have {most} photos at most"))) }
    if !(1..=MOST_VERSIONS).contains(&new.versions) { return Err(AppError::invalid(format!("Make 1 to {MOST_VERSIONS} versions"))) }
    let about = text(&new.about, "What is on the photos", 200)?;
    let clean = |name: &str| name.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\')).take(120).collect::<String>();
    let mut name = text(&new.name, "Name", 120)?;
    if name.is_empty() { name = files.first().filter(|_| !from_words).map_or_else(|| recipe.name.clone(), |f| clean(crate::export::stem(&f.name))); }
    let mut kept = vec![];
    for sent in files.iter().filter(|_| !from_words) {
        let photo = crate::picture::open(&read_photo(sent)?).map_err(|e| AppError::invalid(format!("{}: {e}. Use a JPG or PNG picture", sent.name)))?;
        if photo.width() < 16 || photo.height() < 16 { return Err(AppError::invalid(format!("{} is too small", sent.name))) }
        kept.push((clean(&sent.name), crate::picture::fit(photo, PHOTO_SIDE, 12_000_000).0));
    }
    std::fs::create_dir_all(folder(app)).map_err(AppError::internal)?;
    let set = app.db.write(|w| {
        let id = w.next_id(SETS)?;
        let mut set = Set { id, name, owner: user.id, shared: new.shared, added: now_ms(), about, recipe, photos: vec![], shots: vec![] };
        for (n, (name, bytes)) in kept.iter().enumerate() {
            let photo = n as u64 + 1;
            std::fs::write(photo_file(app, id, photo), bytes).map_err(AppError::internal)?;
            set.photos.push(Photo { id: photo, name: name.clone() });
        }
        for s in set.recipe.steps.iter().filter(|s| s.photo > 0) { std::fs::copy(own_file(app, set.recipe.id, s.id), copy_file(app, id, s.id)).map_err(AppError::internal)?; }
        let photos: Vec<u64> = if from_words { vec![0] } else { set.photos.iter().map(|p| p.id).collect() };
        for photo in photos { for _ in 0..new.versions { set.shots.push(Shot { id: set.shots.len() as u64 + 1, photo, seed: seed()?, ..Shot::default() }); } }
        w.put(SETS, id, &set)?;
        Ok(set)
    })?;
    app.apps.pictures.wake.notify_one();
    Ok(set)
}

fn judge(app: &App, user: &User, id: u64, shot: u64, verdict: Verdict) -> Result<()> {
    change(app, user, id, |set| { set.shot(shot)?; for s in set.shots.iter_mut().filter(|s| s.id == shot) { s.verdict = verdict; } Ok(()) })
}

/// Makes a picture again, with other chance.
fn again(app: &App, user: &User, id: u64, shot: u64) -> Result<()> {
    let new = seed()?;
    change(app, user, id, |set| { set.shot(shot)?; for s in set.shots.iter_mut().filter(|s| s.id == shot) { *s = Shot { id: s.id, photo: s.photo, seed: new, ..Shot::default() }; } Ok(()) })?;
    app.apps.pictures.stop(id, Some(shot));
    app.apps.pictures.wake.notify_one();
    Ok(())
}

fn delete_set(app: &App, id: u64) -> Result<()> {
    let old = app.db.write(|w| { let old = w.get::<Set>(SETS, id)?; w.delete(SETS, id)?; Ok(old) })?;
    app.apps.pictures.stop(id, None);
    let Some(old) = old else { return Ok(()) };
    for p in &old.photos { erase_file(photo_file(app, id, p.id))?; }
    for s in &old.shots { erase_file(shot_file(app, id, s.id))?; erase_file(small_file(app, id, s.id))?; }
    for s in &old.recipe.steps { erase_file(copy_file(app, id, s.id))?; }
    Ok(())
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> { see(app, user, id)?; user.need(Role::Editor)?; delete_set(app, id) }

/// Packs what a person said yes to. When nobody chose yet, everything that isn't refused.
fn packed(app: &App, set: &Set) -> Result<Vec<u8>> {
    let has_good = set.shots.iter().any(|s| s.verdict == Verdict::Good);
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut names = std::collections::HashSet::new();
    for s in set.shots.iter().filter(|s| s.stage == Stage::Done && if has_good { s.verdict == Verdict::Good } else { s.verdict != Verdict::Bad }) {
        let mut name = set.file_name(s);
        // Two photos can have the same name.
        if !names.insert(name.to_lowercase()) { name = format!("{}-{name}", s.id); names.insert(name.to_lowercase()); }
        zip.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).map_err(AppError::internal)?;
        std::io::copy(&mut std::fs::File::open(shot_file(app, set.id, s.id)).map_err(AppError::internal)?, &mut zip).map_err(AppError::internal)?;
    }
    if names.is_empty() { return Err(AppError::invalid("There is no finished picture yet")) }
    Ok(zip.finish().map_err(AppError::internal)?.into_inner())
}

// ---- Work ----

fn encoded(picture: &RgbaImage, png: bool) -> std::result::Result<Vec<u8>, String> {
    if !png { return Ok(crate::picture::jpg(&draw::flat(picture, [255; 3]), 92)) }
    let mut out = Cursor::new(vec![]);
    if draw::is_clear(picture) { picture.write_to(&mut out, ImageFormat::Png) } else { draw::flat(picture, [255; 3]).write_to(&mut out, ImageFormat::Png) }.map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Makes one picture, and writes it down with a small one for lists.
fn make(app: &App, set: &Set, shot: &Shot) -> std::result::Result<(u32, u32), String> {
    let tools = &app.apps.pictures.tools;
    let steps = &set.recipe.steps;
    let uses = |kind: Kind| steps.iter().any(|s| s.kind == kind);
    let paints = steps.iter().any(Step::paints);
    let hands = Hands {
        cutter: uses(Kind::Cut).then(|| tools.cutter(app)).transpose()?,
        lens: (uses(Kind::Larger) || (paints && tools.is_on(app, Skill::Growing))).then(|| tools.lens(app)).transpose()?,
        painter: paints.then(|| tools.painter(app)).transpose()?,
        guard: if paints { tools.guard(app)? } else { None },
    };
    let lost = |_| "The photo is missing".to_owned();
    let photo = if shot.photo > 0 { Some(crate::picture::open(&std::fs::read(photo_file(app, set.id, shot.photo)).map_err(lost)?)?) } else { None };
    let own = |step: u64| crate::picture::open_clear(&std::fs::read(copy_file(app, set.id, step)).ok()?).ok();
    let facts = Facts { name: set.photo_name(shot), about: &set.about, seed: shot.seed };
    let made = steps::run(steps, photo.as_ref(), &facts, &hands, &own, &|far| app.apps.pictures.goes_on(far))?;
    let write = |path: PathBuf, bytes: Vec<u8>| { let new = path.with_extension("new"); std::fs::write(&new, bytes).and_then(|()| rename(&new, &path)).map_err(|e| format!("The picture can't be saved: {e}")) };
    write(small_file(app, set.id, shot.id), crate::picture::small(&draw::flat(&made, [236, 238, 241]), 480))?;
    write(shot_file(app, set.id, shot.id), encoded(&made, set.recipe.png)?)?;
    Ok(made.dimensions())
}

/// Makes the picture that waits longest. Returns whether there was one.
async fn make_next(app: &App) -> Result<bool> {
    let Some((set, shot)) = app.db.read(|r| r.list::<Set>(SETS))?.into_iter().find_map(|s| { let shot = s.shots.iter().find(|x| x.stage == Stage::Waiting)?.clone(); Some((s, shot)) }) else { return Ok(false) };
    let engine = &app.apps.pictures;
    // Only counts when nobody deleted it or asked for another one meanwhile.
    let settle = |f: &dyn Fn(&mut Shot)| app.db.write(|w| {
        let Some(mut now) = w.get::<Set>(SETS, set.id)? else { return Ok(None) };
        let Some(s) = now.shots.iter_mut().find(|s| s.id == shot.id && s.seed == shot.seed && s.stage == Stage::Waiting) else { return Ok(None) };
        f(s);
        w.put(SETS, set.id, &now)?;
        Ok(Some(now))
    });
    if shot.tries >= TRIES { settle(&|s| { s.stage = Stage::Failed; s.problem = "This stopped the program. The computer may have too little memory for it".into(); })?; return Ok(true) }
    *engine.far() = Some((set.id, shot.id, 0.0));
    if settle(&|s| s.tries += 1)?.is_none() { *engine.far() = None; return Ok(true) }
    let (inner, one, other) = (app.clone(), set.clone(), shot.clone());
    let done = tokio::task::spawn_blocking(move || make(&inner, &one, &other)).await.unwrap_or_else(|_| Err("This picture can't be made. Try another photo or recipe".into()));
    engine.far().take();
    let saved = if done.as_ref().is_err_and(|e| e == brush::STOPPED) { None } else {
        settle(&|s| {
            s.tries = 0;
            match &done { Ok((w, h)) => (s.stage, s.width, s.height, s.made) = (Stage::Done, *w, *h, now_ms()), Err(e) => (s.stage, s.problem) = (Stage::Failed, e.clone()) }
        })?
    };
    match saved {
        Some(now) if now.waiting() == 0 => {
            let site = &app.config.server.site;
            let link = if site.is_empty() { String::new() } else { format!("\n{site}/pictures/{}", now.id) };
            alerts::send(app, "pictures_ready", format!("The pictures of \"{}\" are ready to be checked.{link}", now.name));
        }
        // It was deleted while it was made. A new version of the same picture writes its own files.
        None if app.db.read(|r| r.get::<Set>(SETS, set.id))?.is_none() => { erase_file(shot_file(app, set.id, shot.id))?; erase_file(small_file(app, set.id, shot.id))?; }
        _ => {}
    }
    Ok(true)
}

pub async fn run(app: App) {
    uploads::forget_unfinished(&folder(&app));
    loop {
        loop { match make_next(&app).await { Ok(true) => {} Ok(false) => break, Err(e) => { eprintln!("pictures: {}", e.message); break } } }
        if tokio::time::timeout(Duration::from_secs(120), app.apps.pictures.wake.notified()).await.is_err() { app.apps.pictures.tools.rest(); }
    }
}

/// Deletes old sets, when the owner wants that.
pub fn forget_old(app: &App) -> Result<()> {
    let days = app.config.pictures.keep_days;
    if days == 0 { return Ok(()) }
    let oldest = now_ms().saturating_sub(days * 24 * 3600 * 1000);
    for s in app.db.read(|r| r.list::<Set>(SETS))?.iter().filter(|s| s.added < oldest) { delete_set(app, s.id)?; }
    Ok(())
}

// ---- API ----

async fn list_recipes(State(app): State<App>, _: User) -> Result<Json<Vec<Recipe>>> { app.db.read(|r| r.list(RECIPES)).map(Json) }
async fn new_recipe(State(app): State<App>, user: User, Json(new): Json<NewRecipe>) -> Result<Json<Recipe>> { create_recipe(&app, &user, new).map(Json) }
async fn drop_recipe(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { delete_recipe(&app, &user, id)?; Ok(Json(json!({ "ok": true }))) }

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Set>>> { app.db.read(|r| sets(r, &user)).map(Json) }
async fn new(State(app): State<App>, user: User, form: Multipart) -> Result<Json<Set>> { user.need(Role::Editor)?; pages::take_set(&app, &user, form).await.map(|s| Json(s.0)).map_err(|e| e.0) }
async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Set>> { see(&app, &user, id).map(Json) }
async fn drop_set(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { remove(&app, &user, id)?; Ok(Json(json!({ "ok": true }))) }
async fn shot_bytes(State(app): State<App>, user: User, headers: HeaderMap, Path((id, shot)): Path<(u64, u64)>) -> Result<Response> { let set = see(&app, &user, id)?; set.shot(shot)?; crate::media::send_file(&shot_file(&app, id, shot), set.kind().1, &headers) }
#[derive(Deserialize)]
struct Said { verdict: Verdict }
async fn judge_shot(State(app): State<App>, user: User, Path((id, shot)): Path<(u64, u64)>, Json(said): Json<Said>) -> Result<Json<Value>> { judge(&app, &user, id, shot, said.verdict)?; Ok(Json(json!({ "ok": true }))) }

pub fn routes(settings: &config::Pictures) -> Router<App> {
    let large = DefaultBodyLimit::max(settings.most_megabytes * 1024 * 1024);
    Router::new()
        .route("/api/picture-recipes", get(list_recipes).post(new_recipe))
        .route("/api/picture-recipes/{id}", axum::routing::delete(drop_recipe))
        .route("/api/pictures", get(list).post(new).layer(large))
        .route("/api/pictures/{id}", get(show).delete(drop_set))
        .route("/api/pictures/{id}/{shot}", get(shot_bytes).post(judge_shot))
        .merge(pages::routes(large))
}

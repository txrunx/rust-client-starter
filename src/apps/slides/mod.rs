//! Presentations from a text or a document, in the design of the company, as PowerPoint and PDF files.

mod draw;
mod files;
mod pages;
#[cfg(test)]
mod tests;
mod write;

pub use pages::MENU;
pub use write::after_restart;

use crate::ai::Ai;
use crate::auth::{random_token, Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::jobs::Jobs;
use crate::{now_ms, App};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const DECKS: &str = "slides_decks";
const DESIGNS: &str = "slides_designs";
const USES: &str = "slides_uses";
const ONLY: u64 = 1;
/// 1 -> the logo as JPG
const LOGO: TableDefinition<u64, &[u8]> = TableDefinition::new("slides_logo");
const MOST_SENT: usize = 30 * 1024 * 1024;
const MOST_SLIDES: usize = 60;
const LONGEST: usize = 5000;

pub struct Engine {
    ai: Ai,
    writers: Arc<Jobs>,
}

impl Engine {
    pub fn new(config: &Config) -> Self { Self { ai: Ai::new(&config.ai), writers: Jobs::new(3) } }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Title, #[default] Points, Two, Table, Bars, Number, Quote }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slide {
    pub id: u64,
    pub kind: Kind,
    pub title: String,
    pub text: String,
    /// The right side, or who said it.
    pub more: String,
    /// What to say. Only the speaker sees it.
    pub notes: String,
    /// Numbers that the AI wrote and that are not in the text it got.
    pub doubts: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Deck {
    pub id: u64,
    pub name: String,
    pub owner: u64,
    pub shared: bool,
    pub updated: u64,
    pub slides: Vec<Slide>,
    pub is_writing: bool,
    pub problem: String,
    /// The AI wrote it without a text to check against.
    pub is_unchecked: bool,
    /// The secret in the public address.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Design { pub color: String, pub foot: String, pub logo: Option<(u32, u32)> }

/// What every slide has in common.
#[derive(Debug, Clone)]
pub struct Look { pub color: String, pub foot: String, pub logo: Option<(u32, u32)> }

impl Default for Look {
    fn default() -> Self { Self { color: "#2563eb".into(), foot: String::new(), logo: None } }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(LOGO)?;
    Ok(())
}

fn design(app: &App, r: &Reader) -> Result<Design> {
    Ok(r.get::<Design>(DESIGNS, ONLY)?.unwrap_or_else(|| Design { color: app.config.colors.primary.clone(), foot: app.config.client.name.clone(), logo: None }))
}

fn look(app: &App) -> Result<Look> { app.db.read(|r| design(app, r)).map(|d| Look { color: d.color, foot: d.foot, logo: d.logo }) }

fn logo(app: &App) -> Result<Option<Vec<u8>>> { app.db.read(|r| Ok(r.0.open_table(LOGO)?.get(ONLY)?.map(|v| v.value().to_vec()))) }

/// `picture` replaces the logo.
fn save_design(app: &App, user: &User, color: &str, foot: &str, picture: Option<&[u8]>, without_logo: bool) -> Result<()> {
    user.need(Role::Admin)?;
    let color = color.trim().to_lowercase();
    if color.len() != 7 || !color.starts_with('#') || !color[1..].chars().all(|c| c.is_ascii_hexdigit()) { return Err(AppError::invalid("Write the colour like #2563eb")) }
    let foot = text(foot, "Line at the bottom", 80)?;
    let new = picture.map(|p| crate::picture::open(p).map(|p| crate::picture::fit(p, 1000, 400_000))).transpose().map_err(|_| AppError::invalid("The logo can't be opened. Use a PNG or JPG picture"))?;
    app.db.write(|w| {
        let mut kept = w.get::<Design>(DESIGNS, ONLY)?.unwrap_or_default().logo;
        let mut table = w.0.open_table(LOGO)?;
        if let Some((bytes, wide, tall)) = &new {
            table.insert(ONLY, bytes.as_slice())?;
            kept = Some((*wide, *tall));
        } else if without_logo { table.remove(ONLY)?; kept = None; }
        drop(table);
        w.put(DESIGNS, ONLY, &Design { color, foot, logo: kept })
    })
}

impl Deck {
    fn is_seen_by(&self, user: &User) -> bool { self.shared || self.owner == user.id }
    fn is_changed_by(&self, user: &User) -> bool { self.is_seen_by(user) && user.role >= Role::Editor }

    /// Gives new slides a number of their own.
    fn number(&mut self) {
        let mut next = self.slides.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        for s in self.slides.iter_mut().filter(|s| s.id == 0) { s.id = next; next += 1; }
    }

    fn place(&self, slide: u64) -> Result<usize> { require(self.slides.iter().position(|s| s.id == slide), "Slide") }
}

impl Slide {
    fn cleaned(self) -> Result<Self> {
        let s = Self {
            title: text(&self.title, "Title", 300)?.replace(['\r', '\n'], " "),
            text: text(&self.text, "Text", LONGEST)?.replace('\r', ""),
            more: text(&self.more, "Second text", LONGEST)?.replace('\r', ""),
            notes: text(&self.notes, "Notes", LONGEST)?.replace('\r', ""),
            ..self
        };
        if s.title.is_empty() && s.text.is_empty() { Err(AppError::invalid("A slide needs a title or a text")) } else { Ok(s) }
    }
}

fn see(app: &App, user: &User, id: u64) -> Result<Deck> { app.db.read(|r| require(r.get::<Deck>(DECKS, id)?.filter(|d| d.is_seen_by(user)), "Presentation")) }

/// Changes a presentation. Nobody can do that while the AI writes.
fn change<T>(app: &App, user: &User, id: u64, f: impl FnOnce(&mut Deck) -> Result<T>) -> Result<T> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut deck: Deck = require(w.get::<Deck>(DECKS, id)?.filter(|d| d.is_changed_by(user)), "Presentation")?;
        if deck.is_writing { return Err(AppError::invalid("Please wait until the AI is ready")) }
        let done = f(&mut deck)?;
        if deck.slides.len() > MOST_SLIDES { return Err(AppError::invalid(format!("A presentation can have {MOST_SLIDES} slides at most"))) }
        deck.number();
        deck.updated = now_ms();
        w.put(DECKS, id, &deck)?;
        Ok(done)
    })
}

fn create(app: &App, user: &User, name: &str, shared: bool, slides: Vec<Slide>) -> Result<Deck> {
    user.need(Role::Editor)?;
    let name = required(name, "Name", 120)?;
    if slides.len() > MOST_SLIDES { return Err(AppError::invalid(format!("A presentation can have {MOST_SLIDES} slides at most"))) }
    let slides = slides.into_iter().map(Slide::cleaned).collect::<Result<_>>()?;
    app.db.write(|w| {
        let mut deck = Deck { id: w.next_id(DECKS)?, name, owner: user.id, shared, updated: now_ms(), slides, ..Deck::default() };
        deck.number();
        w.put(DECKS, deck.id, &deck)?;
        Ok(deck)
    })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    if see(app, user, id)?.owner != user.id { return Err(AppError::invalid("Only the person who made this presentation can delete it")) }
    app.db.write(|w| w.delete(DECKS, id).map(|_| ()))
}

/// Slides from a text as it is. A heading begins a new slide; without headings, an empty line does.
fn from_text(all: &str) -> Vec<Slide> {
    let all = all.replace('\r', "");
    let heading = |l: &str| l.starts_with('#').then(|| l.trim_start_matches('#').trim().replace("**", "")).filter(|t| !t.is_empty());
    let mut parts: Vec<(String, Vec<String>)> = Vec::new();
    if all.lines().any(|l| heading(l).is_some()) {
        for line in all.lines() {
            match heading(line) {
                Some(title) => parts.push((title, vec![])),
                None if line.trim().is_empty() || line.trim().chars().all(|c| c == '-') => {}
                None => {
                    if parts.is_empty() { parts.push((String::new(), vec![])); }
                    if let Some(last) = parts.last_mut() { last.1.push(line.trim().replace("**", "")); }
                }
            }
        }
    } else {
        for block in all.split("\n\n") {
            let mut lines = block.lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty());
            if let Some(title) = lines.next() { parts.push((title, lines.collect())); }
        }
    }
    parts.into_iter().enumerate().map(|(n, (title, lines))| {
        let is_table = lines.len() > 1 && lines.iter().all(|l| l.contains('|'));
        let kind = if is_table { Kind::Table } else if n == 0 && lines.len() <= 2 { Kind::Title } else { Kind::Points };
        Slide { kind, title, text: lines.join("\n"), ..Slide::default() }
    }).collect()
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Deck>>> {
    app.db.read(|r| r.list::<Deck>(DECKS)).map(|all| Json(all.into_iter().filter(|d| d.is_seen_by(&user)).collect()))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct New { name: String, shared: bool, text: String, slides: Vec<Slide>, write: Option<write::Wish> }

/// From slides, from a text as it is, or with "write" by the AI.
async fn add(State(app): State<App>, user: User, Json(new): Json<New>) -> Result<Json<Deck>> {
    if let Some(wish) = new.write { return write::begin(&app, &user, &new.name, new.shared, &new.text, &wish).map(|d| Json(d.0)) }
    let slides = if new.slides.is_empty() { from_text(&new.text) } else { new.slides.into_iter().map(|s| Slide { id: 0, doubts: vec![], ..s }).collect() };
    create(&app, &user, &new.name, new.shared, slides).map(Json)
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Deck>> { see(&app, &user, id).map(Json) }

async fn replace(State(app): State<App>, user: User, Path(id): Path<u64>, Json(slides): Json<Vec<Slide>>) -> Result<Json<Value>> {
    let slides: Vec<Slide> = slides.into_iter().map(|s| Slide { id: 0, ..s }.cleaned()).collect::<Result<_>>()?;
    change(&app, &user, id, |d| { d.slides = slides; Ok(Json(json!({ "slides": d.slides.len() }))) })
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<StatusCode> { remove(&app, &user, id)?; Ok(StatusCode::NO_CONTENT) }

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/slides", get(list).post(add))
        .route("/api/slides/{id}", get(show).put(replace).delete(delete))
        .merge(pages::routes())
        .layer(DefaultBodyLimit::max(MOST_SENT))
}

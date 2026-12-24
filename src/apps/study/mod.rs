//! Notebooks: people ask questions about their own sources, write from them and practise.

mod cards;
mod pages;
#[cfg(test)]
mod tests;
mod think;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::jobs::Jobs;
use crate::shelf::{self, Passage, Shelf};
use crate::{now_ms, App};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use cards::Card;
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;

const BOOKS: &str = "study_books";
const THREADS: &str = "study_threads";
const NOTES: &str = "study_notes";
const CARDS: &str = "study_cards";
const USES: &str = "study_uses";
const PASSAGES: shelf::Rows = TableDefinition::new("study_passages");
/// (user, card) -> JSON
const LEARNED: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("study_learned");

const LONGEST: usize = 4000;
/// Questions in one conversation.
const MOST_TURNS: usize = 40;
const MOST_CARDS: usize = 2000;

pub struct Engine {
    ai: Ai,
    shelf: Arc<Shelf>,
    answers: Arc<Jobs>,
    writers: Arc<Jobs>,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        Ok(Self { ai: Ai::new(&config.ai), shelf: Shelf::new("study_docs", PASSAGES, config.study.allow_private_addresses)?, answers: Jobs::new(6), writers: Jobs::new(2) })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Book {
    pub id: u64,
    pub name: String,
    /// What it is for. The AI reads it too.
    pub about: String,
    pub owner: u64,
    /// Everyone who is signed in can ask and practise, and editors can change it.
    pub shared: bool,
    /// Cards are being made.
    #[serde(default)]
    pub is_making: bool,
    #[serde(default)]
    pub problem: String,
}

impl Book {
    fn is_seen_by(&self, user: &User) -> bool { self.shared || self.owner == user.id }
    fn is_changed_by(&self, user: &User) -> bool { self.owner == user.id || (self.shared && user.need(Role::Editor).is_ok()) }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub question: String,
    /// Empty while it is written.
    pub answer: String,
    pub sources: Vec<Passage>,
    pub failed: bool,
}

/// Questions of one person. Nobody else sees them.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Thread {
    pub id: u64,
    pub book: u64,
    pub user: u64,
    /// Leads to the answer with hints and questions instead of giving it away.
    pub tutor: bool,
    pub updated: u64,
    pub turns: Vec<Turn>,
}

impl Thread {
    fn is_answering(&self) -> bool { self.turns.last().is_some_and(|t| t.answer.is_empty()) }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: u64,
    pub book: u64,
    pub title: String,
    /// Markdown.
    pub text: String,
    pub sources: Vec<Passage>,
    /// Who made it.
    pub by: String,
    pub updated: u64,
    pub is_writing: bool,
    pub problem: String,
}

/// Used in this month by everyone, and today by one person.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Uses { when: String, count: u32, cost: f64 }

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(PASSAGES)?;
    w.0.open_table(LEARNED)?;
    Ok(())
}

/// The cost of everyone is kept under 0, the questions of a person under the person.
fn uses(app: &App, w: &Writer, who: u64) -> Result<Uses> {
    let today = Date::today(&app.config).iso();
    let when = if who == 0 { &today[..7] } else { &today };
    let used: Uses = w.get(USES, who)?.unwrap_or_default();
    Ok(if used.when == when { used } else { Uses { when: when.to_owned(), ..Uses::default() } })
}

/// Counts something that costs money, or refuses it.
fn count(app: &App, w: &Writer, user: &User) -> Result<()> {
    let limits = &app.config.study;
    if uses(app, w, 0)?.cost >= limits.most_per_month { return Err(AppError::invalid("The money for the AI is used up for this month. An admin can raise the limit in client.toml")) }
    let used = uses(app, w, user.id)?;
    if used.count >= limits.most_per_day { return Err(AppError::invalid("You have asked a lot today. Please go on tomorrow")) }
    w.put(USES, user.id, &Uses { count: used.count + 1, ..used })
}

fn pay(app: &App, w: &Writer, cost: f64) -> Result<()> {
    let used = uses(app, w, 0)?;
    w.put(USES, 0, &Uses { cost: used.cost + cost, count: used.count + 1, ..used })
}

fn see(app: &App, user: &User, id: u64) -> Result<Book> {
    app.db.read(|r| require(r.get::<Book>(BOOKS, id)?.filter(|b| b.is_seen_by(user)), "Notebook"))
}

fn change(app: &App, user: &User, id: u64) -> Result<Book> {
    let book = see(app, user, id)?;
    if !book.is_changed_by(user) { user.need(Role::Admin)?; }
    if book.is_changed_by(user) { Ok(book) } else { Err(AppError::not_found("Notebook")) }
}

fn save(app: &App, user: &User, id: Option<u64>, name: &str, about: &str, shared: bool) -> Result<Book> {
    let (name, about) = (required(name, "Name", 120)?, text(about, "What it is for", 2000)?);
    let old = match id {
        Some(id) => Some(change(app, user, id)?),
        None => { user.need(Role::Editor)?; None }
    };
    if old.as_ref().is_some_and(|b| b.owner != user.id && b.shared != shared) { return Err(AppError::invalid("Only the person who made this notebook can make it private")) }
    app.db.write(|w| {
        let old = match old { Some(b) => b, None => Book { id: w.next_id(BOOKS)?, owner: user.id, ..Book::default() } };
        let book = Book { name, about, shared, ..old };
        w.put(BOOKS, book.id, &book)?;
        Ok(book)
    })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    if change(app, user, id)?.owner != user.id { return Err(AppError::invalid("Only the person who made this notebook can delete it")) }
    app.db.write(|w| {
        app.apps.study.shelf.clear(w, id)?;
        for t in w.list::<Thread>(THREADS)?.iter().filter(|t| t.book == id) { w.delete(THREADS, t.id)?; }
        for n in w.list::<Note>(NOTES)?.iter().filter(|n| n.book == id) { w.delete(NOTES, n.id)?; }
        for c in w.list::<Card>(CARDS)?.iter().filter(|c| c.book == id) { cards::erase(w, c.id)?; }
        w.delete(BOOKS, id)?;
        Ok(())
    })
}

fn notes(r: &Reader, book: u64) -> Result<Vec<Note>> {
    let mut all: Vec<Note> = r.list::<Note>(NOTES)?.into_iter().filter(|n| n.book == book).collect();
    all.sort_by_key(|n| std::cmp::Reverse(n.updated));
    Ok(all)
}

/// `id` is 0 for a new one.
fn save_note(app: &App, user: &User, book: u64, id: u64, title: &str, body: &str, sources: Vec<Passage>) -> Result<Note> {
    change(app, user, book)?;
    let (title, body) = (required(title, "Title", 200)?, required(body, "Text", 200_000)?);
    app.db.write(|w| {
        let old = if id == 0 { Note { id: w.next_id(NOTES)?, book, by: user.name.clone(), sources, ..Note::default() } } else { require(w.get::<Note>(NOTES, id)?.filter(|n| n.book == book && !n.is_writing), "Note")? };
        let note = Note { title, text: body, updated: now_ms(), problem: String::new(), ..old };
        w.put(NOTES, note.id, &note)?;
        Ok(note)
    })
}

/// What was being written when the program stopped.
fn after_restart(app: &App) -> Result<()> {
    const WHY: &str = "The program was stopped. Please try again";
    app.db.write(|w| {
        for mut t in w.list::<Thread>(THREADS)?.into_iter().filter(Thread::is_answering) {
            if let Some(last) = t.turns.last_mut() { (last.answer, last.failed) = (WHY.into(), true); }
            w.put(THREADS, t.id, &t)?;
        }
        for n in w.list::<Note>(NOTES)?.into_iter().filter(|n| n.is_writing) { w.put(NOTES, n.id, &Note { is_writing: false, problem: WHY.into(), ..n })?; }
        for b in w.list::<Book>(BOOKS)?.into_iter().filter(|b| b.is_making) { w.put(BOOKS, b.id, &Book { is_making: false, problem: WHY.into(), ..b })?; }
        Ok(())
    })
}

pub async fn run_reader(app: App) {
    if let Err(e) = after_restart(&app) { eprintln!("notebooks could not be tidied: {}", e.message); }
    app.apps.study.shelf.clone().run(app).await;
}

// ---- API ----

#[derive(Deserialize)]
struct NewBook { name: String, #[serde(default)] about: String, #[serde(default)] shared: bool }

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Book>>> {
    app.db.read(|r| r.list::<Book>(BOOKS)).map(|all| Json(all.into_iter().filter(|b| b.is_seen_by(&user)).collect()))
}

async fn create(State(app): State<App>, user: User, Json(new): Json<NewBook>) -> Result<Json<Book>> {
    save(&app, &user, None, &new.name, &new.about, new.shared).map(Json)
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let book = see(&app, &user, id)?;
    app.db.read(|r| Ok(Json(json!({ "book": book, "documents": app.apps.study.shelf.docs(r, id)?, "notes": notes(r, id)?, "cards": cards::of(r, id)? }))))
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct NewText { name: String, text: String }

async fn new_text(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<NewText>) -> Result<Json<Value>> {
    change(&app, &user, id)?;
    Ok(Json(json!(app.apps.study.shelf.add_text(&app, id, &new.name, &new.text)?)))
}

#[derive(Deserialize)]
struct Asked { question: String, #[serde(default)] tutor: bool, #[serde(default)] thread: u64 }

/// Waits for the answer.
async fn ask(State(app): State<App>, user: User, Path(id): Path<u64>, Json(asked): Json<Asked>) -> Result<Json<Value>> {
    let (thread, work) = think::ask(&app, &user, id, asked.thread, asked.tutor, &asked.question)?;
    work.await.map_err(AppError::internal)?;
    let turn = require(app.db.read(|r| r.get::<Thread>(THREADS, thread))?.and_then(|t| t.turns.into_iter().last()), "Answer")?;
    Ok(Json(json!({ "thread": thread, "answer": turn.answer, "sources": turn.sources, "failed": turn.failed })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/study", get(list).post(create))
        .route("/api/study/{id}", get(show).delete(delete))
        .route("/api/study/{id}/texts", post(new_text))
        .route("/api/study/{id}/ask", post(ask))
        .merge(pages::routes())
        .layer(DefaultBodyLimit::max(crate::shelf_pages::MOST_SENT))
}

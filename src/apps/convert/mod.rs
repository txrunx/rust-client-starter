//! Turns documents into clean text and tables, and fills in a list from them.

mod fill;
mod formats;
mod layout;
mod pages;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{random_token, token_key, Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::eyes::{Sight, Word};
use crate::input::{required, text};
use crate::jobs::Jobs;
use crate::{now_ms, App};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use formats::Found;
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Notify, Semaphore};

const FOLDERS: &str = "convert_folders";
const DOCS: &str = "convert_docs";
const KEYS: &str = "convert_keys";
const USES: &str = "convert_uses";
const ONLY: u64 = 1;
/// document -> the file
const FILES: TableDefinition<u64, &[u8]> = TableDefinition::new("convert_files");
/// document -> its parts as JSON
const PARTS: TableDefinition<u64, &[u8]> = TableDefinition::new("convert_parts");
/// Files that are sent at once.
const MOST_SENT: usize = 60 * 1024 * 1024;
const MOST_DOCS: usize = 2000;
const MOST_FIELDS: usize = 20;
const TRIES: u8 = 2;
const LONGEST_READ: Duration = Duration::from_secs(600);

pub struct Engine {
    sight: Sight,
    ai: Ai,
    wake: Notify,
    fillers: Arc<Jobs>,
    /// Files that programs send, one at a time, since reading needs the whole computer.
    asked: Semaphore,
}

impl Engine {
    pub fn new(config: &Config) -> Self {
        Self { sight: Sight::default(), ai: Ai::new(&config.ai), wake: Notify::new(), fillers: Jobs::new(3), asked: Semaphore::new(1) }
    }
}

/// A piece of a document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Block {
    Heading { level: u8, text: String },
    /// Lines that were meant to end stay lines.
    Text { text: String },
    List { items: Vec<String> },
    /// All rows have the same number of cells.
    Table { rows: Vec<Vec<String>> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// The page, slide or sheet, from 1.
    pub page: u32,
    #[serde(flatten)]
    pub block: Block,
}

/// Something to find in each document, like the total of an invoice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field { pub name: String, #[serde(default)] pub about: String }

/// Documents that belong together.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Folder {
    pub id: u64,
    pub name: String,
    pub owner: u64,
    /// Everyone who is signed in sees it, and editors can change it.
    pub shared: bool,
    #[serde(default)]
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub name: String,
    pub text: String,
    pub page: u32,
    /// The words are in the document, or a person has checked them.
    pub is_sure: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage { #[default] Waiting, Read, Failed }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub id: u64,
    pub folder: u64,
    pub name: String,
    pub size: u64,
    pub added: u64,
    pub stage: Stage,
    pub problem: String,
    pub pages: u32,
    pub tables: u32,
    /// Scanned pages that wait until reading scans is on.
    pub unread: u32,
    pub values: Vec<Entry>,
    pub is_filling: bool,
    pub fill_problem: String,
    #[serde(skip_serializing_if = "is_none")]
    tries: u8,
}

fn is_none(n: &u8) -> bool { *n == 0 }

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(FILES)?;
    w.0.open_table(PARTS)?;
    Ok(())
}

fn see(app: &App, user: &User, id: u64) -> Result<Folder> {
    app.db.read(|r| require(r.get::<Folder>(FOLDERS, id)?.filter(|f| f.shared || f.owner == user.id), "Folder"))
}

fn can_change(folder: &Folder, user: &User) -> bool { folder.owner == user.id || (folder.shared && user.need(Role::Editor).is_ok()) }

fn change(app: &App, user: &User, id: u64) -> Result<Folder> {
    let folder = see(app, user, id)?;
    if !can_change(&folder, user) { user.need(Role::Editor)?; }
    Ok(folder)
}

fn docs(r: &Reader, folder: u64) -> Result<Vec<Doc>> { Ok(r.list::<Doc>(DOCS)?.into_iter().filter(|d| d.folder == folder).collect()) }

fn doc_of(app: &App, user: &User, folder: u64, id: u64) -> Result<(Folder, Doc)> {
    let folder = see(app, user, folder)?;
    let doc = app.db.read(|r| require(r.get::<Doc>(DOCS, id)?.filter(|d| d.folder == folder.id), "Document"))?;
    Ok((folder, doc))
}

fn parts_of(r: &Reader, id: u64) -> Result<Vec<Part>> {
    Ok(r.0.open_table(PARTS)?.get(id)?.map(|v| serde_json::from_slice(v.value())).transpose()?.unwrap_or_default())
}

fn save(app: &App, user: &User, id: Option<u64>, name: &str, shared: bool) -> Result<Folder> {
    let name = required(name, "Name", 120)?;
    let old = match id { Some(id) => change(app, user, id)?, None => { user.need(Role::Editor)?; Folder { owner: user.id, ..Folder::default() } } };
    if id.is_some() && old.owner != user.id && !shared { return Err(AppError::invalid("Only the person who made this folder can make it private")) }
    app.db.write(|w| {
        let folder = Folder { id: if old.id == 0 { w.next_id(FOLDERS)? } else { old.id }, name, shared, ..old };
        w.put(FOLDERS, folder.id, &folder)?;
        Ok(folder)
    })
}

/// "Total: the amount to pay" on each line.
fn save_fields(app: &App, user: &User, id: u64, lines: &str) -> Result<()> {
    change(app, user, id)?;
    let mut fields: Vec<Field> = Vec::new();
    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
        let (name, about) = line.split_once(':').unwrap_or((line, ""));
        let field = Field { name: required(name, "Name", 60)?, about: text(about, "Description", 300)? };
        if fields.iter().any(|f| f.name.eq_ignore_ascii_case(&field.name)) { return Err(AppError::invalid(format!("\"{}\" is there twice", field.name))) }
        fields.push(field);
    }
    if fields.len() > MOST_FIELDS { return Err(AppError::invalid(format!("Enter {MOST_FIELDS} columns at most"))) }
    app.db.write(|w| { let f: Folder = require(w.get(FOLDERS, id)?, "Folder")?; w.put(FOLDERS, id, &Folder { fields, ..f }) })
}

fn erase(w: &Writer, id: u64) -> Result<()> {
    w.0.open_table(FILES)?.remove(id)?;
    w.0.open_table(PARTS)?.remove(id)?;
    w.delete(DOCS, id)?;
    Ok(())
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    if change(app, user, id)?.owner != user.id { return Err(AppError::invalid("Only the person who made this folder can delete it")) }
    app.db.write(|w| {
        for d in w.list::<Doc>(DOCS)?.iter().filter(|d| d.folder == id) { erase(w, d.id)?; }
        w.delete(FOLDERS, id)?;
        Ok(())
    })
}

fn add(app: &App, folder: u64, name: &str, bytes: &[u8]) -> Result<Doc> {
    let name = required(name.rsplit(['/', '\\']).next().unwrap_or(""), "File name", 200)?;
    let is_known = name.rsplit_once('.').is_some_and(|(_, end)| formats::FILES.split(',').any(|f| f[1..].eq_ignore_ascii_case(end)));
    if !is_known { return Err(AppError::invalid(format!("{name}: this kind of file can't be read. PDF, Word, PowerPoint, Excel, web pages, text and pictures can"))) }
    let doc = app.db.write(|w| {
        if w.list::<Doc>(DOCS)?.iter().filter(|d| d.folder == folder).count() >= MOST_DOCS { return Err(AppError::invalid(format!("A folder can have {MOST_DOCS} documents at most"))) }
        let doc = Doc { id: w.next_id(DOCS)?, folder, name, size: bytes.len() as u64, added: now_ms(), ..Doc::default() };
        w.0.open_table(FILES)?.insert(doc.id, bytes)?;
        w.put(DOCS, doc.id, &doc)?;
        Ok(doc)
    })?;
    app.apps.convert.wake.notify_one();
    Ok(doc)
}

/// Reads documents again, either one or all with scans that nobody could read.
fn read_again(app: &App, wanted: impl Fn(&Doc) -> bool) -> Result<()> {
    app.db.write(|w| {
        for d in w.list::<Doc>(DOCS)?.into_iter().filter(|d| d.stage != Stage::Waiting && wanted(d)) { w.put(DOCS, d.id, &Doc { stage: Stage::Waiting, tries: 0, problem: String::new(), ..d })?; }
        Ok(())
    })?;
    app.apps.convert.wake.notify_one();
    Ok(())
}

async fn open(app: &App, name: String, bytes: Vec<u8>) -> std::result::Result<Found, String> {
    let inner = app.clone();
    let work = tokio::task::spawn_blocking(move || formats::read(&name, bytes, inner.apps.convert.sight.eyes(&inner).as_ref()));
    match tokio::time::timeout(LONGEST_READ, work).await {
        Ok(Ok(found)) => found,
        Ok(Err(_)) => Err("This file can't be read. Print it to a new PDF and add that one".into()),
        Err(_) => Err("Reading this file took too long".into()),
    }
}

fn tables(parts: &[Part]) -> impl Iterator<Item = (u32, &Vec<Vec<String>>)> { parts.iter().filter_map(|p| if let Block::Table { rows } = &p.block { Some((p.page, rows)) } else { None }) }

/// Reads one waiting document. Returns whether there was one.
async fn read_next(app: &App) -> Result<bool> {
    let next = app.db.write(|w| {
        let Some(doc) = w.list::<Doc>(DOCS)?.into_iter().find(|d| d.stage == Stage::Waiting) else { return Ok(None) };
        if doc.tries >= TRIES {
            w.put(DOCS, doc.id, &Doc { stage: Stage::Failed, problem: "Reading this file stopped the program".into(), ..doc.clone() })?;
            return Ok(Some((doc, None)));
        }
        let doc = Doc { tries: doc.tries + 1, ..doc };
        w.put(DOCS, doc.id, &doc)?;
        let bytes = require(w.0.open_table(FILES)?.get(doc.id)?.map(|v| v.value().to_vec()), "File")?;
        Ok(Some((doc, Some(bytes))))
    })?;
    let Some((doc, bytes)) = next else { return Ok(false) };
    let Some(bytes) = bytes else { return Ok(true) };
    let found = open(app, doc.name.clone(), bytes).await;
    let is_read = found.is_ok();
    let folder = app.db.write(|w| {
        // It may have been deleted meanwhile.
        let Some(doc) = w.get::<Doc>(DOCS, doc.id)? else { return Ok(None) };
        let doc = Doc { tries: 0, ..doc };
        match found {
            Err(problem) => w.put(DOCS, doc.id, &Doc { stage: Stage::Failed, problem, ..doc })?,
            Ok(f) => {
                w.0.open_table(PARTS)?.insert(doc.id, serde_json::to_vec(&f.parts)?.as_slice())?;
                w.put(DOCS, doc.id, &Doc { stage: Stage::Read, problem: String::new(), pages: f.pages, unread: f.unread, tables: tables(&f.parts).count() as u32, ..doc })?;
            }
        }
        w.get::<Folder>(FOLDERS, doc.folder)
    })?;
    if folder.is_some_and(|f| is_read && !f.fields.is_empty()) { fill::begin(app, doc.id)?; }
    Ok(true)
}

pub async fn run_reader(app: App) {
    if let Err(e) = fill::after_restart(&app) { eprintln!("documents: {}", e.message); }
    loop {
        loop {
            match read_next(&app).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => { eprintln!("documents: {}", e.message); break }
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(60), app.apps.convert.wake.notified()).await;
    }
}

/// Deletes old documents, when the owner wants that.
pub fn forget_old(app: &App) -> Result<()> {
    let days = app.config.convert.keep_days;
    if days == 0 { return Ok(()) }
    let oldest = now_ms().saturating_sub(days * 24 * 3600 * 1000);
    app.db.write(|w| { for d in w.list::<Doc>(DOCS)?.iter().filter(|d| d.added < oldest) { erase(w, d.id)?; } Ok(()) })
}

/// Everything as Markdown.
pub fn markdown(parts: &[Part]) -> String {
    let row = |cells: &[String]| format!("| {} |\n", cells.iter().map(|c| c.replace('|', "\\|").replace('\n', " ")).collect::<Vec<_>>().join(" | "));
    parts.iter().map(|p| match &p.block {
        Block::Heading { level, text } => format!("{} {text}\n", "#".repeat(usize::from(*level))),
        Block::Text { text } => format!("{}\n", text.replace('\n', "  \n")),
        Block::List { items } => items.iter().map(|i| if i.starts_with(|c: char| c.is_ascii_digit()) && i.split(' ').next().is_some_and(|n| n.ends_with(['.', ')'])) { format!("{i}\n") } else { format!("- {i}\n") }).collect(),
        Block::Table { rows } => rows.iter().enumerate().map(|(n, r)| row(r) + &if n == 0 { format!("|{}\n", " --- |".repeat(r.len())) } else { String::new() }).collect(),
    }).collect::<Vec<_>>().join("\n")
}

// ---- API ----

fn new_key(app: &App) -> Result<String> {
    let key = random_token()?;
    app.db.write(|w| w.put(KEYS, ONLY, &token_key(&key)))?;
    Ok(key)
}

#[derive(Deserialize)]
struct Sent { file: String }

/// Reads a file for a program with the key. Nothing is kept.
async fn read_one(State(app): State<App>, headers: HeaderMap, Query(sent): Query<Sent>, body: Bytes) -> Result<Json<Value>> {
    let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let saved: Option<String> = app.db.read(|r| r.get(KEYS, ONLY))?;
    if given.is_empty() || saved != Some(token_key(given)) { return Err(AppError::new(StatusCode::UNAUTHORIZED, "The key is missing or wrong")) }
    let _turn = app.apps.convert.asked.acquire().await.map_err(AppError::internal)?;
    let found = open(&app, sent.file, body.to_vec()).await.map_err(AppError::invalid)?;
    Ok(Json(json!({ "pages": found.pages, "unread_pages": found.unread, "markdown": markdown(&found.parts), "parts": found.parts })))
}

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Folder>>> {
    app.db.read(|r| r.list::<Folder>(FOLDERS)).map(|all| Json(all.into_iter().filter(|f| f.shared || f.owner == user.id).collect()))
}

#[derive(Deserialize)]
struct NewFolder { name: String, #[serde(default)] shared: bool }

async fn create(State(app): State<App>, user: User, Json(new): Json<NewFolder>) -> Result<Json<Folder>> { save(&app, &user, None, &new.name, new.shared).map(Json) }

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let folder = see(&app, &user, id)?;
    app.db.read(|r| Ok(Json(json!({ "folder": folder, "documents": docs(r, id)? }))))
}

async fn send(State(app): State<App>, user: User, Path(id): Path<u64>, Query(sent): Query<Sent>, body: Bytes) -> Result<Json<Doc>> {
    change(&app, &user, id)?;
    add(&app, id, &sent.file, &body).map(Json)
}

async fn show_doc(State(app): State<App>, user: User, Path((id, doc)): Path<(u64, u64)>) -> Result<Json<Value>> {
    let (_, doc) = doc_of(&app, &user, id, doc)?;
    let parts = app.db.read(|r| parts_of(r, doc.id))?;
    Ok(Json(json!({ "document": doc, "markdown": markdown(&parts), "parts": parts })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/convert", post(read_one))
        .route("/api/folders", get(list).post(create))
        .route("/api/folders/{id}", get(show).post(send))
        .route("/api/folders/{id}/{doc}", get(show_doc))
        .merge(pages::routes())
        .layer(DefaultBodyLimit::max(MOST_SENT))
}

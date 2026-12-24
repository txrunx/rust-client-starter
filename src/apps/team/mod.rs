//! A team of AI helpers that people chat with. Each has a job, notes, files, routines and its own permissions.

mod pages;
#[cfg(test)]
mod tests;
mod work;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{is_editor, Role, User};
use crate::clock::clock;
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{clock_minutes, required, text};
use crate::jobs::Jobs;
use crate::mail::{clean_email, Mailer};
use crate::public_web::public_client;
use crate::web::builder;
use crate::{now_ms, App};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, Notify};

const HELPERS: &str = "team_helpers";
const CHATS: &str = "team_chats";
const FILES: &str = "team_files";
const ROUTINES: &str = "team_routines";
const USES: &str = "team_uses";
const ONLY: u64 = 1;
/// (chat, message) -> JSON
const MESSAGES: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("team_messages");
/// file -> what is in it
const TEXTS: TableDefinition<u64, &str> = TableDefinition::new("team_texts");

const LONGEST: usize = 20_000;
const LONGEST_FILE: usize = 300_000;
const LONGEST_NOTE: usize = 500;
const MOST_NOTES: usize = 60;
const MOST_FILES: usize = 100;
const MOST_MEMBERS: usize = 6;
/// Answers that are being made at the same time.
const AT_ONCE: usize = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub name: String,
    /// What it does in a few words, like "Finds things out".
    pub role: String,
    /// How it should work, in full.
    pub job: String,
    /// Everyone who can edit may use it. Without this, only its owner.
    pub shared: bool,
    pub searches: bool,
    pub reads_web: bool,
    pub mails: bool,
    /// Addresses it may write to without asking, one per line.
    pub mail_free: String,
}

impl Settings {
    fn cleaned(self) -> Result<Self> {
        let mut free: Vec<String> = Vec::new();
        for one in self.mail_free.split([' ', '\n', '\r', ',', ';']).filter(|a| !a.is_empty()) { free.push(clean_email(one).map_err(|_| AppError::invalid(format!("\"{one}\" isn't an email address")))?); }
        if free.len() > 10 { return Err(AppError::invalid("Enter up to 10 addresses that need no yes")) }
        let name = required(&self.name, "Name", 40)?;
        if name.contains(['[', ']', '\n']) { return Err(AppError::invalid("A name can't have brackets")) }
        Ok(Self { name, role: text(&self.role, "What it does", 80)?, job: required(&self.job, "How it should work", 8000)?, mail_free: free.join("\n"), ..self })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Helper {
    pub id: u64,
    pub owner: u64,
    pub settings: Settings,
    /// What it keeps in mind for later. People can read and change it.
    pub notes: Vec<String>,
}

impl Helper {
    fn is_seen_by(&self, user: u64) -> bool { self.settings.shared || self.owner == user }
    fn is_changed_by(&self, user: &User) -> bool { self.owner == user.id || (self.settings.shared && user.role >= Role::Admin) }
}

/// Something it may only do after a yes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asks { pub id: u64, pub who: String, pub question: String, pub detail: String, pub at: u64 }

/// A conversation of one person with one or more helpers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Chat {
    pub id: u64,
    pub owner: u64,
    pub name: String,
    pub members: Vec<u64>,
    pub is_working: bool,
    /// The helper that works, and what it did so far.
    pub doing: String,
    pub steps: Vec<String>,
    pub asks: Option<Asks>,
    /// The helper that answered last.
    pub last: u64,
    pub created: u64,
    pub updated: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Message {
    pub id: u64,
    pub at: u64,
    /// The helper, or 0 for a person.
    pub helper: u64,
    pub name: String,
    pub text: String,
    /// Addresses in the text that it really saw. Others are never made clickable.
    pub links: Vec<String>,
    pub steps: Vec<String>,
    /// The colleague that goes on, and with what.
    pub passed: Option<(String, String)>,
    pub failed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct File { pub id: u64, pub helper: u64, pub name: String, pub letters: u64, pub by_person: bool, pub updated: u64 }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Routine {
    pub id: u64,
    pub helper: u64,
    pub owner: u64,
    pub name: String,
    pub task: String,
    /// Monday first.
    pub days: [bool; 7],
    /// Like "08:30".
    pub time: String,
    pub paused: bool,
    pub chat: u64,
    /// The day it was last done.
    pub done: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Uses { pub month: String, pub cost: f64 }

pub struct Engine {
    ai: Ai,
    mailer: Option<Mailer>,
    reader: reqwest::Client,
    jobs: Arc<Jobs>,
    /// Chats that wait for a yes: which question, and where the answer goes.
    answers: Mutex<HashMap<u64, (u64, oneshot::Sender<bool>)>>,
    stops: Mutex<HashMap<u64, Arc<Notify>>>,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let reader = if config.team.allow_private_addresses { builder().build().map_err(|e| e.to_string())? } else { public_client()? };
        Ok(Self { ai: Ai::new(&config.ai), mailer: Mailer::new(config)?, reader, jobs: Jobs::new(AT_ONCE), answers: Mutex::default(), stops: Mutex::default() })
    }
}

/// Another AI than Claude has no search.
fn can_search(config: &Config) -> bool { config.ai.base_url.is_empty() }

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(MESSAGES)?;
    w.0.open_table(TEXTS)?;
    Ok(())
}

fn uses(app: &App, r: &Reader) -> Result<Uses> {
    let month = Date::today(&app.config).iso()[..7].to_owned();
    Ok(r.get::<Uses>(USES, ONLY)?.filter(|u| u.month == month).unwrap_or(Uses { month, cost: 0.0 }))
}

/// Adds what an answer cost. Gives false when nothing is left for this month.
fn spend(app: &App, cost: f64) -> Result<bool> {
    let month = Date::today(&app.config).iso()[..7].to_owned();
    app.db.write(|w| {
        let old = w.get::<Uses>(USES, ONLY)?.filter(|u| u.month == month).map_or(0.0, |u| u.cost);
        w.put(USES, ONLY, &Uses { month, cost: old + cost })?;
        Ok(old + cost < app.config.team.most_per_month)
    })
}

// ---- Helpers ----

fn helpers(r: &Reader, user: u64) -> Result<Vec<Helper>> { Ok(r.list::<Helper>(HELPERS)?.into_iter().filter(|h| h.is_seen_by(user)).collect()) }

fn load(app: &App, user: &User, id: u64) -> Result<Helper> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get::<Helper>(HELPERS, id)?.filter(|h| h.is_seen_by(user.id)), "Helper"))
}

fn load_mine(app: &App, user: &User, id: u64) -> Result<Helper> {
    let helper = load(app, user, id)?;
    if helper.is_changed_by(user) { Ok(helper) } else { Err(AppError::new(axum::http::StatusCode::FORBIDDEN, "Only its owner or an admin can change this helper")) }
}

fn save(app: &App, user: &User, id: Option<u64>, settings: Settings) -> Result<Helper> {
    user.need(Role::Editor)?;
    let settings = settings.cleaned()?;
    if let Some(id) = id { load_mine(app, user, id)?; }
    app.db.write(|w| {
        let helper = match id {
            Some(id) => Helper { settings, ..require(w.get::<Helper>(HELPERS, id)?, "Helper")? },
            None => Helper { id: w.next_id(HELPERS)?, owner: user.id, settings, notes: vec![] },
        };
        w.put(HELPERS, helper.id, &helper)?;
        Ok(helper)
    })
}

/// Chats stay readable, but it can't answer in them any more.
fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    load_mine(app, user, id)?;
    app.db.write(|w| {
        for f in w.list::<File>(FILES)?.iter().filter(|f| f.helper == id) { erase_file(w, f.id)?; }
        for r in w.list::<Routine>(ROUTINES)?.iter().filter(|r| r.helper == id) { w.delete(ROUTINES, r.id)?; }
        w.delete(HELPERS, id)?;
        Ok(())
    })
}

fn clean_notes(value: &str) -> Result<Vec<String>> {
    let notes: Vec<String> = value.lines().map(|l| l.trim().trim_start_matches("- ").to_owned()).filter(|l| !l.is_empty()).collect();
    if notes.len() > MOST_NOTES || notes.iter().any(|n| n.chars().count() > LONGEST_NOTE) { return Err(AppError::invalid(format!("Keep at most {MOST_NOTES} notes of {LONGEST_NOTE} letters"))) }
    Ok(notes)
}

fn change_notes(app: &App, user: &User, id: u64, value: &str) -> Result<()> {
    load_mine(app, user, id)?;
    let notes = clean_notes(value)?;
    app.db.write(|w| { let old = require(w.get::<Helper>(HELPERS, id)?, "Helper")?; w.put(HELPERS, id, &Helper { notes, ..old }) })
}

// ---- Files ----

/// By name.
fn files(r: &Reader, helper: u64) -> Result<Vec<File>> {
    let mut all: Vec<File> = r.list::<File>(FILES)?.into_iter().filter(|f| f.helper == helper).collect();
    all.sort_by_key(|f| f.name.to_lowercase());
    Ok(all)
}

fn file_text(r: &Reader, id: u64) -> Result<String> { Ok(r.0.open_table(TEXTS)?.get(id)?.map(|t| t.value().to_owned()).unwrap_or_default()) }

fn erase_file(w: &Writer, id: u64) -> Result<()> {
    w.0.open_table(TEXTS)?.remove(id)?;
    w.delete(FILES, id)?;
    Ok(())
}

fn clean_file_name(name: &str) -> Result<String> {
    let name = required(name.rsplit(['/', '\\']).next().unwrap_or(""), "The name of the file", 120)?;
    if name.chars().any(|c| c.is_control() || ":*?\"<>|".contains(c)) { return Err(AppError::invalid("This name can't be used for a file")) }
    Ok(if name.contains('.') { name } else { name + ".md" })
}

/// A file with the same name is replaced.
fn put_file(app: &App, helper: u64, name: &str, content: &str, by_person: bool) -> Result<File> {
    let name = clean_file_name(name)?;
    if content.chars().count() > LONGEST_FILE { return Err(AppError::invalid(format!("A file can have {LONGEST_FILE} letters at most"))) }
    app.db.write(|w| {
        require(w.get::<Helper>(HELPERS, helper)?, "Helper")?;
        let all: Vec<File> = w.list::<File>(FILES)?.into_iter().filter(|f| f.helper == helper).collect();
        let old = all.iter().find(|f| f.name.to_lowercase() == name.to_lowercase());
        if old.is_none() && all.len() >= MOST_FILES { return Err(AppError::invalid(format!("A helper can have {MOST_FILES} files at most"))) }
        let id = match old { Some(f) => f.id, None => w.next_id(FILES)? };
        let file = File { id, helper, name, letters: content.chars().count() as u64, by_person, updated: now_ms() };
        w.0.open_table(TEXTS)?.insert(id, content)?;
        w.put(FILES, id, &file)?;
        Ok(file)
    })
}

fn load_file(app: &App, user: &User, helper: u64, id: u64) -> Result<(File, String)> {
    load(app, user, helper)?;
    app.db.read(|r| Ok((require(r.get::<File>(FILES, id)?.filter(|f| f.helper == helper), "File")?, file_text(r, id)?)))
}

// ---- Chats ----

fn load_chat(app: &App, user: &User, id: u64) -> Result<Chat> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get::<Chat>(CHATS, id)?.filter(|c| c.owner == user.id), "Chat"))
}

/// Oldest first.
fn messages(r: &Reader, chat: u64) -> Result<Vec<Message>> {
    r.0.open_table(MESSAGES)?.range((chat, 0)..(chat + 1, 0))?.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn put_message(w: &Writer, chat: u64, message: Message) -> Result<()> {
    let message = Message { id: w.next_id("team_messages")?, at: now_ms(), ..message };
    w.0.open_table(MESSAGES)?.insert((chat, message.id), serde_json::to_vec(&message)?.as_slice())?;
    Ok(())
}

fn erase_chat(w: &Writer, id: u64) -> Result<()> {
    w.0.open_table(MESSAGES)?.retain_in((id, 0)..(id + 1, 0), |_, _| false)?;
    w.delete(CHATS, id)?;
    Ok(())
}

/// The first member answers when nobody else is asked.
fn start_chat(app: &App, owner: u64, name: &str, members: &[u64]) -> Result<Chat> {
    let mut all: Vec<u64> = Vec::new();
    for m in members { if !all.contains(m) { all.push(*m); } }
    if all.is_empty() { return Err(AppError::invalid("Choose who takes part")) }
    if all.len() > MOST_MEMBERS { return Err(AppError::invalid(format!("At most {MOST_MEMBERS} helpers can take part"))) }
    let name = text(name, "Name", 80)?;
    app.db.write(|w| {
        for id in &all { require(w.get::<Helper>(HELPERS, *id)?.filter(|h| h.is_seen_by(owner)), "Helper")?; }
        let chat = Chat { id: w.next_id(CHATS)?, owner, name, members: all, created: now_ms(), updated: now_ms(), ..Chat::default() };
        w.put(CHATS, chat.id, &chat)?;
        Ok(chat)
    })
}

fn remove_chat(app: &App, user: &User, id: u64) -> Result<()> {
    load_chat(app, user, id)?;
    let _claim = app.apps.team.jobs.claim(id).ok_or_else(|| AppError::conflict("Stop the answer first"))?;
    app.db.write(|w| erase_chat(w, id))
}

/// Says yes or no to one question. An old page can't answer a newer one.
fn answer(app: &App, user: &User, id: u64, question: u64, yes: bool) -> Result<()> {
    load_chat(app, user, id)?;
    let gone = || AppError::conflict("This question is no longer open");
    let mut all = app.apps.team.answers.lock().unwrap();
    if all.get(&id).is_none_or(|a| a.0 != question) { return Err(gone()) }
    all.remove(&id).ok_or_else(gone)?.1.send(yes).map_err(|_| gone())
}

fn stop(app: &App, user: &User, id: u64) -> Result<()> {
    load_chat(app, user, id)?;
    if let Some(stop) = app.apps.team.stops.lock().unwrap().get(&id) { stop.notify_one(); }
    Ok(())
}

// ---- Routines ----

fn save_routine(app: &App, user: &User, helper: u64, new: Routine) -> Result<Routine> {
    load(app, user, helper)?;
    let minutes = clock_minutes(&new.time).ok_or_else(|| AppError::invalid("Enter a time like 08:30"))?;
    if !new.days.contains(&true) { return Err(AppError::invalid("Choose at least one day")) }
    let (name, task, time) = (required(&new.name, "Name", 80)?, required(&new.task, "What to do", 5000)?, format!("{:02}:{:02}", minutes / 60, minutes % 60));
    // A time that is over today counts from the next day on.
    let done = if clock(&app.config, now_ms()) >= time { Date::today(&app.config).iso() } else { String::new() };
    app.db.write(|w| {
        if w.list::<Routine>(ROUTINES)?.iter().filter(|r| r.owner == user.id).count() >= 50 { return Err(AppError::invalid("You can have 50 routines at most")) }
        let routine = Routine { id: w.next_id(ROUTINES)?, helper, owner: user.id, name, task, days: new.days, time, paused: new.paused, chat: 0, done };
        w.put(ROUTINES, routine.id, &routine)?;
        Ok(routine)
    })
}

fn load_routine(app: &App, user: &User, id: u64) -> Result<Routine> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get::<Routine>(ROUTINES, id)?.filter(|r| r.owner == user.id), "Routine"))
}

fn pause_routine(app: &App, user: &User, id: u64, paused: bool) -> Result<()> {
    load_routine(app, user, id)?;
    app.db.write(|w| { let old = require(w.get::<Routine>(ROUTINES, id)?, "Routine")?; w.put(ROUTINES, id, &Routine { paused, ..old }) })
}

/// Does a routine in its own chat.
fn do_routine(app: &App, routine: &Routine) -> Result<u64> {
    let chat = match app.db.read(|r| r.get::<Chat>(CHATS, routine.chat))? { Some(chat) => chat, None => start_chat(app, routine.owner, &routine.name, &[routine.helper])? };
    work::send(app, &chat, &format!("Routine: {}", routine.name), 0, &routine.task, true)?;
    app.db.write(|w| match w.get::<Routine>(ROUTINES, routine.id)? { Some(old) => w.put(ROUTINES, routine.id, &Routine { chat: chat.id, ..old }), None => Ok(()) })?;
    Ok(chat.id)
}

/// Begins the routines whose time has come.
fn start_due(app: &App, now: u64) -> Result<()> {
    let (today, time) = (Date::at(&app.config, now), clock(&app.config, now));
    for routine in app.db.read(|r| r.list::<Routine>(ROUTINES))? {
        if routine.paused || !routine.days[today.weekday()] || routine.done == today.iso() || time < routine.time { continue }
        // Someone who left the company doesn't spend money any more.
        let is_wanted = app.db.write(|w| {
            let may = is_editor(w, routine.owner)? && w.get::<Helper>(HELPERS, routine.helper)?.is_some_and(|h| h.is_seen_by(routine.owner));
            w.put(ROUTINES, routine.id, &Routine { done: today.iso(), ..routine.clone() })?;
            Ok(may)
        })?;
        if !is_wanted { continue }
        if let Err(e) = do_routine(app, &routine) { eprintln!("a routine could not be done: {}", e.message); }
    }
    Ok(())
}

pub async fn run_routines(app: App) {
    if let Err(e) = work::after_restart(&app) { eprintln!("the AI team could not be tidied: {}", e.message); }
    loop {
        if let Err(e) = start_due(&app, now_ms()) { eprintln!("starting a routine failed: {}", e.message); }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

pub fn forget_old(app: &App) -> Result<()> {
    if app.config.team.keep_days == 0 { return Ok(()) }
    let before = now_ms().saturating_sub(app.config.team.keep_days * 86_400_000);
    app.db.write(|w| {
        for c in w.list::<Chat>(CHATS)?.iter().filter(|c| c.updated < before && !c.is_working) { erase_chat(w, c.id)?; }
        Ok(())
    })
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Helper>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| helpers(r, user.id)).map(Json)
}

async fn create(State(app): State<App>, user: User, Json(new): Json<Settings>) -> Result<Json<Helper>> { save(&app, &user, None, new).map(Json) }

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let helper = load(&app, &user, id)?;
    app.db.read(|r| Ok(Json(json!({ "helper": helper, "files": files(r, id)?, "routines": r.list::<Routine>(ROUTINES)?.into_iter().filter(|r| r.helper == id && r.owner == user.id).collect::<Vec<_>>() }))))
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Settings>) -> Result<Json<Helper>> { save(&app, &user, Some(id), new).map(Json) }

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

#[derive(Deserialize)]
struct NewFile { name: String, text: String }

async fn new_file(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<NewFile>) -> Result<Json<File>> {
    load_mine(&app, &user, id)?;
    put_file(&app, id, &new.name, &new.text, true).map(Json)
}

async fn show_file(State(app): State<App>, user: User, Path((id, file)): Path<(u64, u64)>) -> Result<Json<Value>> {
    let (file, text) = load_file(&app, &user, id, file)?;
    Ok(Json(json!({ "name": file.name, "text": text })))
}

async fn new_routine(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Routine>) -> Result<Json<Routine>> { save_routine(&app, &user, id, new).map(Json) }

async fn delete_routine(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    load_routine(&app, &user, id)?;
    app.db.write(|w| w.delete(ROUTINES, id))?;
    Ok(Json(json!({ "deleted": id })))
}

async fn list_chats(State(app): State<App>, user: User) -> Result<Json<Vec<Chat>>> {
    user.need(Role::Editor)?;
    Ok(Json(app.db.read(|r| r.list::<Chat>(CHATS))?.into_iter().filter(|c| c.owner == user.id).collect()))
}

#[derive(Deserialize)]
struct NewChat { #[serde(default)] name: String, members: Vec<u64>, text: String }

async fn new_chat(State(app): State<App>, user: User, Json(new): Json<NewChat>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    required(&new.text, "Your message", LONGEST)?;
    let chat = start_chat(&app, user.id, &new.name, &new.members)?;
    work::send(&app, &chat, &user.name, 0, &new.text, false)?;
    Ok(Json(json!({ "id": chat.id })))
}

async fn show_chat(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let chat = load_chat(&app, &user, id)?;
    Ok(Json(json!({ "chat": chat, "messages": app.db.read(|r| messages(r, id))? })))
}

async fn delete_chat(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove_chat(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

/// `to` is the helper that should answer.
#[derive(Deserialize)]
struct Said { text: String, #[serde(default)] to: u64 }

async fn say(State(app): State<App>, user: User, Path(id): Path<u64>, Json(said): Json<Said>) -> Result<Json<Value>> {
    let chat = load_chat(&app, &user, id)?;
    work::send(&app, &chat, &user.name, said.to, &said.text, false)?;
    Ok(Json(json!({ "sent": id })))
}

#[derive(Deserialize)]
struct Answer { question: u64, yes: bool }

async fn answer_chat(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Answer>) -> Result<Json<Value>> {
    answer(&app, &user, id, new.question, new.yes)?;
    Ok(Json(json!({ "answered": id })))
}

async fn stop_chat(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    stop(&app, &user, id)?;
    Ok(Json(json!({ "stopping": id })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/team", get(list).post(create))
        .route("/api/team/{id}", get(show).put(update).delete(delete))
        .route("/api/team/{id}/files", post(new_file))
        .route("/api/team/{id}/files/{file}", get(show_file))
        .route("/api/team/{id}/routines", post(new_routine))
        .route("/api/team-routines/{id}", axum::routing::delete(delete_routine))
        .route("/api/team-chats", get(list_chats).post(new_chat))
        .route("/api/team-chats/{id}", get(show_chat).delete(delete_chat))
        .route("/api/team-chats/{id}/messages", post(say))
        .route("/api/team-chats/{id}/answer", post(answer_chat))
        .route("/api/team-chats/{id}/stop", post(stop_chat))
        .merge(pages::routes())
        .layer(DefaultBodyLimit::max(30 * 1024 * 1024))
}

//! A phone assistant: it answers calls, notes requests and connects callers to a person.
//! The phone provider (Twilio) turns speech into text and text into speech.

mod line;
mod live;
mod pages;
mod talk;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{random_token, Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{clock_minutes, required, text};
use crate::{alerts, now_ms, App};
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

const LINES: &str = "phone_lines";
const CALLS: &str = "phone_calls";
const USES: &str = "phone_uses";
const ONLY: u64 = 1;
/// (call, number) -> JSON
const SAID: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("phone_said");
const LONGEST_ABOUT: usize = 20_000;
/// More calls than this at the same time are not taken by the assistant.
const MOST_AT_ONCE: usize = 10;
/// The same number can call this often in one hour.
const MOST_PER_HOUR: usize = 20;
const DAY: u64 = 86_400_000;

pub struct Engine {
    ai: Ai,
    /// Proves that a request comes from Twilio.
    secret: Option<String>,
    /// The secret end of an address -> the call that may use it once, and since when.
    waiting: Mutex<HashMap<String, (u64, u64)>>,
    /// Calls that are going on.
    live: Arc<Mutex<HashSet<u64>>>,
}

fn open<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> { lock.lock().unwrap_or_else(|e| e.into_inner()) }

/// A call that is going on. Only one at a time can speak in it.
pub struct Hold(Arc<Mutex<HashSet<u64>>>, u64);

impl Drop for Hold {
    fn drop(&mut self) { open(&self.0).remove(&self.1); }
}

impl Engine {
    pub fn new(config: &Config) -> Self {
        Self { ai: Ai::new(&config.ai), secret: std::env::var("TWILIO_AUTH_TOKEN").ok().filter(|t| !t.trim().is_empty()), waiting: Default::default(), live: Default::default() }
    }

    fn hold(&self, call: u64) -> Option<Hold> { open(&self.live).insert(call).then(|| Hold(self.live.clone(), call)) }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    /// The first words of every call.
    pub greeting: String,
    /// What it knows and how it should work.
    pub about: String,
    /// What it asks for, one per line.
    pub asks: String,
    /// Like "en-US".
    pub language: String,
    /// Google, Amazon, ElevenLabs or empty.
    pub voice_from: String,
    pub voice: String,
    /// A phone number like +15551234567, or empty.
    pub person: String,
    /// When the person can be called, Monday first.
    pub days: [bool; 7],
    pub from: String,
    pub to: String,
    /// Said when the person doesn't answer.
    pub not_reached: String,
    /// Said when the assistant can't work.
    pub closed: String,
    /// Seconds without a word before it asks if the caller is still there.
    pub silence: u64,
    pub paused: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: String::new(), greeting: String::new(), about: String::new(), asks: "Name\nPhone number\nWhat it is about".into(), language: "en-US".into(), voice_from: String::new(), voice: String::new(),
            person: String::new(), days: [true, true, true, true, true, false, false], from: "09:00".into(), to: "17:00".into(),
            not_reached: "Sorry, nobody can answer right now. May I take a message?".into(), closed: "Sorry, we can't take your call right now. Please call again later.".into(), silence: 15, paused: false,
        }
    }
}

impl Settings {
    fn cleaned(self) -> Result<Self> {
        let asks: Vec<String> = self.asks.lines().map(|l| l.trim().trim_start_matches("- ").to_owned()).filter(|l| !l.is_empty()).collect();
        if asks.is_empty() || asks.len() > 10 || asks.iter().any(|a| a.chars().count() > 100) { return Err(AppError::invalid("What it notes down needs 1 to 10 lines, with 100 letters each at most")) }
        let is_word = |t: &str, max: usize| t.len() <= max && t.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
        let language = self.language.trim().to_owned();
        if language.len() < 2 || !is_word(&language, 12) { return Err(AppError::invalid("The language looks like en-US or de-DE")) }
        let voice = self.voice.trim().to_owned();
        if !is_word(&voice, 100) { return Err(AppError::invalid("The voice is a name from the list of the provider, without spaces")) }
        if !["", "Google", "Amazon", "ElevenLabs"].contains(&self.voice_from.as_str()) { return Err(AppError::invalid("The voice comes from Google, Amazon or ElevenLabs")) }
        if !voice.is_empty() && self.voice_from.is_empty() { return Err(AppError::invalid("Choose where the voice comes from too")) }
        let person: String = self.person.chars().filter(|c| !" -()/.".contains(*c)).collect();
        if !person.is_empty() && !is_number(&person) { return Err(AppError::invalid("Write the phone number with its country, like +1 555 123 4567")) }
        let (Some(from), Some(to)) = (clock_minutes(&self.from), clock_minutes(&self.to)) else { return Err(AppError::invalid("Times look like 09:00")) };
        if from >= to { return Err(AppError::invalid("The person's day must end later than it begins")) }
        if !(3..=60).contains(&self.silence) { return Err(AppError::invalid("The silence must be 3 to 60 seconds")) }
        Ok(Self {
            name: required(&self.name, "The name", 60)?, greeting: required(&self.greeting, "The greeting", 400)?, about: text(&self.about, "What it should know", LONGEST_ABOUT)?, asks: asks.join("\n"), language, voice, person,
            not_reached: required(&self.not_reached, "The sentence for when nobody answers", 300)?, closed: required(&self.closed, "The sentence for when it can't work", 300)?, ..self
        })
    }

    /// Whether the person can be called right now.
    fn is_person_there(&self, config: &Config, ms: u64) -> bool {
        let now = clock_minutes(&crate::clock::clock(config, ms)).unwrap_or(0);
        let is_time = |from: &str, to: &str| Some((clock_minutes(from)?, clock_minutes(to)?));
        !self.person.is_empty() && self.days[Date::at(config, ms).weekday()] && is_time(&self.from, &self.to).is_some_and(|(from, to)| (from..to).contains(&now))
    }
}

fn is_number(text: &str) -> bool { text.strip_prefix('+').is_some_and(|n| (8..=15).contains(&n.len()) && n.chars().all(|c| c.is_ascii_digit())) }

#[derive(Clone, Serialize, Deserialize)]
pub struct Line {
    pub id: u64,
    /// The secret part of the address for the provider.
    pub code: String,
    pub settings: Settings,
}

#[derive(Clone, Copy, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Person { #[default] No, Asked, Reached, NotReached }

#[derive(Clone, Serialize, Deserialize)]
pub struct Call {
    pub id: u64,
    pub line: u64,
    /// The provider's name for this call. Empty when it is practice.
    pub sid: String,
    pub from: String,
    pub started: u64,
    pub ended: Option<u64>,
    /// What was asked for, and what the caller said.
    pub request: Vec<(String, String)>,
    pub done: bool,
    pub person: Person,
    pub cost: f64,
}

impl Call {
    fn is_practice(&self) -> bool { self.sid.is_empty() }
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speaker { Caller, Line, Note }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Said {
    pub at: u64,
    pub who: Speaker,
    pub text: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Uses { month: String, cost: f64 }

pub fn create_tables(w: &Writer) -> Result<()> {
    for name in [LINES, CALLS, USES] { w.0.open_table(TableDefinition::<u64, &[u8]>::new(name))?; }
    w.0.open_table(SAID)?;
    Ok(())
}

fn this_month(app: &App) -> String { Date::today(&app.config).iso()[..7].to_owned() }

fn spent(app: &App, r: &Reader) -> Result<f64> {
    let month = this_month(app);
    Ok(r.get::<Uses>(USES, ONLY)?.filter(|u| u.month == month).map_or(0.0, |u| u.cost))
}

fn has_money(app: &App) -> Result<bool> { Ok(app.db.read(|r| spent(app, r))? < app.config.phone.most_per_month) }

// ---- Lines ----

fn load(app: &App, user: &User, id: u64) -> Result<Line> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get::<Line>(LINES, id)?, "Assistant"))
}

fn save(app: &App, user: &User, id: Option<u64>, settings: Settings) -> Result<Line> {
    user.need(Role::Editor)?;
    let (settings, code) = (settings.cleaned()?, random_token()?);
    app.db.write(|w| {
        let line = match id {
            Some(id) => Line { settings, ..require(w.get::<Line>(LINES, id)?, "Assistant")? },
            None => Line { id: w.next_id(LINES)?, code, settings },
        };
        w.put(LINES, line.id, &line)?;
        Ok(line)
    })
}

/// Its calls are deleted too.
fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    load(app, user, id)?;
    app.db.write(|w| {
        for c in w.list::<Call>(CALLS)?.iter().filter(|c| c.line == id) { erase(w, c.id)?; }
        w.delete(LINES, id)?;
        Ok(())
    })
}

// ---- Calls ----

fn erase(w: &Writer, call: u64) -> Result<()> {
    w.0.open_table(SAID)?.retain_in((call, 0)..(call + 1, 0), |_, _| false)?;
    w.delete(CALLS, call)?;
    Ok(())
}

fn said(r: &Reader, call: u64) -> Result<Vec<Said>> {
    r.0.open_table(SAID)?.range((call, 0)..(call + 1, 0))?.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn add_said(w: &Writer, call: u64, who: Speaker, text: &str) -> Result<()> {
    let mut table = w.0.open_table(SAID)?;
    let next = table.range((call, 0)..(call + 1, 0))?.next_back().transpose()?.map_or(1, |row| row.0.value().1 + 1);
    table.insert((call, next), serde_json::to_vec(&Said { at: now_ms(), who, text: text.to_owned() })?.as_slice())?;
    Ok(())
}

/// Does nothing if the call was deleted in the meantime.
fn change(app: &App, id: u64, change: impl FnOnce(&Writer, &mut Call) -> Result<()>) -> Result<()> {
    app.db.write(|w| {
        let Some(mut call) = w.get::<Call>(CALLS, id)? else { return Ok(()) };
        change(w, &mut call)?;
        w.put(CALLS, id, &call)
    })
}

fn begin(app: &App, line: &Line, sid: &str, from: &str) -> Result<Call> {
    app.db.write(|w| {
        let call = Call { id: w.next_id(CALLS)?, line: line.id, sid: sid.to_owned(), from: from.to_owned(), started: now_ms(), ended: None, request: vec![], done: false, person: Person::No, cost: 0.0 };
        w.put(CALLS, call.id, &call)?;
        add_said(w, call.id, Speaker::Line, &line.settings.greeting)?;
        Ok(call)
    })
}

/// Marks the end, and tells the team what the caller wants.
fn end(app: &App, id: u64) -> Result<()> {
    let mut news = None;
    change(app, id, |w, call| {
        if call.ended.is_some() { return Ok(()) }
        call.ended = Some(now_ms());
        if !call.is_practice() && !call.request.is_empty() { news = w.get::<Line>(LINES, call.line)?.map(|l| (l.settings.name, call.clone())); }
        Ok(())
    })?;
    if let Some((name, call)) = news {
        let request: Vec<String> = call.request.iter().map(|(what, answer)| format!("{what}: {answer}")).collect();
        let site = &app.config.server.site;
        let link = if site.is_empty() { String::new() } else { format!("\n{site}/phone-calls/{id}") };
        alerts::send(app, "phone_request", format!("{name} noted a request from {}.\n{}{link}", call.from, request.join("\n")));
    }
    Ok(())
}

fn load_call(app: &App, user: &User, id: u64) -> Result<(Line, Call, Vec<Said>)> {
    user.need(Role::Editor)?;
    app.db.read(|r| {
        let call: Call = require(r.get(CALLS, id)?, "Call")?;
        Ok((require(r.get(LINES, call.line)?, "Assistant")?, call, said(r, id)?))
    })
}

fn remove_call(app: &App, user: &User, id: u64) -> Result<()> {
    load_call(app, user, id)?;
    app.db.write(|w| erase(w, id))
}

fn set_done(app: &App, user: &User, id: u64, done: bool) -> Result<()> {
    load_call(app, user, id)?;
    change(app, id, |_, call| { call.done = done; Ok(()) })
}

/// The newest first.
fn calls(r: &Reader, line: Option<u64>) -> Result<Vec<Call>> {
    let mut all: Vec<Call> = r.list::<Call>(CALLS)?.into_iter().filter(|c| line.is_none_or(|l| l == c.line)).collect();
    all.reverse();
    Ok(all)
}

/// A call in writing, to try the assistant without a phone.
fn practise(app: &App, user: &User, line: u64) -> Result<Call> { begin(app, &load(app, user, line)?, "", "Practice") }

async fn practise_saying(app: &App, user: &User, id: u64, words: &str) -> Result<()> {
    let (_, call, _) = load_call(app, user, id)?;
    let words = required(words, "Your words", 1000)?;
    if !call.is_practice() || call.ended.is_some() { return Err(AppError::invalid("This call is over")) }
    let _hold = app.apps.phone.hold(id).ok_or_else(|| AppError::invalid("Please wait for the answer first"))?;
    let speech = Default::default();
    match talk::turn(app, id, Speaker::Caller, &words, &speech, |_| {}).await {
        Ok(talk::Next::Stay) => Ok(()),
        Ok(talk::Next::HangUp) => end(app, id),
        Ok(talk::Next::Connect) => { app.db.write(|w| add_said(w, id, Speaker::Note, "On the phone, the caller would be connected now"))?; end(app, id) }
        Err(e) => Err(AppError::invalid(e)),
    }
}

fn end_older(app: &App, than: u64) -> Result<()> {
    let open: Vec<Call> = app.db.read(|r| r.list::<Call>(CALLS))?.into_iter().filter(|c| c.ended.is_none() && !c.is_practice() && c.started <= than).collect();
    for call in open { end(app, call.id)?; }
    Ok(())
}

/// Calls that were going on when the program stopped.
pub fn after_restart(app: &App) -> Result<()> {
    end_older(app, now_ms())
}

pub fn forget_old(app: &App) -> Result<()> {
    let now = now_ms();
    open(&app.apps.phone.waiting).retain(|_, (_, since)| now.saturating_sub(*since) < 60_000);
    // The provider doesn't always say how a call ended.
    end_older(app, now.saturating_sub(DAY / 4))?;
    let days = app.config.phone.keep_days;
    if days == 0 { return Ok(()) }
    app.db.write(|w| {
        for call in w.list::<Call>(CALLS)?.iter().filter(|c| c.started + days * DAY < now) { erase(w, call.id)?; }
        Ok(())
    })
}

// ---- For programs ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Line>>> {
    user.need(Role::Editor)?;
    Ok(Json(app.db.read(|r| r.list(LINES))?))
}

async fn create(State(app): State<App>, user: User, Json(new): Json<Settings>) -> Result<Json<Line>> { Ok(Json(save(&app, &user, None, new)?)) }
async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Settings>) -> Result<Json<Line>> { Ok(Json(save(&app, &user, Some(id), new)?)) }
async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { remove(&app, &user, id)?; Ok(Json(json!({ "deleted": id }))) }

async fn list_calls(State(app): State<App>, user: User) -> Result<Json<Vec<Call>>> {
    user.need(Role::Editor)?;
    Ok(Json(app.db.read(|r| calls(r, None))?))
}

async fn show_call(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let (_, call, said) = load_call(&app, &user, id)?;
    Ok(Json(json!({ "call": call, "said": said })))
}

async fn delete_call(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { remove_call(&app, &user, id)?; Ok(Json(json!({ "deleted": id }))) }

#[derive(Deserialize)]
struct Done { done: bool }
async fn done_call(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Done>) -> Result<Json<Value>> { set_done(&app, &user, id, new.done)?; Ok(Json(json!({ "done": new.done }))) }

async fn new_practice(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Call>> { Ok(Json(practise(&app, &user, id)?)) }

#[derive(Deserialize)]
struct Words { text: String }
async fn say(State(app): State<App>, user: User, Path(id): Path<u64>, Json(words): Json<Words>) -> Result<Json<Value>> {
    practise_saying(&app, &user, id, &words.text).await?;
    show_call(State(app), user, Path(id)).await
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/phone", get(list).post(create))
        .route("/api/phone/{id}", axum::routing::put(update).delete(delete))
        .route("/api/phone/{id}/practice", post(new_practice))
        .route("/api/phone-calls", get(list_calls))
        .route("/api/phone-calls/{id}", get(show_call).delete(delete_call))
        .route("/api/phone-calls/{id}/done", post(done_call))
        .route("/api/phone-calls/{id}/say", post(say))
        .merge(line::routes())
        .merge(pages::routes())
}

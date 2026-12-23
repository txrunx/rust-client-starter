//! Checks how well a website can be found, on Google and in the answers of AI assistants.

mod answers;
mod check;
mod pages;
mod read;
#[cfg(test)]
mod tests;
mod words;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{random_token, token_key, Role, User};
use crate::config::Config;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, text};
use crate::jobs::{Claim, Jobs};
use crate::public_web::public_client;
use crate::web::open_client;
use crate::{now_ms, App};
use answers::Said;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use check::{Level, Problem};
use read::{Facts, Whole};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use words::Word;

const SITES: &str = "seo_sites";
const STATES: &str = "seo_states";
const SAID_IDS: &str = "seo_said";
type Rows = TableDefinition<'static, (u64, u64), &'static [u8]>;
/// (website, time) -> what was found
const REPORTS: Rows = TableDefinition::new("seo_reports");
const WORDS: Rows = TableDefinition::new("seo_words");
/// (website, number) -> one answer of an AI
const SAID: Rows = TableDefinition::new("seo_said");
/// Reports and lists of words that are kept of each website.
const KEPT: usize = 24;
const KEPT_ANSWERS: usize = 2000;
const AT_ONCE: usize = 3;
const DAY: u64 = 86_400_000;
const LARGEST_FILE: usize = 21 * 1024 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSettings {
    pub url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "most_pages")]
    pub most_pages: u32,
    /// Check again after so many days. 0 is never.
    #[serde(default)]
    pub every_days: u32,
    /// Other names of the business, one per line.
    #[serde(default)]
    pub names: String,
    /// Competitors, one per line.
    #[serde(default)]
    pub rivals: String,
    /// What customers ask an AI assistant, one per line.
    #[serde(default)]
    pub questions: String,
    /// Ask again after so many days. 0 is never.
    #[serde(default)]
    pub ask_days: u32,
}

fn most_pages() -> u32 { 100 }

fn lines(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && seen.insert(l.to_lowercase())).map(str::to_owned).collect()
}

impl SiteSettings {
    fn questions(&self) -> Vec<String> { lines(&self.questions) }

    fn competitors(&self) -> Vec<String> { lines(&self.rivals) }

    /// The name, the other names and the address.
    fn own_names(&self) -> Vec<String> {
        let mut all = lines(&self.names);
        all.push(self.name.clone());
        all.extend(host(&self.url));
        all
    }

    fn cleaned(mut self) -> Result<Self> {
        self.url = self.url.trim().to_owned();
        // People type "example.com".
        if !self.url.is_empty() && !self.url.contains("://") { self.url = format!("https://{}", self.url); }
        check_url(&self.url)?;
        self.name = text(&self.name, "Name", 80)?;
        if self.name.is_empty() { self.name = host(&self.url).unwrap_or_default(); }
        if !(1..=1000).contains(&self.most_pages) { return Err(AppError::invalid("Check 1 to 1000 pages")) }
        if self.every_days > 366 || self.ask_days > 366 { return Err(AppError::invalid("Repeat it after a year at most")) }
        self.names = text(&self.names, "Other names", 1000)?;
        self.rivals = text(&self.rivals, "Competitors", 2000)?;
        self.questions = text(&self.questions, "Questions", 6000)?;
        if lines(&self.questions).len() > 30 { return Err(AppError::invalid("Enter 30 questions at most")) }
        if lines(&self.rivals).len() > 20 { return Err(AppError::invalid("Enter 20 competitors at most")) }
        Ok(self)
    }
}

/// "example.com" of "https://www.example.com/x".
fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(|h| h.trim_start_matches("www.").to_owned())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Site {
    pub id: u64,
    pub settings: SiteSettings,
    /// Opens the report for everyone who has the link.
    #[serde(default)]
    pub share: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteState {
    pub is_running: bool,
    pub started: u64,
    pub done: u32,
    pub waiting: u32,
    pub error: String,
    pub score: Option<u32>,
    pub score_before: Option<u32>,
    pub pages: u32,
    pub checked: u64,
    pub asked: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report { pub at: u64, pub score: u32, pub pages: u32, pub whole: Whole, pub problems: Vec<Problem>, pub facts: Vec<Facts> }

pub struct Engine {
    http: reqwest::Client,
    checks: Arc<Jobs>,
    asks: Arc<Jobs>,
    stops: Mutex<HashSet<u64>>,
    ai: Ai,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let http = if config.seo.allow_private_addresses { open_client() } else { public_client() }?;
        Ok(Self { http, checks: Jobs::new(AT_ONCE), asks: Jobs::new(AT_ONCE), stops: Default::default(), ai: Ai::new(&config.ai) })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    for table in [REPORTS, WORDS, SAID] { w.0.open_table(table)?; }
    Ok(())
}

fn load(app: &App, id: u64) -> Result<(Site, SiteState)> {
    app.db.read(|r| Ok((require(r.get(SITES, id)?, "Website")?, r.get(STATES, id)?.unwrap_or_default())))
}

fn save(app: &App, id: Option<u64>, settings: SiteSettings) -> Result<Site> {
    let settings = settings.cleaned()?;
    app.db.write(|w| {
        let site = match id {
            Some(id) => Site { settings, ..require(w.get::<Site>(SITES, id)?, "Website")? },
            None => Site { id: w.next_id(SITES)?, settings, share: None },
        };
        w.put(SITES, site.id, &site)?;
        Ok(site)
    })
}

fn remove(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(SITES, id)? { return Err(AppError::not_found("Website")) }
        w.delete(STATES, id)?;
        for table in [REPORTS, WORDS, SAID] { w.0.open_table(table)?.retain_in((id, 0)..=(id, u64::MAX), |_, _| false)?; }
        Ok(())
    })
}

fn share(app: &App, id: u64, on: bool) -> Result<Option<String>> {
    let token = if on { Some(random_token()?) } else { None };
    app.db.write(|w| {
        let site = Site { share: token.clone(), ..require(w.get::<Site>(SITES, id)?, "Website")? };
        w.put(SITES, id, &site)
    })?;
    Ok(token)
}

/// Adds a row and forgets the oldest above the limit.
fn push(w: &Writer, table: Rows, key: (u64, u64), value: &impl Serialize, most: usize) -> Result<()> {
    let mut table = w.0.open_table(table)?;
    table.insert(key, serde_json::to_vec(value)?.as_slice())?;
    let all: Vec<u64> = table.range((key.0, 0)..=(key.0, u64::MAX))?.map(|r| Ok(r?.0.value().1)).collect::<Result<_>>()?;
    for old in all.iter().take(all.len().saturating_sub(most)) { table.remove((key.0, *old))?; }
    Ok(())
}

/// The newest first.
fn newest<T: serde::de::DeserializeOwned>(r: &Reader, table: Rows, id: u64, most: usize) -> Result<Vec<T>> {
    let table = r.0.open_table(table)?;
    let rows = table.range((id, 0)..=(id, u64::MAX))?.rev().take(most);
    rows.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

// ---- Checks ----

fn note(app: &App, id: u64, edit: impl FnOnce(&mut SiteState)) -> Result<bool> {
    app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return Ok(false) }
        let mut state: SiteState = w.get(STATES, id)?.unwrap_or_default();
        edit(&mut state);
        w.put(STATES, id, &state)?;
        Ok(true)
    })
}

/// Begins a check. Does nothing when one is going on.
fn begin(app: &App, site: Site) -> bool {
    let Some(claim) = app.apps.seo.checks.claim(site.id) else { return false };
    app.apps.seo.stops.lock().unwrap().remove(&site.id);
    tokio::spawn(check_site(app.clone(), claim, site));
    true
}

async fn check_site(app: App, claim: Claim, site: Site) {
    let id = site.id;
    // Set before waiting for a turn, so the page shows it at once.
    let started = note(&app, id, |s| (s.is_running, s.done, s.waiting, s.started) = (true, 0, 0, now_ms()));
    let Ok(_turn) = claim.turn().await else { return };
    let heard = |done, waiting| !app.apps.seo.stops.lock().unwrap().contains(&id) && note(&app, id, |s| (s.done, s.waiting) = (done, waiting)).unwrap_or(false);
    let found = match started { Ok(_) => read::read_all(&app, &site.settings, heard).await, Err(e) => Err(e.message) };
    app.apps.seo.stops.lock().unwrap().remove(&id);
    if let Err(e) = finish(&app, &site, found) { eprintln!("a check could not be saved: {}", e.message); }
}

fn finish(app: &App, site: &Site, found: std::result::Result<(Whole, Vec<Facts>), String>) -> Result<()> {
    let id = site.id;
    let (whole, facts) = match found {
        Ok(found) => found,
        Err(error) => { note(app, id, |s| (s.is_running, s.error) = (false, error))?; return Ok(()) }
    };
    let problems = check::problems(&whole, &facts);
    let report = Report { at: now_ms(), score: check::score(&problems, facts.iter().filter(|f| f.is_page).count()), pages: facts.len() as u32, whole, problems, facts };
    let before = app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return Ok(None) }
        push(w, REPORTS, (id, report.at), &report, KEPT)?;
        let old: SiteState = w.get(STATES, id)?.unwrap_or_default();
        w.put(STATES, id, &SiteState { is_running: false, waiting: 0, error: String::new(), score: Some(report.score), score_before: old.score, pages: report.pages, checked: report.at, ..old })?;
        Ok(old.score)
    })?;
    if let Some(before) = before.filter(|b| report.score + 5 <= *b) {
        crate::alerts::send(app, "website_worse", format!("{} got worse: {} instead of {before} points", site.settings.name, report.score));
    }
    Ok(())
}

fn stop(app: &App, id: u64) -> Result<()> {
    if !load(app, id)?.1.is_running { return Err(AppError::conflict("It isn't being checked right now")) }
    app.apps.seo.stops.lock().unwrap().insert(id);
    Ok(())
}

// ---- Answers of AI assistants ----

/// Asks the AI all questions. Does nothing when it is being asked.
fn begin_asking(app: &App, site: Site) -> Result<bool> {
    if site.settings.questions().is_empty() { return Err(AppError::invalid("Enter some questions in the settings first")) }
    let Some(claim) = app.apps.seo.asks.claim(site.id) else { return Ok(false) };
    note(app, site.id, |s| s.asked = now_ms())?;
    tokio::spawn(answers::run(app.clone(), claim, site));
    Ok(true)
}

/// Whether the website is still there.
fn keep(app: &App, id: u64, said: &Said) -> Result<bool> {
    app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return Ok(false) }
        let n = w.next_id(SAID_IDS)?;
        push(w, SAID, (id, n), said, KEPT_ANSWERS)?;
        Ok(true)
    })
}

/// An answer that someone copied from another assistant.
fn add_answer(app: &App, id: u64, who: &str, question: &str, answer: &str) -> Result<Said> {
    let site = load(app, id)?.0;
    let who = crate::input::required(who, "Assistant", 40)?;
    let question = crate::input::required(question, "Question", 500)?;
    let text = crate::input::required(answer, "Answer", 20_000)?;
    // Answers of one day belong together.
    let mut said = Said { at: now_ms(), round: now_ms() / DAY * DAY, question, who, text, ..Default::default() };
    answers::look(&site.settings, &mut said);
    keep(app, id, &said)?;
    Ok(said)
}

/// The newest answer of each assistant to each question that is still asked.
fn latest(settings: &SiteSettings, said: &[Said]) -> Vec<Said> {
    let mut seen = HashSet::new();
    let asked: HashSet<String> = settings.questions().iter().map(|q| q.to_lowercase()).collect();
    said.iter().filter(|s| (s.who != answers::CLAUDE || asked.contains(&s.question.to_lowercase())) && seen.insert((s.who.to_lowercase(), s.question.to_lowercase()))).cloned().collect()
}

// ---- Search words ----

fn add_words(app: &App, id: u64, file: &[u8]) -> Result<usize> {
    let words = words::read(file).map_err(AppError::invalid)?;
    app.db.write(|w| {
        require(w.get::<Site>(SITES, id)?, "Website")?;
        push(w, WORDS, (id, now_ms()), &List { at: now_ms(), words: words.clone() }, KEPT)
    })?;
    Ok(words.len())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct List { pub at: u64, pub words: Vec<Word> }

// ---- Repeats ----

fn after_restart(app: &App) -> Result<()> {
    app.db.write(|w| {
        for site in w.list::<Site>(SITES)? {
            let mut state: SiteState = w.get(STATES, site.id)?.unwrap_or_default();
            if !state.is_running { continue }
            (state.is_running, state.error) = (false, "The program was stopped during the check. Check it again".into());
            w.put(STATES, site.id, &state)?;
        }
        Ok(())
    })
}

fn start_due(app: &App) -> Result<()> {
    let now = now_ms();
    let all: Vec<(Site, SiteState)> = app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| { let state = r.get(STATES, s.id)?.unwrap_or_default(); Ok((s, state)) }).collect())?;
    for (site, state) in all {
        let is_due = |days: u32, last: u64| days > 0 && now.saturating_sub(last) >= u64::from(days) * DAY;
        if is_due(site.settings.ask_days, state.asked) && !site.settings.questions().is_empty() { begin_asking(app, site.clone())?; }
        if is_due(site.settings.every_days, state.started) && !state.is_running { begin(app, site); }
    }
    Ok(())
}

pub async fn run_checks(app: App) {
    if let Err(e) = after_restart(&app) { eprintln!("website checks could not be tidied: {}", e.message); }
    loop {
        if let Err(e) = start_due(&app) { eprintln!("website checks failed: {}", e.message); }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Value>>> {
    user.need(Role::Viewer)?;
    let is_editor = user.need(Role::Editor).is_ok();
    app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| { let state = r.get::<SiteState>(STATES, s.id)?.unwrap_or_default(); let s = if is_editor { s } else { Site { share: None, ..s } }; Ok(json!({ "site": s, "state": state })) }).collect()).map(Json)
}

async fn create_site(State(app): State<App>, user: User, Json(new): Json<SiteSettings>) -> Result<Json<Site>> {
    user.need(Role::Editor)?;
    let site = save(&app, None, new)?;
    begin(&app, site.clone());
    Ok(Json(site))
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Viewer)?;
    let (site, state) = load(&app, id)?;
    let report = app.db.read(|r| newest::<Report>(r, REPORTS, id, 1))?.pop();
    Ok(Json(json!({ "settings": site.settings, "state": state, "report": report })))
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<SiteSettings>) -> Result<Json<Site>> {
    user.need(Role::Editor)?;
    save(&app, Some(id), new).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn check_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "started": begin(&app, load(&app, id)?.0) })))
}

async fn ask_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "started": begin_asking(&app, load(&app, id)?.0)? })))
}

async fn list_answers(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Vec<Said>>> {
    user.need(Role::Viewer)?;
    load(&app, id)?;
    app.db.read(|r| newest(r, SAID, id, KEPT_ANSWERS)).map(Json)
}

/// The file itself is the body.
async fn send_words(State(app): State<App>, user: User, Path(id): Path<u64>, file: Bytes) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "words": add_words(&app, id, &file)? })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/seo", get(list).post(create_site))
        .route("/api/seo/{id}", get(show).put(update).delete(delete))
        .route("/api/seo/{id}/check", post(check_now))
        .route("/api/seo/{id}/ask", post(ask_now))
        .route("/api/seo/{id}/answers", get(list_answers))
        .route("/api/seo/{id}/words", post(send_words))
        .merge(pages::routes())
        .layer(DefaultBodyLimit::max(LARGEST_FILE))
}

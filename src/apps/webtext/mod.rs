//! Turns websites into clean text and tables.

mod crawl;
mod guess;
mod page;
mod pages;
mod robots;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{random_token, token_key, Role, User};
use crate::config::Config;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, required, text};
use crate::jobs::Jobs;
use crate::public_web::public_client;
use crate::web::open_client;
use crate::{now_ms, App};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use page::Page;
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;

const SITES: &str = "webtext_sites";
const STATES: &str = "webtext_states";
const KEYS: &str = "webtext_keys";
const ONLY: u64 = 1;
/// (website, time of the reading, number) -> page
const PAGES: TableDefinition<(u64, u64, u32), &[u8]> = TableDefinition::new("webtext_pages");
const AT_ONCE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Take { Text, Link, Picture }

/// One column of the table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    /// A CSS selector inside the row. Empty means the row itself.
    #[serde(default)]
    pub part: String,
    pub take: Take,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteSettings {
    #[serde(default)]
    pub name: String,
    pub url: String,
    /// Follow the links to the other pages of the website.
    #[serde(default)]
    pub whole: bool,
    #[serde(default = "most_pages")]
    pub most_pages: u32,
    /// Only pages with one of these words in the address, one per line.
    #[serde(default)]
    pub only: String,
    #[serde(default)]
    pub skip: String,
    /// Read again after this many hours, or 0 for never.
    #[serde(default)]
    pub every_hours: u64,
    /// The part that repeats, as a CSS selector. Empty makes one row per page.
    #[serde(default)]
    pub rows: String,
    #[serde(default)]
    pub fields: Vec<Field>,
}

fn most_pages() -> u32 { 100 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Site {
    pub id: u64,
    // Not flattened, because that can't refuse unknown fields.
    pub settings: SiteSettings,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SiteState {
    pub is_running: bool,
    pub started: u64,
    pub finished: u64,
    /// The reading whose pages are shown.
    pub current: u64,
    pub pages: u32,
    pub done: u32,
    pub waiting: u32,
    pub error: String,
    /// Pages that could not be read, and why.
    pub problems: Vec<(String, String)>,
}

pub struct Engine {
    http: reqwest::Client,
    jobs: Arc<Jobs>,
    stops: Mutex<HashSet<u64>>,
    /// For pages that other programs ask for.
    asked: Semaphore,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let http = if config.webtext.allow_private_addresses { open_client() } else { public_client() }?;
        Ok(Self { http, jobs: Jobs::new(AT_ONCE), stops: Default::default(), asked: Semaphore::new(AT_ONCE) })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(PAGES)?;
    Ok(())
}

impl SiteSettings {
    fn cleaned(mut self) -> Result<Self> {
        self.url = self.url.trim().to_owned();
        // People type "example.com".
        if !self.url.is_empty() && !self.url.contains("://") { self.url = format!("https://{}", self.url); }
        check_url(&self.url)?;
        self.name = text(&self.name, "Name", 80)?;
        if self.name.is_empty() { self.name = url::Url::parse(&self.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default(); }
        if !(1..=1000).contains(&self.most_pages) { return Err(AppError::invalid("Read 1 to 1000 pages")) }
        if self.every_hours > 24 * 365 { return Err(AppError::invalid("Read it again after a year at most")) }
        self.only = text(&self.only, "Words for the address", 2000)?;
        self.skip = text(&self.skip, "Words to leave out", 2000)?;
        self.rows = text(&self.rows, "Repeated part", 300)?;
        if !self.rows.is_empty() { page::selector(&self.rows).map_err(AppError::invalid)?; }
        if self.fields.len() > 30 { return Err(AppError::invalid("A table can have 30 columns")) }
        for field in &mut self.fields {
            field.name = required(&field.name, "Column", 60)?;
            field.part = text(&field.part, "Part", 300)?;
            if !field.part.is_empty() { page::selector(&field.part).map_err(AppError::invalid)?; }
        }
        Ok(self)
    }
}

fn load(app: &App, id: u64) -> Result<(Site, SiteState)> {
    app.db.read(|r| Ok((require(r.get(SITES, id)?, "Website")?, r.get(STATES, id)?.unwrap_or_default())))
}

fn create(app: &App, settings: SiteSettings) -> Result<Site> {
    let settings = settings.cleaned()?;
    app.db.write(|w| {
        let site = Site { id: w.next_id(SITES)?, settings };
        w.put(SITES, site.id, &site)?;
        Ok(site)
    })
}

fn change(app: &App, id: u64, settings: SiteSettings) -> Result<Site> {
    let site = Site { id, settings: settings.cleaned()? };
    app.db.write(|w| {
        require(w.get::<Site>(SITES, id)?, "Website")?;
        w.put(SITES, id, &site)
    })?;
    Ok(site)
}

/// Deletes the pages of a website, except those of one reading.
fn forget_pages(w: &Writer, id: u64, except: Option<u64>) -> Result<()> {
    Ok(w.0.open_table(PAGES)?.retain_in((id, 0, 0)..=(id, u64::MAX, u32::MAX), |key, _| Some(key.1) == except)?)
}

fn remove(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(SITES, id)? { return Err(AppError::not_found("Website")) }
        w.delete(STATES, id)?;
        forget_pages(w, id, None)
    })
}

/// Begins to read. Does nothing when it is already being read.
fn begin(app: &App, site: Site) -> bool {
    let Some(claim) = app.apps.webtext.jobs.claim(site.id) else { return false };
    app.apps.webtext.stops.lock().unwrap().remove(&site.id);
    tokio::spawn(crawl::run(app.clone(), claim, site));
    true
}

fn stop(app: &App, id: u64) -> Result<()> {
    if !load(app, id)?.1.is_running { return Err(AppError::conflict("It is not being read right now")) }
    app.apps.webtext.stops.lock().unwrap().insert(id);
    Ok(())
}

fn pages_of(r: &Reader, state: &SiteState, id: u64) -> Result<Vec<Page>> {
    let table = r.0.open_table(PAGES)?;
    let range = table.range((id, state.current, 0)..=(id, state.current, u32::MAX))?;
    range.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn after_restart(app: &App) -> Result<()> {
    app.db.write(|w| {
        for site in w.list::<Site>(SITES)? {
            let mut state: SiteState = w.get(STATES, site.id)?.unwrap_or_default();
            if !state.is_running { continue }
            (state.is_running, state.error) = (false, "The program was stopped while it was reading. Read it again".into());
            forget_pages(w, site.id, Some(state.current))?;
            w.put(STATES, site.id, &state)?;
        }
        Ok(())
    })
}

/// Reads again what is due.
fn start_due(app: &App) -> Result<()> {
    let now = now_ms();
    let all: Vec<(Site, SiteState)> = app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| { let state = r.get(STATES, s.id)?.unwrap_or_default(); Ok((s, state)) }).collect())?;
    for (site, state) in all {
        let hours = site.settings.every_hours;
        if hours > 0 && !state.is_running && now.saturating_sub(state.started) >= hours * 3_600_000 { begin(app, site); }
    }
    Ok(())
}

pub async fn run_reader(app: App) {
    if let Err(e) = after_restart(&app) { eprintln!("websites could not be tidied: {}", e.message); }
    loop {
        if let Err(e) = start_due(&app) { eprintln!("reading websites failed: {}", e.message); }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

// ---- A key for other programs ----

fn new_key(app: &App) -> Result<String> {
    let key = random_token()?;
    app.db.write(|w| w.put(KEYS, ONLY, &token_key(&key)))?;
    Ok(key)
}

fn has_key(app: &App) -> Result<bool> {
    app.db.read(|r| Ok(r.get::<String>(KEYS, ONLY)?.is_some()))
}

#[derive(Deserialize)]
struct ReadQuery { url: String }

/// One page as clean text, for programs with the key.
async fn read_one(State(app): State<App>, headers: HeaderMap, Query(query): Query<ReadQuery>) -> Result<Json<Value>> {
    let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let saved: Option<String> = app.db.read(|r| r.get(KEYS, ONLY))?;
    if given.is_empty() || saved != Some(token_key(given)) { return Err(AppError::new(StatusCode::UNAUTHORIZED, "The key is missing or wrong")) }
    check_url(&query.url)?;
    let _turn = app.apps.webtext.asked.acquire().await.map_err(AppError::internal)?;
    let page = crawl::one(&app, &query.url).await.map_err(|e| AppError::new(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(json!({ "url": page.url, "title": page.title, "description": page.about, "text": page.text })))
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Value>>> {
    user.need(Role::Viewer)?;
    app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| { let state = r.get::<SiteState>(STATES, s.id)?.unwrap_or_default(); Ok(json!({ "site": s, "state": state })) }).collect()).map(Json)
}

async fn create_site(State(app): State<App>, user: User, Json(new): Json<SiteSettings>) -> Result<Json<Site>> {
    user.need(Role::Editor)?;
    let site = create(&app, new)?;
    begin(&app, site.clone());
    Ok(Json(site))
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Viewer)?;
    let (site, state) = load(&app, id)?;
    Ok(Json(json!({ "site": site, "state": state })))
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<SiteSettings>) -> Result<Json<Site>> {
    user.need(Role::Editor)?;
    change(&app, id, new).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn run_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "started": begin(&app, load(&app, id)?.0) })))
}

async fn stop_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    stop(&app, id)?;
    Ok(Json(json!({ "stopping": id })))
}

async fn list_pages(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Vec<Page>>> {
    user.need(Role::Viewer)?;
    let state = load(&app, id)?.1;
    app.db.read(|r| pages_of(r, &state, id)).map(Json)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/read", get(read_one))
        .route("/api/webtext", get(list).post(create_site))
        .route("/api/webtext/{id}", get(show).put(update).delete(delete))
        .route("/api/webtext/{id}/read", post(run_now))
        .route("/api/webtext/{id}/stop", post(stop_now))
        .route("/api/webtext/{id}/pages", get(list_pages))
        .merge(pages::routes())
}

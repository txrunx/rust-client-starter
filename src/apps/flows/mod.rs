//! Automations: something happens, then steps run one after the other.

mod act;
mod feed;
mod fill;
mod pages;
mod ready;
mod run;
mod step_pages;
mod steps;
mod tables;
mod tables_pages;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, clock_minutes, required, text};
use crate::mail::Mailer;
use crate::public_web::public_client;
use crate::web::{open_client, read_body};
use crate::{alerts, now_ms, App};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use redb::{ReadableTable, ReadableTableMetadata, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use steps::{Action, Body, Start, Step, Test};
use tokio::sync::{Notify, Semaphore};

const FLOWS: &str = "flows";
/// Flow -> values from last time, shown as help when steps are edited.
const SAMPLES: &str = "flows_samples";
const SEEN: &str = "flows_seen";
const SECRETS: &str = "flows_secrets";
const ONLY: u64 = 1;
/// The name of the alert when a flow fails. It never starts a flow, or that could go round forever.
const FAILED: &str = "automation_failed";
const MOST_SENT: usize = 256 * 1024;
const MOST_SEEN: usize = 1000;
/// New items of a feed that are handled at once. The rest is skipped, not kept for later.
const MOST_NEW: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Flow {
    pub id: u64,
    pub name: String,
    pub on: bool,
    pub start: Start,
    pub steps: Vec<Step>,
    /// The secret part of its web address.
    pub token: String,
    /// When it starts by itself.
    pub next: Option<u64>,
    /// Why the feed couldn't be read last time.
    #[serde(default)]
    pub problem: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FlowSettings {
    name: String,
    #[serde(default)]
    on: bool,
    start: Start,
    #[serde(default)]
    steps: Vec<Step>,
}

pub struct Engine {
    http: reqwest::Client,
    mailer: Option<Mailer>,
    wake: Notify,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let http = if config.flows.allow_private_addresses { open_client() } else { public_client() }?;
        Ok(Self { http, mailer: Mailer::new(config)?, wake: Notify::new() })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    run::create_tables(w)?;
    tables::create_tables(w)
}

fn load(app: &App, id: u64) -> Result<Flow> {
    app.db.read(|r| require(r.get(FLOWS, id)?, "Automation"))
}

fn cleaned(app: &App, mut new: FlowSettings) -> Result<FlowSettings> {
    new.name = required(&new.name, "Name", 80)?;
    new.start.check()?;
    if let Start::Event { event } = &new.start {
        if !crate::apps::events(&app.config).iter().any(|e| e.0 == event) { return Err(AppError::invalid("There is no such news in this dashboard")) }
    }
    steps::cleaned(&mut new.steps)?;
    if new.on && new.steps.is_empty() { return Err(AppError::invalid("Add a step before you switch it on")) }
    Ok(new)
}

fn create(app: &App, new: FlowSettings) -> Result<Flow> {
    let new = cleaned(app, new)?;
    let token = random_token()?;
    app.db.write(|w| {
        let next = new.start.next(app, now_ms()).filter(|_| new.on);
        let flow = Flow { id: w.next_id(FLOWS)?, name: new.name, on: new.on, start: new.start, steps: new.steps, token, next, problem: String::new() };
        w.put(FLOWS, flow.id, &flow)?;
        Ok(flow)
    })
}

/// Reads, changes and saves a flow in one go, so two people can't undo each other's steps.
fn change(app: &App, id: u64, edit: impl FnOnce(&mut FlowSettings) -> Result<()>) -> Result<Flow> {
    app.db.write(|w| {
        let old: Flow = require(w.get(FLOWS, id)?, "Automation")?;
        let mut new = FlowSettings { name: old.name.clone(), on: old.on, start: old.start.clone(), steps: old.steps.clone() };
        edit(&mut new)?;
        let new = cleaned(app, new)?;
        let keeps_time = new.on && old.on && new.start == old.start;
        let next = if keeps_time { old.next } else { new.start.next(app, now_ms()).filter(|_| new.on) };
        if new.start != old.start { w.delete(SEEN, id)?; }
        // A feed is read soon after it is switched on, to learn what is old.
        let next = if !keeps_time && new.on && matches!(new.start, Start::Feed { .. }) { Some(now_ms()) } else { next };
        let flow = Flow { name: new.name, on: new.on, start: new.start, steps: new.steps, next, ..old };
        w.put(FLOWS, id, &flow)?;
        Ok(flow)
    })
}

fn remove(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(FLOWS, id)? { return Err(AppError::not_found("Automation")) }
        w.delete(SAMPLES, id)?;
        w.delete(SEEN, id)?;
        run::forget_flow(w, id)
    })
}

fn samples(r: &Reader, flow: u64) -> Result<Map<String, Value>> {
    Ok(r.get(SAMPLES, flow)?.unwrap_or_default())
}

fn keep_sample(w: &Writer, flow: u64, name: &str, value: &Value) -> Result<()> {
    let mut all: Map<String, Value> = w.get(SAMPLES, flow)?.unwrap_or_default();
    if all.get(name) == Some(value) { return Ok(()) }
    all.insert(name.to_owned(), value.clone());
    w.put(SAMPLES, flow, &all)
}

/// Starts a run and remembers what started it.
fn begin(app: &App, flow: &Flow, trigger: Value) -> Result<u64> {
    let id = app.db.write(|w| {
        keep_sample(w, flow.id, "trigger", &trigger)?;
        run::begin(w, flow, trigger)
    })?;
    app.apps.flows.wake.notify_one();
    Ok(id)
}

/// "Run now" uses what started it last time, so it can be tried again and again.
fn try_out(app: &App, id: u64) -> Result<u64> {
    let flow = load(app, id)?;
    if flow.steps.is_empty() { return Err(AppError::invalid("Add a step first")) }
    let trigger = app.db.read(|r| samples(r, id))?.remove("trigger").unwrap_or_else(|| json!({ "at": crate::clock::time(&app.config, now_ms()) }));
    begin(app, &flow, trigger)
}

fn again(app: &App, id: u64) -> Result<u64> {
    let (run, trigger) = app.db.read(|r| Ok((run::load(r, id)?, run::trigger_of(r, id)?)))?;
    begin(app, &load(app, run.flow)?, trigger)
}

// ---- Secrets ----

fn secrets(r: &Reader) -> Result<BTreeMap<String, String>> {
    Ok(r.get(SECRETS, ONLY)?.unwrap_or_default())
}

fn save_secret(app: &App, name: &str, value: &str) -> Result<()> {
    let (name, value) = (required(name, "Name", 40)?.to_lowercase(), required(value, "Value", 4000)?);
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { return Err(AppError::invalid("The name can only have letters a to z, digits and _")) }
    // Hiding "a" in the history would hide half of it.
    if value.chars().count() < 4 { return Err(AppError::invalid("A secret needs at least 4 characters")) }
    app.db.write(|w| {
        let mut all: BTreeMap<String, String> = w.get(SECRETS, ONLY)?.unwrap_or_default();
        all.insert(name, value);
        if all.len() > 100 { return Err(AppError::invalid("There are too many secrets")) }
        w.put(SECRETS, ONLY, &all)
    })
}

fn remove_secret(app: &App, name: &str) -> Result<()> {
    app.db.write(|w| {
        let mut all: BTreeMap<String, String> = w.get(SECRETS, ONLY)?.unwrap_or_default();
        if all.remove(name).is_none() { return Err(AppError::not_found("Secret")) }
        w.put(SECRETS, ONLY, &all)
    })
}

// ---- What starts a flow ----

/// Another app of this dashboard has news.
pub fn heard(app: &App, event: &str, text: &str) -> Result<()> {
    if !app.config.apps.flows || event == FAILED { return Ok(()) }
    let flows: Vec<Flow> = app.db.read(|r| r.list(FLOWS))?;
    for flow in flows.iter().filter(|f| f.on && matches!(&f.start, Start::Event { event: e } if e == event)) {
        begin(app, flow, json!({ "event": event, "text": text, "at": crate::clock::time(&app.config, now_ms()) }))?;
    }
    Ok(())
}

/// What was sent, as values: JSON, a form, or plain text.
fn sent_value(headers: &HeaderMap, body: &[u8]) -> Value {
    let kind = headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
    if kind.starts_with("application/x-www-form-urlencoded") {
        return url::form_urlencoded::parse(body).map(|(k, v)| (k.into_owned(), v.into_owned().into())).collect::<Map<_, _>>().into();
    }
    serde_json::from_slice(body).unwrap_or_else(|_| String::from_utf8_lossy(body).into_owned().into())
}

async fn hook(State(app): State<App>, Path(token): Path<String>, Query(query): Query<BTreeMap<String, String>>, headers: HeaderMap, body: Bytes) -> Result<Json<Value>> {
    let flow = app.db.read(|r| r.list::<Flow>(FLOWS))?.into_iter().find(|f| f.start == Start::Web && f.token == token);
    let flow = require(flow, "Address")?;
    let trigger = json!({ "body": sent_value(&headers, &body), "query": query });
    if flow.on {
        begin(&app, &flow, trigger)?;
    } else {
        // Kept as an example, so the steps can be built with real values before it goes live.
        app.db.write(|w| keep_sample(w, flow.id, "trigger", &trigger))?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn read_feed(app: &App, address: &str) -> std::result::Result<Vec<feed::Item>, String> {
    let url = url::Url::parse(address).map_err(|e| e.to_string())?;
    if !app.config.flows.allow_private_addresses && crate::public_web::literal_is_private(&url) { return Err("Addresses inside the own network are not allowed".into()) }
    let mut response = app.apps.flows.http.get(url).timeout(Duration::from_secs(20)).send().await.map_err(|_| "Could not connect")?;
    if !response.status().is_success() { return Err(format!("The website answered {}", response.status().as_u16())) }
    let bytes = read_body(&mut response, 3_000_000).await?;
    feed::read(&String::from_utf8_lossy(&bytes))
}

/// Starts one run for each new item. The first time, it only learns what is there.
async fn look_at_feed(app: &App, flow: &Flow, address: &str) -> Result<()> {
    let items = read_feed(app, address).await;
    app.db.write(|w| {
        let Some(mut now) = w.get::<Flow>(FLOWS, flow.id)?.filter(|f| f.on && f.start == flow.start) else { return Ok(()) };
        now.problem = items.as_ref().err().cloned().unwrap_or_default();
        w.put(FLOWS, now.id, &now)?;
        let Ok(items) = items else { return Ok(()) };
        let before: Option<Vec<String>> = w.get(SEEN, flow.id)?;
        let is_first = before.is_none();
        let mut seen = before.unwrap_or_default();
        let new: Vec<_> = items.iter().filter(|i| !seen.contains(&i.id)).collect();
        if is_first {
            if let Some(item) = items.first() { keep_sample(w, flow.id, "trigger", &item.value())?; }
        } else {
            // The oldest first, the way they appeared.
            for item in new.iter().take(MOST_NEW).rev() {
                keep_sample(w, flow.id, "trigger", &item.value())?;
                run::begin(w, &now, item.value())?;
            }
        }
        seen.extend(new.iter().map(|i| i.id.clone()));
        let extra = seen.len().saturating_sub(MOST_SEEN);
        seen.drain(..extra);
        w.put(SEEN, flow.id, &seen)
    })?;
    app.apps.flows.wake.notify_one();
    Ok(())
}

/// Starts the flows whose time has come. After a pause of the program, each starts once.
pub async fn start_due(app: &App) -> Result<()> {
    let now = now_ms();
    let due: Vec<Flow> = app.db.read(|r| r.list::<Flow>(FLOWS))?.into_iter().filter(|f| f.on && f.next.is_some_and(|at| at <= now)).collect();
    for flow in due {
        app.db.write(|w| {
            let Some(mut flow) = w.get::<Flow>(FLOWS, flow.id)? else { return Ok(()) };
            flow.next = flow.start.next(app, now);
            w.put(FLOWS, flow.id, &flow)
        })?;
        if let Start::Feed { url, .. } = &flow.start {
            let (app, flow, url) = (app.clone(), flow.clone(), url.clone());
            tokio::spawn(async move { if let Err(e) = look_at_feed(&app, &flow, &url).await { eprintln!("reading a feed failed: {}", e.message); } });
        } else {
            let today = Date::at(&app.config, now);
            begin(app, &flow, json!({ "at": crate::clock::time(&app.config, now), "date": today.iso() }))?;
        }
    }
    Ok(())
}

pub async fn run_flows(app: App) {
    if let Err(e) = run::after_restart(&app) { eprintln!("automations could not be tidied: {}", e.message); }
    let slots = run::slots();
    loop {
        let done = async { start_due(&app).await?; run::work_off(&app, &slots).await };
        if let Err(e) = done.await { eprintln!("automations failed: {}", e.message); }
        let _ = tokio::time::timeout(Duration::from_secs(1), app.apps.flows.wake.notified()).await;
    }
}

pub fn forget_old(app: &App) -> Result<()> {
    run::forget_before(app, now_ms().saturating_sub(app.config.flows.keep_days * 86_400_000))
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Flow>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(FLOWS)).map(Json)
}

async fn create_flow(State(app): State<App>, user: User, Json(new): Json<FlowSettings>) -> Result<Json<Flow>> {
    user.need(Role::Editor)?;
    create(&app, new).map(Json)
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Flow>> {
    user.need(Role::Editor)?;
    load(&app, id).map(Json)
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<FlowSettings>) -> Result<Json<Flow>> {
    user.need(Role::Editor)?;
    change(&app, id, |f| { *f = new; Ok(()) }).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn run_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "run": try_out(&app, id)? })))
}

async fn list_runs(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Vec<run::Run>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| run::of_flow(r, id, 200)).map(Json)
}

async fn show_run(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    app.db.read(|r| Ok(Json(json!({ "run": run::load(r, id)?, "steps": run::log(r, id)? }))))
}

async fn stop_run(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    run::stop(&app, id)?;
    Ok(Json(json!({ "stopped": id })))
}

#[derive(Deserialize)]
struct SecretBody { value: String }

async fn put_secret(State(app): State<App>, user: User, Path(name): Path<String>, Json(body): Json<SecretBody>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    save_secret(&app, &name, &body.value)?;
    Ok(Json(json!({ "saved": name })))
}

async fn delete_secret(State(app): State<App>, user: User, Path(name): Path<String>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_secret(&app, &name)?;
    Ok(Json(json!({ "deleted": name })))
}

async fn table_rows(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    app.db.read(|r| Ok(Json(json!({ "table": tables::load(r, id)?, "rows": tables::rows(r, id, 1000)?.into_iter().map(|x| x.1).collect::<Vec<_>>() }))))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/hook/{token}", get(hook).post(hook).put(hook).layer(DefaultBodyLimit::max(MOST_SENT)))
        .route("/api/flows", get(list).post(create_flow))
        .route("/api/flows/{id}", get(show).put(update).delete(delete))
        .route("/api/flows/{id}/run", post(run_now))
        .route("/api/flows/{id}/runs", get(list_runs))
        .route("/api/runs/{id}", get(show_run))
        .route("/api/runs/{id}/stop", post(stop_run))
        .route("/api/flow-secrets/{name}", put(put_secret).delete(delete_secret))
        .route("/api/flow-tables/{id}", get(table_rows))
        .merge(pages::routes())
        .merge(step_pages::routes())
        .merge(tables_pages::routes())
}

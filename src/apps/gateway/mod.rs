//! One key for many paid services, with limits, costs and a list of every call.

mod agents;
mod call;
mod pages;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{random_token, token_key, Role, User};
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, required, text};
use crate::{now_ms, App};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{any, get, post, put};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const SERVICES: &str = "gateway_services";
/// Service -> its secret, apart from the rest so it is never sent to a page by mistake.
const SECRETS: &str = "gateway_secrets";
const KEYS: &str = "gateway_keys";
const CALL_IDS: &str = "gateway_calls";
const CALLS: TableDefinition<u64, &[u8]> = TableDefinition::new("gateway_calls");
/// (day, key, service) -> what was used
const TOTALS: TableDefinition<(&str, u64, u64), &[u8]> = TableDefinition::new("gateway_totals");
/// Days that the totals are kept, so a year can be compared with the one before.
const TOTAL_DAYS: u32 = 800;
/// Costs are whole numbers, in millionths.
const MILLION: f64 = 1e6;
/// The largest request that is passed on.
const MOST_SENT: usize = 10 * 1024 * 1024;

/// How a service wants to get its secret.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Login { Bearer, Header, Query, Basic, None }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSettings {
    pub name: String,
    /// The word in the address, like "weather" in /use/weather.
    pub word: String,
    /// What it is good for. AI assistants read this.
    #[serde(default)]
    pub about: String,
    pub url: String,
    pub login: Login,
    /// The name of the header or of the part of the address, if the secret goes there.
    #[serde(default)]
    pub login_name: String,
    /// Only GET requests.
    #[serde(default)]
    pub only_reads: bool,
    /// The beginnings of the paths that may be used, one per line. Empty allows all.
    #[serde(default)]
    pub paths: String,
    /// Sent with every request, one per line, like "Notion-Version: 2022-06-28".
    #[serde(default)]
    pub headers: String,
    /// The price of one call.
    #[serde(default)]
    pub price: f64,
    /// Answers are used again for so long. 0 is never.
    #[serde(default)]
    pub cache_minutes: u64,
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool { true }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Service { pub id: u64, pub settings: ServiceSettings }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeySettings {
    /// Who or what uses it.
    pub name: String,
    /// The services it may use. Empty is all of them, also later ones.
    #[serde(default)]
    pub services: Vec<u64>,
    /// 0 is no limit, here and below.
    #[serde(default)]
    pub calls_per_minute: u32,
    #[serde(default)]
    pub calls_per_day: u32,
    #[serde(default)]
    pub cost_per_month: f64,
    #[serde(default = "yes")]
    pub on: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Key {
    pub id: u64,
    pub settings: KeySettings,
    /// The first letters, to recognise it.
    pub start: String,
    pub made: u64,
    #[serde(skip_serializing_if = "String::is_empty", default)]
    hash: String,
}

/// What a key used of a service on one day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Total { pub calls: u64, pub failed: u64, pub again: u64, pub cost: u64 }

impl Total {
    fn add(&mut self, other: Total) {
        *self = Total { calls: self.calls + other.calls, failed: self.failed + other.failed, again: self.again + other.again, cost: self.cost + other.cost };
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Call {
    pub at: u64,
    pub key: u64,
    pub key_name: String,
    pub service_name: String,
    pub method: String,
    pub path: String,
    /// 0 if there was no answer.
    pub status: u16,
    pub ms: u64,
    pub bytes: u64,
    pub cost: u64,
    /// The answer was there already.
    pub again: bool,
    pub error: String,
}

pub struct Engine {
    http: reqwest::Client,
    /// Key -> the minute, and the calls in it.
    minutes: Mutex<HashMap<u64, (u64, u32)>>,
    answers: Mutex<call::Answers>,
    /// Keys whose owner was told today that the money is used up.
    told: Mutex<HashSet<(u64, String)>>,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let builder = if config.gateway.allow_private_addresses { crate::web::builder().no_proxy() } else { crate::public_web::public_builder() };
        // A service that sends the request elsewhere would take the secret along.
        let http = builder.redirect(reqwest::redirect::Policy::none()).pool_max_idle_per_host(8).timeout(std::time::Duration::from_secs(120)).build().map_err(|e| format!("cannot start the HTTP client: {e}"))?;
        Ok(Self { http, minutes: Default::default(), answers: Default::default(), told: Default::default() })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(CALLS)?;
    w.0.open_table(TOTALS)?;
    Ok(())
}

fn price(value: f64, label: &str) -> Result<f64> {
    if (0.0..=1_000_000.0).contains(&value) { Ok(value) } else { Err(AppError::invalid(format!("\"{label}\" must be 0 or more"))) }
}

/// "Name: value" on each line.
fn header_lines(text: &str) -> Result<Vec<(axum::http::HeaderName, axum::http::HeaderValue)>> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(|line| {
        let read = line.split_once(':').and_then(|(name, value)| Some((name.trim().parse().ok()?, value.trim().parse().ok()?)));
        read.ok_or_else(|| AppError::invalid(format!("\"{line}\" isn't written like \"Name: value\"")))
    }).collect()
}

impl ServiceSettings {
    fn cleaned(mut self, allow_private: bool) -> Result<Self> {
        self.name = required(&self.name, "Name", 80)?;
        self.word = self.word.trim().to_lowercase();
        if self.word.is_empty() { self.word = self.name.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-"); }
        if self.word.is_empty() || self.word.len() > 40 || !self.word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') { return Err(AppError::invalid("The short name can have 1 to 40 letters from a to z, digits and -")) }
        self.about = text(&self.about, "Good for", 1000)?;
        self.url = self.url.trim().trim_end_matches('/').to_owned();
        check_url(&self.url)?;
        let url = reqwest::Url::parse(&self.url).map_err(AppError::internal)?;
        if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() { return Err(AppError::invalid("Enter the address without ?, # and passwords")) }
        if !allow_private && crate::public_web::literal_is_private(&url) { return Err(AppError::invalid("Private network addresses are not allowed")) }
        self.login_name = text(&self.login_name, "Name of the header or part", 100)?;
        match self.login {
            Login::Header if self.login_name.parse::<axum::http::HeaderName>().is_err() => return Err(AppError::invalid("Enter the name of the header, like X-Api-Key")),
            Login::Query if self.login_name.is_empty() => return Err(AppError::invalid("Enter the name of the part in the address, like api_key")),
            Login::Bearer | Login::Basic | Login::None => self.login_name.clear(),
            _ => {}
        }
        self.paths = text(&self.paths, "Paths", 2000)?.lines().map(|l| l.trim().trim_matches('/')).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        self.headers = text(&self.headers, "Headers", 2000)?;
        header_lines(&self.headers)?;
        self.price = price(self.price, "Price of one call")?;
        if self.cache_minutes > 60 * 24 * 30 { return Err(AppError::invalid("Answers can be used again for 30 days at most")) }
        Ok(self)
    }
}

impl KeySettings {
    fn cleaned(mut self, r: &Writer) -> Result<Self> {
        self.name = required(&self.name, "Name", 80)?;
        self.cost_per_month = price(self.cost_per_month, "Cost per month")?;
        self.services.sort_unstable();
        self.services.dedup();
        for id in &self.services { require(r.get::<Service>(SERVICES, *id)?, "Service")?; }
        Ok(self)
    }

    fn may_use(&self, service: &Service) -> bool {
        self.on && service.settings.on && (self.services.is_empty() || self.services.contains(&service.id))
    }
}

/// Makes or changes a service. No secret keeps the one before.
fn save_service(app: &App, id: Option<u64>, settings: ServiceSettings, secret: &str) -> Result<Service> {
    let settings = settings.cleaned(app.config.gateway.allow_private_addresses)?;
    let secret = secret.trim();
    if secret.len() > 4000 || secret.chars().any(char::is_control) { return Err(AppError::invalid("The secret must be one line")) }
    if settings.login == Login::Basic && !secret.is_empty() && !secret.contains(':') { return Err(AppError::invalid("Write the secret as name:password")) }
    let service = app.db.write(|w| {
        let old = match id { Some(id) => Some(require(w.get::<Service>(SERVICES, id)?, "Service")?), None => None };
        if w.list::<Service>(SERVICES)?.iter().any(|s| s.settings.word == settings.word && Some(s.id) != id) { return Err(AppError::conflict("Another service has this short name")) }
        // Whoever may change the address must not get the secret sent to their own server.
        let moved = old.as_ref().is_some_and(|o| origin(&o.settings.url) != origin(&settings.url));
        if moved && secret.is_empty() && settings.login != Login::None { return Err(AppError::invalid("The address leads to another server now. Enter the secret again")) }
        let id = match id { Some(id) => id, None => w.next_id(SERVICES)? };
        if settings.login == Login::None { w.delete(SECRETS, id)?; }
        else if !secret.is_empty() { w.put(SECRETS, id, &secret)?; }
        else if w.get::<String>(SECRETS, id)?.is_none() { return Err(AppError::invalid("Enter the secret of the service")) }
        let service = Service { id, settings };
        w.put(SERVICES, id, &service)?;
        Ok(service)
    })?;
    app.apps.gateway.answers.lock().unwrap().forget(service.id);
    Ok(service)
}

fn origin(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok().map(|u| u.origin().ascii_serialization())
}

fn remove_service(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(SERVICES, id)? { return Err(AppError::not_found("Service")) }
        w.delete(SECRETS, id)?;
        for mut key in w.list::<Key>(KEYS)?.into_iter().filter(|k| k.settings.services.contains(&id)) {
            key.settings.services.retain(|s| *s != id);
            // An empty list would allow everything.
            if key.settings.services.is_empty() { key.settings.on = false; }
            w.put(KEYS, key.id, &key)?;
        }
        Ok(())
    })
}

/// Makes a key. Its text is given back only here.
fn new_key(app: &App, settings: KeySettings) -> Result<(Key, String)> {
    let secret = format!("key_{}", random_token()?);
    let key = app.db.write(|w| {
        let settings = settings.cleaned(w)?;
        let key = Key { id: w.next_id(KEYS)?, settings, start: secret[..10].to_owned(), made: now_ms(), hash: token_key(&secret) };
        w.put(KEYS, key.id, &key)?;
        Ok(key)
    })?;
    Ok((key, secret))
}

fn change_key(app: &App, id: u64, settings: KeySettings) -> Result<Key> {
    app.db.write(|w| {
        let key = Key { settings: settings.cleaned(w)?, ..require(w.get::<Key>(KEYS, id)?, "Key")? };
        w.put(KEYS, id, &key)?;
        Ok(key)
    })
}

fn remove_key(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| if w.delete(KEYS, id)? { Ok(()) } else { Err(AppError::not_found("Key")) })
}

// ---- What was used ----

/// All totals from this day on: day, key, service and total.
fn totals(r: &Reader, from: &str) -> Result<Vec<(String, u64, u64, Total)>> {
    let table = r.0.open_table(TOTALS)?;
    let rows = table.range((from, 0, 0)..)?;
    rows.map(|row| { let (k, v) = row?; let (day, key, service) = k.value(); Ok((day.to_owned(), key, service, serde_json::from_slice(v.value())?)) }).collect()
}

fn month(config: &Config) -> String {
    Date::today(config).iso()[..8].to_owned() + "01"
}

/// The newest first.
fn last_calls(r: &Reader, most: usize) -> Result<Vec<Call>> {
    let table = r.0.open_table(CALLS)?;
    let rows = table.iter()?.rev().take(most);
    rows.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

pub fn forget_old(app: &App) -> Result<()> {
    let before = now_ms().saturating_sub(app.config.gateway.keep_days * 86_400_000);
    let day = Date::today(&app.config).minus_days(TOTAL_DAYS).iso();
    app.db.write(|w| {
        let mut calls = w.0.open_table(CALLS)?;
        while calls.first()?.map(|(_, v)| serde_json::from_slice::<Call>(v.value())).transpose()?.is_some_and(|c| c.at < before) { calls.pop_first()?; }
        w.0.open_table(TOTALS)?.retain_in(..(day.as_str(), 0, 0), |_, _| false)?;
        Ok(())
    })
}

// ---- API ----

#[derive(Deserialize)]
struct NewService { #[serde(default)] secret: String, settings: ServiceSettings }

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Service>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(SERVICES)).map(Json)
}

async fn create(State(app): State<App>, user: User, Json(new): Json<NewService>) -> Result<Json<Service>> {
    user.need(Role::Admin)?;
    save_service(&app, None, new.settings, &new.secret).map(Json)
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<NewService>) -> Result<Json<Service>> {
    user.need(Role::Admin)?;
    save_service(&app, Some(id), new.settings, &new.secret).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    remove_service(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

/// Without the hash, which is of no use to anyone.
fn shown(key: Key) -> Key { Key { hash: String::new(), ..key } }

async fn keys(State(app): State<App>, user: User) -> Result<Json<Vec<Key>>> {
    user.need(Role::Admin)?;
    app.db.read(|r| r.list::<Key>(KEYS)).map(|all| Json(all.into_iter().map(shown).collect()))
}

async fn create_key(State(app): State<App>, user: User, Json(new): Json<KeySettings>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    let (key, secret) = new_key(&app, new)?;
    Ok(Json(json!({ "key": shown(key), "secret": secret })))
}

async fn update_key(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<KeySettings>) -> Result<Json<Key>> {
    user.need(Role::Admin)?;
    change_key(&app, id, new).map(shown).map(Json)
}

async fn delete_key(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    remove_key(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn usage(State(app): State<App>, user: User) -> Result<Json<Vec<Value>>> {
    user.need(Role::Editor)?;
    let rows = app.db.read(|r| totals(r, &month(&app.config)))?;
    Ok(Json(rows.into_iter().map(|(day, key, service, t)| json!({ "day": day, "key": key, "service": service, "calls": t.calls, "failed": t.failed, "again": t.again, "cost": t.cost as f64 / MILLION })).collect()))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/gateway", get(list).post(create))
        .route("/api/gateway/{id}", put(update).delete(delete))
        .route("/api/gateway-keys", get(keys).post(create_key))
        .route("/api/gateway-keys/{id}", put(update_key).delete(delete_key))
        .route("/api/gateway-usage", get(usage))
        .route("/use", get(call::services))
        .route("/use/{word}", any(call::pass_on))
        .route("/use/{word}/{*path}", any(call::pass_on))
        .route("/mcp", post(agents::hear))
        .layer(DefaultBodyLimit::max(MOST_SENT))
        .merge(pages::routes())
}

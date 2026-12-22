//! Short links: /go/code sends visitors on and counts the click.
//! Only daily totals are kept, never who clicked.

mod chart;
mod pages;
mod qr;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{Role, User};
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, required, text};
use crate::{now_ms, App};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap};
use axum::routing::get;
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use url::Url;

const LINKS: &str = "links";
/// code -> link
const CODES: TableDefinition<&str, u64> = TableDefinition::new("links_codes");
/// (link, kind of count, day, value) -> clicks
const CLICKS: TableDefinition<(u64, u8, &str, &str), u64> = TableDefinition::new("links_clicks");

// Kinds of counts. TOTAL has no day, and TOTAL, DAY and SCAN have no value.
const TOTAL: u8 = 0;
const DAY: u8 = 1;
const FROM: u8 = 2;
const DEVICE: u8 = 3;
const SCAN: u8 = 4;

const DAYS_SHOWN: u32 = 30;
/// Anyone can make up where they came from, so only this many are kept per link and day.
const MOST_SOURCES: usize = 100;
const MOST_WAITING: usize = 5000;
const OTHER: &str = "Other";
/// Leaves out letters and digits that look alike in print.
const CODE_LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: u64,
    pub code: String,
    pub created: u64,
    #[serde(flatten)]
    pub settings: LinkSettings,
}

impl std::ops::Deref for Link {
    type Target = LinkSettings;
    fn deref(&self) -> &LinkSettings {
        &self.settings
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkSettings {
    #[serde(default)]
    pub name: String,
    pub url: String,
    /// The last day the link works.
    #[serde(default)]
    pub until: Option<Date>,
    #[serde(default = "yes")]
    pub active: bool,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub struct NewLink {
    /// Made up when empty.
    #[serde(default)]
    code: String,
    #[serde(flatten)]
    settings: LinkSettings,
}

impl LinkSettings {
    /// `site` is the address of this program, so a link can't lead back to a short link here.
    fn cleaned(mut self, site: &str) -> Result<Self> {
        self.name = text(&self.name, "Name", 100)?;
        self.url = self.url.trim().to_owned();
        check_url(&self.url)?;
        if self.url.to_lowercase().starts_with(&format!("{site}/go/").to_lowercase()) {
            return Err(AppError::invalid("A short link can't lead to another short link"));
        }
        Ok(self)
    }

    fn works_on(&self, day: Date) -> bool {
        self.active && self.until.is_none_or(|last| day <= last)
    }
}

fn clean_code(code: &str) -> Result<String> {
    let code = required(code, "Short name", 50)?.to_lowercase();
    if code.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_') { return Ok(code) }
    Err(AppError::invalid("The short name can only have letters a to z, digits, - and _"))
}

fn random_code() -> Result<String> {
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).map_err(AppError::internal)?;
    // 32 letters divide 256 evenly, so each one is equally likely.
    Ok(bytes.iter().map(|b| char::from(CODE_LETTERS[usize::from(b % 32)])).collect())
}

/// What short links start with: the setting, or the address this page was opened with.
fn site(app: &App, headers: &HeaderMap) -> String {
    if !app.config.links.site.is_empty() {
        return app.config.links.site.clone();
    }
    let scheme = if app.config.server.secure_cookies { "https" } else { "http" };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or(&app.config.server.address);
    format!("{scheme}://{host}")
}

type Counted = (u64, u8, String, String);

/// Clicks wait in memory for a moment, so many visitors at once cause one write.
#[derive(Default)]
pub struct Engine(Mutex<HashMap<Counted, u64>>);

impl Engine {
    fn waiting(&self) -> MutexGuard<'_, HashMap<Counted, u64>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn count(&self, link: u64, day: Date, from: String, device: &str, scanned: bool) {
        let mut waiting = self.waiting();
        let day = day.iso();
        let mut add = |kind: u8, day: &str, value: String| *waiting.entry((link, kind, day.to_owned(), value)).or_default() += 1;
        add(TOTAL, "", String::new());
        add(DAY, &day, String::new());
        add(DEVICE, &day, device.to_owned());
        if scanned {
            add(SCAN, &day, String::new());
        }
        let from = if waiting.len() < MOST_WAITING { from } else { OTHER.to_owned() };
        *waiting.entry((link, FROM, day, from)).or_default() += 1;
    }
}

/// Adds the waiting clicks to the saved ones.
pub fn save_now(app: &App) -> Result<()> {
    let clicks = std::mem::take(&mut *app.apps.links.waiting());
    if clicks.is_empty() {
        return Ok(());
    }
    let saved = app.db.write(|w| {
        let mut links: HashMap<u64, bool> = HashMap::new();
        for link in clicks.keys().map(|c| c.0) {
            links.entry(link).or_insert(w.get::<Link>(LINKS, link)?.is_some());
        }
        let mut table = w.0.open_table(CLICKS)?;
        for ((link, kind, day, value), n) in clicks.iter().filter(|(c, _)| links[&c.0]) {
            let mut value = value.as_str();
            if *kind == FROM && table.get((*link, FROM, day.as_str(), value))?.is_none() {
                let known = table.range((*link, FROM, day.as_str(), "")..=(*link, FROM, day.as_str(), "\u{10ffff}"))?.count();
                value = if known < MOST_SOURCES { value } else { OTHER };
            }
            let key = (*link, *kind, day.as_str(), value);
            let before = table.get(key)?.map_or(0, |v| v.value());
            table.insert(key, before + n)?;
        }
        Ok(())
    });
    if saved.is_err() {
        let mut waiting = app.apps.links.waiting();
        for (click, n) in clicks {
            *waiting.entry(click).or_default() += n;
        }
    }
    saved
}

pub async fn save_clicks(app: App) {
    let mut timer = tokio::time::interval(Duration::from_secs(3));
    loop {
        timer.tick().await;
        if let Err(e) = save_now(&app) {
            eprintln!("saving clicks failed: {}", e.message);
        }
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(CODES)?;
    w.0.open_table(CLICKS)?;
    Ok(())
}

/// Counts per value, biggest first.
type Ranking = Vec<(String, u64)>;

#[derive(Serialize)]
struct Stats {
    /// Since the link was made.
    total: u64,
    /// The rest covers the last 30 days.
    recent: u64,
    scans: u64,
    days: Vec<(Date, u64)>,
    from: Ranking,
    devices: Ranking,
}

fn total(r: &Reader, link: u64) -> Result<u64> {
    Ok(r.0.open_table(CLICKS)?.get((link, TOTAL, "", ""))?.map_or(0, |v| v.value()))
}

fn stats(r: &Reader, link: u64, today: Date) -> Result<Stats> {
    let days: Vec<Date> = (0..DAYS_SHOWN).rev().map(|ago| today.minus_days(ago)).collect();
    let (first, last) = (days[0].iso(), today.iso());
    let table = r.0.open_table(CLICKS)?;
    let read = |kind: u8| -> Result<Vec<(String, String, u64)>> {
        let rows = table.range((link, kind, first.as_str(), "")..=(link, kind, last.as_str(), "\u{10ffff}"))?;
        rows.map(|row| {
            let (key, n) = row?;
            let (_, _, day, value) = key.value();
            Ok((day.to_owned(), value.to_owned(), n.value()))
        }).collect()
    };
    let rank = |kind: u8| -> Result<Ranking> {
        let mut sums: BTreeMap<String, u64> = BTreeMap::new();
        for (_, value, n) in read(kind)? {
            *sums.entry(value).or_default() += n;
        }
        let mut ranking: Ranking = sums.into_iter().collect();
        ranking.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        Ok(ranking)
    };
    let per_day: HashMap<String, u64> = read(DAY)?.into_iter().map(|(day, _, n)| (day, n)).collect();
    Ok(Stats {
        total: total(r, link)?,
        recent: per_day.values().sum(),
        scans: read(SCAN)?.iter().map(|(_, _, n)| n).sum(),
        days: days.into_iter().map(|d| (d, per_day.get(&d.iso()).copied().unwrap_or(0))).collect(),
        from: rank(FROM)?,
        devices: rank(DEVICE)?,
    })
}

#[derive(Serialize)]
struct Item {
    #[serde(flatten)]
    link: Link,
    short: String,
    clicks: u64,
}

fn load_items(app: &App, headers: &HeaderMap) -> Result<Vec<Item>> {
    save_now(app)?;
    let site = site(app, headers);
    app.db.read(|r| {
        let links: Vec<Link> = r.list(LINKS)?;
        links.into_iter().rev().map(|link| Ok(Item { short: format!("{site}/go/{}", link.code), clicks: total(r, link.id)?, link })).collect()
    })
}

fn load(app: &App, id: u64) -> Result<Link> {
    app.db.read(|r| require(r.get(LINKS, id)?, "Link"))
}

async fn list(State(app): State<App>, headers: HeaderMap, _: User) -> Result<Json<Vec<Item>>> {
    load_items(&app, &headers).map(Json)
}

async fn create(State(app): State<App>, headers: HeaderMap, user: User, Json(new): Json<NewLink>) -> Result<Json<Link>> {
    user.need(Role::Editor)?;
    let settings = new.settings.cleaned(&site(&app, &headers))?;
    let own = if new.code.trim().is_empty() { None } else { Some(clean_code(&new.code)?) };
    app.db.write(|w| {
        let mut codes = w.0.open_table(CODES)?;
        let code = match own {
            Some(code) if codes.get(code.as_str())?.is_some() => return Err(AppError::conflict("This short name is already used")),
            Some(code) => code,
            None => loop {
                let code = random_code()?;
                if codes.get(code.as_str())?.is_none() {
                    break code;
                }
            },
        };
        let link = Link { id: w.next_id(LINKS)?, code, created: now_ms(), settings };
        codes.insert(link.code.as_str(), link.id)?;
        w.put(LINKS, link.id, &link)?;
        Ok(Json(link))
    })
}

async fn show(State(app): State<App>, _: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let link = load(&app, id)?;
    save_now(&app)?;
    let stats = app.db.read(|r| stats(r, id, Date::today(&app.config)))?;
    Ok(Json(json!({ "link": link, "stats": stats })))
}

/// The short name never changes, because printed codes would stop working.
async fn update(
    State(app): State<App>, headers: HeaderMap, user: User, Path(id): Path<u64>, Json(settings): Json<LinkSettings>,
) -> Result<Json<Link>> {
    user.need(Role::Editor)?;
    let settings = settings.cleaned(&site(&app, &headers))?;
    app.db.write(|w| {
        let old: Link = require(w.get(LINKS, id)?, "Link")?;
        let link = Link { settings, ..old };
        w.put(LINKS, id, &link)?;
        Ok(Json(link))
    })
}

async fn remove(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let link: Link = require(w.get(LINKS, id)?, "Link")?;
        w.0.open_table(CODES)?.remove(link.code.as_str())?;
        w.0.open_table(CLICKS)?.retain_in((id, 0, "", "")..(id + 1, 0, "", ""), |_, _| false)?;
        w.delete(LINKS, id)?;
        Ok(Json(json!({ "deleted": id })))
    })
}

/// The website a visitor came from, or nothing if the browser doesn't say.
fn source(headers: &HeaderMap) -> String {
    let from = headers.get(header::REFERER).and_then(|v| v.to_str().ok()).and_then(|v| Url::parse(v).ok());
    let host = from.as_ref().and_then(Url::host_str).unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.len() <= 100 { host.to_owned() } else { OTHER.to_owned() }
}

/// The kind of device, or None for programs such as search engines and link previews.
fn device(headers: &HeaderMap) -> Option<&'static str> {
    const PROGRAMS: [&str; 14] = ["bot", "crawl", "spider", "slurp", "preview", "facebookexternalhit", "whatsapp", "curl", "wget",
        "python", "headless", "monitor", "http-client", "okhttp"];
    let name = headers.get(header::USER_AGENT)?.to_str().ok()?.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    match () {
        _ if name.is_empty() || has(&PROGRAMS) => None,
        _ if has(&["ipad", "tablet"]) || (has(&["android"]) && !has(&["mobile"])) => Some("Tablet"),
        _ if has(&["mobi", "iphone", "android"]) => Some("Phone"),
        _ if has(&["windows", "macintosh", "x11", "cros"]) => Some("Computer"),
        _ => Some(OTHER),
    }
}

/// Browsers sometimes load a link before anyone clicks it.
fn is_early(headers: &HeaderMap) -> bool {
    ["sec-purpose", "purpose"].iter().any(|name| headers.get(*name).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("prefetch")))
}

/// Finds where a short link leads today, and counts the visit.
fn follow(app: &App, code: &str, headers: &HeaderMap, scanned: bool, counts: bool) -> Result<Option<String>> {
    let code = code.to_lowercase();
    let link = app.db.read(|r| {
        let id = r.0.open_table(CODES)?.get(code.as_str())?.map(|v| v.value());
        id.map_or(Ok(None), |id| r.get::<Link>(LINKS, id))
    })?;
    let today = Date::today(&app.config);
    let Some(link) = link.filter(|l| l.works_on(today)) else { return Ok(None) };
    if let (true, false, Some(device)) = (counts, is_early(headers), device(headers)) {
        app.apps.links.count(link.id, today, source(headers), device, scanned);
    }
    // Written the way a header needs it, also when the address has letters like ü.
    Ok(Url::parse(&link.url).ok().map(String::from))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/links", get(list).post(create))
        .route("/api/links/{id}", get(show).put(update).delete(remove))
        .merge(pages::routes())
}

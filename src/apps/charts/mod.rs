//! Charts from spreadsheets: upload a file or give a link, and put charts on boards.

mod calc;
mod draw;
mod pages;
mod public;
mod table;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, required, text};
use crate::jobs::Jobs;
use crate::public_web::{literal_is_private, public_client};
use crate::web::read_body;
use crate::{now_ms, App};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use calc::{Answer, Shape, Spec};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use table::{Cells, Kind, Raw};
use url::Url;

const SOURCES: &str = "charts_sources";
const BOARDS: &str = "charts_boards";
/// The table of each source, as it was in the file.
const TABLES: TableDefinition<u64, &[u8]> = TableDefinition::new("charts_tables");

const MOST_BYTES: usize = 20 * 1024 * 1024;
const MOST_CHARTS: usize = 40;
const RETRY_MINUTES: u64 = 15;
/// Tables kept ready in memory, the last used ones.
const MOST_READY: usize = 6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub unit: String,
    /// Chosen by a person, so a new file doesn't change it.
    #[serde(default)]
    chosen: bool,
    #[serde(default)]
    unit_chosen: bool,
}

/// Where numbers come from: a file that someone uploaded, or a link that is read again and again.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Source {
    pub id: u64,
    pub name: String,
    pub link: Option<Link>,
    pub sheet: String,
    /// The name of the last uploaded file.
    pub file: String,
    pub columns: Vec<Column>,
    pub rows: usize,
    /// Goes up whenever the numbers may be different.
    revision: u64,
    pub updated: u64,
    tried: u64,
    /// Why the link couldn't be read the last time. The numbers from before stay.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    pub every_hours: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Board {
    pub id: u64,
    pub name: String,
    pub charts: Vec<Chart>,
    next_chart: u64,
    /// The secret in the address that shows this board without an account.
    pub share: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Chart {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub title: String,
    pub source: u64,
    /// Over the whole width of the page.
    #[serde(default)]
    pub wide: bool,
    #[serde(flatten)]
    pub spec: Spec,
}

/// A table that is ready for calculations.
pub struct Data {
    pub names: Vec<String>,
    pub units: Vec<String>,
    pub cells: Vec<Cells>,
    pub rows: usize,
}

impl Data {
    fn new(raw: Raw, columns: &[Column]) -> Self {
        let rows = raw.rows();
        let of = |name: &str| columns.iter().find(|c| c.name == name);
        let units = raw.names.iter().map(|n| of(n).map_or_else(String::new, |c| c.unit.clone())).collect();
        let cells = raw.names.iter().zip(raw.columns).map(|(name, cells)| table::understand(cells, of(name).map_or(Kind::Text, |c| c.kind))).collect();
        Self { names: raw.names, units, cells, rows }
    }

    pub fn column(&self, name: &str) -> Option<&Cells> {
        self.names.iter().position(|n| n == name).map(|i| &self.cells[i])
    }

    pub fn unit(&self, name: &str) -> String {
        self.names.iter().position(|n| n == name).map_or_else(String::new, |i| self.units[i].clone())
    }
}

/// (source, revision, table)
type Ready = Vec<(u64, u64, Arc<Data>)>;

pub struct Engine {
    /// Can't reach addresses inside the server's own network.
    http: reqwest::Client,
    jobs: Arc<Jobs>,
    /// The last used one comes last.
    ready: Mutex<Ready>,
}

impl Engine {
    pub fn new() -> std::result::Result<Self, String> {
        Ok(Self { http: public_client()?, jobs: Jobs::new(2), ready: Mutex::default() })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(TABLES)?;
    Ok(())
}

/// Slow work, away from the threads that answer other people.
async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(AppError::internal)?
}

// ---- Data ----

/// What the columns are, keeping what people chose for the ones that were there before.
fn describe(raw: &Raw, before: &[Column]) -> Vec<Column> {
    raw.names.iter().zip(&raw.columns).map(|(name, cells)| {
        let (kind, unit) = table::detect(cells);
        let old = before.iter().find(|c| c.name == *name);
        let kind = old.filter(|c| c.chosen).map_or(kind, |c| c.kind);
        let unit = old.filter(|c| c.unit_chosen).map_or(unit, |c| c.unit.clone());
        Column {
            name: name.clone(), kind, unit: if kind.is_number() { unit } else { String::new() },
            chosen: old.is_some_and(|c| c.chosen), unit_chosen: old.is_some_and(|c| c.unit_chosen),
        }
    }).collect()
}

fn save_table(w: &Writer, source: &mut Source, raw: &Raw) -> Result<()> {
    source.columns = describe(raw, &source.columns);
    source.rows = raw.rows();
    source.revision += 1;
    source.updated = now_ms();
    source.error = None;
    let bytes = serde_json::to_vec(raw).map_err(AppError::internal)?;
    w.0.open_table(TABLES)?.insert(source.id, bytes.as_slice())?;
    w.put(SOURCES, source.id, source)
}

fn load_raw(r: &Reader, id: u64) -> Result<Raw> {
    let tables = r.0.open_table(TABLES)?;
    let bytes = require(tables.get(id)?, "Data")?;
    serde_json::from_slice(bytes.value()).map_err(AppError::internal)
}

/// The table of a source, from memory when it was used a moment ago.
fn data_of(app: &App, id: u64) -> Result<(Source, Arc<Data>)> {
    let source: Source = app.db.read(|r| require(r.get(SOURCES, id)?, "Data"))?;
    {
        let mut ready = app.apps.charts.ready.lock().unwrap();
        if let Some(i) = ready.iter().position(|r| (r.0, r.1) == (id, source.revision)) {
            let found = ready.remove(i);
            let data = found.2.clone();
            ready.push(found);
            return Ok((source, data));
        }
    }
    // Both from the same moment, or new columns could meet old cells.
    let (source, raw) = app.db.read(|r| Ok((require(r.get::<Source>(SOURCES, id)?, "Data")?, load_raw(r, id)?)))?;
    let data = Arc::new(Data::new(raw, &source.columns));
    let mut ready = app.apps.charts.ready.lock().unwrap();
    ready.retain(|r| r.0 != id);
    ready.push((id, source.revision, data.clone()));
    if ready.len() > MOST_READY { ready.remove(0); }
    Ok((source, data))
}

/// The address of the table itself, for links that people copy from their browser.
fn direct(link: &str) -> Result<Url> {
    let mut url = Url::parse(link).map_err(|_| AppError::invalid("Enter a full address starting with https://"))?;
    let path = url.path().to_owned();
    match url.host_str().unwrap_or("") {
        "docs.google.com" if path.starts_with("/spreadsheets/d/") => {
            let gid = url.query_pairs().find(|q| q.0 == "gid").map(|q| q.1.into_owned())
                .or_else(|| url.fragment().and_then(|f| f.strip_prefix("gid=")).map(str::to_owned)).filter(|g| g.bytes().all(|b| b.is_ascii_digit()));
            let rest = path.trim_start_matches("/spreadsheets/d/");
            // "Publish to web" makes a longer address, with its own way to get the table.
            let (base, key, value) = match rest.strip_prefix("e/") {
                Some(published) => (format!("/spreadsheets/d/e/{}/pub", published.split('/').next().unwrap_or("")), "output", "csv"),
                None => (format!("/spreadsheets/d/{}/export", rest.split('/').next().unwrap_or("")), "format", "csv"),
            };
            url.set_path(&base);
            url.set_fragment(None);
            url.query_pairs_mut().clear().append_pair(key, value).extend_pairs(gid.map(|g| ("gid", g)));
        }
        "www.dropbox.com" | "dropbox.com" => {
            let kept: Vec<(String, String)> = url.query_pairs().filter(|q| q.0 != "dl").map(|q| (q.0.into_owned(), q.1.into_owned())).collect();
            url.query_pairs_mut().clear().extend_pairs(kept).append_pair("dl", "1");
        }
        _ => {}
    }
    Ok(url)
}

/// Reads a link. The message never contains the address, because it can hold a secret.
async fn fetch(app: &App, link: &str, sheet: &str) -> std::result::Result<Raw, String> {
    let url = direct(link).map_err(|e| e.message)?;
    let http = if app.config.charts.allow_private_addresses { &app.http } else { &app.apps.charts.http };
    if !app.config.charts.allow_private_addresses && literal_is_private(&url) { return Err("Private network addresses are not allowed".into()); }
    let load = async {
        let mut response = http.get(url).send().await.map_err(|_| "Could not connect to the link".to_owned())?;
        match response.status().as_u16() {
            200..=299 => {}
            401 | 403 => return Err("The link is not open for everyone. Change its sharing first".into()),
            404 | 410 => return Err("There is nothing at this link any more".into()),
            status => return Err(format!("The link answered with error {status}")),
        }
        read_body(&mut response, MOST_BYTES + 1).await
    };
    let bytes = tokio::time::timeout(Duration::from_secs(60), load).await.map_err(|_| "No answer within 60 s".to_owned())??;
    let sheet = sheet.to_owned();
    tokio::task::spawn_blocking(move || read_file(&bytes, &sheet)).await.map_err(|_| "This table can't be read".to_owned())?
}

fn read_file(bytes: &[u8], sheet: &str) -> std::result::Result<Raw, String> {
    if bytes.len() > MOST_BYTES { return Err(format!("The file is larger than {} MB", MOST_BYTES / 1024 / 1024)); }
    table::read(bytes, sheet)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct SourceSettings {
    name: String,
    /// Only for data from a link.
    url: String,
    every_hours: u64,
    sheet: String,
    /// The columns to read in another way.
    columns: Vec<ColumnChoice>,
}

#[derive(Debug, Clone, Deserialize)]
struct ColumnChoice {
    name: String,
    kind: Kind,
    /// Like "$" or "kg". Excel files don't say it.
    unit: Option<String>,
}

fn check_link(url: &str, every_hours: u64) -> Result<Link> {
    let url = url.trim().to_owned();
    check_url(&url)?;
    direct(&url)?;
    if !(1..=720).contains(&every_hours) { return Err(AppError::invalid("Read the link again every 1 to 720 hours")); }
    Ok(Link { url, every_hours })
}

fn add_source(app: &App, name: &str, link: Option<Link>, sheet: &str, file: &str, raw: &Raw) -> Result<Source> {
    let name = required(name, "Name", 100)?;
    app.db.write(|w| {
        let now = now_ms();
        let mut source = Source {
            id: w.next_id(SOURCES)?, name, link, sheet: sheet.trim().to_owned(), file: file.chars().take(200).collect(),
            columns: vec![], rows: 0, revision: 0, updated: now, tried: now, error: None,
        };
        save_table(w, &mut source, raw)?;
        Ok(source)
    })
}

async fn add_link(app: &App, settings: SourceSettings) -> Result<Source> {
    let link = check_link(&settings.url, settings.every_hours)?;
    required(&settings.name, "Name", 100)?;
    let raw = fetch(app, &link.url, settings.sheet.trim()).await.map_err(AppError::invalid)?;
    let app = app.clone();
    work(move || add_source(&app, &settings.name, Some(link), &settings.sheet, "", &raw)).await
}

async fn add_file(app: &App, name: String, sheet: String, file: String, bytes: Bytes) -> Result<Source> {
    let app = app.clone();
    work(move || {
        let raw = read_file(&bytes, sheet.trim()).map_err(AppError::invalid)?;
        let name = if name.trim().is_empty() { file.rsplit_once('.').map_or(file.as_str(), |f| f.0).to_owned() } else { name };
        add_source(&app, &name, None, &sheet, &file, &raw)
    }).await
}

/// Puts a newer file in the place of the old one.
async fn replace_file(app: &App, id: u64, file: String, bytes: Bytes) -> Result<Source> {
    let app = app.clone();
    work(move || {
        let source: Source = app.db.read(|r| require(r.get(SOURCES, id)?, "Data"))?;
        if source.link.is_some() { return Err(AppError::conflict("This data comes from a link. Add the file as new data instead")); }
        let raw = read_file(&bytes, &source.sheet).map_err(AppError::invalid)?;
        app.db.write(|w| {
            let mut source: Source = require(w.get(SOURCES, id)?, "Data")?;
            source.file = file.chars().take(200).collect();
            save_table(w, &mut source, &raw)?;
            Ok(source)
        })
    }).await
}

/// Reads the link of a source again. Problems are noted, not returned.
async fn refresh(app: &App, id: u64) -> Result<()> {
    let Some(claim) = app.apps.charts.jobs.claim(id) else { return Err(AppError::conflict("This link is being read right now")) };
    let _turn = claim.turn().await?;
    let source: Source = app.db.read(|r| require(r.get(SOURCES, id)?, "Data"))?;
    let Some(link) = source.link.clone() else { return Err(AppError::conflict("This data doesn't come from a link")) };
    let read = fetch(app, &link.url, &source.sheet).await;
    let app = app.clone();
    work(move || app.db.write(|w| {
        // Removed or pointed somewhere else in the meantime.
        let Some(mut now) = w.get::<Source>(SOURCES, id)? else { return Ok(()) };
        if now.link.as_ref().map(|l| &l.url) != Some(&link.url) || now.sheet != source.sheet { return Ok(()) }
        now.tried = now_ms();
        match read {
            Ok(raw) => save_table(w, &mut now, &raw),
            Err(error) => { now.error = Some(error); w.put(SOURCES, id, &now) }
        }
    })).await
}

fn is_due(source: &Source, now: u64) -> bool {
    let Some(link) = &source.link else { return false };
    let minutes = if source.error.is_some() { RETRY_MINUTES } else { link.every_hours * 60 };
    now.saturating_sub(source.tried) >= minutes * 60_000
}

pub async fn read_links(app: App) {
    let mut ticks = tokio::time::interval(Duration::from_secs(30));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let Ok(sources) = app.db.read(|r| r.list::<Source>(SOURCES)) else { continue }; // already logged
        let now = now_ms();
        for source in sources.into_iter().filter(|s| is_due(s, now)) {
            let app = app.clone();
            tokio::spawn(async move { let _ = refresh(&app, source.id).await; });
        }
    }
}

async fn save_source(app: &App, id: u64, settings: SourceSettings) -> Result<Source> {
    let name = required(&settings.name, "Name", 100)?;
    let sheet = text(&settings.sheet, "Sheet", 100)?;
    let (source, moved) = app.db.write(|w| {
        let mut source: Source = require(w.get(SOURCES, id)?, "Data")?;
        let mut moved = false;
        if let Some(link) = &source.link {
            let new = check_link(&settings.url, settings.every_hours)?;
            moved = new.url != link.url || sheet != source.sheet;
            (source.link, source.sheet) = (Some(new), sheet);
        }
        source.name = name;
        let mut changed = false;
        for choice in &settings.columns {
            let Some(column) = source.columns.iter_mut().find(|c| c.name == choice.name) else { continue };
            if column.kind != choice.kind { (column.kind, column.chosen, changed) = (choice.kind, true, true); }
            if !column.kind.is_number() { column.unit = String::new(); continue }
            let Some(unit) = &choice.unit else { continue };
            let unit = text(unit, "Unit", 12)?;
            if unit != column.unit { (column.unit, column.unit_chosen, changed) = (unit, true, true); }
        }
        if changed { source.revision += 1; }
        w.put(SOURCES, id, &source)?;
        Ok((source, moved))
    })?;
    if moved { refresh(app, id).await?; }
    Ok(source)
}

fn remove_source(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        let users: Vec<String> = w.list::<Board>(BOARDS)?.into_iter().filter(|b| b.charts.iter().any(|c| c.source == id)).map(|b| b.name).collect();
        if !users.is_empty() { return Err(AppError::conflict(format!("Charts on these boards use this data: {}. Remove them first", users.join(", ")))); }
        if !w.delete(SOURCES, id)? { return Err(AppError::not_found("Data")); }
        w.0.open_table(TABLES)?.remove(id)?;
        Ok(())
    })
}

// ---- Boards ----

/// The days that a board shows.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Range {
    /// One of `RANGES`, or empty for everything.
    range: String,
    from: String,
    to: String,
}

const RANGES: [(&str, &str); 7] = [
    ("", "All time"), ("30", "Last 30 days"), ("90", "Last 90 days"), ("month", "This month"), ("last-month", "Last month"), ("year", "This year"), ("last-year", "Last year"),
];

impl Range {
    fn days(&self, today: Date) -> Result<Option<(Date, Date)>> {
        let own = (crate::input::date(&self.from, "From")?, crate::input::date(&self.to, "To")?);
        if own != (None, None) {
            let (first, last) = (own.0.or(Date::parse("1900-01-01")).unwrap_or(today), own.1.unwrap_or(today));
            return if first <= last { Ok(Some((first, last))) } else { Err(AppError::invalid("The first day must be before the last day")) };
        }
        let day = |year: i64, end: &str| Date::parse(&format!("{year:04}-{end}")).unwrap_or(today);
        let year = today.parts().0;
        Ok(match self.range.as_str() {
            "30" => Some((today.minus_days(29), today)),
            "90" => Some((today.minus_days(89), today)),
            "month" => Some((today.month_start(), today)),
            "last-month" => { let last = today.month_start().minus_days(1); Some((last.month_start(), last)) }
            "year" => Some((day(year, "01-01"), today)),
            "last-year" => Some((day(year - 1, "01-01"), day(year - 1, "12-31"))),
            _ => None,
        })
    }
}

/// A chart with its numbers.
struct Shown {
    chart: Chart,
    answer: std::result::Result<Answer, String>,
    /// For a single number: the same number for as many days before.
    before: Option<f64>,
    /// None when the data has no dates, so the chosen days don't change this chart.
    follows_days: bool,
    source: Option<Source>,
}

fn show_chart(app: &App, chart: &Chart, days: Option<(Date, Date)>) -> Shown {
    let today = Date::today(&app.config);
    let (source, data) = match data_of(app, chart.source) {
        Ok(found) => found,
        Err(e) => return Shown { chart: chart.clone(), answer: Err(e.message), before: None, follows_days: false, source: None },
    };
    let follows_days = calc::time_column(&data, &chart.spec).is_some();
    let answer = calc::run(&data, &chart.spec, days, today);
    let before = days.filter(|_| chart.spec.shape == Shape::Number && follows_days).and_then(|(first, last)| {
        let length = u32::try_from(last.days_after(first) + 1).ok()?;
        // Without numbers from back then, "more than before" would mean nothing.
        if calc::first_day(&data, &chart.spec)? > first.minus_days(length) { return None }
        let before = calc::run(&data, &chart.spec, Some((first.minus_days(length), first.minus_days(1))), today).ok()?;
        before.rows.first()?.values[0]
    });
    Shown { chart: chart.clone(), answer, before, follows_days, source: Some(source) }
}

async fn show_board(app: &App, board: &Board, days: Option<(Date, Date)>) -> Result<Vec<Shown>> {
    let (app, charts) = (app.clone(), board.charts.clone());
    work(move || Ok(charts.iter().map(|c| show_chart(&app, c, days)).collect())).await
}

fn change_board<T>(app: &App, id: u64, change: impl FnOnce(&mut Board) -> Result<T>) -> Result<T> {
    app.db.write(|w| {
        let mut board: Board = require(w.get(BOARDS, id)?, "Board")?;
        let done = change(&mut board)?;
        w.put(BOARDS, id, &board)?;
        Ok(done)
    })
}

fn add_board(app: &App, name: &str, charts: Vec<Chart>) -> Result<Board> {
    let name = required(name, "Name", 100)?;
    app.db.write(|w| {
        let mut board = Board { id: w.next_id(BOARDS)?, name, charts, next_chart: 1, share: None };
        for chart in &mut board.charts { chart.id = board.next_chart; board.next_chart += 1; }
        w.put(BOARDS, board.id, &board)?;
        Ok(board)
    })
}

/// A board with first charts, chosen by what the columns look like.
async fn start_board(app: &App, source: u64) -> Result<Board> {
    let app = app.clone();
    work(move || {
        let (source, data) = data_of(&app, source)?;
        let charts = calc::suggest(&data).into_iter().map(|(title, spec)| Chart { wide: spec.shape == Shape::Lines, title, source: source.id, spec, id: 0 }).collect();
        add_board(&app, &source.name, charts)
    }).await
}

/// "Total of Amount by Region"
fn own_title(spec: &Spec) -> String {
    use calc::How;
    let what = match spec.how {
        How::Count => "Number of entries".to_owned(),
        How::Sum => format!("Total of {}", spec.what),
        How::Average => format!("Average {}", spec.what),
        How::Least => format!("Lowest {}", spec.what),
        How::Most => format!("Highest {}", spec.what),
        How::Different => format!("Different {}", spec.what),
    };
    if spec.shape == Shape::Number || spec.by.is_empty() { what } else { format!("{what} by {}", spec.by) }
}

/// Refuses a chart that can't be drawn, so nobody saves an empty one by mistake.
async fn check_chart(app: &App, mut chart: Chart) -> Result<Chart> {
    chart.title = text(&chart.title, "Title", 120)?;
    if chart.title.is_empty() { chart.title = own_title(&chart.spec).chars().take(120).collect(); }
    chart.spec.filters.retain(|f| !f.column.is_empty());
    if chart.spec.filters.len() > 5 || chart.spec.filters.iter().any(|f| f.value.chars().count() > 200) { return Err(AppError::invalid("Use at most 5 filters of 200 characters")); }
    if chart.spec.most > 50 { return Err(AppError::invalid("Show at most 50 bars")); }
    let app = app.clone();
    work(move || match show_chart(&app, &chart, None).answer { Ok(_) => Ok(chart), Err(why) => Err(AppError::invalid(why)) }).await
}

/// `id` 0 adds a new chart.
async fn save_chart(app: &App, board: u64, id: u64, chart: Chart) -> Result<Chart> {
    let mut chart = check_chart(app, chart).await?;
    change_board(app, board, |board| {
        if id == 0 {
            if board.charts.len() >= MOST_CHARTS { return Err(AppError::conflict(format!("A board can have at most {MOST_CHARTS} charts"))); }
            chart.id = board.next_chart;
            board.next_chart += 1;
            board.charts.push(chart.clone());
        } else {
            let old = require(board.charts.iter_mut().find(|c| c.id == id), "Chart")?;
            chart.id = id;
            *old = chart.clone();
        }
        Ok(chart)
    })
}

fn remove_chart(app: &App, board: u64, id: u64) -> Result<()> {
    change_board(app, board, |board| {
        let count = board.charts.len();
        board.charts.retain(|c| c.id != id);
        if board.charts.len() == count { Err(AppError::not_found("Chart")) } else { Ok(()) }
    })
}

fn move_chart(app: &App, board: u64, id: u64, later: bool) -> Result<()> {
    change_board(app, board, |board| {
        let at = require(board.charts.iter().position(|c| c.id == id), "Chart")?;
        let to = if later { at + 1 } else { at.wrapping_sub(1) };
        if to < board.charts.len() { board.charts.swap(at, to); }
        Ok(())
    })
}

/// Makes a new secret address, or stops the old one from working.
fn share(app: &App, id: u64, on: bool) -> Result<Option<String>> {
    let token = if on { Some(random_token()?) } else { None };
    change_board(app, id, |board| { board.share = token.clone(); Ok(token) })
}

// ---- API ----

/// Links can hold secrets, so only people who may change them see them.
fn without_link(mut source: Source, user: &User) -> Source {
    if user.role < Role::Editor { if let Some(link) = &mut source.link { link.url = String::new(); } }
    source
}

async fn api_sources(State(app): State<App>, user: User) -> Result<Json<Vec<Source>>> {
    Ok(Json(app.db.read(|r| r.list::<Source>(SOURCES))?.into_iter().map(|s| without_link(s, &user)).collect()))
}

async fn api_add_link(State(app): State<App>, user: User, Json(body): Json<SourceSettings>) -> Result<Json<Source>> {
    user.need(Role::Editor)?;
    add_link(&app, body).await.map(Json)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FileName {
    name: String,
    sheet: String,
}

/// The file itself is the body, so any script can send it.
async fn api_add_file(State(app): State<App>, user: User, Query(file): Query<FileName>, body: Bytes) -> Result<Json<Source>> {
    user.need(Role::Editor)?;
    add_file(&app, file.name.clone(), file.sheet, file.name, body).await.map(Json)
}

async fn api_replace_file(State(app): State<App>, user: User, Path(id): Path<u64>, body: Bytes) -> Result<Json<Source>> {
    user.need(Role::Editor)?;
    replace_file(&app, id, String::new(), body).await.map(Json)
}

async fn api_save_source(State(app): State<App>, user: User, Path(id): Path<u64>, Json(body): Json<SourceSettings>) -> Result<Json<Source>> {
    user.need(Role::Editor)?;
    save_source(&app, id, body).await.map(Json)
}

async fn api_refresh(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Source>> {
    user.need(Role::Editor)?;
    refresh(&app, id).await?;
    app.db.read(|r| require(r.get(SOURCES, id)?, "Data")).map(Json)
}

async fn api_remove_source(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_source(&app, id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn api_boards(State(app): State<App>, user: User) -> Result<Json<Vec<Board>>> {
    let mut boards: Vec<Board> = app.db.read(|r| r.list(BOARDS))?;
    if user.role < Role::Editor { for board in &mut boards { board.share = None; } }
    Ok(Json(boards))
}

/// The board with all its numbers.
async fn api_board(State(app): State<App>, _: User, Path(id): Path<u64>, Query(range): Query<Range>) -> Result<Json<Value>> {
    let board: Board = app.db.read(|r| require(r.get(BOARDS, id)?, "Board"))?;
    let days = range.days(Date::today(&app.config))?;
    let charts: Vec<Value> = show_board(&app, &board, days).await?.into_iter().map(|s| {
        let mut chart = json!({ "id": s.chart.id, "title": s.chart.title, "before": s.before });
        match s.answer {
            Ok(a) => {
                chart["unit"] = json!(a.unit);
                chart["series"] = json!(a.series);
                chart["rows"] = a.rows.iter().map(|r| json!({ "label": r.label, "values": r.values })).collect();
            }
            Err(why) => chart["error"] = json!(why),
        }
        chart
    }).collect();
    Ok(Json(json!({ "id": board.id, "name": board.name, "charts": charts })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewBoard {
    #[serde(default)]
    name: String,
    /// Starts with charts from this data.
    source: Option<u64>,
}

async fn api_add_board(State(app): State<App>, user: User, Json(body): Json<NewBoard>) -> Result<Json<Board>> {
    user.need(Role::Editor)?;
    match body.source { Some(source) => start_board(&app, source).await, None => add_board(&app, &body.name, vec![]) }.map(Json)
}

async fn api_rename_board(State(app): State<App>, user: User, Path(id): Path<u64>, Json(body): Json<NewBoard>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    rename_board(&app, id, &body.name)?;
    Ok(Json(json!({ "ok": true })))
}

fn rename_board(app: &App, id: u64, name: &str) -> Result<()> {
    let name = required(name, "Name", 100)?;
    change_board(app, id, |board| { board.name = name; Ok(()) })
}

async fn api_remove_board(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_board(&app, id)?;
    Ok(Json(json!({ "ok": true })))
}

fn remove_board(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| if w.delete(BOARDS, id)? { Ok(()) } else { Err(AppError::not_found("Board")) })
}

async fn api_add_chart(State(app): State<App>, user: User, Path(board): Path<u64>, Json(chart): Json<Chart>) -> Result<Json<Chart>> {
    user.need(Role::Editor)?;
    save_chart(&app, board, 0, chart).await.map(Json)
}

async fn api_save_chart(State(app): State<App>, user: User, Path((board, id)): Path<(u64, u64)>, Json(chart): Json<Chart>) -> Result<Json<Chart>> {
    user.need(Role::Editor)?;
    if id == 0 { return Err(AppError::not_found("Chart")); }
    save_chart(&app, board, id, chart).await.map(Json)
}

async fn api_remove_chart(State(app): State<App>, user: User, Path((board, id)): Path<(u64, u64)>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_chart(&app, board, id)?;
    Ok(Json(json!({ "ok": true })))
}

async fn api_share(State(app): State<App>, user: User, Path(id): Path<u64>, Json(on): Json<bool>) -> Result<Json<Option<String>>> {
    user.need(Role::Editor)?;
    share(&app, id, on).map(Json)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/data", get(api_sources).post(api_add_link))
        .route("/api/data/file", post(api_add_file))
        .route("/api/data/{id}", put(api_save_source).delete(api_remove_source))
        .route("/api/data/{id}/file", put(api_replace_file))
        .route("/api/data/{id}/refresh", post(api_refresh))
        .route("/api/boards", get(api_boards).post(api_add_board))
        .route("/api/boards/{id}", get(api_board).put(api_rename_board).delete(api_remove_board))
        .route("/api/boards/{id}/share", put(api_share))
        .route("/api/boards/{id}/charts", post(api_add_chart))
        .route("/api/boards/{id}/charts/{chart}", put(api_save_chart).delete(api_remove_chart))
        .merge(pages::routes())
        .merge(public::routes())
        .layer(DefaultBodyLimit::max(MOST_BYTES + 100_000))
}

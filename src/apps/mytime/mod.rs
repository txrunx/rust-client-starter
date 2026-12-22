//! Where the time at this computer goes: which programs and windows were in front, sorted into projects.
//! Nothing is recorded until an admin switches it on, and only admins see it.

mod draw;
mod look;
mod pages;
mod record;
mod sums;
#[cfg(test)]
mod tests;

pub use pages::MENU;
pub use record::{record, save_now, Engine};

use crate::auth::{Role, User};
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::required;
use crate::{now_ms, App};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;
use sums::{summary, Part, Summary};

const PROJECTS: &str = "mytime_projects";
const ENTRIES: &str = "mytime_entries";
const SETTINGS: &str = "mytime_settings";
/// start -> what was in front. Spans never overlap.
const SPANS: TableDefinition<u64, &[u8]> = TableDefinition::new("mytime_spans");
const COLORS: u8 = 8;
const LONGEST_REPORT: i64 = 92;

/// One window in front, without a break.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub start: u64,
    pub end: u64,
    pub app: String,
    pub title: String,
}

impl Span {
    fn read(start: u64, bytes: &[u8]) -> Result<Self> {
        let (end, app, title) = serde_json::from_slice(bytes)?;
        Ok(Self { start, end, app, title })
    }

    fn bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(self.end, &self.app, &self.title))?)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub on: bool,
    /// Windows with one of these words are kept as "Private", without program and title.
    #[serde(default)]
    pub private: Vec<String>,
}

fn settings(r: &Reader) -> Result<Settings> {
    let private = || ["InPrivate", "Incognito", "Private Browsing"].map(String::from).into();
    Ok(r.get(SETTINGS, 1)?.unwrap_or_else(|| Settings { on: false, private: private() }))
}

fn save_settings(app: &App, mut new: Settings) -> Result<Settings> {
    new.private = cleaned_words(&new.private)?;
    if new.on && !look::WORKS_HERE { return Err(AppError::invalid("Recording only works on Windows. You can still add time by hand")) }
    // What was seen before the pause is kept, and the pause itself isn't counted.
    app.apps.mytime.stop();
    app.db.write(|w| w.put(SETTINGS, 1, &new))?;
    Ok(new)
}

fn cleaned_words(words: &[String]) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for word in words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        let length = word.chars().count();
        if !(2..=100).contains(&length) { return Err(AppError::invalid("Each word needs 2 to 100 characters")) }
        if !out.iter().any(|o| o.to_lowercase() == word.to_lowercase()) { out.push(word.to_owned()); }
    }
    if out.len() > 100 { Err(AppError::invalid("That is more than 100 words")) } else { Ok(out) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub id: u64,
    pub name: String,
    /// 1 to 8, or 0 when all colours are taken.
    pub color: u8,
    /// Time belongs here when the program or title has one of these.
    pub words: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProjectSettings {
    name: String,
    #[serde(default)]
    words: Vec<String>,
}

fn save_project(app: &App, id: Option<u64>, new: &ProjectSettings) -> Result<Project> {
    let (name, words) = (required(&new.name, "Name", 60)?, cleaned_words(&new.words)?);
    app.db.write(|w| {
        let others: Vec<Project> = w.list::<Project>(PROJECTS)?.into_iter().filter(|p| Some(p.id) != id).collect();
        if others.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) {
            return Err(AppError::conflict("There is already a project with this name"));
        }
        for word in &words {
            if let Some(other) = others.iter().find(|p| p.words.iter().any(|o| o.to_lowercase() == word.to_lowercase())) {
                return Err(AppError::conflict(format!("\"{word}\" already belongs to {}", other.name)));
            }
        }
        let (id, color) = match id {
            Some(id) => (id, require(w.get::<Project>(PROJECTS, id)?, "Project")?.color),
            None => (w.next_id(PROJECTS)?, (1..=COLORS).find(|c| others.iter().all(|p| p.color != *c)).unwrap_or(0)),
        };
        let project = Project { id, name, color, words };
        w.put(PROJECTS, id, &project)?;
        Ok(project)
    })
}

fn add_word(app: &App, id: u64, word: &str) -> Result<Project> {
    let word = required(word, "Word", 100)?;
    let old = app.db.read(|r| require(r.get::<Project>(PROJECTS, id)?, "Project"))?;
    let words = old.words.into_iter().chain([word]).collect();
    save_project(app, Some(id), &ProjectSettings { name: old.name, words })
}

fn remove_project(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| if w.delete(PROJECTS, id)? { Ok(()) } else { Err(AppError::not_found("Project")) })
}

/// Time that someone wrote down, like a meeting away from the computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub id: u64,
    pub date: Date,
    /// Like "09:30". The end can be "00:00", the end of the day.
    pub from: String,
    pub to: String,
    pub what: String,
    #[serde(default)]
    pub project: u64,
}

fn minutes(text: &str) -> Option<u64> {
    let (hours, minutes) = text.trim().split_once(':')?;
    // Some browsers add seconds.
    let minutes = minutes.split(':').next()?;
    let number = |s: &str| (s.len() == 2).then(|| s.parse::<u64>().ok())?;
    let (hours, minutes) = (number(hours)?, number(minutes)?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl Entry {
    fn range(&self, app: &App) -> (u64, u64) {
        let day = self.date.start_ms(&app.config);
        let to = minutes(&self.to).filter(|m| *m > 0).unwrap_or(1440);
        (day + minutes(&self.from).unwrap_or(0) * 60_000, day + to * 60_000)
    }
}

fn save_entry(app: &App, id: Option<u64>, mut new: Entry) -> Result<Entry> {
    new.what = required(&new.what, "What you did", 200)?;
    let wrong = || AppError::invalid("Enter both times like 09:30");
    let (from, to) = (minutes(&new.from).ok_or_else(wrong)?, minutes(&new.to).ok_or_else(wrong)?);
    (new.from, new.to) = (format!("{:02}:{:02}", from / 60, from % 60), format!("{:02}:{:02}", to / 60, to % 60));
    let (start, end) = new.range(app);
    if end <= start { return Err(AppError::invalid("The end must be after the start")) }
    if start > now_ms() { return Err(AppError::invalid("This is in the future")) }
    app.db.write(|w| {
        if new.project > 0 { require(w.get::<Project>(PROJECTS, new.project)?, "Project")?; }
        if let Some(id) = id { require(w.get::<Entry>(ENTRIES, id)?, "Entry")?; }
        for other in w.list::<Entry>(ENTRIES)?.iter().filter(|e| Some(e.id) != id) {
            let (from, to) = other.range(app);
            if start < to && from < end {
                return Err(AppError::conflict(format!("You already added \"{}\" from {} to {}", other.what, other.from, other.to)));
            }
        }
        new.id = match id { Some(id) => id, None => w.next_id(ENTRIES)? };
        w.put(ENTRIES, new.id, &new)?;
        Ok(new)
    })
}

fn remove_entry(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| if w.delete(ENTRIES, id)? { Ok(()) } else { Err(AppError::not_found("Entry")) })
}

/// The first and last day of a report.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Days {
    from: Date,
    to: Date,
}

#[derive(Debug, Default, Deserialize)]
struct DaysQuery {
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

impl DaysQuery {
    /// This week unless something else is asked for.
    fn days(&self, app: &App) -> Result<Days> {
        let today = Date::today(&app.config);
        let from = crate::input::date(&self.from, "From")?;
        let to = crate::input::date(&self.to, "To")?.unwrap_or(today);
        let from = from.unwrap_or_else(|| to.minus_days(to.weekday() as u32));
        if to < from { return Err(AppError::invalid("The last day is before the first day")) }
        if to.days_after(from) >= LONGEST_REPORT { return Err(AppError::invalid("Choose at most 3 months")) }
        Ok(Days { from, to })
    }
}

impl Days {
    fn range(self, app: &App) -> (u64, u64) {
        (self.from.start_ms(&app.config), self.to.plus_days(1).start_ms(&app.config))
    }

    fn each(self) -> impl Iterator<Item = Date> {
        (0..=self.to.days_after(self.from) as u32).map(move |n| self.from.plus_days(n))
    }
}

/// All time in these days, recorded and by hand, each part with its project.
fn load(app: &App, days: Days) -> Result<(Vec<Project>, Vec<Part>)> {
    save_now(app)?;
    let (from, to) = days.range(app);
    app.db.read(|r| {
        let projects: Vec<Project> = r.list(PROJECTS)?;
        let entries: Vec<Entry> = r.list(ENTRIES)?;
        let by_hand = entries.into_iter().filter(|e| days.from <= e.date && e.date <= days.to)
            .map(|e| { let (start, end) = e.range(app); (start, end, e) }).collect();
        let table = r.0.open_table(SPANS)?;
        let mut spans = Vec::new();
        // One that began before midnight can reach into the first day.
        let before = table.range(..from)?.next_back();
        for row in before.into_iter().chain(table.range(from..to)?) {
            let (start, bytes) = row?;
            let span = Span::read(start.value(), bytes.value())?;
            let span = Span { start: span.start.max(from), end: span.end.min(to), ..span };
            if span.end > span.start { spans.push(span); }
        }
        let parts = sums::parts(&projects, spans, by_hand);
        Ok((projects, parts))
    })
}

/// Both days, because a missing one must not delete something else.
fn days_to_delete(query: &DaysQuery) -> Result<Days> {
    let (from, to) = (crate::input::date(&query.from, "First day")?, crate::input::date(&query.to, "Last day")?);
    match from.zip(to) {
        Some((from, to)) if from <= to => Ok(Days { from, to }),
        Some(_) => Err(AppError::invalid("The last day is before the first day")),
        None => Err(AppError::invalid("Choose the first and the last day")),
    }
}

fn forget(app: &App, days: Days) -> Result<()> {
    // Or the window that is in front would come back with its next save.
    app.apps.mytime.stop();
    save_now(app)?;
    let (from, to) = days.range(app);
    app.db.write(|w| {
        w.0.open_table(SPANS)?.retain_in(from..to, |_, _| false)?;
        Ok(())
    })
}

/// Runs every hour. Time added by hand is kept.
pub fn forget_old(app: &App) -> Result<()> {
    let first = Date::today(&app.config).minus_days(app.config.mytime.keep_days).start_ms(&app.config);
    app.db.write(|w| {
        w.0.open_table(SPANS)?.retain_in(..first, |_, _| false)?;
        Ok(())
    })
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(SPANS)?;
    Ok(())
}

/// The last part of a title, which often names the website or the folder: "Prices - Harbor Bikes".
fn last_part(title: &str) -> &str {
    [" - ", " – ", " — ", " | ", " · "].iter().filter_map(|s| title.rfind(s).map(|at| at + s.len())).max().map_or(title, |at| &title[at..]).trim()
}

// ---- API ----

async fn read_settings(State(app): State<App>, user: User) -> Result<Json<Settings>> {
    user.need(Role::Admin)?;
    app.db.read(|r| settings(r)).map(Json)
}

async fn change_settings(State(app): State<App>, user: User, Json(new): Json<Settings>) -> Result<Json<Settings>> {
    user.need(Role::Admin)?;
    save_settings(&app, new).map(Json)
}

async fn read_day(State(app): State<App>, user: User, Path(date): Path<Date>) -> Result<Json<Summary>> {
    user.need(Role::Admin)?;
    let (projects, parts) = load(&app, Days { from: date, to: date })?;
    Ok(Json(summary(&projects, &parts)))
}

async fn read_report(State(app): State<App>, user: User, Query(query): Query<DaysQuery>) -> Result<Json<Summary>> {
    user.need(Role::Admin)?;
    let days = query.days(&app)?;
    let (projects, parts) = load(&app, days)?;
    Ok(Json(summary(&projects, &parts)))
}

async fn delete_time(State(app): State<App>, user: User, Query(query): Query<DaysQuery>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    let days = days_to_delete(&query)?;
    forget(&app, days)?;
    Ok(Json(json!({ "deleted": { "from": days.from, "to": days.to } })))
}

async fn list_projects(State(app): State<App>, user: User) -> Result<Json<Vec<Project>>> {
    user.need(Role::Admin)?;
    app.db.read(|r| r.list(PROJECTS)).map(Json)
}

async fn create_project(State(app): State<App>, user: User, Json(new): Json<ProjectSettings>) -> Result<Json<Project>> {
    user.need(Role::Admin)?;
    save_project(&app, None, &new).map(Json)
}

async fn update_project(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<ProjectSettings>) -> Result<Json<Project>> {
    user.need(Role::Admin)?;
    save_project(&app, Some(id), &new).map(Json)
}

async fn delete_project(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    remove_project(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn create_entry(State(app): State<App>, user: User, Json(new): Json<Entry>) -> Result<Json<Entry>> {
    user.need(Role::Admin)?;
    save_entry(&app, None, new).map(Json)
}

async fn update_entry(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Entry>) -> Result<Json<Entry>> {
    user.need(Role::Admin)?;
    save_entry(&app, Some(id), new).map(Json)
}

async fn delete_entry(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Admin)?;
    remove_entry(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/time/recording", get(read_settings).put(change_settings).delete(delete_time))
        .route("/api/time/days/{date}", get(read_day))
        .route("/api/time/report", get(read_report))
        .route("/api/time/projects", get(list_projects).post(create_project))
        .route("/api/time/projects/{id}", put(update_project).delete(delete_project))
        .route("/api/time/entries", post(create_entry))
        .route("/api/time/entries/{id}", put(update_entry).delete(delete_entry))
        .merge(pages::routes())
}

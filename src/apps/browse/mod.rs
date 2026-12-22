//! An AI helper that does tasks in a browser and asks before anything important.

mod chrome;
mod pages;
mod proxy;
mod run;
#[cfg(test)]
mod tests;
mod view;

pub use pages::MENU;

use crate::ai::Ai;
use crate::auth::{Role, User};
use crate::config::Config;
use crate::db::{require, Writer};
use crate::error::{AppError, Result};
use crate::input::{check_url, required, text};
use crate::jobs::Jobs;
use crate::{now_ms, App};
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::TableDefinition;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, Notify};

const TASKS: &str = "browse_tasks";
const RUNS: &str = "browse_runs";
/// (run, step) -> JPEG
const PICTURES: TableDefinition<(u64, u32), &[u8]> = TableDefinition::new("browse_pictures");
/// (run, number) -> a file that was downloaded
const FILES: TableDefinition<(u64, u32), &[u8]> = TableDefinition::new("browse_files");
/// Browsers need much memory.
const AT_ONCE: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A person says yes before something is sent.
    Ask,
    /// Nothing is sent.
    Never,
    /// Forms are sent without asking, but never payments or deletions.
    Free,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSettings {
    pub name: String,
    /// Where it begins.
    pub url: String,
    pub what: String,
    /// More websites that may be opened, like "example.com", or "*" for every website.
    #[serde(default)]
    pub sites: String,
    #[serde(default = "ask")]
    pub sending: Mode,
    #[serde(default = "most_steps")]
    pub most_steps: u32,
    /// Do it again after this many hours, or 0 for never.
    #[serde(default)]
    pub every_hours: u64,
    /// Keep cookies, so a person can sign in once.
    #[serde(default)]
    pub keeps_sign_in: bool,
}

fn ask() -> Mode { Mode::Ask }
fn most_steps() -> u32 { 30 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task { pub id: u64, pub last_begin: u64, pub settings: TaskSettings }

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage { Running, Waiting, Done, NotDone, Failed, Stopped }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step { pub at: u64, pub text: String, pub is_bad: bool, pub has_picture: bool }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asks { pub text: String, pub is_question: bool, pub at: u64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct File { pub name: String, pub size: u64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    pub id: u64,
    pub task: u64,
    pub name: String,
    pub stage: Stage,
    pub began: u64,
    pub finished: u64,
    pub steps: Vec<Step>,
    pub asks: Option<Asks>,
    pub answer: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub files: Vec<File>,
    pub error: String,
    /// US dollars
    pub cost: f64,
}

impl Run {
    fn is_open(&self) -> bool { matches!(self.stage, Stage::Running | Stage::Waiting) }
}

pub struct Engine {
    ai: Ai,
    jobs: Arc<Jobs>,
    stops: Mutex<HashSet<u64>>,
    changed: Notify,
    answers: Mutex<HashMap<u64, oneshot::Sender<String>>>,
}

impl Engine {
    pub fn new(config: &Config) -> Self {
        Self { ai: Ai::new(&config.ai), jobs: Jobs::new(AT_ONCE), stops: Default::default(), changed: Notify::new(), answers: Default::default() }
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(PICTURES)?;
    w.0.open_table(FILES)?;
    Ok(())
}

impl TaskSettings {
    fn cleaned(mut self) -> Result<Self> {
        self.name = required(&self.name, "Name", 80)?;
        self.what = required(&self.what, "Task", 5000)?;
        self.url = self.url.trim().to_owned();
        if !self.url.is_empty() && !self.url.contains("://") { self.url = format!("https://{}", self.url); }
        check_url(&self.url)?;
        let mut sites = Vec::new();
        for site in text(&self.sites, "Other websites", 2000)?.to_lowercase().split([' ', '\n', ',']).map(str::trim).filter(|s| !s.is_empty()) {
            // People paste whole addresses.
            let host = url::Url::parse(&if site.contains("://") { site.to_owned() } else { format!("https://{site}") }).ok().and_then(|u| u.host_str().map(str::to_owned));
            match host { _ if site == "*" => sites.push("*".into()), Some(host) if host.contains('.') && !host.contains('*') => sites.push(host.trim_start_matches("www.").to_owned()), _ => return Err(AppError::invalid(format!("\"{site}\" isn't a website like example.com"))) }
        }
        self.sites = sites.join("\n");
        if !(1..=100).contains(&self.most_steps) { return Err(AppError::invalid("Allow 1 to 100 steps")) }
        if self.every_hours > 24 * 365 { return Err(AppError::invalid("Do it again after a year at most")) }
        Ok(self)
    }

    /// The websites that may be opened.
    fn hosts(&self) -> Vec<String> {
        let first = url::Url::parse(&self.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_lowercase()));
        first.into_iter().chain(self.sites.split_whitespace().map(str::to_owned)).collect()
    }
}

/// Where browsers keep their files while they work.
fn folder_of(app: &App) -> PathBuf {
    let folder = app.config.server.data_file.parent().unwrap_or(std::path::Path::new("")).join("browser");
    // The browser needs a full path, because it starts elsewhere.
    std::path::absolute(&folder).unwrap_or(folder)
}

fn profile_of(app: &App, task: u64) -> PathBuf { folder_of(app).join(format!("task-{task}")) }

fn load(app: &App, id: u64) -> Result<Task> {
    app.db.read(|r| require(r.get(TASKS, id)?, "Task"))
}

fn load_run(app: &App, id: u64) -> Result<Run> {
    app.db.read(|r| require(r.get(RUNS, id)?, "Run"))
}

/// The newest first.
fn runs_of(app: &App, task: u64) -> Result<Vec<Run>> {
    let mut runs: Vec<Run> = app.db.read(|r| r.list(RUNS))?;
    runs.retain(|r| r.task == task);
    runs.reverse();
    Ok(runs)
}

fn create(app: &App, settings: TaskSettings) -> Result<Task> {
    let settings = settings.cleaned()?;
    app.db.write(|w| {
        let task = Task { id: w.next_id(TASKS)?, last_begin: 0, settings };
        w.put(TASKS, task.id, &task)?;
        Ok(task)
    })
}

/// A task that is being done keeps its rules until it ends.
fn free(app: &App, id: u64) -> Result<crate::jobs::Claim> {
    app.apps.browse.jobs.claim(id).ok_or_else(|| AppError::conflict("This task is being done, or its sign-in window is open. Wait or stop it first"))
}

fn change(app: &App, id: u64, settings: TaskSettings) -> Result<Task> {
    let settings = settings.cleaned()?;
    let _claim = free(app, id)?;
    let task = app.db.write(|w| {
        let task = Task { settings, ..require(w.get::<Task>(TASKS, id)?, "Task")? };
        w.put(TASKS, id, &task)?;
        Ok(task)
    })?;
    if !task.settings.keeps_sign_in { let _ = std::fs::remove_dir_all(profile_of(app, id)); }
    Ok(task)
}

fn forget_run(w: &Writer, id: u64) -> Result<()> {
    w.delete(RUNS, id)?;
    w.0.open_table(PICTURES)?.retain_in((id, 0)..=(id, u32::MAX), |_, _| false)?;
    w.0.open_table(FILES)?.retain_in((id, 0)..=(id, u32::MAX), |_, _| false)?;
    Ok(())
}

fn remove(app: &App, id: u64) -> Result<()> {
    let _claim = free(app, id)?;
    let runs = runs_of(app, id)?;
    app.db.write(|w| {
        if !w.delete(TASKS, id)? { return Err(AppError::not_found("Task")) }
        for run in &runs { forget_run(w, run.id)?; }
        Ok(())
    })?;
    let _ = std::fs::remove_dir_all(profile_of(app, id));
    Ok(())
}

fn begin(app: &App, id: u64) -> Result<Run> {
    load(app, id)?;
    let claim = free(app, id)?;
    let (task, run) = app.db.write(|w| {
        let mut task = require(w.get::<Task>(TASKS, id)?, "Task")?;
        task.last_begin = now_ms();
        w.put(TASKS, id, &task)?;
        let run = Run { id: w.next_id(RUNS)?, task: id, name: task.settings.name.clone(), stage: Stage::Running, began: now_ms(), finished: 0, steps: vec![], asks: None, answer: String::new(), columns: vec![], rows: vec![], files: vec![], error: String::new(), cost: 0.0 };
        w.put(RUNS, run.id, &run)?;
        Ok((task, run))
    })?;
    tokio::spawn(run::run(app.clone(), claim, task, run.clone()));
    Ok(run)
}

fn stop(app: &App, id: u64) -> Result<Run> {
    let run = load_run(app, id)?;
    if !run.is_open() { return Err(AppError::conflict("This run has ended already")) }
    app.apps.browse.stops.lock().unwrap().insert(id);
    app.apps.browse.changed.notify_waiters();
    Ok(run)
}

fn answer(app: &App, id: u64, answer: &str) -> Result<()> {
    let run = load_run(app, id)?;
    let none = || AppError::conflict("It isn't waiting for an answer any more");
    let asks = run.asks.ok_or_else(none)?;
    let answer = required(answer, "Answer", 2000)?;
    if !asks.is_question && !["yes", "no"].contains(&answer.as_str()) { return Err(AppError::invalid("Answer yes or no")) }
    let tell = app.apps.browse.answers.lock().unwrap().remove(&id).ok_or_else(none)?;
    tell.send(answer).map_err(|_| none())
}

/// Opens a window on this computer, in which a person signs in for the task.
fn sign_in(app: &App, id: u64) -> Result<()> {
    let task = load(app, id)?;
    if !task.settings.keeps_sign_in { return Err(AppError::conflict("Turn on \"Stay signed in\" for this task first")) }
    if !is_this_computer(app) { return Err(AppError::conflict("This only works when the program runs on your own computer")) }
    let claim = free(app, id)?;
    let browser = chrome::find(&app.config.browse.browser).map_err(AppError::conflict)?;
    let mut window = chrome::window(&browser, &profile_of(app, id), &task.settings.url).map_err(AppError::conflict)?;
    tokio::spawn(async move {
        let _ = window.wait().await;
        drop(claim);
    });
    Ok(())
}

/// Whether only people at this computer can open these pages.
fn is_this_computer(app: &App) -> bool {
    ["127.0.0.1:", "localhost:", "[::1]:"].iter().any(|a| app.config.server.address.starts_with(a)) && app.config.server.site.is_empty()
}

fn after_restart(app: &App) -> Result<()> {
    let folder = folder_of(app);
    app.db.write(|w| {
        for mut run in w.list::<Run>(RUNS)?.into_iter().filter(Run::is_open) {
            let _ = std::fs::remove_dir_all(folder.join(format!("run-{}", run.id)));
            (run.stage, run.asks, run.finished, run.error) = (Stage::Failed, None, now_ms(), "The program was stopped during this run. Start it again".into());
            w.put(RUNS, run.id, &run)?;
        }
        Ok(())
    })
}

/// Begins what is due.
fn start_due(app: &App) -> Result<()> {
    for task in app.db.read(|r| r.list::<Task>(TASKS))? {
        let hours = task.settings.every_hours;
        if hours > 0 && task.last_begin > 0 && now_ms().saturating_sub(task.last_begin) >= hours * 3_600_000 {
            // It may still be busy or wait for an answer.
            if let Err(e) = begin(app, task.id) { if e.status != axum::http::StatusCode::CONFLICT { return Err(e) } }
        }
    }
    Ok(())
}

pub async fn run_helper(app: App) {
    if let Err(e) = after_restart(&app) { eprintln!("runs could not be tidied: {}", e.message); }
    loop {
        if let Err(e) = start_due(&app) { eprintln!("starting a task failed: {}", e.message); }
        tokio::time::sleep(Duration::from_secs(20)).await;
    }
}

pub fn forget_old(app: &App) -> Result<()> {
    let before = now_ms().saturating_sub(app.config.browse.keep_days * 86_400_000);
    app.db.write(|w| {
        for run in w.list::<Run>(RUNS)? { if !run.is_open() && run.finished < before { forget_run(w, run.id)?; } }
        Ok(())
    })
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Task>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(TASKS)).map(Json)
}

async fn create_task(State(app): State<App>, user: User, Json(new): Json<TaskSettings>) -> Result<Json<Task>> {
    user.need(Role::Editor)?;
    create(&app, new).map(Json)
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Task>> {
    user.need(Role::Editor)?;
    load(&app, id).map(Json)
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<TaskSettings>) -> Result<Json<Task>> {
    user.need(Role::Editor)?;
    change(&app, id, new).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn run_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Run>> {
    user.need(Role::Editor)?;
    begin(&app, id).map(Json)
}

async fn show_run(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Run>> {
    user.need(Role::Editor)?;
    load_run(&app, id).map(Json)
}

async fn stop_run(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    stop(&app, id)?;
    Ok(Json(json!({ "stopping": id })))
}

#[derive(Deserialize)]
struct Answer { answer: String }

async fn answer_run(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Answer>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    answer(&app, id, &new.answer)?;
    Ok(Json(json!({ "answered": id })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/browse", get(list).post(create_task))
        .route("/api/browse/{id}", get(show).put(update).delete(delete))
        .route("/api/browse/{id}/run", post(run_now))
        .route("/api/browse-runs/{id}", get(show_run))
        .route("/api/browse-runs/{id}/stop", post(stop_run))
        .route("/api/browse-runs/{id}/answer", post(answer_run))
        .merge(pages::routes())
}

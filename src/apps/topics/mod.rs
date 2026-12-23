//! Watches what people say about a topic, and gives AI assistants a door to read the internet.

mod door;
mod pages;
mod places;
mod read;
mod sum;
#[cfg(test)]
mod tests;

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
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use places::{Found, Turns, Wish, KINDS};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use sum::Summary;

const TOPICS: &str = "topics";
const STATES: &str = "topics_states";
const SUMMARIES: &str = "topics_summaries";
const KEYS: &str = "topics_keys";
/// There is one key for assistants.
const ONLY: u64 = 1;
type Rows = TableDefinition<'static, (u64, &'static str), &'static [u8]>;
/// (topic, key of the address) -> post
const POSTS: Rows = TableDefinition::new("topics_posts");
const DAY: u64 = 86_400_000;
/// Older posts are not looked for, and are forgotten unless they are kept.
const OLDEST_DAYS: u64 = 30;
const MOST_POSTS: usize = 3000;
const AT_ONCE: usize = 3;
/// Searches and pages that are read for people and assistants at the same time.
const ASKED_AT_ONCE: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopicSettings {
    pub name: String,
    /// What to look for, one search per line. All words of a line must stand near each other.
    pub words: String,
    /// Posts with one of these are left out, one per line.
    #[serde(default)]
    pub without: String,
    pub places: Vec<String>,
    /// Sites of Stack Exchange, like "diy bicycles".
    #[serde(default)]
    pub stack: String,
    /// Addresses of feeds, one per line.
    #[serde(default)]
    pub feeds: String,
    /// Look again after so many hours. 0 is never.
    #[serde(default = "every_hours")]
    pub every_hours: u32,
    /// Send an alert when there is something new.
    #[serde(default)]
    pub alert: bool,
    /// Let the AI write a summary every week.
    #[serde(default)]
    pub sum_up: bool,
}

fn every_hours() -> u32 { 24 }

fn lines(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && seen.insert(l.to_lowercase())).map(str::to_owned).collect()
}

fn sites(text: &str) -> Vec<String> {
    text.split([' ', ',', '\n', '\r']).map(|s| s.trim().trim_end_matches(".com").trim_end_matches(".stackexchange").to_lowercase()).filter(|s| !s.is_empty()).collect()
}

impl TopicSettings {
    fn cleaned(mut self) -> Result<Self> {
        self.words = text(&self.words, "Words", 1000)?;
        let words = lines(&self.words);
        if words.is_empty() || words.iter().any(|w| !w.chars().any(char::is_alphanumeric)) { return Err(AppError::invalid("Enter what to look for, like: bike repair")) }
        if words.len() > 8 { return Err(AppError::invalid("Enter 8 searches at most")) }
        self.name = text(&self.name, "Name", 80)?;
        if self.name.is_empty() { self.name = words[0].chars().take(80).collect(); }
        self.without = text(&self.without, "Words to leave out", 1000)?;
        self.places.retain(|p| KINDS.iter().any(|k| k.word == p));
        if self.places.is_empty() { return Err(AppError::invalid("Choose at least one place")) }
        let stack = sites(&text(&self.stack, "Stack Exchange sites", 200)?);
        if stack.len() > 4 || stack.iter().any(|s| !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))) { return Err(AppError::invalid("Enter up to 4 Stack Exchange sites, like: diy bicycles")) }
        self.stack = if stack.is_empty() { "stackoverflow".into() } else { stack.join(" ") };
        self.feeds = text(&self.feeds, "Feeds", 6000)?;
        let feeds = lines(&self.feeds);
        if feeds.len() > 20 { return Err(AppError::invalid("Enter 20 feeds at most")) }
        for feed in &feeds { check_url(feed).map_err(|e| AppError::invalid(format!("{feed}: {}", e.message)))?; }
        if feeds.is_empty() && self.places.iter().any(|p| p == "feeds") { return Err(AppError::invalid("Enter the address of at least one feed, or leave out \"Feeds\"")) }
        if self.every_hours > 24 * 366 { return Err(AppError::invalid("Look again after a year at most")) }
        Ok(self)
    }

    fn wish<'a>(&self, place: &'a str, since: u64) -> Wish<'a> {
        Wish { words: lines(&self.words), without: lines(&self.without), stack: sites(&self.stack), feeds: lines(&self.feeds), since, place }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Topic {
    pub id: u64,
    pub settings: TopicSettings,
    /// Opens the page for everyone who has the link.
    #[serde(default)]
    pub share: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TopicState {
    pub is_running: bool,
    pub started: u64,
    pub checked: u64,
    pub summed: u64,
    pub is_summing: bool,
    /// Place and what went wrong there.
    pub problems: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark { #[default] New, Seen, Kept, Hidden }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Post { pub found: Found, pub mark: Mark }

impl Post {
    fn is_question(&self) -> bool { self.found.place == "stack" || self.found.title.contains(['?', '？']) || self.found.text.contains(['?', '？']) }
}

pub struct Engine { http: reqwest::Client, checks: Arc<Jobs>, sums: Arc<Jobs>, turns: Turns, asked: tokio::sync::Semaphore, ai: Ai }

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let http = if config.topics.allow_private_addresses { open_client() } else { public_client() }?;
        Ok(Self { http, checks: Jobs::new(AT_ONCE), sums: Jobs::new(1), turns: Turns::new(), asked: tokio::sync::Semaphore::new(ASKED_AT_ONCE), ai: Ai::new(&config.ai) })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> { w.0.open_table(POSTS)?; Ok(()) }

fn load(app: &App, id: u64) -> Result<(Topic, TopicState)> {
    app.db.read(|r| Ok((require(r.get(TOPICS, id)?, "Topic")?, r.get(STATES, id)?.unwrap_or_default())))
}

fn save(app: &App, id: Option<u64>, settings: TopicSettings) -> Result<Topic> {
    let settings = settings.cleaned()?;
    app.db.write(|w| {
        let topic = match id {
            Some(id) => Topic { settings, ..require(w.get::<Topic>(TOPICS, id)?, "Topic")? },
            None => Topic { id: w.next_id(TOPICS)?, settings, share: None },
        };
        w.put(TOPICS, topic.id, &topic)?;
        Ok(topic)
    })
}

fn remove(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(TOPICS, id)? { return Err(AppError::not_found("Topic")) }
        w.delete(STATES, id)?;
        w.delete(SUMMARIES, id)?;
        w.0.open_table(POSTS)?.retain_in((id, "")..(id + 1, ""), |_, _| false)?;
        Ok(())
    })
}

fn share(app: &App, id: u64, on: bool) -> Result<Option<String>> {
    let token = if on { Some(random_token()?) } else { None };
    app.db.write(|w| {
        let topic = Topic { share: token.clone(), ..require(w.get::<Topic>(TOPICS, id)?, "Topic")? };
        w.put(TOPICS, id, &topic)
    })?;
    Ok(token)
}

/// The newest first, with the key of each.
fn posts(r: &Reader, id: u64) -> Result<Vec<(String, Post)>> {
    let table = r.0.open_table(POSTS)?;
    let mut all: Vec<(String, Post)> = table.range((id, "")..(id + 1, ""))?.map(|row| { let row = row?; Ok((row.0.value().1.to_owned(), serde_json::from_slice(row.1.value())?)) }).collect::<Result<_>>()?;
    all.sort_by_key(|p| std::cmp::Reverse(p.1.found.at));
    Ok(all)
}

/// Marks one post, or all new ones as seen.
fn mark(app: &App, id: u64, key: Option<&str>, mark: Mark) -> Result<()> {
    app.db.write(|w| {
        let mut table = w.0.open_table(POSTS)?;
        let mut changed = Vec::new();
        for row in table.range((id, "")..(id + 1, ""))? {
            let row = row?;
            let at = row.0.value().1;
            if key.is_some_and(|k| k != at) { continue }
            let mut post: Post = serde_json::from_slice(row.1.value())?;
            if key.is_none() && post.mark != Mark::New { continue }
            post.mark = mark;
            changed.push((at.to_owned(), serde_json::to_vec(&post)?));
        }
        if key.is_some() && changed.is_empty() { return Err(AppError::not_found("Post")) }
        for (at, post) in &changed { table.insert((id, at.as_str()), post.as_slice())?; }
        Ok(())
    })
}

// ---- Looking ----

fn note(app: &App, id: u64, edit: impl FnOnce(&mut TopicState)) -> Result<bool> {
    app.db.write(|w| {
        if w.get::<Topic>(TOPICS, id)?.is_none() { return Ok(false) }
        let mut state: TopicState = w.get(STATES, id)?.unwrap_or_default();
        edit(&mut state);
        w.put(STATES, id, &state)?;
        Ok(true)
    })
}

/// Starts to look for new posts. Does nothing when that is going on.
fn begin(app: &App, topic: Topic) -> bool {
    let Some(claim) = app.apps.topics.checks.claim(topic.id) else { return false };
    tokio::spawn(look(app.clone(), claim, topic));
    true
}

async fn look(app: App, claim: Claim, topic: Topic) {
    if let Err(e) = note(&app, topic.id, |s| (s.is_running, s.started) = (true, now_ms())) { eprintln!("a topic could not be read: {}", e.message); return }
    let Ok(_turn) = claim.turn().await else { return };
    let since = now_ms() - OLDEST_DAYS * DAY;
    let mut asked = tokio::task::JoinSet::new();
    for place in topic.settings.places.clone() {
        let (app, settings) = (app.clone(), topic.settings.clone());
        asked.spawn(async move { let (found, problem) = places::search(&app, &settings.wish(&place, since)).await; (place, found, problem) });
    }
    let (mut all, mut problems) = (Vec::new(), Vec::new());
    while let Some(done) = asked.join_next().await {
        let Ok((place, found, problem)) = done else { problems.push(("Other".to_owned(), "It could not be read".to_owned())); continue };
        all.extend(found);
        if let Some(why) = problem { problems.push((places::name_of(&place).to_owned(), why)); }
    }
    problems.sort();
    if let Err(e) = keep(&app, &topic, all, problems) { eprintln!("posts could not be saved: {}", e.message); }
}

fn keep(app: &App, topic: &Topic, all: Vec<Found>, problems: Vec<(String, String)>) -> Result<()> {
    let (id, now) = (topic.id, now_ms());
    let new = app.db.write(|w| {
        if w.get::<Topic>(TOPICS, id)?.is_none() { return Ok(None) }
        let mut state: TopicState = w.get(STATES, id)?.unwrap_or_default();
        let is_first = state.checked == 0;
        let mut table = w.0.open_table(POSTS)?;
        let mut new = Vec::new();
        for found in all {
            let key = token_key(&found.url);
            let old: Option<Post> = table.get((id, key.as_str()))?.map(|v| serde_json::from_slice(v.value())).transpose()?;
            if old.is_none() { new.push(if found.title.is_empty() { found.text.chars().take(80).collect() } else { found.title.clone() }); }
            let post = Post { found, mark: old.map_or(Mark::New, |o| o.mark) };
            table.insert((id, key.as_str()), serde_json::to_vec(&post)?.as_slice())?;
        }
        // Old ones make room, but never those that somebody keeps.
        let mut ages: Vec<(u64, String, bool)> = table.range((id, "")..(id + 1, ""))?.map(|row| { let row = row?; let p: Post = serde_json::from_slice(row.1.value())?; Ok((p.found.at, row.0.value().1.to_owned(), p.mark == Mark::Kept)) }).collect::<Result<_>>()?;
        ages.sort_by(|a, b| b.0.cmp(&a.0));
        for (n, (at, key, is_kept)) in ages.iter().enumerate() { if !is_kept && (n >= MOST_POSTS || at + OLDEST_DAYS * DAY < now) { table.remove((id, key.as_str()))?; } }
        drop(table);
        (state.is_running, state.checked, state.problems) = (false, now, problems);
        w.put(STATES, id, &state)?;
        // Everything is new the first time.
        Ok(Some(new).filter(|n| !is_first && !n.is_empty()))
    })?;
    if let Some(new) = new.filter(|_| topic.settings.alert) {
        let more = if new.len() > 3 { format!("\nand {} more", new.len() - 3) } else { String::new() };
        crate::alerts::send(app, "topic_found", format!("{}: {} new\n{}{more}", topic.settings.name, new.len(), new.iter().take(3).map(|t| format!("- {t}")).collect::<Vec<_>>().join("\n")));
    }
    Ok(())
}

fn begin_summary(app: &App, topic: Topic) -> Result<bool> {
    let Some(claim) = app.apps.topics.sums.claim(topic.id) else { return Ok(false) };
    note(app, topic.id, |s| (s.is_summing, s.summed) = (true, now_ms()))?;
    tokio::spawn(sum::run(app.clone(), claim, topic));
    Ok(true)
}

fn after_restart(app: &App) -> Result<()> {
    app.db.write(|w| {
        for topic in w.list::<Topic>(TOPICS)? {
            let state: TopicState = w.get(STATES, topic.id)?.unwrap_or_default();
            if state.is_running || state.is_summing { w.put(STATES, topic.id, &TopicState { is_running: false, is_summing: false, ..state })?; }
        }
        Ok(())
    })
}

fn start_due(app: &App) -> Result<()> {
    let now = now_ms();
    let all: Vec<(Topic, TopicState)> = app.db.read(|r| r.list::<Topic>(TOPICS)?.into_iter().map(|t| { let state = r.get(STATES, t.id)?.unwrap_or_default(); Ok((t, state)) }).collect())?;
    for (topic, state) in all {
        // The first look comes before the first summary.
        if topic.settings.sum_up && state.checked > 0 && now.saturating_sub(state.summed) >= 7 * DAY { begin_summary(app, topic.clone())?; }
        if topic.settings.every_hours > 0 && !state.is_running && now.saturating_sub(state.started) >= u64::from(topic.settings.every_hours) * DAY / 24 { begin(app, topic); }
    }
    Ok(())
}

pub async fn run_looks(app: App) {
    if let Err(e) = after_restart(&app) { eprintln!("topics could not be tidied: {}", e.message); }
    loop {
        if let Err(e) = start_due(&app) { eprintln!("looking for topics failed: {}", e.message); }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Value>>> {
    user.need(Role::Viewer)?;
    app.db.read(|r| r.list::<Topic>(TOPICS)?.into_iter().map(|t| { let state = r.get::<TopicState>(STATES, t.id)?.unwrap_or_default(); Ok(json!({ "id": t.id, "settings": t.settings, "state": state })) }).collect()).map(Json)
}

async fn create_topic(State(app): State<App>, user: User, Json(new): Json<TopicSettings>) -> Result<Json<Topic>> {
    user.need(Role::Editor)?;
    let topic = save(&app, None, new)?;
    begin(&app, topic.clone());
    Ok(Json(topic))
}

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Viewer)?;
    let (topic, state) = load(&app, id)?;
    let (posts, summary) = app.db.read(|r| Ok((posts(r, id)?, r.get::<Summary>(SUMMARIES, id)?)))?;
    let posts: Vec<Value> = posts.into_iter().map(|(key, p)| json!({ "key": key, "mark": p.mark, "found": p.found })).collect();
    Ok(Json(json!({ "settings": topic.settings, "state": state, "summary": summary, "posts": posts })))
}

async fn update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<TopicSettings>) -> Result<Json<Topic>> {
    user.need(Role::Editor)?;
    save(&app, Some(id), new).map(Json)
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn look_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "started": begin(&app, load(&app, id)?.0) })))
}

async fn sum_now(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "started": begin_summary(&app, load(&app, id)?.0)? })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/topics", get(list).post(create_topic))
        .route("/api/topics/{id}", get(show).put(update).delete(delete))
        .route("/api/topics/{id}/look", post(look_now))
        .route("/api/topics/{id}/sum", post(sum_now))
        .route("/topics/mcp", post(door::hear))
        .merge(pages::routes())
}

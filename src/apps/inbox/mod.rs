//! A shared inbox: visitors write on a website, and the team answers together.

mod mails;
mod pages;
mod public;
#[cfg(test)]
mod tests;

pub use mails::send_mails;
pub use pages::MENU;

use crate::auth::{editors, is_editor, random_token, Role, User};
use crate::config::Config;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::mail::{clean_email, Mailer};
use crate::{alerts, now_ms, App};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;

const CHANNELS: &str = "inbox_channels";
const TALKS: &str = "inbox_talks";
const ANSWERS: &str = "inbox_answers";
/// The part of the public address -> channel
const CODES: TableDefinition<&str, u64> = TableDefinition::new("inbox_codes");
/// The secret in a visitor's address -> conversation
const TOKENS: TableDefinition<&str, u64> = TableDefinition::new("inbox_tokens");
/// (conversation, message) -> JSON
const MESSAGES: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("inbox_messages");

const LONGEST: usize = 4000;
/// Visitors can write this many messages in a row. Then they have to wait for an answer.
const MOST_IN_A_ROW: u32 = 30;
/// More new conversations than this in one hour is not real people.
const MOST_PER_HOUR: u32 = 200;

pub struct Engine {
    mailer: Option<Mailer>,
    /// The current hour and how many conversations began in it.
    started: Mutex<(u64, u32)>,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        Ok(Self { mailer: if config.apps.inbox { Mailer::new(config)? } else { None }, started: Mutex::default() })
    }
}

/// A place where people can write, such as one website.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Channel {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    code: String,
    name: String,
    /// Shown before the first message, like the opening hours.
    #[serde(default)]
    greeting: String,
    #[serde(default)]
    open: bool,
}

/// A text the team uses often.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    #[serde(default)]
    id: u64,
    name: String,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Talk {
    id: u64,
    channel: u64,
    token: String,
    name: String,
    email: String,
    created: u64,
    updated: u64,
    open: bool,
    owner: Option<u64>,
    /// Since when the visitor waits for an answer.
    waiting: Option<u64>,
    /// How many messages the visitor sent since the last answer.
    in_a_row: u32,
    /// How long the first answer took.
    first_answer_ms: Option<u64>,
    /// The start of the last message, for the list.
    last: String,
    /// The first answer they haven't seen on the page.
    unseen: Option<u64>,
    /// When to email them the answers they haven't seen.
    mail_due: Option<u64>,
    /// Why the last email didn't go out.
    problem: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    Visitor,
    Team,
    /// Only the team sees it.
    Note,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    id: u64,
    at: u64,
    from: Author,
    /// Who in the team wrote it.
    name: String,
    text: String,
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(CODES)?;
    w.0.open_table(TOKENS)?;
    w.0.open_table(MESSAGES)?;
    Ok(())
}

/// Oldest first.
fn messages(r: &Reader, talk: u64) -> Result<Vec<Message>> {
    r.0.open_table(MESSAGES)?.range((talk, 0)..=(talk, u64::MAX))?.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn add_message(w: &Writer, talk: &mut Talk, from: Author, name: &str, text: String) -> Result<u64> {
    let message = Message { id: w.next_id("inbox_messages")?, at: now_ms(), from, name: name.to_owned(), text };
    w.0.open_table(MESSAGES)?.insert((talk.id, message.id), serde_json::to_vec(&message)?.as_slice())?;
    if from != Author::Note {
        talk.updated = message.at;
        talk.last = message.text.chars().take(120).collect();
    }
    Ok(message.id)
}

fn change(app: &App, id: u64, change: impl FnOnce(&Writer, &mut Talk) -> Result<()>) -> Result<Talk> {
    app.db.write(|w| {
        let mut talk: Talk = require(w.get(TALKS, id)?, "Conversation")?;
        change(w, &mut talk)?;
        w.put(TALKS, id, &talk)?;
        Ok(talk)
    })
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Hello {
    name: String,
    email: String,
    text: String,
    /// Only programs that fill in everything use this one.
    website: String,
}

/// A visitor's first message.
fn start(app: &App, channel: &Channel, hello: &Hello) -> Result<Talk> {
    let name = text(&hello.name, "Name", 80)?;
    let email = if hello.email.trim().is_empty() { String::new() } else { clean_email(&hello.email)? };
    let first = required(&hello.text, "Your message", LONGEST)?;
    {
        let hour = now_ms() / 3_600_000;
        let mut started = app.apps.inbox.started.lock().unwrap_or_else(|e| e.into_inner());
        *started = if started.0 == hour { (hour, started.1 + 1) } else { (hour, 1) };
        if started.1 > MOST_PER_HOUR {
            return Err(AppError::invalid("Too many people are writing right now. Please try again in an hour"));
        }
    }
    let token = random_token()?;
    let talk = app.db.write(|w| {
        let now = now_ms();
        let mut talk = Talk {
            id: w.next_id(TALKS)?, channel: channel.id, token, name, email, created: now, updated: now, open: true, owner: None, waiting: Some(now),
            in_a_row: 1, first_answer_ms: None, last: String::new(), unseen: None, mail_due: None, problem: String::new(),
        };
        add_message(w, &mut talk, Author::Visitor, "", first)?;
        w.0.open_table(TOKENS)?.insert(talk.token.as_str(), talk.id)?;
        w.put(TALKS, talk.id, &talk)?;
        Ok(talk)
    })?;
    tell_team(app, &talk);
    Ok(talk)
}

fn tell_team(app: &App, talk: &Talk) {
    let site = &app.config.server.site;
    let link = if site.is_empty() { String::new() } else { format!("\n{site}/inbox/{}", talk.id) };
    alerts::send(app, "new_message", format!("{} wrote: {}{link}", who(talk), talk.last));
}

fn who(talk: &Talk) -> String {
    [&talk.name, &talk.email].into_iter().find(|t| !t.is_empty()).cloned().unwrap_or_else(|| format!("Visitor {}", talk.id))
}

/// A visitor writes again. That opens a closed conversation.
fn write_again(app: &App, id: u64, message: &str) -> Result<()> {
    let message = required(message, "Your message", LONGEST)?;
    let mut is_news = false;
    let talk = change(app, id, |w, talk| {
        // A double click sends the same text twice.
        let is_twice = talk.waiting.is_some() && now_ms() < talk.updated + 10_000 && {
            let table = w.0.open_table(MESSAGES)?;
            let last = table.range((id, 0)..=(id, u64::MAX))?.next_back().transpose()?.map(|(_, v)| serde_json::from_slice::<Message>(v.value())).transpose()?;
            last.is_some_and(|m| m.from == Author::Visitor && m.text == message)
        };
        if is_twice {
            return Ok(());
        }
        if talk.in_a_row >= MOST_IN_A_ROW {
            return Err(AppError::invalid("Please wait for an answer before you write more"));
        }
        is_news = talk.waiting.is_none();
        add_message(w, talk, Author::Visitor, "", message)?;
        talk.in_a_row += 1;
        talk.waiting = talk.waiting.or(Some(talk.updated));
        talk.open = true;
        Ok(())
    })?;
    if is_news {
        tell_team(app, &talk);
    }
    Ok(())
}

#[derive(Deserialize)]
struct Reply {
    text: String,
    #[serde(default)]
    note: bool,
    #[serde(default)]
    close: bool,
}

fn reply(app: &App, user: &User, id: u64, reply: Reply) -> Result<Talk> {
    user.need(Role::Editor)?;
    let message = required(&reply.text, "The message", LONGEST)?;
    let by_mail = mails::is_ready(app);
    change(app, id, |w, talk| {
        if reply.note {
            add_message(w, talk, Author::Note, &user.name, message)?;
            return Ok(());
        }
        let message = add_message(w, talk, Author::Team, &user.name, message)?;
        talk.first_answer_ms = talk.first_answer_ms.or(Some(talk.updated - talk.created));
        talk.owner = talk.owner.or(Some(user.id));
        (talk.waiting, talk.in_a_row) = (None, 0);
        talk.unseen = talk.unseen.or(Some(message));
        if by_mail && !talk.email.is_empty() {
            talk.mail_due = talk.mail_due.or(Some(now_ms() + mails::WAIT_MS));
        }
        if reply.close {
            talk.open = false;
        }
        Ok(())
    })
}

/// The visitor has the page open and sees everything.
fn has_seen(app: &App, talk: &Talk) -> Result<()> {
    if talk.unseen.is_some() {
        change(app, talk.id, |_, talk| { (talk.unseen, talk.mail_due) = (None, None); Ok(()) })?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Settings {
    open: bool,
    owner: Option<u64>,
}

fn set(app: &App, user: &User, id: u64, new: Settings) -> Result<Talk> {
    user.need(Role::Editor)?;
    change(app, id, |w, talk| {
        // Someone who left the team can stay the owner of old conversations.
        if let Some(owner) = new.owner.filter(|o| talk.owner != Some(*o)) {
            if !is_editor(w, owner)? {
                return Err(AppError::invalid("This person can't answer messages"));
            }
        }
        (talk.open, talk.owner) = (new.open, new.owner);
        if !new.open {
            // Closed without an answer: nobody waits any more.
            talk.waiting = None;
        }
        Ok(())
    })
}

fn erase(w: &Writer, talk: &Talk) -> Result<()> {
    w.0.open_table(TOKENS)?.remove(talk.token.as_str())?;
    w.0.open_table(MESSAGES)?.retain_in((talk.id, 0)..=(talk.id, u64::MAX), |_, _| false)?;
    w.delete(TALKS, talk.id)?;
    Ok(())
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| erase(w, &require(w.get(TALKS, id)?, "Conversation")?))
}

/// `id` is 0 for a new channel.
fn save_channel(app: &App, user: &User, id: u64, new: Channel) -> Result<Channel> {
    user.need(Role::Editor)?;
    let (name, greeting) = (required(&new.name, "Name", 80)?, text(&new.greeting, "Greeting", 500)?);
    let code = random_token()?[..12].to_owned();
    app.db.write(|w| {
        let channel = if id == 0 {
            Channel { id: w.next_id(CHANNELS)?, code, name, greeting, open: new.open }
        } else {
            let old: Channel = require(w.get(CHANNELS, id)?, "Channel")?;
            Channel { name, greeting, open: new.open, ..old }
        };
        w.0.open_table(CODES)?.insert(channel.code.as_str(), channel.id)?;
        w.put(CHANNELS, channel.id, &channel)?;
        Ok(channel)
    })
}

/// Deletes a channel and every conversation in it.
fn remove_channel(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let channel: Channel = require(w.get(CHANNELS, id)?, "Channel")?;
        for talk in w.list::<Talk>(TALKS)?.iter().filter(|t| t.channel == id) {
            erase(w, talk)?;
        }
        w.0.open_table(CODES)?.remove(channel.code.as_str())?;
        w.delete(CHANNELS, id)?;
        Ok(())
    })
}

/// `id` is 0 for a new one.
fn save_answer(app: &App, user: &User, id: u64, new: Answer) -> Result<Answer> {
    user.need(Role::Editor)?;
    let mut answer = Answer { id, name: required(&new.name, "Name", 60)?, text: required(&new.text, "Text", LONGEST)? };
    app.db.write(|w| {
        if id == 0 {
            answer.id = w.next_id(ANSWERS)?;
        } else {
            require(w.get::<Answer>(ANSWERS, id)?, "Saved answer")?;
        }
        w.put(ANSWERS, answer.id, &answer)?;
        Ok(answer)
    })
}

fn remove_answer(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| require(w.delete(ANSWERS, id)?.then_some(()), "Saved answer"))
}

async fn api_list(State(app): State<App>, user: User) -> Result<Json<Vec<Talk>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(TALKS)).map(Json)
}

async fn api_show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    app.db.read(|r| Ok(Json(json!({ "talk": require(r.get::<Talk>(TALKS, id)?, "Conversation")?, "messages": messages(r, id)? }))))
}

async fn api_set(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Settings>) -> Result<Json<Talk>> {
    set(&app, &user, id, new).map(Json)
}

async fn api_reply(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Reply>) -> Result<Json<Talk>> {
    reply(&app, &user, id, new).map(Json)
}

async fn api_remove(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn api_channels(State(app): State<App>, user: User) -> Result<Json<Vec<Channel>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(CHANNELS)).map(Json)
}

async fn api_add_channel(State(app): State<App>, user: User, Json(new): Json<Channel>) -> Result<Json<Channel>> {
    save_channel(&app, &user, 0, new).map(Json)
}

async fn api_set_channel(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Channel>) -> Result<Json<Channel>> {
    save_channel(&app, &user, id, new).map(Json)
}

async fn api_remove_channel(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove_channel(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn api_answers(State(app): State<App>, user: User) -> Result<Json<Vec<Answer>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(ANSWERS)).map(Json)
}

async fn api_add_answer(State(app): State<App>, user: User, Json(new): Json<Answer>) -> Result<Json<Answer>> {
    save_answer(&app, &user, 0, new).map(Json)
}

async fn api_set_answer(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Answer>) -> Result<Json<Answer>> {
    save_answer(&app, &user, id, new).map(Json)
}

async fn api_remove_answer(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove_answer(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/inbox", get(api_list))
        .route("/api/inbox/{id}", get(api_show).put(api_set).delete(api_remove))
        .route("/api/inbox/{id}/reply", post(api_reply))
        .route("/api/inbox/channels", get(api_channels).post(api_add_channel))
        .route("/api/inbox/channels/{id}", put(api_set_channel).delete(api_remove_channel))
        .route("/api/inbox/answers", get(api_answers).post(api_add_answer))
        .route("/api/inbox/answers/{id}", put(api_set_answer).delete(api_remove_answer))
        .merge(pages::routes())
        .merge(public::routes())
}

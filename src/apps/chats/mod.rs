//! Chat forms: they ask one thing at a time, and the next question can depend on the answer.

mod pages;
mod public;
mod talk;
#[cfg(test)]
mod tests;

pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::{now_ms, App};
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const FORMS: &str = "chat_forms";
/// The part of the public address -> form
const CODES: TableDefinition<&str, u64> = TableDefinition::new("chat_codes");
/// (form, chat) -> JSON
const CHATS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("chats");
/// The secret in a visitor's address -> (form, chat)
const TOKENS: TableDefinition<&str, (u64, u64)> = TableDefinition::new("chat_tokens");

const MOST_STEPS: usize = 60;
const MOST_OPTIONS: usize = 12;
const MOST_CHATS: usize = 20_000;
/// Chats that nobody finished are deleted after this many days.
const UNFINISHED_DAYS: u64 = 30;

/// Where to go: `None` is the next step, 0 is the end, anything else is a step.
type Goto = Option<u64>;
const END: u64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Only says something and goes on.
    Say,
    Text,
    Email,
    Phone,
    Number,
    Date,
    /// One of the options, as buttons
    Choice,
}

impl Kind {
    const ALL: [(Self, &'static str, &'static str); 7] = [
        (Self::Say, "say", "Just say this, no answer"),
        (Self::Text, "text", "Written answer"),
        (Self::Choice, "choice", "Buttons to choose from"),
        (Self::Email, "email", "Email address"),
        (Self::Phone, "phone", "Phone number"),
        (Self::Number, "number", "Number"),
        (Self::Date, "date", "Date"),
    ];

    fn key(self) -> &'static str {
        Self::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.1)
    }

    fn label(self) -> &'static str {
        Self::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.2)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    text: String,
    /// `None` goes where the step says.
    #[serde(default)]
    goto: Goto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Stays the same when steps are moved. New steps have 0 until they are saved.
    #[serde(default)]
    id: u64,
    /// What the chat says. "{Name}" is replaced by the answer with that label.
    text: String,
    kind: Kind,
    /// A short name for the answer, used in lists and in later texts.
    #[serde(default)]
    label: String,
    #[serde(default)]
    options: Vec<Choice>,
    #[serde(default)]
    goto: Goto,
}

impl Step {
    fn heading(&self) -> &str {
        if self.label.is_empty() { &self.text } else { &self.label }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Form {
    id: u64,
    code: String,
    created: u64,
    open: bool,
    #[serde(flatten)]
    content: Content,
}

/// What people can change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Content {
    title: String,
    /// The last thing the chat says.
    #[serde(default)]
    ending: String,
    #[serde(default)]
    steps: Vec<Step>,
}

/// One message of the chat, with the answer it got.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Line {
    step: u64,
    /// As it was shown, so later changes to the form don't change old chats.
    said: String,
    label: String,
    answer: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Chat {
    id: u64,
    started: u64,
    updated: u64,
    done: bool,
    lines: Vec<Line>,
}

impl Chat {
    fn answers(&self) -> impl DoubleEndedIterator<Item = (&Line, &str)> {
        self.lines.iter().filter_map(|l| l.answer.as_deref().map(|a| (l, a)))
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(CODES)?;
    w.0.open_table(CHATS)?;
    w.0.open_table(TOKENS)?;
    Ok(())
}

fn find(r: &Reader, id: u64) -> Result<Form> {
    require(r.get(FORMS, id)?, "Chat form")
}

fn load(app: &App, id: u64) -> Result<Form> {
    app.db.read(|r| find(r, id))
}

/// Oldest first.
fn load_chats(r: &Reader, form: u64) -> Result<Vec<Chat>> {
    r.0.open_table(CHATS)?.range((form, 0)..=(form, u64::MAX))?.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn clean_step(mut s: Step) -> Result<Step> {
    s.text = required(&s.text, "What the chat says", 500)?;
    s.label = text(&s.label, "Short name", 40)?;
    if s.label.contains(['{', '}']) {
        return Err(AppError::invalid("The short name can't contain { or }"));
    }
    if s.kind == Kind::Say {
        s.label.clear();
    }
    let mut options: Vec<Choice> = Vec::new();
    for option in std::mem::take(&mut s.options) {
        let text = text(&option.text, "A button", 80)?;
        if !text.is_empty() && options.iter().all(|o| o.text != text) {
            options.push(Choice { text, goto: option.goto });
        }
    }
    if s.kind == Kind::Choice {
        if !(1..=MOST_OPTIONS).contains(&options.len()) {
            return Err(AppError::invalid(format!("Enter 1 to {MOST_OPTIONS} different buttons")));
        }
        s.options = options;
    }
    Ok(s)
}

/// Checks everything and gives steps that aren't in `old` a number of their own.
fn clean(w: &Writer, content: Content, old: &[Step]) -> Result<Content> {
    if content.steps.len() > MOST_STEPS {
        return Err(AppError::invalid(format!("A chat can have at most {MOST_STEPS} steps")));
    }
    let mut steps: Vec<Step> = Vec::new();
    // The number a step came with -> the number it has now, so jumps still lead to it.
    let mut numbers: BTreeMap<u64, u64> = [(END, END)].into();
    for s in content.steps {
        let mut s = clean_step(s)?;
        let given = s.id;
        if old.iter().all(|o| o.id != given) || steps.iter().any(|other| other.id == given) {
            s.id = w.next_id("chat_steps")?;
        }
        numbers.entry(given).or_insert(s.id);
        if !s.label.is_empty() && steps.iter().any(|other| other.label == s.label) {
            return Err(AppError::invalid(format!("Two steps have the short name \"{}\"", s.label)));
        }
        steps.push(s);
    }
    // A jump to a step that is gone becomes "next".
    let fix = |goto: &mut Goto| *goto = goto.and_then(|id| numbers.get(&id).copied());
    for s in &mut steps {
        fix(&mut s.goto);
        s.options.iter_mut().for_each(|o| fix(&mut o.goto));
    }
    Ok(Content { title: required(&content.title, "Title", 120)?, ending: text(&content.ending, "Last message", 500)?, steps })
}

fn asks_something(content: &Content) -> Result<()> {
    if content.steps.iter().any(|s| s.kind != Kind::Say) { Ok(()) } else { Err(AppError::conflict("An open chat needs at least one step that asks something")) }
}

fn create(app: &App, user: &User, content: Content) -> Result<Form> {
    user.need(Role::Editor)?;
    let code = random_token()?[..12].to_owned();
    app.db.write(|w| {
        let form = Form { id: w.next_id(FORMS)?, code, created: now_ms(), open: false, content: clean(w, content, &[])? };
        w.0.open_table(CODES)?.insert(form.code.as_str(), form.id)?;
        w.put(FORMS, form.id, &form)?;
        Ok(form)
    })
}

fn copy(app: &App, user: &User, id: u64) -> Result<Form> {
    user.need(Role::Editor)?;
    let mut content = load(app, id)?.content;
    content.title = format!("{} (copy)", content.title.chars().take(110).collect::<String>());
    create(app, user, content)
}

fn change(app: &App, user: &User, id: u64, change: impl FnOnce(&mut Content) -> Result<()>) -> Result<Form> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut form: Form = require(w.get(FORMS, id)?, "Chat form")?;
        let before = form.content.steps.clone();
        change(&mut form.content)?;
        form.content = clean(w, form.content, &before)?;
        if form.open {
            asks_something(&form.content)?;
        }
        w.put(FORMS, id, &form)?;
        Ok(form)
    })
}

fn set_open(app: &App, user: &User, id: u64, open: bool) -> Result<Form> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut form: Form = require(w.get(FORMS, id)?, "Chat form")?;
        asks_something(&form.content)?;
        form.open = open;
        w.put(FORMS, id, &form)?;
        Ok(form)
    })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let form: Form = require(w.get(FORMS, id)?, "Chat form")?;
        w.0.open_table(CODES)?.remove(form.code.as_str())?;
        w.0.open_table(TOKENS)?.retain(|_, (of, _)| of != id)?;
        w.0.open_table(CHATS)?.retain_in((id, 0)..=(id, u64::MAX), |_, _| false)?;
        w.delete(FORMS, id)?;
        Ok(())
    })
}

fn erase_chat(w: &Writer, form: u64, chat: u64) -> Result<bool> {
    w.0.open_table(TOKENS)?.retain(|_, of| of != (form, chat))?;
    let found = w.0.open_table(CHATS)?.remove((form, chat))?.is_some();
    Ok(found)
}

fn remove_chat(app: &App, user: &User, form: u64, chat: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| require(erase_chat(w, form, chat)?.then_some(()), "Chat"))
}

pub fn forget_unfinished(app: &App) -> Result<()> {
    let oldest = now_ms().saturating_sub(UNFINISHED_DAYS * 86_400_000);
    let old: Vec<(u64, u64)> = app.db.read(|r| {
        let mut old = Vec::new();
        for row in r.0.open_table(CHATS)?.iter()? {
            let (key, value) = row?;
            let chat: Chat = serde_json::from_slice(value.value())?;
            if !chat.done && chat.updated < oldest {
                old.push(key.value());
            }
        }
        Ok(old)
    })?;
    if old.is_empty() {
        return Ok(());
    }
    app.db.write(|w| old.into_iter().try_for_each(|(form, chat)| erase_chat(w, form, chat).map(|_| ())))
}

async fn api_list(State(app): State<App>, user: User) -> Result<Json<Vec<Form>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| r.list(FORMS)).map(Json)
}

async fn api_create(State(app): State<App>, user: User, Json(content): Json<Content>) -> Result<Json<Form>> {
    create(&app, &user, content).map(Json)
}

async fn api_show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Form>> {
    user.need(Role::Editor)?;
    load(&app, id).map(Json)
}

async fn api_update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Content>) -> Result<Json<Form>> {
    change(&app, &user, id, |content| { *content = new; Ok(()) }).map(Json)
}

async fn api_remove(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn api_open(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Form>> {
    set_open(&app, &user, id, true).map(Json)
}

async fn api_close(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Form>> {
    set_open(&app, &user, id, false).map(Json)
}

async fn api_answers(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Vec<Chat>>> {
    user.need(Role::Editor)?;
    app.db.read(|r| { find(r, id)?; load_chats(r, id) }).map(Json)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/chats", get(api_list).post(api_create))
        .route("/api/chats/{id}", get(api_show).put(api_update).delete(api_remove))
        .route("/api/chats/{id}/open", post(api_open))
        .route("/api/chats/{id}/close", post(api_close))
        .route("/api/chats/{id}/answers", get(api_answers))
        .merge(pages::routes())
        .merge(public::routes())
}

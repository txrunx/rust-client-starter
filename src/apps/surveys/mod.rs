//! Surveys: questions anyone with the link can answer, and what they said.

mod pages;
mod public;
mod results;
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

const SURVEYS: &str = "surveys";
/// The part of the public address -> survey
const CODES: TableDefinition<&str, u64> = TableDefinition::new("survey_codes");
/// (survey, answer) -> JSON
const ANSWERS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("survey_answers");

const MOST_QUESTIONS: usize = 50;
const MOST_OPTIONS: usize = 20;
const MOST_ANSWERS: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// 1 to 5
    Rating,
    /// 0 to 10, how likely someone is to recommend you
    Recommend,
    /// One of the options
    One,
    /// Any of the options
    Many,
    Text,
}

impl Kind {
    const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Rating, "rating", "Rating from 1 to 5"),
        (Self::Recommend, "recommend", "Would you recommend us, 0 to 10"),
        (Self::One, "one", "Choose one"),
        (Self::Many, "many", "Choose any"),
        (Self::Text, "text", "Written answer"),
    ];

    fn has_options(self) -> bool {
        matches!(self, Self::One | Self::Many)
    }

    fn key(self) -> &'static str {
        Self::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.1)
    }

    fn label(self) -> &'static str {
        Self::ALL.iter().find(|k| k.0 == self).map_or("", |k| k.2)
    }

    /// The numbers someone can choose from.
    fn scale(self) -> std::ops::RangeInclusive<u8> {
        if self == Self::Recommend { 0..=10 } else { 1..=5 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Question {
    /// Stays the same when questions are moved. New questions have 0 until they are saved.
    #[serde(default)]
    id: u64,
    text: String,
    kind: Kind,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    required: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Draft,
    Open,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Survey {
    id: u64,
    code: String,
    created: u64,
    status: Status,
    #[serde(flatten)]
    content: Content,
}

/// What people can change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Content {
    title: String,
    #[serde(default)]
    intro: String,
    #[serde(default)]
    thanks: String,
    #[serde(default)]
    questions: Vec<Question>,
}

/// One answer to one question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Reply {
    Number(u8),
    Picked(Vec<String>),
    Text(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Answer {
    id: u64,
    at: u64,
    /// By question id. Skipped questions are missing.
    replies: BTreeMap<u64, Reply>,
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(CODES)?;
    w.0.open_table(ANSWERS)?;
    Ok(())
}

fn find(r: &Reader, id: u64) -> Result<Survey> {
    require(r.get(SURVEYS, id)?, "Survey")
}

fn load(app: &App, id: u64) -> Result<Survey> {
    app.db.read(|r| find(r, id))
}

/// Oldest first.
fn load_answers(r: &Reader, survey: u64) -> Result<Vec<Answer>> {
    r.0.open_table(ANSWERS)?.range((survey, 0)..=(survey, u64::MAX))?.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

fn count_answers(r: &Reader, survey: u64) -> Result<usize> {
    Ok(r.0.open_table(ANSWERS)?.range((survey, 0)..=(survey, u64::MAX))?.count())
}

fn clean_question(mut q: Question) -> Result<Question> {
    q.text = required(&q.text, "The question", 300)?;
    if !q.kind.has_options() {
        q.options.clear();
        return Ok(q);
    }
    let mut options: Vec<String> = Vec::new();
    for option in &q.options {
        let option = text(option, "An option", 100)?;
        if !option.is_empty() && !options.contains(&option) {
            options.push(option);
        }
    }
    if !(2..=MOST_OPTIONS).contains(&options.len()) {
        return Err(AppError::invalid(format!("Enter 2 to {MOST_OPTIONS} different options, one per line")));
    }
    q.options = options;
    Ok(q)
}

/// Checks everything and gives questions that aren't in `old` a number of their own.
fn clean(w: &Writer, content: Content, old: &[Question]) -> Result<Content> {
    if content.questions.len() > MOST_QUESTIONS {
        return Err(AppError::invalid(format!("A survey can have at most {MOST_QUESTIONS} questions")));
    }
    let mut questions: Vec<Question> = Vec::new();
    for q in content.questions {
        let mut q = clean_question(q)?;
        if old.iter().all(|o| o.id != q.id) || questions.iter().any(|other| other.id == q.id) {
            q.id = w.next_id("survey_questions")?;
        }
        questions.push(q);
    }
    Ok(Content {
        title: required(&content.title, "Title", 120)?,
        intro: text(&content.intro, "Introduction", 1000)?,
        thanks: text(&content.thanks, "Thank-you text", 500)?,
        questions,
    })
}

/// Whether old answers would still mean the same.
fn same_questions(old: &[Question], new: &[Question]) -> bool {
    let fixed = |q: &Question| (q.id, q.kind, q.options.clone());
    old.len() == new.len() && old.iter().all(|q| new.iter().any(|n| fixed(n) == fixed(q)))
}

fn create(app: &App, user: &User, content: Content) -> Result<Survey> {
    user.need(Role::Editor)?;
    let code = random_token()?[..12].to_owned();
    app.db.write(|w| {
        let survey = Survey { id: w.next_id(SURVEYS)?, code, created: now_ms(), status: Status::Draft, content: clean(w, content, &[])? };
        w.0.open_table(CODES)?.insert(survey.code.as_str(), survey.id)?;
        w.put(SURVEYS, survey.id, &survey)?;
        Ok(survey)
    })
}

fn change(app: &App, user: &User, id: u64, change: impl FnOnce(&mut Content) -> Result<()>) -> Result<Survey> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut survey: Survey = require(w.get(SURVEYS, id)?, "Survey")?;
        let before = survey.content.questions.clone();
        change(&mut survey.content)?;
        survey.content = clean(w, survey.content, &before)?;
        let has_answers = w.0.open_table(ANSWERS)?.range((id, 0)..=(id, u64::MAX))?.next().is_some();
        if has_answers && !same_questions(&before, &survey.content.questions) {
            return Err(AppError::conflict("People already answered, so questions can't be added, removed or get other options. You can fix the wording, or make a copy"));
        }
        if survey.status == Status::Open && survey.content.questions.is_empty() {
            return Err(AppError::conflict("An open survey needs at least one question. Close it first"));
        }
        w.put(SURVEYS, id, &survey)?;
        Ok(survey)
    })
}

fn set_status(app: &App, user: &User, id: u64, status: Status) -> Result<Survey> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let mut survey: Survey = require(w.get(SURVEYS, id)?, "Survey")?;
        if survey.content.questions.is_empty() {
            return Err(AppError::invalid("Add a question first"));
        }
        survey.status = if status == Status::Open { Status::Open } else { Status::Closed };
        w.put(SURVEYS, id, &survey)?;
        Ok(survey)
    })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let survey: Survey = require(w.get(SURVEYS, id)?, "Survey")?;
        w.0.open_table(CODES)?.remove(survey.code.as_str())?;
        w.0.open_table(ANSWERS)?.retain_in((id, 0)..=(id, u64::MAX), |_, _| false)?;
        w.delete(SURVEYS, id)?;
        Ok(())
    })
}

fn remove_answer(app: &App, user: &User, survey: u64, answer: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let found = w.0.open_table(ANSWERS)?.remove((survey, answer))?.is_some();
        require(found.then_some(()), "Answer")
    })
}

async fn api_list(State(app): State<App>, _: User) -> Result<Json<Vec<Survey>>> {
    app.db.read(|r| r.list(SURVEYS)).map(Json)
}

async fn api_create(State(app): State<App>, user: User, Json(content): Json<Content>) -> Result<Json<Survey>> {
    create(&app, &user, content).map(Json)
}

async fn api_show(State(app): State<App>, _: User, Path(id): Path<u64>) -> Result<Json<Survey>> {
    load(&app, id).map(Json)
}

async fn api_update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(new): Json<Content>) -> Result<Json<Survey>> {
    change(&app, &user, id, |content| { *content = new; Ok(()) }).map(Json)
}

async fn api_remove(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn api_open(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Survey>> {
    set_status(&app, &user, id, Status::Open).map(Json)
}

async fn api_close(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Survey>> {
    set_status(&app, &user, id, Status::Closed).map(Json)
}

async fn api_answers(State(app): State<App>, _: User, Path(id): Path<u64>) -> Result<Json<Vec<Answer>>> {
    app.db.read(|r| { find(r, id)?; load_answers(r, id) }).map(Json)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/surveys", get(api_list).post(api_create))
        .route("/api/surveys/{id}", get(api_show).put(api_update).delete(api_remove))
        .route("/api/surveys/{id}/open", post(api_open))
        .route("/api/surveys/{id}/close", post(api_close))
        .route("/api/surveys/{id}/answers", get(api_answers))
        .merge(pages::routes())
        .merge(public::routes())
}

//! Document signing: send a PDF to people, collect their signatures, keep the proof.

mod mails;
mod pages;
mod public;
mod seal;
#[cfg(test)]
mod tests;

pub use mails::send_mails;
pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::config::Config;
use crate::db::{require, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::mail::{clean_email, Mailer};
use crate::paper::unsupported;
use crate::{alerts, now_ms, App};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const DOCS: &str = "sign_docs";
/// (document, which file) -> PDF
const FILES: TableDefinition<(u64, u8), &[u8]> = TableDefinition::new("sign_files");
/// The secret in a person's link -> (document, place in the list of people)
const TOKENS: TableDefinition<&str, (u64, u64)> = TableDefinition::new("sign_tokens");

const ORIGINAL: u8 = 0;
const SIGNED: u8 = 1;
const MOST_BYTES: usize = 20 * 1024 * 1024;
const MOST_PEOPLE: usize = 10;

pub struct Engine {
    mailer: Option<Mailer>,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        Ok(Self { mailer: if config.apps.signing { Mailer::new(config)? } else { None } })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Draft,
    Waiting,
    /// Everyone signed.
    Done,
    Declined,
    Cancelled,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Person {
    name: String,
    email: String,
    /// The secret in their link. Empty in a draft.
    #[serde(default)]
    token: String,
    /// When it became their turn.
    #[serde(default)]
    asked: Option<u64>,
    /// When the email with the link went out.
    #[serde(default)]
    mailed: Option<u64>,
    /// Why the last email didn't go out.
    #[serde(default)]
    problem: String,
    #[serde(default)]
    opened: Option<u64>,
    #[serde(default)]
    signed: Option<u64>,
    /// Their name as they typed it.
    #[serde(default)]
    signature: String,
    #[serde(default)]
    declined: Option<u64>,
    #[serde(default)]
    reason: String,
}

/// What can be changed until it is sent.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Details {
    title: String,
    /// Shown to the people who sign.
    #[serde(default)]
    message: String,
    /// One after the other, instead of all at once.
    #[serde(default)]
    in_order: bool,
    #[serde(default)]
    people: Vec<Person>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    id: u64,
    created: u64,
    /// The name of the uploaded file.
    file: String,
    pages: u32,
    /// SHA-256 of the uploaded file
    fingerprint: String,
    stage: Stage,
    /// Links go out by email. Otherwise people here pass them on.
    by_mail: bool,
    sent: Option<u64>,
    finished: Option<u64>,
    /// SHA-256 of the signed file
    signed_fingerprint: Option<String>,
    #[serde(flatten)]
    details: Details,
}

impl Doc {
    fn signed_count(&self) -> usize {
        self.details.people.iter().filter(|p| p.signed.is_some()).count()
    }

    fn is_turn_of(&self, at: usize) -> bool {
        let people = &self.details.people;
        self.stage == Stage::Waiting && people.get(at).is_some_and(|p| p.signed.is_none())
            && (!self.details.in_order || people[..at].iter().all(|p| p.signed.is_some()))
    }

    /// With email on, nobody here needs to see the links, so nobody can sign for others.
    fn without_secrets(mut self) -> Self {
        if self.by_mail {
            self.details.people.iter_mut().for_each(|p| p.token.clear());
        }
        self
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(FILES)?;
    w.0.open_table(TOKENS)?;
    Ok(())
}

fn load(app: &App, user: &User, id: u64) -> Result<Doc> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get(DOCS, id)?, "Document"))
}

fn file(app: &App, id: u64, which: u8) -> Result<Vec<u8>> {
    app.db.read(|r| require(r.0.open_table(FILES)?.get((id, which))?.map(|v| v.value().to_vec()), "File"))
}

fn fingerprint(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Reading and writing PDFs takes a while, so it gets its own thread. It also survives files that crash the reader.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| Err(AppError::invalid("This PDF can't be used. Print it to a new PDF and try that one")))
}

/// One line, that the signature page can show.
fn line(value: &str, label: &str, max: usize) -> Result<String> {
    let value = required(value, label, max)?.split_whitespace().collect::<Vec<_>>().join(" ");
    let missing = unsupported(&[&value]);
    if missing.is_empty() { Ok(value) } else { Err(AppError::invalid(format!("{label}: the signature page can't show these letters: {missing}"))) }
}

fn clean(details: Details) -> Result<Details> {
    let mut people: Vec<Person> = Vec::new();
    for p in details.people {
        if p.name.trim().is_empty() && p.email.trim().is_empty() {
            continue;
        }
        let person = Person { name: line(&p.name, "Name", 100)?, email: clean_email(&p.email)?, ..Person::default() };
        if people.iter().any(|other| other.email == person.email) {
            return Err(AppError::invalid(format!("{} is in the list twice", person.email)));
        }
        people.push(person);
    }
    if people.len() > MOST_PEOPLE {
        return Err(AppError::invalid(format!("At most {MOST_PEOPLE} people can sign a document")));
    }
    Ok(Details { title: line(&details.title, "Title", 120)?, message: text(&details.message, "Message", 1000)?, in_order: details.in_order, people })
}

async fn create(app: &App, user: &User, title: &str, file: &str, bytes: Vec<u8>) -> Result<Doc> {
    user.need(Role::Editor)?;
    let file: String = file.rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control() && unsupported(&[&c.to_string()]).is_empty()).take(100).collect();
    let title = if title.trim().is_empty() { file.strip_suffix(".pdf").unwrap_or(&file).replace('_', " ") } else { title.to_owned() };
    let details = clean(Details { title, ..Details::default() })?;
    let inner = app.clone();
    apart(move || {
        let mut doc = Doc {
            id: 0, created: now_ms(), file: if file.is_empty() { "document.pdf".into() } else { file }, pages: 0, fingerprint: fingerprint(&bytes),
            stage: Stage::Draft, by_mail: false, sent: None, finished: None, signed_fingerprint: None, details,
        };
        doc.pages = seal::check(&inner.config, &doc, &bytes)?;
        inner.db.write(|w| {
            doc.id = w.next_id(DOCS)?;
            w.0.open_table(FILES)?.insert((doc.id, ORIGINAL), bytes.as_slice())?;
            w.put(DOCS, doc.id, &doc)?;
            Ok(doc)
        })
    }).await
}

/// Reads a document, changes it and saves it, all in one step.
fn change(app: &App, id: u64, change: impl FnOnce(&Writer, &mut Doc) -> Result<()>) -> Result<Doc> {
    app.db.write(|w| {
        let mut doc: Doc = require(w.get(DOCS, id)?, "Document")?;
        change(w, &mut doc)?;
        w.put(DOCS, id, &doc)?;
        Ok(doc)
    })
}

fn update(app: &App, user: &User, id: u64, details: Details) -> Result<Doc> {
    user.need(Role::Editor)?;
    let details = clean(details)?;
    change(app, id, |_, doc| {
        if doc.stage != Stage::Draft {
            return Err(AppError::conflict("This document was already sent. Copy it to change it"));
        }
        doc.details = details;
        Ok(())
    })
}

/// Same file and texts, but nobody to sign yet.
fn copy(app: &App, user: &User, id: u64) -> Result<Doc> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let old: Doc = require(w.get(DOCS, id)?, "Document")?;
        let mut files = w.0.open_table(FILES)?;
        let bytes = require(files.get((id, ORIGINAL))?.map(|v| v.value().to_vec()), "File")?;
        let details = Details { people: vec![], ..old.details };
        let doc = Doc { id: w.next_id(DOCS)?, created: now_ms(), stage: Stage::Draft, by_mail: false, sent: None, finished: None, signed_fingerprint: None, details, ..old };
        files.insert((doc.id, ORIGINAL), bytes.as_slice())?;
        w.put(DOCS, doc.id, &doc)?;
        Ok(doc)
    })
}

fn new_link(w: &Writer, doc: u64, at: usize, person: &mut Person) -> Result<()> {
    let mut tokens = w.0.open_table(TOKENS)?;
    tokens.remove(person.token.as_str())?;
    person.token = random_token()?;
    tokens.insert(person.token.as_str(), (doc, at as u64))?;
    Ok(())
}

/// Tells everyone whose turn it has become.
fn ask(w: &Writer, doc: &mut Doc) -> Result<()> {
    for at in 0..doc.details.people.len() {
        if doc.is_turn_of(at) && doc.details.people[at].asked.is_none() {
            doc.details.people[at].asked = Some(now_ms());
            if doc.by_mail {
                mails::add(w, doc.id, at, mails::About::Ask)?;
            }
        }
    }
    Ok(())
}

fn send(app: &App, user: &User, id: u64) -> Result<Doc> {
    user.need(Role::Editor)?;
    change(app, id, |w, doc| {
        if doc.stage != Stage::Draft {
            return Err(AppError::conflict("This document was already sent"));
        }
        if doc.details.people.is_empty() {
            return Err(AppError::conflict("Add at least one person who signs"));
        }
        for (at, person) in doc.details.people.iter_mut().enumerate() {
            new_link(w, id, at, person)?;
        }
        (doc.stage, doc.sent, doc.by_mail) = (Stage::Waiting, Some(now_ms()), mails::is_ready(app));
        ask(w, doc)
    })
}

/// Sends the link again. A new address gets a new link, and the old one stops working.
fn ask_again(app: &App, user: &User, id: u64, at: usize, email: &str) -> Result<Doc> {
    user.need(Role::Editor)?;
    let email = clean_email(email)?;
    change(app, id, |w, doc| {
        let turn = doc.is_turn_of(at);
        if doc.stage != Stage::Waiting || doc.details.people.get(at).is_none_or(|p| p.signed.is_some()) {
            return Err(AppError::conflict("This person doesn't need the link any more"));
        }
        if doc.details.people.iter().enumerate().any(|(i, p)| i != at && p.email == email) {
            return Err(AppError::invalid(format!("{email} is in the list twice")));
        }
        let by_mail = doc.by_mail;
        let person = &mut doc.details.people[at];
        if person.email != email {
            new_link(w, id, at, person)?;
            (person.email, person.opened, person.mailed) = (email, None, None);
        }
        person.problem.clear();
        if turn && by_mail { mails::add(w, id, at, mails::About::Ask) } else { Ok(()) }
    })
}

fn cancel(app: &App, user: &User, id: u64) -> Result<Doc> {
    user.need(Role::Editor)?;
    change(app, id, |_, doc| {
        if doc.stage != Stage::Waiting {
            return Err(AppError::conflict("Only a document that waits for signatures can be cancelled"));
        }
        (doc.stage, doc.finished) = (Stage::Cancelled, Some(now_ms()));
        Ok(())
    })
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> {
    user.need(Role::Editor)?;
    app.db.write(|w| {
        let doc: Doc = require(w.get(DOCS, id)?, "Document")?;
        match doc.stage {
            Stage::Waiting => return Err(AppError::conflict("People can still sign this document. Cancel it first")),
            // The signed copy may be the only proof.
            Stage::Done => user.need(Role::Admin)?,
            _ => {}
        }
        w.0.open_table(TOKENS)?.retain(|_, (of, _)| of != id)?;
        w.0.open_table(FILES)?.retain_in((id, 0)..=(id, u8::MAX), |_, _| false)?;
        w.delete(DOCS, id)?;
        Ok(())
    })
}

/// The document and the place of the person this link belongs to.
fn by_token(app: &App, token: &str) -> Result<(Doc, usize)> {
    app.db.read(|r| {
        let (id, at) = require(r.0.open_table(TOKENS)?.get(token)?.map(|v| v.value()), "Page")?;
        Ok((require(r.get(DOCS, id)?, "Page")?, at as usize))
    })
}

/// Changes a document for the person with this link, if it is their turn.
fn act(app: &App, token: &str, action: impl FnOnce(&Writer, &mut Doc, usize) -> Result<()>) -> Result<Doc> {
    app.db.write(|w| {
        // Everything is checked again here, in case two people act at the same moment.
        let (id, at) = require(w.0.open_table(TOKENS)?.get(token)?.map(|v| v.value()), "Page")?;
        let mut doc: Doc = require(w.get(DOCS, id)?, "Page")?;
        if !doc.is_turn_of(at as usize) {
            return Err(AppError::conflict("This document can't be signed right now"));
        }
        action(w, &mut doc, at as usize)?;
        w.put(DOCS, id, &doc)?;
        Ok(doc)
    })
}

async fn sign(app: &App, token: &str, signature: &str) -> Result<()> {
    let signature = line(signature, "Your name", 60)?;
    if signature.chars().filter(|c| c.is_alphabetic()).count() < 2 {
        return Err(AppError::invalid("Type your full name"));
    }
    let (inner, token) = (app.clone(), token.to_owned());
    let doc = apart(move || act(&inner, &token, |w, doc, at| {
        let person = &mut doc.details.people[at];
        (person.signed, person.signature) = (Some(now_ms()), signature);
        if doc.signed_count() < doc.details.people.len() {
            return ask(w, doc);
        }
        (doc.stage, doc.finished) = (Stage::Done, Some(now_ms()));
        let mut files = w.0.open_table(FILES)?;
        let original = require(files.get((doc.id, ORIGINAL))?.map(|v| v.value().to_vec()), "File")?;
        let sealed = seal::seal(&inner.config, doc, original)?;
        doc.signed_fingerprint = Some(fingerprint(&sealed));
        files.insert((doc.id, SIGNED), sealed.as_slice())?;
        if doc.by_mail {
            for at in 0..doc.details.people.len() {
                mails::add(w, doc.id, at, mails::About::Done)?;
            }
        }
        Ok(())
    })).await?;
    if doc.stage == Stage::Done {
        alerts::send(app, "document_signed", format!("Everyone has signed \"{}\"", doc.details.title));
    }
    Ok(())
}

fn decline(app: &App, token: &str, reason: &str) -> Result<()> {
    let reason = text(reason, "Reason", 500)?;
    let mut name = String::new();
    let doc = act(app, token, |_, doc, at| {
        let person = &mut doc.details.people[at];
        (person.declined, person.reason) = (Some(now_ms()), reason.clone());
        name = person.name.clone();
        (doc.stage, doc.finished) = (Stage::Declined, Some(now_ms()));
        Ok(())
    })?;
    let why = if reason.is_empty() { String::new() } else { format!(": {reason}") };
    alerts::send(app, "document_declined", format!("{name} declined to sign \"{}\"{why}", doc.details.title));
    Ok(())
}

async fn api_list(State(app): State<App>, user: User) -> Result<Json<Vec<Doc>>> {
    user.need(Role::Editor)?;
    let docs: Vec<Doc> = app.db.read(|r| r.list(DOCS))?;
    Ok(Json(docs.into_iter().map(Doc::without_secrets).collect()))
}

#[derive(Deserialize)]
struct Upload {
    #[serde(default)]
    title: String,
    #[serde(default)]
    file: String,
}

/// The body is the PDF itself.
async fn api_create(State(app): State<App>, user: User, Query(about): Query<Upload>, body: Bytes) -> Result<Json<Doc>> {
    create(&app, &user, &about.title, &about.file, body.to_vec()).await.map(Json)
}

async fn api_show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Doc>> {
    Ok(Json(load(&app, &user, id)?.without_secrets()))
}

async fn api_update(State(app): State<App>, user: User, Path(id): Path<u64>, Json(details): Json<Details>) -> Result<Json<Doc>> {
    update(&app, &user, id, details).map(Json)
}

async fn api_remove(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    remove(&app, &user, id)?;
    Ok(Json(json!({ "deleted": id })))
}

async fn api_send(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Doc>> {
    Ok(Json(send(&app, &user, id)?.without_secrets()))
}

async fn api_cancel(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Doc>> {
    Ok(Json(cancel(&app, &user, id)?.without_secrets()))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/signing", get(api_list).post(api_create))
        .route("/api/signing/{id}", get(api_show).put(api_update).delete(api_remove))
        .route("/api/signing/{id}/send", post(api_send))
        .route("/api/signing/{id}/cancel", post(api_cancel))
        .merge(pages::routes())
        // A little more than the file, for the rest of the form.
        .layer(DefaultBodyLimit::max(MOST_BYTES + 100_000))
        .merge(public::routes())
}

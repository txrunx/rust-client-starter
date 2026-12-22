//! The chat itself. No sign-in needed. Each visitor's chat has its own secret address.

use super::*;
use crate::ui::{bare, brand, error_text, PageResult};
use crate::alerts;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use maud::{html, Markup};

/// Lets the websites from the settings show this page inside theirs.
fn framed(app: &App, status: StatusCode, body: Markup) -> Response {
    let sites = &app.config.chats.websites;
    let mut response = (status, body).into_response();
    if !sites.is_empty() {
        let policy = format!("default-src 'none'; img-src 'self'; style-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'self' {}", sites.join(" "));
        if let Ok(policy) = policy.parse() {
            response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, policy);
        }
    }
    response
}

fn not_open(app: &App) -> Response {
    let body = html! { div class="chat" { (brand(app)) div class="card" { h1 { "This chat isn't open" } br; p { "Please contact us another way." } } } };
    framed(app, StatusCode::NOT_FOUND, bare(app, "Not open", None, body))
}

fn input(step: &Step, typed: &str) -> Markup {
    if step.kind == Kind::Choice {
        return html! { div class="options" { @for o in &step.options { button class="btn" name="answer" value=(o.text) { (o.text) } } } };
    }
    let (kind, mode, fill) = match step.kind {
        Kind::Email => ("email", "email", "email"),
        Kind::Phone => ("tel", "tel", "tel"),
        Kind::Number => ("text", "decimal", "off"),
        Kind::Date => ("date", "none", "off"),
        _ => ("text", "text", "on"),
    };
    html! { div class="reply" {
        input name="answer" type=(kind) inputmode=(mode) autocomplete=(fill) value=(typed) maxlength="1000" required autofocus aria-label="Your answer";
        button class="btn primary" { "Send" }
    } }
}

/// `address` is where answers go.
fn page(app: &App, form: &Form, chat: &Chat, address: &str, typed: &str, error: &str) -> Markup {
    let ending = if form.content.ending.is_empty() { "Thank you. We'll be in touch." } else { &form.content.ending };
    let has_answers = chat.answers().next().is_some();
    let body = html! { div class="chat" {
        (brand(app))
        h1 class="unseen" { (form.content.title) }
        div class="talk" role="log" {
            @for line in &chat.lines {
                p { (line.said) }
                @if let Some(answer) = &line.answer { p class="mine" { span class="unseen" { "You: " } (answer) } }
            }
            @if chat.done { p { (ending) } }
        }
        // The address ends with #now, so the page opens at the newest question.
        div id="now" {
            (error_text(error))
            @if let Some(step) = talk::waiting(&form.content, chat) {
                form method="post" action=(address) {
                    input type="hidden" name="line" value=(chat.lines.len());
                    // People don't see this one. Programs that fill in everything do.
                    div class="unseen" aria-hidden="true" { input name="website" tabindex="-1" autocomplete="off"; }
                    (input(step, typed))
                }
            }
            @if has_answers && !chat.done {
                br; form method="post" action={ (address) "/back" } { button class="link muted small" { "Change my last answer" } }
            }
        }
    } };
    bare(app, &form.content.title, None, body)
}

fn by_code(app: &App, code: &str) -> Result<Option<Form>> {
    app.db.read(|r| {
        let id = r.0.open_table(CODES)?.get(code)?.map(|v| v.value());
        let form: Option<Form> = id.map_or(Ok(None), |id| r.get(FORMS, id))?;
        Ok(form.filter(|f| f.open))
    })
}

fn by_token(app: &App, form: u64, token: &str) -> Result<Option<Chat>> {
    app.db.read(|r| {
        let Some(key) = r.0.open_table(TOKENS)?.get(token)?.map(|v| v.value()).filter(|(of, _)| *of == form) else { return Ok(None) };
        let table = r.0.open_table(CHATS)?;
        let bytes = table.get(key)?;
        bytes.map_or(Ok(None), |b| Ok(serde_json::from_slice(b.value())?))
    })
}

async fn first(State(app): State<App>, Path(code): Path<String>) -> PageResult<Response> {
    let Some(form) = by_code(&app, &code)? else { return Ok(not_open(&app)) };
    Ok(framed(&app, StatusCode::OK, page(&app, &form, &talk::begin(&form.content), &format!("/c/{code}"), "", "")))
}

async fn show(State(app): State<App>, Path((code, token)): Path<(String, String)>) -> PageResult<Response> {
    let Some(form) = by_code(&app, &code)? else { return Ok(not_open(&app)) };
    let here = format!("/c/{code}");
    Ok(match by_token(&app, form.id, &token)? {
        Some(chat) => framed(&app, StatusCode::OK, page(&app, &form, &chat, &format!("{here}/{token}"), "", "")),
        None => see(&here),
    })
}

fn see(address: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, address)]).into_response()
}

#[derive(Deserialize)]
struct Given {
    /// How long the chat was, so a double click doesn't answer the next question too.
    line: usize,
    #[serde(default)]
    answer: String,
    #[serde(default)]
    website: String,
}

fn write_chat(w: &Writer, form: u64, chat: &mut Chat) -> Result<()> {
    chat.updated = now_ms();
    w.0.open_table(CHATS)?.insert((form, chat.id), serde_json::to_vec(chat)?.as_slice())?;
    Ok(())
}

fn read_chat(w: &Writer, form: u64, token: &str) -> Result<Option<Chat>> {
    let Some(key) = w.0.open_table(TOKENS)?.get(token)?.map(|v| v.value()).filter(|(of, _)| *of == form) else { return Ok(None) };
    let table = w.0.open_table(CHATS)?;
    let bytes = table.get(key)?;
    bytes.map_or(Ok(None), |b| Ok(serde_json::from_slice(b.value())?))
}

/// Saves the answer. `token` is None for the first one. Returns the chat, its token and whether this answer finished it.
fn save(app: &App, form: u64, token: Option<&str>, given: &Given) -> Result<(Chat, String, bool)> {
    app.db.write(|w| {
        // Read again, in case the form was changed or closed a moment ago.
        let form: Form = require(w.get::<Form>(FORMS, form)?.filter(|f| f.open), "Chat form")?;
        let (mut chat, token) = match token {
            Some(token) => (require(read_chat(w, form.id, token)?, "Chat")?, token.to_owned()),
            None => (talk::begin(&form.content), random_token()?),
        };
        if chat.done || given.line != chat.lines.len() {
            return Ok((chat, token, false));
        }
        talk::answer(&form.content, &mut chat, &given.answer)?;
        if chat.id == 0 {
            if w.0.open_table(CHATS)?.range((form.id, 0)..=(form.id, u64::MAX))?.count() >= MOST_CHATS {
                return Err(AppError::conflict("This chat has all the answers it can hold"));
            }
            (chat.id, chat.started) = (w.next_id("chats")?, now_ms());
            w.0.open_table(TOKENS)?.insert(token.as_str(), (form.id, chat.id))?;
        }
        write_chat(w, form.id, &mut chat)?;
        let finished = chat.done;
        Ok((chat, token, finished))
    })
}

fn answer(app: &App, code: &str, token: Option<&str>, given: &Given) -> PageResult<Response> {
    let Some(form) = by_code(app, code)? else { return Ok(not_open(app)) };
    let here = format!("/c/{code}");
    if !given.website.is_empty() {
        return Ok(see(&here));
    }
    match save(app, form.id, token, given) {
        Ok((chat, token, finished)) => {
            if finished {
                alerts::send(app, "chat_finished", summary(&form, &chat));
            }
            // A chat without a number was never saved: the first page was sent twice or is old.
            Ok(see(&if chat.id == 0 { here } else { format!("{here}/{token}#now") }))
        }
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => {
            let chat = token.map_or(Ok(None), |t| by_token(app, form.id, t))?.unwrap_or_else(|| talk::begin(&form.content));
            let address = token.map_or(here.clone(), |t| format!("{here}/{t}"));
            Ok(framed(app, e.status, page(app, &form, &chat, &address, &given.answer, &e.message)))
        }
        Err(e) => Err(e.into()),
    }
}

/// What the alert says.
fn summary(form: &Form, chat: &Chat) -> String {
    let answers: String = chat.answers().map(|(line, a)| format!("\n{}: {a}", if line.label.is_empty() { &line.said } else { &line.label })).collect();
    format!("New answers in \"{}\"{answers}", form.content.title)
}

async fn first_answer(State(app): State<App>, Path(code): Path<String>, axum::Form(given): axum::Form<Given>) -> PageResult<Response> {
    answer(&app, &code, None, &given)
}

async fn next_answer(State(app): State<App>, Path((code, token)): Path<(String, String)>, axum::Form(given): axum::Form<Given>) -> PageResult<Response> {
    answer(&app, &code, Some(&token), &given)
}

async fn back(State(app): State<App>, Path((code, token)): Path<(String, String)>) -> PageResult<Response> {
    let Some(form) = by_code(&app, &code)? else { return Ok(not_open(&app)) };
    app.db.write(|w| {
        let mut chat = require(read_chat(w, form.id, &token)?, "Chat")?;
        // After the end the answers are already on their way.
        if !chat.done {
            talk::back(&mut chat);
            write_chat(w, form.id, &mut chat)?;
        }
        Ok(())
    })?;
    Ok(see(&format!("/c/{code}/{token}#now")))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/c/{code}", get(first).post(first_answer))
        .route("/c/{code}/{token}", get(show).post(next_answer))
        .route("/c/{code}/{token}/back", post(back))
}

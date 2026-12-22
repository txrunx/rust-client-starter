//! What visitors see. Each conversation has its own secret address.

use super::*;
use crate::clock::{clock, time};
use crate::date::Date;
use crate::ui::{bare, brand, error_text, framed, PageResult};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Form;
use maud::{html, Markup};

/// The part that loads again by itself, so what someone is typing stays.
pub fn log(app: &App, messages: &[Message], for_team: bool) -> Markup {
    let team = &app.config.client.name;
    bare(app, "Messages", Some(5), html! { div class="log" tabindex="0" { div class="talk" role="log" {
        @for m in messages {
            @let mine = (m.from == Author::Visitor) != for_team;
            p class=@if mine && m.from != Author::Note { "mine" } @else if m.from == Author::Note { "note" } @else { "" } { (m.text) }
            p class=@if mine && m.from != Author::Note { "by right" } @else { "by" } {
                @match m.from {
                    Author::Visitor => { @if for_team { "Visitor, " } }
                    Author::Team => { @if for_team { (m.name) ", " } @else { (m.name) " from " (team) ", " } }
                    Author::Note => { "Note by " (m.name) ", " }
                }
                @if Date::at(&app.config, m.at) == Date::today(&app.config) { (clock(&app.config, m.at)) } @else { (time(&app.config, m.at)) }
            }
        }
    } } })
}

fn not_open(app: &App) -> Response {
    let body = html! { div class="chat" { (brand(app)) div class="card" { h1 { "This chat isn't open" } br; p { "Please contact us another way." } } } };
    framed(app, StatusCode::NOT_FOUND, bare(app, "Not open", None, body))
}

fn channel(app: &App, code: &str) -> Result<Option<Channel>> {
    app.db.read(|r| {
        let id = r.0.open_table(CODES)?.get(code)?.map(|v| v.value());
        id.map_or(Ok(None), |id| r.get(CHANNELS, id))
    })
}

/// The conversation with this secret. It goes on even when the channel takes no new ones.
fn by_token(app: &App, code: &str, token: &str) -> Result<Talk> {
    app.db.read(|r| {
        let id = require(r.0.open_table(TOKENS)?.get(token)?.map(|v| v.value()), "Conversation")?;
        let talk: Talk = require(r.get(TALKS, id)?, "Conversation")?;
        let channel: Option<Channel> = r.get(CHANNELS, talk.channel)?;
        require(channel.filter(|c| c.code == code).map(|_| talk), "Conversation")
    })
}

fn first_page(app: &App, channel: &Channel, typed: &Hello, error: &str) -> Markup {
    bare(app, &channel.name, None, html! { div class="chat" {
        (brand(app))
        div class="talk" { p { @if channel.greeting.is_empty() { "Hello! How can we help?" } @else { (channel.greeting) } } }
        form method="post" class="card" {
            label { "Your message" textarea name="text" maxlength=(LONGEST) required { (typed.text) } }
            label { "Your name " span class="muted small" { "(optional)" } input name="name" value=(typed.name) maxlength="80" autocomplete="name"; }
            label { "Your email " span class="muted small" { "(optional)" @if mails::is_ready(app) { " We answer there if you leave this page." } } input type="email" name="email" value=(typed.email) maxlength="200" autocomplete="email"; }
            // People don't see this one. Programs that fill in everything do.
            div class="unseen" aria-hidden="true" { input name="website" tabindex="-1" autocomplete="off"; }
            (error_text(error))
            button class="btn primary" { "Send" }
        }
    } })
}

fn talk_page(app: &App, code: &str, talk: &Talk, typed: &str, error: &str) -> Markup {
    let here = format!("/talk/{code}/{}", talk.token);
    let note = match (talk.email.is_empty(), mails::is_ready(app)) {
        (false, true) => format!("You can close this page. We also answer to {}.", talk.email),
        _ => "Keep this page open to see the answer.".into(),
    };
    bare(app, "Your conversation", None, html! { div class="chat" {
        (brand(app))
        iframe class="messages" src={ (here) "/messages" } title="Messages" {}
        form method="post" action=(here) {
            label { span class="unseen" { "Your message" } textarea name="text" maxlength=(LONGEST) required autofocus placeholder="Write a message" { (typed) } }
            (error_text(error))
            button class="btn primary" { "Send" }
        }
        br; p class="muted small" { (note) " " a href=(here) target="_blank" { "Open it in its own page" } ", which you can save and come back to." }
    } })
}

fn go_to(address: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, address)]).into_response()
}

async fn first(State(app): State<App>, Path(code): Path<String>) -> PageResult<Response> {
    Ok(match channel(&app, &code)?.filter(|c| c.open) {
        Some(channel) => framed(&app, StatusCode::OK, first_page(&app, &channel, &Hello::default(), "")),
        None => not_open(&app),
    })
}

async fn first_send(State(app): State<App>, Path(code): Path<String>, Form(hello): Form<Hello>) -> PageResult<Response> {
    let Some(channel) = channel(&app, &code)?.filter(|c| c.open) else { return Ok(not_open(&app)) };
    if !hello.website.is_empty() {
        return Ok(go_to(&format!("/talk/{code}")));
    }
    match start(&app, &channel, &hello) {
        Ok(talk) => Ok(go_to(&format!("/talk/{code}/{}", talk.token))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok(framed(&app, e.status, first_page(&app, &channel, &hello, &e.message))),
        Err(e) => Err(e.into()),
    }
}

async fn show(State(app): State<App>, Path((code, token)): Path<(String, String)>) -> PageResult<Response> {
    let talk = by_token(&app, &code, &token)?;
    Ok(framed(&app, StatusCode::OK, talk_page(&app, &code, &talk, "", "")))
}

async fn show_messages(State(app): State<App>, Path((code, token)): Path<(String, String)>) -> PageResult<Response> {
    let talk = by_token(&app, &code, &token)?;
    has_seen(&app, &talk)?;
    let messages = app.db.read(|r| messages(r, talk.id))?;
    let shown: Vec<Message> = messages.into_iter().filter(|m| m.from != Author::Note).collect();
    Ok(framed(&app, StatusCode::OK, log(&app, &shown, false)))
}

#[derive(Deserialize)]
struct TextForm {
    text: String,
}

async fn send(State(app): State<App>, Path((code, token)): Path<(String, String)>, Form(form): Form<TextForm>) -> PageResult<Response> {
    let talk = by_token(&app, &code, &token)?;
    match write_again(&app, talk.id, &form.text) {
        Ok(()) => Ok(go_to(&format!("/talk/{code}/{token}"))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok(framed(&app, e.status, talk_page(&app, &code, &talk, &form.text, &e.message))),
        Err(e) => Err(e.into()),
    }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/talk/{code}", get(first).post(first_send))
        .route("/talk/{code}/{token}", get(show).post(send))
        .route("/talk/{code}/{token}/messages", get(show_messages))
}

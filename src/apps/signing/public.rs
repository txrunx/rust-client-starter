//! What people who sign see. The secret in the address is their key, so there is no sign-in.

use super::*;
use crate::clock::time;
use crate::ui::{bare, brand, checkbox, error_text, PageResult};
use axum::http::{header, HeaderName};
use axum::response::{IntoResponse, Response};
use axum::Form;
use maud::html;

/// The PDF is shown inside a page of this site, which other pages don't allow.
const SHOWS_PDF: (HeaderName, &str) = (
    header::CONTENT_SECURITY_POLICY,
    "default-src 'none'; img-src 'self'; style-src 'self'; frame-src 'self'; object-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
);

pub fn pdf_file(doc: &Doc, bytes: Vec<u8>, ending: &str) -> Response {
    let name: String = doc.details.title.chars().map(|c| if c.is_ascii_alphanumeric() || "-_ ".contains(c) { c } else { '-' }).collect();
    ([
        (header::CONTENT_TYPE, "application/pdf".to_owned()),
        (header::CONTENT_DISPOSITION, format!("inline; filename=\"{}{ending}.pdf\"", name.trim())),
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'self'".to_owned()),
        (header::X_FRAME_OPTIONS, "SAMEORIGIN".to_owned()),
    ], bytes).into_response()
}

/// `typed` is the name from a form that was refused.
fn page(app: &App, doc: &Doc, at: usize, typed: &str, error: &str) -> Response {
    let me = &doc.details.people[at];
    let (company, here) = (&app.config.client.name, format!("/sign/{}", me.token));
    let turn = doc.is_turn_of(at);
    let shows = matches!(doc.stage, Stage::Waiting | Stage::Done) && (turn || me.signed.is_some());
    let when = |ms: Option<u64>| ms.map_or_else(String::new, |ms| time(&app.config, ms));
    let news = match doc.stage {
        Stage::Done => "Everyone has signed. This is your copy, with all signatures on the last page.".to_owned(),
        Stage::Declined => "This document was declined, so it can't be signed any more.".into(),
        Stage::Cancelled | Stage::Draft => format!("{company} cancelled this document."),
        Stage::Waiting if me.signed.is_some() => format!("Thank you. You signed on {}. {}", when(me.signed),
            if doc.by_mail { "You get an email when everyone has signed." } else { "Open this page again later to get the finished copy." }),
        Stage::Waiting if !turn => format!("It isn't your turn yet: someone else signs first. {}", if doc.by_mail { "You get an email when it's your turn." } else { "Please try again later." }),
        Stage::Waiting => format!("{company} asks you, {}, to read and sign this document.", me.name),
    };
    let body = html! { div class="signing" {
        (brand(app))
        h1 { (doc.details.title) }
        div class="card" {
            p { (news) }
            @if turn && !doc.details.message.is_empty() { br; p class="pre" { (doc.details.message) } }
            @if shows { br; p { a class="btn" href={ (here) "/document.pdf" } target="_blank" { @if doc.stage == Stage::Done { "Open the signed PDF" } @else { "Open the PDF" } } } }
        }
        @if shows { iframe class="paper" src={ (here) "/document.pdf" } title="The document" {} }
        @if turn {
            br;
            form method="post" action=(here) class="card" {
                h2 { "Sign" }
                label { "Type your full name" span class="muted small" { "This is your signature." }
                    input class="signature" name="signature" value=(typed) maxlength="60" autocomplete="name" required; }
                (checkbox("I have read the document and agree to sign it electronically", "agree", false))
                (error_text(error))
                button class="btn primary" { "Sign the document" }
            }
            details { summary { "I don't want to sign" }
                form method="post" action={ (here) "/decline" } class="card" {
                    label { "Reason" span class="muted small" { "Optional. " (company) " will see it." } input name="reason" maxlength="500" autocomplete="off"; }
                    button class="btn danger" { "Decline" }
                }
            }
        }
    } };
    ([SHOWS_PDF], bare(app, &doc.details.title, None, body)).into_response()
}

async fn show(State(app): State<App>, Path(token): Path<String>) -> PageResult<Response> {
    let (doc, at) = by_token(&app, &token)?;
    if doc.is_turn_of(at) && doc.details.people[at].opened.is_none() {
        act(&app, &token, |_, doc, at| { doc.details.people[at].opened = Some(now_ms()); Ok(()) })?;
    }
    Ok(page(&app, &doc, at, "", ""))
}

async fn document(State(app): State<App>, Path(token): Path<String>) -> PageResult<Response> {
    let (doc, at) = by_token(&app, &token)?;
    match doc.stage {
        Stage::Done => Ok(pdf_file(&doc, file(&app, doc.id, SIGNED)?, " (signed)")),
        Stage::Waiting if doc.is_turn_of(at) || doc.details.people[at].signed.is_some() => Ok(pdf_file(&doc, file(&app, doc.id, ORIGINAL)?, "")),
        _ => Err(AppError::not_found("File").into()),
    }
}

fn back(token: &str) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, format!("/sign/{token}"))]).into_response()
}

#[derive(Deserialize)]
struct SignForm {
    signature: String,
    #[serde(default)]
    agree: String,
}

async fn sign_send(State(app): State<App>, Path(token): Path<String>, Form(form): Form<SignForm>) -> PageResult<Response> {
    let result = if form.agree.is_empty() { Err(AppError::invalid("Tick the box to agree")) } else { sign(&app, &token, &form.signature).await };
    match result {
        Ok(()) => Ok(back(&token)),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => {
            let (doc, at) = by_token(&app, &token)?;
            Ok((e.status, page(&app, &doc, at, &form.signature, &e.message)).into_response())
        }
        // Signed twice, or cancelled meanwhile: the page says what happened.
        Err(e) if e.status == StatusCode::CONFLICT => Ok(back(&token)),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct DeclineForm {
    #[serde(default)]
    reason: String,
}

async fn decline_send(State(app): State<App>, Path(token): Path<String>, Form(form): Form<DeclineForm>) -> PageResult<Response> {
    match decline(&app, &token, &form.reason) {
        Ok(()) => Ok(back(&token)),
        Err(e) if e.status == StatusCode::CONFLICT => Ok(back(&token)),
        Err(e) => Err(e.into()),
    }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/sign/{token}", get(show).post(sign_send))
        .route("/sign/{token}/document.pdf", get(document))
        .route("/sign/{token}/decline", post(decline_send))
}

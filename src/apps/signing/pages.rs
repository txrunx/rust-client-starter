//! Pages for sending documents and following who has signed.

use super::public::pdf_file;
use super::*;
use crate::clock::time;
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, site, textarea, Page, PageResult, Visitor};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::collections::HashMap;

/// Contracts are private, so viewers don't see them.
pub const MENU: (&str, &str, Role) = ("/signing", "Signing", Role::Editor);

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/signing", refresh_secs: None }
}

fn status(doc: &Doc) -> Markup {
    match doc.stage {
        Stage::Draft => badge("", "■", "Draft"),
        Stage::Waiting => badge("retry", "…", &format!("{} of {} signed", doc.signed_count(), doc.details.people.len())),
        Stage::Done => badge("up", "✓", "Signed by everyone"),
        Stage::Declined => badge("down", "✕", "Declined"),
        Stage::Cancelled => badge("", "■", "Cancelled"),
    }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let docs: Vec<Doc> = app.db.read(|r| r.list(DOCS))?;
    let add = html! { a class="btn primary" href="/signing/new" { "New document" } };
    Ok(page("Signing").show(&app, &user, html! {
        (heading("Signing", "Send a PDF and see who has signed", add))
        @if docs.is_empty() {
            div class="card empty" { h2 { "No documents yet" } p class="muted" { "Upload a contract, an offer or a consent form as a PDF, and choose who signs it." } }
        } @else { div class="card scroll" { table {
            thead { tr { th { "Document" } th { "Status" } th { "Who signs" } th { "Added" } } }
            tbody { @for doc in docs.iter().rev() { tr {
                td class="wide" { a href={ "/signing/" (doc.id) } { (doc.details.title) } }
                td { (status(doc)) }
                td { (doc.details.people.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")) }
                td { (time(&app.config, doc.created)) }
            } } }
        } } }
    }))
}

fn upload_form(app: &App, user: &User, title: &str, error: &str) -> Markup {
    page("New document").show(app, user, html! {
        (heading("New document", "", html! {}))
        form method="post" enctype="multipart/form-data" class="card narrow" {
            (field("Title", "title", title).hint("Leave it empty to use the name of the file").optional())
            label { "PDF file" span class="muted small" { "Up to " (MOST_BYTES / 1024 / 1024) " MB. Fill in everything first, because signers can't change it." }
                input type="file" name="file" accept="application/pdf,.pdf" required; }
            (error_text(error))
            div class="row" { button class="btn primary" { "Upload" } a class="btn" href="/signing" { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(upload_form(&app, &user, "", ""))
}

fn upload_error(e: MultipartError) -> AppError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::invalid(format!("The file is larger than {} MB", MOST_BYTES / 1024 / 1024))
    } else {
        AppError::invalid("The upload was interrupted. Please try again")
    }
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, mut form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let (mut title, mut name, mut bytes) = (String::new(), String::new(), Vec::new());
    let read = async {
        while let Some(part) = form.next_field().await.map_err(upload_error)? {
            match part.name() {
                Some("title") => title = part.text().await.map_err(upload_error)?,
                Some("file") => {
                    name = part.file_name().unwrap_or("").to_owned();
                    bytes = part.bytes().await.map_err(upload_error)?.to_vec();
                }
                _ => {}
            }
        }
        create(&app, &user, &title, &name, bytes).await
    }.await;
    Ok(match read {
        Ok(doc) => Redirect::to(&format!("/signing/{}/edit", doc.id)).into_response(),
        Err(e) => (e.status, upload_form(&app, &user, &title, &e.message)).into_response(),
    })
}

fn edit_form(app: &App, user: &User, id: u64, d: &Details, error: &str) -> Markup {
    let rows = (d.people.len() + 1).clamp(3, MOST_PEOPLE);
    page("Who signs").show(app, user, html! {
        (heading("Who signs", "", html! {}))
        form method="post" class="card narrow" {
            (field("Title", "title", &d.title))
            fieldset {
                legend { "People who sign" span class="muted small" { " Name and email address" } }
                div class="people-rows" { @for i in 0..rows {
                    @let person = d.people.get(i);
                    input name={ "name-" (i) } value=(person.map_or("", |p| &p.name)) maxlength="100" placeholder="Name" aria-label={ "Name of person " (i + 1) } autocomplete="off";
                    input type="email" name={ "email-" (i) } value=(person.map_or("", |p| &p.email)) maxlength="200" placeholder="Email" aria-label={ "Email of person " (i + 1) } autocomplete="off";
                } }
                @if rows < MOST_PEOPLE { p class="muted small" { "Save to get another row. Up to " (MOST_PEOPLE) " people can sign." } }
            }
            (checkbox("They sign one after the other, in this order", "in_order", d.in_order))
            (textarea("Message", "message", &d.message, "For the people who sign (optional)"))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/signing/" (id) } { "Cancel" } }
        }
    })
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let doc = load(&app, &user, id)?;
    if doc.stage != Stage::Draft {
        return Ok(Redirect::to(&format!("/signing/{id}")).into_response());
    }
    Ok(edit_form(&app, &user, id, &doc.details, "").into_response())
}

async fn edit_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(sent): Form<HashMap<String, String>>) -> PageResult<Response> {
    let value = |name: &str| sent.get(name).cloned().unwrap_or_default();
    let people = (0..MOST_PEOPLE).map(|i| Person { name: value(&format!("name-{i}")), email: value(&format!("email-{i}")), ..Person::default() })
        .filter(|p| !p.name.trim().is_empty() || !p.email.trim().is_empty()).collect();
    let details = Details { title: value("title"), message: value("message"), in_order: sent.contains_key("in_order"), people };
    Ok(match update(&app, &user, id, details.clone()) {
        Ok(_) => Redirect::to(&format!("/signing/{id}")).into_response(),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => (e.status, edit_form(&app, &user, id, &details, &e.message)).into_response(),
        Err(e) => return Err(e.into()),
    })
}

fn person_status(app: &App, doc: &Doc, at: usize) -> Markup {
    let p = &doc.details.people[at];
    let when = |ms: Option<u64>| ms.map_or_else(String::new, |ms| time(&app.config, ms));
    html! {
        @if p.signed.is_some() { (badge("up", "✓", "Signed")) div class="muted small" { (when(p.signed)) } }
        @else if p.declined.is_some() { (badge("down", "✕", "Declined")) div class="muted small" { (when(p.declined)) @if !p.reason.is_empty() { ": " (p.reason) } } }
        @else if doc.stage != Stage::Waiting { span class="muted" { "Didn't sign" } }
        @else if !doc.is_turn_of(at) { span class="muted" { "Not their turn yet" } }
        @else if p.opened.is_some() { (badge("retry", "…", "Opened")) div class="muted small" { (when(p.opened)) } }
        @else if !doc.by_mail { (badge("", "■", "Pass on the link")) }
        @else if p.mailed.is_some() { (badge("retry", "…", "Email sent")) div class="muted small" { (when(p.mailed)) } }
        @else { (badge("", "■", "Sending the email")) }
        @if !p.problem.is_empty() { div class="error small" { "Email not sent: " (p.problem) } }
    }
}

fn people(app: &App, headers: &HeaderMap, doc: &Doc) -> Markup {
    let here = format!("/signing/{}", doc.id);
    html! { div class="card scroll" {
        div class="row between" { h2 { "People who sign" } @if doc.stage == Stage::Draft { a class="btn" href={ (here) "/edit" } { "Edit" } } }
        @if doc.details.people.is_empty() { p class="muted" { "Nobody yet." } } @else { table { tbody {
            @for (at, p) in doc.details.people.iter().enumerate() { tr {
                td class="wide" { @if doc.details.in_order { (at + 1) ". " } b { (p.name) } div class="muted small" { (p.email) } @if !p.signature.is_empty() { div class="signature" { (p.signature) } } }
                @if doc.stage != Stage::Draft { td class="wide" {
                    (person_status(app, doc, at))
                    @if doc.stage == Stage::Waiting && p.signed.is_none() {
                        @if !doc.by_mail && doc.is_turn_of(at) { div class="copy small" { (site(app, headers)) "/sign/" (p.token) } }
                        details { summary class="small" { @if doc.by_mail { "Send again or change the address" } @else { "Change the address" } }
                            form method="post" action={ (here) "/people/" (at) } {
                                input type="email" name="email" value=(p.email) maxlength="200" required aria-label={ "Email of " (p.name) };
                                button class="btn" { @if doc.by_mail { "Send again" } @else { "Save" } }
                            }
                        }
                    }
                } }
            } }
        } } }
        @if doc.details.in_order { p class="muted small" { "They sign one after the other." } }
    } }
}

fn show_doc(app: &App, headers: &HeaderMap, user: &User, id: u64, error: &str) -> PageResult {
    let doc = load(app, user, id)?;
    let here = format!("/signing/{id}");
    let ready = mails::is_ready(app);
    let actions = html! { div class="row" {
        @if doc.stage == Stage::Done { a class="btn primary" href={ (here) "/signed.pdf" } target="_blank" { "Signed PDF" } }
        form method="post" action={ (here) "/copy" } { button class="btn" { "Copy" } }
        @if doc.stage == Stage::Draft && !doc.details.people.is_empty() {
            form method="post" action={ (here) "/send" } { button class="btn primary" { @if ready { "Send by email" } @else { "Make the links" } } }
        }
        @if doc.stage == Stage::Waiting { a class="btn danger" href={ (here) "/cancel" } { "Cancel document" } }
        @else if doc.stage != Stage::Done || user.role == Role::Admin { a class="btn danger" href={ (here) "/delete" } { "Delete" } }
    } };
    let when = |ms| time(&app.config, ms);
    Ok(page(&doc.details.title).show(app, user, html! {
        (heading(&doc.details.title, "", actions))
        (error_text(error))
        div class="card" { dl class="facts" {
            dt { "Status" } dd { (status(&doc)) }
            dt { "File" } dd { a href={ (here) "/original.pdf" } target="_blank" { (doc.file) } " (" (doc.pages) @if doc.pages == 1 { " page)" } @else { " pages)" } }
            @if let Some(sent) = doc.sent { dt { "Sent" } dd { (when(sent)) } }
            @if let Some(end) = doc.finished { dt { "Finished" } dd { (when(end)) } }
            @if !doc.details.message.is_empty() { dt { "Message" } dd class="pre" { (doc.details.message) } }
        } }
        (people(app, headers, &doc))
        @if !ready && matches!(doc.stage, Stage::Draft | Stage::Waiting) {
            p class="muted small" { "Links aren't sent by email yet. Pass them on yourself, or fill in [mail] and site under [server] in client.toml." } br;
        }
        details { summary { "Fingerprints of the files" }
            p class="muted small" { "If a file is changed, even by one letter, its SHA-256 value is a different one." }
            dl class="facts small" {
                dt { "Uploaded file" } dd { (doc.fingerprint) }
                @if let Some(signed) = &doc.signed_fingerprint { dt { "Signed PDF" } dd { (signed) } }
            }
        }
    }))
}

async fn doc_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    show_doc(&app, &headers, &user, id, "")
}

/// Back to the document, with the reason when something wasn't possible.
fn after(app: &App, headers: &HeaderMap, user: &User, id: u64, done: Result<Doc>) -> PageResult<Response> {
    Ok(match done {
        Ok(_) => Redirect::to(&format!("/signing/{id}")).into_response(),
        Err(e) if matches!(e.status, StatusCode::CONFLICT | StatusCode::UNPROCESSABLE_ENTITY) => (e.status, show_doc(app, headers, user, id, &e.message)?).into_response(),
        Err(e) => return Err(e.into()),
    })
}

async fn send_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after(&app, &headers, &user, id, send(&app, &user, id))
}

#[derive(Deserialize)]
struct EmailForm {
    email: String,
}

async fn again_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path((id, at)): Path<(u64, usize)>, Form(form): Form<EmailForm>) -> PageResult<Response> {
    after(&app, &headers, &user, id, ask_again(&app, &user, id, at, &form.email))
}

async fn copy_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    Ok(Redirect::to(&format!("/signing/{}/edit", copy(&app, &user, id)?.id)))
}

async fn cancel_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let doc = load(&app, &user, id)?;
    let text = "Nobody can sign it any more, and the links only say that it was cancelled. This can't be undone.";
    Ok(page("Cancel document").show(&app, &user, confirm(&format!("Cancel {}?", doc.details.title), text, "Cancel the document", &format!("/signing/{id}"))))
}

async fn cancel_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after(&app, &headers, &user, id, cancel(&app, &user, id))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let doc = load(&app, &user, id)?;
    let text = if doc.stage == Stage::Done {
        "The signed PDF and the record of who signed are deleted, and the signers' links stop working. Save the signed PDF first. This can't be undone."
    } else {
        "The file and everything about it are deleted. This can't be undone."
    };
    Ok(page("Delete document").show(&app, &user, confirm(&format!("Delete {}?", doc.details.title), text, "Delete", &format!("/signing/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove(&app, &user, id)?;
    Ok(Redirect::to("/signing"))
}

async fn original(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    Ok(pdf_file(&load(&app, &user, id)?, file(&app, id, ORIGINAL)?, ""))
}

async fn signed(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    Ok(pdf_file(&load(&app, &user, id)?, file(&app, id, SIGNED)?, " (signed)"))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/signing", get(list_page))
        .route("/signing/new", get(new_page).post(new_send))
        .route("/signing/{id}", get(doc_page))
        .route("/signing/{id}/edit", get(edit_page).post(edit_send))
        .route("/signing/{id}/send", post(send_send))
        .route("/signing/{id}/copy", post(copy_send))
        .route("/signing/{id}/people/{at}", post(again_send))
        .route("/signing/{id}/cancel", get(cancel_page).post(cancel_send))
        .route("/signing/{id}/delete", get(delete_page).post(delete_send))
        .route("/signing/{id}/original.pdf", get(original))
        .route("/signing/{id}/signed.pdf", get(signed))
}

//! Pages for building chats and reading what people said.

use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell::{Plain, Text}};
use crate::ui::{badge, confirm, error_text, field, heading, select, site, stat, textarea, Page, PageResult, Visitor};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use maud::{html, Markup};
use std::collections::HashMap;

/// Answers often hold names and phone numbers, so viewers don't see them.
pub const MENU: (&str, &str, Role) = ("/chats", "Chat forms", Role::Editor);

/// More would make a page slow. The spreadsheet has them all.
const MOST_SHOWN: usize = 100;

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/chats", refresh_secs: None }
}

fn status(form: &Form) -> Markup {
    if form.open { badge("up", "✓", "Open") } else { badge("", "■", "Not open") }
}

fn percent(part: usize, all: usize) -> String {
    format!("{}%", (part * 100 + all / 2) / all.max(1))
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let rows = app.db.read(|r| {
        let forms: Vec<Form> = r.list(FORMS)?;
        forms.into_iter().rev().map(|f| {
            let chats = load_chats(r, f.id)?;
            Ok((f, chats.len(), chats.iter().filter(|c| c.done).count()))
        }).collect::<Result<Vec<_>>>()
    })?;
    let add = html! { a class="btn primary" href="/chats/new" { "New chat form" } };
    Ok(page("Chat forms").show(&app, &user, html! {
        (heading("Chat forms", "One question at a time, so more people finish", add))
        @if rows.is_empty() {
            div class="card empty" { h2 { "No chat forms yet" } p class="muted" { "Good for quote requests, bookings and first questions. Ask for the phone number last." } }
        } @else { div class="card scroll" { table {
            thead { tr { th { "Chat form" } th { "Status" } th class="num" { "Started" } th class="num" { "Finished" } } }
            tbody { @for (form, all, done) in &rows { tr {
                td { a href={ "/chats/" (form.id) } { (form.content.title) } }
                td { (status(form)) }
                td class="num" { (all) }
                td class="num" { (done) }
            } } }
        } } }
    }))
}

/// "Step 3" for people, from the step's id.
fn goto_text(content: &Content, goto: Goto) -> Option<String> {
    match goto {
        None => None,
        Some(END) => Some("the end".into()),
        Some(id) => content.steps.iter().position(|s| s.id == id).map(|at| format!("step {}", at + 1)),
    }
}

fn steps(form: &Form) -> Markup {
    let here = format!("/chats/{}", form.id);
    let content = &form.content;
    let last = content.steps.len();
    html! { div class="card scroll" {
        div class="row between" { h2 { "Steps" } a class="btn" href={ (here) "/steps/new" } { "Add step" } }
        @if last == 0 { p class="muted" { "None yet. Start with a short hello, then the first question." } } @else { table { tbody {
            @for (i, s) in content.steps.iter().enumerate() { tr {
                td class="wide" { b { (i + 1) ". " (s.text) }
                    div class="muted small" {
                        (s.kind.label())
                        @for (n, o) in s.options.iter().enumerate() { @if n == 0 { ": " } @else { ", " } (o.text) @if let Some(to) = goto_text(content, o.goto) { " → " (to) } }
                        @if let Some(to) = goto_text(content, s.goto) { ". Then " (to) }
                    }
                }
                td { div class="row steady" {
                    form method="post" action={ (here) "/steps/" (s.id) "/up" } { button class="btn" disabled[i == 0] aria-label={ "Move step " (i + 1) " up" } { "↑" } }
                    form method="post" action={ (here) "/steps/" (s.id) "/down" } { button class="btn" disabled[i + 1 == last] aria-label={ "Move step " (i + 1) " down" } { "↓" } }
                    a class="btn" href={ (here) "/steps/" (s.id) } { "Edit" }
                } }
            } }
        } } }
    } }
}

/// Where unfinished chats stopped, most often first.
fn stops(chats: &[Chat]) -> Vec<(&str, usize)> {
    let mut stops: Vec<(&str, usize)> = Vec::new();
    for line in chats.iter().filter(|c| !c.done).filter_map(|c| c.lines.last()) {
        let name = if line.label.is_empty() { &line.said } else { &line.label };
        match stops.iter_mut().find(|(n, _)| n == name) { Some(found) => found.1 += 1, None => stops.push((name, 1)) }
    }
    stops.sort_by_key(|s| std::cmp::Reverse(s.1));
    stops
}

fn answers(app: &App, form: &Form, chats: &[Chat]) -> Markup {
    let here = format!("/chats/{}", form.id);
    let done = chats.iter().filter(|c| c.done).count();
    let stops = stops(chats);
    html! {
        div class="stats" {
            (stat("Started", &chats.len().to_string()))
            (stat("Finished", &done.to_string()))
            (stat("Share that finished", &percent(done, chats.len())))
        }
        @if !stops.is_empty() { div class="card scroll" {
            h2 { "Where people stopped" }
            table { thead { tr { th { "At the question" } th class="num" { "People" } } }
                tbody { @for (name, n) in stops.iter().take(5) { tr { td { (name) } td class="num" { (n) } } } } }
            p class="muted small" { "If many stop at one question, ask it later or leave it out." }
        } }
        h2 { "Answers, newest first" }
        @for chat in chats.iter().rev().take(MOST_SHOWN) { div class="card" {
            div class="row between" {
                h2 { (time(&app.config, chat.updated)) }
                @if chat.done { (badge("up", "✓", "Finished")) } @else { (badge("retry", "…", "Not finished")) }
                span class="spacer" {}
                a class="btn danger" href={ (here) "/answers/" (chat.id) "/delete" } { "Delete" }
            }
            dl class="facts" { @for (line, answer) in chat.answers() {
                dt { @if line.label.is_empty() { (line.said) } @else { (line.label) } } dd { (answer) }
            } }
        } }
        @if chats.len() > MOST_SHOWN { p class="muted small" { "These are the newest " (MOST_SHOWN) " of " (chats.len()) ". The spreadsheet has them all." } br; }
        a class="btn" href={ (here) "/export.csv" } { "Download as spreadsheet (CSV)" }
    }
}

fn show_form(app: &App, headers: &HeaderMap, user: &User, id: u64, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let (form, chats) = app.db.read(|r| Ok((find(r, id)?, load_chats(r, id)?)))?;
    let here = format!("/chats/{id}");
    let address = format!("{}/c/{}", site(app, headers), form.code);
    let actions = html! { div class="row" {
        a class="btn" href={ (here) "/edit" } { "Edit texts" }
        form method="post" action={ (here) "/copy" } { button class="btn" { "Copy" } }
        @if form.open { form method="post" action={ (here) "/close" } { button class="btn" { "Close" } } }
        @else { form method="post" action={ (here) "/open" } { button class="btn primary" { "Open" } } }
        a class="btn danger" href={ (here) "/delete" } { "Delete" }
    } };
    let on_site = format!("<iframe src=\"{address}\" title=\"{}\" style=\"width:100%;height:560px;border:0\"></iframe>", form.content.title.replace('&', "&amp;").replace('"', "&quot;"));
    Ok(page(&form.content.title).show(app, user, html! {
        (heading(&form.content.title, "", actions))
        (error_text(error))
        div class="card" {
            dl class="facts" {
                dt { "Status" } dd { (status(&form)) }
                dt { "Link" } dd { @if form.open { span class="copy" { (address) } } @else { "You get it when the chat is open" } }
            }
            @if form.open { details { summary { "Put it on a website" }
                @if app.config.server.websites.is_empty() {
                    p class="muted" { "First add the website to " b { "websites" } " under [server] in client.toml and start the program again." }
                } @else {
                    p class="muted small" { "Paste this into the page. It works on " (app.config.server.websites.join(", ")) }
                    p class="copy" { (on_site) }
                }
            } }
        }
        @if chats.is_empty() { (steps(&form)) } @else {
            details { summary { "Change the steps" } br; (steps(&form)) } br;
            (answers(app, &form, &chats))
        }
        p class="muted small" { "Chats that nobody finished are deleted after " (UNFINISHED_DAYS) " days." }
    }))
}

async fn form_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    show_form(&app, &headers, &user, id, "")
}

#[derive(Deserialize, Default)]
struct TextsForm {
    title: String,
    ending: String,
}

fn texts_form(app: &App, user: &User, form: &TextsForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit texts" } else { "New chat form" };
    let back = id.map_or_else(|| "/chats".into(), |id| format!("/chats/{id}"));
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Title", "title", &form.title).hint("Shown in the browser tab, like \"Get a quote\""))
            (textarea("Last message", "ending", &form.ending, "What the chat says at the end, like when you'll call back (optional)"))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(texts_form(&app, &user, &TextsForm::default(), None, ""))
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, axum::Form(form): axum::Form<TextsForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    Ok(match create(&app, &user, Content { title: form.title.clone(), ending: form.ending.clone(), steps: vec![] }) {
        Ok(made) => Redirect::to(&format!("/chats/{}/steps/new", made.id)).into_response(),
        Err(e) => (e.status, texts_form(&app, &user, &form, None, &e.message)).into_response(),
    })
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let content = load(&app, id)?.content;
    Ok(texts_form(&app, &user, &TextsForm { title: content.title, ending: content.ending }, Some(id), ""))
}

async fn edit_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, axum::Form(form): axum::Form<TextsForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let saved = change(&app, &user, id, |content| {
        (content.title, content.ending) = (form.title.clone(), form.ending.clone());
        Ok(())
    });
    Ok(match saved {
        Ok(_) => Redirect::to(&format!("/chats/{id}")).into_response(),
        Err(e) => (e.status, texts_form(&app, &user, &form, Some(id), &e.message)).into_response(),
    })
}

/// A drop-down with all steps. An empty value is "next".
fn goto_select(name: &str, content: &Content, chosen: Goto, none: &str, label: &str) -> Markup {
    html! { select name=(name) aria-label=[(!label.is_empty()).then_some(label)] {
        option value="" { (none) }
        @for (i, s) in content.steps.iter().enumerate() {
            option value=(s.id) selected[chosen == Some(s.id)] { "Step " (i + 1) ": " (s.text.chars().take(40).collect::<String>()) }
        }
        option value="0" selected[chosen == Some(END)] { "The end" }
    } }
}

/// `s.id` is 0 for a new step.
fn step_form(app: &App, user: &User, form: &Form, s: &Step, error: &str) -> Markup {
    let title = if s.id == 0 { "New step" } else { "Edit step" };
    let back = format!("/chats/{}", form.id);
    let kinds = Kind::ALL.map(|(_, key, label)| (key, label));
    let delete = html! { @if s.id != 0 { a class="btn danger" href={ (back) "/steps/" (s.id) "/delete" } { "Delete" } } };
    // Two empty rows are always left over for more buttons.
    let rows = (s.options.len() + 2).clamp(4, MOST_OPTIONS);
    page(title).show(app, user, html! {
        (heading(title, "", delete))
        form method="post" class="card narrow" {
            (textarea("What the chat says", "text", &s.text, "Write {Name} to use the answer with the short name \"Name\""))
            (select("What people do", "kind", &kinds, s.kind.key()))
            (field("Short name of the answer", "label", &s.label).hint("Like Name or Phone. Used in the list of answers.").optional())
            fieldset {
                legend { "Buttons" span class="muted small" { " Only for \"Buttons to choose from\". Each can lead to its own step." } }
                div class="jump-rows" { @for i in 0..rows {
                    @let option = s.options.get(i);
                    input name={ "option-" (i) } value=(option.map_or("", |o| &o.text)) maxlength="80" aria-label={ "Button " (i + 1) } autocomplete="off";
                    (goto_select(&format!("goto-{i}"), &form.content, option.and_then(|o| o.goto), "As below", &format!("Button {} leads to", i + 1)))
                } }
            }
            label { "After this" (goto_select("goto", &form.content, s.goto, "The next step", "")) }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

/// The step as typed.
fn typed_step(id: u64, sent: &HashMap<String, String>) -> Step {
    let value = |name: &str| sent.get(name).cloned().unwrap_or_default();
    let options = (0..MOST_OPTIONS)
        .map(|i| Choice { text: value(&format!("option-{i}")), goto: value(&format!("goto-{i}")).parse().ok() })
        .filter(|o| !o.text.trim().is_empty()).collect();
    let kind = Kind::ALL.iter().find(|k| k.1 == value("kind")).map_or(Kind::Text, |k| k.0);
    Step { id, text: value("text"), kind, label: value("label"), options, goto: value("goto").parse().ok() }
}

async fn new_step(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(step_form(&app, &user, &load(&app, id)?, &typed_step(0, &HashMap::new()), ""))
}

fn position(content: &Content, step: u64) -> Result<usize> {
    require(content.steps.iter().position(|s| s.id == step), "Step")
}

async fn edit_step(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let form = load(&app, id)?;
    let at = position(&form.content, step)?;
    Ok(step_form(&app, &user, &form, &form.content.steps[at], ""))
}

/// `step` is 0 for a new one.
fn save_step(app: &App, user: &User, id: u64, step: u64, sent: &HashMap<String, String>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let new = typed_step(step, sent);
    let saved = change(app, user, id, |content| {
        if step == 0 { content.steps.push(new.clone()) } else { let at = position(content, step)?; content.steps[at] = new.clone(); }
        Ok(())
    });
    Ok(match saved {
        Ok(_) => Redirect::to(&format!("/chats/{id}")).into_response(),
        Err(e) => (e.status, step_form(app, user, &load(app, id)?, &new, &e.message)).into_response(),
    })
}

type Sent = axum::Form<HashMap<String, String>>;

async fn new_step_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, axum::Form(sent): Sent) -> PageResult<Response> {
    save_step(&app, &user, id, 0, &sent)
}

async fn edit_step_send(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>, axum::Form(sent): Sent) -> PageResult<Response> {
    save_step(&app, &user, id, step, &sent)
}

/// Moves a step by one place. At the end of the list nothing happens.
fn move_step(app: &App, user: &User, id: u64, step: u64, down: bool) -> PageResult<Redirect> {
    change(app, user, id, |content| {
        let at = position(content, step)?;
        let to = if down { at + 1 } else { at.saturating_sub(1) };
        if to < content.steps.len() {
            content.steps.swap(at, to);
        }
        Ok(())
    })?;
    Ok(Redirect::to(&format!("/chats/{id}")))
}

async fn step_up(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Redirect> {
    move_step(&app, &user, id, step, false)
}

async fn step_down(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Redirect> {
    move_step(&app, &user, id, step, true)
}

async fn delete_step(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let content = load(&app, id)?.content;
    let s = &content.steps[position(&content, step)?];
    let text = format!("\"{}\" Buttons that lead here will go to the next step instead. Old answers stay.", s.text);
    Ok(page("Delete step").show(&app, &user, confirm("Delete this step?", &text, "Delete", &format!("/chats/{id}"))))
}

async fn delete_step_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> {
    let done = change(&app, &user, id, |content| { let at = position(content, step)?; content.steps.remove(at); Ok(()) });
    after_action(&app, &headers, &user, id, done)
}

/// Back to the chat form, with the reason when something wasn't possible.
fn after_action(app: &App, headers: &HeaderMap, user: &User, id: u64, done: Result<Form>) -> PageResult<Response> {
    Ok(match done {
        Ok(_) => Redirect::to(&format!("/chats/{id}")).into_response(),
        Err(e) => (e.status, show_form(app, headers, user, id, &e.message)?).into_response(),
    })
}

async fn open_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after_action(&app, &headers, &user, id, set_open(&app, &user, id, true))
}

async fn close_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after_action(&app, &headers, &user, id, set_open(&app, &user, id, false))
}

async fn copy_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    Ok(Redirect::to(&format!("/chats/{}", copy(&app, &user, id)?.id)))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let (form, n) = app.db.read(|r| Ok((find(r, id)?, load_chats(r, id)?.len())))?;
    let text = format!("The chat form and its {n} chats are deleted, and the link stops working. This can't be undone. Closing keeps everything.");
    Ok(page("Delete chat form").show(&app, &user, confirm(&format!("Delete {}?", form.content.title), &text, "Delete", &format!("/chats/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove(&app, &user, id)?;
    Ok(Redirect::to("/chats"))
}

async fn delete_chat(State(app): State<App>, Visitor(user): Visitor, Path((id, _)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(page("Delete answers").show(&app, &user, confirm("Delete this person's answers?", "This can't be undone.", "Delete", &format!("/chats/{id}"))))
}

async fn delete_chat_send(State(app): State<App>, Visitor(user): Visitor, Path((id, chat)): Path<(u64, u64)>) -> PageResult<Redirect> {
    remove_chat(&app, &user, id, chat)?;
    Ok(Redirect::to(&format!("/chats/{id}")))
}

/// One column for each step that asks something now.
async fn export(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let (form, chats) = app.db.read(|r| Ok((find(r, id)?, load_chats(r, id)?)))?;
    let steps: Vec<&Step> = form.content.steps.iter().filter(|s| s.kind != Kind::Say).collect();
    let titles: String = steps.iter().map(|s| format!(",{}", quoted(s.heading()))).collect();
    let config = &app.config;
    Ok(csv_file("chats.csv", &format!("Time,Finished{titles}"), chats.iter().map(|chat| {
        let answer = |s: &&Step| chat.answers().rev().find(|(l, _)| l.step == s.id).map_or("", |(_, a)| a);
        [Plain(quoted(&time(config, chat.updated))), Plain(if chat.done { "yes" } else { "no" }.into())].into_iter()
            .chain(steps.iter().map(|s| Text(answer(s)))).collect()
    })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/chats", get(list_page))
        .route("/chats/new", get(new_page).post(new_send))
        .route("/chats/{id}", get(form_page))
        .route("/chats/{id}/edit", get(edit_page).post(edit_send))
        .route("/chats/{id}/copy", post(copy_send))
        .route("/chats/{id}/open", post(open_send))
        .route("/chats/{id}/close", post(close_send))
        .route("/chats/{id}/delete", get(delete_page).post(delete_send))
        .route("/chats/{id}/export.csv", get(export))
        .route("/chats/{id}/answers/{chat}/delete", get(delete_chat).post(delete_chat_send))
        .route("/chats/{id}/steps/new", get(new_step).post(new_step_send))
        .route("/chats/{id}/steps/{step}", get(edit_step).post(edit_step_send))
        .route("/chats/{id}/steps/{step}/up", post(step_up))
        .route("/chats/{id}/steps/{step}/down", post(step_down))
        .route("/chats/{id}/steps/{step}/delete", get(delete_step).post(delete_step_send))
}

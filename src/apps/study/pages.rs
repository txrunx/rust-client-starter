//! The web pages of the notebooks.

use super::*;
use crate::clock::time;
use crate::export::{csv_file, Cell};
use crate::shelf::{Doc, Kind};
use crate::shelf_pages::{forms, passages, sources, table, take_files, Wrong};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, stat, textarea, Page, PageResult, Visitor};
use axum::extract::{Multipart, Query};
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use cards::Mark;
use maud::{html, Markup, PreEscaped};
use pulldown_cmark::{html::push_html, Event, Options, Parser, Tag, TagEnd};

pub const MENU: (&str, &str, Role) = ("/study", "Notebooks", Role::Viewer);

type Fields = Vec<(String, String)>;

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn one<'a>(form: &'a Fields, name: &str) -> &'a str { form.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn chosen(form: &Fields) -> Vec<u64> { form.iter().filter(|f| f.0 == "doc").filter_map(|f| f.1.parse().ok()).collect() }

/// Markdown without pictures, links and HTML, since a source could have smuggled them in.
fn shown(text: &str) -> Markup {
    let events = Parser::new_ext(text, Options::ENABLE_TABLES).filter_map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        Event::Start(Tag::Link { .. } | Tag::Image { .. }) | Event::End(TagEnd::Link | TagEnd::Image) => None,
        other => Some(other),
    });
    let mut out = String::new();
    push_html(&mut out, events);
    PreEscaped(out)
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<(Book, usize, cards::Standing)> = app.db.read(|r| r.list::<Book>(BOOKS)?.into_iter().filter(|b| b.is_seen_by(&user)).map(|b| Ok((app.apps.study.shelf.docs(r, b.id)?.len(), cards::standing(&app, r, user.id, b.id)?, b))).map(|x: Result<_>| x.map(|(d, s, b)| (b, d, s))).collect())?;
    let is_editor = user.need(Role::Editor).is_ok();
    Ok(Page { title: "Notebooks", current: MENU.0, refresh_secs: None }.show(&app, &user, html! {
        (heading("Notebooks", "Ask your own sources, write from them and practise", html! { @if is_editor { a class="btn primary" href="/study/new" { "New notebook" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No notebooks yet" } p class="muted" { @if is_editor { "Put reports, lessons or web pages into one, and ask what you want to know." } @else { "When someone shares a notebook, it is here." } } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Notebook" } th { "Who sees it" } th class="num" { "Documents" } th class="num" { "Cards" } th class="num" { "To practise" } } }
            tbody { @for (b, docs, s) in &all { tr {
                td { a href={ "/study/" (b.id) } { (b.name) } } td { (if b.shared { "Everyone here" } else { "Only you" }) }
                td class="num" { (docs) } td class="num" { (s.all) } td class="num" { @if s.due > 0 { a href={ "/study/" (b.id) "/practice" } { (s.due) } } @else { "0" } }
            } } }
        } } }
    }))
}

// ---- Settings ----

fn settings_view(app: &App, user: &User, id: Option<u64>, form: (&str, &str, bool), error: &str) -> Markup {
    let title = if id.is_some() { "Settings" } else { "New notebook" };
    Page { title, current: MENU.0, refresh_secs: None }.show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/study/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card narrow" {
            (field("Name", "name", form.0).hint("Like \"First aid course\" or \"Market reports 2026\"."))
            (textarea("What it is for", "about", form.1, "Who reads it and what they want to know or learn. The AI follows it (optional)."))
            (checkbox("Share it. Everyone with an account here can ask and practise, and editors can change it", "shared", form.2))
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Create" }) } a class="btn" href=(id.map_or("/study".into(), |id| format!("/study/{id}"))) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Editor)?; Ok(settings_view(&app, &user, None, ("", "", false), "")) }
async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let b = change(&app, &user, id)?; Ok(settings_view(&app, &user, Some(id), (&b.name, &b.about, b.shared), "")) }

fn save_settings(app: &App, user: &User, id: Option<u64>, form: &Fields) -> PageResult<Response> {
    let shared = !one(form, "shared").is_empty();
    match save(app, user, id, one(form, "name"), one(form, "about"), shared) {
        Ok(b) => Ok(go(format!("/study/{}", b.id))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, settings_view(app, user, id, (one(form, "name"), one(form, "about"), shared), &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Fields>) -> PageResult<Response> { save_settings(&app, &user, None, &form) }
async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> { save_settings(&app, &user, Some(id), &form) }

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let book = change(&app, &user, id)?;
    Ok(Page { title: "Delete notebook", current: MENU.0, refresh_secs: None }.show(&app, &user, confirm("Delete notebook", &format!("\"{}\" with its documents, notes, cards and everyone's questions and progress will be deleted.", book.name), "Delete", &format!("/study/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/study")) }

// ---- One notebook ----

fn frame(app: &App, user: &User, book: &Book, tab: &str, refresh: bool, body: Markup) -> Markup {
    let here = format!("/study/{}", book.id);
    let tabs = [("", "Ask"), ("/documents", "Documents"), ("/notes", "Notes"), ("/cards", "Cards"), ("/practice", "Practise")];
    Page { title: &book.name, current: MENU.0, refresh_secs: refresh.then_some(3) }.show(app, user, html! {
        (heading(&book.name, if book.shared { "Everyone here sees it" } else { "Only you see it" }, html! { @if book.is_changed_by(user) { a class="btn" href={ (here) "/edit" } { "Settings" } } }))
        div class="tabs below" { @for (path, label) in tabs { a href={ (here) (path) } aria-current=[(path == tab).then_some("page")] { (label) } } }
        (body)
    })
}

fn ask_form(action: &str, typed: &str, tutor: Option<bool>, error: &str) -> Markup {
    html! { form method="post" action=(action) class="card" {
        label { "Your question" textarea name="question" rows="2" maxlength=(LONGEST) required { (typed) } }
        @if let Some(tutor) = tutor { (checkbox("Teach me: lead me to the answer step by step", "tutor", tutor)) }
        (error_text(error)) button class="btn primary" { "Ask" }
    } }
}

fn book_view(app: &App, user: &User, id: u64, typed: (&str, bool), error: &str) -> Result<Markup> {
    let book = see(app, user, id)?;
    let (mut threads, docs) = app.db.read(|r| Ok((r.list::<Thread>(THREADS)?.into_iter().filter(|t| t.book == id && t.user == user.id).collect::<Vec<_>>(), app.apps.study.shelf.docs(r, id)?)))?;
    threads.sort_by_key(|t| std::cmp::Reverse(t.updated));
    let here = format!("/study/{id}");
    Ok(frame(app, user, &book, "", false, html! {
        @if docs.is_empty() { div class="card empty" { h2 { "There is nothing to ask yet" } p class="muted" { @if book.is_changed_by(user) { "First " a href={ (here) "/documents" } { "add documents" } "." } @else { "The documents are still missing." } } } }
        @else { (ask_form(&format!("{here}/ask"), typed.0, Some(typed.1), error)) }
        @if !threads.is_empty() { div class="card scroll" { table { thead { tr { th { "Your questions" } th { "Last" } } } tbody { @for t in threads.iter().take(100) { tr {
            td { a href={ (here) "/threads/" (t.id) } { (t.turns.first().map_or("", |t| &t.question).chars().take(120).collect::<String>()) } @if t.tutor { " " span class="muted small" { "Lesson" } } } td { (time(&app.config, t.updated)) }
        } } } } } p class="muted small" { "Only you see your questions." } }
    }))
}

async fn book_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(book_view(&app, &user, id, ("", false), "")?) }

async fn ask_new(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let (question, tutor) = (one(&form, "question"), !one(&form, "tutor").is_empty());
    match think::ask(&app, &user, id, 0, tutor, question) {
        Ok((thread, _)) => Ok(go(format!("/study/{id}/threads/{thread}"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, book_view(&app, &user, id, (question, tutor), &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

fn thread_of(app: &App, user: &User, book: u64, id: u64) -> Result<Thread> { app.db.read(|r| require(r.get::<Thread>(THREADS, id)?.filter(|t| t.book == book && t.user == user.id), "Conversation")) }

fn thread_view(app: &App, user: &User, id: u64, thread: u64, typed: &str, error: &str) -> Result<Markup> {
    let (book, thread) = (see(app, user, id)?, thread_of(app, user, id, thread)?);
    let here = format!("/study/{id}/threads/{}", thread.id);
    let can_change = book.is_changed_by(user);
    Ok(frame(app, user, &book, "", thread.is_answering(), html! {
        div class="talk below" { @for (n, t) in thread.turns.iter().enumerate() {
            p class="mine" { (t.question) }
            @if t.answer.is_empty() { p class="muted" { "Reading the sources…" } } @else {
                p { (t.answer) } (sources(&t.sources))
                @if can_change && !t.failed { form method="post" action={ (here) "/keep" } class="by" { button class="link" name="turn" value=(n) { "Keep as a note" } } }
            }
        } }
        @if !thread.is_answering() { (ask_form(&here, typed, None, error)) }
        div class="row" { a class="btn" href={ "/study/" (id) } { "New question" } form method="post" action={ (here) "/delete" } { button class="btn danger" { "Delete" } } }
    }))
}

async fn thread_page(State(app): State<App>, Visitor(user): Visitor, Path((id, thread)): Path<(u64, u64)>) -> PageResult { Ok(thread_view(&app, &user, id, thread, "", "")?) }

async fn ask_more(State(app): State<App>, Visitor(user): Visitor, Path((id, thread)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> {
    match think::ask(&app, &user, id, thread, false, one(&form, "question")) {
        Ok(_) => Ok(go(format!("/study/{id}/threads/{thread}"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, thread_view(&app, &user, id, thread, one(&form, "question"), &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn thread_delete(State(app): State<App>, Visitor(user): Visitor, Path((id, thread)): Path<(u64, u64)>) -> PageResult<Response> {
    let thread = thread_of(&app, &user, id, thread)?;
    app.db.write(|w| w.delete(THREADS, thread.id))?;
    Ok(go(format!("/study/{id}")))
}

async fn keep(State(app): State<App>, Visitor(user): Visitor, Path((id, thread)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> {
    let turn = require(one(&form, "turn").parse().ok().and_then(|n: usize| thread_of(&app, &user, id, thread).ok()?.turns.get(n).cloned()).filter(|t| !t.answer.is_empty()), "Answer")?;
    let note = save_note(&app, &user, id, 0, &turn.question.chars().take(150).collect::<String>(), &turn.answer, turn.sources)?;
    Ok(go(format!("/study/{id}/notes/{}", note.id)))
}

// ---- Documents ----

fn docs_view(app: &App, user: &User, id: u64, wrong: Wrong) -> Result<Markup> {
    let book = see(app, user, id)?;
    let docs = app.db.read(|r| app.apps.study.shelf.docs(r, id))?;
    let (here, can_change) = (format!("/study/{id}"), book.is_changed_by(user));
    Ok(frame(app, user, &book, "/documents", docs.iter().any(|d| d.is_reading), html! {
        @if docs.is_empty() { div class="card empty" { h2 { "No documents yet" } p class="muted" { "Add a file, a web page or a text." } } } @else { (table(app, &here, &docs, can_change)) }
        @if can_change { (forms(&here, wrong)) }
    }))
}

async fn docs_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(docs_view(&app, &user, id, ("", "", ""))?) }

fn added(app: &App, user: &User, id: u64, form: &str, typed: &str, result: Result<()>) -> PageResult<Response> {
    match result { Ok(()) => Ok(go(format!("/study/{id}/documents"))), Err(e) => Ok((e.status, docs_view(app, user, id, (form, typed, &e.message))?).into_response()) }
}

async fn files_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, form: Multipart) -> PageResult<Response> {
    change(&app, &user, id)?;
    let result = take_files(&app, &app.apps.study.shelf, id, form).await;
    added(&app, &user, id, "files", "", result)
}

async fn website_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    change(&app, &user, id)?;
    let url = one(&form, "url");
    let result = app.apps.study.shelf.add_website(&app, id, url, one(&form, "pages").parse().unwrap_or(0)).map(|_| ());
    added(&app, &user, id, "website", url, result)
}

async fn text_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    change(&app, &user, id)?;
    let result = app.apps.study.shelf.add_text(&app, id, one(&form, "name"), one(&form, "text")).map(|_| ());
    added(&app, &user, id, "text", one(&form, "text"), result)
}

async fn doc_page(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>) -> PageResult {
    let (book, shelf) = (see(&app, &user, id)?, &app.apps.study.shelf);
    let (doc, all) = app.db.read(|r| { let doc = shelf.doc(r, id, doc)?; let all = shelf.text_of(r, &doc)?; Ok((doc, all)) })?;
    Ok(frame(&app, &user, &book, "/documents", doc.is_reading, passages(&doc, &all)))
}

async fn doc_form(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> {
    change(&app, &user, id)?;
    let shelf = &app.apps.study.shelf;
    if one(&form, "what") == "again" { let doc: Doc = app.db.read(|r| shelf.doc(r, id, doc))?; if doc.kind == Kind::Website { shelf.begin(&app, doc); } } else { shelf.remove(&app, id, doc)?; }
    Ok(go(format!("/study/{id}/documents")))
}

// ---- Notes ----

/// Boxes to choose the documents that are read. All are chosen first.
fn doc_boxes(docs: &[Doc], form: Option<&Fields>) -> Markup {
    let ticked = form.map(chosen);
    html! { fieldset { legend { "Read these documents" } @for d in docs.iter().filter(|d| d.passages > 0) { label class="check" { input type="checkbox" name="doc" value=(d.id) checked[ticked.as_ref().is_none_or(|t| t.contains(&d.id))]; (d.name) } } } }
}

fn notes_view(app: &App, user: &User, id: u64, form: Option<&Fields>, error: &str) -> Result<Markup> {
    let book = see(app, user, id)?;
    let (all, docs) = app.db.read(|r| Ok((notes(r, id)?, app.apps.study.shelf.docs(r, id)?)))?;
    let here = format!("/study/{id}/notes");
    let typed = |name: &str| form.map_or("", |f| one(f, name));
    let kinds: Vec<(&str, &str)> = think::KINDS.iter().map(|k| (k.0, k.0)).chain([("", "Something else, described below")]).collect();
    Ok(frame(app, user, &book, "/notes", all.iter().any(|n| n.is_writing), html! {
        @if book.is_changed_by(user) {
            form method="post" action=(here) class="card" { h2 { "Let the AI write" }
                @if docs.iter().all(|d| d.passages == 0) { p class="muted" { "First add documents." } } @else {
                    (select("What", "kind", &kinds, if form.is_some() { typed("kind") } else { think::KINDS[0].0 }))
                    (textarea("What matters to you", "wish", typed("wish"), "Like \"for customers, at most one page\" (optional)."))
                    (doc_boxes(&docs, form)) (error_text(error))
                    div class="row" { button class="btn primary" { "Write it" } a class="btn" href={ (here) "/new" } { "Write one yourself" } }
                } }
        }
        @if all.is_empty() { div class="card empty" { p class="muted" { "No notes yet." } } } @else { div class="card scroll" { table { thead { tr { th { "Note" } th { "By" } th { "Changed" } } } tbody { @for n in &all { tr {
            td { a href={ (here) "/" (n.id) } { (n.title) } @if n.is_writing { " " (badge("retry", "…", "Being written")) } @if !n.problem.is_empty() { p class="error" { (n.problem) } } } td { (n.by) } td { (time(&app.config, n.updated)) }
        } } } } } }
    }))
}

async fn notes_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(notes_view(&app, &user, id, None, "")?) }

async fn notes_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    match think::write_note(&app, &user, id, &chosen(&form), one(&form, "kind"), one(&form, "wish")) {
        Ok(_) => Ok(go(format!("/study/{id}/notes"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, notes_view(&app, &user, id, Some(&form), &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

fn note_of(app: &App, user: &User, id: u64, note: u64) -> Result<(Book, Note)> {
    let book = see(app, user, id)?;
    Ok((book, app.db.read(|r| require(r.get::<Note>(NOTES, note)?.filter(|n| n.book == id), "Note"))?))
}

async fn note_page(State(app): State<App>, Visitor(user): Visitor, Path((id, note)): Path<(u64, u64)>) -> PageResult {
    let (book, n) = note_of(&app, &user, id, note)?;
    let here = format!("/study/{id}/notes/{note}");
    Ok(frame(&app, &user, &book, "/notes", n.is_writing, html! {
        article class="card written" { h2 { (n.title) }
            @if n.is_writing { p class="muted" { "The AI reads the documents and writes. This takes a minute or two." } } @else if !n.problem.is_empty() { p class="error" { (n.problem) } }
            (shown(&n.text)) (sources(&n.sources)) }
        div class="row" { @if !n.text.is_empty() { a class="btn" href={ (here) "/file" } { "Download" } }
            @if book.is_changed_by(&user) && !n.is_writing {
                @if !n.text.is_empty() { a class="btn" href={ (here) "/edit" } { "Edit" } }
                form method="post" action=(here) class="row" { @if !n.text.is_empty() { button class="btn" name="what" value="source" { "Add to the documents" } } button class="btn danger" name="what" value="delete" { "Delete" } }
            } }
    }))
}

async fn note_do(State(app): State<App>, Visitor(user): Visitor, Path((id, note)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> {
    change(&app, &user, id)?;
    let (_, note) = note_of(&app, &user, id, note)?;
    if one(&form, "what") == "source" { app.apps.study.shelf.add_text(&app, id, &note.title, &crate::cited::without_numbers(&note.text))?; return Ok(go(format!("/study/{id}/documents"))) }
    app.db.write(|w| w.delete(NOTES, note.id))?;
    Ok(go(format!("/study/{id}/notes")))
}

async fn note_file(State(app): State<App>, Visitor(user): Visitor, Path((id, note)): Path<(u64, u64)>) -> PageResult<Response> {
    let (_, n) = note_of(&app, &user, id, note)?;
    let mut out = format!("# {}\n\n{}\n", n.title, n.text);
    if !n.sources.is_empty() { out += "\n## Sources\n\n"; }
    for (i, s) in n.sources.iter().enumerate() { out += &format!("{}. {}\n", i + 1, [&s.name, &s.place, &s.url].into_iter().map(String::as_str).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ")); }
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"note.md\"")], out).into_response())
}

fn note_view(app: &App, user: &User, book: &Book, title: &str, body: &str, error: &str) -> Markup {
    frame(app, user, book, "/notes", false, html! { form method="post" class="card" {
        (field("Title", "title", title))
        label { "Text" span class="muted small" { "Simple Markdown: # for a heading, - for a list, **bold**." } textarea name="text" rows="16" required { (body) } }
        (error_text(error)) div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/study/" (book.id) "/notes" } { "Cancel" } }
    } })
}

async fn note_new(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let book = change(&app, &user, id)?; Ok(note_view(&app, &user, &book, "", "", "")) }
async fn note_edit(State(app): State<App>, Visitor(user): Visitor, Path((id, note)): Path<(u64, u64)>) -> PageResult { let book = change(&app, &user, id)?; let (_, n) = note_of(&app, &user, id, note)?; Ok(note_view(&app, &user, &book, &n.title, &n.text, "")) }

fn save_note_form(app: &App, user: &User, id: u64, note: u64, form: &Fields) -> PageResult<Response> {
    let book = change(app, user, id)?;
    match save_note(app, user, id, note, one(form, "title"), one(form, "text"), vec![]) {
        Ok(n) => Ok(go(format!("/study/{id}/notes/{}", n.id))),
        Err(e) => Ok((e.status, note_view(app, user, &book, one(form, "title"), one(form, "text"), &e.message)).into_response()),
    }
}

async fn note_new_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> { save_note_form(&app, &user, id, 0, &form) }
async fn note_edit_form(State(app): State<App>, Visitor(user): Visitor, Path((id, note)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> { save_note_form(&app, &user, id, note, &form) }

// ---- Cards ----

fn cards_view(app: &App, user: &User, id: u64, form: Option<&Fields>, error: &str) -> Result<Markup> {
    let book = see(app, user, id)?;
    let (all, docs) = app.db.read(|r| Ok((cards::of(r, id)?, app.apps.study.shelf.docs(r, id)?)))?;
    let (here, can_change) = (format!("/study/{id}/cards"), book.is_changed_by(user));
    // Only those who made the notebook see how the others are doing.
    let people: Vec<(String, cards::Standing)> = if book.owner == user.id && book.shared && !all.is_empty() {
        app.db.read(|r| crate::auth::accounts(r)?.into_iter().map(|(who, name)| Ok((name, cards::standing(app, r, who, id)?))).filter(|x: &Result<(String, cards::Standing)>| x.as_ref().map_or(true, |x| x.1.begun > 0)).collect())?
    } else { vec![] };
    Ok(frame(app, user, &book, "/cards", book.is_making, html! {
        @if can_change { form method="post" action=(here) class="card" { h2 { "Let the AI make cards" }
            @if book.is_making { p class="muted" { "The AI is making cards. This takes a minute or two." } }
            @else if docs.iter().all(|d| d.passages == 0) { p class="muted" { "First add documents." } } @else {
                @if !book.problem.is_empty() { p class="error" { (book.problem) } }
                (select("How many", "number", &[("10", "10"), ("20", "20"), ("40", "40")], form.map_or("20", |f| one(f, "number"))))
                (textarea("What matters to you", "wish", form.map_or("", |f| one(f, "wish")), "Like \"only chapter 3\" or \"for beginners\" (optional)."))
                (doc_boxes(&docs, form)) (error_text(error)) button class="btn primary" { "Make them" }
            } } }
        @if !people.is_empty() { div class="card scroll" { h2 { "How it is going" } table { thead { tr { th { "Who" } th class="num" { "Begun" } th class="num" { "Known" } th class="num" { "Right" } } } tbody { @for (name, s) in &people { tr {
            td { (name) } td class="num" { (s.begun) " of " (s.all) } td class="num" { (s.known) } td class="num" { (percent(s)) }
        } } } } p class="muted small" { "Known means that a card was remembered after at least a week. The people who practise are told that you see this." } } }
        @if all.is_empty() { div class="card empty" { p class="muted" { "No cards yet." } } } @else {
            div class="row below" { a class="btn primary" href={ "/study/" (id) "/practice" } { "Practise" } a class="btn" href={ (here) "/file" } { "Download" } @if can_change { a class="btn" href={ (here) "/new" } { "New card" } } }
            div class="card scroll" { table { thead { tr { th { "Question" } th { "Answer" } } } tbody { @for c in &all { tr { td { @if can_change { a href={ (here) "/" (c.id) } { (c.question) } } @else { (c.question) } } td { (c.answer) } } } } } }
        }
    }))
}

fn percent(s: &cards::Standing) -> String { if s.times == 0 { "–".into() } else { format!("{} %", (s.times - s.missed) * 100 / s.times) } }

async fn cards_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(cards_view(&app, &user, id, None, "")?) }

async fn cards_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    match think::make_cards(&app, &user, id, &chosen(&form), one(&form, "number").parse().unwrap_or(0), one(&form, "wish")) {
        Ok(_) => Ok(go(format!("/study/{id}/cards"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, cards_view(&app, &user, id, Some(&form), &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

/// Question and answer, as other programs for learning cards read them.
async fn cards_file(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    see(&app, &user, id)?;
    let all = app.db.read(|r| cards::of(r, id))?;
    Ok(csv_file("cards", "question,answer,why", all.iter().map(|c| vec![Cell::Text(&c.question), Cell::Text(&c.answer), Cell::Text(&c.why)])))
}

fn card_view(app: &App, user: &User, book: &Book, card: &Card, error: &str) -> Markup {
    frame(app, user, book, "/cards", false, html! { form method="post" class="card narrow" { h2 { (if card.id == 0 { "New card" } else { "Edit card" }) }
        (textarea("Question", "question", &card.question, ""))
        (textarea("Answer", "answer", &card.answer, ""))
        (textarea("Wrong answers", "wrong", &card.wrong.join("\n"), "One per line, to choose from. Without them, people think of the answer and turn the card over."))
        (textarea("Why", "why", &card.why, "Shown with the answer (optional)."))
        (error_text(error))
        div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/study/" (book.id) "/cards" } { "Cancel" } @if card.id != 0 { button class="btn danger" name="remove" value="yes" formnovalidate { "Delete" } } }
    } })
}

fn save_card(app: &App, user: &User, id: u64, card: u64, form: &Fields) -> PageResult<Response> {
    let book = change(app, user, id)?;
    if card != 0 { app.db.read(|r| require(r.get::<Card>(CARDS, card)?.filter(|c| c.book == id), "Card"))?; }
    if card != 0 && !one(form, "remove").is_empty() { app.db.write(|w| cards::erase(w, card))?; return Ok(go(format!("/study/{id}/cards"))) }
    let new = Card { id: card, question: one(form, "question").into(), answer: one(form, "answer").into(), wrong: one(form, "wrong").lines().map(str::to_owned).collect(), why: one(form, "why").into(), ..Card::default() };
    match cards::save(app, id, card, new.clone()) { Ok(_) => Ok(go(format!("/study/{id}/cards"))), Err(e) => Ok((e.status, card_view(app, user, &book, &new, &e.message)).into_response()) }
}

async fn card_new(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let book = change(&app, &user, id)?; Ok(card_view(&app, &user, &book, &Card::default(), "")) }
async fn card_edit(State(app): State<App>, Visitor(user): Visitor, Path((id, card)): Path<(u64, u64)>) -> PageResult {
    let book = change(&app, &user, id)?;
    let card = app.db.read(|r| require(r.get::<Card>(CARDS, card)?.filter(|c| c.book == id), "Card"))?;
    Ok(card_view(&app, &user, &book, &card, ""))
}
async fn card_new_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> { save_card(&app, &user, id, 0, &form) }
async fn card_edit_form(State(app): State<App>, Visitor(user): Visitor, Path((id, card)): Path<(u64, u64)>, Form(form): Form<Fields>) -> PageResult<Response> { save_card(&app, &user, id, card, &form) }

// ---- Practice ----

#[derive(Deserialize)]
struct Turned { card: Option<u64>, choice: Option<String> }

/// Shows the next card, or the same card with its answer after a choice.
async fn practice_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(turned): Query<Turned>) -> PageResult {
    let book = see(&app, &user, id)?;
    let s = app.db.read(|r| cards::standing(&app, r, user.id, id))?;
    let here = format!("/study/{id}/practice");
    let card: Option<Card> = match turned.card.or(s.next) { Some(c) => app.db.read(|r| r.get::<Card>(CARDS, c))?.filter(|c| c.book == id), None => None };
    let body = html! {
        div class="stats below" { (stat("To do today", &s.due.to_string())) (stat("Known", &format!("{} of {}", s.known, s.all))) (stat("Right", &percent(&s))) }
        @match (&card, &turned.choice) {
            (None, _) => { div class="card empty" { @if s.all == 0 { h2 { "No cards yet" } } @else { h2 { "Done for today" } p class="muted" { "The cards come back when it is time to remember them." } } } }
            (Some(c), None) => { @let choices = cards::choices(c, cards::times(&app, user.id, c.id)?); div class="card practice" { p class="question" { (c.question) }
                form method="get" action=(here) { input type="hidden" name="card" value=(c.id);
                    @if choices.is_empty() { p class="muted" { "Think of the answer first." } button class="btn primary" name="choice" value="" { "Show the answer" } }
                    @else { div class="choices" { @for choice in choices { button class="btn" name="choice" value=(choice) { (choice) } } } }
                } } }
            (Some(c), Some(choice)) => { @let is_quiz = !c.wrong.is_empty(); @let is_right = *choice == c.answer; div class="card practice" { p class="question" { (c.question) }
                @if is_quiz { @if is_right { p { (badge("up", "✓", "Right")) } } @else { p { (badge("down", "✕", "Not right")) " You chose: " (choice) } } }
                p class="answer" { (c.answer) } @if !c.why.is_empty() { p { (c.why) } }
                @if let Some(source) = &c.source { (sources(std::slice::from_ref(source))) }
                form method="post" action=(here) class="row" { input type="hidden" name="card" value=(c.id);
                    @if is_quiz && !is_right { button class="btn primary" name="mark" value="again" autofocus { "Next" } }
                    @else { @for (mark, label, class) in [("again", "Didn't know", "btn"), ("hard", "Hard", "btn"), ("good", "Knew it", "btn primary"), ("easy", "Easy", "btn")] { button class=(class) name="mark" value=(mark) autofocus[mark == "good"] { (label) } } } }
            } }
        }
        @if book.shared && book.owner != user.id { p class="muted small" { "The person who made this notebook sees how many cards you know, but not your questions." } }
    };
    Ok(frame(&app, &user, &book, "/practice", false, body))
}

#[derive(Deserialize)]
struct MarkForm { card: u64, mark: Mark }

async fn practice_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<MarkForm>) -> PageResult<Response> {
    see(&app, &user, id)?;
    app.db.read(|r| require(r.get::<Card>(CARDS, form.card)?.filter(|c| c.book == id), "Card"))?;
    cards::mark(&app, user.id, form.card, form.mark)?;
    Ok(go(format!("/study/{id}/practice")))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/study", get(list_page))
        .route("/study/new", get(new_page).post(new_form))
        .route("/study/{id}", get(book_page))
        .route("/study/{id}/edit", get(edit_page).post(edit_form))
        .route("/study/{id}/delete", get(delete_page).post(delete_form))
        .route("/study/{id}/ask", post(ask_new))
        .route("/study/{id}/threads/{thread}", get(thread_page).post(ask_more))
        .route("/study/{id}/threads/{thread}/delete", post(thread_delete))
        .route("/study/{id}/threads/{thread}/keep", post(keep))
        .route("/study/{id}/documents", get(docs_page))
        .route("/study/{id}/files", post(files_form))
        .route("/study/{id}/website", post(website_form))
        .route("/study/{id}/text", post(text_form))
        .route("/study/{id}/documents/{doc}", get(doc_page).post(doc_form))
        .route("/study/{id}/notes", get(notes_page).post(notes_form))
        .route("/study/{id}/notes/new", get(note_new).post(note_new_form))
        .route("/study/{id}/notes/{note}", get(note_page).post(note_do))
        .route("/study/{id}/notes/{note}/edit", get(note_edit).post(note_edit_form))
        .route("/study/{id}/notes/{note}/file", get(note_file))
        .route("/study/{id}/cards", get(cards_page).post(cards_form))
        .route("/study/{id}/cards/file", get(cards_file))
        .route("/study/{id}/cards/new", get(card_new).post(card_new_form))
        .route("/study/{id}/cards/{card}", get(card_edit).post(card_edit_form))
        .route("/study/{id}/practice", get(practice_page).post(practice_form))
}

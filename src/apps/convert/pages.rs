//! The web pages for documents.

use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::eyes::{fetch_models, MODELS_FROM};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, stat, Page, PageResult, Visitor};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::io::Write;

pub const MENU: [(&str, &str, Role); 3] = [("/convert", "Documents", Role::Viewer), ("/convert/scans", "Reading scans", Role::Admin), ("/convert/key", "For programs", Role::Admin)];
const MOST_SHOWN: usize = 400;
const MOST_ROWS: usize = 100;

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page<'a>(title: &'a str, is_busy: bool) -> Page<'a> { Page { title, current: MENU[0].0, refresh_secs: is_busy.then_some(3) } }

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<(Folder, usize)> = app.db.read(|r| r.list::<Folder>(FOLDERS)?.into_iter().filter(|f| f.shared || f.owner == user.id).map(|f| Ok((docs(r, f.id)?.len(), f))).map(|x: Result<_>| x.map(|(n, f)| (f, n))).collect())?;
    let is_editor = user.need(Role::Editor).is_ok();
    Ok(page("Documents", false).show(&app, &user, html! {
        (heading("Documents", "Turned into clean text, tables and lists", html! { @if is_editor { a class="btn primary" href="/convert/new" { "New folder" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No folders yet" } p class="muted" { @if is_editor { "Make one, and add PDFs, scans or Office files." } @else { "When someone shares a folder, it is here." } } } }
        @else { div class="card scroll" { table { thead { tr { th { "Folder" } th { "Who sees it" } th class="num" { "Documents" } } } tbody { @for (f, n) in &all { tr {
            td { a href={ "/convert/" (f.id) } { (f.name) } } td { (if f.shared { "Everyone here" } else { "Only you" }) } td class="num" { (n) }
        } } } } } }
    }))
}

// ---- Settings of a folder ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct FolderForm { name: String, shared: Option<String> }

fn settings_view(app: &App, user: &User, id: Option<u64>, form: &FolderForm, error: &str) -> Markup {
    let title = if id.is_some() { "Settings" } else { "New folder" };
    page(title, false).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/convert/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card narrow" {
            (field("Name", "name", &form.name).hint("Like \"Invoices of October\" or \"Old manuals\"."))
            (checkbox("Share it. Everyone with an account here can read it, and editors can change it", "shared", form.shared.is_some()))
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Create" }) } a class="btn" href=(id.map_or("/convert".into(), |id| format!("/convert/{id}"))) { "Cancel" } }
        }
    })
}

fn save_settings(app: &App, user: &User, id: Option<u64>, form: &FolderForm) -> PageResult<Response> {
    match save(app, user, id, &form.name, form.shared.is_some()) {
        Ok(f) => Ok(go(format!("/convert/{}", f.id))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, settings_view(app, user, id, form, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Editor)?; Ok(settings_view(&app, &user, None, &FolderForm::default(), "")) }
async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<FolderForm>) -> PageResult<Response> { save_settings(&app, &user, None, &form) }
async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let f = change(&app, &user, id)?; Ok(settings_view(&app, &user, Some(id), &FolderForm { name: f.name, shared: f.shared.then(|| "on".into()) }, "")) }
async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<FolderForm>) -> PageResult<Response> { save_settings(&app, &user, Some(id), &form) }

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let f = change(&app, &user, id)?;
    Ok(page("Delete folder", false).show(&app, &user, confirm("Delete folder", &format!("\"{}\" with all its documents and lists will be deleted.", f.name), "Delete", &format!("/convert/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/convert")) }

// ---- One folder ----

fn stage(d: &Doc) -> Markup {
    match d.stage {
        Stage::Waiting => badge("retry", "…", "Reading"),
        Stage::Failed => badge("down", "✕", "Not read"),
        Stage::Read if d.unread > 0 => badge("retry", "!", "Has scans"),
        Stage::Read if d.is_filling => badge("retry", "…", "Filling in"),
        Stage::Read if !d.fill_problem.is_empty() => badge("retry", "!", "List not filled in"),
        Stage::Read => badge("up", "✓", "Read"),
    }
}

fn value<'a>(d: &'a Doc, f: &Field) -> Option<&'a Entry> { d.values.iter().find(|v| v.name == f.name) }
fn is_open(d: &Doc, f: &Folder) -> bool { f.fields.iter().any(|f| value(d, f).is_some_and(|v| !v.is_sure)) }

fn folder_view(app: &App, user: &User, id: u64, error: &str) -> Result<Markup> {
    let folder = see(app, user, id)?;
    let all = app.db.read(|r| docs(r, id))?;
    let (here, can_change) = (format!("/convert/{id}"), can_change(&folder, user));
    let is_busy = all.iter().any(|d| d.stage == Stage::Waiting || d.is_filling);
    let has_scans = all.iter().any(|d| d.unread > 0) && !app.apps.convert.sight.is_on(app);
    Ok(page(&folder.name, is_busy).show(app, user, html! {
        (heading(&folder.name, if folder.shared { "Everyone here sees it" } else { "Only you see it" }, html! {
            @if can_change { a class="btn" href={ (here) "/edit" } { "Settings" } }
            @if all.iter().any(|d| d.stage == Stage::Read) { a class="btn" href={ (here) "/zip" } { "Download all" } }
        }))
        @if has_scans { div class="card" { p { "Some pages are scans or photos. " @if user.need(Role::Admin).is_ok() { a href="/convert/scans" { "Switch on reading scans" } "." } @else { "An admin can switch on reading scans." } } } }
        @if all.is_empty() { div class="card empty" { h2 { "No documents yet" } p class="muted" { @if can_change { "Add files below. Each one becomes text and tables." } @else { "Nothing was added so far." } } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Document" } th { "State" } th class="num" { "Pages" } th class="num" { "Tables" } } }
            tbody { @for d in &all { tr {
                td class="wide" { a href={ (here) "/" (d.id) } { (d.name) } @if !d.problem.is_empty() { p class="error" { (d.problem) } } @if !d.fill_problem.is_empty() { p class="error" { (d.fill_problem) } } }
                td { (stage(d)) } td class="num" { @if d.pages > 0 { (d.pages) } @else { "–" } } td class="num" { (d.tables) }
            } } }
        } } }
        @if !folder.fields.is_empty() && !all.is_empty() { div class="card scroll" { div class="head row" { h2 { "List" } a class="btn" href={ (here) "/csv" } { "Download for Excel" } }
            table { thead { tr { th { "Document" } @for f in &folder.fields { th { (f.name) } } } } tbody { @for d in &all { tr {
                td { a href={ (here) "/" (d.id) } { (d.name) } }
                @for f in &folder.fields { td { @if let Some(v) = value(d, f) { @if v.text.is_empty() { "–" } @else { (v.text) @if !v.is_sure { " " (badge("retry", "!", "Check")) } } } } }
            } } } }
            p class="muted small" { "\"Check\" means that the words of the AI are not in the document like this. Open it, compare and save." } } }
        @if can_change { form method="post" action={ (here) "/files" } enctype="multipart/form-data" class="card" { h2 { "Add files" }
            label { "Files" span class="muted small" { "PDF, Word, PowerPoint, Excel, web pages, text, or photos of paper as JPG and PNG." } input type="file" name="files" multiple required accept=(formats::FILES); }
            (error_text(error)) button class="btn primary" { "Add" } } }
        @if can_change { div class="card row" { p { b { "Make a list from these documents" } br; span class="muted" { "Say what to look for, like the number, date and total of each invoice. The AI fills it in." } } a class="btn" href={ (here) "/columns" } { @if folder.fields.is_empty() { "Choose columns" } @else { "Change columns" } } } }
    }))
}

async fn folder_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(folder_view(&app, &user, id, "")?) }

fn upload_error(e: MultipartError) -> AppError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE { AppError::invalid(format!("Together the files are larger than {} MB. Add fewer at once", MOST_SENT / 1024 / 1024)) } else { AppError::invalid("The upload was interrupted. Please try again") }
}

async fn files_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, mut form: Multipart) -> PageResult<Response> {
    change(&app, &user, id)?;
    let mut n = 0;
    let taken = async {
        while let Some(part) = form.next_field().await.map_err(upload_error)? {
            let name = part.file_name().unwrap_or("").to_owned();
            let bytes = part.bytes().await.map_err(upload_error)?;
            if !name.is_empty() && !bytes.is_empty() { add(&app, id, &name, &bytes)?; n += 1; }
        }
        if n == 0 { Err(AppError::invalid("Choose at least one file")) } else { Ok(()) }
    }.await;
    match taken { Ok(()) => Ok(go(format!("/convert/{id}"))), Err(e) => Ok((e.status, folder_view(&app, &user, id, &e.message)?).into_response()) }
}

// ---- Columns of the list ----

#[derive(Deserialize)]
struct ColumnsForm { columns: String }

fn columns_view(app: &App, user: &User, folder: &Folder, typed: &str, error: &str) -> Markup {
    page("Columns", false).show(app, user, html! {
        (heading("Columns of the list", &folder.name, html! {}))
        form method="post" class="card narrow" {
            label { "What to look for in each document" span class="muted small" { "One per line. Behind a colon you can say more about it." }
                textarea name="columns" rows="8" placeholder="Number: of the invoice\nDate\nSeller\nTotal: the amount to pay, with tax" { (typed) } }
            p class="muted small" { "The AI reads every document again when you save. The documents are sent to the AI service for this." }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save and fill in" } a class="btn" href={ "/convert/" (folder.id) } { "Cancel" } }
        }
    })
}

async fn columns_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let f = change(&app, &user, id)?;
    let typed = f.fields.iter().map(|f| if f.about.is_empty() { f.name.clone() } else { format!("{}: {}", f.name, f.about) }).collect::<Vec<_>>().join("\n");
    Ok(columns_view(&app, &user, &f, &typed, ""))
}

async fn columns_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ColumnsForm>) -> PageResult<Response> {
    let folder = change(&app, &user, id)?;
    if let Err(e) = save_fields(&app, &user, id, &form.columns) { return Ok((e.status, columns_view(&app, &user, &folder, &form.columns, &e.message)).into_response()) }
    if !form.columns.trim().is_empty() { for d in app.db.read(|r| docs(r, id))?.iter().filter(|d| d.stage == Stage::Read) { fill::begin(&app, d.id)?; } }
    Ok(go(format!("/convert/{id}")))
}

/// The list for Excel. The last column names what has to be checked.
async fn csv_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let folder = see(&app, &user, id)?;
    let all = app.db.read(|r| docs(r, id))?;
    let titles = ["Document"].into_iter().chain(folder.fields.iter().map(|f| f.name.as_str())).chain(["To check"]).map(quoted).collect::<Vec<_>>().join(",");
    let checks: Vec<String> = all.iter().map(|d| folder.fields.iter().filter(|f| value(d, f).is_some_and(|v| !v.is_sure)).map(|f| f.name.as_str()).collect::<Vec<_>>().join(", ")).collect();
    Ok(csv_file("list.csv", &titles, all.iter().zip(&checks).map(|(d, check)| {
        [Cell::Text(&d.name)].into_iter().chain(folder.fields.iter().map(|f| Cell::Text(value(d, f).map_or("", |v| &v.text)))).chain([Cell::Text(check)]).collect()
    })))
}

// ---- One document ----

fn block(b: &Block, table: Option<Markup>) -> Markup {
    html! { @match b {
        Block::Heading { level: 1, text } => { h2 { (text) } }
        Block::Heading { text, .. } => { h3 { (text) } }
        Block::Text { text } => { p class="page-text" { (text) } }
        Block::List { items } => { ul { @for i in items { li { (i) } } } }
        Block::Table { rows } => { div class="scroll" { table { @for (n, r) in rows.iter().take(MOST_ROWS).enumerate() { tr { @for c in r { @if n == 0 { th { (c) } } @else { td { (c) } } } } } } }
            @if let Some(more) = table { p class="muted small" { @if rows.len() > MOST_ROWS { "The first " (MOST_ROWS) " of " (rows.len()) " rows. " } (more) } } }
    } }
}

async fn doc_page(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>) -> PageResult {
    let (folder, d) = doc_of(&app, &user, id, doc)?;
    let parts = app.db.read(|r| parts_of(r, doc))?;
    let (here, can_change) = (format!("/convert/{id}/{doc}"), can_change(&folder, &user));
    let mut table = 0;
    Ok(page(&d.name, d.stage == Stage::Waiting || d.is_filling).show(&app, &user, html! {
        (heading(&d.name, &format!("Added {}", time(&app.config, d.added)), html! { a class="btn" href={ "/convert/" (id) } { "Back" } a class="btn" href={ (here) "/file" } { "Original" } @if !parts.is_empty() { a class="btn primary" href={ (here) "/text" } { "Download text" } } }))
        div class="stats below" { (stat("Pages", &d.pages.to_string())) (stat("Tables", &d.tables.to_string())) div class="card" { p class="muted small" { "State" } (stage(&d)) } }
        @if !d.problem.is_empty() { div class="card" { p class="error" { (d.problem) } } }
        @if d.unread > 0 { div class="card" { p { (d.unread) " of the pages are scans that were not read. After reading scans is on, choose \"Read again\"." } } }
        @if !folder.fields.is_empty() && d.stage == Stage::Read { form method="post" action={ (here) "/values" } class="card" { h2 { "Row in the list" }
            @if !d.fill_problem.is_empty() { p class="error" { (d.fill_problem) } }
            @if d.is_filling { p class="muted" { "The AI is reading the document." } } @else {
                @for f in &folder.fields { @let v = value(&d, f); label { (f.name) @if let Some(v) = v { @if v.page > 0 { span class="muted small" { "Page " (v.page) } } @if !v.is_sure { (badge("retry", "!", "Check")) } } input name="value" value=(v.map_or("", |v| &v.text)) readonly[!can_change]; } }
                @if can_change { div class="row" { button class="btn primary" { @if is_open(&d, &folder) { "Checked, save" } @else { "Save" } } button class="btn" name="again" value="yes" { "Let the AI fill it in again" } } }
            } } }
        article class="card written" { @if parts.is_empty() { p class="muted" { @if d.stage == Stage::Waiting { "This is being read." } @else { "There is no text." } } }
            @for (n, p) in parts.iter().take(MOST_SHOWN).enumerate() {
                @if d.pages > 1 && (n == 0 || parts[n - 1].page != p.page) { p class="muted small page-mark" { "Page " (p.page) } }
                @let more = matches!(p.block, Block::Table { .. }).then(|| { table += 1; html! { a href={ (here) "/tables/" (table) } { "Download this table for Excel" } } });
                (block(&p.block, more))
            }
            @if parts.len() > MOST_SHOWN { p class="muted" { "Only the beginning is shown. The download has everything." } } }
        @if can_change { form method="post" action=(here) class="row" { @if d.stage != Stage::Waiting { button class="btn" name="what" value="again" { "Read again" } } button class="btn danger" name="what" value="delete" { "Delete" } } }
    }))
}

#[derive(Deserialize)]
struct What { what: String }

async fn doc_form(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>, Form(form): Form<What>) -> PageResult<Response> {
    change(&app, &user, id)?;
    doc_of(&app, &user, id, doc)?;
    if form.what == "again" { read_again(&app, |d| d.id == doc)?; return Ok(go(format!("/convert/{id}/{doc}"))) }
    app.db.write(|w| erase(w, doc))?;
    Ok(go(format!("/convert/{id}")))
}

async fn values_form(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>, Form(form): Form<Vec<(String, String)>>) -> PageResult<Response> {
    change(&app, &user, id)?;
    let (folder, _) = doc_of(&app, &user, id, doc)?;
    if form.iter().any(|f| f.0 == "again") { fill::begin(&app, doc)?; } else {
        let texts: Vec<String> = form.into_iter().filter(|f| f.0 == "value").map(|f| f.1).collect();
        fill::correct(&app, &folder, doc, &texts)?;
    }
    Ok(go(format!("/convert/{id}/{doc}")))
}

fn file(name: &str, kind: &str, body: impl IntoResponse) -> Response {
    // Names of files can have any letter, so they are sent twice: simple, and as they are.
    let simple: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    let whole: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    ([(header::CONTENT_TYPE, kind.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{simple}\"; filename*=UTF-8''{whole}"))], body).into_response()
}

/// "Invoice 7.pdf" -> "Invoice 7"
fn stem(name: &str) -> &str { name.rsplit_once('.').map_or(name, |n| n.0) }

async fn original(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>) -> PageResult<Response> {
    let (_, d) = doc_of(&app, &user, id, doc)?;
    let bytes = app.db.read(|r| require(r.0.open_table(FILES)?.get(doc)?.map(|v| v.value().to_vec()), "File"))?;
    Ok(file(&d.name, "application/octet-stream", bytes))
}

async fn text_file(State(app): State<App>, Visitor(user): Visitor, Path((id, doc)): Path<(u64, u64)>) -> PageResult<Response> {
    let (_, d) = doc_of(&app, &user, id, doc)?;
    let parts = app.db.read(|r| parts_of(r, doc))?;
    Ok(file(&format!("{}.md", stem(&d.name)), "text/markdown; charset=utf-8", markdown(&parts)))
}

fn as_csv(rows: &[Vec<String>]) -> String { "\u{feff}".to_owned() + &rows.iter().map(|r| r.iter().map(|c| quoted(c)).collect::<Vec<_>>().join(",") + "\r\n").collect::<String>() }

async fn table_file(State(app): State<App>, Visitor(user): Visitor, Path((id, doc, n)): Path<(u64, u64, usize)>) -> PageResult<Response> {
    let (_, d) = doc_of(&app, &user, id, doc)?;
    let parts = app.db.read(|r| parts_of(r, doc))?;
    let rows = require(n.checked_sub(1).and_then(|n| tables(&parts).nth(n)), "Table")?.1;
    Ok(file(&format!("{} - table {n}.csv", stem(&d.name)), "text/csv; charset=utf-8", as_csv(rows)))
}

/// Every document as text, and every table as its own file.
async fn zip_file(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    see(&app, &user, id)?;
    let inner = app.clone();
    let packed = tokio::task::spawn_blocking(move || {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let mut put = |name: String, text: String| {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).map_err(AppError::internal)?;
            zip.write_all(text.as_bytes()).map_err(AppError::internal)
        };
        for d in inner.db.read(|r| docs(r, id))?.iter().filter(|d| d.stage == Stage::Read) {
            let parts = inner.db.read(|r| parts_of(r, d.id))?;
            // Two documents can have the same name.
            let name = format!("{:04} {}", d.id, stem(&d.name).replace(['<', '>', ':', '"', '|', '?', '*'], "_"));
            put(format!("{name}.md"), markdown(&parts))?;
            for (n, (_, rows)) in tables(&parts).enumerate() { put(format!("{name} - table {}.csv", n + 1), as_csv(rows))?; }
        }
        Ok::<_, AppError>(zip.finish().map_err(AppError::internal)?.into_inner())
    });
    Ok(file("documents.zip", "application/zip", packed.await.map_err(AppError::internal)??))
}

// ---- Scans and programs ----

fn scans_view(app: &App, user: &User, error: &str) -> PageResult {
    user.need(Role::Admin)?;
    Ok(Page { title: "Reading scans", current: MENU[1].0, refresh_secs: None }.show(app, user, html! {
        (heading("Reading scans", "Text and tables from photos and scanned paper", html! {}))
        div class="card narrow" {
            @if app.apps.convert.sight.is_on(app) { p { (badge("up", "✓", "On")) } p class="muted" { "Scans are read on this computer. Nothing is sent to anyone." } }
            @else {
                p { "This needs two files, 12 MB together. They are downloaded once from the ocrs project. After that, scans are read on this computer, and nothing is sent to anyone." } br;
                p class="muted small" { "It reads the Latin alphabet, best in English. Letters with accents often lose them, and handwriting mostly doesn't work." } br;
                (error_text(error))
                form method="post" { button class="btn primary" { "Download and switch on" } }
            }
        }
    }))
}

async fn scans_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { scans_view(&app, &user, "") }

async fn scans_form(State(app): State<App>, Visitor(user): Visitor) -> PageResult<Response> {
    user.need(Role::Admin)?;
    Ok(match fetch_models(&app, MODELS_FROM).await {
        Ok(()) => { read_again(&app, |d| d.unread > 0)?; go(MENU[1].0) }
        Err(e) if e.status == StatusCode::BAD_GATEWAY => (e.status, scans_view(&app, &user, &e.message)?).into_response(),
        Err(e) => return Err(e.into()),
    })
}

fn key_view(app: &App, user: &User, headers: &HeaderMap, new: Option<&str>) -> Result<Markup> {
    let site = crate::ui::site(app, headers);
    let exists = app.db.read(|r| Ok(r.get::<String>(KEYS, ONLY)?.is_some()))?;
    Ok(Page { title: "For programs", current: MENU[2].0, refresh_secs: None }.show(app, user, html! {
        (heading("For programs", "Let a chatbot or another program turn files into text", html! {}))
        div class="card" { p { "A program sends a file and gets its text and tables back. The file is not kept:" } br;
            pre class="page-text" { "curl -H \"authorization: Bearer YOUR-KEY\" --data-binary @report.pdf \"" (site) "/api/convert?file=report.pdf\"" } }
        div class="card narrow" { h2 { "Key" }
            @if let Some(key) = new { p { "Copy the key now. It isn't shown again:" } p class="copy" { (key) } br; }
            @else if exists { p class="muted" { "There is a key. A new one replaces it at once, and the old one stops working." } br; }
            @else { p class="muted" { "Without a key, no program can use this." } br; }
            form method="post" { button class="btn" { (if exists { "Make a new key" } else { "Make a key" }) } } }
    }))
}

async fn key_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult { user.need(Role::Admin)?; Ok(key_view(&app, &user, &headers, None)?) }
async fn key_form(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let key = new_key(&app)?;
    Ok(key_view(&app, &user, &headers, Some(&key))?)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/convert", get(list_page))
        .route("/convert/new", get(new_page).post(new_form))
        .route("/convert/scans", get(scans_page).post(scans_form))
        .route("/convert/key", get(key_page).post(key_form))
        .route("/convert/{id}", get(folder_page))
        .route("/convert/{id}/edit", get(edit_page).post(edit_form))
        .route("/convert/{id}/delete", get(delete_page).post(delete_form))
        .route("/convert/{id}/files", post(files_form))
        .route("/convert/{id}/columns", get(columns_page).post(columns_form))
        .route("/convert/{id}/csv", get(csv_page))
        .route("/convert/{id}/zip", get(zip_file))
        .route("/convert/{id}/{doc}", get(doc_page).post(doc_form))
        .route("/convert/{id}/{doc}/values", post(values_form))
        .route("/convert/{id}/{doc}/file", get(original))
        .route("/convert/{id}/{doc}/text", get(text_file))
        .route("/convert/{id}/{doc}/tables/{n}", get(table_file))
}

//! The web pages of the website reader.

use super::guess::{fields, repeated};
use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, stat, textarea, Page as View, PageResult, Visitor};
use axum::body::Bytes;
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::io::Write;

pub const MENU: [(&str, &str, Role); 2] = [("/webtext", "Websites", Role::Viewer), ("/webtext/key", "For programs", Role::Admin)];
const MOST_SHOWN: usize = 300;

fn page(title: &str) -> View<'_> {
    View { title, current: "/webtext", refresh_secs: None }
}

fn counted(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn state_badge(state: &SiteState) -> Markup {
    if state.is_running { return badge("retry", "…", &if state.done == 0 { "Begins to read".into() } else { format!("Reading, {} so far", counted(state.done as usize, "page")) }) }
    if !state.error.is_empty() { return badge("down", "!", "Not read") }
    if state.finished == 0 { badge("", "■", "Not read yet") } else { badge("up", "✓", "Read") }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<(Site, SiteState)> = app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| { let state = r.get(STATES, s.id)?.unwrap_or_default(); Ok((s, state)) }).collect())?;
    let can_edit = user.need(Role::Editor).is_ok();
    let actions = html! { @if can_edit { a class="btn primary" href="/webtext/new" { "Read a website" } } };
    let refresh_secs = all.iter().any(|a| a.1.is_running).then_some(3);
    Ok(View { refresh_secs, ..page("Websites") }.show(&app, &user, html! {
        (heading("Websites", "Turned into clean text and tables", actions))
        @if all.is_empty() { div class="card empty" { h2 { "Nothing has been read yet" } p class="muted" { "Enter an address, and get its text without menus and ads." } @if can_edit { a class="btn" href="/webtext/new" { "Read a website" } } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Website" } th { "" } th class="num" { "Pages" } th { "Last read" } } }
            tbody { @for (s, state) in &all { tr {
                td class="wide" { a href={ "/webtext/" (s.id) } { (s.settings.name) } p class="muted small" { (s.settings.url) } } td { (state_badge(state)) } td class="num" { (state.pages) }
                td { @if state.finished > 0 { (time(&app.config, state.finished)) } @else { "–" } }
            } } }
        } } }
    }))
}

// ---- Settings ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SiteForm { name: String, url: String, whole: Option<String>, most_pages: String, only: String, skip: String, every_hours: String }

impl SiteForm {
    fn of(s: &SiteSettings) -> Self {
        Self { name: s.name.clone(), url: s.url.clone(), whole: s.whole.then(|| "on".into()), most_pages: s.most_pages.to_string(), only: s.only.clone(), skip: s.skip.clone(), every_hours: s.every_hours.to_string() }
    }

    fn settings(&self, old: Option<&SiteSettings>) -> Result<SiteSettings> {
        let number = |t: &str, label: &str| t.trim().parse().map_err(|_| AppError::invalid(format!("Enter a whole number for \"{label}\"")));
        Ok(SiteSettings {
            name: self.name.clone(), url: self.url.clone(), whole: self.whole.is_some(), most_pages: number(&self.most_pages, "Pages at most")?, only: self.only.replace("\r\n", "\n"), skip: self.skip.replace("\r\n", "\n"),
            every_hours: number(&self.every_hours, "Read again")?.into(), rows: old.map_or(String::new(), |o| o.rows.clone()), fields: old.map_or(vec![], |o| o.fields.clone()),
        })
    }
}

fn form_view(app: &App, user: &User, form: &SiteForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit website" } else { "Read a website" };
    let back = id.map_or("/webtext".into(), |id| format!("/webtext/{id}"));
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Address", "url", &form.url).hint("Like https://example.com or one page of it."))
            (checkbox("Read the other pages of this website too", "whole", form.whole.is_some()))
            div class="only-whole" {
                (field("Pages at most", "most_pages", &form.most_pages).number(1, 1000))
                (textarea("Only addresses with", "only", &form.only, "One per line, like /products/. Leave it empty for all."))
                (textarea("Leave out addresses with", "skip", &form.skip, "One per line, like /login."))
            }
            (select("Read again", "every_hours", &[("0", "Only when I say so"), ("6", "Every 6 hours"), ("24", "Every day"), ("168", "Every week")], &form.every_hours))
            (field("Name", "name", &form.name).optional().hint("Otherwise, it's called like the website."))
            p class="muted small" { "Only read websites whose terms allow it, and be careful with personal data." } br;
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Read it" }) } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let form = SiteForm { whole: Some("on".into()), most_pages: "100".into(), every_hours: "0".into(), ..Default::default() };
    Ok(form_view(&app, &user, &form, None, ""))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<SiteForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match form.settings(None).and_then(|s| create(&app, s)) {
        Ok(site) => { let to = format!("/webtext/{}", site.id); begin(&app, site); Ok(Redirect::to(&to).into_response()) }
        Err(e) => Ok((e.status, form_view(&app, &user, &form, None, &e.message)).into_response()),
    }
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &SiteForm::of(&load(&app, id)?.0.settings), Some(id), ""))
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<SiteForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let old = load(&app, id)?.0.settings;
    match form.settings(Some(&old)).and_then(|s| change(&app, id, s)) {
        Ok(_) => Ok(Redirect::to(&format!("/webtext/{id}")).into_response()),
        Err(e) => Ok((e.status, form_view(&app, &user, &form, Some(id), &e.message)).into_response()),
    }
}

// ---- One website ----

/// Every different row once, with the page it was first seen on. Things are often listed in several places.
fn different_rows(pages: &[Page]) -> Vec<(&Vec<String>, &str)> {
    let mut seen = HashSet::new();
    pages.iter().flat_map(|p| p.rows.iter().map(|r| (r, p.url.as_str()))).filter(|r| seen.insert(r.0)).collect()
}

fn row_table(fields: &[Field], rows: &[(&Vec<String>, &str)]) -> Markup {
    html! { div class="scroll" { table {
        thead { tr { @for f in fields { th { (f.name) } } } }
        tbody { @for row in rows { tr { @for (f, value) in fields.iter().zip(row.0) { td {
            @if f.take != Take::Text && !value.is_empty() { a class="plain cut link-cell" href=(value) rel="noreferrer noopener" { (value.split("://").last().unwrap_or(value)) } } @else { (value.chars().take(160).collect::<String>()) }
        } } } } }
    } } }
}

async fn site_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let (site, state) = load(&app, id)?;
    let pages = app.db.read(|r| pages_of(r, &state, id))?;
    let s = &site.settings;
    let all_rows = different_rows(&pages);
    let rows = all_rows.len();
    let words: usize = pages.iter().map(|p| p.text.split_whitespace().count()).sum();
    let can_edit = user.need(Role::Editor).is_ok();
    let actions = html! { @if can_edit { div class="row" {
        @if state.is_running { form method="post" action={ "/webtext/" (id) "/stop" } { button class="btn" { "Stop" } } }
        @else { form method="post" action={ "/webtext/" (id) "/read" } { button class="btn primary" { "Read again" } } }
        a class="btn" href={ "/webtext/" (id) "/edit" } { "Edit" }
    } } };
    Ok(View { refresh_secs: state.is_running.then_some(2), ..page(&s.name) }.show(&app, &user, html! {
        (heading(&s.name, &s.url, actions))
        p class="row lead" { (state_badge(&state)) @if state.finished > 0 { span { "Last read " (time(&app.config, state.finished)) } } }
        @if !state.error.is_empty() && !state.is_running { p class="card notice" { (state.error) } }
        @if !pages.is_empty() {
            div class="stats" { (stat("Pages", &pages.len().to_string())) (stat("Words", &words.to_string())) @if !s.fields.is_empty() { (stat("Rows in the table", &rows.to_string())) } }
            div class="card" {
                h2 { "Take it with you" }
                div class="row" {
                    a class="btn" href={ "/webtext/" (id) "/text" } { "All text in one file" } a class="btn" href={ "/webtext/" (id) "/zip" } { "One file per page" }
                    @if rows > 0 { a class="btn" href={ "/webtext/" (id) "/csv" } { "Table for Excel" } }
                }
            }
            @if !s.fields.is_empty() || can_edit { div class="card" {
                div class="row between" { h2 { "Table" } @if can_edit { a class="btn" href={ "/webtext/" (id) "/table" } { (if s.fields.is_empty() { "Make a table" } else { "Change" }) } } }
                @if s.fields.is_empty() { p class="muted" { "Does the website list things, like products or events? Turn them into rows and columns." } }
                @else if rows == 0 { p class="muted" { (if state.is_running { "The rows come when all pages have been read." } else { "No rows were found on these pages. Choose another part, or read the website again." }) } }
                @else { (row_table(&s.fields, &all_rows[..rows.min(20)])) @if rows > 20 { p class="muted small note" { "The first 20 of " (rows) " rows. The file for Excel has all of them." } } }
            } }
            div class="card scroll" { h2 { "Pages" } table { tbody { @for (n, p) in pages.iter().enumerate().take(MOST_SHOWN) { tr {
                td class="wide" { a href={ "/webtext/" (id) "/pages/" (n + 1) } { (if p.title.is_empty() { &p.url } else { &p.title }) } p class="muted small" { (p.url) } } td class="num small" { (counted(p.text.split_whitespace().count(), "word")) }
            } } } } @if pages.len() > MOST_SHOWN { p class="muted small note" { "The first " (MOST_SHOWN) " pages. The files have all of them." } } }
        }
        @if !state.problems.is_empty() { details class="card" { summary { (counted(state.problems.len(), "problem")) } table { tbody { @for (url, why) in &state.problems { tr { td class="small wide" { (url) } td class="small" { (why) } } } } } } }
        @if can_edit { p class="small" { a class="plain" href={ "/webtext/" (id) "/delete" } { "Delete this website from the list" } } }
    }))
}

async fn text_page(State(app): State<App>, Visitor(user): Visitor, Path((id, n)): Path<(u64, usize)>) -> PageResult {
    let (site, state) = load(&app, id)?;
    let all = app.db.read(|r| pages_of(r, &state, id))?;
    let p = require(n.checked_sub(1).and_then(|n| all.get(n)), "Page")?;
    let actions = html! { div class="row" { @if n > 1 { a class="btn" href={ "/webtext/" (id) "/pages/" (n - 1) } { "Previous" } } @if n < all.len() { a class="btn" href={ "/webtext/" (id) "/pages/" (n + 1) } { "Next" } } a class="btn" href={ "/webtext/" (id) } { "All pages" } } };
    let title = if p.title.is_empty() { &site.settings.name } else { &p.title };
    Ok(page(title).show(&app, &user, html! {
        (heading(title, "", actions))
        p class="lead" { a href=(p.url) rel="noreferrer noopener" { (p.url) } }
        @if !p.about.is_empty() { p class="card notice" { (p.about) } }
        div class="card" { @if p.text.is_empty() { p class="muted" { "There is no text here. The page may be built by JavaScript, which this program doesn't run." } } @else { pre class="page-text" { (p.text) } } }
    }))
}

async fn read_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    begin(&app, load(&app, id)?.0);
    Ok(Redirect::to(&format!("/webtext/{id}")))
}

async fn stop_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    // It may have finished on its own just before.
    if load(&app, id)?.1.is_running { stop(&app, id)?; }
    Ok(Redirect::to(&format!("/webtext/{id}")))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let text = format!("The saved text of \"{}\" is deleted for good. The website itself doesn't change.", load(&app, id)?.0.settings.name);
    Ok(page("Delete website").show(&app, &user, confirm("Delete it from the list?", &text, "Delete", &format!("/webtext/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Redirect::to("/webtext"))
}

// ---- The table ----

fn field_line(f: &Field) -> String {
    let take = match f.take { Take::Text => "", Take::Link => " @link", Take::Picture => " @picture" };
    format!("{} = {}{take}", f.name, f.part).trim_end().to_owned()
}

fn field_of(line: &str) -> Result<Field> {
    let (name, part) = line.split_once('=').ok_or_else(|| AppError::invalid("Write each column like \"Price = .price\""))?;
    let part = part.trim();
    let (part, take) = part.strip_suffix("@link").map(|p| (p, Take::Link)).or_else(|| part.strip_suffix("@picture").map(|p| (p, Take::Picture))).unwrap_or((part, Take::Text));
    Ok(Field { name: name.trim().to_owned(), part: part.trim().to_owned(), take })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct TableQuery { from: String, rows: Option<String> }

async fn table_view(app: &App, user: &User, site: &Site, query: &TableQuery, error: &str) -> Result<Markup> {
    let id = site.id;
    let from = if query.from.is_empty() { app.db.read(|r| pages_of(r, &r.get(STATES, id)?.unwrap_or_default(), id))?.first().map_or(site.settings.url.clone(), |p| p.url.clone()) } else { query.from.clone() };
    let rows = query.rows.clone().unwrap_or_default();
    let found = match check_url(&from).map_err(|e| e.message) { Ok(()) => crawl::html(app, &from).await, Err(e) => Err(e) };
    let chosen = rows.clone();
    // The page is taken apart off the async threads.
    let done = match found {
        Err(e) => Err(e),
        Ok((html, url)) => tokio::task::spawn_blocking(move || {
            let document = crate::website::parse(&html)?;
            Ok(if chosen.is_empty() { (repeated(&document), vec![]) } else { (vec![], fields(&document, &chosen, &url)?) })
        }).await.map_err(AppError::internal)?,
    };
    let (parts, columns, problem) = match done { Ok((p, c)) => (p, c, String::new()), Err(e) => (vec![], vec![], e) };
    let to = |rows: &str| format!("/webtext/{id}/table?{}", url::form_urlencoded::Serializer::new(String::new()).append_pair("from", &from).append_pair("rows", rows).finish());
    let own = site.settings.fields.iter().map(field_line).collect::<Vec<_>>().join("\n");
    Ok(page("Table").show(app, user, html! {
        (heading("Make a table", &site.settings.name, html! { a class="btn" href={ "/webtext/" (id) } { "Cancel" } }))
        (error_text(error)) (error_text(&problem))
        @if rows.is_empty() {
            form method="get" class="card" { h2 { "1. Which page has the list?" } div class="row from-page" { input name="from" aria-label="Address of the page" value=(from); button class="btn" { "Look there" } } }
            div class="card" {
                h2 { "2. What should become a row?" }
                @if parts.is_empty() { p class="muted" { "No repeated parts were found on this page. Try another page, or write the table by hand below." } }
                @for part in &parts { a class="pick" href=(to(&part.part)) { b { (part.count) " like this" } span { (part.sample.chars().take(220).collect::<String>()) } } }
            }
        } @else {
            form method="post" class="card" {
                h2 { "3. Which columns do you want?" } p class="muted" { "The examples are from the first rows. The columns can be renamed later." } br;
                input type="hidden" name="rows" value=(rows); input type="hidden" name="from" value=(from);
                @if columns.is_empty() { p class="muted" { "There is nothing to choose in this part." } }
                @for c in &columns { label class="check pick-field" { input type="checkbox" name="pick" value=(field_line(&c.field)) checked[c.field.name != "Text"]; span { b { (c.field.name) } " " span class="muted small" { (c.sample) } } } }
                br; div class="row" { button class="btn primary" { "Save and read again" } a class="btn" href={ "/webtext/" (id) "/table?from=" (url::form_urlencoded::byte_serialize(from.as_bytes()).collect::<String>()) } { "Back" } }
            }
        }
        details class="card" open[!own.is_empty() && rows.is_empty()] {
            summary { "Rename columns, or write the table by hand" }
            form method="post" class="note" {
                input type="hidden" name="from" value=(from);
                (field("Part that repeats", "rows", if rows.is_empty() { &site.settings.rows } else { &rows }).optional().hint("A CSS selector like .product. Leave it empty for one row per page."))
                (textarea("Columns", "by_hand", &own, "One per line, like \"Price = .price\", \"Page = a @link\" or \"Photo = img @picture\". Leave it empty to remove the table."))
                button class="btn" { "Save and read again" }
            }
        }
    }))
}

async fn table_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(query): Query<TableQuery>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(table_view(&app, &user, &load(&app, id)?.0, &query, "").await?)
}

async fn table_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, body: Bytes) -> PageResult<Response> {
    user.need(Role::Editor)?;
    // Several boxes share one name, so the form is read by hand.
    let (mut query, mut lines) = (TableQuery::default(), Vec::new());
    for (key, value) in url::form_urlencoded::parse(&body) {
        match &*key { "rows" => query.rows = Some(value.into_owned()), "from" => query.from = value.into_owned(), "pick" => lines.push(value.into_owned()), "by_hand" => lines.extend(value.lines().map(str::to_owned)), _ => {} }
    }
    let site = load(&app, id)?.0;
    let columns = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| field_of(l)).collect::<Result<Vec<_>>>();
    let saved = columns.and_then(|fields| change(&app, id, SiteSettings { rows: query.rows.clone().unwrap_or_default(), fields, ..site.settings.clone() }));
    match saved {
        Ok(site) => { begin(&app, site); Ok(Redirect::to(&format!("/webtext/{id}")).into_response()) }
        Err(e) => { query.rows = None; Ok((e.status, table_view(&app, &user, &site, &query, &e.message).await?).into_response()) }
    }
}

// ---- Files ----

fn file(name: &str, kind: &str, body: impl IntoResponse) -> Response {
    ([(header::CONTENT_TYPE, kind.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], body).into_response()
}

fn as_file(p: &Page) -> String {
    let title = if p.title.is_empty() { &p.url } else { &p.title };
    format!("# {title}\n\nSource: {}\n\n{}", p.url, p.text)
}

/// A file name from an address: "https://a.example/shop/red" -> "shop-red".
fn file_name(n: usize, p: &Page) -> String {
    let path = url::Url::parse(&p.url).map(|u| u.path().to_owned()).unwrap_or_default();
    let name: String = path.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-").chars().take(60).collect();
    format!("{n:04}-{}.md", if name.is_empty() { "start" } else { &name })
}

async fn text_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let state = load(&app, id)?.1;
    let pages = app.db.read(|r| pages_of(r, &state, id))?;
    Ok(file(&format!("website-{id}.md"), "text/markdown; charset=utf-8", pages.iter().map(as_file).collect::<Vec<_>>().join("\n\n---\n\n")))
}

async fn zip_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let state = load(&app, id)?.1;
    let pages = app.db.read(|r| pages_of(r, &state, id))?;
    let packed = tokio::task::spawn_blocking(move || {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (n, p) in pages.iter().enumerate() {
            zip.start_file(file_name(n + 1, p), zip::write::SimpleFileOptions::default()).map_err(AppError::internal)?;
            zip.write_all(as_file(p).as_bytes()).map_err(AppError::internal)?;
        }
        Ok::<_, AppError>(zip.finish().map_err(AppError::internal)?.into_inner())
    });
    Ok(file(&format!("website-{id}.zip"), "application/zip", packed.await.map_err(AppError::internal)??))
}

async fn table_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let (site, state) = load(&app, id)?;
    let pages = app.db.read(|r| pages_of(r, &state, id))?;
    let titles = std::iter::once("\"No.\"".to_owned()).chain(site.settings.fields.iter().map(|f| quoted(&f.name))).chain(["\"From page\"".into()]).collect::<Vec<_>>().join(",");
    let rows = different_rows(&pages).into_iter().enumerate().map(|(n, (row, from))| std::iter::once(Cell::Plain((n + 1).to_string())).chain(row.iter().map(|v| Cell::Text(v))).chain([Cell::Text(from)]).collect());
    Ok(csv_file(&format!("website-{id}.csv"), &titles, rows))
}

// ---- The key ----

fn key_view(app: &App, user: &User, headers: &HeaderMap, new: Option<&str>) -> Result<Markup> {
    let site = crate::ui::site(app, headers);
    let exists = has_key(app)?;
    Ok(View { title: "For programs", current: "/webtext/key", refresh_secs: None }.show(app, user, html! {
        (heading("For programs", "Let a chatbot or another program read pages through this one", html! {}))
        div class="card" {
            p { "A program sends an address and gets clean text back, without menus and ads:" } br;
            pre class="page-text" { "curl -H \"authorization: Bearer YOUR-KEY\" \"" (site) "/api/read?url=https://example.com\"" }
        }
        div class="card narrow" {
            h2 { "Key" }
            @if let Some(key) = new { p { "Copy the key now. It isn't shown again:" } p class="copy" { (key) } br; }
            @else if exists { p class="muted" { "There is a key. A new one replaces it at once, and the old one stops working." } br; }
            @else { p class="muted" { "Without a key, no program can use this." } br; }
            form method="post" { button class="btn" { (if exists { "Make a new key" } else { "Make a key" }) } }
        }
    }))
}

async fn key_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(key_view(&app, &user, &headers, None)?)
}

async fn key_form(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let key = new_key(&app)?;
    Ok(key_view(&app, &user, &headers, Some(&key))?)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/webtext", get(list_page))
        .route("/webtext/new", get(new_page).post(new_form))
        .route("/webtext/key", get(key_page).post(key_form))
        .route("/webtext/{id}", get(site_page))
        .route("/webtext/{id}/edit", get(edit_page).post(edit_form))
        .route("/webtext/{id}/table", get(table_page).post(table_form))
        .route("/webtext/{id}/read", post(read_form))
        .route("/webtext/{id}/stop", post(stop_form))
        .route("/webtext/{id}/delete", get(delete_page).post(delete_form))
        .route("/webtext/{id}/pages/{n}", get(text_page))
        .route("/webtext/{id}/text", get(text_file))
        .route("/webtext/{id}/zip", get(zip_file))
        .route("/webtext/{id}/csv", get(table_file))
}

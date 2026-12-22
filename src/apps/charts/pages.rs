//! Pages for boards, charts and their data.

use super::calc::{Filter, How, Op, Step};
use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{checkbox, confirm, error_text, field, heading, select, site, Page, PageResult, Visitor};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::collections::HashMap;

pub const MENU: (&str, &str, Role) = ("/boards", "Charts", Role::Viewer);
const SAMPLE_ROWS: usize = 8;
const SHAPES: [(&str, &str); 4] = [("bars", "Bars"), ("lines", "Lines over time"), ("number", "One large number"), ("list", "Table")];
const HOWS: [(&str, &str); 6] = [("count", "Number of rows"), ("sum", "Total of"), ("average", "Average of"), ("least", "Lowest"), ("most", "Highest"), ("different", "How many different")];
const STEPS: [(&str, &str); 6] = [("auto", "Chosen for me"), ("day", "Day"), ("week", "Week"), ("month", "Month"), ("quarter", "Quarter"), ("year", "Year")];
const OPS: [(&str, &str); 5] = [("is", "is"), ("not", "is not"), ("has", "contains"), ("min", "is at least"), ("max", "is at most")];
const FILTERS: usize = 3;

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/boards", refresh_secs: None }
}

/// The word that a choice has in forms and in the API.
fn word<T: Serialize>(value: T) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

fn choice<T: serde::de::DeserializeOwned + Default>(word: &str) -> T {
    serde_json::from_value(Value::String(word.to_owned())).unwrap_or_default()
}

fn find_board(app: &App, id: u64) -> Result<Board> {
    app.db.read(|r| require(r.get(BOARDS, id)?, "Board"))
}

fn find_source(app: &App, id: u64) -> Result<Source> {
    app.db.read(|r| require(r.get(SOURCES, id)?, "Data"))
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{} {many}", draw::number(n as f64, "")) }
}

// ---- Boards ----

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let (boards, sources) = app.db.read(|r| Ok((r.list::<Board>(BOARDS)?, r.list::<Source>(SOURCES)?)))?;
    let is_editor = user.role >= Role::Editor;
    let actions = html! { @if is_editor { div class="row" {
        a class="btn" href="/data" { "Data" }
        @if !sources.is_empty() { a class="btn primary" href="/boards/new" { "New board" } } @else { a class="btn primary" href="/data/new" { "Add data" } }
    } } };
    Ok(page("Charts").show(&app, &user, html! {
        (heading("Charts", "Your spreadsheets as pictures", actions))
        @if boards.is_empty() { div class="card empty" {
            h2 { "There are no boards yet" }
            p class="muted" { @if !is_editor { "Someone who can edit has to make the first one." } @else if sources.is_empty() { "Add an Excel file or a Google sheet, and the first charts are made for you." } @else { "Open your data and choose \"Make a board\"." } }
        } } @else { div class="tiles" { @for board in &boards {
            a class="card tile" href={ "/boards/" (board.id) } {
                h2 { (board.name) }
                p class="muted" { (count(board.charts.len(), "chart", "charts")) @if board.share.is_some() { " · shared by link" } }
            }
        } } }
    }))
}

fn board_form(app: &App, user: &User, title: &str, name: &str, error: &str) -> Markup {
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", name))
            (error_text(error))
            button class="btn primary" { "Save" }
        }
    })
}

#[derive(Deserialize)]
struct NameForm {
    name: String,
}

async fn new_board_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(board_form(&app, &user, "New board", "", ""))
}

async fn new_board_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<NameForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match add_board(&app, &form.name, vec![]) {
        Ok(board) => Ok(Redirect::to(&format!("/boards/{}", board.id)).into_response()),
        Err(e) if e.status.is_client_error() => Ok((StatusCode::UNPROCESSABLE_ENTITY, board_form(&app, &user, "New board", &form.name, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

pub fn range_form(range: &Range) -> Markup {
    let own = !range.from.is_empty() || !range.to.is_empty();
    html! { form class="row screen-only ranges" {
        label { span class="unseen" { "Days" } select name="range" {
            @for (value, text) in RANGES { option value=(value) selected[!own && value == range.range] { (text) } }
        } }
        label { span class="muted small" { "or from" } input type="date" name="from" value=(range.from); }
        label { span class="muted small" { "to" } input type="date" name="to" value=(range.to); }
        button class="btn" { "Show" }
        @if own { a class="btn" href="?" { "Clear" } }
    } }
}

/// "▲ 12% more than the 30 days before". The words say it too, so the arrow isn't needed to understand it.
fn compared(now: Option<f64>, before: Option<f64>, days: Option<(Date, Date)>) -> Markup {
    let (Some(now), Some(before), Some((first, last))) = (now, before, days) else { return html! {} };
    let length = last.days_after(first) + 1;
    let period = if length == 1 { "the day before".to_owned() } else { format!("the {length} days before") };
    if before == 0.0 { return html! { p class="muted small" { @if now == 0.0 { "The same as " (period) } @else { "It was 0 in " (period) } } } }
    let change = (now - before) / before.abs() * 100.0;
    html! { p class="muted small" { @if change.abs() < 0.05 { "The same as " (period) } @else {
        @if change > 0.0 { "▲ " } @else { "▼ " } (draw::number((change.abs() * 10.0).round() / 10.0, "%")) @if change > 0.0 { " more than " } @else { " less than " } (period)
    } } }
}

/// `edit` is the board to change, for people who may do that.
pub fn board_view(app: &App, shown: &[Shown], days: Option<(Date, Date)>, edit: Option<u64>) -> Markup {
    let shape = |s: &Shown| s.chart.spec.shape;
    html! { div class="charts" { @for s in shown {
        @let small = shape(s) == Shape::Number;
        section class={ "card chart-card" @if s.chart.wide { " full" } @if small { " small-card" } } {
            div class="chart-head" {
                h2 { (s.chart.title) }
                @if let Some(board) = edit { a class="muted small screen-only" href={ "/boards/" (board) "/charts/" (s.chart.id) } aria-label={ "Edit " (s.chart.title) } { "Edit" } }
            }
            @match &s.answer {
                Ok(answer) => {
                    (draw::chart(answer, shape(s), &s.chart.title, s.chart.wide))
                    @if small { (compared(answer.rows.first().and_then(|r| r.values[0]), s.before, days)) }
                    @if days.is_some() && !s.follows_days { p class="muted small" { "This data has no dates, so all of it is shown." } }
                }
                Err(why) => { p class="muted" { (why) "." } }
            }
        }
    } }
    @let sources = shown.iter().filter_map(|s| s.source.as_ref()).fold(Vec::<&Source>::new(), |mut all, s| { if !all.iter().any(|a| a.id == s.id) { all.push(s); } all });
    @for source in sources { p class="muted small" {
        @if edit.is_some() { (source.name) ": " } "Numbers from " (time(&app.config, source.updated)) "."
        @if edit.is_some() { @if let Some(error) = &source.error { " The last update didn't work: " (error) ". " a href={ "/data/" (source.id) } { "Look at it" } } }
    } } }
}

async fn board_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Query(range): Query<Range>) -> PageResult {
    let board = find_board(&app, id)?;
    let (days, error) = match range.days(Date::today(&app.config)) { Ok(days) => (days, String::new()), Err(e) => (None, e.message) };
    let shown = show_board(&app, &board, days).await?;
    let (here, is_editor) = (format!("/boards/{id}"), user.role >= Role::Editor);
    let actions = html! { @if is_editor { div class="row screen-only" {
        a class="btn" href={ (here) "/edit" } { "Name and sharing" }
        a class="btn primary" href={ (here) "/charts/0" } { "Add a chart" }
    } } };
    Ok(page(&board.name).show(&app, &user, html! {
        (heading(&board.name, "", actions))
        @if !board.charts.is_empty() { (range_form(&range)) }
        (error_text(&error))
        @if board.charts.is_empty() { div class="card empty" { h2 { "This board is empty" } p class="muted" { "Add a chart to begin." } } }
        (board_view(&app, &shown, days, is_editor.then_some(id)))
        @if is_editor { @if let Some(token) = &board.share { p class="muted small screen-only" { "Everyone with this link sees the board: " span class="copy" { (site(&app, &headers)) "/board/" (token) } } } }
    }))
}

fn settings_view(app: &App, headers: &HeaderMap, user: &User, board: &Board, name: &str, error: &str) -> Markup {
    let here = format!("/boards/{}", board.id);
    page("Board settings").show(app, user, html! {
        (heading("Board settings", &board.name, html! { a class="btn" href=(here) { "Back to the board" } }))
        form method="post" class="card narrow" {
            (field("Name", "name", name))
            (error_text(error))
            button class="btn primary" { "Save" }
        }
        div class="card narrow" {
            h2 { "Share by link" }
            @match &board.share {
                Some(token) => {
                    p { "Everyone with this link sees all numbers of this board, without signing in:" }
                    p class="copy" { (site(app, headers)) "/board/" (token) } br;
                    form method="post" action={ (here) "/share" } { input type="hidden" name="on" value="no"; button class="btn danger" { "Stop sharing" } }
                }
                None => {
                    p class="muted" { "Makes a secret address for a client or a screen on the wall. They see the board and its numbers, not the data itself. You can stop it at any time." } br;
                    form method="post" action={ (here) "/share" } { input type="hidden" name="on" value="yes"; button class="btn" { "Make a link" } }
                }
            }
        }
        p { a class="btn danger" href={ (here) "/delete" } { "Delete this board" } }
    })
}

async fn settings_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let board = find_board(&app, id)?;
    Ok(settings_view(&app, &headers, &user, &board, &board.name, ""))
}

async fn settings_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<NameForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match rename_board(&app, id, &form.name) {
        Ok(()) => Ok(Redirect::to(&format!("/boards/{id}")).into_response()),
        Err(e) if e.status.is_client_error() && e.status != StatusCode::NOT_FOUND => Ok((StatusCode::UNPROCESSABLE_ENTITY, settings_view(&app, &headers, &user, &find_board(&app, id)?, &form.name, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct ShareForm {
    on: String,
}

async fn share_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ShareForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    share(&app, id, form.on == "yes")?;
    Ok(Redirect::to(&format!("/boards/{id}/edit")))
}

async fn delete_board_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let title = format!("Delete {}?", find_board(&app, id)?.name);
    Ok(page("Delete board").show(&app, &user, confirm(&title, "Its charts are deleted too. The data stays. This can't be undone.", "Delete", &format!("/boards/{id}"))))
}

async fn delete_board_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove_board(&app, id)?;
    Ok(Redirect::to("/boards"))
}

// ---- Charts ----

/// Reads the form by the names of its fields, because filters come in rows.
fn typed_chart(form: &HashMap<String, String>) -> Chart {
    let get = |name: &str| form.get(name).map_or("", String::as_str).trim().to_owned();
    let filters = (0..FILTERS).map(|i| Filter { column: get(&format!("column{i}")), op: choice(&get(&format!("op{i}"))), value: get(&format!("value{i}")) }).filter(|f| !f.column.is_empty()).collect();
    let spec = Spec {
        shape: choice(&get("shape")), how: choice::<How>(&get("how")), what: get("what"), by: get("by"), step: choice::<Step>(&get("step")),
        split: get("split"), filters, most: get("most").parse().unwrap_or(0),
    };
    Chart { id: 0, title: get("title"), source: get("source").parse().unwrap_or(0), wide: form.contains_key("wide"), spec }
}

fn columns_select(label: &str, name: &str, none: &str, source: &Source, chosen: &str, wanted: impl Fn(&Column) -> bool) -> Markup {
    html! { label { (label) select name=(name) {
        option value="" { (none) }
        @for column in source.columns.iter().filter(|c| wanted(c) || c.name == chosen) { option value=(column.name) selected[column.name == chosen] { (column.name) } }
    } } }
}

async fn chart_view(app: &App, user: &User, board: &Board, id: u64, chart: &Chart, error: &str) -> PageResult {
    let source = find_source(app, chart.source)?;
    let (preview, title) = (chart.clone(), if id == 0 { "Add a chart" } else { "Edit chart" });
    let shown = { let app = app.clone(); work(move || Ok(show_chart(&app, &preview, None))).await? };
    let here = format!("/boards/{}/charts/{id}", board.id);
    let spec = &chart.spec;
    let any = |_: &Column| true;
    Ok(page(title).show(app, user, html! {
        (heading(title, &format!("{} · data from {}", board.name, source.name), html! { a class="btn" href={ "/boards/" (board.id) } { "Back to the board" } }))
        div class="chart-edit" {
            form method="post" action=(here) class="card" {
                input type="hidden" name="source" value=(chart.source);
                (field("Title", "title", &chart.title).optional().hint("Leave it empty to get one."))
                (select("Show as", "shape", &SHAPES, &word(spec.shape)))
                div class="inline" {
                    (select("Calculate", "how", &HOWS, &word(spec.how)))
                    (columns_select("Column", "what", "–", &source, &spec.what, any))
                }
                div class="inline" {
                    (columns_select("For each", "by", "–", &source, &spec.by, any))
                    (select("Time in steps of", "step", &STEPS, &word(spec.step)))
                }
                div class="inline" {
                    (columns_select("In colours by", "split", "One colour", &source, &spec.split, |c| c.kind == Kind::Text))
                    label { "Most bars" input type="number" name="most" min="1" max="50" placeholder="10" value=[(spec.most > 0).then_some(spec.most)]; }
                }
                fieldset { legend { "Only rows where" }
                    @for i in 0..FILTERS {
                        @let filter = spec.filters.get(i).cloned().unwrap_or_default();
                        div class="filter-row" {
                            select name={ "column" (i) } aria-label="Column" { option value="" { "–" } @for c in &source.columns { option value=(c.name) selected[c.name == filter.column] { (c.name) } } }
                            select name={ "op" (i) } aria-label="How" { @for (value, text) in OPS { option value=(value) selected[value == word::<Op>(filter.op)] { (text) } } }
                            input name={ "value" (i) } value=(filter.value) aria-label="Value" autocomplete="off";
                        }
                    }
                }
                (checkbox("Use the whole width of the page", "wide", chart.wide))
                (error_text(error))
                div class="row" {
                    button class="btn primary" name="action" value="save" { "Save" }
                    button class="btn" name="action" value="look" { "Preview" }
                }
            }
            div { section class="card chart-card" {
                h2 { @if chart.title.is_empty() { (own_title(spec)) } @else { (chart.title) } }
                @match &shown.answer {
                    Ok(answer) => { (draw::chart(answer, spec.shape, &chart.title, false)) }
                    Err(why) => { p class="muted" { (why) "." } }
                }
            }
            @if id != 0 { div class="row chart-actions" {
                form method="post" action={ (here) "/move" } { input type="hidden" name="to" value="earlier"; button class="btn" { "Move earlier" } }
                form method="post" action={ (here) "/move" } { input type="hidden" name="to" value="later"; button class="btn" { "Move later" } }
                a class="btn" href={ (here) "/numbers.csv" } { "Numbers for Excel" }
                form method="post" action={ (here) "/delete" } { button class="btn danger" { "Remove" } }
            } } }
        }
    }))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct NewChart {
    data: Option<u64>,
}

async fn chart_page(State(app): State<App>, Visitor(user): Visitor, Path((board, id)): Path<(u64, u64)>, Query(new): Query<NewChart>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let board = find_board(&app, board)?;
    if id != 0 {
        let chart = require(board.charts.iter().find(|c| c.id == id), "Chart")?;
        return Ok(chart_view(&app, &user, &board, id, chart, "").await?.into_response());
    }
    let sources: Vec<Source> = app.db.read(|r| r.list(SOURCES))?;
    let only = match (new.data, sources.as_slice()) { (Some(id), _) => Some(id), (None, [one]) => Some(one.id), _ => None };
    if let Some(source) = only {
        let source = find_source(&app, source)?;
        // Something useful to begin with.
        let by = source.columns.iter().find(|c| c.kind.is_date()).or(source.columns.first()).map_or_else(String::new, |c| c.name.clone());
        let chart = Chart { source: source.id, spec: Spec { by, ..Spec::default() }, ..Chart::default() };
        return Ok(chart_view(&app, &user, &board, 0, &chart, "").await?.into_response());
    }
    Ok(page("Add a chart").show(&app, &user, html! {
        (heading("Add a chart", &board.name, html! {}))
        div class="card narrow" {
            @if sources.is_empty() { p { "There is no data yet." } br; a class="btn primary" href="/data/new" { "Add data" } }
            @else { h2 { "Which data?" } ul { @for s in &sources { li { a href={ "/boards/" (board.id) "/charts/0?data=" (s.id) } { (s.name) } } } } }
        }
    }).into_response())
}

async fn chart_send(State(app): State<App>, Visitor(user): Visitor, Path((board, id)): Path<(u64, u64)>, Form(form): Form<HashMap<String, String>>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let chart = typed_chart(&form);
    let found = find_board(&app, board)?;
    if form.get("action").is_some_and(|a| a == "look") { return Ok(chart_view(&app, &user, &found, id, &chart, "").await?.into_response()); }
    match save_chart(&app, board, id, chart.clone()).await {
        Ok(_) => Ok(Redirect::to(&format!("/boards/{board}")).into_response()),
        // The reason is in the preview's place already, but it's needed next to the button.
        Err(e) if e.status.is_client_error() && e.status != StatusCode::NOT_FOUND => Ok((StatusCode::UNPROCESSABLE_ENTITY, chart_view(&app, &user, &found, id, &chart, &e.message).await?).into_response()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct MoveForm {
    to: String,
}

async fn move_send(State(app): State<App>, Visitor(user): Visitor, Path((board, id)): Path<(u64, u64)>, Form(form): Form<MoveForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    move_chart(&app, board, id, form.to == "later")?;
    Ok(Redirect::to(&format!("/boards/{board}")))
}

async fn delete_chart_send(State(app): State<App>, Visitor(user): Visitor, Path((board, id)): Path<(u64, u64)>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove_chart(&app, board, id)?;
    Ok(Redirect::to(&format!("/boards/{board}")))
}

async fn numbers_file(State(app): State<App>, _: Visitor, Path((board, id)): Path<(u64, u64)>) -> PageResult<Response> {
    let board = find_board(&app, board)?;
    let chart = require(board.charts.into_iter().find(|c| c.id == id), "Chart")?;
    let shown = work(move || Ok(show_chart(&app, &chart, None))).await?;
    let answer = shown.answer.map_err(AppError::conflict)?;
    let names = if answer.series.is_empty() { vec![shown.chart.title.clone()] } else { answer.series.clone() };
    let titles = ["\"Name\"".to_owned()].into_iter().chain(names.iter().map(|n| quoted(n))).collect::<Vec<_>>().join(",");
    let rows = answer.rows.iter().map(|r| [Cell::Text(&r.label)].into_iter().chain(r.values.iter().map(|v| Cell::Plain(v.map_or_else(String::new, |n| n.to_string())))).collect());
    Ok(csv_file("chart.csv", &titles, rows))
}

// ---- Data ----

fn origin(source: &Source) -> String {
    match &source.link {
        Some(link) if link.every_hours == 1 => "Link, read every hour".into(),
        Some(link) => format!("Link, read every {} hours", link.every_hours),
        None if source.file.is_empty() => "Uploaded file".into(),
        None => source.file.clone(),
    }
}

async fn data_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let sources: Vec<Source> = app.db.read(|r| r.list(SOURCES))?;
    let actions = html! { div class="row" { a class="btn" href="/boards" { "Boards" } a class="btn primary" href="/data/new" { "Add data" } } };
    Ok(page("Data").show(&app, &user, html! {
        (heading("Data", "The tables behind the charts", actions))
        @if sources.is_empty() { div class="card empty" { h2 { "There is no data yet" } p class="muted" { "Upload an Excel or CSV file, or give the link of a Google sheet." } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Name" } th { "From" } th class="num" { "Rows" } th { "Updated" } } }
            tbody { @for s in &sources { tr {
                td { a href={ "/data/" (s.id) } { (s.name) } }
                td class="wide" { (origin(s)) @if let Some(error) = &s.error { div class="error small" { "Last update didn't work: " (error) } } }
                td class="num" { (draw::number(s.rows as f64, "")) }
                td { (time(&app.config, s.updated)) }
            } } }
        } } }
    }))
}

#[derive(Default)]
struct Upload {
    name: String,
    url: String,
    every_hours: String,
    sheet: String,
    file: Option<(String, Bytes)>,
}

fn upload_error(e: MultipartError) -> AppError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AppError::invalid(format!("The file is larger than {} MB", MOST_BYTES / 1024 / 1024))
    } else {
        AppError::invalid("The upload was interrupted. Please try again")
    }
}

impl Upload {
    async fn read(mut form: Multipart) -> Result<Self> {
        let mut upload = Self::default();
        while let Some(part) = form.next_field().await.map_err(upload_error)? {
            let name = part.name().unwrap_or("").to_owned();
            if name == "file" {
                let file = part.file_name().unwrap_or("").to_owned();
                upload.file = Some((file, part.bytes().await.map_err(upload_error)?)).filter(|f| !f.1.is_empty());
                continue;
            }
            let value = part.text().await.map_err(upload_error)?;
            match name.as_str() {
                "name" => upload.name = value,
                "url" => upload.url = value.trim().to_owned(),
                "every_hours" => upload.every_hours = value,
                "sheet" => upload.sheet = value,
                _ => {}
            }
        }
        Ok(upload)
    }
}

const EVERY: [(&str, &str); 4] = [("1", "Hour"), ("6", "6 hours"), ("24", "Day"), ("168", "Week")];

fn every_select(chosen: &str) -> Markup {
    let own = format!("{chosen} hours");
    let mut options = EVERY.to_vec();
    if !EVERY.iter().any(|e| e.0 == chosen) && !chosen.is_empty() { options.push((chosen, &own)); }
    select("Read it again every", "every_hours", &options, chosen)
}

fn upload_page(app: &App, user: &User, typed: &Upload, error: &str) -> Markup {
    page("Add data").show(app, user, html! {
        (heading("Add data", "One table with a name above each column", html! {}))
        form method="post" enctype="multipart/form-data" class="card narrow" {
            label { "File" span class="muted small" { "Excel, OpenDocument or CSV, up to 20 MB." } input type="file" name="file" accept=".xlsx,.xls,.xlsb,.xlsm,.ods,.csv,.tsv,.txt"; }
            p class="muted" { "or" } br;
            label { "Link" span class="muted small" { "A Google sheet that is open for \"Anyone with the link\", or the address of a CSV or Excel file." } input type="url" name="url" value=(typed.url) placeholder="https://docs.google.com/spreadsheets/d/…" autocomplete="off"; }
            (every_select(if typed.every_hours.is_empty() { "24" } else { &typed.every_hours }))
            (field("Name", "name", &typed.name).optional().hint("Leave it empty to use the name of the file."))
            (field("Sheet", "sheet", &typed.sheet).optional().hint("Only for Excel files with several sheets. The first one is used otherwise."))
            (error_text(error))
            button class="btn primary" { "Add" }
        }
    })
}

async fn upload_view(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(upload_page(&app, &user, &Upload::default(), ""))
}

async fn upload_send(State(app): State<App>, Visitor(user): Visitor, form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let refused = |typed: &Upload, why: &str| Ok((StatusCode::UNPROCESSABLE_ENTITY, upload_page(&app, &user, typed, why)).into_response());
    let typed = match Upload::read(form).await { Ok(typed) => typed, Err(e) => return refused(&Upload::default(), &e.message) };
    let added = match (&typed.file, typed.url.is_empty()) {
        (Some(_), false) => Err(AppError::invalid("Choose a file or give a link, not both")),
        (None, true) => Err(AppError::invalid("Choose a file or give a link")),
        (Some((file, bytes)), true) => add_file(&app, typed.name.clone(), typed.sheet.clone(), file.clone(), bytes.clone()).await,
        (None, false) => add_link(&app, SourceSettings {
            name: if typed.name.trim().is_empty() { "Linked data".into() } else { typed.name.clone() },
            url: typed.url.clone(), every_hours: typed.every_hours.parse().unwrap_or(24), sheet: typed.sheet.clone(), columns: vec![],
        }).await,
    };
    match added {
        Ok(source) => Ok(Redirect::to(&format!("/data/{}", source.id)).into_response()),
        Err(e) if e.status.is_client_error() => refused(&typed, &e.message),
        Err(e) => Err(e.into()),
    }
}

/// How many values of a column can't be understood, and one of them.
fn odd_ones(cells: &[String], kind: Kind) -> Option<(usize, String)> {
    let odd = |v: &&String| !table::is_blank(v) && match kind {
        Kind::Text => false,
        Kind::Number | Kind::Comma => table::number(v, kind == Kind::Comma).is_none(),
        Kind::Date | Kind::Us => table::date(v, kind == Kind::Us).is_none(),
    };
    cells.iter().find(odd).map(|first| (cells.iter().filter(odd).count(), first.chars().take(40).collect()))
}

async fn source_view(app: &App, user: &User, id: u64, error: &str) -> PageResult {
    let source = find_source(app, id)?;
    // The first rows, and what can't be read in each column.
    let (raw, odd) = {
        let (app, columns) = (app.clone(), source.columns.clone());
        work(move || {
            let mut raw = app.db.read(|r| load_raw(r, id))?;
            let odd: Vec<_> = raw.columns.iter().zip(&columns).map(|(cells, column)| odd_ones(cells, column.kind)).collect();
            for column in &mut raw.columns { column.truncate(SAMPLE_ROWS); }
            Ok((raw, odd))
        }).await?
    };
    let here = format!("/data/{id}");
    let kinds: Vec<(String, &str)> = Kind::ALL.iter().map(|k| (word(k.0), k.2)).collect();
    let actions = html! { div class="row" {
        a class="btn" href="/data" { "All data" }
        form method="post" action={ (here) "/board" } { button class="btn primary" { "Make a board" } }
    } };
    Ok(page(&source.name).show(app, user, html! {
        (heading(&source.name, &format!("{} · {} · updated {}", origin(&source), count(source.rows, "row", "rows"), time(&app.config, source.updated)), actions))
        (error_text(error))
        @if let Some(error) = &source.error { p class="error" { "The last update didn't work: " (error) ". The numbers from before are still shown." } }
        form method="post" action=(here) {
            div class="card" {
                h2 { "Are the columns understood correctly?" }
                div class="scroll" { table class="columns-table" {
                    thead { tr { @for name in &raw.names { th { (name) } } }
                        tr { @for (i, column) in source.columns.iter().enumerate() { td {
                            input type="hidden" name={ "column" (i) } value=(column.name);
                            select name={ "kind" (i) } aria-label={ "What " (column.name) " is" } { @for (value, text) in &kinds { option value=(value) selected[*value == word(column.kind)] { (text) } } }
                            @if column.kind.is_number() { input name={ "unit" (i) } value=(column.unit) maxlength="12" placeholder="Unit, like $ or kg" aria-label={ "Unit of " (column.name) } autocomplete="off"; }
                        } } }
                    }
                    tbody { @for row in 0..raw.rows() { tr { @for (cells, column) in raw.columns.iter().zip(&source.columns) { td class=[column.kind.is_number().then_some("num")] { (cells[row].chars().take(80).collect::<String>()) } } } } }
                } }
                @if raw.totals > 0 { p class="muted small" { (count(raw.totals, "line", "lines")) " with totals at the end of the file " @if raw.totals == 1 { "is" } @else { "are" } " left out, or everything would be counted twice." } }
                @for (column, odd) in source.columns.iter().zip(&odd) { @if let Some((n, first)) = odd {
                    p class="muted small" { (count(*n, "value", "values")) " in " b { (column.name) } " can't be read as a " @if column.kind.is_date() { "date" } @else { "number" } ", like \"" (first) "\". Charts leave them out." }
                } }
            }
            div class="card narrow" {
                (field("Name", "name", &source.name))
                @if let Some(link) = &source.link {
                    label { "Link" input type="url" name="url" value=(link.url) autocomplete="off" required; }
                    (every_select(&link.every_hours.to_string()))
                    (field("Sheet", "sheet", &source.sheet).optional().hint("Only for Excel files with several sheets."))
                }
                button class="btn primary" { "Save" }
            }
        }
        div class="card narrow" {
            @if source.link.is_some() {
                h2 { "Newer numbers" } p class="muted" { "The link is read again by itself. You can also do it now." } br;
                form method="post" action={ (here) "/refresh" } { button class="btn" { "Read the link now" } }
            } @else {
                h2 { "Put in a newer file" } p class="muted" { "Your charts stay and show the new numbers. Columns need the same names as before." } br;
                form method="post" action={ (here) "/file" } enctype="multipart/form-data" { label { "File" input type="file" name="file" required accept=".xlsx,.xls,.xlsb,.xlsm,.ods,.csv,.tsv,.txt"; } button class="btn" { "Replace" } }
            }
        }
        p { a class="btn danger" href={ (here) "/delete" } { "Delete this data" } }
    }))
}

async fn source_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    source_view(&app, &user, id, "").await
}

/// Back to the data, or the same page with the reason.
async fn done(app: &App, user: &User, id: u64, result: Result<()>) -> PageResult<Response> {
    match result {
        Ok(()) => Ok(Redirect::to(&format!("/data/{id}")).into_response()),
        Err(e) if e.status.is_client_error() && e.status != StatusCode::NOT_FOUND => Ok((StatusCode::UNPROCESSABLE_ENTITY, source_view(app, user, id, &e.message).await?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn source_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<HashMap<String, String>>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let get = |name: &str| form.get(name).cloned().unwrap_or_default();
    let columns = (0..).map_while(|i| Some((form.get(&format!("column{i}"))?.clone(), get(&format!("kind{i}")))))
        .enumerate().filter_map(|(i, (name, kind))| Some(ColumnChoice { name, kind: Kind::ALL.iter().find(|k| k.1 == kind)?.0, unit: form.get(&format!("unit{i}")).cloned() })).collect();
    let settings = SourceSettings { name: get("name"), url: get("url"), every_hours: get("every_hours").parse().unwrap_or(24), sheet: get("sheet"), columns };
    let saved = save_source(&app, id, settings).await.map(|_| ());
    done(&app, &user, id, saved).await
}

async fn file_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let replaced = match Upload::read(form).await {
        Ok(Upload { file: Some((file, bytes)), .. }) => replace_file(&app, id, file, bytes).await.map(|_| ()),
        Ok(_) => Err(AppError::invalid("Choose a file first")),
        Err(e) => Err(e),
    };
    done(&app, &user, id, replaced).await
}

async fn refresh_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let read = refresh(&app, id).await;
    done(&app, &user, id, read).await
}

async fn board_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    let board = start_board(&app, id).await?;
    Ok(Redirect::to(&format!("/boards/{}", board.id)))
}

async fn delete_source_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let title = format!("Delete {}?", find_source(&app, id)?.name);
    Ok(page("Delete data").show(&app, &user, confirm(&title, "The table is deleted here, not where it came from. This can't be undone.", "Delete", &format!("/data/{id}"))))
}

async fn delete_source_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match remove_source(&app, id) { Ok(()) => Ok(Redirect::to("/data").into_response()), failed => done(&app, &user, id, failed).await }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/boards", get(list_page))
        .route("/boards/new", get(new_board_page).post(new_board_send))
        .route("/boards/{id}", get(board_page))
        .route("/boards/{id}/edit", get(settings_page).post(settings_send))
        .route("/boards/{id}/share", post(share_send))
        .route("/boards/{id}/delete", get(delete_board_page).post(delete_board_send))
        .route("/boards/{id}/charts/{chart}", get(chart_page).post(chart_send))
        .route("/boards/{id}/charts/{chart}/move", post(move_send))
        .route("/boards/{id}/charts/{chart}/delete", post(delete_chart_send))
        .route("/boards/{id}/charts/{chart}/numbers.csv", get(numbers_file))
        .route("/data", get(data_page))
        .route("/data/new", get(upload_view).post(upload_send))
        .route("/data/{id}", get(source_page).post(source_send))
        .route("/data/{id}/file", post(file_send))
        .route("/data/{id}/refresh", post(refresh_send))
        .route("/data/{id}/board", post(board_send))
        .route("/data/{id}/delete", get(delete_source_page).post(delete_source_send))
}

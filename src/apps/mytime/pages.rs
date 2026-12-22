//! The day, the report, the projects and the switch that starts and stops recording.

use super::draw::{bars, color, columns, length, Column};
use super::record::PRIVATE;
use super::sums::{loose, name_of, program, ranking, slots, Named};
use super::*;
use crate::clock::clock;
use crate::export::{csv_file, Cell};
use crate::input::select_id;
use crate::ui::{badge, confirm, error_text, field, heading, stat, textarea, Page, PageResult, Visitor};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 4] = [
    ("/time", "My time", Role::Admin), ("/time/report", "Time report", Role::Admin),
    ("/time/projects", "Time projects", Role::Admin), ("/time/recording", "Recording", Role::Admin),
];
const HOUR_MS: u64 = 3_600_000;
const DAY_NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MOST_WINDOWS: usize = 25;
const MOST_PROGRAMS: usize = 10;

fn page<'a>(title: &'a str, current: &'a str) -> Page<'a> {
    Page { title, current, refresh_secs: None }
}

/// Reading and adding up can take a moment, so it doesn't hold up other pages.
async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(AppError::internal)?
}

fn day_name(date: Date) -> String {
    format!("{} {date}", DAY_NAMES[date.weekday()])
}

fn project_rows(projects: &[Project], parts: &[Part]) -> Vec<(String, String, u64)> {
    ranking(parts.iter().map(|p| (p.project, p.ms()))).into_iter().map(|(id, ms)| (name_of(projects, id).to_owned(), color(projects, id), ms)).collect()
}

fn program_rows(programs: &[Named]) -> Vec<(String, String, u64)> {
    let mut rows: Vec<_> = programs.iter().take(MOST_PROGRAMS).map(|p| (p.name.clone(), "c0".to_owned(), p.ms)).collect();
    let rest: u64 = programs.iter().skip(MOST_PROGRAMS).map(|p| p.ms).sum();
    if rest > 0 { rows.push(("All others".into(), "c-other".into(), rest)); }
    rows
}

/// Says that nothing is recorded, because an empty page would look like a fault.
fn paused(app: &App) -> Result<Markup> {
    let is_on = app.db.read(|r| settings(r))?.on;
    Ok(html! { @if !is_on { p class="card notice" {
        "Recording is off. "
        @if look::WORKS_HERE { a href="/time/recording" { "Start it" } " to see where your time goes." } @else { "It only works on Windows, but you can add time by hand." }
    } } })
}

fn sorted_share(s: &Summary) -> String {
    if s.total_ms == 0 { "–".into() } else { format!("{}%", s.sorted_ms * 100 / s.total_ms) }
}

// ---- One day ----

#[derive(Default, Deserialize)]
struct DayQuery {
    #[serde(default)]
    day: String,
}

async fn day_page(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DayQuery>) -> PageResult {
    user.need(Role::Admin)?;
    let today = Date::today(&app.config);
    let date = Date::parse(&query.day).unwrap_or(today);
    let app2 = app.clone();
    let (projects, parts) = work(move || load(&app2, Days { from: date, to: date })).await?;
    let sum = summary(&projects, &parts);
    let entries: Vec<Entry> = app.db.read(|r| r.list(ENTRIES))?;
    let mut entries: Vec<Entry> = entries.into_iter().filter(|e| e.date == date).collect();
    entries.sort_by(|a, b| a.from.cmp(&b.from));
    let midnight = date.start_ms(&app.config);
    let hours = sum.first.zip(sum.last).map(|(first, last)| ((first - midnight) / HOUR_MS, (last - midnight).div_ceil(HOUR_MS)));
    let through = hours.map(|(first, last)| {
        // A short day still gets a readable width.
        let (first, last) = if last - first < 8 { (first.min(16), (first.min(16) + 8).max(last)) } else { (first, last) };
        let edges: Vec<u64> = (first..=last).map(|h| midnight + h * HOUR_MS).collect();
        slots(&parts, &edges).into_iter().zip(first..).map(|(sums, h)| Column { label: format!("{h:02}:00"), title: format!("{h:02}:00 to {:02}:00", h + 1), sums }).collect::<Vec<_>>()
    });
    let windows = ranking(parts.iter().filter(|p| !p.app.is_empty() && p.app != PRIVATE).map(|p| ((p.title.clone(), p.app.clone(), p.project), p.ms())));
    let on = |d: Date| format!("/time?day={}", d.iso());
    let refresh_secs = (date == today).then_some(60);
    let subtitle = match date { d if d == today => "Today".to_owned(), d if d == today.minus_days(1) => "Yesterday".to_owned(), _ => String::new() };
    let actions = html! { a class="btn" href={ "/time/entries/new?day=" (date.iso()) } { "Add time by hand" } };
    Ok(Page { refresh_secs, ..page("My time", "/time") }.show(&app, &user, html! {
        (heading(&day_name(date), &subtitle, actions))
        @if date == today || through.is_none() { (paused(&app)?) }
        form class="row days" {
            a class="btn" href=(on(date.minus_days(1))) aria-label="The day before" { "←" }
            input type="date" name="day" value=(date.iso()) max=(today.iso()) aria-label="Day";
            button class="btn" { "Show" }
            @if date < today { a class="btn" href=(on(date.plus_days(1))) aria-label="The day after" { "→" } }
        }
        @if let Some(through) = through {
            div class="stats amounts" {
                (stat("Time in total", &length(sum.total_ms)))
                (stat("First and last", &format!("{} – {}", clock(&app.config, sum.first.unwrap_or(0)), clock(&app.config, sum.last.unwrap_or(0)))))
                (stat("Longest stretch", &length(sum.longest_ms)))
                (stat("Sorted into projects", &sorted_share(&sum)))
            }
            div class="card" { h2 { "Through the day" } (columns(&projects, &through, true)) }
            div class="halves" {
                div class="card" { h2 { "Projects" } (bars(&project_rows(&projects, &parts))) @if sum.sorted_ms < sum.total_ms { p class="small note" { a href="/time/projects/sort" { "Sort the rest into projects" } } } }
                div class="card" { h2 { "Programs" } (bars(&program_rows(&sum.programs))) }
            }
            @if !windows.is_empty() { div class="card scroll" {
                h2 { "Windows" }
                table {
                    thead { tr { th { "Window" } th { "Program" } th { "Project" } th class="num" { "Time" } } }
                    tbody { @for ((title, app, project), ms) in windows.iter().take(MOST_WINDOWS) { tr {
                        td class="wide" { @if title.is_empty() { span class="muted" { "No title" } } @else { (title) } }
                        td { (app) } td { @if *project > 0 { (name_of(&projects, *project)) } @else { span class="muted" { "–" } } } td class="num when" { (length(*ms)) }
                    } } }
                }
                @if windows.len() > MOST_WINDOWS { p class="muted small note" { "And " (windows.len() - MOST_WINDOWS) " more windows with less time." } }
            } }
        } @else { div class="card empty" { h2 { "Nothing on this day" } p class="muted" { "Recorded time shows up here, and so does time that you add by hand." } } }
        @if !entries.is_empty() { div class="card scroll" {
            h2 { "Added by hand" }
            table { tbody { @for e in &entries { tr {
                td class="when" { (e.from) " – " (e.to) } td class="wide" { a href={ "/time/entries/" (e.id) } { (e.what) } } td { (name_of(&projects, e.project)) }
            } } } }
        } }
    }))
}

// ---- Report ----

fn presets(today: Date) -> [(&'static str, Days); 4] {
    let monday = today.minus_days(today.weekday() as u32);
    let last_month = today.month_start().minus_days(1);
    [
        ("This week", Days { from: monday, to: today }), ("Last week", Days { from: monday.minus_days(7), to: monday.minus_days(1) }),
        ("This month", Days { from: today.month_start(), to: today }), ("Last month", Days { from: last_month.month_start(), to: last_month }),
    ]
}

/// "12.25", the way invoices count hours.
fn decimal_hours(ms: u64) -> String {
    let hundredths = (ms + 18_000) / 36_000;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

async fn report_page(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DaysQuery>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let today = Date::today(&app.config);
    let chosen = query.days(&app);
    let (days, error) = match chosen { Ok(days) => (days, String::new()), Err(e) => (presets(today)[0].1, e.message) };
    let app2 = app.clone();
    let (projects, parts) = work(move || load(&app2, days)).await?;
    let sum = summary(&projects, &parts);
    let edges: Vec<u64> = days.each().chain([days.to.plus_days(1)]).map(|d| d.start_ms(&app.config)).collect();
    let per_day: Vec<Column> = slots(&parts, &edges).into_iter().zip(days.each()).map(|(sums, d)| {
        let (_, _, n) = d.parts();
        Column { label: format!("{} {n}", DAY_NAMES[d.weekday()]), title: day_name(d), sums }
    }).collect();
    let used = per_day.iter().filter(|c| !c.sums.is_empty()).count() as u64;
    let link = |path: &str, d: Days| format!("/time/report{path}?from={}&to={}", d.from.iso(), d.to.iso());
    let title = format!("{} – {}", days.from, days.to);
    let status = if error.is_empty() { StatusCode::OK } else { StatusCode::UNPROCESSABLE_ENTITY };
    Ok((status, page("Time report", "/time/report").show(&app, &user, html! {
        (heading("Time report", &title, html! { a class="btn screen-only" href=(link("/csv", days)) { "Download for Excel" } }))
        (error_text(&error))
        div class="row days screen-only" {
            nav class="tabs" aria-label="Period" { @for (name, d) in presets(today) { a href=(link("", d)) aria-current=[(d == days).then_some("page")] { (name) } } }
            form class="row" {
                input type="date" name="from" value=(days.from.iso()) aria-label="First day"; "–"
                input type="date" name="to" value=(days.to.iso()) aria-label="Last day";
                button class="btn" { "Show" }
            }
        }
        @if parts.is_empty() { (paused(&app)?) div class="card empty" { p class="muted" { "Nothing in these days." } } } @else {
            div class="stats amounts" {
                (stat("Time in total", &length(sum.total_ms)))
                (stat("Days with time", &used.to_string()))
                (stat("On such a day", &length(sum.total_ms / used.max(1))))
                (stat("Sorted into projects", &sorted_share(&sum)))
            }
            div class="card" { h2 { "Per day" } (columns(&projects, &per_day, false)) }
            div class="card scroll" {
                h2 { "Projects" }
                table {
                    thead { tr { th { "Project" } th class="num" { "Share" } th class="num" { "Time" } th class="num" { "Hours" } } }
                    tbody {
                        @for (id, ms) in ranking(parts.iter().map(|p| (p.project, p.ms()))) { tr {
                            td { ul class="legend plain-legend" { li { i class=(color(&projects, id)) {} span { (name_of(&projects, id)) } } } }
                            td class="num" { ((ms * 100 + sum.total_ms / 2) / sum.total_ms.max(1)) "%" } td class="num" { (length(ms)) } td class="num" { (decimal_hours(ms)) }
                        } }
                        tr class="sum" { td { b { "All" } } td {} td class="num" { b { (length(sum.total_ms)) } } td class="num" { b { (decimal_hours(sum.total_ms)) } } }
                    }
                }
            }
            div class="card" { h2 { "Programs" } (bars(&program_rows(&sum.programs))) }
        }
    })).into_response())
}

/// No window titles, because this file is made to be passed on.
async fn report_csv(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DaysQuery>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let days = query.days(&app)?;
    let app2 = app.clone();
    let (projects, parts) = work(move || load(&app2, days)).await?;
    let mut rows = Vec::new();
    for date in days.each() {
        let (from, to) = Days { from: date, to: date }.range(&app);
        // Recorded parts can cross midnight.
        let today = parts.iter().filter(|p| p.start < to && p.end > from).map(|p| {
            let what = if p.app.is_empty() { p.title.as_str() } else { program(p) };
            ((name_of(&projects, p.project), what), p.end.min(to) - p.start.max(from))
        });
        let mut sums = ranking(today);
        sums.sort_by_key(|s| s.0 .0);
        rows.extend(sums.into_iter().filter(|s| s.1 >= 18_000).map(|((project, what), ms)| (date, project, what, ms)));
    }
    let name = format!("time-{}-to-{}.csv", days.from.iso(), days.to.iso());
    let cells = rows.iter().map(|(date, project, what, ms)| vec![Cell::Plain(date.iso()), Cell::Text(project), Cell::Text(what), Cell::Plain(decimal_hours(*ms))]);
    Ok(csv_file(&name, "Date,Project,Program or work,Hours", cells))
}

// ---- Projects ----

fn projects_of(app: &App) -> Result<Vec<Project>> {
    app.db.read(|r| r.list(PROJECTS))
}

async fn projects_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let projects = projects_of(&app)?;
    let actions = html! { div class="row" { a class="btn" href="/time/projects/sort" { "Sort time" } a class="btn primary" href="/time/projects/new" { "Add a project" } } };
    Ok(page("Time projects", "/time/projects").show(&app, &user, html! {
        (heading("Time projects", "Time is sorted by words in the program or window title", actions))
        @if projects.is_empty() { div class="card empty" {
            h2 { "There are no projects yet" }
            p class="muted" { "A project can be a client, a kind of work or a habit, like \"Harbor Bikes\", \"Email\" or \"Videos\"." }
        } } @else { div class="card scroll" { table {
            thead { tr { th { "Project" } th { "Words" } } }
            tbody { @for p in &projects { tr {
                td { ul class="legend plain-legend" { li { i class=(color(&projects, p.id)) {} a href={ "/time/projects/" (p.id) } { (p.name) } } } }
                td class="wide" { @if p.words.is_empty() { span class="muted" { "None, only for time added by hand" } } @else { @for w in &p.words { span class="tag" { (w) } " " } } }
            } } }
        } } }
    }))
}

#[derive(Default, Deserialize)]
struct ProjectForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    words: String,
}

impl ProjectForm {
    fn settings(&self) -> ProjectSettings {
        ProjectSettings { name: self.name.clone(), words: self.words.lines().map(str::to_owned).collect() }
    }
}

fn project_form(app: &App, user: &User, id: Option<u64>, form: &ProjectForm, error: &str) -> Markup {
    let title = if id.is_some() { "Edit project" } else { "Add a project" };
    page(title, "/time/projects").show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &form.name))
            (textarea("Words", "words", &form.words, "One per line, like \"harborbikes.com\", \"Harbor\" or \"Figma\". Windows with one of them count for this project, also those from the past. If two projects fit, the longer word wins."))
            (error_text(error))
            div class="row" {
                button class="btn primary" { "Save" }
                a class="btn" href="/time/projects" { "Cancel" }
                @if let Some(id) = id { span class="spacer" {} a class="btn danger" href={ "/time/projects/" (id) "/delete" } { "Delete" } }
            }
        }
    })
}

async fn new_project_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(project_form(&app, &user, None, &ProjectForm::default(), ""))
}

/// Back to the form with what was typed, or on to the next page.
fn after<T>(saved: Result<T>, to: &str, form: impl FnOnce(&str) -> Markup) -> Response {
    match saved {
        Ok(_) => Redirect::to(to).into_response(),
        Err(e) => (e.status, form(&e.message)).into_response(),
    }
}

async fn create_project_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<ProjectForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    Ok(after(save_project(&app, None, &form.settings()), "/time/projects", |e| project_form(&app, &user, None, &form, e)))
}

fn find_project(app: &App, id: u64) -> Result<Project> {
    app.db.read(|r| require(r.get(PROJECTS, id)?, "Project"))
}

async fn edit_project_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let p = find_project(&app, id)?;
    Ok(project_form(&app, &user, Some(id), &ProjectForm { name: p.name, words: p.words.join("\n") }, ""))
}

async fn edit_project_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ProjectForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    Ok(after(save_project(&app, Some(id), &form.settings()), "/time/projects", |e| project_form(&app, &user, Some(id), &form, e)))
}

async fn delete_project_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let p = find_project(&app, id)?;
    let text = format!("\"{}\" and its words are deleted. The time itself stays and becomes \"not sorted\".", p.name);
    Ok(page("Delete project", "/time/projects").show(&app, &user, confirm("Delete this project?", &text, "Delete", &format!("/time/projects/{id}"))))
}

async fn delete_project_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    remove_project(&app, id)?;
    Ok(Redirect::to("/time/projects").into_response())
}

// ---- Sorting ----

#[derive(Default, Deserialize)]
struct SortForm {
    #[serde(default)]
    word: String,
    #[serde(default)]
    project: u64,
    /// For a project that doesn't exist yet.
    #[serde(default)]
    name: String,
}

async fn sort_view(app: &App, user: &User, error: &str) -> Result<Markup> {
    let today = Date::today(&app.config);
    let app2 = app.clone();
    let (projects, parts) = work(move || load(&app2, Days { from: today.minus_days(13), to: today })).await?;
    let loose = loose(&parts);
    let choices: Vec<(u64, String)> = projects.iter().map(|p| (p.id, p.name.clone())).collect();
    Ok(page("Sort time", "/time/projects").show(app, user, html! {
        (heading("Sort time", "What isn't in a project yet, from the last 14 days", html! { a class="btn" href="/time/projects" { "Done" } }))
        (error_text(error))
        @if loose.is_empty() { div class="card empty" { h2 { "Everything is sorted" } p class="muted" { "Windows with less than a minute are left out here." } } }
        @for l in &loose { form method="post" class="card sort-row" {
            div {
                h2 { (l.word) }
                p class="muted small" { (length(l.ms)) @if l.app != l.word { " · " (l.app) } }
                @for title in &l.titles { p class="small cut" { (title) } }
            }
            div class="sort-fields" {
                label { "Word" input name="word" value=(l.word) required maxlength="100" autocomplete="off"; }
                (select_id("Project", "project", "New project:", &choices, choices.first().map_or(0, |c| c.0)))
                label class="new-name" { "Name of the new project" input name="name" value="" maxlength="60" autocomplete="off"; }
                button class="btn" { "Add" }
            }
        } }
    }))
}

async fn sort_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(sort_view(&app, &user, "").await?)
}

async fn sort_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<SortForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let saved = if form.project > 0 { add_word(&app, form.project, &form.word) } else {
        save_project(&app, None, &ProjectSettings { name: form.name.clone(), words: vec![form.word.clone()] })
    };
    match saved {
        Ok(_) => Ok(Redirect::to("/time/projects/sort").into_response()),
        Err(e) => Ok((e.status, sort_view(&app, &user, &e.message).await?).into_response()),
    }
}

// ---- Time by hand ----

fn entry_form(app: &App, user: &User, id: Option<u64>, form: &EntryForm, error: &str) -> Result<Markup> {
    let title = if id.is_some() { "Edit time" } else { "Add time by hand" };
    let choices: Vec<(u64, String)> = projects_of(app)?.into_iter().map(|p| (p.id, p.name)).collect();
    Ok(page(title, "/time").show(app, user, html! {
        (heading(title, "For meetings, calls and work away from the computer", html! {}))
        form method="post" class="card narrow" {
            (field("What you did", "what", &form.what).hint("Like \"Call with Harbor Bikes\"."))
            (select_id("Project", "project", "No project", &choices, form.project))
            (field("Day", "date", &form.date).date())
            div class="pair" {
                label { "From" input type="time" name="from" value=(form.from) required; }
                label { "To" input type="time" name="to" value=(form.to) required; }
            }
            p class="muted small" { "This replaces what was recorded in the same minutes, so nothing counts twice." } br;
            (error_text(error))
            div class="row" {
                button class="btn primary" { "Save" }
                a class="btn" href={ "/time?day=" (form.date) } { "Cancel" }
                @if let Some(id) = id { span class="spacer" {} button class="btn danger" formaction={ "/time/entries/" (id) "/delete" } formnovalidate { "Delete" } }
            }
        }
    }))
}

#[derive(Default, Deserialize)]
struct EntryForm {
    #[serde(default)]
    what: String,
    #[serde(default)]
    project: u64,
    #[serde(default)]
    date: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    to: String,
}

impl EntryForm {
    fn entry(&self) -> Result<Entry> {
        let date = crate::input::date(&self.date, "Day")?.ok_or_else(|| AppError::invalid("Choose a day"))?;
        Ok(Entry { id: 0, date, from: self.from.clone(), to: self.to.clone(), what: self.what.clone(), project: self.project })
    }
}

async fn new_entry_page(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DayQuery>) -> PageResult {
    user.need(Role::Admin)?;
    let date = Date::parse(&query.day).unwrap_or_else(|| Date::today(&app.config));
    Ok(entry_form(&app, &user, None, &EntryForm { date: date.iso(), ..Default::default() }, "")?)
}

fn after_entry(app: &App, user: &User, id: Option<u64>, form: &EntryForm) -> PageResult<Response> {
    match form.entry().and_then(|e| save_entry(app, id, e)) {
        Ok(e) => Ok(Redirect::to(&format!("/time?day={}", e.date.iso())).into_response()),
        Err(e) => Ok((e.status, entry_form(app, user, id, form, &e.message)?).into_response()),
    }
}

async fn create_entry_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<EntryForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    after_entry(&app, &user, None, &form)
}

fn find_entry(app: &App, id: u64) -> Result<Entry> {
    app.db.read(|r| require(r.get(ENTRIES, id)?, "Entry"))
}

async fn edit_entry_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let e = find_entry(&app, id)?;
    Ok(entry_form(&app, &user, Some(id), &EntryForm { what: e.what, project: e.project, date: e.date.iso(), from: e.from, to: e.to }, "")?)
}

async fn edit_entry_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<EntryForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    after_entry(&app, &user, Some(id), &form)
}

async fn delete_entry_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let entry = find_entry(&app, id)?;
    remove_entry(&app, id)?;
    Ok(Redirect::to(&format!("/time?day={}", entry.date.iso())).into_response())
}

// ---- Recording ----

#[derive(Default, Deserialize)]
struct RecordingForm {
    #[serde(default)]
    private: String,
    /// "on" or "off". Empty keeps it as it is.
    #[serde(default)]
    switch: String,
}

fn recording_view(app: &App, user: &User, private: Option<&str>, error: &str) -> Result<Markup> {
    let now = app.db.read(|r| settings(r))?;
    let words = now.private.join("\n");
    let mytime = &app.config.mytime;
    Ok(page("Recording", "/time/recording").show(app, user, html! {
        (heading("Recording", "What this program writes down about this computer", html! {}))
        (error_text(error))
        form method="post" class="card narrow" {
            p class="stat" { @if now.on { (badge("up", "●", "Recording")) } @else { (badge("", "■", "Off")) } }
            br;
            p { "While it's on, it writes down which program and window is in front, and for how long. It never reads what you type, and takes no pictures of the screen." }
            br;
            p { "Everything stays in one file on this computer. Only admins of this dashboard can see it. After " (mytime.away_minutes) " minutes without mouse and keyboard, the time stops. Recordings are deleted after " (mytime.keep_days) " days." }
            br;
            p { b { "Is this someone else's computer?" } " Tell them first, and check what your country's rules say." }
            br;
            (textarea("Private words", "private", private.unwrap_or(&words), "One per line. Windows with one of these words are kept as \"Private\", without program and title."))
            div class="row" {
                @if now.on { button class="btn primary" name="switch" value="off" { "Stop recording" } }
                @else if look::WORKS_HERE { button class="btn primary" name="switch" value="on" { "Start recording" } }
                button class="btn" name="switch" value="" { "Save the words" }
            }
            @if !look::WORKS_HERE { p class="muted small note" { "Recording only works on Windows." } }
        }
        form class="card narrow" action="/time/recording/delete" {
            h2 { "Delete recordings" }
            div class="pair" { (field("First day", "from", "").date()) (field("Last day", "to", "").date()) }
            button class="btn danger" { "Delete these days" }
        }
    }))
}

async fn recording_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(recording_view(&app, &user, None, "")?)
}

async fn recording_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<RecordingForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let was_on = app.db.read(|r| settings(r))?.on;
    let on = match form.switch.as_str() { "on" => true, "off" => false, _ => was_on };
    match save_settings(&app, Settings { on, private: form.private.lines().map(str::to_owned).collect() }) {
        Ok(_) => Ok(Redirect::to("/time/recording").into_response()),
        Err(e) => Ok((e.status, recording_view(&app, &user, Some(&form.private), &e.message)?).into_response()),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DaysQuery>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let days = match days_to_delete(&query) {
        Ok(days) => days,
        Err(e) => return Ok((e.status, recording_view(&app, &user, None, &e.message)?).into_response()),
    };
    let text = format!("Everything recorded from {} to {} is deleted for good. Time that you added by hand stays.", days.from, days.to);
    Ok(page("Delete recordings", "/time/recording").show(&app, &user, confirm("Delete these recordings?", &text, "Delete", "/time/recording")).into_response())
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Query(query): Query<DaysQuery>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    forget(&app, days_to_delete(&query)?)?;
    Ok(Redirect::to("/time/recording").into_response())
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/time", get(day_page))
        .route("/time/report", get(report_page))
        .route("/time/report/csv", get(report_csv))
        .route("/time/projects", get(projects_page))
        .route("/time/projects/new", get(new_project_page).post(create_project_form))
        .route("/time/projects/sort", get(sort_page).post(sort_form))
        .route("/time/projects/{id}", get(edit_project_page).post(edit_project_form))
        .route("/time/projects/{id}/delete", get(delete_project_page).post(delete_project_form))
        .route("/time/entries/new", get(new_entry_page).post(create_entry_form))
        .route("/time/entries/{id}", get(edit_entry_page).post(edit_entry_form))
        .route("/time/entries/{id}/delete", post(delete_entry_form))
        .route("/time/recording", get(recording_page).post(recording_form))
        .route("/time/recording/delete", get(delete_page).post(delete_form))
}

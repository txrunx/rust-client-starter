//! The web pages of the browser helper.

use super::*;
use crate::clock::{clock, duration, time};
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, textarea, Page, PageResult, Visitor};
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use redb::ReadableTable;

pub const MENU: (&str, &str, Role) = ("/browse", "Browser helper", Role::Editor);
const MOST_ROWS: usize = 200;

fn page(title: &str) -> Page<'_> {
    Page { title, current: MENU.0, refresh_secs: None }
}

fn stage_badge(stage: Stage) -> Markup {
    match stage {
        Stage::Running => badge("retry", "…", "Working"),
        Stage::Waiting => badge("retry", "?", "Needs your answer"),
        Stage::Done => badge("up", "✓", "Done"),
        Stage::NotDone => badge("down", "!", "Could not do it"),
        Stage::Failed => badge("down", "!", "Failed"),
        Stage::Stopped => badge("", "■", "Stopped"),
    }
}

fn money(cost: f64) -> String {
    if cost <= 0.0 { "–".into() } else if cost < 0.01 { "under $0.01".into() } else { format!("${cost:.2}") }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let (tasks, runs): (Vec<Task>, Vec<Run>) = app.db.read(|r| Ok((r.list(TASKS)?, r.list(RUNS)?)))?;
    let actions = html! { a class="btn primary" href="/browse/new" { "New task" } };
    let refresh_secs = runs.iter().any(Run::is_open).then_some(4);
    Ok(Page { refresh_secs, ..page("Browser helper") }.show(&app, &user, html! {
        (heading("Browser helper", "Does tasks on websites and asks before anything important", actions))
        @for run in runs.iter().filter(|r| r.stage == Stage::Waiting) { @if let Some(asks) = &run.asks {
            a class="card pick asks" href={ "/browse-runs/" (run.id) } { b { (run.name) " needs your answer" } span { (asks.text) } }
        } }
        @if tasks.is_empty() { div class="card empty" { h2 { "No tasks yet" } p class="muted" { "Describe something that you do on a website again and again." } a class="btn" href="/browse/new" { "New task" } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Task" } th { "Last time" } th { "" } } }
            tbody { @for task in &tasks { @let last = runs.iter().rev().find(|r| r.task == task.id); tr {
                td class="wide" { a href={ "/browse/" (task.id) } { (task.settings.name) } p class="muted small" { (task.settings.hosts().join(", ")) } }
                td { @if let Some(run) = last { (stage_badge(run.stage)) } @else { "–" } }
                td { @if let Some(run) = last { (time(&app.config, run.began)) } }
            } } }
        } } }
    }))
}

// ---- Settings ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct TaskForm { name: String, url: String, what: String, sites: String, sending: String, most_steps: String, every_hours: String, keeps_sign_in: Option<String> }

impl TaskForm {
    fn of(s: &TaskSettings) -> Self {
        let sending = match s.sending { Mode::Ask => "ask", Mode::Never => "never", Mode::Free => "free" };
        Self { name: s.name.clone(), url: s.url.clone(), what: s.what.clone(), sites: s.sites.clone(), sending: sending.into(), most_steps: s.most_steps.to_string(), every_hours: s.every_hours.to_string(), keeps_sign_in: s.keeps_sign_in.then(|| "on".into()) }
    }

    fn settings(&self) -> Result<TaskSettings> {
        let number = |t: &str, label: &str| t.trim().parse::<u32>().map_err(|_| AppError::invalid(format!("Enter a whole number for \"{label}\"")));
        let sending = match self.sending.as_str() { "never" => Mode::Never, "free" => Mode::Free, _ => Mode::Ask };
        Ok(TaskSettings { name: self.name.clone(), url: self.url.clone(), what: self.what.clone(), sites: self.sites.clone(), sending, most_steps: number(&self.most_steps, "Steps at most")?, every_hours: number(&self.every_hours, "Do it again")?.into(), keeps_sign_in: self.keeps_sign_in.is_some() })
    }
}

fn form_view(app: &App, user: &User, form: &TaskForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit task" } else { "New task" };
    let back = id.map_or("/browse".into(), |id| format!("/browse/{id}"));
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &form.name))
            (field("Website", "url", &form.url).hint("Where it begins, like https://example.com."))
            div class="tall-text" { (textarea("What should it do?", "what", &form.what, "Explain it like to a new colleague. Say what the answer should contain.")) }
            (select("When something would be sent", "sending", &[("ask", "Ask me first"), ("never", "Never send anything, only read"), ("free", "Send forms by itself, but ask before paying or deleting")], &form.sending))
            (textarea("Other websites it may open", "sites", &form.sites, "One per line, like example.com. A * allows every website."))
            (checkbox("Stay signed in, so I can sign in once for this task", "keeps_sign_in", form.keeps_sign_in.is_some()))
            (select("Do it again", "every_hours", &[("0", "Only when I say so"), ("1", "Every hour"), ("6", "Every 6 hours"), ("24", "Every day"), ("168", "Every week")], &form.every_hours))
            (field("Steps at most", "most_steps", &form.most_steps).number(1, 100).hint("Every step costs a little."))
            p class="muted small" { "The text of the pages it opens goes to the AI. Never write passwords here." } br;
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &TaskForm { most_steps: "30".into(), ..Default::default() }, None, ""))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<TaskForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match form.settings().and_then(|s| create(&app, s)) {
        Ok(task) => Ok(Redirect::to(&format!("/browse/{}", task.id)).into_response()),
        Err(e) => Ok((e.status, form_view(&app, &user, &form, None, &e.message)).into_response()),
    }
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &TaskForm::of(&load(&app, id)?.settings), Some(id), ""))
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<TaskForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match form.settings().and_then(|s| change(&app, id, s)) {
        Ok(_) => Ok(Redirect::to(&format!("/browse/{id}")).into_response()),
        Err(e) => Ok((e.status, form_view(&app, &user, &form, Some(id), &e.message)).into_response()),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let task = load(&app, id)?;
    Ok(page("Delete task").show(&app, &user, confirm("Delete task", &format!("\"{}\" and its history, pictures and files will be deleted for good.", task.settings.name), "Delete", &format!("/browse/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Redirect::to("/browse"))
}

// ---- One task ----

async fn task_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let task = load(&app, id)?;
    let runs = runs_of(&app, id)?;
    let s = &task.settings;
    let is_open = runs.iter().any(Run::is_open);
    let actions = html! { div class="row" {
        @if !is_open { form method="post" action={ "/browse/" (id) "/run" } { button class="btn primary" { "Do it now" } } a class="btn" href={ "/browse/" (id) "/edit" } { "Edit" } }
    } };
    let sending = match s.sending { Mode::Ask => "Asks before it sends something", Mode::Never => "Only reads", Mode::Free => "Sends forms by itself, asks before paying or deleting" };
    let again = match s.every_hours { 0 => "only when you say so".into(), 1 => "every hour".into(), 24 => "every day".into(), 168 => "every week".into(), h => format!("every {h} hours") };
    Ok(Page { refresh_secs: is_open.then_some(3), ..page(&s.name) }.show(&app, &user, html! {
        (heading(&s.name, &s.url, actions))
        div class="card" {
            h2 { "Task" }
            p class="page-text" { (s.what) } br;
            p class="muted small" { (sending) ". May open " (if s.sites.split_whitespace().any(|h| h == "*") { "every website".into() } else { s.hosts().join(", ") }) ". Works " (again) "." }
        }
        @if s.keeps_sign_in && !is_open { div class="card" {
            h2 { "Sign-in" }
            @if is_this_computer(&app) {
                p { "Open a browser window on this computer, sign in there, then close the whole window. The helper stays signed in and never sees your password." } br;
                form method="post" action={ "/browse/" (id) "/sign-in" } { button class="btn" { "Open the window" } }
            } @else { p class="muted" { "Signing in only works when this program runs on your own computer." } }
        } }
        div class="card" {
            h2 { "History" }
            @if runs.is_empty() { p class="muted" { "It hasn't been done yet." } }
            @else { div class="scroll" { table { tbody { @for run in &runs { tr {
                td { a href={ "/browse-runs/" (run.id) } { (time(&app.config, run.began)) } } td { (stage_badge(run.stage)) }
                td class="wide" { p class="cut-two" { (if run.error.is_empty() { &run.answer } else { &run.error }) } } td class="num" { (money(run.cost)) }
            } } } } } }
        }
        @if !is_open { a class="muted small" href={ "/browse/" (id) "/delete" } { "Delete this task" } }
    }))
}

async fn run_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    Ok(Redirect::to(&format!("/browse-runs/{}", begin(&app, id)?.id)))
}

async fn sign_in_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    sign_in(&app, id)?;
    Ok(Redirect::to(&format!("/browse/{id}")))
}

// ---- One run ----

fn result_card(run: &Run) -> Markup {
    html! { div class="card" {
        h2 { "Answer" }
        p class="page-text" { (run.answer) }
        @if !run.rows.is_empty() {
            br; div class="scroll" { table {
                thead { tr { @for c in &run.columns { th { (c) } } } }
                tbody { @for row in run.rows.iter().take(MOST_ROWS) { tr { @for cell in row { td { (cell) } } } } }
            } } br;
            @if run.rows.len() > MOST_ROWS { p class="muted small" { "The file has all " (run.rows.len()) " rows." } br; }
            a class="btn" href={ "/browse-runs/" (run.id) "/csv" } { "Table for Excel" }
        }
    } }
}

async fn run_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let run = load_run(&app, id)?;
    let actions = html! { div class="row" {
        @if run.is_open() { form method="post" action={ "/browse-runs/" (id) "/stop" } { button class="btn danger" { "Stop it" } } }
        a class="btn" href={ "/browse/" (run.task) } { "To the task" }
    } };
    // A page that reloads would lose what is being typed.
    let refresh_secs = (run.stage == Stage::Running).then_some(2);
    let took = if run.finished > 0 { duration(run.finished.saturating_sub(run.began)) } else { duration(now_ms().saturating_sub(run.began)) };
    let picture = |n: usize| format!("/browse-runs/{id}/pictures/{n}");
    let last = run.steps.iter().rposition(|s| s.has_picture);
    Ok(Page { refresh_secs, ..page(&run.name) }.show(&app, &user, html! {
        (heading(&run.name, &format!("Began {}", time(&app.config, run.began)), actions))
        p class="row lead" { (stage_badge(run.stage)) span class="muted" { (took) } @if run.cost > 0.0 { span class="muted" { "AI: " (money(run.cost)) } } }
        @if !run.error.is_empty() { p class="error" { (run.error) } }
        @if let Some(asks) = &run.asks { div class="card asks" {
            h2 { (asks.text) }
            @if asks.is_question { form method="post" action={ "/browse-runs/" (id) "/answer" } { (field("Your answer", "answer", "").hint("Don't write passwords here. It goes to the AI.")) button class="btn primary" { "Answer" } } }
            @else {
                p class="muted" { "The picture below shows the page as it is now." } br;
                div class="row" { @for (value, text, class) in [("yes", "Yes, do it", "btn primary"), ("no", "No", "btn")] { form method="post" action={ "/browse-runs/" (id) "/answer" } { input type="hidden" name="answer" value=(value); button class=(class) { (text) } } } }
            }
        } }
        @if !run.answer.is_empty() { (result_card(&run)) }
        @if !run.files.is_empty() { div class="card" { h2 { "Files" } @for (n, file) in run.files.iter().enumerate() { p { a href={ "/browse-runs/" (id) "/files/" (n) } { (file.name) } " " span class="muted small" { (file.size.div_ceil(1024)) " KB" } } } } }
        div class="run-view" {
            @if let Some(n) = last { a class="card shot" href=(picture(n)) { img src=(picture(n)) alt="The page in the browser"; } }
            div class="card" {
                h2 { "Steps" }
                @if run.steps.is_empty() { p class="muted" { @if run.is_open() { "The browser is starting." } @else { "It ended before the first step." } } }
                ol class="walk" { @for (n, step) in run.steps.iter().enumerate() { li class=[step.is_bad.then_some("bad")] {
                    span { (step.text) } " " span class="muted small" { (clock(&app.config, step.at)) @if step.has_picture { " · " a href=(picture(n)) { "Picture" } } }
                } } }
            }
        }
    }))
}

async fn stop_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    stop(&app, id)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(Redirect::to(&format!("/browse-runs/{id}")))
}

async fn answer_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Answer>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    answer(&app, id, &form.answer)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(Redirect::to(&format!("/browse-runs/{id}")))
}

async fn picture(State(app): State<App>, Visitor(user): Visitor, Path((id, n)): Path<(u64, u32)>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let bytes = app.db.read(|r| Ok(r.0.open_table(PICTURES)?.get((id, n))?.map(|b| b.value().to_vec())))?;
    Ok(([(header::CONTENT_TYPE, "image/jpeg")], require(bytes, "Picture")?).into_response())
}

async fn file(State(app): State<App>, Visitor(user): Visitor, Path((id, n)): Path<(u64, u32)>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let run = load_run(&app, id)?;
    let bytes = app.db.read(|r| Ok(r.0.open_table(FILES)?.get((id, n))?.map(|b| b.value().to_vec())))?;
    let name: String = run.files.get(n as usize).map_or("file", |f| f.name.as_str()).chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
    let headers = [(header::CONTENT_TYPE, "application/octet-stream".to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))];
    Ok((headers, require(bytes, "File")?).into_response())
}

async fn csv(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let run = load_run(&app, id)?;
    let titles = std::iter::once("No.".to_owned()).chain(run.columns.iter().map(|c| quoted(c))).collect::<Vec<_>>().join(",");
    Ok(csv_file(&format!("task-{}-run-{id}.csv", run.task), &titles, run.rows.iter().zip(1..).map(|(row, n)| std::iter::once(Cell::Plain(n.to_string())).chain(row.iter().map(|c| Cell::Text(c))).collect())))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/browse", get(list_page))
        .route("/browse/new", get(new_page).post(new_form))
        .route("/browse/{id}", get(task_page))
        .route("/browse/{id}/edit", get(edit_page).post(edit_form))
        .route("/browse/{id}/delete", get(delete_page).post(delete_form))
        .route("/browse/{id}/run", post(run_form))
        .route("/browse/{id}/sign-in", post(sign_in_form))
        .route("/browse-runs/{id}", get(run_page))
        .route("/browse-runs/{id}/stop", post(stop_form))
        .route("/browse-runs/{id}/answer", post(answer_form))
        .route("/browse-runs/{id}/pictures/{n}", get(picture))
        .route("/browse-runs/{id}/files/{n}", get(file))
        .route("/browse-runs/{id}/csv", get(csv))
}

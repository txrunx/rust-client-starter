//! The list, the picture of one flow, how it starts, and its history.

use super::run::{Logged, Run, Stage};
use super::step_pages::{after, back_to};
use super::steps::{home, short, Spot};
use super::*;
use crate::clock::time;
use crate::ui::{badge, confirm, error_text, field, heading, select, site, Page, PageResult, Visitor};
use axum::response::{Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [("/flows", "Automations", Role::Editor), ("/flows/tables", "Tables", Role::Editor), ("/flows/secrets", "Secrets", Role::Editor)];
const DAY_NAMES: [(&str, &str); 7] = [("mon", "Mon"), ("tue", "Tue"), ("wed", "Wed"), ("thu", "Thu"), ("fri", "Fri"), ("sat", "Sat"), ("sun", "Sun")];

pub fn page(title: &str) -> Page<'_> {
    Page { title, current: "/flows", refresh_secs: None }
}

fn on_badge(flow: &Flow) -> Markup {
    if !flow.problem.is_empty() && flow.on { return badge("retry", "!", "On, with a problem") }
    if flow.on { badge("up", "✓", "On") } else { badge("", "■", "Off") }
}

fn run_badge(app: &App, run: &Run) -> Markup {
    match run.stage {
        Stage::Running => badge("up", "▶", "Running"),
        Stage::Waiting => badge("retry", "…", &format!("Waits until {}", time(&app.config, run.until.unwrap_or(0)))),
        Stage::Done => badge("up", "✓", "Done"),
        Stage::Failed => badge("down", "!", "Failed"),
        Stage::Stopped => badge("", "■", "Stopped"),
    }
}

// ---- The list ----

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let flows: Vec<(Flow, Option<Run>)> = app.db.read(|r| r.list::<Flow>(FLOWS)?.into_iter().map(|f| { let last = run::of_flow(r, f.id, 1)?.pop(); Ok((f, last)) }).collect())?;
    let actions = html! { a class="btn primary" href="/flows/new" { "New automation" } };
    Ok(page("Automations").show(&app, &user, html! {
        (heading("Automations", "Something happens, then the steps run by themselves", actions))
        @if flows.is_empty() { div class="card empty" { h2 { "There are no automations yet" } p class="muted" { "Begin with a ready-made one, like orders into a table or news to the team chat." } a class="btn" href="/flows/new" { "Look at them" } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Automation" } th { "Starts" } th { "" } th { "Last run" } } }
            tbody { @for (f, last) in &flows { tr {
                td class="wide" { a href={ "/flows/" (f.id) } { (f.name) } } td { (f.start.about(&app)) } td { (on_badge(f)) }
                td { @match last { Some(run) => { a class="plain" href={ "/flows/runs/" (run.id) } { (run_badge(&app, run)) } p class="muted small" { (time(&app.config, run.began)) } }, None => span class="muted" { "–" } } }
            } } }
        } } }
    }))
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(page("New automation").show(&app, &user, html! {
        (heading("New automation", "Pick one to begin with. Everything can be changed, and it's off at first", html! {}))
        div class="tiles" { @for r in &ready::ALL { form method="post" class="card" { h2 { (r.name) } p class="muted" { (r.about) } br; button class="btn" name="key" value=(r.key) { "Use this" } } } }
    }))
}

#[derive(Deserialize)]
struct NewForm { #[serde(default)] key: String }

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<NewForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    let flow = create(&app, ready::settings(&form.key).ok_or_else(|| AppError::invalid("Choose one of the automations"))?)?;
    Ok(Redirect::to(&format!("/flows/{}", flow.id)))
}

// ---- One flow ----

struct Picture<'a> { flow: &'a Flow, last: BTreeMap<u64, bool> }

impl Picture<'_> {
    fn plus(&self, into: Spot, at: usize) -> Markup {
        html! { a class="flow-plus" href={ "/flows/" (self.flow.id) "/add?into=" (into) "&at=" (at) } aria-label="Add a step here" title="Add a step here" { "+" } }
    }

    fn steps(&self, steps: &[Step], into: Spot) -> Markup {
        html! {
            @for (at, step) in steps.iter().enumerate() {
                (self.plus(into, at))
                a class={ "card flow-step" @if self.last.get(&step.id) == Some(&false) { " failed" } } href={ "/flows/" (self.flow.id) "/steps/" (step.id) } {
                    span class="muted small" { (step.action.title()) @match self.last.get(&step.id) { Some(true) => span class="flow-mark" title="Worked last time" { " ✓" }, Some(false) => span class="flow-mark" title="Failed last time" { " ! Failed" }, None => {} } }
                    b { @if step.name.is_empty() { (step.action.title()) } @else { (step.name) } }
                    @let about = step.action.about();
                    @if !about.is_empty() { span class="small cut" { (short(&about, 90)) } }
                }
                @match &step.action {
                    Action::Check { yes, no, .. } => div class="flow-ways" {
                        div { span class="tag" { "Yes" } (self.steps(yes, Spot { step: step.id, way: 0 })) }
                        div { span class="tag" { "No" } (self.steps(no, Spot { step: step.id, way: 1 })) }
                    },
                    Action::Each { steps, .. } => div class="flow-inside" { span class="tag" { "For each entry" } (self.steps(steps, Spot { step: step.id, way: 0 })) },
                    _ => {}
                }
            }
            (self.plus(into, steps.len()))
        }
    }
}

fn flow_view(app: &App, user: &User, headers: &HeaderMap, flow: &Flow, error: &str) -> Result<Markup> {
    let (runs, last) = app.db.read(|r| {
        let runs = run::of_flow(r, flow.id, 12)?;
        let last = runs.first().map_or(Ok(vec![]), |x| run::log(r, x.id))?;
        Ok((runs, last))
    })?;
    let picture = Picture { flow, last: last.iter().map(|l| (l.step, l.ok)).collect() };
    let is_busy = runs.first().is_some_and(|r| r.stage == Stage::Running);
    let actions = html! { div class="row" {
        form method="post" action={ "/flows/" (flow.id) "/switch" } { button class={ "btn" @if !flow.on { " primary" } } name="on" value=(if flow.on { "no" } else { "yes" }) { (if flow.on { "Switch off" } else { "Switch on" }) } }
        form method="post" action={ "/flows/" (flow.id) "/run" } { button class="btn" { "Run now" } }
    } };
    Ok(Page { refresh_secs: is_busy.then_some(2), ..page(&flow.name) }.show(app, user, html! {
        (heading(&flow.name, "", actions))
        p class="row lead" { (on_badge(flow)) @if let Some(next) = flow.next.filter(|_| flow.on) { span { "Next: " (time(&app.config, next)) } } }
        (error_text(error))
        @if flow.on && !flow.problem.is_empty() { p class="card notice" { "The feed can't be read: " (flow.problem) } }
        div class="flow-page" {
            div class="flow" {
                a class="card flow-step flow-start" href={ "/flows/" (flow.id) "/start" } { span class="muted small" { "Start" } b { (flow.start.about(app)) } }
                @if flow.start == Start::Web { div class="card small" { "Send data to this address. Keep it secret:" br; span class="copy" { (site(app, headers)) "/hook/" (flow.token) } } }
                (picture.steps(&flow.steps, Spot { step: 0, way: 0 }))
            }
            div class="card" {
                h2 { "Last runs" }
                @if runs.is_empty() { p class="muted" { "None yet. Try it with \"Run now\"." } }
                @for run in &runs { a class="flow-run" href={ "/flows/runs/" (run.id) } { (run_badge(app, run)) span class="muted small" { (time(&app.config, run.began)) } @if !run.error.is_empty() { span class="small" { (short(&run.error, 110)) } } } }
                p class="small note" { a class="plain" href={ "/flows/" (flow.id) "/delete" } { "Delete this automation" } }
            }
        }
    }))
}

async fn flow_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(flow_view(&app, &user, &headers, &load(&app, id)?, "")?)
}

#[derive(Deserialize)]
struct SwitchForm { #[serde(default)] on: String }

async fn switch_form(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<SwitchForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let old = load(&app, id)?;
    let view = |e: &str| flow_view(&app, &user, &headers, &old, e);
    after(change(&app, id, |f| { f.on = form.on == "yes"; Ok(()) }).map(|_| back_to(id)), view)
}

async fn run_form(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let old = load(&app, id)?;
    after(try_out(&app, id).map(|run| format!("/flows/runs/{run}")), |e| flow_view(&app, &user, &headers, &old, e))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let text = format!("\"{}\" and its history are deleted for good. Rows in tables stay.", load(&app, id)?.name);
    Ok(page("Delete automation").show(&app, &user, confirm("Delete this automation?", &text, "Delete", &back_to(id))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Redirect::to("/flows"))
}

// ---- How it starts ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StartForm {
    name: String,
    when: String,
    amount: String,
    unit: String,
    at: String,
    url: String,
    feed_minutes: String,
    event: String,
    mon: Option<String>, tue: Option<String>, wed: Option<String>, thu: Option<String>, fri: Option<String>, sat: Option<String>, sun: Option<String>,
}

pub fn split_minutes(minutes: u64) -> (String, String) {
    let (n, unit) = match minutes { m if m % 1440 == 0 => (m / 1440, "1440"), m if m % 60 == 0 => (m / 60, "60"), m => (m, "1") };
    (n.to_string(), unit.into())
}

pub fn joined_minutes(amount: &str, unit: &str) -> Result<u64> {
    let bad = || AppError::invalid("Enter a whole number for the time");
    amount.trim().parse::<u64>().ok().and_then(|n| n.checked_mul(unit.parse().ok()?)).ok_or_else(bad)
}

pub const UNITS: [(&str, &str); 3] = [("1", "minutes"), ("60", "hours"), ("1440", "days")];

impl StartForm {
    fn days(&self) -> [bool; 7] {
        [&self.mon, &self.tue, &self.wed, &self.thu, &self.fri, &self.sat, &self.sun].map(Option::is_some)
    }

    fn start(&self) -> Result<Start> {
        Ok(match self.when.as_str() {
            "web" => Start::Web,
            "every" => Start::Every { minutes: joined_minutes(&self.amount, &self.unit)? },
            "daily" => Start::Daily { at: self.at.trim().chars().take(5).collect(), days: self.days() },
            "feed" => Start::Feed { url: self.url.trim().to_owned(), minutes: self.feed_minutes.parse().map_err(|_| AppError::invalid("Choose how often to look"))? },
            "event" => Start::Event { event: self.event.clone() },
            _ => Start::Hand,
        })
    }

    fn of(flow: &Flow) -> Self {
        let on = |yes: bool| yes.then(|| "on".to_owned());
        let mut form = Self { name: flow.name.clone(), amount: "1".into(), unit: "60".into(), at: "09:00".into(), feed_minutes: "60".into(), ..Default::default() };
        let mut days = [true, true, true, true, true, false, false];
        form.when = match &flow.start {
            Start::Hand => "hand",
            Start::Web => "web",
            Start::Every { minutes } => { (form.amount, form.unit) = split_minutes(*minutes); "every" }
            Start::Daily { at, days: chosen } => { (form.at, days) = (at.clone(), *chosen); "daily" }
            Start::Feed { url, minutes } => { (form.url, form.feed_minutes) = (url.clone(), minutes.to_string()); "feed" }
            Start::Event { event } => { form.event = event.clone(); "event" }
        }.into();
        [form.mon, form.tue, form.wed, form.thu, form.fri, form.sat, form.sun] = days.map(on);
        form
    }
}

fn start_view(app: &App, user: &User, id: u64, form: &StartForm, error: &str) -> Markup {
    let events = crate::apps::events(&app.config);
    let mut kinds = vec![("hand", "I press \"Run now\""), ("web", "Another program sends data"), ("every", "Again and again, after some time"), ("daily", "On certain days, at a time"), ("feed", "There is something new in a news feed")];
    if !events.is_empty() { kinds.push(("event", "Something happens in this dashboard")); }
    page("Start").show(app, user, html! {
        (heading("Name and start", "", html! {}))
        form method="post" class="card narrow start-form" {
            (field("Name", "name", &form.name))
            (select("It starts when", "when", &kinds, &form.when))
            p class="for-web muted small" { "You get a secret web address. A shop, a form or any other program can send data to it." }
            div class="for-every pair" { label { "Every" input type="number" name="amount" min="1" value=(form.amount); } (select("Unit", "unit", &UNITS, &form.unit)) }
            div class="for-daily" {
                label { "Time" input type="time" name="at" value=(form.at); }
                fieldset class="week" { legend { "Days" } @for ((name, label), on) in DAY_NAMES.iter().zip(form.days()) { label class="check" { input type="checkbox" name=(name) checked[on]; span { (label) } } } }
            }
            div class="for-feed" {
                (field("Address of the feed", "url", &form.url).optional().hint("RSS or Atom, like https://example.com/feed.xml."))
                (select("Look for news", "feed_minutes", &[("15", "Every 15 minutes"), ("60", "Every hour"), ("360", "Every 6 hours"), ("1440", "Once a day")], &form.feed_minutes))
            }
            div class="for-event" { @if !events.is_empty() { (select("When", "event", &events, &form.event)) } }
            br; (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back_to(id)) { "Cancel" } }
        }
    })
}

async fn start_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(start_view(&app, &user, id, &StartForm::of(&load(&app, id)?), ""))
}

async fn start_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<StartForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let saved = form.start().and_then(|start| change(&app, id, |f| { (f.name, f.start) = (form.name.clone(), start); Ok(()) }));
    after(saved.map(|_| back_to(id)), |e| Ok(start_view(&app, &user, id, &form, e)))
}

// ---- One run ----

/// Values the way people read them, not as JSON.
fn shown(value: &Value) -> Markup {
    let rows = match value { Value::Object(map) if map.is_empty() => vec![], Value::Null => vec![], other => fill::names(other, 40) };
    html! { @if rows.is_empty() { span class="muted" { "–" } } @else { dl class="facts small" { @for (name, text) in rows { dt { (if name.is_empty() { "value" } else { &name }) } dd { (text) } } } } }
}

fn log_row(app: &App, flow: Option<&Flow>, entry: &Logged) -> Markup {
    let link = flow.filter(|f| entry.step > 0 && home(&f.steps, entry.step).is_some()).map(|f| format!("/flows/{}/steps/{}", f.id, entry.step));
    html! { details class="card run-step" open[!entry.ok] {
        summary {
            (if entry.ok { badge("up", "✓", &entry.name) } else { badge("down", "!", &entry.name) })
            @if let Some(n) = entry.number { span class="muted small" { "Entry " (n) } }
            span class="muted small" { (time(&app.config, entry.at)) @if entry.ms > 0 { ", " (entry.ms) " ms" } }
            @if !entry.ok { span class="small" { (short(&fill::text_of(entry.gave.get("error").unwrap_or(&Value::Null)), 160)) } }
        }
        @if !entry.missing.is_empty() { p class="error" { "Nothing found for: " (entry.missing.iter().map(|m| format!("{{{{{m}}}}}")).collect::<Vec<_>>().join(", ")) } }
        div class="halves" {
            @if entry.step > 0 { div { h2 { "Used" } (shown(&entry.used)) } }
            div { h2 { (if entry.step > 0 { "Gave" } else { "Came in" }) } (shown(&entry.gave)) }
        }
        @if let Some(link) = link { p class="small note" { a href=(link) { "Edit this step" } } }
    } }
}

async fn run_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let (run, log, flow) = app.db.read(|r| { let run = run::load(r, id)?; let flow = r.get::<Flow>(FLOWS, run.flow)?; Ok((run, run::log(r, id)?, flow)) })?;
    let name = flow.as_ref().map_or("Automation", |f| &f.name);
    let is_open = run.ended.is_none();
    let actions = html! { div class="row" {
        @if is_open { form method="post" action={ "/flows/runs/" (id) "/stop" } { button class="btn danger" { "Stop it" } } }
        @else { form method="post" action={ "/flows/runs/" (id) "/again" } { button class="btn" { "Run it again" } } }
        a class="btn" href=(back_to(run.flow)) { "To the automation" }
    } };
    Ok(Page { refresh_secs: (run.stage == Stage::Running).then_some(1), ..page("Run") }.show(&app, &user, html! {
        (heading(name, &format!("Run of {}", time(&app.config, run.began)), actions))
        p class="row lead" { (run_badge(&app, &run)) @if !run.error.is_empty() { span { (run.error) } } }
        @for entry in &log { (log_row(&app, flow.as_ref(), entry)) }
        @if log.is_empty() { div class="card empty" { p class="muted" { "It's about to begin." } } }
    }))
}

async fn stop_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    run::stop(&app, id)?;
    Ok(Redirect::to(&format!("/flows/runs/{id}")))
}

async fn again_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    Ok(Redirect::to(&format!("/flows/runs/{}", again(&app, id)?)))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/flows", get(list_page))
        .route("/flows/new", get(new_page).post(new_form))
        .route("/flows/{id}", get(flow_page))
        .route("/flows/{id}/switch", post(switch_form))
        .route("/flows/{id}/run", post(run_form))
        .route("/flows/{id}/delete", get(delete_page).post(delete_form))
        .route("/flows/{id}/start", get(start_page).post(start_form))
        .route("/flows/runs/{id}", get(run_page))
        .route("/flows/runs/{id}/stop", post(stop_form))
        .route("/flows/runs/{id}/again", post(again_form))
}

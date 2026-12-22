//! Adding, changing, moving and deleting one step.

use super::pages::{joined_minutes, page, split_minutes, UNITS};
use super::steps::{empty, home, list_mut, Spot, KINDS, METHODS};
use super::*;
use crate::ui::{checkbox, error_text, field, heading, select, textarea, PageResult, Visitor};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

const MOST_NAMES: usize = 60;

pub fn back_to(flow: u64) -> String {
    format!("/flows/{flow}")
}

/// On to the next page, or back to the form with what was typed.
pub fn after(saved: Result<String>, form: impl FnOnce(&str) -> Result<Markup>) -> PageResult<Response> {
    match saved {
        Ok(to) => Ok(Redirect::to(&to).into_response()),
        Err(e) => Ok((e.status, form(&e.message)?).into_response()),
    }
}

/// Fields of every kind of step. Only those of the chosen kind are used.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct StepForm {
    name: String, go_on: Option<String>, method: String, url: String, headers: String, body: String, kind: String, to: String, text: String,
    subject: String, values: String, left: String, test: String, right: String, list: String, amount: String, unit: String, table: String, column: String, value: String,
}

/// Reads a choice of a list, like "slack", the way it is saved.
fn choice<T: serde::de::DeserializeOwned>(value: &str, label: &str) -> Result<T> {
    serde_json::from_value(value.into()).map_err(|_| AppError::invalid(format!("Choose something for \"{label}\"")))
}

fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value).map_or(String::new(), |v| fill::text_of(&v))
}

impl StepForm {
    fn action(&self, kind: &str) -> Result<Action> {
        let line = |s: &str| s.trim().to_owned();
        // Browsers send line breaks as \r\n.
        let lines = |s: &str| s.replace("\r\n", "\n");
        Ok(match empty(kind).ok_or_else(|| AppError::not_found("Kind of step"))? {
            Action::Message { .. } => Action::Message { to: choice(&self.to, "Send to")?, url: line(&self.url), text: lines(&self.text) },
            Action::Email { .. } => Action::Email { to: line(&self.to), subject: line(&self.subject), text: lines(&self.text) },
            Action::Request { .. } => Action::Request { method: self.method.clone(), url: line(&self.url), headers: lines(&self.headers), body: lines(&self.body), kind: choice(&self.kind, "Kind of content")? },
            Action::Row { .. } => Action::Row { table: line(&self.table), values: lines(&self.values) },
            Action::Find { .. } => Action::Find { table: line(&self.table), column: line(&self.column), value: line(&self.value) },
            Action::Check { .. } => Action::Check { left: line(&self.left), test: choice(&self.test, "Test")?, right: line(&self.right), yes: vec![], no: vec![] },
            Action::Each { .. } => Action::Each { list: line(&self.list), steps: vec![] },
            Action::Wait { .. } => Action::Wait { minutes: joined_minutes(&self.amount, &self.unit)? },
            Action::Set { .. } => Action::Set { values: lines(&self.values) },
            Action::Stop => Action::Stop,
        })
    }

    fn of(step: &Step) -> Self {
        let mut f = Self { name: step.name.clone(), go_on: step.go_on.then(|| "on".into()), ..Default::default() };
        match step.action.clone() {
            Action::Message { to, url, text } => { f.to = word(&to); f.url = url; f.text = text; }
            Action::Email { to, subject, text } => { f.to = to; f.subject = subject; f.text = text; }
            Action::Request { method, url, headers, body, kind } => { f.method = method; f.url = url; f.headers = headers; f.body = body; f.kind = word(&kind); }
            Action::Row { table, values } => { f.table = table; f.values = values; }
            Action::Find { table, column, value } => { f.table = table; f.column = column; f.value = value; }
            Action::Check { left, test, right, .. } => { f.left = left; f.test = word(&test); f.right = right; }
            Action::Each { list, .. } => f.list = list,
            Action::Wait { minutes } => (f.amount, f.unit) = split_minutes(minutes),
            Action::Set { values } => f.values = values,
            Action::Stop => {}
        }
        f
    }

    fn fields(&self, kind: &str) -> Markup {
        html! { @match kind {
            "message" => {
                (select("Send to", "to", &[("slack", "Slack"), ("discord", "Discord")], &self.to))
                (field("Webhook address", "url", &self.url).hint("From Slack or Discord. Better save it under Secrets, and write {{secret.chat}} here."))
                (textarea("Message", "text", &self.text, ""))
            }
            "email" => { (field("To", "to", &self.to)) (field("Subject", "subject", &self.subject)) (textarea("Text", "text", &self.text, "")) }
            "request" => {
                (select("Method", "method", &METHODS.map(|m| (m, m)), &self.method))
                (field("Address", "url", &self.url).hint("Like https://api.example.com/orders/{{trigger.body.id}}"))
                (textarea("Headers", "headers", &self.headers, "One per line, like \"Authorization: Bearer {{secret.shop}}\"."))
                (select("Kind of content", "kind", &[("json", "JSON"), ("form", "Form, one line per field: name = text"), ("text", "Plain text")], &self.kind))
                (textarea("Content", "body", &self.body, "Leave it empty for GET. In JSON, values need quotes, like {\"total\": \"{{trigger.total}}\"}. Numbers stay numbers."))
            }
            "row" => { (field("Table", "table", &self.table).hint("A new name makes a new table.")) (textarea("Values", "values", &self.values, "One per line, like \"Customer = {{trigger.body.name}}\". New columns are made by themselves.")) }
            "find" => { (field("Table", "table", &self.table)) (field("Column", "column", &self.column)) (field("Value to look for", "value", &self.value)) p class="muted small" { "The next step can check whether \"found\" is true. The row itself is there too." } br; }
            "check" => { (field("Value", "left", &self.left).hint("Like {{trigger.body.total}}")) (select("Test", "test", &Test::ALL, &self.test)) div class="right" { (field("Compare with", "right", &self.right).optional()) } }
            "each" => { (field("List", "list", &self.list).hint("Like {{step1.body.items}}. The steps inside can use {{item.name}} and {{number}}.")) }
            "wait" => div class="pair" { label { "Wait" input type="number" name="amount" min="1" value=(self.amount) required; } (select("Unit", "unit", &UNITS, &self.unit)) },
            "set" => { (textarea("Values", "values", &self.values, "One per line, like \"greeting = Hello {{trigger.body.name | first}}\".")) }
            _ => p class="muted" { "Nothing to fill in. The run ends here." },
        } }
    }
}

/// Names that can be used by the step with this number, with what they were last time.
/// Only steps that come before it count, and the current entry only inside "Repeat for each".
fn help(app: &App, flow: &Flow, steps: &[Step], own: u64) -> Result<Markup> {
    let (samples, secrets) = app.db.read(|r| Ok((samples(r, flow.id)?, secrets(r)?)))?;
    let before: BTreeMap<u64, &Step> = steps::all(steps).into_iter().take_while(|s| s.id != own).map(|s| (s.id, s)).collect();
    let mut around = home(steps, own).map_or(0, |h| h.0.step);
    let mut is_repeated = false;
    while let Some(step) = before.get(&around) {
        is_repeated |= matches!(step.action, Action::Each { .. });
        around = home(steps, around).map_or(0, |h| h.0.step);
    }
    let label = |key: &str| match key {
        "trigger" => "From the start".to_owned(),
        "item" => if is_repeated { "The current entry".to_owned() } else { String::new() },
        _ => { let id = key.trim_start_matches("step").parse::<u64>().unwrap_or(0); before.get(&id).map_or(String::new(), |s| if s.name.is_empty() { s.action.title().to_owned() } else { s.name.clone() }) }
    };
    let mut groups: Vec<(String, String, &Value)> = samples.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (label(k), k.clone(), v)).filter(|g| !g.0.is_empty()).collect();
    groups.sort_by_key(|g| (g.1 != "trigger", g.1 != "item", g.1.trim_start_matches("step").parse::<u64>().unwrap_or(0)));
    Ok(html! { div class="card names" {
        h2 { "Values you can use" }
        @if groups.is_empty() { p class="muted small" { "Values show up here after the first run" @if flow.start == Start::Web { ", or when something was sent to the web address" } ". You can already write them, like " span class="copy" { "{{trigger.body.name}}" } "." } }
        @else { p class="muted small" { "Copy a name into a field. Next to it is what it was last time." } }
        @for (n, (title, key, value)) in groups.iter().enumerate() { details open[n == 0] {
            summary { (title) }
            table { tbody { @for (name, text) in fill::names(value, MOST_NAMES) { tr { td class="small" { span class="copy" { "{{" (key) @if !name.is_empty() { "." (name) } "}}" } } td class="muted small" { (text) } } } } }
        } }
        details { summary { "Always there" } table { tbody {
            @for name in secrets.keys() { tr { td class="small" { span class="copy" { "{{secret." (name) "}}" } } td class="muted small" { "Secret" } } }
            tr { td class="small" { span class="copy" { "{{today}}" } } td class="muted small" { (Date::today(&app.config).iso()) } }
            tr { td class="small" { span class="copy" { "{{now}}" } } td class="muted small" { (crate::clock::time(&app.config, now_ms())) } }
        } } p class="muted small" { "Add " b { "| upper" } ", " b { "| lower" } ", " b { "| first" } ", " b { "| last" } " or " b { "| count" } " before the closing brackets to change a value." } }
    } })
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AddQuery { into: String, at: usize, #[serde(rename = "do")] kind: String }

fn form_view(app: &App, user: &User, flow: &Flow, own: std::result::Result<u64, &AddQuery>, kind: &str, form: &StepForm, error: &str) -> Result<Markup> {
    let title = KINDS.iter().find(|k| k.0 == kind).map_or("Step", |k| k.1);
    let at = |what: &str| format!("/flows/{}/steps/{}/{what}", flow.id, own.unwrap_or(0));
    let mut steps = flow.steps.clone();
    // A new step stands in for itself, so the help knows its place.
    if let Err(query) = own {
        let list = require(list_mut(&mut steps, Spot::parse(&query.into)), "Place for the step")?;
        let at = query.at.min(list.len());
        list.insert(at, Step { id: 0, name: String::new(), go_on: false, action: Action::Stop });
    }
    Ok(page(title).show(app, user, html! {
        (heading(title, &flow.name, html! {}))
        div class="step-page" {
            form method="post" class="card" {
                (field("Name", "name", &form.name).optional().hint("What it does, in your words."))
                (form.fields(kind))
                @if !matches!(kind, "stop" | "wait") { (checkbox("Go on when this step fails", "go_on", form.go_on.is_some())) }
                (error_text(error))
                div class="row" {
                    button class="btn primary" { "Save" } a class="btn" href=(back_to(flow.id)) { "Cancel" }
                }
                @if own.is_ok() {
                    div class="row note" {
                        button class="btn" formaction=(at("up")) formnovalidate { "Move up" } button class="btn" formaction=(at("down")) formnovalidate { "Move down" }
                        button class="btn danger" formaction=(at("delete")) formnovalidate { "Delete" }
                    }
                }
                @if own.is_ok() && matches!(kind, "check" | "each") { p class="muted small note" { "Deleting it also deletes the steps inside." } }
            }
            (help(app, flow, &steps, own.unwrap_or(0))?)
        }
    }))
}

async fn add_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(query): Query<AddQuery>) -> PageResult {
    user.need(Role::Editor)?;
    let flow = load(&app, id)?;
    if let Some(action) = empty(&query.kind) {
        let form = StepForm::of(&Step { id: 0, name: String::new(), go_on: false, action });
        return Ok(form_view(&app, &user, &flow, Err(&query), &query.kind, &form, "")?);
    }
    let into = Spot::parse(&query.into);
    Ok(page("Add a step").show(&app, &user, html! {
        (heading("Add a step", &flow.name, html! { a class="btn" href=(back_to(id)) { "Cancel" } }))
        div class="tiles" { @for (kind, title, about) in KINDS { a class="card tile" href={ "/flows/" (id) "/add?into=" (into) "&at=" (query.at) "&do=" (kind) } { h2 { (title) } p class="muted small" { (about) } } } }
    }))
}

async fn add_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(query): Query<AddQuery>, Form(form): Form<StepForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let saved = form.action(&query.kind).and_then(|action| change(&app, id, |f| {
        let list = require(list_mut(&mut f.steps, Spot::parse(&query.into)), "Place for the step")?;
        let at = query.at.min(list.len());
        list.insert(at, Step { id: 0, name: form.name.clone(), go_on: form.go_on.is_some(), action });
        Ok(())
    }));
    after(saved.map(|_| back_to(id)), |e| form_view(&app, &user, &load(&app, id)?, Err(&query), &query.kind, &form, e))
}

fn find(flow: &Flow, step: u64) -> Result<Step> {
    require(steps::all(&flow.steps).into_iter().find(|s| s.id == step).cloned(), "Step")
}

async fn step_page(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let flow = load(&app, id)?;
    let found = find(&flow, step)?;
    Ok(form_view(&app, &user, &flow, Ok(step), found.action.kind(), &StepForm::of(&found), "")?)
}

/// The list with this step, and where it is there.
fn with_step(flow: &mut FlowSettings, step: u64) -> Result<(&mut Vec<Step>, usize)> {
    let (into, at) = require(home(&flow.steps, step), "Step")?;
    Ok((require(list_mut(&mut flow.steps, into), "Step")?, at))
}

async fn step_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>, Form(form): Form<StepForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let kind = find(&load(&app, id)?, step)?.action.kind();
    let saved = form.action(kind).and_then(|action| change(&app, id, |f| {
        let (list, at) = with_step(f, step)?;
        let action = action.with_steps_of(&list[at].action);
        list[at] = Step { id: step, name: form.name.clone(), go_on: form.go_on.is_some(), action };
        Ok(())
    }));
    after(saved.map(|_| back_to(id)), |e| form_view(&app, &user, &load(&app, id)?, Ok(step), kind, &form, e))
}

async fn move_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step, what)): Path<(u64, u64, String)>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    change(&app, id, |f| {
        let (list, at) = with_step(f, step)?;
        match what.as_str() {
            "up" if at > 0 => list.swap(at, at - 1),
            "down" if at + 1 < list.len() => list.swap(at, at + 1),
            "up" | "down" => {}
            "delete" => { list.remove(at); if f.steps.is_empty() { f.on = false; } }
            _ => return Err(AppError::not_found("Page")),
        }
        Ok(())
    })?;
    Ok(Redirect::to(&back_to(id)))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/flows/{id}/add", get(add_page).post(add_form))
        .route("/flows/{id}/steps/{step}", get(step_page).post(step_form))
        .route("/flows/{id}/steps/{step}/{what}", post(move_form))
}

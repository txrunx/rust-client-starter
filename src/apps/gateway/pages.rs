//! The web pages of the gateway.

use super::call::{make, Asked};
use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, stat, textarea, Page, PageResult, Visitor};
use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [("/gateway", "Services", Role::Editor), ("/gateway/keys", "Keys", Role::Admin), ("/gateway/calls", "Calls", Role::Editor)];
/// A trial from the page is counted under this name.
const TRIAL: &str = "Tried on the page";
const SHOWN: usize = 300;

fn page(title: &str, n: usize) -> Page<'_> {
    Page { title, current: MENU[n].0, refresh_secs: None }
}

fn money(app: &App, cost: u64) -> String {
    let value = cost as f64 / MILLION;
    let sign = &app.config.gateway.currency;
    // Single calls often cost much less than a cent.
    if cost == 0 { "–".into() } else if value < 0.01 { format!("{sign}{}", format!("{value:.6}").trim_end_matches('0')) } else { format!("{sign}{value:.2}") }
}

fn sum<'a>(rows: impl Iterator<Item = &'a (String, u64, u64, Total)>) -> Total {
    let mut all = Total::default();
    for row in rows { all.add(row.3); }
    all
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap) -> PageResult {
    user.need(Role::Editor)?;
    let (services, rows) = app.db.read(|r| Ok((r.list::<Service>(SERVICES)?, totals(r, &month(&app.config))?)))?;
    let today = Date::today(&app.config).iso();
    let (day, all) = (sum(rows.iter().filter(|r| r.0 == today)), sum(rows.iter()));
    let site = crate::ui::site(&app, &headers);
    let is_admin = user.need(Role::Admin).is_ok();
    let actions = html! { @if is_admin { a class="btn primary" href="/gateway/new" { "New service" } } };
    Ok(page("Services", 0).show(&app, &user, html! {
        (heading("Services", "Your programs and AI assistants use all of these with one key", actions))
        @if services.is_empty() { div class="card empty" { h2 { "No services yet" } p class="muted" { "Add the first one with its address and its secret. Then make a key for a program." } } }
        @else {
            div class="stats" { (stat("Calls today", &day.calls.to_string())) (stat("Failed today", &day.failed.to_string())) (stat("Calls this month", &all.calls.to_string())) (stat("Cost this month", &money(&app, all.cost))) }
            div class="card scroll" { table {
                thead { tr { th { "Service" } th { "Address for programs" } th class="num" { "Calls this month" } th class="num" { "Cost" } } }
                tbody { @for s in &services { @let used = sum(rows.iter().filter(|r| r.2 == s.id)); tr {
                    td { @if is_admin { a href={ "/gateway/" (s.id) } { (s.settings.name) } } @else { (s.settings.name) } @if !s.settings.on { " " span class="muted small" { "(off)" } } p class="muted small cut-two" { (s.settings.about) } }
                    td { code { (site) "/use/" (s.settings.word) } } td class="num" { (used.calls) } td class="num" { (money(&app, used.cost)) }
                } } }
            } }
        }
        div class="card" {
            h2 { "How to use it" }
            p { "In a program, replace the address of the service, and use a key from here:" } br;
            pre class="page-text" { "curl -H \"authorization: Bearer YOUR-KEY\" \"" (site) "/use/" (services.first().map_or("weather", |s| &s.settings.word)) "/…\"" } br;
            p { "An AI assistant that understands MCP gets this address and the same key, and finds every service as a tool:" } br;
            pre class="page-text" { (site) "/mcp" }
        }
    }))
}

// ---- One service ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ServiceForm { name: String, word: String, about: String, url: String, login: String, login_name: String, secret: String, only_reads: Option<String>, paths: String, headers: String, price: String, cache_minutes: String, on: Option<String> }

fn amount(text: &str, label: &str) -> Result<f64> {
    if text.trim().is_empty() { return Ok(0.0) }
    text.trim().replace(',', ".").parse().ok().filter(|n: &f64| n.is_finite()).ok_or_else(|| AppError::invalid(format!("Enter a number for \"{label}\"")))
}

fn whole<T: std::str::FromStr + Default>(text: &str, label: &str) -> Result<T> {
    if text.trim().is_empty() { return Ok(T::default()) }
    text.trim().parse().map_err(|_| AppError::invalid(format!("Enter a whole number for \"{label}\"")))
}

fn number(value: f64) -> String { if value == 0.0 { String::new() } else { value.to_string() } }

impl ServiceForm {
    fn of(s: &ServiceSettings) -> Self {
        let login = match s.login { Login::Bearer => "bearer", Login::Header => "header", Login::Query => "query", Login::Basic => "basic", Login::None => "none" };
        let on = |yes: bool| yes.then(|| "on".to_owned());
        Self { name: s.name.clone(), word: s.word.clone(), about: s.about.clone(), url: s.url.clone(), login: login.into(), login_name: s.login_name.clone(), secret: String::new(), only_reads: on(s.only_reads), paths: s.paths.clone(), headers: s.headers.clone(), price: number(s.price), cache_minutes: s.cache_minutes.to_string(), on: on(s.on) }
    }

    fn settings(&self) -> Result<ServiceSettings> {
        let login = match self.login.as_str() { "header" => Login::Header, "query" => Login::Query, "basic" => Login::Basic, "none" => Login::None, _ => Login::Bearer };
        Ok(ServiceSettings { name: self.name.clone(), word: self.word.clone(), about: self.about.clone(), url: self.url.clone(), login, login_name: self.login_name.clone(), only_reads: self.only_reads.is_some(), paths: self.paths.clone(), headers: self.headers.clone(), price: amount(&self.price, "Price of one call")?, cache_minutes: whole(&self.cache_minutes, "Use answers again")?, on: self.on.is_some() })
    }
}

fn service_view(app: &App, user: &User, form: &ServiceForm, id: Option<u64>, error: &str, tried: Option<(&str, Markup)>) -> Markup {
    let title = if id.is_some() { "Edit service" } else { "New service" };
    let path = tried.as_ref().map_or("", |t| t.0);
    page(title, 0).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/gateway/" (id) "/delete" } { "Delete" } } }))
        div class="step-page" {
            form method="post" class="card login-form" action=(id.map_or("/gateway/new".into(), |id| format!("/gateway/{id}"))) {
                (field("Name", "name", &form.name))
                (field("Address", "url", &form.url).hint("From the service's guide for programmers, like https://api.example.com/v1."))
                (select("How the service wants its secret", "login", &[("bearer", "As a bearer token (most services)"), ("header", "In a header of its own"), ("query", "In the address"), ("basic", "As name and password"), ("none", "It needs none")], &form.login))
                div class="login-name" { (field("Name of the header or part", "login_name", &form.login_name).hint("Like X-Api-Key, or api_key in the address.").optional()) }
                div class="login-secret" {
                    @let hint = if id.is_some() { "Leave it empty to keep the one that is saved." } else { "It's kept here and never shown again. For name and password write name:password." };
                    (field("Secret", "secret", "").password("off").hint(hint).optional())
                }
                (textarea("What it's good for", "about", &form.about, "AI assistants read this to choose the right service. Say what the paths are."))
                (field("Price of one call", "price", &form.price).hint("To add up the cost. Leave it empty if it's free.").optional())
                details { summary { "More settings" }
                    br;
                    (field("Short name", "word", &form.word).hint("The word in the address. Empty makes one from the name.").optional())
                    (checkbox("Only reading, no changes", "only_reads", form.only_reads.is_some()))
                    (textarea("Allowed paths", "paths", &form.paths, "One beginning per line, like items or v1/search. Empty allows all."))
                    (textarea("Extra headers", "headers", &form.headers, "One per line, like Notion-Version: 2022-06-28."))
                    (field("Use answers again for minutes", "cache_minutes", &form.cache_minutes).number(0, 43_200).hint("Saves money when the same question comes often. 0 is never."))
                }
                (checkbox("Switched on", "on", form.on.is_some()))
                (error_text(error))
                div class="row" { button class="btn primary" { "Save" } a class="btn" href="/gateway" { "Cancel" } }
            }
            @if let Some(id) = id { div class="card" {
                h2 { "Try it" }
                p class="muted" { "Sends a real request that only reads. It may cost money." } br;
                form method="post" action={ "/gateway/" (id) "/try" } { (field("Path", "path", path).hint("What comes after the address, like items?limit=1.").optional()) button class="btn" { "Send" } }
                @if let Some((_, answer)) = tried { br; (answer) }
            } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(service_view(&app, &user, &ServiceForm { cache_minutes: "0".into(), on: Some("on".into()), ..Default::default() }, None, "", None))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<ServiceForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    match form.settings().and_then(|s| save_service(&app, None, s, &form.secret)) {
        Ok(service) => Ok(Redirect::to(&format!("/gateway/{}", service.id)).into_response()),
        Err(e) => Ok((e.status, service_view(&app, &user, &form, None, &e.message, None)).into_response()),
    }
}

fn load(app: &App, id: u64) -> Result<Service> {
    app.db.read(|r| require(r.get(SERVICES, id)?, "Service"))
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    Ok(service_view(&app, &user, &ServiceForm::of(&load(&app, id)?.settings), Some(id), "", None))
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ServiceForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    match form.settings().and_then(|s| save_service(&app, Some(id), s, &form.secret)) {
        Ok(_) => Ok(Redirect::to("/gateway").into_response()),
        Err(e) => Ok((e.status, service_view(&app, &user, &form, Some(id), &e.message, None)).into_response()),
    }
}

#[derive(Deserialize)]
struct TryForm { path: String }

async fn try_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<TryForm>) -> PageResult {
    user.need(Role::Admin)?;
    let service = load(&app, id)?;
    let key = Key { id: 0, settings: KeySettings { name: TRIAL.into(), services: vec![], calls_per_minute: 0, calls_per_day: 0, cost_per_month: 0.0, on: true }, start: String::new(), made: 0, hash: String::new() };
    let (path, query) = form.path.split_once('?').map_or((form.path.as_str(), None), |(p, q)| (p, Some(q)));
    let headers = HeaderMap::from_iter([(axum::http::header::ACCEPT, HeaderValue::from_static("application/json, */*;q=0.5"))]);
    let answer = match make(&app, &key, &service, Asked { method: Method::GET, path, query, headers, body: Default::default() }).await {
        Ok(a) => {
            let text = std::str::from_utf8(&a.body).map_or_else(|_| format!("{} bytes that aren't text", a.body.len()), |t| {
                // Easier to read with one value per line.
                let nice = serde_json::from_str::<Value>(t).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
                nice.as_deref().unwrap_or(t).chars().take(5000).collect()
            });
            html! { p { (status_badge(a.status.as_u16())) } br; pre class="page-text tall" { (text) } }
        }
        Err(e) => html! { (error_text(&e.message)) },
    };
    Ok(service_view(&app, &user, &ServiceForm::of(&service.settings), Some(id), "", Some((&form.path, answer))))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let service = load(&app, id)?;
    Ok(page("Delete service", 0).show(&app, &user, confirm("Delete service", &format!("\"{}\" and its secret will be deleted. Programs that use it stop working.", service.settings.name), "Delete", &format!("/gateway/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Admin)?;
    remove_service(&app, id)?;
    Ok(Redirect::to("/gateway"))
}

// ---- Keys ----

async fn keys_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let (keys, services, rows) = app.db.read(|r| Ok((r.list::<Key>(KEYS)?, r.list::<Service>(SERVICES)?, totals(r, &month(&app.config))?)))?;
    Ok(page("Keys", 1).show(&app, &user, html! {
        (heading("Keys", "Give every program, person or client a key of its own", html! { a class="btn primary" href="/gateway/keys/new" { "New key" } }))
        @if keys.is_empty() { div class="card empty" { h2 { "No keys yet" } p class="muted" { "A key opens the services you choose. You can limit it and switch it off without touching the others." } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Key" } th { "May use" } th { "Limits" } th class="num" { "Calls this month" } th class="num" { "Cost" } } }
            tbody { @for key in &keys { @let used = sum(rows.iter().filter(|r| r.1 == key.id)); @let s = &key.settings; tr {
                td { a href={ "/gateway/keys/" (key.id) } { (s.name) } @if !s.on { " " span class="muted small" { "(off)" } } p class="muted small" { code { (key.start) "…" } } }
                td { @if s.services.is_empty() { "Everything" } @else { (services.iter().filter(|x| s.services.contains(&x.id)).map(|x| x.settings.name.as_str()).collect::<Vec<_>>().join(", ")) } }
                td { (limits(&app, s)) } td class="num" { (used.calls) } td class="num" { (money(&app, used.cost)) }
            } } }
        } } }
    }))
}

fn limits(app: &App, s: &KeySettings) -> String {
    let mut all = Vec::new();
    if s.calls_per_minute > 0 { all.push(format!("{} calls a minute", s.calls_per_minute)); }
    if s.calls_per_day > 0 { all.push(format!("{} calls a day", s.calls_per_day)); }
    if s.cost_per_month > 0.0 { all.push(format!("{} a month", money(app, (s.cost_per_month * MILLION) as u64))); }
    if all.is_empty() { "None".into() } else { all.join(", ") }
}

/// The form sends one "service" for each tick.
fn key_settings(form: &[(String, String)]) -> Result<KeySettings> {
    let get = |name: &str| form.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str());
    let services: Vec<u64> = form.iter().filter(|f| f.0 == "service").filter_map(|f| f.1.parse().ok()).collect();
    let everything = !get("everything").is_empty();
    if !everything && services.is_empty() { return Err(AppError::invalid("Choose at least one service")) }
    Ok(KeySettings { name: get("name").into(), services: if everything { vec![] } else { services }, calls_per_minute: whole(get("calls_per_minute"), "Calls per minute")?, calls_per_day: whole(get("calls_per_day"), "Calls per day")?, cost_per_month: amount(get("cost_per_month"), "Cost per month")?, on: !get("on").is_empty() })
}

fn key_fields(s: &KeySettings) -> Vec<(String, String)> {
    let count = |n: u32| if n == 0 { String::new() } else { n.to_string() };
    let mut all = vec![("name", s.name.clone()), ("calls_per_minute", count(s.calls_per_minute)), ("calls_per_day", count(s.calls_per_day)), ("cost_per_month", number(s.cost_per_month))];
    if s.services.is_empty() { all.push(("everything", "on".into())); }
    if s.on { all.push(("on", "on".into())); }
    all.extend(s.services.iter().map(|id| ("service", id.to_string())));
    all.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

fn key_view(app: &App, user: &User, form: &[(String, String)], id: Option<u64>, error: &str) -> Result<Markup> {
    let services: Vec<Service> = app.db.read(|r| r.list(SERVICES))?;
    let get = |name: &str| form.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str());
    let title = if id.is_some() { "Edit key" } else { "New key" };
    Ok(page(title, 1).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/gateway/keys/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card narrow key-form" {
            (field("Name", "name", get("name")).hint("Who or what uses it, like \"Website chatbot\"."))
            fieldset { legend { "It may use" }
                (checkbox("Everything, also later services", "everything", !get("everything").is_empty()))
                div class="key-services" { @for s in &services { @let value = s.id.to_string(); label class="check" { input type="checkbox" name="service" value=(value) checked[form.iter().any(|f| f.0 == "service" && f.1 == value)]; span { (s.settings.name) } } } }
            }
            (field("Calls per minute", "calls_per_minute", get("calls_per_minute")).hint("Empty is no limit, here and below.").optional())
            (field("Calls per day", "calls_per_day", get("calls_per_day")).optional())
            (field("Cost per month", "cost_per_month", get("cost_per_month")).hint("Then the key stops until next month.").optional())
            (checkbox("Switched on", "on", !get("on").is_empty()))
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Make the key" }) } a class="btn" href="/gateway/keys" { "Cancel" } }
        }
    }))
}

async fn new_key_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(key_view(&app, &user, &[("everything".into(), "on".into()), ("on".into(), "on".into())], None, "")?)
}

async fn new_key_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Vec<(String, String)>>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    match key_settings(&form).and_then(|s| new_key(&app, s)) {
        // Shown at once and not after a redirect, because it isn't kept anywhere.
        Ok((key, secret)) => Ok(page("New key", 1).show(&app, &user, html! {
            (heading("The key is ready", &key.settings.name, html! {}))
            div class="card narrow" { p { "Copy it now. It isn't shown again:" } p class="copy" { (secret) } br; a class="btn primary" href="/gateway/keys" { "I have copied it" } }
        }).into_response()),
        Err(e) => Ok((e.status, key_view(&app, &user, &form, None, &e.message)?).into_response()),
    }
}

fn load_key(app: &App, id: u64) -> Result<Key> {
    app.db.read(|r| require(r.get(KEYS, id)?, "Key"))
}

async fn edit_key_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    Ok(key_view(&app, &user, &key_fields(&load_key(&app, id)?.settings), Some(id), "")?)
}

async fn edit_key_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Vec<(String, String)>>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    match key_settings(&form).and_then(|s| change_key(&app, id, s)) {
        Ok(_) => Ok(Redirect::to("/gateway/keys").into_response()),
        Err(e) => Ok((e.status, key_view(&app, &user, &form, Some(id), &e.message)?).into_response()),
    }
}

async fn delete_key_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let key = load_key(&app, id)?;
    Ok(page("Delete key", 1).show(&app, &user, confirm("Delete key", &format!("Whatever uses \"{}\" stops working at once.", key.settings.name), "Delete", &format!("/gateway/keys/{id}"))))
}

async fn delete_key_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Admin)?;
    remove_key(&app, id)?;
    Ok(Redirect::to("/gateway/keys"))
}

// ---- Calls ----

fn status_badge(status: u16) -> Markup {
    match status { 0 => badge("down", "!", "No answer"), 1..=399 => badge("up", "✓", &status.to_string()), _ => badge("down", "!", &status.to_string()) }
}

#[derive(Deserialize)]
struct Filter { #[serde(default)] failed: String }

async fn calls_page(State(app): State<App>, Visitor(user): Visitor, Query(filter): Query<Filter>) -> PageResult {
    user.need(Role::Editor)?;
    let only_failed = !filter.failed.is_empty();
    let calls: Vec<Call> = app.db.read(|r| last_calls(r, if only_failed { 5000 } else { SHOWN }))?;
    let calls: Vec<&Call> = calls.iter().filter(|c| !only_failed || c.status == 0 || c.status >= 400).take(SHOWN).collect();
    let actions = html! { div class="row" { @if only_failed { a class="btn" href="/gateway/calls" { "Show all" } } @else { a class="btn" href="/gateway/calls?failed=yes" { "Only failed" } } a class="btn" href="/gateway/calls/csv" { "This month for Excel" } } };
    Ok(page("Calls", 2).show(&app, &user, html! {
        (heading("Calls", &format!("The last {SHOWN}. What was asked and answered isn't kept."), actions))
        @if calls.is_empty() { div class="card empty" { p class="muted" { "Nothing here yet." } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "When" } th { "Key" } th { "Service" } th { "Request" } th { "Answer" } th class="num" { "Time" } th class="num" { "Cost" } } }
            tbody { @for c in calls { tr {
                td class="when" { (time(&app.config, c.at)) } td { (c.key_name) } td { (c.service_name) } td class="wide" { (c.method) " " (c.path) @if !c.error.is_empty() { p class="muted small" { (c.error) } } }
                td { (status_badge(c.status)) @if c.again { p class="muted small" { "Used again" } } } td class="num" { (c.ms) " ms" } td class="num" { (money(&app, c.cost)) }
            } } }
        } } }
    }))
}

async fn calls_file(State(app): State<App>, Visitor(user): Visitor) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let (keys, services, rows) = app.db.read(|r| Ok((r.list::<Key>(KEYS)?, r.list::<Service>(SERVICES)?, totals(r, &month(&app.config))?)))?;
    let key_name = |id: u64| if id == 0 { TRIAL } else { keys.iter().find(|k| k.id == id).map_or("Deleted key", |k| &k.settings.name) };
    let service_name = |id: u64| services.iter().find(|s| s.id == id).map_or("Deleted service", |s| &s.settings.name);
    let titles = ["Day", "Key", "Service", "Calls", "Failed", "Used again", "Cost"].map(quoted).join(",");
    let lines = rows.iter().map(|(day, key, service, t)| vec![Cell::Text(day), Cell::Text(key_name(*key)), Cell::Text(service_name(*service)), Cell::Plain(t.calls.to_string()), Cell::Plain(t.failed.to_string()), Cell::Plain(t.again.to_string()), Cell::Plain(format!("{:.6}", t.cost as f64 / MILLION))]);
    Ok(csv_file(&format!("calls-{}.csv", &month(&app.config)[..7]), &titles, lines))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/gateway", get(list_page))
        .route("/gateway/new", get(new_page).post(new_form))
        .route("/gateway/{id}", get(edit_page).post(edit_form))
        .route("/gateway/{id}/try", post(try_form))
        .route("/gateway/{id}/delete", get(delete_page).post(delete_form))
        .route("/gateway/keys", get(keys_page))
        .route("/gateway/keys/new", get(new_key_page).post(new_key_form))
        .route("/gateway/keys/{id}", get(edit_key_page).post(edit_key_form))
        .route("/gateway/keys/{id}/delete", get(delete_key_page).post(delete_key_form))
        .route("/gateway/calls", get(calls_page))
        .route("/gateway/calls/csv", get(calls_file))
}

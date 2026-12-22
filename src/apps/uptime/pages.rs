//! Uptime pages. They call the same functions as the JSON API.

use super::*;
use crate::ui::{
    self, bare, brand, checkbox, confirm, duration, error_text, field, heading, select, stat, time, Page, PageResult, Visitor,
};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [
    ("/uptime", "Uptime", Role::Viewer),
    ("/uptime/outages", "Outages", Role::Viewer),
    ("/uptime/alerts", "Alerts", Role::Admin),
];
const RANGES: [(u64, &str); 4] = [(1, "1 hour"), (24, "24 hours"), (168, "7 days"), (720, "30 days")];
const RESULTS: [&str; 3] = ["Down", "Up", "Failed, retrying"];

fn page<'a>(title: &'a str, current: &'a str, refresh_secs: Option<u32>) -> Page<'a> {
    Page { title, current, refresh_secs }
}

fn badge(status: Status, active: bool, retrying: bool) -> Markup {
    let (class, icon, text) = match status {
        _ if !active => ("", "Ⅱ", "Paused"),
        _ if retrying => ("retry", "!", "Retrying"),
        Status::Up => ("up", "✓", "Up"),
        Status::Down => ("down", "✕", "Down"),
        Status::Pending => ("", "…", "Waiting"),
    };
    html! { span class={ "badge " (class) } { i aria-hidden="true" { (icon) } (text) } }
}

fn millis(value: Option<u64>) -> String {
    value.map_or_else(|| "–".into(), |ms| format!("{ms} ms"))
}

fn bars(app: &App, recent: &[Recent]) -> Markup {
    let failed = recent.iter().filter(|r| r.result != UP).count();
    html! { div class="bars" role="img" aria-label={ "Last " (recent.len()) " checks, " (failed) " failed" } {
        @for _ in recent.len()..RECENT_BARS { span {} }
        @for r in recent {
            span class={ "r" (r.result) } title={ (time(&app.config, r.at)) ": " (RESULTS[usize::from(r.result)]) ", " (r.ms) " ms" } {}
        }
    } }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let Json(monitors) = list(State(app.clone()), user.clone()).await?;
    let count = |status| monitors.iter().filter(|m| m.monitor.active && m.state.status == status).count().to_string();
    let paused = monitors.iter().filter(|m| !m.monitor.active).count().to_string();
    let add = html! { @if user.role >= Role::Editor { a class="btn primary" href="/uptime/new" { "Add monitor" } } };
    Ok(page("Uptime", "/uptime", Some(10)).show(&app, &user, html! {
        (heading("Uptime", "Websites and services being watched", add))
        @if monitors.is_empty() {
            div class="card empty" {
                h2 { "Nothing is being watched yet" }
                p class="muted" { "Add a website or a port, and it will be checked around the clock." }
            }
        } @else {
            div class="stats" { (stat("Up", &count(Status::Up))) (stat("Down", &count(Status::Down))) (stat("Paused", &paused)) }
            div class="card scroll" { table {
                thead { tr {
                    th { "Status" } th { "Name" } th { "Last 30 checks" }
                    th class="num" { "24 h" } th class="num" { "30 days" } th class="num" { "Response" }
                } }
                tbody { @for m in &monitors { tr {
                    td { (badge(m.state.status, m.monitor.active, m.retrying)) }
                    td {
                        a href={ "/uptime/" (m.monitor.id) } { (m.monitor.name) }
                        div class="muted small target" title=(m.monitor.target) { (m.monitor.target) }
                    }
                    td { (bars(&app, &m.recent)) }
                    td class="num" { (ui::percent(m.uptime_24h)) }
                    td class="num" { (ui::percent(m.uptime_30d)) }
                    td class="num" { (millis(m.avg_ms_24h)) }
                } } }
            } }
        }
    }))
}

fn incident_table(app: &App, incidents: &[Incident], show_name: bool) -> Markup {
    let now = now_ms();
    html! {
        @if incidents.is_empty() { p class="muted" { "No outages. Good." } }
        @else { div class="scroll" { table {
            thead { tr { @if show_name { th { "Monitor" } } th { "Started" } th { "Lasted" } th { "Reason" } } }
            tbody { @for i in incidents { tr {
                @if show_name { td { a href={ "/uptime/" (i.monitor_id) } { (i.monitor_name) } } }
                td { (time(&app.config, i.started)) }
                td { @match i.ended {
                    Some(ended) => { (duration(ended.saturating_sub(i.started))) }
                    None => { "Still down (" (duration(now.saturating_sub(i.started))) ")" }
                } }
                td { (i.reason) }
            } } }
        } } }
    }
}

async fn monitor_page(
    State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(range): Query<Range>,
) -> PageResult {
    let m = app.db.read(|r| load_summary(r, id))?;
    let hours = range.hours;
    let Json(past) = history(State(app.clone()), user.clone(), Path(id), Query(range)).await?;
    let label = RANGES.iter().find(|r| r.0 == hours).map_or_else(|| format!("{hours} hours"), |r| r.1.to_owned());
    let link = format!("/uptime/{id}");
    let actions = html! { @if user.role >= Role::Editor { div class="row" {
        @if m.monitor.active { form method="post" action={ (link) "/check" } { button class="btn" { "Check now" } } }
        form method="post" action={ (link) "/pause" } { button class="btn" { @if m.monitor.active { "Pause" } @else { "Resume" } } }
        a class="btn" href={ (link) "/edit" } { "Edit" }
        a class="btn danger" href={ (link) "/delete" } { "Delete" }
    } } };
    Ok(page(&m.monitor.name, "/uptime", Some(30)).show(&app, &user, html! {
        (heading(&m.monitor.name, &m.monitor.target, actions))
        div class="tabs" role="group" aria-label="Time range" { @for (value, text) in RANGES {
            a href={ (link) "?hours=" (value) } aria-current=[(value == hours).then_some("true")] { (text) }
        } }
        br; br;
        div class="stats" {
            div class="card" {
                p class="muted small" { "Now" }
                p class="stat" { (badge(m.state.status, m.monitor.active, m.retrying)) }
                p class="muted small" { (m.state.message) }
            }
            (stat(&format!("Uptime, {label}"), &ui::percent(past.uptime)))
            (stat("Latest response", &millis(m.state.last_ms.map(u64::from))))
        }
        div class="card" {
            h2 { "Response time" }
            @if past.points.iter().any(|p| p.up + p.down > 0) {
                (chart::draw(&app.config, &past.points, past.step_ms, m.monitor.interval_secs * 1000))
            } @else { p class="muted" { "No checks in this range yet." } }
        }
        div class="card" { h2 { "Outages, " (label) } (incident_table(&app, &past.incidents, false)) }
    }))
}

/// Everything as typed, so a rejected form can be shown again unchanged.
#[derive(Deserialize)]
struct MonitorForm {
    name: String,
    kind: Kind,
    target: String,
    interval_secs: String,
    timeout_secs: String,
    retries: String,
    expected_status: String,
    keyword: String,
    public: Option<String>,
}

impl MonitorForm {
    fn new() -> Self {
        Self {
            name: String::new(), kind: Kind::Http, target: String::new(), interval_secs: "60".into(),
            timeout_secs: "10".into(), retries: "1".into(), expected_status: String::new(), keyword: String::new(), public: None,
        }
    }

    fn filled(s: &MonitorSettings) -> Self {
        Self {
            name: s.name.clone(), kind: s.kind, target: s.target.clone(), interval_secs: s.interval_secs.to_string(),
            timeout_secs: s.timeout_secs.to_string(), retries: s.retries.to_string(),
            expected_status: s.expected_status.map_or_else(String::new, |c| c.to_string()),
            keyword: s.keyword.clone().unwrap_or_default(), public: s.public.then(|| "on".into()),
        }
    }

    fn settings(&self, active: bool) -> Result<MonitorSettings> {
        fn number<T: std::str::FromStr>(label: &str, text: &str) -> Result<T> {
            text.trim().parse().map_err(|_| AppError::invalid(format!("{label} must be a whole number")))
        }
        Ok(MonitorSettings {
            name: self.name.clone(),
            kind: self.kind,
            target: self.target.clone(),
            interval_secs: number("Check interval", &self.interval_secs)?,
            timeout_secs: number("Timeout", &self.timeout_secs)?,
            retries: number("Retries", &self.retries)?,
            expected_status: match self.expected_status.trim() {
                "" => None,
                text => Some(number("Expected status", text)?),
            },
            keyword: Some(self.keyword.clone()),
            active,
            public: self.public.is_some(),
        })
    }
}

fn monitor_form(app: &App, user: &User, form: &MonitorForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit monitor" } else { "Add monitor" };
    let back = id.map_or_else(|| "/uptime".into(), |id| format!("/uptime/{id}"));
    let kind = if form.kind == Kind::Http { "http" } else { "tcp" };
    page(title, "/uptime", None).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &form.name))
            (select("What to check", "kind", &[("http", "Website or API"), ("tcp", "Port (database, mail, SSH…)")], kind))
            (field("Address", "target", &form.target).hint("https://example.com for a website, example.com:5432 for a port"))
            div class="pair web-only" {
                (field("Expected status", "expected_status", &form.expected_status).number(100, 599).optional().hint("Empty: any 2xx"))
                (field("Page must contain", "keyword", &form.keyword).optional().hint("Optional"))
            }
            div class="pair" {
                (field("Check every (seconds)", "interval_secs", &form.interval_secs).number(20, 86_400))
                (field("Give up after (seconds)", "timeout_secs", &form.timeout_secs).number(1, 60))
            }
            (field("Retries before it counts as down", "retries", &form.retries).number(0, 10))
            @if app.config.uptime.public_status_page {
                (checkbox("Show on the public status page", "public", form.public.is_some()))
            }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(monitor_form(&app, &user, &MonitorForm::new(), None, ""))
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<MonitorForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let result = match form.settings(true) {
        Ok(settings) => create(State(app.clone()), user.clone(), Json(settings)).await,
        Err(e) => Err(e),
    };
    Ok(match result {
        Ok(_) => Redirect::to("/uptime").into_response(),
        Err(e) => (e.status, monitor_form(&app, &user, &form, None, &e.message)).into_response(),
    })
}

fn find(app: &App, id: u64) -> Result<Monitor> {
    app.db.read(|r| require(r.get(MONITORS, id)?, "Monitor"))
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let form = MonitorForm::filled(&find(&app, id)?.settings);
    Ok(monitor_form(&app, &user, &form, Some(id), ""))
}

async fn edit_send(
    State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<MonitorForm>,
) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let old = find(&app, id)?;
    let result = match form.settings(old.active) {
        Ok(mut settings) => {
            if !app.config.uptime.public_status_page {
                settings.public = old.public; // the form doesn't show this choice
            }
            update(State(app.clone()), user.clone(), Path(id), Json(settings)).await
        }
        Err(e) => Err(e),
    };
    Ok(match result {
        Ok(_) => Redirect::to(&format!("/uptime/{id}")).into_response(),
        Err(e) => (e.status, monitor_form(&app, &user, &form, Some(id), &e.message)).into_response(),
    })
}

async fn pause_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    let mut settings = find(&app, id)?.settings;
    settings.active = !settings.active;
    let _ = update(State(app), user, Path(id), Json(settings)).await?;
    Ok(Redirect::to(&format!("/uptime/{id}")))
}

async fn check_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    match check(State(app), user, Path(id)).await {
        // Already being checked: the page will show that result.
        Err(e) if e.status != StatusCode::CONFLICT => Err(e.into()),
        _ => Ok(Redirect::to(&format!("/uptime/{id}"))),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let title = format!("Delete {}?", find(&app, id)?.name);
    let text = "Its history will be deleted too. This can't be undone.";
    let body = confirm(&title, text, "Delete", &format!("/uptime/{id}"));
    Ok(page("Delete monitor", "/uptime", None).show(&app, &user, body))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    let _ = remove(State(app), user, Path(id)).await?;
    Ok(Redirect::to("/uptime"))
}

async fn outages_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let Json(all) = incidents(State(app.clone()), user.clone()).await?;
    Ok(page("Outages", "/uptime/outages", Some(30)).show(&app, &user, html! {
        (heading("Outages", "The latest 50, newest first", html! {}))
        div class="card" { (incident_table(&app, &all, true)) }
    }))
}

#[derive(Deserialize)]
struct AlertForm {
    enabled: Option<String>,
    format: alerts::Format,
    url: String,
}

fn alerts_view(app: &App, user: &User, form: &alerts::Settings, error: &str) -> PageResult {
    let (saved, last) = alerts::load(app)?;
    let formats = [("slack", "Slack"), ("discord", "Discord"), ("json", "Other (JSON webhook)")];
    let hint = "Slack, Discord or your automation tool gives you this. Treat it like a password.";
    Ok(page("Alerts", "/uptime/alerts", None).show(app, user, html! {
        (heading("Alerts", "Get a message when something goes down or comes back", html! {}))
        form method="post" class="card narrow" {
            (checkbox("Send alerts", "enabled", form.enabled))
            (select("Send to", "format", &formats, form.format.name()))
            (field("Webhook address", "url", &form.url).optional().hint(hint))
            (error_text(error))
            button class="btn primary" { "Save" }
        }
        div class="card narrow" {
            h2 { "Test" }
            p class="muted" { @match last {
                Some(d) => {
                    "Last message: " (if d.ok { "delivered" } else { "failed" }) " (" (d.message) "), " (time(&app.config, d.at))
                }
                None => { "No message sent yet." }
            } }
            br;
            form method="post" action="/uptime/alerts/test" { button class="btn" disabled[saved.url.is_empty()] { "Send a test alert" } }
        }
    }))
}

async fn alerts_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    alerts_view(&app, &user, &alerts::load(&app)?.0, "")
}

async fn alerts_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<AlertForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let settings = alerts::Settings { enabled: form.enabled.is_some(), format: form.format, url: form.url };
    Ok(match alerts::save(&app, settings.clone()) {
        Ok(()) => Redirect::to("/uptime/alerts").into_response(),
        Err(e) => (e.status, alerts_view(&app, &user, &settings, &e.message)?).into_response(),
    })
}

async fn alerts_test_send(State(app): State<App>, Visitor(user): Visitor) -> PageResult<Redirect> {
    let _ = test_alert(State(app), user).await?;
    Ok(Redirect::to("/uptime/alerts"))
}

/// The public status page. Needs no sign-in.
pub async fn status(State(app): State<App>) -> PageResult {
    let Json(monitors) = public_status(State(app.clone())).await?;
    let down = monitors.iter().filter(|m| m.status == Status::Down).count();
    let title = match down {
        _ if monitors.is_empty() => "No services listed".to_owned(),
        0 if monitors.iter().all(|m| m.status == Status::Up) => "All services are up".to_owned(),
        0 => "Waiting for the first checks".to_owned(),
        _ => format!("{down} of {} services down", monitors.len()),
    };
    Ok(bare(&app, "Status", Some(30), html! { div class="public" {
        (brand(&app))
        h1 { (title) } br;
        @if !monitors.is_empty() { div class="card scroll" { table {
            thead { tr { th { "Service" } th { "Status" } th class="num" { "Uptime, 30 days" } } }
            tbody { @for m in &monitors { tr {
                td { (m.name) } td { (badge(m.status, true, false)) } td class="num" { (ui::percent(m.uptime_30d)) }
            } } }
        } } }
    } }))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/uptime", get(list_page))
        .route("/uptime/new", get(new_page).post(new_send))
        .route("/uptime/outages", get(outages_page))
        .route("/uptime/alerts", get(alerts_page).post(alerts_send))
        .route("/uptime/alerts/test", post(alerts_test_send))
        .route("/uptime/{id}", get(monitor_page))
        .route("/uptime/{id}/edit", get(edit_page).post(edit_send))
        .route("/uptime/{id}/delete", get(delete_page).post(delete_send))
        .route("/uptime/{id}/pause", post(pause_send))
        .route("/uptime/{id}/check", post(check_send))
}

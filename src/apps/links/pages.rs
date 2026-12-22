//! Short link pages, and the public address that sends visitors on.

use super::chart::{clicks, draw};
use super::*;
use crate::qr;
use crate::export::{csv_file, Cell::{Plain, Text}};
use crate::input::{date, search_box};
use crate::ui::{badge, bare, brand, confirm, error_text, field, heading, stat, Page, PageResult, Visitor};
use axum::extract::{Query, RawQuery};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/links", "Short links", Role::Viewer);

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/links", refresh_secs: None }
}

/// The address without "https://", the way it's printed.
fn printed(short: &str) -> &str {
    short.split_once("://").map_or(short, |(_, rest)| rest)
}

fn title(link: &Link) -> &str {
    if link.name.is_empty() { &link.code } else { &link.name }
}

fn status(link: &Link, today: Date) -> Markup {
    match () {
        _ if !link.active => badge("", "Ⅱ", "Paused"),
        _ if !link.works_on(today) => badge("", "■", "Ended"),
        _ => badge("up", "✓", "Works"),
    }
}

#[derive(Deserialize)]
struct Search {
    #[serde(default)]
    q: String,
}

async fn list_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Query(search): Query<Search>) -> PageResult {
    let all = load_items(&app, &headers)?;
    let today = Date::today(&app.config);
    let words = search.q.trim().to_lowercase();
    let found: Vec<&Item> = all.iter().filter(|i| [&i.link.name, &i.link.code, &i.link.url].iter().any(|t| t.to_lowercase().contains(&words))).collect();
    let add = html! { @if user.role >= Role::Editor { a class="btn primary" href="/links/new" { "New link" } } };
    Ok(page("Short links").show(&app, &user, html! {
        (heading("Short links", "Easy to print, share and count", add))
        @if all.is_empty() {
            div class="card empty" {
                h2 { "No links yet" }
                p class="muted" { "Make one for a menu, a flyer or a campaign. You also get a QR code, and you can change where it leads later." }
            }
        } @else {
            div class="stats" {
                (stat("Links that work", &all.iter().filter(|i| i.link.works_on(today)).count().to_string()))
                (stat("Clicks since the start", &all.iter().map(|i| i.clicks).sum::<u64>().to_string()))
            }
            (search_box("Name or address", &search.q))
            @if found.is_empty() { div class="card empty" { p class="muted" { "Nothing found" } } } @else { div class="card scroll" { table {
                thead { tr { th { "Link" } th { "Leads to" } th { "Status" } th class="num" { "Clicks" } } }
                tbody { @for item in found { tr {
                    td {
                        a href={ "/links/" (item.link.id) } { (title(&item.link)) }
                        div class="muted small target" { (printed(&item.short)) }
                    }
                    td { div class="target" title=(item.link.url) { (item.link.url) } }
                    td { (status(&item.link, today)) }
                    td class="num" { (item.clicks) }
                } } }
            } } }
            a class="btn" href="/links/export.csv" { "Download as spreadsheet (CSV)" }
        }
    }))
}

async fn export(State(app): State<App>, headers: HeaderMap, Visitor(_): Visitor) -> PageResult<Response> {
    let items = load_items(&app, &headers)?;
    Ok(csv_file("links.csv", "Name,Short link,Leads to,Last day,Active,Clicks", items.iter().map(|i| {
        let until = i.link.until.map(Date::iso).unwrap_or_default();
        let active = if i.link.active { "yes" } else { "no" };
        vec![Text(&i.link.name), Text(&i.short), Text(&i.link.url), Plain(until), Plain(active.into()), Plain(i.clicks.to_string())]
    })))
}

fn ranking(title: &str, first: &str, rows: &Ranking) -> Markup {
    let all: u64 = rows.iter().map(|(_, n)| n).sum();
    html! { div class="card" {
        h2 { (title) }
        table {
            thead { tr { th { (first) } th class="num" { "Clicks" } th class="num" { "Share" } } }
            tbody { @for (value, n) in rows.iter().take(10) { tr {
                td { @if value.is_empty() { "Direct, app or unknown" } @else { (value) } }
                td class="num" { (n) }
                td class="num" { ((n * 100 + all / 2) / all) "%" }
            } } }
        }
        @if rows.len() > 10 { p class="muted small" { "And " (rows.len() - 10) " more" } }
    } }
}

async fn link_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let link = load(&app, id)?;
    save_now(&app)?;
    let today = Date::today(&app.config);
    let stats = app.db.read(|r| stats(r, id, today))?;
    let short = format!("{}/go/{}", site(&app, &headers), link.code);
    let here = format!("/links/{id}");
    let actions = html! { @if user.role >= Role::Editor { div class="row" {
        form method="post" action={ (here) "/pause" } { button class="btn" { @if link.active { "Pause" } @else { "Resume" } } }
        a class="btn" href={ (here) "/edit" } { "Edit" }
        a class="btn danger" href={ (here) "/delete" } { "Delete" }
    } } };
    Ok(page(title(&link)).show(&app, &user, html! {
        (heading(title(&link), "", actions))
        div class="stats" {
            (stat("Last 30 days", &clicks(stats.recent)))
            (stat("QR scans in 30 days", &stats.scans.to_string()))
            (stat("Since the start", &clicks(stats.total)))
        }
        div class="card" { div class="qr" {
            img src={ (here) "/qr.svg" } alt={ "QR code for " (printed(&short)) };
            div class="grow" {
                dl class="facts" {
                    dt { "Short link" } dd { span class="copy" { (short) } }
                    dt { "Leads to" } dd { a href=(link.url) rel="noreferrer" { (link.url) } }
                    dt { "Status" } dd { (status(&link, today)) }
                    @if let Some(until) = link.until { dt { "Last day" } dd { (until) } }
                }
                br;
                div class="row" {
                    a class="btn" href={ (here) "/qr.png" } download={ (link.code) ".png" } { "QR code as PNG" }
                    a class="btn" href={ (here) "/qr.svg" } download={ (link.code) ".svg" } { "SVG for print" }
                }
            }
        } }
        @if stats.recent == 0 {
            div class="card empty" { h2 { "No clicks in the last 30 days" } p class="muted" { "Open the short link once to try it." } }
        } @else {
            div class="card" { h2 { "Clicks per day" } (draw(&stats.days)) }
            div class="halves" {
                (ranking("Where they came from", "Website", &stats.from))
                (ranking("What they used", "Device", &stats.devices))
            }
        }
        p class="muted small" { "A person who clicks twice counts twice. Search engines and link previews are left out." }
    }))
}

/// Everything as typed, so a rejected form can be shown again unchanged.
#[derive(Deserialize, Default)]
struct LinkForm {
    name: String,
    url: String,
    #[serde(default)]
    code: String,
    until: String,
}

impl LinkForm {
    fn settings(&self, active: bool) -> Result<LinkSettings> {
        Ok(LinkSettings { name: self.name.clone(), url: self.url.clone(), until: date(&self.until, "Last day")?, active })
    }
}

/// `id` is None for a new link.
fn link_form(app: &App, headers: &HeaderMap, user: &User, form: &LinkForm, id: Option<u64>, error: &str) -> Markup {
    let heading_text = if id.is_some() { "Edit link" } else { "New link" };
    let back = id.map_or_else(|| "/links".into(), |id| format!("/links/{id}"));
    let start = format!("{}/go/", site(app, headers));
    let code_hint = format!("Comes after {} and can't be changed later. Leave it empty for a random one.", printed(&start));
    page(heading_text).show(app, user, html! {
        (heading(heading_text, "", html! {}))
        form method="post" class="card narrow" {
            (field("Leads to", "url", &form.url).hint("The full address, starting with https://"))
            (field("Name", "name", &form.name).hint("Only you see it, like \"Summer menu\"").optional())
            @if id.is_none() { (field("Short name", "code", &form.code).hint(&code_hint).optional()) }
            (field("Last day", "until", &form.until).date().hint("Leave it empty to keep the link working").optional())
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(link_form(&app, &headers, &user, &LinkForm::default(), None, ""))
}

async fn new_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Form(form): Form<LinkForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let made = match form.settings(true) {
        Ok(settings) => create(State(app.clone()), headers.clone(), user.clone(), Json(NewLink { code: form.code.clone(), settings })).await,
        Err(e) => Err(e),
    };
    Ok(match made {
        Ok(Json(link)) => Redirect::to(&format!("/links/{}", link.id)).into_response(),
        Err(e) => (e.status, link_form(&app, &headers, &user, &form, None, &e.message)).into_response(),
    })
}

async fn edit_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let link = load(&app, id)?;
    let until = link.until.map(Date::iso).unwrap_or_default();
    let form = LinkForm { name: link.settings.name, url: link.settings.url, code: String::new(), until };
    Ok(link_form(&app, &headers, &user, &form, Some(id), ""))
}

async fn edit_send(
    State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<LinkForm>,
) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let saved = match form.settings(load(&app, id)?.active) {
        Ok(settings) => update(State(app.clone()), headers.clone(), user.clone(), Path(id), Json(settings)).await,
        Err(e) => Err(e),
    };
    Ok(match saved {
        Ok(_) => Redirect::to(&format!("/links/{id}")).into_response(),
        Err(e) => (e.status, link_form(&app, &headers, &user, &form, Some(id), &e.message)).into_response(),
    })
}

async fn pause_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    let mut settings = load(&app, id)?.settings;
    settings.active = !settings.active;
    let _ = update(State(app), headers, user, Path(id), Json(settings)).await?;
    Ok(Redirect::to(&format!("/links/{id}")))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let link = load(&app, id)?;
    let text = "Printed QR codes and shared links will stop working, and the click counts are deleted. This can't be undone. Pausing keeps everything.";
    Ok(page("Delete link").show(&app, &user, confirm(&format!("Delete {}?", title(&link)), text, "Delete", &format!("/links/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    let _ = remove(State(app), user, Path(id)).await?;
    Ok(Redirect::to("/links"))
}

/// The code leads to the short link with a mark, so scans can be told from clicks.
fn qr_text(app: &App, headers: &HeaderMap, id: u64) -> Result<String> {
    Ok(format!("{}/go/{}?qr", site(app, headers), load(app, id)?.code))
}

async fn qr_svg(State(app): State<App>, headers: HeaderMap, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], qr::svg(&qr_text(&app, &headers, id)?)?).into_response())
}

async fn qr_png(State(app): State<App>, headers: HeaderMap, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    Ok(([(header::CONTENT_TYPE, "image/png")], qr::png(&qr_text(&app, &headers, id)?)?).into_response())
}

/// Public: no sign-in needed.
async fn go(State(app): State<App>, method: Method, headers: HeaderMap, Path(code): Path<String>, RawQuery(query): RawQuery) -> PageResult<Response> {
    if let Some(url) = follow(&app, &code, &headers, query.as_deref() == Some("qr"), method == Method::GET)? {
        return Ok((StatusCode::FOUND, [(header::LOCATION, url)]).into_response());
    }
    let body = html! { div class="center" { div class="card" {
        (brand(&app)) br;
        h1 { "This link isn't active" } br;
        p class="muted" { "It may have ended, or there's a typing mistake in the address." }
    } } };
    Ok((StatusCode::NOT_FOUND, bare(&app, "Link not active", None, body)).into_response())
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/links", get(list_page))
        .route("/links/new", get(new_page).post(new_send))
        .route("/links/export.csv", get(export))
        .route("/links/{id}", get(link_page))
        .route("/links/{id}/edit", get(edit_page).post(edit_send))
        .route("/links/{id}/pause", post(pause_send))
        .route("/links/{id}/delete", get(delete_page).post(delete_send))
        .route("/links/{id}/qr.svg", get(qr_svg))
        .route("/links/{id}/qr.png", get(qr_png))
        .route("/go/{code}", get(go))
}

//! The web pages for cameras, visits and recordings.

use super::watch::State as Now;
use super::*;
use crate::clock::{clock, duration, time};
use crate::date::Date;
use crate::input::select_id;
use crate::media::{download, send_file, with_player};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, Page, PageResult, Visitor as Guest};
use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [("/cameras", "Cameras", Role::Viewer), ("/visits", "Visits", Role::Viewer), ("/recordings", "Recordings", Role::Viewer)];

type Fields = Vec<(String, String)>;
/// Visits on one page.
const MOST: usize = 60;
/// How long a live picture runs before the page has to be opened again, in seconds.
const LIVE: u64 = 900;
/// Beginnings for an area: which fields are chosen, from the left and from the top.
const STARTS: [(&str, &str, fn(usize, usize) -> bool); 5] = [("all", "Everything", |_, _| true), ("bottom", "Lower half", |_, y| y >= FIELDS.1 / 2), ("left", "Left half", |x, _| x < FIELDS.0 / 2), ("right", "Right half", |x, _| x >= FIELDS.0 / 2), ("middle", "The middle", |x, y| (4..12).contains(&x) && (2..7).contains(&y))];

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page(title: &str, current: usize, refresh_secs: Option<u32>) -> Page<'_> { Page { title, current: MENU[current].0, refresh_secs } }
fn is_admin(user: &User) -> bool { user.need(Role::Admin).is_ok() }
fn typed<'a>(f: &'a Fields, name: &str) -> &'a str { f.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn has(f: &Fields, name: &str) -> bool { f.iter().any(|f| f.0 == name) }
fn all(f: &Fields, name: &str) -> Vec<String> { f.iter().filter(|f| f.0 == name).map(|f| f.1.clone()).collect() }
fn kind_name(kind: &str, is_many: bool) -> &'static str { KINDS.iter().find(|k| k.1 == kind).map_or("Something", |k| if is_many { k.3 } else { k.2 }) }
fn camera(app: &App, id: u64) -> Result<Camera> { app.db.read(|r| require(r.get(CAMERAS, id)?, "Camera")) }
fn cameras(app: &App) -> Result<Vec<Camera>> { let mut all: Vec<Camera> = app.db.read(|r| r.list(CAMERAS))?; all.sort_by_key(|c| c.name.to_lowercase()); Ok(all) }

/// Shows the form again when something typed was wrong.
async fn retry(done: Result<Response>, view: impl AsyncFnOnce(&str) -> PageResult) -> PageResult<Response> {
    match done {
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, view(&e.message).await?).into_response()),
        other => Ok(other?),
    }
}

fn state(app: &App, c: &Camera) -> Markup {
    if !c.is_on { return badge("off", "■", "Switched off") }
    match app.apps.cams.live(c.id).map(|l| l.state()) {
        Some((Now::Fine { .. }, _)) => badge("up", "●", if c.records { "Recording" } else { "Watching" }),
        Some((Now::Broken(_), since)) => badge("down", "!", &format!("No picture for {}", duration(now_ms().saturating_sub(since)))),
        _ => badge("retry", "…", "Connecting"),
    }
}
fn problem(app: &App, c: &Camera) -> String { match app.apps.cams.live(c.id).map(|l| l.state().0) { Some(Now::Broken(why)) if c.is_on => why, _ => String::new() } }

/// "People 2, Cars 1": how many visits, not how many people.
fn counted(visits: &[&Sight]) -> String {
    let all: Vec<_> = KINDS.iter().filter_map(|k| { let n = visits.iter().filter(|s| s.kind == k.1).count(); (n > 0).then(|| format!("{} {n}", k.3)) }).collect();
    if all.is_empty() { "Nobody yet".into() } else { all.join(" · ") }
}

/// "Person", or "3 people"
fn named(s: &Sight) -> String { if s.most > 1 { format!("{} {}", s.most, kind_name(&s.kind, true).to_lowercase()) } else { kind_name(&s.kind, false).into() } }

fn picture_of(app: &App, c: &Camera) -> Markup {
    let has_one = app.apps.cams.live(c.id).is_some_and(|l| l.now.borrow().is_some());
    html! { @if has_one { img class="camera" src={ "/cameras/" (c.id) "/now.jpg?t=" (now_ms() / 1000) } alt=""; } @else { div class="camera blank" { "No picture yet" } } }
}

fn cards(app: &App, visits: &[Sight], cameras: &[Camera]) -> Markup {
    html! { div class="decks" { @for s in visits { a class="card deck visit" href={ "/visits/" (s.id) } {
        img class="camera" src={ "/visits/" (s.id) "/picture.jpg" @if s.to == 0 { "?t=" (now_ms() / 5000) } } alt="" loading="lazy";
        b { (named(s)) @if !s.area.is_empty() { ", " (s.area) } @if s.is_kept { " " span title="Kept" { "★" } } }
        span class="muted small" { (cameras.iter().find(|c| c.id == s.camera).map_or("", |c| &c.name)) " · " (time(&app.config, s.from)) @if s.to == 0 { " · still there" } }
    } } } }
}

// ---- Cameras ----

async fn list_page(State(app): State<App>, Guest(user): Guest) -> PageResult {
    let cameras = cameras(&app)?;
    let engine = &app.apps.cams;
    let start = Date::today(&app.config).start_ms(&app.config);
    let today: Vec<Sight> = app.db.read(|r| r.list::<Sight>(SIGHTS))?.into_iter().filter(|s| s.from >= start).collect();
    Ok(page("Cameras", 0, (!cameras.is_empty()).then_some(10).or(engine.fetch.megabytes().map(|_| 3))).show(&app, &user, html! {
        (heading("Cameras", "What they see now", html! { @if is_admin(&user) { a class="btn primary" href="/cameras/new" { "New camera" } } }))
        @if !engine.can_see(&app) || engine.fetch.megabytes().is_some() { div class="card narrow" {
            h2 { "Recognise people, vehicles and animals" }
            p class="muted" { "One download, then it works on this computer. No picture leaves it. Until then, cameras only show and record." } br;
            @if is_admin(&user) { (engine.fetch.button("/cameras/skill", "seeing", skill(&app).megabytes)) } @else { p { "Ask an admin to switch it on." } }
        } }
        @if cameras.is_empty() { div class="card empty" { h2 { "No cameras yet" } p class="muted" { "Most network cameras work: those with an address that begins with rtsp://, and those that give single pictures." } } }
        @else { div class="slides" { @for c in &cameras { a class="card deck" href={ "/cameras/" (c.id) } {
            (picture_of(&app, c))
            div class="row between" { b { (c.name) } (state(&app, c)) }
            span class="muted small" { "Today: " (counted(&today.iter().filter(|s| s.camera == c.id).collect::<Vec<_>>())) }
        } } } }
    }))
}

async fn fetch_skill(State(app): State<App>, Guest(user): Guest) -> PageResult<Response> {
    user.need(Role::Admin)?;
    if app.apps.cams.fetch.may_begin() { tokio::spawn(async move { let (p, s) = (parts(&app), skill(&app)); app.apps.cams.fetch.get(&app, p, s.megabytes).await; }); }
    Ok(go("/cameras"))
}

fn form_view(app: &App, user: &User, id: Option<u64>, c: &Camera, has_password: bool, error: &str) -> PageResult {
    user.need(Role::Admin)?;
    let title = if id.is_some() { "Settings" } else { "New camera" };
    let back = id.map_or("/cameras".to_owned(), |i| format!("/cameras/{i}"));
    let (sure, pause) = (c.sure.to_string(), c.pause.to_string());
    Ok(page(title, 0, None).show(app, user, html! {
        (heading(title, if id.is_some() { &c.name } else { "Connect a camera in your network" }, html! {}))
        form method="post" class="card" {
            h2 { "Camera" }
            (field("Name", "name", &c.name).hint("Where it is: Front door, Yard, Storage"))
            (field("Address", "address", &c.address).hint("From its manual, for example rtsp://192.168.1.20:554/stream2. Its smaller stream is best. Single pictures work, too: http://192.168.1.20/snapshot.jpg"))
            div class="part-sizes" {
                (field("User name", "user", &c.user).optional())
                (field("Password", "password", "").password("off").optional().hint(if has_password { "Leave it empty to keep the one from before" } else { "Of the camera, not yours" }))
            }
            (checkbox("Watch", "is_on", c.is_on))
            (checkbox("Keep everything, not only visits", "records", c.records))
            p class="muted small" { "Everything is kept for " (app.config.cams.keep_recordings) " days, visits for " (app.config.cams.keep_visits) " days, and at most " (app.config.cams.most_gigabytes) " GB for all cameras together." }
            h2 { "What counts" }
            table class="part-table" { thead { tr { th { "Kind" } th { "Note it" } th { "Tell the team" } } } tbody { @for k in KINDS { tr {
                td { (k.3) }
                td { input type="checkbox" name="finds" value=(k.1) checked[c.finds.iter().any(|f| f == k.1)] aria-label={ "Note " (k.3) }; }
                td { input type="checkbox" name="alerts" value=(k.1) checked[c.alerts.iter().any(|f| f == k.1)] aria-label={ "Tell the team about " (k.3) }; }
            } } } }
            div class="part-sizes" {
                (field("How sure, in percent", "sure", &sure).number(10, 95).hint("Higher: fewer mistakes, but more is missed"))
                (field("Minutes between messages", "pause", &pause).number(0, 1440))
                (field("Messages from", "from", &c.from).optional().hint("Like 22:00. Empty: always"))
                (field("Until", "to", &c.to).optional())
            }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
        p class="muted small" { "Tell people that they are filmed, with a sign that they see before they walk in. Don't film public streets, neighbours, or places like changing rooms. Many countries have rules for this." }
    }))
}

fn read_form(f: &Fields, areas: Vec<Area>) -> Camera {
    let number = |name: &str| typed(f, name).trim().parse().unwrap_or(u32::MAX);
    Camera { name: typed(f, "name").into(), address: typed(f, "address").into(), user: typed(f, "user").into(), password: typed(f, "password").into(), finds: all(f, "finds"), alerts: all(f, "alerts"), sure: number("sure"), pause: number("pause"), from: typed(f, "from").into(), to: typed(f, "to").into(), records: has(f, "records"), is_on: has(f, "is_on"), areas, ..Camera::default() }
}

async fn new_page(State(app): State<App>, Guest(user): Guest) -> PageResult { form_view(&app, &user, None, &Camera::default(), false, "") }
async fn new_send(State(app): State<App>, Guest(user): Guest, Form(f): Form<Fields>) -> PageResult<Response> {
    let new = read_form(&f, vec![]);
    let done = create(&app, &user, new.clone()).map(|c| go(format!("/cameras/{}", c.id)));
    retry(done, async |e| form_view(&app, &user, None, &new, false, e)).await
}
async fn edit_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult { let c = camera(&app, id)?; form_view(&app, &user, Some(id), &c, !c.password.is_empty(), "") }
async fn edit_send(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let old = camera(&app, id)?;
    let new = read_form(&f, old.areas.clone());
    let done = change(&app, &user, id, |_| new.clone()).map(|_| go(format!("/cameras/{id}")));
    retry(done, async |e| form_view(&app, &user, Some(id), &new, !old.password.is_empty(), e)).await
}

async fn camera_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult {
    let c = camera(&app, id)?;
    let is_fine = matches!(app.apps.cams.live(id).map(|l| l.state().0), Some(Now::Fine { .. }));
    let mut last = Filter { camera: id.to_string(), ..Filter::default() }.find(&app)?;
    last.truncate(6);
    let own = std::slice::from_ref(&c);
    Ok(page(&c.name, 0, Some(if is_fine { LIVE as u32 } else { 5 })).show(&app, &user, html! {
        (heading(&c.name, &format!("Notes {}", c.finds.iter().map(|f| kind_name(f, true).to_lowercase()).collect::<Vec<_>>().join(", ")), html! { @if is_admin(&user) { a class="btn" href={ "/cameras/" (id) "/areas" } { "Areas" } a class="btn" href={ "/cameras/" (id) "/settings" } { "Settings" } } }))
        div class="card" {
            @if is_fine { img class="camera live" src={ "/cameras/" (id) "/live" } alt="What the camera sees now"; } @else { (picture_of(&app, &c)) }
            div class="row between" { (state(&app, &c)) @if c.records { a href={ "/recordings?camera=" (id) } { "Recordings" } } }
            (error_text(&problem(&app, &c)))
        }
        div class="row between" { h2 { "Last visits" } @if !last.is_empty() { a href={ "/visits?camera=" (id) } { "All visits" } } }
        @if last.is_empty() { p class="muted" { "Nobody yet." } } @else { (cards(&app, &last, own)) }
        @if is_admin(&user) { p class="visit-more" { a class="danger-link" href={ "/cameras/" (id) "/remove" } { "Remove this camera" } } }
    }))
}

async fn remove_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let c = camera(&app, id)?;
    Ok(page("Remove", 0, None).show(&app, &user, confirm(&format!("Remove {}?", c.name), "Its visits and recordings are deleted, too. This can't be undone.", "Remove", &format!("/cameras/{id}"))))
}
async fn remove_send(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/cameras")) }

fn jpg(data: Vec<u8>) -> Response { ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, no-store")], data).into_response() }

async fn now_picture(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Response> {
    let now = app.apps.cams.live(id).and_then(|l| l.now.borrow().clone());
    Ok(jpg(require(now, "Picture")?.to_vec()))
}

/// Browsers show this as a picture that moves: one JPG after the other in the same answer.
async fn live_picture(State(app): State<App>, _user: User, Path(id): Path<u64>) -> Result<Response> {
    let live = require(app.apps.cams.live(id), "Camera")?;
    let mut now = live.now.subscribe();
    now.mark_changed();
    let end = tokio::time::Instant::now() + Duration::from_secs(LIVE);
    let pieces = futures_util::stream::unfold(now, move |mut now| { let app = app.clone(); async move {
        // Looks up every second, so that the program can end while somebody watches.
        while let Err(_) = tokio::time::timeout(Duration::from_secs(1), async { now.changed().await }).await { if app.apps.cams.is_over.load(Ordering::Relaxed) { return None } }
        if tokio::time::Instant::now() > end || app.apps.cams.is_over.load(Ordering::Relaxed) || now.has_changed().is_err() { return None }
        let picture = now.borrow_and_update().clone().unwrap_or_default();
        let mut piece = format!("--picture\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", picture.len()).into_bytes();
        if picture.is_empty() { piece.clear(); } else { piece.extend(picture.iter()); piece.extend(b"\r\n"); }
        Some((Ok::<_, std::io::Error>(piece), now))
    } });
    Ok(([(header::CONTENT_TYPE, "multipart/x-mixed-replace; boundary=picture"), (header::CACHE_CONTROL, "private, no-store")], Body::from_stream(pieces)).into_response())
}

// ---- Areas ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct Start { start: String }

async fn areas_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Admin)?;
    let c = camera(&app, id)?;
    Ok(page("Areas", 0, None).show(&app, &user, html! {
        (heading("Areas", &c.name, html! { a class="btn" href={ "/cameras/" (id) } { "Back" } a class="btn primary" href={ "/cameras/" (id) "/areas/new" } { "New area" } }))
        p class="muted" { "Without areas, the whole picture counts. With areas, only those count who stand in one of them. So a road behind the fence stays out." }
        @if !c.areas.is_empty() { div class="slides" { @for (n, a) in c.areas.iter().enumerate() { div class="card" {
            div class="fields" { (picture_of(&app, &c)) div class="grid" aria-hidden="true" { @for f in 0..FIELDS.0 * FIELDS.1 { i class=[a.fields.contains(&f).then_some("on")] {} } } }
            div class="row between" { b { (a.name) } div class="row" { a class="btn" href={ "/cameras/" (id) "/areas/" (n + 1) } { "Change" }
                form method="post" action={ "/cameras/" (id) "/areas/" (n + 1) "/remove" } { button class="btn danger" { "Remove" } } } }
        } } } }
    }))
}

fn area_view(app: &App, user: &User, c: &Camera, a: &Area, is_new: bool, error: &str) -> PageResult {
    user.need(Role::Admin)?;
    let title = if is_new { "New area" } else { "Change the area" };
    Ok(page(title, 0, None).show(app, user, html! {
        (heading(title, &c.name, html! {}))
        form method="post" class="card" {
            (field("Name", "name", &a.name).hint("Like Driveway. Messages say it"))
            p { "Click the fields that belong to it. A person counts where the feet are, a car where its wheels are." }
            @if is_new { p class="row small" { "Begin with:" @for (name, title, _) in STARTS { a href={ "?start=" (name) } { (title) } } } }
            div class="fields" { (picture_of(app, c)) div class="grid" { @for f in 0..FIELDS.0 * FIELDS.1 {
                input type="checkbox" name="field" value=(f) checked[a.fields.contains(&f)] aria-label={ "Row " (f / FIELDS.0 + 1) ", field " (f % FIELDS.0 + 1) };
            } } }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/cameras/" (c.id) "/areas" } { "Cancel" } }
        }
    }))
}

fn read_area(f: &Fields) -> Area { Area { name: typed(f, "name").into(), fields: all(f, "field").iter().filter_map(|n| n.parse().ok()).collect() } }

async fn area_new_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>, Query(s): Query<Start>) -> PageResult {
    let fields = STARTS.iter().find(|x| x.0 == s.start).map_or(vec![], |x| (0..FIELDS.0 * FIELDS.1).filter(|f| x.2(f % FIELDS.0, f / FIELDS.0)).collect());
    area_view(&app, &user, &camera(&app, id)?, &Area { name: String::new(), fields }, true, "")
}
async fn area_new_send(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let (c, a) = (camera(&app, id)?, read_area(&f));
    let done = change(&app, &user, id, |mut c| { c.areas.push(a.clone()); c }).map(|_| go(format!("/cameras/{id}/areas")));
    retry(done, async |e| area_view(&app, &user, &c, &a, true, e)).await
}
async fn area_page(State(app): State<App>, Guest(user): Guest, Path((id, n)): Path<(u64, usize)>) -> PageResult { let c = camera(&app, id)?; let a = require(c.areas.get(n.wrapping_sub(1)), "Area")?; area_view(&app, &user, &c, a, false, "") }
async fn area_send(State(app): State<App>, Guest(user): Guest, Path((id, n)): Path<(u64, usize)>, Form(f): Form<Fields>) -> PageResult<Response> {
    let (c, a) = (camera(&app, id)?, read_area(&f));
    require(c.areas.get(n.wrapping_sub(1)), "Area")?;
    let done = change(&app, &user, id, |mut c| { if let Some(old) = c.areas.get_mut(n - 1) { *old = a.clone(); } c }).map(|_| go(format!("/cameras/{id}/areas")));
    retry(done, async |e| area_view(&app, &user, &c, &a, false, e)).await
}
async fn area_remove(State(app): State<App>, Guest(user): Guest, Path((id, n)): Path<(u64, usize)>) -> PageResult<Response> {
    change(&app, &user, id, |mut c| { if (1..=c.areas.len()).contains(&n) { c.areas.remove(n - 1); } c })?;
    Ok(go(format!("/cameras/{id}/areas")))
}

// ---- Visits ----

async fn visits_page(State(app): State<App>, Guest(user): Guest, Query(f): Query<Filter>) -> PageResult {
    let cameras = cameras(&app)?;
    let (found, error) = match f.find(&app) { Ok(all) => (all, String::new()), Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => (vec![], e.message), Err(e) => return Err(e.into()) };
    let kinds: Vec<(&str, &str)> = [("", "Everything")].into_iter().chain(KINDS.iter().map(|k| (k.1, k.3))).collect();
    let named: Vec<(u64, String)> = cameras.iter().map(|c| (c.id, c.name.clone())).collect();
    let is_new = found.first().is_some_and(|s| s.to == 0);
    Ok(page("Visits", 1, is_new.then_some(10)).show(&app, &user, html! {
        (heading("Visits", &counted(&found.iter().collect::<Vec<_>>()), html! {}))
        form class="card row filters" {
            (select_id("Camera", "camera", "All cameras", &named, f.camera.parse().unwrap_or(0)))
            (select("Kind", "kind", &kinds, &f.kind))
            (field("Day", "day", &f.day).date().optional())
            (checkbox("Only kept ones", "kept", !f.kept.is_empty()))
            button class="btn" { "Show" }
        }
        (error_text(&error))
        @if found.is_empty() { div class="card empty" { h2 { "No visits" } p class="muted" { "When a camera sees somebody, a picture and a short film show up here." } } }
        @else { (cards(&app, &found[..found.len().min(MOST)], &cameras)) }
        @if found.len() > MOST { p class="muted" { "These are the newest " (MOST) " of " (found.len()) ". Choose a day to see older ones." } }
    }))
}

fn visit(app: &App, id: u64) -> Result<Sight> { app.db.read(|r| require(r.get(SIGHTS, id)?, "Visit")) }

async fn visit_page(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult<Response> {
    let s = visit(&app, id)?;
    let c = camera(&app, s.camera)?;
    let is_editor = user.need(Role::Editor).is_ok();
    let title = format!("{} at {}", named(&s), c.name);
    Ok(with_player(page(&title, 1, (s.to == 0).then_some(5)).show(&app, &user, html! {
        (heading(&title, &time(&app.config, s.from), html! { a class="btn" href="/visits" { "All visits" } }))
        div {
            div class="card" {
                @if s.has_clip { video class="camera" controls preload="metadata" poster={ "/visits/" (id) "/picture.jpg" } src={ "/visits/" (id) "/clip.mp4" } {} }
                @else { img class="camera" src={ "/visits/" (id) "/picture.jpg" @if s.to == 0 { "?t=" (now_ms() / 5000) } } alt=(title); @if s.to == 0 { p class="muted" { "Still there. The film is ready when the visit is over." } } }
            }
            div class="card" {
                dl class="facts" {
                    dt { "Camera" } dd { a href={ "/cameras/" (c.id) } { (c.name) } }
                    @if !s.area.is_empty() { dt { "Area" } dd { (s.area) } }
                    dt { "Came" } dd { (time(&app.config, s.from)) }
                    @if s.to > 0 { dt { "Stayed" } dd { (duration(s.to - s.from)) } }
                    dt { "How sure" } dd { (s.sure) " %" }
                }
                div class="row" {
                    @if s.has_clip { a class="btn" href={ "/visits/" (id) "/clip.mp4?save=1" } { "Save the film" } }
                    @if is_editor {
                        form method="post" action={ "/visits/" (id) "/keep" } { @if !s.is_kept { input type="hidden" name="keep" value="1"; } button class="btn" { (if s.is_kept { "Don't keep it" } else { "★ Keep it" }) } }
                        form method="post" action={ "/visits/" (id) "/remove" } { button class="btn danger" { "Delete" } }
                    }
                }
                @if s.is_kept { p class="muted small" { "Kept until somebody deletes it." } }
            }
        }
    })))
}

async fn visit_picture(State(app): State<App>, _user: User, Path(id): Path<u64>, headers: HeaderMap) -> Result<Response> { send_file(&files::photo(&app, &visit(&app, id)?), "image/jpeg", &headers) }

#[derive(Default, Deserialize)]
#[serde(default)]
struct Save { save: String }

fn film(app: &App, path: &std::path::Path, name: &str, from: u64, save: &Save, headers: &HeaderMap) -> Result<Response> {
    if save.save.is_empty() { return send_file(path, "video/mp4", headers) }
    download(path, &format!("{name} {} {}.mp4", Date::at(&app.config, from).iso(), clock(&app.config, from).replace(':', "-")), "video/mp4")
}

async fn visit_clip(State(app): State<App>, _user: User, Path(id): Path<u64>, Query(q): Query<Save>, headers: HeaderMap) -> Result<Response> {
    let s = visit(&app, id)?;
    film(&app, &files::clip(&app, &s), &camera(&app, s.camera)?.name, s.from, &q, &headers)
}
async fn visit_keep(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> { keep(&app, &user, id, has(&f, "keep"))?; Ok(go(format!("/visits/{id}"))) }
async fn visit_remove(State(app): State<App>, Guest(user): Guest, Path(id): Path<u64>) -> PageResult<Response> { forget(&app, &user, id)?; Ok(go("/visits")) }

// ---- Recordings ----

async fn tapes_page(State(app): State<App>, Guest(user): Guest, Query(f): Query<Filter>) -> PageResult {
    let cameras = cameras(&app)?;
    let id = f.camera.parse().ok().or(cameras.iter().find(|c| c.records).or(cameras.first()).map(|c| c.id)).unwrap_or(0);
    let day = crate::input::date(&f.day, "Day").ok().flatten().unwrap_or_else(|| Date::today(&app.config));
    let (start, end) = (day.start_ms(&app.config), day.plus_days(1).start_ms(&app.config));
    let tapes: Vec<u64> = files::tapes(&app, id).into_iter().map(|t| t.0).filter(|t| (start..end).contains(t)).collect();
    let visits = Filter { camera: id.to_string(), day: day.iso(), ..Filter::default() }.find(&app)?;
    let named: Vec<(u64, String)> = cameras.iter().map(|c| (c.id, c.name.clone())).collect();
    let iso = day.iso();
    let hour = |t: u64| (t - start) / 3_600_000;
    Ok(page("Recordings", 2, None).show(&app, &user, html! {
        (heading("Recordings", "Everything a camera saw, in pieces of five minutes", html! {}))
        form class="card row filters" {
            (select_id("Camera", "camera", "Choose a camera", &named, id))
            (field("Day", "day", &iso).date())
            button class="btn" { "Show" }
        }
        @if tapes.is_empty() { div class="card empty" { h2 { "No recordings on this day" } p class="muted" { "A camera keeps everything when \"Keep everything\" is ticked in its settings. The newest piece shows up when it is finished." } } }
        @else { div class="card" { table { thead { tr { th { "Hour" } th { "Pieces" } th { "Visits" } } } tbody {
            @for h in 0..25 { @let own: Vec<_> = tapes.iter().filter(|t| hour(**t) == h).collect(); @if !own.is_empty() { tr {
                td { (clock(&app.config, *own[0]).split(':').next().unwrap_or_default()) ":00" }
                td { div class="row pieces" { @for t in own { a class="btn" href={ "/recordings/" (id) "/" (t) } { (clock(&app.config, *t)) } } } }
                td class="muted small" { @let seen: Vec<&Sight> = visits.iter().filter(|s| hour(s.from) == h).collect(); @if !seen.is_empty() { (counted(&seen)) } }
            } } }
        } } } }
    }))
}

async fn tape_page(State(app): State<App>, Guest(user): Guest, Path((id, from)): Path<(u64, u64)>) -> PageResult<Response> {
    let c = camera(&app, id)?;
    let all = files::tapes(&app, id);
    let n = require(all.iter().position(|t| t.0 == from), "Recording")?;
    let to = |t: Option<&(u64, u64)>, text: &str| html! { @if let Some(t) = t { a class="btn" href={ "/recordings/" (id) "/" (t.0) } { (text) } } };
    let end = all.get(n + 1).map_or(u64::MAX, |t| t.0);
    let mut seen = Filter { camera: id.to_string(), ..Filter::default() }.find(&app)?;
    seen.retain(|s| (from..end.min(from + 360_000)).contains(&s.from));
    Ok(with_player(page(&c.name, 2, None).show(&app, &user, html! {
        (heading(&c.name, &time(&app.config, from), html! { a class="btn" href={ "/recordings?camera=" (id) "&day=" (Date::at(&app.config, from).iso()) } { "The whole day" } }))
        div class="card" {
            video class="camera" controls preload="metadata" src={ "/recordings/" (id) "/" (from) "/film.mp4" } {}
            div class="row between" { div class="row" { (to(n.checked_sub(1).and_then(|n| all.get(n)), "← Earlier")) (to(all.get(n + 1), "Later →")) } a class="btn" href={ "/recordings/" (id) "/" (from) "/film.mp4?save=1" } { "Save the film" } }
        }
        @if !seen.is_empty() { h2 { "Visits in this piece" } (cards(&app, &seen, std::slice::from_ref(&c))) }
    })))
}

async fn tape_film(State(app): State<App>, _user: User, Path((id, from)): Path<(u64, u64)>, Query(q): Query<Save>, headers: HeaderMap) -> Result<Response> {
    film(&app, &files::tape(&app, id, from), &camera(&app, id)?.name, from, &q, &headers)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/cameras", get(list_page))
        .route("/cameras/skill", post(fetch_skill))
        .route("/cameras/new", get(new_page).post(new_send))
        .route("/cameras/{id}", get(camera_page))
        .route("/cameras/{id}/now.jpg", get(now_picture))
        .route("/cameras/{id}/live", get(live_picture))
        .route("/cameras/{id}/settings", get(edit_page).post(edit_send))
        .route("/cameras/{id}/remove", get(remove_page).post(remove_send))
        .route("/cameras/{id}/areas", get(areas_page))
        .route("/cameras/{id}/areas/new", get(area_new_page).post(area_new_send))
        .route("/cameras/{id}/areas/{n}", get(area_page).post(area_send))
        .route("/cameras/{id}/areas/{n}/remove", post(area_remove))
        .route("/visits", get(visits_page))
        .route("/visits/{id}", get(visit_page))
        .route("/visits/{id}/picture.jpg", get(visit_picture))
        .route("/visits/{id}/clip.mp4", get(visit_clip))
        .route("/visits/{id}/keep", post(visit_keep))
        .route("/visits/{id}/remove", post(visit_remove))
        .route("/recordings", get(tapes_page))
        .route("/recordings/{camera}/{from}", get(tape_page))
        .route("/recordings/{camera}/{from}/film.mp4", get(tape_film))
}

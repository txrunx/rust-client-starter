//! The map, the days of each vehicle, and the list of trips.

use super::map::{buttons, View, HEIGHT, WIDTH};
use super::*;
use crate::clock::{duration, time};
use crate::export::{csv_file, Cell};
use crate::ui::{badge, confirm, error_text, field, heading, select, site, stat, textarea, Page, PageResult, Visitor};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [("/map", "Map", Role::Viewer), ("/map/trips", "Trips", Role::Viewer), ("/map/places", "Places", Role::Viewer)];
const TILES: &str = "/map/tiles";
const SIZE: (f64, f64) = (WIDTH, HEIGHT);
/// Shown on the page. The spreadsheet has all of them.
const MOST_TRIPS: usize = 300;
const SHARES: [(&str, &str); 5] = [("1", "1 hour"), ("4", "4 hours"), ("24", "1 day"), ("168", "1 week"), ("720", "30 days")];

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/map", refresh_secs: None }
}

/// What part of the map to show. Empty shows everything.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Look {
    lat: Option<f64>,
    lon: Option<f64>,
    zoom: Option<u8>,
}

impl Look {
    pub fn view(&self) -> Option<View> {
        let (lat, lon, zoom) = (self.lat?, self.lon?, self.zoom?);
        let ok = lat.abs() <= 85.0 && lon.abs() <= 180.0 && map::ZOOMS.contains(&zoom);
        ok.then_some(View { lat, lon, zoom })
    }
}

pub fn status_badge(app: &App, vehicle: &Vehicle, now: u64) -> Markup {
    match vehicle.status(now) {
        Status::New => badge("", "?", "Not heard yet"),
        Status::Driving(kmh) => badge("up", "▶", &format!("Driving, {}", speed(app, kmh))),
        Status::Standing(since) => badge("", "■", &format!("Standing for {}", duration(now.saturating_sub(since)))),
        Status::Silent(since) => badge("retry", "!", &format!("Silent for {}", duration(now.saturating_sub(since)))),
    }
}

/// The name of the map makers has to be on every map.
pub fn credit(app: &App) -> Markup {
    let by = &app.config.fleet.tiles_by;
    html! { p class="muted small map-credit" {
        @if by.contains("OpenStreetMap") { a href="https://www.openstreetmap.org/copyright" rel="noreferrer" { (by) } } @else { (by) }
    } }
}

/// Vehicles as arrows and dots. Those that would cover each other become one.
pub fn markers(view: &View, vehicles: &[&Vehicle], now: u64, link: impl Fn(&Vehicle) -> Option<String>, near: impl Fn(View) -> String) -> Markup {
    let mut groups: Vec<((f64, f64), Vec<&Vehicle>)> = Vec::new();
    for vehicle in vehicles {
        let Some(last) = &vehicle.last else { continue };
        let at = view.at(last.lat, last.lon, SIZE);
        match groups.iter_mut().find(|g| (g.0 .0 - at.0).abs() < 26.0 && (g.0 .1 - at.1).abs() < 26.0) {
            Some(group) => group.1.push(vehicle),
            None => groups.push((at, vec![vehicle])),
        }
    }
    html! { @for ((x, y), group) in groups {
        @let first = group[0];
        @let name = if group.len() < 3 { group.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ") } else { format!("{} vehicles", group.len()) };
        @let is_driving = group.iter().any(|v| matches!(v.status(now), Status::Driving(_)));
        @let last = first.last.unwrap_or(Position { at: 0, lat: 0.0, lon: 0.0, speed: 0.0, course: 0 });
        @let to = if group.len() == 1 { link(first) } else { Some(near(View { lat: last.lat, lon: last.lon, zoom: view.zoom }.zoomed(view.zoom + 3))) };
        a class={ "marker" @if is_driving { " driving" } } href=[to] {
            g transform=(format!("translate({x:.1} {y:.1})")) {
                circle r="11" {}
                @if group.len() > 1 { text class="count" y="4.5" { (group.len()) } }
                @else if is_driving { path d="M0 -6.5 L5 5.5 L0 2.8 L-5 5.5 Z" transform=(format!("rotate({})", last.course)) {} }
                @else { rect x="-3.5" y="-3.5" width="7" height="7" rx="1" {} }
                text class="name" y="-17" { (name) }
            }
        }
    } }
}

/// Circles with the names of the places.
pub fn circles(view: &View, places: &[Place]) -> Markup {
    html! { @for place in places {
        @let (x, y) = view.at(place.lat, place.lon, SIZE);
        @let radius = f64::from(place.radius) / view.metres_per_pixel();
        @if x + radius > 0.0 && x - radius < WIDTH && y + radius > 0.0 && y - radius < HEIGHT {
            g class="place" {
                circle cx=(format!("{x:.1}")) cy=(format!("{y:.1}")) r=(format!("{:.1}", radius.max(3.0))) {}
                @if radius > 9.0 { text x=(format!("{x:.1}")) y=(format!("{:.1}", y + radius + 14.0)) { (place.name) } }
            }
        }
    } }
}

fn last_places(vehicles: &[Vehicle]) -> Vec<(f64, f64)> {
    vehicles.iter().filter_map(|v| v.last.map(|l| l.place())).collect()
}

/// Everything there is, for a view that nobody chose yet.
pub fn overview(app: &App) -> Result<View> {
    let (vehicles, places) = app.db.read(|r| Ok((r.list::<Vehicle>(VEHICLES)?, r.list::<Place>(PLACES)?)))?;
    let mut all = last_places(&vehicles);
    if all.is_empty() { all = places.iter().map(|p| (p.lat, p.lon)).collect(); }
    Ok(View::around(&all))
}

// ---- The map ----

async fn map_page(State(app): State<App>, Visitor(user): Visitor, Query(look): Query<Look>) -> PageResult {
    let (vehicles, places) = app.db.read(|r| Ok((r.list::<Vehicle>(VEHICLES)?, r.list::<Place>(PLACES)?)))?;
    let (now, is_editor) = (now_ms(), user.role >= Role::Editor);
    let unknown = if is_editor { app.apps.fleet.unknown.lock().unwrap().clone() } else { vec![] };
    let chosen = look.view();
    let view = chosen.unwrap_or_else(|| View::around(&last_places(&vehicles)));
    let near = |v: View| format!("/map?{}", v.query());
    let actions = html! { @if is_editor { a class="btn primary" href="/map/vehicles/new" { "Add a vehicle" } } };
    let shown = Page { refresh_secs: Some(30), ..page("Map") };
    Ok(shown.show(&app, &user, html! {
        (heading("Map", "Where the vehicles are now", actions))
        @for u in unknown.iter().rev() { p class="card notice" {
            "A tracker with the number " span class="copy" { (u.key) } " called " (duration(now.saturating_sub(u.at))) " ago, but it isn't added yet. "
            a href={ "/map/vehicles/new?key=" (u.key) } { "Add it" }
        } }
        @if vehicles.is_empty() { div class="card empty" {
            h2 { "There are no vehicles yet" }
            p class="muted" { @if is_editor { "Add one, then connect its tracker or a phone." } @else { "Someone who can edit has to add the first one." } }
        } } @else {
            div class="map" {
                (view.picture(TILES, SIZE, "Map of the vehicles", html! {
                    (circles(&view, &places))
                    (markers(&view, &vehicles.iter().collect::<Vec<_>>(), now, |v| Some(format!("/map/vehicles/{}", v.id)), near))
                }))
                (buttons(view, near, chosen.is_some().then_some("/map")))
            }
            (credit(&app))
            div class="card scroll" { table {
                thead { tr { th { "Vehicle" } th { "Now" } th { "Where" } th { "Last heard" } } }
                tbody { @for v in &vehicles { tr {
                    td { a href={ "/map/vehicles/" (v.id) } { (v.name) } @if !v.note.is_empty() { span class="muted small" { " " (first_line(&v.note)) } } }
                    td { (status_badge(&app, v, now)) }
                    td { @match v.last {
                        Some(l) => a href=(near(View { lat: l.lat, lon: l.lon, zoom: 16 })) { (place_name(&places, l.place()).unwrap_or("Show")) },
                        None => span class="muted" { "–" },
                    } }
                    td class="muted" { @if v.heard > 0 { (duration(now.saturating_sub(v.heard))) " ago" } @else { "–" } }
                } } }
            } }
        }
    }))
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("")
}

// ---- One vehicle ----

fn find(app: &App, id: u64) -> Result<Vehicle> {
    app.db.read(|r| require(r.get(VEHICLES, id)?, "Vehicle"))
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DayQuery {
    #[serde(default)]
    day: String,
    lat: Option<f64>,
    lon: Option<f64>,
    zoom: Option<u8>,
}

/// How to connect a tracker or phone, as long as nothing arrived.
fn connect(app: &App, headers: &HeaderMap, vehicle: &Vehicle) -> Markup {
    let fleet = &app.config.fleet;
    let port = |address: &str| address.rsplit_once(':').map_or(String::new(), |a| a.1.to_owned());
    let boxes = [("Trackers that speak GT06 (Concox, Jimi and many without a brand)", &fleet.gt06), ("Teltonika trackers", &fleet.teltonika)];
    html! { div class="card narrow" {
        h2 { "Connect it" }
        dl class="facts" {
            dt { "Number" } dd class="copy" { (vehicle.key) }
            dt { "Phone" } dd { "In the app Traccar Client, set the server address to " span class="copy" { (site(app, headers)) "/track" } " and the device identifier to the number above." }
            @for (name, address) in boxes { @if !address.is_empty() { dt { "Port " (port(address)) } dd { (name) ". The number must be the IMEI on the box." } } }
        }
        @if boxes.iter().all(|b| b.1.is_empty()) { p class="muted small note" { "The ports for built-in trackers are switched off. They are opened in client.toml." } }
    } }
}

/// The numbers of the stops. Those at the same spot share a sign, like "1, 5".
fn signs(view: &View, stops: &[&Stop]) -> Vec<((f64, f64), Vec<usize>)> {
    let mut signs: Vec<((f64, f64), Vec<usize>)> = Vec::new();
    for (i, stop) in stops.iter().enumerate() {
        let at = view.at(stop.lat, stop.lon, SIZE);
        match signs.iter_mut().find(|s| (s.0 .0 - at.0).abs() < 18.0 && (s.0 .1 - at.1).abs() < 18.0) {
            Some(sign) => sign.1.push(i + 1),
            None => signs.push((at, vec![i + 1])),
        }
    }
    signs
}

fn day_map(view: &View, day: &DayView, places: &[Place], stops: &[&Stop]) -> Markup {
    let line = view.line(day.positions.iter().map(Position::place), SIZE);
    view.picture(TILES, SIZE, "Map of the day", html! {
        (circles(view, places))
        @if !line.is_empty() { path class="route-edge" d=(line) {} path class="route" d=(line) {} }
        @for ((x, y), numbers) in signs(view, stops) {
            @let text = numbers.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
            @let width = 22.0 + 6.5 * (text.len() - 1) as f64;
            g class="stop" transform=(format!("translate({x:.1} {y:.1})")) { rect x=(-width / 2.0) y="-11" width=(width) height="22" rx="11" {} text y="4.5" { (text) } }
        }
    })
}

async fn vehicle_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Query(query): Query<DayQuery>) -> PageResult {
    let vehicle = find(&app, id)?;
    let (now, today, is_editor) = (now_ms(), Date::today(&app.config), user.role >= Role::Editor);
    let date = Date::parse(&query.day).unwrap_or(today);
    let here = format!("/map/vehicles/{id}");
    let actions = html! { @if is_editor { div class="row" {
        a class="btn" href={ (here) "/share" } { "Share" } a class="btn" href={ (here) "/edit" } { "Edit" }
    } } };
    let chosen = Look { lat: query.lat, lon: query.lon, zoom: query.zoom }.view();
    let refresh_secs = (date == today && chosen.is_none()).then_some(60);
    let (app2, vehicle2) = (app.clone(), vehicle.clone());
    let (day, places) = work(move || Ok((day(&app2, &vehicle2, date)?, app2.db.read(|r| r.list::<Place>(PLACES))?))).await?;
    let stops: Vec<&Stop> = day.parts.iter().filter_map(|p| match p { Part::Stop(s) => Some(s), Part::Trip(_) => None }).collect();
    let view = chosen.unwrap_or_else(|| View::around(&day.positions.iter().map(Position::place).collect::<Vec<_>>()));
    let near = |v: View| format!("{here}?day={}&{}", date.iso(), v.query());
    let on = |d: Date| format!("{here}?day={}", d.iso());
    let hours = |from: u64, to: u64| html! { (clock(&app.config, from)) " – " (clock(&app.config, to)) };
    let close = |at: (f64, f64)| near(View { lat: at.0, lon: at.1, zoom: 16 });
    let mut number = 0;
    Ok(Page { refresh_secs, ..page(&vehicle.name) }.show(&app, &user, html! {
        (heading(&vehicle.name, first_line(&vehicle.note), actions))
        p class="row lead" {
            (status_badge(&app, &vehicle, now))
            @if let Some(on) = vehicle.ignition { span { "Engine " (if on { "on" } else { "off" }) } }
            @if let Some(battery) = vehicle.battery { span { "Battery " (battery) "%" } }
            @if vehicle.heard > 0 { span { "Last heard " (time(&app.config, vehicle.heard)) } }
        }
        @if vehicle.wrong_clock { p class="card notice" { "The clock of this tracker is ahead, so its positions can't be used. Set the tracker to UTC (time zone 0)." } }
        @if vehicle.last.is_none() {
            @if vehicle.heard > 0 { p class="card notice" { "The tracker is connected but doesn't know where it is yet. Outdoors this takes a few minutes." } }
            @if is_editor { (connect(&app, &headers, &vehicle)) } @else { div class="card empty" { p class="muted" { "Nothing has arrived from this vehicle yet." } } }
        } @else {
            form class="row days" {
                a class="btn" href=(on(date.minus_days(1))) aria-label="The day before" { "←" }
                input type="date" name="day" value=(date.iso()) max=(today.iso()) aria-label="Day";
                button class="btn" { "Show" }
                @if date < today { a class="btn" href=(on(date.plus_days(1))) aria-label="The day after" { "→" } }
            }
            div class="stats" {
                (stat("Distance", &far(&app, day.totals.metres)))
                (stat("Driving", &if day.totals.trips == 0 { "–".to_owned() } else { duration(day.totals.driving_ms) }))
                (stat("Trips", &day.totals.trips.to_string()))
                (stat("Highest speed", &if day.totals.trips == 0 { "–".to_owned() } else { speed(&app, day.totals.fastest) }))
            }
            @if day.positions.is_empty() { div class="card empty" { p class="muted" { "Nothing was heard on " (date) "." } } } @else {
                div class="map" {
                    (day_map(&view, &day, &places, &stops))
                    (buttons(view, near, chosen.is_some().then(|| on(date)).as_deref()))
                }
                (credit(&app))
                @if !day.parts.is_empty() { ol class="card timeline" { @for part in &day.parts { @match part {
                    Part::Stop(s) => li class="at" {
                        span class="number" aria-hidden="true" { ({ number += 1; number }) }
                        div {
                            a href=(close((s.lat, s.lon))) { (spot(&places, (s.lat, s.lon))) }
                            p class="muted small" { (hours(s.from, s.to)) " · stood for " (duration(s.to - s.from))
                                @if is_editor && place_name(&places, (s.lat, s.lon)).is_none() { " · " a href={ "/map/places/new?" (View { lat: s.lat, lon: s.lon, zoom: 16 }.query()) "&here=1" } { "Name this place" } }
                            }
                        }
                    },
                    Part::Trip(t) => li {
                        div {
                            b { (far(&app, t.metres)) }
                            p class="muted small" { (hours(t.from, t.to)) " · drove for " (duration(t.to - t.from)) " · up to " (speed(&app, t.fastest)) }
                        }
                    },
                } } } }
            }
            @if !day.events.is_empty() { div class="card" { h2 { "What happened" } table { tbody { @for e in &day.events { tr { td class="muted when" { (clock(&app.config, e.at)) } td { (e.text) } } } } } } }
        }
    }))
}

// ---- Adding and changing ----

#[derive(Debug, Clone, Default, Deserialize)]
struct VehicleForm {
    #[serde(default)]
    name: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    limit: String,
}

impl VehicleForm {
    fn settings(&self, app: &App) -> Result<VehicleSettings> {
        let unit = if app.config.fleet.miles { KMH_PER_MPH } else { 1.0 };
        let limit = match self.limit.trim() {
            "" => None,
            text => Some((text.parse::<u16>().map_err(|_| AppError::invalid("The speed limit must be a whole number"))? as f64 * unit) as f32),
        };
        Ok(VehicleSettings { name: self.name.clone(), key: self.key.clone(), note: self.note.clone(), limit })
    }

    fn of(app: &App, v: &Vehicle) -> Self {
        let unit = if app.config.fleet.miles { KMH_PER_MPH } else { 1.0 };
        Self { name: v.name.clone(), key: v.key.clone(), note: v.note.clone(), limit: v.limit.map_or_else(String::new, |l| format!("{:.0}", f64::from(l) / unit)) }
    }
}

fn vehicle_form(app: &App, user: &User, title: &str, form: &VehicleForm, error: &str, more: Markup) -> Markup {
    let limit = format!("Speed limit in {}", if app.config.fleet.miles { "mph" } else { "km/h" });
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &form.name).hint("Like \"Van 3\" or the licence plate."))
            (field("Tracker number", "key", &form.key).optional().hint("The IMEI printed on the tracker. Leave it empty for a phone, and a number is made for you."))
            (field(&limit, "limit", &form.limit).optional().hint("Get an alert above this speed. Leave it empty for no limit."))
            (textarea("Note", "note", &form.note, "Like the driver or what it carries. The first line is shown next to the name."))
            (error_text(error))
            button class="btn primary" { "Save" }
        }
        (more)
    })
}

/// After saving: on to the vehicle, or back to the form with the reason.
fn saved(app: &App, user: &User, title: &str, form: &VehicleForm, id: Option<u64>, more: Markup) -> PageResult<Response> {
    match form.settings(app).and_then(|s| save_vehicle(app, id, &s)) {
        Ok(v) => Ok(Redirect::to(&format!("/map/vehicles/{}", v.id)).into_response()),
        Err(e) if e.status.is_client_error() && e.status != StatusCode::NOT_FOUND => Ok((StatusCode::UNPROCESSABLE_ENTITY, vehicle_form(app, user, title, form, &e.message, more)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor, Query(form): Query<VehicleForm>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(vehicle_form(&app, &user, "Add a vehicle", &form, "", html! {}))
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<VehicleForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    saved(&app, &user, "Add a vehicle", &form, None, html! {})
}

fn below_edit(app: &App, headers: &HeaderMap, vehicle: &Vehicle) -> Markup {
    html! {
        (connect(app, headers, vehicle))
        p { a class="btn danger" href={ "/map/vehicles/" (vehicle.id) "/delete" } { "Delete this vehicle" } }
    }
}

async fn edit_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let vehicle = find(&app, id)?;
    Ok(vehicle_form(&app, &user, "Edit vehicle", &VehicleForm::of(&app, &vehicle), "", below_edit(&app, &headers, &vehicle)))
}

async fn edit_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<VehicleForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let below = below_edit(&app, &headers, &find(&app, id)?);
    saved(&app, &user, "Edit vehicle", &form, Some(id), below)
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let title = format!("Delete {}?", find(&app, id)?.name);
    Ok(page("Delete vehicle").show(&app, &user, confirm(&title, "All its positions and trips are deleted too. This can't be undone.", "Delete", &format!("/map/vehicles/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    work(move || remove_vehicle(&app, id)).await?;
    Ok(Redirect::to("/map"))
}

async fn share_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let vehicle = find(&app, id)?;
    let (here, shared) = (format!("/map/vehicles/{id}"), vehicle.shared(now_ms()));
    Ok(page("Share").show(&app, &user, html! {
        (heading("Share where it is", &vehicle.name, html! { a class="btn" href=(here) { "Back to the vehicle" } }))
        div class="card narrow" { @match shared {
            Some(share) => {
                p { "Everyone with this link sees where the vehicle is now, until " (time(&app.config, share.until)) ":" }
                p class="copy" { (site(&app, &headers)) "/follow/" (share.token) } br;
                form method="post" { input type="hidden" name="hours" value="0"; button class="btn danger" { "Stop sharing" } }
            }
            None => {
                p class="muted" { "Makes a secret link, for example for a customer who waits for a delivery. They see the position now, but no trips and no other vehicles." } br;
                form method="post" { (select("Until", "hours", &SHARES, "4")) button class="btn primary" { "Make a link" } }
            }
        } }
    }))
}

async fn share_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ShareBody>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    share(&app, id, form.hours)?;
    Ok(Redirect::to(&format!("/map/vehicles/{id}/share")))
}

// ---- Trips ----

async fn trips_page(State(app): State<App>, Visitor(user): Visitor, Query(days): Query<Days>) -> PageResult {
    let today = Date::today(&app.config);
    let ((from, to), error) = match days.range(today) { Ok(range) => (range, String::new()), Err(e) => ((today.minus_days(6), today), e.message) };
    let app2 = app.clone();
    let report = work(move || report(&app2, from, to)).await?;
    let mut trips: Vec<(&Vehicle, &Trip)> = report.vehicles.iter().flat_map(|(v, trips, _)| trips.iter().map(move |t| (v, t))).collect();
    trips.sort_by_key(|t| std::cmp::Reverse(t.1.from));
    let file = format!("/map/trips.csv?from={}&to={}", from.iso(), to.iso());
    Ok(Page { current: "/map/trips", ..page("Trips") }.show(&app, &user, html! {
        (heading("Trips", &format!("{from} to {to}"), html! { @if !trips.is_empty() { a class="btn screen-only" href=(file) { "Spreadsheet" } } }))
        form class="row ranges screen-only" {
            label { span class="muted small" { "From" } input type="date" name="from" value=(from.iso()); }
            label { span class="muted small" { "to" } input type="date" name="to" value=(to.iso()); }
            button class="btn" { "Show" }
        }
        (error_text(&error))
        @if trips.is_empty() { div class="card empty" { h2 { "No trips on these days" } p class="muted" { "Trips appear here by themselves once a vehicle drives." } } } @else {
            div class="card scroll" { table {
                thead { tr { th { "Vehicle" } th class="num" { "Distance" } th class="num" { "Driving" } th class="num" { "Trips" } th class="num" { "Highest speed" } } }
                tbody { @for (v, _, t) in &report.vehicles { tr {
                    td { a href={ "/map/vehicles/" (v.id) } { (v.name) } }
                    @if t.trips == 0 { td class="num muted" colspan="4" { "No trips" } } @else {
                        td class="num" { (far(&app, t.metres)) } td class="num" { (duration(t.driving_ms)) } td class="num" { (t.trips) } td class="num" { (speed(&app, t.fastest)) }
                    }
                } } }
            } }
            div class="card scroll" { table {
                thead { tr { th { "Day" } th { "Vehicle" } th { "Time" } th { "From" } th { "To" } th class="num" { "Distance" } } }
                tbody { @for (v, t) in trips.iter().take(MOST_TRIPS) { @let date = Date::at(&app.config, t.from); tr {
                    td { a href={ "/map/vehicles/" (v.id) "?day=" (date.iso()) } { (date) } } td { (v.name) }
                    td class="when" { (clock(&app.config, t.from)) " – " (clock(&app.config, t.to)) }
                    td { (spot(&report.places, t.start)) } td { (spot(&report.places, t.end)) } td class="num" { (far(&app, t.metres)) }
                } } }
            } }
            @if trips.len() > MOST_TRIPS { p class="muted small" { "These are the last " (MOST_TRIPS) " of " (trips.len()) " trips. The spreadsheet has all of them." } }
        }
    }))
}

async fn trips_file(State(app): State<App>, _: User, Query(days): Query<Days>) -> Result<Response> {
    let (from, to) = days.range(Date::today(&app.config))?;
    work(move || {
        let report = report(&app, from, to)?;
        let spots: Vec<Vec<(String, String)>> = report.vehicles.iter().map(|(_, trips, _)| trips.iter().map(|t| (spot(&report.places, t.start), spot(&report.places, t.end))).collect()).collect();
        let rows = report.vehicles.iter().zip(&spots).flat_map(|((v, trips, _), spots)| trips.iter().zip(spots).map(|(t, (start, end))| vec![
            Cell::Text(&v.name), Cell::Plain(Date::at(&app.config, t.from).iso()), Cell::Plain(clock(&app.config, t.from)), Cell::Plain(clock(&app.config, t.to)),
            Cell::Text(start), Cell::Text(end), Cell::Plain(format!("{:.1}", long(&app, t.metres))), Cell::Plain(((t.to - t.from) / MINUTE).to_string()),
        ]));
        Ok(csv_file(&format!("trips-{}-{}.csv", from.iso(), to.iso()), &format!("Vehicle,Day,Start,End,From,To,Distance ({}),Minutes", long_unit(&app)), rows))
    }).await
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/map", get(map_page))
        .route("/map/vehicles/new", get(new_page).post(new_send))
        .route("/map/vehicles/{id}", get(vehicle_page))
        .route("/map/vehicles/{id}/edit", get(edit_page).post(edit_send))
        .route("/map/vehicles/{id}/delete", get(delete_page).post(delete_send))
        .route("/map/vehicles/{id}/share", get(share_page).post(share_send))
        .route("/map/trips", get(trips_page))
        .route("/map/trips.csv", get(trips_file))
}

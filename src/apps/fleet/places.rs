//! Places like a depot or a customer. They are chosen by clicking on a map, without JavaScript:
//! each piece of the map is a button, and browsers send where on a picture button someone clicked.

use super::map::{View, HEIGHT, WIDTH};
use super::pages::{circles, credit, overview};
use super::*;
use crate::ui::{checkbox, confirm, error_text, field, heading, Page, PageResult, Visitor};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::collections::HashMap;

const SIZE: (f64, f64) = (WIDTH, HEIGHT);
const MOVES: [(&str, &str, &str); 6] = [("in", "Closer", "+"), ("out", "Farther", "−"), ("north", "North", "↑"), ("south", "South", "↓"), ("west", "West", "←"), ("east", "East", "→")];

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/map/places", refresh_secs: None }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let (vehicles, places) = app.db.read(|r| Ok((r.list::<Vehicle>(VEHICLES)?, r.list::<Place>(PLACES)?)))?;
    let is_editor = user.role >= Role::Editor;
    let there = |p: &Place| vehicles.iter().filter(|v| v.inside.contains(&p.id)).map(|v| v.name.as_str()).collect::<Vec<_>>().join(", ");
    Ok(page("Places").show(&app, &user, html! {
        (heading("Places", "Trips show these names, and you can get an alert when a vehicle arrives", html! { @if is_editor { a class="btn primary" href="/map/places/new" { "Add a place" } } }))
        @if places.is_empty() { div class="card empty" { h2 { "There are no places yet" } p class="muted" { "Add your depot and the customers you often visit." } } } @else {
            div class="card scroll" { table {
                thead { tr { th { "Place" } th { "There now" } th class="num" { "Size" } th { "Alerts" } } }
                tbody { @for p in &places { tr {
                    td { @if is_editor { a href={ "/map/places/" (p.id) "/edit" } { (p.name) } } @else { (p.name) } }
                    td { (there(p)) } td class="num" { (p.radius) " m" } td class="muted" { (if p.tell { "On" } else { "–" }) }
                } } }
            } }
        }
    }))
}

/// The form as it is now: what was typed, the part of the map, and the chosen spot.
struct Draft {
    name: String,
    radius: String,
    tell: bool,
    view: View,
    spot: Option<(f64, f64)>,
}

impl Draft {
    fn read(app: &App, form: &HashMap<String, String>, place: Option<&Place>) -> Result<Self> {
        let number = |name: &str| form.get(name).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite());
        // Forms leave out what isn't ticked, so an empty form means that nothing was sent yet.
        let is_sent = form.contains_key("name");
        let look = |lat: Option<f64>, lon: Option<f64>| Some((lat.filter(|l| l.abs() <= 85.0)?, lon.filter(|l| l.abs() <= 180.0)?));
        let mut view = match (look(number("lat"), number("lon")), place) {
            (Some((lat, lon)), _) => View { lat, lon, zoom: 2 }.zoomed(number("zoom").unwrap_or(14.0) as u8),
            (None, Some(p)) => View { lat: p.lat, lon: p.lon, zoom: 15 },
            (None, None) => overview(app)?,
        };
        let mut spot = look(number("spot_lat"), number("spot_lon"));
        if spot.is_none() && !is_sent { spot = if form.contains_key("here") { Some((view.lat, view.lon)) } else { place.map(|p| (p.lat, p.lon)) }; }
        view = match form.get("move").map_or("", String::as_str) {
            "in" => view.zoomed(view.zoom + 1),
            "out" => view.zoomed(view.zoom - 1),
            "north" => view.moved(0.0, -200.0),
            "south" => view.moved(0.0, 200.0),
            "west" => view.moved(-200.0, 0.0),
            "east" => view.moved(200.0, 0.0),
            _ => view,
        };
        // "piece_33_21.x=120&piece_33_21.y=40"
        for (name, x) in form {
            let Some((column, row)) = name.strip_prefix("piece_").and_then(|n| n.strip_suffix(".x")).and_then(|n| n.split_once('_')) else { continue };
            let y = number(&format!("piece_{column}_{row}.y"));
            let (Ok(column), Ok(row), Ok(x), Some(y)) = (column.parse::<u32>(), row.parse::<u32>(), x.parse::<f64>(), y) else { continue };
            spot = Some(view.on_tile(column, row, x, y));
        }
        let or = |name: &str, other: String| form.get(name).cloned().unwrap_or(other);
        Ok(Self {
            name: or("name", place.map_or_else(String::new, |p| p.name.clone())), radius: or("radius", place.map_or(200, |p| p.radius).to_string()),
            tell: if is_sent { form.contains_key("tell") } else { place.is_some_and(|p| p.tell) }, view, spot,
        })
    }

    fn settings(&self) -> Result<PlaceSettings> {
        let (lat, lon) = self.spot.ok_or_else(|| AppError::invalid("Click on the map to choose the place"))?;
        let radius = self.radius.trim().parse().map_err(|_| AppError::invalid("The size must be a whole number of metres"))?;
        Ok(PlaceSettings { name: self.name.clone(), lat, lon, radius, tell: self.tell })
    }

    fn show(&self, app: &App, user: &User, id: Option<u64>, error: &str) -> Result<Markup> {
        let mut others: Vec<Place> = app.db.read(|r| r.list(PLACES))?;
        others.retain(|p| Some(p.id) != id);
        let title = if id.is_some() { "Edit place" } else { "Add a place" };
        let marked = self.spot.map(|(lat, lon)| Place { id: 0, name: String::new(), lat, lon, radius: self.radius.trim().parse().unwrap_or(200), tell: false });
        let view = &self.view;
        Ok(page(title).show(app, user, html! {
            (heading(title, "Click on the map where it is", html! {}))
            // The first button is the one that the Enter key presses.
            form class="place-form" {
                div class="card" {
                    div class="inline" { (field("Name", "name", &self.name).optional()) (field("Size in metres around the spot", "radius", &self.radius).number(50, 50_000)) }
                    (checkbox("Send an alert when a vehicle arrives or leaves", "tell", self.tell))
                    (error_text(error))
                    input type="hidden" name="lat" value=(format!("{:.6}", view.lat)); input type="hidden" name="lon" value=(format!("{:.6}", view.lon)); input type="hidden" name="zoom" value=(view.zoom);
                    @if let Some((lat, lon)) = self.spot { input type="hidden" name="spot_lat" value=(format!("{lat:.6}")); input type="hidden" name="spot_lon" value=(format!("{lon:.6}")); }
                    button class="btn primary" formmethod="post" { "Save" }
                }
                div class="map" {
                    (view.pieces("/map/tiles", SIZE, "Map to choose the place", html! { (circles(view, &others)) @if let Some(place) = &marked {
                        (circles(view, std::slice::from_ref(place)))
                        @let (x, y) = view.at(place.lat, place.lon, SIZE);
                        g class="pin" transform=(format!("translate({x:.1} {y:.1})")) { path d="M0 0 C-3 -8 -10 -12 -10 -20 A10 10 0 1 1 10 -20 C10 -12 3 -8 0 0 Z" {} circle cy="-20" r="4" {} }
                    } }))
                    div class="map-buttons" { @for (value, label, sign) in MOVES { button name="move" value=(value) aria-label=(label) formnovalidate { (sign) } } }
                }
            }
            (credit(app))
            @if let Some(id) = id { p { a class="btn danger" href={ "/map/places/" (id) "/delete" } { "Delete this place" } } }
        }))
    }

    fn save(&self, app: &App, user: &User, id: Option<u64>) -> PageResult<Response> {
        match self.settings().and_then(|s| save_place(app, id, &s)) {
            Ok(_) => Ok(Redirect::to("/map/places").into_response()),
            Err(e) if e.status.is_client_error() && e.status != StatusCode::NOT_FOUND => Ok((StatusCode::UNPROCESSABLE_ENTITY, self.show(app, user, id, &e.message)?).into_response()),
            Err(e) => Err(e.into()),
        }
    }
}

type Fields = HashMap<String, String>;

fn find(app: &App, id: u64) -> Result<Place> {
    app.db.read(|r| require(r.get(PLACES, id)?, "Place"))
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor, Query(form): Query<Fields>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(Draft::read(&app, &form, None)?.show(&app, &user, None, "")?)
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Fields>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    Draft::read(&app, &form, None)?.save(&app, &user, None)
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(form): Query<Fields>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(Draft::read(&app, &form, Some(&find(&app, id)?))?.show(&app, &user, Some(id), "")?)
}

async fn edit_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    Draft::read(&app, &form, Some(&find(&app, id)?))?.save(&app, &user, Some(id))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let title = format!("Delete {}?", find(&app, id)?.name);
    Ok(page("Delete place").show(&app, &user, confirm(&title, "Trips that began or ended here then show numbers instead of the name.", "Delete", &format!("/map/places/{id}/edit"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove_place(&app, id)?;
    Ok(Redirect::to("/map/places"))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/map/places", get(list_page))
        .route("/map/places/new", get(new_page).post(new_send))
        .route("/map/places/{id}/edit", get(edit_page).post(edit_send))
        .route("/map/places/{id}/delete", get(delete_page).post(delete_send))
}

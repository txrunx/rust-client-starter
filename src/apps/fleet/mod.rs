//! Vehicles on a map: trackers and phones send positions, and the app shows trips, stops and places.

mod listen;
mod map;
mod pages;
mod places;
mod public;
mod talk;
#[cfg(test)]
mod tests;
mod tiles;
mod trips;

pub use listen::start;
pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::clock::clock;
use crate::config::Config;
use crate::date::Date;
use crate::db::{require, Reader, Writer};
use crate::error::{AppError, Result};
use crate::input::{required, text};
use crate::{alerts, now_ms, App};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use trips::{distance, Part, Stop, Trip, NEAR};

const VEHICLES: &str = "fleet_vehicles";
const PLACES: &str = "fleet_places";
/// (vehicle, time) and a packed position, because there are millions of them.
const POSITIONS: TableDefinition<(u64, u64), &[u8]> = TableDefinition::new("fleet_positions");
/// (vehicle, time, number within that moment)
const EVENTS: TableDefinition<(u64, u64, u64), &[u8]> = TableDefinition::new("fleet_events");

/// The largest message that a tracker may send, in bytes.
pub const LONGEST: usize = 8192;
const DAY: u64 = 86_400_000;
const MINUTE: u64 = 60_000;
/// Slower than this is standing, because satellite positions wander.
const MOVING: f32 = 5.0;
const MOST_DAYS: i64 = 92;
const KMH_PER_MPH: f64 = 1.609_344;

/// Where a vehicle was. `at` is in milliseconds, `speed` in km/h and `course` in degrees from north.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub at: u64,
    pub lat: f64,
    pub lon: f64,
    pub speed: f32,
    pub course: u16,
}

impl Position {
    pub fn place(&self) -> (f64, f64) {
        (self.lat, self.lon)
    }

    fn pack(&self) -> [u8; 14] {
        let mut out = [0; 14];
        out[..4].copy_from_slice(&((self.lat * 1e7).round() as i32).to_be_bytes());
        out[4..8].copy_from_slice(&((self.lon * 1e7).round() as i32).to_be_bytes());
        out[8..12].copy_from_slice(&self.speed.to_be_bytes());
        out[12..].copy_from_slice(&self.course.to_be_bytes());
        out
    }

    fn unpack(at: u64, b: &[u8]) -> Option<Self> {
        let four = |i: usize| b.get(i..i + 4)?.try_into().ok();
        let degrees = |i: usize| Some(f64::from(i32::from_be_bytes(four(i)?)) / 1e7);
        Some(Self { at, lat: degrees(0)?, lon: degrees(4)?, speed: f32::from_be_bytes(four(8)?), course: u16::from_be_bytes(b.get(12..14)?.try_into().ok()?) })
    }
}

/// One thing a tracker said.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    pub position: Option<Position>,
    pub ignition: Option<bool>,
    pub battery: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vehicle {
    pub id: u64,
    pub name: String,
    /// The number that the tracker introduces itself with.
    pub key: String,
    pub note: String,
    /// In km/h.
    pub limit: Option<f32>,
    share: Option<Share>,
    /// When the tracker last said anything.
    pub heard: u64,
    pub last: Option<Position>,
    pub ignition: Option<bool>,
    pub battery: Option<u8>,
    standing: Option<Standing>,
    /// The places it is at.
    inside: Vec<u64>,
    /// How many positions in a row were above the limit.
    fast: u8,
    wrong_clock: bool,
}

/// A secret address that shows where one vehicle is, for a limited time.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Share {
    token: String,
    until: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Standing {
    since: u64,
    lat: f64,
    lon: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Place {
    pub id: u64,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    /// In metres.
    pub radius: u32,
    /// Send an alert when a vehicle arrives or leaves.
    pub tell: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub at: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    /// Never sent a position.
    New,
    Driving(f32),
    Standing(u64),
    Silent(u64),
}

impl Vehicle {
    pub fn status(&self, now: u64) -> Status {
        let Some(last) = &self.last else { return Status::New };
        if last.speed >= MOVING && now.saturating_sub(last.at) < 10 * MINUTE { return Status::Driving(last.speed) }
        if now.saturating_sub(self.heard) > DAY { return Status::Silent(self.heard) }
        Status::Standing(self.standing.map_or(last.at, |s| s.since))
    }

    fn shared(&self, now: u64) -> Option<&Share> {
        self.share.as_ref().filter(|s| s.until > now)
    }
}

/// A tracker that called but belongs to no vehicle yet.
#[derive(Debug, Clone, Serialize)]
pub struct Unknown {
    pub key: String,
    pub at: u64,
}

pub struct Engine {
    unknown: Mutex<Vec<Unknown>>,
    tiles: tiles::Tiles,
}

impl Engine {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        Ok(Self { unknown: Mutex::default(), tiles: tiles::Tiles::new(config)? })
    }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(POSITIONS)?;
    w.0.open_table(EVENTS)?;
    Ok(())
}

/// Slow work, away from the threads that answer other people.
async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(AppError::internal)?
}

// ---- Units ----

fn speed(app: &App, kmh: f32) -> String {
    if app.config.fleet.miles { format!("{:.0} mph", f64::from(kmh) / KMH_PER_MPH) } else { format!("{kmh:.0} km/h") }
}

/// Kilometres or miles, as the client wants them.
fn long(app: &App, metres: f64) -> f64 {
    metres / 1000.0 / if app.config.fleet.miles { KMH_PER_MPH } else { 1.0 }
}

fn long_unit(app: &App) -> &'static str {
    if app.config.fleet.miles { "mi" } else { "km" }
}

fn far(app: &App, metres: f64) -> String {
    format!("{:.1} {}", long(app, metres), long_unit(app))
}

// ---- What trackers send ----

/// Finds the vehicle of a tracker, and remembers the number of one that isn't added yet.
fn known(app: &App, key: &str) -> Result<Option<u64>> {
    let vehicles: Vec<Vehicle> = app.db.read(|r| r.list(VEHICLES))?;
    if let Some(vehicle) = vehicles.iter().find(|v| v.key == key) { return Ok(Some(vehicle.id)) }
    if check_key(key).is_ok() {
        let mut unknown = app.apps.fleet.unknown.lock().unwrap();
        unknown.retain(|u| u.key != key);
        unknown.push(Unknown { key: key.to_owned(), at: now_ms() });
        if unknown.len() > 20 { unknown.remove(0); }
    }
    Ok(None)
}

/// Saves what a tracker said. Once this returns, the tracker may forget it.
fn save(app: &App, id: u64, heard: &[Heard]) -> Result<()> {
    let now = now_ms();
    let oldest = now.saturating_sub(app.config.fleet.keep_days * DAY);
    let mut alerts = Vec::new();
    app.db.write(|w| {
        let Some(mut vehicle) = w.get::<Vehicle>(VEHICLES, id)? else { return Ok(()) };
        let places: Vec<Place> = w.list(PLACES)?;
        vehicle.heard = now;
        for h in heard {
            vehicle.ignition = h.ignition.or(vehicle.ignition);
            vehicle.battery = h.battery.or(vehicle.battery);
        }
        let mut positions: Vec<Position> = heard.iter().filter_map(|h| h.position).collect();
        // Trackers that had no network send older positions later, and not always in order.
        positions.sort_by_key(|p| p.at);
        let mut table = w.0.open_table(POSITIONS)?;
        for position in positions {
            // Taking a time from the future would hide everything that comes after it.
            if position.at > now + 5 * MINUTE { vehicle.wrong_clock = true; continue }
            if position.at < oldest { continue }
            table.insert((id, position.at), position.pack().as_slice())?;
            if vehicle.last.is_some_and(|l| l.at >= position.at) { continue }
            for (what, tell) in moved(app, &mut vehicle, position, &places) {
                add_event(w, id, &Event { at: position.at, text: what.clone() })?;
                if tell && now - position.at.min(now) < 15 * MINUTE { alerts.push(format!("{}: {what} ({})", vehicle.name, clock(&app.config, position.at))); }
            }
        }
        w.put(VEHICLES, id, &vehicle)
    })?;
    for text in alerts { alerts::send(app, "vehicle", text); }
    Ok(())
}

fn add_event(w: &Writer, id: u64, event: &Event) -> Result<()> {
    let mut table = w.0.open_table(EVENTS)?;
    let number = table.range((id, event.at, 0)..=(id, event.at, u64::MAX))?.count() as u64;
    let bytes = serde_json::to_vec(event)?;
    table.insert((id, event.at, number), bytes.as_slice())?;
    Ok(())
}

/// Brings a vehicle up to date with a newer position. Gives what happened, and whether to send an alert.
fn moved(app: &App, vehicle: &mut Vehicle, position: Position, places: &[Place]) -> Vec<(String, bool)> {
    let here = position.place();
    let is_first = vehicle.last.is_none();
    let mut news = Vec::new();
    vehicle.last = Some(position);
    vehicle.wrong_clock = false;
    if vehicle.standing.is_none_or(|s| distance((s.lat, s.lon), here) > NEAR) {
        vehicle.standing = Some(Standing { since: position.at, lat: position.lat, lon: position.lon });
    }
    for place in places {
        let metres = distance((place.lat, place.lon), here);
        let was_here = vehicle.inside.contains(&place.id);
        if !was_here && metres <= f64::from(place.radius) {
            vehicle.inside.push(place.id);
            if !is_first { news.push((format!("Arrived at {}", place.name), place.tell)); }
        } else if was_here && metres > f64::from(place.radius) * 1.1 + 30.0 {
            // A little farther out than coming in, or a vehicle on the edge would arrive again and again.
            vehicle.inside.retain(|i| *i != place.id);
            news.push((format!("Left {}", place.name), place.tell));
        }
    }
    match vehicle.limit {
        Some(limit) if position.speed > limit => {
            vehicle.fast = vehicle.fast.saturating_add(1);
            // One high value alone is often a mistake of the satellites.
            if vehicle.fast == 2 { news.push((format!("Drove {}, the limit is {}", speed(app, position.speed), speed(app, limit)), true)); }
        }
        _ => vehicle.fast = 0,
    }
    news
}

/// Runs every hour. Older positions are deleted, because nobody should be followed for longer than needed.
pub fn forget_old(app: &App) -> Result<()> {
    let oldest = now_ms().saturating_sub(app.config.fleet.keep_days * DAY);
    app.db.write(|w| {
        let vehicles: Vec<Vehicle> = w.list(VEHICLES)?;
        let (mut positions, mut events) = (w.0.open_table(POSITIONS)?, w.0.open_table(EVENTS)?);
        for v in vehicles {
            positions.retain_in((v.id, 0)..(v.id, oldest), |_, _| false)?;
            events.retain_in((v.id, 0, 0)..(v.id, oldest, 0), |_, _| false)?;
        }
        Ok(())
    })?;
    app.apps.fleet.tiles.tidy();
    Ok(())
}

// ---- History ----

/// The positions from one moment to another. A vehicle that stood there before and after
/// also stood there at the edges, although its tracker was asleep.
fn history(r: &Reader, vehicle: &Vehicle, from: u64, to: u64) -> Result<Vec<Position>> {
    let (id, now) = (vehicle.id, now_ms());
    let table = r.0.open_table(POSITIONS)?;
    let read = |row: std::result::Result<(redb::AccessGuard<(u64, u64)>, redb::AccessGuard<&[u8]>), redb::StorageError>| -> Result<Option<Position>> {
        let (key, value) = row?;
        Ok(Position::unpack(key.value().1, value.value()))
    };
    let mut list = Vec::new();
    for row in table.range((id, from)..(id, to))? { list.extend(read(row)?); }
    let before = match table.range((id, 0)..(id, from))?.next_back() { Some(row) => read(row)?, None => None };
    let after = match table.range((id, to)..=(id, u64::MAX))?.next() { Some(row) => read(row)?, None => None };
    let near = |a: Position, b: Position| distance(a.place(), b.place()) <= NEAR;
    let is_now = (from..to).contains(&now);
    // Until now, as long as the tracker still says something.
    let still = is_now && vehicle.last.is_some_and(|l| l.speed < MOVING) && now.saturating_sub(vehicle.heard) < DAY;
    if let Some(before) = before {
        let next = list.first().copied().or(after).or(still.then_some(before));
        if next.is_some_and(|n| near(before, n)) { list.insert(0, Position { at: from, speed: 0.0, ..before }); }
    }
    if let Some(last) = list.last().copied() {
        if still && last.at < now { list.push(Position { at: now, speed: 0.0, ..last }); }
        if after.is_some_and(|a| near(last, a)) { list.push(Position { at: to, speed: 0.0, ..last }); }
    }
    Ok(list)
}

fn events(r: &Reader, id: u64, from: u64, to: u64) -> Result<Vec<Event>> {
    let table = r.0.open_table(EVENTS)?;
    let found = table.range((id, from, 0)..(id, to, 0))?;
    found.map(|row| Ok(serde_json::from_slice(row?.1.value())?)).collect()
}

#[derive(Debug, Clone, Default, Serialize)]
struct Totals {
    metres: f64,
    driving_ms: u64,
    trips: usize,
    fastest: f32,
}

fn totals<'a>(trips: impl Iterator<Item = &'a Trip>) -> Totals {
    trips.fold(Totals::default(), |t, trip| Totals {
        metres: t.metres + trip.metres, driving_ms: t.driving_ms + (trip.to - trip.from), trips: t.trips + 1, fastest: t.fastest.max(trip.fastest),
    })
}

struct DayView {
    positions: Vec<Position>,
    parts: Vec<Part>,
    events: Vec<Event>,
    totals: Totals,
}

fn day(app: &App, vehicle: &Vehicle, date: Date) -> Result<DayView> {
    let (from, to) = (date.start_ms(&app.config), date.plus_days(1).start_ms(&app.config));
    let (positions, events) = app.db.read(|r| Ok((history(r, vehicle, from, to)?, events(r, vehicle.id, from, to)?)))?;
    let parts = trips::parts(&positions);
    let totals = totals(parts.iter().filter_map(|p| match p { Part::Trip(t) => Some(t), Part::Stop(_) => None }));
    Ok(DayView { positions, parts, events, totals })
}

/// The name of the place that something is at, the nearest one if there are several.
fn place_name(places: &[Place], at: (f64, f64)) -> Option<&str> {
    let near = places.iter().map(|p| (distance((p.lat, p.lon), at), p)).filter(|(metres, p)| *metres <= f64::from(p.radius).max(NEAR));
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, p)| p.name.as_str())
}

fn spot(places: &[Place], at: (f64, f64)) -> String {
    place_name(places, at).map_or_else(|| format!("{:.5}, {:.5}", at.0, at.1), str::to_owned)
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Days {
    from: String,
    to: String,
}

impl Days {
    /// The last seven days if nothing is chosen.
    fn range(&self, today: Date) -> Result<(Date, Date)> {
        let read = |text: &str, label: &str, other: Date| crate::input::date(text, label).map(|d| d.unwrap_or(other));
        let to = read(&self.to, "The last day", today)?;
        let from = read(&self.from, "The first day", to.minus_days(6))?;
        if from > to { return Err(AppError::invalid("The first day must be before the last day")); }
        if to.days_after(from) >= MOST_DAYS { return Err(AppError::invalid(format!("Choose at most {MOST_DAYS} days"))); }
        Ok((from, to))
    }
}

struct Report {
    places: Vec<Place>,
    vehicles: Vec<(Vehicle, Vec<Trip>, Totals)>,
}

fn report(app: &App, from: Date, to: Date) -> Result<Report> {
    let (from, to) = (from.start_ms(&app.config), to.plus_days(1).start_ms(&app.config));
    app.db.read(|r| {
        let vehicles = r.list::<Vehicle>(VEHICLES)?.into_iter().map(|v| {
            let parts = trips::parts(&history(r, &v, from, to)?);
            let trips: Vec<Trip> = parts.into_iter().filter_map(|p| match p { Part::Trip(t) => Some(t), Part::Stop(_) => None }).collect();
            let totals = totals(trips.iter());
            Ok((v, trips, totals))
        });
        Ok(Report { vehicles: vehicles.collect::<Result<_>>()?, places: r.list(PLACES)? })
    })
}

// ---- Vehicles ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct VehicleSettings {
    name: String,
    /// Empty makes a new secret number, for a phone.
    key: String,
    note: String,
    /// In km/h.
    limit: Option<f32>,
}

fn check_key(key: &str) -> Result<()> {
    let ok = (4..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b));
    if ok { Ok(()) } else { Err(AppError::invalid("The tracker number must be 4 to 64 letters and digits")) }
}

fn save_vehicle(app: &App, id: Option<u64>, settings: &VehicleSettings) -> Result<Vehicle> {
    let name = required(&settings.name, "Name", 60)?;
    let note = text(&settings.note, "Note", 500)?;
    let key = match settings.key.trim() { "" => random_token()?[..12].to_owned(), key => key.to_owned() };
    check_key(&key)?;
    if settings.limit.is_some_and(|l| !(10.0..=400.0).contains(&l)) { return Err(AppError::invalid("The speed limit is not possible")); }
    let vehicle = app.db.write(|w| {
        if let Some(other) = w.list::<Vehicle>(VEHICLES)?.into_iter().find(|v| v.key == key && Some(v.id) != id) {
            return Err(AppError::conflict(format!("{} already has this tracker number", other.name)));
        }
        let mut vehicle = match id {
            Some(id) => require(w.get::<Vehicle>(VEHICLES, id)?, "Vehicle")?,
            None => Vehicle {
                id: w.next_id(VEHICLES)?, name: String::new(), key: String::new(), note: String::new(), limit: None, share: None, heard: 0,
                last: None, ignition: None, battery: None, standing: None, inside: vec![], fast: 0, wrong_clock: false,
            },
        };
        // Leaving the number empty later keeps the one there is.
        if vehicle.key.is_empty() || !settings.key.trim().is_empty() { vehicle.key = key; }
        (vehicle.name, vehicle.note, vehicle.limit) = (name, note, settings.limit);
        w.put(VEHICLES, vehicle.id, &vehicle)?;
        Ok(vehicle)
    })?;
    app.apps.fleet.unknown.lock().unwrap().retain(|u| u.key != vehicle.key);
    Ok(vehicle)
}

fn remove_vehicle(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| {
        if !w.delete(VEHICLES, id)? { return Err(AppError::not_found("Vehicle")); }
        w.0.open_table(POSITIONS)?.retain_in((id, 0)..=(id, u64::MAX), |_, _| false)?;
        w.0.open_table(EVENTS)?.retain_in((id, 0, 0)..=(id, u64::MAX, u64::MAX), |_, _| false)?;
        Ok(())
    })
}

/// Makes a new link for so many hours. Zero ends the one there is.
fn share(app: &App, id: u64, hours: u64) -> Result<Option<String>> {
    if hours > 24 * 31 { return Err(AppError::invalid("Share a position for at most 31 days")); }
    let token = random_token()?;
    app.db.write(|w| {
        let mut vehicle: Vehicle = require(w.get(VEHICLES, id)?, "Vehicle")?;
        vehicle.share = (hours > 0).then(|| Share { token: token.clone(), until: now_ms() + hours * 60 * MINUTE });
        w.put(VEHICLES, id, &vehicle)?;
        Ok(vehicle.share.map(|s| s.token))
    })
}

// ---- Places ----

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceSettings {
    name: String,
    lat: f64,
    lon: f64,
    radius: u32,
    #[serde(default)]
    tell: bool,
}

fn save_place(app: &App, id: Option<u64>, settings: &PlaceSettings) -> Result<Place> {
    let name = required(&settings.name, "Name", 60)?;
    if !(settings.lat.abs() <= 85.0 && settings.lon.abs() <= 180.0) { return Err(AppError::invalid("This is not a place on the map")); }
    if !(50..=50_000).contains(&settings.radius) { return Err(AppError::invalid("The size must be 50 to 50,000 metres")); }
    app.db.write(|w| {
        let id = match id { Some(id) => require(w.get::<Place>(PLACES, id)?, "Place")?.id, None => w.next_id(PLACES)? };
        let place = Place { id, name, lat: settings.lat, lon: settings.lon, radius: settings.radius, tell: settings.tell };
        w.put(PLACES, id, &place)?;
        // Vehicles that are there already didn't just arrive.
        for mut vehicle in w.list::<Vehicle>(VEHICLES)? {
            let Some(last) = vehicle.last else { continue };
            vehicle.inside.retain(|i| *i != id);
            if distance(last.place(), (place.lat, place.lon)) <= f64::from(place.radius) { vehicle.inside.push(id); }
            w.put(VEHICLES, vehicle.id, &vehicle)?;
        }
        Ok(place)
    })
}

fn remove_place(app: &App, id: u64) -> Result<()> {
    app.db.write(|w| if w.delete(PLACES, id)? { Ok(()) } else { Err(AppError::not_found("Place")) })
}

// ---- API ----

fn vehicle_json(app: &App, user: &User, v: &Vehicle) -> Value {
    let (status, since) = match v.status(now_ms()) {
        Status::New => ("new", None),
        Status::Driving(_) => ("driving", None),
        Status::Standing(at) => ("standing", Some(at)),
        Status::Silent(at) => ("silent", Some(at)),
    };
    let places: Vec<Place> = app.db.read(|r| r.list(PLACES)).unwrap_or_default();
    let mut out = json!({
        "id": v.id, "name": v.name, "note": v.note, "limit": v.limit, "status": status, "since": since, "heard": v.heard, "last": v.last,
        "place": v.last.and_then(|l| place_name(&places, l.place()).map(str::to_owned)), "ignition": v.ignition, "battery": v.battery, "wrong_clock": v.wrong_clock,
    });
    // Whoever knows the number could send wrong positions.
    if user.role >= Role::Editor { out["key"] = json!(v.key); }
    out
}

async fn api_vehicles(State(app): State<App>, user: User) -> Result<Json<Value>> {
    let vehicles: Vec<Vehicle> = app.db.read(|r| r.list(VEHICLES))?;
    Ok(Json(vehicles.iter().map(|v| vehicle_json(&app, &user, v)).collect()))
}

async fn api_unknown(State(app): State<App>, user: User) -> Result<Json<Vec<Unknown>>> {
    user.need(Role::Editor)?;
    Ok(Json(app.apps.fleet.unknown.lock().unwrap().clone()))
}

async fn api_add_vehicle(State(app): State<App>, user: User, Json(body): Json<VehicleSettings>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(vehicle_json(&app, &user, &save_vehicle(&app, None, &body)?)))
}

async fn api_vehicle(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let vehicle = app.db.read(|r| require(r.get(VEHICLES, id)?, "Vehicle"))?;
    Ok(Json(vehicle_json(&app, &user, &vehicle)))
}

async fn api_save_vehicle(State(app): State<App>, user: User, Path(id): Path<u64>, Json(body): Json<VehicleSettings>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(vehicle_json(&app, &user, &save_vehicle(&app, Some(id), &body)?)))
}

async fn api_remove_vehicle(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_vehicle(&app, id)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ShareBody {
    hours: u64,
}

async fn api_share(State(app): State<App>, user: User, Path(id): Path<u64>, Json(body): Json<ShareBody>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    Ok(Json(json!({ "path": share(&app, id, body.hours)?.map(|t| format!("/follow/{t}")) })))
}

async fn api_day(State(app): State<App>, _: User, Path((id, date)): Path<(u64, String)>) -> Result<Json<Value>> {
    let date = Date::parse(&date).ok_or_else(|| AppError::invalid("The day must look like 2026-12-22"))?;
    work(move || {
        let vehicle: Vehicle = app.db.read(|r| require(r.get(VEHICLES, id)?, "Vehicle"))?;
        let day = day(&app, &vehicle, date)?;
        Ok(Json(json!({ "parts": day.parts, "events": day.events, "totals": day.totals, "positions": day.positions })))
    }).await
}

async fn api_trips(State(app): State<App>, _: User, Query(days): Query<Days>) -> Result<Json<Value>> {
    let (from, to) = days.range(Date::today(&app.config))?;
    work(move || {
        let report = report(&app, from, to)?;
        Ok(Json(report.vehicles.iter().map(|(v, trips, totals)| json!({ "id": v.id, "name": v.name, "trips": trips, "totals": totals })).collect()))
    }).await
}

async fn api_places(State(app): State<App>, _: User) -> Result<Json<Vec<Place>>> {
    Ok(Json(app.db.read(|r| r.list(PLACES))?))
}

async fn api_add_place(State(app): State<App>, user: User, Json(body): Json<PlaceSettings>) -> Result<Json<Place>> {
    user.need(Role::Editor)?;
    Ok(Json(save_place(&app, None, &body)?))
}

async fn api_save_place(State(app): State<App>, user: User, Path(id): Path<u64>, Json(body): Json<PlaceSettings>) -> Result<Json<Place>> {
    user.need(Role::Editor)?;
    Ok(Json(save_place(&app, Some(id), &body)?))
}

async fn api_remove_place(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    user.need(Role::Editor)?;
    remove_place(&app, id)?;
    Ok(Json(json!({ "ok": true })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/map/vehicles", get(api_vehicles).post(api_add_vehicle))
        .route("/api/map/vehicles/{id}", get(api_vehicle).put(api_save_vehicle).delete(api_remove_vehicle))
        .route("/api/map/vehicles/{id}/share", post(api_share))
        .route("/api/map/vehicles/{id}/days/{date}", get(api_day))
        .route("/api/map/unknown", get(api_unknown))
        .route("/api/map/trips", get(api_trips))
        .route("/api/map/places", get(api_places).post(api_add_place))
        .route("/api/map/places/{id}", put(api_save_place).delete(api_remove_place))
        .merge(listen::routes())
        .merge(tiles::routes())
        .merge(public::routes())
        .merge(places::routes())
        .merge(pages::routes())
}

//! Where one vehicle is, for people without an account. The secret in the address is their key.

use super::map::{buttons, View, HEIGHT, WIDTH};
use super::pages::{credit, markers, status_badge, Look};
use super::*;
use crate::clock::time;
use crate::ui::{bare, brand, PageResult};
use axum::response::Response;
use maud::{html, Markup};

fn shared(app: &App, token: &str) -> Result<Vehicle> {
    let (vehicles, now): (Vec<Vehicle>, _) = (app.db.read(|r| r.list(VEHICLES))?, now_ms());
    vehicles.into_iter().find(|v| v.shared(now).is_some_and(|s| s.token == token)).ok_or_else(|| AppError::not_found("This link has ended, so the vehicle was"))
}

async fn follow_page(State(app): State<App>, Path(token): Path<String>, Query(look): Query<Look>) -> PageResult<Markup> {
    let (vehicle, now) = (shared(&app, &token)?, now_ms());
    let here = format!("/follow/{token}");
    let near = |v: View| format!("{here}?{}", v.query());
    let view = look.view().or_else(|| vehicle.last.map(|l| View { lat: l.lat, lon: l.lon, zoom: 14 }));
    Ok(bare(&app, &vehicle.name, Some(30), html! { div class="follow" {
        (brand(&app))
        h1 { (vehicle.name) }
        p class="row lead-in" { (status_badge(&app, &vehicle, now)) @if let Some(last) = &vehicle.last { span class="muted" { "Position from " (time(&app.config, last.at)) } } }
        @match view {
            Some(view) => {
                div class="map" {
                    (view.picture(&format!("{here}/tiles"), (WIDTH, HEIGHT), "Map of the vehicle", markers(&view, &[&vehicle], now, |_| None, near)))
                    (buttons(view, near, look.view().is_some().then_some(here.as_str())))
                }
                (credit(&app))
            }
            None => { p class="card" { "This vehicle hasn't sent a position yet." } }
        }
        @if let Some(share) = vehicle.shared(now) { p class="muted small" { "This page updates by itself. The link works until " (time(&app.config, share.until)) "." } }
    } }))
}

async fn tile(State(app): State<App>, Path((token, zoom, x, y)): Path<(String, u8, u32, u32)>) -> Result<Response> {
    shared(&app, &token)?;
    tiles::picture(&app, (zoom, x, y)).await
}

pub fn routes() -> Router<App> {
    Router::new().route("/follow/{token}", get(follow_page)).route("/follow/{token}/tiles/{zoom}/{x}/{y}", get(tile))
}

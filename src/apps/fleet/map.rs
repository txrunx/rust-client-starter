//! A map as one SVG picture: tiles, lines and markers. Moving it is done with links.

use maud::{html, Markup};
use std::f64::consts::PI;

pub const ZOOMS: std::ops::RangeInclusive<u8> = 2..=18;
const TILE: f64 = 256.0;
/// The picture is wider than most screens. The page shows its middle, without shrinking it.
pub const WIDTH: f64 = 1120.0;
pub const HEIGHT: f64 = 440.0;
/// What should be seen, also on narrow screens, has to fit in here.
const SAFE: (f64, f64) = (560.0, 330.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub lat: f64,
    pub lon: f64,
    pub zoom: u8,
}

/// Where a place is on a flat world of `256 * 2^zoom` pixels.
fn flat(lat: f64, lon: f64, zoom: u8) -> (f64, f64) {
    let size = TILE * f64::from(1u32 << zoom);
    let lat = lat.clamp(-85.0, 85.0).to_radians();
    ((lon + 180.0) / 360.0 * size, (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / PI) / 2.0 * size)
}

fn round(x: f64, y: f64, zoom: u8) -> (f64, f64) {
    let size = TILE * f64::from(1u32 << zoom);
    let lat = (PI * (1.0 - 2.0 * y / size)).sinh().atan().to_degrees();
    (lat.clamp(-85.0, 85.0), (x / size * 360.0 - 180.0 + 540.0).rem_euclid(360.0) - 180.0)
}

impl View {
    /// Shows all places, as near as possible.
    pub fn around(places: &[(f64, f64)]) -> Self {
        let Some(first) = places.first() else { return Self { lat: 30.0, lon: 10.0, zoom: 2 } };
        let (mut low, mut high) = (*first, *first);
        for p in places {
            low = (low.0.min(p.0), low.1.min(p.1));
            high = (high.0.max(p.0), high.1.max(p.1));
        }
        let fits = |zoom: &u8| {
            let ((left, bottom), (right, top)) = (flat(low.0, low.1, *zoom), flat(high.0, high.1, *zoom));
            right - left <= SAFE.0 && bottom - top <= SAFE.1
        };
        // One place alone is shown with the streets around it.
        let zoom = (2..=16).rev().find(fits).unwrap_or(2);
        let ((left, bottom), (right, top)) = (flat(low.0, low.1, zoom), flat(high.0, high.1, zoom));
        let (lat, lon) = round((left + right) / 2.0, (top + bottom) / 2.0, zoom);
        Self { lat, lon, zoom }
    }

    /// The view after moving by so many pixels.
    pub fn moved(self, right: f64, down: f64) -> Self {
        let (x, y) = flat(self.lat, self.lon, self.zoom);
        let (lat, lon) = round(x + right, y + down, self.zoom);
        Self { lat, lon, ..self }
    }

    pub fn zoomed(self, zoom: u8) -> Self {
        Self { zoom: zoom.clamp(*ZOOMS.start(), *ZOOMS.end()), ..self }
    }

    /// Pixels in this picture.
    pub fn at(&self, lat: f64, lon: f64, size: (f64, f64)) -> (f64, f64) {
        let ((x, y), (cx, cy)) = (flat(lat, lon, self.zoom), flat(self.lat, self.lon, self.zoom));
        (x - cx + size.0 / 2.0, y - cy + size.1 / 2.0)
    }

    pub fn metres_per_pixel(&self) -> f64 {
        40_075_016.7 * self.lat.to_radians().cos() / (TILE * f64::from(1u32 << self.zoom))
    }

    pub fn query(&self) -> String {
        format!("lat={:.5}&lon={:.5}&zoom={}", self.lat, self.lon, self.zoom)
    }

    /// The pieces that are seen: column, row, and where they begin in this picture.
    fn seen(&self, size: (f64, f64)) -> Vec<(i64, i64, f64, f64)> {
        let (cx, cy) = flat(self.lat, self.lon, self.zoom);
        let (left, top) = (cx - size.0 / 2.0, cy - size.1 / 2.0);
        let count = 1i64 << self.zoom;
        let range = |from: f64, length: f64| (from / TILE).floor() as i64..=((from + length) / TILE).floor() as i64;
        // The world goes on to the left and right, but not above and below.
        range(top, size.1).filter(|y| (0..count).contains(y))
            .flat_map(|y| range(left, size.0).map(move |x| (x.rem_euclid(count), y, x as f64 * TILE - left, y as f64 * TILE - top))).collect()
    }

    /// The place at so many pixels from the corner of a piece.
    pub fn on_tile(&self, column: u32, row: u32, x: f64, y: f64) -> (f64, f64) {
        round(f64::from(column) * TILE + x, f64::from(row) * TILE + y, self.zoom)
    }

    fn svg(size: (f64, f64), label: &str, pieces: Markup, content: Markup) -> Markup {
        html! { svg class="map-picture" viewBox={ "0 0 " (size.0) " " (size.1) } width=(size.0) height=(size.1) preserveAspectRatio="xMidYMid slice" role="group" aria-label=(label) {
            g class="map-tiles" { (pieces) }
            (content)
        } }
    }

    /// The picture. `tiles` is the address before `/zoom/x/y`, and `content` is drawn on top.
    pub fn picture(&self, tiles: &str, size: (f64, f64), label: &str, content: Markup) -> Markup {
        // A little larger than they are, or thin lines show between them.
        Self::svg(size, label, html! { @for (column, row, x, y) in self.seen(size) {
            image href={ (tiles) "/" (self.zoom) "/" (column) "/" (row) } x=(format!("{x:.1}")) y=(format!("{y:.1}")) width="256.5" height="256.5" {}
        } }, content)
    }

    /// Like `picture`, but each piece is a button that sends where it was clicked.
    pub fn pieces(&self, tiles: &str, size: (f64, f64), label: &str, content: Markup) -> Markup {
        Self::svg(size, label, html! { @for (column, row, x, y) in self.seen(size) {
            foreignObject x=(format!("{x:.1}")) y=(format!("{y:.1}")) width="256.5" height="256.5" {
                input type="image" class="piece" name={ "piece_" (column) "_" (row) } src={ (tiles) "/" (self.zoom) "/" (column) "/" (row) } alt="Part of the map" formnovalidate tabindex="-1";
            }
        } }, html! { g class="untouched" { (content) } })
    }

    /// A line through places, without points that can't be told apart.
    pub fn line(&self, places: impl Iterator<Item = (f64, f64)>, size: (f64, f64)) -> String {
        let mut path = String::new();
        let mut last = (f64::MAX, f64::MAX);
        for (lat, lon) in places {
            let (x, y) = self.at(lat, lon, size);
            if (x - last.0).abs() < 1.5 && (y - last.1).abs() < 1.5 { continue }
            path += &format!("{}{x:.1},{y:.1}", if path.is_empty() { 'M' } else { 'L' });
            last = (x, y);
        }
        path
    }
}

/// Buttons on the map. `link` makes an address for a view.
pub fn buttons(view: View, link: impl Fn(View) -> String, all: Option<&str>) -> Markup {
    let step = 200.0;
    html! { nav class="map-buttons" aria-label="Move the map" {
        a href=(link(view.zoomed(view.zoom + 1))) aria-label="Closer" { "+" }
        a href=(link(view.zoomed(view.zoom - 1))) aria-label="Farther" { "−" }
        a href=(link(view.moved(0.0, -step))) aria-label="North" { "↑" }
        a href=(link(view.moved(0.0, step))) aria-label="South" { "↓" }
        a href=(link(view.moved(-step, 0.0))) aria-label="West" { "←" }
        a href=(link(view.moved(step, 0.0))) aria-label="East" { "→" }
        @if let Some(all) = all { a class="word" href=(all) { "Show all" } }
    } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_where_the_tiles_have_them() {
        // The tile with the Brandenburg Gate at zoom 16.
        let (x, y) = flat(52.5163, 13.3777, 16);
        assert_eq!(((x / TILE).floor(), (y / TILE).floor()), (35_203.0, 21_493.0));
    }

    #[test]
    fn moving_there_and_back_ends_at_the_same_place() {
        let view = View { lat: 52.5, lon: 13.4, zoom: 12 };
        let back = view.moved(300.0, -120.0).moved(-300.0, 120.0);
        assert!((back.lat - view.lat).abs() + (back.lon - view.lon).abs() < 1e-9);
    }

    #[test]
    fn all_places_fit_into_the_middle() {
        let places = [(52.5, 13.4), (48.1, 11.5), (53.5, 10.0)];
        let view = View::around(&places);
        assert!(places.iter().all(|p| { let (x, y) = view.at(p.0, p.1, (WIDTH, HEIGHT)); (280.0..=840.0).contains(&x) && (0.0..=HEIGHT).contains(&y) }));
    }

    #[test]
    fn the_map_stops_at_the_nearest_zoom() {
        assert_eq!(View { lat: 0.0, lon: 0.0, zoom: 18 }.zoomed(19).zoom, 18);
    }
}

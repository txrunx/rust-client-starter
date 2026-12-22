//! Finds out from positions where a vehicle stopped and which trips it made.

use super::Position;
use serde::Serialize;

/// Standing means staying within this distance, in metres. Satellite positions wander, even when parked.
pub const NEAR: f64 = 120.0;
const SHORTEST_STOP: u64 = 5 * 60_000;
/// Trackers often sleep while parked. A long silence without getting far is a stop too.
const SILENCE: u64 = 10 * 60_000;
const SHORTEST_TRIP: f64 = 200.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stop {
    pub from: u64,
    pub to: u64,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trip {
    pub from: u64,
    pub to: u64,
    pub metres: f64,
    /// In km/h.
    pub fastest: f32,
    pub start: (f64, f64),
    pub end: (f64, f64),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Part {
    Stop(Stop),
    Trip(Trip),
}

/// Metres between two places, straight over the ground.
pub fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (lat1, lat2) = (a.0.to_radians(), b.0.to_radians());
    let (dlat, dlon) = ((lat2 - lat1) / 2.0, (b.1 - a.1).to_radians() / 2.0);
    let h = dlat.sin().powi(2) + lat1.cos() * lat2.cos() * dlon.sin().powi(2);
    12_742_000.0 * h.sqrt().min(1.0).asin()
}

/// `positions` are in the order of time.
pub fn parts(positions: &[Position]) -> Vec<Part> {
    // Stops as first and last position, and the time the stop ended.
    let mut stops: Vec<(usize, usize, u64)> = Vec::new();
    let mut i = 0;
    while i < positions.len() {
        let here = &positions[i];
        let mut last = i;
        while positions.get(last + 1).is_some_and(|p| distance(here.place(), p.place()) <= NEAR) { last += 1; }
        let mut end = positions[last].at;
        if let Some(next) = positions.get(last + 1) {
            let (silence, metres) = (next.at - end, distance(positions[last].place(), next.place()));
            // Slower than walking.
            if silence >= SILENCE && metres / (silence as f64 / 3_600_000.0) < 5_000.0 { end = next.at; }
        }
        if end - here.at >= SHORTEST_STOP {
            stops.push((i, last, end));
            i = last + 1;
        } else {
            i += 1;
        }
    }
    let mut out: Vec<Part> = Vec::new();
    let mut from = 0;
    let ends = stops.iter().map(|s| (s.0, Some(s))).chain([(positions.len().saturating_sub(1), None)]);
    for (to, stop) in ends {
        if let Some(trip) = trip(positions.get(from..=to).unwrap_or(&[]), matches!(out.last(), Some(Part::Stop(_))).then(|| out_end(&out))) { out.push(Part::Trip(trip)); }
        let Some((first, last, end)) = stop else { break };
        match out.last_mut() {
            // Moved a little on the same yard: still the same stop.
            Some(Part::Stop(before)) => before.to = *end,
            _ => out.push(Part::Stop(Stop { from: positions[*first].at, to: *end, lat: positions[*first].lat, lon: positions[*first].lon })),
        }
        from = *last;
    }
    out
}

fn out_end(parts: &[Part]) -> u64 {
    match parts.last() { Some(Part::Stop(s)) => s.to, Some(Part::Trip(t)) => t.to, None => 0 }
}

/// Starts when the stop before it ended.
fn trip(positions: &[Position], after: Option<u64>) -> Option<Trip> {
    let (first, last) = (positions.first()?, positions.last()?);
    let metres = positions.windows(2).map(|p| distance(p[0].place(), p[1].place())).sum();
    if metres < SHORTEST_TRIP { return None }
    Some(Trip {
        from: after.unwrap_or(first.at).min(last.at), to: last.at, metres,
        fastest: positions.iter().map(|p| p.speed).fold(0.0, f32::max), start: first.place(), end: last.place(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (minute, kilometres to the north)
    fn drive(points: &[(u64, f64)]) -> Vec<Part> {
        parts(&points.iter().map(|(minute, km)| Position { at: minute * 60_000, lat: 50.0 + km / 111.195, lon: 10.0, speed: 50.0, course: 0 }).collect::<Vec<_>>())
    }

    /// "stop 0-10, trip 10-14 4.0"
    fn told(points: &[(u64, f64)]) -> String {
        drive(points).iter().map(|p| match p {
            Part::Stop(s) => format!("stop {}-{}", s.from / 60_000, s.to / 60_000),
            Part::Trip(t) => format!("trip {}-{} {:.1}", t.from / 60_000, t.to / 60_000, t.metres / 1000.0),
        }).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn a_stop_ends_one_trip_and_begins_the_next() {
        let points = [(0, 0.0), (6, 0.0), (7, 1.0), (8, 2.0), (9, 3.0), (12, 3.05), (15, 3.0), (16, 2.0), (17, 1.0)];
        assert_eq!(told(&points), "stop 0-6, trip 6-9 3.0, stop 9-15, trip 15-17 2.0");
    }

    #[test]
    fn a_red_light_is_not_a_stop() {
        assert_eq!(told(&[(0, 0.0), (1, 1.0), (3, 1.0), (4, 2.0)]), "trip 0-4 2.0");
    }

    #[test]
    fn a_tracker_that_sleeps_while_parked_has_stopped() {
        assert_eq!(told(&[(0, 0.0), (1, 1.0), (2, 2.0), (120, 2.5), (121, 3.5)]), "trip 0-2 2.0, stop 2-120, trip 120-121 1.5");
    }

    #[test]
    fn moving_on_the_yard_is_no_trip() {
        assert_eq!(told(&[(0, 0.0), (10, 0.0), (11, 0.15), (30, 0.15)]), "stop 0-30");
    }

    #[test]
    fn distances_are_right() {
        // Berlin to Munich, about 504 km in a straight line.
        assert_eq!((distance((52.52, 13.405), (48.1372, 11.5755)) / 1000.0).round(), 504.0);
    }

    #[test]
    fn nothing_makes_no_trips() {
        assert_eq!(parts(&[]), []);
    }
}

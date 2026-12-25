//! Follows people, cars and animals from picture to picture. One visit is one event, however many pictures show it.

use super::scene::Place;

/// Something the program recognised on one picture.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen { pub kind: usize, pub sure: f32, pub at: Place, /** Whether the picture changes there. */ pub moves: bool }

/// Pictures that have to show it before it counts.
const LOOKS: u32 = 3;
/// Seconds without a sign before it is gone.
const GONE: f64 = 4.0;
/// Seconds without a step before it only stands there.
const STILL: f64 = 12.0;

#[derive(Debug, Clone)]
pub struct Visitor {
    pub number: u64,
    pub kind: usize,
    pub sure: f32,
    pub at: Place,
    pub since: f64,
    pub last: f64,
    looks: u32,
    first_at: Place,
    /// Where it was when it last took a step, and when.
    stood: (Place, f64),
    /// The last leap to a place that it didn't touch before. It can be a second car beside the first one.
    leap: (f32, f32),
    has_moved: bool,
    pub is_event: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step { Comes(u64), Goes(u64) }

#[derive(Default)]
pub struct Follow { pub all: Vec<Visitor>, next: u64 }

fn middle(a: &Place) -> (f32, f32) { ((a[0] + a[2]) / 2.0, (a[1] + a[3]) / 2.0) }
fn size(a: &Place) -> f32 { (a[2] - a[0]).max(a[3] - a[1]).max(0.01) }
pub fn overlap(a: &Place, b: &Place) -> f32 {
    let both = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let area = |r: &Place| (r[2] - r[0]) * (r[3] - r[1]);
    both / (area(a) + area(b) - both).max(1e-9)
}
/// How far something went, measured in its own size. Coming closer counts, too.
fn way(a: &Place, b: &Place) -> f32 {
    let ((ax, ay), (bx, by)) = (middle(a), middle(b));
    let s = size(a).min(size(b));
    ((ax - bx).hypot(ay - by) / s).max((size(a) - size(b)).abs() / s)
}
/// Cars, buses and trucks are often mixed up, and so are dogs and cats.
pub fn alike(a: usize, b: usize) -> bool { a == b || [[2, 5, 7].as_slice(), &[15, 16]].iter().any(|g| g.contains(&a) && g.contains(&b)) }

impl Follow {
    /// `counts` says whether a visitor is wanted: the right kind, sure enough, and in the right place.
    pub fn see(&mut self, now: f64, seen: &[Seen], counts: impl Fn(&Visitor) -> bool) -> Vec<Step> {
        let mut pairs: Vec<(f32, usize, usize)> = vec![];
        for (i, v) in self.all.iter().enumerate() { for (j, s) in seen.iter().enumerate() {
            if !alike(v.kind, s.kind) { continue }
            let near = way(&v.at, &s.at);
            // The longer nobody looked, the further it can be.
            if overlap(&v.at, &s.at) > 0.1 || near < 0.6 + (now - v.last) as f32 * 0.8 { pairs.push((near, i, j)); }
        } }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut old, mut new) = (vec![false; self.all.len()], vec![false; seen.len()]);
        for (_, i, j) in pairs {
            if old[i] || new[j] { continue }
            (old[i], new[j]) = (true, true);
            let (v, s) = (&mut self.all[i], &seen[j]);
            if overlap(&v.at, &s.at) <= 0.05 {
                let ((ax, ay), (bx, by)) = (middle(&v.at), middle(&s.at));
                let leap = (bx - ax, by - ay);
                // Something fast leaps on in the same direction.
                if leap.0 * v.leap.0 + leap.1 * v.leap.1 <= 0.0 { v.first_at = s.at; }
                v.leap = leap;
            }
            v.at = s.at; v.last = now; v.looks += 1;
            if s.sure > v.sure { v.sure = s.sure; v.kind = s.kind; }
            if way(&v.stood.0, &v.at) > 0.25 { v.stood = (v.at, now); }
            // The frame around a parked car flickers. Who really moves is soon somewhere else.
            v.has_moved |= s.moves && overlap(&v.first_at, &v.at) < 0.35;
        }
        for (s, _) in seen.iter().zip(&new).filter(|(_, n)| !**n) {
            self.next += 1;
            self.all.push(Visitor { number: self.next, kind: s.kind, sure: s.sure, at: s.at, since: now, last: now, looks: 1, first_at: s.at, stood: (s.at, now), leap: (0.0, 0.0), has_moved: false, is_event: false });
        }
        let mut steps = vec![];
        for v in &mut self.all {
            let is_there = now - v.last < GONE && now - v.stood.1 < STILL;
            if !v.is_event && is_there && v.last == now && v.looks >= LOOKS && v.has_moved && counts(v) { v.is_event = true; steps.push(Step::Comes(v.number)); }
            if v.is_event && !is_there { v.is_event = false; v.has_moved = false; v.first_at = v.at; v.looks = 0; steps.push(Step::Goes(v.number)); }
        }
        // What stands still is remembered for a while, so that it isn't new each time somebody walks past.
        self.all.retain(|v| now - v.last < if now - v.stood.1 > STILL { 600.0 } else { GONE });
        steps
    }

    /// Whether somebody is there who should be watched.
    pub fn is_busy(&self) -> bool { self.all.iter().any(|v| v.is_event) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSON: usize = 0;
    const CAR: usize = 2;

    fn seen(kind: usize, x: f32) -> Seen { Seen { kind, sure: 0.8, at: [x, 0.4, x + 0.05, 0.6], moves: true } }
    fn all(_: &Visitor) -> bool { true }
    /// Something goes from left to right, twice a second.
    fn walk(f: &mut Follow, kind: usize, pictures: u32) -> Vec<Step> { (0..pictures).flat_map(|n| f.see(f64::from(n) * 0.5, &[seen(kind, 0.1 + n as f32 * 0.04)], all)).collect() }

    #[test]
    fn somebody_who_walks_past_is_one_event() { assert_eq!(walk(&mut Follow::default(), PERSON, 20), [Step::Comes(1)]); }

    #[test]
    fn one_picture_is_not_enough() { assert_eq!(walk(&mut Follow::default(), PERSON, 2), []); }

    #[test]
    fn an_event_ends_when_nobody_is_there() {
        let mut f = Follow::default();
        walk(&mut f, PERSON, 10);
        assert_eq!(f.see(9.0, &[], all), [Step::Goes(1)]);
    }

    #[test]
    fn a_short_gap_doesnt_end_an_event() {
        let mut f = Follow::default();
        walk(&mut f, PERSON, 10);
        assert_eq!(f.see(6.5, &[], all), []);
    }

    #[test]
    fn a_parked_car_is_no_event() { let mut f = Follow::default(); assert!((0..40).all(|n| f.see(f64::from(n), &[seen(CAR, 0.5)], all).is_empty())); }

    #[test]
    fn parked_cars_side_by_side_are_no_event() {
        let mut f = Follow::default();
        // Now one is recognised, and now the other.
        assert!((0..40).all(|n| f.see(f64::from(n) * 0.5, &[seen(CAR, 0.5 + f32::from(n % 2 == 0) * 0.06)], all).is_empty()));
    }

    #[test]
    fn what_shakes_without_a_change_in_the_picture_is_no_event() {
        let mut f = Follow::default();
        assert!((0..40).all(|n| f.see(f64::from(n) * 0.5, &[Seen { moves: false, ..seen(CAR, 0.5 + n as f32 * 0.01) }], all).is_empty()));
    }

    #[test]
    fn a_flickering_frame_is_no_event() {
        let mut f = Follow::default();
        // Every second time, half of the car is hidden.
        assert!((0..40).all(|n| { let mut s = seen(CAR, 0.5); if n % 2 == 0 { s.at[3] = 0.5; } f.see(f64::from(n) * 0.5, &[s], all).is_empty() }));
    }

    #[test]
    fn something_fast_is_an_event() { let mut f = Follow::default(); assert!((0..6).any(|n| !f.see(f64::from(n) * 0.5, &[seen(CAR, 0.1 + n as f32 * 0.12)], all).is_empty())); }

    #[test]
    fn a_car_that_parks_ends_its_event() {
        let mut f = Follow::default();
        walk(&mut f, CAR, 10);
        let steps: Vec<_> = (0..20).flat_map(|n| f.see(5.0 + f64::from(n), &[seen(CAR, 0.46)], all)).collect();
        assert_eq!(steps, [Step::Goes(1)]);
    }

    #[test]
    fn a_parked_car_that_leaves_is_an_event() {
        let mut f = Follow::default();
        for n in 0..30 { f.see(f64::from(n), &[seen(CAR, 0.1)], all); }
        let steps: Vec<_> = (0..10).flat_map(|n| f.see(30.0 + f64::from(n) * 0.5, &[seen(CAR, 0.1 + n as f32 * 0.04)], all)).collect();
        assert_eq!(steps, [Step::Comes(1)]);
    }

    #[test]
    fn two_people_are_two_events() {
        let mut f = Follow::default();
        let steps: Vec<_> = (0..10).flat_map(|n| { let x = n as f32 * 0.04; f.see(f64::from(n) * 0.5, &[seen(PERSON, 0.1 + x), seen(PERSON, 0.9 - x)], all) }).collect();
        assert_eq!(steps.len(), 2);
    }

    #[test]
    fn a_car_and_a_person_arent_mixed_up() {
        let mut f = Follow::default();
        f.see(0.0, &[seen(CAR, 0.1)], all);
        f.see(0.5, &[seen(PERSON, 0.1)], all);
        assert_eq!(f.all.len(), 2);
    }

    #[test]
    fn what_isnt_wanted_is_no_event() { let mut f = Follow::default(); assert!((0..20).all(|n| f.see(f64::from(n) * 0.5, &[seen(PERSON, 0.1 + n as f32 * 0.04)], |v| v.kind == CAR).is_empty())); }

    #[test]
    fn somebody_counts_once_they_are_in_the_area() {
        let mut f = Follow::default();
        let first = (0..20).find(|n| !f.see(f64::from(*n) * 0.5, &[seen(PERSON, 0.1 + *n as f32 * 0.04)], |v| v.at[0] > 0.5).is_empty());
        assert_eq!(first, Some(11));
    }
}

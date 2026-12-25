//! Looks at a part from any side: as a picture with light and shadow, and as lines for a drawing.

use super::shape::{cross, dot, facing, Point, Solid};
use image::{Rgba, RgbaImage};
use std::collections::HashMap;

/// Where someone looks from.
#[derive(Clone, Copy)]
pub struct Eye { right: Point, up: Point, out: Point }

impl Eye {
    /// Turned around the part and tilted, in degrees. 0 and 0 is the front, 90 more is the right side, a tilt of 90 is from above.
    pub fn new(turn: f64, tilt: f64) -> Self {
        let ((s, c), (up, flat)) = (turn.to_radians().sin_cos(), tilt.to_radians().sin_cos());
        let (right, out) = ([c, s, 0.0], [s * flat, -c * flat, up]);
        Self { right, up: cross(out, right), out }
    }
    /// To the right, up, and towards the person who looks.
    pub fn see(&self, p: Point) -> Point { [dot(p, self.right), dot(p, self.up), dot(p, self.out)] }
}

/// Two sides that meet flatter than this belong to the same round surface.
const SMOOTH: f64 = 0.94;

struct Edge { a: u32, b: u32, first: Point, second: Point }

fn edges(solid: &Solid, faces: &[(Point, f64)]) -> Vec<Edge> {
    let mut open: HashMap<(u32, u32), Point> = HashMap::with_capacity(solid.sides.len() * 2);
    let mut out = Vec::new();
    for (side, (n, _)) in solid.sides.iter().zip(faces) {
        for k in 0..3 {
            let (a, b) = (side[k], side[(k + 1) % 3]);
            if let Some(first) = open.remove(&(b, a)) { out.push(Edge { a, b, first, second: *n }); } else { open.insert((a, b), *n); }
        }
    }
    out
}

/// How near the part is at every point of a picture.
struct Depth { wide: usize, tall: usize, near: Vec<f64> }

impl Depth {
    fn new(wide: usize, tall: usize) -> Self { Self { wide, tall, near: vec![f64::MIN; wide * tall] } }

    /// Goes over all points in a triangle that are nearer than what is there.
    fn fill(&mut self, t: [Point; 3], mut hit: impl FnMut(usize, [f64; 3])) {
        let area = (t[1][0] - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]);
        if area.abs() < 1e-9 { return }
        let range = |k: usize, most: usize| {
            let (low, high) = (t.iter().map(|p| p[k]).fold(f64::MAX, f64::min), t.iter().map(|p| p[k]).fold(f64::MIN, f64::max));
            ((low - 0.5).ceil().max(0.0) as usize, ((high - 0.5).floor().min(most as f64 - 1.0) + 1.0).max(0.0) as usize)
        };
        let ((x0, x1), (y0, y1)) = (range(0, self.wide), range(1, self.tall));
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
                let b = ((px - t[0][0]) * (t[2][1] - t[0][1]) - (t[2][0] - t[0][0]) * (py - t[0][1])) / area;
                let c = ((t[1][0] - t[0][0]) * (py - t[0][1]) - (px - t[0][0]) * (t[1][1] - t[0][1])) / area;
                let a = 1.0 - b - c;
                if a < -1e-9 || b < -1e-9 || c < -1e-9 { continue }
                let (d, at) = (a * t[0][2] + b * t[1][2] + c * t[2][2], y * self.wide + x);
                if d > self.near[at] { self.near[at] = d; hit(at, [a, b, c]); }
            }
        }
    }

    /// Is something at this place and depth in sight? One point next to it is enough, because edges end there.
    fn sees(&self, p: Point, slack: f64) -> bool {
        let (x, y) = (p[0].floor() as i64, p[1].floor() as i64);
        (-1..=1).any(|dy| (-1..=1).any(|dx| {
            let (x, y) = (x + dx, y + dy);
            x < 0 || y < 0 || x >= self.wide as i64 || y >= self.tall as i64 || self.near[y as usize * self.wide + x as usize] <= p[2] + slack
        }))
    }
}

/// Fits the part into a picture: how much larger, and what to add to the right and down.
fn fit(seen: &[Point], used: &[[u32; 3]], wide: f64, tall: f64, border: f64) -> (f64, f64, f64) {
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in used.iter().flatten().map(|n| seen[*n as usize]) { for k in 0..2 { low[k] = low[k].min(p[k]); high[k] = high[k].max(p[k]); } }
    let by = ((wide - 2.0 * border) / (high[0] - low[0]).max(1e-6)).min((tall - 2.0 * border) / (high[1] - low[1]).max(1e-6));
    (by, wide / 2.0 - by * (low[0] + high[0]) / 2.0, tall / 2.0 + by * (low[1] + high[1]) / 2.0)
}

/// A picture of the part on a clear ground, so that it fits bright and dark pages.
pub fn picture(solid: &Solid, eye: Eye, wide: u32, tall: u32, color: [u8; 3]) -> RgbaImage {
    // Drawn twice as large, for soft edges.
    let (w, h) = (wide as usize * 2, tall as usize * 2);
    let seen: Vec<Point> = solid.points.iter().map(|p| eye.see(*p)).collect();
    let (by, right, down) = fit(&seen, &solid.sides, w as f64, h as f64, w.min(h) as f64 * 0.06);
    let at: Vec<Point> = seen.iter().map(|p| [p[0] * by + right, down - p[1] * by, p[2] * by]).collect();
    let faces: Vec<(Point, f64)> = solid.sides.iter().map(|s| facing(&solid.points, s)).collect();
    let mut around: Vec<Vec<u32>> = vec![vec![]; solid.points.len()];
    for (n, s) in solid.sides.iter().enumerate() { for p in s { around[*p as usize].push(n as u32); } }
    let mut depth = Depth::new(w, h);
    let mut light = vec![0.0_f64; w * h];
    let lamp = { let v = [-0.45, 0.7, 0.9]; let l = dot(v, v).sqrt(); v.map(|x: f64| x / l) };
    let bright = |n: Point| { let n = eye.see(n); 0.38 + 0.5 * dot(n, lamp).max(0.0) + 0.17 * n[2].max(0.0) };
    for (n, side) in solid.sides.iter().enumerate() {
        let (own, _) = faces[n];
        if dot(own, eye.out) <= 0.0 { continue }
        // Round surfaces look round when each corner takes the middle of the directions around it.
        let corners = side.map(|p| {
            let mut sum = [0.0; 3];
            for f in &around[p as usize] { let (o, area) = faces[*f as usize]; if dot(o, own) > SMOOTH { for k in 0..3 { sum[k] += o[k] * area; } } }
            let long = dot(sum, sum).sqrt();
            bright(if long > 0.0 { sum.map(|v| v / long) } else { own })
        });
        depth.fill(side.map(|p| at[p as usize]), |to, [a, b, c]| light[to] = a * corners[0] + b * corners[1] + c * corners[2]);
    }
    let mut dark = vec![false; w * h];
    let slack = w.max(h) as f64 * 0.004;
    for e in edges(solid, &faces) {
        let (one, two) = (dot(e.first, eye.out) > 1e-6, dot(e.second, eye.out) > 1e-6);
        if !(one || two) || (one == two && dot(e.first, e.second) > SMOOTH) { continue }
        let (a, b) = (at[e.a as usize], at[e.b as usize]);
        let steps = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs())).ceil().clamp(1.0, 20_000.0) as usize;
        for n in 0..=steps {
            let t = n as f64 / steps as f64;
            let p: Point = [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
            if !depth.sees(p, slack) { continue }
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (x, y) = (p[0] as i64 + dx, p[1] as i64 + dy);
                if x >= 0 && y >= 0 && x < w as i64 && y < h as i64 { dark[y as usize * w + x as usize] = true; }
            }
        }
    }
    RgbaImage::from_fn(wide, tall, |x, y| {
        let mut sum = [0.0; 4];
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let n = (y as usize * 2 + dy) * w + x as usize * 2 + dx;
            let by = if dark[n] { 0.25 } else if depth.near[n] > f64::MIN { light[n] } else { continue };
            for k in 0..3 { sum[k] += (f64::from(color[k]) * by).min(255.0); }
            sum[3] += 1.0;
        }
        if sum[3] == 0.0 { return Rgba([0; 4]) }
        Rgba([(sum[0] / sum[3]) as u8, (sum[1] / sum[3]) as u8, (sum[2] / sum[3]) as u8, (sum[3] * 63.75) as u8])
    })
}

/// Lines from one place to another, in millimetres to the right and up.
#[derive(Default)]
pub struct Lines { pub seen: Vec<[f64; 4]>, pub hidden: Vec<[f64; 4]> }

pub fn lines(solid: &Solid, eye: Eye) -> Lines {
    const SIDE: f64 = 1000.0;
    let seen: Vec<Point> = solid.points.iter().map(|p| eye.see(*p)).collect();
    let (by, right, down) = fit(&seen, &solid.sides, SIDE, SIDE, 4.0);
    let at: Vec<Point> = seen.iter().map(|p| [p[0] * by + right, down - p[1] * by, p[2] * by]).collect();
    let faces: Vec<(Point, f64)> = solid.sides.iter().map(|s| facing(&solid.points, s)).collect();
    let mut depth = Depth::new(SIDE as usize, SIDE as usize);
    for (side, (n, _)) in solid.sides.iter().zip(&faces) { if dot(*n, eye.out) > 0.0 { depth.fill(side.map(|p| at[p as usize]), |_, _| {}); } }
    let mut out = Lines::default();
    for e in edges(solid, &faces) {
        let (one, two) = (dot(e.first, eye.out), dot(e.second, eye.out));
        let is_sharp = dot(e.first, e.second) <= SMOOTH;
        // The rim of something round, where it turns away.
        let is_rim = (one > 1e-6) != (two > 1e-6);
        if !is_sharp && !is_rim { continue }
        let (a, b) = (at[e.a as usize], at[e.b as usize]);
        let long = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        if long < 0.5 { continue }
        let steps = (long / 2.0).ceil().clamp(1.0, 2000.0) as usize;
        let place = |t: f64| { let (p, q) = (seen[e.a as usize], seen[e.b as usize]); [p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])] };
        let (mut from, mut was) = (0, None);
        for n in 0..=steps {
            let t = (n as f64 + 0.5) / steps as f64;
            let now = (n < steps).then(|| depth.sees([0, 1, 2].map(|k| a[k] + t * (b[k] - a[k])), 4.0));
            if now == was { continue }
            if let Some(is_seen) = was {
                let ([x, y], [u, v]) = (place(from as f64 / steps as f64), place(n as f64 / steps as f64));
                if is_seen { out.seen.push([x, y, u, v]); } else { out.hidden.push([x, y, u, v]); }
            }
            (from, was) = (n, now);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::cad::shape::{build, tests::{block, step}, Kind};

    #[test]
    fn the_front_looks_to_the_back() { assert_eq!(Eye::new(0.0, 0.0).see([1.0, 2.0, 3.0]), [1.0, 3.0, -2.0]); }

    #[test]
    fn from_above_the_back_is_up() { let p = Eye::new(0.0, 90.0).see([1.0, 2.0, 3.0]); assert!((p[1] - 2.0).abs() < 1e-9 && (p[2] - 3.0).abs() < 1e-9); }

    #[test]
    fn a_picture_has_the_part_in_the_middle() { let p = picture(&build(&[], &[block("40", "20", "5")]).unwrap(), Eye::new(30.0, 30.0), 80, 60, [200; 3]); assert_eq!((p.get_pixel(40, 30)[3], p.get_pixel(0, 0)[3]), (255, 0)); }

    #[test]
    fn a_block_has_four_lines_from_the_front() { let l = lines(&build(&[], &[block("40", "20", "5")]).unwrap(), Eye::new(0.0, 0.0)); assert_eq!((l.seen.len(), l.hidden.len()), (8, 0)); }

    #[test]
    fn what_is_inside_is_hidden() {
        let hole = step(Kind::Round, true, &[("across", "8"), ("height", "3")]);
        assert!(!lines(&build(&[], &[block("40", "20", "5"), hole]).unwrap(), Eye::new(0.0, 0.0)).hidden.is_empty());
    }
}

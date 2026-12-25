//! Builds a solid part out of steps. All sizes are millimetres. The surface is made of triangles that close completely.

use super::formula::{calculate, Values};
use crate::letters::font;
use ab_glyph::{Font, OutlineCurve, PxScale, ScaleFont};
use manifold_rust::cross_section::CrossSection;
use manifold_rust::linalg::{Mat3x4, Vec2, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, OpType};
use serde::{Deserialize, Serialize};
use std::f64::consts::{PI, TAU};
use std::time::{Duration, Instant};

pub type Point = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { #[default] Block, Round, Tube, Ball, Sides, Slot, Ramp, Outline, Text, Screw }

/// Where a shape points to. It begins at its place and grows in this direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Toward { #[default] Up, Down, Back, Front, Right, Left }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat { #[default] Once, Grid, Circle }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Size {
    pub name: String,
    pub value: String,
    pub note: String,
    /// A customer with the link can choose this size from here to there, when both are set.
    pub low: String,
    pub high: String,
}

/// One shape that is added or cut away. Its sizes are formulas.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub id: u64,
    pub name: String,
    pub kind: Kind,
    /// Takes material away instead of adding it.
    pub cut: bool,
    pub width: String,
    pub depth: String,
    pub height: String,
    /// From one side to the other of something round.
    pub across: String,
    /// The hole in a tube.
    pub inner: String,
    /// Another width at the far end, for a cone.
    pub top: String,
    /// How round the corners of a block are.
    pub corner: String,
    pub sides: String,
    /// Letters, or the points of an outline.
    pub text: String,
    /// The head of a screw: "", "flat" or "round".
    pub head: String,
    pub x: String,
    pub y: String,
    pub z: String,
    pub toward: Toward,
    /// Turned around its own direction, in degrees.
    pub angle: String,
    pub repeat: Repeat,
    pub count: String,
    pub gap: String,
    pub count_up: String,
    pub gap_up: String,
}

/// A round hole or slot, for the drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct Hole { pub at: Point, pub toward: Toward, pub across: f64, pub label: String, pub step: usize }

pub struct Solid {
    pub points: Vec<Point>,
    pub sides: Vec<[u32; 3]>,
    pub low: Point,
    pub high: Point,
    /// Cubic millimetres.
    pub volume: f64,
    pub holes: Vec<Hole>,
    /// Pieces that don't touch each other.
    pub pieces: usize,
    /// How often something goes right through.
    pub openings: i32,
    /// The thinnest wall that was found, and where.
    pub thin: Option<(f64, Point)>,
    /// The cut line, when it is the same from the bottom to the top.
    pub outline: Option<Vec<Vec<[f64; 2]>>>,
}

impl Solid { pub fn size(&self) -> Point { [0, 1, 2].map(|k| self.high[k] - self.low[k]) } }

pub const MOST_STEPS: usize = 60;
const MOST_COPIES: usize = 400;
const MOST_SIDES: usize = 400_000;
pub const LONGEST: f64 = 5000.0;
const PATIENCE: Duration = Duration::from_secs(20);

/// The value of every size, in the order they are written. A size can use the ones above it.
pub fn values(sizes: &[Size]) -> Result<Values, String> {
    let mut known = Values::new();
    for s in sizes {
        let value = calculate(&s.value, &known).map_err(|e| format!("Size {}: {e}", s.name))?;
        if known.insert(s.name.clone(), value).is_some() { return Err(format!("There are two sizes with the name {}", s.name)) }
    }
    Ok(known)
}

/// So many sides that nobody feels them: at most 0.02 mm away from a real circle.
fn sides_of(across: f64) -> i32 {
    let n = (PI / (1.0 - 0.02 / (across / 2.0).max(0.05)).acos()).ceil() as i32;
    (n.clamp(24, 160) + 3) / 4 * 4
}

fn ring(across: f64, sides: i32, turn: f64) -> Vec<Vec2> {
    (0..sides).map(|n| { let a = turn + TAU * f64::from(n) / f64::from(sides); Vec2::new(across / 2.0 * a.cos(), across / 2.0 * a.sin()) }).collect()
}

/// The width of a hole for a screw of this size that goes through easily, its head, and how deep a round head sits.
fn screw(size: f64) -> (f64, f64, f64) {
    const KNOWN: [(f64, f64, f64, f64); 9] = [(2.0, 2.4, 4.4, 2.2), (2.5, 2.9, 5.5, 2.8), (3.0, 3.4, 6.5, 3.4), (4.0, 4.5, 8.0, 4.4), (5.0, 5.5, 10.0, 5.4), (6.0, 6.6, 11.0, 6.5), (8.0, 9.0, 15.0, 8.6), (10.0, 11.0, 18.0, 10.8), (12.0, 13.5, 20.0, 13.0)];
    KNOWN.iter().find(|k| (k.0 - size).abs() < 0.01).map_or((size * 1.1, size * 1.8, size * 1.1), |k| (k.1, k.2, k.3))
}

fn round(low: f64, high: f64, height: f64, sides: i32) -> Manifold {
    if low <= 0.0 { return round(high, low, height, sides).mirror(Vec3::new(0.0, 0.0, 1.0)).translate(Vec3::new(0.0, 0.0, height)) }
    Manifold::cylinder(height, low / 2.0, high / 2.0, sides)
}

fn grown(flat: Vec<Vec<Vec2>>, height: f64) -> Manifold { Manifold::extrude(&flat, height, 0, 0.0, Vec2::new(1.0, 1.0)) }

struct Letters { flat: Vec<Vec<Vec2>> }

/// The outlines of a text, with its middle at 0. `tall` is the height of a capital letter.
fn letters(text: &str, tall: f64) -> Letters {
    let font = font(true);
    let scaled = font.as_scaled(PxScale::from(1000.0));
    let mut flat = Vec::new();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let cap = font.outline(font.glyph_id('H')).map_or(714.0, |o| f64::from(o.bounds.max.y.max(o.bounds.min.y)));
    let by = tall / cap;
    let unit = f64::from(font.units_per_em().unwrap_or(1000.0)) / f64::from(scaled.scale().y) * f64::from(font.height_unscaled()) / f64::from(font.units_per_em().unwrap_or(1000.0));
    for (n, line) in lines.iter().enumerate() {
        let advance = |c: char| f64::from(scaled.h_advance(font.glyph_id(c))) * unit;
        let long: f64 = line.chars().map(advance).sum();
        let up = ((lines.len() - 1) as f64 / 2.0 - n as f64) * tall * 1.6 - tall / 2.0;
        let mut x = -long / 2.0;
        for c in line.chars() {
            for ring in outline(font.glyph_id(c)) { flat.push(ring.into_iter().map(|(a, b)| Vec2::new((x + a) * by, b * by + up)).collect()); }
            x += advance(c);
        }
    }
    Letters { flat }
}

/// The closed lines of one letter, in the units of the font.
fn outline(id: ab_glyph::GlyphId) -> Vec<Vec<(f64, f64)>> {
    let Some(all) = font(true).outline(id) else { return vec![] };
    let p = |v: ab_glyph::Point| (f64::from(v.x), f64::from(v.y));
    let mut rings: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut last = (f64::MAX, f64::MAX);
    for curve in &all.curves {
        let (from, points, to) = match curve {
            OutlineCurve::Line(a, b) => (p(*a), vec![], p(*b)),
            OutlineCurve::Quad(a, m, b) => { let (a, m, b) = (p(*a), p(*m), p(*b)); (a, (1..6).map(|k| { let t = f64::from(k) / 6.0; let mix = |a: f64, m: f64, b: f64| (1.0 - t).powi(2) * a + 2.0 * (1.0 - t) * t * m + t * t * b; (mix(a.0, m.0, b.0), mix(a.1, m.1, b.1)) }).collect(), b) }
            OutlineCurve::Cubic(a, _, _, b) => (p(*a), vec![], p(*b)),
        };
        if (from.0 - last.0).abs() + (from.1 - last.1).abs() > 0.01 { rings.push(vec![from]); }
        let ring = rings.last_mut().expect("there is one since the line above");
        ring.extend(points);
        ring.push(to);
        last = to;
    }
    // The last point is the first one again.
    for r in &mut rings { r.pop(); }
    rings.retain(|r| r.len() > 2);
    rings
}

/// Local directions (across, up, forward) of a shape that points there. Letters can be read from the side they point to.
fn directions(toward: Toward) -> [Vec3; 3] {
    let v = Vec3::new;
    match toward {
        Toward::Up => [v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)],
        Toward::Down => [v(1.0, 0.0, 0.0), v(0.0, -1.0, 0.0), v(0.0, 0.0, -1.0)],
        Toward::Back => [v(-1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, 1.0, 0.0)],
        Toward::Front => [v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0), v(0.0, -1.0, 0.0)],
        Toward::Right => [v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0), v(1.0, 0.0, 0.0)],
        Toward::Left => [v(0.0, -1.0, 0.0), v(0.0, 0.0, 1.0), v(-1.0, 0.0, 0.0)],
    }
}

struct Reader<'a> { step: &'a Step, known: &'a Values }

impl Reader<'_> {
    fn or(&self, text: &str, label: &str, empty: f64) -> Result<f64, String> {
        if text.trim().is_empty() { return Ok(empty) }
        calculate(text, self.known).map_err(|e| format!("{label}: {e}"))
    }

    fn length(&self, text: &str, label: &str) -> Result<f64, String> {
        if text.trim().is_empty() { return Err(format!("{label} is missing")) }
        let v = self.or(text, label, 0.0)?;
        if !(0.01..=LONGEST).contains(&v) { return Err(format!("{label} is {}. It has to be between 0.01 and {LONGEST} mm", short(v))) }
        Ok(v)
    }

    fn count(&self, text: &str, label: &str, empty: f64, most: f64) -> Result<usize, String> {
        let v = self.or(text, label, empty)?;
        if v.fract().abs() > 1e-6 || v < 1.0 || v > most { return Err(format!("{label} is {}. It has to be a whole number from 1 to {most}", short(v))) }
        Ok(v.round() as usize)
    }

    /// The shape at 0, pointing up, and for holes their width and how the drawing names them.
    fn shape(&self) -> Result<(Manifold, Option<(f64, String)>), String> {
        let s = self.step;
        // Circles are drawn with straight sides. A hole goes around the circle, so that what goes in still fits.
        let wide = |across: f64, hole: bool| if hole { across / (PI / f64::from(sides_of(across))).cos() } else { across };
        Ok(match s.kind {
            Kind::Block => {
                let (w, d, h) = (self.length(&s.width, "Width")?, self.length(&s.depth, "Depth")?, self.length(&s.height, "Height")?);
                let r = self.or(&s.corner, "Round corners", 0.0)?;
                if r < 0.0 || r * 2.0 > w.min(d) + 1e-9 { return Err(format!("Round corners: {} is more than half of the shorter side", short(r))) }
                if r < 0.01 { return Ok((Manifold::cube(Vec3::new(w, d, h), true).translate(Vec3::new(0.0, 0.0, h / 2.0)), None)) }
                let n = sides_of(r * 2.0) / 4;
                let flat = (0..4).flat_map(|q| (0..=n).map(move |k| {
                    let a = (f64::from(q) + f64::from(k) / f64::from(n)) * PI / 2.0;
                    let (cx, cy) = ([1.0, -1.0, -1.0, 1.0][q as usize] * (w / 2.0 - r), [1.0, 1.0, -1.0, -1.0][q as usize] * (d / 2.0 - r));
                    Vec2::new(cx + r * a.cos(), cy + r * a.sin())
                })).collect();
                (grown(CrossSection::new(vec![flat]).to_polygons(), h), None)
            }
            Kind::Round => {
                let (a, h) = (self.length(&s.across, "Diameter")?, self.length(&s.height, "Height")?);
                let top = self.or(&s.top, "Diameter at the end", a)?;
                if !(0.0..=LONGEST).contains(&top) { return Err("Diameter at the end: this can't be made".into()) }
                (round(wide(a, s.cut), wide(top, s.cut), h, sides_of(a.max(top))), Some((a, if (a - top).abs() < 0.001 { format!("Ø{}", short(a)) } else { format!("Ø{} to Ø{}", short(a), short(top)) })))
            }
            Kind::Tube => {
                let (a, i, h) = (self.length(&s.across, "Diameter")?, self.length(&s.inner, "Diameter of the hole")?, self.length(&s.height, "Height")?);
                if i >= a - 0.01 { return Err("The hole has to be smaller than the tube".into()) }
                (round(wide(a, s.cut), wide(a, s.cut), h, sides_of(a)).difference(&round(wide(i, !s.cut), wide(i, !s.cut), h, sides_of(i))), Some((a, format!("Ø{} around Ø{}", short(a), short(i)))))
            }
            Kind::Ball => { let a = self.length(&s.across, "Diameter")?; (Manifold::sphere(a / 2.0, sides_of(a).min(96)), None) }
            Kind::Sides => {
                let (a, h, n) = (self.length(&s.across, "From side to side")?, self.length(&s.height, "Height")?, self.count(&s.sides, "Number of sides", 6.0, 60.0)?);
                if n < 3 { return Err("Number of sides: at least 3".into()) }
                let half = PI / n as f64;
                (grown(vec![ring(a / half.cos(), n as i32, -PI / 2.0 + half)], h), None)
            }
            Kind::Slot => {
                let (l, a, h) = (self.length(&s.width, "Length")?, self.length(&s.across, "Width")?, self.length(&s.height, "Height")?);
                if l < a { return Err("The length has to be at least the width".into()) }
                let (n, far) = (sides_of(a), (l - a) / 2.0);
                let points: Vec<Vec2> = [far, -far].iter().flat_map(|x| ring(wide(a, s.cut), n, 0.0).into_iter().map(move |p| Vec2::new(p.x + x, p.y))).collect();
                (grown(CrossSection::hull_points(&points).to_polygons(), h), Some((a, format!("{} × {}", short(l), short(a)))))
            }
            Kind::Ramp => {
                let (w, d, h) = (self.length(&s.width, "Width")?, self.length(&s.depth, "Depth")?, self.length(&s.height, "Height")?);
                // Full height on the left, nothing on the right.
                let points: Vec<Vec3> = [-d / 2.0, d / 2.0].iter().flat_map(|y| [Vec3::new(-w / 2.0, *y, 0.0), Vec3::new(w / 2.0, *y, 0.0), Vec3::new(-w / 2.0, *y, h)]).collect();
                (Manifold::hull(&points), None)
            }
            Kind::Outline => {
                let h = self.length(&s.height, "Height")?;
                let points = s.text.split([';', '\n']).map(str::trim).filter(|p| !p.is_empty()).map(|p| {
                    let (a, b) = p.split_once(',').ok_or_else(|| format!("Points: write two sizes with a comma, like 40, 20, and not \"{p}\""))?;
                    let (a, b) = (self.or(a, "Points", 0.0)?, self.or(b, "Points", 0.0)?);
                    if a.abs() > LONGEST || b.abs() > LONGEST { return Err("Points: this is too far away".into()) }
                    Ok(Vec2::new(a, b))
                }).collect::<Result<Vec<_>, String>>()?;
                if !(3..=200).contains(&points.len()) { return Err("An outline needs 3 to 200 points".into()) }
                let area: f64 = (0..points.len()).map(|n| { let (a, b) = (points[n], points[(n + 1) % points.len()]); a.x * b.y - b.x * a.y }).sum();
                let points = if area < 0.0 { points.into_iter().rev().collect() } else { points };
                let flat = CrossSection::new(vec![points]);
                if flat.area() < 0.001 { return Err("Points: there is nothing between these points".into()) }
                (grown(flat.to_polygons(), h), None)
            }
            Kind::Text => {
                let (a, h) = (self.length(&s.across, "Height of the letters")?, self.length(&s.height, "Thickness")?);
                if s.text.trim().is_empty() { return Err("The letters are missing".into()) }
                if s.text.chars().count() > 80 { return Err("Use 80 letters at most".into()) }
                let strange = crate::letters::unknown(&s.text);
                if !strange.is_empty() { return Err(format!("These letters can't be made: {strange}")) }
                // The font draws outlines the other way round than solids need them.
                let flat = letters(&s.text, a).flat.into_iter().map(|r| r.into_iter().rev().collect()).collect();
                (grown(CrossSection::new(flat).to_polygons(), h), None)
            }
            Kind::Screw => {
                let (m, h) = (self.length(&s.across, "Size of the screw")?, self.length(&s.height, "Depth")?);
                let (hole, head, deep) = screw(m);
                let body = round(wide(hole, true), wide(hole, true), h, sides_of(hole));
                let (shape, extra) = match s.head.as_str() {
                    "flat" => { let a = m * 2.24; (body.union(&round(wide(a, true), wide(hole, true), ((a - hole) / 2.0).min(h), sides_of(a))), ", flat head") }
                    "round" => (body.union(&round(wide(head, true), wide(head, true), deep.min(h), sides_of(head))), ", round head"),
                    _ => (body, ""),
                };
                (shape, Some((hole, format!("Ø{} for M{}{extra}", short(hole), short(m)))))
            }
        })
    }

    /// Where the copies are, before the shape is pointed somewhere: across, up and turned.
    fn copies(&self) -> Result<Vec<(f64, f64, f64)>, String> {
        let s = self.step;
        let copies: Vec<_> = match s.repeat {
            Repeat::Once => vec![(0.0, 0.0, 0.0)],
            Repeat::Grid => {
                let (n, up) = (self.count(&s.count, "Number next to each other", 1.0, 400.0)?, self.count(&s.count_up, "Number of rows", 1.0, 400.0)?);
                let (gap, gap_up) = (if n > 1 { self.length(&s.gap, "Distance")? } else { 0.0 }, if up > 1 { self.length(&s.gap_up, "Distance of the rows")? } else { 0.0 });
                if n * up > MOST_COPIES { return Err(format!("{MOST_COPIES} copies at most")) }
                let at = |k: usize, all: usize, gap: f64| (k as f64 - (all - 1) as f64 / 2.0) * gap;
                (0..up).flat_map(|b| (0..n).map(move |a| (at(a, n, gap), at(b, up, gap_up), 0.0))).collect()
            }
            Repeat::Circle => {
                let (n, across) = (self.count(&s.count, "Number on the circle", 1.0, 400.0)?, self.length(&s.gap, "Diameter of the circle")?);
                (0..n).map(|k| { let a = TAU * k as f64 / n as f64; (across / 2.0 * a.cos(), across / 2.0 * a.sin(), a) }).collect()
            }
        };
        Ok(copies)
    }

    fn solid(&self, n: usize) -> Result<(Manifold, Vec<Hole>), String> {
        let s = self.step;
        let (shape, hole) = self.shape()?;
        if shape.status() != Error::NoError || shape.is_empty() { return Err("This shape can't be made with these sizes".into()) }
        let at = [self.or(&s.x, "Place x", 0.0)?, self.or(&s.y, "Place y", 0.0)?, self.or(&s.z, "Place z", 0.0)?];
        if at.iter().any(|v| v.abs() > LONGEST) { return Err("Its place is too far away".into()) }
        let turn = self.or(&s.angle, "Turned by", 0.0)?.to_radians();
        let [across, up, forward] = directions(s.toward);
        let mut holes = Vec::new();
        let places = self.copies()?;
        if places.len() * shape.num_tri() > MOST_SIDES { return Err("This part gets too complicated. Use fewer copies".into()) }
        let copies: Vec<Manifold> = places.into_iter().map(|(a, b, more)| {
            let place = |x: f64, y: f64| across * x + up * y;
            let (sin, cos) = (turn + more).sin_cos();
            let to = Vec3::new(at[0], at[1], at[2]) + place(a, b);
            if let Some((across, label)) = hole.as_ref().filter(|_| s.cut) { holes.push(Hole { at: [to.x, to.y, to.z], toward: s.toward, across: *across, label: label.clone(), step: n }); }
            shape.transform(&Mat3x4::from_cols(place(cos, sin), place(-sin, cos), forward, to))
        }).collect();
        Ok((if copies.len() == 1 { copies.into_iter().next().expect("there is one") } else { Manifold::batch_boolean(&copies, OpType::Add) }, holes))
    }
}

/// "12.50" -> "12.5"
pub fn short(v: f64) -> String { let t = format!("{v:.2}"); let t = t.trim_end_matches('0').trim_end_matches('.'); if t == "-0" { "0".into() } else { t.to_owned() } }

pub fn build(sizes: &[Size], steps: &[Step]) -> Result<Solid, String> {
    let (known, began) = (values(sizes)?, Instant::now());
    let mut whole = Manifold::empty();
    let mut holes = Vec::new();
    for (n, step) in steps.iter().enumerate() {
        let named = |e: String| format!("Step {}{}: {e}", n + 1, if step.name.is_empty() { String::new() } else { format!(" ({})", step.name) });
        let (shape, mut more) = Reader { step, known: &known }.solid(n).map_err(named)?;
        whole = if step.cut { whole.difference(&shape) } else if whole.is_empty() { shape } else { whole.union(&shape) };
        if whole.status() != Error::NoError { return Err(named("This can't be put together. Change a size a little".into())) }
        if whole.is_empty() { return Err(named("After this step nothing is left".into())) }
        if whole.num_tri() > MOST_SIDES || began.elapsed() > PATIENCE { return Err(named("This part gets too complicated. Use fewer copies".into())) }
        holes.append(&mut more);
    }
    let mesh = whole.get_mesh_gl64(-1);
    let each = (mesh.num_prop as usize).max(3);
    // Points with the same place are the same point.
    let mut same: Vec<u64> = (0..(mesh.vert_properties.len() / each) as u64).collect();
    for (from, to) in mesh.merge_from_vert.iter().zip(&mesh.merge_to_vert) { same[*from as usize] = *to; }
    let points: Vec<Point> = mesh.vert_properties.chunks_exact(each).map(|p| [p[0], p[1], p[2]]).collect();
    let sides: Vec<[u32; 3]> = mesh.tri_verts.chunks_exact(3).map(|t| [0, 1, 2].map(|k| same[t[k] as usize] as u32)).collect();
    let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in sides.iter().flatten().map(|n| points[*n as usize]) { for k in 0..3 { low[k] = low[k].min(p[k]); high[k] = high[k].max(p[k]); } }
    if sides.is_empty() { (low, high) = ([0.0; 3], [0.0; 3]); }
    if (0..3).any(|k| high[k] - low[k] > LONGEST) { return Err(format!("The part is longer than {LONGEST} mm")) }
    let volume = whole.volume();
    let middle = whole.slice((low[2] + high[2]) / 2.0);
    let is_flat = !sides.is_empty() && (middle.area() * (high[2] - low[2]) - volume).abs() < volume * 1e-4 && (whole.project().area() - middle.area()).abs() < middle.area() * 1e-4;
    let outline = is_flat.then(|| middle.to_polygons().iter().map(|r| r.iter().map(|p| [p.x, p.y]).collect()).collect());
    let thin = thinnest(&whole, &points, &sides);
    Ok(Solid { volume, pieces: whole.decompose().len(), openings: whole.genus(), thin, outline, points, sides, low, high, holes })
}

pub fn minus(a: Point, b: Point) -> Point { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
pub fn cross(a: Point, b: Point) -> Point { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
pub fn dot(a: Point, b: Point) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

/// The direction a triangle looks to, and its area.
pub fn facing(points: &[Point], side: &[u32; 3]) -> (Point, f64) {
    let [a, b, c] = side.map(|n| points[n as usize]);
    let n = cross(minus(b, a), minus(c, a));
    let long = dot(n, n).sqrt();
    (if long > 1e-12 { n.map(|v| v / long) } else { [0.0; 3] }, long / 2.0)
}

/// Looks into the material from many places of the surface, until the other side comes.
fn thinnest(whole: &Manifold, points: &[Point], sides: &[[u32; 3]]) -> Option<(f64, Point)> {
    const LOOKS: usize = 600;
    let all: Vec<_> = sides.iter().map(|s| facing(points, s)).collect();
    let step = all.iter().map(|a| a.1).sum::<f64>() / LOOKS as f64;
    let (mut left, mut best) = (step / 2.0, None::<(f64, Point)>);
    let mut turn = 0.0_f64;
    for (side, (n, area)) in sides.iter().zip(&all) {
        left -= area;
        while left < 0.0 {
            left += step;
            // Another place in the triangle each time, spread evenly.
            turn += 1.0;
            let (a, b) = ((turn * 0.754_877).fract(), (turn * 0.569_840).fract());
            let (a, b) = if a + b > 1.0 { (1.0 - a, 1.0 - b) } else { (a, b) };
            let [p, q, r] = side.map(|n| points[n as usize]);
            let from: Point = [0, 1, 2].map(|k| p[k] + a * (q[k] - p[k]) + b * (r[k] - p[k]) - n[k] * 1e-4);
            let to: Point = [0, 1, 2].map(|k| from[k] - n[k] * 50.0);
            let v = |p: Point| Vec3::new(p[0], p[1], p[2]);
            let Some(hit) = whole.ray_cast(v(from), v(to)).into_iter().min_by(|a, b| a.distance.total_cmp(&b.distance)) else { continue };
            // A wall has two sides that look away from each other. An edge doesn't.
            if dot([hit.normal.x, hit.normal.y, hit.normal.z], *n) > -0.9 { continue }
            let thick = hit.distance * 50.0 + 1e-4;
            if best.is_none_or(|b| thick < b.0) { best = Some((thick, from)); }
        }
    }
    best
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn step(kind: Kind, cut: bool, sizes: &[(&str, &str)]) -> Step {
        let mut all = serde_json::json!({ "cut": cut });
        for (name, value) in sizes { all[*name] = (*value).into(); }
        Step { kind, ..serde_json::from_value(all).unwrap() }
    }
    pub fn block(w: &str, d: &str, h: &str) -> Step { step(Kind::Block, false, &[("width", w), ("depth", d), ("height", h)]) }
    fn volume(steps: &[Step]) -> f64 { build(&[], steps).unwrap().volume }
    fn near(a: f64, b: f64, off: f64) { assert!((a - b).abs() <= off, "{a} is not {b}"); }

    #[test]
    fn a_block_has_its_volume() { near(volume(&[block("40", "20", "5")]), 4000.0, 1e-6); }

    #[test]
    fn a_block_stands_on_the_ground() { let s = build(&[], &[block("40", "20", "5")]).unwrap(); assert_eq!((s.low, s.high), ([-20.0, -10.0, 0.0], [20.0, 10.0, 5.0])); }

    #[test]
    fn round_corners_take_a_little_away() { near(volume(&[step(Kind::Block, false, &[("width", "40"), ("depth", "20"), ("height", "10"), ("corner", "5")])]), (800.0 - (4.0 - PI) * 25.0) * 10.0, 6.0); }

    #[test]
    fn a_hole_is_never_too_small() { assert!(volume(&[block("40", "20", "5"), step(Kind::Round, true, &[("across", "8"), ("height", "5")])]) < 4000.0 - PI * 16.0 * 5.0); }

    #[test]
    fn a_cone_can_end_in_a_point() { near(volume(&[step(Kind::Round, false, &[("across", "20"), ("top", "0"), ("height", "30")])]), PI * 100.0 * 10.0, 20.0); }

    #[test]
    fn a_ramp_is_half_a_block() { near(volume(&[step(Kind::Ramp, false, &[("width", "10"), ("depth", "4"), ("height", "6")])]), 120.0, 1e-6); }

    #[test]
    fn a_hexagon_is_measured_from_side_to_side() { let s = build(&[], &[step(Kind::Sides, false, &[("across", "10"), ("height", "3")])]).unwrap(); near(s.size()[1], 10.0, 1e-9); }

    #[test]
    fn an_outline_can_go_either_way_round() { near(volume(&[step(Kind::Outline, false, &[("text", "0,0; 0,10; 20,10; 20,0"), ("height", "2")])]), 400.0, 1e-3); }

    #[test]
    fn letters_have_the_wanted_height() { let s = build(&[], &[step(Kind::Text, false, &[("text", "HIH"), ("across", "12"), ("height", "2")])]).unwrap(); near(s.size()[1], 12.0, 0.01); }

    #[test]
    fn letters_keep_their_holes() { assert_eq!(build(&[], &[step(Kind::Text, false, &[("text", "B"), ("across", "12"), ("height", "2")])]).unwrap().openings, 2); }

    #[test]
    fn letters_are_in_the_middle() { let s = build(&[], &[step(Kind::Text, false, &[("text", "HOH"), ("across", "12"), ("height", "2")])]).unwrap(); near(s.low[0], -s.high[0], 0.3); }

    #[test]
    fn a_grid_makes_every_hole() {
        let holes = step(Kind::Round, true, &[("across", "4"), ("height", "5"), ("repeat", "grid"), ("count", "2"), ("gap", "30"), ("count_up", "2"), ("gap_up", "10")]);
        assert_eq!(build(&[], &[block("40", "20", "5"), holes]).unwrap().openings, 4);
    }

    #[test]
    fn copies_can_stand_on_a_circle() {
        let holes = step(Kind::Round, true, &[("across", "3"), ("height", "5"), ("repeat", "circle"), ("count", "6"), ("gap", "20")]);
        assert_eq!(build(&[], &[step(Kind::Round, false, &[("across", "40"), ("height", "5")]), holes]).unwrap().holes.len(), 6);
    }

    #[test]
    fn a_shape_can_point_to_the_side() { let s = build(&[], &[Step { toward: Toward::Right, ..step(Kind::Round, false, &[("across", "4"), ("height", "50")]) }]).unwrap(); assert_eq!((s.low[0], s.high[0].round()), (0.0, 50.0)); }

    #[test]
    fn a_screw_goes_down_through() {
        let screw = step(Kind::Screw, true, &[("across", "4"), ("height", "5"), ("head", "flat"), ("z", "5"), ("toward", "down")]);
        assert_eq!(build(&[], &[block("40", "20", "5"), screw]).unwrap().openings, 1);
    }

    #[test]
    fn sizes_can_use_the_ones_above() {
        let sizes = [("width", "80"), ("half", "width / 2")].map(|s| Size { name: s.0.into(), value: s.1.into(), ..Size::default() });
        near(build(&sizes, &[block("half", "10", "1")]).unwrap().volume, 400.0, 1e-6);
    }

    #[test]
    fn a_mistake_is_told_with_its_step() { assert_eq!(build(&[], &[block("40", "20", "5"), Step { name: "Hole".into(), ..step(Kind::Round, true, &[("across", "wide"), ("height", "5")]) }]).err().unwrap(), "Step 2 (Hole): Diameter: There is no size with the name \"wide\""); }

    #[test]
    fn something_has_to_be_left() { assert!(build(&[], &[block("40", "20", "5"), Step { cut: true, ..block("50", "50", "50") }]).err().unwrap().contains("nothing is left")); }

    #[test]
    fn thin_walls_are_found() {
        let tube = step(Kind::Tube, false, &[("across", "20"), ("inner", "18"), ("height", "20")]);
        near(build(&[], &[tube]).unwrap().thin.unwrap().0, 1.0, 0.05);
    }

    #[test]
    fn a_flat_part_has_a_cut_line() { assert_eq!(build(&[], &[block("40", "20", "3"), step(Kind::Round, true, &[("across", "8"), ("height", "3")])]).unwrap().outline.unwrap().len(), 2); }

    #[test]
    fn a_part_with_a_step_has_no_cut_line() { assert!(build(&[], &[block("40", "20", "3"), block("20", "20", "6")]).unwrap().outline.is_none()); }

    #[test]
    fn loose_pieces_are_counted() { assert_eq!(build(&[], &[block("4", "4", "4"), Step { x: "20".into(), ..block("4", "4", "4") }]).unwrap().pieces, 2); }

    #[test]
    fn every_edge_belongs_to_two_sides() {
        let s = build(&[], &[block("40", "20", "5"), step(Kind::Tube, false, &[("across", "12"), ("inner", "8"), ("height", "20")])]).unwrap();
        let mut edges = std::collections::HashMap::new();
        for t in &s.sides { for k in 0..3 { let (a, b) = (t[k], t[(k + 1) % 3]); *edges.entry((a.min(b), a.max(b))).or_insert(0) += if a < b { 1 } else { -1 }; } }
        assert!(edges.values().all(|n| *n == 0));
    }
}

//! The steps of a recipe, and what each one does to a picture.

use super::brush::{Going, Order};
use super::draw::{self, Ink, Light, Spot};
use super::tools::{Cutter, Guard, Lens, Painter};
use image::{Rgb, RgbImage, RgbaImage};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind { Make, #[default] Cut, Light, Frame, Repaint, Larger, Words, Logo }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Back { #[default] Color, Fade, Photo, Scene, Clear }

/// One step. Each kind uses only some of these.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub id: u64,
    pub kind: Kind,
    /// For the AI, or the words that are written.
    pub text: String,
    pub width: u32,
    pub height: u32,
    pub back: Back,
    pub color: String,
    pub color2: String,
    /// When the background photo or logo was added. 0 without one.
    pub photo: u64,
    /// All of these are percent.
    pub fill: u32,
    pub across: u32,
    pub down: u32,
    pub size: u32,
    pub change: u32,
    pub shadow: bool,
    pub band: bool,
    pub auto: bool,
    pub bright: i32,
    pub contrast: i32,
    pub vivid: i32,
    pub warm: i32,
    pub times: u32,
}

impl Default for Step {
    fn default() -> Self {
        Self { id: 0, kind: Kind::Cut, text: String::new(), width: 1600, height: 1600, back: Back::Color, color: "#ffffff".into(), color2: "#dfe3e8".into(), photo: 0, fill: 80, across: 50, down: 50, size: 8, change: 40, shadow: true, band: false, auto: true, bright: 0, contrast: 0, vivid: 0, warm: 0, times: 2 }
    }
}

impl Step {
    pub fn paints(&self) -> bool { matches!(self.kind, Kind::Make | Kind::Repaint) || (self.kind == Kind::Frame && self.back == Back::Scene) }
}

/// What the steps work with.
#[derive(Default)]
pub struct Hands { pub cutter: Option<Cutter>, pub lens: Option<Lens>, pub painter: Option<Painter>, pub guard: Option<Guard> }

/// What is known about the photo.
pub struct Facts<'a> { pub name: &'a str, pub about: &'a str, pub seed: u64 }

impl Facts<'_> {
    /// Puts in the file name and the description.
    pub fn fill(&self, text: &str) -> String { text.replace("{name}", self.name).replace("{about}", self.about).trim().to_owned() }
}

/// The painter knows pictures of about this many pixels best.
const CANVAS: f32 = 512.0 * 512.0;

/// The size to paint in, with the same shape.
fn canvas(width: u32, height: u32) -> (u32, u32) {
    let shape = (width as f32 / height as f32).clamp(0.5, 2.0);
    let side = |v: f32| ((v / 64.0).round() as u32 * 64).clamp(320, 768);
    (side((CANVAS * shape).sqrt()), side((CANVAS / shape).sqrt()))
}

const MISSING: &str = "The files for this step are missing. An admin can get them under Picture setup";
const REFUSED: &str = "The AI painted something that isn't fit for work, so it was thrown away. Try again, or change the description";
const ROUNDS: usize = 6;

fn paint(hands: &Hands, order: Order, going: Going) -> Result<RgbImage, String> {
    let made = hands.painter.as_ref().ok_or(MISSING)?(&order, going)?;
    if let Some(guard) = &hands.guard { if guard(&made)? > 0.5 { return Err(REFUSED.into()) } }
    // The painter likes gray and foggy pictures.
    let mut made = draw::solid(&made);
    draw::light(&mut made, Light { auto: true, ..Light::default() });
    Ok(draw::flat(&made, [255; 3]))
}

/// Brings a painted picture to its final size. With the lens it stays sharp.
fn grown(hands: &Hands, picture: RgbImage, width: u32, height: u32) -> Result<RgbImage, String> {
    let sharp = match &hands.lens { Some(lens) if width > picture.width() * 5 / 4 => lens(&picture, &|_| true)?, _ => picture };
    Ok(draw::cover(&sharp, width, height))
}

/// Something like a wall and a table, so the painter knows where the ground is. The spots make it livelier.
fn sketch(width: u32, height: u32, ground: f32, seed: u64) -> RgbImage {
    let mut n = seed | 1;
    let spots = RgbImage::from_fn(7, 5, |_, _| { n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); let v = 70 + (n >> 33) as u32 % 180; Rgb([v, v * 97 / 100, v * 9 / 10].map(|v| v as u8)) });
    let mut out = image::imageops::resize(&spots, width, height, image::imageops::FilterType::CatmullRom);
    let top = (height as f32 * ground) as u32;
    for (_, y, p) in out.enumerate_pixels_mut().filter(|p| p.1 >= top) { let v = 175 - (y - top) * 50 / (height - top).max(1); *p = Rgb([v, v * 93 / 100, v * 85 / 100].map(|v| v as u8)); }
    image::imageops::blur(&out, 4.0)
}

/// Paints an empty place for a thing. The painter never sees the thing, or it would add parts to it.
fn scene(hands: &Hands, step: &Step, facts: &Facts, thing: &RgbaImage, going: Going) -> Result<RgbImage, String> {
    let (w, h) = canvas(step.width, step.height);
    // The ground begins some way behind the foot of the thing.
    let foot = draw::bounds(thing).map_or(0.85, |(_, top, _, tall)| (top + tall) as f32 / step.height as f32);
    let start = sketch(w, h, (foot - 0.24).clamp(0.3, 0.8), facts.seed);
    let order = Order { words: format!("close-up of an empty surface, {}", facts.fill(&step.text)), width: w, height: h, seed: facts.seed, steps: ROUNDS, start: Some((start, 0.9)) };
    grown(hands, paint(hands, order, going)?, step.width, step.height)
}

/// Runs all steps. `photo` gives the background or logo of a step.
pub fn run(steps: &[Step], photo: Option<&RgbImage>, facts: &Facts, hands: &Hands, own: &dyn Fn(u64) -> Option<RgbaImage>, going: Going) -> Result<RgbaImage, String> {
    let mut now = photo.map(draw::solid);
    let count = steps.len().max(1) as f32;
    for (n, step) in steps.iter().enumerate() {
        let part = |far: f32| going((n as f32 + far) / count);
        if !part(0.0) { return Err(super::brush::STOPPED.into()) }
        if step.kind == Kind::Make {
            let (w, h) = canvas(step.width, step.height);
            let made = paint(hands, Order { words: facts.fill(&step.text), width: w, height: h, seed: facts.seed, steps: ROUNDS, start: None }, &part)?;
            now = Some(draw::solid(&grown(hands, made, step.width, step.height)?));
            continue;
        }
        let mut picture = now.take().ok_or("This recipe needs a photo")?;
        match step.kind {
            Kind::Make => {}
            Kind::Cut => { let flat = draw::flat(&picture, [255; 3]); picture = draw::cut(&flat, &hands.cutter.as_ref().ok_or(MISSING)?(&flat)?); if draw::bounds(&picture).is_none() { return Err("There is no clear main thing on this photo".into()) } }
            Kind::Light => draw::light(&mut picture, Light { auto: step.auto, bright: step.bright, contrast: step.contrast, color: step.vivid, warm: step.warm }),
            Kind::Frame => {
                let thing = draw::place(&picture, step.width, step.height, Spot { fill: step.fill, across: step.across, down: step.down });
                let color = |hex: &str| draw::color(hex).unwrap_or([255; 3]);
                let mut back = match step.back {
                    Back::Clear => { picture = thing; now = Some(picture); continue }
                    Back::Color => draw::fade(step.width, step.height, color(&step.color), color(&step.color)),
                    Back::Fade => draw::fade(step.width, step.height, color(&step.color), color(&step.color2)),
                    Back::Photo => draw::cover(&draw::flat(&own(step.id).ok_or("The background photo is missing")?, [255; 3]), step.width, step.height),
                    Back::Scene => scene(hands, step, facts, &thing, &part)?,
                };
                if step.shadow { draw::shadow(&mut back, &thing, if step.back == Back::Scene { 1.0 } else { 0.8 }); }
                picture = draw::solid(&draw::on_top(&back, &thing));
            }
            Kind::Repaint => {
                let (w, h) = picture.dimensions();
                let (cw, ch) = canvas(w, h);
                let start = draw::cover(&draw::flat(&picture, [255; 3]), cw, ch);
                let made = paint(hands, Order { words: facts.fill(&step.text), width: cw, height: ch, seed: facts.seed, steps: ROUNDS, start: Some((start, step.change as f32 / 100.0)) }, &part)?;
                picture = draw::solid(&grown(hands, made, w, h)?);
            }
            Kind::Larger => {
                let (w, h) = (picture.width() * step.times, picture.height() * step.times);
                if w.max(h) > draw::MOST_SIDE { return Err(format!("This picture would be larger than {} pixels", draw::MOST_SIDE)) }
                let big = hands.lens.as_ref().ok_or(MISSING)?(&draw::flat(&picture, [255; 3]), &part)?;
                let big = if big.dimensions() == (w, h) { big } else { image::imageops::resize(&big, w, h, image::imageops::FilterType::Triangle) };
                let edge = draw::is_clear(&picture).then(|| draw::resize(&picture, w, h));
                picture = draw::solid(&big);
                if let Some(edge) = edge { for (p, e) in picture.pixels_mut().zip(edge.pixels()) { p[3] = e[3]; } }
            }
            Kind::Words => {
                let text = facts.fill(&step.text);
                if !text.is_empty() { draw::words(&mut picture, &text, Ink { size: step.size, down: step.down, color: draw::color(&step.color).unwrap_or([0; 3]), band: step.band.then(|| draw::color(&step.color2).unwrap_or([255; 3])) }); }
            }
            Kind::Logo => draw::logo(&mut picture, &own(step.id).ok_or("The logo is missing. Add it to its step")?, step.size, step.across >= 50, step.down >= 50),
        }
        now = Some(picture);
    }
    now.ok_or_else(|| "This recipe has no steps yet".into())
}

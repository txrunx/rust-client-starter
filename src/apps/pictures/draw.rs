//! Works on pictures: light, backgrounds, shadows, words and logos. Nothing here needs AI.

use crate::letters::font;
use ab_glyph::{Font, PxScale, ScaleFont};
use image::imageops::{self, FilterType};
use image::{GrayImage, Rgb, RgbImage, Rgba, RgbaImage};

/// The longest side of a picture that is made.
pub const MOST_SIDE: u32 = 6000;

pub fn color(hex: &str) -> Option<[u8; 3]> {
    let hex = hex.strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

fn mix(a: u8, b: u8, share: f32) -> u8 { (f32::from(a) + (f32::from(b) - f32::from(a)) * share).round().clamp(0.0, 255.0) as u8 }

pub fn solid(picture: &RgbImage) -> RgbaImage { RgbaImage::from_fn(picture.width(), picture.height(), |x, y| { let [r, g, b] = picture.get_pixel(x, y).0; Rgba([r, g, b, 255]) }) }

/// Lays the picture on one colour.
pub fn flat(picture: &RgbaImage, back: [u8; 3]) -> RgbImage {
    RgbImage::from_fn(picture.width(), picture.height(), |x, y| { let p = picture.get_pixel(x, y).0; Rgb([0, 1, 2].map(|c| mix(back[c], p[c], f32::from(p[3]) / 255.0))) })
}

pub fn is_clear(picture: &RgbaImage) -> bool { picture.pixels().any(|p| p[3] < 255) }

/// Blurs numbers in rows and columns. Three times gives a soft edge.
fn blur(values: &mut [f32], width: usize, height: usize, reach: usize) {
    if reach == 0 || width == 0 || height == 0 { return }
    let mut line = |start: usize, step: usize, count: usize| {
        let at = |i: isize| start + step * i.clamp(0, count as isize - 1) as usize;
        let reach = reach as isize;
        let mut sum: f32 = (-reach..=reach).map(|i| values[at(i)]).sum();
        let out: Vec<f32> = (0..count as isize).map(|i| { let now = sum; sum += values[at(i + reach + 1)] - values[at(i - reach)]; now / (2 * reach + 1) as f32 }).collect();
        for (i, v) in out.into_iter().enumerate() { values[start + step * i] = v; }
    };
    for _ in 0..3 {
        for y in 0..height { line(y * width, 1, width); }
        for x in 0..width { line(x, width, height); }
    }
}

/// Keeps what `mask` says. Soft edges lose the colour of the old background.
pub fn cut(picture: &RgbImage, mask: &GrayImage) -> RgbaImage {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let share: Vec<f32> = mask.as_raw().iter().map(|v| f32::from(*v) / 255.0).collect();
    let reach = (w.max(h) / 250).max(2);
    // What is surely inside spreads over the edge.
    let sure: Vec<f32> = share.iter().map(|s| if *s > 0.95 { 1.0 } else { 0.0 }).collect();
    let mut weight = sure.clone();
    blur(&mut weight, w, h, reach);
    let near: Vec<Vec<f32>> = (0..3).map(|c| { let mut v: Vec<f32> = picture.pixels().zip(&sure).map(|(p, s)| f32::from(p[c]) * s).collect(); blur(&mut v, w, h, reach); v }).collect();
    RgbaImage::from_fn(picture.width(), picture.height(), |x, y| {
        let i = y as usize * w + x as usize;
        let p = picture.get_pixel(x, y).0;
        let edge = if weight[i] > 0.02 { 1.0 - share[i] } else { 0.0 };
        let [r, g, b] = [0, 1, 2].map(|c| mix(p[c], (near[c][i] / weight[i].max(1e-6)).clamp(0.0, 255.0) as u8, edge));
        Rgba([r, g, b, mask.as_raw()[i]])
    })
}

/// Left, top, width and height of what can be seen.
pub fn bounds(picture: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut l, mut t, mut r, mut b) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, _) in picture.enumerate_pixels().filter(|p| p.2[3] > 25) { l = l.min(x); t = t.min(y); r = r.max(x); b = b.max(y); }
    (l <= r).then(|| (l, t, r - l + 1, b - t + 1))
}

/// Where a thing goes in a frame. All numbers are percent.
#[derive(Debug, Clone, Copy)]
pub struct Spot { pub fill: u32, pub across: u32, pub down: u32 }

/// Puts what can be seen into an empty frame. A photo that wasn't cut out covers the frame when `fill` is 100.
pub fn place(picture: &RgbaImage, width: u32, height: u32, spot: Spot) -> RgbaImage {
    let mut out = RgbaImage::new(width, height);
    let Some((x, y, w, h)) = bounds(picture) else { return out };
    let whole = !is_clear(picture);
    let (across, down) = (width as f32 / w as f32, height as f32 / h as f32);
    let scale = if whole && spot.fill >= 100 { across.max(down) } else { across.min(down) * spot.fill.min(100) as f32 / 100.0 };
    let (nw, nh) = (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1));
    let thing = resize(&imageops::crop_imm(picture, x, y, w, h).to_image(), nw, nh);
    let start = |room: u32, size: u32, percent: u32| ((i64::from(room) - i64::from(size)) as f32 * percent.min(100) as f32 / 100.0).round() as i64;
    imageops::overlay(&mut out, &thing, start(width, nw, spot.across), start(height, nh, spot.down));
    out
}

/// Clear parts must not darken the edges, so colours are weighed by how solid they are.
pub fn resize(picture: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if picture.dimensions() == (width, height) { return picture.clone() }
    let weighed = image::Rgba32FImage::from_fn(picture.width(), picture.height(), |x, y| { let p = picture.get_pixel(x, y).0.map(|v| f32::from(v) / 255.0); Rgba([p[0] * p[3], p[1] * p[3], p[2] * p[3], p[3]]) });
    let small = imageops::resize(&weighed, width, height, if width < picture.width() { FilterType::Triangle } else { FilterType::CatmullRom });
    RgbaImage::from_fn(width, height, |x, y| { let p = small.get_pixel(x, y).0; let a = p[3].clamp(0.0, 1.0); let c = |v: f32| (v / a.max(1e-4) * 255.0).round().clamp(0.0, 255.0) as u8; Rgba([c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8]) })
}

/// A soft shadow on the ground below the thing, drawn into the background.
pub fn shadow(back: &mut RgbImage, thing: &RgbaImage, strength: f32) {
    let Some((left, top, w, h)) = bounds(thing) else { return };
    let (width, height) = (thing.width() as usize, thing.height() as usize);
    let (ground, below) = ((top + h) as f32, h as f32 * 0.03);
    let mut dark = vec![0.0f32; width * height];
    // The thing lies flat on the ground, a fifth as high. Only what is close to the ground makes it dark, not a handle far above.
    let reach = h as f32 * 0.3;
    for y in 0..height {
        let row = (ground + (y as f32 - below - ground) / 0.2).round();
        if row < top as f32 || row >= ground || ground - row > reach { continue }
        let close = 1.0 - (ground - row) / reach;
        for x in left as usize..(left + w) as usize { dark[y * width + x] = f32::from(thing.get_pixel(x as u32, row as u32)[3]) / 255.0 * close; }
    }
    blur(&mut dark, width, height, (w.max(h) as usize / 60).max(1));
    // A second, narrow one right where it stands.
    let mut close = dark.clone();
    blur(&mut close, width, height, (w.max(h) as usize / 150).max(1));
    for (p, (a, b)) in back.pixels_mut().zip(dark.iter().zip(&close)) { let share = ((a * 0.6 + b * 0.4) * strength).clamp(0.0, 1.0); p.0 = p.0.map(|v| mix(v, 0, share)); }
}

pub fn on_top(back: &RgbImage, thing: &RgbaImage) -> RgbImage {
    RgbImage::from_fn(back.width(), back.height(), |x, y| { let (b, p) = (back.get_pixel(x, y).0, thing.get_pixel(x, y).0); Rgb([0, 1, 2].map(|c| mix(b[c], p[c], f32::from(p[3]) / 255.0))) })
}

/// From one colour at the top to another at the bottom.
pub fn fade(width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> RgbImage {
    RgbImage::from_fn(width, height, |_, y| Rgb([0, 1, 2].map(|c| mix(from[c], to[c], y as f32 / height.saturating_sub(1).max(1) as f32))))
}

/// Fills the whole frame, and leaves out what is too much.
pub fn cover(picture: &RgbImage, width: u32, height: u32) -> RgbImage { image::DynamicImage::from(picture.clone()).resize_to_fill(width, height, FilterType::CatmullRom).into_rgb8() }

/// How the light changes. All numbers go from -100 to 100.
#[derive(Debug, Clone, Copy, Default)]
pub struct Light { pub auto: bool, pub bright: i32, pub contrast: i32, pub color: i32, pub warm: i32 }

pub fn light(picture: &mut RgbaImage, l: Light) {
    // The darkest and brightest hundredth become black and white, but never too much.
    let (low, high) = if l.auto { ends(picture) } else { (0.0, 1.0) };
    let (bright, contrast, color, warm) = (l.bright as f32 / 250.0, 1.0 + l.contrast as f32 / 150.0, 1.0 + l.color as f32 / 100.0, l.warm as f32 / 800.0);
    for p in picture.pixels_mut() {
        let mut v = [0, 1, 2].map(|c| ((f32::from(p[c]) / 255.0 - low) / (high - low)).clamp(0.0, 1.0));
        // A curve, so that white stays white.
        if bright != 0.0 { v = v.map(|v| v.powf(2f32.powf(-bright * 2.5))); }
        v = [v[0] + warm, v[1], v[2] - warm].map(|v| (v - 0.5) * contrast + 0.5);
        let gray = v[0] * 0.299 + v[1] * 0.587 + v[2] * 0.114;
        for c in 0..3 { p[c] = ((gray + (v[c] - gray) * color) * 255.0).round().clamp(0.0, 255.0) as u8; }
    }
}

fn ends(picture: &RgbaImage) -> (f32, f32) {
    let (mut count, mut all) = ([0u64; 256], 0);
    for p in picture.pixels().filter(|p| p[3] > 200) { count[((u32::from(p[0]) * 3 + u32::from(p[1]) * 6 + u32::from(p[2])) / 10) as usize] += 1; all += 1; }
    let find = |mut order: Box<dyn Iterator<Item = usize>>| { let mut sum = 0; order.find(|v| { sum += count[*v]; sum * 100 > all }).unwrap_or(0) as f32 / 255.0 };
    if all == 0 { return (0.0, 1.0) }
    (find(Box::new(0..256)).min(0.2), find(Box::new((0..256).rev())).max(0.7))
}

/// Lines that fit into `width` with letters of this size.
fn lines(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut out = vec![];
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            let longer = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
            if !line.is_empty() && long(&longer, size) > width { out.push(std::mem::replace(&mut line, word.to_owned())); } else { line = longer; }
        }
        out.push(line);
    }
    out
}

fn long(text: &str, size: f32) -> f32 {
    let font = font(true).as_scaled(PxScale::from(size));
    let mut last = None;
    text.chars().map(|c| { let g = font.glyph_id(c); let gap = last.map_or(0.0, |l| font.kern(l, g)); last = Some(g); gap + font.h_advance(g) }).sum()
}

/// How words are written. `size` is percent of the height, `down` is 0 for the top and 100 for the bottom.
#[derive(Debug, Clone, Copy)]
pub struct Ink { pub size: u32, pub down: u32, pub color: [u8; 3], pub band: Option<[u8; 3]> }

pub fn words(picture: &mut RgbaImage, text: &str, ink: Ink) {
    let (w, h) = (picture.width() as f32, picture.height() as f32);
    let (margin, mut size) = (w.min(h) * 0.06, h * ink.size as f32 / 100.0);
    // Smaller, until the longest word and all lines fit.
    let rows = loop {
        let rows = lines(text, size, w - 2.0 * margin);
        if size < 8.0 || (rows.iter().all(|r| long(r, size) <= w - 2.0 * margin) && rows.len() as f32 * size * 1.2 <= h * 0.9) { break rows }
        size *= 0.92;
    };
    let tall = rows.len() as f32 * size * 1.2;
    let top = margin + (h - 2.0 * margin - tall).max(0.0) * ink.down.min(100) as f32 / 100.0;
    if let Some(band) = ink.band {
        let (from, to) = ((top - margin * 0.6).max(0.0) as u32, ((top + tall + margin * 0.6) as u32).min(picture.height()));
        for y in from..to { for x in 0..picture.width() { let [r, g, b] = band; picture.put_pixel(x, y, Rgba([r, g, b, 255])); } }
    }
    let scaled = font(true).as_scaled(PxScale::from(size));
    for (n, row) in rows.iter().enumerate() {
        let (mut x, y) = ((w - long(row, size)) / 2.0, top + n as f32 * size * 1.2 + (size * 1.2 + scaled.ascent() + scaled.descent()) / 2.0);
        let mut last = None;
        for c in row.chars() {
            let id = scaled.glyph_id(c);
            x += last.map_or(0.0, |l| scaled.kern(l, id));
            last = Some(id);
            if let Some(outline) = scaled.outline_glyph(id.with_scale_and_position(PxScale::from(size), ab_glyph::point(x, y))) {
                let at = outline.px_bounds().min;
                outline.draw(|gx, gy, share| {
                    let (px, py) = (at.x as i64 + i64::from(gx), at.y as i64 + i64::from(gy));
                    if px < 0 || py < 0 || px >= i64::from(picture.width()) || py >= i64::from(picture.height()) { return }
                    let p = picture.get_pixel_mut(px as u32, py as u32);
                    for c in 0..3 { p[c] = mix(p[c], ink.color[c], share.min(1.0)); }
                    p[3] = p[3].max((share.min(1.0) * 255.0) as u8);
                });
            }
            x += scaled.h_advance(id);
        }
    }
}

/// `size` is percent of the width. The corners are "top left" and so on.
pub fn logo(picture: &mut RgbaImage, logo: &RgbaImage, size: u32, right: bool, bottom: bool) {
    let (w, h) = picture.dimensions();
    let wide = (w * size.clamp(3, 60) / 100).max(1);
    let scale = (wide as f32 / logo.width().max(1) as f32).min(h as f32 * 0.3 / logo.height().max(1) as f32);
    let small = resize(logo, ((logo.width() as f32 * scale) as u32).max(1), ((logo.height() as f32 * scale) as u32).max(1));
    let margin = w.min(h) / 25;
    let x = if right { w.saturating_sub(small.width() + margin) } else { margin };
    let y = if bottom { h.saturating_sub(small.height() + margin) } else { margin };
    imageops::overlay(picture, &small, i64::from(x), i64::from(y));
}

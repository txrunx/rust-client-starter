//! Opens the squeezed pictures, and sees where something moves.

use image::RgbImage;
use rusty_h264::YuvFrame;

enum Kind { H264(Box<rusty_h264::Decoder>), H265(Box<rusty_h265::Decoder>) }

/// Opens the pictures of one camera, in the order they come.
pub struct Opener { kind: Kind, is_h265: bool, needs_key: bool }

impl Opener {
    pub fn new(is_h265: bool) -> Opener { Opener { kind: if is_h265 { Kind::H265(Box::new(rusty_h265::Decoder::new())) } else { Kind::H264(Box::default()) }, is_h265, needs_key: true } }

    /// After a gap, everything until the next key picture is left out.
    pub fn skip(&mut self) { self.needs_key = true; }

    pub fn open(&mut self, data: &[u8], is_key: bool) -> Option<YuvFrame> {
        if self.needs_key { if !is_key { return None } *self = Opener { needs_key: false, ..Opener::new(self.is_h265) }; }
        let frame = match &mut self.kind {
            Kind::H264(d) => d.decode(data).ok().flatten(),
            Kind::H265(d) => { let _ = d.push_annexb(data, None); let mut last = None; while let Ok(f) = d.next_frame() { last = Some(f); } last.and_then(|f| from_h265(&f)) }
        }?;
        (frame.is_valid() && frame.width >= 16 && frame.height >= 16).then_some(frame)
    }
}

fn from_h265(f: &rusty_h265::Frame) -> Option<YuvFrame> {
    let p = &f.picture;
    if p.chroma_format_idc != 1 { return None }
    let (left, top, _, _) = p.crop;
    let less = p.bit_depth_luma.saturating_sub(8);
    let plane = |n: usize, w: usize, h: usize, x0: usize, y0: usize| -> Vec<u8> {
        let from = &p.planes[n];
        (0..h).flat_map(|y| from.data[(y0 + y) * from.stride + x0..][..w].iter().map(|v| (*v >> less).min(255) as u8)).collect()
    };
    let (w, h) = (f.width, f.height);
    Some(YuvFrame { width: w, height: h, y: plane(0, w, h, left, top), u: plane(1, w.div_ceil(2), h.div_ceil(2), left / 2, top / 2), v: plane(2, w.div_ceil(2), h.div_ceil(2), left / 2, top / 2) })
}

/// The picture in colours, at most `wide` points wide.
pub fn colours(f: &YuvFrame, wide: usize) -> RgbImage {
    let w = f.width.min(wide).max(1);
    let h = (f.height * w / f.width).max(1);
    let half = f.width.div_ceil(2);
    // A few points for each new one, so that thin things don't disappear.
    let n = (f.width / w).clamp(1, 4);
    let mut out = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let sy = y * f.height / h;
        for x in 0..w {
            let sx = x * f.width / w;
            let mut light = 0i32;
            for dy in 0..n { let row = (sy + dy).min(f.height - 1) * f.width; for dx in 0..n { light += i32::from(f.y[row + (sx + dx).min(f.width - 1)]); } }
            let light = (light / (n * n) as i32 - 16) * 298;
            let at = sy / 2 * half + sx / 2;
            let (u, v) = (i32::from(f.u[at]) - 128, i32::from(f.v[at]) - 128);
            for c in [light + 459 * v, light - 55 * u - 136 * v, light + 541 * u] { out.push(((c + 128) >> 8).clamp(0, 255) as u8); }
        }
    }
    RgbImage::from_raw(w as u32, h as u32, out).unwrap_or_default()
}

/// From a colour picture to one that can be squeezed. The sides get even.
pub fn frame(p: &RgbImage) -> YuvFrame {
    let (w, h) = (p.width() as usize & !1, p.height() as usize & !1);
    let at = |x: usize, y: usize| p.get_pixel(x as u32, y as u32).0.map(i32::from);
    let mut y_plane = Vec::with_capacity(w * h);
    for y in 0..h { for x in 0..w { let [r, g, b] = at(x, y); y_plane.push((((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8); } }
    let (mut u, mut v) = (vec![], vec![]);
    for y in 0..h / 2 { for x in 0..w / 2 {
        let [r, g, b] = at(x * 2, y * 2);
        u.push((((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128) as u8);
        v.push((((112 * r - 102 * g - 10 * b + 128) >> 8) + 128) as u8);
    } }
    YuvFrame { width: w, height: h, y: y_plane, u, v }
}

/// How finely movement is seen.
pub const CELLS: (usize, usize) = (64, 36);
const FINE: usize = 3;
/// How much lighter or darker a point gets before it counts.
const STEP: f32 = 14.0;

/// A place on the picture: left, top, right, bottom, each from 0 to 1.
pub type Place = [f32; 4];

/// Remembers what the place usually looks like.
#[derive(Default)]
pub struct Motion { usual: Vec<f32>, /** The cells where something moved since `rest`. */ stirred: Vec<bool> }

impl Motion {
    /// Where something is different from usual. Nothing on the first picture, and when only the light changes.
    pub fn see(&mut self, f: &YuvFrame) -> Option<Place> {
        let (w, h) = (CELLS.0 * FINE, CELLS.1 * FINE);
        let now = small(f, w, h);
        if self.usual.len() != now.len() { self.usual = now.iter().map(|v| f32::from(*v)).collect(); return None }
        // A cloud makes everything darker at once. That is taken out first.
        let mut steps: Vec<f32> = now.iter().zip(&self.usual).map(|(n, u)| f32::from(*n) - u).collect();
        let mut sorted: Vec<f32> = steps.iter().step_by(7).copied().collect();
        let middle = sorted.len() / 2;
        let shift = *sorted.select_nth_unstable_by(middle, f32::total_cmp).1;
        for s in &mut steps { *s -= shift; }
        let mut cells = vec![0u8; CELLS.0 * CELLS.1];
        for (i, s) in steps.iter().enumerate() { if s.abs() > STEP { cells[i / w / FINE * CELLS.0 + i % w / FINE] += 1; } }
        // Something that stays gets usual within about half a minute.
        for (u, n) in self.usual.iter_mut().zip(&now) { let d = f32::from(*n) - *u; *u += d * 0.02 + d.signum() * d.abs().min(0.3); }
        let hit: Vec<usize> = (0..cells.len()).filter(|i| cells[*i] >= 3).collect();
        // One cell alone is rain, a leaf or noise.
        let hit: Vec<usize> = hit.iter().copied().filter(|i| { let (x, y) = (i % CELLS.0, i / CELLS.0); hit.iter().any(|j| j != i && (j % CELLS.0).abs_diff(x) <= 1 && (j / CELLS.0).abs_diff(y) <= 1) }).collect();
        if hit.len() > cells.len() * 7 / 10 { self.usual.clear(); return None }
        if hit.len() < 3 { return None }
        self.stirred.resize(cells.len(), false);
        for i in &hit { self.stirred[*i] = true; }
        let edge = |all: &mut dyn Iterator<Item = usize>| { let all: Vec<_> = all.collect(); (all.iter().min().copied().unwrap_or(0), all.iter().max().copied().unwrap_or(0) + 1) };
        let (left, right) = edge(&mut hit.iter().map(|i| i % CELLS.0));
        let (top, bottom) = edge(&mut hit.iter().map(|i| i / CELLS.0));
        Some([left as f32 / CELLS.0 as f32, top as f32 / CELLS.1 as f32, right as f32 / CELLS.0 as f32, bottom as f32 / CELLS.1 as f32])
    }
}

impl Motion {
    /// Whether something moved at this place since `rest`, or only near it.
    pub fn is_at(&self, at: &Place) -> bool {
        let cell = |v: f32, n: usize| ((v.max(0.0) * n as f32) as usize).min(n - 1);
        let (mut hit, mut all) = (0, 0);
        for y in cell(at[1], CELLS.1)..=cell(at[3], CELLS.1) { for x in cell(at[0], CELLS.0)..=cell(at[2], CELLS.0) { all += 1; hit += usize::from(self.stirred.get(y * CELLS.0 + x) == Some(&true)); } }
        hit * 4 >= all
    }
    pub fn rest(&mut self) { self.stirred.clear(); }
}

fn small(f: &YuvFrame, w: usize, h: usize) -> Vec<u8> {
    let (nx, ny) = ((f.width / w).clamp(1, 6), (f.height / h).clamp(1, 6));
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h { for x in 0..w {
        let (sx, sy) = (x * f.width / w, y * f.height / h);
        let mut sum = 0;
        for dy in 0..ny { for dx in 0..nx { sum += usize::from(f.y[(sy + dy).min(f.height - 1) * f.width + (sx + dx).min(f.width - 1)]); } }
        out.push((sum / (nx * ny)) as u8);
    } }
    out
}

/// The part of the picture that is looked at closely: a square around the movement, not smaller than `least` points.
pub fn around(p: &RgbImage, place: Place, least: u32) -> (RgbImage, Place) {
    let (w, h) = (p.width() as f32, p.height() as f32);
    let whole = (p.clone(), [0.0, 0.0, 1.0, 1.0]);
    let side = (((place[2] - place[0]) * w).max((place[3] - place[1]) * h) * 1.4).max(least as f32);
    if side >= w * 0.8 || (side >= h && side >= w * 0.6) { return whole }
    let (sw, sh) = (side.min(w), side.min(h));
    let left = ((place[0] + place[2]) / 2.0 * w - sw / 2.0).clamp(0.0, w - sw);
    let top = ((place[1] + place[3]) / 2.0 * h - sh / 2.0).clamp(0.0, h - sh);
    (image::imageops::crop_imm(p, left as u32, top as u32, sw as u32, sh as u32).to_image(), [left / w, top / h, (left + sw) / w, (top + sh) / h])
}

/// Whether the edge of the part cuts something off. The edge of the picture itself doesn't count.
pub fn is_cut(at: &Place, of: &Place) -> bool { (at[0] < 0.01 && of[0] > 0.0) || (at[1] < 0.01 && of[1] > 0.0) || (at[2] > 0.99 && of[2] < 0.999) || (at[3] > 0.99 && of[3] < 0.999) }

/// Draws a frame around something.
pub fn mark(p: &mut RgbImage, at: Place, colour: [u8; 3]) {
    let (w, h) = (p.width(), p.height());
    let thick = (w / 320).max(2);
    let x = |v: f32| ((v * w as f32) as u32).min(w - 1);
    let y = |v: f32| ((v * h as f32) as u32).min(h - 1);
    let (l, t, r, b) = (x(at[0]), y(at[1]), x(at[2]), y(at[3]));
    for n in 0..thick {
        for i in l..=r { for j in [(t + n).min(b), b.saturating_sub(n).max(t)] { p.put_pixel(i, j, image::Rgb(colour)); } }
        for j in t..=b { for i in [(l + n).min(r), r.saturating_sub(n).max(l)] { p.put_pixel(i, j, image::Rgb(colour)); } }
    }
}

/// Only the light, for tests that compare pictures.
#[cfg(test)]
pub fn light(f: &YuvFrame) -> image::GrayImage { image::GrayImage::from_raw(f.width as u32, f.height as u32, f.y.clone()).unwrap() }

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(light: u8) -> YuvFrame { YuvFrame { width: 640, height: 360, y: vec![light; 640 * 360], u: vec![128; 320 * 180], v: vec![128; 320 * 180] } }
    fn with_box(light: u8, left: usize) -> YuvFrame { let mut f = plain(light); for y in 100..200 { for x in left..left + 60 { f.y[y * 640 + x] = 230; } } f }
    fn used_to(f: &YuvFrame) -> Motion { let mut m = Motion::default(); m.see(f); m }

    #[test]
    fn a_still_picture_has_no_movement() { assert_eq!(used_to(&plain(100)).see(&plain(100)), None); }

    #[test]
    fn something_new_is_movement() {
        let at = used_to(&plain(100)).see(&with_box(100, 300)).unwrap();
        assert!((at[0] - 300.0 / 640.0).abs() < 0.03 && (at[3] - 200.0 / 360.0).abs() < 0.04, "{at:?}");
    }

    #[test]
    fn movement_is_only_where_something_moved() {
        let mut m = used_to(&plain(100));
        m.see(&with_box(100, 300));
        assert_eq!([m.is_at(&[0.47, 0.28, 0.56, 0.55]), m.is_at(&[0.6, 0.28, 0.7, 0.55])], [true, false]);
    }

    #[test]
    fn what_the_part_cuts_off_is_left_out() { assert_eq!([is_cut(&[0.0, 0.2, 0.3, 0.5], &[0.4, 0.4, 0.8, 0.8]), is_cut(&[0.0, 0.2, 0.3, 0.5], &[0.0, 0.0, 0.5, 0.5])], [true, false]); }

    #[test]
    fn a_cloud_is_no_movement() { assert_eq!(used_to(&with_box(120, 300)).see(&{ let mut f = with_box(120, 300); for v in &mut f.y { *v -= 40; } f }), None); }

    #[test]
    fn a_cloud_doesnt_hide_somebody() { assert!(used_to(&plain(120)).see(&with_box(80, 300)).is_some()); }

    #[test]
    fn what_stays_gets_usual() {
        let mut m = used_to(&plain(100));
        for _ in 0..150 { m.see(&with_box(100, 300)); }
        assert_eq!(m.see(&with_box(100, 300)), None);
    }

    #[test]
    fn a_single_point_is_noise() { assert_eq!(used_to(&plain(100)).see(&{ let mut f = plain(100); for y in 0..9 { for x in 0..9 { f.y[y * 640 + x] = 250; } } f }), None); }

    #[test]
    fn colours_come_back() {
        let p = RgbImage::from_pixel(64, 32, image::Rgb([200, 60, 30]));
        let back = colours(&frame(&p), 64).get_pixel(20, 20).0;
        assert!(back.iter().zip([200, 60, 30]).all(|(a, b)| a.abs_diff(b) < 6), "{back:?}");
    }

    #[test]
    fn large_pictures_get_smaller() { assert_eq!(colours(&plain(100), 320).dimensions(), (320, 180)); }

    #[test]
    fn the_close_look_is_around_the_movement() { assert_eq!(around(&RgbImage::new(1920, 1080), [0.5, 0.5, 0.55, 0.6], 416).0.dimensions(), (416, 416)); }

    #[test]
    fn a_large_movement_needs_the_whole_picture() { assert_eq!(around(&RgbImage::new(640, 360), [0.1, 0.1, 0.9, 0.9], 416).1, [0.0, 0.0, 1.0, 1.0]); }

    #[test]
    fn a_frame_is_drawn() { let mut p = RgbImage::new(640, 360); mark(&mut p, [0.25, 0.25, 0.75, 0.75], [255, 0, 0]); assert_eq!(p.get_pixel(160, 180).0, [255, 0, 0]); }

    #[test]
    fn pictures_open_again() {
        let e = rusty_h264::Encoder::new(rusty_h264::EncoderConfig::new(640, 360)).unwrap();
        let all = e.encode_all(&[plain(100), with_box(100, 300)]).unwrap();
        let mut o = Opener::new(false);
        o.open(&all[0], true);
        assert!(light(&o.open(&all[1], false).unwrap()).get_pixel(330, 150).0[0] > 200);
    }

    #[test]
    fn a_picture_that_builds_on_a_lost_one_is_left_out() { assert!(Opener::new(false).open(&[0, 0, 0, 1, 0x41, 1, 2, 3], false).is_none()); }
}

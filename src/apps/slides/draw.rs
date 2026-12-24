//! Lays out a slide once, in points on a page of 960 x 540. The web page, the PDF and the PowerPoint file are all made from this.

use super::{Kind, Look, Slide};
use crate::paper::{width, wrap};
use crate::ui::ink_on;
use maud::{html, Markup};

pub const WIDTH: f32 = 960.0;
pub const HEIGHT: f32 = 540.0;
const EDGE: f32 = 56.0;
const INK: &str = "#1b1f27";
const SOFT: &str = "#626a78";
const PALE: &str = "#eef0f4";
/// Height of a line, for letters of size 1.
pub const LINE: f32 = 1.2;
const FOOT: f32 = 500.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Side { Left, Right }

#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub left: f32,
    pub top: f32,
    pub wide: f32,
    pub size: f32,
    pub bold: bool,
    pub color: String,
    pub side: Side,
    pub paragraphs: Vec<String>,
    /// Each paragraph gets a point in this colour.
    pub points: Option<String>,
    pub is_title: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Table { pub left: f32, pub top: f32, pub wides: Vec<f32>, pub talls: Vec<f32>, pub rows: Vec<Vec<String>>, pub size: f32, pub color: String }

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Box { left: f32, top: f32, wide: f32, tall: f32, color: String },
    Text(Text),
    Table(Table),
    Logo { left: f32, top: f32, wide: f32, tall: f32 },
}

pub struct Drawn {
    pub shapes: Vec<Shape>,
    /// There is more text than the slide has room for.
    pub is_full: bool,
}

impl Text {
    fn new(left: f32, top: f32, wide: f32, size: f32, color: &str, text: &str) -> Self {
        Self { left, top, wide, size, bold: false, color: color.into(), side: Side::Left, paragraphs: vec![text.into()], points: None, is_title: false }
    }
    fn bold(mut self) -> Self { self.bold = true; self }
    fn side(mut self, side: Side) -> Self { self.side = side; self }

    pub fn indent(&self) -> f32 { if self.points.is_some() { self.size * 1.1 } else { 0.0 } }
    /// The space above each point but the first.
    pub fn gap(&self) -> f32 { if self.points.is_some() { self.size * 0.45 } else { 0.0 } }

    /// Lines with their distance from the top, and whether a point stands before them.
    pub fn lines(&self) -> Vec<(f32, bool, String)> {
        let (mut out, mut y) = (Vec::new(), 0.0);
        for (n, p) in self.paragraphs.iter().enumerate() {
            if n > 0 { y += self.gap(); }
            for (i, line) in wrap(p, self.wide - self.indent(), self.size, self.bold).into_iter().enumerate() {
                out.push((y, i == 0 && self.points.is_some(), line));
                y += self.size * LINE;
            }
        }
        out
    }

    pub fn tall(&self) -> f32 { self.lines().last().map_or(0.0, |l| l.0 + self.size * LINE) }

    /// The largest letters that fit into this height.
    fn fit(mut self, sizes: &[f32], tall: f32, is_full: &mut bool) -> Self {
        for size in sizes {
            self.size = *size;
            if self.tall() <= tall { return self }
        }
        *is_full = true;
        self
    }
}

fn lines(text: &str) -> Vec<String> { text.lines().map(|l| l.trim().trim_start_matches(['•', '*']).trim_start_matches("- ").trim().to_owned()).filter(|l| !l.is_empty()).collect() }

/// "Label: 12 %" -> ("Label", "12 %")
fn pair(line: &str) -> (String, String) { line.rsplit_once(':').map_or((line.to_owned(), String::new()), |(a, b)| (a.trim().to_owned(), b.trim().to_owned())) }

/// The number in "€ 1,200.50 per month".
fn number(text: &str) -> Option<f64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let digits: String = text[start..].chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',')).collect();
    let digits = digits.trim_end_matches(['.', ',']);
    // The last sign is the decimal one, unless exactly three digits follow a comma.
    let plain = match digits.rfind(['.', ',']) {
        Some(at) if digits.len() - at - 1 == 3 && (digits[at..].starts_with(',') || digits.matches('.').count() > 1) => digits.replace(['.', ','], ""),
        Some(at) => format!("{}.{}", digits[..at].replace(['.', ','], ""), &digits[at + 1..]),
        None => digits.to_owned(),
    };
    let value: f64 = plain.parse().ok()?;
    Some(if text[..start].trim_end().ends_with(['-', '−']) { -value } else { value })
}

fn title(slide: &Slide, out: &mut Vec<Shape>, is_full: &mut bool, look: &Look) -> f32 {
    let text = Text { is_title: true, ..Text::new(EDGE, 40.0, WIDTH - 2.0 * EDGE, 0.0, INK, &slide.title).bold() }.fit(&[32.0, 28.0, 24.0], 82.0, is_full);
    let bottom = 40.0 + text.tall();
    out.push(Shape::Text(text));
    out.push(Shape::Box { left: EDGE, top: bottom + 8.0, wide: 54.0, tall: 4.0, color: look.color.clone() });
    bottom + 36.0
}

fn foot(look: &Look, number: usize, out: &mut Vec<Shape>) {
    let shown = [look.foot.as_str(), &number.to_string()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ");
    out.push(Shape::Text(Text::new(EDGE, FOOT, 500.0, 11.0, SOFT, &shown)));
    if let Some((w, h)) = look.logo {
        let (wide, tall) = into(w, h, 120.0, 30.0);
        out.push(Shape::Logo { left: WIDTH - EDGE - wide, top: FOOT + 6.0 - tall / 2.0, wide, tall });
    }
}

/// The size of a picture that has to fit into a space.
fn into(w: u32, h: u32, wide: f32, tall: f32) -> (f32, f32) {
    let scale = (wide / w.max(1) as f32).min(tall / h.max(1) as f32);
    (w as f32 * scale, h as f32 * scale)
}

const SIZES: [f32; 8] = [30.0, 27.0, 24.0, 22.0, 20.0, 18.0, 16.0, 14.0];

pub fn draw(slide: &Slide, look: &Look, place: usize) -> Drawn {
    let (mut out, mut is_full) = (Vec::new(), false);
    let room = WIDTH - 2.0 * EDGE;
    let points = |left: f32, top: f32, wide: f32, text: Vec<String>, sizes: &[f32], is_full: &mut bool| {
        // One line alone is a sentence, not a list.
        let point = (text.len() > 1).then(|| look.color.clone());
        Text { paragraphs: text, points: point, ..Text::new(left, top, wide, 0.0, INK, "") }.fit(sizes, FOOT - 22.0 - top, is_full)
    };
    match slide.kind {
        Kind::Title => {
            let ink = ink_on(&look.color);
            out.push(Shape::Box { left: 0.0, top: 0.0, wide: WIDTH, tall: 440.0, color: look.color.clone() });
            let head = Text { is_title: true, ..Text::new(EDGE, 0.0, room, 0.0, ink, &slide.title).bold() }.fit(&[52.0, 44.0, 38.0, 32.0], 190.0, &mut is_full);
            let more = Text { paragraphs: lines(&slide.text), ..Text::new(EDGE, 0.0, room, 0.0, ink, "") }.fit(&[24.0, 20.0, 16.0], 110.0, &mut is_full);
            let top = (440.0 - head.tall() - 20.0 - more.tall()) / 2.0;
            let below = top + head.tall() + 20.0;
            out.extend([Shape::Text(Text { top, ..head }), Shape::Text(Text { top: below, ..more })]);
            out.push(Shape::Text(Text::new(EDGE, 482.0, 500.0, 14.0, SOFT, &look.foot)));
            if let Some((w, h)) = look.logo {
                let (wide, tall) = into(w, h, 200.0, 56.0);
                out.push(Shape::Logo { left: WIDTH - EDGE - wide, top: 490.0 - tall / 2.0, wide, tall });
            }
            return Drawn { shapes: clean(out), is_full };
        }
        Kind::Points => {
            let top = title(slide, &mut out, &mut is_full, look);
            out.push(Shape::Text(points(EDGE, top, room, lines(&slide.text), &SIZES, &mut is_full)));
        }
        Kind::Two => {
            let top = title(slide, &mut out, &mut is_full, look);
            let wide = (room - 40.0) / 2.0;
            let sides: Vec<(String, Vec<String>)> = [&slide.text, &slide.more].map(|t| { let mut all = lines(t); let head = if all.is_empty() { String::new() } else { all.remove(0) }; (head, all) }).into();
            // Both sides get letters of the same size.
            let bodies: Vec<Text> = sides.iter().map(|s| points(0.0, top + 60.0, wide - 40.0, s.1.clone(), &SIZES[3..], &mut is_full)).collect();
            let size = bodies.iter().map(|b| b.size).fold(f32::MAX, f32::min);
            for (n, (body, (head, _))) in bodies.into_iter().zip(&sides).enumerate() {
                let left = EDGE + n as f32 * (wide + 40.0);
                out.push(Shape::Box { left, top, wide, tall: FOOT - 14.0 - top, color: PALE.into() });
                out.push(Shape::Box { left, top, wide, tall: 4.0, color: look.color.clone() });
                out.push(Shape::Text(Text::new(left + 20.0, top + 18.0, wide - 40.0, 0.0, INK, head).bold().fit(&[24.0, 20.0, 17.0, 14.0], 30.0, &mut is_full)));
                out.push(Shape::Text(Text { left: left + 20.0, size, ..body }));
            }
        }
        Kind::Table => {
            let top = title(slide, &mut out, &mut is_full, look);
            if let Some(table) = table(&slide.text, look, top, room, &mut is_full) { out.push(Shape::Table(table)); }
        }
        Kind::Bars => {
            let top = title(slide, &mut out, &mut is_full, look);
            bars(&slide.text, look, top, room, &mut out, &mut is_full);
        }
        Kind::Number => {
            let top = title(slide, &mut out, &mut is_full, look);
            let all = lines(&slide.text);
            is_full |= all.len() > 3;
            let count = all.len().clamp(1, 3);
            let wide = (room - 30.0 * (count - 1) as f32) / count as f32;
            for (n, line) in all.iter().take(3).enumerate() {
                let ((label, value), left) = (pair(line), EDGE + n as f32 * (wide + 30.0));
                let color = if ink_on(&look.color) == "#ffffff" { look.color.as_str() } else { INK };
                out.push(Shape::Text(Text::new(left, top + 50.0, wide, 0.0, color, &value).bold().fit(&[72.0, 60.0, 48.0, 36.0, 28.0], 90.0, &mut is_full)));
                out.push(Shape::Text(Text::new(left, top + 150.0, wide, 0.0, INK, &label).fit(&[22.0, 18.0, 16.0], 130.0, &mut is_full)));
            }
        }
        Kind::Quote => {
            let text = Text { paragraphs: vec![slide.text.trim().to_owned()], is_title: slide.title.is_empty(), ..Text::new(EDGE + 40.0, 0.0, room - 80.0, 0.0, INK, "") }.fit(&[36.0, 30.0, 26.0, 22.0, 18.0], 270.0, &mut is_full);
            let top = (FOOT - 60.0 - text.tall()) / 2.0;
            let below = top + text.tall() + 22.0;
            out.push(Shape::Box { left: EDGE, top, wide: 6.0, tall: text.tall(), color: look.color.clone() });
            out.push(Shape::Text(Text { top, ..text }));
            out.push(Shape::Text(Text::new(EDGE + 40.0, below, room - 80.0, 18.0, SOFT, slide.more.trim())));
        }
    }
    foot(look, place, &mut out);
    Drawn { shapes: clean(out), is_full }
}

fn clean(shapes: Vec<Shape>) -> Vec<Shape> { shapes.into_iter().filter(|s| !matches!(s, Shape::Text(t) if t.paragraphs.iter().all(|p| p.trim().is_empty()))).collect() }

pub fn cells(text: &str) -> Vec<Vec<String>> {
    let is_rule = |r: &Vec<String>| r.iter().all(|c| !c.is_empty() && c.chars().all(|c| matches!(c, '-' | ':')));
    let mut rows: Vec<Vec<String>> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| {
        let l = l.trim();
        l.strip_prefix('|').unwrap_or(l).trim_end_matches('|').split('|').map(|c| c.trim().to_owned()).collect()
    }).filter(|r| !is_rule(r)).collect();
    let most = rows.iter().map(Vec::len).max().unwrap_or(0).min(8);
    rows.iter_mut().for_each(|r| r.resize(most, String::new()));
    rows
}

fn table(text: &str, look: &Look, top: f32, room: f32, is_full: &mut bool) -> Option<Table> {
    let rows = cells(text);
    let count = rows.first()?.len();
    let mut last = None;
    for size in [20.0, 18.0, 16.0, 14.0, 12.0, 10.0] {
        // Wide columns give room to the others, but no column gets less than its longest word needs.
        let pad = size * 1.2;
        let least: Vec<f32> = (0..count).map(|c| rows.iter().enumerate().flat_map(|(n, r)| r[c].split_whitespace().map(move |w| width(w, size, n == 0))).fold(0.0, f32::max) + pad).collect();
        let whole: Vec<f32> = (0..count).map(|c| rows.iter().enumerate().map(|(n, r)| width(&r[c], size, n == 0)).fold(0.0, f32::max) + pad).collect();
        let (needed, wished): (f32, f32) = (least.iter().sum(), whole.iter().sum());
        let share = if wished <= room { 1.0 } else { ((room - needed) / (wished - needed).max(1.0)).clamp(0.0, 1.0) };
        let mut wides: Vec<f32> = least.iter().zip(&whole).map(|(l, w)| l + (w - l) * share).collect();
        let stretch = room / wides.iter().sum::<f32>();
        wides.iter_mut().for_each(|w| *w *= stretch);
        let talls: Vec<f32> = rows.iter().enumerate().map(|(n, r)| r.iter().zip(&wides).map(|(c, w)| wrap(c, w - pad, size, n == 0).len().max(1)).max().unwrap_or(1) as f32 * size * LINE + size * 0.9).collect();
        let fits = needed <= room && talls.iter().sum::<f32>() <= FOOT - 14.0 - top;
        last = Some(Table { left: EDGE, top, wides, talls, rows: rows.clone(), size, color: look.color.clone() });
        if fits { return last }
    }
    *is_full = true;
    last
}

fn bars(text: &str, look: &Look, top: f32, room: f32, out: &mut Vec<Shape>, is_full: &mut bool) {
    let all: Vec<(String, String, f64)> = lines(text).iter().map(|l| { let (label, value) = pair(l); let n = number(&value).unwrap_or(0.0).max(0.0); (label, value, n) }).collect();
    let most = all.iter().map(|b| b.2).fold(0.0, f64::max);
    if most <= 0.0 { return }
    *is_full |= all.len() > 12;
    let all = &all[..all.len().min(12)];
    let step = ((FOOT - 20.0 - top) / all.len() as f32).min(78.0);
    let size = (step * 0.36).clamp(12.0, 20.0);
    let names = all.iter().map(|b| width(&b.0, size, false)).fold(0.0, f32::max).min(room * 0.35) + 16.0;
    let values = all.iter().map(|b| width(&b.1, size, true)).fold(0.0, f32::max) + 14.0;
    for (n, (label, value, amount)) in all.iter().enumerate() {
        let (middle, long) = (top + (n as f32 + 0.5) * step, ((amount / most) as f32 * (room - names - values)).max(2.0));
        // A long name takes two lines.
        let name = Text::new(EDGE, 0.0, names - 16.0, size, INK, label).fit(&[size, size * 0.85, size * 0.7], step, is_full);
        out.push(Shape::Text(Text { top: middle - name.tall() / 2.0, ..name }));
        out.push(Shape::Box { left: EDGE + names, top: middle - step * 0.3, wide: long, tall: step * 0.6, color: look.color.clone() });
        out.push(Shape::Text(Text::new(EDGE + names + long + 10.0, middle - size * LINE / 2.0, values, size, INK, value).bold()));
    }
}

/// Tables as boxes and texts, for places that don't know tables.
pub fn flat(shapes: &[Shape]) -> Vec<Shape> {
    let mut out = Vec::new();
    for shape in shapes {
        let Shape::Table(t) = shape else { out.push(shape.clone()); continue };
        let mut top = t.top;
        for (n, (row, tall)) in t.rows.iter().zip(&t.talls).enumerate() {
            let color = if n == 0 { &t.color } else if n % 2 == 0 { PALE } else { "#ffffff" };
            out.push(Shape::Box { left: t.left, top, wide: t.wides.iter().sum(), tall: *tall, color: color.into() });
            let mut left = t.left;
            for (c, (cell, wide)) in row.iter().zip(&t.wides).enumerate() {
                let text = Text::new(left + t.size * 0.6, top + t.size * 0.45, wide - t.size * 1.2, t.size, if n == 0 { ink_on(&t.color) } else { INK }, cell).side(if is_right(t, c) { Side::Right } else { Side::Left });
                out.push(Shape::Text(if n == 0 { text.bold() } else { text }));
                left += wide;
            }
            top += tall;
        }
    }
    clean(out)
}

/// Columns of numbers stand on the right.
pub fn is_right(t: &Table, column: usize) -> bool {
    let is_number = |c: &str| number(c).is_some() && c.chars().filter(|c| c.is_alphabetic()).count() <= 3;
    t.rows.len() > 1 && t.rows[1..].iter().all(|r| r[column].is_empty() || is_number(&r[column])) && t.rows[1..].iter().any(|r| !r[column].is_empty())
}

pub fn row_color(row: usize, t: &Table) -> &str { if row == 0 { &t.color } else if row % 2 == 0 { PALE } else { "#ffffff" } }
pub fn row_ink(row: usize, t: &Table) -> &str { if row == 0 { ink_on(&t.color) } else { INK } }

/// The slide as a picture in the page. `logo` is its address.
pub fn svg(slide: &Slide, look: &Look, place: usize, logo: &str) -> Markup {
    let shapes = flat(&draw(slide, look, place).shapes);
    html! { svg class="slide" viewBox={ "0 0 " (WIDTH) " " (HEIGHT) } role="img" aria-label={ "Slide " (place) ": " (slide.title) } {
        rect width=(WIDTH) height=(HEIGHT) fill="#ffffff" {}
        @for shape in &shapes { @match shape {
            Shape::Box { left, top, wide, tall, color } => { rect x=(left) y=(top) width=(wide) height=(tall) fill=(color) {} }
            Shape::Logo { left, top, wide, tall } => { image href=(logo) x=(left) y=(top) width=(wide) height=(tall) {} }
            Shape::Text(t) => { @for (down, has_point, line) in t.lines() {
                @let base = t.top + down + t.size * 0.95;
                @if has_point { circle cx=(t.left + t.size * 0.3) cy=(base - t.size * 0.33) r=(t.size * 0.16) fill=(t.points.as_deref().unwrap_or(INK)) {} }
                @let (x, anchor) = match t.side { Side::Left => (t.left + t.indent(), "start"), Side::Right => (t.left + t.wide, "end") };
                text x=(x) y=(base) font-size=(t.size) font-weight=(if t.bold { "700" } else { "400" }) fill=(t.color) text-anchor=(anchor) { (line) }
            } }
            Shape::Table(_) => {}
        } }
    } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(kind: Kind, text: &str) -> Slide { Slide { kind, title: "Results".into(), text: text.into(), ..Slide::default() } }
    fn body(slide: &Slide) -> Text { draw(slide, &Look::default(), 1).shapes.into_iter().find_map(|s| match s { Shape::Text(t) if !t.is_title => Some(t), _ => None }).unwrap() }

    #[test]
    fn long_text_gets_smaller_letters() {
        assert!(body(&slide(Kind::Points, &"A point that is long enough for a whole line of this slide, and more\n".repeat(12))).size < 24.0);
    }

    #[test]
    fn too_much_text_is_noticed() {
        assert!(draw(&slide(Kind::Points, &"A point\n".repeat(60)), &Look::default(), 1).is_full);
    }

    #[test]
    fn a_table_fills_the_width() {
        let Some(Shape::Table(t)) = draw(&slide(Kind::Table, "Item | Price\nChair | 40"), &Look::default(), 1).shapes.into_iter().find(|s| matches!(s, Shape::Table(_))) else { panic!() };
        assert_eq!(t.wides.iter().sum::<f32>().round(), WIDTH - 2.0 * EDGE);
    }

    #[test]
    fn the_longest_bar_is_the_largest_number() {
        let wides: Vec<f32> = draw(&slide(Kind::Bars, "May: 1,200\nJune: 2,400"), &Look::default(), 1).shapes.iter().filter_map(|s| if let Shape::Box { wide, tall, .. } = s { (*tall > 10.0).then_some(*wide) } else { None }).collect();
        assert!((wides[1] / wides[0] - 2.0).abs() < 0.01);
    }

    #[test]
    fn numbers_are_read_in_both_ways_of_writing() {
        assert_eq!(["€ 1.234,50", "1,234.50", "12 %", "1,200", "3.5 million"].map(|t| number(t).unwrap()), [1234.5, 1234.5, 12.0, 1200.0, 3.5]);
    }

    #[test]
    fn signs_in_a_text_stay_text() {
        assert!(svg(&slide(Kind::Points, "a < b"), &Look::default(), 1, "").into_string().contains("a &lt; b"));
    }
}

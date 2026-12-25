//! A drawing with three views and sizes on an A4 page, for the web page and as PDF.

use super::shape::{short, Solid, Toward};
use super::view::{lines, Eye};
use crate::paper;
use encoding_rs::WINDOWS_1252;
use maud::{html, Markup};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

pub const WIDE: f32 = 842.0;
pub const TALL: f32 = 595.0;
const COLUMN: f32 = 622.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pen { Edge, Hidden, Thin }

enum Ink { Line([f32; 4], Pen), Text { x: f32, y: f32, size: f32, bold: bool, text: String } }

pub struct Sheet { inks: Vec<Ink> }

/// What stands at the side of the drawing.
pub struct About<'a> { pub name: &'a str, pub company: &'a str, pub material: &'a str, pub date: &'a str, pub note: &'a str }

struct Pad { inks: Vec<Ink> }

impl Pad {
    fn line(&mut self, x: f32, y: f32, u: f32, v: f32, pen: Pen) { self.inks.push(Ink::Line([x, y, u, v], pen)); }
    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, text: &str) { self.inks.push(Ink::Text { x, y, size, bold, text: text.to_owned() }); }
    fn middle(&mut self, x: f32, y: f32, size: f32, text: &str) { self.text(x - paper::width(text, size, false) / 2.0, y, size, false, text); }

    /// A size with a line and two ticks, along the bottom of something.
    fn along(&mut self, from: f32, to: f32, edge: f32, value: f64) {
        let y = edge + 16.0;
        for x in [from, to] { self.line(x, edge + 3.0, x, y + 3.0, Pen::Thin); self.line(x - 2.5, y + 2.5, x + 2.5, y - 2.5, Pen::Thin); }
        self.line(from, y, to, y, Pen::Thin);
        self.middle((from + to) / 2.0, y + 11.0, 9.0, &short(value));
    }

    /// The same along the left side.
    fn beside(&mut self, from: f32, to: f32, edge: f32, value: f64) {
        let x = edge - 16.0;
        for y in [from, to] { self.line(edge - 3.0, y, x - 3.0, y, Pen::Thin); self.line(x - 2.5, y + 2.5, x + 2.5, y - 2.5, Pen::Thin); }
        self.line(x, from, x, to, Pen::Thin);
        let text = short(value);
        self.text(x - 5.0 - paper::width(&text, 9.0, false), (from + to) / 2.0 + 3.0, 9.0, false, &text);
    }
}

/// The largest usual scale with which everything fits.
fn scale(room: [f64; 2], needed: [f64; 2]) -> (f64, String) {
    const POINT: f64 = 72.0 / 25.4;
    let fits = |by: f64| needed[0] * by * POINT <= room[0] && needed[1] * by * POINT <= room[1];
    for (a, b) in [(10, 1), (5, 1), (2, 1), (1, 1), (1, 2), (1, 5), (1, 10), (1, 20), (1, 50), (1, 100)] {
        let by = f64::from(a) / f64::from(b);
        if fits(by) || b == 100 { return (by * POINT, format!("{a}:{b}")) }
    }
    unreachable!("the last one is always taken")
}

/// Holes of one kind get the same letter: the letter, what it is, and where they are.
struct Group { letter: String, label: String, view: usize, places: Vec<[f64; 2]>, across: f64 }

fn groups(solid: &Solid, eyes: &[Eye; 3]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for h in &solid.holes {
        let view = match h.toward { Toward::Up | Toward::Down => 0, Toward::Front | Toward::Back => 1, Toward::Left | Toward::Right => 2 };
        let p = eyes[view].see(h.at);
        // Holes that were cut next to the part are not in it.
        if (0..3).any(|k| h.at[k] < solid.low[k] - 0.01 && view_axis(view) != k || h.at[k] > solid.high[k] + 0.01 && view_axis(view) != k) { continue }
        let place = [p[0], p[1]];
        match out.iter_mut().find(|g| g.view == view && g.label == h.label) {
            Some(g) => if !g.places.iter().any(|q| (q[0] - place[0]).abs() + (q[1] - place[1]).abs() < 0.01) { g.places.push(place) },
            None => { let n = out.len(); out.push(Group { letter: if n < 26 { char::from(b'A' + n as u8).to_string() } else { format!("Z{}", n - 25) }, label: h.label.clone(), view, places: vec![place], across: h.across }) }
        }
    }
    for g in &mut out { g.places.sort_by(|a, b| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0]))); }
    out
}
fn view_axis(view: usize) -> usize { [2, 1, 0][view] }

pub fn sheet(solid: &Solid, about: &About) -> Sheet {
    let mut pad = Pad { inks: vec![] };
    let [w, d, h] = solid.size();
    let eyes = [Eye::new(0.0, 90.0), Eye::new(0.0, 0.0), Eye::new(90.0, 0.0)];
    let (left, top, gap) = (84.0_f32, 52.0_f32, 62.0_f32);
    let (by, named) = scale([f64::from(COLUMN - left - gap - 24.0), f64::from(TALL - top - gap - 66.0)], [w + d, d + h]);
    let mm = |v: f64| (v * by) as f32;
    // Top view above the front view, right side next to it.
    let front = top + mm(d) + gap;
    let corners = [(left, top, d, "From above"), (left, front, h, "Front"), (left + mm(w) + gap, front, h, "Right side")];
    let low: Vec<[f64; 2]> = eyes.iter().map(|e| { let (a, b) = (e.see(solid.low), e.see(solid.high)); [a[0].min(b[0]), a[1].min(b[1])] }).collect();
    for (n, (x, y, tall, name)) in corners.iter().enumerate() {
        let place = |a: f64, b: f64| (x + mm(a - low[n][0]), y + mm(tall - (b - low[n][1])));
        let l = lines(solid, eyes[n]);
        for (all, pen) in [(&l.hidden, Pen::Hidden), (&l.seen, Pen::Edge)] {
            for [a, b, c, e] in all { let ((x, y), (u, v)) = (place(*a, *b), place(*c, *e)); pad.line(x, y, u, v, pen); }
        }
        pad.text(*x, y - 8.0, 8.0, false, name);
    }
    // The free corner shows the whole part.
    let (x, wide, tall) = (left + mm(w) + 40.0, COLUMN - 30.0 - left - mm(w) - 40.0, mm(d).max(90.0).min(front - top - 20.0));
    let l = lines(solid, Eye::new(30.0, 30.0)).seen;
    let range = |k: usize| l.iter().flat_map(|e| [e[k], e[k + 2]]).fold((f64::MAX, f64::MIN), |r, v| (r.0.min(v), r.1.max(v)));
    let ((x0, x1), (y0, y1)) = (range(0), range(1));
    let much = (f64::from(wide) / (x1 - x0).max(1e-6)).min(f64::from(tall) / (y1 - y0).max(1e-6)).min(by * 1.2);
    let place = |a: f64, b: f64| (x + wide / 2.0 + ((a - (x0 + x1) / 2.0) * much) as f32, top + tall / 2.0 - ((b - (y0 + y1) / 2.0) * much) as f32);
    for [a, b, c, e] in &l { let ((x, y), (u, v)) = (place(*a, *b), place(*c, *e)); pad.line(x, y, u, v, Pen::Edge); }
    pad.along(left, left + mm(w), front + mm(h), w);
    pad.along(corners[2].0, corners[2].0 + mm(d), front + mm(h), d);
    pad.beside(front, front + mm(h), left, h);
    pad.beside(top, top + mm(d), left, d);
    pad.line(COLUMN, 24.0, COLUMN, TALL - 24.0, Pen::Thin);
    let (x, room) = (COLUMN + 14.0, WIDE - COLUMN - 40.0);
    let mut y = 46.0;
    for line in paper::wrap(about.name, room, 14.0, true).iter().take(3) { pad.text(x, y, 14.0, true, line); y += 17.0; }
    y += 2.0;
    for (label, value) in [("Size", format!("{} × {} × {} mm", short(w), short(d), short(h))), ("Material", about.material.to_owned()), ("Scale", format!("{named} on A4")), ("Date", about.date.to_owned()), ("Made by", about.company.to_owned())] {
        if value.is_empty() { continue }
        pad.text(x, y, 8.0, false, label);
        for line in paper::wrap(&value, room - 48.0, 9.0, false).iter().take(2) { pad.text(x + 48.0, y, 9.0, false, line); y += 12.0; }
        y += 2.0;
    }
    let groups = groups(solid, &eyes);
    if !groups.is_empty() {
        y += 14.0;
        pad.text(x, y, 10.0, true, "Holes");
        y += 12.0;
        for line in paper::wrap("Middle of each hole, from the left and lower edge of its view, in mm.", room, 7.5, false) { pad.text(x, y, 7.5, false, &line); y += 10.0; }
        y += 4.0;
    }
    for g in &groups {
        let (cx, cy, tall, _) = corners[g.view];
        for p in &g.places {
            let (px, py) = (cx + mm(p[0] - low[g.view][0]), cy + mm(tall - (p[1] - low[g.view][1])));
            for (dx, dy) in [(4.0, 0.0), (0.0, 4.0)] { pad.line(px - dx, py - dy, px + dx, py + dy, Pen::Thin); }
            let out = mm(g.across / 2.0) * 0.72 + 2.0;
            pad.text(px + out, py - out, 8.0, true, &g.letter);
        }
        if y > TALL - 110.0 { continue }
        for line in paper::wrap(&format!("{}: {} × {}", g.letter, g.places.len(), g.label), room, 9.0, true) { pad.text(x, y, 9.0, true, &line); y += 11.0; }
        let mut all: Vec<String> = g.places.iter().take(12).map(|p| format!("{} / {}", short(p[0] - low[g.view][0]), short(p[1] - low[g.view][1]))).collect();
        if g.places.len() > 12 { all.push("…".into()); }
        for line in paper::wrap(&all.join(", "), room, 8.0, false) { pad.text(x, y, 8.0, false, &line); y += 10.0; }
        y += 6.0;
    }
    if !about.note.is_empty() {
        y += 8.0;
        for line in paper::wrap(about.note, room, 8.5, false) { if y < TALL - 50.0 { pad.text(x, y, 8.5, false, &line); y += 11.0; } }
    }
    pad.text(x, TALL - 28.0, 7.5, false, "All sizes in millimetres.");
    Sheet { inks: pad.inks }
}

impl Sheet {
    pub fn svg(&self) -> Markup {
        html! { svg class="sheet" viewBox={ "0 0 " (WIDE) " " (TALL) } role="img" aria-label="Drawing with three views and sizes" {
            rect width=(WIDE) height=(TALL) fill="#fff" {}
            @for ink in &self.inks { @match ink {
                Ink::Line([x, y, u, v], pen) => line x1=(format!("{x:.2}")) y1=(format!("{y:.2}")) x2=(format!("{u:.2}")) y2=(format!("{v:.2}"))
                    stroke=(match pen { Pen::Edge => "#111", Pen::Hidden => "#666", Pen::Thin => "#555" }) stroke-width=(match pen { Pen::Edge => "1.1", _ => "0.5" }) stroke-dasharray=[(*pen == Pen::Hidden).then_some("3 2")] stroke-linecap="round" {},
                Ink::Text { x, y, size, bold, text } => text x=(format!("{x:.2}")) y=(format!("{y:.2}")) font-size=(size) font-weight=[bold.then_some("bold")] font-family="Helvetica, Arial, sans-serif" fill="#111" { (text) },
            } }
        } }
    }

    pub fn pdf(&self) -> Result<Vec<u8>, String> {
        let texts: Vec<&str> = self.inks.iter().filter_map(|i| match i { Ink::Text { text, .. } => Some(text.as_str()), Ink::Line(..) => None }).collect();
        let strange = paper::unsupported(&texts);
        if !strange.is_empty() { return Err(format!("A PDF can't show these letters here: {strange}")) }
        let (catalog, tree, page, content, regular, bold) = (Ref::new(1), Ref::new(2), Ref::new(3), Ref::new(4), Ref::new(5), Ref::new(6));
        let mut out = Content::new();
        out.set_line_cap(pdf_writer::types::LineCapStyle::RoundCap);
        for ink in &self.inks {
            match ink {
                Ink::Line([x, y, u, v], pen) => {
                    out.set_stroke_gray(if *pen == Pen::Edge { 0.07 } else { 0.4 }).set_line_width(if *pen == Pen::Edge { 1.1 } else { 0.5 });
                    if *pen == Pen::Hidden { out.set_dash_pattern([3.0, 2.0], 0.0); } else { out.set_dash_pattern([], 0.0); }
                    out.move_to(*x, TALL - y).line_to(*u, TALL - v).stroke();
                }
                Ink::Text { x, y, size, bold, text } => { out.set_fill_gray(0.07).begin_text().set_font(Name(if *bold { b"Bold" } else { b"Regular" }), *size).next_line(*x, TALL - y).show(Str(&WINDOWS_1252.encode(text).0)).end_text(); }
            }
        }
        let mut file = Pdf::new();
        file.catalog(catalog).pages(tree);
        file.pages(tree).kids([page]).count(1);
        for (id, name) in [(regular, &b"Helvetica"[..]), (bold, b"Helvetica-Bold")] { file.type1_font(id).base_font(Name(name)).encoding_predefined(Name(b"WinAnsiEncoding")); }
        let mut at = file.page(page);
        at.media_box(Rect::new(0.0, 0.0, WIDE, TALL)).parent(tree).contents(content);
        at.resources().fonts().pair(Name(b"Regular"), regular).pair(Name(b"Bold"), bold);
        at.finish();
        file.stream(content, &out.finish());
        Ok(file.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::cad::shape::{build, tests::{block, step}, Kind};

    const ABOUT: About = About { name: "Plate", company: "", material: "", date: "", note: "" };
    fn page(w: &str) -> String {
        let holes = step(Kind::Screw, true, &[("across", "4"), ("height", "3"), ("repeat", "grid"), ("count", "2"), ("gap", "20")]);
        sheet(&build(&[], &[block(w, "20", "3"), holes]).unwrap(), &ABOUT).svg().into_string()
    }

    #[test]
    fn holes_of_one_kind_are_listed_together() { assert!(page("40").contains("A: 2 × Ø4.5 for M4")); }

    #[test]
    fn holes_are_measured_from_the_edge() { assert!(page("40").contains("10 / 10, 30 / 10")); }

    #[test]
    fn a_large_part_is_drawn_smaller() { assert!(page("400").contains("1:5 on A4")); }

    #[test]
    fn letters_that_a_pdf_cant_show_are_named() { assert!(sheet(&build(&[], &[block("4", "4", "4")]).unwrap(), &About { name: "Мир", ..ABOUT }).pdf().is_err()); }
}

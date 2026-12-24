//! Opens files and turns them into blocks.

use super::layout::{blocks, body};
use super::{Block, Part, Word};
use crate::eyes::{draw, open_pdf, Eyes};
use crate::markdown::title_and_text;
use crate::packed::{book, cell, entry, unpack, MOST_CELLS};
use crate::web::decode;
use calamine::Reader as _;
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::kurbo::{Affine, BezPath, Rect};
use hayro::hayro_interpret::{interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt};
use hayro::hayro_syntax::page::Page;
use hayro::RenderCache;
use image::RgbImage;
use quick_xml::{events::Event, Reader};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};

pub const FILES: &str = ".pdf,.docx,.pptx,.xlsx,.xls,.ods,.csv,.html,.htm,.txt,.md,.png,.jpg,.jpeg";
const MOST_PAGES: usize = 1000;
/// Pages that are read as pictures. More would block the others for too long.
const MOST_SCANNED: usize = 200;
/// A page with fewer letters than this may be a scan.
const FEW_LETTERS: usize = 20;

type Done<T> = Result<T, String>;

#[derive(Debug, Default)]
pub struct Found {
    pub pages: u32,
    pub parts: Vec<Part>,
    /// Pages that are scans which nobody could read.
    pub unread: u32,
}

/// Takes seconds or minutes, so don't call it where others wait.
pub fn read(name: &str, bytes: Vec<u8>, eyes: Option<&Eyes>) -> Done<Found> {
    let end = name.rsplit_once('.').map_or(String::new(), |(_, end)| end.to_lowercase());
    // Some files crash the readers.
    let found = catch_unwind(AssertUnwindSafe(|| match end.as_str() {
        "pdf" => pdf(bytes, eyes),
        "png" | "jpg" | "jpeg" => photo(&bytes, eyes),
        "docx" => Ok(one(office(&entry(&mut unpack(&bytes)?, "word/document.xml")?)?)),
        "pptx" => slides(&bytes),
        "xlsx" | "xls" | "ods" => sheets(&bytes),
        "csv" => rows_of_csv(&bytes).map(one),
        "html" | "htm" => web_page(&bytes).map(one),
        "txt" | "md" => plain(&bytes).map(one),
        "doc" | "ppt" => Err("This is an old Office file. Save it as .docx, .pptx or PDF first".into()),
        _ => Err("This kind of file can't be read. PDF, Word, PowerPoint, Excel, web pages, text and pictures can".into()),
    })).unwrap_or_else(|_| Err("This file is damaged".into()))?;
    if found.parts.is_empty() && found.unread == 0 { Err("There are no words in this file".into()) } else { Ok(found) }
}

fn one(blocks: Vec<Block>) -> Found { Found { pages: 1, parts: blocks.into_iter().map(|block| Part { page: 1, block }).collect(), unread: 0 } }

fn photo(bytes: &[u8], eyes: Option<&Eyes>) -> Done<Found> {
    let picture = crate::picture::open(bytes)?;
    let Some(eyes) = eyes else { return Ok(Found { pages: 1, unread: 1, ..Found::default() }) };
    let words: Vec<Word> = eyes(&picture)?.into_iter().flatten().collect();
    let size = body(&words.iter().collect::<Vec<_>>());
    Ok(one(blocks(words, size, true)))
}

// ---- PDF ----

/// Collects the letters of a page as words. Text that runs up or down the page is kept apart.
#[derive(Default)]
struct Collector { words: Vec<(u8, Word)>, is_open: bool, last: Option<(u8, f64, f64, f64)> }

impl Collector {
    /// `place` turns a letter of 1000 units into its place on the page, from the top.
    fn letter(&mut self, place: Affine, width: f64, text: &str, bold: bool) {
        let [a, b, c, d, left, down] = place.as_coeffs();
        let (size, wide) = (c.hypot(d) * 1000.0, width * a.hypot(b));
        if !size.is_finite() || size < 0.5 || !wide.is_finite() { return }
        if text.trim().is_empty() { self.is_open = false; return }
        let turn = ((-b).atan2(a) / std::f64::consts::FRAC_PI_2).round().rem_euclid(4.0) as u8;
        let (x, y) = match turn { 0 => (left, down), 1 => (-down, left), 2 => (-left, -down), _ => (down, -left) };
        let goes_on = self.is_open && self.last.is_some_and(|(t, end, line, s)| t == turn && (y - line).abs() < s * 0.3 && x - end < s * 0.18 && x - end > -s * 0.5);
        let (top, bottom, right) = (y - size * 0.8, y + size * 0.2, x + wide);
        match self.words.last_mut().filter(|_| goes_on) {
            Some((_, w)) => {
                w.text += text;
                w.right = w.right.max(right);
                // The largest letter gives the height, so a small raised or lowered one doesn't make the word taller.
                if size > (w.bottom - w.top) * 1.02 { (w.top, w.bottom) = (top, bottom); }
            }
            None => self.words.push((turn, Word { text: text.into(), left: x, top, right, bottom, bold })),
        }
        (self.last, self.is_open) = (Some((turn, right, y, size)), true);
    }

    /// The words, with the direction that most of them have first.
    fn finished(self) -> Vec<Vec<Word>> {
        let mut turns: HashMap<u8, Vec<Word>> = HashMap::new();
        // Some programs print a word twice to make it bold.
        let mut seen = HashSet::new();
        for (turn, w) in self.words {
            let size = (w.bottom - w.top).max(1.0);
            if seen.insert((turn, w.text.clone(), (w.left / size).round() as i64, (w.top / size).round() as i64)) { turns.entry(turn).or_default().push(w); }
        }
        let mut all: Vec<Vec<Word>> = turns.into_values().collect();
        all.sort_by_key(|words| std::cmp::Reverse(words.len()));
        all
    }
}

/// Letters that some fonts draw as one.
fn apart(text: &str) -> String {
    text.chars().map(|c| match c { 'ﬀ' => "ff".into(), 'ﬁ' => "fi".into(), 'ﬂ' => "fl".into(), 'ﬃ' => "ffi".into(), 'ﬄ' => "ffl".into(), c => c.to_string() }).collect()
}

/// The page is drawn for this one, but it only listens for letters.
impl<'a> Device<'a> for Collector {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let (width, bold) = match &**glyph { Glyph::Outline(g) => (g.advance_width(), g.font_data().and_then(|f| f.weight).is_some_and(|w| w >= 600)), Glyph::Type3(g) => (g.advance_width(), false) };
            let text = match glyph.as_unicode() { Some(BfString::Char(c)) => c.to_string(), Some(BfString::String(s)) => s, None => "\u{fffd}".into() };
            self.letter(props.transform * glyph.transform(), width.unwrap_or(500.0).into(), &apart(&text), bold);
        }
    }
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn words_of<'a>(page: &'a Page<'a>, cache: &InterpreterCache<'a>) -> Vec<Vec<Word>> {
    let (width, height) = page.render_dimensions();
    let mut context = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, width.into(), height.into()), cache, page.xref(), InterpreterSettings::default());
    let mut collector = Collector::default();
    interpret_page(page, &mut context, &mut collector);
    collector.finished()
}

fn letters(words: &[Vec<Word>]) -> usize { words.iter().flatten().map(|w| w.text.chars().filter(|c| c.is_alphanumeric()).count()).sum() }

/// Paper with something on it, not an empty page.
fn has_ink(picture: &RgbImage) -> bool {
    let dark = picture.pixels().step_by(7).filter(|p| p.0.iter().map(|c| u32::from(*c)).sum::<u32>() < 450).count();
    dark * 7 * 500 > (picture.width() * picture.height()) as usize
}

fn pdf(bytes: Vec<u8>, eyes: Option<&Eyes>) -> Done<Found> {
    let file = open_pdf(bytes)?;
    let (all, cache, drawings) = (file.pages(), InterpreterCache::new(), RenderCache::new());
    if all.len() > MOST_PAGES { return Err(format!("This file has more than {MOST_PAGES} pages. Split it first")) }
    let (mut pages, mut unread, mut scanned) = (Vec::new(), 0, 0);
    for page in all.iter() {
        // A page that crashes this can still be read as a picture.
        let words = catch_unwind(AssertUnwindSafe(|| words_of(page, &cache))).unwrap_or_default();
        let found = letters(&words);
        let picture = if found < FEW_LETTERS { draw(page, &drawings).filter(has_ink) } else { None };
        match (picture, eyes.filter(|_| scanned < MOST_SCANNED)) {
            (Some(picture), Some(eyes)) => {
                let seen: Vec<Word> = eyes(&picture)?.into_iter().flatten().collect();
                scanned += 1;
                pages.push(if letters(std::slice::from_ref(&seen)) > found { (vec![seen], true) } else { (words, false) });
            }
            (picture, _) => { unread += u32::from(picture.is_some() && found == 0); pages.push((words, false)); }
        }
    }
    let usual = body(&pages.iter().filter(|p| !p.1).flat_map(|p| p.0.iter().flatten()).collect::<Vec<_>>());
    let count = pages.len() as u32;
    let mut all: Vec<Vec<Block>> = pages.into_iter().map(|(groups, is_scan)| groups.into_iter().enumerate().flat_map(|(n, words)| {
        let size = if is_scan { body(&words.iter().collect::<Vec<_>>()) } else { usual };
        // Large text along the edge of a page is a stamp, not a heading.
        blocks(words, size, is_scan).into_iter().map(move |b| match b { Block::Heading { text, .. } if n > 0 => Block::Text { text }, b => b })
    }).collect()).collect();
    drop_repeated(&mut all);
    Ok(Found { pages: count, parts: joined(all), unread })
}

/// The first and last lines that nearly every page has, like the name of the company and the page number.
fn drop_repeated(pages: &mut [Vec<Block>]) {
    let print = |b: &Block| match b {
        Block::Text { text } | Block::Heading { text, .. } if text.chars().count() < 200 => Some(text.chars().filter(|c| c.is_alphabetic()).collect::<String>() + if text.chars().any(|c| c.is_ascii_digit()) { "#" } else { "" }),
        _ => None,
    };
    for is_last in [false, true] {
        for _ in 0..3 {
            let edge = |p: &Vec<Block>| if is_last { p.last().and_then(print) } else { p.first().and_then(print) };
            let mut counts: HashMap<String, usize> = HashMap::new();
            pages.iter().filter_map(edge).for_each(|t| *counts.entry(t).or_default() += 1);
            let Some((common, _)) = counts.into_iter().filter(|(t, n)| *n >= 3 && *n * 2 > pages.len() && !t.is_empty()).max_by_key(|c| c.1) else { break };
            for (n, page) in pages.iter_mut().enumerate() {
                // The title on the first page stays, even when the others repeat it.
                let is_title = n == 0 && !is_last && matches!(page.first(), Some(Block::Heading { .. }));
                if !is_title && edge(page).as_ref() == Some(&common) { if is_last { page.pop(); } else { page.remove(0); } }
            }
        }
    }
}

/// All pages in one list. A table that goes on over the page becomes one table.
fn joined(pages: Vec<Vec<Block>>) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    for (n, page) in pages.into_iter().enumerate() {
        for (i, block) in page.into_iter().enumerate() {
            if let (0, Block::Table { rows }, Some(Block::Table { rows: before })) = (i, &block, out.last_mut().map(|p| &mut p.block)) {
                if rows[0].len() == before[0].len() {
                    let skip = usize::from(rows[0] == before[0]);
                    before.extend(rows[skip..].iter().cloned());
                    continue;
                }
            }
            out.push(Part { page: n as u32 + 1, block });
        }
    }
    out
}

// ---- Word and PowerPoint ----

/// Headings, paragraphs, lists and tables of Word and PowerPoint.
fn office(xml: &str) -> Done<Vec<Block>> {
    let mut reader = Reader::from_str(xml);
    let mut out: Vec<Block> = Vec::new();
    let mut line = String::new();
    let (mut is_text, mut level, mut is_item, mut is_title, mut skipped) = (false, 0u8, false, false, 0);
    // Tables inside a table are written into the cell around them.
    let (mut depth, mut rows, mut row, mut cell, mut span) = (0, Vec::<Vec<String>>::new(), Vec::new(), String::new(), 1usize);
    let words = |line: &str| line.split('\n').map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    loop {
        let event = reader.read_event().map_err(|_| "This file is damaged")?;
        let is_empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                // The same text again, for old programs.
                "Fallback" if !is_empty => skipped += 1,
                _ if skipped > 0 => {}
                "t" => is_text = !is_empty,
                "tab" => line.push(' '),
                "br" | "cr" => line.push('\n'),
                "pStyle" => {
                    let style = tag.try_get_attribute("w:val").ok().flatten().map(|v| v.value.to_lowercase()).unwrap_or_default();
                    is_item |= style.starts_with("listbullet") || style.starts_with("listnumber");
                    level = if style == "title" { 1 } else { style.strip_prefix("heading").and_then(|n| n.parse().ok()).unwrap_or(0).min(6) };
                }
                "numPr" => is_item = true,
                "ph" => is_title = tag.try_get_attribute("type").ok().flatten().is_some_and(|v| matches!(&*v.value, "title" | "ctrTitle")),
                "sp" => is_title = false,
                "tbl" if !is_empty => depth += 1,
                "tr" if depth == 1 => row = Vec::new(),
                "tc" if depth == 1 => {
                    cell.clear();
                    span = tag.try_get_attribute("gridSpan").ok().flatten().and_then(|v| v.value.parse().ok()).unwrap_or(1);
                }
                "gridSpan" if depth == 1 => span = tag.try_get_attribute("w:val").ok().flatten().and_then(|v| v.value.parse().ok()).unwrap_or(1),
                _ => {}
            },
            Event::End(tag) => match tag.local_name().as_ref() {
                "Fallback" => skipped -= 1,
                _ if skipped > 0 => {}
                "t" => is_text = false,
                "p" => {
                    let found = words(&line);
                    line.clear();
                    let (now, was_item) = (std::mem::take(&mut level), std::mem::take(&mut is_item));
                    if found.is_empty() { continue }
                    if depth > 0 { if !cell.is_empty() { cell.push(' '); } cell += &found.join(" "); continue }
                    if now > 0 || is_title { out.push(Block::Heading { level: now.max(1), text: found.join(" ") }); }
                    else if was_item { match out.last_mut() { Some(Block::List { items }) => items.push(found.join(" ")), _ => out.push(Block::List { items: vec![found.join(" ")] }) } }
                    else { out.push(Block::Text { text: found.join("\n") }); }
                }
                "tc" if depth == 1 => { row.push(std::mem::take(&mut cell)); row.extend(vec![String::new(); span.clamp(1, 100) - 1]); }
                "tr" if depth == 1 => rows.push(std::mem::take(&mut row)),
                "tbl" => {
                    depth -= 1;
                    if depth == 0 { out.extend(table(std::mem::take(&mut rows))); }
                }
                _ => {}
            },
            Event::Text(t) if is_text && skipped == 0 => line += &t,
            Event::GeneralRef(r) if is_text && skipped == 0 => match r.resolve_char_ref() {
                Ok(Some(c)) => line.push(c),
                _ => line += match &*r { "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", "apos" => "'", _ => " " },
            },
            Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

/// Rows of the same length, without empty rows and columns at the end.
fn table(mut rows: Vec<Vec<String>>) -> Option<Block> {
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    let width = rows.iter().filter_map(|r| r.iter().rposition(|c| !c.is_empty())).max()? + 1;
    rows.iter_mut().for_each(|r| r.resize(width, String::new()));
    // One cell is only a frame around a text.
    if width == 1 && rows.len() == 1 { return Some(Block::Text { text: rows.concat().concat() }) }
    Some(Block::Table { rows })
}

fn slides(bytes: &[u8]) -> Done<Found> {
    let mut zip = unpack(bytes)?;
    let mut numbers: Vec<u32> = zip.file_names().filter_map(|n| n.ok()?.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok()).collect();
    numbers.sort_unstable();
    let mut found = Found { pages: numbers.len() as u32, ..Found::default() };
    for (i, n) in numbers.into_iter().enumerate() {
        found.parts.extend(office(&entry(&mut zip, &format!("ppt/slides/slide{n}.xml"))?)?.into_iter().map(|block| Part { page: i as u32 + 1, block }));
    }
    Ok(found)
}

// ---- Tables and text ----

fn sheets(bytes: &[u8]) -> Done<Found> {
    let mut book = book(bytes)?;
    let mut found = Found::default();
    for name in book.sheet_names() {
        let Ok(range) = book.worksheet_range(&name) else { continue };
        let (height, width) = range.get_size();
        if height.saturating_mul(width) > MOST_CELLS { return Err("This table is too large".into()) }
        found.pages += 1;
        let page = found.pages;
        if let Some(block) = table(range.rows().map(|r| r.iter().map(cell).collect()).collect()) {
            found.parts.push(Part { page, block: Block::Heading { level: 2, text: name } });
            found.parts.push(Part { page, block });
        }
    }
    Ok(found)
}

fn rows_of_csv(bytes: &[u8]) -> Done<Vec<Block>> {
    let text = decode(bytes, "", false);
    let first = text.lines().next().unwrap_or("");
    let sign = [',', ';', '\t'].into_iter().max_by_key(|s| first.matches(*s).count()).unwrap_or(',');
    let rows = csv::ReaderBuilder::new().delimiter(sign as u8).has_headers(false).flexible(true).trim(csv::Trim::All).from_reader(text.as_bytes()).into_records();
    let rows: Vec<Vec<String>> = rows.map(|r| r.map(|r| r.iter().map(str::to_owned).collect())).collect::<Result<_, _>>().map_err(|_| "This table can't be read")?;
    Ok(table(rows).into_iter().collect())
}

fn web_page(bytes: &[u8]) -> Done<Vec<Block>> {
    let document = crate::website::parse(&decode(bytes, "", true))?;
    let base = reqwest::Url::parse("https://example.com/").map_err(|e| e.to_string())?;
    let (title, text) = title_and_text(&document, &base);
    let mut out = from_markdown(&text);
    if !title.is_empty() && !out.iter().any(|b| matches!(b, Block::Heading { level: 1, .. })) { out.insert(0, Block::Heading { level: 1, text: title }); }
    Ok(out)
}

fn plain(bytes: &[u8]) -> Done<Vec<Block>> {
    let text = decode(bytes, "", false);
    if text.contains('\0') { return Err("This is not a text file".into()) }
    Ok(from_markdown(&text))
}

fn from_markdown(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for piece in text.replace("\r\n", "\n").split("\n\n") {
        let mut is_new = true;
        for line in piece.lines().filter(|l| !l.trim().is_empty()) {
            let level = line.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&level) && line[level..].starts_with(' ') { out.push(Block::Heading { level: level as u8, text: line[level..].trim().into() }); is_new = true; continue }
            let (bare, last) = (line.trim(), out.last_mut().filter(|_| !is_new));
            if bare.len() > 2 && bare.starts_with('|') && bare.ends_with('|') {
                let row: Vec<String> = bare[1..bare.len() - 1].replace("\\|", "\0").split('|').map(|c| c.trim().replace('\0', "|")).collect();
                if row.iter().all(|c| !c.is_empty() && c.chars().all(|c| matches!(c, '-' | ':'))) { continue }
                match last { Some(Block::Table { rows }) => rows.push(row), _ => out.push(Block::Table { rows: vec![row] }) }
            } else if let Some(item) = bare.strip_prefix("- ").or_else(|| bare.strip_prefix("* ")) {
                match last { Some(Block::List { items }) => items.push(item.into()), _ => out.push(Block::List { items: vec![item.into()] }) }
            } else {
                match last { Some(Block::Text { text }) => { text.push('\n'); *text += bare; } _ => out.push(Block::Text { text: bare.into() }) }
            }
            is_new = false;
        }
    }
    // Lines of a table may have different lengths.
    out.into_iter().filter_map(|b| if let Block::Table { rows } = b { table(rows) } else { Some(b) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(xml: &str) -> Vec<Block> { office(&format!("<w:body>{xml}</w:body>")).unwrap() }
    fn cells(row: &[&str]) -> Vec<String> { row.iter().map(|c| c.to_string()).collect() }

    #[test]
    fn word_tables_keep_their_cells() {
        let found = words("<w:tbl><w:tr><w:tc><w:p><w:t>A|B</w:t></w:p></w:tc><w:tc><w:p><w:t>C</w:t></w:p></w:tc></w:tr></w:tbl>");
        assert_eq!(found, [Block::Table { rows: vec![cells(&["A|B", "C"])] }]);
    }

    #[test]
    fn wide_cells_count_for_all_their_columns() {
        let found = words("<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val='2'/></w:tcPr><w:p><w:t>Sum</w:t></w:p></w:tc><w:tc><w:p><w:t>9</w:t></w:p></w:tc></w:tr></w:tbl>");
        assert_eq!(found, [Block::Table { rows: vec![cells(&["Sum", "", "9"])] }]);
    }

    #[test]
    fn text_for_old_programs_is_not_repeated() {
        assert_eq!(words("<w:p><w:t>Hi</w:t><Fallback><w:t>Hi</w:t></Fallback></w:p>"), [Block::Text { text: "Hi".into() }]);
    }

    #[test]
    fn a_table_goes_on_over_the_page() {
        let page = |last: &str| vec![Block::Table { rows: vec![cells(&["Item", "Price"]), cells(&[last, "4"])] }];
        assert_eq!(joined(vec![page("Chair"), page("Lamp")])[0].block, Block::Table { rows: vec![cells(&["Item", "Price"]), cells(&["Chair", "4"]), cells(&["Lamp", "4"])] });
    }

    #[test]
    fn page_numbers_are_left_out() {
        let mut pages: Vec<Vec<Block>> = (1..5).map(|n| vec![Block::List { items: vec![] }, Block::Text { text: format!("Page {n}") }]).collect();
        drop_repeated(&mut pages);
        assert!(pages.iter().all(|p| p.len() == 1));
    }

    #[test]
    fn styled_lists_in_word_are_lists() {
        assert_eq!(words("<w:p><w:pStyle w:val='ListBullet'/><w:t>Milk</w:t></w:p>"), [Block::List { items: vec!["Milk".into()] }]);
    }

    #[test]
    fn lowered_letters_do_not_make_a_word_taller() {
        let mut c = Collector::default();
        c.letter(Affine::new([0.01, 0.0, 0.0, -0.01, 0.0, 100.0]), 500.0, "d", false);
        c.letter(Affine::new([0.007, 0.0, 0.0, -0.007, 5.0, 101.5]), 500.0, "k", false);
        let word = &c.finished()[0][0];
        assert_eq!((word.text.as_str(), (word.bottom - word.top).round()), ("dk", 10.0));
    }

    #[test]
    fn semicolons_can_separate_cells() {
        assert_eq!(rows_of_csv(b"a;b\n1,5;2").unwrap(), [Block::Table { rows: vec![cells(&["a", "b"]), cells(&["1,5", "2"])] }]);
    }

    #[test]
    fn markdown_comes_back_as_blocks() {
        assert_eq!(from_markdown("# Hi\n\n- a\n- b\n\nText").len(), 3);
    }
}

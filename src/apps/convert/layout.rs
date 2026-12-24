//! Finds columns, headings, lists and tables from where the words stand on a page.

use super::{Block, Word};

/// Words that belong together, between two wide gaps.
#[derive(Debug, Clone)]
struct Piece { text: String, left: f64, right: f64 }

#[derive(Debug, Clone)]
struct Line { pieces: Vec<Piece>, top: f64, bottom: f64, size: f64, bold: bool }

impl Line {
    /// The height of its letters.
    fn size(&self) -> f64 { self.size }
    fn left(&self) -> f64 { self.pieces.first().map_or(0.0, |p| p.left) }
    fn right(&self) -> f64 { self.pieces.last().map_or(0.0, |p| p.right) }
    fn text(&self) -> String { self.pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ") }
    fn is_split(&self) -> bool { self.pieces.len() > 1 }
}

fn median(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}

/// Words that stand at the same height.
fn rows(mut words: Vec<Word>) -> Vec<Vec<Word>> {
    words.sort_by(|a, b| (a.top + a.bottom).total_cmp(&(b.top + b.bottom)));
    let mut rows: Vec<Vec<Word>> = Vec::new();
    for word in words {
        let middle = (word.top + word.bottom) / 2.0;
        // The tallest word of the row decides, so small notes stay next to their word.
        let fits = |row: &Vec<Word>| row.iter().max_by(|a, b| (a.bottom - a.top).total_cmp(&(b.bottom - b.top))).is_some_and(|tall| {
            let (center, half) = ((tall.top + tall.bottom) / 2.0, (tall.bottom - tall.top).max(word.bottom - word.top) / 2.0);
            (middle - center).abs() < half * 0.8
        });
        match rows.last_mut().filter(|row| fits(row)) { Some(row) => row.push(word), None => rows.push(vec![word]) }
    }
    rows.iter_mut().for_each(|row| row.sort_by(|a, b| a.left.total_cmp(&b.left)));
    rows
}

fn line(words: &[Word]) -> Line {
    let size = median(words.iter().map(|w| w.bottom - w.top).collect());
    let tall: Vec<&Word> = words.iter().filter(|w| w.bottom - w.top >= size * 0.8).collect();
    let mut pieces: Vec<Piece> = Vec::new();
    for w in words {
        match pieces.last_mut().filter(|p| w.left - p.right < size * 1.1) {
            Some(p) => { p.text.push(' '); p.text += &w.text; p.right = p.right.max(w.right); }
            None => pieces.push(Piece { text: w.text.clone(), left: w.left, right: w.right }),
        }
    }
    Line { pieces, size, bold: words.iter().all(|w| w.bold), top: tall.iter().map(|w| w.top).fold(f64::MAX, f64::min), bottom: tall.iter().map(|w| w.bottom).fold(f64::MIN, f64::max) }
}

/// Where two columns of text stand next to each other: (first row, row after the last, middle of the gap).
fn columns(rows: &[Vec<Word>]) -> Option<(usize, usize, f64)> {
    let all = || rows.iter().flatten();
    let (left, right) = (all().map(|w| w.left).fold(f64::MAX, f64::min), all().map(|w| w.right).fold(f64::MIN, f64::max));
    let size = median(all().map(|w| w.bottom - w.top).collect());
    let mut best: Option<(usize, usize, f64, usize)> = None;
    for step in 10..=50 {
        let x = left + (right - left) * f64::from(step) / 60.0;
        let is_crossed = |row: &Vec<Word>| {
            let before = row.iter().filter(|w| w.left < x).map(|w| w.right).fold(f64::MIN, f64::max);
            let after = row.iter().filter(|w| w.left >= x).map(|w| w.left).fold(f64::MAX, f64::min);
            before > x || after - before < size * 0.9
        };
        let mut start = 0;
        while start < rows.len() {
            if is_crossed(&rows[start]) { start += 1; continue }
            let end = (start..rows.len()).find(|i| is_crossed(&rows[*i])).unwrap_or(rows.len());
            if is_text(&rows[start..end], x) && best.is_none_or(|b| b.3 < end - start) { best = Some((start, end, x, end - start)); }
            start = end;
        }
    }
    best.map(|b| (b.0, b.1, b.2))
}

/// Text fills its column with long lines. The cells of a table don't.
fn is_text(rows: &[Vec<Word>], x: f64) -> bool {
    let side = |is_left: bool| {
        let lines: Vec<(f64, usize)> = rows.iter().filter_map(|row| {
            let words: Vec<&Word> = row.iter().filter(|w| (w.left < x) == is_left).collect();
            Some((words.last()?.right - words.first()?.left, words.iter().map(|w| w.text.chars().count() + 1).sum()))
        }).collect();
        let widest = lines.iter().map(|l| l.0).fold(0.0, f64::max);
        let full = lines.iter().filter(|l| l.0 > widest * 0.7).count();
        lines.len() >= 4 && full * 2 >= lines.len() && median(lines.iter().map(|l| l.1 as f64).collect()) >= 22.0
    };
    side(true) && side(false)
}

/// The blocks on a page, in the order in which a person reads them. `body` is the usual height of letters in the document.
pub fn blocks(words: Vec<Word>, body: f64, is_scan: bool) -> Vec<Block> {
    let mut out = Vec::new();
    read(&rows(words), body, is_scan, &mut out);
    out
}

fn read(rows: &[Vec<Word>], body: f64, is_scan: bool, out: &mut Vec<Block>) {
    if let Some((start, end, x)) = columns(rows) {
        read(&rows[..start], body, is_scan, out);
        for is_left in [true, false] {
            let words: Vec<Word> = rows[start..end].iter().flatten().filter(|w| (w.left < x) == is_left).cloned().collect();
            // Lines of two columns seldom stand at the same height.
            read(&self::rows(words), body, is_scan, out);
        }
        read(&rows[end..], body, is_scan, out);
        return;
    }
    let lines: Vec<Line> = rows.iter().map(|r| line(r)).collect();
    let (mut i, mut waiting) = (0, 0);
    while i < lines.len() {
        match table(&lines[i..]) {
            Some((rows, used)) => {
                text(&lines[waiting..i], body, is_scan, out);
                out.push(Block::Table { rows });
                i += used;
                waiting = i;
            }
            None => i += 1,
        }
    }
    text(&lines[waiting..], body, is_scan, out);
}

/// A table that begins with the first line, and how many lines it takes.
fn table(lines: &[Line]) -> Option<(Vec<Vec<String>>, usize)> {
    let first = lines.first()?;
    // The point of a list often stands far from its text.
    if !first.is_split() || (first.pieces.len() == 2 && item(&format!("{} x", first.pieces[0].text)).is_some_and(|i| i == "x" || i.split(' ').count() == 2)) { return None }
    let mut end = 1;
    let mut last_split = 0;
    while end < lines.len() {
        let (before, now) = (&lines[end - 1], &lines[end]);
        let height = before.size().max(now.size());
        if now.top - before.bottom > height * 2.2 { break }
        // A cell can go on in the next line, but not for long.
        if now.is_split() { last_split = end; } else if end - last_split > 3 { break }
        end += 1;
    }
    let lines = &lines[..=last_split];
    let split = lines.iter().filter(|l| l.is_split()).count();
    let gaps = gaps(lines);
    let width = gaps.len() + 1;
    if width < 2 || split < if width == 2 { 3 } else { 2 } { return None }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for l in lines {
        let mut row = vec![String::new(); width];
        for p in &l.pieces {
            let cell = &mut row[gaps.iter().filter(|g| p.left >= **g).count()];
            if !cell.is_empty() { cell.push(' '); }
            *cell += &p.text;
        }
        let filled = row.iter().filter(|c| !c.is_empty()).count();
        let goes_on = filled == 1 && row[0].is_empty() && !row.iter().any(|c| is_number(c));
        match rows.last_mut().filter(|_| goes_on) {
            Some(before) => before.iter_mut().zip(row).filter(|(_, c)| !c.is_empty()).for_each(|(b, c)| { if !b.is_empty() { b.push(' '); } *b += &c; }),
            None => rows.push(row),
        }
    }
    (rows.len() > 1).then_some((rows, last_split + 1))
}

fn is_number(text: &str) -> bool { text.chars().any(|c| c.is_ascii_digit()) && !text.chars().any(|c| c.is_alphabetic()) }

/// Places that (nearly) no line of a table crosses, one between each two columns.
fn gaps(lines: &[Line]) -> Vec<f64> {
    let split: Vec<&Line> = lines.iter().filter(|l| l.is_split()).collect();
    let mut edges: Vec<(f64, i32)> = split.iter().flat_map(|l| &l.pieces).flat_map(|p| [(p.left, 1), (p.right, -1)]).collect();
    edges.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    let few = split.len() as i32 / 8;
    let (mut depth, mut out, mut since, mut seen) = (0, Vec::new(), None::<f64>, false);
    for (x, change) in edges {
        depth += change;
        if depth > few {
            if let Some(from) = since.take() { if seen { out.push((from + x) / 2.0); } }
            seen = true;
        } else if since.is_none() { since = Some(x); }
    }
    out
}

/// The last two are how points of special fonts arrive.
const BULLETS: [char; 10] = ['•', '◦', '▪', '●', '‣', '·', '–', '-', '\u{f0b7}', '\u{fffd}'];

/// "• milk" -> "milk", and "2. eggs" stays.
fn item(text: &str) -> Option<String> {
    let mut letters = text.chars();
    if letters.next().is_some_and(|c| BULLETS.contains(&c)) {
        let rest = letters.as_str();
        return rest.starts_with(' ').then(|| rest.trim().to_owned()).filter(|t| !t.is_empty());
    }
    let (number, rest) = text.split_once(' ')?;
    let digits = number.strip_suffix(['.', ')'])?;
    (!digits.is_empty() && digits.len() < 3 && digits.chars().all(|c| c.is_ascii_digit()) && !rest.is_empty()).then(|| text.to_owned())
}

fn heading(line: &Line, body: f64, is_scan: bool) -> Option<u8> {
    let (size, text) = (line.size() / body.max(0.1), line.text());
    // The height of scanned letters is only an estimate.
    let least = if is_scan { 1.5 } else { 1.08 };
    let is_one = size >= least && text.chars().count() <= 200 && text.chars().any(char::is_alphabetic);
    is_one.then_some(if size >= 1.7 { 1 } else if size >= 1.3 { 2 } else { 3 })
}

fn text(lines: &[Line], body: f64, is_scan: bool, out: &mut Vec<Block>) {
    let steps: Vec<f64> = lines.windows(2).map(|l| l[1].bottom - l[0].bottom).filter(|s| *s < body * 2.0).collect();
    let step = if steps.is_empty() { body * 1.4 } else { median(steps) };
    let is_next = |b: &Line, l: &Line| l.bottom - b.bottom <= step.max(l.size()) * 1.35;
    // The edges of the lines that stand together. A page number or a title elsewhere doesn't count.
    let edges: Vec<(f64, f64)> = lines.chunk_by(|b, l| is_next(b, l) && (b.size() / l.size() - 1.0).abs() < 0.3).flat_map(|group| {
        let (left, right) = (group.iter().map(Line::left).fold(f64::MAX, f64::min), group.iter().map(Line::right).fold(f64::MIN, f64::max));
        vec![(left, right); group.len()]
    }).collect();
    let is_all_bold = lines.len() > 2 && lines.iter().filter(|l| l.bold).count() * 2 > lines.len();
    let first = out.len();
    for (i, l) in lines.iter().enumerate() {
        let words = l.text();
        let before = i.checked_sub(1).map(|b| &lines[b]).filter(|_| out.len() > first);
        let (is_near, (left, right)) = (before.is_some_and(|b| is_next(b, l)), edges[i]);
        // The point of a list may be larger than its text.
        // A bold line that stands apart is a heading too, even when its letters aren't larger.
        let is_apart = l.bold && !is_all_bold && !l.is_split() && !is_near && words.chars().count() <= 100 && words.chars().any(char::is_alphabetic) && !words.ends_with(['.', ',', ';', ':']);
        if let Some(level) = heading(l, body, is_scan).or(is_apart.then_some(3)).filter(|_| !words.starts_with(BULLETS)) {
            let same = before.is_some_and(|b| (b.size() / l.size() - 1.0).abs() < 0.06 && l.top - b.bottom < l.size());
            match out.last_mut() {
                Some(Block::Heading { text, level: old }) if same && *old == level => { text.push(' '); *text += &words; }
                _ => out.push(Block::Heading { level, text: words }),
            }
            continue;
        }
        if let Some(words) = item(&words) {
            match out.last_mut() {
                Some(Block::List { items }) if before.is_some() => items.push(words),
                _ => out.push(Block::List { items: vec![words] }),
            }
            continue;
        }
        // A line was meant to end early when the next word had room in it, like in an address.
        let next = l.pieces.first().map_or(0.0, |p| (p.right - p.left) * p.text.split(' ').next().map_or(0, |w| w.chars().count()) as f64 / p.text.chars().count().max(1) as f64);
        let was_full = before.is_some_and(|b| b.right() - left > (right - left) * 0.6 && ((b.right() + next + body * 0.4 > right && b.text().chars().count() >= 35) || words.starts_with(char::is_lowercase)));
        match out.last_mut() {
            Some(Block::Text { text }) if is_near => { if was_full { join(text, &words); } else { text.push('\n'); *text += &words; } }
            Some(Block::List { items }) if is_near && before.is_some_and(|b| l.left() > b.left() + body * 0.3 || (was_full && l.left() > left + body * 0.5)) => {
                if let Some(last) = items.last_mut() { join(last, &words); }
            }
            _ => out.push(Block::Text { text: words }),
        }
    }
}

/// Puts a word together again that was cut at the end of a line.
fn join(text: &mut String, next: &str) {
    let is_cut = text.ends_with('-') && text.chars().rev().nth(1).is_some_and(char::is_alphabetic) && next.starts_with(char::is_lowercase);
    if is_cut { text.pop(); } else { text.push(' '); }
    *text += next;
}

/// The usual height of letters, counted by letters.
pub fn body(words: &[&Word]) -> f64 {
    let mut sizes: Vec<(f64, usize)> = words.iter().map(|w| (w.bottom - w.top, w.text.chars().count())).collect();
    sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = sizes.iter().map(|s| s.1).sum::<usize>() / 2;
    let mut seen = 0;
    sizes.iter().find(|s| { seen += s.1; seen > half }).map_or(10.0, |s| s.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words of 5 per letter, at (left, top).
    fn put(at: &[(f64, f64, &str)]) -> Vec<Word> {
        at.iter().flat_map(|(left, top, text)| {
            let mut x = *left;
            text.split(' ').map(move |t| { let w = t.chars().count() as f64 * 5.0; let word = Word { text: t.into(), left: x, top: *top, right: x + w, bottom: top + 10.0, bold: false }; x += w + 3.0; word }).collect::<Vec<_>>()
        }).collect()
    }
    fn found(at: &[(f64, f64, &str)]) -> Vec<Block> { blocks(put(at), 10.0, false) }
    fn row(cells: &[&str]) -> Vec<String> { cells.iter().map(|c| c.to_string()).collect() }

    #[test]
    fn aligned_words_become_a_table() {
        let blocks = found(&[(0., 0., "Item"), (200., 0., "Price"), (300., 0., "Tax"), (0., 15., "Red chair"), (200., 15., "40.00"), (300., 15., "8.00")]);
        assert_eq!(blocks, [Block::Table { rows: vec![row(&["Item", "Price", "Tax"]), row(&["Red chair", "40.00", "8.00"])] }]);
    }

    #[test]
    fn an_empty_cell_stays_empty() {
        let blocks = found(&[(0., 0., "Item"), (200., 0., "Note"), (300., 0., "Price"), (0., 15., "Chair"), (300., 15., "40"), (0., 30., "Lamp"), (200., 30., "new"), (300., 30., "9")]);
        assert_eq!(blocks, [Block::Table { rows: vec![row(&["Item", "Note", "Price"]), row(&["Chair", "", "40"]), row(&["Lamp", "new", "9"])] }]);
    }

    #[test]
    fn a_cell_goes_on_in_the_next_line() {
        let blocks = found(&[(0., 0., "No"), (50., 0., "Item"), (300., 0., "Price"), (0., 15., "1"), (50., 15., "Chair with"), (300., 15., "40"), (50., 27., "red legs"), (0., 45., "2"), (50., 45., "Lamp"), (300., 45., "9")]);
        assert_eq!(blocks, [Block::Table { rows: vec![row(&["No", "Item", "Price"]), row(&["1", "Chair with red legs", "40"]), row(&["2", "Lamp", "9"])] }]);
    }

    #[test]
    fn totals_stay_a_row() {
        let Block::Table { rows } = &found(&[(0., 0., "Chair"), (200., 0., "one"), (300., 0., "40"), (0., 15., "Lamp"), (200., 15., "two"), (300., 15., "18"), (300., 30., "58"), (0., 45., "Paid"), (200., 45., "cash"), (300., 45., "58")])[0] else { panic!() };
        assert_eq!(rows[2], row(&["", "", "58"]));
    }

    #[test]
    fn columns_of_text_are_read_one_after_the_other() {
        let (left, right) = ("the left side has long lines", "and the right side has them too");
        let at: Vec<(f64, f64, &str)> = (0..6).flat_map(|n| [(0., n as f64 * 12., left), (200., n as f64 * 12., right)]).collect();
        let Block::Text { text } = &found(&at)[0] else { panic!() };
        assert!(!text.contains("right"));
    }

    #[test]
    fn large_letters_are_a_heading() {
        let mut words = put(&[(0., 0., "Rules"), (0., 40., "Be kind to everyone")]);
        words[0].bottom = 18.0;
        assert_eq!(blocks(words, 10.0, false)[0], Block::Heading { level: 1, text: "Rules".into() });
    }

    #[test]
    fn a_bold_line_that_stands_apart_is_a_heading() {
        let mut words = put(&[(0., 0., "Opening hours"), (0., 30., "We are open every day")]);
        words[..2].iter_mut().for_each(|w| w.bold = true);
        assert_eq!(blocks(words, 10.0, false)[0], Block::Heading { level: 3, text: "Opening hours".into() });
    }

    #[test]
    fn lines_of_a_paragraph_are_joined() {
        assert_eq!(found(&[(0., 0., "We are open every day of the week, also on holi-"), (0., 12., "days in summer.")]), [Block::Text { text: "We are open every day of the week, also on holidays in summer.".into() }]);
    }

    #[test]
    fn short_lines_stay_lines() {
        assert_eq!(found(&[(0., 0., "Ann Hill"), (0., 12., "4 Harbour Street in the old town")]), [Block::Text { text: "Ann Hill\n4 Harbour Street in the old town".into() }]);
    }

    #[test]
    fn a_wide_space_begins_a_new_paragraph() {
        assert_eq!(found(&[(0., 0., "One line here"), (0., 12., "Second line here"), (0., 40., "Another one now")]).len(), 2);
    }

    #[test]
    fn lines_with_room_for_the_next_word_stay_lines() {
        assert_eq!(found(&[(0., 0., "Number: NW-1042 of 2026"), (0., 12., "Date: today"), (0., 24., "To: Harbour Books, Quay Street")]), [Block::Text { text: "Number: NW-1042 of 2026\nDate: today\nTo: Harbour Books, Quay Street".into() }]);
    }

    #[test]
    fn points_far_from_their_text_are_a_list() {
        assert_eq!(found(&[(0., 0., "•"), (30., 0., "Milk"), (0., 12., "•"), (30., 12., "Eggs"), (0., 24., "•"), (30., 24., "Tea")]), [Block::List { items: row(&["Milk", "Eggs", "Tea"]) }]);
    }

    #[test]
    fn a_page_number_far_away_does_not_split_a_paragraph() {
        let blocks = found(&[(0., 0., "The shop is open on every day"), (0., 12., "of the week and in summer too"), (400., 90., "Page 1")]);
        assert_eq!(blocks[0], Block::Text { text: "The shop is open on every day of the week and in summer too".into() });
    }

    #[test]
    fn a_large_point_is_not_a_heading() {
        let mut words = put(&[(0., 0., "• Milk")]);
        words[0].top = -4.0;
        words[1].top = -4.0;
        assert_eq!(blocks(words, 10.0, false), [Block::List { items: row(&["Milk"]) }]);
    }

    #[test]
    fn points_become_a_list() {
        assert_eq!(found(&[(0., 0., "• Milk"), (0., 12., "• Eggs")]), [Block::List { items: row(&["Milk", "Eggs"]) }]);
    }
}

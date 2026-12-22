//! Reads spreadsheets and finds out what is in their columns.

use crate::date::{Date, MONTHS};
use calamine::{open_workbook_auto_from_rs, Data as Cell, Reader};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

pub const MOST_ROWS: usize = 200_000;
const MOST_COLUMNS: usize = 200;
const MOST_CELLS: usize = 4_000_000;
const MOST_UNPACKED: u64 = 400_000_000;

/// How the texts in a column are understood.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    /// 1,234.50
    Number,
    /// 1.234,50
    Comma,
    /// 22.12.2026 or 22/12/2026
    Date,
    /// 12/22/2026
    Us,
}

impl Kind {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Text, "text", "Text"), (Self::Number, "number", "Number like 1,234.50"), (Self::Comma, "comma", "Number like 1.234,50"),
        (Self::Date, "date", "Date, day first"), (Self::Us, "us", "Date, month first"),
    ];

    pub fn is_number(self) -> bool {
        matches!(self, Self::Number | Self::Comma)
    }

    pub fn is_date(self) -> bool {
        matches!(self, Self::Date | Self::Us)
    }
}

/// A table as it was in the file, column by column.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Raw {
    pub names: Vec<String>,
    pub columns: Vec<Vec<String>>,
    /// Lines with totals at the end of the file. Counted with the others, they would double everything.
    #[serde(default)]
    pub totals: usize,
}

impl Raw {
    pub fn rows(&self) -> usize {
        self.columns.first().map_or(0, Vec::len)
    }
}

pub enum Cells {
    Text(Vec<String>),
    Numbers(Vec<Option<f64>>),
    Dates(Vec<Option<Date>>),
}

pub fn is_blank(text: &str) -> bool {
    matches!(text, "" | "-" | "–" | "—" | "n/a" | "N/A" | "#N/A" | "NA" | "null" | "NULL")
}

/// Excel, OpenDocument or CSV, by what is inside.
pub fn read(bytes: &[u8], sheet: &str) -> Result<Raw, String> {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(300)]).trim_start_matches(['\u{feff}', ' ', '\n', '\r', '\t']).to_lowercase();
    if start.starts_with("<!doctype html") || start.starts_with("<html") {
        return Err("This is a web page, not a table. For a Google sheet, set sharing to \"Anyone with the link\" first".into());
    }
    let is_book = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]);
    tidy(if is_book { read_book(bytes, sheet)? } else { read_csv(bytes)? })
}

/// A small file can hold far more than fits into memory, so its own numbers are looked at first.
fn unpacked_size(bytes: &[u8]) -> u64 {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(bytes)) else { return 0 };
    (0..zip.len()).filter_map(|i| zip.by_index_raw(i).ok().map(|f| f.size())).fold(0, u64::saturating_add)
}

fn read_book(bytes: &[u8], sheet: &str) -> Result<Vec<Vec<String>>, String> {
    if unpacked_size(bytes) > MOST_UNPACKED { return Err(too_large()) }
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|_| "This Excel file can't be opened. It may be damaged or have a password")?;
    let names = book.sheet_names();
    if !sheet.is_empty() && !names.iter().any(|n| n == sheet) {
        return Err(format!("There is no sheet {sheet:?}. This file has: {}", names.join(", ")));
    }
    for name in names.iter().filter(|n| sheet.is_empty() || *n == sheet) {
        let range = book.worksheet_range(name).map_err(|_| format!("The sheet {name:?} can't be read"))?;
        if range.is_empty() { continue }
        let (height, width) = range.get_size();
        if height.saturating_mul(width) > MOST_CELLS { return Err(too_large()) }
        return Ok(range.rows().map(|row| row.iter().map(cell_text).collect()).collect());
    }
    Err("There is nothing in this file".into())
}

fn cell_text(cell: &Cell) -> String {
    match cell {
        Cell::Int(n) => n.to_string(),
        Cell::Float(n) => n.to_string(),
        Cell::String(text) | Cell::DateTimeIso(text) | Cell::DurationIso(text) => text.trim().to_owned(),
        Cell::Bool(yes) => if *yes { "Yes" } else { "No" }.into(),
        // Lengths of time are counted in hours.
        Cell::DateTime(time) if time.is_duration() => ((time.as_f64() * 24.0 * 10_000.0).round() / 10_000.0).to_string(),
        Cell::DateTime(time) => {
            let (year, month, day, hour, minute, ..) = time.to_ymd_hms_milli();
            if time.as_f64() < 1.0 { format!("{hour:02}:{minute:02}") } else { format!("{year:04}-{month:02}-{day:02}") }
        }
        Cell::Error(_) | Cell::Empty => String::new(),
    }
}

fn too_large() -> String {
    format!("This table is too large. At most {MOST_ROWS} rows and {MOST_COLUMNS} columns are possible")
}

fn read_csv(bytes: &[u8]) -> Result<Vec<Vec<String>>, String> {
    let text = match encoding_rs::Encoding::for_bom(bytes) {
        Some((encoding, _)) => encoding.decode(bytes).0,
        None => std::str::from_utf8(bytes).map_or_else(|_| encoding_rs::WINDOWS_1252.decode(bytes).0, Into::into),
    };
    if text.contains('\0') { return Err("Only Excel, OpenDocument and CSV files can be read".into()) }
    let records = |separator: u8| csv::ReaderBuilder::new().delimiter(separator).has_headers(false).flexible(true).trim(csv::Trim::All).from_reader(text.as_bytes()).into_records();
    // The separator that makes the most columns in most rows.
    let score = |separator: u8| {
        let mut widths: Vec<usize> = records(separator).take(30).filter_map(|r| r.ok().map(|r| r.len())).collect();
        widths.sort_unstable();
        widths.get(widths.len() / 2).copied().unwrap_or(0)
    };
    let separator = [b',', b';', b'\t', b'|'].into_iter().rev().max_by_key(|s| score(*s)).unwrap_or(b',');
    let mut rows = Vec::new();
    for record in records(separator) {
        let record = record.map_err(|_| format!("Row {} can't be read", rows.len() + 1))?;
        if rows.len() > MOST_ROWS + 20 { return Err(too_large()) }
        rows.push(record.iter().map(str::to_owned).collect());
    }
    Ok(rows)
}

/// Finds the row with the names, below titles and empty lines, and turns rows into columns.
fn tidy(mut rows: Vec<Vec<String>>) -> Result<Raw, String> {
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    let filled = |r: &Vec<String>| r.iter().filter(|c| !c.is_empty()).count();
    let widest = rows.iter().take(30).map(filled).max().unwrap_or(0);
    let head = rows.iter().take(20).position(|r| filled(r) * 10 >= widest * 6).ok_or("There is nothing in this file")?;
    let mut rows = rows.split_off(head);
    let head = rows.remove(0);
    let width = rows.iter().map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1)).max().unwrap_or(0).max(head.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1));
    let is_total = |r: &Vec<String>| r.iter().find(|c| !c.is_empty()).is_some_and(|c| {
        let word = c.trim_end_matches(':').trim().to_lowercase();
        ["total", "totals", "grand total", "sum", "subtotal", "gesamt", "summe", "gesamtsumme"].contains(&word.as_str())
    });
    let totals = rows.iter().rev().take_while(|r| is_total(r)).count();
    rows.truncate(rows.len() - totals);
    if rows.is_empty() { return Err("There are no rows below the names of the columns".into()) }
    if rows.len() > MOST_ROWS || width > MOST_COLUMNS || rows.len() * width > MOST_CELLS { return Err(too_large()) }
    let mut names: Vec<String> = Vec::new();
    for i in 0..width {
        let name: String = head.get(i).map_or("", String::as_str).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        let name = if name.is_empty() { format!("Column {}", i + 1) } else { name };
        let mut unique = name.clone();
        let mut n = 2;
        while names.contains(&unique) { unique = format!("{name} {n}"); n += 1; }
        names.push(unique);
    }
    let mut columns = vec![Vec::with_capacity(rows.len()); width];
    for mut row in rows {
        row.resize(width, String::new());
        for (column, cell) in columns.iter_mut().zip(row) { column.push(cell); }
    }
    Ok(Raw { names, columns, totals })
}

/// A number and what stands before or after it, like "USD" or "%".
pub fn number(text: &str, comma: bool) -> Option<(f64, &str)> {
    let text = text.trim();
    let (text, below) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')).map_or((text, false), |t| (t, true));
    let first = text.find(|c: char| c.is_ascii_digit())?;
    let last = text.rfind(|c: char| c.is_ascii_digit())? + 1;
    let (before, digits, after) = (text[..first].trim_end(), &text[first..last], text[last..].trim());
    let minus = ['-', '−'];
    let signs = before.matches(minus).count() + after.matches(minus).count();
    let unit = if before.trim_matches(minus).trim().is_empty() { after } else if after.is_empty() { before } else { return None };
    let unit = unit.trim_matches(minus).trim().trim_start_matches('+');
    let is_unit = matches!(unit, "" | "%" | "$" | "€" | "£" | "¥" | "₹" | "kr" | "zł" | "Rs" | "Rs." | "US$") || crate::money::decimals(unit).is_some();
    if !is_unit || signs > 1 { return None }
    let (group, point) = if comma { ('.', ',') } else { (',', '.') };
    let (whole, part) = digits.split_once(point).map_or((digits, ""), |(w, p)| (w, p));
    let groups: Vec<&str> = whole.split(|c: char| c == group || c == '\'' || c == '’' || c.is_whitespace()).collect();
    // Three digits each, or two in the middle, as in 1,23,456.
    let (first, rest) = groups.split_first()?;
    if let Some((last, middle)) = rest.split_last() {
        let size = middle.first().map_or(3, |g| g.len());
        if last.len() != 3 || !(2..=3).contains(&size) || middle.iter().any(|g| g.len() != size) || !(1..=size).contains(&first.len()) { return None }
    }
    let plain = groups.concat();
    if !plain.bytes().all(|b| b.is_ascii_digit()) || !part.bytes().all(|b| b.is_ascii_digit()) { return None }
    let value: f64 = format!("{plain}.{part}0").parse().ok()?;
    Some((if below || signs == 1 { -value } else { value }, unit))
}

/// Numbers that count nothing: "00123" is a code, and long ones are phone numbers or barcodes.
fn is_code(text: &str) -> bool {
    let digits = text.bytes().filter(u8::is_ascii_digit).count();
    (text.len() > 1 && text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit())) || (digits > 11 && text.bytes().all(|b| b.is_ascii_digit() || b == b' ')) || (text.starts_with('+') && digits > 6)
}

enum Look {
    Sure(Date),
    /// Two numbers whose order isn't known, and the year.
    Two(u32, u32, u32),
}

fn make(year: u32, month: u32, day: u32) -> Option<Date> {
    let year = if year < 70 { 2000 + year } else if year < 100 { 1900 + year } else { year };
    Date::parse(&format!("{year:04}-{month:02}-{day:02}"))
}

fn look_at_date(text: &str) -> Option<Look> {
    if text.len() < 6 || text.len() > 40 { return None }
    // Without the time, if there is one.
    let text = text.find([' ', 'T', ',']).filter(|i| text[*i + 1..].trim_start().as_bytes().get(..3).is_some_and(|t| t.contains(&b':'))).map_or(text, |i| &text[..i]);
    let parts: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).filter(|p| !p.is_empty()).collect();
    let [a, b, c] = parts.as_slice() else { return None };
    let month = |t: &str| MONTHS.iter().position(|m| t.len() >= 3 && t.is_ascii() && t[..3].eq_ignore_ascii_case(m)).map(|i| i as u32 + 1);
    let n = |t: &str| (t.len() <= 4).then(|| t.trim_end_matches(|c: char| c.is_ascii_lowercase()).parse::<u32>().ok()).flatten();
    match (month(a), month(b)) {
        (Some(month), _) => make(n(c)?, month, n(b)?).map(Look::Sure),
        (_, Some(month)) => make(n(c)?, month, n(a)?).map(Look::Sure),
        _ if a.len() == 4 => make(n(a)?, n(b)?, n(c)?).map(Look::Sure),
        _ if a.len() <= 2 && b.len() <= 2 && (c.len() == 4 || c.len() == 2) => {
            let (a, b, year) = (n(a)?, n(b)?, n(c)?);
            if text.contains('.') { make(year, b, a).map(Look::Sure) } else { (make(year, b, a).is_some() || make(year, a, b).is_some()).then_some(Look::Two(a, b, year)) }
        }
        _ => None,
    }
}

pub fn date(text: &str, month_first: bool) -> Option<Date> {
    match look_at_date(text.trim())? {
        Look::Sure(date) => Some(date),
        Look::Two(a, b, year) if month_first => make(year, a, b),
        Look::Two(a, b, year) => make(year, b, a),
    }
}

/// What the column seems to be, and the unit of its numbers. One in fifty values may be odd.
pub fn detect(column: &[String]) -> (Kind, String) {
    let values: Vec<&str> = column.iter().map(String::as_str).filter(|v| !is_blank(v)).collect();
    let enough = |count: usize| !values.is_empty() && count > 0 && (values.len() - count) * 50 <= values.len();
    let looks: Vec<Look> = values.iter().filter_map(|v| look_at_date(v)).collect();
    if enough(looks.len()) {
        let high = |f: fn(&Look) -> bool| looks.iter().filter(|l| f(l)).count();
        let (day_first, month_first) = (high(|l| matches!(l, Look::Two(a, ..) if *a > 12)), high(|l| matches!(l, Look::Two(_, b, _) if *b > 12)));
        return (if month_first > day_first { Kind::Us } else { Kind::Date }, String::new());
    }
    if values.iter().any(|v| is_code(v)) { return (Kind::Text, String::new()) }
    let read = |comma: bool| values.iter().filter_map(|v| number(v, comma)).map(|n| n.1).collect::<Vec<_>>();
    let (point, comma) = (read(false), read(true));
    let (kind, units) = if comma.len() > point.len() { (Kind::Comma, comma) } else { (Kind::Number, point) };
    if !enough(units.len()) { return (Kind::Text, String::new()) }
    let unit = units.iter().find(|u| !u.is_empty()).filter(|unit| units.iter().filter(|u| u == unit).count() * 2 > units.len()).copied().unwrap_or("");
    (kind, unit.to_owned())
}

pub fn understand(column: Vec<String>, kind: Kind) -> Cells {
    match kind {
        Kind::Text => Cells::Text(column),
        Kind::Number | Kind::Comma => Cells::Numbers(column.iter().map(|v| number(v, kind == Kind::Comma).map(|n| n.0)).collect()),
        Kind::Date | Kind::Us => Cells::Dates(column.iter().map(|v| date(v, kind == Kind::Us)).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(values: &[&str]) -> (Kind, String) {
        detect(&values.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn numbers_are_read_in_both_styles() {
        assert_eq!((number("1,234.50", false).unwrap().0, number("1.234,50", true).unwrap().0), (1234.5, 1234.5));
    }

    #[test]
    fn indian_numbers_are_read() {
        assert_eq!(number("₹ 1,23,456", false), Some((123_456.0, "₹")));
    }

    #[test]
    fn minus_signs_and_brackets_mean_below_zero() {
        assert_eq!((number("-$5", false).unwrap().0, number("(1,200)", false).unwrap().0, number("€ -3", false).unwrap().0), (-5.0, -1200.0, -3.0));
    }

    #[test]
    fn one_clear_value_decides_the_style() {
        assert_eq!(kind(&["1.234", "12,5"]).0, Kind::Comma);
    }

    #[test]
    fn the_unit_is_noticed() {
        assert_eq!(kind(&["USD 12", "USD 13.50", ""]), (Kind::Number, "USD".into()));
    }

    #[test]
    fn codes_and_phone_numbers_stay_text() {
        assert_eq!((kind(&["00123", "456"]).0, kind(&["+49 151 2345678"]).0, kind(&["4006381333931"]).0), (Kind::Text, Kind::Text, Kind::Text));
    }

    #[test]
    fn one_clear_date_decides_the_order() {
        assert_eq!((kind(&["01/02/2026", "12/22/2026"]).0, kind(&["01/02/2026", "22/12/2026"]).0), (Kind::Us, Kind::Date));
    }

    #[test]
    fn dates_are_read_in_many_ways() {
        let day = Date::parse("2026-12-22");
        for text in ["2026-12-22 14:05", "22.12.26", "22 December 2026", "Dec 22, 2026", "22-Dec-2026", "2026-12-22T14:05:00Z"] {
            assert_eq!(date(text, false), day, "{text}");
        }
    }

    #[test]
    fn titles_above_the_table_are_skipped() {
        let raw = read(b"Sales report\n\nDay;Amount\n1.12.2026;5\n2.12.2026;6\n", "").unwrap();
        assert_eq!((raw.names, raw.columns[1].len()), (vec!["Day".to_owned(), "Amount".to_owned()], 2));
    }

    #[test]
    fn totals_at_the_end_are_left_out() {
        let raw = read(b"Shop,Amount\nA,1\nB,2\nTotal:,3\n", "").unwrap();
        assert_eq!((raw.rows(), raw.totals), (2, 1));
    }

    #[test]
    fn old_files_with_umlauts_are_read() {
        assert_eq!(read(b"Name,City\nJ\xfcrgen,K\xf6ln\n", "").unwrap().columns[0], ["Jürgen"]);
    }

    #[test]
    fn a_web_page_is_refused() {
        assert!(read(b"<!DOCTYPE html><html>", "").is_err());
    }
}

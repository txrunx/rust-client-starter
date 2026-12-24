//! Spreadsheet downloads (CSV).

use axum::http::header;
use axum::response::{IntoResponse, Response};

/// Quotes a value, and stops spreadsheets from running text that looks like a formula.
pub fn quoted(text: &str) -> String {
    let guard = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) { "'" } else { "" };
    format!("\"{guard}{}\"", text.replace('"', "\"\""))
}

pub enum Cell<'a> {
    Text(&'a str),
    /// Written as it is, so only for values this program made itself.
    Plain(String),
}

pub fn csv_file<'a>(name: &str, titles: &str, rows: impl Iterator<Item = Vec<Cell<'a>>>) -> Response {
    // The first character tells Excel that the file is UTF-8.
    let mut out = format!("\u{feff}{titles}\r\n");
    for row in rows {
        let cells: Vec<_> = row.into_iter().map(|c| match c { Cell::Text(t) => quoted(t), Cell::Plain(p) => p }).collect();
        out += &cells.join(",");
        out += "\r\n";
    }
    let headers = [
        (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_owned()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
    ];
    (headers, out).into_response()
}

/// A download with this name.
pub fn file(name: &str, kind: &str, body: impl IntoResponse) -> Response {
    // Names of files can have any letter, so they are sent twice: simple, and as they are.
    let simple: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    let whole: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_') { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    ([(header::CONTENT_TYPE, kind.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{simple}\"; filename*=UTF-8''{whole}"))], body).into_response()
}

/// "Invoice 7.pdf" -> "Invoice 7"
pub fn stem(name: &str) -> &str { name.rsplit_once('.').map_or(name, |n| n.0) }

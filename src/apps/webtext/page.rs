//! Turns one HTML page into clean text (Markdown), its links and rows for a table.

use super::{Field, Take};
use crate::markdown::markdown;
use crate::website::{base, one_line, shown_text};
use reqwest::Url;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};

const MAX_ROWS: usize = 1000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub about: String,
    pub text: String,
    /// One entry per row, in the order of the fields.
    pub rows: Vec<Vec<String>>,
}

pub fn selector(part: &str) -> Result<Selector, String> {
    Selector::parse(part).map_err(|_| format!("\"{part}\" is not a valid CSS selector, like .price or h2"))
}

fn first<'a>(document: &'a Html, part: &str) -> Option<ElementRef<'a>> {
    document.select(&Selector::parse(part).ok()?).next()
}

pub fn read(document: &Html, url: &Url, rows: &str, fields: &[Field]) -> Result<Page, String> {
    let title = first(document, "title").or_else(|| first(document, "h1")).map(|t| one_line(&t.text().collect::<String>())).unwrap_or_default();
    let about = first(document, "meta[name=description]").and_then(|m| m.attr("content")).map(one_line).unwrap_or_default();
    let base = base(document, url);
    Ok(Page { url: url.to_string(), title, about, text: markdown(document, &base), rows: table(document, &base, rows, fields)? })
}

// ---- Rows ----

pub fn value(row: ElementRef<'_>, field: &Field, part: Option<&Selector>, base: &Url) -> String {
    let Some(found) = part.map_or(Some(row), |p| row.select(p).next()) else { return String::new() };
    let address = |name: &str| found.attr(name).and_then(|a| base.join(a.trim()).ok()).filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| u.to_string()).unwrap_or_default();
    match field.take {
        Take::Text => {
            let text = one_line(&shown_text(found));
            // Shortened names often have the full one next to them, for the mouse.
            let start = text.trim_end_matches(['.', '…', ' ']);
            let full = found.attr("title").filter(|t| start.len() < text.len() && !start.is_empty() && t.starts_with(start));
            full.map_or_else(|| text.clone(), one_line)
        }
        Take::Link => address("href"),
        // Many pages load pictures late and keep the address elsewhere until then.
        Take::Picture => if found.attr("data-src").is_some() { address("data-src") } else { address("src") },
    }
}

fn table(document: &Html, base: &Url, rows: &str, fields: &[Field]) -> Result<Vec<Vec<String>>, String> {
    if fields.is_empty() { return Ok(vec![]) }
    let parts = fields.iter().map(|f| if f.part.is_empty() { Ok(None) } else { selector(&f.part).map(Some) }).collect::<Result<Vec<_>, _>>()?;
    let read = |row: ElementRef<'_>| fields.iter().zip(&parts).map(|(f, p)| value(row, f, p.as_ref(), base)).collect::<Vec<_>>();
    let found: Vec<Vec<String>> = if rows.is_empty() { vec![read(document.root_element())] } else { document.select(&selector(rows)?).take(MAX_ROWS).map(read).collect() };
    Ok(found.into_iter().filter(|r| r.iter().any(|v| !v.is_empty())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::website::parse;

    #[test]
    fn shortened_names_are_completed() {
        let document = parse("<h3><a title='A Light in the Attic'>A Light in the ...</a></h3>").unwrap();
        let field = Field { name: "Title".into(), part: "a".into(), take: Take::Text };
        assert_eq!(read(&document, &Url::parse("https://a.example/").unwrap(), "", &[field]).unwrap().rows[0][0], "A Light in the Attic");
    }
}

//! Turns one HTML page into clean text (Markdown), its links and rows for a table.

use super::{Field, Take};
use ego_tree::iter::Edge;
use reqwest::Url;
use scraper::{node::Element, ElementRef, Html, Node, Selector};
use serde::{Deserialize, Serialize};

const MAX_TEXT: usize = 200_000;
const MAX_ROWS: usize = 1000;
/// Real pages stay far below this; deeper ones are made to waste time.
const MAX_DEPTH: usize = 2000;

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

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn parse(html: &str) -> Result<Html, String> {
    let document = Html::parse_document(html);
    let mut depth = 0usize;
    for edge in document.tree.root().traverse() {
        match edge { Edge::Open(_) => depth += 1, Edge::Close(_) => depth -= 1 }
        if depth > MAX_DEPTH { return Err("The page is nested too deeply to read".into()) }
    }
    Ok(document)
}

fn first<'a>(document: &'a Html, part: &str) -> Option<ElementRef<'a>> {
    document.select(&Selector::parse(part).ok()?).next()
}

/// Addresses in a page can be short, like "../shoes".
fn base(document: &Html, url: &Url) -> Url {
    first(document, "base[href]").and_then(|b| url.join(b.attr("href")?).ok()).unwrap_or_else(|| url.clone())
}

pub fn links(document: &Html, url: &Url) -> Vec<Url> {
    let base = base(document, url);
    let Ok(all) = Selector::parse("a[href]") else { return vec![] };
    document.select(&all).filter_map(|a| base.join(a.attr("href")?.trim()).ok()).filter(|u| matches!(u.scheme(), "http" | "https")).collect()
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

/// The text of an element with spaces between its parts, without scripts.
pub fn shown_text(element: ElementRef<'_>) -> String {
    let mut out = String::new();
    let mut hidden = 0usize;
    for edge in element.traverse() {
        match edge {
            Edge::Open(n) => match n.value() {
                Node::Element(e) if is_never_text(e) => hidden += 1,
                Node::Text(t) if hidden == 0 => out.push_str(t),
                Node::Element(e) if is_block(e.name()) => out.push(' '),
                _ => {}
            },
            Edge::Close(n) => if n.value().as_element().is_some_and(is_never_text) { hidden -= 1 },
        }
    }
    out
}

fn table(document: &Html, base: &Url, rows: &str, fields: &[Field]) -> Result<Vec<Vec<String>>, String> {
    if fields.is_empty() { return Ok(vec![]) }
    let parts = fields.iter().map(|f| if f.part.is_empty() { Ok(None) } else { selector(&f.part).map(Some) }).collect::<Result<Vec<_>, _>>()?;
    let read = |row: ElementRef<'_>| fields.iter().zip(&parts).map(|(f, p)| value(row, f, p.as_ref(), base)).collect::<Vec<_>>();
    let found: Vec<Vec<String>> = if rows.is_empty() { vec![read(document.root_element())] } else { document.select(&selector(rows)?).take(MAX_ROWS).map(read).collect() };
    Ok(found.into_iter().filter(|r| r.iter().any(|v| !v.is_empty())).collect())
}

// ---- Text ----

fn is_never_text(e: &Element) -> bool {
    matches!(e.name(), "script" | "style" | "noscript" | "template" | "head" | "svg" | "iframe" | "select" | "button" | "input" | "textarea" | "canvas" | "object" | "video" | "audio")
        || e.attr("hidden").is_some() || e.attr("aria-hidden") == Some("true")
        || e.attr("style").is_some_and(|s| s.replace(' ', "").to_lowercase().contains("display:none"))
}

/// Menus and the like, which repeat on every page.
fn is_around(e: &Element) -> bool {
    matches!(e.name(), "nav" | "footer" | "aside") || matches!(e.attr("role"), Some("navigation" | "banner" | "contentinfo" | "search" | "dialog"))
        || e.attr("id").into_iter().chain(e.classes()).any(|n| { let n = n.to_lowercase(); n.contains("cookie") || n.contains("breadcrumb") || n == "skip-link" })
}

fn is_block(name: &str) -> bool {
    matches!(name, "address" | "article" | "aside" | "blockquote" | "br" | "dd" | "details" | "div" | "dl" | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3"
        | "h4" | "h5" | "h6" | "header" | "hr" | "li" | "main" | "nav" | "ol" | "p" | "pre" | "section" | "summary" | "table" | "td" | "th" | "tr" | "ul")
}

fn markdown(document: &Html, base: &Url) -> String {
    let body = document.root_element();
    let main = ["main", "[role=main]", "article"].iter().find_map(|part| {
        let part = Selector::parse(part).ok()?;
        let mut all = document.select(&part);
        // Several articles are a list, so the page around them matters.
        let only = all.next().filter(|_| all.next().is_none())?;
        (one_line(&shown_text(only)).chars().count() >= 200).then_some(only)
    });
    let text = write(main.unwrap_or(body), base, main.is_none());
    // A page that is nothing but menus still says something.
    if text.is_empty() { write(body, base, false) } else { text }
}

/// Text that is being collected for one element.
struct Frame { name: &'static str, text: String }

#[derive(Default)]
struct Writer {
    frames: Vec<Frame>,
    /// The next number of each open list, or nothing for one with dots.
    lists: Vec<Option<u32>>,
    tables: Vec<Vec<Vec<String>>>,
    is_code: bool,
}

fn lines(text: &mut String, count: usize) {
    text.truncate(text.trim_end_matches(' ').len());
    if text.is_empty() { return }
    let there = text.len() - text.trim_end_matches('\n').len();
    for _ in there..count { text.push('\n'); }
}

/// Spaces stay outside of the marks: " a " becomes " **a** ".
fn marked(text: &str, before: &str, after: &str) -> String {
    let inner = text.trim();
    if inner.is_empty() { return if text.is_empty() { String::new() } else { " ".into() } }
    if inner.contains('\n') { return text.to_owned() }
    let (start, end) = (text.starts_with([' ', '\n']), text.ends_with([' ', '\n']));
    format!("{}{before}{inner}{after}{}", if start { " " } else { "" }, if end { " " } else { "" })
}

impl Writer {
    fn top(&mut self) -> &mut String {
        if self.frames.is_empty() { self.frames.push(Frame { name: "", text: String::new() }); }
        &mut self.frames.last_mut().unwrap().text
    }

    fn text(&mut self, text: &str) {
        if self.is_code { self.top().push_str(text); return }
        let words = one_line(text);
        let top = self.top();
        let has_gap = top.is_empty() || top.ends_with([' ', '\n']);
        // A frame that begins with a space keeps it, so words around a link don't stick together.
        if text.starts_with(char::is_whitespace) && (!has_gap || top.is_empty()) { top.push(' '); }
        if words.is_empty() { return }
        top.push_str(&words);
        if text.ends_with(char::is_whitespace) { top.push(' '); }
    }

    fn open(&mut self, e: &Element, base: &Url) {
        let captured = match e.name() {
            "a" => "a", "strong" | "b" => "b", "em" | "i" => "i", "blockquote" => "blockquote", "li" => "li",
            "h1" => "h1", "h2" => "h2", "h3" => "h3", "h4" => "h4", "h5" | "h6" => "h5", "td" | "th" => "td",
            "pre" => { self.is_code = true; "pre" }
            "code" if !self.is_code => "code",
            other => {
                match other {
                    "br" => self.top().push('\n'),
                    "hr" => { lines(self.top(), 2); self.top().push_str("---\n\n"); }
                    "ul" => { self.lists.push(None); lines(self.top(), 1); }
                    "ol" => { self.lists.push(Some(1)); lines(self.top(), 1); }
                    "table" => { self.tables.push(vec![]); lines(self.top(), 2); }
                    "tr" => if let Some(t) = self.tables.last_mut() { t.push(vec![]); },
                    "img" => {
                        let alt = one_line(e.attr("alt").unwrap_or(""));
                        if let Some(src) = e.attr("src").filter(|s| !alt.is_empty() && !s.starts_with("data:")).and_then(|s| base.join(s).ok()) { self.top().push_str(&format!("![{alt}]({src})")); }
                    }
                    "p" | "figure" | "dl" => lines(self.top(), 2),
                    b if is_block(b) => lines(self.top(), 1),
                    _ => {}
                }
                return;
            }
        };
        self.frames.push(Frame { name: captured, text: String::new() });
    }

    fn close(&mut self, e: &Element, base: &Url) {
        let is_captured = matches!(e.name(), "a" | "strong" | "b" | "em" | "i" | "blockquote" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "pre") || (e.name() == "code" && !self.is_code);
        if !is_captured {
            match e.name() {
                "ul" | "ol" => { self.lists.pop(); let n = if self.lists.is_empty() { 2 } else { 1 }; lines(self.top(), n); }
                "table" => if let Some(rows) = self.tables.pop() { let text = drawn(rows); self.top().push_str(&text); lines(self.top(), 2); },
                "p" | "figure" | "dl" => lines(self.top(), 2),
                b if is_block(b) && b != "br" => lines(self.top(), 1),
                _ => {}
            }
            return;
        }
        let Some(Frame { name, text }) = self.frames.pop() else { return };
        match name {
            "a" => {
                let to = e.attr("href").filter(|h| !h.starts_with('#')).and_then(|h| base.join(h.trim()).ok()).filter(|u| matches!(u.scheme(), "http" | "https" | "mailto" | "tel"));
                let out = to.map_or_else(|| text.clone(), |to| marked(&text, "[", &format!("]({to})")));
                self.top().push_str(&out);
            }
            "b" => { let out = marked(&text, "**", "**"); self.top().push_str(&out); }
            "i" => { let out = marked(&text, "*", "*"); self.top().push_str(&out); }
            "code" => { let out = marked(&text, "`", "`"); self.top().push_str(&out); }
            "pre" => { self.is_code = false; let code = text.trim_matches('\n').to_owned(); let top = self.top(); lines(top, 2); if !code.trim().is_empty() { top.push_str(&format!("```\n{code}\n```\n\n")); } }
            "blockquote" => { let quote = text.trim().lines().map(|l| format!("> {l}").trim_end().to_owned()).collect::<Vec<_>>().join("\n"); let top = self.top(); lines(top, 2); if !quote.is_empty() { top.push_str(&quote); lines(top, 2); } }
            "li" => {
                let mark = match self.lists.last_mut() { Some(Some(n)) => { *n += 1; format!("{}. ", *n - 1) } _ => "- ".into() };
                let inner = text.trim().lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(&format!("\n{}", " ".repeat(mark.len())));
                let top = self.top();
                lines(top, 1);
                if !inner.is_empty() { top.push_str(&mark); top.push_str(&inner); top.push('\n'); }
            }
            "td" => { let cell = one_line(&text); if let Some(row) = self.tables.last_mut().and_then(|t| t.last_mut()) { row.push(cell) } else { self.text(&cell); } }
            h => {
                let title = one_line(&text);
                let top = self.top();
                lines(top, 2);
                if !title.is_empty() { top.push_str(&"#".repeat(h[1..].parse().unwrap_or(1))); top.push(' '); top.push_str(&title); top.push_str("\n\n"); }
            }
        }
    }
}

/// A table with at least two columns and rows. Others are only used for the layout of the page.
fn drawn(rows: Vec<Vec<String>>) -> String {
    let rows: Vec<Vec<String>> = rows.into_iter().filter(|r| r.iter().any(|c| !c.is_empty())).collect();
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.len() < 2 || columns < 2 { return rows.concat().join("\n\n") }
    let mut out = String::new();
    for (n, row) in rows.iter().enumerate() {
        let cells: Vec<String> = (0..columns).map(|c| row.get(c).map_or(String::new(), |t| t.replace('|', "\\|"))).collect();
        out += &format!("| {} |\n", cells.join(" | "));
        if n == 0 { out += &format!("|{}\n", " --- |".repeat(columns)); }
    }
    out
}

fn write(root: ElementRef<'_>, base: &Url, without_menus: bool) -> String {
    let mut w = Writer::default();
    let mut skipped = 0usize;
    for edge in root.traverse() {
        match edge {
            Edge::Open(n) => match n.value() {
                Node::Element(e) if skipped > 0 || is_never_text(e) || (without_menus && is_around(e)) => skipped += 1,
                Node::Element(e) => w.open(e, base),
                Node::Text(t) if skipped == 0 => w.text(t),
                _ => {}
            },
            Edge::Close(n) => if let Node::Element(e) = n.value() { if skipped > 0 { skipped -= 1 } else { w.close(e, base) } },
        }
        if w.frames.first().is_some_and(|f| f.text.len() > MAX_TEXT) { break }
    }
    // Only when the page was cut off, some parts are still open.
    let text = w.frames.into_iter().map(|f| f.text).collect::<String>();
    let mut out = String::new();
    let mut empty = 0;
    for line in text.trim().lines() {
        let line = line.trim_end();
        empty = if line.is_empty() { empty + 1 } else { 0 };
        if empty > 1 { continue }
        if out.len() + line.len() > MAX_TEXT { break }
        out += line;
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(body: &str) -> String {
        markdown(&parse(body).unwrap(), &Url::parse("https://a.example/shop/").unwrap()).trim_end().to_owned()
    }

    #[test]
    fn headings_and_paragraphs_are_kept_apart() {
        assert_eq!(text("<h1>Bikes</h1><p>All\n of them.</p><p>Really.</p>"), "# Bikes\n\nAll of them.\n\nReally.");
    }

    #[test]
    fn links_become_full_addresses() {
        assert_eq!(text("<p>See <a href='../help'>our help</a>.</p>"), "See [our help](https://a.example/help).");
    }

    #[test]
    fn marked_words_keep_their_spaces() {
        assert_eq!(text("<p>a <b>big </b>dog and <i>cat</i></p>"), "a **big** dog and *cat*");
    }

    #[test]
    fn lists_inside_lists_are_moved_in() {
        assert_eq!(text("<ul><li>A<ul><li>B</li></ul></li><li>C</li></ul>"), "- A\n  - B\n- C");
    }

    #[test]
    fn numbered_lists_count() {
        assert_eq!(text("<ol><li>A</li><li>B</li></ol>"), "1. A\n2. B");
    }

    #[test]
    fn tables_are_drawn() {
        assert_eq!(text("<table><tr><th>Size</th><th>Price</th></tr><tr><td>S</td><td>5</td></tr></table>"), "| Size | Price |\n| --- | --- |\n| S | 5 |");
    }

    #[test]
    fn code_keeps_its_lines() {
        assert_eq!(text("<pre><code>a\n  b</code></pre>"), "```\na\n  b\n```");
    }

    #[test]
    fn menus_and_scripts_are_left_out() {
        assert_eq!(text("<nav>Home</nav><p>Hello</p><script>x()</script><footer>Imprint</footer>"), "Hello");
    }

    #[test]
    fn the_main_part_is_preferred() {
        let long = "word ".repeat(60);
        assert_eq!(text(&format!("<div>Buy now!</div><main><p>{long}</p></main>")), long.trim());
    }

    #[test]
    fn shortened_names_are_completed() {
        let document = parse("<h3><a title='A Light in the Attic'>A Light in the ...</a></h3>").unwrap();
        let field = Field { name: "Title".into(), part: "a".into(), take: Take::Text };
        assert_eq!(read(&document, &Url::parse("https://a.example/").unwrap(), "", &[field]).unwrap().rows[0][0], "A Light in the Attic");
    }

    #[test]
    fn deep_nesting_is_refused() {
        assert!(parse(&"<div>".repeat(5000)).is_err());
    }
}

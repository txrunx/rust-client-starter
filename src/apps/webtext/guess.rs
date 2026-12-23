//! Finds parts of a page that repeat, like products, so nobody has to write selectors.

use super::page::{selector, value};
use crate::website::{one_line, shown_text};
use super::{Field, Take};
use reqwest::Url;
use scraper::{ElementRef, Html};
use std::collections::{BTreeMap, BTreeSet};

pub struct Repeated {
    pub part: String,
    pub count: usize,
    pub sample: String,
}

pub struct Found {
    pub field: Field,
    pub sample: String,
}

/// Names that can stand in a selector as they are. Left out: states and names that programs make up.
fn classes(e: ElementRef<'_>) -> String {
    let good = |c: &&str| c.len() <= 40 && c.starts_with(|x: char| x.is_ascii_alphabetic()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && !["active", "first", "last", "odd", "even", "selected", "hover"].iter().any(|s| c.eq_ignore_ascii_case(s));
    e.value().classes().filter(good).take(2).map(|c| format!(".{c}")).collect()
}

fn up(e: ElementRef<'_>) -> impl Iterator<Item = ElementRef<'_>> {
    e.ancestors().filter_map(ElementRef::wrap)
}

/// The parts that repeat, the most promising first.
pub fn repeated(document: &Html) -> Vec<Repeated> {
    let mut groups: BTreeMap<String, Vec<ElementRef>> = BTreeMap::new();
    for e in document.root_element().descendants().filter_map(ElementRef::wrap) {
        if !matches!(e.value().name(), "div" | "li" | "article" | "section" | "tr" | "a" | "dl" | "figure") { continue }
        let (name, own) = (e.value().name(), classes(e));
        let part = if name == "tr" {
            // The line with the titles has no td.
            format!("{} tr:has(td)", up(e).find(|p| p.value().name() == "table").map_or("table".into(), |t| format!("table{}", classes(t))))
        } else if !own.is_empty() {
            format!("{name}{own}")
        } else if let Some(parent) = up(e).next().filter(|p| !classes(*p).is_empty()) {
            format!("{}{} > {name}", parent.value().name(), classes(parent))
        } else {
            continue;
        };
        groups.entry(part).or_default().push(e);
    }
    let mut all: Vec<(usize, Repeated)> = Vec::new();
    for (part, group) in groups {
        if group.len() < 3 { continue }
        let is_menu = up(group[0]).any(|p| matches!(p.value().name(), "nav" | "footer" | "header" | "aside") || p.attr("role") == Some("navigation"));
        let sample = one_line(&shown_text(group[1]));
        let length = sample.chars().count();
        if is_menu || length < 8 { continue }
        let Ok(chosen) = selector(&part) else { continue };
        let count = document.select(&chosen).count();
        // A row with several different pieces is worth more than a long text.
        let pieces = fields_of(&group[..3.min(group.len())], &Url::parse("https://example.com/").unwrap()).len();
        if count < 3 || pieces < 2 { continue }
        all.push((count.min(30) * length.min(300) * pieces.min(8), Repeated { part, count, sample }));
    }
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut seen = BTreeSet::new();
    // A row and the box right around it read the same.
    all.into_iter().map(|a| a.1).filter(|r| seen.insert((r.count, r.sample.clone()))).take(6).collect()
}

fn part_of(e: ElementRef<'_>) -> String {
    let name = e.value().name();
    if matches!(name, "td" | "th") {
        let before = e.prev_siblings().filter_map(ElementRef::wrap).filter(|s| s.value().name() == name).count();
        return format!("{name}:nth-of-type({})", before + 1);
    }
    format!("{name}{}", classes(e))
}

fn name_of(e: ElementRef<'_>, take: Take, sample: &str) -> String {
    let class = e.value().classes().map(str::to_lowercase).collect::<Vec<_>>().join(" ");
    let has = |words: &[&str]| words.iter().any(|w| class.contains(w));
    match (take, e.value().name()) {
        (Take::Picture, _) => return "Picture".into(),
        (Take::Link, _) => return "Link".into(),
        (_, "h1" | "h2" | "h3" | "h4") => return "Title".into(),
        (_, "time") => return "Date".into(),
        _ => {}
    }
    if up(e).next().is_some_and(|p| matches!(p.value().name(), "h1" | "h2" | "h3" | "h4")) { return "Title".into() }
    if has(&["price", "amount"]) || (sample.len() < 20 && sample.contains(['€', '$', '£'])) { return "Price".into() }
    if has(&["title", "name"]) { return "Title".into() }
    let words = e.value().classes().next().and_then(|c| c.rsplit("__").next()).unwrap_or("").replace(['-', '_'], " ");
    let mut letters = words.trim().chars();
    match letters.next() { Some(c) if words.len() <= 30 => c.to_uppercase().chain(letters).collect(), _ => "Text".into() }
}

fn fields_of(rows: &[ElementRef<'_>], base: &Url) -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    let mut seen = BTreeSet::new();
    for row in rows {
        for (n, e) in row.descendants().filter_map(ElementRef::wrap).take(200).enumerate() {
            let has_text = e.children().any(|c| c.value().as_text().is_some_and(|t| !t.trim().is_empty()));
            // The name alone may lead to another element of the row, so the one around it helps.
            let own = part_of(e);
            let longer = up(e).next().map(|p| format!("{} > {own}", part_of(p)));
            let is_right = |part: &String| selector(part).is_ok_and(|s| row.select(&s).next() == Some(e));
            let part = if n == 0 { String::new() } else if let Some(part) = std::iter::once(own).chain(longer).find(is_right) { part } else { continue };
            let takes = [(Take::Text, has_text), (Take::Link, e.value().name() == "a" && e.attr("href").is_some()), (Take::Picture, e.value().name() == "img")];
            for (take, _) in takes.into_iter().filter(|t| t.1) {
                if !seen.insert((part.clone(), take)) { continue }
                let mut field = Field { name: String::new(), part: part.clone(), take };
                let Ok(chosen) = (if part.is_empty() { Ok(None) } else { selector(&part).map(Some) }) else { continue };
                let sample = value(*row, &field, chosen.as_ref(), base);
                // A picture and a title often lead to the same page.
                if sample.is_empty() || (take == Take::Link && out.iter().any(|f| f.field.take == take && f.sample == sample)) { continue }
                let name = name_of(e, take, &sample);
                let same = out.iter().filter(|f| f.field.name == name || f.field.name.strip_prefix(&name).is_some_and(|r| r.trim().parse::<u32>().is_ok())).count();
                field.name = if same == 0 { name } else { format!("{name} {}", same + 1) };
                out.push(Found { field, sample: sample.chars().take(300).collect() });
            }
        }
    }
    out.truncate(16);
    out
}

/// What each row has inside, with an example.
pub fn fields(document: &Html, rows: &str, base: &Url) -> Result<Vec<Found>, String> {
    let rows: Vec<ElementRef> = document.select(&selector(rows)?).take(5).collect();
    Ok(fields_of(&rows, base))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOP: &str = r#"<nav><ul class="menu"><li>Home page</li><li>All our shoes</li><li>Contact us</li></ul></nav><div class="grid">
        <div class="card"><h3>Red shoe</h3><a href="/1">More</a><span class="price">10 €</span></div>
        <div class="card"><h3>Blue shoe</h3><a href="/2">More</a><span class="price">12 €</span></div>
        <div class="card"><h3>Green shoe</h3><a href="/3">More</a><span class="price">9 €</span></div></div>"#;

    #[test]
    fn repeated_parts_are_found() {
        assert_eq!(repeated(&Html::parse_document(SHOP))[0].part, "div.card");
    }

    #[test]
    fn menus_are_not_suggested() {
        assert!(repeated(&Html::parse_document(SHOP)).iter().all(|r| !r.part.contains("menu")));
    }

    #[test]
    fn fields_get_a_name() {
        let found = fields(&Html::parse_document(SHOP), "div.card", &Url::parse("https://a.example/").unwrap()).unwrap();
        assert_eq!(found.iter().map(|f| f.field.name.as_str()).collect::<Vec<_>>(), ["Title", "Text", "Link", "Price"]);
    }

    #[test]
    fn a_title_behind_a_linked_picture_is_found() {
        let html = Html::parse_document("<div class='c'><a href='/1'><img src='/1.jpg'></a><h3><a href='/1'>Red shoe</a></h3></div>");
        let found = fields(&html, "div.c", &Url::parse("https://a.example/").unwrap()).unwrap();
        assert!(found.iter().any(|f| f.field.part == "h3 > a" && f.sample == "Red shoe"));
    }

    #[test]
    fn rows_of_a_table_are_found() {
        let row = "<tr><td>Oslo city</td><td>7 degrees</td></tr>".repeat(4);
        assert_eq!(repeated(&Html::parse_document(&format!("<table class='w'><tr><th>City</th><th>Now</th></tr>{row}</table>")))[0].part, "table.w tr:has(td)");
    }
}

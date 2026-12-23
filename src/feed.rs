//! Reads news feeds (RSS and Atom).

use quick_xml::events::Event;
use quick_xml::Reader;
use serde_json::{json, Value};

const MOST_ITEMS: usize = 100;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub link: String,
    pub text: String,
    pub date: String,
}

impl Item {
    pub fn value(&self) -> Value {
        json!({ "title": self.title, "link": self.link, "text": self.text, "date": self.date })
    }
}

/// Plain text without the tags of a web page.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut is_tag = false;
    for c in html.chars() {
        match c { '<' => is_tag = true, '>' if is_tag => { is_tag = false; out.push(' ') }, _ if !is_tag => out.push(c), _ => {} }
    }
    let out = [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")].iter().fold(out, |t, (a, b)| t.replace(a, b));
    out.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(2000).collect()
}

/// The items, newest first as the feed gives them.
pub fn read(xml: &str) -> Result<Vec<Item>, String> {
    let mut reader = Reader::from_str(xml);
    let mut items: Vec<Item> = Vec::new();
    let mut item: Option<Item> = None;
    let (mut name, mut text, mut is_feed) = (String::new(), String::new(), false);
    loop {
        let event = reader.read_event().map_err(|_| "The feed is damaged")?;
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                name = tag.local_name().as_ref().to_lowercase();
                text.clear();
                match name.as_str() {
                    "rss" | "feed" | "rdf" => is_feed = true,
                    "item" | "entry" => item = Some(Item::default()),
                    "link" => if let Some(item) = &mut item {
                        let get = |key: &str| tag.try_get_attribute(key).ok().flatten().and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok().map(|v| v.into_owned()));
                        // Atom has several links. The one without "rel" or with "alternate" is the page.
                        if let Some(href) = get("href").filter(|_| get("rel").is_none_or(|r| r == "alternate")) { item.link = href; }
                    },
                    _ => {}
                }
            }
            Event::Text(t) => text += &t,
            Event::CData(t) => text += &t,
            // "&amp;" and "&#8217;" arrive as their own pieces.
            Event::GeneralRef(r) => match r.resolve_char_ref() {
                Ok(Some(c)) => text.push(c),
                _ => text += match &*r { "amp" => "&", "lt" => "<", "gt" => ">", "quot" => "\"", "apos" => "'", _ => " " },
            },
            Event::End(tag) => {
                let end = tag.local_name().as_ref().to_lowercase();
                if matches!(end.as_str(), "item" | "entry") {
                    if let Some(mut done) = item.take() {
                        if done.id.is_empty() { done.id = if done.link.is_empty() { done.title.clone() } else { done.link.clone() }; }
                        if !done.id.is_empty() { items.push(done); }
                        if items.len() == MOST_ITEMS { break }
                    }
                } else if let Some(item) = item.as_mut().filter(|_| end == name) {
                    let value = text.trim();
                    match end.as_str() {
                        "title" => item.title = plain(value),
                        "link" if !value.is_empty() => item.link = value.to_owned(),
                        "guid" | "id" => item.id = value.to_owned(),
                        "description" | "summary" => item.text = plain(value),
                        "encoded" | "content" if item.text.is_empty() => item.text = plain(value),
                        "pubdate" | "published" | "date" => item.date = value.to_owned(),
                        "updated" if item.date.is_empty() => item.date = value.to_owned(),
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if is_feed { Ok(items) } else { Err("This page is not a news feed".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rss_items_have_a_title_and_a_link() {
        let items = read("<rss><channel><title>Blog</title><item><title>Fish &amp; Chips</title><link>https://a.example/1</link></item></channel></rss>").unwrap();
        assert_eq!((items[0].title.as_str(), items[0].link.as_str()), ("Fish & Chips", "https://a.example/1"));
    }

    #[test]
    fn atom_links_lead_to_the_page() {
        let items = read(r#"<feed><entry><title>A</title><link rel="self" href="https://a.example/x.xml"/><link href="https://a.example/1"/></entry></feed>"#).unwrap();
        assert_eq!(items[0].link, "https://a.example/1");
    }

    #[test]
    fn descriptions_lose_their_tags() {
        let items = read("<rss><item><title>A</title><description><![CDATA[<p>Hello <b>you</b></p>]]></description></item></rss>").unwrap();
        assert_eq!(items[0].text, "Hello you");
    }

    #[test]
    fn a_web_page_is_not_a_feed() {
        assert!(read("<html><body>Hello</body></html>").is_err());
    }
}

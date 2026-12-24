//! Shows what an AI wrote in Markdown, without anything it could smuggle in.

use maud::{Markup, PreEscaped};
use pulldown_cmark::{html::push_html, Event, Options, Parser, Tag, TagEnd};

/// Pictures and HTML are left out, and so are links, unless their address is one of `links`.
pub fn shown(text: &str, links: &[String]) -> Markup {
    let mut kept = Vec::new();
    let events = Parser::new_ext(text, Options::ENABLE_TABLES).filter_map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        Event::Start(Tag::Link { ref dest_url, .. }) => { let ok = links.iter().any(|l| **l == **dest_url); kept.push(ok); ok.then_some(event) }
        Event::End(TagEnd::Link) => kept.pop().unwrap_or(false).then_some(event),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        other => Some(other),
    });
    let mut out = String::new();
    push_html(&mut out, events);
    PreEscaped(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_links_become_text() {
        assert_eq!(shown("[here](https://evil.example/)", &[]).0, "<p>here</p>\n");
    }

    #[test]
    fn known_links_stay() {
        assert!(shown("[here](https://a.example/)", &["https://a.example/".into()]).0.contains("<a href=\"https://a.example/\">here</a>"));
    }

    #[test]
    fn html_is_only_text() {
        assert!(!shown("<script>alert(1)</script>", &[]).0.contains("<script"));
    }
}

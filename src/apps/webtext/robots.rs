//! The rules a website gives to programs that read it (robots.txt), and its list of pages.

/// What we call ourselves. Websites can address us by this name.
pub const NAME: &str = "website-reader";

#[derive(Debug, Default, Clone)]
pub struct Rules {
    rules: Vec<(bool, String)>,
    pub delay_secs: Option<u64>,
    pub sitemaps: Vec<String>,
}

impl Rules {
    /// Uses the part for our name, or the part for everyone.
    pub fn parse(text: &str) -> Self {
        let mut ours: Option<Self> = None;
        let mut everyone = Self::default();
        let mut sitemaps = Vec::new();
        let (mut is_ours, mut is_everyone, mut was_name) = (false, false, false);
        for line in text.lines().take(20_000) {
            let Some((key, value)) = line.split('#').next().unwrap_or("").split_once(':') else { continue };
            let (key, value) = (key.trim().to_lowercase(), value.trim());
            if key == "sitemap" { sitemaps.push(value.to_owned()); continue }
            if key == "user-agent" {
                if !was_name { (is_ours, is_everyone) = (false, false); }
                was_name = true;
                if value == "*" { is_everyone = true } else if value.to_lowercase() == NAME { is_ours = true; ours.get_or_insert_default(); }
                continue;
            }
            was_name = false;
            let add = |rules: &mut Self| match key.as_str() {
                "allow" | "disallow" if !value.is_empty() => rules.rules.push((key == "allow", value.to_owned())),
                "crawl-delay" => rules.delay_secs = value.parse::<f64>().ok().map(|s| s.clamp(0.0, 60.0).ceil() as u64),
                _ => {}
            };
            if is_everyone { add(&mut everyone); }
            if is_ours { if let Some(ours) = &mut ours { add(ours); } }
        }
        Self { sitemaps, ..ours.unwrap_or(everyone) }
    }

    /// The longest rule that fits wins, and "allow" wins a tie.
    pub fn allow(&self, path: &str) -> bool {
        self.rules.iter().filter(|r| fits(&r.1, path)).max_by_key(|r| (r.1.len(), r.0)).is_none_or(|r| r.0)
    }
}

/// "*" stands for anything, and "$" for the end.
fn fits(rule: &str, path: &str) -> bool {
    let (rule, to_end) = rule.strip_suffix('$').map_or((rule, false), |r| (r, true));
    let mut parts = rule.split('*');
    let Some(mut rest) = parts.next().and_then(|first| path.strip_prefix(first)) else { return false };
    let mut parts: Vec<&str> = parts.collect();
    let last = if to_end { parts.pop() } else { None };
    for part in parts {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    match (to_end, last) { (false, _) => true, (true, None) => rest.is_empty(), (true, Some(last)) => rest.ends_with(last) }
}

/// The addresses in a sitemap, or in a list of sitemaps.
pub fn addresses(xml: &str) -> Vec<String> {
    xml.split("<loc>").skip(1).filter_map(|p| p.split("</loc>").next()).map(|a| a.trim().trim_start_matches("<![CDATA[").trim_end_matches("]]>").replace("&amp;", "&")).take(20_000).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_rule_wins() {
        let rules = Rules::parse("User-agent: *\nDisallow: /shop\nAllow: /shop/open");
        assert_eq!((rules.allow("/shop/a"), rules.allow("/shop/open/a")), (false, true));
    }

    #[test]
    fn rules_for_other_programs_do_not_count() {
        assert!(Rules::parse("User-agent: Other\nDisallow: /").allow("/"));
    }

    #[test]
    fn rules_for_our_name_replace_the_general_ones() {
        assert!(Rules::parse("User-agent: *\nDisallow: /\n\nUser-agent: website-reader\nDisallow: /x").allow("/a"));
    }

    #[test]
    fn stars_and_ends_are_understood() {
        let rules = Rules::parse("User-agent: *\nDisallow: /*.pdf$");
        assert_eq!((rules.allow("/a/b.pdf"), rules.allow("/a/b.pdf?x")), (false, true));
    }

    #[test]
    fn names_in_a_row_share_their_rules() {
        assert!(!Rules::parse("User-agent: Other\nUser-agent: *\nDisallow: /a").allow("/a"));
    }
}

//! Turns what was read into problems, in plain words, and a score.

use super::read::{Facts, Whole};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level { High, Medium, Low }

/// What a problem means and how it's solved.
pub struct Kind { pub word: &'static str, pub level: Level, pub title: &'static str, pub why: &'static str, pub fix: &'static str }

const fn kind(word: &'static str, level: Level, title: &'static str, why: &'static str, fix: &'static str) -> Kind { Kind { word, level, title, why, fix } }

pub const KINDS: [Kind; 25] = [
    kind("closed", Level::High, "Google is shut out", "The file robots.txt tells Google not to read the website, so it can't be found.", "Remove the line \"Disallow: /\" for Google or for everyone in robots.txt."),
    kind("insecure", Level::High, "No secure connection", "Browsers warn visitors, and Google prefers secure websites.", "Turn on HTTPS at the web host. It's free with most of them."),
    kind("broken", Level::High, "Links that lead nowhere", "Visitors end on an error page, and search engines stop there too.", "Correct or remove these links, or send the old address to a new page."),
    kind("down", Level::High, "Pages that can't be opened", "They answer with an error of the server.", "Ask your web host or developer to look at the server's log for these addresses."),
    kind("untitled", Level::High, "Pages without a title", "The title is the blue line in Google and the most important text for being found.", "Give each page a title of its own, with what it offers and where, in up to 60 letters."),
    kind("hidden", Level::High, "Pages hidden from search engines", "They carry the mark \"noindex\", so Google leaves them out. That's right for a thank-you page, but not for one that should be found.", "Remove the mark in the settings of the page, if people should find it."),
    kind("phone", Level::High, "Pages not made for phones", "Most people search on a phone, and Google looks at the phone version first.", "Use a design that adapts to phones, with the viewport line in the head of the page."),
    kind("open_door", Level::Medium, "The insecure address still works", "People and links can end on the version without a secure connection.", "Send every http address to https. Web hosts call it \"force HTTPS\"."),
    kind("same_title", Level::Medium, "Pages with the same title", "Google can't tell which one fits a search, and people can't either.", "Say in each title what is special about that page."),
    kind("same_text", Level::Medium, "Pages with the same text", "Search engines show only one of them and may pick the wrong one.", "Keep one page and send the others to it, or name the main one with a canonical link."),
    kind("undescribed", Level::Medium, "Pages without a description", "Google often shows the description under the title. Without one it takes some words from the page.", "Write one or two sentences for each page that make people want to click, in up to 155 letters."),
    kind("headless", Level::Medium, "Pages without a main heading", "The main heading (h1) tells people and programs what the page is about.", "Add one main heading at the top."),
    kind("slow", Level::Medium, "Slow pages", "The server needs more than 1.5 seconds before anything appears. Many visitors leave.", "Turn on caching, or move to a faster web host."),
    kind("pictures", Level::Medium, "Pictures without a description", "Google and people who can't see the picture don't know what it shows.", "Describe each picture in a few words (alt text). Leave the text empty for decoration."),
    kind("mixed", Level::Medium, "Insecure parts in secure pages", "Browsers block or mark pictures and scripts that come over http.", "Change these addresses to https."),
    kind("scripted", Level::Medium, "Pages that are empty without JavaScript", "Most AI assistants and some search engines don't run JavaScript. They see an empty page.", "Let the server send the text with the page. Developers call it server-side rendering."),
    kind("ai_closed", Level::Medium, "AI assistants are shut out", "robots.txt keeps these programs away, so their assistants know less about the business. Some owners want that.", "If you want to be named in AI answers, allow these programs in robots.txt. Those for search matter most."),
    kind("unlisted", Level::Medium, "No list of pages", "A sitemap tells search engines which pages there are, so new ones are found sooner.", "Most website systems make a sitemap with one click. Name it in robots.txt and enter it in Google Search Console."),
    kind("soft", Level::Medium, "Missing pages look like real ones", "The website answers \"all fine\" for addresses that don't exist, so search engines collect empty pages.", "Set the server to answer 404 for pages that don't exist."),
    kind("thin", Level::Low, "Pages with little text", "Fewer than 100 words give search engines little to go by. That's fine for a contact page.", "Answer the questions customers ask about this subject, or join small pages into one."),
    kind("long_title", Level::Low, "Titles that are too long", "Google cuts titles after about 60 letters.", "Put the important words first and shorten the rest."),
    kind("far", Level::Low, "Pages far from the first page", "They need more than three clicks, so they seem unimportant.", "Link to them from the first page or from a page with an overview."),
    kind("alone", Level::Low, "Pages no other page links to", "They are in the website's list of pages, but visitors can't get there.", "Link to them from a page that fits, or delete them."),
    kind("moved", Level::Low, "Links that take a detour", "The link goes to an old address that sends people on. It works, but costs time.", "Link to the new address directly."),
    kind("unmarked", Level::Low, "No data about the business", "Marks for programs (schema.org) say what the business is, where it is and when it's open. Google can show them.", "Add a block for \"LocalBusiness\" or \"Organization\" to the first page."),
];

/// Enough to see what is wrong. The count is always complete.
const MOST_PLACES: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub kind: String,
    pub count: u32,
    /// Page and what is wrong there.
    pub places: Vec<(String, String)>,
}

/// Problems of the website as a whole, not of single pages.
const FOR_THE_WHOLE: [&str; 7] = ["closed", "insecure", "open_door", "ai_closed", "unlisted", "soft", "unmarked"];

impl Problem {
    pub fn is_of_the_whole(&self) -> bool { FOR_THE_WHOLE.contains(&self.kind.as_str()) }

    pub fn about(&self) -> Option<&'static Kind> { KINDS.iter().find(|k| k.word == self.kind) }
}

/// All problems, the worst first.
pub fn problems(whole: &Whole, pages: &[Facts]) -> Vec<Problem> {
    let mut found: HashMap<&str, Vec<(String, String)>> = HashMap::new();
    let mut add = |kind: &'static str, page: &str, what: String| found.entry(kind).or_default().push((page.to_owned(), what));
    let Some(home) = pages.first() else { return vec![] };
    let good: Vec<&Facts> = pages.iter().filter(|p| p.is_page).collect();
    let by_url: HashMap<&str, &Facts> = pages.iter().map(|p| (p.url.as_str(), p)).collect();
    let moved: HashMap<&str, &str> = whole.moved.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();

    if whole.google_is_shut_out { add("closed", &home.url, String::new()); }
    if home.url.starts_with("http://") { add("insecure", &home.url, String::new()); } else if whole.stays_insecure { add("open_door", &home.url, String::new()); }
    if !whole.shut_out_ai.is_empty() { add("ai_closed", &home.url, whole.shut_out_ai.join(", ")); }
    if !whole.has_list { add("unlisted", &home.url, String::new()); }
    if whole.missing_looks_fine { add("soft", &home.url, String::new()); }
    if home.is_page && !home.has_data { add("unmarked", &home.url, String::new()); }

    for page in pages {
        for link in &page.links {
            if let Some(there) = moved.get(link.as_str()) { add("moved", &page.url, format!("{link} leads to {there}")); }
            let there = by_url.get(moved.get(link.as_str()).copied().unwrap_or(link));
            if let Some(t) = there.filter(|t| (400..500).contains(&t.status) && t.status != 429 && t.status != 401 && t.status != 403) { add("broken", &page.url, format!("{} ({})", t.url, t.status)); }
        }
        if page.status == 0 || page.status >= 500 { add("down", &page.url, if page.status == 0 { page.error.clone() } else { format!("The website answered {}", page.status) }); }
    }
    for page in &good {
        let url = page.url.as_str();
        if page.is_hidden { add("hidden", url, String::new()); continue }
        if !page.has_phone_view { add("phone", url, String::new()); }
        if page.ms > 1500 { add("slow", url, format!("{:.1} seconds", page.ms as f64 / 1000.0)); }
        if page.pictures_without_words > 0 { add("pictures", url, if page.pictures_without_words == 1 { "1 picture".into() } else { format!("{} pictures", page.pictures_without_words) }); }
        if !page.insecure.is_empty() { add("mixed", url, page.insecure.clone()); }
        if page.is_copy { continue }
        if page.title.is_empty() { add("untitled", url, String::new()); } else if page.title.chars().count() > 65 { add("long_title", url, page.title.clone()); }
        if page.about.is_empty() { add("undescribed", url, String::new()); }
        if page.words < 20 && page.has_scripts { add("scripted", url, String::new()); }
        else {
            if page.h1 == 0 { add("headless", url, String::new()); }
            if page.words < 100 { add("thin", url, if page.words == 1 { "1 word".into() } else { format!("{} words", page.words) }); }
        }
        match page.clicks { None => add("alone", url, String::new()), Some(n) if n > 3 => add("far", url, format!("{n} clicks")), _ => {} }
    }
    // Pages that name another one as the original are meant to be the same.
    let own: Vec<&&Facts> = good.iter().filter(|p| !p.is_copy && !p.is_hidden).collect();
    let mut same: HashMap<(&str, &str), Vec<&str>> = HashMap::new();
    for page in &own {
        if !page.title.is_empty() { same.entry(("same_title", &page.title)).or_default().push(&page.url); }
        if page.words >= 20 { same.entry(("same_text", &page.text)).or_default().push(&page.url); }
    }
    let twins: HashSet<&str> = same.iter().filter(|(k, u)| k.0 == "same_text" && u.len() > 1).flat_map(|(_, u)| u.iter().skip(1).copied()).collect();
    for ((kind, text), urls) in &same {
        // The same page twice has the same title too. Once is enough.
        let urls: Vec<&str> = urls.iter().filter(|u| *kind == "same_text" || !twins.contains(*u)).copied().collect();
        if urls.len() < 2 { continue }
        let what = |n: usize| if *kind == "same_title" { (*text).to_owned() } else { format!("Same as {}", urls[usize::from(n == 0)]) };
        for (n, url) in urls.iter().enumerate() { add(if *kind == "same_title" { "same_title" } else { "same_text" }, url, what(n)); }
    }
    KINDS.iter().filter_map(|k| {
        let mut places = found.remove(k.word)?;
        // Pages with the same title stand together.
        if k.word == "same_title" { places.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0))); } else if k.word == "same_text" { places.sort(); }
        let count = places.len() as u32;
        places.truncate(MOST_PLACES);
        Some(Problem { kind: k.word.into(), count, places })
    }).collect()
}

/// 100 without problems. A problem on every page costs the most.
pub fn score(problems: &[Problem], pages: usize) -> u32 {
    let lost: f64 = problems.iter().filter_map(|p| Some((p, p.about()?))).map(|(p, k)| {
        let weight = match (k.word, k.level) { ("closed", _) => 60.0, (_, Level::High) => 16.0, (_, Level::Medium) => 7.0, (_, Level::Low) => 3.0 };
        let on: HashSet<&str> = p.places.iter().map(|x| x.0.as_str()).collect();
        let share = if FOR_THE_WHOLE.contains(&k.word) || p.count > MOST_PLACES as u32 { 1.0 } else { on.len() as f64 / pages.max(1) as f64 };
        weight * (0.3 + 0.7 * share.min(1.0))
    }).sum();
    (100.0 - lost).round().max(0.0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str) -> Facts {
        Facts { url: url.into(), status: 200, is_page: true, title: format!("Title {url}"), about: "About".into(), h1: 1, words: 300, text: url.into(), clicks: Some(1), has_phone_view: true, has_data: true, ..Default::default() }
    }

    fn whole() -> Whole { Whole { has_rules: true, has_list: true, ..Default::default() } }

    fn kinds(pages: &[Facts]) -> Vec<String> { problems(&whole(), pages).into_iter().map(|p| p.kind).collect() }

    #[test]
    fn a_good_website_gets_100() {
        let found = problems(&whole(), &[page("https://a.example/")]);
        assert_eq!((score(&found, 1), found), (100, vec![]));
    }

    #[test]
    fn broken_links_are_shown_where_they_are() {
        let home = Facts { links: vec!["https://a.example/x".into()], ..page("https://a.example/") };
        let gone = Facts { url: "https://a.example/x".into(), status: 404, ..Default::default() };
        assert_eq!(problems(&whole(), &[home, gone])[0].places, [("https://a.example/".into(), "https://a.example/x (404)".into())]);
    }

    #[test]
    fn hidden_pages_need_nothing_else() {
        assert_eq!(kinds(&[page("https://a.example/"), Facts { is_hidden: true, title: String::new(), ..page("https://a.example/thanks") }]), ["hidden"]);
    }

    #[test]
    fn the_same_page_twice_is_one_problem() {
        let twin = |url: &str| Facts { title: "Shoes".into(), text: "shoes".into(), ..page(url) };
        assert_eq!(kinds(&[twin("https://a.example/"), twin("https://a.example/b")]), ["same_text"]);
    }

    #[test]
    fn copies_that_name_the_original_are_fine() {
        assert!(kinds(&[page("https://a.example/"), Facts { is_copy: true, title: "Title https://a.example/".into(), ..page("https://a.example/?sort=price") }]).is_empty());
    }

    #[test]
    fn one_bad_page_costs_less_than_all() {
        let bad = |url: &str| Facts { about: String::new(), ..page(url) };
        let of = |pages: &[Facts]| score(&problems(&whole(), pages), pages.len());
        assert!(of(&[bad("https://a.example/"), page("https://a.example/b")]) > of(&[bad("https://a.example/"), bad("https://a.example/b")]));
    }
}

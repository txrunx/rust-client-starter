//! Adds the time up: by project, by program, by window and by hour or day.

use super::*;
use std::collections::HashMap;

/// A shorter pause doesn't end a stretch of work.
const BREAK_MS: u64 = 5 * 60_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub start: u64,
    pub end: u64,
    /// Empty for time added by hand.
    pub app: String,
    pub title: String,
    /// 0 is not sorted yet.
    pub project: u64,
}

impl Part {
    pub fn ms(&self) -> u64 {
        self.end - self.start
    }
}

/// The project with the longest word that fits, so "Harbor shop" wins over "shop".
fn project_of(words: &[(String, u64)], app: &str, title: &str) -> u64 {
    let both = format!("{app}\n{title}").to_lowercase();
    words.iter().find(|(word, _)| both.contains(word)).map_or(0, |w| w.1)
}

/// Time added by hand replaces what was recorded in the same minutes.
pub fn parts(projects: &[Project], spans: Vec<Span>, mut by_hand: Vec<(u64, u64, Entry)>) -> Vec<Part> {
    let mut words: Vec<(String, u64)> = projects.iter().flat_map(|p| p.words.iter().map(|w| (w.to_lowercase(), p.id))).collect();
    words.sort_by_key(|(word, _)| std::cmp::Reverse(word.chars().count()));
    by_hand.sort_by_key(|h| h.0);
    let mut known: HashMap<(String, String), u64> = HashMap::new();
    let mut out: Vec<Part> = Vec::new();
    for Span { start, end, app, title } in spans {
        let project = *known.entry((app.clone(), title.clone())).or_insert_with(|| project_of(&words, &app, &title));
        let mut add = |start: u64, end: u64| if end > start { out.push(Part { start, end, app: app.clone(), title: title.clone(), project }) };
        let mut at = start;
        for (from, to, _) in by_hand.iter().filter(|h| h.0 < end && h.1 > start) {
            add(at, *from);
            at = at.max(*to);
        }
        add(at, end);
    }
    for (start, end, entry) in by_hand {
        let project = if projects.iter().any(|p| p.id == entry.project) { entry.project } else { 0 };
        out.push(Part { start, end, app: String::new(), title: entry.what, project });
    }
    out.sort_by_key(|p| p.start);
    out
}

/// Sums per key, biggest first.
pub fn ranking<K: std::hash::Hash + Eq + Ord + Clone>(parts: impl Iterator<Item = (K, u64)>) -> Vec<(K, u64)> {
    let mut sums: HashMap<K, u64> = HashMap::new();
    for (key, ms) in parts { *sums.entry(key).or_default() += ms; }
    let mut out: Vec<(K, u64)> = sums.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Time per project in each slot. The slots are given by their starts, plus the end of the last one.
pub fn slots(parts: &[Part], edges: &[u64]) -> Vec<Vec<(u64, u64)>> {
    let mut sums: Vec<HashMap<u64, u64>> = vec![HashMap::new(); edges.len().saturating_sub(1)];
    for part in parts {
        let first = edges.partition_point(|e| *e <= part.start).saturating_sub(1);
        for (slot, edge) in sums.iter_mut().zip(edges.windows(2)).skip(first).take_while(|(_, e)| e[0] < part.end) {
            let ms = part.end.min(edge[1]).saturating_sub(part.start.max(edge[0]));
            if ms > 0 { *slot.entry(part.project).or_default() += ms; }
        }
    }
    sums.into_iter().map(|s| { let mut s: Vec<_> = s.into_iter().collect(); s.sort_by_key(|(id, _)| if *id == 0 { u64::MAX } else { *id }); s }).collect()
}

#[derive(Debug, Serialize)]
pub struct Named {
    pub name: String,
    pub ms: u64,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub total_ms: u64,
    pub first: Option<u64>,
    pub last: Option<u64>,
    /// Without a break of 5 minutes or more.
    pub longest_ms: u64,
    pub sorted_ms: u64,
    pub projects: Vec<Named>,
    pub programs: Vec<Named>,
}

pub const NOT_SORTED: &str = "Not sorted";
pub const BY_HAND: &str = "Added by hand";

pub fn name_of(projects: &[Project], id: u64) -> &str {
    projects.iter().find(|p| p.id == id).map_or(NOT_SORTED, |p| &p.name)
}

pub fn program(part: &Part) -> &str {
    if part.app.is_empty() { BY_HAND } else { &part.app }
}

pub fn summary(projects: &[Project], parts: &[Part]) -> Summary {
    let mut longest = 0;
    let mut stretch: Option<(u64, u64)> = None;
    for part in parts {
        stretch = match stretch {
            Some((start, end)) if part.start < end + BREAK_MS => Some((start, end.max(part.end))),
            _ => Some((part.start, part.end)),
        };
        longest = stretch.map_or(longest, |(start, end)| longest.max(end - start));
    }
    let named = |list: Vec<(&str, u64)>| list.into_iter().map(|(name, ms)| Named { name: name.to_owned(), ms }).collect();
    Summary {
        total_ms: parts.iter().map(Part::ms).sum(),
        first: parts.first().map(|p| p.start),
        last: parts.iter().map(|p| p.end).max(),
        longest_ms: longest,
        sorted_ms: parts.iter().filter(|p| p.project > 0).map(Part::ms).sum(),
        projects: named(ranking(parts.iter().map(|p| (name_of(projects, p.project), p.ms())))),
        programs: named(ranking(parts.iter().map(|p| (program(p), p.ms())))),
    }
}

/// Time without a project that belongs together, and the word that would sort it.
pub struct Loose {
    pub word: String,
    pub app: String,
    pub ms: u64,
    pub titles: Vec<String>,
}

pub fn loose(parts: &[Part]) -> Vec<Loose> {
    let of = |p: &Part| {
        let word = last_part(&p.title);
        // A title without parts, like "Untitled", says less than the program.
        let word = if word.len() == p.title.trim().len() || word.chars().count() < 3 { p.app.as_str() } else { word };
        (word.chars().take(100).collect::<String>(), p.app.clone())
    };
    let open: Vec<&Part> = parts.iter().filter(|p| p.project == 0 && !p.app.is_empty() && p.app != record::PRIVATE).collect();
    ranking(open.iter().map(|p| (of(p), p.ms()))).into_iter().filter(|(_, ms)| *ms >= 60_000).take(20).map(|((word, app), ms)| {
        let mine = open.iter().filter(|p| of(p) == (word.clone(), app.clone()) && !p.title.is_empty());
        let titles = ranking(mine.map(|p| (p.title.clone(), p.ms()))).into_iter().take(3).map(|t| t.0).collect();
        Loose { word, app, ms, titles }
    }).collect()
}

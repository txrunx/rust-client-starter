//! Transcripts as text, and as subtitles.

use super::{name_of, spread, Cue};
use crate::ears::{Line, Word};

/// What fits on a screen: two rows of this many letters.
const ROW: usize = 42;
const LONGEST: f32 = 6.5;

fn clock(seconds: f32, point: char) -> String {
    let ms = (f64::from(seconds.max(0.0)) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{point}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// 75 seconds -> "1:15"
pub fn short_clock(seconds: f32) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn ends_sentence(word: &str) -> bool { word.trim_end_matches(['"', ')', '”', '’', '»']).ends_with(['.', '!', '?', '…', '。', '？', '！']) }

/// Letters of Chinese and Japanese are twice as wide.
fn width(text: &str) -> usize { text.chars().map(|c| if ('\u{1100}'..='\u{ffdc}').contains(&c) && !('\u{1e00}'..='\u{2fff}').contains(&c) { 2 } else { 1 }).sum() }

/// Starts a new group of words whenever `is_new` says so: (group so far, next word).
fn groups(line: &Line, is_new: impl Fn(&[Word], &Word) -> bool) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for word in &line.words {
        match out.last_mut() {
            Some(open) if !is_new(&open.words, word) => open.words.push(word.clone()),
            _ => out.push(Line { speaker: line.speaker, words: vec![word.clone()] }),
        }
    }
    out
}

pub fn sentences(line: &Line) -> Vec<Line> { groups(line, |open, _| open.last().is_some_and(|w| ends_sentence(&w.text))) }

/// Pieces that are short enough to read while they are said.
fn subtitles(lines: &[Line]) -> Vec<Line> {
    let mut out: Vec<Line> = lines.iter().flat_map(|l| groups(l, |open, next| {
        let long = open.iter().map(|w| width(&w.text)).sum::<usize>();
        let last = &open[open.len() - 1];
        long + width(&next.text) > 2 * ROW - 6 || next.end - open[0].start > LONGEST || next.start - last.end > 0.8 || (ends_sentence(&last.text) && long > ROW / 2)
    })).filter(|l| !l.text().is_empty()).collect();
    // Very short ones stay a moment longer, but not into the next one.
    for n in 0..out.len() {
        let most = out.get(n + 1).map_or(f32::MAX, Line::start);
        let (start, end) = (out[n].start(), out[n].end());
        if let Some(last) = out[n].words.last_mut() { last.end = end.max((start + 1.2).min(most)); }
    }
    out
}

/// Breaks a long subtitle near its middle.
fn rows(text: &str) -> String {
    if width(text) <= ROW { return text.to_owned() }
    let middle = text.len() / 2;
    text.match_indices(' ').min_by_key(|(at, _)| at.abs_diff(middle)).map_or_else(|| text.to_owned(), |(at, _)| format!("{}\n{}", &text[..at], &text[at + 1..]))
}

pub fn srt(lines: &[Line]) -> String {
    subtitles(lines).iter().enumerate().map(|(n, l)| format!("{}\n{} --> {}\n{}\n\n", n + 1, clock(l.start(), ','), clock(l.end(), ','), rows(&l.text()))).collect()
}

/// For websites. It also says who speaks.
pub fn vtt(lines: &[Line], names: &[String]) -> String {
    let safe = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let cues: String = subtitles(lines).iter().map(|l| {
        let who = if names.len() > 1 { format!("<v {}>", safe(&name_of(names, l.speaker))) } else { String::new() };
        format!("{} --> {}\n{who}{}\n\n", clock(l.start(), '.'), clock(l.end(), '.'), safe(&rows(&l.text())))
    }).collect();
    format!("WEBVTT\n\n{cues}")
}

pub fn plain(lines: &[Line], names: &[String]) -> String {
    lines.iter().map(|l| if names.len() > 1 { format!("[{}] {}: {}\n\n", short_clock(l.start()), name_of(names, l.speaker), l.text()) } else { format!("[{}] {}\n\n", short_clock(l.start()), l.text()) }).collect()
}

/// What a voice-over says, for subtitles.
pub fn from_cues(cues: &[Cue]) -> Vec<Line> {
    cues.iter().map(|c| Line { speaker: 0, words: spread(c.start, c.end, c.text.split_whitespace().map(|w| format!(" {w}")).collect()) }).collect()
}

//! Turns one look per second into spans of time, and saves them.

use super::look::{Eyes, Seen};
use super::*;
use std::sync::MutexGuard;

/// A longer hole means that the computer slept or the program was stopped.
const LONGEST_GAP_MS: u64 = 30_000;
const SAVE_EVERY: u32 = 30;
pub const PRIVATE: &str = "Private";

#[derive(Default)]
pub struct Memory {
    open: Option<Span>,
    waiting: Vec<Span>,
    /// Everything recorded after this moment has to go, because nobody was there.
    away_since: Option<u64>,
    is_away: bool,
}

#[derive(Default)]
pub struct Engine(Mutex<Memory>);

impl Engine {
    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        let mut m = self.memory();
        let open = m.open.take();
        m.waiting.extend(open);
        m.is_away = false;
    }

    pub fn see(&self, now: u64, seen: Seen, private: &[String]) {
        let mut m = self.memory();
        // Also when the clock was set back.
        if m.open.as_ref().is_some_and(|s| now < s.end || now - s.end > LONGEST_GAP_MS) {
            let open = m.open.take();
            m.waiting.extend(open);
        }
        match seen {
            Seen::Nothing => {}
            Seen::Away { since } => {
                if m.is_away { return }
                let open = m.open.take();
                m.waiting.extend(open);
                m.waiting.retain(|s| s.start < since);
                for span in &mut m.waiting { span.end = span.end.min(since); }
                // Not saved yet: an earlier moment covers more.
                m.is_away = true;
                m.away_since = Some(m.away_since.map_or(since, |earlier| earlier.min(since)));
            }
            Seen::Window { app, title } => {
                m.is_away = false;
                let (app, title) = cleaned(&app, &title, private);
                if let Some(open) = &mut m.open {
                    open.end = now;
                    if open.app == app && open.title == title { return }
                }
                let open = m.open.replace(Span { start: now, end: now, app, title });
                m.waiting.extend(open);
            }
        }
    }
}

/// Without the parts that change all the time or say the same twice.
fn cleaned(app: &str, title: &str, private: &[String]) -> (String, String) {
    let app: String = app.chars().filter(|c| !is_unseen(*c)).take(100).collect();
    let title: String = title.chars().filter(|c| !is_unseen(*c)).take(300).collect();
    let both = format!("{app}\n{title}").to_lowercase();
    if private.iter().any(|word| both.contains(&word.to_lowercase())) { return (PRIVATE.into(), String::new()) }
    let mut rest = title.trim();
    // "(3) Inbox", "● main.rs" and turning wheels.
    if let Some((count, after)) = rest.strip_prefix('(').and_then(|t| t.split_once(") ")) {
        if count.trim_end_matches('+').parse::<u32>().is_ok() { rest = after; }
    }
    rest = rest.trim_start_matches(|c: char| !c.is_alphanumeric() && !"\"'([{<@#$€£/\\~.".contains(c));
    // "Report - Google Chrome"
    if let Some(before) = rest.strip_suffix(app.as_str()) {
        rest = before.trim_end().trim_end_matches(['-', '–', '—', '|']).trim_end();
    }
    (app, rest.to_owned())
}

/// Letters without a width, which some titles contain.
fn is_unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}')
}

pub fn save_now(app: &App) -> Result<()> {
    let mut m = app.apps.mytime.memory();
    if m.waiting.is_empty() && m.open.is_none() && m.away_since.is_none() { return Ok(()) }
    app.db.write(|w| {
        let mut table = w.0.open_table(SPANS)?;
        if let Some(since) = m.away_since {
            table.retain_in(since.., |_, _| false)?;
            let last = table.last()?.map(|(k, v)| Span::read(k.value(), v.value())).transpose()?;
            if let Some(last) = last.filter(|s| s.end > since) {
                table.insert(last.start, Span { end: since, ..last }.bytes()?.as_slice())?;
            }
        }
        for span in m.waiting.iter().chain(&m.open).filter(|s| s.end > s.start) {
            table.insert(span.start, span.bytes()?.as_slice())?;
        }
        Ok(())
    })?;
    m.waiting.clear();
    m.away_since = None;
    Ok(())
}

pub async fn record(app: App) {
    let mut eyes = Eyes::default();
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    let away_ms = app.config.mytime.away_minutes * 60_000;
    for turn in 1u32.. {
        timer.tick().await;
        let done = app.db.read(|r| settings(r)).and_then(|settings| {
            if settings.on {
                let now = now_ms();
                app.apps.mytime.see(now, eyes.look(now, away_ms), &settings.private);
            }
            if turn % SAVE_EVERY == 0 { save_now(&app) } else { Ok(()) }
        });
        if let Err(e) = done { eprintln!("recording time failed: {}", e.message); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(app: &str, title: &str) -> String {
        cleaned(app, title, &["InPrivate".into()]).1
    }

    #[test]
    fn the_program_is_not_repeated_in_the_title() {
        assert_eq!(title("Google Chrome", "Prices - Harbor Bikes - Google Chrome"), "Prices - Harbor Bikes");
    }

    #[test]
    fn counters_in_front_of_a_title_are_left_out() {
        assert_eq!(title("Google Chrome", "(3) Inbox - Google Chrome"), "Inbox");
    }

    #[test]
    fn marks_in_front_of_a_title_are_left_out() {
        assert_eq!(title("Visual Studio Code", "● main.rs - shop - Visual Studio Code"), "main.rs - shop");
    }

    #[test]
    fn letters_without_a_width_do_not_hide_the_program() {
        assert_eq!(title("Microsoft Edge", "News - Microsoft\u{200b} Edge"), "News");
    }

    #[test]
    fn private_windows_keep_neither_program_nor_title() {
        assert_eq!(cleaned("Microsoft Edge", "Doctor - [InPrivate]", &["inprivate".into()]), (PRIVATE.to_owned(), String::new()));
    }
}

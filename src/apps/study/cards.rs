//! Cards to practise. A card that was known comes back later and later, a missed one on the same day.

use super::*;

const NEW_PER_DAY: usize = 20;
/// A card that comes back after this many days counts as known.
const KNOWN: u32 = 7;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub id: u64,
    pub book: u64,
    pub question: String,
    pub answer: String,
    /// Three wrong answers to choose from, or none.
    pub wrong: Vec<String>,
    /// Why the answer is right.
    pub why: String,
    pub source: Option<Passage>,
}

/// How well one person knows a card.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Learned {
    /// Days since 1970 when it comes back.
    pub due: i64,
    pub days: u32,
    pub ease: f64,
    pub times: u32,
    pub missed: u32,
    /// When it was seen first and last.
    pub first: i64,
    pub seen: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark { Again, Hard, Good, Easy }

impl Learned {
    pub fn next(self, mark: Mark, today: i64, now: u64) -> Self {
        let ease = if self.times == 0 { 2.3 } else { self.ease };
        let grown = |by: f64| ((f64::from(self.days) * by).round() as u32).max(self.days + 1).min(365);
        let (days, ease) = match mark {
            Mark::Again => (0, ease - 0.2),
            Mark::Hard => (grown(1.2), ease - 0.15),
            Mark::Good => (match self.days { 0 => 1, 1 => 3, _ => grown(ease) }, ease),
            Mark::Easy => (match self.days { 0 => 4, _ => grown(ease * 1.3) }, ease + 0.15),
        };
        Self { due: today + i64::from(days), days, ease: ease.clamp(1.3, 3.0), times: self.times + 1, missed: self.missed + u32::from(mark == Mark::Again), first: if self.times == 0 { today } else { self.first }, seen: now }
    }
}

fn today(app: &App) -> i64 { Date::today(&app.config).days_after(Date::parse("1970-01-01").unwrap_or(Date::today(&app.config))) }

pub fn of(r: &Reader, book: u64) -> Result<Vec<Card>> { Ok(r.list::<Card>(CARDS)?.into_iter().filter(|c| c.book == book).collect()) }

fn learned(r: &Reader, user: u64, card: u64) -> Result<Option<Learned>> {
    Ok(r.0.open_table(LEARNED)?.get((user, card))?.map(|v| serde_json::from_slice(v.value())).transpose()?)
}

pub fn erase(w: &Writer, card: u64) -> Result<()> {
    w.0.open_table(LEARNED)?.retain(|key, _| key.1 != card)?;
    w.delete(CARDS, card)?;
    Ok(())
}

/// What a person has to do in a notebook.
#[derive(Debug, Default, PartialEq)]
pub struct Standing { pub all: usize, pub known: usize, pub begun: usize, pub due: usize, pub times: u32, pub missed: u32, pub next: Option<u64> }

pub fn standing(app: &App, r: &Reader, user: u64, book: u64) -> Result<Standing> {
    let today = today(app);
    let (mut out, mut waiting, mut new, mut begun_today) = (Standing::default(), Vec::new(), Vec::new(), 0);
    for card in of(r, book)? {
        out.all += 1;
        let Some(l) = learned(r, user, card.id)? else { new.push(card.id); continue };
        out.begun += 1;
        out.known += usize::from(l.days >= KNOWN);
        out.times += l.times;
        out.missed += l.missed;
        begun_today += usize::from(l.first == today);
        if l.due <= today { waiting.push((l.due, l.seen, card.id)); }
    }
    new.truncate(NEW_PER_DAY.saturating_sub(begun_today));
    out.due = waiting.len() + new.len();
    // Old ones first, then new ones, and at last those that were missed today.
    waiting.sort_unstable();
    let (old, again): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|w| w.0 < today);
    out.next = old.iter().map(|w| w.2).chain(new).chain(again.iter().map(|w| w.2)).next();
    Ok(out)
}

/// The answers to choose from, in an order that changes from time to time.
pub fn choices(card: &Card, times: u32) -> Vec<&str> {
    if card.wrong.is_empty() { return vec![] }
    let mut all: Vec<&str> = card.wrong.iter().map(String::as_str).chain([card.answer.as_str()]).collect();
    all.sort_by_key(|text| crate::auth::token_key(&format!("{times} {} {text}", card.id)));
    all
}

pub fn times(app: &App, user: u64, card: u64) -> Result<u32> { Ok(app.db.read(|r| learned(r, user, card))?.map_or(0, |l| l.times)) }

pub fn mark(app: &App, user: u64, card: u64, mark: Mark) -> Result<()> {
    app.db.write(|w| {
        let mut table = w.0.open_table(LEARNED)?;
        let old: Learned = table.get((user, card))?.map(|v| serde_json::from_slice(v.value())).transpose()?.unwrap_or_default();
        table.insert((user, card), serde_json::to_vec(&old.next(mark, today(app), now_ms()))?.as_slice())?;
        Ok(())
    })
}

impl Card {
    pub fn cleaned(self) -> Result<Self> {
        let wrong: Vec<String> = self.wrong.iter().map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).collect();
        let card = Self { question: required(&self.question, "Question", 1000)?, answer: required(&self.answer, "Answer", 2000)?, why: text(&self.why, "Why", 2000)?, wrong, ..self };
        let mut all: Vec<String> = card.wrong.iter().chain([&card.answer]).map(|a| a.to_lowercase()).collect();
        all.sort_unstable();
        all.dedup();
        if card.wrong.len() > 5 || all.len() != card.wrong.len() + 1 || all.iter().any(|a| a.chars().count() > 500 && !card.wrong.is_empty()) { return Err(AppError::invalid("Enter up to 5 wrong answers that are short and all different, or none")) }
        Ok(card)
    }
}

/// `id` is 0 for a new one.
pub fn save(app: &App, book: u64, id: u64, new: Card) -> Result<Card> {
    let new = new.cleaned()?;
    app.db.write(|w| {
        let all = w.list::<Card>(CARDS)?.into_iter().filter(|c| c.book == book).collect::<Vec<_>>();
        if id == 0 && all.len() >= MOST_CARDS { return Err(AppError::invalid(format!("A notebook can have {MOST_CARDS} cards at most"))) }
        let old = if id == 0 { Card { id: w.next_id(CARDS)?, book, ..Card::default() } } else { require(all.into_iter().find(|c| c.id == id), "Card")? };
        let card = Card { id: old.id, book, source: new.source.clone().or(old.source), ..new };
        w.put(CARDS, card.id, &card)?;
        Ok(card)
    })
}

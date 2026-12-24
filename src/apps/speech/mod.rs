//! Writes down recordings with times and speakers, and reads texts aloud. All of it on this computer.

mod pages;
#[cfg(test)]
mod tests;
mod texts;

pub use pages::MENU;

use crate::auth::{random_token, Role, User};
use crate::config;
use crate::db::{require, Reader, Writer};
use crate::ears::{Heard, Line, Wish, Word};
use crate::error::{AppError, Result};
use crate::input::required;
use crate::speech_kit::{Skill, Speech};
use crate::voice::{self, Mouth, VOICES};
use crate::{alerts, now_ms, sound, App};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use redb::{ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::Notify;

const ITEMS: &str = "speech_items";
const HOW: &str = "speech_how";
const ONLY: u64 = 1;
/// recording -> its lines as JSON
const LINES: TableDefinition<u64, &[u8]> = TableDefinition::new("speech_lines");
const TRIES: u8 = 2;
/// About half an hour of speech.
const MOST_TEXT: usize = 30_000;
const MOST_SPEAKERS: usize = 20;
/// Faster than this, nobody can follow.
const FASTEST: f32 = 1.4;
/// Languages to choose from. The listener knows more, and finds them by itself.
const LANGUAGES: [(&str, &str); 38] = [
    ("ar", "Arabic"), ("bn", "Bengali"), ("bg", "Bulgarian"), ("zh", "Chinese"), ("hr", "Croatian"), ("cs", "Czech"), ("da", "Danish"), ("nl", "Dutch"),
    ("en", "English"), ("fi", "Finnish"), ("fr", "French"), ("de", "German"), ("el", "Greek"), ("gu", "Gujarati"), ("he", "Hebrew"), ("hi", "Hindi"),
    ("hu", "Hungarian"), ("id", "Indonesian"), ("it", "Italian"), ("ja", "Japanese"), ("kn", "Kannada"), ("ko", "Korean"), ("ml", "Malayalam"), ("mr", "Marathi"),
    ("no", "Norwegian"), ("fa", "Persian"), ("pl", "Polish"), ("pt", "Portuguese"), ("ro", "Romanian"), ("ru", "Russian"), ("es", "Spanish"), ("sv", "Swedish"),
    ("ta", "Tamil"), ("te", "Telugu"), ("tr", "Turkish"), ("uk", "Ukrainian"), ("ur", "Urdu"), ("vi", "Vietnamese"),
];

#[derive(Default)]
pub struct Engine {
    speech: Speech,
    wake: Notify,
    /// How far each running piece of work is, from 0 to 1. Taking it out stops the work.
    far: Mutex<HashMap<u64, f32>>,
}

impl Engine {
    fn far(&self) -> std::sync::MutexGuard<'_, HashMap<u64, f32>> { self.far.lock().unwrap_or_else(|e| e.into_inner()) }
    /// How far this is, while someone works on it.
    fn percent(&self, id: u64) -> Option<u32> { self.far().get(&id).map(|f| (f * 100.0) as u32) }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Recording {
    /// The name of the file.
    pub file: String,
    /// What was asked for: a language like "en" or nothing, English or not, and how many speakers or 0.
    pub language: String,
    pub to_english: bool,
    pub speakers: usize,
    /// The language that was heard.
    pub heard: String,
    pub names: Vec<String>,
}

/// Something that is said at a time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cue { pub start: f32, pub end: f32, pub text: String, #[serde(default)] pub voice: String }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Voice {
    pub text: String,
    pub voice: String,
    /// In percent.
    pub speed: u32,
    /// The recording that this belongs to, and what to say when. Then there is no text.
    pub recording: u64,
    pub cues: Vec<Cue>,
    /// What was said when.
    pub spoken: Vec<Cue>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum What { Recording(Recording), Voice(Voice) }

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage { #[default] Waiting, Done, Failed }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub name: String,
    pub owner: u64,
    /// Everyone who is signed in sees it, and editors can change it.
    pub shared: bool,
    pub added: u64,
    pub seconds: f32,
    pub stage: Stage,
    pub problem: String,
    tries: u8,
    pub what: What,
}

impl Item {
    fn new(user: &User, name: String, shared: bool, what: What) -> Self { Self { id: 0, name, owner: user.id, shared, added: now_ms(), seconds: 0.0, stage: Stage::Waiting, problem: String::new(), tries: 0, what } }
    fn recording(&self) -> Option<&Recording> { if let What::Recording(r) = &self.what { Some(r) } else { None } }
    fn voice(&self) -> Option<&Voice> { if let What::Voice(v) = &self.what { Some(v) } else { None } }
    fn skill(&self) -> Skill { if self.recording().is_some() { Skill::Listening } else { Skill::Speaking } }
    /// The text is English, so it can be spoken.
    fn is_english(&self) -> bool { self.recording().is_some_and(|r| r.to_english || r.heard == "en") }
}

pub fn create_tables(w: &Writer) -> Result<()> {
    w.0.open_table(LINES)?;
    Ok(())
}

fn folder(app: &App) -> PathBuf { app.config.server.data_file.parent().unwrap_or(std::path::Path::new(".")).join("speech") }
fn place(app: &App, id: u64) -> PathBuf { folder(app).join(id.to_string()) }

fn items(r: &Reader, user: &User) -> Result<Vec<Item>> { Ok(r.list::<Item>(ITEMS)?.into_iter().filter(|i| i.shared || i.owner == user.id).rev().collect()) }

fn see(app: &App, user: &User, id: u64) -> Result<Item> { app.db.read(|r| require(r.get::<Item>(ITEMS, id)?.filter(|i| i.shared || i.owner == user.id), "Recording")) }

fn can_change(item: &Item, user: &User) -> bool { item.owner == user.id || user.need(Role::Editor).is_ok() }

fn change(app: &App, user: &User, id: u64) -> Result<Item> {
    let item = see(app, user, id)?;
    if !can_change(&item, user) { user.need(Role::Editor)?; }
    Ok(item)
}

fn lines_of(app: &App, id: u64) -> Result<Vec<Line>> {
    app.db.read(|r| Ok(r.0.open_table(LINES)?.get(id)?.map(|v| serde_json::from_slice(v.value())).transpose()?.unwrap_or_default()))
}

fn put_lines(w: &Writer, id: u64, lines: &[Line]) -> Result<()> { w.0.open_table(LINES)?.insert(id, serde_json::to_vec(lines)?.as_slice())?; Ok(()) }

fn insert(app: &App, item: Item) -> Result<Item> {
    app.db.write(|w| { let item = Item { id: w.next_id(ITEMS)?, ..item }; w.put(ITEMS, item.id, &item)?; Ok(item) })
}

/// Changes what is saved now, if it still exists.
fn update(app: &App, id: u64, f: impl FnOnce(&mut Item)) -> Result<Option<Item>> {
    app.db.write(|w| {
        let Some(mut item) = w.get::<Item>(ITEMS, id)? else { return Ok(None) };
        f(&mut item);
        w.put(ITEMS, id, &item)?;
        Ok(Some(item))
    })
}

// ---- Recordings ----

/// A file that was sent and has no place yet. It is deleted unless it is kept.
struct Sent { name: String, path: PathBuf }
impl Drop for Sent { fn drop(&mut self) { let _ = std::fs::remove_file(&self.path); } }

#[derive(Default)]
struct Order { files: Vec<Sent>, language: String, to_english: bool, speakers: usize, shared: bool }

fn upload_error(e: MultipartError, most: usize) -> AppError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE { AppError::invalid(format!("Together the files are larger than {most} MB. Add fewer at once")) } else { AppError::invalid("The upload was interrupted. Please try again") }
}

/// Reads the form, and writes the files down piece by piece, since they can be large.
async fn take(app: &App, mut form: Multipart) -> Result<Order> {
    let wrong = |e| upload_error(e, app.config.speech.most_megabytes);
    let mut order = Order::default();
    std::fs::create_dir_all(folder(app)).map_err(AppError::internal)?;
    while let Some(mut field) = form.next_field().await.map_err(wrong)? {
        let Some(name) = field.file_name().map(str::to_owned) else {
            let (name, value) = (field.name().unwrap_or("").to_owned(), field.text().await.map_err(wrong)?);
            match name.as_str() {
                "language" => order.language = value,
                "to_english" => order.to_english = true,
                "shared" => order.shared = true,
                "speakers" => order.speakers = value.trim().parse().unwrap_or(0),
                _ => {}
            }
            continue;
        };
        if name.is_empty() { continue }
        let sent = Sent { name, path: folder(app).join(format!("new-{}", random_token()?)) };
        let mut file = std::fs::File::create(&sent.path).map_err(AppError::internal)?;
        while let Some(piece) = field.chunk().await.map_err(wrong)? { std::io::Write::write_all(&mut file, &piece).map_err(AppError::internal)?; }
        order.files.push(sent);
    }
    Ok(order)
}

fn add_recordings(app: &App, user: &User, order: &Order) -> Result<Vec<Item>> {
    user.need(Role::Editor)?;
    if order.files.is_empty() { return Err(AppError::invalid("Choose at least one file")) }
    if order.speakers > MOST_SPEAKERS { return Err(AppError::invalid(format!("There can be {MOST_SPEAKERS} speakers at most"))) }
    if !order.language.is_empty() && !LANGUAGES.iter().any(|l| l.0 == order.language) { return Err(AppError::invalid("Choose a language from the list")) }
    let mut out = Vec::new();
    for sent in &order.files {
        let name: String = sent.name.chars().filter(|c| !c.is_control()).take(150).collect();
        let what = Recording { file: name.clone(), language: order.language.clone(), to_english: order.to_english, speakers: order.speakers, ..Recording::default() };
        out.push(keep(app, Item::new(user, crate::export::stem(&name).to_owned(), order.shared, What::Recording(what)), |to| std::fs::rename(&sent.path, to))?);
    }
    Ok(out)
}

/// Saves something whose file has to be in its place before the work begins.
fn keep(app: &App, item: Item, put: impl FnOnce(PathBuf) -> std::io::Result<()>) -> Result<Item> {
    let item = app.db.write(|w| {
        let item = Item { id: w.next_id(ITEMS)?, ..item };
        put(place(app, item.id)).map_err(AppError::internal)?;
        w.put(ITEMS, item.id, &item)?;
        Ok(item)
    })?;
    app.apps.speech.wake.notify_one();
    Ok(item)
}

/// The same recording again, written down in English.
fn translate(app: &App, user: &User, id: u64) -> Result<Item> {
    let item = change(app, user, id)?;
    user.need(Role::Editor)?;
    let Some(r) = item.recording() else { return Err(AppError::invalid("Only a recording can be translated")) };
    let what = Recording { to_english: true, language: r.heard.clone(), names: Vec::new(), heard: String::new(), ..r.clone() };
    keep(app, Item::new(user, format!("{} (English)", item.name), item.shared, What::Recording(what)), |to| std::fs::copy(place(app, id), to).map(|_| ()))
}

/// Puts new words into the time of a line. Words that stay keep their own time.
fn fit(line: &Line, text: &str) -> Vec<Word> {
    let new: Vec<String> = text.split_whitespace().map(|w| format!(" {w}")).collect();
    if new.len() == line.words.len() { return line.words.iter().zip(new).map(|(w, text)| Word { text, sure: 1.0, ..w.clone() }).collect() }
    spread(line.start(), line.end(), new)
}

/// Gives every word its share of the time, by its length.
fn spread(start: f32, end: f32, words: Vec<String>) -> Vec<Word> {
    let all = words.iter().map(String::len).sum::<usize>().max(1) as f32;
    let mut at = start;
    words.into_iter().map(|text| { let from = at; at += (end - start) * text.len() as f32 / all; Word { start: from, end: at, text, sure: 1.0 } }).collect()
}

/// Corrects a line. Without text it is deleted.
fn set_line(app: &App, user: &User, id: u64, n: usize, text: &str, speaker: usize) -> Result<()> {
    change(app, user, id)?;
    let text = crate::input::text(text, "Text", 5000)?;
    app.db.write(|w| {
        let mut item = require(w.get::<Item>(ITEMS, id)?, "Recording")?;
        let mut lines: Vec<Line> = w.0.open_table(LINES)?.get(id)?.map(|v| serde_json::from_slice(v.value())).transpose()?.unwrap_or_default();
        let What::Recording(r) = &mut item.what else { return Err(AppError::invalid("This is not a recording")) };
        if speaker > r.names.len() || speaker >= MOST_SPEAKERS { return Err(AppError::invalid("Choose a speaker from the list")) }
        let line = require(lines.get(n).cloned(), "Line")?;
        if text.is_empty() { lines.remove(n); } else {
            if speaker == r.names.len() { r.names.push(String::new()); }
            lines[n] = Line { speaker, words: if text == line.text() { line.words } else { fit(&line, &text) } };
        }
        put_lines(w, id, &lines)?;
        w.put(ITEMS, id, &item)
    })
}

fn set_names(app: &App, user: &User, id: u64, names: Vec<String>) -> Result<()> {
    change(app, user, id)?;
    let names = names.iter().map(|n| crate::input::text(n, "Name", 60)).collect::<Result<Vec<_>>>()?;
    update(app, id, |i| if let What::Recording(r) = &mut i.what { for (old, new) in r.names.iter_mut().zip(names) { *old = new; } })?;
    Ok(())
}

fn name_of(names: &[String], speaker: usize) -> String { names.get(speaker).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("Speaker {}", speaker + 1)) }

// ---- Voice-overs ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct NewVoice { name: String, text: String, voice: String, speed: u32, shared: bool }

fn check_voice(voice: &str) -> Result<()> { if VOICES.iter().any(|v| v.0 == voice) { Ok(()) } else { Err(AppError::invalid("Choose a voice from the list")) } }

/// Makes a voice-over, or changes one, which then is spoken again.
fn save_voice(app: &App, user: &User, id: Option<u64>, new: &NewVoice) -> Result<Item> {
    let (name, text) = (required(&new.name, "Name", 120)?, required(&new.text, "Text", MOST_TEXT)?);
    check_voice(&new.voice)?;
    if voice::sentences(&text).is_empty() { return Err(AppError::invalid("There is nothing to say in this text")) }
    let speed = if new.speed == 0 { 100 } else { new.speed };
    if !(50..=200).contains(&speed) { return Err(AppError::invalid("The speed must be between 50 and 200")) }
    let what = What::Voice(Voice { text, voice: new.voice.clone(), speed, ..Voice::default() });
    let item = match id {
        None => { user.need(Role::Editor)?; insert(app, Item::new(user, name, new.shared, what))? }
        Some(id) => {
            let old = change(app, user, id)?;
            if old.voice().is_none_or(|v| v.recording > 0) { return Err(AppError::invalid("This has no text that can be changed")) }
            check_owner(&old, user, new.shared)?;
            app.apps.speech.far().remove(&id);
            require(update(app, id, |i| { i.name = name; i.shared = new.shared; i.what = what; wait_again(i); })?, "Voice-over")?
        }
    };
    app.apps.speech.wake.notify_one();
    Ok(item)
}

fn check_owner(item: &Item, user: &User, shared: bool) -> Result<()> {
    if item.owner != user.id && !shared { Err(AppError::invalid("Only the person who added this can make it private")) } else { Ok(()) }
}

/// Speaks an English recording again with these voices, at the same times.
fn dub(app: &App, user: &User, id: u64, voices: &[String]) -> Result<Item> {
    let item = see(app, user, id)?;
    user.need(Role::Editor)?;
    if !item.is_english() || item.stage != Stage::Done { return Err(AppError::invalid("Only a recording with an English text can be spoken. Translate it first")) }
    voices.iter().try_for_each(|v| check_voice(v))?;
    let mut cues: Vec<Cue> = Vec::new();
    for line in lines_of(app, id)? {
        let voice = voices.get(line.speaker).or(voices.first()).ok_or_else(|| AppError::invalid("Choose a voice"))?;
        for part in texts::sentences(&line) { cues.push(Cue { start: part.start(), end: part.end(), text: part.text(), voice: voice.clone() }); }
    }
    if cues.is_empty() { return Err(AppError::invalid("Nobody speaks in this recording")) }
    let new = insert(app, Item { seconds: item.seconds, ..Item::new(user, format!("{} (voice-over)", item.name), item.shared, What::Voice(Voice { recording: id, cues, speed: 100, ..Voice::default() })) })?;
    app.apps.speech.wake.notify_one();
    Ok(new)
}

/// "Zbigniew = zbig nyeff" on each line.
fn save_how(app: &App, user: &User, lines: &str) -> Result<()> {
    user.need(Role::Editor)?;
    let mut how = Vec::new();
    for line in lines.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (word, said) = line.split_once('=').ok_or_else(|| AppError::invalid(format!("\"{}\" needs an equals sign, like: Nguyen = win", line.chars().take(40).collect::<String>())))?;
        let (word, said) = (required(word, "Word", 60)?, required(said, "How it is said", 100)?);
        if word.contains(char::is_whitespace) { return Err(AppError::invalid(format!("\"{word}\" is more than one word. Write one line for each"))) }
        how.push((word, said));
    }
    if how.len() > 500 { return Err(AppError::invalid("There can be 500 words at most")) }
    app.db.write(|w| w.put(HOW, ONLY, &how))
}

fn how_said(app: &App) -> Result<Vec<(String, String)>> { app.db.read(|r| Ok(r.get(HOW, ONLY)?.unwrap_or_default())) }

/// Speaks a voice-over. Returns the sound and when each sentence is said.
fn speak(mouth: &Mouth, v: &Voice, how: &[(String, String)], seconds: f32, going: &dyn Fn(f32) -> bool) -> std::result::Result<(Vec<i16>, Vec<Cue>), String> {
    let (mut out, mut spoken): (Vec<i16>, Vec<Cue>) = Default::default();
    let rate = voice::RATE as f32;
    let add = |out: &mut Vec<i16>, sound: &[f32]| { let from = out.len() as f32 / rate; out.extend(sound.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16)); (from, out.len() as f32 / rate) };
    if v.cues.is_empty() {
        let all = voice::sentences(&v.text);
        for (n, (text, pause)) in all.iter().enumerate() {
            if !going(n as f32 / all.len() as f32) { return Err("Stopped".into()) }
            let sound = sound::stretch(&mouth(&voice::respell(text, how), &v.voice)?, v.speed as f32 / 100.0);
            let (start, end) = add(&mut out, &sound);
            spoken.push(Cue { start, end, text: text.clone(), voice: v.voice.clone() });
            out.resize(out.len() + (pause * rate) as usize, 0);
        }
        return Ok((out, spoken));
    }
    for (n, cue) in v.cues.iter().enumerate() {
        if !going(n as f32 / v.cues.len() as f32) { return Err("Stopped".into()) }
        let mut sound = Vec::new();
        for (text, _) in voice::sentences(&cue.text) { sound.extend(mouth(&voice::respell(&text, how), &cue.voice)?); }
        out.resize(out.len().max((cue.start * rate) as usize), 0);
        // It should be over when the next one begins.
        let room = v.cues.get(n + 1).map_or(seconds, |next| next.start) - out.len() as f32 / rate;
        let long = sound.len() as f32 / rate;
        if long > room { sound = sound::stretch(&sound, if room > 0.0 { (long / room).min(FASTEST) } else { FASTEST }); }
        let (start, end) = add(&mut out, &sound);
        spoken.push(Cue { start, end, ..cue.clone() });
    }
    out.resize(out.len().max((seconds * rate) as usize), 0);
    Ok((out, spoken))
}

// ---- Both ----

fn wait_again(i: &mut Item) { i.stage = Stage::Waiting; i.tries = 0; i.problem.clear(); }

fn again(app: &App, user: &User, id: u64) -> Result<()> {
    change(app, user, id)?;
    app.apps.speech.far().remove(&id);
    update(app, id, wait_again)?;
    app.apps.speech.wake.notify_one();
    Ok(())
}

fn rename(app: &App, user: &User, id: u64, name: &str, shared: bool) -> Result<()> {
    let item = change(app, user, id)?;
    let name = required(name, "Name", 160)?;
    check_owner(&item, user, shared)?;
    update(app, id, |i| { i.name = name; i.shared = shared; })?;
    Ok(())
}

fn erase(app: &App, id: u64) -> Result<()> {
    app.apps.speech.far().remove(&id);
    app.db.write(|w| { w.0.open_table(LINES)?.remove(id)?; w.delete(ITEMS, id)?; Ok(()) })?;
    match std::fs::remove_file(place(app, id)) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(AppError::internal(e)), _ => Ok(()) }
}

fn remove(app: &App, user: &User, id: u64) -> Result<()> { change(app, user, id)?; erase(app, id) }

/// Deletes old recordings and voice-overs, when the owner wants that.
pub fn forget_old(app: &App) -> Result<()> {
    let days = app.config.speech.keep_days;
    if days == 0 { return Ok(()) }
    let oldest = now_ms().saturating_sub(days * 24 * 3600 * 1000);
    for i in app.db.read(|r| r.list::<Item>(ITEMS))?.iter().filter(|i| i.added < oldest) { erase(app, i.id)?; }
    Ok(())
}

enum Outcome { Heard(Heard, f32), Spoken(Vec<Cue>, f32) }

/// The slow part, on a thread of its own.
fn work(app: &App, item: &Item, how: &[(String, String)]) -> std::result::Result<Outcome, String> {
    let (engine, path) = (&app.apps.speech, place(app, item.id));
    // What was deleted or changed meanwhile is no longer in the list.
    let going = |far: f32| engine.far().get_mut(&item.id).map(|f| *f = far).is_some();
    match &item.what {
        What::Recording(r) => {
            let sound = sound::open(&path, &r.file, app.config.speech.most_minutes)?;
            let wish = Wish { language: r.language.clone(), to_english: r.to_english, speakers: r.speakers };
            Ok(Outcome::Heard(engine.speech.ears(app)?(&sound, &wish, &going)?, sound.len() as f32 / sound::RATE as f32))
        }
        What::Voice(v) => {
            let (sound, spoken) = speak(&engine.speech.mouth(app)?, v, how, item.seconds, &going)?;
            std::fs::create_dir_all(folder(app)).and_then(|()| std::fs::write(&path, sound::wav(&sound, voice::RATE as u32))).map_err(|e| e.to_string())?;
            Ok(Outcome::Spoken(spoken, sound.len() as f32 / voice::RATE as f32))
        }
    }
}

/// Does the oldest waiting piece of work. Returns whether there was one.
async fn work_next(app: &App) -> Result<bool> {
    let engine = &app.apps.speech;
    let is_on = |i: &Item| engine.speech.is_on(app, i.skill());
    let Some(item) = app.db.read(|r| r.list::<Item>(ITEMS))?.into_iter().find(|i| i.stage == Stage::Waiting && is_on(i)) else { return Ok(false) };
    if item.tries >= TRIES {
        update(app, item.id, |i| { i.stage = Stage::Failed; i.problem = "This stopped the program. The computer may have too little memory for it".into(); })?;
        return Ok(true);
    }
    engine.far().insert(item.id, 0.0);
    // It may have been deleted since it was read.
    let Some(item) = update(app, item.id, |i| i.tries += 1)? else { engine.far().remove(&item.id); return Ok(true) };
    let (inner, one, how) = (app.clone(), item.clone(), how_said(app)?);
    let done = tokio::task::spawn_blocking(move || work(&inner, &one, &how)).await.unwrap_or_else(|_| Err("This file can't be read. Save it as MP3, M4A or WAV and add it again".into()));
    if engine.far().remove(&item.id).is_none() { return Ok(true) }
    let is_written = matches!(done, Ok(Outcome::Heard(..)));
    app.db.write(|w| {
        let Some(mut now) = w.get::<Item>(ITEMS, item.id)? else { return Ok(()) };
        now.tries = 0;
        now.problem.clear();
        match done {
            Err(problem) => { now.stage = Stage::Failed; now.problem = problem; }
            Ok(Outcome::Heard(heard, seconds)) => {
                (now.stage, now.seconds) = (Stage::Done, seconds);
                let speakers = heard.lines.iter().map(|l| l.speaker + 1).max().unwrap_or(0);
                if let What::Recording(r) = &mut now.what { r.heard = heard.language; r.names.resize(speakers, String::new()); }
                put_lines(w, now.id, &heard.lines)?;
            }
            Ok(Outcome::Spoken(spoken, seconds)) => {
                (now.stage, now.seconds) = (Stage::Done, seconds);
                if let What::Voice(v) = &mut now.what { v.spoken = spoken; }
            }
        }
        w.put(ITEMS, now.id, &now)
    })?;
    if is_written {
        let site = &app.config.server.site;
        let link = if site.is_empty() { String::new() } else { format!("\n{site}/speech/{}", item.id) };
        alerts::send(app, "recording_written", format!("\"{}\" is written down.{link}", item.name));
    }
    Ok(true)
}

pub async fn run_work(app: App) {
    // Uploads that were interrupted when the program stopped.
    for file in std::fs::read_dir(folder(&app)).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("new-")) { let _ = std::fs::remove_file(file.path()); }
    loop {
        loop {
            match work_next(&app).await {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => { eprintln!("speech: {}", e.message); break }
            }
        }
        if tokio::time::timeout(Duration::from_secs(60), app.apps.speech.wake.notified()).await.is_err() { app.apps.speech.speech.rest(); }
    }
}

// ---- API ----

async fn list(State(app): State<App>, user: User) -> Result<Json<Vec<Item>>> { app.db.read(|r| items(r, &user)).map(Json) }

async fn send(State(app): State<App>, user: User, form: Multipart) -> Result<Json<Vec<Item>>> {
    user.need(Role::Editor)?;
    add_recordings(&app, &user, &take(&app, form).await?).map(Json)
}

async fn create_voice(State(app): State<App>, user: User, Json(new): Json<NewVoice>) -> Result<Json<Item>> { save_voice(&app, &user, None, &new).map(Json) }

async fn show(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> {
    let item = see(&app, &user, id)?;
    let lines: Vec<Value> = lines_of(&app, id)?.iter().map(|l| json!({ "speaker": name_of(item.recording().map_or(&[], |r| &r.names), l.speaker), "start": l.start(), "end": l.end(), "text": l.text(), "words": l.words })).collect();
    Ok(Json(json!({ "item": item, "percent": app.apps.speech.percent(id), "lines": lines })))
}

async fn delete(State(app): State<App>, user: User, Path(id): Path<u64>) -> Result<Json<Value>> { remove(&app, &user, id)?; Ok(Json(json!({ "ok": true }))) }

pub fn routes(settings: &config::Speech) -> Router<App> {
    let large = DefaultBodyLimit::max(settings.most_megabytes * 1024 * 1024);
    Router::new()
        .route("/api/speech", get(list))
        .route("/api/speech/recordings", post(send).layer(large))
        .route("/api/speech/voiceovers", post(create_voice))
        .route("/api/speech/{id}", get(show).delete(delete))
        .merge(pages::routes(large))
}

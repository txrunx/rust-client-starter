//! The web pages for recordings and voice-overs.

use super::texts::short_clock;
use super::*;
use crate::clock::time;
use crate::export::{csv_file, file, Cell};
use crate::input::search_box;
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, stat, Page, PageResult, Visitor};
use axum::body::Body;
use axum::extract::Query;
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};
use std::io::{Read, Seek, SeekFrom};

pub const MENU: [(&str, &str, Role); 3] = [("/speech", "Recordings", Role::Viewer), ("/voiceovers", "Voice-overs", Role::Viewer), ("/speech/setup", "Speech files", Role::Admin)];
const MOST_FOUND: usize = 50;
const SPEEDS: [(&str, &str); 5] = [("85", "Slow"), ("100", "Normal"), ("110", "A bit faster"), ("120", "Fast"), ("135", "Very fast")];
/// Words that the listener was less sure of than this are marked.
const UNSURE: f32 = 0.35;

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page<'a>(title: &'a str, current: usize, is_busy: bool) -> Page<'a> { Page { title, current: MENU[current].0, refresh_secs: is_busy.then_some(4) } }
fn menu_of(item: &Item) -> usize { usize::from(item.voice().is_some()) }

/// Shows the form again when something typed was wrong.
fn retry(done: Result<Response>, view: impl FnOnce(&str) -> PageResult) -> PageResult<Response> {
    match done {
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, view(&e.message)?).into_response()),
        other => Ok(other?),
    }
}

fn stage(app: &App, i: &Item) -> Markup {
    match i.stage {
        Stage::Failed => badge("down", "✕", "Didn't work"),
        Stage::Done => badge("up", "✓", "Ready"),
        Stage::Waiting if !app.apps.speech.speech.is_on(app, i.skill()) => badge("retry", "!", "Speech files missing"),
        Stage::Waiting => badge("retry", "…", &app.apps.speech.percent(i.id).map_or_else(|| "Waiting".into(), |p| format!("{p} %"))),
    }
}

fn missing(app: &App, user: &User, skill: Skill) -> Markup {
    html! { @if !app.apps.speech.speech.is_on(app, skill) { div class="card" { p {
        @if skill == Skill::Listening { "Writing down recordings needs some files first. " } @else { "Speaking needs some files first. " }
        @if user.need(Role::Admin).is_ok() { a href=(MENU[2].0) { "Get the speech files" } "." } @else { "An admin can get them." }
    } } } }
}

fn table(app: &App, all: &[Item], what: &str) -> Markup {
    html! { div class="card scroll" { table { thead { tr { th { (what) } th { "State" } th class="num" { "Length" } th { "Added" } th { "Who sees it" } } } tbody { @for i in all { tr {
        td class="wide" { a href={ "/speech/" (i.id) } { (i.name) } @if !i.problem.is_empty() { p class="error" { (i.problem) } } }
        td { (stage(app, i)) } td class="num" { @if i.seconds > 0.0 { (short_clock(i.seconds)) } @else { "–" } } td { (time(&app.config, i.added)) } td { (if i.shared { "Everyone here" } else { "Only you" }) }
    } } } } } }
}

// ---- Recordings ----

#[derive(Default, Deserialize)]
struct Search { #[serde(default)] q: String }

fn languages(chosen: &str) -> Markup {
    let all: Vec<_> = [("", "Find out")].into_iter().chain(LANGUAGES).collect();
    select("Language that is spoken", "language", &all, chosen)
}

fn list_view(app: &App, user: &User, search: &str, order: &Order, error: &str) -> PageResult {
    let all: Vec<Item> = app.db.read(|r| items(r, user))?.into_iter().filter(|i| i.recording().is_some()).collect();
    let is_busy = search.is_empty() && error.is_empty() && all.iter().any(|i| i.stage == Stage::Waiting && app.apps.speech.speech.is_on(app, Skill::Listening));
    let words = search.trim().to_lowercase();
    let mut found: Vec<(&Item, Line)> = Vec::new();
    if !words.is_empty() { for i in &all { found.extend(lines_of(app, i.id)?.into_iter().filter(|l| l.text().to_lowercase().contains(&words)).map(|l| (i, l))); if found.len() > MOST_FOUND { break } } }
    Ok(page("Recordings", 0, is_busy).show(app, user, html! {
        (heading("Recordings", "Written down with times and speakers, on this computer", html! {}))
        (missing(app, user, Skill::Listening))
        @if !all.is_empty() { (search_box("Find what was said", search)) }
        @if !words.is_empty() { div class="card" { h2 { "What was said" }
            @if found.is_empty() { p class="muted" { "Nobody says this in your recordings." } }
            @for (i, l) in found.iter().take(MOST_FOUND) { a class="pick" href={ "/speech/" (i.id) "?at=" (l.start()) "#player" } { b { (i.name) ", " (short_clock(l.start())) } span { (l.text()) } } }
            @if found.len() > MOST_FOUND { p class="muted small" { "Only the first " (MOST_FOUND) " places are shown." } }
        } } @else if all.is_empty() { div class="card empty" { h2 { "No recordings yet" } p class="muted" { "Interviews, meetings, voice messages or videos become text here." } } }
        @else { (table(app, &all, "Recording")) }
        @if user.need(Role::Editor).is_ok() && words.is_empty() { form method="post" enctype="multipart/form-data" class="card narrow" { h2 { "Add recordings" }
            label { "Files" span class="muted small" { "Sound or video: MP3, M4A, WAV, OGG, FLAC, MP4, MOV, WebM. Up to " (app.config.speech.most_minutes) " minutes and " (app.config.speech.most_megabytes) " MB." } input type="file" name="files" multiple required accept="audio/*,video/*,.m4a,.mkv,.opus"; }
            (languages(&order.language))
            label { "How many people speak" span class="muted small" { "Leave it empty to find out." } input type="number" name="speakers" min="1" max=(MOST_SPEAKERS) value=[(order.speakers > 0).then_some(order.speakers)]; }
            (checkbox("Translate it to English", "to_english", order.to_english))
            (checkbox("Share it. Everyone with an account here can read it, and editors can change it", "shared", order.shared))
            (error_text(error)) button class="btn primary" { "Add" } } }
    }))
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor, Query(search): Query<Search>) -> PageResult { list_view(&app, &user, &search.q, &Order::default(), "") }

async fn list_form(State(app): State<App>, Visitor(user): Visitor, form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let order = match take(&app, form).await { Ok(o) => o, Err(e) => return retry(Err(e), |problem| list_view(&app, &user, "", &Order::default(), problem)) };
    let done = add_recordings(&app, &user, &order).map(|new| if let [one] = &new[..] { go(format!("/speech/{}", one.id)) } else { go(MENU[0].0) });
    retry(done, |problem| list_view(&app, &user, "", &order, problem))
}

// ---- One of them ----

#[derive(Default, Deserialize)]
struct Moment { at: Option<f32> }

fn is_video(name: &str) -> bool { kind_of(name).starts_with("video/") }

fn kind_of(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|n| n.1.to_lowercase()).as_deref() {
        Some("mp3") => "audio/mpeg", Some("m4a" | "aac") => "audio/mp4", Some("wav") => "audio/wav", Some("ogg" | "oga" | "opus") => "audio/ogg", Some("flac") => "audio/flac",
        Some("mp4" | "m4v" | "mov") => "video/mp4", Some("webm") => "video/webm", Some("mkv") => "video/x-matroska",
        _ => "application/octet-stream",
    }
}

fn player(id: u64, is_video: bool, at: Option<f32>) -> Markup {
    let from = format!("/speech/{id}/sound{}", at.filter(|a| *a > 0.0).map_or(String::new(), |a| format!("#t={a:.2}")));
    html! { div class="card player" id="player" {
        @if is_video { video controls preload="metadata" autoplay[at.is_some()] src=(from) {} } @else { audio controls preload="metadata" autoplay[at.is_some()] src=(from) {} }
    } }
}

/// Lets this page play sound from here, which other pages have no need for.
fn with_sound(page: Markup) -> Response {
    let policy = "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";
    ([(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(policy))], page).into_response()
}

fn progress(app: &App, i: &Item) -> Markup {
    let far = app.apps.speech.percent(i.id);
    html! { @if i.stage == Stage::Waiting && app.apps.speech.speech.is_on(app, i.skill()) { div class="card" { @if let Some(far) = far { label { (if i.voice().is_some() { "This is being spoken" } else { "This is being written down" }) ", " (far) " %" progress max="100" value=(far) {} } } @else { p { "This waits for its turn." } } p class="muted small" { "You can close this page. It goes on by itself." } } } }
}

fn written(l: &Line) -> Markup { html! { @for w in &l.words { @if w.sure < UNSURE { @if w.text.starts_with(' ') { " " } mark { (w.text.trim()) } } @else { (w.text) } } } }

fn voices_view(label: &str, name: &str, chosen: &str) -> Markup {
    let all: Vec<(String, String)> = VOICES.iter().map(|v| (v.0.to_owned(), format!("{} ({})", v.1, v.2))).collect();
    select(label, name, &all.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), chosen)
}

fn recording_view(app: &App, user: &User, i: &Item, r: &Recording, at: Option<f32>, error: &str) -> PageResult {
    let (here, lines, can_change) = (format!("/speech/{}", i.id), lines_of(app, i.id)?, can_change(i, user));
    let is_editor = user.need(Role::Editor).is_ok();
    let language = LANGUAGES.iter().find(|l| l.0 == r.heard).map_or_else(|| r.heard.to_uppercase(), |l| l.1.to_owned());
    let has_unsure = lines.iter().any(|l| l.words.iter().any(|w| w.sure < UNSURE));
    Ok(page(&i.name, 0, i.stage == Stage::Waiting && at.is_none()).show(app, user, html! {
        (heading(&i.name, &format!("Added {}", time(&app.config, i.added)), html! { a class="btn" href=(MENU[0].0) { "Back" } @if can_change { a class="btn" href={ (here) "/edit" } { "Settings" } } }))
        (missing(app, user, Skill::Listening))
        (progress(app, i))
        @if !i.problem.is_empty() { div class="card" { p class="error" { (i.problem) } } }
        (player(i.id, is_video(&r.file), at))
        @if i.stage == Stage::Done {
            div class="stats below" { (stat("Length", &short_clock(i.seconds))) (stat("Speakers", &r.names.len().to_string())) (stat("Language", &if r.to_english && r.heard != "en" { format!("{language}, in English") } else { language })) }
            @if !lines.is_empty() { div class="card row" { b { "Download" } a class="btn" href={ (here) "/text" } { "Text" } a class="btn" href={ (here) "/srt" } { "Subtitles for videos" } a class="btn" href={ (here) "/vtt" } { "Subtitles for websites" } a class="btn" href={ (here) "/csv" } { "For Excel" } } }
            article class="card said" { h2 { "What was said" }
                @if lines.is_empty() { p class="muted" { "Nobody speaks in this recording." } }
                @if has_unsure { p class="muted small" { mark { "Marked" } " words may be wrong. Choose the time to hear them." } }
                @for (n, l) in lines.iter().enumerate() { div class="said-line" id={ "l" (n) } {
                    a class="when" href={ (here) "?at=" (l.start()) "#l" (n) } title="Hear it" { (short_clock(l.start())) }
                    div { @if r.names.len() > 1 { b { (name_of(&r.names, l.speaker)) } } p { (written(l)) } }
                    @if can_change { a class="small" href={ (here) "/lines/" (n) } { "Edit" } }
                } } }
            @if can_change && r.names.len() > 1 { form method="post" action={ (here) "/names" } class="card narrow" { h2 { "Who speaks" }
                @for n in 0..r.names.len() { label { "Speaker " (n + 1) input name="name" value=(r.names[n]) maxlength="60" placeholder="Name"; } }
                (error_text(error)) button class="btn primary" { "Save names" } } }
            @if is_editor && !lines.is_empty() { @if i.is_english() { form method="post" action={ (here) "/dub" } class="card narrow" { h2 { "Speak it with computer voices" }
                    p class="muted" { "Makes a sound file of the same length, with each sentence at its time. Useful for a video in English." } br;
                    @for n in 0..r.names.len() { (voices_view(&if r.names.len() > 1 { name_of(&r.names, n) } else { "Voice".into() }, "voice", VOICES[(n * 2) % VOICES.len()].0)) }
                    button class="btn" { "Speak it" } } }
                @else { form method="post" action={ (here) "/translate" } class="card narrow" { h2 { "In English" } p class="muted" { "Listens again and writes it down in English. This text stays as it is." } br; button class="btn" { "Translate to English" } } } }
        }
        @if can_change && i.stage != Stage::Waiting { form method="post" action={ (here) "/again" } class="row" { button class="btn" { "Listen again" } span class="muted small" { "Your corrections are lost then." } } }
    }))
}

fn voice_view(app: &App, user: &User, i: &Item, v: &Voice) -> PageResult {
    let (here, can_change) = (format!("/speech/{}", i.id), can_change(i, user));
    let voice = |id: &str| VOICES.iter().find(|v| v.0 == id).map_or("", |v| v.1);
    Ok(page(&i.name, 1, i.stage == Stage::Waiting).show(app, user, html! {
        (heading(&i.name, &format!("Added {}", time(&app.config, i.added)), html! { a class="btn" href=(MENU[1].0) { "Back" } @if can_change { a class="btn" href={ (here) "/edit" } { (if v.recording > 0 { "Settings" } else { "Change" }) } } }))
        (missing(app, user, Skill::Speaking))
        (progress(app, i))
        @if !i.problem.is_empty() { div class="card" { p class="error" { (i.problem) } } }
        @if i.stage == Stage::Done {
            (player(i.id, false, None))
            div class="card row" { b { "Download" } a class="btn primary" href={ (here) "/file" } { "Sound (WAV)" } a class="btn" href={ (here) "/srt" } { "Subtitles for videos" } a class="btn" href={ (here) "/vtt" } { "Subtitles for websites" } span class="muted" { (short_clock(i.seconds)) } }
        }
        @if v.recording > 0 { div class="card said" { h2 { "What is said" } p class="muted small" { "From " a href={ "/speech/" (v.recording) } { "this recording" } ". Correct the text there, and speak it again." }
            @for c in &v.cues { div class="said-line" { span class="when" { (short_clock(c.start)) } div { b { (voice(&c.voice)) } p { (c.text) } } } } } }
        @else { div class="card" { h2 { "Text" } p class="muted small" { (voice(&v.voice)) ", " (SPEEDS.iter().find(|s| s.0 == v.speed.to_string()).map_or_else(|| format!("{} %", v.speed), |s| s.1.to_lowercase())) } br; p class="page-text" { (v.text) } } }
        @if can_change && i.stage != Stage::Waiting { form method="post" action={ (here) "/again" } class="row" { button class="btn" { "Speak it again" } span class="muted small" { "After you changed " a href="/voiceovers/words" { "how words are said" } "." } } }
    }))
}

fn item_view(app: &App, user: &User, id: u64, at: Option<f32>, error: &str) -> PageResult {
    let i = see(app, user, id)?;
    match &i.what { What::Recording(r) => recording_view(app, user, &i, r, at, error), What::Voice(v) => voice_view(app, user, &i, v) }
}

async fn item_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(moment): Query<Moment>) -> PageResult<Response> { Ok(with_sound(item_view(&app, &user, id, moment.at.filter(|a| a.is_finite()), "")?)) }

async fn names_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Vec<(String, String)>>) -> PageResult<Response> {
    let done = set_names(&app, &user, id, form.into_iter().filter(|f| f.0 == "name").map(|f| f.1).collect());
    retry(done.map(|()| go(format!("/speech/{id}"))), |problem| item_view(&app, &user, id, None, problem))
}

async fn dub_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Vec<(String, String)>>) -> PageResult<Response> {
    let voices: Vec<String> = form.into_iter().filter(|f| f.0 == "voice").map(|f| f.1).collect();
    Ok(go(format!("/speech/{}", dub(&app, &user, id, &voices)?.id)))
}

async fn translate_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { Ok(go(format!("/speech/{}", translate(&app, &user, id)?.id))) }
async fn again_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { again(&app, &user, id)?; Ok(go(format!("/speech/{id}"))) }

// ---- One line ----

#[derive(Deserialize)]
struct LineForm { text: String, speaker: usize }

fn line_view(app: &App, user: &User, id: u64, n: usize, typed: Option<&LineForm>, error: &str) -> PageResult {
    let i = change(app, user, id)?;
    let line = require(lines_of(app, id)?.into_iter().nth(n), "Line")?;
    let Some(r) = i.recording() else { return Err(AppError::not_found("Line").into()) };
    let speakers: Vec<(String, String)> = (0..r.names.len()).map(|s| (s.to_string(), name_of(&r.names, s))).chain([(r.names.len().to_string(), "Someone else".into())]).collect();
    let (text, speaker) = typed.map_or_else(|| (line.text(), line.speaker), |t| (t.text.clone(), t.speaker));
    Ok(page("Edit", 0, false).show(app, user, html! {
        (heading("Edit", &format!("{}, {}", i.name, short_clock(line.start())), html! {}))
        (player(id, is_video(&r.file), Some(line.start())))
        form method="post" class="card tall-text" {
            label { "What is said" span class="muted small" { "Leave it empty to delete this line." } textarea name="text" { (text) } }
            (select("Who speaks", "speaker", &speakers.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), &speaker.to_string()))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/speech/" (id) "#l" (n) } { "Cancel" } }
        }
    }))
}

async fn line_page(State(app): State<App>, Visitor(user): Visitor, Path((id, n)): Path<(u64, usize)>) -> PageResult<Response> { Ok(with_sound(line_view(&app, &user, id, n, None, "")?)) }
async fn line_form(State(app): State<App>, Visitor(user): Visitor, Path((id, n)): Path<(u64, usize)>, Form(form): Form<LineForm>) -> PageResult<Response> {
    let done = set_line(&app, &user, id, n, &form.text, form.speaker);
    retry(done.map(|()| go(format!("/speech/{id}#l{n}"))), |problem| line_view(&app, &user, id, n, Some(&form), problem))
}

// ---- Voice-overs ----

async fn voices_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<Item> = app.db.read(|r| items(r, &user))?.into_iter().filter(|i| i.voice().is_some()).collect();
    let is_editor = user.need(Role::Editor).is_ok();
    let is_busy = all.iter().any(|i| i.stage == Stage::Waiting) && app.apps.speech.speech.is_on(&app, Skill::Speaking);
    Ok(page("Voice-overs", 1, is_busy).show(&app, &user, html! {
        (heading("Voice-overs", "English texts, read aloud by a computer voice", html! { @if is_editor { a class="btn" href="/voiceovers/words" { "How words are said" } a class="btn primary" href="/voiceovers/new" { "New voice-over" } } }))
        (missing(&app, &user, Skill::Speaking))
        @if all.is_empty() { div class="card empty" { h2 { "No voice-overs yet" } p class="muted" { "Write a text for a video, a phone greeting or a lesson, and hear it a moment later." } } } @else { (table(&app, &all, "Voice-over")) }
    }))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct VoiceForm { name: String, text: String, voice: String, speed: u32, shared: Option<String> }

impl VoiceForm { fn new_voice(&self) -> NewVoice { NewVoice { name: self.name.clone(), text: self.text.clone(), voice: self.voice.clone(), speed: self.speed, shared: self.shared.is_some() } } }

fn edit_view(app: &App, user: &User, id: Option<u64>, f: &VoiceForm, error: &str) -> PageResult {
    let title = if id.is_some() { "Change voice-over" } else { "New voice-over" };
    Ok(page(title, 1, false).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/speech/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card tall-text" {
            (field("Name", "name", &f.name))
            label { "Text, in English" span class="muted small" { "Up to " (MOST_TEXT) " letters, which is about half an hour. An empty line makes a longer pause." } textarea name="text" maxlength=(MOST_TEXT) required { (f.text) } }
            (voices_view("Voice", "voice", &f.voice))
            (select("Speed", "speed", &SPEEDS, &if f.speed == 0 { "100".into() } else { f.speed.to_string() }))
            (checkbox("Share it. Everyone with an account here can hear it, and editors can change it", "shared", f.shared.is_some()))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save and speak" } a class="btn" href=(id.map_or(MENU[1].0.into(), |id| format!("/speech/{id}"))) { "Cancel" } }
        }
    }))
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Editor)?; edit_view(&app, &user, None, &VoiceForm::default(), "") }
async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<VoiceForm>) -> PageResult<Response> {
    retry(save_voice(&app, &user, None, &form.new_voice()).map(|i| go(format!("/speech/{}", i.id))), |problem| edit_view(&app, &user, None, &form, problem))
}

/// Settings of a recording, or the text of a voice-over.
fn settings_view(app: &App, user: &User, i: &Item, name: &str, shared: bool, error: &str) -> PageResult {
    Ok(page("Settings", menu_of(i), false).show(app, user, html! {
        (heading("Settings", "", html! { a class="btn danger" href={ "/speech/" (i.id) "/delete" } { "Delete" } }))
        form method="post" class="card narrow" {
            (field("Name", "name", name))
            (checkbox("Share it. Everyone with an account here can read it, and editors can change it", "shared", shared))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/speech/" (i.id) } { "Cancel" } }
        }
    }))
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let i = change(&app, &user, id)?;
    match i.voice().filter(|v| v.recording == 0) {
        Some(v) => edit_view(&app, &user, Some(id), &VoiceForm { name: i.name.clone(), text: v.text.clone(), voice: v.voice.clone(), speed: v.speed, shared: i.shared.then(|| "on".into()) }, ""),
        None => settings_view(&app, &user, &i, &i.name, i.shared, ""),
    }
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<VoiceForm>) -> PageResult<Response> {
    let i = change(&app, &user, id)?;
    let there = go(format!("/speech/{id}"));
    if i.voice().is_some_and(|v| v.recording == 0) { return retry(save_voice(&app, &user, Some(id), &form.new_voice()).map(|_| there), |problem| edit_view(&app, &user, Some(id), &form, problem)) }
    let shared = form.shared.is_some();
    retry(rename(&app, &user, id, &form.name, shared).map(|()| there), |problem| settings_view(&app, &user, &i, &form.name, shared, problem))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let i = change(&app, &user, id)?;
    let what = if i.recording().is_some() { "the recording and its text" } else { "the sound and its text" };
    Ok(page("Delete", menu_of(&i), false).show(&app, &user, confirm("Delete", &format!("\"{}\" will be deleted, with {what}.", i.name), "Delete", &format!("/speech/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let i = change(&app, &user, id)?;
    remove(&app, &user, id)?;
    Ok(go(MENU[menu_of(&i)].0))
}

#[derive(Deserialize)]
struct HowForm { words: String }

fn how_view(app: &App, user: &User, typed: &str, error: &str) -> PageResult {
    Ok(page("How words are said", 1, false).show(app, user, html! {
        (heading("How words are said", "For names and words that the voice says wrong", html! {}))
        form method="post" class="card narrow tall-text" {
            label { "Words" span class="muted small" { "One per line: the word, an equals sign, and how you would write the sound." } textarea name="words" placeholder="Nguyen = win\nZbigniew = zbig nyeff" { (typed) } }
            p class="muted small" { "It counts for everything that is spoken from now on." }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(MENU[1].0) { "Cancel" } }
        }
    }))
}
async fn how_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let typed = how_said(&app)?.iter().map(|(w, s)| format!("{w} = {s}")).collect::<Vec<_>>().join("\n");
    how_view(&app, &user, &typed, "")
}
async fn how_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<HowForm>) -> PageResult<Response> {
    retry(save_how(&app, &user, &form.words).map(|()| go(MENU[1].0)), |problem| how_view(&app, &user, &form.words, problem))
}

// ---- Files ----

/// Sends a file, or the part that a player asks for.
fn send_file(path: &std::path::Path, kind: &str, headers: &HeaderMap) -> Result<Response> {
    let mut open = std::fs::File::open(path).map_err(|_| AppError::not_found("File"))?;
    let size = open.metadata().map_err(AppError::internal)?.len();
    let asked = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("bytes=")).filter(|v| !v.contains(',')).and_then(|v| v.split_once('-'));
    let range = asked.and_then(|(from, to)| match (from.parse::<u64>().ok(), to.parse::<u64>().ok()) {
        (Some(from), to) => Some((from, to.unwrap_or(u64::MAX).min(size.saturating_sub(1)))),
        (None, Some(last)) => Some((size.saturating_sub(last), size.saturating_sub(1))),
        _ => None,
    });
    if range.is_some_and(|(from, to)| from > to || from >= size) { return Ok((StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))]).into_response()) }
    let (from, to) = range.unwrap_or((0, size.saturating_sub(1)));
    let long = if size == 0 { 0 } else { to - from + 1 };
    open.seek(SeekFrom::Start(from)).map_err(AppError::internal)?;
    // Small pieces, so that a long video never sits in the memory.
    let pieces = futures_util::stream::unfold((open, long), |(mut open, left)| async move {
        if left == 0 { return None }
        let mut piece = vec![0; left.min(256 * 1024) as usize];
        let read = open.read_exact(&mut piece).map(|()| piece);
        let left = if read.is_ok() { left - left.min(256 * 1024) } else { 0 };
        Some((read, (open, left)))
    });
    let mut answer = ([(header::CONTENT_TYPE, kind.to_owned()), (header::ACCEPT_RANGES, "bytes".into()), (header::CONTENT_LENGTH, long.to_string())], Body::from_stream(pieces)).into_response();
    if range.is_some() {
        *answer.status_mut() = StatusCode::PARTIAL_CONTENT;
        answer.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {from}-{to}/{size}")).map_err(AppError::internal)?);
    }
    Ok(answer)
}

async fn sound_file(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap, Path(id): Path<u64>) -> PageResult<Response> {
    let i = see(&app, &user, id)?;
    Ok(send_file(&place(&app, id), i.recording().map_or("audio/wav", |r| kind_of(&r.file)), &headers)?)
}

/// Everything that can be downloaded, by its name in the address.
async fn download(State(app): State<App>, Visitor(user): Visitor, Path((id, what)): Path<(u64, String)>) -> PageResult<Response> {
    let i = see(&app, &user, id)?;
    let (lines, names) = match &i.what { What::Recording(r) => (lines_of(&app, id)?, r.names.clone()), What::Voice(v) => (texts::from_cues(&v.spoken), Vec::new()) };
    let named = |end: &str| format!("{}.{end}", i.name);
    Ok(match what.as_str() {
        "text" => file(&named("txt"), "text/plain; charset=utf-8", texts::plain(&lines, &names)),
        "srt" => file(&named("srt"), "application/x-subrip; charset=utf-8", texts::srt(&lines)),
        "vtt" => file(&named("vtt"), "text/vtt; charset=utf-8", texts::vtt(&lines, &names)),
        "csv" => {
            let rows: Vec<_> = lines.iter().map(|l| (l, name_of(&names, l.speaker), l.text())).collect();
            csv_file("transcript.csv", "\"Start\",\"End\",\"Speaker\",\"Text\"", rows.iter().map(|(l, who, text)| vec![Cell::Plain(format!("{:.2}", l.start())), Cell::Plain(format!("{:.2}", l.end())), Cell::Text(who), Cell::Text(text)]))
        }
        "file" if i.voice().is_some() => {
            let named = file(&named("wav"), "audio/wav", ());
            let mut answer = send_file(&place(&app, id), "audio/wav", &HeaderMap::new())?;
            if let Some(name) = named.headers().get(header::CONTENT_DISPOSITION) { answer.headers_mut().insert(header::CONTENT_DISPOSITION, name.clone()); }
            answer
        }
        _ => return Err(AppError::not_found("File").into()),
    })
}

// ---- Speech files ----

fn setup_view(app: &App, user: &User) -> PageResult {
    user.need(Role::Admin)?;
    let speech = &app.apps.speech.speech;
    let skills = [
        (Skill::Listening, "Writing down recordings", "In about 100 languages, best in the large ones. Made by OpenAI (Whisper) and the WeSpeaker project.", "listening"),
        (Skill::Speaking, "Speaking", "English, with 8 voices. Made by the Kokoro project.", "speaking"),
    ];
    let is_busy = skills.iter().any(|s| speech.fetching(s.0).is_some());
    Ok(page("Speech files", 2, is_busy).show(app, user, html! {
        (heading("Speech files", "Downloaded once. After that, nothing you record or write is sent to anyone", html! {}))
        @for (skill, title, about, name) in skills { div class="card narrow" { h2 { (title) } p class="muted" { (about) } br;
            @if let Some(here) = speech.fetching(skill) { label { "Downloading, " (here) " of " (skill.megabytes()) " MB" progress max=(skill.megabytes()) value=(here) {} } }
            @else if speech.is_on(app, skill) { p { (badge("up", "✓", "Ready")) } }
            @else { (error_text(&speech.problem(skill))) form method="post" { button class="btn primary" name="what" value=(name) { "Download " (skill.megabytes()) " MB" } } }
        } }
    }))
}

async fn setup_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { setup_view(&app, &user) }

#[derive(Deserialize)]
struct SetupForm { what: String }

async fn setup_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<SetupForm>) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let skill = match form.what.as_str() { "listening" => Skill::Listening, "speaking" => Skill::Speaking, _ => return Err(AppError::invalid("Choose what to download").into()) };
    if app.apps.speech.speech.may_get(skill) {
        let app = app.clone();
        tokio::spawn(async move {
            app.apps.speech.speech.get(&app, skill, skill.parts()).await;
            app.apps.speech.wake.notify_one();
        });
    }
    Ok(go(MENU[2].0))
}

pub fn routes(large: DefaultBodyLimit) -> Router<App> {
    Router::new()
        .route("/speech", get(list_page).post(list_form).layer(large))
        .route("/speech/setup", get(setup_page).post(setup_form))
        .route("/speech/{id}", get(item_page))
        .route("/speech/{id}/edit", get(edit_page).post(edit_form))
        .route("/speech/{id}/delete", get(delete_page).post(delete_form))
        .route("/speech/{id}/names", post(names_form))
        .route("/speech/{id}/dub", post(dub_form))
        .route("/speech/{id}/translate", post(translate_form))
        .route("/speech/{id}/again", post(again_form))
        .route("/speech/{id}/lines/{n}", get(line_page).post(line_form))
        .route("/speech/{id}/sound", get(sound_file))
        .route("/speech/{id}/{what}", get(download))
        .route("/voiceovers", get(voices_page))
        .route("/voiceovers/new", get(new_page).post(new_form))
        .route("/voiceovers/words", get(how_page).post(how_form))
}

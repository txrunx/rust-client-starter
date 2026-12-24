//! A call that is going on: words come in and go out over a WebSocket.

use super::talk::{finish, turn, Next, Speech};
use super::*;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::Response;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::{sleep_until, Instant};

/// About how long one letter takes to be spoken.
const PER_LETTER: Duration = Duration::from_millis(65);
/// After the last key, the pressed numbers are taken as one.
const KEYS_END: Duration = Duration::from_secs(2);

/// The address works once, and only for a call that Twilio has just announced.
pub async fn connect(State(app): State<App>, Path(token): Path<String>, socket: WebSocketUpgrade) -> Result<Response> {
    let known = open(&app.apps.phone.waiting).remove(&token).filter(|w| now_ms().saturating_sub(w.1) < 60_000);
    let hold = known.and_then(|w| app.apps.phone.hold(w.0));
    let hold = require(hold, "Call")?;
    Ok(socket.max_message_size(64 * 1024).on_upgrade(move |socket| async move { Live::new(app, hold.1).run(socket).await; drop(hold); }))
}

fn after(wait: Duration) -> Instant { Instant::now() + wait }

type Answer = JoinHandle<std::result::Result<Next, String>>;

struct Live {
    app: App,
    call: u64,
    silence: Duration,
    /// The answer that is being made.
    answer: Option<Answer>,
    speech: Arc<Mutex<Speech>>,
    out: UnboundedSender<String>,
    pieces: UnboundedReceiver<String>,
    /// About when the last words will have been spoken.
    speaks_until: Instant,
    /// When the call ends, after the last words.
    leaves: Option<Instant>,
    is_connecting: bool,
    is_last: bool,
    was_asked: bool,
    keys: String,
    keys_end: Instant,
}

impl Live {
    fn new(app: App, call: u64) -> Self {
        let known = app.db.read(|r| Ok((match r.get::<Call>(CALLS, call)? { Some(c) => r.get::<Line>(LINES, c.line)?, None => None }, said(r, call)?)));
        let (line, said) = known.unwrap_or_default();
        let (out, pieces) = unbounded_channel();
        let greeting = said.last().map_or(0, |s| s.text.chars().count());
        Self {
            silence: Duration::from_secs(line.map_or(15, |l| l.settings.silence)), app, call, answer: None, speech: Default::default(), out, pieces,
            speaks_until: after(PER_LETTER * greeting as u32), leaves: None, is_connecting: false, is_last: false, was_asked: false, keys: String::new(), keys_end: Instant::now(),
        }
    }

    fn note(&self, words: &str) {
        if let Err(e) = change(&self.app, self.call, |w, _| add_said(w, self.call, Speaker::Note, words)) { eprintln!("a call could not be saved: {}", e.message); }
    }

    /// Stops the answer that is being made, and keeps what was said.
    async fn cut(&mut self) {
        let Some(answer) = self.answer.take() else { return };
        answer.abort();
        if answer.await.is_err() { if let Err(e) = finish(&self.app, self.call, &self.speech) { eprintln!("a call could not be saved: {}", e.message); } }
        while self.pieces.try_recv().is_ok() {}
    }

    async fn reply(&mut self, who: Speaker, words: String) {
        self.cut().await;
        self.leaves = None;
        let (app, call, speech, out) = (self.app.clone(), self.call, self.speech.clone(), self.out.clone());
        self.answer = Some(tokio::spawn(async move { turn(&app, call, who, &words, &speech, |piece| { let _ = out.send(piece.to_owned()); }).await }));
    }

    async fn heard(&mut self, words: &str) {
        let words: String = words.trim().chars().take(2000).collect();
        // Once the caller is being connected or the time is over, nothing new begins.
        if words.is_empty() || self.is_connecting || self.is_last { return }
        self.was_asked = false;
        self.reply(Speaker::Caller, words).await;
    }

    async fn say(&mut self, socket: &mut WebSocket, words: &str, last: bool) -> bool {
        self.speaks_until = self.speaks_until.max(Instant::now()) + PER_LETTER * words.chars().count() as u32;
        send(socket, json!({ "type": "text", "token": words, "last": last })).await
    }

    /// What to do after an answer.
    async fn ended(&mut self, socket: &mut WebSocket, done: std::result::Result<Next, String>) -> bool {
        // What was sent just before the end.
        while let Ok(piece) = self.pieces.try_recv() { if !self.say(socket, &piece, false).await { return false } }
        let next = match done {
            Ok(next) => { if !self.say(socket, "", true).await { return false } next }
            Err(_) => {
                let known = self.app.db.read(|r| { let Some(c) = r.get::<Call>(CALLS, self.call)? else { return Ok(None) }; Ok(r.get::<Line>(LINES, c.line)?.map(|l| (l, c))) });
                let Ok(Some((line, call))) = known else { return false };
                if call.person == Person::No && line.settings.is_person_there(&self.app.config, now_ms()) {
                    let _ = change(&self.app, self.call, |_, c| { c.person = Person::Asked; Ok(()) });
                    Next::Connect
                } else {
                    if !self.say(socket, &line.settings.closed, true).await { return false }
                    Next::HangUp
                }
            }
        };
        self.is_connecting = next == Next::Connect;
        if next != Next::Stay || self.is_last { self.leaves = Some(self.speaks_until + Duration::from_millis(700)); }
        true
    }

    async fn message(&mut self, text: &str) {
        let Ok(m) = serde_json::from_str::<Value>(text) else { return };
        match m["type"].as_str().unwrap_or("") {
            "prompt" if m["last"] != false => self.heard(m["voicePrompt"].as_str().unwrap_or("")).await,
            "interrupt" => {
                self.cut().await;
                self.speaks_until = Instant::now();
                let heard: String = m["utteranceUntilInterrupt"].as_str().unwrap_or("").chars().take(1000).collect();
                self.note(&format!("The caller interrupted after: {heard}"));
            }
            "dtmf" => {
                match m["digit"].as_str().unwrap_or("") { "#" => self.keys_end = Instant::now(), digit => { self.keys += digit; self.keys_end = after(KEYS_END); } }
                self.keys.truncate(40);
            }
            "error" => eprintln!("the phone provider reports: {}", m["description"].as_str().unwrap_or("")),
            _ => {}
        }
    }

    async fn run(mut self, mut socket: WebSocket) {
        let stops = after(Duration::from_secs(self.app.config.phone.most_minutes * 60));
        loop {
            let (is_answering, has_keys, leaves) = (self.answer.is_some(), !self.keys.is_empty(), self.leaves);
            let quiet = self.speaks_until + self.silence;
            tokio::select! {
                came = socket.recv() => match came {
                    Some(Ok(Message::Text(text))) => self.message(text.as_str()).await,
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    _ => {}
                },
                Some(piece) = self.pieces.recv() => if !self.say(&mut socket, &piece, false).await { break },
                done = async { self.answer.as_mut().unwrap().await }, if is_answering => {
                    self.answer = None;
                    let done = done.unwrap_or_else(|e| { eprintln!("an answer failed: {e}"); Err("The answer failed".into()) });
                    if !self.ended(&mut socket, done).await { break }
                },
                _ = sleep_until(leaves.unwrap_or(stops)), if leaves.is_some() => { send(&mut socket, json!({ "type": "end" })).await; break },
                _ = sleep_until(self.keys_end), if has_keys => { let keys = std::mem::take(&mut self.keys); self.heard(&format!("I pressed the keys {keys}")).await; },
                _ = sleep_until(stops), if !self.is_last && !self.is_connecting => { self.is_last = true; self.reply(Speaker::Note, "The time for this call is over. Say goodbye in one sentence".into()).await; },
                _ = sleep_until(quiet), if !is_answering && !has_keys && leaves.is_none() => {
                    if std::mem::replace(&mut self.was_asked, true) { self.note("The caller said nothing more"); self.leaves = Some(Instant::now()); }
                    else { self.reply(Speaker::Note, "The caller says nothing. Ask in a few words if they are still there".into()).await; }
                },
            }
        }
        self.cut().await;
        // The person still has to be called, or was called.
        let is_open = self.app.db.read(|r| Ok(r.get::<Call>(CALLS, self.call)?.is_some_and(|c| c.person == Person::Asked)));
        if !is_open.unwrap_or(false) { if let Err(e) = end(&self.app, self.call) { eprintln!("a call could not be saved: {}", e.message); } }
    }
}

async fn send(socket: &mut WebSocket, message: Value) -> bool { socket.send(Message::Text(message.to_string().into())).await.is_ok() }

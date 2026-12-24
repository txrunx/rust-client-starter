use super::*;
use crate::tests::{listen, server_with, Server};
use futures_util::{SinkExt, StreamExt};
use hmac::{Hmac, KeyInit, Mac};
use reqwest::Method;
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Heard = Arc<Mutex<Vec<Value>>>;
type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

const SITE: &str = "https://phone.example.com";
const SECRET: &str = "a secret only for tests";

fn say(text: &str) -> Value { json!([{ "type": "text", "text": text }]) }
fn act(words: &str, tool: &str, input: Value) -> Value {
    let call = json!({ "type": "tool_use", "id": "toolu_1", "name": tool, "input": input });
    if words.is_empty() { json!([call]) } else { json!([{ "type": "text", "text": words }, call]) }
}
fn note(what: &str) -> Value { act("", "note_request", json!({ "field_1": "Bo", "field_2": "", "field_3": what })) }

/// The parts of a streamed answer. "slow" begins to speak and never ends.
fn events(content: &Value) -> Vec<Value> {
    let is_slow = content == "slow";
    let content = if is_slow { say("One moment") } else { content.clone() };
    let parts = content.as_array().unwrap();
    let mut all = vec![json!({ "type": "message_start", "message": { "id": "msg_1", "type": "message", "role": "assistant", "model": "test", "content": [], "stop_reason": null, "stop_sequence": null, "usage": { "input_tokens": 1000, "output_tokens": 1 } } })];
    for (n, part) in parts.iter().enumerate() {
        let (begin, delta) = if part["type"] == "text" { (json!({ "type": "text", "text": "" }), json!({ "type": "text_delta", "text": part["text"] })) } else {
            (json!({ "type": "tool_use", "id": part["id"], "name": part["name"], "input": {} }), json!({ "type": "input_json_delta", "partial_json": part["input"].to_string() }))
        };
        all.push(json!({ "type": "content_block_start", "index": n, "content_block": begin }));
        all.push(json!({ "type": "content_block_delta", "index": n, "delta": delta }));
        if is_slow { return all }
        all.push(json!({ "type": "content_block_stop", "index": n }));
    }
    let stop = if parts.iter().any(|p| p["type"] == "tool_use") { "tool_use" } else { "end_turn" };
    all.push(json!({ "type": "message_delta", "delta": { "stop_reason": stop, "stop_sequence": null }, "usage": { "output_tokens": 100 } }));
    all.push(json!({ "type": "message_stop" }));
    all
}

/// A server that streams like Claude, but follows a list.
async fn ai(moves: Vec<Value>) -> (String, Heard) {
    let heard: Heard = Default::default();
    let kept = heard.clone();
    let answer = move |Json(asked): Json<Value>| async move {
        let n = { let mut kept = open(&kept); kept.push(asked); kept.len() - 1 };
        let Some(content) = moves.get(n).cloned() else { return Err(axum::http::StatusCode::BAD_REQUEST) };
        let parts: Vec<String> = events(&content).iter().map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())).collect();
        let first = futures_util::stream::iter(parts.into_iter().map(Ok::<_, std::io::Error>));
        let rest = futures_util::stream::once(async move { if content == "slow" { tokio::time::sleep(Duration::from_secs(60)).await; } Ok(String::new()) });
        Ok(([("content-type", "text/event-stream")], axum::body::Body::from_stream(first.chain(rest))))
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), heard)
}

struct Setup { s: Server, admin: String, heard: Heard, code: String }

async fn with(moves: Vec<Value>, settings: Value, more: &str) -> Setup {
    let (url, heard) = ai(moves).await;
    std::env::set_var("TWILIO_AUTH_TOKEN", SECRET);
    let s = server_with(&format!("[server]\nsite = \"{SITE}\"\n[phone]\n{more}\n[ai]\nbase_url = \"{url}\"\n")).await;
    let admin = s.setup().await;
    let mut new = json!({ "name": "Reception", "greeting": "Hello", "about": "Open from 9 to 5" });
    new.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    let line = s.call(&admin, Method::POST, "/api/phone", new).await.1;
    let code = line["code"].as_str().unwrap_or("").to_owned();
    Setup { s, admin, heard, code }
}

async fn plain(moves: Vec<Value>) -> Setup { with(moves, json!({}), "").await }

/// A person who can always be called.
fn person() -> Value { json!({ "person": "+1 555 123 4567", "days": [true, true, true, true, true, true, true], "from": "00:00", "to": "23:59" }) }

impl Setup {
    async fn send(&self, step: &str, fields: &[(&str, &str)], secret: &str) -> (u16, String) {
        let mut sorted = fields.to_vec();
        sorted.sort();
        let path = format!("/call/{}{step}", self.code);
        let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(format!("{SITE}{path}").as_bytes());
        for (name, value) in sorted { mac.update(name.as_bytes()); mac.update(value.as_bytes()); }
        use base64::prelude::Engine as _;
        let signature = base64::prelude::BASE64_STANDARD.encode(mac.finalize().into_bytes());
        let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
        let answer = self.s.request("", Method::POST, &path).header("content-type", "application/x-www-form-urlencoded").header("x-twilio-signature", signature).body(body).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    }

    async fn ring(&self) -> String { self.send("", &[("CallSid", "CA1"), ("From", "+15550001111")], SECRET).await.1 }
    async fn after(&self, status: &str) -> String { self.send("/after", &[("CallSid", "CA1"), ("SessionStatus", status)], SECRET).await.1 }

    async fn connect(&self, orders: &str) -> Option<Socket> {
        let path = orders.split("wss://phone.example.com").nth(1)?.split('"').next()?;
        let host = self.s.url.trim_start_matches("http://");
        let stream = tokio::net::TcpStream::connect(host).await.unwrap();
        tokio_tungstenite::client_async(format!("ws://{host}{path}"), stream).await.ok().map(|c| c.0)
    }

    async fn call(&self) -> Socket { self.connect(&self.ring().await).await.unwrap() }
    async fn get(&self) -> Value { self.s.call(&self.admin, Method::GET, "/api/phone-calls/1", Value::Null).await.1 }

    /// Waits until the call is as wanted.
    async fn until(&self, is_wanted: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            let call = self.get().await;
            if is_wanted(&call) { return call }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it never came so far: {}", self.get().await)
    }

    async fn practise(&self, words: &str) -> Value {
        self.s.call(&self.admin, Method::POST, "/api/phone/1/practice", Value::Null).await;
        self.s.call(&self.admin, Method::POST, "/api/phone-calls/1/say", json!({ "text": words })).await.1
    }
}

async fn tell(socket: &mut Socket, message: Value) { socket.send(Message::text(message.to_string())).await.unwrap(); }
async fn speak(socket: &mut Socket, words: &str) { tell(socket, json!({ "type": "prompt", "voicePrompt": words, "lang": "en-US", "last": true })).await; }

/// The next words, up to the last piece of an answer, or "(end)".
async fn hear(socket: &mut Socket) -> String {
    let mut words = String::new();
    loop {
        let next = tokio::time::timeout(Duration::from_secs(20), socket.next()).await.expect("nothing was said");
        let Some(Ok(Message::Text(text))) = next else { return words + "(closed)" };
        let m: Value = serde_json::from_str(text.as_str()).unwrap();
        if m["type"] == "end" { return "(end)".into() }
        words += m["token"].as_str().unwrap();
        if m["last"] == true { return words }
    }
}

fn texts(call: &Value) -> Vec<&str> { call["said"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap()).collect() }

// ---- Calls ----

#[tokio::test]
async fn a_call_begins_with_the_greeting() {
    assert!(plain(vec![]).await.ring().await.contains("welcomeGreeting=\"Hello\""));
}

#[tokio::test]
async fn signs_in_a_greeting_are_escaped() {
    let t = with(vec![], json!({ "greeting": "A \"B\" & <C>" }), "").await;
    assert!(t.ring().await.contains("welcomeGreeting=\"A &quot;B&quot; &amp; &lt;C&gt;\""));
}

#[tokio::test]
async fn requests_with_a_wrong_signature_are_refused() {
    assert_eq!(plain(vec![]).await.send("", &[("CallSid", "CA1")], "guess").await.0, 403);
}

#[tokio::test]
async fn the_address_of_a_call_works_once() {
    let t = plain(vec![]).await;
    let orders = t.ring().await;
    let _first = t.connect(&orders).await.unwrap();
    assert!(t.connect(&orders).await.is_none());
}

#[tokio::test]
async fn the_caller_gets_an_answer() {
    let t = plain(vec![say("We open at nine.")]).await;
    let mut call = t.call().await;
    speak(&mut call, "When do you open?").await;
    assert_eq!(hear(&mut call).await, "We open at nine.");
}

#[tokio::test]
async fn signs_for_the_eye_are_not_spoken() {
    let t = plain(vec![say("We open at **nine**.")]).await;
    let mut call = t.call().await;
    speak(&mut call, "When?").await;
    assert_eq!(hear(&mut call).await, "We open at nine.");
}

#[tokio::test]
async fn the_ai_gets_the_whole_call() {
    let t = plain(vec![say("At nine."), say("At five.")]).await;
    let mut call = t.call().await;
    speak(&mut call, "When do you open?").await;
    hear(&mut call).await;
    speak(&mut call, "And close?").await;
    hear(&mut call).await;
    let asked = open(&t.heard)[1]["messages"].to_string();
    assert!(asked.contains("When do you open?") && asked.contains("At nine."));
}

#[tokio::test]
async fn new_words_stop_an_answer() {
    let t = plain(vec![json!("slow"), say("At five.")]).await;
    let mut call = t.call().await;
    speak(&mut call, "When do you open?").await;
    // It has begun to speak.
    let _ = call.next().await;
    speak(&mut call, "No, when do you close?").await;
    assert_eq!(hear(&mut call).await, "At five.");
}

#[tokio::test]
async fn what_was_said_before_a_stop_is_kept() {
    let t = plain(vec![json!("slow")]).await;
    let mut call = t.call().await;
    speak(&mut call, "Hello?").await;
    let _ = call.next().await;
    tell(&mut call, json!({ "type": "interrupt", "utteranceUntilInterrupt": "One" })).await;
    let call = t.until(|c| texts(c).len() == 4).await;
    assert_eq!(texts(&call)[2..], ["One moment", "The caller interrupted after: One"]);
}

#[tokio::test]
async fn keys_are_taken_together() {
    let t = plain(vec![say("Thank you.")]).await;
    let mut call = t.call().await;
    for digit in ["4", "2", "#"] { tell(&mut call, json!({ "type": "dtmf", "digit": digit })).await; }
    hear(&mut call).await;
    assert_eq!(texts(&t.get().await)[1], "I pressed the keys 42");
}

#[tokio::test]
async fn silence_is_noticed() {
    let t = with(vec![say("Are you there?")], json!({ "silence": 3 }), "").await;
    assert_eq!(hear(&mut t.call().await).await, "Are you there?");
}

#[tokio::test]
async fn the_assistant_can_end_a_call() {
    let t = plain(vec![act("Goodbye!", "hang_up", json!({}))]).await;
    let mut call = t.call().await;
    speak(&mut call, "Bye").await;
    assert_eq!((hear(&mut call).await, hear(&mut call).await), ("Goodbye!".into(), "(end)".into()));
}

#[tokio::test]
async fn a_call_ends_when_the_caller_hangs_up() {
    let t = plain(vec![]).await;
    drop(t.call().await);
    assert!(t.until(|c| !c["call"]["ended"].is_null()).await["call"]["ended"].is_u64());
}

#[tokio::test]
async fn without_the_ai_the_caller_hears_a_sentence() {
    let t = with(vec![], json!({ "closed": "Call later" }), "").await;
    let mut call = t.call().await;
    speak(&mut call, "Hello?").await;
    assert_eq!(hear(&mut call).await, "Call later");
}

// ---- Requests ----

#[tokio::test]
async fn a_request_is_noted() {
    let t = plain(vec![note("A table for two"), say("Noted.")]).await;
    assert_eq!(t.practise("A table please").await["call"]["request"], json!([["Name", "Bo"], ["What it is about", "A table for two"]]));
}

#[tokio::test]
async fn an_empty_request_is_not_noted() {
    let t = plain(vec![act("", "note_request", json!({ "field_1": " " })), say("What is your name?")]).await;
    assert_eq!(t.practise("A table please").await["call"]["request"], json!([]));
}

#[tokio::test]
async fn a_request_can_be_done() {
    let t = plain(vec![note("A table"), say("Noted.")]).await;
    t.practise("A table please").await;
    assert_eq!(t.s.send_form(&t.admin, "/phone-calls/1/done", "done=yes").await.0, 303);
    assert_eq!(t.get().await["call"]["done"], true);
}

#[tokio::test]
async fn the_team_hears_about_a_request() {
    let t = plain(vec![note("A table"), say("Noted.")]).await;
    let news: Heard = Default::default();
    let kept = news.clone();
    let hook = listen(Router::new().fallback(move |Json(m): Json<Value>| async move { open(&kept).push(m); "" })).await;
    let settings = json!({ "enabled": true, "url": format!("http://{hook}"), "format": "json" });
    assert_eq!(t.s.call(&t.admin, Method::PUT, "/api/alerts", settings).await.0, 200);
    let mut call = t.call().await;
    speak(&mut call, "A table please").await;
    hear(&mut call).await;
    drop(call);
    for _ in 0..200 { if open(&news).is_empty() { tokio::time::sleep(Duration::from_millis(25)).await; } }
    assert!(open(&news)[0].to_string().contains("What it is about: A table"));
}

#[tokio::test]
async fn requests_come_as_a_spreadsheet() {
    let t = plain(vec![note("A table"), say("Noted.")]).await;
    let mut call = t.call().await;
    speak(&mut call, "A table please").await;
    hear(&mut call).await;
    assert!(t.s.page(&t.admin, "/phone/1/requests.csv").await.1.contains("What it is about: A table"));
}

// ---- A person ----

#[tokio::test]
async fn a_caller_is_connected() {
    let t = with(vec![act("One moment.", "connect_person", json!({}))], person(), "").await;
    let mut call = t.call().await;
    speak(&mut call, "A person please").await;
    hear(&mut call).await;
    assert_eq!(hear(&mut call).await, "(end)");
    assert!(t.after("ended").await.contains("<Number>+15551234567</Number>"));
}

#[tokio::test]
async fn without_a_wish_nobody_is_called() {
    let t = with(vec![], person(), "").await;
    drop(t.call().await);
    assert!(!t.after("completed").await.contains("<Dial"));
}

#[tokio::test]
async fn the_assistant_comes_back_when_nobody_answers() {
    let t = with(vec![], person(), "").await;
    t.ring().await;
    let orders = t.send("/person", &[("CallSid", "CA1"), ("DialCallStatus", "no-answer")], SECRET).await.1;
    assert!(orders.contains("welcomeGreeting=\"Sorry, nobody can answer right now."));
}

#[tokio::test]
async fn a_call_is_over_after_the_person() {
    let t = with(vec![], person(), "").await;
    t.ring().await;
    t.send("/person", &[("CallSid", "CA1"), ("DialCallStatus", "completed")], SECRET).await;
    assert_eq!(t.get().await["call"]["person"], "reached");
}

#[tokio::test]
async fn a_person_is_only_offered_at_their_times() {
    let t = with(vec![say("Hello.")], json!({ "person": "+15551234567", "days": [false, false, false, false, false, false, false] }), "").await;
    t.practise("Hi").await;
    assert!(!open(&t.heard)[0]["tools"].to_string().contains("connect_person"));
}

#[tokio::test]
async fn a_paused_assistant_passes_calls_on() {
    let mut settings = person();
    settings["paused"] = true.into();
    assert!(with(vec![], settings, "").await.ring().await.contains("<Dial"));
}

#[tokio::test]
async fn a_failed_connection_goes_to_the_person() {
    let t = with(vec![], person(), "").await;
    t.ring().await;
    assert!(t.after("failed").await.contains("<Dial"));
}

// ---- Limits ----

#[tokio::test]
async fn one_number_cannot_call_without_end() {
    let t = plain(vec![]).await;
    for n in 0..MOST_PER_HOUR { t.send("", &[("CallSid", &format!("CB{n}")), ("From", "+15550001111")], SECRET).await; }
    assert!(t.ring().await.contains("<Say"));
}

#[tokio::test]
async fn the_money_for_the_month_is_a_limit() {
    let t = with(vec![say("Hello.")], json!({}), "most_per_month = 0.0001").await;
    t.practise("Hi").await;
    assert!(t.ring().await.contains("<Say"));
}

#[tokio::test]
async fn an_answer_that_was_stopped_costs_too() {
    let t = plain(vec![json!("slow")]).await;
    let mut call = t.call().await;
    speak(&mut call, "Hello?").await;
    let _ = call.next().await;
    drop(call);
    let call = t.until(|c| !c["call"]["ended"].is_null()).await;
    assert!(call["call"]["cost"].as_f64().unwrap() > 0.003);
}

#[tokio::test]
async fn old_calls_are_deleted() {
    let t = with(vec![], json!({}), "keep_days = 1").await;
    t.ring().await;
    change(&t.s.app, 1, |_, c| { c.started -= 2 * DAY; Ok(()) }).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/phone-calls", Value::Null).await.1, json!([]));
}

#[tokio::test]
async fn open_calls_end_after_a_restart() {
    let t = plain(vec![]).await;
    t.ring().await;
    after_restart(&t.s.app).unwrap();
    assert!(t.get().await["call"]["ended"].is_u64());
}

// ---- Settings ----

async fn status_with(settings: Value) -> u16 {
    let t = plain(vec![]).await;
    let mut new = json!({ "name": "B", "greeting": "Hello" });
    new.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    t.s.call(&t.admin, Method::POST, "/api/phone", new).await.0
}

#[tokio::test]
async fn a_number_needs_its_country() { assert_eq!(status_with(json!({ "person": "0555 123456" })).await, 422); }

#[tokio::test]
async fn a_language_cannot_hide_orders() { assert_eq!(status_with(json!({ "language": "en\"><Dial>" })).await, 422); }

#[tokio::test]
async fn a_voice_needs_its_provider() { assert_eq!(status_with(json!({ "voice": "Joanna" })).await, 422); }

#[tokio::test]
async fn a_day_must_end_after_it_begins() { assert_eq!(status_with(json!({ "from": "17:00", "to": "09:00" })).await, 422); }

#[tokio::test]
async fn viewers_cannot_see_calls() {
    let t = plain(vec![]).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.page(&viewer, "/phone").await.0, 403);
}

// ---- Pages ----

#[tokio::test]
async fn the_page_shows_the_address_for_the_provider() {
    let t = plain(vec![]).await;
    assert!(t.s.page(&t.admin, "/phone/1").await.1.contains(&format!("{SITE}/call/{}", t.code)));
}

#[tokio::test]
async fn a_form_makes_an_assistant() {
    let t = plain(vec![]).await;
    let form = "name=Desk&greeting=Hi&about=&asks=Name&language=en-US&voice_from=&voice=&person=&from=09%3A00&to=17%3A00&not_reached=Sorry&closed=Later&silence=15";
    assert_eq!(t.s.send_form(&t.admin, "/phone/new", form).await.0, 303);
}

#[tokio::test]
async fn a_refused_form_keeps_what_was_typed() {
    let t = plain(vec![]).await;
    let answer = t.s.request(&t.admin, Method::POST, "/phone/new").header("content-type", "application/x-www-form-urlencoded").body("name=Night+desk&greeting=").send().await.unwrap();
    assert!(answer.text().await.unwrap().contains("Night desk"));
}

#[tokio::test]
async fn practice_shows_what_was_said() {
    let t = plain(vec![say("At nine.")]).await;
    t.practise("When do you open?").await;
    assert!(t.s.page(&t.admin, "/phone-calls/1").await.1.contains("At nine."));
}

#[tokio::test]
async fn deleting_an_assistant_deletes_its_calls() {
    let t = plain(vec![]).await;
    t.ring().await;
    t.s.send_form(&t.admin, "/phone/1/delete", "").await;
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/phone-calls", Value::Null).await.1, json!([]));
}

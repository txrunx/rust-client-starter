//! What the phone provider asks when a call comes in, and when a part of it is over.

use super::*;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Form;
use base64::prelude::{Engine as _, BASE64_STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

type Fields = Vec<(String, String)>;

/// Twilio signs the address, followed by every field in the order of its name.
fn is_signed(secret: &str, address: &str, fields: &Fields, signature: &str) -> bool {
    let mut sorted: Vec<&(String, String)> = fields.iter().collect();
    sorted.sort();
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(secret.as_bytes()) else { return false };
    mac.update(address.as_bytes());
    for (name, value) in sorted { mac.update(name.as_bytes()); mac.update(value.as_bytes()); }
    BASE64_STANDARD.decode(signature).is_ok_and(|s| mac.verify_slice(&s).is_ok())
}

fn escaped(text: &str) -> String { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

fn orders(inside: &str) -> Response { ([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><Response>{inside}</Response>")).into_response() }

fn say(line: &Line, words: &str) -> Response { orders(&format!("<Say language=\"{}\">{}</Say><Hangup/>", line.settings.language, escaped(words))) }

/// Lets the assistant speak in this call.
fn relay(app: &App, line: &Line, call: u64, greeting: &str) -> Result<Response> {
    let (site, s, token) = (&app.config.server.site, &line.settings, random_token()?);
    open(&app.apps.phone.waiting).insert(token.clone(), (call, now_ms()));
    let mut voice = String::new();
    if !s.voice_from.is_empty() { voice += &format!(" ttsProvider=\"{}\"", s.voice_from); }
    if !s.voice.is_empty() { voice += &format!(" voice=\"{}\"", s.voice); }
    let socket = site.replacen("http", "ws", 1);
    Ok(orders(&format!(
        "<Connect action=\"{site}/call/{}/after\"><ConversationRelay url=\"{socket}/call-live/{token}\" welcomeGreeting=\"{}\" language=\"{}\"{voice} dtmfDetection=\"true\"/></Connect>",
        line.code, escaped(greeting), s.language
    )))
}

fn dial(app: &App, line: &Line) -> Response {
    orders(&format!("<Dial timeout=\"25\" action=\"{}/call/{}/person\"><Number>{}</Number></Dial>", app.config.server.site, line.code, line.settings.person))
}

/// The assistant can't work: the person takes the call, or it ends with a sentence.
fn instead(app: &App, line: &Line) -> Response {
    if line.settings.is_person_there(&app.config, now_ms()) { dial(app, line) } else { say(line, &line.settings.closed) }
}

/// Finds the line, after making sure that Twilio is asking.
fn checked(app: &App, code: &str, step: &str, headers: &HeaderMap, fields: &Fields) -> Result<Line> {
    let refuse = |why: &str| { eprintln!("a phone request was refused: {why}"); AppError::new(StatusCode::FORBIDDEN, "This request isn't from the phone provider") };
    let secret = app.apps.phone.secret.as_deref().ok_or_else(|| refuse("TWILIO_AUTH_TOKEN is not set"))?;
    let signature = headers.get("x-twilio-signature").and_then(|s| s.to_str().ok()).unwrap_or("");
    let address = format!("{}/call/{code}{step}", app.config.server.site);
    if !is_signed(secret, &address, fields, signature) { return Err(refuse("its signature is wrong. Check server.site and TWILIO_AUTH_TOKEN")) }
    app.db.read(|r| require(r.list::<Line>(LINES)?.into_iter().find(|l| l.code == code), "Assistant"))
}

fn field<'a>(fields: &'a Fields, name: &str) -> &'a str { fields.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }

fn by_sid(app: &App, line: &Line, sid: &str) -> Result<Option<Call>> { app.db.read(|r| Ok(calls(r, Some(line.id))?.into_iter().find(|c| !sid.is_empty() && c.sid == sid))) }

/// A call comes in.
async fn incoming(State(app): State<App>, Path(code): Path<String>, headers: HeaderMap, Form(fields): Form<Fields>) -> Result<Response> {
    let line = checked(&app, &code, "", &headers, &fields)?;
    let (sid, from) = (field(&fields, "CallSid"), field(&fields, "From"));
    if sid.is_empty() { return Err(AppError::invalid("CallSid is missing")) }
    let from: String = if from.is_empty() { "Unknown number".into() } else { from.chars().take(60).collect() };
    let hour_ago = now_ms().saturating_sub(3_600_000);
    // Hidden numbers all look the same, so they are not counted.
    let often = is_number(&from) && app.db.read(|r| calls(r, Some(line.id)))?.iter().filter(|c| c.from == from && c.started > hour_ago).count() >= MOST_PER_HOUR;
    if often { return Ok(say(&line, &line.settings.closed)) }
    if line.settings.paused || !has_money(&app)? || open(&app.apps.phone.live).len() >= MOST_AT_ONCE { return Ok(instead(&app, &line)) }
    let call = match by_sid(&app, &line, sid)? { Some(call) => call, None => begin(&app, &line, sid, &from)? };
    relay(&app, &line, call.id, &line.settings.greeting)
}

/// The assistant has stopped speaking.
async fn after(State(app): State<App>, Path(code): Path<String>, headers: HeaderMap, Form(fields): Form<Fields>) -> Result<Response> {
    let line = checked(&app, &code, "/after", &headers, &fields)?;
    let Some(call) = by_sid(&app, &line, field(&fields, "CallSid"))? else { return Ok(orders("<Hangup/>")) };
    let has_failed = field(&fields, "SessionStatus") == "failed";
    if has_failed { eprintln!("the phone provider could not use the assistant: {} {}", field(&fields, "ErrorCode"), field(&fields, "ErrorMessage")); }
    let is_there = field(&fields, "CallStatus") != "completed" && call.person != Person::NotReached && line.settings.is_person_there(&app.config, now_ms());
    if is_there && (has_failed || call.person == Person::Asked) {
        change(&app, call.id, |_, c| { c.person = Person::Asked; Ok(()) })?;
        return Ok(dial(&app, &line));
    }
    end(&app, call.id)?;
    Ok(if has_failed { say(&line, &line.settings.closed) } else { orders("<Hangup/>") })
}

/// The person was called.
async fn person(State(app): State<App>, Path(code): Path<String>, headers: HeaderMap, Form(fields): Form<Fields>) -> Result<Response> {
    let line = checked(&app, &code, "/person", &headers, &fields)?;
    let call = by_sid(&app, &line, field(&fields, "CallSid"))?;
    let was_reached = field(&fields, "DialCallStatus") == "completed";
    let Some(call) = call else { return Ok(if was_reached { orders("<Hangup/>") } else { say(&line, &line.settings.closed) }) };
    let words = &line.settings.not_reached;
    change(&app, call.id, |w, c| {
        c.person = if was_reached { Person::Reached } else { Person::NotReached };
        add_said(w, c.id, Speaker::Note, if was_reached { "A person took the call" } else { "The person didn't answer" })?;
        if was_reached { Ok(()) } else { add_said(w, c.id, Speaker::Line, words) }
    })?;
    if !was_reached && has_money(&app)? { return relay(&app, &line, call.id, words) }
    end(&app, call.id)?;
    Ok(if was_reached { orders("<Hangup/>") } else { say(&line, &line.settings.closed) })
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/call/{code}", post(incoming))
        .route("/call/{code}/after", post(after))
        .route("/call/{code}/person", post(person))
        .route("/call-live/{token}", get(live::connect))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example that Twilio gives in its documentation.
    #[test]
    fn signatures_are_checked_like_twilio_makes_them() {
        let fields: Fields = [("CallSid", "CA1234567890ABCDE"), ("Caller", "+14158675309"), ("Digits", "1234"), ("From", "+14158675309"), ("To", "+18005551212")].map(|(n, v)| (n.to_owned(), v.to_owned())).into();
        assert!(is_signed("12345", "https://mycompany.com/myapp.php?foo=1&bar=2", &fields, "RSOYDt4T1cUTdK1PDd93/VVr8B8="));
    }
}

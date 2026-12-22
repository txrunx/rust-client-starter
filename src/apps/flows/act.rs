//! Does what one step says.

use super::fill::{text_of, Values};
use super::*;
use crate::mail::Mail;
use crate::web::read_body;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Method, StatusCode, Url};
use steps::pairs;

const MOST_ANSWER: usize = 1_000_000;
const MOST_ITEMS: usize = 500;
/// Pauses before the second and the third try.
const PAUSES_MS: [u64; 2] = if cfg!(test) { [5, 5] } else { [2_000, 10_000] };

/// How the flow goes on.
pub enum Next {
    On,
    Inside(Vec<Step>),
    Each(Vec<Value>, Vec<Step>),
    Later(u64),
    Stop,
}

pub struct Done {
    /// What the step really used, for the history.
    pub used: Value,
    pub result: std::result::Result<(Value, Next), String>,
}

pub async fn act(action: &Action, values: &Values<'_>) -> Done {
    let app = values.app;
    let on = |out: Value| (out, Next::On);
    let filled = |text: &str| -> std::result::Result<Vec<(String, Value)>, String> { Ok(pairs(text).map_err(|e| e.message)?.into_iter().map(|(name, t)| (name, values.value(&t))).collect()) };
    match action {
        Action::Request { method, url, headers, body, kind } => {
            let url = values.address(url);
            let body = match (kind, body.trim().is_empty()) {
                (_, true) => Ok(None),
                (Body::Json, _) => serde_json::from_str::<Value>(body).map(|b| Some(values.json(&b))).map_err(|e| e.to_string()),
                (Body::Text, _) => Ok(Some(values.text(body).into())),
                (Body::Form, _) => filled(body).map(|f| Some(f.into_iter().collect::<Map<_, _>>().into())),
            };
            let headers: Vec<(String, String)> = headers.lines().filter_map(|l| l.split_once(':')).map(|(n, v)| (n.trim().to_owned(), values.text(v.trim()))).collect();
            let used = json!({ "method": method, "url": url, "headers": headers.iter().map(|h| (h.0.clone(), Value::from(h.1.as_str()))).collect::<Map<_, _>>(), "content": body.as_ref().ok().cloned().flatten() });
            let result = match body { Ok(body) => request(app, method, &url, &headers, body, *kind).await.map(on), Err(e) => Err(e) };
            Done { used, result }
        }
        Action::Message { to, url, text } => {
            let (url, text) = (values.address(url), values.text(text));
            let body = alerts::payload(*to, "automation", &steps::cut(&text, 1900));
            let host = Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_owned));
            let result = request(app, "POST", &url, &[], Some(body), Body::Json).await.map(|_| on(json!({ "sent": true })));
            Done { used: json!({ "to": host, "text": text }), result }
        }
        Action::Email { to, subject, text } => {
            let (to, text) = (values.text(to).trim().to_owned(), values.text(text));
            // A line break would start a new part of the email.
            let subject = steps::short(&values.text(subject), 200);
            let used = json!({ "to": to, "subject": subject, "text": text });
            Done { used, result: email(app, &to, &subject, text).await.map(|_| on(json!({ "sent": true }))) }
        }
        Action::Set { values: lines } => match filled(lines) {
            Ok(list) => { let map: Value = list.into_iter().collect::<Map<_, _>>().into(); Done { used: Value::Null, result: Ok(on(map)) } }
            Err(e) => Done { used: Value::Null, result: Err(e) },
        },
        Action::Check { left, test, right, yes, no } => {
            let (left, right) = (values.value(left), values.value(right));
            let result = test.passes(&left, &right).map(|is_yes| (json!({ "yes": is_yes }), Next::Inside(if is_yes { yes } else { no }.clone())));
            Done { used: json!({ "value": left, "compared_with": right }), result }
        }
        Action::Each { list, steps } => {
            let result = match values.value(list) {
                Value::Array(items) if items.len() > MOST_ITEMS => Err(format!("The list has {} entries. {MOST_ITEMS} is the most", items.len())),
                Value::Array(items) => Ok((json!({ "count": items.len() }), Next::Each(items, steps.clone()))),
                Value::Null => Ok(on(json!({ "count": 0 }))),
                other => Err(format!("This is not a list: {}", steps::short(&text_of(&other), 80))),
            };
            Done { used: json!({ "list": list }), result }
        }
        Action::Wait { minutes } => {
            let until = now_ms() + minutes * 60_000;
            Done { used: json!({ "minutes": minutes }), result: Ok((json!({ "until": crate::clock::time(&app.config, until) }), Next::Later(until))) }
        }
        Action::Row { table, values: lines } => {
            let row = filled(lines);
            let used = row.as_ref().map_or(Value::Null, |r| r.iter().cloned().collect::<Map<_, _>>().into());
            let result = row.and_then(|row| tables::add(app, table, &row).map_err(|e| e.message)).map(|id| on(json!({ "row": id })));
            Done { used, result }
        }
        Action::Find { table, column, value } => {
            let value = values.text(value);
            let result = tables::find(app, table, column, &value).map_err(|e| e.message).map(|row| on(json!({ "found": row.is_some(), "row": row })));
            Done { used: json!({ "table": table, "column": column, "value": value }), result }
        }
        Action::Stop => Done { used: Value::Null, result: Ok((Value::Null, Next::Stop)) },
    }
}

async fn email(app: &App, to: &str, subject: &str, text: String) -> std::result::Result<(), String> {
    let mailer = app.apps.flows.mailer.as_ref().ok_or("No mail server is set. Fill in [mail] in client.toml")?;
    let to = crate::mail::clean_email(to).map_err(|_| format!("\"{}\" is not an email address", steps::short(to, 60)))?;
    if to.is_empty() { return Err("There is no address to send to".into()) }
    let html = maud::html! { div style="font: 16px/1.5 sans-serif; white-space: pre-line" { (text) } }.into_string();
    mailer.send(Mail { to: &to, name: "", subject, text, html, leave: None }).await.map_err(|p| p.text().to_owned())
}

/// Sends one request. Tries again when the other side is busy or can't be reached.
async fn request(app: &App, method: &str, url: &str, headers: &[(String, String)], body: Option<Value>, kind: Body) -> std::result::Result<Value, String> {
    let url = Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host()).ok_or("This is not a full web address")?;
    if !app.config.flows.allow_private_addresses && crate::public_web::literal_is_private(&url) { return Err("Addresses inside the own network are not allowed".into()) }
    let method = Method::from_bytes(method.as_bytes()).map_err(|_| "Unknown method")?;
    let mut all = HeaderMap::new();
    for (name, value) in headers {
        let bad = |_| format!("The header \"{name}\" has a value that can't be sent");
        all.insert(HeaderName::try_from(name.as_str()).map_err(|_| format!("\"{name}\" can't be the name of a header"))?, HeaderValue::try_from(value.as_str()).map_err(bad)?);
    }
    let mut attempt = 0;
    loop {
        let mut request = app.apps.flows.http.request(method.clone(), url.clone()).timeout(Duration::from_secs(30));
        request = match (&body, kind) {
            (None, _) => request,
            (Some(body), Body::Json) => request.json(body),
            (Some(body), Body::Text) => request.header("content-type", "text/plain; charset=utf-8").body(text_of(body)),
            (Some(body), Body::Form) => request.header("content-type", "application/x-www-form-urlencoded").body(form(body)),
        };
        // Last, so an own content type wins.
        let sent = request.headers(all.clone()).send().await;
        let (error, can_retry) = match sent {
            // An answer that never came may still have done something, so it isn't sent twice.
            Err(e) if e.is_timeout() => ("No answer within 30 seconds".to_owned(), false),
            Err(e) if e.is_connect() => ("Could not connect".into(), true),
            Err(_) => ("The connection broke".into(), false),
            Ok(mut response) => {
                let status = response.status();
                let bytes = read_body(&mut response, MOST_ANSWER).await?;
                if bytes.len() == MOST_ANSWER { return Err("The answer is bigger than 1 MB".into()) }
                let text = String::from_utf8_lossy(&bytes);
                if status.is_success() {
                    let body = serde_json::from_str(&text).unwrap_or_else(|_| Value::from(text.as_ref()));
                    return Ok(json!({ "status": status.as_u16(), "body": body }));
                }
                let busy = matches!(status, StatusCode::TOO_MANY_REQUESTS | StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT);
                let more = if text.trim().is_empty() { String::new() } else { format!(": {}", steps::short(&text, 300)) };
                (format!("The other side answered {}{more}", status.as_u16()), busy)
            }
        };
        if !can_retry || attempt == PAUSES_MS.len() { return Err(error) }
        tokio::time::sleep(Duration::from_millis(PAUSES_MS[attempt])).await;
        attempt += 1;
    }
}

fn form(body: &Value) -> String {
    let mut out = url::form_urlencoded::Serializer::new(String::new());
    for (name, value) in body.as_object().into_iter().flatten() { out.append_pair(name, &text_of(value)); }
    out.finish()
}

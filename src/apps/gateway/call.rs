//! Passes a request on to a service, with the service's own secret instead of the caller's key.

use super::*;
use crate::web::{explain, read_body};
use axum::body::Bytes;
use axum::extract::OriginalUri;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method};
use axum::response::{IntoResponse, Response};
use reqwest::Url;
use std::time::{Duration, Instant};

const MOST_ANSWER: usize = 25 * 1024 * 1024;
/// Answers that are kept to be used again.
const MOST_KEPT: usize = 50 * 1024 * 1024;
const LARGEST_KEPT: usize = 1024 * 1024;
/// These belong to the connection or to the caller, not to the service.
const NOT_PASSED: [&str; 16] = ["host", "connection", "keep-alive", "te", "trailer", "transfer-encoding", "upgrade", "content-length", "accept-encoding", "authorization", "x-api-key", "cookie", "origin", "referer", "forwarded", "expect"];
/// What a caller gets back. Cookies would be mixed up between services.
const PASSED_BACK: [&str; 7] = ["content-type", "content-disposition", "retry-after", "location", "link", "etag", "last-modified"];

#[derive(Debug, Clone)]
pub struct Answer { pub status: StatusCode, pub headers: HeaderMap, pub body: Bytes, pub again: bool }

/// (service, address, accepted types) -> until when it counts, and the answer.
#[derive(Default)]
pub struct Answers { all: HashMap<(u64, String, String), (Instant, Answer)>, size: usize }

impl Answers {
    fn find(&self, key: &(u64, String, String)) -> Option<Answer> {
        self.all.get(key).filter(|(until, _)| *until > Instant::now()).map(|(_, a)| Answer { again: true, ..a.clone() })
    }

    fn keep(&mut self, key: (u64, String, String), minutes: u64, answer: &Answer) {
        if answer.body.len() > LARGEST_KEPT { return }
        if self.size + answer.body.len() > MOST_KEPT { self.keep_only(|_, until| *until > Instant::now()); }
        if self.size + answer.body.len() > MOST_KEPT { self.keep_only(|_, _| false); }
        self.size += answer.body.len();
        if let Some(old) = self.all.insert(key, (Instant::now() + Duration::from_secs(minutes * 60), answer.clone())) { self.size -= old.1.body.len(); }
    }

    fn keep_only(&mut self, wanted: impl Fn(&(u64, String, String), &Instant) -> bool) {
        self.all.retain(|key, (until, _)| wanted(key, until));
        self.size = self.all.values().map(|(_, a)| a.body.len()).sum();
    }

    pub fn forget(&mut self, service: u64) { self.keep_only(|key, _| key.0 != service); }
}

fn no(status: StatusCode, message: impl Into<String>) -> AppError { AppError::new(status, message) }

/// Whose key this is. It comes the way most services want it, so ready-made libraries work too.
pub fn key_of(app: &App, headers: &HeaderMap) -> Result<Key> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let given = header("authorization").and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer "))).or_else(|| header("x-api-key")).unwrap_or("").trim();
    let hash = token_key(given);
    let key = app.db.read(|r| r.list::<Key>(KEYS))?.into_iter().find(|k| k.hash == hash && k.settings.on);
    key.ok_or_else(|| no(StatusCode::UNAUTHORIZED, "The key is missing, wrong or switched off"))
}

/// The service with this short name, if the key may use it.
pub fn service_of(app: &App, key: &Key, word: &str) -> Result<Service> {
    let service = app.db.read(|r| r.list::<Service>(SERVICES))?.into_iter().find(|s| s.settings.word == word && key.settings.may_use(s));
    service.ok_or_else(|| no(StatusCode::NOT_FOUND, format!("This key has no service called \"{word}\"")))
}

/// The full address, which never leaves the part of the server that was set.
fn address(settings: &ServiceSettings, path: &str, query: Option<&str>) -> Result<Url> {
    let base = Url::parse(&settings.url).map_err(AppError::internal)?;
    let path = path.trim_start_matches('/');
    let mut url = if path.is_empty() { base.clone() } else { Url::parse(&format!("{}/{path}", settings.url)).map_err(|_| AppError::invalid("This path can't be used"))? };
    let begin = base.path().trim_end_matches('/');
    let inside = url.path().strip_prefix(begin).filter(|rest| rest.is_empty() || rest.starts_with('/'));
    let hidden = path.to_ascii_lowercase();
    // Some servers read these as / and .. only later.
    let is_tricky = path.contains(['?', '#', '\\']) || ["%2f", "%5c", "%2e", "//"].iter().any(|t| hidden.contains(t));
    let (Some(inside), true) = (inside, url.origin() == base.origin()) else { return Err(AppError::invalid("This path leads out of the service")) };
    let inside = inside.trim_matches('/');
    let is_allowed = |start: &str| inside.strip_prefix(start).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    if !settings.paths.is_empty() && (is_tricky || !settings.paths.lines().any(is_allowed)) { return Err(no(StatusCode::FORBIDDEN, "This path isn't allowed for the service")) }
    url.set_query(query.filter(|q| !q.is_empty()));
    Ok(url)
}

/// Takes the secret out of an answer, in case the service repeats it.
fn hide(body: Vec<u8>, secret: &str) -> Vec<u8> {
    if secret.len() < 8 || !body.windows(secret.len()).any(|w| w == secret.as_bytes()) { return body }
    let (mut out, mut rest) = (Vec::with_capacity(body.len()), body.as_slice());
    while let Some(at) = rest.windows(secret.len()).position(|w| w == secret.as_bytes()) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(b"[secret]");
        rest = &rest[at + secret.len()..];
    }
    out.extend_from_slice(rest);
    out
}

pub struct Asked<'a> { pub method: Method, pub path: &'a str, pub query: Option<&'a str>, pub headers: HeaderMap, pub body: Bytes }

fn base64(text: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    text.as_bytes().chunks(3).map(|c| {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        (0..4).map(|i| if i > c.len() { '=' } else { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char }).collect::<String>()
    }).collect()
}

async fn send(app: &App, service: &Service, mut url: Url, asked: &Asked<'_>) -> Result<Answer> {
    let s = &service.settings;
    let secret: String = app.db.read(|r| r.get(SECRETS, service.id))?.unwrap_or_default();
    let mut headers = HeaderMap::new();
    for (name, value) in &asked.headers {
        let n = name.as_str();
        if !NOT_PASSED.contains(&n) && !["sec-", "x-forwarded-", "proxy-"].iter().any(|p| n.starts_with(p)) && !n.eq_ignore_ascii_case(&s.login_name) { headers.append(name.clone(), value.clone()); }
    }
    for (name, value) in header_lines(&s.headers)? { headers.insert(name, value); }
    let hidden = |text: String| -> Result<HeaderValue> {
        let mut value = HeaderValue::from_str(&text).map_err(|_| AppError::invalid("The secret of this service has letters that can't be sent"))?;
        value.set_sensitive(true);
        Ok(value)
    };
    match s.login {
        Login::Bearer => { headers.insert(header::AUTHORIZATION, hidden(format!("Bearer {secret}"))?); }
        Login::Basic => { headers.insert(header::AUTHORIZATION, hidden(format!("Basic {}", base64(&secret)))?); }
        Login::Header => { headers.insert(s.login_name.parse::<HeaderName>().map_err(AppError::internal)?, hidden(secret.clone())?); }
        Login::Query => {
            let others: Vec<(String, String)> = url.query_pairs().filter(|(k, _)| *k != s.login_name).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
            url.query_pairs_mut().clear().extend_pairs(others).append_pair(&s.login_name, &secret);
        }
        Login::None => {}
    }
    let request = app.apps.gateway.http.request(asked.method.clone(), url).headers(headers).body(asked.body.clone());
    let mut response = request.send().await.map_err(|e| no(StatusCode::BAD_GATEWAY, if e.is_timeout() { "The service didn't answer in time".into() } else { explain(&e) }))?;
    let mut back = HeaderMap::new();
    for (name, value) in response.headers() {
        let n = name.as_str();
        let is_safe = secret.len() < 8 || !value.to_str().is_ok_and(|v| v.contains(&secret) || v.contains(&base64(&secret)));
        if is_safe && (PASSED_BACK.contains(&n) || n.contains("ratelimit")) { back.append(name.clone(), value.clone()); }
    }
    let body = read_body(&mut response, MOST_ANSWER).await.map_err(|_| no(StatusCode::BAD_GATEWAY, "The service stopped in the middle of its answer"))?;
    if body.len() >= MOST_ANSWER { return Err(no(StatusCode::BAD_GATEWAY, "The answer is larger than 25 MB")) }
    Ok(Answer { status: response.status(), headers: back, body: hide(hide(body, &secret), &base64(&secret)).into(), again: false })
}

fn add(w: &Writer, day: &str, key: u64, service: u64, more: impl FnOnce(&mut Total)) -> Result<()> {
    let mut table = w.0.open_table(TOTALS)?;
    let mut total: Total = table.get((day, key, service))?.map(|v| serde_json::from_slice(v.value())).transpose()?.unwrap_or_default();
    more(&mut total);
    table.insert((day, key, service), serde_json::to_vec(&total)?.as_slice())?;
    Ok(())
}

/// Checks the limits of the key and counts the call, before anything costs money.
fn count(app: &App, key: &Key, service: &Service, day: &str, cost: u64) -> Result<()> {
    let s = &key.settings;
    if s.calls_per_minute > 0 {
        let mut minutes = app.apps.gateway.minutes.lock().unwrap();
        let now = now_ms() / 60_000;
        let used = minutes.entry(key.id).or_default();
        if used.0 != now { *used = (now, 0); }
        if used.1 >= s.calls_per_minute { return Err(no(StatusCode::TOO_MANY_REQUESTS, "This key has no calls left in this minute")) }
        used.1 += 1;
    }
    app.db.write(|w| {
        if s.calls_per_day > 0 || s.cost_per_month > 0.0 {
            let (mut calls, mut spent) = (0, 0);
            for row in w.0.open_table(TOTALS)?.range((month(&app.config).as_str(), 0, 0)..)? {
                let (k, v) = row?;
                if k.value().1 != key.id { continue }
                let total: Total = serde_json::from_slice(v.value())?;
                spent += total.cost;
                if k.value().0 == day { calls += total.calls; }
            }
            if s.calls_per_day > 0 && calls >= u64::from(s.calls_per_day) { return Err(no(StatusCode::TOO_MANY_REQUESTS, "This key has no calls left today")) }
            if s.cost_per_month > 0.0 && spent + cost > (s.cost_per_month * MILLION).round() as u64 { return Err(no(StatusCode::PAYMENT_REQUIRED, "This key has used up its money for this month")) }
        }
        add(w, day, key.id, service.id, |t| { t.calls += 1; t.cost += cost; })
    })
}

/// One call from beginning to end, with its place in the list.
pub async fn make(app: &App, key: &Key, service: &Service, asked: Asked<'_>) -> Result<Answer> {
    let s = &service.settings;
    if s.only_reads && !matches!(asked.method, Method::GET | Method::HEAD) { return Err(no(StatusCode::METHOD_NOT_ALLOWED, "This service can only be read")) }
    let url = address(s, asked.path, asked.query)?;
    let accept = asked.headers.get("accept").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
    let place = (s.cache_minutes > 0 && asked.method == Method::GET).then(|| (service.id, url.to_string(), accept));
    let day = Date::today(&app.config).iso();
    let began = Instant::now();
    let known = place.as_ref().and_then(|p| app.apps.gateway.answers.lock().unwrap().find(p));
    let is_known = known.is_some();
    let price = if is_known { 0 } else { (s.price * MILLION).round() as u64 };
    if let Err(e) = count(app, key, service, &day, price) {
        if e.status == StatusCode::PAYMENT_REQUIRED && app.apps.gateway.told.lock().unwrap().insert((key.id, day)) {
            crate::alerts::send(app, "key_used_up", format!("The key \"{}\" has used up its money for this month", key.settings.name));
        }
        return Err(e);
    }
    let path = url.path().chars().take(300).collect();
    // The caller may hang up, but the call has cost money and has to be written down.
    let work = {
        let (app, key, service) = (app.clone(), key.clone(), service.clone());
        let asked = (asked.method.clone(), asked.headers, asked.body);
        async move {
            let result = match known { Some(answer) => Ok(answer), None => send(&app, &service, url, &Asked { method: asked.0.clone(), path: "", query: None, headers: asked.1, body: asked.2 }).await };
            let is_good = result.as_ref().is_ok_and(|a| a.status.as_u16() < 400);
            let cost = if is_good { price } else { 0 };
            let call = Call { at: now_ms(), key: key.id, key_name: key.settings.name.clone(), service_name: service.settings.name.clone(), method: asked.0.to_string(), path, status: result.as_ref().map_or(0, |a| a.status.as_u16()), ms: began.elapsed().as_millis() as u64,
                bytes: result.as_ref().map_or(0, |a| a.body.len() as u64), cost, again: is_known, error: result.as_ref().err().map_or(String::new(), |e| e.message.clone()) };
            app.db.write(|w| {
                if !is_good || is_known { add(w, &day, key.id, service.id, |t| { t.cost -= price - cost; t.failed += u64::from(!is_good); t.again += u64::from(is_known); })?; }
                let id = w.next_id(CALL_IDS)?;
                w.0.open_table(CALLS)?.insert(id, serde_json::to_vec(&call)?.as_slice())?;
                Ok(())
            })?;
            if let (Ok(answer), Some(place), false) = (&result, place, is_known) {
                if answer.status == StatusCode::OK { app.apps.gateway.answers.lock().unwrap().keep(place, service.settings.cache_minutes, answer); }
            }
            result
        }
    };
    tokio::spawn(work).await?
}

pub async fn pass_on(State(app): State<App>, method: Method, OriginalUri(uri): OriginalUri, headers: HeaderMap, body: Bytes) -> Result<Response> {
    let key = key_of(&app, &headers)?;
    let rest = uri.path().trim_start_matches("/use/");
    let (word, path) = rest.split_once('/').unwrap_or((rest, ""));
    let service = service_of(&app, &key, word)?;
    let answer = make(&app, &key, &service, Asked { method, path, query: uri.query(), headers, body }).await?;
    let mut headers = answer.headers;
    headers.insert("x-gateway-cache", HeaderValue::from_static(if answer.again { "hit" } else { "miss" }));
    Ok((answer.status, headers, answer.body).into_response())
}

/// What this key can use.
pub async fn services(State(app): State<App>, headers: HeaderMap) -> Result<Json<Vec<Value>>> {
    let key = key_of(&app, &headers)?;
    let all = app.db.read(|r| r.list::<Service>(SERVICES))?;
    Ok(Json(all.iter().filter(|s| key.settings.may_use(s)).map(|s| json!({ "name": s.settings.name, "address": format!("/use/{}", s.settings.word), "about": s.settings.about, "only_reads": s.settings.only_reads, "price": s.settings.price })).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(paths: &str, path: &str) -> std::result::Result<String, StatusCode> {
        let settings = ServiceSettings { name: "A".into(), word: "a".into(), about: String::new(), url: "https://a.example/v1".into(), login: Login::None, login_name: String::new(), only_reads: false, paths: paths.into(), headers: String::new(), price: 0.0, cache_minutes: 0, on: true };
        address(&settings, path, None).map(|u| u.to_string()).map_err(|e| e.status)
    }

    #[test]
    fn paths_are_added_to_the_address() {
        assert_eq!(at("", "/items/1").unwrap(), "https://a.example/v1/items/1");
    }

    #[test]
    fn a_path_cannot_leave_the_service() {
        for path in ["../admin", "%2e%2e/admin", "x/../../admin", "../v1x/a"] {
            assert_eq!(at("", path), Err(StatusCode::UNPROCESSABLE_ENTITY), "{path}");
        }
    }

    #[test]
    fn only_listed_paths_are_allowed() {
        assert!(at("items", "items/1").is_ok());
        assert_eq!(at("items", "itemsets"), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn hidden_slashes_do_not_pass_the_list() {
        assert_eq!(at("items", "items/..%2fusers"), Err(StatusCode::FORBIDDEN));
    }

    #[test]
    fn a_repeated_secret_is_hidden() {
        assert_eq!(hide(b"a topsecret b topsecret".to_vec(), "topsecret"), b"a [secret] b [secret]");
    }

    #[test]
    fn names_and_passwords_are_encoded() {
        assert_eq!(["a:b", "a:bc", "a:"].map(base64), ["YTpi", "YTpiYw==", "YTo="]);
    }

    #[test]
    fn kept_answers_have_a_largest_size() {
        let mut answers = Answers::default();
        for n in 0..60 { answers.keep((1, n.to_string(), String::new()), 5, &Answer { status: StatusCode::OK, headers: HeaderMap::new(), body: vec![0; LARGEST_KEPT].into(), again: false }); }
        assert!(answers.size <= MOST_KEPT);
    }
}

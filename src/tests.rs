//! Tests run the real server on a free port, against a fake website and a fake webhook.

use crate::{build_app, config::Config, router, App};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use reqwest::Method;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PASSWORD: &str = "correct horse battery";
static NEXT: AtomicU16 = AtomicU16::new(0);

pub struct Server {
    pub url: String,
    pub app: App,
    folder: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        // Windows keeps the open file; the folder is in the temp directory either way.
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

pub async fn listen(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    address.to_string()
}

pub async fn server() -> Server {
    server_with("[uptime]\npublic_status_page = true").await
}

pub async fn server_with(settings: &str) -> Server {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("client-starter-test-{}-{n}", std::process::id()));
    let mut config = Config::parse(&format!("[client]\nname = \"Test\"\n{settings}")).unwrap();
    config.server.data_file = folder.join("test.redb");
    let app = build_app(config, None).unwrap();
    let url = format!("http://{}", listen(router(app.clone())).await);
    Server { url, app, folder }
}

impl Server {
    pub async fn call(&self, cookie: &str, method: Method, path: &str, body: Value) -> (u16, Value, String) {
        let mut request = reqwest::Client::new().request(method, format!("{}{path}", self.url)).header("cookie", cookie);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let cookie = response.headers().get("set-cookie").map_or("", |v| v.to_str().unwrap());
        let cookie = cookie.split(';').next().unwrap().to_owned();
        (status, response.json().await.unwrap_or(Value::Null), cookie)
    }
    /// Doesn't follow redirects, so tests see exactly what each address answers.
    pub fn request(&self, cookie: &str, method: Method, path: &str) -> reqwest::RequestBuilder {
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        client.request(method, format!("{}{path}", self.url)).header("cookie", cookie)
    }
    /// Opens a page the way a browser does, following redirects.
    pub async fn page(&self, cookie: &str, path: &str) -> (u16, String) {
        let response = reqwest::Client::new().get(format!("{}{path}", self.url)).header("cookie", cookie).send().await.unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    }
    pub async fn send_form(&self, cookie: &str, path: &str, form: &'static str) -> (u16, String) {
        let response = self.request(cookie, Method::POST, path)
            .header("content-type", "application/x-www-form-urlencoded").body(form).send().await.unwrap();
        let cookie = response.headers().get("set-cookie").map_or("", |v| v.to_str().unwrap()).split(';').next().unwrap();
        (response.status().as_u16(), cookie.to_owned())
    }
    pub async fn setup(&self) -> String {
        let body = json!({ "name": "Ann", "email": "ann@example.com", "password": PASSWORD });
        let (status, _, cookie) = self.call("", Method::POST, "/api/setup", body).await;
        assert_eq!(status, 200);
        cookie
    }
    pub async fn login(&self, email: &str, password: &str) -> (u16, String) {
        let body = json!({ "email": email, "password": password });
        let (status, _, cookie) = self.call("", Method::POST, "/api/login", body).await;
        (status, cookie)
    }
    pub async fn add_user(&self, admin: &str, role: &str) -> String {
        let email = format!("{role}@example.com");
        let body = json!({ "name": role, "email": email, "role": role, "password": PASSWORD });
        assert_eq!(self.call(admin, Method::POST, "/api/users", body).await.0, 200);
        self.login(&email, PASSWORD).await.1
    }
    pub async fn add_monitor(&self, cookie: &str, changes: Value) -> u64 {
        let (status, body, _) = self.call(cookie, Method::POST, "/api/uptime/monitors", monitor(changes)).await;
        assert_eq!(status, 200, "{body}");
        body["id"].as_u64().unwrap()
    }
    pub async fn check(&self, cookie: &str, id: u64) -> Value {
        let (status, body, _) =
            self.call(cookie, Method::POST, &format!("/api/uptime/monitors/{id}/check"), Value::Null).await;
        assert_eq!(status, 200, "{body}");
        body
    }
}

fn monitor(changes: Value) -> Value {
    let mut body = json!({
        "name": "Site", "kind": "http", "target": "http://127.0.0.1:1/", "interval_secs": 60, "timeout_secs": 5,
        "retries": 0, "expected_status": null, "keyword": null, "active": true, "public": false,
    });
    body.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
    body
}

/// A website whose status code the test can change.
async fn website() -> (String, Arc<AtomicU16>) {
    let status = Arc::new(AtomicU16::new(200));
    let answer = |State(s): State<Arc<AtomicU16>>| async move {
        (StatusCode::from_u16(s.load(Ordering::Relaxed)).unwrap(), "Welcome to the shop")
    };
    let address = listen(Router::new().route("/", get(answer)).with_state(status.clone())).await;
    (address, status)
}

#[test]
fn settings_have_defaults_and_reject_mistakes() {
    let config = Config::parse("[client]\nname = \"A\"").unwrap();
    assert!(config.apps.uptime && !config.uptime.public_status_page);
    for bad in ["", "[client]\nname = \" \"", "[client]\nname = \"A\"\ncolour = \"x\"",
        "[client]\nname = \"A\"\n[colors]\nprimary = \"red;}\"", "[client]\nname = \"A\"\n[uptime]\nkeep_days = 0"] {
        assert!(Config::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_shipped_settings_file_works() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("client.toml");
    let (_, logo) = Config::load(&path).unwrap();
    assert_eq!(logo.unwrap().content_type, "image/svg+xml");
}

#[tokio::test]
async fn setup_works_once_even_when_raced() {
    let s = server().await;
    let body = |n: u8| json!({ "name": "A", "email": format!("a{n}@example.com"), "password": PASSWORD });
    let (a, b) = tokio::join!(
        s.call("", Method::POST, "/api/setup", body(1)),
        s.call("", Method::POST, "/api/setup", body(2))
    );
    let mut results = [a.0, b.0];
    results.sort();
    assert_eq!(results, [200, 409]);
}

#[tokio::test]
async fn sign_in_checks_password_and_locks_after_five_misses() {
    let s = server().await;
    s.setup().await;
    let (status, cookie) = s.login("ANN@example.com", PASSWORD).await;
    assert_eq!(status, 200);
    assert_eq!(s.call(&cookie, Method::GET, "/api/me", Value::Null).await.1["role"], "admin");
    for _ in 0..5 {
        assert_eq!(s.login("ann@example.com", "wrong").await.0, 401);
    }
    assert_eq!(s.login("ann@example.com", PASSWORD).await.0, 429);
}

#[tokio::test]
async fn signing_out_ends_the_session() {
    let s = server().await;
    let cookie = s.setup().await;
    s.call(&cookie, Method::POST, "/api/logout", Value::Null).await;
    assert_eq!(s.call(&cookie, Method::GET, "/api/me", Value::Null).await.0, 401);
}

#[tokio::test]
async fn signed_out_visitors_get_nothing() {
    let s = server().await;
    s.setup().await;
    for path in ["/api/me", "/api/users", "/api/uptime/monitors", "/api/uptime/monitors/1/history",
        "/api/uptime/incidents", "/api/alerts"] {
        assert_eq!(s.call("session=forged", Method::GET, path, Value::Null).await.0, 401, "{path}");
    }
}

#[tokio::test]
async fn roles_limit_what_people_can_do() {
    let s = server().await;
    let admin = s.setup().await;
    let (viewer, editor) = (s.add_user(&admin, "viewer").await, s.add_user(&admin, "editor").await);
    assert_eq!(s.call(&viewer, Method::GET, "/api/uptime/monitors", Value::Null).await.0, 200);
    let create = |who| s.call(who, Method::POST, "/api/uptime/monitors", monitor(json!({})));
    assert_eq!(create(viewer.as_str()).await.0, 403);
    assert_eq!(create(editor.as_str()).await.0, 200);
    for (method, path) in [(Method::PUT, "/api/uptime/monitors/1"), (Method::DELETE, "/api/uptime/monitors/1"),
        (Method::POST, "/api/uptime/monitors/1/check")] {
        let body = if method == Method::PUT { monitor(json!({})) } else { Value::Null };
        assert_eq!(s.call(&viewer, method, path, body).await.0, 403, "{path}");
    }
    for path in ["/api/users", "/api/alerts"] {
        assert_eq!(s.call(&editor, Method::GET, path, Value::Null).await.0, 403, "{path}");
    }
    assert_eq!(s.call(&editor, Method::DELETE, "/api/users/1", Value::Null).await.0, 403);
    assert_eq!(s.call(&editor, Method::POST, "/api/alerts/test", Value::Null).await.0, 403);
}

#[tokio::test]
async fn the_last_admin_stays() {
    let s = server().await;
    let admin = s.setup().await;
    let demote = json!({ "name": "Ann", "email": "ann@example.com", "role": "viewer" });
    assert_eq!(s.call(&admin, Method::PUT, "/api/users/1", demote).await.0, 422);
    assert_eq!(s.call(&admin, Method::DELETE, "/api/users/1", Value::Null).await.0, 422);
}

#[tokio::test]
async fn changing_a_password_signs_out_other_devices() {
    let s = server().await;
    let first = s.setup().await;
    let second = s.login("ann@example.com", PASSWORD).await.1;
    let body = json!({ "current": PASSWORD, "new": "another long password" });
    let (status, _, renewed) = s.call(&first, Method::PUT, "/api/me/password", body).await;
    assert_eq!(status, 200);
    assert_eq!(s.call(&second, Method::GET, "/api/me", Value::Null).await.0, 401);
    assert_eq!(s.call(&renewed, Method::GET, "/api/me", Value::Null).await.0, 200);
}

#[tokio::test]
async fn other_websites_cannot_post_forms() {
    let s = server().await;
    s.setup().await;
    for (header, value, expected) in [
        ("sec-fetch-site", "cross-site", 403),
        ("sec-fetch-site", "same-site", 403),
        ("origin", "https://evil.example", 403),
        ("origin", "null", 403),
        ("origin", s.url.as_str(), 401), // let through, then the password is wrong
        ("sec-fetch-site", "same-origin", 401),
    ] {
        let form = "email=ann%40example.com&password=wrong";
        let sent = reqwest::Client::new().post(format!("{}/login", s.url)).header(header, value)
            .header("content-type", "application/x-www-form-urlencoded").body(form).send().await.unwrap();
        assert_eq!(sent.status(), expected, "{header}: {value}");
    }
    let response = reqwest::get(&s.url).await.unwrap();
    assert!(response.headers()["content-security-policy"].to_str().unwrap().contains("default-src 'none'"));
}

#[tokio::test]
async fn pages_work_from_first_visit_to_outage() {
    let s = server().await;
    assert!(s.page("", "/").await.1.contains("Create the admin account"));
    let (_, cookie) = s.send_form("", "/setup", "name=Ann&email=ann%40example.com&password=correct+horse+battery").await;
    let form = "name=%3Cb%3EShop%3C%2Fb%3E&kind=http&target=http%3A%2F%2F127.0.0.1%3A1%2F&interval_secs=60\
        &timeout_secs=5&retries=0&expected_status=&keyword=";
    assert_eq!(s.send_form(&cookie, "/uptime/new", form).await.0, 303);
    assert_eq!(s.send_form(&cookie, "/uptime/1/check", "").await.0, 303);
    let list = s.page(&cookie, "/uptime").await.1;
    assert!(list.contains("&lt;b&gt;Shop&lt;/b&gt;") && !list.contains("<b>Shop"), "names are shown as text");
    assert!(list.contains("Down"));
    for path in ["/uptime/1", "/uptime/1?hours=1", "/uptime/1/edit", "/uptime/1/delete", "/uptime/outages", "/alerts",
        "/users", "/users/new", "/users/1/edit", "/account", "/status"] {
        let (status, body) = s.page(&cookie, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(!body.contains("<script"), "{path}");
    }
}

#[tokio::test]
async fn a_rejected_form_keeps_what_was_typed() {
    let s = server().await;
    let cookie = s.setup().await;
    let form = "name=Shop&kind=http&target=shop.example&interval_secs=abc&timeout_secs=5&retries=0&expected_status=&keyword=";
    let sent = s.request(&cookie, Method::POST, "/uptime/new").header("content-type", "application/x-www-form-urlencoded")
        .body(form).send().await.unwrap();
    assert_eq!(sent.status(), 422);
    let page = sent.text().await.unwrap();
    assert!(page.contains("shop.example") && page.contains("must be a whole number"));
}

#[tokio::test]
async fn pages_respect_roles() {
    let s = server().await;
    let admin = s.setup().await;
    s.add_monitor(&admin, json!({})).await;
    let viewer = s.add_user(&admin, "viewer").await;
    assert_eq!(s.page(&viewer, "/uptime").await.0, 200);
    for path in ["/users", "/users/new", "/users/1/edit", "/uptime/new", "/uptime/1/edit", "/uptime/1/delete", "/alerts"] {
        assert_eq!(s.page(&viewer, path).await.0, 403, "{path}");
    }
    for path in ["/uptime/1/delete", "/uptime/1/check", "/uptime/1/pause", "/users/1/delete", "/alerts/test"] {
        assert_eq!(s.send_form(&viewer, path, "").await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn a_monitor_goes_down_after_its_retries_then_recovers_with_alerts() {
    let received: Arc<Mutex<Vec<Value>>> = Default::default();
    let save = |State(all): State<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>| async move {
        all.lock().unwrap().push(body);
    };
    let hook = listen(Router::new().route("/", post(save)).with_state(received.clone())).await;
    let (site, status) = website().await;
    let s = server().await;
    let admin = s.setup().await;
    let alerts = json!({ "enabled": true, "format": "json", "url": format!("http://{hook}/") });
    assert_eq!(s.call(&admin, Method::PUT, "/api/alerts", alerts).await.0, 200);
    let id = s.add_monitor(&admin, json!({ "target": format!("http://{site}/"), "retries": 1 })).await;

    assert_eq!(s.check(&admin, id).await["state"]["status"], "up");
    status.store(500, Ordering::Relaxed);
    let first_miss = s.check(&admin, id).await;
    assert_eq!((&first_miss["state"]["status"], &first_miss["retrying"]), (&json!("up"), &json!(true)));
    let down = s.check(&admin, id).await;
    assert_eq!((&down["state"]["status"], &down["state"]["message"]), (&json!("down"), &json!("HTTP 500")));
    assert_eq!(down["uptime_24h"], 50.0, "the retry is not counted");
    status.store(200, Ordering::Relaxed);
    assert_eq!(s.check(&admin, id).await["state"]["status"], "up");

    let (_, incidents, _) = s.call(&admin, Method::GET, "/api/uptime/incidents", Value::Null).await;
    assert_eq!(incidents.as_array().unwrap().len(), 1);
    assert!(incidents[0]["ended"].is_u64());
    for _ in 0..50 {
        if received.lock().unwrap().len() == 2 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut events: Vec<_> = received.lock().unwrap().iter().map(|m| m["event"].as_str().unwrap().to_owned()).collect();
    events.sort();
    assert_eq!(events, ["down", "up"]);
}

#[tokio::test]
async fn the_scheduler_checks_new_monitors_by_itself() {
    let (site, _) = website().await;
    let s = server().await;
    let admin = s.setup().await;
    s.add_monitor(&admin, json!({ "target": format!("http://{site}/") })).await;
    crate::start_jobs(&s.app);
    for _ in 0..60 {
        let (_, list, _) = s.call(&admin, Method::GET, "/api/uptime/monitors", Value::Null).await;
        if list[0]["state"]["status"] == "up" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never checked");
}

#[tokio::test]
async fn status_codes_keywords_and_ports_are_checked() {
    let (site, status) = website().await;
    let s = server().await;
    let admin = s.setup().await;
    let url = format!("http://{site}/");
    status.store(404, Ordering::Relaxed);
    for (changes, expected) in [
        (json!({ "target": url }), "down"),
        (json!({ "target": url, "expected_status": 404 }), "up"),
        (json!({ "target": url, "expected_status": 404, "keyword": "shop" }), "up"),
        (json!({ "target": url, "expected_status": 404, "keyword": "bank" }), "down"),
        (json!({ "kind": "tcp", "target": site }), "up"),
        (json!({ "kind": "tcp", "target": "127.0.0.1:1" }), "down"),
    ] {
        let id = s.add_monitor(&admin, changes.clone()).await;
        assert_eq!(s.check(&admin, id).await["state"]["status"], expected, "{changes}");
    }
}

#[tokio::test]
async fn bad_monitor_settings_are_refused() {
    let s = server().await;
    let admin = s.setup().await;
    for changes in [json!({ "name": " " }), json!({ "target": "example.com" }), json!({ "target": "file:///etc/passwd" }),
        json!({ "kind": "tcp", "target": "example.com" }), json!({ "interval_secs": 1 }), json!({ "timeout_secs": 61 }),
        json!({ "expected_status": 700 }), json!({ "retries": 11 })] {
        let sent = s.call(&admin, Method::POST, "/api/uptime/monitors", monitor(changes.clone())).await;
        assert_eq!(sent.0, 422, "{changes}");
    }
}

#[tokio::test]
async fn editing_the_address_ends_the_outage_and_starts_fresh() {
    let s = server().await;
    let admin = s.setup().await;
    let id = s.add_monitor(&admin, json!({})).await;
    assert_eq!(s.check(&admin, id).await["state"]["status"], "down");
    let path = format!("/api/uptime/monitors/{id}");
    s.call(&admin, Method::PUT, &path, monitor(json!({ "target": "http://127.0.0.1:2/" }))).await;
    let (_, list, _) = s.call(&admin, Method::GET, "/api/uptime/monitors", Value::Null).await;
    assert_eq!(list[0]["state"]["status"], "pending");
    let (_, incidents, _) = s.call(&admin, Method::GET, "/api/uptime/incidents", Value::Null).await;
    assert!(incidents[0]["ended"].is_u64());
}

#[tokio::test]
async fn deleting_a_monitor_deletes_its_history() {
    let s = server().await;
    let admin = s.setup().await;
    let id = s.add_monitor(&admin, json!({})).await;
    s.check(&admin, id).await;
    s.call(&admin, Method::DELETE, &format!("/api/uptime/monitors/{id}"), Value::Null).await;
    let (_, incidents, _) = s.call(&admin, Method::GET, "/api/uptime/incidents", Value::Null).await;
    assert_eq!(incidents, json!([]));
    let history = s.call(&admin, Method::GET, &format!("/api/uptime/monitors/{id}/history"), Value::Null).await;
    assert_eq!(history.0, 404);
}

#[tokio::test]
async fn the_public_page_shows_only_public_names() {
    let s = server().await;
    let admin = s.setup().await;
    s.add_monitor(&admin, json!({ "name": "Shop", "public": true })).await;
    s.add_monitor(&admin, json!({ "name": "Secret" })).await;
    let (status, body, _) = s.call("", Method::GET, "/api/uptime/public", Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(body, json!([{ "name": "Shop", "status": "pending", "uptime_30d": null }]));
    let page = s.page("", "/status").await.1;
    assert!(page.contains("Shop") && !page.contains("Secret") && !page.contains("127.0.0.1"));
}

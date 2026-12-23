use super::*;
use crate::tests::{listen, server_with, Server};
use axum::http::{HeaderMap, Method as Verb, Uri};
use axum::response::IntoResponse;
use reqwest::Method;
use std::sync::Arc;

/// Method, address, headers and body of each request.
type Asked = Arc<Mutex<Vec<(String, String, HeaderMap, String)>>>;

struct Setup { s: Server, admin: String, asked: Asked, url: String }

/// A paid service that remembers what it was asked, and a gateway.
async fn setup() -> Setup {
    let asked: Asked = Default::default();
    let kept = asked.clone();
    let answer = move |verb: Verb, uri: Uri, headers: HeaderMap, body: String| async move {
        let secret = headers.get("authorization").map(|v| v.to_str().unwrap().to_owned()).unwrap_or_default();
        kept.lock().unwrap().push((verb.to_string(), uri.to_string(), headers, body));
        match uri.path() {
            "/v1/broken" => (StatusCode::INTERNAL_SERVER_ERROR, "no").into_response(),
            "/v1/away" => axum::response::Redirect::to("http://evil.example/").into_response(),
            "/v1/echo" => secret.into_response(),
            "/v1/cookie" => ([("set-cookie", "a=b"), ("x-ratelimit-left", "5")], "ok").into_response(),
            _ => Json(json!({ "sun": true })).into_response(),
        }
    };
    let url = format!("http://{}/v1", listen(Router::new().fallback(answer)).await);
    let s = server_with("[gateway]\nallow_private_addresses = true").await;
    let admin = s.setup().await;
    Setup { s, admin, asked, url }
}

impl Setup {
    async fn service(&self, more: Value) -> (u16, Value) {
        let mut settings = json!({ "name": "Weather", "word": "weather", "url": self.url, "login": "bearer", "price": 0.01 });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (status, made, _) = self.s.call(&self.admin, Method::POST, "/api/gateway", json!({ "secret": "top-secret", "settings": settings })).await;
        (status, made)
    }

    async fn key(&self, more: Value) -> String {
        let mut settings = json!({ "name": "Bot" });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.s.call(&self.admin, Method::POST, "/api/gateway-keys", settings).await.1["secret"].as_str().unwrap().to_owned()
    }

    async fn ready(&self, service: Value, key: Value) -> String {
        assert_eq!(self.service(service).await.0, 200);
        self.key(key).await
    }

    async fn ask(&self, key: &str, method: Method, path: &str) -> reqwest::Response {
        self.s.request("", method, path).header("authorization", format!("Bearer {key}")).body("hello").send().await.unwrap()
    }

    async fn get(&self, key: &str, path: &str) -> u16 {
        self.ask(key, Method::GET, path).await.status().as_u16()
    }

    async fn agent(&self, key: &str, method: &str, params: Value) -> Value {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        self.s.request("", Method::POST, "/mcp").header("x-api-key", key).json(&body).send().await.unwrap().json::<Value>().await.unwrap()["result"].clone()
    }

    fn last(&self) -> (String, String, HeaderMap, String) {
        self.asked.lock().unwrap().last().unwrap().clone()
    }
}

#[tokio::test]
async fn answers_come_back() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    assert_eq!(t.ask(&key, Method::GET, "/use/weather/today").await.json::<Value>().await.unwrap(), json!({ "sun": true }));
}

#[tokio::test]
async fn the_address_and_question_are_passed_on() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    t.get(&key, "/use/weather/a%20b?q=1&q=2").await;
    assert_eq!(t.last().1, "/v1/a%20b?q=1&q=2");
}

#[tokio::test]
async fn the_body_is_passed_on() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    t.ask(&key, Method::POST, "/use/weather/x").await;
    assert_eq!((t.last().0.as_str(), t.last().3.as_str()), ("POST", "hello"));
}

#[tokio::test]
async fn the_service_gets_its_secret_and_not_the_key() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    t.get(&key, "/use/weather").await;
    assert_eq!(t.last().2["authorization"], "Bearer top-secret");
}

#[tokio::test]
async fn a_secret_can_go_into_a_header() {
    let t = setup().await;
    let key = t.ready(json!({ "login": "header", "login_name": "X-Weather" }), json!({})).await;
    t.get(&key, "/use/weather").await;
    assert_eq!(t.last().2["x-weather"], "top-secret");
}

#[tokio::test]
async fn a_secret_can_go_into_the_address() {
    let t = setup().await;
    let key = t.ready(json!({ "login": "query", "login_name": "appid" }), json!({})).await;
    t.get(&key, "/use/weather/x?appid=mine&q=1").await;
    assert_eq!(t.last().1, "/v1/x?q=1&appid=top-secret");
}

#[tokio::test]
async fn extra_headers_are_added() {
    let t = setup().await;
    let key = t.ready(json!({ "headers": "X-Version: 3" }), json!({})).await;
    t.get(&key, "/use/weather").await;
    assert_eq!(t.last().2["x-version"], "3");
}

#[tokio::test]
async fn a_repeated_secret_does_not_come_back() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    assert_eq!(t.ask(&key, Method::GET, "/use/weather/echo").await.text().await.unwrap(), "Bearer [secret]");
}

#[tokio::test]
async fn a_repeated_name_and_password_do_not_come_back() {
    let t = setup().await;
    let body = json!({ "secret": "user:password", "settings": { "name": "Shop", "word": "shop", "url": t.url, "login": "basic" } });
    t.s.call(&t.admin, Method::POST, "/api/gateway", body).await;
    let key = t.key(json!({})).await;
    assert_eq!(t.ask(&key, Method::GET, "/use/shop/echo").await.text().await.unwrap(), "Basic [secret]");
}

#[tokio::test]
async fn cookies_stay_behind() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    let answer = t.ask(&key, Method::GET, "/use/weather/cookie").await;
    assert_eq!((answer.headers().get("set-cookie"), answer.headers()["x-ratelimit-left"].to_str().unwrap()), (None, "5"));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    assert_eq!(t.get(&key, "/use/weather/away").await, 303);
}

#[tokio::test]
async fn wrong_keys_are_refused() {
    let t = setup().await;
    t.ready(json!({}), json!({})).await;
    for key in ["", "key_wrong"] { assert_eq!(t.get(key, "/use/weather").await, 401); }
}

#[tokio::test]
async fn keys_only_open_their_services() {
    let t = setup().await;
    t.service(json!({})).await;
    t.service(json!({ "name": "Maps", "word": "maps" })).await;
    let key = t.key(json!({ "services": [2] })).await;
    assert_eq!((t.get(&key, "/use/weather").await, t.get(&key, "/use/maps").await), (404, 200));
}

#[tokio::test]
async fn a_key_can_be_switched_off() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    t.s.call(&t.admin, Method::PUT, "/api/gateway-keys/1", json!({ "name": "Bot", "on": false })).await;
    assert_eq!(t.get(&key, "/use/weather").await, 401);
}

#[tokio::test]
async fn deleting_the_only_service_of_a_key_does_not_open_the_others() {
    let t = setup().await;
    t.service(json!({})).await;
    t.service(json!({ "name": "Maps", "word": "maps" })).await;
    let key = t.key(json!({ "services": [1] })).await;
    t.s.call(&t.admin, Method::DELETE, "/api/gateway/1", Value::Null).await;
    assert_eq!(t.get(&key, "/use/maps").await, 401);
}

#[tokio::test]
async fn reading_services_refuse_changes() {
    let t = setup().await;
    let key = t.ready(json!({ "only_reads": true }), json!({})).await;
    assert_eq!(t.ask(&key, Method::DELETE, "/use/weather/x").await.status().as_u16(), 405);
}

#[tokio::test]
async fn calls_per_minute_are_limited() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({ "calls_per_minute": 1 })).await;
    // A new minute may begin in between, but not twice.
    let mut got = Vec::new();
    for _ in 0..3 { got.push(t.get(&key, "/use/weather").await); }
    assert!(got.contains(&429), "{got:?}");
}

#[tokio::test]
async fn calls_per_day_are_limited() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({ "calls_per_day": 1 })).await;
    assert_eq!((t.get(&key, "/use/weather").await, t.get(&key, "/use/weather").await), (200, 429));
}

#[tokio::test]
async fn the_money_is_limited() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({ "cost_per_month": 0.015 })).await;
    assert_eq!((t.get(&key, "/use/weather").await, t.get(&key, "/use/weather").await), (200, 402));
}

#[tokio::test]
async fn many_calls_at_once_stay_under_the_limit() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({ "cost_per_month": 0.03 })).await;
    let all = tokio::join!(t.get(&key, "/use/weather"), t.get(&key, "/use/weather"), t.get(&key, "/use/weather"), t.get(&key, "/use/weather"), t.get(&key, "/use/weather"));
    assert_eq!([all.0, all.1, all.2, all.3, all.4].iter().filter(|s| **s == 200).count(), 3);
}

#[tokio::test]
async fn failed_calls_cost_nothing() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    t.get(&key, "/use/weather/broken").await;
    let usage = t.s.call(&t.admin, Method::GET, "/api/gateway-usage", Value::Null).await.1;
    assert_eq!((&usage[0]["failed"], &usage[0]["cost"]), (&json!(1), &json!(0.0)));
}

#[tokio::test]
async fn the_same_question_is_asked_once() {
    let t = setup().await;
    let key = t.ready(json!({ "cache_minutes": 5 }), json!({})).await;
    for _ in 0..3 { t.get(&key, "/use/weather/x").await; }
    assert_eq!(t.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn answers_used_again_cost_nothing() {
    let t = setup().await;
    let key = t.ready(json!({ "cache_minutes": 5 }), json!({})).await;
    for _ in 0..3 { t.get(&key, "/use/weather/x").await; }
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/gateway-usage", Value::Null).await.1[0]["cost"], 0.01);
}

#[tokio::test]
async fn a_service_without_an_answer_is_explained() {
    let t = setup().await;
    let key = t.ready(json!({ "url": "http://127.0.0.1:9" }), json!({})).await;
    assert_eq!(t.get(&key, "/use/weather").await, 502);
}

#[tokio::test]
async fn private_addresses_are_refused() {
    let s = server_with("").await;
    let admin = s.setup().await;
    let body = json!({ "secret": "x", "settings": { "name": "A", "word": "", "url": "http://127.0.0.1/", "login": "bearer" } });
    assert_eq!(s.call(&admin, Method::POST, "/api/gateway", body).await.0, 422);
}

#[tokio::test]
async fn a_new_server_does_not_get_the_old_secret() {
    let t = setup().await;
    t.service(json!({})).await;
    let body = json!({ "settings": { "name": "Weather", "word": "weather", "url": "http://127.0.0.1:9", "login": "bearer" } });
    assert_eq!(t.s.call(&t.admin, Method::PUT, "/api/gateway/1", body).await.0, 422);
}

#[tokio::test]
async fn two_services_cannot_share_a_word() {
    let t = setup().await;
    t.service(json!({})).await;
    assert_eq!(t.service(json!({})).await.0, 409);
}

#[tokio::test]
async fn secrets_are_never_shown() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    for path in ["/gateway", "/gateway/1", "/gateway/keys", "/gateway/keys/1", "/api/gateway", "/api/gateway-keys"] {
        let page = t.s.page(&t.admin, path).await;
        assert!(page.0 == 200 && !page.1.contains("top-secret") && !page.1.contains(&key) && !page.1.contains(&token_key(&key)), "{path}");
    }
}

#[tokio::test]
async fn only_admins_change_services_and_keys() {
    let t = setup().await;
    t.service(json!({})).await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    for path in ["/gateway/new", "/gateway/1", "/gateway/keys", "/api/gateway-keys"] { assert_eq!(t.s.page(&editor, path).await.0, 403, "{path}"); }
}

#[tokio::test]
async fn assistants_find_services_as_tools() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    assert_eq!(t.agent(&key, "tools/list", json!({})).await["tools"][0]["name"], "weather");
}

#[tokio::test]
async fn assistants_can_use_a_service() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    let answer = t.agent(&key, "tools/call", json!({ "name": "weather", "arguments": { "path": "x", "query": { "city": "Köln" } } })).await;
    assert_eq!(answer["content"][0]["text"], "Status 200\n{\"sun\":true}");
    assert_eq!(t.last().1, "/v1/x?city=K%C3%B6ln");
}

#[tokio::test]
async fn assistants_read_what_went_wrong() {
    let t = setup().await;
    let key = t.ready(json!({ "only_reads": true }), json!({})).await;
    assert_eq!(t.agent(&key, "tools/call", json!({ "name": "weather", "arguments": { "path": "x", "method": "POST" } })).await["isError"], true);
}

#[tokio::test]
async fn assistants_agree_on_a_version() {
    let t = setup().await;
    let key = t.key(json!({})).await;
    assert_eq!(t.agent(&key, "initialize", json!({ "protocolVersion": "2025-06-18" })).await["protocolVersion"], "2025-06-18");
}

#[tokio::test]
async fn a_key_is_made_on_the_page() {
    let t = setup().await;
    t.service(json!({})).await;
    let page = t.s.request(&t.admin, Method::POST, "/gateway/keys/new").header("content-type", "application/x-www-form-urlencoded").body("name=Bot&service=1&on=on").send().await.unwrap().text().await.unwrap();
    let key = page.split("class=\"copy\">").nth(1).unwrap().split('<').next().unwrap();
    assert_eq!(t.get(key, "/use/weather").await, 200);
}

#[tokio::test]
async fn a_service_can_be_tried_on_its_page() {
    let t = setup().await;
    t.service(json!({})).await;
    let page = t.s.request(&t.admin, Method::POST, "/gateway/1/try").header("content-type", "application/x-www-form-urlencoded").body("path=x").send().await.unwrap().text().await.unwrap();
    assert!(page.contains("&quot;sun&quot;: true"));
}

#[tokio::test]
async fn old_calls_are_forgotten() {
    let t = setup().await;
    let key = t.ready(json!({}), json!({})).await;
    let old = Call { at: 1, key: 1, key_name: String::new(), service_name: String::new(), method: String::new(), path: String::new(), status: 200, ms: 0, bytes: 0, cost: 0, again: false, error: String::new() };
    t.s.app.db.write(|w| { let id = w.next_id(CALL_IDS)?; w.0.open_table(CALLS)?.insert(id, serde_json::to_vec(&old)?.as_slice())?; Ok(()) }).unwrap();
    t.get(&key, "/use/weather").await;
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.s.app.db.read(|r| last_calls(r, 10)).unwrap().len(), 1);
}

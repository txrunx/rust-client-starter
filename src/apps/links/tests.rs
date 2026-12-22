use crate::tests::{server, server_with, Server};
use reqwest::Method;
use serde_json::{json, Value};

const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile/15E148";
const COMPUTER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/140";

async fn add(s: &Server, cookie: &str, body: Value) -> (u16, Value) {
    let (status, answer, _) = s.call(cookie, Method::POST, "/api/links", body).await;
    (status, answer)
}

/// Visits a short link and returns the status and where it leads.
async fn visit(s: &Server, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut request = s.request("", Method::GET, path);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let answer = request.send().await.unwrap();
    let to = answer.headers().get("location").map_or("", |v| v.to_str().unwrap()).to_owned();
    (answer.status().as_u16(), to)
}

async fn stats(s: &Server, cookie: &str, id: u64) -> Value {
    s.call(cookie, Method::GET, &format!("/api/links/{id}"), Value::Null).await.1["stats"].clone()
}

#[tokio::test]
async fn a_link_leads_on_and_counts_people() {
    let s = server().await;
    let admin = s.setup().await;
    let (status, link) = add(&s, &admin, json!({ "url": "https://example.com/menü?a=1", "code": "Menu" })).await;
    assert_eq!((status, &link["code"]), (200, &json!("menu")));
    let to = "https://example.com/men%C3%BC?a=1".to_owned();
    assert_eq!(visit(&s, "/go/menu", &[("user-agent", COMPUTER), ("referer", "https://www.news.example/story")]).await, (302, to.clone()));
    assert_eq!(visit(&s, "/go/MENU?qr", &[("user-agent", PHONE)]).await, (302, to));
    let stats = stats(&s, &admin, 1).await;
    assert_eq!((&stats["total"], &stats["recent"], &stats["scans"]), (&json!(2), &json!(2), &json!(1)));
    assert_eq!(stats["from"], json!([["", 1], ["news.example", 1]]));
    assert_eq!(stats["devices"], json!([["Computer", 1], ["Phone", 1]]));
    assert_eq!(stats["days"].as_array().unwrap().len(), 30);
    assert_eq!(stats["days"][29][1], 2, "today is last");
}

#[tokio::test]
async fn programs_and_early_loading_are_not_counted() {
    let s = server().await;
    let admin = s.setup().await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "a" })).await;
    for headers in [&[][..], &[("user-agent", "Googlebot/2.1")], &[("user-agent", "WhatsApp/2.24 A")], &[("user-agent", COMPUTER), ("sec-purpose", "prefetch;prerender")]] {
        assert_eq!(visit(&s, "/go/a", headers).await.0, 302);
    }
    s.request("", Method::HEAD, "/go/a").header("user-agent", COMPUTER).send().await.unwrap();
    assert_eq!(stats(&s, &admin, 1).await["total"], 0);
}

#[tokio::test]
async fn paused_ended_and_unknown_links_say_so() {
    let s = server().await;
    let admin = s.setup().await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "old", "until": "2020-01-31" })).await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "off", "active": false })).await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "later", "until": "2999-01-31" })).await;
    for (path, expected) in [("/go/old", 404), ("/go/off", 404), ("/go/nope", 404), ("/go/later", 302)] {
        assert_eq!(visit(&s, path, &[]).await.0, expected, "{path}");
    }
    assert!(s.page("", "/go/nope").await.1.contains("isn&#39;t active") || s.page("", "/go/nope").await.1.contains("isn't active"));
}

#[tokio::test]
async fn names_are_checked_and_unique() {
    let s = server().await;
    let admin = s.setup().await;
    let link = |code: &str, url: &str| json!({ "url": url, "code": code });
    assert_eq!(add(&s, &admin, link("shop", "https://example.com")).await.0, 200);
    assert_eq!(add(&s, &admin, link("SHOP", "https://example.com")).await.0, 409);
    for (code, url) in [("a b", "https://example.com"), ("é", "https://example.com"), ("a/b", "https://example.com"),
        ("x", "javascript:alert(1)"), ("x", "example.com"), ("x", &format!("{}/go/shop", s.url))] {
        assert_eq!(add(&s, &admin, link(code, url)).await.0, 422, "{code} {url}");
    }
    let (_, made) = add(&s, &admin, json!({ "url": "https://example.com" })).await;
    assert_eq!(made["code"].as_str().unwrap().len(), 6);
}

#[tokio::test]
async fn a_changed_address_works_at_once_and_keeps_the_name() {
    let s = server().await;
    let admin = s.setup().await;
    add(&s, &admin, json!({ "url": "https://example.com/1", "code": "a" })).await;
    let change = json!({ "url": "https://example.com/2", "code": "b" });
    assert_eq!(s.call(&admin, Method::PUT, "/api/links/1", change).await.1["code"], "a");
    assert_eq!(visit(&s, "/go/a", &[]).await.1, "https://example.com/2");
}

#[tokio::test]
async fn a_deleted_link_takes_its_clicks_along() {
    let s = server().await;
    let admin = s.setup().await;
    for code in ["a", "b"] {
        add(&s, &admin, json!({ "url": "https://example.com", "code": code })).await;
        visit(&s, &format!("/go/{code}"), &[("user-agent", PHONE)]).await;
    }
    // The clicks on "a" are still waiting to be saved here.
    assert_eq!(s.call(&admin, Method::DELETE, "/api/links/1", Value::Null).await.0, 200);
    assert_eq!(visit(&s, "/go/a", &[]).await.0, 404);
    assert_eq!(stats(&s, &admin, 2).await["total"], 1);
    let rows = s.app.db.read(|r| Ok(redb::ReadableTable::iter(&r.0.open_table(super::CLICKS)?)?.filter(|row| row.as_ref().unwrap().0.value().0 == 1).count())).unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn made_up_sources_cannot_fill_the_database() {
    let s = server().await;
    let admin = s.setup().await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "a" })).await;
    let today = crate::date::Date::today(&s.app.config);
    for i in 0..300 {
        s.app.apps.links.count(1, today, format!("site{i}.example"), "Phone", false);
    }
    let stats = stats(&s, &admin, 1).await;
    assert_eq!((&stats["total"], stats["from"].as_array().unwrap().len()), (&json!(300), super::MOST_SOURCES + 1));
}

#[tokio::test]
async fn viewers_look_but_only_editors_change() {
    let s = server().await;
    let admin = s.setup().await;
    add(&s, &admin, json!({ "url": "https://example.com", "code": "a" })).await;
    let viewer = s.add_user(&admin, "viewer").await;
    assert_eq!(s.page(&viewer, "/links/1").await.0, 200);
    assert_eq!(add(&s, &viewer, json!({ "url": "https://example.com" })).await.0, 403);
    assert_eq!(s.send_form(&viewer, "/links/1/pause", "").await.0, 403);
    for path in ["/links", "/links/1/qr.png", "/links/export.csv"] {
        assert_eq!(s.request("", Method::GET, path).send().await.unwrap().status(), 303, "{path}");
    }
}

#[tokio::test]
async fn the_pages_work_from_first_link_to_qr_code() {
    let s = server_with("[server]\nsite = \"https://go.test\"").await;
    let admin = s.setup().await;
    assert!(s.page(&admin, "/links").await.1.contains("No links yet"));
    let (status, _) = s.send_form(&admin, "/links/new", "url=nope&name=Menu&code=menu&until=").await;
    assert_eq!(status, 422);
    let (status, _) = s.send_form(&admin, "/links/new", "url=https%3A%2F%2Fexample.com&name=Menu&code=menu&until=").await;
    assert_eq!(status, 303);
    visit(&s, "/go/menu?qr", &[("user-agent", PHONE)]).await;
    let page = s.page(&admin, "/links/1").await.1;
    assert!(page.contains("https://go.test/go/menu") && page.contains("1 click") && page.contains("Clicks per day"));
    let svg = s.request(&admin, Method::GET, "/links/1/qr.svg").send().await.unwrap();
    assert_eq!(svg.headers()["content-type"], "image/svg+xml");
    let png = s.request(&admin, Method::GET, "/links/1/qr.png").send().await.unwrap().bytes().await.unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    assert!(s.page(&admin, "/links/export.csv").await.1.contains("\"Menu\",\"https://go.test/go/menu\",\"https://example.com\",,yes,1"));
}

#[tokio::test]
async fn the_app_can_be_switched_off() {
    let s = server_with("[apps]\nlinks = false").await;
    assert_eq!(visit(&s, "/go/a", &[]).await.0, 404);
}

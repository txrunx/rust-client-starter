use super::*;
use crate::tests::{listen, server, server_with, Server};
use axum::response::IntoResponse;
use reqwest::Method;

type Asked = Arc<Mutex<Vec<String>>>;

/// A website with these pages. Everything else is not found.
async fn website(pages: &[(&'static str, &str)]) -> (String, Asked) {
    let pages: Vec<(&'static str, String)> = pages.iter().map(|p| (p.0, p.1.to_owned())).collect();
    let asked: Asked = Default::default();
    let kept = asked.clone();
    let answer = move |uri: axum::http::Uri| async move {
        kept.lock().unwrap().push(uri.to_string());
        let page = pages.iter().find(|p| p.0 == uri.to_string());
        let kind = if uri.path().ends_with(".txt") { "text/plain" } else { "text/html" };
        page.map_or(StatusCode::NOT_FOUND.into_response(), |p| if let Some(to) = p.1.strip_prefix("-> ") { axum::response::Redirect::to(to).into_response() } else { ([("content-type", kind)], p.1.clone()).into_response() })
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), asked)
}

struct Setup { s: Server, cookie: String }

async fn setup() -> Setup {
    let s = server_with("[webtext]\nallow_private_addresses = true\npause_ms = 0").await;
    let cookie = s.setup().await;
    Setup { s, cookie }
}

impl Setup {
    async fn done(&self, id: u64) -> Value {
        for _ in 0..500 {
            let (_, site, _) = self.s.call(&self.cookie, Method::GET, &format!("/api/webtext/{id}"), Value::Null).await;
            if site["state"]["is_running"] == false && (site["state"]["finished"] != 0 || site["state"]["error"] != "") { return site["state"].clone() }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("reading didn't end");
    }

    async fn read(&self, settings: Value) -> Value {
        let (status, site, _) = self.s.call(&self.cookie, Method::POST, "/api/webtext", settings).await;
        assert_eq!(status, 200, "{site}");
        self.done(site["id"].as_u64().unwrap()).await
    }

    async fn pages(&self) -> Vec<Value> {
        self.s.call(&self.cookie, Method::GET, "/api/webtext/1/pages", Value::Null).await.1.as_array().unwrap().clone()
    }

    async fn paths(&self, base: &str) -> Vec<String> {
        self.pages().await.iter().map(|p| p["url"].as_str().unwrap().replace(base, "")).collect()
    }
}

const SHOP: &str = r#"<title>Shop</title><div class="card"><h3>Red shoe</h3><a href="/red">More</a></div><div class="card"><h3>Blue shoe</h3><a href="/blue">More</a></div>
    <div class="card"><h3>Green shoe</h3><a href="javascript:x()">More</a></div>"#;

#[tokio::test]
async fn one_page_becomes_text() {
    let (url, _) = website(&[("/", "<title>Hi</title><nav>Menu</nav><h1>Hello</h1><p>World</p>")]).await;
    let t = setup().await;
    t.read(json!({ "url": url })).await;
    assert_eq!(t.pages().await[0]["text"], "# Hello\n\nWorld\n");
}

#[tokio::test]
async fn links_are_followed_on_the_same_website_only() {
    let (other, asked) = website(&[("/", "Other")]).await;
    let (url, _) = website(&[("/", &format!("<a href='/a'>A</a><a href='{other}/'>Other</a>")), ("/a", "<a href='/'>Back</a> A")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert_eq!((t.paths(&url).await, asked.lock().unwrap().len()), (vec!["/".to_owned(), "/a".to_owned()], 0));
}

#[tokio::test]
async fn a_single_page_stays_single() {
    let (url, _) = website(&[("/", "<a href='/a'>A</a>"), ("/a", "A")]).await;
    let t = setup().await;
    t.read(json!({ "url": url })).await;
    assert_eq!(t.pages().await.len(), 1);
}

#[tokio::test]
async fn the_same_page_is_read_once() {
    let (url, _) = website(&[("/", "<a href='/a#top'>A</a><a href='/a?utm_source=x'>A</a>"), ("/a", "A")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert_eq!(t.paths(&url).await, ["/", "/a"]);
}

#[tokio::test]
async fn the_same_text_is_kept_once() {
    let (url, _) = website(&[("/", "<a href='/index.html'>Start</a>"), ("/index.html", "<a href='/index.html'>Start</a>")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert_eq!(t.paths(&url).await, ["/"]);
}

#[tokio::test]
async fn the_number_of_pages_is_limited() {
    let (url, _) = website(&[("/", "<a href='/a'>A</a><a href='/b'>B</a>"), ("/a", "A"), ("/b", "B")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true, "most_pages": 2 })).await;
    assert_eq!(t.pages().await.len(), 2);
}

#[tokio::test]
async fn only_wanted_addresses_are_kept() {
    let (url, _) = website(&[("/", "<a href='/shop/a'>A</a><a href='/blog'>B</a>"), ("/shop/a", "A"), ("/blog", "B")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true, "only": "/shop/" })).await;
    assert_eq!(t.paths(&url).await, ["/shop/a"]);
}

#[tokio::test]
async fn unwanted_addresses_are_left_out() {
    let (url, _) = website(&[("/", "<a href='/a'>A</a><a href='/login'>B</a>"), ("/a", "A"), ("/login", "B")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true, "skip": "/login" })).await;
    assert_eq!(t.paths(&url).await, ["/", "/a"]);
}

#[tokio::test]
async fn pages_from_the_sitemap_are_read() {
    let (url, asked) = website(&[("/", "Start"), ("/hidden", "H"), ("/sitemap.xml", "<urlset><url><loc>/hidden</loc></url></urlset>")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert!(asked.lock().unwrap().contains(&"/hidden".to_owned()));
}

#[tokio::test]
async fn forbidden_pages_are_not_asked_for() {
    let (url, asked) = website(&[("/robots.txt", "User-agent: *\nDisallow: /a"), ("/", "<a href='/a'>A</a>"), ("/a", "A")]).await;
    setup().await.read(json!({ "url": url, "whole": true })).await;
    assert!(!asked.lock().unwrap().contains(&"/a".to_owned()));
}

#[tokio::test]
async fn a_forbidden_start_is_explained() {
    let (url, _) = website(&[("/robots.txt", "User-agent: *\nDisallow: /"), ("/", "A")]).await;
    assert!(setup().await.read(json!({ "url": url })).await["error"].as_str().unwrap().contains("doesn't allow"));
}

#[tokio::test]
async fn a_broken_link_is_listed_as_a_problem() {
    let (url, _) = website(&[("/", "<a href='/gone'>A</a>")]).await;
    assert_eq!(setup().await.read(json!({ "url": url, "whole": true })).await["problems"][0][1], "The website answered 404");
}

#[tokio::test]
async fn a_page_that_leads_to_another_website_is_not_kept() {
    let (other, _) = website(&[("/", "Other")]).await;
    let (url, _) = website(&[("/", "<a href='/out'>A</a>"), ("/out", &format!("-> {other}/"))]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert_eq!(t.paths(&url).await, ["/"]);
}

#[tokio::test]
async fn private_addresses_are_refused() {
    let s = server().await;
    let cookie = s.setup().await;
    let state = Setup { s, cookie }.read(json!({ "url": "http://127.0.0.1:9/" })).await;
    assert!(state["error"].as_str().unwrap().contains("Private network"));
}

#[tokio::test]
async fn old_pages_stay_when_reading_again_fails() {
    let s = server_with("[webtext]\nallow_private_addresses = true\npause_ms = 0").await;
    let cookie = s.setup().await;
    let t = Setup { s, cookie };
    let (url, _) = website(&[("/", "A")]).await;
    t.read(json!({ "url": url })).await;
    let site = change(&t.s.app, 1, SiteSettings { url: "http://127.0.0.1:9/".into(), ..load(&t.s.app, 1).unwrap().0.settings }).unwrap();
    begin(&t.s.app, site);
    for _ in 0..500 { if !load(&t.s.app, 1).unwrap().1.error.is_empty() { break } tokio::time::sleep(Duration::from_millis(10)).await; }
    assert_eq!(t.pages().await.len(), 1);
}

#[tokio::test]
async fn an_unfinished_reading_is_marked_after_a_restart() {
    let t = setup().await;
    create(&t.s.app, serde_json::from_value(json!({ "url": "https://a.example" })).unwrap()).unwrap();
    t.s.app.db.write(|w| w.put(STATES, 1, &SiteState { is_running: true, ..Default::default() })).unwrap();
    after_restart(&t.s.app).unwrap();
    assert!(!load(&t.s.app, 1).unwrap().1.is_running);
}

#[tokio::test]
async fn a_website_is_read_again_when_it_is_time() {
    let (url, _) = website(&[("/", "A")]).await;
    let t = setup().await;
    create(&t.s.app, serde_json::from_value(json!({ "url": url, "every_hours": 6 })).unwrap()).unwrap();
    start_due(&t.s.app).unwrap();
    assert_eq!(t.done(1).await["pages"], 1);
}

#[tokio::test]
async fn an_address_without_https_is_completed() {
    let t = setup().await;
    assert_eq!(create(&t.s.app, serde_json::from_value(json!({ "url": "a.example" })).unwrap()).unwrap().settings.url, "https://a.example");
}

// ---- Tables ----

fn table() -> Value {
    json!({ "rows": ".card", "fields": [{ "name": "Name", "part": "h3", "take": "text" }, { "name": "Link", "part": "a", "take": "link" }] })
}

async fn with_table() -> (Setup, String) {
    let (url, _) = website(&[("/", SHOP)]).await;
    let t = setup().await;
    let mut settings = table();
    settings["url"] = json!(url);
    t.read(settings).await;
    (t, url)
}

#[tokio::test]
async fn repeated_parts_become_rows() {
    let (t, url) = with_table().await;
    assert_eq!(t.pages().await[0]["rows"][1], json!(["Blue shoe", format!("{url}/blue")]));
}

#[tokio::test]
async fn links_to_scripts_are_not_kept() {
    assert_eq!(with_table().await.0.pages().await[0]["rows"][2], json!(["Green shoe", ""]));
}

#[tokio::test]
async fn the_table_can_be_downloaded() {
    let (t, _) = with_table().await;
    assert!(t.s.page(&t.cookie, "/webtext/1/csv").await.1.contains("\"Red shoe\""));
}

#[tokio::test]
async fn rows_that_are_the_same_appear_once() {
    let (url, _) = website(&[("/", "<div class='card'><h3>Red</h3></div><a href='/b'>B</a>"), ("/b", "Page B <div class='card'><h3>Red</h3></div>")]).await;
    let t = setup().await;
    let mut settings = table();
    (settings["url"], settings["whole"]) = (json!(url), json!(true));
    t.read(settings).await;
    assert_eq!(t.s.page(&t.cookie, "/webtext/1/csv").await.1.matches("\"Red\"").count(), 1);
}

#[tokio::test]
async fn a_broken_selector_is_refused() {
    let t = setup().await;
    assert_eq!(t.s.call(&t.cookie, Method::POST, "/api/webtext", json!({ "url": "https://a.example", "rows": "..x" })).await.0, 422);
}

#[tokio::test]
async fn repeated_parts_are_suggested() {
    let (url, _) = website(&[("/", SHOP)]).await;
    let t = setup().await;
    t.read(json!({ "url": url })).await;
    assert!(t.s.page(&t.cookie, "/webtext/1/table").await.1.contains("rows=div.card"));
}

#[tokio::test]
async fn chosen_columns_are_saved() {
    let (url, _) = website(&[("/", SHOP)]).await;
    let t = setup().await;
    t.read(json!({ "url": url })).await;
    t.s.send_form(&t.cookie, "/webtext/1/table", "rows=div.card&pick=Title+%3D+h3&pick=Link+%3D+a+%40link").await;
    assert_eq!(load(&t.s.app, 1).unwrap().0.settings.fields.len(), 2);
}

// ---- Files and pages ----

#[tokio::test]
async fn all_text_is_one_file() {
    let (url, _) = website(&[("/", "<title>A</title><a href='/b'>B</a>"), ("/b", "<title>Second</title>B")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    assert!(t.s.page(&t.cookie, "/webtext/1/text").await.1.contains("# Second"));
}

#[tokio::test]
async fn the_zip_has_a_file_per_page() {
    let (url, _) = website(&[("/", "<a href='/b/c'>B</a>"), ("/b/c", "B")]).await;
    let t = setup().await;
    t.read(json!({ "url": url, "whole": true })).await;
    let bytes = t.s.request(&t.cookie, Method::GET, "/webtext/1/zip").send().await.unwrap().bytes().await.unwrap();
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(zip.file_names().map(|n| n.unwrap().into_owned()).collect::<Vec<_>>(), ["0001-start.md", "0002-b-c.md"]);
}

#[tokio::test]
async fn every_page_opens() {
    let (t, _) = with_table().await;
    for path in ["/webtext", "/webtext/new", "/webtext/1", "/webtext/1/edit", "/webtext/1/table", "/webtext/1/table?rows=div.card", "/webtext/1/pages/1", "/webtext/1/delete", "/webtext/key"] {
        assert_eq!(t.s.page(&t.cookie, path).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn text_of_a_website_is_shown_as_text() {
    let (url, _) = website(&[("/", "<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>")]).await;
    let t = setup().await;
    t.read(json!({ "url": url })).await;
    assert!(!t.s.page(&t.cookie, "/webtext/1/pages/1").await.1.contains("<script>"));
}

#[tokio::test]
async fn editing_keeps_the_table() {
    let (t, _) = with_table().await;
    t.s.send_form(&t.cookie, "/webtext/1/edit", "url=https%3A%2F%2Fa.example&most_pages=5&every_hours=0").await;
    assert_eq!(load(&t.s.app, 1).unwrap().0.settings.rows, ".card");
}

#[tokio::test]
async fn deleting_removes_the_text_too() {
    let (t, _) = with_table().await;
    t.s.call(&t.cookie, Method::DELETE, "/api/webtext/1", Value::Null).await;
    assert_eq!(t.s.app.db.read(|r| Ok(r.0.open_table(PAGES)?.iter()?.count())).unwrap(), 0);
}

#[tokio::test]
async fn viewers_can_not_start_reading() {
    let t = setup().await;
    let viewer = t.s.add_user(&t.cookie, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::POST, "/api/webtext", json!({ "url": "https://a.example" })).await.0, 403);
}

// ---- Other programs ----

#[tokio::test]
async fn a_program_with_the_key_gets_text() {
    let (url, _) = website(&[("/", "<h1>Hello</h1>")]).await;
    let t = setup().await;
    let key = new_key(&t.s.app).unwrap();
    let answer: Value = t.s.request("", Method::GET, &format!("/api/read?url={url}/")).header("authorization", format!("Bearer {key}")).send().await.unwrap().json().await.unwrap();
    assert_eq!(answer["text"], "# Hello\n");
}

#[tokio::test]
async fn without_a_key_nothing_is_read() {
    let t = setup().await;
    assert_eq!(t.s.request("", Method::GET, "/api/read?url=https://a.example").send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn a_new_key_replaces_the_old_one() {
    let t = setup().await;
    let old = new_key(&t.s.app).unwrap();
    new_key(&t.s.app).unwrap();
    assert_eq!(t.s.request("", Method::GET, "/api/read?url=https://a.example").header("authorization", format!("Bearer {old}")).send().await.unwrap().status(), 401);
}

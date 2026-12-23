use super::*;
use crate::tests::{listen, server_with, Server};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reqwest::Method;
use std::sync::Mutex;

/// Part of an address -> answer. Others answer 404. It remembers what it was asked.
#[derive(Clone, Default)]
struct Net { pages: Arc<Mutex<Vec<(&'static str, String)>>>, heard: Arc<Mutex<Vec<String>>> }

impl Net {
    fn set(&self, part: &'static str, body: impl ToString) {
        let mut pages = self.pages.lock().unwrap();
        pages.retain(|p| p.0 != part);
        pages.push((part, body.to_string()));
    }
}

async fn net() -> (Net, String) {
    let net = Net::default();
    let shown = net.clone();
    let answer = move |uri: Uri, body: String| async move {
        shown.heard.lock().unwrap().push(format!("{uri} {body}"));
        let found = shown.pages.lock().unwrap().iter().find(|p| uri.path().contains(p.0)).map(|p| p.1.clone());
        let answer: Response = match found {
            None => StatusCode::NOT_FOUND.into_response(),
            Some(busy) if busy == "busy" => StatusCode::TOO_MANY_REQUESTS.into_response(),
            Some(text) => ([("content-type", if text.starts_with('<') { "text/html" } else if text.starts_with("User-agent") { "text/plain" } else { "application/json" })], text).into_response(),
        };
        answer
    };
    let url = format!("http://{}", listen(Router::new().fallback(answer)).await);
    (net, url)
}

struct Setup { s: Server, admin: String, net: Net, url: String }

async fn setup() -> Setup {
    let (net, url) = net().await;
    let s = server_with(&format!("[topics]\nallow_private_addresses = true\npretend = \"{url}\"\n[ai]\nbase_url = \"{url}\"")).await;
    let admin = s.setup().await;
    Setup { s, admin, net, url }
}

fn skeet(id: &str, text: &str, days_ago: u64) -> Value {
    json!({ "uri": format!("at://did:x/app.bsky.feed.post/{id}"), "author": { "handle": "ann.example" }, "record": { "text": text, "createdAt": places::stamp(now_ms() - days_ago * DAY - 1000) }, "likeCount": 2, "replyCount": 1 })
}

fn skeets(all: &[Value]) -> Value { json!({ "posts": all }) }

impl Setup {
    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.s.call(&self.admin, method, path, body).await;
        (status, body)
    }

    async fn make(&self, more: Value) -> (u16, Value) {
        let mut settings = json!({ "name": "", "words": "bike repair", "places": ["bluesky"] });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call(Method::POST, "/api/topics", settings).await
    }

    /// Waits until nothing is going on.
    async fn done(&self) -> Value {
        for _ in 0..200 {
            let topic = self.call(Method::GET, "/api/topics/1", Value::Null).await.1;
            if topic["state"]["checked"] != 0 && topic["state"]["is_running"] == false && topic["state"]["is_summing"] == false { return topic }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it never ended");
    }

    async fn topic(&self, more: Value) -> Value {
        assert_eq!(self.make(more).await.0, 200);
        self.done().await
    }

    async fn again(&self, what: &str) -> Value {
        self.call(Method::POST, &format!("/api/topics/1/{what}"), Value::Null).await;
        self.done().await
    }

    async fn tool(&self, name: &str, input: Value) -> Value {
        let key = door::new_key(&self.s.app).unwrap();
        let asked = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": input } });
        let answer = self.s.request("", Method::POST, "/topics/mcp").header("authorization", format!("Bearer {key}")).json(&asked).send().await.unwrap();
        answer.json::<Value>().await.unwrap()["result"].take()
    }

    async fn read(&self, address: &str) -> String {
        self.tool("read_page", json!({ "address": address })).await["content"][0]["text"].as_str().unwrap().to_owned()
    }
}

fn first(topic: &Value) -> &Value { &topic["posts"][0]["found"] }

#[tokio::test]
async fn posts_get_an_address_people_can_open() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a1", "Any bike repair shop?", 1)]));
    assert_eq!(first(&t.topic(json!({})).await)["url"], "https://bsky.app/profile/ann.example/post/a1");
}

#[tokio::test]
async fn posts_without_all_words_are_left_out() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "My bike", 1), skeet("b", "Repair my bike", 1)]));
    assert_eq!(t.topic(json!({})).await["posts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn unwanted_words_leave_posts_out() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "Bike repair job in Leeds", 1)]));
    assert_eq!(t.topic(json!({ "without": "job" })).await["posts"], json!([]));
}

#[tokio::test]
async fn old_posts_are_left_out() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair", 31)]));
    assert_eq!(t.topic(json!({})).await["posts"], json!([]));
}

#[tokio::test]
async fn hashtags_have_no_spaces() {
    let t = setup().await;
    t.net.set("timelines/tag/bikerepair", json!([{ "url": "https://m.example/1", "content": "<p>Done!</p>", "account": { "acct": "bo" }, "created_at": places::stamp(now_ms()) }]));
    assert_eq!(first(&t.topic(json!({ "places": ["mastodon"] })).await)["text"], "Done!");
}

#[tokio::test]
async fn discussions_of_lemmy_are_found() {
    let t = setup().await;
    t.net.set("/api/v3/search", json!({ "posts": [{ "post": { "name": "Bike repair?", "ap_id": "https://l.example/post/1", "published": places::stamp(now_ms()) }, "creator": { "name": "bo" }, "counts": { "score": 3, "comments": 7 } }] }));
    assert_eq!(first(&t.topic(json!({ "places": ["lemmy"] })).await)["answers"], 7);
}

#[tokio::test]
async fn each_stack_exchange_site_is_asked() {
    let t = setup().await;
    t.topic(json!({ "places": ["stack"], "stack": "diy bicycles.stackexchange.com" })).await;
    let heard = t.net.heard.lock().unwrap().join("\n");
    assert!(heard.contains("site=diy&") && heard.contains("site=bicycles&"));
}

#[tokio::test]
async fn comments_of_hacker_news_are_found() {
    let t = setup().await;
    t.net.set("search_by_date", json!({ "hits": [{ "objectID": "5", "story_title": "Tools", "comment_text": "Good for <b>bike</b> repair", "author": "bo", "created_at_i": now_ms() / 1000 }] }));
    assert_eq!(first(&t.topic(json!({ "places": ["hackernews"] })).await)["text"], "Good for bike repair");
}

#[tokio::test]
async fn questions_on_github_are_found() {
    let t = setup().await;
    t.net.set("search/issues", json!({ "items": [{ "html_url": "https://github.com/a/b/issues/1", "title": "Bike repair", "body": null, "user": { "login": "bo" }, "created_at": places::stamp(now_ms()), "comments": 2 }] }));
    assert_eq!(first(&t.topic(json!({ "places": ["github"] })).await)["author"], "bo");
}

#[tokio::test]
async fn programs_on_github_are_skipped() {
    let t = setup().await;
    t.net.set("search/issues", json!({ "items": [{ "html_url": "https://github.com/a/b/issues/1", "title": "Bike repair", "user": { "login": "x[bot]", "type": "Bot" }, "created_at": places::stamp(now_ms()) }] }));
    assert_eq!(t.topic(json!({ "places": ["github"] })).await["posts"], json!([]));
}

#[tokio::test]
async fn feeds_are_searched_for_the_words() {
    let t = setup().await;
    t.net.set("/news", "<rss><channel><item><title>Bike repair day</title><link>https://n.example/1</link></item><item><title>Weather</title><link>https://n.example/2</link></item></channel></rss>");
    let topic = t.topic(json!({ "places": ["feeds"], "feeds": format!("{}/news", t.url) })).await;
    assert_eq!(topic["posts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_busy_place_is_named() {
    let t = setup().await;
    t.net.set("searchPosts", "busy");
    assert_eq!(t.topic(json!({})).await["state"]["problems"], json!([["Bluesky", "It asks for a break. The next round tries again"]]));
}

#[tokio::test]
async fn one_broken_place_does_not_stop_the_others() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair", 1)]));
    assert_eq!(t.topic(json!({ "places": ["bluesky", "lemmy"] })).await["posts"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn marks_stay_when_a_post_is_found_again() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair", 1)]));
    let key = t.topic(json!({})).await["posts"][0]["key"].as_str().unwrap().to_owned();
    mark(&t.s.app, 1, Some(&key), Mark::Kept).unwrap();
    assert_eq!(t.again("look").await["posts"][0]["mark"], "kept");
}

#[tokio::test]
async fn all_new_posts_can_be_seen_at_once() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair", 1)]));
    t.topic(json!({})).await;
    t.s.send_form(&t.admin, "/topics/1/mark", "mark=seen").await;
    assert_eq!(t.done().await["posts"][0]["mark"], "seen");
}

#[tokio::test]
async fn a_topic_needs_a_place() {
    let t = setup().await;
    assert_eq!(t.make(json!({ "places": [] })).await.1["error"], "Choose at least one place");
}

#[tokio::test]
async fn a_refused_form_keeps_the_ticked_places() {
    let t = setup().await;
    let answer = t.s.request(&t.admin, Method::POST, "/topics/new").header("content-type", "application/x-www-form-urlencoded").body("words=&lemmy=on&every_hours=24").send().await.unwrap();
    assert!(answer.text().await.unwrap().contains("name=\"lemmy\" checked"));
}

#[tokio::test]
async fn text_of_strangers_is_never_run() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair <script>x()</script>", 1)]));
    t.topic(json!({})).await;
    assert!(!t.s.page(&t.admin, "/topics/1").await.1.contains("<script>"));
}

#[tokio::test]
async fn only_questions_can_be_shown() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "Who does bike repair?", 1), skeet("b", "I love bike repair", 1)]));
    t.topic(json!({})).await;
    let page = t.s.page(&t.admin, "/topics/1?questions=on").await.1;
    assert!(page.contains("Who does") && !page.contains("I love"));
}

#[tokio::test]
async fn viewers_cannot_search() {
    let t = setup().await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.page(&viewer, "/topics/search").await.0, 403);
}

#[tokio::test]
async fn deleting_a_topic_deletes_its_posts() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "bike repair", 1)]));
    t.topic(json!({})).await;
    t.call(Method::DELETE, "/api/topics/1", Value::Null).await;
    assert!(t.s.app.db.read(|r| posts(r, 1)).unwrap().is_empty());
}

// ---- Summary ----

fn says(answer: Value) -> Value {
    json!({ "id": "m", "type": "message", "role": "assistant", "model": "test", "content": [{ "type": "text", "text": answer.to_string() }], "stop_reason": "end_turn", "stop_sequence": null, "usage": { "input_tokens": 1000, "output_tokens": 100 } })
}

async fn summed(answer: Value) -> (Setup, Value) {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "Who does bike repair?", 1)]));
    t.net.set("/v1/messages", says(answer));
    t.topic(json!({})).await;
    let topic = t.again("sum").await;
    (t, topic["summary"].clone())
}

#[tokio::test]
async fn a_summary_links_to_its_posts() {
    let summary = summed(json!({ "overview": "o", "themes": [], "questions": [{ "question": "Who?", "posts": [1] }] })).await.1;
    assert_eq!(summary["questions"][0]["posts"], json!([["bluesky", "https://bsky.app/profile/ann.example/post/a"]]));
}

#[tokio::test]
async fn points_without_a_real_post_are_left_out() {
    let summary = summed(json!({ "overview": "o", "themes": [{ "title": "Made up", "text": "x", "posts": [7] }], "questions": [] })).await.1;
    assert_eq!(summary["themes"], json!([]));
}

#[tokio::test]
async fn a_failed_summary_keeps_the_last_one() {
    let (t, _) = summed(json!({ "overview": "Good", "themes": [], "questions": [] })).await;
    t.net.set("/v1/messages", says(json!("nonsense")));
    let summary = t.again("sum").await["summary"].clone();
    assert_eq!((&summary["overview"], &summary["error"]), (&json!("Good"), &json!("The AI's answer can't be used. Try again")));
}

#[tokio::test]
async fn the_shared_page_shows_only_kept_posts() {
    let (t, _) = summed(json!({ "overview": "Good", "themes": [], "questions": [] })).await;
    let token = share(&t.s.app, 1, true).unwrap().unwrap();
    let page = t.s.page("", &format!("/pulse/{token}")).await.1;
    assert!(page.contains("Good") && !page.contains("Who does bike repair?"));
}

#[tokio::test]
async fn a_page_that_is_not_shared_any_more_is_gone() {
    let (t, _) = summed(json!({ "overview": "Good", "themes": [], "questions": [] })).await;
    let token = share(&t.s.app, 1, true).unwrap().unwrap();
    share(&t.s.app, 1, false).unwrap();
    assert_eq!(t.s.page("", &format!("/pulse/{token}")).await.0, 404);
}

// ---- Assistants ----

#[tokio::test]
async fn assistants_need_the_key() {
    let t = setup().await;
    let headers = HeaderMap::from_iter([("authorization".parse().unwrap(), "Bearer x".parse().unwrap())]);
    let answer = t.s.request("", Method::POST, "/topics/mcp").headers(headers).json(&json!({ "id": 1, "method": "ping" })).send().await.unwrap();
    assert_eq!(answer.status().as_u16(), 401);
}

#[tokio::test]
async fn assistants_can_search() {
    let t = setup().await;
    t.net.set("searchPosts", skeets(&[skeet("a", "Who does bike repair?", 1)]));
    let answer = t.tool("search_places", json!({ "words": "bike repair", "places": ["bluesky"] })).await;
    assert!(answer["content"][0]["text"].as_str().unwrap().contains("Who does bike repair?"));
}

#[tokio::test]
async fn assistants_hear_what_went_wrong() {
    let t = setup().await;
    assert_eq!(t.tool("topic_posts", json!({ "topic": 9 })).await["isError"], true);
}

#[tokio::test]
async fn discussions_come_with_their_answers() {
    let t = setup().await;
    t.net.set("/items/7", json!({ "title": "Tools", "text": null, "children": [{ "author": "bo", "text": "<p>Use oil</p>", "children": [{ "author": "cy", "text": "Yes", "children": [] }] }] }));
    assert!(t.read("https://news.ycombinator.com/item?id=7").await.ends_with("- bo: Use oil\n  - cy: Yes"));
}

#[tokio::test]
async fn questions_come_with_their_answers() {
    let t = setup().await;
    t.net.set("/questions/7/answers", json!({ "items": [{ "score": 4, "is_accepted": true, "body": "<p>Use oil</p>" }] }));
    t.net.set("/questions/7", json!({ "items": [{ "title": "Chain?", "body": "<p>It squeaks</p>" }] }));
    assert!(t.read("https://bicycles.stackexchange.com/questions/7/chain").await.contains("## Answer with 4 votes, accepted\n\nUse oil"));
}

#[tokio::test]
async fn projects_come_with_their_readme() {
    let t = setup().await;
    t.net.set("/repos/a/b/readme", "Read me");
    t.net.set("/repos/a/b", json!({ "description": "Tool", "stargazers_count": 5, "pushed_at": "2026" }));
    assert!(t.read("https://github.com/a/b").await.ends_with("Read me"));
}

#[tokio::test]
async fn threads_of_bluesky_come_with_their_answers() {
    let t = setup().await;
    t.net.set("getPostThread", json!({ "thread": { "post": { "record": { "text": "Hi" } }, "replies": [{ "post": { "author": { "handle": "bo" }, "record": { "text": "Hello" } } }] } }));
    assert!(t.read("https://bsky.app/profile/ann.example/post/a").await.ends_with("- bo: Hello"));
}

#[tokio::test]
async fn pages_are_read_as_text() {
    let t = setup().await;
    t.net.set("/shop", "<html><title>Shop</title><body><nav>Home</nav><p>Open today</p></body></html>");
    assert!(t.read(&format!("{}/shop", t.url)).await.ends_with("Open today"));
}

#[tokio::test]
async fn closed_pages_are_not_read() {
    let t = setup().await;
    t.net.set("/robots.txt", "User-agent: *\nDisallow: /shop");
    t.net.set("/shop", "<p>Secret</p>");
    assert!(t.read(&format!("{}/shop", t.url)).await.contains("robots.txt"));
}

#[tokio::test]
async fn private_addresses_are_refused() {
    let s = server_with("").await;
    let admin = s.setup().await;
    let t = Setup { s, admin, net: Net::default(), url: String::new() };
    assert_eq!(t.read("http://127.0.0.1:1/").await, "Private network addresses are not allowed");
}

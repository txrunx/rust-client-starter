use super::*;
use crate::tests::{listen, server_with, Server};
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use std::collections::HashMap;

/// Address -> page. Others answer 404.
type Pages = Arc<Mutex<HashMap<String, String>>>;

const GOOD: &str = "<html lang=en><head><title>Miller Bikes in Leeds</title><meta name=description content='Repairs'><meta name=viewport content='width=device-width'><script type='application/ld+json'>{}</script></head><body><h1>Bikes</h1>";

fn good(more: &str) -> String { format!("{GOOD}{more}<p>{}</p>", "word ".repeat(150)) }

async fn website(pages: &[(&str, String)]) -> (String, Pages) {
    let all: Pages = Arc::new(Mutex::new(pages.iter().map(|(a, b)| ((*a).to_owned(), b.clone())).collect()));
    let shown = all.clone();
    let answer = move |uri: Uri| async move {
        let found = shown.lock().unwrap().get(uri.path()).cloned();
        let answer: Response = match (uri.path(), found) {
            (_, None) => StatusCode::NOT_FOUND.into_response(),
            ("/robots.txt", Some(text)) => text.into_response(),
            (_, Some(page)) => match page.strip_prefix("to ") { Some(to) => axum::response::Redirect::permanent(to).into_response(), None => Html(page).into_response() },
        };
        answer
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), all)
}

struct Setup { s: Server, admin: String, pages: Pages, url: String }

async fn setup_with(pages: &[(&str, String)], ai: &str) -> Setup {
    let (url, pages) = website(pages).await;
    let s = server_with(&format!("[seo]\nallow_private_addresses = true\npause_ms = 0\n{ai}")).await;
    let admin = s.setup().await;
    Setup { s, admin, pages, url }
}

impl Setup {
    async fn make(&self, more: Value) -> (u16, Value) {
        let mut settings = json!({ "url": self.url, "name": "Miller Bikes" });
        settings.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (status, made, _) = self.s.call(&self.admin, Method::POST, "/api/seo", settings).await;
        (status, made)
    }

    /// Waits until the check is over.
    async fn done(&self) -> Value {
        for _ in 0..200 {
            let site = self.s.call(&self.admin, Method::GET, "/api/seo/1", Value::Null).await.1;
            if site["state"]["started"] != 0 && site["state"]["is_running"] == false { return site }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the check never ended");
    }

    async fn check(&self, more: Value) -> Value {
        assert_eq!(self.make(more).await.0, 200);
        self.done().await
    }

    async fn answers(&self) -> Value {
        for _ in 0..200 {
            let all = self.s.call(&self.admin, Method::GET, "/api/seo/1/answers", Value::Null).await.1;
            if all.as_array().is_some_and(|a| !a.is_empty()) { return all }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("no answer came");
    }

    async fn send_words(&self, text: &str) -> (u16, String) {
        let form = Form::new().part("file", Part::bytes(text.as_bytes().to_vec()).file_name("Queries.csv"));
        let answer = self.s.request(&self.admin, Method::POST, "/seo/1/words").multipart(form).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    }
}

fn kinds(site: &Value) -> Vec<&str> {
    site["report"]["problems"].as_array().unwrap().iter().map(|p| p["kind"].as_str().unwrap()).collect()
}

fn list(url: &str) -> String { format!("<urlset><url><loc>{url}</loc></url></urlset>") }

async fn setup(pages: &[(&str, String)]) -> Setup { setup_with(pages, "").await }

#[tokio::test]
async fn links_are_followed() {
    let t = setup(&[("/", good("<a href=/a>A</a>")), ("/a", good("<a href=/b>B</a>")), ("/b", good(""))]).await;
    assert_eq!(t.check(json!({})).await["report"]["pages"], 3);
}

#[tokio::test]
async fn the_limit_of_pages_counts() {
    let t = setup(&[("/", good("<a href=/a>A</a>")), ("/a", good(""))]).await;
    let site = t.check(json!({ "most_pages": 1 })).await;
    assert_eq!((&site["report"]["pages"], &site["report"]["whole"]["is_part"]), (&json!(1), &json!(true)));
}

#[tokio::test]
async fn broken_links_are_found() {
    let t = setup(&[("/", good("<a href=/gone>Gone</a>"))]).await;
    assert!(kinds(&t.check(json!({})).await).contains(&"broken"));
}

#[tokio::test]
async fn detours_are_found() {
    let t = setup(&[("/", good("<a href=/old>Old</a>")), ("/old", "to /new".into()), ("/new", good(""))]).await;
    assert!(kinds(&t.check(json!({})).await).contains(&"moved"));
}

#[tokio::test]
async fn a_slash_at_the_end_is_no_detour() {
    let t = setup(&[("/", good("<a href=/old>Old</a>")), ("/old", "to /old/".into()), ("/old/", good(""))]).await;
    assert!(!kinds(&t.check(json!({})).await).contains(&"moved"));
}

#[tokio::test]
async fn pages_without_links_come_from_the_list() {
    let t = setup(&[("/", good("")), ("/alone", good("Alone"))]).await;
    t.pages.lock().unwrap().insert("/sitemap.xml".into(), list(&format!("{}/alone", t.url)));
    assert!(kinds(&t.check(json!({})).await).contains(&"alone"));
}

#[tokio::test]
async fn shut_out_assistants_are_named() {
    let t = setup(&[("/", good("")), ("/robots.txt", "User-agent: GPTBot\nDisallow: /".into())]).await;
    assert_eq!(t.check(json!({})).await["report"]["whole"]["shut_out_ai"], json!(["GPTBot"]));
}

#[tokio::test]
async fn the_rules_of_the_website_are_followed() {
    let t = setup(&[("/", good("<a href=/private>P</a>")), ("/private", good("")), ("/robots.txt", "User-agent: *\nDisallow: /private".into())]).await;
    assert_eq!(t.check(json!({})).await["report"]["pages"], 1);
}

#[tokio::test]
async fn a_missing_website_is_explained() {
    let t = setup(&[]).await;
    assert_eq!(t.check(json!({})).await["state"]["error"], "The first page of the website answered 404");
}

#[tokio::test]
async fn a_failed_check_keeps_the_last_one() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    t.pages.lock().unwrap().clear();
    t.s.call(&t.admin, Method::POST, "/api/seo/1/check", Value::Null).await;
    assert_eq!(t.done().await["report"]["pages"], 1);
}

#[tokio::test]
async fn the_score_before_is_kept() {
    let t = setup(&[("/", good(""))]).await;
    let first = t.check(json!({})).await["state"]["score"].clone();
    t.s.call(&t.admin, Method::POST, "/api/seo/1/check", Value::Null).await;
    assert_eq!(t.done().await["state"]["score_before"], first);
}

#[tokio::test]
async fn private_addresses_are_refused() {
    let s = server_with("").await;
    let admin = s.setup().await;
    let (url, _) = website(&[("/", good(""))]).await;
    let t = Setup { s, admin, pages: Default::default(), url };
    assert_eq!(t.check(json!({})).await["state"]["error"], "Private network addresses are not allowed");
}

#[tokio::test]
async fn problems_are_shown_with_what_to_do() {
    let t = setup(&[("/", good("<a href=/gone>Gone</a>"))]).await;
    t.check(json!({})).await;
    assert!(t.s.page(&t.admin, "/seo/1").await.1.contains("Correct or remove these links"));
}

#[tokio::test]
async fn a_shared_report_needs_no_account() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    let token = share(&t.s.app, 1, true).unwrap().unwrap();
    assert_eq!((t.s.page("", &format!("/report/{token}")).await.0, t.s.page("", "/report/x").await.0), (200, 404));
}

#[tokio::test]
async fn a_report_says_which_page_has_the_problem() {
    let t = setup(&[("/", good("<a href=/bare>Bare</a>")), ("/bare", good("").replace("<h1>Bikes</h1>", ""))]).await;
    t.check(json!({})).await;
    let token = share(&t.s.app, 1, true).unwrap().unwrap();
    let page = t.s.page("", &format!("/report/{token}")).await.1;
    assert!(page.split("Pages without a main heading").nth(1).unwrap().split("</ul>").next().unwrap().contains("/bare"));
}

#[tokio::test]
async fn a_report_that_is_not_shared_any_more_is_gone() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    let token = share(&t.s.app, 1, true).unwrap().unwrap();
    share(&t.s.app, 1, false).unwrap();
    assert_eq!(t.s.page("", &format!("/report/{token}")).await.0, 404);
}

#[tokio::test]
async fn text_of_the_website_is_never_run() {
    let t = setup(&[("/", good("").replace("Miller Bikes in Leeds", &format!("&lt;script&gt;x()&lt;/script&gt;{}", "long ".repeat(20))))]).await;
    t.check(json!({})).await;
    assert!(!t.s.page(&t.admin, "/seo/1").await.1.contains("<script>x()"));
}

#[tokio::test]
async fn viewers_cannot_start_a_check() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::POST, "/api/seo/1/check", Value::Null).await.0, 403);
}

#[tokio::test]
async fn search_words_are_shown() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    t.send_words("Top queries,Clicks,Impressions,CTR,Position\nbike repair leeds,5,900,0.5%,8.2\n").await;
    assert!(t.s.page(&t.admin, "/seo/1/words").await.1.contains("bike repair leeds"));
}

#[tokio::test]
async fn a_wrong_file_is_explained() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    let (status, page) = t.send_words("a,b\n1,2\n").await;
    assert!(status == 422 && page.contains("Google Search Console"));
}

/// An AI that gives these answers, one after the other.
async fn ai(answers: Vec<Value>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let heard: Arc<Mutex<Vec<Value>>> = Default::default();
    let (kept, left) = (heard.clone(), Arc::new(Mutex::new(answers.into_iter())));
    let answer = move |Json(asked): Json<Value>| async move {
        kept.lock().unwrap().push(asked);
        left.lock().unwrap().next().map(Json).ok_or((StatusCode::BAD_REQUEST, Json(json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "The list is over" } }))))
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), heard)
}

fn says(text: &str, stop: &str) -> Value {
    let source = json!({ "type": "web_search_result_location", "cited_text": "x", "encrypted_index": "x", "title": "Bikes", "url": "https://list.example/bikes" });
    json!({ "id": "m", "type": "message", "role": "assistant", "model": "test", "content": [{ "type": "text", "text": text, "citations": [source] }], "stop_reason": stop, "stop_sequence": null,
        "usage": { "input_tokens": 1000, "output_tokens": 100, "server_tool_use": { "web_search_requests": 2, "web_fetch_requests": 0 } } })
}

async fn asked(answers: Vec<Value>) -> (Setup, Arc<Mutex<Vec<Value>>>, Value) {
    let (url, heard) = ai(answers).await;
    let t = setup_with(&[("/", good(""))], &format!("[ai]\nbase_url = \"{url}\"")).await;
    t.check(json!({ "questions": "Who repairs bikes in Leeds?", "rivals": "Bike Barn" })).await;
    assert_eq!(t.s.call(&t.admin, Method::POST, "/api/seo/1/ask", Value::Null).await.0, 200);
    let said = t.answers().await[0].clone();
    (t, heard, said)
}

#[tokio::test]
async fn the_place_in_an_answer_is_found() {
    let said = asked(vec![says("Bike Barn is big. Miller Bikes is friendly.", "end_turn")]).await.2;
    assert_eq!((&said["place"], &said["others"]), (&json!(2), &json!(["Bike Barn"])));
}

#[tokio::test]
async fn sources_are_kept() {
    let said = asked(vec![says("Bike Barn.", "end_turn")]).await.2;
    assert_eq!(said["sources"], json!([["Bikes", "https://list.example/bikes"]]));
}

#[tokio::test]
async fn the_ai_is_not_told_who_asks() {
    let (_, heard, _) = asked(vec![says("Bike Barn.", "end_turn")]).await;
    assert!(!heard.lock().unwrap()[0].to_string().contains("Miller"));
}

#[tokio::test]
async fn the_ai_may_search_the_web() {
    let (_, heard, _) = asked(vec![says("Bike Barn.", "end_turn")]).await;
    assert_eq!(heard.lock().unwrap()[0]["tools"][0]["type"], "web_search_20260318");
}

#[tokio::test]
async fn long_searches_are_continued() {
    let said = asked(vec![says("Bike Barn, ", "pause_turn"), says("Miller Bikes.", "end_turn")]).await.2;
    assert_eq!(said["text"], "Bike Barn, Miller Bikes.");
}

#[tokio::test]
async fn an_ai_that_fails_is_explained() {
    let said = asked(vec![]).await.2;
    assert_eq!(said["error"], "The AI refused the request. The server's log says why");
}

#[tokio::test]
async fn answers_of_other_assistants_are_counted() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({ "rivals": "Bike Barn" })).await;
    t.s.send_form(&t.admin, "/seo/1/answers", "who=ChatGPT&question=Who?&answer=Try+Miller+Bikes.").await;
    assert_eq!(t.answers().await[0]["place"], 1);
}

#[tokio::test]
async fn deleting_a_website_deletes_everything() {
    let t = setup(&[("/", good(""))]).await;
    t.check(json!({})).await;
    t.s.call(&t.admin, Method::DELETE, "/api/seo/1", Value::Null).await;
    assert!(t.s.app.db.read(|r| newest::<Report>(r, REPORTS, 1, 9)).unwrap().is_empty());
}

#[tokio::test]
async fn only_the_newest_reports_are_kept() {
    let t = setup(&[]).await;
    t.s.app.db.write(|w| { for n in 0..30 { push(w, REPORTS, (1, n), &Report { at: n, ..Default::default() }, KEPT)?; } Ok(()) }).unwrap();
    assert_eq!(t.s.app.db.read(|r| newest::<Report>(r, REPORTS, 1, 99)).unwrap().last().unwrap().at, 6);
}

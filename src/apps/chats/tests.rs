use crate::tests::{listen, server_with, Server};
use axum::routing::post;
use axum::{Json, Router};
use reqwest::Method;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// Steps get the numbers 1 to 5 in this order.
fn quote() -> Value {
    json!({ "title": "Get a quote", "ending": "We'll call you today.", "steps": [
        { "text": "Hello!", "kind": "say" },
        { "text": "What is it about?", "kind": "choice", "label": "Topic", "id": 20,
          "options": [{ "text": "Roof" }, { "text": "Just a question", "goto": 50 }] },
        { "text": "How big is it?", "kind": "number", "label": "Size" },
        { "text": "Your name?", "kind": "text", "label": "Name" },
        { "text": "Thanks {Name}. Your phone number?", "kind": "phone", "label": "Phone", "id": 50 },
    ] })
}

struct Setup { s: Server, admin: String, link: String }

impl Setup {
    async fn new(settings: &str) -> Self {
        let s = server_with(settings).await;
        let admin = s.setup().await;
        let made = s.call(&admin, Method::POST, "/api/chats", quote()).await.1;
        let link = format!("/c/{}", made["code"].as_str().unwrap());
        s.call(&admin, Method::POST, "/api/chats/1/open", Value::Null).await;
        Self { s, admin, link }
    }

    /// Returns the status, the address it leads to, and the page.
    async fn send(&self, cookie: &str, path: &str, form: &str) -> (u16, String, String) {
        let request = self.s.request(cookie, Method::POST, path).header("content-type", "application/x-www-form-urlencoded");
        let answer = request.body(form.to_owned()).send().await.unwrap();
        let to = answer.headers().get("location").map_or("", |v| v.to_str().unwrap()).trim_end_matches("#now").to_owned();
        (answer.status().as_u16(), to, answer.text().await.unwrap())
    }

    /// Answers one question after the other, the way a browser does. Returns the address of the chat.
    async fn talk(&self, answers: &[&str]) -> String {
        let mut at = self.link.clone();
        for answer in answers {
            let page = self.s.page("", &at).await.1;
            let line = page.split("name=\"line\" value=\"").nth(1).unwrap().split('"').next().unwrap();
            let (status, to, _) = self.send("", &at, &format!("line={line}&answer={}", answer.replace(' ', "+"))).await;
            assert_eq!(status, 303, "{answer}");
            at = to;
        }
        at
    }

    async fn chats(&self) -> Value {
        self.s.call(&self.admin, Method::GET, "/api/chats/1/answers", Value::Null).await.1
    }
}

fn answers(chat: &Value) -> Vec<&str> {
    chat["lines"].as_array().unwrap().iter().filter_map(|l| l["answer"].as_str()).collect()
}

#[tokio::test]
async fn a_whole_chat_is_kept() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof", "80", "Eve", "030 123456"]).await;
    assert!(t.s.page("", &at).await.1.contains("We&#39;ll call you today.") || t.s.page("", &at).await.1.contains("We'll call you today."));
    let chats = t.chats().await;
    assert_eq!((answers(&chats[0]), &chats[0]["done"]), (vec!["Roof", "80", "Eve", "030 123456"], &json!(true)));
}

#[tokio::test]
async fn a_button_can_skip_questions() {
    let t = Setup::new("").await;
    t.talk(&["Just a question", "030 123456"]).await;
    assert_eq!(answers(&t.chats().await[0]), ["Just a question", "030 123456"]);
}

#[tokio::test]
async fn earlier_answers_appear_in_later_texts() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof", "80", "Eve"]).await;
    assert!(t.s.page("", &at).await.1.contains("Thanks Eve. Your phone number?"));
}

#[tokio::test]
async fn unfinished_chats_are_kept_too() {
    let t = Setup::new("").await;
    t.talk(&["Roof"]).await;
    assert_eq!(t.chats().await[0]["done"], false);
    assert!(t.s.page(&t.admin, "/chats/1").await.1.contains("Where people stopped"));
}

#[tokio::test]
async fn opening_the_page_saves_nothing() {
    let t = Setup::new("").await;
    t.s.page("", &t.link).await;
    assert_eq!(t.chats().await, json!([]));
}

#[tokio::test]
async fn a_wrong_answer_is_asked_again() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof"]).await;
    let (status, _, page) = t.send("", &at, "line=3&answer=huge").await;
    assert_eq!(status, 422);
    assert!(page.contains("value=\"huge\"") && page.contains("Please enter a number"));
}

#[tokio::test]
async fn a_double_click_answers_only_once() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof"]).await;
    for _ in 0..2 {
        assert_eq!(t.send("", &at, "line=3&answer=80").await.0, 303);
    }
    assert_eq!(answers(&t.chats().await[0]), ["Roof", "80"]);
}

#[tokio::test]
async fn the_last_answer_can_be_taken_back() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof", "80"]).await;
    t.send("", &format!("{at}/back"), "").await;
    assert_eq!(answers(&t.chats().await[0]), ["Roof"]);
}

#[tokio::test]
async fn nobody_can_open_a_chat_without_its_address() {
    let t = Setup::new("").await;
    t.talk(&["Roof"]).await;
    let (status, to, _) = t.send("", &format!("{}/wrong", t.link), "line=3&answer=1").await;
    assert_eq!((status, to.as_str()), (404, ""));
}

#[tokio::test]
async fn programs_that_fill_in_everything_are_ignored() {
    let t = Setup::new("").await;
    t.send("", &t.link, "line=2&answer=Roof&website=spam").await;
    assert_eq!(t.chats().await, json!([]));
}

#[tokio::test]
async fn closed_chats_take_no_answers() {
    let t = Setup::new("").await;
    let at = t.talk(&["Roof"]).await;
    t.s.call(&t.admin, Method::POST, "/api/chats/1/close", Value::Null).await;
    assert_eq!(t.send("", &at, "line=3&answer=80").await.0, 404);
}

#[tokio::test]
async fn a_finished_chat_is_sent_on() {
    let t = Setup::new("").await;
    let got: Arc<Mutex<Vec<Value>>> = Arc::default();
    let kept = got.clone();
    let hook = listen(Router::new().route("/", post(move |Json(body): Json<Value>| async move { kept.lock().unwrap().push(body) }))).await;
    let settings = json!({ "enabled": true, "format": "json", "url": format!("http://{hook}/") });
    assert_eq!(t.s.call(&t.admin, Method::PUT, "/api/alerts", settings).await.0, 200);
    t.talk(&["Just a question", "030 123456"]).await;
    for _ in 0..40 {
        if !got.lock().unwrap().is_empty() { break }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(got.lock().unwrap()[0]["text"], "New answers in \"Get a quote\"\nTopic: Just a question\nPhone: 030 123456");
}

#[tokio::test]
async fn only_named_websites_may_show_it() {
    let policy = |t: &Setup| t.s.request("", Method::GET, &t.link).send();
    let closed = policy(&Setup::new("").await).await.unwrap();
    assert!(closed.headers()["content-security-policy"].to_str().unwrap().trim_end().ends_with("frame-ancestors 'self'"));
    let open = policy(&Setup::new("[server]\nwebsites = [\"https://shop.example\"]").await).await.unwrap();
    assert!(open.headers()["content-security-policy"].to_str().unwrap().ends_with("frame-ancestors 'self' https://shop.example"));
}

#[tokio::test]
async fn a_copy_has_its_own_jumps() {
    let t = Setup::new("").await;
    t.send(&t.admin, "/chats/1/copy", "").await;
    let copy = t.s.call(&t.admin, Method::GET, "/api/chats/2", Value::Null).await.1;
    assert_eq!(copy["steps"][1]["options"][1]["goto"], copy["steps"][4]["id"]);
}

#[tokio::test]
async fn jumps_to_a_deleted_step_go_on_instead() {
    let t = Setup::new("").await;
    t.send(&t.admin, "/chats/1/steps/5/delete", "").await;
    let form = t.s.call(&t.admin, Method::GET, "/api/chats/1", Value::Null).await.1;
    assert_eq!(form["steps"][1]["options"][1]["goto"], Value::Null);
}

#[tokio::test]
async fn steps_can_be_added_on_the_page() {
    let t = Setup::new("").await;
    let sent = "text=Sure%3F&kind=choice&label=Sure&option-0=Yes&goto-0=0&option-1=&goto-1=&option-2=No&goto-2=1&goto=";
    assert_eq!(t.send(&t.admin, "/chats/1/steps/new", sent).await.0, 303);
    let form = t.s.call(&t.admin, Method::GET, "/api/chats/1", Value::Null).await.1;
    assert_eq!(form["steps"][5]["options"], json!([{ "text": "Yes", "goto": 0 }, { "text": "No", "goto": 1 }]));
}

#[tokio::test]
async fn a_chat_that_asks_nothing_cannot_be_opened() {
    let t = Setup::new("").await;
    t.s.call(&t.admin, Method::POST, "/api/chats", json!({ "title": "Empty", "steps": [{ "text": "Hi", "kind": "say" }] })).await;
    assert_eq!(t.s.call(&t.admin, Method::POST, "/api/chats/2/open", Value::Null).await.0, 409);
}

#[tokio::test]
async fn viewers_do_not_see_what_people_said() {
    let t = Setup::new("").await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    for path in ["/chats", "/chats/1", "/chats/1/export.csv", "/api/chats/1/answers"] {
        assert_eq!(t.s.page(&viewer, path).await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::new("").await;
    t.talk(&["Roof", "80", "=1+1", "030 123456"]).await;
    for path in ["/chats", "/chats/new", "/chats/1", "/chats/1/edit", "/chats/1/delete", "/chats/1/export.csv", "/chats/1/answers/1/delete",
        "/chats/1/steps/new", "/chats/1/steps/2", "/chats/1/steps/2/delete", &t.link] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

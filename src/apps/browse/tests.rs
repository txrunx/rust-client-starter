use super::*;
use crate::tests::{listen, server, server_with, Server};
use axum::http::{Method as Verb, StatusCode, Uri};
use axum::response::{Html, IntoResponse};
use reqwest::Method;

/// What the pretend AI does next: a tool, the name of the part it uses, and the other values.
type Move = (&'static str, &'static str, Value);
type Heard = Arc<Mutex<Vec<Value>>>;

/// The number that the page gave to a part.
fn number_of(text: &str, name: &str) -> i64 {
    let at = text.rfind(&format!("\"{name}\"")).unwrap_or_else(|| panic!("no \"{name}\" in {text}"));
    let begin = text[..at].rfind('[').unwrap();
    text[begin + 1..begin + text[begin..].find(']').unwrap()].parse().unwrap()
}

/// A server that answers like Claude, but follows a list.
async fn ai(moves: Vec<Move>) -> (String, Heard) {
    let heard: Heard = Default::default();
    let kept = heard.clone();
    let answer = move |Json(asked): Json<Value>| async move {
        let n = { let mut kept = kept.lock().unwrap(); kept.push(asked.clone()); kept.len() - 1 };
        let Some((tool, part, mut input)) = moves.get(n).cloned() else { return (StatusCode::BAD_REQUEST, Json(json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "The list is over" } }))) };
        if !part.is_empty() {
            let last = asked["messages"].as_array().unwrap().last().unwrap()["content"].to_string().replace("\\\"", "\"");
            input["number"] = number_of(&last, part).into();
        }
        (StatusCode::OK, Json(json!({ "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": "test", "stop_reason": "tool_use", "stop_sequence": null,
            "content": [{ "type": "tool_use", "id": format!("toolu_{n}"), "name": tool, "input": input }], "usage": { "input_tokens": 1000, "output_tokens": 100 } })))
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), heard)
}

fn finish(answer: &str) -> Move { ("finish", "", json!({ "done": true, "answer": answer, "columns": [], "rows": [] })) }
fn click(part: &'static str) -> Move { ("click", part, json!({ "sends": false })) }
fn write(part: &'static str, text: &str) -> Move { ("write", part, json!({ "text": text, "enter": false, "sends": false })) }

const FORM: &str = r#"<form method="post" action="/sent"><label>Name <input name="name"></label><label>Secret <input type="password" name="secret"></label>
    <label>Day <input type="date" name="day"></label><label>Size <select name="size"><option>Small</option><option>Medium</option><option>Large</option></select></label><button>Go on</button></form>"#;

/// A website that remembers which forms it got.
async fn website() -> (String, Arc<Mutex<Vec<String>>>) {
    let got: Arc<Mutex<Vec<String>>> = Default::default();
    let kept = got.clone();
    let answer = move |verb: Verb, uri: Uri, body: String| async move {
        if verb == Verb::POST { kept.lock().unwrap().push(body); return Html("<h1>Thank you</h1>").into_response() }
        match uri.path() {
            "/" => Html("<title>Shop</title><h1>Welcome</h1><a href='/form'>Form</a><a href='/form' target='_blank'>New tab</a><a href='/file'>Price list</a><button onclick=\"document.title='Bought'\">Buy now</button>").into_response(),
            "/form" => Html(FORM).into_response(),
            "/file" => ([("content-disposition", "attachment; filename=\"prices.txt\"")], "shoe 10").into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), got)
}

struct Setup { s: Server, cookie: String, heard: Heard, got: Arc<Mutex<Vec<String>>>, url: String }

/// Whether this computer has a browser. Without one these tests can't show anything.
fn has_browser() -> bool {
    let found = chrome::find(std::path::Path::new("")).is_ok();
    if !found { eprintln!("no Chrome or Edge here, so this test is skipped"); }
    found
}

async fn setup(moves: Vec<Move>) -> Setup {
    let (ai, heard) = ai(moves).await;
    let (url, got) = website().await;
    let s = server_with(&format!("[ai]\nbase_url = \"{ai}\"\n[browse]\nallow_private_addresses = true")).await;
    let cookie = s.setup().await;
    Setup { s, cookie, heard, got, url }
}

impl Setup {
    async fn begin(&self, more: Value) {
        let mut task = json!({ "name": "Try", "url": self.url, "what": "Do it" });
        task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let (status, made, _) = self.s.call(&self.cookie, Method::POST, "/api/browse", task).await;
        assert_eq!(status, 200, "{made}");
        assert_eq!(self.s.call(&self.cookie, Method::POST, "/api/browse/1/run", Value::Null).await.0, 200);
    }

    /// Waits until the run isn't in this stage any more.
    async fn after(&self, stages: &[&str]) -> Value {
        for _ in 0..1200 {
            let run = self.s.call(&self.cookie, Method::GET, "/api/browse-runs/1", Value::Null).await.1;
            if !stages.contains(&run["stage"].as_str().unwrap()) { return run }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the run didn't go on");
    }

    async fn run(&self, more: Value) -> Value {
        self.begin(more).await;
        self.after(&["running"]).await
    }

    async fn answer(&self, answer: &str) -> Value {
        assert_eq!(self.s.call(&self.cookie, Method::POST, "/api/browse-runs/1/answer", json!({ "answer": answer })).await.0, 200);
        self.after(&["running", "waiting"]).await
    }

    /// Everything the AI was told last.
    fn last(&self) -> String {
        self.heard.lock().unwrap().last().unwrap()["messages"].as_array().unwrap().last().unwrap().to_string()
    }
}

#[tokio::test]
async fn the_answer_is_kept() {
    if !has_browser() { return }
    let t = setup(vec![finish("Nothing new")]).await;
    let run = t.run(json!({})).await;
    assert_eq!((&run["stage"], &run["answer"]), (&json!("done"), &json!("Nothing new")), "{run}");
}

#[tokio::test]
async fn the_ai_reads_the_page() {
    if !has_browser() { return }
    let t = setup(vec![finish("")]).await;
    t.run(json!({})).await;
    assert!(t.last().contains("# Welcome"), "{}", t.last());
}

#[tokio::test]
async fn links_are_followed() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), finish("")]).await;
    t.run(json!({})).await;
    assert!(t.last().contains("Go on"), "{}", t.last());
}

#[tokio::test]
async fn new_tabs_are_followed() {
    if !has_browser() { return }
    let t = setup(vec![click("New tab"), finish("")]).await;
    t.run(json!({})).await;
    assert!(t.last().contains("Go on"), "{}", t.last());
}

#[tokio::test]
async fn what_was_said_never_changes() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), ("back", "", json!({})), finish("")]).await;
    t.run(json!({})).await;
    let heard = t.heard.lock().unwrap();
    let (before, after) = (heard[1]["messages"].as_array().unwrap(), heard[2]["messages"].as_array().unwrap());
    assert_eq!(before[..], after[..before.len()]);
}

#[tokio::test]
async fn a_form_waits_for_a_yes() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), write("Name", "Eva"), click("Go on"), finish("")]).await;
    let run = t.run(json!({})).await;
    assert_eq!((&run["stage"], t.got.lock().unwrap().len()), (&json!("waiting"), 0), "{run}");
}

#[tokio::test]
async fn a_yes_sends_the_form() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), write("Name", "Eva"), write("Day", "2026-12-31"), ("choose", "Size", json!({ "choice": "Large" })), click("Go on"), finish("")]).await;
    t.run(json!({})).await;
    let run = t.answer("yes").await;
    assert_eq!(*t.got.lock().unwrap(), ["name=Eva&secret=&day=2026-12-31&size=Large"], "{run}");
}

#[tokio::test]
async fn a_no_sends_nothing() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), click("Go on"), finish("")]).await;
    t.run(json!({})).await;
    t.answer("no").await;
    assert_eq!(t.got.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_reading_task_never_sends() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), click("Go on"), finish("")]).await;
    t.run(json!({ "sending": "never" })).await;
    assert_eq!(t.got.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn a_task_that_may_send_does_not_wait() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), click("Go on"), finish("")]).await;
    let run = t.run(json!({ "sending": "free" })).await;
    assert_eq!((&run["stage"], t.got.lock().unwrap().len()), (&json!("done"), 1), "{run}");
}

#[tokio::test]
async fn buying_waits_even_if_the_task_may_send() {
    if !has_browser() { return }
    let t = setup(vec![click("Buy now"), finish("")]).await;
    assert_eq!(t.run(json!({ "sending": "free" })).await["stage"], "waiting");
}

#[tokio::test]
async fn passwords_are_never_typed() {
    if !has_browser() { return }
    let t = setup(vec![click("Form"), write("Secret", "hunter2"), finish("")]).await;
    t.run(json!({})).await;
    assert!(t.last().contains("never filled in"), "{}", t.last());
}

#[tokio::test]
async fn other_websites_stay_closed() {
    if !has_browser() { return }
    let t = setup(vec![("open", "", json!({ "url": "http://localhost:9/" })), finish("")]).await;
    t.run(json!({})).await;
    assert!(t.last().contains("localhost was not opened"), "{}", t.last());
}

#[tokio::test]
async fn downloads_are_kept() {
    if !has_browser() { return }
    let t = setup(vec![click("Price list"), finish("")]).await;
    let run = t.run(json!({})).await;
    assert_eq!(run["files"], json!([{ "name": "prices.txt", "size": 7 }]));
    assert_eq!(t.s.page(&t.cookie, "/browse-runs/1/files/0").await.1, "shoe 10");
}

#[tokio::test]
async fn a_question_gets_an_answer() {
    if !has_browser() { return }
    let t = setup(vec![("ask_person", "", json!({ "question": "Which size?" })), finish("")]).await;
    t.run(json!({})).await;
    t.answer("Medium").await;
    assert!(t.last().contains("The person answered: Medium"), "{}", t.last());
}

#[tokio::test]
async fn a_waiting_run_can_be_stopped() {
    if !has_browser() { return }
    let t = setup(vec![click("Buy now")]).await;
    t.run(json!({})).await;
    t.s.call(&t.cookie, Method::POST, "/api/browse-runs/1/stop", Value::Null).await;
    assert_eq!(t.after(&["running", "waiting"]).await["stage"], "stopped");
}

#[tokio::test]
async fn the_steps_are_limited() {
    if !has_browser() { return }
    let t = setup(vec![("scroll", "", json!({})), ("scroll", "", json!({})), ("scroll", "", json!({}))]).await;
    assert_eq!(t.run(json!({ "most_steps": 2 })).await["error"], "2 steps were not enough");
}

#[tokio::test]
async fn the_cost_is_added_up() {
    if !has_browser() { return }
    let t = setup(vec![("scroll", "", json!({})), finish("")]).await;
    // 2 answers with 1000 tokens in and 100 out
    assert!((t.run(json!({})).await["cost"].as_f64().unwrap() - 0.012).abs() < 1e-9);
}

#[tokio::test]
async fn a_problem_with_the_ai_is_explained() {
    if !has_browser() { return }
    let t = setup(vec![]).await;
    assert_eq!(t.run(json!({})).await["error"], "The AI refused the request. The server's log says why");
}

#[tokio::test]
async fn every_step_has_a_picture() {
    if !has_browser() { return }
    let t = setup(vec![finish("")]).await;
    t.run(json!({})).await;
    let picture = t.s.request(&t.cookie, Method::GET, "/browse-runs/1/pictures/0").send().await.unwrap().bytes().await.unwrap();
    assert!(picture.starts_with(&[0xff, 0xd8]));
}

#[tokio::test]
async fn the_run_page_shows_the_table() {
    if !has_browser() { return }
    let t = setup(vec![("finish", "", json!({ "done": true, "answer": "Two", "columns": ["Shoe"], "rows": [["Red"], ["<b>Blue</b>"]] }))]).await;
    t.run(json!({})).await;
    assert!(t.s.page(&t.cookie, "/browse-runs/1").await.1.contains("<td>&lt;b&gt;Blue&lt;/b&gt;</td>"));
}

#[tokio::test]
async fn the_question_is_on_the_run_page() {
    if !has_browser() { return }
    let t = setup(vec![click("Buy now")]).await;
    t.run(json!({})).await;
    assert!(t.s.page(&t.cookie, "/browse-runs/1").await.1.contains("May I click &quot;Buy now&quot; on 127.0.0.1?"));
}

#[tokio::test]
async fn deleting_a_task_deletes_its_pictures() {
    if !has_browser() { return }
    let t = setup(vec![finish("")]).await;
    t.run(json!({})).await;
    for _ in 0..100 { if t.s.call(&t.cookie, Method::DELETE, "/api/browse/1", Value::Null).await.0 == 200 { break } tokio::time::sleep(Duration::from_millis(50)).await; }
    assert_eq!(t.s.page(&t.cookie, "/browse-runs/1/pictures/0").await.0, 404);
}

#[tokio::test]
async fn viewers_see_nothing() {
    let s = server().await;
    let viewer = s.add_user(&s.setup().await, "viewer").await;
    for path in ["/browse", "/browse/1", "/browse-runs/1", "/api/browse"] {
        assert_eq!(s.page(&viewer, path).await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn unclear_websites_are_refused() {
    let s = server().await;
    let cookie = s.setup().await;
    let task = json!({ "name": "A", "url": "https://a.example", "what": "B", "sites": "*.b.example" });
    assert_eq!(s.call(&cookie, Method::POST, "/api/browse", task).await.0, 422);
}

#[tokio::test]
async fn a_refused_form_keeps_what_was_typed() {
    let s = server().await;
    let cookie = s.setup().await;
    let response = s.request(&cookie, Method::POST, "/browse/new").header("content-type", "application/x-www-form-urlencoded").body("name=Prices&url=&what=x&most_steps=30&every_hours=0").send().await.unwrap();
    assert_eq!(response.status().as_u16(), 422);
    assert!(response.text().await.unwrap().contains("value=\"Prices\""));
}

#[tokio::test]
async fn pasted_addresses_become_websites() {
    let s = server().await;
    let cookie = s.setup().await;
    let task = json!({ "name": "A", "url": "a.example", "what": "B", "sites": "https://www.b.example/x" });
    assert_eq!(s.call(&cookie, Method::POST, "/api/browse", task).await.1["settings"]["sites"], "b.example");
}

#[tokio::test]
async fn runs_end_when_the_program_was_stopped() {
    let s = server().await;
    let run = Run { id: 1, task: 1, name: "A".into(), stage: Stage::Waiting, began: 1, finished: 0, steps: vec![], asks: None, answer: String::new(), columns: vec![], rows: vec![], files: vec![], error: String::new(), cost: 0.0 };
    s.app.db.write(|w| w.put(RUNS, 1, &run)).unwrap();
    after_restart(&s.app).unwrap();
    assert_eq!(load_run(&s.app, 1).unwrap().stage, Stage::Failed);
}

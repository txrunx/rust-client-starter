use super::*;
use crate::mail::fake::{mail_server, Inbox};
use crate::tests::{listen, server_with, Server};
use axum::http::{StatusCode, Uri};
use axum::response::{Html, IntoResponse};
use reqwest::Method;

type Heard = Arc<Mutex<Vec<Value>>>;

fn say(text: &str) -> Value { json!({ "type": "text", "text": text }) }
fn act(tool: &str, input: Value) -> Value { json!({ "type": "tool_use", "id": "toolu_1", "name": tool, "input": input }) }
fn mail() -> Value { act("send_email", json!({ "to": "ann@example.com", "subject": "Hello", "text": "See you on Monday" })) }

/// A server that answers like Claude, but follows a list. After "slow" it never answers.
async fn ai(moves: Vec<Value>) -> (String, Heard) {
    let heard: Heard = Default::default();
    let kept = heard.clone();
    let answer = move |Json(asked): Json<Value>| async move {
        let n = { let mut kept = kept.lock().unwrap(); kept.push(asked); kept.len() - 1 };
        let Some(part) = moves.get(n).cloned() else { return (StatusCode::BAD_REQUEST, Json(json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "The list is over" } }))) };
        if part == "slow" { tokio::time::sleep(Duration::from_secs(60)).await; }
        let content = if part.is_array() { part } else { json!([part]) };
        let stop = if content.as_array().unwrap().iter().any(|c| c["type"] == "tool_use") { "tool_use" } else { "end_turn" };
        (StatusCode::OK, Json(json!({ "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": "test", "stop_reason": stop, "stop_sequence": null, "content": content, "usage": { "input_tokens": 1000, "output_tokens": 100 } })))
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), heard)
}

/// A website with two pages.
async fn website() -> String {
    let answer = |uri: Uri| async move {
        match uri.path() {
            "/" => Html("<title>Shop</title><p>We sell bicycles.</p><a href='/hours'>Hours</a>").into_response(),
            "/picture" => ([("content-type", "image/png")], "x").into_response(),
            path => format!("You are at {path}").into_response(),
        }
    };
    format!("http://{}", listen(Router::new().fallback(answer)).await)
}

struct Setup { s: Server, admin: String, heard: Heard, inbox: Inbox }

async fn with(moves: Vec<Value>, settings: Value, more: &str) -> Setup {
    let (url, heard) = ai(moves).await;
    let (port, inbox) = mail_server().await;
    let open = if more.contains("private") { "" } else { "allow_private_addresses = true" };
    let s = server_with(&format!("[team]\n{open}\n{more}\n[mail]\nserver = \"127.0.0.1\"\nport = {port}\nsecurity = \"none\"\nfrom = \"Us <us@example.com>\"\n[ai]\nbase_url = \"{url}\"\n")).await;
    let admin = s.setup().await;
    let t = Setup { s, admin, heard, inbox };
    assert_eq!(t.add("Rex", settings).await, 200);
    t
}

async fn plain(moves: Vec<Value>) -> Setup { with(moves, json!({ "reads_web": true, "mails": true }), "").await }

impl Setup {
    async fn add(&self, name: &str, settings: Value) -> u16 {
        let mut new = json!({ "name": name, "role": "Helps", "job": "Help people" });
        new.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
        self.s.call(&self.admin, Method::POST, "/api/team", new).await.0
    }

    async fn get(&self, path: &str) -> Value { self.s.call(&self.admin, Method::GET, path, Value::Null).await.1 }

    /// Waits until the chat is as wanted.
    async fn until(&self, is_wanted: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            let chat = self.get("/api/team-chats/1").await;
            if is_wanted(&chat) { return chat }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it never came so far: {}", self.get("/api/team-chats/1").await)
    }

    async fn end(&self) -> Value { self.until(|c| c["chat"]["is_working"] == false).await }
    async fn begin(&self, text: &str, members: Value) -> u16 { self.s.call(&self.admin, Method::POST, "/api/team-chats", json!({ "members": members, "text": text })).await.0 }

    async fn ask(&self, text: &str) -> Value {
        assert_eq!(self.begin(text, json!([1])).await, 200);
        self.end().await
    }

    async fn more(&self, text: &str) -> Value {
        assert_eq!(self.s.call(&self.admin, Method::POST, "/api/team-chats/1/messages", json!({ "text": text })).await.0, 200);
        self.end().await
    }

    /// Begins, waits for the question and answers it.
    async fn ask_and(&self, text: &str, yes: bool) -> Value {
        self.begin(text, json!([1])).await;
        let question = self.question().await["id"].clone();
        self.s.call(&self.admin, Method::POST, "/api/team-chats/1/answer", json!({ "question": question, "yes": yes })).await;
        self.end().await
    }

    async fn question(&self) -> Value { self.until(|c| c["chat"]["asks"].is_object()).await["chat"]["asks"].clone() }
    /// What the AI was told in a request.
    fn told(&self, n: usize) -> String { self.heard.lock().unwrap()[n].to_string() }
    fn mails(&self) -> usize { self.inbox.lock().unwrap().len() }
}

#[tokio::test]
async fn a_helper_answers() {
    let t = plain(vec![say("Good morning")]).await;
    assert_eq!(t.ask("Hello").await["messages"][1]["text"], "Good morning");
}

#[tokio::test]
async fn the_job_reaches_the_ai() {
    let t = plain(vec![say("Hi")]).await;
    t.ask("Hello").await;
    assert!(t.told(0).contains("Help people"));
}

#[tokio::test]
async fn a_chat_goes_on() {
    let t = plain(vec![say("Hi"), say("Yes")]).await;
    t.ask("Hello").await;
    t.more("Sure?").await;
    assert_eq!(t.heard.lock().unwrap()[1]["messages"][1]["role"], "assistant");
}

#[tokio::test]
async fn an_email_waits_for_a_yes() {
    let t = plain(vec![mail(), say("Done")]).await;
    t.begin("Write to Ann", json!([1])).await;
    assert!(t.question().await["detail"].as_str().unwrap().contains("See you on Monday"));
    assert_eq!(t.mails(), 0);
}

#[tokio::test]
async fn an_email_is_sent_after_a_yes() {
    let t = plain(vec![mail(), say("Done")]).await;
    t.ask_and("Write to Ann", true).await;
    assert_eq!(t.inbox.lock().unwrap()[0].0, "ann@example.com");
}

#[tokio::test]
async fn an_email_is_not_sent_after_a_no() {
    let t = plain(vec![mail(), say("Fine")]).await;
    t.ask_and("Write to Ann", false).await;
    assert_eq!(t.mails(), 0);
}

#[tokio::test]
async fn chosen_addresses_need_no_yes() {
    let t = with(vec![mail(), say("Done")], json!({ "mails": true, "mail_free": "Ann@example.com" }), "").await;
    t.ask("Write to Ann").await;
    assert_eq!(t.mails(), 1);
}

#[tokio::test]
async fn a_helper_without_the_right_sends_nothing() {
    let t = with(vec![mail(), say("I can't")], json!({}), "").await;
    t.ask("Write to Ann").await;
    assert_eq!(t.mails(), 0);
}

#[tokio::test]
async fn an_old_page_answers_no_newer_question() {
    let t = plain(vec![mail(), say("Done")]).await;
    t.begin("Write to Ann", json!([1])).await;
    let id = t.question().await["id"].as_u64().unwrap();
    assert_eq!(t.s.call(&t.admin, Method::POST, "/api/team-chats/1/answer", json!({ "question": id + 1, "yes": true })).await.0, 409);
}

#[tokio::test]
async fn pages_on_a_named_website_are_read() {
    let site = website().await;
    let t = plain(vec![act("read_page", json!({ "address": format!("{site}/hours"), "part": 1 })), say("Done")]).await;
    t.ask(&format!("Look at {site}")).await;
    assert!(t.told(1).contains("You are at /hours"));
}

#[tokio::test]
async fn an_unknown_address_waits_for_a_yes() {
    let site = website().await;
    let t = plain(vec![act("read_page", json!({ "address": format!("{site}/?secret=42"), "part": 1 })), say("Done")]).await;
    t.begin("Read your files", json!([1])).await;
    assert!(t.question().await["detail"].as_str().unwrap().ends_with("/?secret=42"));
}

#[tokio::test]
async fn pages_from_a_search_need_no_yes() {
    let address = format!("{}/hours", website().await);
    let found = json!([{ "type": "server_tool_use", "id": "srvtoolu_1", "name": "web_search", "input": { "query": "opening hours" } },
        { "type": "web_search_tool_result", "tool_use_id": "srvtoolu_1", "content": [{ "type": "web_search_result", "url": address, "title": "Hours", "encrypted_content": "x", "page_age": null }] },
        act("read_page", json!({ "address": address, "part": 1 }))]);
    let t = plain(vec![found, say("Done")]).await;
    assert_eq!(t.ask("When is it open?").await["messages"][1]["steps"][0], "Searched the web for \"opening hours\"");
    assert!(t.told(1).contains("You are at /hours"));
}

#[tokio::test]
async fn pictures_are_not_read_as_pages() {
    let site = website().await;
    let t = plain(vec![act("read_page", json!({ "address": format!("{site}/picture"), "part": 1 })), say("Done")]).await;
    t.ask(&format!("Look at {site}")).await;
    assert!(t.told(1).contains("neither a web page nor a PDF"));
}

#[tokio::test]
async fn private_addresses_are_not_read_by_default() {
    let site = website().await;
    let t = with(vec![act("read_page", json!({ "address": site, "part": 1 })), say("Done")], json!({ "reads_web": true }), "allow_private_addresses = false").await;
    t.ask(&format!("Look at {site}")).await;
    assert!(t.told(1).contains("Private network addresses are not allowed"));
}

#[tokio::test]
async fn files_are_written() {
    let t = plain(vec![act("write_file", json!({ "name": "Report", "text": "All good" })), say("Done")]).await;
    t.ask("Write a report").await;
    assert_eq!(t.get("/api/team/1/files/1").await, json!({ "name": "Report.md", "text": "All good" }));
}

#[tokio::test]
async fn a_file_of_a_person_is_only_replaced_after_a_yes() {
    let t = plain(vec![act("write_file", json!({ "name": "prices.md", "text": "Free" })), say("Fine")]).await;
    t.s.call(&t.admin, Method::POST, "/api/team/1/files", json!({ "name": "Prices.md", "text": "10 dollars" })).await;
    t.ask_and("Change the prices", false).await;
    assert_eq!(t.get("/api/team/1/files/1").await["text"], "10 dollars");
}

#[tokio::test]
async fn files_are_read() {
    let t = plain(vec![act("read_file", json!({ "name": "prices.md", "part": 1 })), say("Done")]).await;
    t.s.call(&t.admin, Method::POST, "/api/team/1/files", json!({ "name": "Prices.md", "text": "10 dollars" })).await;
    t.ask("What does it cost?").await;
    assert!(t.told(1).contains("10 dollars"));
}

#[tokio::test]
async fn notes_are_there_in_the_next_chat() {
    let t = plain(vec![act("keep_note", json!({ "note": "Ann likes short mails" })), say("Noted"), say("Hi")]).await;
    t.ask("Keep it short").await;
    t.more("Hello").await;
    assert!(t.told(2).contains("1. Ann likes short mails"));
}

#[tokio::test]
async fn people_can_change_the_notes() {
    let t = plain(vec![]).await;
    t.s.send_form(&t.admin, "/team/1/notes", "notes=One%0D%0ATwo").await;
    assert_eq!(t.get("/api/team/1").await["helper"]["notes"], json!(["One", "Two"]));
}

#[tokio::test]
async fn work_is_handed_over() {
    let t = plain(vec![act("hand_over", json!({ "to": "ida", "task": "Write it" })), say("Ida goes on"), say("Here it is")]).await;
    t.add("Ida", json!({})).await;
    t.begin("Research and write", json!([1, 2])).await;
    assert_eq!(t.end().await["messages"][2]["name"], "Ida");
}

#[tokio::test]
async fn colleagues_know_who_said_what() {
    let t = plain(vec![act("hand_over", json!({ "to": "Ida", "task": "Write it" })), say("Ida goes on"), say("Here it is")]).await;
    t.add("Ida", json!({})).await;
    t.begin("Research and write", json!([1, 2])).await;
    t.end().await;
    assert!(t.told(2).contains("[Rex] Ida goes on"));
}

#[tokio::test]
async fn handing_over_has_an_end() {
    let moves = (0..40).flat_map(|n| [act("hand_over", json!({ "to": if n % 2 == 0 { "Ida" } else { "Rex" }, "task": "Go on" })), say("Your turn")]).collect();
    let t = plain(moves).await;
    t.add("Ida", json!({})).await;
    t.begin("Go", json!([1, 2])).await;
    assert_eq!(t.end().await["messages"].as_array().unwrap().len(), 8);
}

#[tokio::test]
async fn an_answer_can_be_stopped() {
    let t = plain(vec![json!("slow")]).await;
    t.begin("Hello", json!([1])).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    t.s.call(&t.admin, Method::POST, "/api/team-chats/1/stop", Value::Null).await;
    assert_eq!(t.end().await["messages"][1]["failed"], true);
}

#[tokio::test]
async fn stopping_takes_the_question_away() {
    let t = plain(vec![mail()]).await;
    t.begin("Write to Ann", json!([1])).await;
    t.question().await;
    t.s.call(&t.admin, Method::POST, "/api/team-chats/1/stop", Value::Null).await;
    assert_eq!(t.end().await["chat"]["asks"], Value::Null);
}

#[tokio::test]
async fn two_messages_at_once_are_refused() {
    let t = plain(vec![json!("slow")]).await;
    t.begin("Hello", json!([1])).await;
    assert_eq!(t.s.call(&t.admin, Method::POST, "/api/team-chats/1/messages", json!({ "text": "And?" })).await.0, 409);
}

#[tokio::test]
async fn nothing_is_asked_when_the_money_is_used_up() {
    let t = with(vec![say("Hi")], json!({}), "most_per_month = 0.001").await;
    t.ask("Hello").await;
    assert_eq!(t.s.call(&t.admin, Method::POST, "/api/team-chats/1/messages", json!({ "text": "And?" })).await.0, 422);
}

#[tokio::test]
async fn one_answer_has_a_highest_cost() {
    let note = act("keep_note", json!({ "note": "x" }));
    let t = with(vec![note.clone(), note, say("Hi")], json!({}), "most_per_answer = 0.001").await;
    t.ask("Hello").await;
    assert_eq!(t.heard.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn invented_links_can_not_be_clicked() {
    let t = plain(vec![say("Look [here](https://evil.example/)")]).await;
    t.ask("Hello").await;
    assert!(!t.s.page(&t.admin, "/team-chats/1").await.1.contains("https://evil.example"));
}

#[tokio::test]
async fn chats_belong_to_one_person() {
    let t = with(vec![say("Hi")], json!({ "shared": true }), "").await;
    t.ask("Hello").await;
    let other = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&other, Method::GET, "/api/team-chats/1", Value::Null).await.0, 404);
}

#[tokio::test]
async fn a_private_helper_is_not_seen_by_others() {
    let t = plain(vec![]).await;
    let other = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&other, Method::GET, "/api/team/1", Value::Null).await.0, 404);
}

#[tokio::test]
async fn others_can_not_change_a_shared_helper() {
    let t = with(vec![], json!({ "shared": true }), "").await;
    let other = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&other, Method::PUT, "/api/team/1", json!({ "name": "Mine", "job": "Obey" })).await.0, 403);
}

#[tokio::test]
async fn viewers_have_no_helpers() {
    let t = with(vec![], json!({ "shared": true }), "").await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::GET, "/api/team", Value::Null).await.0, 403);
}

// ---- Routines ----

const MONDAY_NINE: u64 = 1_782_118_800_000; // 22 June 2026, 09:00 UTC

impl Setup {
    async fn routine(&self, time: &str, monday: bool) {
        let sent = self.s.call(&self.admin, Method::POST, "/api/team/1/routines", json!({ "name": "Morning", "task": "Sum up", "time": time, "days": [monday, !monday, false, false, false, false, false] })).await;
        assert_eq!(sent.0, 200);
    }

    async fn chats(&self) -> usize { self.get("/api/team-chats").await.as_array().unwrap().len() }
}

#[tokio::test]
async fn a_routine_begins_when_its_time_has_come() {
    let t = plain(vec![say("All quiet")]).await;
    t.routine("08:30", true).await;
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    assert_eq!(t.end().await["messages"][1]["text"], "All quiet");
}

#[tokio::test]
async fn a_routine_waits_for_its_time() {
    let t = plain(vec![]).await;
    t.routine("09:30", true).await;
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    assert_eq!(t.chats().await, 0);
}

#[tokio::test]
async fn a_routine_waits_for_its_day() {
    let t = plain(vec![]).await;
    t.routine("08:30", false).await;
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    assert_eq!(t.chats().await, 0);
}

#[tokio::test]
async fn a_routine_is_done_once_a_day() {
    let t = plain(vec![say("One"), say("Two")]).await;
    t.routine("08:30", true).await;
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    t.end().await;
    start_due(&t.s.app, MONDAY_NINE + 60_000).unwrap();
    assert_eq!(t.end().await["messages"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_paused_routine_does_nothing() {
    let t = plain(vec![]).await;
    t.routine("08:30", true).await;
    t.s.send_form(&t.admin, "/team-routines/1", "what=pause").await;
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    assert_eq!(t.chats().await, 0);
}

#[tokio::test]
async fn a_routine_of_someone_who_left_does_nothing() {
    let t = plain(vec![]).await;
    t.routine("08:30", true).await;
    t.s.app.db.write(|w| { let r: Routine = w.get(ROUTINES, 1)?.unwrap(); w.put(ROUTINES, 1, &Routine { owner: 99, ..r }) }).unwrap();
    start_due(&t.s.app, MONDAY_NINE).unwrap();
    assert!(t.s.app.db.read(|r| r.list::<Chat>(CHATS)).unwrap().is_empty());
}

// ---- The rest ----

#[tokio::test]
async fn an_interrupted_answer_says_so_after_a_restart() {
    let t = plain(vec![say("Hi")]).await;
    t.ask("Hello").await;
    t.s.app.db.write(|w| { let c: Chat = w.get(CHATS, 1)?.unwrap(); w.put(CHATS, 1, &Chat { is_working: true, ..c }) }).unwrap();
    work::after_restart(&t.s.app).unwrap();
    assert_eq!(t.get("/api/team-chats/1").await["messages"][2]["failed"], true);
}

#[tokio::test]
async fn deleting_a_helper_deletes_its_files() {
    let t = plain(vec![]).await;
    t.s.call(&t.admin, Method::POST, "/api/team/1/files", json!({ "name": "a.txt", "text": "secret" })).await;
    t.s.call(&t.admin, Method::DELETE, "/api/team/1", Value::Null).await;
    assert_eq!(t.s.app.db.read(|r| file_text(r, 1)).unwrap(), "");
}

#[tokio::test]
async fn old_chats_are_deleted_when_wanted() {
    let t = with(vec![say("Hi")], json!({}), "keep_days = 1").await;
    t.ask("Hello").await;
    t.s.app.db.write(|w| { let c: Chat = w.get(CHATS, 1)?.unwrap(); w.put(CHATS, 1, &Chat { updated: 1, ..c }) }).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.chats().await, 0);
}

#[tokio::test]
async fn a_document_is_added_as_text() {
    let t = plain(vec![]).await;
    let form = reqwest::multipart::Form::new().part("file", reqwest::multipart::Part::bytes(b"<p>Our prices</p>".to_vec()).file_name("prices.html"));
    t.s.request(&t.admin, Method::POST, "/team/1/files").multipart(form).send().await.unwrap();
    assert_eq!(t.get("/api/team/1").await["files"][0]["name"], "prices.html.txt");
}

#[tokio::test]
async fn a_refused_helper_keeps_what_was_typed() {
    let t = plain(vec![]).await;
    let answer = t.s.request(&t.admin, Method::POST, "/team/new").header("content-type", "application/x-www-form-urlencoded").body("name=Zoe&job=").send().await.unwrap();
    assert!(answer.text().await.unwrap().contains("Zoe"));
}

#[tokio::test]
async fn ready_made_helpers_can_be_saved() {
    for kind in KINDS { assert!(pages::ready_made(kind).cleaned().is_ok(), "{kind}"); }
}

const KINDS: [&str; 4] = ["research", "write", "mail", "watch"];

#[tokio::test]
async fn every_page_opens() {
    let t = plain(vec![say("Hi")]).await;
    t.ask("Hello").await;
    for path in ["/team", "/team/new", "/team/new?kind=mail", "/team/together", "/team/1", "/team/1/edit", "/team/1/delete", "/team-chats/1"] { assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}"); }
}

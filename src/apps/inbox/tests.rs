use super::mails::{send_next, WAIT_MS};
use crate::mail::fake::{mail_server, Inbox};
use crate::now_ms;
use crate::tests::{server_with, Server};
use reqwest::Method;
use serde_json::{json, Value};

struct Setup { s: Server, admin: String, code: String, inbox: Inbox }

impl Setup {
    async fn with(settings: &str) -> Self {
        let (port, inbox) = mail_server().await;
        let s = server_with(&settings.replace("PORT", &port.to_string())).await;
        let admin = s.setup().await;
        let made = s.call(&admin, Method::POST, "/api/inbox/channels", json!({ "name": "Shop", "greeting": "We answer 9 to 17", "open": true })).await.1;
        Self { s, admin, code: format!("/talk/{}", made["code"].as_str().unwrap()), inbox }
    }

    async fn new() -> Self {
        Self::with("").await
    }

    async fn mailed() -> Self {
        Self::with("[server]\nsite = \"https://help.example\"\n[mail]\nserver = \"127.0.0.1\"\nport = PORT\nsecurity = \"none\"\nfrom = \"Test <hello@help.example>\"").await
    }

    /// Returns the status, the address it leads to, and the page.
    async fn form(&self, cookie: &str, path: &str, form: &str) -> (u16, String, String) {
        let request = self.s.request(cookie, Method::POST, path).header("content-type", "application/x-www-form-urlencoded");
        let answer = request.body(form.to_owned()).send().await.unwrap();
        let to = answer.headers().get("location").map_or("", |v| v.to_str().unwrap()).to_owned();
        (answer.status().as_u16(), to, answer.text().await.unwrap())
    }

    /// A visitor's first message. Returns the address of the conversation.
    async fn visitor(&self, email: &str) -> String {
        let (status, to, page) = self.form("", &self.code, &format!("name=Eve&email={email}&text=Is+it+open%3F")).await;
        assert_eq!(status, 303, "{page}");
        to
    }

    async fn answer(&self, text: &str) -> u16 {
        self.s.call(&self.admin, Method::POST, "/api/inbox/1/reply", json!({ "text": text })).await.0
    }

    async fn talk(&self) -> Value {
        self.s.call(&self.admin, Method::GET, "/api/inbox/1", Value::Null).await.1
    }

    async fn texts(&self) -> Vec<String> {
        self.talk().await["messages"].as_array().unwrap().iter().map(|m| m["text"].as_str().unwrap().to_owned()).collect()
    }
}

#[tokio::test]
async fn visitors_and_the_team_see_each_other() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    assert!(t.s.page(&t.admin, "/inbox/1/messages").await.1.contains("Is it open?"));
    t.answer("Yes, until five").await;
    assert!(t.s.page("", &format!("{at}/messages")).await.1.contains("Yes, until five"));
}

#[tokio::test]
async fn visitors_do_not_see_notes() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    t.s.call(&t.admin, Method::POST, "/api/inbox/1/reply", json!({ "text": "Difficult one", "note": true })).await;
    assert!(!t.s.page("", &format!("{at}/messages")).await.1.contains("Difficult one"));
}

#[tokio::test]
async fn a_note_is_not_an_answer() {
    let t = Setup::new().await;
    t.visitor("").await;
    t.s.call(&t.admin, Method::POST, "/api/inbox/1/reply", json!({ "text": "Hm", "note": true })).await;
    assert!(t.talk().await["talk"]["waiting"].is_u64());
}

#[tokio::test]
async fn whoever_answers_first_takes_it() {
    let t = Setup::new().await;
    t.visitor("").await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    t.s.call(&editor, Method::POST, "/api/inbox/1/reply", json!({ "text": "Yes" })).await;
    t.answer("And tomorrow").await;
    assert_eq!(t.talk().await["talk"]["owner"], 2);
}

#[tokio::test]
async fn a_closed_conversation_opens_when_they_write_again() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    t.form(&t.admin, "/inbox/1/reply", "text=Yes&how=close").await;
    assert_eq!(t.talk().await["talk"]["open"], false);
    t.form("", &at, "text=Thanks%21").await;
    assert_eq!(t.talk().await["talk"]["open"], true);
}

#[tokio::test]
async fn a_double_click_sends_once() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    for _ in 0..2 {
        assert_eq!(t.form("", &at, "text=Hello%3F").await.0, 303);
    }
    assert_eq!(t.texts().await, ["Is it open?", "Hello?"]);
}

#[tokio::test]
async fn nobody_can_flood_a_conversation() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    for i in 1..super::MOST_IN_A_ROW {
        assert_eq!(t.form("", &at, &format!("text={i}")).await.0, 303);
    }
    let (status, _, page) = t.form("", &at, "text=more").await;
    assert!(status == 422 && page.contains(">more</textarea>"));
    t.answer("Stop").await;
    assert_eq!(t.form("", &at, "text=more").await.0, 303);
}

#[tokio::test]
async fn programs_that_fill_in_everything_are_ignored() {
    let t = Setup::new().await;
    t.form("", &t.code, "text=Buy&website=spam").await;
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/inbox", Value::Null).await.1, json!([]));
}

#[tokio::test]
async fn a_wrong_email_keeps_the_message() {
    let t = Setup::new().await;
    let (status, _, page) = t.form("", &t.code, "email=eve&text=Long+story").await;
    assert!(status == 422 && page.contains(">Long story</textarea>"));
}

#[tokio::test]
async fn a_conversation_needs_its_secret() {
    let t = Setup::new().await;
    t.visitor("").await;
    assert_eq!(t.s.page("", &format!("{}/wrong/messages", t.code)).await.0, 404);
}

#[tokio::test]
async fn a_closed_channel_still_shows_old_conversations() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    t.s.call(&t.admin, Method::PUT, "/api/inbox/channels/1", json!({ "name": "Shop", "open": false })).await;
    assert_eq!((t.s.page("", &t.code).await.0, t.s.page("", &at).await.0), (404, 200));
}

#[tokio::test]
async fn deleting_a_conversation_ends_its_link() {
    let t = Setup::new().await;
    let at = t.visitor("").await;
    t.s.call(&t.admin, Method::DELETE, "/api/inbox/1", Value::Null).await;
    assert_eq!(t.s.page("", &at).await.0, 404);
}

#[tokio::test]
async fn deleting_a_channel_deletes_its_conversations() {
    let t = Setup::new().await;
    t.visitor("").await;
    t.form(&t.admin, "/inbox/channels/1/delete", "").await;
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/inbox", Value::Null).await.1, json!([]));
}

#[tokio::test]
async fn answers_are_emailed_when_nobody_reads_them() {
    let t = Setup::mailed().await;
    let at = t.visitor("eve%40people.example").await;
    t.answer("Yes, until five").await;
    assert!(!send_next(&t.s.app, now_ms()).await.unwrap(), "too early");
    assert!(send_next(&t.s.app, now_ms() + WAIT_MS).await.unwrap());
    let mails = t.inbox.lock().unwrap().clone();
    assert!(mails.len() == 1 && mails[0].1.contains("Yes, until five") && mails[0].1.contains(&format!("https://help.example{at}")), "{mails:?}");
}

#[tokio::test]
async fn an_emailed_answer_is_not_sent_again() {
    let t = Setup::mailed().await;
    t.visitor("eve%40people.example").await;
    t.answer("Yes").await;
    send_next(&t.s.app, now_ms() + WAIT_MS).await.unwrap();
    assert!(!send_next(&t.s.app, now_ms() + 10 * WAIT_MS).await.unwrap());
}

#[tokio::test]
async fn no_email_when_they_saw_the_answer() {
    let t = Setup::mailed().await;
    let at = t.visitor("eve%40people.example").await;
    t.answer("Yes").await;
    t.s.page("", &format!("{at}/messages")).await;
    assert!(!send_next(&t.s.app, now_ms() + WAIT_MS).await.unwrap());
}

#[tokio::test]
async fn a_refused_address_is_shown() {
    let t = Setup::mailed().await;
    t.visitor("refused%40people.example").await;
    t.answer("Yes").await;
    send_next(&t.s.app, now_ms() + WAIT_MS).await.unwrap();
    assert!(t.s.page(&t.admin, "/inbox/1").await.1.contains("no such person"));
}

#[tokio::test]
async fn a_saved_answer_fills_the_text_field() {
    let t = Setup::new().await;
    t.visitor("").await;
    t.form(&t.admin, "/inbox/answers/new", "name=Hours&text=We+open+at+nine").await;
    assert!(t.s.page(&t.admin, "/inbox/1?answer=1").await.1.contains(">We open at nine</textarea>"));
}

#[tokio::test]
async fn viewers_cannot_read_messages() {
    let t = Setup::new().await;
    t.visitor("").await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    for path in ["/inbox", "/inbox/1", "/inbox/1/messages", "/inbox/channels", "/inbox/answers", "/api/inbox/1"] {
        assert_eq!(t.s.page(&viewer, path).await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn other_websites_cannot_show_the_inbox() {
    let t = Setup::with("[server]\nwebsites = [\"https://shop.example\"]").await;
    t.visitor("").await;
    let answer = t.s.request(&t.admin, Method::GET, "/inbox/1").send().await.unwrap();
    assert!(answer.headers()["content-security-policy"].to_str().unwrap().ends_with("frame-ancestors 'self'"));
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::new().await;
    let at = t.visitor("eve%40people.example").await;
    t.form(&t.admin, "/inbox/answers/new", "name=Hours&text=Nine").await;
    for path in ["/inbox", "/inbox?show=open", "/inbox?show=mine", "/inbox?show=closed", "/inbox/1", "/inbox/1/delete", "/inbox/answers", "/inbox/answers/new",
        "/inbox/answers/1", "/inbox/channels", "/inbox/channels/new", "/inbox/channels/1", "/inbox/channels/1/delete", &t.code, &at] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

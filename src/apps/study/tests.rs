use super::cards::{Learned, Mark};
use super::*;
use crate::tests::{listen, server_with, Server};
use axum::http::StatusCode;
use reqwest::Method;
use std::sync::Mutex;
use std::time::Duration;

type Heard = Arc<Mutex<Vec<Value>>>;

fn say(text: &str) -> Value { json!({ "type": "text", "text": text }) }

fn three_cards() -> Value {
    let card = |q: &str, a: &str| json!({ "question": q, "answer": a, "wrong": ["Red", "Blue", "Green"], "why": "It says so", "passage": 1 });
    say(&json!({ "cards": [card("What costs 40 dollars?", "A repair"), card("How long does it take?", "Two days"), card("Who pays?", "The owner")] }).to_string())
}

/// A server that answers like Claude, but follows a list.
async fn ai(moves: Vec<Value>) -> (String, Heard) {
    let heard: Heard = Default::default();
    let kept = heard.clone();
    let answer = move |Json(asked): Json<Value>| async move {
        let n = { let mut kept = kept.lock().unwrap(); kept.push(asked); kept.len() - 1 };
        let Some(part) = moves.get(n).cloned() else { return (StatusCode::BAD_REQUEST, Json(json!({ "type": "error", "error": { "type": "invalid_request_error", "message": "The list is over" } }))) };
        let stop = if part["type"] == "tool_use" { "tool_use" } else { "end_turn" };
        (StatusCode::OK, Json(json!({ "id": format!("msg_{n}"), "type": "message", "role": "assistant", "model": "test", "stop_reason": stop, "stop_sequence": null, "content": [part], "usage": { "input_tokens": 1000, "output_tokens": 100 } })))
    };
    (format!("http://{}", listen(Router::new().fallback(answer)).await), heard)
}

struct Setup { s: Server, admin: String, heard: Heard }

/// A shared notebook with one text, whose AI follows the list.
async fn with_limits(moves: Vec<Value>, limits: &str) -> Setup {
    let (url, heard) = ai(moves).await;
    let s = server_with(&format!("[study]\n{limits}\n[ai]\nbase_url = \"{url}\"\n")).await;
    let admin = s.setup().await;
    assert_eq!(s.call(&admin, Method::POST, "/api/study", json!({ "name": "Workshop", "shared": true })).await.0, 200);
    s.call(&admin, Method::POST, "/api/study/1/texts", json!({ "name": "Prices", "text": "A repair costs 40 dollars and takes two days." })).await;
    Setup { s, admin, heard }
}

async fn with(moves: Vec<Value>) -> Setup { with_limits(moves, "").await }

impl Setup {
    async fn ask_as(&self, who: &str, more: Value) -> (u16, Value) {
        let mut asked = json!({ "question": "What does a repair cost?" });
        asked.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let answer = self.s.call(who, Method::POST, "/api/study/1/ask", asked).await;
        (answer.0, answer.1)
    }
    async fn ask(&self) -> (u16, Value) { self.ask_as(&self.admin, json!({})).await }
    async fn form(&self, path: &str, form: &'static str) -> (u16, String) { self.s.send_form(&self.admin, path, form).await }
    async fn page(&self, path: &str) -> String { self.s.page(&self.admin, path).await.1 }
    async fn show(&self) -> Value { self.s.call(&self.admin, Method::GET, "/api/study/1", Value::Null).await.1 }

    /// The notebook once nothing is being written any more.
    async fn finished(&self) -> Value {
        for _ in 0..200 {
            let all = self.show().await;
            if all["book"]["is_making"] == false && all["notes"].as_array().unwrap().iter().all(|n| n["is_writing"] == false) { return all }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("writing never ended")
    }

    async fn with_cards(self) -> Self {
        self.form("/study/1/cards", "number=10&doc=1").await;
        self.finished().await;
        self
    }
}

// ---- Questions ----

#[tokio::test]
async fn answers_carry_their_sources() {
    let t = with(vec![say("40 dollars [1].")]).await;
    assert_eq!(t.ask().await.1["sources"][0]["name"], "Prices");
}

#[tokio::test]
async fn the_ai_can_search_again() {
    let t = with(vec![json!({ "type": "tool_use", "id": "toolu_1", "name": "search_sources", "input": { "words": "repair days" } }), say("Two days [1].")]).await;
    t.ask().await;
    assert!(t.heard.lock().unwrap()[1]["messages"][2].to_string().contains("takes two days"));
}

#[tokio::test]
async fn a_lesson_does_not_give_the_answer_away() {
    let t = with(vec![say("What do you think?")]).await;
    t.ask_as(&t.admin, json!({ "tutor": true })).await;
    assert!(t.heard.lock().unwrap()[0]["system"].to_string().contains("patient tutor"));
}

#[tokio::test]
async fn a_conversation_goes_on() {
    let t = with(vec![say("40 dollars [1]."), say("Yes")]).await;
    t.ask().await;
    t.ask_as(&t.admin, json!({ "thread": 1 })).await;
    assert_eq!(t.heard.lock().unwrap()[1]["messages"][1]["role"], "assistant");
}

#[tokio::test]
async fn a_failed_answer_is_marked() {
    assert_eq!(with(vec![]).await.ask().await.1["failed"], true);
}

#[tokio::test]
async fn questions_of_others_are_not_shown() {
    let t = with(vec![say("40 dollars")]).await;
    t.ask().await;
    let other = t.s.add_user(&t.admin, "admin").await;
    assert_eq!(t.s.page(&other, "/study/1/threads/1").await.0, 404);
}

#[tokio::test]
async fn it_stops_at_the_limit_of_the_day() {
    let t = with_limits(vec![say("40 dollars"), say("40 dollars")], "most_per_day = 1").await;
    t.ask().await;
    assert_eq!(t.ask().await.0, 422);
}

#[tokio::test]
async fn it_stops_when_the_money_is_used() {
    let t = with_limits(vec![say("40 dollars"), say("40 dollars")], "most_per_month = 0.001").await;
    t.ask().await;
    assert_eq!(t.ask().await.0, 422);
}

// ---- Who may do what ----

#[tokio::test]
async fn private_notebooks_are_hidden_from_admins_too() {
    let t = with(vec![]).await;
    let other = t.s.add_user(&t.admin, "admin").await;
    t.form("/study/1/edit", "name=Workshop").await;
    assert_eq!(t.s.page(&other, "/study/1").await.0, 404);
}

#[tokio::test]
async fn viewers_can_ask_in_shared_notebooks() {
    let t = with(vec![say("40 dollars")]).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.ask_as(&viewer, json!({})).await.0, 200);
}

#[tokio::test]
async fn viewers_cannot_add_documents() {
    let t = with(vec![]).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::POST, "/api/study/1/texts", json!({ "name": "A", "text": "B" })).await.0, 403);
}

#[tokio::test]
async fn only_the_owner_can_delete_a_notebook() {
    let t = with(vec![]).await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&editor, Method::DELETE, "/api/study/1", Value::Null).await.0, 422);
}

#[tokio::test]
async fn only_the_owner_can_make_it_private() {
    let t = with(vec![]).await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.send_form(&editor, "/study/1/edit", "name=Workshop").await.0, 422);
}

// ---- Notes ----

#[tokio::test]
async fn a_note_is_written_from_the_chosen_documents() {
    let t = with(vec![say("## Prices\n\n40 dollars [1].")]).await;
    t.form("/study/1/notes", "kind=Summary&wish=&doc=1").await;
    assert_eq!(t.finished().await["notes"][0]["sources"][0]["name"], "Prices");
}

#[tokio::test]
async fn a_note_needs_a_document() {
    assert_eq!(with(vec![]).await.form("/study/1/notes", "kind=Summary&wish=").await.0, 422);
}

#[tokio::test]
async fn a_failed_note_says_why() {
    let t = with(vec![]).await;
    t.form("/study/1/notes", "kind=Summary&wish=&doc=1").await;
    assert_ne!(t.finished().await["notes"][0]["problem"], "");
}

#[tokio::test]
async fn an_answer_can_be_kept_as_a_note() {
    let t = with(vec![say("40 dollars [1].")]).await;
    t.ask().await;
    t.form("/study/1/threads/1/keep", "turn=0").await;
    assert_eq!(t.show().await["notes"][0]["title"], "What does a repair cost?");
}

#[tokio::test]
async fn notes_show_no_links_or_pictures() {
    let t = with(vec![]).await;
    t.form("/study/1/notes/new", "title=A&text=%5Bhere%5D(https%3A%2F%2Fbad.example)+!%5Bx%5D(https%3A%2F%2Fbad.example%2Fp.png)").await;
    assert!(!t.page("/study/1/notes/1").await.contains("bad.example"));
}

#[tokio::test]
async fn html_in_a_note_is_only_text() {
    let t = with(vec![]).await;
    t.form("/study/1/notes/new", "title=A&text=%3Cb+id%3Dx%3EHi").await;
    assert!(t.page("/study/1/notes/1").await.contains("&lt;b id=x&gt;"));
}

#[tokio::test]
async fn a_downloaded_note_names_its_sources() {
    let t = with(vec![say("40 dollars [1].")]).await;
    t.ask().await;
    t.form("/study/1/threads/1/keep", "turn=0").await;
    assert!(t.page("/study/1/notes/1/file").await.contains("1. Prices"));
}

#[tokio::test]
async fn a_note_can_become_a_document() {
    let t = with(vec![]).await;
    t.form("/study/1/notes/new", "title=Rules&text=Be+kind").await;
    t.form("/study/1/notes/1", "what=source").await;
    assert_eq!(t.show().await["documents"].as_array().unwrap().len(), 2);
}

// ---- Cards ----

#[tokio::test]
async fn cards_are_made_with_their_source() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    assert_eq!(t.show().await["cards"][2]["source"]["name"], "Prices");
}

#[tokio::test]
async fn the_ai_hears_which_cards_are_there() {
    let t = with(vec![three_cards(), three_cards()]).await.with_cards().await.with_cards().await;
    assert!(t.heard.lock().unwrap()[1]["messages"].to_string().contains("- Who pays?"));
}

#[tokio::test]
async fn a_wrong_choice_is_shown_as_wrong() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    assert!(t.page("/study/1/practice?card=1&choice=Red").await.contains("Not right"));
}

#[tokio::test]
async fn a_known_card_is_done_for_today() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    t.form("/study/1/practice", "card=1&mark=good").await;
    assert!(t.page("/study/1/practice").await.contains("How long does it take?"));
}

#[tokio::test]
async fn progress_belongs_to_one_person() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    t.form("/study/1/practice", "card=1&mark=good").await;
    let other = t.s.add_user(&t.admin, "viewer").await;
    assert!(t.s.page(&other, "/study/1/practice").await.1.contains("What costs 40 dollars?"));
}

#[tokio::test]
async fn cards_of_other_notebooks_cannot_be_marked() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    t.form("/study/new", "name=Other").await;
    assert_eq!(t.form("/study/2/practice", "card=1&mark=good").await.0, 404);
}

#[tokio::test]
async fn only_the_owner_sees_how_others_are_doing() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    t.form("/study/1/practice", "card=1&mark=good").await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert!(!t.s.page(&editor, "/study/1/cards").await.1.contains("How it is going"));
}

#[tokio::test]
async fn cards_can_be_downloaded() {
    let t = with(vec![three_cards()]).await.with_cards().await;
    assert!(t.page("/study/1/cards/file").await.contains("\"Who pays?\",\"The owner\""));
}

#[tokio::test]
async fn a_rejected_card_keeps_what_was_typed() {
    let t = with(vec![]).await;
    let answer = t.s.request(&t.admin, Method::POST, "/study/1/cards/new").header("content-type", "application/x-www-form-urlencoded").body("question=Why+so%3F&answer=").send().await.unwrap();
    assert!(answer.text().await.unwrap().contains("Why so?"));
}

fn after(marks: &[Mark]) -> Learned { marks.iter().fold(Learned::default(), |l, m| l.next(*m, 100, 0)) }

#[test]
fn known_cards_come_back_later_and_later() {
    let days: Vec<u32> = (1..=4).map(|n| after(&[Mark::Good; 4][..n]).days).collect();
    assert_eq!(days, [1, 3, 7, 16]);
}

#[test]
fn missed_cards_come_back_today() {
    assert_eq!(after(&[Mark::Good, Mark::Good, Mark::Again]).due, 100);
}

#[test]
fn easy_cards_wait_longer() {
    assert!(after(&[Mark::Easy]).days > after(&[Mark::Good]).days);
}

// ---- The rest ----

#[tokio::test]
async fn every_page_opens() {
    let t = with(vec![three_cards(), say("40 dollars [1].")]).await.with_cards().await;
    t.ask().await;
    t.form("/study/1/threads/1/keep", "turn=0").await;
    for path in ["", "/new", "/1", "/1/edit", "/1/delete", "/1/threads/1", "/1/documents", "/1/documents/1", "/1/notes", "/1/notes/new", "/1/notes/1", "/1/notes/1/edit", "/1/cards", "/1/cards/new", "/1/cards/1", "/1/practice"] {
        assert_eq!(t.s.page(&t.admin, &format!("/study{path}")).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn work_that_was_cut_off_can_be_started_again() {
    let t = with(vec![]).await;
    t.s.app.db.write(|w| { let b: Book = w.get(BOOKS, 1)?.unwrap(); w.put(BOOKS, 1, &Book { is_making: true, ..b }) }).unwrap();
    after_restart(&t.s.app).unwrap();
    assert_eq!(t.show().await["book"]["is_making"], false);
}

#[tokio::test]
async fn deleting_a_notebook_leaves_nothing() {
    let t = with(vec![three_cards(), say("40 dollars [1].")]).await.with_cards().await;
    t.ask().await;
    t.form("/study/1/practice", "card=1&mark=good").await;
    t.form("/study/1/delete", "").await;
    let left = t.s.app.db.read(|r| Ok((r.list::<Thread>(THREADS)?.len() + r.list::<Card>(CARDS)?.len(), r.0.open_table(LEARNED)?.iter()?.count() + r.0.open_table(PASSAGES)?.iter()?.count()))).unwrap();
    assert_eq!(left, (0, 0));
}

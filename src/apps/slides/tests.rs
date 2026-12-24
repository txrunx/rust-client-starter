use super::*;
use crate::tests::{listen, server_with, Server};
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use std::io::Read;

struct Setup { s: Server, admin: String }

/// The AI always answers with this.
async fn with(answer: Value) -> Setup {
    let answer = json!({ "id": "msg_1", "type": "message", "role": "assistant", "model": "test", "stop_reason": "end_turn", "stop_sequence": null, "content": [{ "type": "text", "text": answer.to_string() }], "usage": { "input_tokens": 1000, "output_tokens": 1000 } });
    let ai = listen(Router::new().fallback(move || async move { Json(answer) })).await;
    let s = server_with(&format!("[ai]\nbase_url = \"http://{ai}\"\n[slides]\nmost_per_month = 0.01\n")).await;
    let admin = s.setup().await;
    Setup { s, admin }
}

fn written(text: &str) -> Value { json!({ "slides": [{ "kind": "points", "title": "Sales", "text": text, "more": "", "notes": "Say hello" }] }) }

impl Setup {
    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) { let r = self.s.call(&self.admin, method, path, body).await; (r.0, r.1) }
    async fn page(&self, path: &str) -> (u16, String) { self.s.page(&self.admin, path).await }
    async fn deck(&self, text: &str) { assert_eq!(self.call(Method::POST, "/api/slides", json!({ "name": "Our year", "text": text })).await.0, 200); }
    async fn file(&self, path: &str) -> Vec<u8> { self.s.request(&self.admin, Method::GET, path).send().await.unwrap().bytes().await.unwrap().to_vec() }
    /// Lets the AI write, and waits for it.
    async fn write(&self, source: &str) -> (u16, Value) {
        let made = self.call(Method::POST, "/api/slides", json!({ "name": "Our year", "text": source, "write": { "count": 5, "wish": "Sales" } })).await;
        if made.0 != 200 { return made }
        self.ready(made.1["id"].as_u64().unwrap()).await
    }
    async fn ready(&self, id: u64) -> (u16, Value) {
        for _ in 0..200 {
            let now = self.call(Method::GET, &format!("/api/slides/{id}"), Value::Null).await;
            if now.1["is_writing"] == false { return now }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the AI is not ready");
    }
    async fn design(&self, form: Form) -> u16 { self.s.request(&self.admin, Method::POST, "/slides/design").multipart(form).send().await.unwrap().status().as_u16() }
}

const TEXT: &str = "# Our year\nWhat went well\n# Orders\n- More orders\n- Fewer returns\n# Prices\nItem | Price\nChair | 40";

fn inside(file: &[u8], name: &str) -> String {
    let mut out = String::new();
    zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap().by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn logo() -> Part {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(60, 30, image::Rgb([200, 30, 30])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    Part::bytes(out.into_inner()).file_name("logo.png")
}

#[test]
fn headings_begin_new_slides() { assert_eq!(from_text(TEXT).len(), 3); }

#[test]
fn rows_with_lines_between_become_a_table() { assert_eq!(from_text(TEXT)[2].kind, Kind::Table); }

#[test]
fn without_headings_empty_lines_begin_slides() { assert_eq!(from_text("Our year\n\nOrders\nMore orders")[1].title, "Orders"); }

#[tokio::test]
async fn a_powerpoint_file_has_the_text() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    assert!(inside(&t.file("/slides/1/file.pptx").await, "ppt/slides/slide2.xml").contains("<a:t>Fewer returns</a:t>"));
}

#[tokio::test]
async fn signs_do_not_break_the_powerpoint_file() {
    let t = with(Value::Null).await;
    t.deck("# Smith & Sons <new>").await;
    assert!(inside(&t.file("/slides/1/file.pptx").await, "ppt/slides/slide1.xml").contains("Smith &amp; Sons &lt;new&gt;"));
}

#[tokio::test]
async fn a_pdf_has_a_page_for_each_slide() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    let pdf = t.file("/slides/1/file.pdf").await;
    assert!(String::from_utf8_lossy(&pdf).contains("/Count 3"));
}

#[tokio::test]
async fn a_pdf_with_unknown_letters_is_refused() {
    let t = with(Value::Null).await;
    t.deck("# 你好").await;
    assert_eq!(t.page("/slides/1/file.pdf").await.0, 422);
}

#[tokio::test]
async fn the_ai_writes_slides() {
    let t = with(written("More orders")).await;
    assert_eq!(t.write("We had more orders").await.1["slides"][0]["text"], "More orders");
}

#[tokio::test]
async fn a_made_up_number_is_shown() {
    let t = with(written("4,711 orders")).await;
    t.write("We had more orders").await;
    assert!(t.page("/slides/1").await.1.contains("Not in your text, so check: 4,711"));
}

#[tokio::test]
async fn slides_without_a_source_have_a_warning() {
    let t = with(written("More orders")).await;
    t.write("").await;
    assert!(t.page("/slides/1").await.1.contains("Check every fact"));
}

#[tokio::test]
async fn a_useless_answer_is_explained() {
    let t = with(json!({ "slides": [] })).await;
    assert_eq!(t.write("Text").await.1["problem"], "The AI wrote no slides. Try again");
}

#[tokio::test]
async fn the_ai_stops_at_the_monthly_limit() {
    let t = with(written("More orders")).await;
    t.write("Text").await;
    assert_eq!(t.write("Text").await.0, 422);
}

#[tokio::test]
async fn the_ai_changes_one_slide() {
    let t = with(json!({ "kind": "points", "title": "Shorter", "text": "One", "more": "", "notes": "" })).await;
    t.deck(TEXT).await;
    t.s.send_form(&t.admin, "/slides/1/2/ai", "wish=shorter").await;
    assert_eq!(t.ready(1).await.1["slides"][1]["title"], "Shorter");
}

#[tokio::test]
async fn nobody_changes_slides_while_the_ai_writes() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    t.s.app.db.write(|w| { let d: Deck = w.get(DECKS, 1)?.unwrap(); w.put(DECKS, 1, &Deck { is_writing: true, ..d }) }).unwrap();
    assert_eq!(t.s.send_form(&t.admin, "/slides/1/2/delete", "").await.0, 422);
}

#[tokio::test]
async fn a_restart_ends_unfinished_writing() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    t.s.app.db.write(|w| { let d: Deck = w.get(DECKS, 1)?.unwrap(); w.put(DECKS, 1, &Deck { is_writing: true, ..d }) }).unwrap();
    after_restart(&t.s.app).unwrap();
    assert_eq!(t.ready(1).await.1["is_writing"], false);
}

#[tokio::test]
async fn a_slide_moves_up() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    t.s.send_form(&t.admin, "/slides/1/2/move", "to=up").await;
    assert_eq!(t.ready(1).await.1["slides"][0]["title"], "Orders");
}

#[tokio::test]
async fn a_new_slide_comes_after_the_chosen_one() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    t.s.send_form(&t.admin, "/slides/1/new?after=1", "kind=quote&title=New&text=Yes").await;
    assert_eq!(t.ready(1).await.1["slides"][1]["title"], "New");
}

#[tokio::test]
async fn an_empty_slide_is_refused_and_keeps_what_was_typed() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    let answer = t.s.request(&t.admin, Method::POST, "/slides/1/2").header("content-type", "application/x-www-form-urlencoded").body("notes=Keep+me").send().await.unwrap();
    assert!(answer.text().await.unwrap().contains("Keep me"));
}

#[tokio::test]
async fn saving_a_slide_clears_the_doubts() {
    let t = with(written("4,711 orders")).await;
    t.write("We had more orders").await;
    t.s.send_form(&t.admin, "/slides/1/1", "kind=points&title=Sales&text=4,711+orders").await;
    assert_eq!(t.ready(1).await.1["slides"][0]["doubts"], json!([]));
}

#[tokio::test]
async fn others_do_not_see_a_private_presentation() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    let other = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.page(&other, "/slides/1").await.0, 404);
}

#[tokio::test]
async fn a_viewer_can_not_change_a_shared_presentation() {
    let t = with(Value::Null).await;
    t.call(Method::POST, "/api/slides", json!({ "name": "Our year", "text": TEXT, "shared": true })).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.send_form(&viewer, "/slides/1/2/delete", "").await.0, 403);
}

#[tokio::test]
async fn a_link_shows_the_slides_but_not_the_notes() {
    let t = with(written("More orders")).await;
    t.write("Text").await;
    t.s.send_form(&t.admin, "/slides/1/link", "").await;
    let link = t.ready(1).await.1["link"].as_str().unwrap().to_owned();
    let (_, page) = t.s.page("", &format!("/show/{link}")).await;
    assert!(page.contains("More orders") && !page.contains("Say hello"));
}

#[tokio::test]
async fn a_stopped_link_shows_nothing() {
    let t = with(Value::Null).await;
    t.deck(TEXT).await;
    t.s.send_form(&t.admin, "/slides/1/link", "").await;
    let link = t.ready(1).await.1["link"].as_str().unwrap().to_owned();
    t.s.send_form(&t.admin, "/slides/1/link", "").await;
    assert_eq!(t.s.page("", &format!("/show/{link}")).await.0, 404);
}

#[tokio::test]
async fn the_logo_is_in_the_powerpoint_file() {
    let t = with(Value::Null).await;
    t.design(Form::new().text("color", "#aa2222").text("foot", "Harbour").part("logo", logo())).await;
    t.deck(TEXT).await;
    assert!(inside(&t.file("/slides/1/file.pptx").await, "ppt/slides/_rels/slide1.xml.rels").contains("media/logo.jpeg"));
}

#[tokio::test]
async fn a_wrong_colour_is_refused() {
    let t = with(Value::Null).await;
    assert_eq!(t.design(Form::new().text("color", "red\"/>").text("foot", "")).await, 422);
}

#[tokio::test]
async fn an_editor_can_not_change_the_design() {
    let t = with(Value::Null).await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.page(&editor, "/slides/design").await.0, 403);
}

#[tokio::test]
async fn a_document_becomes_slides() {
    let t = with(Value::Null).await;
    let form = Form::new().text("name", "Notes").text("how", "mine").part("file", Part::bytes(TEXT.as_bytes().to_vec()).file_name("notes.md"));
    t.s.request(&t.admin, Method::POST, "/slides/new").multipart(form).send().await.unwrap();
    assert_eq!(t.ready(1).await.1["slides"][1]["title"], "Orders");
}

use super::*;
use crate::tests::{listen, server_with, Server};
use reqwest::Method;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Setup { s: Server, admin: String }

fn reply(answer: &Value) -> Value {
    json!({ "id": "msg_1", "type": "message", "role": "assistant", "model": "test", "stop_reason": "end_turn", "stop_sequence": null, "content": [{ "type": "text", "text": answer.to_string() }], "usage": { "input_tokens": 1000, "output_tokens": 1000 } })
}

/// The AI gives these answers one after the other, and then always the last one.
async fn with(answers: Vec<Value>) -> Setup {
    let count = Arc::new(AtomicUsize::new(0));
    let ai = listen(Router::new().fallback(move || { let n = count.fetch_add(1, Ordering::SeqCst).min(answers.len() - 1); let a = reply(&answers[n]); async move { Json(a) } })).await;
    let s = server_with(&format!("[ai]\nbase_url = \"http://{ai}\"\n[cad]\nmost_per_month = 0.02\n")).await;
    let admin = s.setup().await;
    Setup { s, admin }
}

async fn setup() -> Setup { with(vec![json!({})]).await }

fn block(width: &str) -> Value { json!({ "name": "Block", "cut": false, "kind": "block", "toward": "up", "repeat": "once", "fields": [{ "field": "width", "value": width }, { "field": "depth", "value": "20" }, { "field": "height", "value": "5" }] }) }
fn written(width: &str) -> Value { json!({ "name": "Plate", "note": "A plate.", "sizes": [{ "name": "width", "value": "40", "note": "" }], "steps": [block(width)] }) }

impl Setup {
    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) { let r = self.s.call(&self.admin, method, path, body).await; (r.0, r.1) }
    async fn page(&self, path: &str) -> (u16, String) { self.s.page(&self.admin, path).await }
    async fn form(&self, path: &str, body: &'static str) -> u16 { self.s.send_form(&self.admin, path, body).await.0 }
    async fn file(&self, path: &str) -> (u16, Vec<u8>) { let r = self.s.request(&self.admin, Method::GET, path).send().await.unwrap(); (r.status().as_u16(), r.bytes().await.unwrap().to_vec()) }
    async fn part(&self, draft: &str) { assert_eq!(self.call(Method::POST, "/api/parts", json!({ "name": "My part", "draft": draft })).await.0, 200); }
    async fn now(&self) -> Value { self.call(Method::GET, "/api/parts/1", Value::Null).await.1 }
    /// Waits until the AI is ready.
    async fn ready(&self) -> Value {
        for _ in 0..200 {
            let now = self.now().await;
            if now["is_writing"] == false { return now }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the AI is not ready");
    }
    async fn written(&self) -> Value { assert_eq!(self.call(Method::POST, "/api/parts", json!({ "wish": "A plate" })).await.0, 200); self.ready().await }
    /// A plate whose width customers can choose from 20 to 300.
    async fn shown(&self) -> String {
        self.part("plate").await;
        assert_eq!(self.form("/parts/1/link", "to=keep&shows_price=on").await, 303);
        format!("/part/{}", self.now().await["link"].as_str().unwrap())
    }
    async fn asked(&self, body: &'static str) -> u16 { let at = self.shown().await; self.s.send_form("", &at, body).await.0 }
}

#[test]
fn every_draft_can_be_built() { for d in drafts() { assert!(shape::build(&d.sizes, &d.steps).is_ok_and(|s| s.pieces == 1), "{}", d.name); } }

#[test]
fn every_draft_works_with_its_smallest_and_largest_sizes() {
    for d in drafts() {
        for size in d.sizes.iter().filter(|s| !s.low.is_empty()) {
            for value in [&size.low, &size.high] {
                let sizes: Vec<Size> = d.sizes.iter().map(|s| if s.name == size.name { Size { value: value.clone(), ..s.clone() } } else { s.clone() }).collect();
                if let Err(e) = shape::build(&sizes, &d.steps) { panic!("{} with {} {value}: {e}", d.name, size.name) }
            }
        }
    }
}

#[test]
fn names_are_shown_with_spaces() { assert_eq!(spoken("wall_thickness"), "Wall thickness"); }

#[tokio::test]
async fn a_part_begins_with_a_draft() { let s = setup().await; s.part("box").await; assert_eq!(s.now().await["steps"].as_array().unwrap().len(), 2); }

#[tokio::test]
async fn a_part_can_be_checked() { let s = setup().await; s.part("box").await; assert_eq!(s.call(Method::GET, "/api/parts/1/check", Value::Null).await.1["size_mm"], json!([80.0, 60.0, 40.0])); }

#[tokio::test]
async fn a_part_that_cant_be_built_is_refused() {
    let s = setup().await;
    s.part("box").await;
    assert_eq!(s.call(Method::PUT, "/api/parts/1", json!({ "sizes": [] })).await.0, 422);
}

#[tokio::test]
async fn viewers_cant_change_parts() {
    let s = setup().await;
    s.part("box").await;
    let viewer = s.s.add_user(&s.admin, "viewer").await;
    assert_eq!(s.s.call(&viewer, Method::PUT, "/api/parts/1", json!({ "name": "Mine" })).await.0, 403);
}

#[tokio::test]
async fn sizes_are_changed_on_the_page() { let s = setup().await; s.part("spacer").await; s.form("/parts/1/values", "size_height=30").await; assert_eq!(s.now().await["sizes"][2]["value"], "30"); }

#[tokio::test]
async fn a_wrong_size_stays_in_the_form() {
    let s = setup().await;
    s.part("spacer").await;
    let r = s.s.request(&s.admin, Method::POST, "/parts/1/values").header("content-type", "application/x-www-form-urlencoded").body("size_height=tall").send().await.unwrap();
    assert!(r.text().await.unwrap().contains("value=\"tall\""));
}

#[tokio::test]
async fn a_step_is_added_on_the_page() { let s = setup().await; s.part("spacer").await; s.form("/parts/1/steps/new", "kind=ball&across=20&z=12").await; assert_eq!(s.now().await["steps"][1]["kind"], "ball"); }

#[tokio::test]
async fn steps_can_be_moved() { let s = setup().await; s.part("lid").await; s.form("/parts/1/steps/2/move", "to=up").await; assert_eq!(s.now().await["steps"][0]["name"], "Rim that goes in"); }

#[tokio::test]
async fn a_part_can_be_copied() { let s = setup().await; s.part("lid").await; s.form("/parts/1/copy", "").await; assert!(s.page("/parts").await.1.contains("My part (copy)")); }

#[tokio::test]
async fn the_page_shows_what_a_printer_needs() { let s = setup().await; s.part("hook").await; assert!(s.page("/parts/1").await.1.contains("on its left side")); }

#[tokio::test]
async fn every_kind_of_step_has_a_form() {
    let s = setup().await;
    s.part("plate").await;
    for kind in ["block", "round", "tube", "ball", "sides", "slot", "ramp", "outline", "text", "screw"] { assert!(s.page(&format!("/parts/1/steps/new?kind={kind}")).await.1.contains("It points"), "{kind}"); }
}

#[tokio::test]
async fn an_stl_file_can_be_saved() { let s = setup().await; s.part("box").await; assert!(s.file("/parts/1/file.stl").await.1.len() > 1000); }

#[tokio::test]
async fn a_drawing_can_be_saved() { let s = setup().await; s.part("box").await; assert!(s.file("/parts/1/file.pdf").await.1.starts_with(b"%PDF")); }

#[tokio::test]
async fn only_flat_parts_are_saved_for_cutting() { let s = setup().await; s.part("box").await; assert_eq!(s.file("/parts/1/file.dxf").await.0, 422); }

#[tokio::test]
async fn a_picture_can_be_turned() { let s = setup().await; s.part("box").await; assert_ne!(s.file("/parts/1/picture.png?turn=0").await.1, s.file("/parts/1/picture.png?turn=60").await.1); }

#[tokio::test]
async fn the_ai_builds_a_part() { let s = with(vec![written("width")]).await; assert_eq!(s.written().await["steps"][0]["width"], "width"); }

#[tokio::test]
async fn the_ai_tries_again_when_it_cant_be_built() { let s = with(vec![written("long"), written("50")]).await; assert_eq!(s.written().await["steps"][0]["width"], "50"); }

#[tokio::test]
async fn a_part_the_ai_cant_build_is_explained() { let s = with(vec![written("long")]).await; assert!(s.written().await["problem"].as_str().unwrap().contains("There is no size with the name \"long\"")); }

#[tokio::test]
async fn the_ai_changes_a_part() { let s = with(vec![written("70")]).await; s.part("plate").await; s.form("/parts/1/ai", "wish=Wider").await; assert_eq!(s.ready().await["steps"][0]["width"], "70"); }

#[tokio::test]
async fn limits_stay_when_the_ai_changes_a_part() { let s = with(vec![written("width")]).await; s.part("plate").await; s.form("/parts/1/ai", "wish=Wider").await; assert_eq!(s.ready().await["sizes"][0]["high"], "300"); }

#[tokio::test]
async fn the_ai_stops_at_the_monthly_limit() {
    let s = with(vec![written("50")]).await;
    s.written().await;
    assert_eq!(s.call(Method::POST, "/api/parts", json!({ "wish": "One more" })).await.0, 422);
}

#[tokio::test]
async fn customers_dont_see_what_nobody_checked() { let s = with(vec![written("50")]).await; s.written().await; assert_eq!(s.form("/parts/1/link", "to=keep").await, 422); }

#[tokio::test]
async fn customers_choose_a_size() { let s = setup().await; let at = s.shown().await; assert!(s.s.page("", &format!("{at}?size_width=120")).await.1.contains("120 × 50 × 5 mm")); }

#[tokio::test]
async fn customers_cant_choose_what_is_too_large() { let s = setup().await; let at = s.shown().await; assert!(s.s.page("", &format!("{at}?size_width=900")).await.1.contains("Width has to be from 40 to 300")); }

#[tokio::test]
async fn sizes_that_dont_go_together_are_explained() {
    let s = setup().await;
    s.part("spacer").await;
    let size = |name, value, low| json!({ "name": name, "value": value, "note": "", "low": low, "high": "50" });
    s.call(Method::PUT, "/api/parts/1", json!({ "sizes": [size("outside", "16", "4"), size("hole", "8", "2"), size("height", "12", "1")], "steps": [{ "name": "Sleeve", "kind": "tube", "across": "outside", "inner": "hole", "height": "height" }] })).await;
    s.form("/parts/1/link", "to=keep").await;
    let at = format!("/part/{}?size_outside=4", s.now().await["link"].as_str().unwrap());
    assert!(s.s.page("", &at).await.1.contains("These sizes don't go together"));
}

#[tokio::test]
async fn customers_cant_change_a_size_without_limits() { let s = setup().await; let at = s.shown().await; assert!(!s.s.page("", &at).await.1.contains("size_edge")); }

#[tokio::test]
async fn customers_get_files_only_when_allowed() { let s = setup().await; let at = s.shown().await; assert_eq!(s.s.page("", &format!("{at}/file.stl")).await.0, 404); }

#[tokio::test]
async fn a_stopped_link_shows_nothing() { let s = setup().await; let at = s.shown().await; s.form("/parts/1/link", "to=stop").await; assert_eq!(s.s.page("", &at).await.0, 404); }

#[tokio::test]
async fn customers_ask_for_a_part() {
    let s = setup().await;
    assert_eq!(s.asked("person=Kim&email=kim@example.com&pieces=3&size_width=120").await, 303);
    assert_eq!(s.call(Method::GET, "/api/part-requests", Value::Null).await.1[0]["sizes"][0], json!(["width", "120"]));
}

#[tokio::test]
async fn a_request_needs_an_email() { assert_eq!(setup().await.asked("person=Kim&email=&pieces=3").await, 422); }

#[tokio::test]
async fn programs_that_fill_in_everything_are_ignored() {
    let s = setup().await;
    s.asked("person=Kim&email=kim@example.com&pieces=3&website=x").await;
    assert_eq!(s.call(Method::GET, "/api/part-requests", Value::Null).await.1, json!([]));
}

#[tokio::test]
async fn a_request_becomes_a_part_of_its_own() {
    let s = setup().await;
    s.asked("person=Kim&email=kim@example.com&pieces=3&size_width=120").await;
    s.form("/part-requests/1", "to=copy").await;
    assert_eq!(s.call(Method::GET, "/api/parts/2", Value::Null).await.1["sizes"][0]["value"], "120");
}

#[tokio::test]
async fn a_restart_ends_what_the_ai_was_doing() {
    let s = setup().await;
    s.s.app.db.write(|w| w.put(PARTS, 1, &Part { id: 1, is_writing: true, ..Part::default() })).unwrap();
    after_restart(&s.s.app).unwrap();
    assert_eq!(s.now().await["problem"], "The program was stopped. Please try again");
}

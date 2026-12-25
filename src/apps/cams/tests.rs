//! Tests with a pretend camera, and pretend eyes that take everything red for a person.

use super::follow::Seen;
use super::*;
use crate::tests::{listen, server, server_with, Server};
use image::RgbImage;
use reqwest::Method;

struct Setup { s: Server, admin: String }

async fn with(settings: &str) -> Setup {
    let s = server_with(settings).await;
    let admin = s.setup().await;
    Setup { s, admin }
}
async fn setup() -> Setup { with("").await }

/// Nobody answers at this address.
fn door() -> Value { json!({ "name": "Door", "address": "rtsp://127.0.0.1:9/live" }) }

/// So many tenths of a second: somebody red walks through the picture after one second, and is gone after four.
fn film(long: u32) -> Vec<Vec<u8>> {
    let frames: Vec<_> = (0..long).map(|n| scene::frame(&RgbImage::from_fn(320, 192, |x, y| {
        let left = n.min(40) * 6;
        image::Rgb(if (10..40).contains(&n) && (left..left + 40).contains(&x) && (60..150).contains(&y) { [220, 20, 20] } else { [90, 100, (y / 2) as u8 + 60] })
    }))).collect();
    let mut settings = rusty_h264::EncoderConfig::new(320, 192);
    settings.gop_size = 10;
    rusty_h264::Encoder::new(settings).unwrap().encode_all(&frames).unwrap()
}

fn red(p: &RgbImage, _: f32) -> Vec<Seen> {
    let (w, h) = (p.width() as f32, p.height() as f32);
    let all: Vec<_> = p.enumerate_pixels().filter(|(_, _, c)| c.0[0] > 150 && c.0[1] < 90).map(|(x, y, _)| (x as f32, y as f32)).collect();
    if all.len() < 50 { return vec![] }
    let edge = |f: fn(f32, f32) -> f32, of: fn(&(f32, f32)) -> f32, start: f32| all.iter().map(of).fold(start, f);
    vec![Seen { kind: 0, sure: 0.9, at: [edge(f32::min, |p| p.0, w) / w, edge(f32::min, |p| p.1, h) / h, edge(f32::max, |p| p.0, 0.0) / w, edge(f32::max, |p| p.1, 0.0) / h], moves: false }]
}

impl Setup {
    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) { let r = self.s.call(&self.admin, method, path, body).await; (r.0, r.1) }
    async fn page(&self, path: &str) -> (u16, String) { self.s.page(&self.admin, path).await }
    async fn form(&self, path: &str, body: &'static str) -> u16 { self.s.send_form(&self.admin, path, body).await.0 }
    async fn add(&self, camera: Value) -> (u16, Value) { self.call(Method::POST, "/api/cameras", camera).await }
    async fn change(&self, new: Value) -> (u16, Value) { self.call(Method::PUT, "/api/cameras/1", new).await }
    fn camera(&self) -> Camera { self.s.app.db.read(|r| r.get(CAMERAS, 1)).unwrap().unwrap() }

    /// A visit from the past, with a film.
    fn visit(&self, s: Sight) -> Sight {
        let s = self.s.app.db.write(|w| { let s = Sight { id: w.next_id(SIGHTS)?, camera: 1, ..s }; w.put(SIGHTS, s.id, &s)?; Ok(s) }).unwrap();
        for path in [files::clip(&self.s.app, &s), files::photo(&self.s.app, &s)] { std::fs::create_dir_all(path.parent().unwrap()).unwrap(); std::fs::write(path, vec![7; 1000]).unwrap(); }
        s
    }
    fn visits(&self) -> Vec<Sight> { self.s.app.db.read(|r| r.list(SIGHTS)).unwrap() }

    /// Waits until this is true.
    async fn until(&self, is_so: impl Fn(&App) -> bool) {
        for _ in 0..800 { if is_so(&self.s.app) { return } tokio::time::sleep(Duration::from_millis(25)).await; }
        panic!("it didn't happen");
    }
    async fn end(&self) { let app = self.s.app.clone(); tokio::task::spawn_blocking(move || save_now(&app)).await.unwrap(); }
}

/// A camera that runs, with these settings.
async fn running(settings: Value) -> Setup { showing(film(60), settings).await }
async fn showing(film: Vec<Vec<u8>>, settings: Value) -> Setup {
    let t = setup().await;
    *t.s.app.apps.cams.eyes.write().unwrap() = Some(Arc::new(red));
    let mut camera = json!({ "name": "Door", "address": pretend::camera(film, 10, "ann:pw").await, "user": "ann", "password": "pw" });
    camera.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    assert_eq!(t.add(camera).await.0, 200);
    tokio::spawn(run_cameras(t.s.app.clone()));
    t
}

// ---- A camera at work ----

fn has_visit(app: &App) -> bool { app.db.read(|r| r.list::<Sight>(SIGHTS)).unwrap().iter().any(|s| files::photo(app, s).exists()) }

#[tokio::test]
async fn somebody_who_walks_by_is_noted() { let t = running(json!({})).await; t.until(has_visit).await; assert_eq!(t.visits()[0].kind, "person"); }

#[tokio::test]
async fn a_visit_gets_a_film() {
    let t = running(json!({})).await;
    t.until(has_visit).await;
    t.end().await;
    let s = &t.visits()[0];
    assert!(s.has_clip && std::fs::metadata(files::clip(&t.s.app, s)).unwrap().len() > 1000);
}

/// Everything red counts twice: on the left and on the right.
fn two(p: &RgbImage, least: f32) -> Vec<Seen> {
    red(p, least).into_iter().flat_map(|s| { let middle = (s.at[0] + s.at[2]) / 2.0; [Seen { at: [s.at[0], s.at[1], middle, s.at[3]], ..s.clone() }, Seen { at: [middle, s.at[1], s.at[2], s.at[3]], ..s }] }).collect()
}

#[tokio::test]
async fn people_who_come_together_are_one_visit() {
    let t = running(json!({})).await;
    *t.s.app.apps.cams.eyes.write().unwrap() = Some(Arc::new(two));
    t.until(has_visit).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    t.end().await;
    assert_eq!(t.visits().iter().map(|s| s.most).collect::<Vec<_>>(), [2]);
}

#[tokio::test]
async fn a_visit_ends() { let t = showing(film(200), json!({})).await; t.until(|app| app.db.read(|r| r.list::<Sight>(SIGHTS)).unwrap().iter().any(|s| s.to > s.from)).await; }

#[tokio::test]
async fn kinds_that_nobody_wants_are_not_noted() {
    let t = running(json!({ "finds": ["cat"] })).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(t.visits().is_empty());
}

#[tokio::test]
async fn a_visit_says_its_area() {
    let t = running(json!({ "areas": [{ "name": "Path", "fields": (0..144).collect::<Vec<usize>>() }] })).await;
    t.until(has_visit).await;
    assert_eq!(t.visits()[0].area, "Path");
}

#[tokio::test]
async fn the_team_hears_about_a_visit() {
    let (to, mut from) = tokio::sync::mpsc::unbounded_channel();
    let hook = listen(Router::new().fallback(move |body: String| { let _ = to.send(body); async {} })).await;
    let t = running(json!({})).await;
    t.call(Method::PUT, "/api/alerts", json!({ "enabled": true, "format": "json", "url": format!("http://{hook}/") })).await;
    let text = tokio::time::timeout(Duration::from_secs(10), from.recv()).await.unwrap().unwrap();
    assert!(text.contains("Door: person at"), "{text}");
}

#[tokio::test]
async fn everything_is_recorded_when_asked() {
    let t = running(json!({ "records": true })).await;
    t.until(has_visit).await;
    t.end().await;
    assert_eq!(files::tapes(&t.s.app, 1).len(), 1);
}

#[tokio::test]
async fn the_live_picture_moves() {
    let t = running(json!({})).await;
    t.until(|app| app.apps.cams.live(1).is_some_and(|l| l.now.borrow().is_some())).await;
    let mut answer = t.s.request(&t.admin, Method::GET, "/cameras/1/live").send().await.unwrap();
    let mut got = vec![];
    while String::from_utf8_lossy(&got).matches("--picture").count() < 3 { got.extend(tokio::time::timeout(Duration::from_secs(5), answer.chunk()).await.unwrap().unwrap().unwrap()); }
}

#[tokio::test]
async fn a_live_picture_ends_with_the_program() {
    let t = running(json!({})).await;
    t.until(|app| app.apps.cams.live(1).is_some_and(|l| l.now.borrow().is_some())).await;
    let answer = t.s.request(&t.admin, Method::GET, "/cameras/1/live").send().await.unwrap();
    stop(&t.s.app);
    tokio::time::timeout(Duration::from_secs(5), answer.bytes()).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_wrong_password_is_said() {
    let t = running(json!({ "password": "no" })).await;
    t.until(|app| app.apps.cams.live(1).is_some_and(|l| matches!(l.state().0, watch::State::Broken(why) if why.contains("password")))).await;
}

#[tokio::test]
async fn a_camera_with_single_pictures_works() {
    let photo = crate::picture::jpg(&RgbImage::from_pixel(64, 48, image::Rgb([9, 99, 9])), 80);
    let site = listen(Router::new().fallback(move || { let p = photo.clone(); async move { p } })).await;
    let t = running(json!({ "address": format!("http://{site}/now.jpg") })).await;
    t.until(|app| app.apps.cams.live(1).is_some_and(|l| l.now.borrow().is_some())).await;
}

#[tokio::test]
async fn a_camera_that_is_switched_off_stops() {
    let t = running(json!({})).await;
    t.until(|app| app.apps.cams.live(1).is_some()).await;
    t.change(json!({ "is_on": false })).await;
    t.until(|app| app.apps.cams.live(1).is_none()).await;
}

/// What a file would say about the film of a camera.
async fn entry() -> Vec<u8> {
    let mut entry = vec![];
    let _ = stream::watch(&pretend::camera(film(10), 10, "").await, "", "", |news| { if let stream::News::Look(l) = news { entry = l.entry; } entry.is_empty() }).await;
    entry
}

#[tokio::test]
async fn browsers_understand_the_settings_of_a_film() {
    // With marks like in a stream, players show nothing.
    let entry = entry().await;
    let at = entry.windows(4).position(|w| w == b"avcC").unwrap();
    assert_eq!((entry[at + 4], entry[at + 9] & 31), (1, 1));
}

#[tokio::test]
async fn pictures_from_a_camera_can_be_opened() {
    let mut first = None;
    let _ = stream::watch(&pretend::camera(film(10), 10, "").await, "", "", |news| { if let stream::News::Shot(s) = news { first = Some(s); } first.is_none() }).await;
    assert!(scene::Opener::new(false).open(&first.unwrap().data, true).is_some());
}

// ---- Rules ----

#[tokio::test]
async fn a_password_is_never_shown() { let t = setup().await; let (_, c) = t.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "user": "ann", "password": "s3cret" })).await; assert_eq!((c["has_password"] == true, c.to_string().contains("s3cret")), (true, false)); }

#[tokio::test]
async fn a_password_in_the_address_is_moved() {
    let t = setup().await;
    t.add(json!({ "name": "Door", "address": "rtsp://ann:p%40ss@10.0.0.9:554/live" })).await;
    let c = t.camera();
    assert_eq!((c.address.as_str(), c.password.as_str()), ("rtsp://10.0.0.9:554/live", "p@ss"));
}

async fn after(new: Value) -> Camera {
    let t = setup().await;
    t.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "user": "ann", "password": "pw" })).await;
    assert_eq!(t.change(new).await.0, 200);
    t.camera()
}

#[tokio::test]
async fn an_empty_password_keeps_the_old_one() { assert_eq!(after(json!({ "name": "Gate" })).await.password, "pw"); }

#[tokio::test]
async fn a_password_does_not_go_to_another_camera() { assert_eq!(after(json!({ "address": "rtsp://10.0.0.66/live" })).await.password, ""); }

#[tokio::test]
async fn other_addresses_are_refused() { assert_eq!(setup().await.add(json!({ "name": "Door", "address": "file:///etc/passwd" })).await.0, 422); }

#[tokio::test]
async fn a_name_is_needed() { assert_eq!(setup().await.add(json!({ "address": "rtsp://10.0.0.9/live" })).await.0, 422); }

#[tokio::test]
async fn half_a_time_is_refused() { assert_eq!(setup().await.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "from": "22:00" })).await.0, 422); }

#[tokio::test]
async fn unknown_kinds_are_refused() { assert_eq!(setup().await.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "finds": ["ghost"] })).await.0, 422); }

#[tokio::test]
async fn an_area_needs_a_field() { let t = setup().await; t.add(door()).await; assert_eq!(t.change(json!({ "areas": [{ "name": "Path", "fields": [] }] })).await.0, 422); }

#[tokio::test]
async fn only_admins_add_cameras() { let t = setup().await; let ed = t.s.add_user(&t.admin, "editor").await; assert_eq!(t.s.call(&ed, Method::POST, "/api/cameras", door()).await.0, 403); }

#[tokio::test]
async fn viewers_do_not_delete_visits() { let t = setup().await; t.add(door()).await; t.visit(Sight { to: 1, ..Sight::default() }); let v = t.s.add_user(&t.admin, "viewer").await; assert_eq!(t.s.call(&v, Method::DELETE, "/api/visits/1", Value::Null).await.0, 403); }

#[tokio::test]
async fn strangers_see_no_picture() { let t = setup().await; t.add(door()).await; t.visit(Sight::default()); assert_eq!(t.s.request("", Method::GET, "/visits/1/picture.jpg").send().await.unwrap().status(), 401); }

#[test]
fn feet_decide_the_area() {
    let c = Camera { areas: vec![Area { name: "Ground".into(), fields: (128..144).collect() }], ..Camera::default() };
    assert_eq!([c.area(&[0.4, 0.2, 0.5, 1.0]), c.area(&[0.4, 0.2, 0.5, 0.6])], [Some("Ground"), None]);
}

fn night() -> Camera { Camera { from: "22:00".into(), to: "06:00".into(), ..Camera::default() } }

#[test]
fn a_night_goes_past_midnight() { assert_eq!([1380, 120, 720].map(|m| night().tells("person", m)), [true, true, false]); }

#[test]
fn only_chosen_kinds_are_told() { assert!(!Camera::default().tells("cat", 0)); }

// ---- What is kept ----

const DAY: u64 = 86_400_000;

/// Three visits: an old one, an old one that somebody kept, and a new one. Says which are left.
async fn left(settings: &str) -> Vec<u64> {
    let t = with(settings).await;
    t.add(door()).await;
    for (from, is_kept) in [(now_ms() - 20 * DAY, false), (now_ms() - 20 * DAY, true), (now_ms(), false)] { t.visit(Sight { from, to: from + 1, is_kept, ..Sight::default() }); }
    files::make_room(&t.s.app).unwrap();
    t.visits().iter().map(|s| s.id).collect()
}

#[tokio::test]
async fn old_visits_go_and_kept_ones_stay() { assert_eq!(left("").await, [2, 3]); }

#[tokio::test]
async fn visits_stay_as_long_as_the_settings_say() { assert_eq!(left("[cams]\nkeep_visits = 30").await, [1, 2, 3]); }

#[tokio::test]
async fn old_recordings_go() {
    let t = setup().await;
    t.add(door()).await;
    for from in [now_ms() - 5 * DAY, now_ms()] { let path = files::tape(&t.s.app, 1, from); std::fs::create_dir_all(path.parent().unwrap()).unwrap(); std::fs::write(path, "x").unwrap(); }
    files::make_room(&t.s.app).unwrap();
    assert_eq!(files::tapes(&t.s.app, 1).len(), 1);
}

#[tokio::test]
async fn a_deleted_visit_takes_its_film_along() {
    let t = setup().await;
    t.add(door()).await;
    let s = t.visit(Sight { to: 1, ..Sight::default() });
    t.call(Method::DELETE, "/api/visits/1", Value::Null).await;
    assert!(!files::clip(&t.s.app, &s).exists());
}

#[tokio::test]
async fn a_removed_camera_takes_its_visits_along() { let t = setup().await; t.add(door()).await; t.visit(Sight::default()); t.call(Method::DELETE, "/api/cameras/1", Value::Null).await; assert!(t.visits().is_empty()); }

#[tokio::test]
async fn after_a_power_cut_visits_are_over() { let t = setup().await; t.add(door()).await; t.visit(Sight { from: 5, ..Sight::default() }); after_restart(&t.s.app).unwrap(); assert_eq!(t.visits()[0].to, 5); }

// ---- Pages ----

#[tokio::test]
async fn a_new_camera_is_made_on_the_page() { let t = setup().await; assert_eq!(t.form("/cameras/new", "name=Door&address=rtsp%3A%2F%2F10.0.0.9%2Flive&finds=person&finds=dog&sure=50&pause=5&is_on=on").await, 303); assert_eq!(t.camera().finds, ["person", "dog"]); }

#[tokio::test]
async fn a_wrong_form_is_shown_again() { assert_eq!(setup().await.form("/cameras/new", "name=Door&address=nothing&sure=50&pause=5").await, 422); }

#[tokio::test]
async fn the_settings_page_does_not_give_the_password_away() { let t = setup().await; t.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "user": "ann", "password": "s3cret" })).await; assert!(!t.page("/cameras/1/settings").await.1.contains("s3cret")); }

#[tokio::test]
async fn an_area_is_made_on_the_page() { let t = setup().await; t.add(door()).await; t.form("/cameras/1/areas/new", "name=Path&field=3&field=4").await; assert_eq!(t.camera().areas, [Area { name: "Path".into(), fields: vec![3, 4] }]); }

#[tokio::test]
async fn an_area_is_changed_on_the_page() { let t = setup().await; t.add(door()).await; t.form("/cameras/1/areas/new", "name=Path&field=3").await; t.form("/cameras/1/areas/1", "name=Path&field=9").await; assert_eq!(t.camera().areas[0].fields, [9]); }

#[tokio::test]
async fn an_area_is_removed() { let t = setup().await; t.add(door()).await; t.form("/cameras/1/areas/new", "name=Path&field=3").await; t.form("/cameras/1/areas/1/remove", "").await; assert!(t.camera().areas.is_empty()); }

#[tokio::test]
async fn areas_can_begin_with_a_half() { let t = setup().await; t.add(door()).await; assert_eq!(t.page("/cameras/1/areas/new?start=left").await.1.matches(" checked").count(), 72); }

#[tokio::test]
async fn visits_are_found_by_kind() {
    let t = setup().await;
    t.add(door()).await;
    for kind in ["person", "dog"] { t.visit(Sight { kind: kind.into(), to: 1, ..Sight::default() }); }
    assert_eq!(t.call(Method::GET, "/api/visits?kind=dog", Value::Null).await.1.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn visits_are_found_by_day() {
    let t = setup().await;
    t.add(door()).await;
    for from in [1_700_000_000_000, 1_700_000_000_000 + 3 * DAY] { t.visit(Sight { from, to: from, ..Sight::default() }); }
    assert_eq!(t.call(Method::GET, "/api/visits?day=2023-11-14", Value::Null).await.1.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_visit_is_kept_on_the_page() { let t = setup().await; t.add(door()).await; t.visit(Sight { to: 1, ..Sight::default() }); t.form("/visits/1/keep", "keep=1").await; assert!(t.visits()[0].is_kept); }

#[tokio::test]
async fn a_film_can_be_wound() { let t = setup().await; t.add(door()).await; t.visit(Sight { to: 1, has_clip: true, ..Sight::default() }); assert_eq!(t.s.request(&t.admin, Method::GET, "/visits/1/clip.mp4").header("Range", "bytes=10-19").send().await.unwrap().bytes().await.unwrap().len(), 10); }

#[tokio::test]
async fn recordings_are_listed_by_hour() {
    let t = setup().await;
    t.add(door()).await;
    let path = files::tape(&t.s.app, 1, 1_700_000_000_000);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "x").unwrap();
    assert!(t.page("/recordings?camera=1&day=2023-11-14").await.1.contains("/recordings/1/1700000000000"));
}

#[tokio::test]
async fn every_page_opens() {
    let t = setup().await;
    t.add(json!({ "name": "Door", "address": "rtsp://10.0.0.9/live", "areas": [{ "name": "Path", "fields": [1] }] })).await;
    t.visit(Sight { kind: "person".into(), to: 1, has_clip: true, ..Sight::default() });
    for path in ["/cameras", "/cameras/new", "/cameras/1", "/cameras/1/settings", "/cameras/1/areas", "/cameras/1/areas/new", "/cameras/1/areas/1", "/cameras/1/remove", "/visits", "/visits/1", "/recordings"] { assert_eq!(t.page(path).await.0, 200, "{path}"); }
}

#[tokio::test]
async fn a_changed_model_file_is_not_opened() {
    let s = server().await;
    let file = fetched::folder(&s.app).join(look::EXACT.file);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, "nonsense").unwrap();
    assert!(s.app.apps.cams.eyes(&s.app).unwrap()(&RgbImage::new(64, 64), 0.3).is_empty());
}

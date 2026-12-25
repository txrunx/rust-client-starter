use super::draw::{Ink, Light, Spot};
use super::*;
use crate::tests::{server_with, Server};
use brush::Order;
use image::{GrayImage, Luma, Rgb, RgbImage, Rgba};
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use std::sync::Arc;

const WHITE: [u8; 3] = [255; 3];
const THING: [u8; 3] = [30, 40, 50];

struct Setup { s: Server, admin: String }

/// Cuts out what is dark, makes larger without thinking, and paints one colour that depends on the seed.
fn pretend(app: &App) {
    app.apps.pictures.tools.pretend(
        Arc::new(|p| Ok(GrayImage::from_fn(p.width(), p.height(), |x, y| Luma([if p.get_pixel(x, y)[0] < 128 { 255 } else { 0 }])))),
        Arc::new(|p, _| Ok(image::imageops::resize(p, p.width() * 4, p.height() * 4, image::imageops::FilterType::Nearest))),
        Arc::new(|o: &Order, _| Ok(RgbImage::from_pixel(o.width, o.height, Rgb([if o.words.contains("skin") { 255 } else { 0 }, (o.seed % 200) as u8, 90])))),
        Arc::new(|p| Ok(if p.get_pixel(0, 0)[0] == 255 { 0.9 } else { 0.1 })),
    );
}

async fn setup_with(config: &str) -> Setup {
    let s = server_with(config).await;
    let admin = s.setup().await;
    pretend(&s.app);
    Setup { s, admin }
}
async fn setup() -> Setup { setup_with("").await }

/// A dark thing in the middle of a light photo.
fn picture() -> RgbImage { RgbImage::from_fn(80, 60, |x, y| if (30..50).contains(&x) && (20..40).contains(&y) { Rgb(THING) } else { Rgb([240; 3]) }) }
fn png(picture: impl Into<image::DynamicImage>) -> Vec<u8> { let mut out = Cursor::new(vec![]); picture.into().write_to(&mut out, ImageFormat::Png).unwrap(); out.into_inner() }
fn part(name: &str) -> Part { Part::bytes(png(picture())).file_name(name.to_owned()) }

impl Setup {
    async fn api(&self, method: Method, path: &str, body: Value) -> (u16, Value) { let r = self.s.call(&self.admin, method, path, body).await; (r.0, r.1) }
    async fn recipe(&self, steps: Value) -> u16 { self.api(Method::POST, "/api/picture-recipes", json!({ "name": "Shop", "steps": steps })).await.0 }
    async fn send(&self, cookie: &str, path: &str, form: Form) -> u16 { self.s.request(cookie, Method::POST, path).multipart(form).send().await.unwrap().status().as_u16() }
    async fn upload(&self, form: Form) -> u16 { self.send(&self.admin, "/api/pictures", form.text("recipe", "1")).await }
    /// Runs these steps over one photo.
    async fn made(&self, steps: Value) -> Value {
        assert_eq!(self.recipe(steps).await, 200);
        assert_eq!(self.upload(Form::new().part("files", part("Red cup.png"))).await, 200);
        self.work().await
    }
    async fn work(&self) -> Value { while make_next(&self.s.app).await.unwrap() {} self.api(Method::GET, "/api/pictures/1", Value::Null).await.1 }
    async fn bytes(&self, path: &str) -> Vec<u8> { self.s.request(&self.admin, Method::GET, path).send().await.unwrap().bytes().await.unwrap().to_vec() }
    async fn page(&self, path: &str) -> String { self.s.page(&self.admin, path).await.1 }
    async fn form(&self, path: &str, form: &'static str) -> u16 { self.s.send_form(&self.admin, path, form).await.0 }
    async fn steps(&self) -> Vec<Step> { recipe(&self.s.app, 1).unwrap().steps }
}

fn on_white() -> Value { json!([{ "kind": "cut" }, { "kind": "frame", "width": 100, "height": 100, "shadow": false }]) }
fn painted() -> Value { json!([{ "kind": "make", "text": "a bakery", "width": 640, "height": 640 }]) }

// ---- Drawing ----

fn thing() -> RgbaImage { draw::cut(&picture(), &GrayImage::from_fn(80, 60, |x, y| Luma([if picture().get_pixel(x, y)[0] < 128 { 255 } else { 0 }]))) }

#[test]
fn a_cut_out_thing_has_clear_surroundings() { assert_eq!(draw::bounds(&thing()), Some((30, 20, 20, 20))); }

#[test]
fn a_soft_edge_loses_the_old_background() {
    let mut mask = GrayImage::from_fn(80, 60, |x, y| Luma([if picture().get_pixel(x, y)[0] < 128 { 255 } else { 0 }]));
    mask.put_pixel(29, 30, Luma([128]));
    assert!(draw::cut(&picture(), &mask).get_pixel(29, 30)[0] < 150);
}

#[test]
fn a_thing_fills_its_share_of_the_frame() { assert_eq!(draw::bounds(&draw::place(&thing(), 200, 200, Spot { fill: 50, across: 50, down: 50 })).unwrap().2, 100); }

#[test]
fn a_thing_can_stand_at_the_bottom() { let (_, y, _, h) = draw::bounds(&draw::place(&thing(), 200, 200, Spot { fill: 50, across: 50, down: 100 })).unwrap(); assert_eq!(y + h, 200); }

#[test]
fn a_whole_photo_covers_the_frame() { assert!(!draw::is_clear(&draw::place(&draw::solid(&picture()), 200, 200, Spot { fill: 100, across: 50, down: 50 }))); }

#[test]
fn smaller_things_keep_the_colour_of_their_edges() {
    let small = draw::resize(&RgbaImage::from_fn(40, 40, |x, _| if x < 21 { Rgba([200, 100, 50, 255]) } else { Rgba([0; 4]) }), 20, 20);
    assert_eq!(small.pixels().filter(|p| p[3] > 20).map(|p| p[0]).min(), Some(200));
}

#[test]
fn a_shadow_is_below_the_thing() {
    let (mut back, thing) = (RgbImage::from_pixel(200, 200, Rgb(WHITE)), draw::place(&thing(), 200, 200, Spot { fill: 50, across: 50, down: 50 }));
    draw::shadow(&mut back, &thing, 0.6);
    assert!(back.get_pixel(100, 152)[0] < 200 && back.get_pixel(100, 30)[0] == 255);
}

#[test]
fn a_dull_photo_gets_its_full_range() {
    let mut dull = RgbaImage::from_fn(100, 10, |x, _| { let v = (40 + x * 3 / 2) as u8; Rgba([v, v, v, 255]) });
    draw::light(&mut dull, Light { auto: true, ..Light::default() });
    assert!(dull.get_pixel(0, 0)[0] < 8 && dull.get_pixel(99, 0)[0] > 247);
}

#[test]
fn colours_can_become_black_and_white() {
    let mut p = RgbaImage::from_pixel(1, 1, Rgba([200, 40, 90, 255]));
    draw::light(&mut p, Light { color: -100, ..Light::default() });
    assert_eq!(p.get_pixel(0, 0)[0], p.get_pixel(0, 0)[2]);
}

#[test]
fn long_words_become_smaller_until_they_fit() {
    let mut p = RgbaImage::from_pixel(120, 120, Rgba([255; 4]));
    draw::words(&mut p, "Donaudampfschifffahrtsgesellschaft", Ink { size: 30, down: 50, color: [0; 3], band: None });
    let dark: Vec<u32> = p.enumerate_pixels().filter(|p| p.2[0] < 128).map(|p| p.0).collect();
    assert!(!dark.is_empty() && *dark.iter().min().unwrap() > 3 && *dark.iter().max().unwrap() < 116);
}

#[test]
fn a_logo_goes_into_its_corner() {
    let mut p = RgbaImage::from_pixel(100, 100, Rgba([255; 4]));
    draw::logo(&mut p, &RgbaImage::from_pixel(10, 10, Rgba([0, 0, 0, 255])), 10, true, true);
    assert_eq!((p.get_pixel(90, 90)[0], p.get_pixel(10, 10)[0]), (0, 255));
}

// ---- Recipes ----

#[tokio::test]
async fn a_ready_recipe_has_its_steps() { let t = setup().await; t.form("/picture-recipes/new", "draft=ad&name=").await; assert_eq!(t.steps().await.len(), 3); }

#[tokio::test]
async fn a_recipe_without_a_name_is_named_after_its_draft() { let t = setup().await; t.form("/picture-recipes/new", "draft=white&name=").await; assert_eq!(recipe(&t.s.app, 1).unwrap().name, "White background"); }

#[tokio::test]
async fn a_step_can_go_earlier() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.form("/picture-recipes/1/steps/2/up", "go=1").await;
    assert_eq!(t.steps().await[0].kind, Kind::Frame);
}

#[tokio::test]
async fn a_step_can_be_taken_out() { let t = setup().await; t.recipe(on_white()).await; t.form("/picture-recipes/1/steps/1/delete", "go=1").await; assert_eq!(t.steps().await.len(), 1); }

#[tokio::test]
async fn a_picture_from_words_must_be_first() { let t = setup().await; t.recipe(on_white()).await; assert_eq!(t.form("/picture-recipes/1/steps", "kind=make").await, 422); }

#[tokio::test]
async fn a_step_keeps_what_was_typed() {
    let t = setup().await;
    t.recipe(json!([{ "kind": "words", "text": "Old" }])).await;
    t.send(&t.admin, "/picture-recipes/1/steps/1", Form::new().text("text", "Only 5 €").text("size", "12").text("band", "on")).await;
    let step = &t.steps().await[0];
    assert_eq!((step.text.as_str(), step.size, step.band), ("Only 5 €", 12, true));
}

#[tokio::test]
async fn a_wrong_size_is_refused() { let t = setup().await; assert_eq!(t.recipe(json!([{ "kind": "frame", "width": 9000 }])).await, 422); }

#[tokio::test]
async fn the_painter_needs_words() { let t = setup().await; assert_eq!(t.recipe(json!([{ "kind": "make" }])).await, 422); }

#[tokio::test]
async fn a_logo_step_needs_a_logo() { let t = setup().await; t.recipe(json!([{ "kind": "logo" }])).await; assert_eq!(t.upload(Form::new().part("files", part("a.png"))).await, 422); }

#[tokio::test]
async fn a_logo_keeps_its_clear_parts() {
    let t = setup().await;
    t.recipe(json!([{ "kind": "logo" }])).await;
    let logo = Part::bytes(png(RgbaImage::new(20, 20))).file_name("logo.png");
    t.send(&t.admin, "/picture-recipes/1/steps/1", Form::new().text("corner", "0 0").text("size", "15").part("photo", logo)).await;
    assert_eq!(image::load_from_memory(&t.bytes("/picture-recipes/1/steps/1/photo").await).unwrap().into_rgba8().get_pixel(5, 5)[3], 0);
}

#[tokio::test]
async fn viewers_cannot_change_recipes() { let t = setup().await; let v = t.s.add_user(&t.admin, "viewer").await; assert_eq!(t.s.send_form(&v, "/picture-recipes/new", "draft=white").await.0, 403); }

// ---- Sets ----

#[tokio::test]
async fn a_photo_gets_its_background() {
    let t = setup().await;
    t.made(on_white()).await;
    let made = image::load_from_memory(&t.bytes("/pictures/1/1/file").await).unwrap().into_rgb8();
    assert!(made.dimensions() == (100, 100) && made.get_pixel(2, 2)[0] > 250 && made.get_pixel(50, 50)[0] < 60);
}

#[tokio::test]
async fn every_photo_gets_each_version() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png")).part("files", part("b.png")).text("versions", "3")).await;
    assert_eq!(t.work().await["shots"].as_array().unwrap().len(), 6);
}

#[tokio::test]
async fn a_picture_from_words_needs_no_photo() { let t = setup().await; t.recipe(painted()).await; t.upload(Form::new()).await; assert_eq!(t.work().await["shots"][0]["width"], 640); }

#[tokio::test]
async fn other_recipes_need_a_photo() { let t = setup().await; t.recipe(on_white()).await; assert_eq!(t.upload(Form::new()).await, 422); }

#[tokio::test]
async fn a_file_that_is_no_picture_is_refused() { let t = setup().await; t.recipe(on_white()).await; assert_eq!(t.upload(Form::new().part("files", Part::bytes(b"hello".to_vec()).file_name("a.png"))).await, 422); }

#[tokio::test]
async fn an_unfit_picture_is_thrown_away() {
    let t = setup().await;
    t.recipe(json!([{ "kind": "make", "text": "skin" }])).await;
    t.upload(Form::new()).await;
    assert!(t.work().await["shots"][0]["problem"].as_str().unwrap().contains("isn't fit for work"));
}

#[tokio::test]
async fn the_real_thing_stays_untouched_in_a_painted_place() {
    let t = setup().await;
    t.made(json!([{ "kind": "cut" }, { "kind": "frame", "back": "scene", "text": "on a table", "width": 640, "height": 640 }])).await;
    let made = image::load_from_memory(&t.bytes("/pictures/1/1/file").await).unwrap().into_rgb8();
    assert!(made.get_pixel(320, 320).0.iter().zip(THING).all(|(a, b)| a.abs_diff(b) < 6));
}

#[tokio::test]
async fn a_picture_becomes_twice_as_large() { let t = setup().await; assert_eq!(t.made(json!([{ "kind": "larger", "times": 2 }])).await["shots"][0]["width"], 160); }

#[tokio::test]
async fn an_empty_photo_says_what_is_wrong() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", Part::bytes(png(RgbImage::from_pixel(50, 50, Rgb(WHITE)))).file_name("a.png"))).await;
    assert_eq!(t.work().await["shots"][0]["problem"], "There is no clear main thing on this photo");
}

#[tokio::test]
async fn a_new_try_has_other_chance() {
    let t = setup().await;
    t.recipe(painted()).await;
    t.upload(Form::new()).await;
    let old = t.work().await["shots"][0]["seed"].clone();
    t.form("/pictures/1/1/again", "again=1").await;
    assert_ne!(t.work().await["shots"][0]["seed"], old);
}

#[tokio::test]
async fn a_picture_that_stops_the_program_is_not_tried_forever() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png"))).await;
    t.s.app.db.write(|w| { let mut s = w.get::<Set>(SETS, 1)?.unwrap(); s.shots[0].tries = TRIES; w.put(SETS, 1, &s) }).unwrap();
    assert_eq!(t.work().await["shots"][0]["stage"], "failed");
}

#[tokio::test]
async fn changing_a_recipe_does_not_change_old_sets() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png"))).await;
    t.form("/picture-recipes/1/steps/2/delete", "go=1").await;
    assert_eq!(t.work().await["recipe"]["steps"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn words_show_the_file_name() { assert_eq!(Facts { name: "Red cup", about: "", seed: 0 }.fill("New: {name}"), "New: Red cup"); }

#[tokio::test]
async fn the_download_has_only_good_pictures() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png")).part("files", part("b.png"))).await;
    t.work().await;
    t.form("/pictures/1/2", "verdict=good").await;
    let bytes = t.bytes("/pictures/1/download").await;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert!(zip.len() == 1 && zip.by_name("b.jpg").is_ok());
}

#[tokio::test]
async fn photos_with_the_same_name_are_both_in_the_download() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png")).part("files", part("a.png"))).await;
    t.work().await;
    assert_eq!(zip::ZipArchive::new(Cursor::new(t.bytes("/pictures/1/download").await)).unwrap().len(), 2);
}

#[tokio::test]
async fn a_judged_picture_leads_to_the_next_one() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png")).part("files", part("b.png"))).await;
    t.work().await;
    let r = t.s.request(&t.admin, Method::POST, "/pictures/1/1").header("content-type", "application/x-www-form-urlencoded").body("verdict=good&next=1").send().await.unwrap();
    assert_eq!(r.headers()["location"], "/pictures/1/2");
}

#[tokio::test]
async fn others_do_not_see_a_private_set() {
    let t = setup().await;
    t.made(on_white()).await;
    let other = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.page(&other, "/pictures/1/1/file").await.0, 404);
}

#[tokio::test]
async fn viewers_cannot_judge_a_shared_set() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.upload(Form::new().part("files", part("a.png")).text("shared", "on")).await;
    let v = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.send_form(&v, "/pictures/1/1", "verdict=good").await.0, 403);
}

#[tokio::test]
async fn a_deleted_set_leaves_no_files() {
    let t = setup().await;
    t.made(on_white()).await;
    t.form("/pictures/1/delete", "").await;
    assert_eq!(std::fs::read_dir(folder(&t.s.app)).unwrap().count(), 0);
}

#[tokio::test]
async fn old_sets_are_forgotten() {
    let t = setup_with("[pictures]\nkeep_days = 30").await;
    t.made(on_white()).await;
    t.s.app.db.write(|w| { let mut s = w.get::<Set>(SETS, 1)?.unwrap(); s.added = 1; w.put(SETS, 1, &s) }).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.api(Method::GET, "/api/pictures/1", Value::Null).await.0, 404);
}

#[tokio::test]
async fn missing_files_are_explained() {
    let t = setup().await;
    t.recipe(on_white()).await;
    t.s.app.apps.pictures.tools.rest();
    assert!(t.page("/picture-recipes/1").await.contains("An admin can get them under Picture setup"));
}

#[tokio::test]
async fn typed_words_are_shown_as_text() {
    let t = setup().await;
    t.recipe(json!([{ "kind": "words", "text": "<b>x</b>" }])).await;
    assert!(t.page("/picture-recipes/1").await.contains("&lt;b&gt;x"));
}

// ---- Another computer ----

#[tokio::test(flavor = "multi_thread")]
async fn another_computer_can_paint() {
    let asked: Arc<Mutex<Value>> = Arc::default();
    let seen = asked.clone();
    let site = crate::tests::listen(Router::new().route("/sdapi/v1/txt2img", post(move |Json(b): Json<Value>| { *seen.lock().unwrap() = b; async { use base64::Engine; Json(json!({ "images": [base64::engine::general_purpose::STANDARD.encode(png(RgbImage::from_pixel(512, 512, Rgb([9, 99, 199])))) ] })) } }))).await;
    let t = setup_with(&format!("[pictures]\nserver = \"http://{site}\"")).await;
    t.s.app.apps.pictures.tools.rest();
    t.recipe(painted()).await;
    t.upload(Form::new()).await;
    assert_eq!((t.work().await["shots"][0]["stage"].clone(), asked.lock().unwrap()["prompt"].clone()), (json!("done"), json!("a bakery")));
}

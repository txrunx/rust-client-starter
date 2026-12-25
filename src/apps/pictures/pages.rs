//! The web pages for pictures.

use super::tools::SKILLS;
use super::*;
use crate::clock::time;
use crate::media::{download, send_file};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, Page, PageResult, Visitor};
use crate::uploads::receive;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect};
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 3] = [("/pictures", "Pictures", Role::Viewer), ("/picture-recipes", "Recipes", Role::Viewer), ("/pictures/setup", "Picture setup", Role::Admin)];
const KINDS: [(Kind, &str, &str, &str); 8] = [
    (Kind::Cut, "cut", "Cut out", "Keeps the main thing, and takes the background away"), (Kind::Frame, "frame", "Background and size", "A colour, a photo, or a place that the AI paints. Always the same size"),
    (Kind::Light, "light", "Light and colours", "Brighter, warmer, or by itself"), (Kind::Words, "words", "Words", "An offer, a name or a price on the picture"), (Kind::Logo, "logo", "Logo", "Yours, in a corner"),
    (Kind::Larger, "larger", "Larger and sharper", "2 or 4 times as wide and high"), (Kind::Repaint, "repaint", "Paint over", "The AI paints the whole picture again. The thing changes, too"), (Kind::Make, "make", "Picture from words", "The AI paints it without a photo. Only as the first step"),
];
const BACKS: [(&str, &str); 5] = [("color", "One colour"), ("fade", "From one colour to another"), ("photo", "My own photo"), ("scene", "A place that the AI paints"), ("clear", "None, it stays clear (PNG)")];
const CORNERS: [(&str, &str); 4] = [("100 100", "Bottom right"), ("0 100", "Bottom left"), ("100 0", "Top right"), ("0 0", "Top left")];

/// Recipes to begin with: name, what for, whether the files are PNG, and the steps.
type Draft = (&'static str, &'static str, &'static str, bool, fn() -> Vec<Step>);
fn step(kind: Kind) -> Step { Step { kind, ..Step::default() } }
const DRAFTS: [Draft; 8] = [
    ("white", "White background", "For online shops and marketplaces", false, || vec![step(Kind::Cut), step(Kind::Light), Step { width: 2000, height: 2000, fill: 85, ..step(Kind::Frame) }]),
    ("scene", "In a nice place", "The AI paints a place, and the real product stands in it", false, || vec![step(Kind::Cut), Step { back: Back::Scene, width: 1536, height: 1536, fill: 55, down: 75, text: "light wooden table in a bright kitchen, soft daylight, blurred background, photo".into(), ..step(Kind::Frame) }]),
    ("colour", "Brand colours", "The same soft background for everything", false, || vec![step(Kind::Cut), step(Kind::Light), Step { back: Back::Fade, color: "#f4f6fb".into(), color2: "#c7d2ea".into(), ..step(Kind::Frame) }]),
    ("ad", "Ad with words", "Upright, for social media", false, || vec![step(Kind::Cut), Step { back: Back::Fade, color: "#fdf6ec".into(), color2: "#f0c987".into(), width: 1080, height: 1350, fill: 65, down: 40, ..step(Kind::Frame) }, Step { text: "New: {name}".into(), color: "#3b2a12".into(), size: 7, down: 100, ..step(Kind::Words) }]),
    ("clear", "Without background", "Clear parts, for designers and websites", true, || vec![step(Kind::Cut)]),
    ("larger", "Larger and sharper", "For small or old pictures", false, || vec![step(Kind::Light), step(Kind::Larger)]),
    ("words", "Picture from words", "The AI paints it. No photo needed", false, || vec![Step { text: "bread and croissants on the counter of a small bakery, bright morning light, photo".into(), width: 1536, height: 1024, ..step(Kind::Make) }]),
    ("empty", "Empty", "Add your own steps", false, Vec::new),
];

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page<'a>(title: &'a str, current: usize, is_busy: bool) -> Page<'a> { Page { title, current: MENU[current].0, refresh_secs: is_busy.then_some(4) } }
fn is_editor(user: &User) -> bool { user.need(Role::Editor).is_ok() }

/// Shows the form again when something typed was wrong.
fn retry(done: Result<Response>, view: impl FnOnce(&str) -> PageResult) -> PageResult<Response> {
    match done { Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, view(&e.message)?).into_response()), other => Ok(other?) }
}

/// One field of a form, by its name.
fn typed<'a>(fields: &'a [(String, String)], name: &str) -> &'a str { fields.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn has(fields: &[(String, String)], name: &str) -> bool { fields.iter().any(|f| f.0 == name) }
fn kind_name(kind: Kind) -> &'static str { KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.2) }
fn plural(n: usize, one: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") } }

type Fields = Form<Vec<(String, String)>>;

// ---- Sets ----

fn small_link(set: &Set, s: &Shot) -> String { format!("/pictures/{}/{}/small?v={}", set.id, s.id, s.made) }

fn set_badge(set: &Set) -> Markup {
    let failed = set.shots.iter().filter(|s| s.stage == Stage::Failed).count();
    match set.waiting() {
        0 if failed > 0 => badge("down", "✕", &format!("{failed} didn't work")),
        0 if set.shots.iter().any(|s| s.verdict == Verdict::Open) => badge("retry", "?", "To be checked"),
        0 => badge("up", "✓", "Checked"),
        n => badge("retry", "…", &format!("{n} to go")),
    }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all = app.db.read(|r| sets(r, &user))?;
    let is_busy = all.iter().any(|s| s.waiting() > 0);
    Ok(page("Pictures", 0, is_busy).show(&app, &user, html! {
        (heading("Pictures", "The same look for all your photos, made on this computer", html! { @if is_editor(&user) { a class="btn primary" href="/pictures/new" { "New pictures" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No pictures yet" } p class="muted" { "Choose a " a href=(MENU[1].0) { "recipe" } " and give it your photos." } } }
        div class="shots" { @for s in &all { a class="card shot" href={ "/pictures/" (s.id) } {
            @if let Some(x) = s.shots.iter().filter(|x| x.stage == Stage::Done).max_by_key(|x| x.verdict == Verdict::Good) { img loading="lazy" src=(small_link(s, x)) alt=""; } @else { span class="blank" {} }
            b { (s.name) } span { (set_badge(s)) } span class="muted small" { (s.recipe.name) ", " (plural(s.shots.len(), "picture")) } span class="muted small" { (time(&app.config, s.added)) @if !s.shared { ", only you" } }
        } } }
    }))
}

fn new_view(app: &App, user: &User, f: &[(String, String)], error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let recipes: Vec<Recipe> = app.db.read(|r| r.list(RECIPES))?;
    let chosen: u64 = typed(f, "recipe").parse().ok().or_else(|| recipes.first().map(|r| r.id)).unwrap_or(0);
    let versions: Vec<(String, String)> = (1..=MOST_VERSIONS).map(|n| (n.to_string(), n.to_string())).collect();
    Ok(page("New pictures", 0, false).show(app, user, html! {
        (heading("New pictures", "", html! {}))
        @if recipes.is_empty() { div class="card empty" { h2 { "First, a recipe" } p class="muted" { "It says what happens to each photo." } br; a class="btn primary" href="/picture-recipes/new" { "New recipe" } } }
        @else { form method="post" enctype="multipart/form-data" class="card narrow" {
            fieldset class="choices" { legend { "Recipe" } @for r in &recipes { label class="check" { input type="radio" name="recipe" value=(r.id) checked[r.id == chosen]; span { b { (r.name) } br; span class="muted small" { @if let Some(why) = missing(app, r) { (why) } @else { (in_short(r)) } } } } } }
            label { "Photos" span class="muted small" { "JPG or PNG, up to " (app.config.pictures.most_photos) " at once. A picture from words needs none." } input type="file" name="files" multiple accept="image/jpeg,image/png"; }
            (field("What is on the photos", "about", typed(f, "about")).hint("Like \"red leather handbag\". Only for steps that have {about} in their words.").optional())
            (select("Versions of each", "versions", &versions.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), if typed(f, "versions").is_empty() { "1" } else { typed(f, "versions") }))
            p class="muted small hint" { "More than one only makes sense when the AI paints. Then you can choose the best." }
            (field("Name", "name", typed(f, "name")).hint("Empty takes the name of the first photo").optional())
            (checkbox("Share it. Everyone with an account here can see it, and editors can change it", "shared", has(f, "shared")))
            (error_text(error))
            button class="btn primary" { "Make them" }
        } }
    }))
}

#[derive(serde::Deserialize)]
struct Wanted { recipe: Option<u64> }
async fn new_page(State(app): State<App>, Visitor(user): Visitor, axum::extract::Query(q): axum::extract::Query<Wanted>) -> PageResult {
    let f: Vec<(String, String)> = q.recipe.map(|r| ("recipe".into(), r.to_string())).into_iter().collect();
    new_view(&app, &user, &f, "")
}

/// Takes the form with photos. A problem brings back what was typed.
pub async fn take_set(app: &App, user: &User, form: Multipart) -> std::result::Result<(Set, Vec<(String, String)>), (AppError, Vec<(String, String)>)> {
    let parcel = receive(&folder(app), app.config.pictures.most_megabytes, form).await.map_err(|e| (e, vec![]))?;
    let f = parcel.fields;
    let new = NewSet { recipe: typed(&f, "recipe").parse().unwrap_or(0), name: typed(&f, "name").into(), about: typed(&f, "about").into(), versions: if typed(&f, "versions").is_empty() { 1 } else { typed(&f, "versions").parse().unwrap_or(0) }, shared: has(&f, "shared") };
    let (app, user, files) = (app.clone(), user.clone(), parcel.files);
    // Opening large photos takes a moment.
    let done = tokio::task::spawn_blocking(move || create(&app, &user, &new, &files)).await.unwrap_or_else(|_| Err(AppError::invalid("A photo can't be opened. Use JPG or PNG pictures")));
    match done { Ok(set) => Ok((set, f)), Err(e) => Err((e, f)) }
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match take_set(&app, &user, form).await { Ok((set, _)) => Ok(go(format!("/pictures/{}", set.id))), Err((e, f)) => retry(Err(e), |problem| new_view(&app, &user, &f, problem)) }
}

fn button(to: &str, class: &str, name: &str, value: &str, label: &str, text: &str) -> Markup {
    html! { form method="post" action=(to) { button class={ "btn small" (class) } name=(name) value=(value) title=(label) aria-label=(label) { (text) } } }
}

fn shot_view(app: &App, set: &Set, s: &Shot, can_change: bool) -> Markup {
    let here = format!("/pictures/{}/{}", set.id, s.id);
    let verdict = match s.verdict { Verdict::Good => " good", Verdict::Bad => " bad", Verdict::Open => "" };
    html! { div class={ "card shot" (verdict) } id={ "p" (s.id) } {
        @match s.stage {
            Stage::Done => { a href=(here) { img loading="lazy" src=(small_link(set, s)) alt=(set.file_name(s)); } }
            Stage::Waiting => { span class="blank" { @if let Some(far) = app.apps.pictures.percent(set.id, s.id) { (far) " %" } @else { "Waiting" } } }
            Stage::Failed => { span class="blank" { "✕" } p class="error small" { (s.problem) } }
        }
        span class="muted small" { (set.file_name(s)) }
        @if can_change && s.stage != Stage::Waiting { div class="row" {
            @if s.stage == Stage::Done {
                (button(&here, if s.verdict == Verdict::Good { " primary" } else { "" }, "verdict", if s.verdict == Verdict::Good { "open" } else { "good" }, "Good", "✓"))
                (button(&here, if s.verdict == Verdict::Bad { " danger" } else { "" }, "verdict", if s.verdict == Verdict::Bad { "open" } else { "bad" }, "Not good", "✕"))
            }
            (button(&format!("{here}/again"), "", "again", "1", "Make it again", "↻"))
        } }
        @else if s.verdict == Verdict::Good { (badge("up", "✓", "Good")) } @else if s.verdict == Verdict::Bad { (badge("down", "✕", "Not good")) }
    } }
}

async fn set_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let set = see(&app, &user, id)?;
    let (can_change, waiting) = (is_editor(&user), set.waiting());
    let done = set.shots.iter().filter(|s| s.stage == Stage::Done).count();
    let good = set.shots.iter().filter(|s| s.verdict == Verdict::Good).count();
    let versions = set.shots.len() / set.photos.len().max(1);
    Ok(page(&set.name, 0, waiting > 0).show(&app, &user, html! {
        (heading(&set.name, &format!("{}, {}", set.recipe.name, plural(set.shots.len(), "picture")), html! {
            @if done > 0 { a class="btn primary" href={ "/pictures/" (id) "/download" } { "Download " (if good > 0 { plural(good, "good one") } else { "all".into() }) } }
            @if can_change { a class="btn danger" href={ "/pictures/" (id) "/delete" } { "Delete" } }
        }))
        @if waiting > 0 { div class="card" { label { (set.shots.len() - waiting) " of " (set.shots.len()) " are made" progress max=(set.shots.len()) value=(set.shots.len() - waiting) {} } p class="muted small" { "You can close this page. It goes on by itself." @if set.recipe.steps.iter().any(Step::paints) && app.config.pictures.server.is_empty() { " Painting takes a minute or more for each picture without a graphics card." } } } }
        @else if can_change && set.shots.iter().any(|s| s.verdict == Verdict::Open && s.stage == Stage::Done) { p class="muted shot-note" { "Look at each picture, and mark the good ones with ✓. Then the download has only these." } }
        @if set.photos.is_empty() { div class="shots" { @for s in &set.shots { (shot_view(&app, &set, s, can_change)) } } }
        @else if versions == 1 { div class="shots" { @for s in &set.shots { (shot_view(&app, &set, s, can_change)) } } }
        @else { @for p in &set.photos { h2 { (crate::export::stem(&p.name)) } div class="shots" {
            div class="card shot" { img loading="lazy" src={ "/pictures/" (id) "/photos/" (p.id) } alt="The photo"; span class="muted small" { "Your photo" } }
            @for s in set.shots.iter().filter(|s| s.photo == p.id) { (shot_view(&app, &set, s, can_change)) }
        } } }
    }))
}

async fn shot_page(State(app): State<App>, Visitor(user): Visitor, Path((id, shot)): Path<(u64, u64)>) -> PageResult {
    let set = see(&app, &user, id)?;
    let s = set.shot(shot)?;
    let here = format!("/pictures/{id}/{shot}");
    let at = set.shots.iter().position(|x| x.id == shot).unwrap_or(0);
    let link = |n: Option<usize>, text: &str| html! { @if let Some(x) = n.and_then(|n| set.shots.get(n)) { a class="btn" href={ "/pictures/" (id) "/" (x.id) } { (text) } } };
    Ok(page(&set.name, 0, false).show(&app, &user, html! {
        (heading(&set.file_name(s), &if s.width > 0 { format!("{} × {} pixels", s.width, s.height) } else { String::new() }, html! { (link(at.checked_sub(1), "←")) (link(Some(at + 1), "→")) a class="btn" href={ "/pictures/" (id) "#p" (shot) } { "All" } }))
        @if s.stage == Stage::Done { div class="before-after" {
            @if s.photo > 0 { div class="card" { h2 { "Before" } img src={ "/pictures/" (id) "/photos/" (s.photo) } alt="The photo"; } }
            div class="card" { h2 { @if s.photo > 0 { "After" } @else { "The picture" } } img src={ (here) "/file?v=" (s.made) } alt=(set.file_name(s)); }
        }
        div class="card row" { a class="btn primary" href={ (here) "/download" } { "Download" }
            @if is_editor(&user) { form method="post" action=(here) class="row" { input type="hidden" name="next" value="1"; button class="btn" name="verdict" value="good" { "✓ Good, next" } button class="btn" name="verdict" value="bad" { "✕ Not good, next" } } }
            @match s.verdict { Verdict::Good => (badge("up", "✓", "Good")), Verdict::Bad => (badge("down", "✕", "Not good")), Verdict::Open => {} } } }
        @else { div class="card" { p { (if s.stage == Stage::Failed { s.problem.as_str() } else { "This picture isn't made yet" }) } } }
    }))
}

async fn judge_form(State(app): State<App>, Visitor(user): Visitor, Path((id, shot)): Path<(u64, u64)>, Form(f): Fields) -> PageResult<Response> {
    judge(&app, &user, id, shot, match typed(&f, "verdict") { "good" => Verdict::Good, "bad" => Verdict::Bad, _ => Verdict::Open })?;
    if !has(&f, "next") { return Ok(go(format!("/pictures/{id}#p{shot}"))) }
    let set = see(&app, &user, id)?;
    let next = set.shots.iter().find(|s| s.stage == Stage::Done && s.verdict == Verdict::Open);
    Ok(go(next.map_or_else(|| format!("/pictures/{id}"), |n| format!("/pictures/{id}/{}", n.id))))
}
async fn again_form(State(app): State<App>, Visitor(user): Visitor, Path((id, shot)): Path<(u64, u64)>) -> PageResult<Response> { again(&app, &user, id, shot)?; Ok(go(format!("/pictures/{id}#p{shot}"))) }

async fn photo_page(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap, Path((id, photo)): Path<(u64, u64)>) -> PageResult<Response> { see(&app, &user, id)?; Ok(send_file(&photo_file(&app, id, photo), "image/jpeg", &headers)?) }
async fn small_page(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap, Path((id, shot)): Path<(u64, u64)>) -> PageResult<Response> { see(&app, &user, id)?.shot(shot)?; Ok(send_file(&small_file(&app, id, shot), "image/jpeg", &headers)?) }
async fn file_page(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap, Path((id, shot)): Path<(u64, u64)>) -> PageResult<Response> { let set = see(&app, &user, id)?; set.shot(shot)?; Ok(send_file(&shot_file(&app, id, shot), set.kind().1, &headers)?) }
async fn shot_download(State(app): State<App>, Visitor(user): Visitor, Path((id, shot)): Path<(u64, u64)>) -> PageResult<Response> { let set = see(&app, &user, id)?; let s = set.shot(shot)?; Ok(download(&shot_file(&app, id, shot), &set.file_name(s), set.kind().1)?) }
async fn set_download(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { let set = see(&app, &user, id)?; Ok(crate::export::file(&format!("{}.zip", set.name), "application/zip", packed(&app, &set)?)) }

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let set = see(&app, &user, id)?;
    user.need(Role::Editor)?;
    Ok(page("Delete", 0, false).show(&app, &user, confirm("Delete", &format!("\"{}\" will be deleted, with {} and the photos here.", set.name, plural(set.shots.len(), "picture")), "Delete", &format!("/pictures/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go(MENU[0].0)) }

// ---- Recipes ----

fn in_short(r: &Recipe) -> String { if r.steps.is_empty() { "No steps yet".into() } else { r.steps.iter().map(|s| kind_name(s.kind)).collect::<Vec<_>>().join(" → ") } }

/// What a step is set to, in a few words.
fn about(s: &Step) -> String {
    let short = |t: &str| if t.chars().count() > 90 { format!("{}…", t.chars().take(90).collect::<String>()) } else { t.to_owned() };
    match s.kind {
        Kind::Cut => "Takes the background away".into(),
        Kind::Make => format!("{} × {}: {}", s.width, s.height, short(&s.text)),
        Kind::Repaint => format!("Changes {} %: {}", s.change, short(&s.text)),
        Kind::Frame => format!("{} × {}, {}{}", s.width, s.height, match s.back { Back::Color => format!("colour {}", s.color), Back::Fade => format!("from {} to {}", s.color, s.color2), Back::Photo => if s.photo > 0 { "my own photo".into() } else { "a photo that is still missing".into() }, Back::Scene => short(&s.text), Back::Clear => "clear".into() }, if s.shadow && s.back != Back::Clear { ", with a shadow" } else { "" }),
        Kind::Light => { let more: Vec<String> = [("brightness", s.bright), ("contrast", s.contrast), ("colours", s.vivid), ("warmth", s.warm)].iter().filter(|v| v.1 != 0).map(|v| format!("{} {:+}", v.0, v.1)).collect(); if s.auto && more.is_empty() { "By itself".into() } else if s.auto { format!("By itself, {}", more.join(", ")) } else if more.is_empty() { "Changes nothing".into() } else { more.join(", ") } }
        Kind::Larger => format!("{} times", s.times),
        Kind::Words => if s.text.is_empty() { "Nothing written yet".into() } else { format!("\"{}\"", short(&s.text)) },
        Kind::Logo => if s.photo > 0 { CORNERS.iter().find(|c| c.0 == corner(s)).map_or("", |c| c.1).into() } else { "The logo is still missing".into() },
    }
}
fn corner(s: &Step) -> String { format!("{} {}", if s.across >= 50 { 100 } else { 0 }, if s.down >= 50 { 100 } else { 0 }) }

async fn recipes_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<Recipe> = app.db.read(|r| r.list(RECIPES))?;
    Ok(page("Recipes", 1, false).show(&app, &user, html! {
        (heading("Recipes", "Steps that every photo goes through, so all pictures look alike", html! { @if is_editor(&user) { a class="btn primary" href="/picture-recipes/new" { "New recipe" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No recipes yet" } p class="muted" { "Begin with a ready one, like a white background." } } }
        @else { div class="card scroll" { table { thead { tr { th { "Recipe" } th { "Steps" } th {} } } tbody { @for r in &all { tr {
            td class="wide" { a href={ "/picture-recipes/" (r.id) } { (r.name) } } td { (in_short(r)) } td { @if is_editor(&user) { a class="btn small" href={ "/pictures/new?recipe=" (r.id) } { "Use it" } } }
        } } } } } }
    }))
}

fn new_recipe_view(app: &App, user: &User, f: &[(String, String)], error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let draft = if typed(f, "draft").is_empty() { "white" } else { typed(f, "draft") };
    Ok(page("New recipe", 1, false).show(app, user, html! {
        (heading("New recipe", "You can change every step later", html! {}))
        form method="post" class="card narrow" {
            fieldset class="choices" { legend { "Begin with" } @for (id, name, about, _, _) in DRAFTS { label class="check" { input type="radio" name="draft" value=(id) checked[draft == id]; span { b { (name) } br; span class="muted small" { (about) } } } } }
            (field("Name", "name", typed(f, "name")).hint("Empty takes the name above").optional())
            (error_text(error)) button class="btn primary" { "Go on" }
        }
    }))
}
async fn new_recipe_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { new_recipe_view(&app, &user, &[], "") }
async fn new_recipe_form(State(app): State<App>, Visitor(user): Visitor, Form(f): Fields) -> PageResult<Response> {
    let draft = DRAFTS.iter().find(|d| d.0 == typed(&f, "draft")).unwrap_or(&DRAFTS[0]);
    let name = if typed(&f, "name").trim().is_empty() { draft.1 } else { typed(&f, "name") };
    retry(create_recipe(&app, &user, NewRecipe { name: name.into(), steps: draft.4(), png: draft.3 }).map(|r| go(format!("/picture-recipes/{}", r.id))), |problem| new_recipe_view(&app, &user, &f, problem))
}

fn recipe_view(app: &App, user: &User, id: u64, error: &str) -> PageResult {
    let (r, can_change) = (recipe(app, id)?, is_editor(user));
    let here = format!("/picture-recipes/{id}");
    let problem = missing(app, &r);
    Ok(page(&r.name, 1, false).show(app, user, html! {
        (heading(&r.name, if r.png { "Makes PNG files" } else { "Makes JPG files" }, html! { @if can_change { @if problem.is_none() { a class="btn primary" href={ "/pictures/new?recipe=" (id) } { "Use it" } } a class="btn danger" href={ (here) "/delete" } { "Delete" } } }))
        @if let Some(problem) = problem { @if !r.steps.is_empty() { div class="card" { p { (problem) "." } } } }
        (error_text(error))
        @for (n, s) in r.steps.iter().enumerate() { div class="card row recipe-step" {
            span class="number" { (n + 1) } div class="grow" { b { (kind_name(s.kind)) } br; span class="muted small" { (about(s)) } }
            @if can_change {
                @if s.kind != Kind::Cut { a class="btn small" href={ (here) "/steps/" (s.id) } { "Change" } }
                @if n > 0 { (button(&format!("{here}/steps/{}/up", s.id), "", "go", "1", "Earlier", "↑")) }
                @if n + 1 < r.steps.len() { (button(&format!("{here}/steps/{}/down", s.id), "", "go", "1", "Later", "↓")) }
                (button(&format!("{here}/steps/{}/delete", s.id), "", "go", "1", "Take it out", "✕"))
            }
        } }
        @if can_change {
            form method="post" action={ (here) "/steps" } class="card narrow" { h2 { "Add a step" }
                fieldset class="choices" { legend { "What it does" } @for (kind, id, name, about) in KINDS { label class="check" { input type="radio" name="kind" value=(id) checked[kind == Kind::Cut]; span { b { (name) } br; span class="muted small" { (about) } } } } }
                button class="btn" { "Add" } }
            form method="post" class="card narrow" { h2 { "Name and files" } (field("Name", "name", &r.name)) (select("Files", "files", &[("jpg", "JPG, small files"), ("png", "PNG, larger, and with clear parts")], if r.png { "png" } else { "jpg" })) button class="btn" { "Save" } }
        }
    }))
}
async fn recipe_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { recipe_view(&app, &user, id, "") }
async fn recipe_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Fields) -> PageResult<Response> {
    let done = required(typed(&f, "name"), "Name", 120).and_then(|name| change_recipe(&app, &user, id, |r| { r.name = name; r.png = typed(&f, "files") == "png"; Ok(()) }));
    retry(done.map(|()| go(format!("/picture-recipes/{id}"))), |problem| recipe_view(&app, &user, id, problem))
}
async fn add_step_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Fields) -> PageResult<Response> {
    let kind = KINDS.iter().find(|k| k.1 == typed(&f, "kind")).map_or(Kind::Cut, |k| k.0);
    let new = match kind {
        Kind::Make => Step { width: 1536, height: 1024, text: "a cosy small bakery in the morning, warm light, photo".into(), ..step(kind) }, Kind::Repaint => Step { text: "watercolour painting, soft colours".into(), ..step(kind) },
        Kind::Words => Step { text: "{name}".into(), color: "#1f2937".into(), color2: "#ffffff".into(), down: 100, ..step(kind) }, Kind::Logo => Step { size: 15, across: 100, down: 100, ..step(kind) }, _ => step(kind),
    };
    retry(add_step(&app, &user, id, new).map(|s| go(if kind == Kind::Cut { format!("/picture-recipes/{id}") } else { format!("/picture-recipes/{id}/steps/{s}") })), |problem| recipe_view(&app, &user, id, problem))
}

fn step_view(app: &App, user: &User, id: u64, step: u64, new: Option<&Step>, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let r = recipe(app, id)?;
    let old = &r.steps[place_of(&r, step)?];
    let s = new.unwrap_or(old);
    let number = |label: &str, name: &str, value: i64, from: i64, to: i64, hint: &str| html! { label { (label) @if !hint.is_empty() { span class="muted small" { (hint) } } input type="number" name=(name) value=(value) min=(from) max=(to) required; } };
    let color = |label: &str, name: &str, value: &str| html! { label { (label) input type="color" name=(name) value=(value); } };
    let words = |label: &str, hint: &str| html! { label { (label) span class="muted small" { (hint) } textarea name="text" rows="3" maxlength="1000" { (s.text) } } };
    let size = html! { div class="pair" { (number("Width", "width", s.width.into(), 64, 4000, "")) (number("Height", "height", s.height.into(), 64, 4000, "")) } p class="muted small hint" { "In pixels. Shops often want 2000 × 2000, posts 1080 × 1350, website headers 1920 × 800." } };
    const PAINT_HINT: &str = "In English. Say what is there, the light, and the style, like: grey stone shelf, green plants behind, morning light, blurred background, photo. Don't name your product, or it is painted a second time";
    let back = BACKS.iter().find(|b| back_of(b.0) == s.back).map_or("color", |b| b.0);
    Ok(page("Step", 1, false).show(app, user, html! {
        (heading(kind_name(old.kind), &r.name, html! {}))
        form method="post" enctype="multipart/form-data" class="card narrow" {
            @match old.kind {
                Kind::Cut => p { "This step has no settings." }, Kind::Make => { (words("What the picture shows", PAINT_HINT)) (size) }
                Kind::Repaint => { (words("What it should look like", PAINT_HINT)) (number("How much changes", "change", s.change.into(), 5, 100, "Percent. 30 keeps most of it, 70 keeps only the idea")) }
                Kind::Frame => {
                    (size) (select("Background", "back", &BACKS, back))
                    div class="pair" { (color("Colour", "color", &s.color)) (color("Second colour, at the bottom", "color2", &s.color2)) }
                    (words("The place, if the AI paints it", PAINT_HINT))
                    label { "My own photo" span class="muted small" { "JPG or PNG. Only for this kind of background." } input type="file" name="photo" accept="image/jpeg,image/png"; }
                    @if old.photo > 0 { img class="logo-now" src={ "/picture-recipes/" (id) "/steps/" (step) "/photo?v=" (old.photo) } alt="The photo now"; }
                    (number("Size of the thing", "fill", s.fill.into(), 5, 100, "Percent of the picture"))
                    div class="pair" { (number("From left to right", "across", s.across.into(), 0, 100, "50 is the middle")) (number("From top to bottom", "down", s.down.into(), 0, 100, "50 is the middle")) }
                    (checkbox("A soft shadow below", "shadow", s.shadow))
                }
                Kind::Light => {
                    (checkbox("Find the right light by itself", "auto", s.auto))
                    div class="pair" { (number("Brightness", "bright", s.bright.into(), -100, 100, "")) (number("Contrast", "contrast", s.contrast.into(), -100, 100, "")) }
                    div class="pair" { (number("Colours", "vivid", s.vivid.into(), -100, 100, "-100 is black and white")) (number("Warmth", "warm", s.warm.into(), -100, 100, "")) }
                }
                Kind::Larger => (select("How much larger", "times", &[("2", "2 times"), ("4", "4 times")], &s.times.to_string())),
                Kind::Words => {
                    (words("What it says", "{name} becomes the file name, and {about} what you write about the photos"))
                    div class="pair" { (number("Size", "size", s.size.into(), 1, 60, "Percent of the height")) (number("From top to bottom", "down", s.down.into(), 0, 100, "100 is the bottom")) }
                    div class="pair" { (color("Colour", "color", &s.color)) (color("Colour of the band", "color2", &s.color2)) }
                    (checkbox("A band behind the words", "band", s.band))
                }
                Kind::Logo => {
                    label { "Logo" span class="muted small" { "PNG with clear parts looks best" } input type="file" name="photo" accept="image/jpeg,image/png"; }
                    @if old.photo > 0 { img class="logo-now" src={ "/picture-recipes/" (id) "/steps/" (step) "/photo?v=" (old.photo) } alt="The logo now"; }
                    (select("Corner", "corner", &CORNERS, &corner(s))) (number("Size", "size", s.size.into(), 3, 60, "Percent of the width"))
                }
            }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/picture-recipes/" (id) } { "Cancel" } }
        }
    }))
}
fn back_of(name: &str) -> Back { match name { "fade" => Back::Fade, "photo" => Back::Photo, "scene" => Back::Scene, "clear" => Back::Clear, _ => Back::Color } }

/// What was typed. Fields that this kind of step doesn't have stay as they were.
fn typed_step(f: &[(String, String)], old: &Step) -> Step {
    let number = |name: &str, old: u32| if has(f, name) { typed(f, name).trim().parse().unwrap_or(u32::MAX) } else { old };
    let turn = |name: &str, old: i32| if has(f, name) { typed(f, name).trim().parse().unwrap_or(i32::MAX) } else { old };
    let words = |name: &str, old: &str| if has(f, name) { typed(f, name).replace("\r\n", "\n") } else { old.to_owned() };
    let (across, down) = match typed(f, "corner").split_once(' ') { Some((a, d)) => (a.parse().unwrap_or(100), d.parse().unwrap_or(100)), None => (number("across", old.across), number("down", old.down)) };
    Step {
        id: old.id, kind: old.kind, photo: old.photo, text: words("text", &old.text), width: number("width", old.width), height: number("height", old.height), back: if has(f, "back") { back_of(typed(f, "back")) } else { old.back },
        color: words("color", &old.color).to_lowercase(), color2: words("color2", &old.color2).to_lowercase(), fill: number("fill", old.fill), across, down, size: number("size", old.size), change: number("change", old.change), times: number("times", old.times),
        shadow: has(f, "shadow"), band: has(f, "band"), auto: has(f, "auto"), bright: turn("bright", old.bright), contrast: turn("contrast", old.contrast), vivid: turn("vivid", old.vivid), warm: turn("warm", old.warm),
    }
}

async fn step_page(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult { step_view(&app, &user, id, step, None, "") }
async fn step_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>, form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let parcel = match receive(&folder(&app), MOST_PHOTO, form).await { Ok(p) => p, Err(e) => return retry(Err(e), |problem| step_view(&app, &user, id, step, None, problem)) };
    let r = recipe(&app, id)?;
    let new = typed_step(&parcel.fields, &r.steps[place_of(&r, step)?]);
    retry(save_step(&app, &user, id, step, new.clone(), parcel.files.first()).map(|()| go(format!("/picture-recipes/{id}"))), |problem| step_view(&app, &user, id, step, Some(&new), problem))
}
async fn up_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> { retry(move_step(&app, &user, id, step, true).map(|()| go(format!("/picture-recipes/{id}"))), |problem| recipe_view(&app, &user, id, problem)) }
async fn down_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> { retry(move_step(&app, &user, id, step, false).map(|()| go(format!("/picture-recipes/{id}"))), |problem| recipe_view(&app, &user, id, problem)) }
async fn delete_step_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> { retry(delete_step(&app, &user, id, step).map(|()| go(format!("/picture-recipes/{id}"))), |problem| recipe_view(&app, &user, id, problem)) }
async fn step_photo(State(app): State<App>, Visitor(_): Visitor, headers: HeaderMap, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> { Ok(send_file(&own_file(&app, id, step), "image/png", &headers)?) }

async fn delete_recipe_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let r = recipe(&app, id)?;
    user.need(Role::Editor)?;
    Ok(page("Delete", 1, false).show(&app, &user, confirm("Delete", &format!("The recipe \"{}\" will be deleted. Pictures that were made with it stay.", r.name), "Delete", &format!("/picture-recipes/{id}"))))
}
async fn delete_recipe_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { delete_recipe(&app, &user, id)?; Ok(go(MENU[1].0)) }

// ---- Setup ----

async fn setup_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let tools = &app.apps.pictures.tools;
    let is_busy = SKILLS.iter().any(|s| tools.fetch(*s).megabytes().is_some());
    Ok(page("Picture setup", 2, is_busy).show(&app, &user, html! {
        (heading("Picture setup", "What this computer learns, once. After that, no photo leaves it", html! {}))
        @for skill in SKILLS { @let (title, about) = match skill {
            Skill::Cutting => ("Cutting out", "Finds the main thing on a photo. Made by the IS-Net project. A photo takes a second or two."),
            Skill::Growing => ("Larger and sharper", "Made by the Real-ESRGAN project. Painted pictures get sharper with it, too."),
            Skill::Painting => ("Painting with AI", "Paints places and pictures from words, and checks that they are fit for work. Made by the LCM and Dreamshaper projects, and Falconsai. It needs a computer with 16 GB of memory, and a minute or more for each picture."),
        };
        div class="card narrow" { h2 { (title) } p class="muted" { (about) } br;
            @if skill == Skill::Painting && !app.config.pictures.server.is_empty() { p { (badge("up", "✓", "Ready")) " Another computer paints: " (app.config.pictures.server) } }
            @else if tools.fetch(skill).megabytes().is_none() && tools.is_on(&app, skill) { p { (badge("up", "✓", "Ready")) } }
            @else { (tools.fetch(skill).button("/pictures/setup", skill.name(), skill.megabytes())) }
        } }
    }))
}
async fn setup_form(State(app): State<App>, Visitor(user): Visitor, Form(f): Fields) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let skill = SKILLS.into_iter().find(|s| s.name() == typed(&f, "what")).ok_or_else(|| AppError::invalid("Choose what to download"))?;
    if app.apps.pictures.tools.fetch(skill).may_begin() {
        let app = app.clone();
        tokio::spawn(async move { app.apps.pictures.tools.fetch(skill).get(&app, skill.parts(), skill.megabytes()).await; });
    }
    Ok(go(MENU[2].0))
}

pub fn routes(large: DefaultBodyLimit) -> Router<App> {
    let photo = DefaultBodyLimit::max((MOST_PHOTO + 1) << 20);
    Router::new()
        .route("/pictures", get(list_page))
        .route("/pictures/new", get(new_page).post(new_form).layer(large))
        .route("/pictures/setup", get(setup_page).post(setup_form))
        .route("/pictures/{id}", get(set_page))
        .route("/pictures/{id}/download", get(set_download))
        .route("/pictures/{id}/delete", get(delete_page).post(delete_form))
        .route("/pictures/{id}/photos/{photo}", get(photo_page))
        .route("/pictures/{id}/{shot}", get(shot_page).post(judge_form))
        .route("/pictures/{id}/{shot}/again", post(again_form))
        .route("/pictures/{id}/{shot}/small", get(small_page))
        .route("/pictures/{id}/{shot}/file", get(file_page))
        .route("/pictures/{id}/{shot}/download", get(shot_download))
        .route("/picture-recipes", get(recipes_page))
        .route("/picture-recipes/new", get(new_recipe_page).post(new_recipe_form))
        .route("/picture-recipes/{id}", get(recipe_page).post(recipe_form))
        .route("/picture-recipes/{id}/delete", get(delete_recipe_page).post(delete_recipe_form))
        .route("/picture-recipes/{id}/steps", post(add_step_form))
        .route("/picture-recipes/{id}/steps/{step}", get(step_page).post(step_form).layer(photo))
        .route("/picture-recipes/{id}/steps/{step}/up", post(up_form))
        .route("/picture-recipes/{id}/steps/{step}/down", post(down_form))
        .route("/picture-recipes/{id}/steps/{step}/delete", post(delete_step_form))
        .route("/picture-recipes/{id}/steps/{step}/photo", get(step_photo))
}

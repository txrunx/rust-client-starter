//! The web pages for parts.

use super::check::{Cost, Mood};
use super::drawing::{sheet, About, Sheet};
use super::shape::{short, Kind, Repeat, Toward};
use super::view::{picture, Eye};
use super::*;
use crate::clock::time;
use crate::date::Date;
use crate::money;
use crate::ui::{badge, bare, brand, checkbox, confirm, error_text, field, heading, select, site, textarea, Page, PageResult, Visitor};
use axum::extract::Query;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::Form;
use maud::{html, Markup};
use std::io::Cursor;

pub const MENU: [(&str, &str, Role); 2] = [("/parts", "3D parts", Role::Viewer), ("/part-requests", "Part requests", Role::Editor)];

const KINDS: [(Kind, &str, &str); 10] = [
    (Kind::Block, "Block", "A plate or a box, with round corners if you like"), (Kind::Round, "Cylinder", "Also a cone, with another width at the end"), (Kind::Tube, "Tube", "A cylinder with a hole"),
    (Kind::Screw, "Screw hole", "For M2 to M12, with room for the head"), (Kind::Slot, "Long hole", "With round ends"), (Kind::Sides, "Hexagon", "Room for a nut, or any number of sides"),
    (Kind::Ramp, "Ramp", "For ribs and slanted sides"), (Kind::Outline, "Outline", "Any flat shape, from its corners"), (Kind::Text, "Letters", "A name or a number"), (Kind::Ball, "Ball", ""),
];
const TOWARD: [(Toward, &str, &str); 6] = [(Toward::Up, "up", "Up"), (Toward::Down, "down", "Down"), (Toward::Front, "front", "To the front"), (Toward::Back, "back", "To the back"), (Toward::Right, "right", "To the right"), (Toward::Left, "left", "To the left")];
const EMPTY_ROWS: usize = 3;

type Fields = Vec<(String, String)>;

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page<'a>(title: &'a str, current: usize, is_busy: bool) -> Page<'a> { Page { title, current: MENU[current].0, refresh_secs: is_busy.then_some(4) } }
fn is_editor(user: &User) -> bool { user.need(Role::Editor).is_ok() }
fn typed<'a>(f: &'a Fields, name: &str) -> &'a str { f.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn has(f: &Fields, name: &str) -> bool { f.iter().any(|f| f.0 == name) }
fn kind_id(kind: Kind) -> String { serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default() }
fn kind_name(kind: Kind) -> &'static str { KINDS.iter().find(|k| k.0 == kind).map_or("", |k| k.1) }
fn price(app: &App, value: f64) -> String { let c = &app.config.cad.currency; money::show((value * 10f64.powi(money::decimals(c).unwrap_or(2) as i32)).round() as i64, c) }

/// Shows the form again when something typed was wrong.
async fn retry(done: Result<Response>, view: impl AsyncFnOnce(&str) -> PageResult) -> PageResult<Response> {
    match done {
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, view(&e.message).await?).into_response()),
        other => Ok(other?),
    }
}

// ---- All parts ----

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let mut all = app.db.read(|r| r.list::<Part>(PARTS))?;
    all.sort_by_key(|p| std::cmp::Reverse(p.updated));
    Ok(page("3D parts", 0, all.iter().any(|p| p.is_writing)).show(&app, &user, html! {
        (heading("3D parts", "For 3D printing, laser cutting and the workshop", html! { @if is_editor(&user) { a class="btn primary" href="/parts/new" { "New part" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No parts yet" } p class="muted" { "Describe what you need, or begin with a ready-made part and change its sizes." } } }
        @else { div class="slides" { @for p in &all { a class="card deck" href={ "/parts/" (p.id) } {
            @if p.steps.is_empty() { div class="part-picture blank" { (if p.is_writing { "The AI is building it …" } else { "Nothing yet" }) } }
            @else { img class="part-picture" src={ "/parts/" (p.id) "/picture.png?v=" (p.updated) "&size=small" } alt="" loading="lazy"; }
            b { (if p.name.is_empty() { "New part" } else { &p.name }) }
            span class="muted small" { (p.material) " · " (time(&app.config, p.updated)) }
        } } } }
    }))
}

// ---- A new one ----

fn new_view(app: &App, user: &User, name: &str, wish: &str, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    Ok(page("New part", 0, false).show(app, user, html! {
        (heading("New part", "Describe it, or begin with a ready-made one", html! {}))
        form method="post" class="card" {
            h2 { "Describe it" }
            (textarea("What do you need?", "wish", wish, "With the sizes you know, in millimetres. For example: a holder for a 25 mm broom handle, to screw on a wall with two M4 screws."))
            (field("Name", "name", name).optional())
            (error_text(error))
            button class="btn primary" name="how" value="ai" { "Let the AI build it" }
        }
        h2 { "Ready-made" }
        p class="muted lead-in" { "Every size can be changed afterwards." }
        div class="slides" {
            @for d in drafts() { form method="post" class="card deck" {
                img class="part-picture" src={ "/parts/drafts/" (d.id) ".png" } alt="" loading="lazy";
                b { (d.name) } span class="muted small" { (d.about) }
                button class="btn" name="draft" value=(d.id) { "Use this" }
            } }
            form method="post" class="card deck" { div class="part-picture blank" { "Empty" } b { "Empty" } span class="muted small" { "Add your own steps" } button class="btn" name="draft" value="empty" { "Use this" } }
        }
    }))
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { new_view(&app, &user, "", "", "") }

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(f): Form<Fields>) -> PageResult<Response> {
    let done = async {
        if !has(&f, "draft") { return write::begin(&app, &user, typed(&f, "name"), typed(&f, "wish")).map(|p| go(format!("/parts/{}", p.0.id))) }
        let part = if typed(&f, "draft") == "empty" { Part { name: "New part".into(), ..Part::default() } } else {
            let d = require(drafts().into_iter().find(|d| d.id == typed(&f, "draft")), "Draft")?;
            Part { name: d.name, sizes: d.sizes, steps: d.steps, ..Part::default() }
        };
        create(&app, &user, part).await.map(|p| go(format!("/parts/{}", p.id)))
    }.await;
    retry(done, async |e| new_view(&app, &user, typed(&f, "name"), typed(&f, "wish"), e)).await
}

// ---- Pictures ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct Look { turn: Option<i32>, tilt: Option<i32>, size: String }

const START: (i32, i32) = (30, 30);

impl Look { fn at(&self) -> (i32, i32) { (self.turn.unwrap_or(START.0).rem_euclid(360), self.tilt.unwrap_or(START.1).clamp(-90, 90)) } }

async fn png(app: &App, sizes: &[Size], steps: &[Step], look: &Look) -> Result<Response> {
    let built = solid(app, sizes, steps).await?;
    let [r, g, b] = [1, 3, 5].map(|i| u8::from_str_radix(app.config.colors.primary.get(i..i + 2).unwrap_or("80"), 16).unwrap_or(128));
    // The colour of the company, a bit lighter, so that shadows can be seen.
    let color = [r, g, b].map(|c| (f64::from(c) * 0.7 + 255.0 * 0.3) as u8);
    let ((turn, tilt), (wide, tall)) = (look.at(), if look.size == "small" { (400, 300) } else { (800, 600) });
    let bytes = draw(app, built, move |s| {
        let mut out = Cursor::new(Vec::new());
        picture(s, Eye::new(f64::from(turn), f64::from(tilt)), wide, tall, color).write_to(&mut out, image::ImageFormat::Png).map(|()| out.into_inner())
    }).await?.map_err(AppError::internal)?;
    Ok(([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, max-age=3600")], bytes).into_response())
}

async fn picture_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>, Query(look): Query<Look>) -> PageResult<Response> { let p = load(&app, id)?; Ok(png(&app, &p.sizes, &p.steps, &look).await?) }
async fn draft_picture(State(app): State<App>, Visitor(_): Visitor, Path(name): Path<String>) -> PageResult<Response> {
    let d = require(drafts().into_iter().find(|d| name.strip_suffix(".png") == Some(&d.id)), "Draft")?;
    Ok(png(&app, &d.sizes, &d.steps, &Look { size: "small".into(), ..Look::default() }).await?)
}

/// The picture with buttons that turn it. `here` is the page and `file` the picture, both with everything but the direction.
fn turnable(here: &str, file: &str, look: &Look, name: &str) -> Markup {
    let (turn, tilt) = look.at();
    let to = |turn: i32, tilt: i32| format!("{here}turn={}&tilt={}#view", turn.rem_euclid(360), tilt.clamp(-90, 90));
    html! { figure class="part-view" id="view" {
        img src={ (file) "turn=" (turn) "&tilt=" (tilt) } alt={ "Picture of " (name) } width="800" height="600";
        figcaption class="row" {
            a class="btn" href=(to(turn - 30, tilt)) aria-label="Turn to the left" { "↶" } a class="btn" href=(to(turn + 30, tilt)) aria-label="Turn to the right" { "↷" }
            a class="btn" href=(to(turn, tilt + 30)) aria-label="More from above" { "↑" } a class="btn" href=(to(turn, tilt - 30)) aria-label="More from below" { "↓" }
            span class="spacer" {}
            @for (a, b, name) in [(START.0, START.1, "3D"), (0, 0, "Front"), (90, 0, "Side"), (0, 90, "Above")] { a class="btn" href=(to(a, b)) aria-current=[((turn, tilt) == (a, b)).then_some("true")] { (name) } }
        }
    } }
}

// ---- One part ----

fn size_text(s: &Solid) -> String { let [w, d, h] = s.size(); format!("{} × {} × {} mm", short(w), short(d), short(h)) }
fn hours(h: f64) -> String { if h < 1.0 { format!("{} min", (h * 60.0).ceil().max(1.0)) } else { format!("{h:.1} h") } }

fn facts(app: &App, p: &Part, s: &Solid, c: Cost) -> Markup {
    html! { dl class="facts" {
        dt { "Size" } dd { (size_text(s)) }
        dt { "Material" } dd { (p.material) ", " (short(p.filled)) " % filled" }
        dt { "Weight" } dd { "about " (if c.grams < 10.0 { format!("{:.1}", c.grams) } else { format!("{:.0}", c.grams) }) " g" }
        dt { "Time to print" } dd { "about " (hours(c.hours)) }
        dt { "Price for one" } dd { (price(app, c.price)) }
    } }
}

fn step_text(s: &Step) -> String {
    let sizes: Vec<&str> = match s.kind {
        Kind::Block | Kind::Ramp => vec![&s.width, &s.depth, &s.height],
        Kind::Tube => vec![&s.across, &s.inner, &s.height],
        Kind::Slot => vec![&s.width, &s.across, &s.height],
        Kind::Ball => vec![&s.across],
        Kind::Outline => vec![&s.height],
        _ => vec![&s.across, &s.height],
    };
    let more = match s.repeat { Repeat::Once => String::new(), Repeat::Grid => format!(", {} × {}", if s.count.is_empty() { "1" } else { &s.count }, if s.count_up.is_empty() { "1" } else { &s.count_up }), Repeat::Circle => format!(", {} on a circle", s.count) };
    format!("{} {}{more}", kind_name(s.kind), sizes.join(" × "))
}

async fn part_view(app: &App, user: &User, id: u64, look: &Look, wrong: Option<(&Fields, &str)>, headers: &HeaderMap) -> PageResult {
    let p = load(app, id)?;
    let (here, can) = (format!("/parts/{id}"), is_editor(user));
    let built = if p.steps.is_empty() { None } else { Some(solid(app, &p.sizes, &p.steps).await?) };
    let notes = match &built { Some(s) => { let rules = app.config.cad.clone(); draw(app, s.clone(), move |s| check::notes(s, &rules)).await? } None => vec![] };
    let value = |s: &Size| wrong.map(|w| typed(w.0, &format!("size_{}", s.name))).filter(|v| !v.is_empty()).unwrap_or(&s.value).to_owned();
    let title = if p.name.is_empty() { "New part" } else { &p.name };
    Ok(page(title, 0, p.is_writing).show(app, user, html! {
        (heading(title, &p.note, html! { @if can && !p.is_writing { a class="btn" href={ (here) "/settings" } { "Settings" } } }))
        @if p.is_writing { p class="notice" { "The AI is building this part. This page shows it as soon as it is ready." } }
        @if !p.problem.is_empty() { p class="error" role="alert" { (p.problem) } }
        @if p.is_unchecked { p class="notice" { "The AI built this. Check the sizes in the drawing before you make it, and test one piece before you make many." } }
        div class="part-pair" {
            div {
                @if built.is_some() {
                    div class="card" { (turnable(&format!("{here}?"), &format!("{here}/picture.png?v={}&", p.updated), look, title)) }
                    div class="card" {
                        h2 { "Checks for 3D printing" }
                        ul class="part-notes" { @for n in &notes { li { @match n.mood { Mood::Good => (badge("up", "✓", "Good")), Mood::Look => (badge("retry", "!", "Look")), Mood::Bad => (badge("down", "✕", "Problem")) } span { (n.text) } } } }
                    }
                } @else if !p.is_writing { div class="card empty" { h2 { "Nothing here yet" } p class="muted" { "Add the first step, for example a block." } } }
            }
            div {
                @if can && !p.sizes.is_empty() && !p.is_writing { form method="post" action={ (here) "/values" } class="card" {
                    h2 { "Sizes in mm" }
                    div class="part-sizes" { @for s in &p.sizes { (field(&spoken(&s.name), &format!("size_{}", s.name), &value(s)).hint(&s.note)) } }
                    @if let Some((_, e)) = wrong { (error_text(e)) }
                    div class="row" { button class="btn primary" { "Update" } a class="btn" href={ (here) "/sizes" } { "Edit the list" } }
                } } @else if can && !p.is_writing { p { a href={ (here) "/sizes" } { "Give sizes a name" } span class="muted small" { " so that you can change them in one place." } } }
                @if let Some(s) = &built { div class="card" {
                    h2 { "One piece" }
                    (facts(app, &p, s, cost_of(app, &p, s)))
                    p class="muted small" { "Weight, time and price are estimates. Your slicer knows it exactly." }
                    div class="row" {
                        a class="btn" href={ (here) "/file.3mf" } { "3MF" } a class="btn" href={ (here) "/file.stl" } { "STL" }
                        @if s.outline.is_some() { a class="btn" href={ (here) "/file.dxf" } { "DXF for cutting" } }
                        a class="btn" href={ (here) "/drawing" } { "Drawing" }
                    }
                } }
                @if can && !p.is_writing && !p.steps.is_empty() { form method="post" action={ (here) "/ai" } class="card" {
                    h2 { "Change it with the AI" }
                    (textarea("What should change?", "wish", "", "For example: make it 10 mm wider and add two holes at the back."))
                    button class="btn" { "Change it" }
                } }
            }
        }
        @if !p.is_writing { div class="card" {
            div class="row" { h2 { "Steps" } span class="spacer" {} @if can { a class="btn" href={ (here) "/steps/new" } { "Add a step" } } }
            @if p.steps.is_empty() { p class="muted" { "No steps yet." } }
            @else { table class="part-steps" { thead { tr { th { "Step" } th { "Shape" } th {} } } tbody { @for (n, s) in p.steps.iter().enumerate() { tr {
                td { (n + 1) ". " @if can { a href={ (here) "/steps/" (s.id) } { (if s.name.is_empty() { kind_name(s.kind) } else { &s.name }) } } @else { (if s.name.is_empty() { kind_name(s.kind) } else { &s.name }) } }
                td { @if s.cut { (badge("off", "−", "Cut away")) } @else { (badge("up", "+", "Add")) } " " (step_text(s)) }
                td { @if can { form method="post" action={ (here) "/steps/" (s.id) "/move" } class="row" {
                    @if n > 0 { button class="btn" name="to" value="up" aria-label={ "Move step " (n + 1) " up" } { "↑" } } @if n + 1 < p.steps.len() { button class="btn" name="to" value="down" aria-label={ "Move step " (n + 1) " down" } { "↓" } }
                } } }
            } } } } }
        } }
        @if can && !p.is_writing && !p.steps.is_empty() { div class="card" {
            h2 { "For customers" }
            @if let Some(token) = &p.link {
                p { "Everyone with this link sees the part and can ask for it" @if p.sizes.iter().any(|s| !s.low.is_empty()) { ", and can choose the sizes that have limits" } ":" }
                p { a class="address" href={ "/part/" (token) } { (site(app, headers)) "/part/" (token) } }
            } @else { p class="muted" { "Make a link where customers see the part, choose sizes within your limits and ask for it." } }
            form method="post" action={ (here) "/link" } {
                (checkbox("Show the price", "shows_price", p.shows_price)) (checkbox("Let them download the files", "gives_files", p.gives_files))
                div class="row" { button class="btn" name="to" value="keep" { (if p.link.is_some() { "Save" } else { "Make a link" }) } @if p.link.is_some() { button class="btn danger" name="to" value="stop" { "Stop the link" } } }
            }
        } }
    }))
}

async fn part_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(look): Query<Look>, headers: HeaderMap) -> PageResult { part_view(&app, &user, id, &look, None, &headers).await }

async fn values_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, headers: HeaderMap, Form(f): Form<Fields>) -> PageResult<Response> {
    let was = load(&app, id)?;
    let mut new = was.clone();
    for s in &mut new.sizes { let name = format!("size_{}", s.name); if has(&f, &name) { s.value = typed(&f, &name).to_owned(); } }
    let done = save(&app, &user, &was, new).await.map(|_| go(format!("/parts/{id}")));
    retry(done, async |e| part_view(&app, &user, id, &Look::default(), Some((&f, e)), &headers).await).await
}

async fn ai_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> { write::change(&app, &user, id, typed(&f, "wish"))?; Ok(go(format!("/parts/{id}"))) }

async fn link_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let (was, token) = (load(&app, id)?, random_token()?);
    let link = if typed(&f, "to") == "stop" { None } else { was.link.clone().or(Some(token)) };
    let is_unchecked = was.is_unchecked;
    if is_unchecked && link.is_some() { return Err(AppError::invalid("The AI built this part. Look at the drawing and save the sizes once before customers see it").into()) }
    save(&app, &user, &was, Part { link, shows_price: has(&f, "shows_price"), gives_files: has(&f, "gives_files"), ..was.clone() }).await?;
    Ok(go(format!("/parts/{id}")))
}

// ---- Names, limits and settings ----

fn sizes_of(f: &Fields) -> Vec<Size> {
    let column = |name: &str| f.iter().filter(|c| c.0 == name).map(|c| c.1.clone()).collect::<Vec<_>>();
    let (name, value, note, low, high) = (column("name"), column("value"), column("note"), column("low"), column("high"));
    let at = |c: &Vec<String>, n: usize| c.get(n).cloned().unwrap_or_default();
    (0..name.len()).map(|n| Size { name: at(&name, n), value: at(&value, n), note: at(&note, n), low: at(&low, n), high: at(&high, n) }).filter(|s| !(s.name.trim().is_empty() && s.value.trim().is_empty())).collect()
}

fn sizes_view(app: &App, user: &User, p: &Part, sizes: &[Size], error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let empty = vec![Size::default(); EMPTY_ROWS];
    let cell = |s: &str, name: &str, label: &str| html! { td { input name=(name) value=(s) aria-label=(label); } };
    Ok(page("Sizes", 0, false).show(app, user, html! {
        (heading("Sizes", &p.name, html! {}))
        form method="post" class="card" {
            p class="muted" { "Use these names in the steps, also in formulas like " code { "width / 2 - wall" } ". A size can use the ones above it. Customers with the link can choose a size when it has a smallest and a largest value. Clear a row to remove it." }
            div class="scroll" { table class="part-table" { thead { tr { th { "Name" } th { "Value in mm" } th { "Note" } th { "Smallest" } th { "Largest" } } } tbody {
                @for s in sizes.iter().chain(&empty) { tr { (cell(&s.name, "name", "Name")) (cell(&s.value, "value", "Value")) (cell(&s.note, "note", "Note")) (cell(&s.low, "low", "Smallest")) (cell(&s.high, "high", "Largest")) } }
            } } }
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/parts/" (p.id) } { "Cancel" } }
        }
    }))
}

async fn sizes_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let p = load(&app, id)?; sizes_view(&app, &user, &p, &p.sizes, "") }
async fn sizes_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let (was, sizes) = (load(&app, id)?, sizes_of(&f));
    let done = save(&app, &user, &was, Part { sizes: sizes.clone(), ..was.clone() }).await.map(|_| go(format!("/parts/{id}")));
    retry(done, async |e| sizes_view(&app, &user, &was, &sizes, e)).await
}

fn settings_view(app: &App, user: &User, p: &Part, filled: &str, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let materials: Vec<(&str, &str)> = app.config.cad.materials.iter().map(|m| (m.name.as_str(), m.name.as_str())).collect();
    Ok(page("Settings", 0, false).show(app, user, html! {
        (heading("Settings", &p.name, html! {}))
        div class="card narrow" {
            form method="post" {
                (field("Name", "name", &p.name)) (textarea("Note", "note", &p.note, "It is also on the drawing and on the page for customers."))
                (select("Material", "material", &materials, &p.material))
                (field("How much of the inside is filled, in percent", "filled", filled).hint("20 is usual for 3D printing. 100 is solid."))
                (error_text(error))
                div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/parts/" (p.id) } { "Cancel" } }
            }
            hr;
            div class="row" { form method="post" action={ "/parts/" (p.id) "/copy" } { button class="btn" { "Make a copy" } } a class="btn danger" href={ "/parts/" (p.id) "/delete" } { "Delete" } }
        }
    }))
}

async fn settings_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { let p = load(&app, id)?; settings_view(&app, &user, &p, &short(p.filled), "") }
async fn settings_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let was = load(&app, id)?;
    let new = Part { name: typed(&f, "name").into(), note: typed(&f, "note").into(), material: typed(&f, "material").into(), filled: typed(&f, "filled").trim().replace(',', ".").parse().unwrap_or(f64::NAN), ..was.clone() };
    let done = save(&app, &user, &was, new.clone()).await.map(|_| go(format!("/parts/{id}")));
    retry(done, async |e| settings_view(&app, &user, &new, typed(&f, "filled"), e)).await
}

async fn copy_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let p = load(&app, id)?;
    let name = format!("{} (copy)", p.name.chars().take(110).collect::<String>());
    Ok(go(format!("/parts/{}", create(&app, &user, Part { name, ..p }).await?.id)))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(page("Delete part", 0, false).show(&app, &user, confirm("Delete part", &format!("\"{}\" will be deleted, and its link stops working.", load(&app, id)?.name), "Delete", &format!("/parts/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/parts")) }

// ---- Steps ----

/// The fields that a kind of shape has: name, label and hint.
fn fields_of(kind: Kind) -> &'static [(&'static str, &'static str, &'static str)] {
    match kind {
        Kind::Block => &[("width", "Width", "From left to right"), ("depth", "Depth", "From front to back"), ("height", "Height", ""), ("corner", "Round corners", "Radius. Empty for sharp ones")],
        Kind::Round => &[("across", "Diameter", ""), ("height", "Height", ""), ("top", "Diameter at the end", "Only for a cone. 0 makes a point")],
        Kind::Tube => &[("across", "Diameter outside", ""), ("inner", "Diameter of the hole", ""), ("height", "Height", "")],
        Kind::Ball => &[("across", "Diameter", "")],
        Kind::Sides => &[("across", "From side to side", "The size of the wrench"), ("sides", "Number of sides", "Empty for 6"), ("height", "Height", "")],
        Kind::Slot => &[("width", "Length", "With the round ends"), ("across", "Width", ""), ("height", "Height", "")],
        Kind::Ramp => &[("width", "Length", "It is high on the left and ends on the right"), ("depth", "Width", ""), ("height", "Height", "")],
        Kind::Outline => &[("height", "Thickness", "")],
        Kind::Text => &[("across", "Height of the letters", ""), ("height", "Thickness", "")],
        Kind::Screw => &[("across", "Size of the screw", "4 for M4"), ("height", "Depth", "At least as thick as the part")],
    }
}

fn step_view(app: &App, user: &User, p: &Part, s: &Step, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let all = serde_json::to_value(s).map_err(AppError::internal)?;
    let now = |name: &str| all[name].as_str().unwrap_or("").to_owned();
    let one = |name: &str, label: &str, hint: &str| html! { (field(label, name, &now(name)).hint(hint).optional()) };
    let title = if s.id == 0 { "New step" } else { "Change the step" };
    let toward: Vec<(&str, &str)> = TOWARD.iter().map(|t| (t.1, t.2)).collect();
    Ok(page(title, 0, false).show(app, user, html! {
        (heading(title, &p.name, html! { @if s.id != 0 { form method="post" action={ "/parts/" (p.id) "/steps/" (s.id) "/delete" } { button class="btn danger" { "Remove this step" } } } }))
        form method="post" class="part-pair" {
            div class="card" {
                h2 { (kind_name(s.kind)) } input type="hidden" name="kind" value=(kind_id(s.kind));
                (field("Name", "name", &s.name).hint("So that you find it again.").optional())
                (select("What it does", "cut", &[("", "Adds material"), ("on", "Cuts material away")], if s.cut { "on" } else { "" }))
                @if s.kind == Kind::Outline { (textarea("Corners", "text", &s.text, "One per line, to the right and up, like: 40, 20")) }
                @if s.kind == Kind::Text { (textarea("Letters", "text", &s.text, "")) }
                div class="part-sizes" { @for (name, label, hint) in fields_of(s.kind) { (one(name, label, hint)) } }
                @if s.kind == Kind::Screw { (select("Room for the head", "head", &[("", "None"), ("flat", "Flat head, countersunk"), ("round", "Round head, sunk")], &s.head)) }
                @if !p.sizes.is_empty() { p class="muted small" { "Numbers or formulas with your sizes: " @for (n, s) in p.sizes.iter().enumerate() { @if n > 0 { ", " } code { (s.name) } " = " (s.value) } } }
                (error_text(error))
                div class="row" { button class="btn primary" { "Save" } a class="btn" href={ "/parts/" (p.id) } { "Cancel" } }
            }
            div class="card" {
                h2 { "Where" }
                div class="part-sizes" { (one("x", "To the right", "x. 0 is the middle")) (one("y", "To the back", "y. 0 is the middle")) (one("z", "Up", "z. 0 is the ground")) (one("angle", "Turned by", "In degrees")) }
                (select("It points", "toward", &toward, TOWARD.iter().find(|t| t.0 == s.toward).map_or("up", |t| t.1)))
                p class="muted small" { "This place is the middle of its foot. For a hole from above, write the height of the top and let it point down." }
                h2 { "Copies" }
                (select("How", "repeat", &[("once", "Only one"), ("grid", "Next to each other, in rows"), ("circle", "On a circle")], match s.repeat { Repeat::Once => "once", Repeat::Grid => "grid", Repeat::Circle => "circle" }))
                div class="part-sizes" { (one("count", "How many", "")) (one("gap", "Distance", "From middle to middle, or the diameter of the circle")) (one("count_up", "Rows", "")) (one("gap_up", "Distance of the rows", "")) }
            }
        }
    }))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Wanted { kind: String }

fn step_of(f: &Fields) -> Result<Step> {
    let mut all = json!({ "cut": typed(f, "cut") == "on" });
    for (name, value) in f.iter().filter(|f| f.0 != "cut" && f.0 != "id") { all[name.as_str()] = value.as_str().into(); }
    serde_json::from_value(all).map_err(|_| AppError::invalid("This step can't be read"))
}

async fn step_new(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(w): Query<Wanted>) -> PageResult {
    user.need(Role::Editor)?;
    let p = load(&app, id)?;
    if let Some(k) = KINDS.iter().find(|k| kind_id(k.0) == w.kind) { return step_view(&app, &user, &p, &Step { kind: k.0, cut: k.0 == Kind::Screw, toward: if k.0 == Kind::Screw { Toward::Down } else { Toward::Up }, ..Step::default() }, "") }
    Ok(page("New step", 0, false).show(&app, &user, html! {
        (heading("New step", "Which shape do you want to add or cut away?", html! { a class="btn" href={ "/parts/" (id) } { "Cancel" } }))
        div class="slides" { @for (kind, name, about) in KINDS { a class="card deck" href={ "/parts/" (id) "/steps/new?kind=" (kind_id(kind)) } { b { (name) } span class="muted small" { (about) } } } }
    }))
}

async fn step_add(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    let (was, step) = (load(&app, id)?, step_of(&f)?);
    let mut new = was.clone();
    new.steps.push(step.clone());
    let done = save(&app, &user, &was, new).await.map(|_| go(format!("/parts/{id}")));
    retry(done, async |e| step_view(&app, &user, &was, &step, e)).await
}

fn step_at(p: &Part, step: u64) -> Result<usize> { require(p.steps.iter().position(|s| s.id == step), "Step") }

async fn step_page(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult { let p = load(&app, id)?; let n = step_at(&p, step)?; step_view(&app, &user, &p, &p.steps[n], "") }

async fn step_form(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>, Form(f): Form<Fields>) -> PageResult<Response> {
    let was = load(&app, id)?;
    let (n, new_step) = (step_at(&was, step)?, Step { id: step, ..step_of(&f)? });
    let mut new = was.clone();
    new.steps[n] = new_step.clone();
    let done = save(&app, &user, &was, new).await.map(|_| go(format!("/parts/{id}")));
    retry(done, async |e| step_view(&app, &user, &was, &new_step, e)).await
}

async fn step_move(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>, Form(f): Form<Fields>) -> PageResult<Response> {
    let was = load(&app, id)?;
    let n = step_at(&was, step)?;
    let mut new = was.clone();
    let to = if typed(&f, "to") == "up" { n.saturating_sub(1) } else { (n + 1).min(new.steps.len() - 1) };
    new.steps.swap(n, to);
    save(&app, &user, &was, new).await?;
    Ok(go(format!("/parts/{id}")))
}

async fn step_delete(State(app): State<App>, Visitor(user): Visitor, Path((id, step)): Path<(u64, u64)>) -> PageResult<Response> {
    let was = load(&app, id)?;
    let mut new = was.clone();
    new.steps.remove(step_at(&was, step)?);
    save(&app, &user, &was, new).await?;
    Ok(go(format!("/parts/{id}")))
}

// ---- Files ----

fn file(name: &str, end: &str, kind: &'static str, bytes: Vec<u8>) -> Response {
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join("-");
    let name = if name.is_empty() { "part".to_owned() } else { name };
    ([(header::CONTENT_TYPE, kind.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.{end}\""))], bytes).into_response()
}

async fn drawn(app: &App, p: &Part) -> Result<Sheet> {
    let built = solid(app, &p.sizes, &p.steps).await?;
    if built.sides.is_empty() { return Err(AppError::invalid("There is nothing to draw yet")) }
    let (p, company, date) = (p.clone(), app.config.client.name.clone(), Date::today(&app.config).iso());
    draw(app, built, move |s| sheet(s, &About { name: &p.name, company: &company, material: &p.material, date: &date, note: &p.note })).await
}

async fn file_of(app: &App, p: &Part, end: &str) -> Result<Response> {
    if end == "pdf" { return Ok(file(&p.name, end, "application/pdf", drawn(app, p).await?.pdf().map_err(AppError::invalid)?)) }
    let built = solid(app, &p.sizes, &p.steps).await?;
    if built.sides.is_empty() { return Err(AppError::invalid("There is nothing to save yet")) }
    let name = p.name.clone();
    match end {
        "stl" => Ok(file(&p.name, end, "model/stl", draw(app, built, files::stl).await?)),
        "3mf" => Ok(file(&p.name, end, "model/3mf", draw(app, built, move |s| files::three_mf(s, &name)).await?.map_err(AppError::internal)?)),
        "dxf" => Ok(file(&p.name, end, "image/vnd.dxf", files::dxf(&built).ok_or_else(|| AppError::invalid("Only a flat part with straight sides has a cut line"))?.into_bytes())),
        _ => Err(AppError::not_found("File")),
    }
}

async fn part_file(State(app): State<App>, Visitor(_): Visitor, Path((id, name)): Path<(u64, String)>) -> PageResult<Response> { Ok(file_of(&app, &load(&app, id)?, name.strip_prefix("file.").unwrap_or("")).await?) }

async fn drawing_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let p = load(&app, id)?;
    let sheet = drawn(&app, &p).await?;
    Ok(page("Drawing", 0, false).show(&app, &user, html! {
        (heading("Drawing", &p.name, html! { a class="btn" href={ "/parts/" (id) } { "Back" } a class="btn primary" href={ "/parts/" (id) "/file.pdf" } { "PDF" } }))
        div class="card scroll" { (sheet.svg()) }
    }))
}

// ---- For customers ----

/// What someone chose, for addresses: "size_width=90&".
fn chosen_query(p: &Part) -> String { p.sizes.iter().filter(|s| !s.low.is_empty()).fold(String::new(), |all, s| format!("{all}size_{}={}&", s.name, s.value)) }
fn choices(f: &Fields) -> Fields { f.iter().filter_map(|(k, v)| Some((k.strip_prefix("size_")?.to_owned(), v.clone()))).collect() }
fn look_of(f: &Fields) -> Look { Look { turn: typed(f, "turn").parse().ok(), tilt: typed(f, "tilt").parse().ok(), size: String::new() } }

async fn customer_view(app: &App, token: &str, sent: &Fields, error: &str) -> PageResult {
    let kept = by_link(app, token)?;
    let can_choose = kept.sizes.iter().any(|s| !s.low.is_empty());
    // With a wrong size the picture shows the usual one, and the field keeps what was typed.
    let (p, s, wrong) = match build_choice(app, &kept, &choices(sent)).await {
        Ok((p, s)) => (p, s, String::new()),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => { let s = solid(app, &kept.sizes, &kept.steps).await?; (kept, s, e.message) }
        Err(e) => return Err(e.into()),
    };
    let (here, query) = (format!("/part/{token}"), chosen_query(&p));
    let c = cost_of(app, &p, &s);
    Ok(bare(app, &p.name, None, html! { main class="public part-public" {
        header class="row" { (brand(app)) }
        h1 { (p.name) } @if !p.note.is_empty() { p { (p.note) } }
        div class="part-pair" {
            div class="card" { (turnable(&format!("{here}?{query}"), &format!("{here}/picture.png?v={}&{query}", p.updated), &look_of(sent), &p.name)) }
            div {
                @if can_choose { form method="get" class="card" {
                    h2 { "Your size, in mm" }
                    div class="part-sizes" { @for s in p.sizes.iter().filter(|s| !s.low.is_empty()) {
                        @let name = format!("size_{}", s.name);
                        (field(&spoken(&s.name), &name, if has(sent, &name) { typed(sent, &name) } else { &s.value }).hint(&format!("{}{} to {}", if s.note.is_empty() { String::new() } else { format!("{}. ", s.note) }, s.low, s.high)))
                    } }
                    (error_text(&wrong))
                    button class="btn" { "Show it" }
                } }
                div class="card" {
                    dl class="facts" { dt { "Size" } dd { (size_text(&s)) } dt { "Material" } dd { (p.material) } @if p.shows_price { dt { "Price for one" } dd { "about " (price(app, c.price)) } } }
                    @if p.gives_files { div class="row" { @for end in ["3mf", "stl", "pdf"] { a class="btn" href={ (here) "/file." (end) "?" (query) } { (end.to_uppercase()) } } } }
                }
                form method="post" class="card" {
                    h2 { "Ask for it" }
                    @for s in p.sizes.iter().filter(|s| !s.low.is_empty()) { input type="hidden" name={ "size_" (s.name) } value=(s.value); }
                    (field("Your name", "person", typed(sent, "person"))) (field("Email", "email", typed(sent, "email")).email())
                    (field("How many", "pieces", if has(sent, "pieces") { typed(sent, "pieces") } else { "1" }).number(1, 100_000))
                    (textarea("Message", "message", typed(sent, "message"), ""))
                    label class="unseen" aria-hidden="true" { "Leave this empty" input name="website" tabindex="-1" autocomplete="off"; }
                    @if error != wrong { (error_text(error)) }
                    button class="btn primary" { "Send" }
                }
            }
        }
    } }))
}

async fn customer_page(State(app): State<App>, Path(token): Path<String>, Query(f): Query<Fields>) -> PageResult { customer_view(&app, &token, &f, "").await }

async fn customer_form(State(app): State<App>, Path(token): Path<String>, Form(f): Form<Fields>) -> PageResult<Response> {
    let done = async {
        // Only programs fill in what nobody can see.
        if typed(&f, "website").is_empty() {
            let ask = Ask { person: typed(&f, "person").into(), email: typed(&f, "email").into(), message: typed(&f, "message").into(), pieces: typed(&f, "pieces").trim().parse().unwrap_or(0), ..Ask::default() };
            ask_for(&app, &by_link(&app, &token)?, &choices(&f), ask).await?;
        }
        Ok(go(format!("/part/{token}/thanks")))
    }.await;
    retry(done, async |e| customer_view(&app, &token, &f, e).await).await
}

async fn thanks_page(State(app): State<App>, Path(token): Path<String>) -> PageResult {
    let p = by_link(&app, &token)?;
    Ok(bare(&app, "Thank you", None, html! { main class="public" { header class="row" { (brand(&app)) } div class="card" { h1 { "Thank you" } p { "We have your request for \"" (p.name) "\" and will answer by email." } a class="btn" href={ "/part/" (token) } { "Back to the part" } } } }))
}

async fn customer_picture(State(app): State<App>, Path(token): Path<String>, Query(f): Query<Fields>) -> PageResult<Response> { let (p, _) = build_choice(&app, &by_link(&app, &token)?, &choices(&f)).await?; Ok(png(&app, &p.sizes, &p.steps, &look_of(&f)).await?) }

async fn customer_file(State(app): State<App>, Path((token, name)): Path<(String, String)>, Query(f): Query<Fields>) -> PageResult<Response> {
    let (p, _) = build_choice(&app, &by_link(&app, &token)?, &choices(&f)).await?;
    if !p.gives_files { return Err(AppError::not_found("File").into()) }
    Ok(file_of(&app, &p, name.strip_prefix("file.").unwrap_or("")).await?)
}

// ---- Requests ----

async fn asks_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let all = app.db.read(asks)?;
    Ok(page("Part requests", 1, false).show(&app, &user, html! {
        (heading("Part requests", "What customers ask for on the pages of your parts", html! {}))
        @if all.is_empty() { div class="card empty" { h2 { "No requests yet" } p class="muted" { "Open a part and make a link for customers." } } }
        @for a in &all { div class="card" {
            div class="row" { h2 { (a.pieces) " × " (a.name) } span class="spacer" {} @if a.is_done { (badge("off", "✓", "Done")) } @else { (badge("up", "●", "New")) } }
            dl class="facts" {
                dt { "From" } dd { (a.person) ", " a href={ "mailto:" (a.email) } { (a.email) } } dt { "When" } dd { (time(&app.config, a.at)) }
                @for (name, value) in &a.sizes { dt { (spoken(name)) } dd { (value) " mm" } }
                @if let Some(p) = a.price { dt { "Price for one" } dd { (price(&app, p)) ", as shown on the page" } }
                @if !a.message.is_empty() { dt { "Message" } dd class="pre" { (a.message) } }
            }
            form method="post" action={ "/part-requests/" (a.id) } class="row" {
                button class="btn" name="to" value="copy" { "Make this size" } button class="btn" name="to" value="done" { (if a.is_done { "Open again" } else { "Done" }) } @if a.is_done { button class="btn danger" name="to" value="delete" { "Delete" } }
            }
        } }
    }))
}

async fn asks_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(f): Form<Fields>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let ask = app.db.read(|r| require(r.get::<Ask>(ASKS, id)?, "Request"))?;
    match typed(&f, "to") {
        // A part of its own with the sizes of the customer, so that the first one stays as it is.
        "copy" => {
            let p = load(&app, ask.part)?;
            let mut sizes = p.sizes.clone();
            for s in &mut sizes { if let Some((_, value)) = ask.sizes.iter().find(|a| a.0 == s.name) { s.value.clone_from(value); } }
            let name = format!("{} for {}", p.name.chars().take(60).collect::<String>(), ask.person.chars().take(50).collect::<String>());
            return Ok(go(format!("/parts/{}", create(&app, &user, Part { name, sizes, ..p }).await?.id)))
        }
        "delete" => app.db.write(|w| w.delete(ASKS, id).map(|_| ()))?,
        _ => app.db.write(|w| w.put(ASKS, id, &Ask { is_done: !ask.is_done, ..ask.clone() }))?,
    }
    Ok(go(MENU[1].0))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/parts", get(list_page))
        .route("/parts/new", get(new_page).post(new_form))
        .route("/parts/drafts/{name}", get(draft_picture))
        .route("/parts/{id}", get(part_page))
        .route("/parts/{id}/picture.png", get(picture_file))
        .route("/parts/{id}/values", post(values_form))
        .route("/parts/{id}/sizes", get(sizes_page).post(sizes_form))
        .route("/parts/{id}/settings", get(settings_page).post(settings_form))
        .route("/parts/{id}/copy", post(copy_form))
        .route("/parts/{id}/delete", get(delete_page).post(delete_form))
        .route("/parts/{id}/ai", post(ai_form))
        .route("/parts/{id}/link", post(link_form))
        .route("/parts/{id}/drawing", get(drawing_page))
        .route("/parts/{id}/steps/new", get(step_new).post(step_add))
        .route("/parts/{id}/steps/{step}", get(step_page).post(step_form))
        .route("/parts/{id}/steps/{step}/move", post(step_move))
        .route("/parts/{id}/steps/{step}/delete", post(step_delete))
        .route("/parts/{id}/{name}", get(part_file))
        .route("/part/{token}", get(customer_page).post(customer_form))
        .route("/part/{token}/thanks", get(thanks_page))
        .route("/part/{token}/picture.png", get(customer_picture))
        .route("/part/{token}/{name}", get(customer_file))
        .route("/part-requests", get(asks_page))
        .route("/part-requests/{id}", post(asks_form))
}

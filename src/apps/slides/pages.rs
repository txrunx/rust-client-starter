//! The web pages for presentations.

use super::*;
use crate::clock::time;
use crate::ui::{bare, brand, checkbox, confirm, error_text, field, heading, select, site, textarea, Page, PageResult, Visitor};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::extract::Query;
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::post;
use axum::Form;
use maud::{html, Markup};

pub const MENU: [(&str, &str, Role); 2] = [("/slides", "Presentations", Role::Viewer), ("/slides/design", "Slide design", Role::Admin)];
const KINDS: [(&str, &str); 7] = [("title", "Title"), ("points", "Points"), ("two", "Two sides"), ("table", "Table"), ("bars", "Bars"), ("number", "Large numbers"), ("quote", "Quote")];
const COUNTS: [(&str, &str); 5] = [("5", "5"), ("8", "8"), ("12", "12"), ("16", "16"), ("20", "20")];
const LOGO_AT: &str = "/slides/logo";

fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn page<'a>(title: &'a str, is_busy: bool) -> Page<'a> { Page { title, current: MENU[0].0, refresh_secs: is_busy.then_some(3) } }
fn word(kind: Kind) -> String { json!(kind).as_str().unwrap_or("points").to_owned() }

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let mut all: Vec<Deck> = app.db.read(|r| r.list::<Deck>(DECKS))?.into_iter().filter(|d| d.is_seen_by(&user)).collect();
    all.sort_by_key(|d| std::cmp::Reverse(d.updated));
    let (look, is_editor) = (look(&app)?, user.role >= Role::Editor);
    Ok(page("Presentations", all.iter().any(|d| d.is_writing)).show(&app, &user, html! {
        (heading("Presentations", "In your design, for PowerPoint and as PDF", html! { @if is_editor { a class="btn primary" href="/slides/new" { "New presentation" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No presentations yet" } p class="muted" { @if is_editor { "Make one from a few words, a text or a document." } @else { "When someone shares one, it is here." } } } }
        @else { div class="decks" { @for d in &all { a class="card deck" href={ "/slides/" (d.id) } {
            @if let Some(first) = d.slides.first() { (draw::svg(first, &look, 1, LOGO_AT)) } @else { div class="slide blank" { (if d.is_writing { "Being written …" } else { "No slides" }) } }
            b { (d.name) }
            span class="muted small" { (d.slides.len()) " slides · " (time(&app.config, d.updated)) @if !d.shared { " · only you" } }
        } } } }
    }))
}

// ---- A new one ----

#[derive(Default)]
struct NewForm { name: String, how: String, wish: String, audience: String, count: String, text: String, shared: bool, file: Option<(String, Vec<u8>)> }

fn upload_error(e: MultipartError) -> AppError { AppError::new(e.status(), "The file is too large, or it didn't arrive") }

async fn read_form(mut sent: Multipart) -> Result<NewForm> {
    let mut form = NewForm::default();
    while let Some(part) = sent.next_field().await.map_err(upload_error)? {
        let name = part.name().unwrap_or("").to_owned();
        if name == "file" {
            let file = part.file_name().unwrap_or("").to_owned();
            let bytes = part.bytes().await.map_err(upload_error)?;
            if !bytes.is_empty() { form.file = Some((file, bytes.to_vec())); }
            continue;
        }
        let value = part.text().await.map_err(upload_error)?;
        match name.as_str() { "name" => form.name = value, "how" => form.how = value, "wish" => form.wish = value, "audience" => form.audience = value, "count" => form.count = value, "text" => form.text = value, "shared" => form.shared = true, _ => {} }
    }
    Ok(form)
}

fn new_view(app: &App, user: &User, form: &NewForm, error: &str) -> Markup {
    let is_mine = form.how == "mine";
    page("New presentation", false).show(app, user, html! {
        (heading("New presentation", "", html! {}))
        form method="post" enctype="multipart/form-data" class="card narrow" {
            (field("Name", "name", &form.name))
            fieldset { legend { "How" }
                label class="check" { input type="radio" name="how" value="ai" checked[!is_mine]; span { "The AI writes it" span class="small muted" { "From what you want, and from your text or document if you add one." } } }
                label class="check" { input type="radio" name="how" value="mine" checked[is_mine]; span { "My text as it is" span class="small muted" { "No AI. A line that begins with # starts a new slide. Without such lines, an empty line does." } } }
            }
            (textarea("What it should be about", "wish", &form.wish, "Only for the AI. Like \"Show our sales team what changed this year\"."))
            div class="deck-pair" { (field("Who sees it", "audience", &form.audience).optional()) (select("Slides", "count", &COUNTS, if form.count.is_empty() { "8" } else { &form.count })) }
            (textarea("Text", "text", &form.text, "Notes, a report, or the text of your slides."))
            label { "Or a document" input type="file" name="file" accept=(crate::document::FILES); span class="small muted" { "PDF, Word, PowerPoint, Excel, web page or text. It is read once and not kept." } }
            (checkbox("Share it. Everyone with an account here can see it, and editors can change it", "shared", form.shared))
            (error_text(error))
            div class="row" { button class="btn primary" { "Create" } a class="btn" href="/slides" { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Editor)?; Ok(new_view(&app, &user, &NewForm::default(), "")) }

async fn make(app: &App, user: &User, form: &NewForm) -> Result<Deck> {
    let mut source = form.text.trim().to_owned();
    if let Some((name, bytes)) = form.file.clone() {
        let parts = tokio::task::spawn_blocking(move || crate::document::read(&name, &bytes)).await.map_err(AppError::internal)?.map_err(AppError::invalid)?;
        for p in parts { source += &format!("\n\n{}", p.text.trim()); }
    }
    if form.how == "mine" {
        if source.trim().is_empty() { return Err(AppError::invalid("Add your text or a document")) }
        return create(app, user, &form.name, form.shared, from_text(&source));
    }
    let wish = write::Wish { count: form.count.parse().unwrap_or(0), audience: form.audience.clone(), wish: form.wish.clone() };
    write::begin(app, user, &form.name, form.shared, &source, &wish).map(|d| d.0)
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, sent: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let form = read_form(sent).await?;
    match make(&app, &user, &form).await {
        Ok(d) => Ok(go(format!("/slides/{}", d.id))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, new_view(&app, &user, &form, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

// ---- One presentation ----

async fn deck_page(State(app): State<App>, Visitor(user): Visitor, headers: HeaderMap, Path(id): Path<u64>) -> PageResult {
    let (d, look) = (see(&app, &user, id)?, look(&app)?);
    let (can, here) = (d.is_changed_by(&user) && !d.is_writing, format!("/slides/{id}"));
    Ok(page(&d.name, d.is_writing).show(&app, &user, html! {
        (heading(&d.name, if d.shared { "Everyone here sees it" } else { "Only you see it" }, html! { @if !d.slides.is_empty() && !d.is_writing {
            a class="btn" href={ (here) "/show" } { "Present" }
            a class="btn" href={ (here) "/file.pdf" } { "PDF" }
            a class="btn primary" href={ (here) "/file.pptx" } { "PowerPoint" }
        } }))
        @if d.is_writing { div class="card" { p { "The AI is writing. This takes a minute or two, and this page shows it by itself." } } }
        @if !d.problem.is_empty() && !d.is_writing { div class="card" { (error_text(&d.problem)) } }
        @if d.is_unchecked && !d.slides.is_empty() { p class="notice" { "The AI wrote this without a text of yours. Check every fact and number before you show it." } }
        div class="slides" { @for (n, s) in d.slides.iter().enumerate() {
            @let is_full = draw::draw(s, &look, n + 1).is_full;
            section class="card" id={ "s" (s.id) } {
                @if can { a href={ (here) "/" (s.id) } { (draw::svg(s, &look, n + 1, LOGO_AT)) } } @else { (draw::svg(s, &look, n + 1, LOGO_AT)) }
                @if is_full { p class="error" { "There is more here than the slide has room for. Shorten it or make two slides." } }
                @if !s.doubts.is_empty() { p class="error" { "Not in your text, so check: " (s.doubts.join(", ")) } }
                @if can { div class="row" {
                    a class="btn" href={ (here) "/" (s.id) } { "Change" }
                    form method="post" action={ (here) "/" (s.id) "/move" } { input type="hidden" name="to" value="up"; button class="btn" disabled[n == 0] aria-label={ "Move slide " (n + 1) " earlier" } { "↑" } }
                    form method="post" action={ (here) "/" (s.id) "/move" } { input type="hidden" name="to" value="down"; button class="btn" disabled[n + 1 == d.slides.len()] aria-label={ "Move slide " (n + 1) " later" } { "↓" } }
                    a class="btn" href={ (here) "/new?after=" (s.id) } { "Add one after it" }
                } }
            }
        } }
        @if can {
            @if d.slides.is_empty() { p { a class="btn" href={ (here) "/new" } { "Add a slide" } } }
            div class="card narrow" {
                h2 { "Settings" }
                form method="post" action={ (here) "/settings" } { (field("Name", "name", &d.name)) (checkbox("Share it. Everyone with an account here can see it, and editors can change it", "shared", d.shared)) div class="row" { button class="btn" { "Save" } @if d.owner == user.id { a class="btn danger" href={ (here) "/delete" } { "Delete" } } } }
            }
            div class="card narrow" {
                h2 { "Link for people without an account" }
                @if let Some(token) = &d.link { p class="copy" { (site(&app, &headers)) "/show/" (token) } br; p class="muted small" { "Everyone with this link sees the slides, but not your notes." } br; }
                @else { p class="muted" { "Nobody outside can see it now." } br; }
                form method="post" action={ (here) "/link" } { button class="btn" { (if d.link.is_some() { "Stop sharing" } else { "Make a link" }) } }
            }
        }
    }))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SettingsForm { name: String, shared: Option<String> }

async fn settings_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<SettingsForm>) -> PageResult<Response> {
    let name = required(&form.name, "Name", 120)?;
    change(&app, &user, id, |d| {
        // Otherwise the owner could lose it to nobody.
        if d.owner != user.id && form.shared.is_none() { return Err(AppError::invalid("Only the person who made it can stop sharing it")) }
        (d.name, d.shared) = (name, form.shared.is_some());
        Ok(())
    })?;
    Ok(go(format!("/slides/{id}")))
}

async fn link_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let token = random_token()?;
    change(&app, &user, id, |d| { d.link = if d.link.is_some() { None } else { Some(token) }; Ok(()) })?;
    Ok(go(format!("/slides/{id}")))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let d = see(&app, &user, id)?;
    Ok(page("Delete presentation", false).show(&app, &user, confirm("Delete presentation", &format!("\"{}\" with all its slides will be deleted.", d.name), "Delete", &format!("/slides/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/slides")) }

// ---- One slide ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct SlideForm { kind: String, title: String, text: String, more: String, notes: String }

#[derive(Default, Deserialize)]
#[serde(default)]
struct Place { after: u64 }

impl SlideForm {
    fn slide(&self) -> Slide { Slide { kind: serde_json::from_value(json!(self.kind)).unwrap_or_default(), title: self.title.clone(), text: self.text.clone(), more: self.more.clone(), notes: self.notes.clone(), ..Slide::default() } }
}

fn slide_view(app: &App, user: &User, d: &Deck, s: &Slide, error: &str) -> PageResult {
    let (look, here) = (look(app)?, format!("/slides/{}", d.id));
    let place = d.slides.iter().position(|x| x.id == s.id);
    let title = place.map_or("New slide".into(), |n| format!("Slide {}", n + 1));
    Ok(page(&title, false).show(app, user, html! {
        (heading(&title, &d.name, html! { a class="btn" href={ (here) "#s" (s.id) } { "Back" } }))
        div class="slide-edit" {
            form method="post" class="card" {
                (select("Kind", "kind", &KINDS, &word(s.kind)))
                (field("Title", "title", &s.title).optional())
                (textarea("Text", "text", &s.text, "Points: one on each line. Two sides: this is the left one, and its first line is the heading. Table: | between the cells, headings first. Bars and large numbers: like \"May: 1,200\"."))
                (textarea("Second text", "more", &s.more, "Only for two sides (the right one) and quotes (who said it)."))
                (textarea("What to say", "notes", &s.notes, "Notes for the speaker. They are in the PowerPoint file, but not on the slide."))
                (error_text(error))
                div class="row" { button class="btn primary" { "Save" } }
            }
            div {
                @if let Some(n) = place {
                    div class="card" { (draw::svg(s, &look, n + 1, LOGO_AT)) }
                    @if !s.doubts.is_empty() { div class="card" { p { b { "Not in your text, so check: " } (s.doubts.join(", ")) } br; p class="muted small" { "Saving the slide means that you checked it." } } }
                    form method="post" action={ (here) "/" (s.id) "/ai" } class="card" { (textarea("Let the AI change it", "wish", "", "Like \"shorter\", \"as a table\" or \"in Spanish\". Save your own changes first.")) button class="btn" { "Change it" } }
                    form method="post" action={ (here) "/" (s.id) "/delete" } class="card" { button class="btn danger" { "Delete this slide" } }
                }
            }
        }
    }))
}

async fn slide_page(State(app): State<App>, Visitor(user): Visitor, Path((id, slide)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let d = see(&app, &user, id)?;
    let n = d.place(slide)?;
    slide_view(&app, &user, &d, &d.slides[n], "")
}

/// Saves a slide, or shows the form again with what is wrong.
fn keep(app: &App, user: &User, id: u64, new: Slide, put: impl FnOnce(&mut Deck, Slide) -> Result<()>) -> PageResult<Response> {
    match new.clone().cleaned().and_then(|s| change(app, user, id, |d| { put(d, s)?; d.number(); Ok(()) })) {
        Ok(()) => Ok(go(format!("/slides/{id}{}", if new.id > 0 { format!("/{}", new.id) } else { String::new() }))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, slide_view(app, user, &see(app, user, id)?, &new, &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn slide_form(State(app): State<App>, Visitor(user): Visitor, Path((id, slide)): Path<(u64, u64)>, Form(form): Form<SlideForm>) -> PageResult<Response> {
    keep(&app, &user, id, Slide { id: slide, ..form.slide() }, |d, s| { let n = d.place(slide)?; d.slides[n] = s; Ok(()) })
}

async fn add_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { user.need(Role::Editor)?; slide_view(&app, &user, &see(&app, &user, id)?, &Slide::default(), "") }

async fn add_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(place): Query<Place>, Form(form): Form<SlideForm>) -> PageResult<Response> {
    keep(&app, &user, id, form.slide(), |d, s| { let n = d.slides.iter().position(|x| x.id == place.after).map_or(d.slides.len(), |n| n + 1); d.slides.insert(n, s); Ok(()) })
}

#[derive(Deserialize)]
struct MoveForm { to: String }

async fn move_form(State(app): State<App>, Visitor(user): Visitor, Path((id, slide)): Path<(u64, u64)>, Form(form): Form<MoveForm>) -> PageResult<Response> {
    change(&app, &user, id, |d| {
        let n = d.place(slide)?;
        let to = if form.to == "up" { n.saturating_sub(1) } else { (n + 1).min(d.slides.len() - 1) };
        d.slides.swap(n, to);
        Ok(())
    })?;
    Ok(go(format!("/slides/{id}#s{slide}")))
}

async fn drop_form(State(app): State<App>, Visitor(user): Visitor, Path((id, slide)): Path<(u64, u64)>) -> PageResult<Response> {
    change(&app, &user, id, |d| { let n = d.place(slide)?; d.slides.remove(n); Ok(()) })?;
    Ok(go(format!("/slides/{id}")))
}

#[derive(Deserialize)]
struct AiForm { wish: String }

async fn ai_form(State(app): State<App>, Visitor(user): Visitor, Path((id, slide)): Path<(u64, u64)>, Form(form): Form<AiForm>) -> PageResult<Response> {
    match write::rewrite(&app, &user, id, slide, &form.wish) {
        Ok(_) => Ok(go(format!("/slides/{id}"))),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => { let d = see(&app, &user, id)?; let n = d.place(slide)?; Ok((e.status, slide_view(&app, &user, &d, &d.slides[n], &e.message)?).into_response()) }
        Err(e) => Err(e.into()),
    }
}

// ---- Files and showing ----

fn file(name: &str, end: &str, kind: &'static str, bytes: Vec<u8>) -> Response {
    let name: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join("-");
    let name = if name.is_empty() { "slides".to_owned() } else { name };
    ([(header::CONTENT_TYPE, kind.to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.{end}\""))], bytes).into_response()
}

fn pdf_of(app: &App, d: &Deck) -> Result<Response> {
    let (look, logo) = (look(app)?, logo(app)?);
    Ok(file(&d.name, "pdf", "application/pdf", files::pdf(&d.slides, &look, logo.as_deref()).map_err(AppError::invalid)?))
}

async fn pptx_file(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let (d, look, logo) = (see(&app, &user, id)?, look(&app)?, logo(&app)?);
    Ok(file(&d.name, "pptx", "application/vnd.openxmlformats-officedocument.presentationml.presentation", files::pptx(&d.slides, &look, logo.as_deref()).map_err(AppError::invalid)?))
}
async fn pdf_file(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { Ok(pdf_of(&app, &see(&app, &user, id)?)?) }

#[derive(Default, Deserialize)]
#[serde(default)]
struct At { n: usize }

/// One slide on the whole screen. The link to the next one has the focus, so Enter goes on.
fn stage(app: &App, d: &Deck, n: usize, here: &str, back: Markup) -> PageResult {
    let (look, last) = (look(app)?, d.slides.len());
    let n = n.clamp(1, last.max(1));
    let slide = require(d.slides.get(n - 1), "Slide")?;
    Ok(bare(app, &d.name, None, html! { div class="stage" {
        @if n < last { a class="show" href={ (here) "?n=" (n + 1) } tabindex="-1" aria-hidden="true" { (draw::svg(slide, &look, n, LOGO_AT)) } } @else { div class="show" { (draw::svg(slide, &look, n, LOGO_AT)) } }
        nav class="row" aria-label="Slides" {
            (back) span class="spacer" {}
            @if n > 1 { a class="btn" href={ (here) "?n=" (n - 1) } { "Back" } }
            span { (n) " of " (last) }
            @if n < last { a class="btn primary" href={ (here) "?n=" (n + 1) } autofocus { "Next" } }
        }
    } }))
}

async fn show_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(at): Query<At>) -> PageResult {
    stage(&app, &see(&app, &user, id)?, at.n, &format!("/slides/{id}/show"), html! { a class="btn" href={ "/slides/" (id) } { "Close" } })
}

fn by_link(app: &App, token: &str) -> Result<Deck> { app.db.read(|r| require(r.list::<Deck>(DECKS)?.into_iter().find(|d| d.link.as_deref() == Some(token)), "Presentation")) }

async fn public_page(State(app): State<App>, Path(token): Path<String>, Query(at): Query<At>) -> PageResult {
    stage(&app, &by_link(&app, &token)?, at.n, &format!("/show/{token}"), html! { (brand(&app)) a class="btn" href={ "/show/" (token) "/file.pdf" } { "PDF" } })
}
async fn public_file(State(app): State<App>, Path(token): Path<String>) -> PageResult<Response> { Ok(pdf_of(&app, &by_link(&app, &token)?)?) }

// ---- Design ----

fn design_view(app: &App, user: &User, color: &str, foot: &str, error: &str) -> PageResult {
    let look = look(app)?;
    let shown = [Slide { kind: Kind::Title, title: "Our year in numbers".into(), text: "What went well, and what comes next".into(), ..Slide::default() }, Slide { kind: Kind::Bars, title: "Orders grew in every quarter".into(), text: "Spring: 120\nSummer: 180\nAutumn: 240".into(), ..Slide::default() }];
    Ok(Page { title: "Slide design", current: MENU[1].0, refresh_secs: None }.show(app, user, html! {
        (heading("Slide design", "The same for all presentations", html! {}))
        div class="slide-edit" {
            form method="post" enctype="multipart/form-data" class="card" {
                (field("Colour", "color", color).hint("Like #2563eb."))
                (field("Line at the bottom", "foot", foot).hint("Usually the name of the company.").optional())
                label { "Logo" input type="file" name="logo" accept=".png,.jpg,.jpeg"; span class="small muted" { "PNG or JPG. It stands on white. Leave this empty to keep the logo." } }
                @if look.logo.is_some() { (checkbox("Remove the logo", "without", false)) }
                (error_text(error))
                button class="btn primary" { "Save" }
            }
            div { @for (n, s) in shown.iter().enumerate() { div class="card" { (draw::svg(s, &look, n + 1, LOGO_AT)) } } }
        }
    }))
}

async fn design_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Admin)?; let l = look(&app)?; design_view(&app, &user, &l.color, &l.foot, "") }

async fn design_form(State(app): State<App>, Visitor(user): Visitor, mut sent: Multipart) -> PageResult<Response> {
    user.need(Role::Admin)?;
    let (mut color, mut foot, mut logo, mut without) = (String::new(), String::new(), Vec::new(), false);
    while let Some(part) = sent.next_field().await.map_err(upload_error)? {
        match part.name().unwrap_or("") {
            "color" => color = part.text().await.map_err(upload_error)?,
            "foot" => foot = part.text().await.map_err(upload_error)?,
            "logo" => logo = part.bytes().await.map_err(upload_error)?.to_vec(),
            "without" => without = true,
            _ => {}
        }
    }
    match save_design(&app, &user, &color, &foot, (!logo.is_empty()).then_some(logo.as_slice()), without) {
        Ok(()) => Ok(go(MENU[1].0)),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => Ok((e.status, design_view(&app, &user, &color, &foot, &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn logo_file(State(app): State<App>) -> PageResult<Response> {
    Ok(([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-cache")], require(logo(&app)?, "Logo")?).into_response())
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/slides", get(list_page))
        .route("/slides/new", get(new_page).post(new_form))
        .route("/slides/design", get(design_page).post(design_form))
        .route(LOGO_AT, get(logo_file))
        .route("/slides/{id}", get(deck_page))
        .route("/slides/{id}/settings", post(settings_form))
        .route("/slides/{id}/link", post(link_form))
        .route("/slides/{id}/delete", get(delete_page).post(delete_form))
        .route("/slides/{id}/new", get(add_page).post(add_form))
        .route("/slides/{id}/show", get(show_page))
        .route("/slides/{id}/file.pptx", get(pptx_file))
        .route("/slides/{id}/file.pdf", get(pdf_file))
        .route("/slides/{id}/{slide}", get(slide_page).post(slide_form))
        .route("/slides/{id}/{slide}/move", post(move_form))
        .route("/slides/{id}/{slide}/ai", post(ai_form))
        .route("/slides/{id}/{slide}/delete", post(drop_form))
        .route("/show/{token}", get(public_page))
        .route("/show/{token}/file.pdf", get(public_file))
}

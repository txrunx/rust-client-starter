//! The web pages of the topics.

use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{badge, bare, brand, checkbox, confirm, error_text, field, heading, select, site as address_of, textarea, Page, PageResult, Visitor};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/topics", "Topics", Role::Viewer);
const SHOWN: usize = 100;
const START_PLACES: [&str; 3] = ["bluesky", "mastodon", "lemmy"];

fn page(title: &str, refresh: bool) -> Page<'_> {
    Page { title, current: MENU.0, refresh_secs: refresh.then_some(4) }
}

fn count(n: usize, one: &str, many: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {many}") } }

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<(Topic, TopicState, usize, usize)> = app.db.read(|r| r.list::<Topic>(TOPICS)?.into_iter().map(|t| {
        let posts = posts(r, t.id)?;
        let new = posts.iter().filter(|p| p.1.mark == Mark::New).count();
        Ok((r.get(STATES, t.id)?.unwrap_or_default(), new, posts.iter().filter(|p| p.1.mark == Mark::Kept).count(), t))
    }).map(|x: Result<_>| x.map(|(state, new, kept, t)| (t, state, new, kept))).collect())?;
    let is_editor = user.need(Role::Editor).is_ok();
    Ok(page("Topics", all.iter().any(|t| t.1.is_running)).show(&app, &user, html! {
        (heading("Topics", "What people say and ask on the internet", html! { @if is_editor { div class="row" { a class="btn" href="/topics/search" { "Search now" } a class="btn primary" href="/topics/new" { "New topic" } } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No topics yet" } p class="muted" { "Enter what a business is about, like \"bike repair\". New posts and questions about it are collected every day." } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Topic" } th class="num" { "New" } th class="num" { "Kept" } th { "Last look" } } }
            tbody { @for (topic, state, new, kept) in &all { tr {
                td { a href={ "/topics/" (topic.id) } { (topic.settings.name) } p class="muted small" { (lines(&topic.settings.words).join(", ")) } }
                td class="num" { (new) } td class="num" { (kept) }
                td { @if state.is_running { (badge("retry", "…", "Looking")) } @else if state.checked > 0 { (time(&app.config, state.checked)) } @else { "–" } }
            } } }
        } } }
        @if user.need(Role::Admin).is_ok() { p class="muted" { a href="/topics/door" { "Let AI assistants search and read" } } }
    }))
}

// ---- Settings ----

/// What was typed, as names and values, because a form has several boxes to tick.
type Typed = Vec<(String, String)>;

fn typed<'a>(form: &'a Typed, name: &str) -> &'a str { form.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn is_ticked(form: &Typed, name: &str) -> bool { form.iter().any(|f| f.0 == name) }
fn chosen(form: &Typed) -> Vec<String> { KINDS.iter().filter(|k| is_ticked(form, k.word)).map(|k| k.word.to_owned()).collect() }

fn settings(form: &Typed) -> Result<TopicSettings> {
    let own = |name: &str| typed(form, name).to_owned();
    let every_hours = typed(form, "every_hours").parse().map_err(|_| AppError::invalid("Choose how often to look"))?;
    Ok(TopicSettings { name: own("name"), words: own("words"), without: own("without"), places: chosen(form), stack: own("stack"), feeds: own("feeds"), every_hours, alert: is_ticked(form, "alert"), sum_up: is_ticked(form, "sum_up") })
}

fn form_of(s: &TopicSettings) -> Typed {
    let mut form: Typed = [("name", &s.name), ("words", &s.words), ("without", &s.without), ("stack", &s.stack), ("feeds", &s.feeds), ("every_hours", &s.every_hours.to_string())].map(|(a, b)| (a.to_owned(), b.clone())).to_vec();
    form.extend(s.places.iter().map(|p| (p.clone(), "on".to_owned())));
    for (name, is_on) in [("alert", s.alert), ("sum_up", s.sum_up)] { if is_on { form.push((name.into(), "on".into())); } }
    form
}

fn place_boxes(form: &Typed, with_feeds: bool) -> Markup {
    html! { fieldset { legend { "Where to look" }
        @for k in KINDS.iter().filter(|k| with_feeds || k.word != "feeds") { label class="check" { input type="checkbox" name=(k.word) checked[is_ticked(form, k.word)]; span { (k.name) span class="muted small" { (k.about) } } } }
    } }
}

fn form_view(app: &App, user: &User, form: &Typed, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Settings" } else { "New topic" };
    let hours = typed(form, "every_hours");
    let own = format!("Every {hours} hours");
    let mut every = vec![("0", "Only when I say so"), ("6", "Every 6 hours"), ("24", "Every day"), ("168", "Every week")];
    if !hours.is_empty() && !every.iter().any(|e| e.0 == hours) { every.push((hours, &own)); }
    page(title, false).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/topics/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card narrow" {
            (textarea("What to look for", "words", typed(form, "words"), "One search per line, with 2 or 3 words each, like: bike repair. All words of a line must stand near each other in a post."))
            (field("Name", "name", typed(form, "name")).optional())
            (textarea("Words to leave out", "without", typed(form, "without"), "Posts with one of these are skipped, one per line."))
            (place_boxes(form, true))
            (field("Stack Exchange sites", "stack", typed(form, "stack")).hint("Like diy, bicycles, cooking or money. Up to 4, with spaces between them.").optional())
            (textarea("Feeds", "feeds", typed(form, "feeds"), "One address per line: a news or blog feed, or youtube.com/channel/... Only posts with your words are taken."))
            (select("Look again", "every_hours", &every, hours))
            (checkbox("Send an alert when there is something new", "alert", is_ticked(form, "alert")))
            (checkbox("Let the AI write a summary every week (needs a key, costs some cents)", "sum_up", is_ticked(form, "sum_up")))
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Start" }) } a class="btn" href=(id.map_or("/topics".into(), |id| format!("/topics/{id}"))) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let form = form_of(&TopicSettings { places: START_PLACES.map(str::to_owned).to_vec(), every_hours: every_hours(), ..Default::default() });
    Ok(form_view(&app, &user, &form, None, ""))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Typed>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match settings(&form).and_then(|s| save(&app, None, s)) {
        Ok(topic) => { let to = format!("/topics/{}", topic.id); begin(&app, topic); Ok(Redirect::to(&to).into_response()) }
        Err(e) => Ok((e.status, form_view(&app, &user, &form, None, &e.message)).into_response()),
    }
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &form_of(&load(&app, id)?.0.settings), Some(id), ""))
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Typed>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match settings(&form).and_then(|s| save(&app, Some(id), s)) {
        Ok(_) => Ok(Redirect::to(&format!("/topics/{id}")).into_response()),
        Err(e) => Ok((e.status, form_view(&app, &user, &form, Some(id), &e.message)).into_response()),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let topic = load(&app, id)?.0;
    Ok(page("Delete topic", false).show(&app, &user, confirm("Delete topic", &format!("\"{}\" and all its posts will be deleted, also those you kept.", topic.settings.name), "Delete", &format!("/topics/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Redirect::to("/topics"))
}

// ---- One topic ----

fn post_view(app: &App, found: &Found, actions: Markup) -> Markup {
    html! { article class="post-card" {
        p class="muted small" { (places::name_of(&found.place)) " · " (found.author) " · " (time(&app.config, found.at)) @if found.answers > 0 { " · " (count(found.answers as usize, "answer", "answers")) } @if found.score > 0 { " · " (count(found.score as usize, "like", "likes")) } }
        @if !found.title.is_empty() { h3 { a href=(found.url) rel="noreferrer nofollow" { (found.title) } } }
        @if !found.text.is_empty() && found.text != found.title { p class="post-words" { (found.text) } }
        div class="row small" { @if found.title.is_empty() { a href=(found.url) rel="noreferrer nofollow" { "Open" } } (actions) }
    } }
}

fn summary_view(summary: &Summary, app: &App) -> Markup {
    let from = |posts: &[(String, String)]| html! { span class="muted small" { @for (n, (place, url)) in posts.iter().enumerate() { @if n > 0 { ", " } a href=(url) rel="noreferrer nofollow" { (places::name_of(place)) } } } };
    html! { @if summary.at > 0 {
        p { (summary.overview) }
        @if !summary.themes.is_empty() { h3 { "What people talk about" } ul class="places" { @for t in &summary.themes { li { b { (t.title) } @if !t.text.is_empty() { ": " (t.text) } " " (from(&t.posts)) } } } }
        @if !summary.questions.is_empty() { h3 { "What people ask" } ul class="places" { @for q in &summary.questions { li { (q.title) " " (from(&q.posts)) } } } }
        p class="muted small" { "Written by an AI from " (count(summary.read as usize, "post", "posts")) " on " (time(&app.config, summary.at)) ". Check a post before you rely on it." }
    } }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Filter { show: String, place: String, questions: String }

impl Filter {
    fn wants(&self, p: &Post) -> bool {
        let shown = match self.show.as_str() { "kept" => p.mark == Mark::Kept, "all" => p.mark != Mark::Hidden, "hidden" => p.mark == Mark::Hidden, _ => p.mark == Mark::New };
        shown && (self.place.is_empty() || p.found.place == self.place) && (self.questions.is_empty() || p.is_question())
    }

    /// The same view again, only with values that are known.
    fn query(&self) -> String {
        let show = if matches!(self.show.as_str(), "kept" | "all" | "hidden") { &self.show } else { "new" };
        let place = KINDS.iter().find(|k| k.word == self.place).map_or("", |k| k.word);
        format!("show={show}&place={place}{}", if self.questions.is_empty() { "" } else { "&questions=on" })
    }
}

async fn topic_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(filter): Query<Filter>, headers: HeaderMap) -> PageResult {
    let (topic, state) = load(&app, id)?;
    let (all, summary) = app.db.read(|r| Ok((posts(r, id)?, r.get::<Summary>(SUMMARIES, id)?.unwrap_or_default())))?;
    let is_editor = user.need(Role::Editor).is_ok();
    let here = format!("/topics/{id}");
    let query = filter.query();
    let shown: Vec<_> = all.iter().filter(|p| filter.wants(&p.1)).collect();
    let new = all.iter().filter(|p| p.1.mark == Mark::New).count();
    let actions = html! { @if is_editor { div class="row" { @if !state.is_running { form method="post" action={ (here) "/look" } { button class="btn primary" { "Look now" } } } a class="btn" href={ (here) "/edit" } { "Settings" } } } };
    let tabs = [("new", format!("New ({new})")), ("kept", "Kept".into()), ("all", "All".into()), ("hidden", "Hidden".into())];
    let current = query[5..].split('&').next().unwrap_or("new");
    Ok(page(&topic.settings.name, state.is_running || state.is_summing).show(&app, &user, html! {
        (heading(&topic.settings.name, &lines(&topic.settings.words).join(", "), actions))
        @if state.is_running { div class="card" { (badge("retry", "…", "Looking for new posts")) br; p class="muted" { "Each place is asked slowly, so this can take a few minutes." } } }
        @for (place, why) in &state.problems { p class="muted small" { (place) " is missing. " (why) "." } }
        @if state.is_summing || is_editor || summary.at > 0 { div class="card summary" {
            div class="head" { h2 { "This week" } span class="spacer" {} @if is_editor && !state.is_summing { form method="post" action={ (here) "/sum" } { button class="btn" { (if summary.at > 0 { "Write it again" } else { "Let the AI sum up" }) } } } }
            @if state.is_summing { (badge("retry", "…", "Being written")) }
            @else { (error_text(&summary.error)) @if summary.at == 0 { p class="muted" { "The AI reads the posts of the last 7 days and writes what people talk about and ask, with links." } } (summary_view(&summary, &app)) }
        } }
        div class="tabs below" { @for (word, label) in &tabs { a href={ (here) "?show=" (word) } aria-current=[(*word == current).then_some("page")] { (label) } } }
        form method="get" class="row below ranges" {
            input type="hidden" name="show" value=(current);
            select name="place" aria-label="Place" { option value="" { "All places" } @for k in KINDS.iter().filter(|k| topic.settings.places.iter().any(|p| p == k.word)) { option value=(k.word) selected[k.word == filter.place] { (k.name) } } }
            label class="check" { input type="checkbox" name="questions" checked[!filter.questions.is_empty()]; span { "Only questions" } }
            button class="btn" { "Show" }
            a class="btn" href={ (here) "/csv" } { "For Excel" }
        }
        @if shown.is_empty() { div class="card empty" { p class="muted" { @if state.checked == 0 { "Nothing yet." } @else { "Nothing here." } } } }
        @else { div class="card posts" { @for (key, p) in shown.iter().take(SHOWN) {
            (post_view(&app, &p.found, html! { @if is_editor { form method="post" action={ (here) "/mark?" (query) } class="row" { input type="hidden" name="key" value=(key);
                @if p.mark == Mark::Kept { button class="link" name="mark" value="seen" { "Don't keep" } } @else { button class="link" name="mark" value="kept" { "Keep" } }
                @if p.mark == Mark::Hidden { button class="link" name="mark" value="seen" { "Show again" } } @else { button class="link" name="mark" value="hidden" { "Hide" } }
            } } }))
        } } }
        @if shown.len() > SHOWN { p class="muted below" { "The newest " (SHOWN) " of " (shown.len()) " are shown." } }
        @if is_editor && new > 0 && current == "new" { form method="post" action={ (here) "/mark?" (query) } class="below" { button class="btn" name="mark" value="seen" { "Mark all as seen" } } }
        @if is_editor { div class="card" { h2 { "Page for the client" }
            @if let Some(token) = &topic.share { p { "Everyone with this link sees the summary and the posts you keep:" } p class="copy" { (address_of(&app, &headers)) "/pulse/" (token) } br; form method="post" action={ (here) "/share" } { button class="btn danger" name="on" value="no" { "Stop sharing" } } }
            @else { p class="muted" { "The summary and the posts you keep, with your logo. It can be printed." } br; form method="post" action={ (here) "/share" } { button class="btn" name="on" value="yes" { "Make a link" } } }
        } }
    }))
}

#[derive(Deserialize)]
struct MarkForm { mark: Mark, key: Option<String> }

async fn mark_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(filter): Query<Filter>, Form(form): Form<MarkForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    load(&app, id)?;
    mark(&app, id, form.key.as_deref(), form.mark)?;
    Ok(Redirect::to(&format!("/topics/{id}?{}", filter.query())))
}

async fn look_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    begin(&app, load(&app, id)?.0);
    Ok(Redirect::to(&format!("/topics/{id}")))
}

async fn sum_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    begin_summary(&app, load(&app, id)?.0)?;
    Ok(Redirect::to(&format!("/topics/{id}")))
}

#[derive(Deserialize)]
struct ShareForm { on: String }

async fn share_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ShareForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    share(&app, id, form.on == "yes")?;
    Ok(Redirect::to(&format!("/topics/{id}")))
}

async fn file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    load(&app, id)?;
    let all = app.db.read(|r| posts(r, id))?;
    let titles = ["Date", "Place", "Author", "Title", "Text", "Address", "Likes", "Answers"].map(quoted).join(",");
    let dates: Vec<String> = all.iter().map(|p| crate::date::Date::at(&app.config, p.1.found.at).iso()).collect();
    Ok(csv_file("posts.csv", &titles, all.iter().zip(&dates).filter(|(p, _)| p.1.mark != Mark::Hidden).map(|((_, p), date)| {
        let f = &p.found;
        vec![Cell::Plain(date.clone()), Cell::Text(places::name_of(&f.place)), Cell::Text(&f.author), Cell::Text(&f.title), Cell::Text(&f.text), Cell::Text(&f.url), Cell::Plain(f.score.to_string()), Cell::Plain(f.answers.to_string())]
    })))
}

/// For people without an account. The secret in the address is their key.
async fn shared_page(State(app): State<App>, Path(token): Path<String>) -> PageResult<Response> {
    let topics: Vec<Topic> = app.db.read(|r| r.list(TOPICS))?;
    let topic = require(topics.into_iter().find(|t| t.share.as_deref() == Some(token.as_str())), "Page")?;
    let (all, summary) = app.db.read(|r| Ok((posts(r, topic.id)?, r.get::<Summary>(SUMMARIES, topic.id)?.unwrap_or_default())))?;
    let kept: Vec<_> = all.iter().filter(|p| p.1.mark == Mark::Kept).take(SHOWN).collect();
    let body = html! { div class="shared-board report" {
        (brand(&app))
        div class="head" { h1 { (topic.settings.name) } }
        @if summary.at > 0 { div class="card summary" { h2 { "This week" } (summary_view(&summary, &app)) } }
        @if !kept.is_empty() { div class="card posts" { h2 { "Posts worth reading" } @for (_, p) in &kept { (post_view(&app, &p.found, html! {})) } } }
        @if summary.at == 0 && kept.is_empty() { div class="card empty" { p class="muted" { "There is nothing here yet." } } }
    } };
    Ok(([("x-robots-tag", "noindex")], bare(&app, &topic.settings.name, None, body)).into_response())
}

// ---- Search now ----

async fn search_page(State(app): State<App>, Visitor(user): Visitor, Query(form): Query<Typed>) -> PageResult<Response> {
    // Every search costs other people's servers something, so only editors may.
    user.need(Role::Editor)?;
    let (words, address) = (typed(&form, "words").trim(), typed(&form, "address").trim());
    let mut form = form.clone();
    if words.is_empty() && address.is_empty() { form.extend(START_PLACES.map(|p| (p.to_owned(), "on".to_owned()))); }
    let (mut found, mut page_read, mut error) = (None, None, String::new());
    if !words.is_empty() {
        match door::search(&app, words, &chosen(&form), typed(&form, "stack"), OLDEST_DAYS).await { Ok(f) => found = Some(f), Err(e) => error = e.message }
    } else if !address.is_empty() {
        let _turn = app.apps.topics.asked.acquire().await.map_err(AppError::internal)?;
        match read::read(&app, address).await { Ok(p) => page_read = Some(p), Err(e) => error = e }
    }
    let status = if error.is_empty() { StatusCode::OK } else { StatusCode::UNPROCESSABLE_ENTITY };
    let has_words = !words.is_empty() || address.is_empty();
    Ok((status, page("Search now", false).show(&app, &user, html! {
        (heading("Search now", "Several places at once, or one page as clean text", html! { a class="btn" href="/topics" { "Topics" } }))
        div class="pair" {
            form method="get" class="card" { h2 { "Search" } (field("Words", "words", words).hint("2 or 3 words, like: bike repair"))
                (place_boxes(&form, false)) (field("Stack Exchange sites", "stack", typed(&form, "stack")).hint("Like diy or bicycles.").optional())
                @if has_words { (error_text(&error)) } button class="btn primary" { "Search" } p class="muted small" { "It can take up to a minute." } }
            form method="get" class="card" { h2 { "Read one address" } (field("Address", "address", address).hint("A page, or a discussion on Hacker News, Stack Exchange, GitHub or Bluesky with its answers."))
                @if !has_words { (error_text(&error)) } button class="btn" { "Read" } }
        }
        @if let Some((found, problems)) = &found {
            @for why in problems { p class="muted small" { (why) "." } }
            @if found.is_empty() { div class="card empty" { p class="muted" { "Nothing was found in the last 30 days. Try fewer words." } } }
            @else { div class="card posts" { h2 { (count(found.len(), "post", "posts")) } @for f in found.iter().take(SHOWN) { (post_view(&app, f, html! {})) } } }
        }
        @if let Some(read) = &page_read { div class="card" { h2 { (read.title) } p class="muted small" { (read.url) } br; p class="page-text" { (read.text) } } }
    })).into_response())
}

// ---- The door for assistants ----

fn door_view(app: &App, user: &User, headers: &HeaderMap, new: Option<&str>) -> Result<Markup> {
    let address = format!("{}/topics/mcp", address_of(app, headers));
    let exists = door::has_key(app)?;
    Ok(page("For AI assistants", false).show(app, user, html! {
        (heading("For AI assistants", "They can search these places, read pages with their answers, and use your topics", html! {}))
        div class="card narrow" { h2 { "Key" }
            @if let Some(key) = new { p { "Copy the key now. It isn't shown again:" } p class="copy" { (key) } br; }
            @else if exists { p class="muted" { "There is a key. A new one replaces it at once, and the old one stops working." } br; }
            @else { p class="muted" { "Without a key, no assistant can use this." } br; }
            form method="post" { button class="btn" { (if exists { "Make a new key" } else { "Make a key" }) } }
        }
        div class="card" { h2 { "Connect it" }
            p { "In Claude Code, enter this line with your key:" }
            pre class="page-text" { "claude mcp add --transport http topics " (address) " --header \"Authorization: Bearer YOUR-KEY\"" } br;
            p { "Other assistants ask for the address of a remote MCP server and a header:" }
            p class="copy" { (address) } p class="copy" { "Authorization: Bearer YOUR-KEY" } br;
            p class="muted" { "It only searches and reads. Nothing can be written or changed. Posts are written by strangers, so an assistant that reads them shouldn't be allowed to send or delete things without asking you." }
        }
    }))
}

async fn door_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    Ok(door_view(&app, &user, &headers, None)?)
}

async fn door_form(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Admin)?;
    let key = door::new_key(&app)?;
    Ok(door_view(&app, &user, &headers, Some(&key))?)
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/topics", get(list_page))
        .route("/topics/new", get(new_page).post(new_form))
        .route("/topics/search", get(search_page))
        .route("/topics/door", get(door_page).post(door_form))
        .route("/topics/{id}", get(topic_page))
        .route("/topics/{id}/edit", get(edit_page).post(edit_form))
        .route("/topics/{id}/delete", get(delete_page).post(delete_form))
        .route("/topics/{id}/look", post(look_form))
        .route("/topics/{id}/sum", post(sum_form))
        .route("/topics/{id}/mark", post(mark_form))
        .route("/topics/{id}/share", post(share_form))
        .route("/topics/{id}/csv", get(file))
        .route("/pulse/{token}", get(shared_page))
}

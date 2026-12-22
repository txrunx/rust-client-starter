//! Pages for the team: the inbox, one conversation, saved answers and channels.

use super::public::log;
use super::*;
use crate::clock::{duration, time};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, site, stat, textarea, Page, PageResult, Visitor};
use axum::extract::Query;
use axum::http::{header, HeaderMap, HeaderName};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/inbox", "Inbox", Role::Editor);

const MOST_SHOWN: usize = 200;

/// The messages are a frame inside the conversation page. No other website may show either of them.
const FRAMES: (HeaderName, &str) = (
    header::CONTENT_SECURITY_POLICY,
    "default-src 'none'; img-src 'self'; style-src 'self'; frame-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'self'",
);

fn page(title: &str, refresh_secs: Option<u32>) -> Page<'_> {
    Page { title, current: "/inbox", refresh_secs }
}

#[derive(Deserialize)]
struct Filter {
    #[serde(default)]
    show: String,
}

/// The middle one of the first answer times, so one very late answer doesn't change it much.
fn usual_answer_ms(talks: &[Talk], since: u64) -> Option<u64> {
    let mut times: Vec<u64> = talks.iter().filter(|t| t.created >= since).filter_map(|t| t.first_answer_ms).collect();
    times.sort_unstable();
    times.get(times.len() / 2).copied()
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor, Query(filter): Query<Filter>) -> PageResult {
    user.need(Role::Editor)?;
    let (mut talks, channels, people) = app.db.read(|r| Ok((r.list::<Talk>(TALKS)?, r.list::<Channel>(CHANNELS)?, editors(r)?)))?;
    let now = now_ms();
    let waiting = talks.iter().filter(|t| t.waiting.is_some()).count();
    let open = talks.iter().filter(|t| t.open).count();
    let usual = usual_answer_ms(&talks, now.saturating_sub(30 * 86_400_000));
    let tabs = [("", "Waiting for an answer"), ("open", "All open"), ("mine", "Mine"), ("closed", "Closed")];
    talks.retain(|t| match filter.show.as_str() {
        "open" => t.open,
        "mine" => t.open && t.owner == Some(user.id),
        "closed" => !t.open,
        _ => t.waiting.is_some(),
    });
    // Whoever waits longest comes first. Elsewhere it's the newest.
    if filter.show.is_empty() { talks.sort_by_key(|t| t.waiting) } else { talks.sort_by_key(|t| std::cmp::Reverse(t.updated)) }
    let total = talks.len();
    let name_of = |id: Option<u64>| id.map_or("Nobody yet", |id| people.iter().find(|p| p.0 == id).map_or("Someone who left", |p| &p.1));
    let actions = html! { div class="row" { a class="btn" href="/inbox/answers" { "Saved answers" } a class="btn" href="/inbox/channels" { "Channels" } } };
    Ok(page("Inbox", Some(30)).show(&app, &user, html! {
        (heading("Inbox", "Messages from your websites, answered together", actions))
        @if channels.is_empty() {
            div class="card empty" { h2 { "No channel yet" } p class="muted" { "A channel is a place where people can write to you, like your website." } br;
                a class="btn primary" href="/inbox/channels/new" { "Add a channel" } }
        } @else {
            div class="stats" { (stat("Waiting for an answer", &waiting.to_string())) (stat("Open", &open.to_string())) (stat("Usual first answer, 30 days", &usual.map_or_else(|| "-".into(), duration))) }
            nav class="tabs inbox-tabs" aria-label="Which conversations" { @for (key, label) in tabs {
                a href={ "/inbox" @if !key.is_empty() { "?show=" (key) } } aria-current=[(key == filter.show).then_some("page")] { (label) }
            } }
            @if talks.is_empty() { div class="card empty" { p class="muted" { @if filter.show.is_empty() { "Nobody is waiting. Well done." } @else { "Nothing here." } } } }
            @else { div class="card scroll" { table {
                thead { tr { th { "From" } th { "Last message" } th { "Who answers" } th { "When" } } }
                tbody { @for t in talks.iter().take(MOST_SHOWN) { tr {
                    td { a href={ "/inbox/" (t.id) } { (who(t)) } @if channels.len() > 1 { div class="muted small" { (channels.iter().find(|c| c.id == t.channel).map_or("", |c| &c.name)) } } }
                    td class="wide" { (t.last) }
                    td { (name_of(t.owner)) }
                    td { @if let Some(since) = t.waiting { (badge("retry", "…", &format!("Waiting {}", duration(now.saturating_sub(since))))) } @else { (time(&app.config, t.updated)) } }
                } } }
            } }
            @if total > MOST_SHOWN { p class="muted small" { "These are " (MOST_SHOWN) " of " (total) "." } } }
        }
    }))
}

#[derive(Deserialize)]
struct Chosen {
    /// The saved answer to put into the text field.
    #[serde(default)]
    answer: Option<u64>,
}

fn show_talk(app: &App, user: &User, id: u64, typed: Option<&str>, chosen: Option<u64>, error: &str) -> PageResult {
    user.need(Role::Editor)?;
    let (talk, answers, people, talks, channel) = app.db.read(|r| {
        let talk: Talk = require(r.get(TALKS, id)?, "Conversation")?;
        let channel: Option<Channel> = r.get(CHANNELS, talk.channel)?;
        Ok((talk, r.list::<Answer>(ANSWERS)?, editors(r)?, r.list::<Talk>(TALKS)?, channel))
    })?;
    let here = format!("/inbox/{id}");
    let earlier: Vec<&Talk> = talks.iter().rev().filter(|t| t.id != id && !t.email.is_empty() && t.email == talk.email).take(10).collect();
    let text = typed.unwrap_or_else(|| answers.iter().find(|a| Some(a.id) == chosen).map_or("", |a| &a.text));
    let owner_left = talk.owner.filter(|o| people.iter().all(|p| p.0 != *o));
    let name = who(&talk);
    let actions = html! { div class="row" {
        @if talk.open { (badge("retry", "…", "Open")) } @else { (badge("up", "✓", "Closed")) }
        a class="btn danger" href={ (here) "/delete" } { "Delete" }
    } };
    Ok(page(&name, None).show(app, user, html! {
        (heading(&name, "", actions))
        div class="beside" {
            div {
                iframe class="messages" src={ (here) "/messages" } title="Messages" {}
                form method="post" action={ (here) "/reply" } {
                    label { "Your answer" textarea name="text" maxlength=(LONGEST) required autofocus { (text) } }
                    (error_text(error))
                    div class="row" {
                        button class="btn primary" name="how" value="send" { "Send" }
                        button class="btn" name="how" value="close" { "Send and close" }
                        button class="btn" name="how" value="note" { "Save as note" }
                    }
                }
                p class="muted small" { br; "Only your team sees notes." }
            }
            div {
                form method="post" class="card" {
                    label { "Who answers" select name="owner" {
                        option value="" { "Nobody yet" }
                        @for (id, name) in &people { option value=(id) selected[talk.owner == Some(*id)] { (name) } }
                        @if let Some(id) = owner_left { option value=(id) selected { "Someone who left" } }
                    } }
                    div class="row" {
                        button class="btn" name="open" value=(talk.open) { "Save" }
                        button class="btn" name="open" value=(!talk.open) { @if talk.open { "Close" } @else { "Open again" } }
                    }
                }
                div class="card" { dl class="facts" {
                    dt { "Email" } dd { @if talk.email.is_empty() { "Not given" } @else { (talk.email) } }
                    dt { "Wrote in" } dd { (channel.map_or_else(String::new, |c| c.name)) }
                    dt { "Started" } dd { (time(&app.config, talk.created)) }
                    @if let Some(ms) = talk.first_answer_ms { dt { "First answer" } dd { "after " (duration(ms)) } }
                }
                @if !talk.problem.is_empty() { br; p class="error small" { "Email not sent: " (talk.problem) } }
                @else if talk.mail_due.is_some() { br; p class="muted small" { "They haven't seen your answer yet, so they get it by email." } }
                @else if talk.unseen.is_some() { br; p class="muted small" { "They haven't opened the page since your answer." } } }
                @if !answers.is_empty() { div class="card" { h2 { "Saved answers" } @for a in &answers { p { a href={ (here) "?answer=" (a.id) } { (a.name) } } } } }
                @if !earlier.is_empty() { div class="card" { h2 { "Other conversations" } @for t in &earlier { p { a href={ "/inbox/" (t.id) } { (time(&app.config, t.created)) } div class="muted small" { (t.last) } } } } }
            }
        }
    }))
}

async fn talk_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Query(chosen): Query<Chosen>) -> PageResult<Response> {
    Ok(([FRAMES], show_talk(&app, &user, id, None, chosen.answer, "")?).into_response())
}

async fn messages_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let messages = app.db.read(|r| { require(r.get::<Talk>(TALKS, id)?, "Conversation")?; messages(r, id) })?;
    Ok(([FRAMES], log(&app, &messages, true)).into_response())
}

#[derive(Deserialize)]
struct ReplyForm {
    text: String,
    #[serde(default)]
    how: String,
}

async fn reply_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ReplyForm>) -> PageResult<Response> {
    let sent = reply(&app, &user, id, Reply { text: form.text.clone(), note: form.how == "note", close: form.how == "close" });
    Ok(match sent {
        Ok(_) if form.how == "close" => Redirect::to("/inbox").into_response(),
        Ok(_) => Redirect::to(&format!("/inbox/{id}")).into_response(),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => (e.status, [FRAMES], show_talk(&app, &user, id, Some(&form.text), None, &e.message)?).into_response(),
        Err(e) => return Err(e.into()),
    })
}

#[derive(Deserialize)]
struct SettingsForm {
    open: bool,
    owner: String,
}

async fn set_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<SettingsForm>) -> PageResult<Redirect> {
    set(&app, &user, id, Settings { open: form.open, owner: form.owner.parse().ok() })?;
    Ok(Redirect::to(&format!("/inbox/{id}")))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let talk: Talk = app.db.read(|r| require(r.get(TALKS, id)?, "Conversation"))?;
    let text = "All its messages and notes are deleted, for you and for the visitor. This can't be undone.";
    Ok(page("Delete conversation", None).show(&app, &user, confirm(&format!("Delete the conversation with {}?", who(&talk)), text, "Delete", &format!("/inbox/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove(&app, &user, id)?;
    Ok(Redirect::to("/inbox"))
}

async fn answers_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let answers: Vec<Answer> = app.db.read(|r| r.list(ANSWERS))?;
    let add = html! { div class="row" { a class="btn" href="/inbox" { "Back to the inbox" } a class="btn primary" href="/inbox/answers/new" { "New answer" } } };
    Ok(page("Saved answers", None).show(&app, &user, html! {
        (heading("Saved answers", "Texts you use often. One click puts them into a conversation, where you can still change them", add))
        @if answers.is_empty() { div class="card empty" { h2 { "None yet" } p class="muted" { "Start with opening hours, prices and delivery." } } }
        @for a in &answers { div class="card" { div class="row between" { h2 { (a.name) } a class="btn" href={ "/inbox/answers/" (a.id) } { "Edit" } } p class="pre" { (a.text) } } }
    }))
}

/// `a.id` is 0 for a new one.
fn answer_form(app: &App, user: &User, a: &Answer, error: &str) -> Markup {
    let title = if a.id == 0 { "New answer" } else { "Edit answer" };
    page(title, None).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &a.name).hint("Only your team sees it, like \"Opening hours\""))
            (textarea("Text", "text", &a.text, ""))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href="/inbox/answers" { "Cancel" } }
        }
        @if a.id != 0 { form method="post" action={ "/inbox/answers/" (a.id) "/delete" } { button class="btn danger" { "Delete this answer" } } }
    })
}

#[derive(Deserialize)]
struct AnswerForm {
    name: String,
    text: String,
}

fn answer_saved(app: &App, user: &User, id: u64, form: AnswerForm) -> PageResult<Response> {
    let typed = Answer { id, name: form.name, text: form.text };
    Ok(match save_answer(app, user, id, typed.clone()) {
        Ok(_) => Redirect::to("/inbox/answers").into_response(),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => (e.status, answer_form(app, user, &typed, &e.message)).into_response(),
        Err(e) => return Err(e.into()),
    })
}

async fn new_answer(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(answer_form(&app, &user, &Answer { id: 0, name: String::new(), text: String::new() }, ""))
}

async fn new_answer_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<AnswerForm>) -> PageResult<Response> {
    answer_saved(&app, &user, 0, form)
}

async fn edit_answer(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(answer_form(&app, &user, &app.db.read(|r| require(r.get(ANSWERS, id)?, "Saved answer"))?, ""))
}

async fn edit_answer_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<AnswerForm>) -> PageResult<Response> {
    answer_saved(&app, &user, id, form)
}

async fn delete_answer(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove_answer(&app, &user, id)?;
    Ok(Redirect::to("/inbox/answers"))
}

async fn channels_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let channels: Vec<Channel> = app.db.read(|r| r.list(CHANNELS))?;
    let add = html! { div class="row" { a class="btn" href="/inbox" { "Back to the inbox" } a class="btn primary" href="/inbox/channels/new" { "New channel" } } };
    let websites = &app.config.server.websites;
    Ok(page("Channels", None).show(&app, &user, html! {
        (heading("Channels", "Places where people can write to you", add))
        @for c in &channels {
            @let address = format!("{}/talk/{}", site(&app, &headers), c.code);
            div class="card" {
                div class="row between" { h2 { (c.name) } @if c.open { (badge("up", "✓", "Open")) } @else { (badge("", "■", "Not open")) } span class="spacer" {} a class="btn" href={ "/inbox/channels/" (c.id) } { "Edit" } }
                dl class="facts" { dt { "Link" } dd { span class="copy" { (address) } } }
                details { summary { "Put it on a website" }
                    p { "The simplest way is a button or link to the address above." }
                    @if websites.is_empty() { p class="muted small" { "To show it inside a page, first add the website to " b { "websites" } " under [server] in client.toml." } }
                    @else { p class="muted small" { "Or paste this into a page of " (websites.join(", ")) ":" }
                        p class="copy" { "<iframe src=\"" (address) "\" title=\"Chat\" style=\"width:100%;height:600px;border:0\"></iframe>" } }
                }
            }
        }
        @if !mails::is_ready(&app) { p class="muted small" { "Answers aren't sent by email yet, so visitors must keep the page open. To change that, fill in [mail] and site under [server] in client.toml." } }
    }))
}

/// `c.id` is 0 for a new one.
fn channel_form(app: &App, user: &User, c: &Channel, error: &str) -> Markup {
    let title = if c.id == 0 { "New channel" } else { "Edit channel" };
    let delete = html! { @if c.id != 0 { a class="btn danger" href={ "/inbox/channels/" (c.id) "/delete" } { "Delete" } } };
    page(title, None).show(app, user, html! {
        (heading(title, "", delete))
        form method="post" class="card narrow" {
            (field("Name", "name", &c.name).hint("Like \"Website\" or \"Online shop\". Visitors see it in the browser tab"))
            (textarea("Greeting", "greeting", &c.greeting, "Say when you answer, like \"We answer Monday to Friday, 9 to 17\" (optional)"))
            (checkbox("People can start new conversations", "open", c.open))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href="/inbox/channels" { "Cancel" } }
        }
    })
}

#[derive(Deserialize)]
struct ChannelForm {
    name: String,
    greeting: String,
    #[serde(default)]
    open: String,
}

fn channel_saved(app: &App, user: &User, id: u64, form: ChannelForm) -> PageResult<Response> {
    let typed = Channel { id, code: String::new(), name: form.name, greeting: form.greeting, open: !form.open.is_empty() };
    Ok(match save_channel(app, user, id, typed.clone()) {
        Ok(_) => Redirect::to("/inbox/channels").into_response(),
        Err(e) if e.status == StatusCode::UNPROCESSABLE_ENTITY => (e.status, channel_form(app, user, &typed, &e.message)).into_response(),
        Err(e) => return Err(e.into()),
    })
}

async fn new_channel(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(channel_form(&app, &user, &Channel { open: true, ..Channel::default() }, ""))
}

async fn new_channel_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<ChannelForm>) -> PageResult<Response> {
    channel_saved(&app, &user, 0, form)
}

fn load_channel(app: &App, user: &User, id: u64) -> Result<Channel> {
    user.need(Role::Editor)?;
    app.db.read(|r| require(r.get(CHANNELS, id)?, "Channel"))
}

async fn edit_channel(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    Ok(channel_form(&app, &user, &load_channel(&app, &user, id)?, ""))
}

async fn edit_channel_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ChannelForm>) -> PageResult<Response> {
    channel_saved(&app, &user, id, form)
}

async fn delete_channel(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let channel = load_channel(&app, &user, id)?;
    let count = app.db.read(|r| Ok(r.list::<Talk>(TALKS)?.iter().filter(|t| t.channel == id).count()))?;
    let text = format!("Its {count} conversations are deleted too, and the link stops working. This can't be undone. To keep them, only untick \"People can start new conversations\".");
    Ok(page("Delete channel", None).show(&app, &user, confirm(&format!("Delete {}?", channel.name), &text, "Delete", "/inbox/channels")))
}

async fn delete_channel_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove_channel(&app, &user, id)?;
    Ok(Redirect::to("/inbox/channels"))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/inbox", get(list_page))
        .route("/inbox/{id}", get(talk_page).post(set_send))
        .route("/inbox/{id}/messages", get(messages_page))
        .route("/inbox/{id}/reply", post(reply_send))
        .route("/inbox/{id}/delete", get(delete_page).post(delete_send))
        .route("/inbox/answers", get(answers_page))
        .route("/inbox/answers/new", get(new_answer).post(new_answer_send))
        .route("/inbox/answers/{id}", get(edit_answer).post(edit_answer_send))
        .route("/inbox/answers/{id}/delete", post(delete_answer))
        .route("/inbox/channels", get(channels_page))
        .route("/inbox/channels/new", get(new_channel).post(new_channel_send))
        .route("/inbox/channels/{id}", get(edit_channel).post(edit_channel_send))
        .route("/inbox/channels/{id}/delete", get(delete_channel).post(delete_channel_send))
}

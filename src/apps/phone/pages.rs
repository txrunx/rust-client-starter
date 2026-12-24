//! The web pages of the phone assistant.

use super::*;
use crate::clock::{duration, time};
use crate::export::{csv_file, Cell};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, stat, textarea, Page, PageResult, Visitor};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/phone", "Phone assistant", Role::Editor);
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MOST_SHOWN: usize = 50;
const EXAMPLE: &str = "We are open Monday to Friday from 9 to 17, and closed on public holidays.\nOur address is ...\n\nQuestions people often ask:\n- How much is ...?\n- Can I park there? ...";

type Fields = Vec<(String, String)>;

fn page(title: &str) -> Page<'_> { Page { title, current: MENU.0, refresh_secs: None } }
fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }

fn state(call: &Call) -> Markup {
    match (call.ended, call.request.is_empty(), call.done) {
        (None, ..) => badge("retry", "…", "Going on"),
        (_, false, false) => badge("down", "!", "To do"),
        (_, false, true) => badge("up", "✓", "Done"),
        _ => match call.person { Person::Reached => badge("up", "✓", "Connected"), Person::NotReached => badge("retry", "?", "Nobody answered"), _ => badge("new", "–", "Answered") },
    }
}

fn call_rows(app: &App, calls: &[Call]) -> Markup {
    html! { @for c in calls.iter().take(MOST_SHOWN) { a class="pick" href={ "/phone-calls/" (c.id) } {
        b { (c.from) } span class="muted small" { (time(&app.config, c.started)) @if let Some(end) = c.ended { " · " (duration(end.saturating_sub(c.started))) } }
        @if !c.request.is_empty() { span class="cut-two" { (c.request.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(" · ")) } }
        span { (state(c)) }
    } } }
}

// ---- All assistants ----

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let (lines, all, cost) = app.db.read(|r| Ok((r.list::<Line>(LINES)?, calls(r, None)?, spent(&app, r)?)))?;
    let real: Vec<Call> = all.into_iter().filter(|c| !c.is_practice()).collect();
    let (open, rest): (Vec<Call>, Vec<Call>) = real.into_iter().partition(|c| c.ended.is_some() && !c.request.is_empty() && !c.done);
    let today = Date::today(&app.config);
    let is_today = |c: &&Call| Date::at(&app.config, c.started) == today;
    Ok(page("Phone assistant").show(&app, &user, html! {
        (heading("Phone assistant", "Answers calls, notes requests and connects callers to a person", html! { a class="btn primary" href="/phone/new" { "New assistant" } }))
        @if lines.is_empty() { div class="card empty" { h2 { "Nobody answers the phone yet" } p class="muted" { "Write down what callers often ask. You can try the assistant in writing before you connect a phone number." } a class="btn" href="/phone/new" { "New assistant" } } }
        @else {
            div class="stats" { (stat("To do", &open.len().to_string())) (stat("Calls today", &open.iter().chain(&rest).filter(is_today).count().to_string())) (stat("AI this month", &format!("${cost:.2} of ${:.0}", app.config.phone.most_per_month))) }
            div class="helpers" { @for l in &lines { a class="card helper" href={ "/phone/" (l.id) } { div { h2 { (l.settings.name) } p class="muted" { (if l.settings.paused { "Paused" } else { l.settings.greeting.as_str() }) } } } } }
            div class="card" { h2 { "Requests to do" } @if open.is_empty() { p class="muted" { "Nothing is open." } } (call_rows(&app, &open)) }
            div class="card" { h2 { "Other calls" } @if rest.is_empty() { p class="muted" { "No calls yet." } } (call_rows(&app, &rest)) }
        }
    }))
}

fn form_view(app: &App, user: &User, s: &Settings, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit assistant" } else { "New assistant" };
    let greeting = format!("Hello, this is the AI assistant of {}. How can I help you?", app.config.client.name);
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Name", "name", &s.name).hint("Like: Reception."))
            (textarea("Greeting", "greeting", if id.is_none() && s.greeting.is_empty() { &greeting } else { &s.greeting }, "The first words of every call. Say that it is an AI: in many places this is the law."))
            div class="tall-text" { (textarea("What should it know?", "about", if id.is_none() && s.about.is_empty() { EXAMPLE } else { &s.about }, "Opening hours, prices, the way to you, and how it should work. It only tells callers what is written here.")) }
            (textarea("What should it note down?", "asks", &s.asks, "One per line. For a restaurant: name, phone number, day and time, number of people."))
            (field("Language", "language", &s.language).hint("Like en-US, en-GB, de-DE, es-ES or fr-FR."))
            fieldset { legend { "A person who can take over" }
                (field("Phone number", "person", &s.person).hint("With its country, like +1 555 123 4567. Leave it empty if nobody should be called.").optional())
                span { "Days" } div class="row" { @for (n, day) in DAYS.iter().enumerate() { (checkbox(day, &format!("day{n}"), s.days[n])) } }
                div class="row" { label { "From" input type="time" name="from" value=(s.from) required; } label { "To" input type="time" name="to" value=(s.to) required; } }
                (field("If nobody answers, say", "not_reached", &s.not_reached))
            }
            details { summary { "More settings" } br;
                (field("If the assistant can't work, say", "closed", &s.closed))
                (field("Seconds of silence before it asks if someone is there", "silence", &s.silence.to_string()).number(3, 60))
                (select("Voice from", "voice_from", &[("", "The provider's standard"), ("Google", "Google"), ("Amazon", "Amazon"), ("ElevenLabs", "ElevenLabs")], &s.voice_from))
                (field("Voice", "voice", &s.voice).hint("Its name in the provider's list, like en-US-Chirp3-HD-Aoede. Empty is the standard voice.").optional())
                (checkbox("Paused. Calls go to the person, or hear the sentence above", "paused", s.paused))
            }
            br; (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ (id.map_or("/phone".into(), |id| format!("/phone/{id}"))) } { "Cancel" } }
        }
    })
}

fn settings_of(form: &Fields) -> Settings {
    let own = |name: &str| form.iter().find(|f| f.0 == name).map_or(String::new(), |f| f.1.clone());
    let has = |name: &str| form.iter().any(|f| f.0 == name);
    Settings {
        name: own("name"), greeting: own("greeting"), about: own("about"), asks: own("asks"), language: own("language"), voice_from: own("voice_from"), voice: own("voice"), person: own("person"),
        days: std::array::from_fn(|n| has(&format!("day{n}"))), from: own("from"), to: own("to"), not_reached: own("not_reached"), closed: own("closed"), silence: own("silence").parse().unwrap_or(0), paused: has("paused"),
    }
}

fn saved(app: &App, user: &User, id: Option<u64>, form: &Fields) -> PageResult<Response> {
    let settings = settings_of(form);
    match save(app, user, id, settings.clone()) {
        Ok(line) => Ok(go(format!("/phone/{}", line.id))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, form_view(app, user, &settings, id, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { user.need(Role::Editor)?; Ok(form_view(&app, &user, &Settings::default(), None, "")) }
async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Fields>) -> PageResult<Response> { saved(&app, &user, None, &form) }
async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(form_view(&app, &user, &load(&app, &user, id)?.settings, Some(id), "")) }
async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> { saved(&app, &user, Some(id), &form) }

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let line = load(&app, &user, id)?;
    Ok(page("Delete assistant").show(&app, &user, confirm("Delete assistant", &format!("{} will be deleted for good, with all its calls and requests.", line.settings.name), "Delete", &format!("/phone/{id}"))))
}
async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/phone")) }

// ---- One assistant ----

fn setup(app: &App, line: &Line) -> Markup {
    let site = &app.config.server.site;
    html! { details class="card" { summary { b { "Connect a phone number" } } br;
        ol class="steps" {
            li { "Get an account and a number at Twilio, and accept the AI features in its voice settings." }
            li { "Put the account's Auth Token into the environment variable TWILIO_AUTH_TOKEN on this server. " (if app.apps.phone.secret.is_some() { badge("up", "✓", "Is set") } else { badge("down", "!", "Missing") }) }
            li { "Set " code { "server.site" } " in client.toml to the public address of this server. It must begin with https. " (if site.starts_with("https://") { badge("up", "✓", "Is set") } else { badge("down", "!", "Missing") }) }
            li { "Open the number at Twilio. Under \"A call comes in\", choose Webhook and HTTP POST, and enter this address:"
                br; code class="address" { (if site.is_empty() { "https://your-address" } else { site }) "/call/" (line.code) } }
        }
        p class="muted small" { "Twilio, the voice and the AI all charge by use. Prices are on their websites." }
    } }
}

async fn line_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let line = load(&app, &user, id)?;
    let own = app.db.read(|r| calls(r, Some(id)))?;
    let (practice, real): (Vec<Call>, Vec<Call>) = own.into_iter().partition(Call::is_practice);
    let has_requests = real.iter().any(|c| !c.request.is_empty());
    let s = &line.settings;
    Ok(page(&s.name).show(&app, &user, html! {
        (heading(&s.name, if s.paused { "Paused" } else { &s.greeting }, html! { div class="row" {
            a class="btn" href={ "/phone/" (id) "/edit" } { "Edit" }
            form method="post" action={ "/phone/" (id) "/practice" } { button class="btn primary" { "Try it in writing" } }
        } }))
        (setup(&app, &line))
        div class="card" { h2 { "Calls" } @if real.is_empty() { p class="muted" { "No calls yet." } } (call_rows(&app, &real)) @if has_requests { br; a class="btn" href={ "/phone/" (id) "/requests.csv" } { "Requests as a spreadsheet" } } }
        @if !practice.is_empty() { div class="card" { h2 { "Practice" } (call_rows(&app, &practice)) } }
        a class="muted small" href={ "/phone/" (id) "/delete" } { "Delete this assistant" }
    }))
}

async fn practice_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { Ok(go(format!("/phone-calls/{}", practise(&app, &user, id)?.id))) }

async fn requests_file(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    load(&app, &user, id)?;
    let all: Vec<Call> = app.db.read(|r| calls(r, Some(id)))?.into_iter().filter(|c| !c.is_practice() && !c.request.is_empty()).collect();
    let rows: Vec<(String, String)> = all.iter().map(|c| (time(&app.config, c.started), c.request.iter().map(|(what, answer)| format!("{what}: {answer}")).collect::<Vec<_>>().join("\n"))).collect();
    let cells = all.iter().zip(&rows).map(|(c, (at, request))| vec![Cell::Text(at), Cell::Text(&c.from), Cell::Text(request), Cell::Text(if c.done { "yes" } else { "no" })]);
    Ok(csv_file("requests.csv", "Time,From,Request,Done", cells))
}

// ---- One call ----

fn call_view(app: &App, user: &User, id: u64, typed: &str, error: &str) -> Result<Markup> {
    let (line, call, said) = load_call(app, user, id)?;
    let is_open = call.ended.is_none();
    let title = if call.is_practice() { "Practice call" } else { &call.from };
    let length = call.ended.map_or(String::new(), |end| format!(" · {}", duration(end.saturating_sub(call.started))));
    Ok(Page { refresh_secs: (is_open && !call.is_practice()).then_some(3), ..page(title) }.show(app, user, html! {
        (heading(title, &format!("{} · {}{length}", line.settings.name, time(&app.config, call.started)), html! { a class="btn" href={ "/phone/" (line.id) } { "To the assistant" } }))
        @if !call.request.is_empty() { div class="card asks" { h2 { "Request" }
            dl class="facts" { @for (what, answer) in &call.request { dt { (what) } dd { (answer) } } }
            @if !call.is_practice() { form method="post" action={ "/phone-calls/" (id) "/done" } { button class={ "btn" (if call.done { "" } else { " primary" }) } name="done" value=(if call.done { "no" } else { "yes" }) { (if call.done { "Open it again" } else { "Done" }) } } }
        } }
        div class="talk" { @for s in &said { p class=(match s.who { Speaker::Caller => "mine", Speaker::Line => "", Speaker::Note => "note" }) { (s.text) } } }
        @if call.is_practice() && is_open {
            form method="post" action={ "/phone-calls/" (id) "/say" } class="card" id="now" { (field("What the caller says", "text", typed)) (error_text(error)) button class="btn primary" { "Say it" } }
        } @else if !is_open { p class="muted" { "The call is over." } br; }
        p class="muted small" { "AI for this call: " (format!("${:.3}", call.cost)) " · " a href={ "/phone-calls/" (id) "/delete" } { "Delete this call" } }
    }))
}

async fn call_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(call_view(&app, &user, id, "", "")?) }

async fn say_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(words): Form<Words>) -> PageResult<Response> {
    match practise_saying(&app, &user, id, &words.text).await {
        Ok(()) => Ok(go(format!("/phone-calls/{id}#now"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, call_view(&app, &user, id, &words.text, &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Deserialize)]
struct DoneForm { done: String }
async fn done_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<DoneForm>) -> PageResult<Response> { set_done(&app, &user, id, form.done == "yes")?; Ok(go(format!("/phone-calls/{id}"))) }

async fn delete_call_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    load_call(&app, &user, id)?;
    Ok(page("Delete call").show(&app, &user, confirm("Delete call", "What was said and the request will be deleted for good.", "Delete", &format!("/phone-calls/{id}"))))
}
async fn delete_call_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let (line, ..) = load_call(&app, &user, id)?;
    remove_call(&app, &user, id)?;
    Ok(go(format!("/phone/{}", line.id)))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/phone", get(list_page))
        .route("/phone/new", get(new_page).post(new_form))
        .route("/phone/{id}", get(line_page))
        .route("/phone/{id}/edit", get(edit_page).post(edit_form))
        .route("/phone/{id}/delete", get(delete_page).post(delete_form))
        .route("/phone/{id}/practice", post(practice_form))
        .route("/phone/{id}/requests.csv", get(requests_file))
        .route("/phone-calls/{id}", get(call_page))
        .route("/phone-calls/{id}/say", post(say_form))
        .route("/phone-calls/{id}/done", post(done_form))
        .route("/phone-calls/{id}/delete", get(delete_call_page).post(delete_call_form))
}

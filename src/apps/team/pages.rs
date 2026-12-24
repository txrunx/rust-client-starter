//! The web pages of the AI team.

use super::*;
use crate::clock::time;
use crate::document::{self, FILES as KINDS};
use crate::rich::shown;
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, textarea, Page, PageResult, Visitor};
use axum::extract::multipart::{Multipart, MultipartError};
use axum::extract::Query;
use axum::http::header;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/team", "AI team", Role::Editor);
const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MOST_SHOWN: usize = 30;

type Fields = Vec<(String, String)>;

fn page(title: &str) -> Page<'_> { Page { title, current: MENU.0, refresh_secs: None } }
fn go(to: impl AsRef<str>) -> Response { Redirect::to(to.as_ref()).into_response() }
fn one<'a>(form: &'a Fields, name: &str) -> &'a str { form.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str()) }
fn has(form: &Fields, name: &str) -> bool { form.iter().any(|f| f.0 == name) }

/// A round sign with the first letter.
fn face(id: u64, name: &str) -> Markup {
    html! { span class={ "face face-" (id % 6) } aria-hidden="true" { (name.chars().next().unwrap_or('?').to_uppercase()) } }
}

/// Ready-made helpers to begin with.
pub fn ready_made(kind: &str) -> Settings {
    let (name, role, job, searches, reads_web, mails) = match kind {
        "research" => ("Nora", "Finds things out", "Find out what the person wants to know and compare several sources. Begin with the answer in two or three sentences. Then give the details as a list or table, with the page behind each fact. Say what you could not find, and what the sources disagree about.", true, true, false),
        "write" => ("Leo", "Writes and improves texts", "Write texts that sound like a person: short sentences, common words, no exaggeration. Keep the facts exactly as you got them. When you improve a text, keep its meaning and say in one line what you changed. Learn from corrections and keep the wishes about style in your notes.", false, false, false),
        "mail" => ("Mia", "Prepares and sends emails", "Prepare emails that are friendly and short, with one clear request. Use the facts from the chat and your files, and never promise prices, dates or discounts that nobody gave you. When the text is ready, send it with your tool, where the person sees it first.", false, false, true),
        "watch" => ("Theo", "Reads the same pages again and again", "Read the pages you are given and say what is new since last time. Keep what you found in a file, one for each page, so you can compare. If nothing changed, say so in one sentence.", false, true, false),
        _ => ("", "", "", false, false, false),
    };
    Settings { name: name.into(), role: role.into(), job: job.into(), searches, reads_web, mails, ..Settings::default() }
}

const KINDS_OF_HELPERS: [(&str, &str, &str); 5] = [
    ("research", "Researcher", "Searches the web, compares sources and links them"),
    ("write", "Writer", "Writes and improves texts, and learns your style"),
    ("mail", "Mail helper", "Prepares emails and sends them after your yes"),
    ("watch", "Watcher", "Reads the same pages regularly and says what is new"),
    ("own", "Something else", "Begin with an empty page"),
];

// ---- The team ----

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    let (team, mut chats, used) = app.db.read(|r| Ok((helpers(r, user.id)?, r.list::<Chat>(CHATS)?.into_iter().filter(|c| c.owner == user.id).collect::<Vec<_>>(), uses(&app, r)?)))?;
    chats.sort_by_key(|c| std::cmp::Reverse(c.updated));
    let refresh_secs = chats.iter().any(|c| c.is_working && c.asks.is_none()).then_some(5);
    let name_of = |id: &u64| team.iter().find(|h| h.id == *id).map_or("(gone)", |h| h.settings.name.as_str());
    let actions = html! { div class="row" { @if team.len() > 1 { a class="btn" href="/team/together" { "Chat with several" } } a class="btn primary" href="/team/new" { "New helper" } } };
    Ok(Page { refresh_secs, ..page("AI team") }.show(&app, &user, html! {
        (heading("AI team", "Helpers with their own job, notes and files. They ask before anything is sent", actions))
        @for (c, asks) in chats.iter().filter_map(|c| c.asks.as_ref().map(|a| (c, a))) { a class="card pick asks" href={ "/team-chats/" (c.id) "#now" } { b { (asks.who) " needs your answer" } span { (asks.question) } } }
        @if team.is_empty() { div class="card empty" { h2 { "Nobody is here yet" } p class="muted" { "Begin with a ready-made helper, like a researcher or a writer, and change it as you like." } a class="btn" href="/team/new" { "New helper" } } }
        @else {
            div class="helpers" { @for h in &team { a class="card helper" href={ "/team/" (h.id) } {
                (face(h.id, &h.settings.name)) div { h2 { (h.settings.name) } p class="muted" { (h.settings.role) } @if !h.settings.shared { p class="muted small" { "Only you" } } }
            } } }
            div class="card" { h2 { "Your chats" }
                @if chats.is_empty() { p class="muted" { "Choose a helper and write what you need." } }
                @for c in chats.iter().take(MOST_SHOWN) { a class="pick" href={ "/team-chats/" (c.id) } {
                    b { (c.name) } span class="muted small" { (c.members.iter().map(name_of).collect::<Vec<_>>().join(", ")) " · " (time(&app.config, c.updated)) }
                    @if c.is_working { span { (if c.asks.is_some() { badge("retry", "?", "Needs your answer") } else { badge("retry", "…", "Working") }) } }
                } }
            }
            p class="muted small" { "AI this month: " (format!("${:.2}", used.cost)) " of " (format!("${:.0}", app.config.team.most_per_month)) " for everyone together" }
        }
    }))
}

#[derive(Deserialize)]
struct Choice { #[serde(default)] kind: String }

fn form_view(app: &App, user: &User, s: &Settings, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit helper" } else { "New helper" };
    let can_mail = app.apps.team.mailer.is_some();
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" action={ (id.map_or("/team/new".into(), |id| format!("/team/{id}/edit"))) } class="card narrow" {
            (field("Name", "name", &s.name))
            (field("What it does", "role", &s.role).hint("In a few words, like: Finds things out.").optional())
            div class="tall-text" { (textarea("How should it work?", "job", &s.job, "Explain it like to a new colleague: what is important, what to avoid, how answers should look.")) }
            fieldset { legend { "What may it do?" }
                @if can_search(&app.config) { (checkbox("Search the web (one cent for each search)", "searches", s.searches)) }
                (checkbox("Read web pages and PDFs", "reads_web", s.reads_web))
                @if can_mail { (checkbox("Send emails. You see each one first", "mails", s.mails)) } @else { p class="muted small" { "It could also send emails, if a mail server is set in client.toml." } }
            }
            @if can_mail { (textarea("Email addresses that need no yes", "mail_free", &s.mail_free, "One per line, like your own address for a daily summary.")) }
            (checkbox("Everyone in the team may use it, and sees its notes and files", "shared", s.shared))
            p class="muted small" { "What you write, its notes and the files it reads go to the AI. Never write passwords here." } br;
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href={ (id.map_or("/team".into(), |id| format!("/team/{id}"))) } { "Cancel" } }
        }
    })
}

fn settings_of(form: &Fields, old: Option<&Settings>, app: &App) -> Settings {
    let own = |name: &str| one(form, name).to_owned();
    // What the form doesn't show stays as it is.
    let keep = |shown: bool, name: &str, old: Option<bool>| if shown { has(form, name) } else { old.unwrap_or(false) };
    let can_mail = app.apps.team.mailer.is_some();
    Settings {
        name: own("name"), role: own("role"), job: own("job"), shared: has(form, "shared"), reads_web: has(form, "reads_web"),
        searches: keep(can_search(&app.config), "searches", old.map(|s| s.searches)), mails: keep(can_mail, "mails", old.map(|s| s.mails)),
        mail_free: if can_mail { own("mail_free") } else { old.map(|s| s.mail_free.clone()).unwrap_or_default() },
    }
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor, Query(choice): Query<Choice>) -> PageResult {
    user.need(Role::Editor)?;
    if !choice.kind.is_empty() { return Ok(form_view(&app, &user, &ready_made(&choice.kind), None, "")) }
    Ok(page("New helper").show(&app, &user, html! {
        (heading("New helper", "Choose one to begin with. You can change everything", html! {}))
        div class="helpers" { @for (kind, name, about) in KINDS_OF_HELPERS { a class="card helper" href={ "/team/new?kind=" (kind) } { div { h2 { (name) } p class="muted" { (about) } } } } }
    }))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Fields>) -> PageResult<Response> {
    let settings = settings_of(&form, None, &app);
    match save(&app, &user, None, settings.clone()) {
        Ok(h) => Ok(go(format!("/team/{}", h.id))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, form_view(&app, &user, &settings, None, &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(form_view(&app, &user, &load_mine(&app, &user, id)?.settings, Some(id), "")) }

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let settings = settings_of(&form, Some(&load_mine(&app, &user, id)?.settings), &app);
    match save(&app, &user, Some(id), settings.clone()) {
        Ok(_) => Ok(go(format!("/team/{id}"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, form_view(&app, &user, &settings, Some(id), &e.message)).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let h = load_mine(&app, &user, id)?;
    Ok(page("Delete helper").show(&app, &user, confirm("Delete helper", &format!("{} will be deleted for good, with its notes, files and routines. Old chats stay readable.", h.settings.name), "Delete", &format!("/team/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove(&app, &user, id)?; Ok(go("/team")) }

// ---- One helper ----

/// What was typed into a form that was refused: which form, its fields and why.
type Wrong<'a> = Option<(&'a str, &'a Fields, &'a str)>;

fn days_text(days: &[bool; 7]) -> String {
    match days {
        [true, true, true, true, true, true, true] => "Every day".into(),
        [true, true, true, true, true, false, false] => "Monday to Friday".into(),
        _ => DAYS.iter().zip(days).filter(|d| *d.1).map(|d| *d.0).collect::<Vec<_>>().join(", "),
    }
}

fn helper_view(app: &App, user: &User, id: u64, wrong: Wrong) -> Result<Markup> {
    let h = load(app, user, id)?;
    let (s, can_change) = (&h.settings, h.is_changed_by(user));
    let (own, routines) = app.db.read(|r| Ok((files(r, id)?, r.list::<Routine>(ROUTINES)?.into_iter().filter(|x| x.helper == id && x.owner == user.id).collect::<Vec<_>>())))?;
    let here = format!("/team/{id}");
    let empty = Fields::new();
    let typed = |form: &str| wrong.filter(|w| w.0 == form).map_or((&empty, ""), |w| (w.1, w.2));
    let (chat, routine, notes) = (typed("chat"), typed("routine"), typed("notes"));
    let may: Vec<&str> = [(s.searches && can_search(&app.config), "search the web"), (s.reads_web, "read web pages"), (s.mails && app.apps.team.mailer.is_some(), "send emails after a yes")].into_iter().filter(|m| m.0).map(|m| m.1).collect();
    let kept = if notes.1.is_empty() { h.notes.join("\n") } else { one(notes.0, "notes").to_owned() };
    let days = |n: usize| if routine.1.is_empty() { n < 5 } else { has(routine.0, &format!("day{n}")) };
    let time_typed = if routine.1.is_empty() { "08:00" } else { one(routine.0, "time") };
    Ok(page(&s.name).show(app, user, html! {
        (heading(&s.name, &s.role, html! { @if can_change { a class="btn" href={ (here) "/edit" } { "Edit" } } }))
        form method="post" action={ (here) "/chat" } class="card" {
            div class="tall-text" { (textarea(&format!("What should {} do?", s.name), "text", one(chat.0, "text"), "")) }
            (error_text(chat.1)) button class="btn primary" { "Start" }
            p class="muted small" { br; (s.name) " can " (may.iter().map(|m| format!("{m}, ")).collect::<String>()) (if may.is_empty() { "" } else { "and " }) "use its notes and files." }
        }
        div class="card" { h2 { "Files" }
            @if own.is_empty() { p class="muted" { "Give it price lists, templates or reports. It keeps its own results here too." } }
            @else { div class="scroll" { table { tbody { @for f in &own { tr {
                td class="wide" { a href={ (here) "/files/" (f.id) } { (f.name) } } td class="muted" { (if f.by_person { "From you or the team" } else { "Made by it" }) } td class="muted" { (time(&app.config, f.updated)) }
            } } } } } }
            @if can_change { br; form method="post" enctype="multipart/form-data" action={ (here) "/files" } { label { "Add a file" input type="file" name="file" accept=(KINDS) required; } p class="muted small" { "Only its text is kept. Scans without text can't be read here." } (error_text(typed("files").1)) button class="btn" { "Add" } } }
        }
        div class="card" { h2 { "Routines" }
            p class="muted" { "Work that it does by itself at fixed times. Only you see yours." }
            @for r in &routines { div class="request" {
                div { b { (r.name) } p class="muted small" { (days_text(&r.days)) " at " (r.time) @if r.paused { " · paused" } } p class="cut-two" { (r.task) } }
                form method="post" action={ "/team-routines/" (r.id) } class="row" {
                    @if r.chat > 0 { a href={ "/team-chats/" (r.chat) } { "Results" } }
                    button class="link" name="what" value="now" { "Do it now" }
                    button class="link" name="what" value=(if r.paused { "go" } else { "pause" }) { (if r.paused { "Go on" } else { "Pause" }) }
                    button class="link" name="what" value="delete" { "Delete" }
                }
            } }
            details open[!routine.1.is_empty()] { summary { "New routine" } br;
                form method="post" action={ (here) "/routines" } {
                    (field("Name", "name", one(routine.0, "name")))
                    (textarea("What should it do?", "task", one(routine.0, "task"), ""))
                    fieldset class="week" { legend { "Days" } @for (n, day) in DAYS.iter().enumerate() { (checkbox(day, &format!("day{n}"), days(n))) } }
                    label { "Time" input type="time" name="time" value=(time_typed) required; }
                    p class="muted small" { "If it needs a yes, it waits up to a day for you." } br;
                    (error_text(routine.1)) button class="btn" { "Save routine" }
                }
            }
        }
        div class="card" { h2 { "Notes" }
            @if can_change { form method="post" action={ (here) "/notes" } { (textarea("What it keeps in mind, one per line", "notes", &kept, "It adds notes by itself. Change or delete what is wrong.")) (error_text(notes.1)) button class="btn" { "Save notes" } } }
            @else if h.notes.is_empty() { p class="muted" { "None yet." } } @else { ul { @for n in &h.notes { li { (n) } } } }
        }
        @if can_change { a class="muted small" href={ (here) "/delete" } { "Delete this helper" } }
    }))
}

/// Shows the page again if what was typed can't be used.
fn done(app: &App, user: &User, id: u64, form: &str, typed: &Fields, result: Result<String>) -> PageResult<Response> {
    match result {
        Ok(to) => Ok(go(to)),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, helper_view(app, user, id, Some((form, typed, &e.message)))?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn helper_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(helper_view(&app, &user, id, None)?) }

fn begin(app: &App, user: &User, members: &[u64], name: &str, said: &str) -> Result<String> {
    user.need(Role::Editor)?;
    required(said, "Your message", LONGEST)?;
    let chat = start_chat(app, user.id, name, members)?;
    if let Err(e) = work::send(app, &chat, &user.name, 0, said, false) { app.db.write(|w| erase_chat(w, chat.id))?; return Err(e) }
    Ok(format!("/team-chats/{}#now", chat.id))
}

async fn chat_start(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let result = begin(&app, &user, &[id], "", one(&form, "text"));
    done(&app, &user, id, "chat", &form, result)
}

async fn notes_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let result = change_notes(&app, &user, id, one(&form, "notes")).map(|()| format!("/team/{id}"));
    done(&app, &user, id, "notes", &form, result)
}

async fn routine_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let days = std::array::from_fn(|n| has(&form, &format!("day{n}")));
    let new = Routine { name: one(&form, "name").into(), task: one(&form, "task").into(), time: one(&form, "time").into(), days, ..Routine::default() };
    let result = save_routine(&app, &user, id, new).map(|_| format!("/team/{id}"));
    done(&app, &user, id, "routine", &form, result)
}

async fn routine_change(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let routine = load_routine(&app, &user, id)?;
    match one(&form, "what") {
        "now" => { load(&app, &user, routine.helper)?; return Ok(go(format!("/team-chats/{}", do_routine(&app, &routine)?))) }
        "pause" => pause_routine(&app, &user, id, true)?,
        "go" => pause_routine(&app, &user, id, false)?,
        "delete" => { app.db.write(|w| w.delete(ROUTINES, id))?; }
        _ => {}
    }
    Ok(go(format!("/team/{}", routine.helper)))
}

// ---- Files ----

fn upload_error(e: MultipartError) -> AppError { AppError::invalid(if e.status().as_u16() == 413 { "The file is larger than 30 MB" } else { "The upload was interrupted. Please try again" }) }

async fn read_upload(app: &App, user: &User, id: u64, mut form: Multipart) -> Result<String> {
    load_mine(app, user, id)?;
    while let Some(part) = form.next_field().await.map_err(upload_error)? {
        let name = part.file_name().unwrap_or("").to_owned();
        let bytes = part.bytes().await.map_err(upload_error)?;
        if name.is_empty() || bytes.is_empty() { continue }
        let end = name.rsplit_once('.').map_or(String::new(), |(_, end)| end.to_lowercase());
        // Texts stay as they are. Of other files the text is kept, so the name says so.
        let is_text = ["txt", "md", "csv"].contains(&end.as_str());
        let read_as = name.clone();
        let text = tokio::task::spawn_blocking(move || if is_text { Ok(crate::web::decode(&bytes, "", false)) } else { document::read(&read_as, &bytes).map(work::joined) }).await.map_err(AppError::internal)?.map_err(AppError::invalid)?;
        if text.trim().is_empty() { return Err(AppError::invalid("There is no text in this file")) }
        put_file(app, id, &if is_text { name } else { format!("{name}.txt") }, &text, true)?;
        return Ok(format!("/team/{id}"))
    }
    Err(AppError::invalid("Choose a file"))
}

async fn file_add(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, form: Multipart) -> PageResult<Response> {
    let result = read_upload(&app, &user, id, form).await;
    done(&app, &user, id, "files", &Fields::new(), result)
}

async fn file_page(State(app): State<App>, Visitor(user): Visitor, Path((id, file)): Path<(u64, u64)>) -> PageResult {
    let h = load(&app, &user, id)?;
    let (f, text) = load_file(&app, &user, id, file)?;
    let here = format!("/team/{id}/files/{file}");
    Ok(page(&f.name).show(&app, &user, html! {
        (heading(&f.name, &format!("A file of {}, {}", h.settings.name, time(&app.config, f.updated)), html! { div class="row" { a class="btn" href={ (here) "/download" } { "Download" } a class="btn" href={ "/team/" (id) } { "Back" } } }))
        div class="card" { @if f.name.ends_with(".md") { div class="written" { (shown(&text, &[])) } } @else { p class="page-text" { (text) } } }
        @if h.is_changed_by(&user) { form method="post" action={ (here) "/delete" } { button class="link" { "Delete this file" } } }
    }))
}

async fn file_download(State(app): State<App>, Visitor(user): Visitor, Path((id, file)): Path<(u64, u64)>) -> PageResult<Response> {
    let (f, text) = load_file(&app, &user, id, file)?;
    let name: String = f.name.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], text).into_response())
}

async fn file_delete(State(app): State<App>, Visitor(user): Visitor, Path((id, file)): Path<(u64, u64)>) -> PageResult<Response> {
    load_mine(&app, &user, id)?;
    load_file(&app, &user, id, file)?;
    app.db.write(|w| erase_file(w, file))?;
    Ok(go(format!("/team/{id}")))
}

// ---- Chats ----

fn together_view(app: &App, user: &User, form: &Fields, error: &str) -> Result<Markup> {
    user.need(Role::Editor)?;
    let team = app.db.read(|r| helpers(r, user.id))?;
    Ok(page("Chat with several").show(app, user, html! {
        (heading("Chat with several", "They read the same chat and can hand work over to each other", html! {}))
        form method="post" class="card narrow" {
            fieldset { legend { "Who takes part?" } @for h in &team { label class="check" { input type="checkbox" name="member" value=(h.id) checked[form.iter().any(|f| f.0 == "member" && f.1 == h.id.to_string())]; " " (h.settings.name) span class="muted" { " " (h.settings.role) } } } }
            (field("Name", "name", one(form, "name")).hint("Without one, it is called like your first message.").optional())
            div class="tall-text" { (textarea("Your message", "text", one(form, "text"), "The first one you chose answers, or hands it over.")) }
            (error_text(error))
            div class="row" { button class="btn primary" { "Start" } a class="btn" href="/team" { "Cancel" } }
        }
    }))
}

async fn together_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult { Ok(together_view(&app, &user, &Fields::new(), "")?) }

async fn together_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<Fields>) -> PageResult<Response> {
    let members: Vec<u64> = form.iter().filter(|f| f.0 == "member").filter_map(|f| f.1.parse().ok()).collect();
    match begin(&app, &user, &members, one(&form, "name"), one(&form, "text")) {
        Ok(to) => Ok(go(to)),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, together_view(&app, &user, &form, &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

fn steps(all: &[String]) -> Markup {
    html! { @if !all.is_empty() { details class="sources" { summary { (if all.len() == 1 { "1 step".into() } else { format!("{} steps", all.len()) }) } ol { @for s in all { li { (s) } } } } } }
}

fn chat_view(app: &App, user: &User, id: u64, typed: &str, error: &str) -> Result<Markup> {
    let chat = load_chat(app, user, id)?;
    let (all, team) = app.db.read(|r| {
        let mut team = Vec::new();
        for m in &chat.members { if let Some(h) = r.get::<Helper>(HELPERS, *m)?.filter(|h| h.is_seen_by(user.id)) { team.push(h); } }
        Ok((messages(r, id)?, team))
    })?;
    let here = format!("/team-chats/{id}");
    let names: Vec<&str> = team.iter().map(|h| h.settings.name.as_str()).collect();
    // A page that reloads would lose what is being typed.
    let refresh_secs = (chat.is_working && chat.asks.is_none()).then_some(2);
    let options: Vec<(String, &str)> = team.iter().map(|h| (h.id.to_string(), h.settings.name.as_str())).collect();
    let options: Vec<(&str, &str)> = options.iter().map(|o| (o.0.as_str(), o.1)).collect();
    Ok(Page { refresh_secs, ..page(&chat.name) }.show(app, user, html! {
        (heading(&chat.name, &if names.is_empty() { "Nobody is left here".into() } else { format!("With {}", names.join(", ")) }, html! { @if let [only] = &team[..] { a class="btn" href={ "/team/" (only.id) } { "To " (only.settings.name) } } @else { a class="btn" href="/team" { "To the team" } } }))
        div class="talk team-talk" {
            @for m in &all {
                @if m.helper == 0 { p class="by right" { (m.name) " · " (time(&app.config, m.at)) } p class="mine" { (m.text) } }
                @else {
                    div class="by-face" { (face(m.helper, &m.name)) b { (m.name) } span class="muted small" { (time(&app.config, m.at)) } }
                    @if m.failed { p class="error" { (m.text) } } @else { div class="say written" { (shown(&m.text, &m.links)) } }
                    @if let Some((to, task)) = &m.passed { p class="note" { "Handed over to " (to) ": " (task) } }
                    (steps(&m.steps))
                }
            }
            @if chat.is_working {
                div class="by-face" { (face(chat.last, &chat.doing)) b { (chat.doing) } @if chat.asks.is_none() { span class="muted" { "is working…" } } }
                @if !chat.steps.is_empty() { ol class="walk" { @for s in &chat.steps { li { (s) } } } }
            }
        }
        span id="now" {}
        @if let Some(asks) = &chat.asks { div class="card asks" {
            h2 { (asks.question) }
            p class="page-text detail" { (asks.detail) } br;
            form method="post" action={ (here) "/answer" } class="row" { input type="hidden" name="question" value=(asks.id); button class="btn primary" name="yes" value="true" { "Yes, do it" } button class="btn" name="yes" value="false" { "No" } }
        } }
        @if chat.is_working { form method="post" action={ (here) "/stop" } { button class="btn" { "Stop" } } }
        @else {
            @if !team.is_empty() { form method="post" class="card" action=(here) {
                @if team.len() > 1 { (select("To", "to", &options, &chat.last.to_string())) }
                (textarea("Your message", "text", typed, "")) (error_text(error)) button class="btn primary" { "Send" }
            } }
            form method="post" action={ (here) "/delete" } { button class="link" { "Delete this chat" } }
        }
    }))
}

async fn chat_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult { Ok(chat_view(&app, &user, id, "", "")?) }

async fn chat_say(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Fields>) -> PageResult<Response> {
    let chat = load_chat(&app, &user, id)?;
    let said = one(&form, "text");
    match work::send(&app, &chat, &user.name, one(&form, "to").parse().unwrap_or(0), said, false) {
        Ok(_) => Ok(go(format!("/team-chats/{id}#now"))),
        Err(e) if e.status.as_u16() == 422 => Ok((e.status, chat_view(&app, &user, id, said, &e.message)?).into_response()),
        Err(e) => Err(e.into()),
    }
}

async fn chat_answer(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<Answer>) -> PageResult<Response> {
    answer(&app, &user, id, form.question, form.yes)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(go(format!("/team-chats/{id}#now")))
}

async fn chat_stop(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    stop(&app, &user, id)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(go(format!("/team-chats/{id}#now")))
}

async fn chat_delete(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> { remove_chat(&app, &user, id)?; Ok(go("/team")) }

pub fn routes() -> Router<App> {
    Router::new()
        .route("/team", get(list_page))
        .route("/team/new", get(new_page).post(new_form))
        .route("/team/together", get(together_page).post(together_form))
        .route("/team/{id}", get(helper_page))
        .route("/team/{id}/edit", get(edit_page).post(edit_form))
        .route("/team/{id}/delete", get(delete_page).post(delete_form))
        .route("/team/{id}/chat", post(chat_start))
        .route("/team/{id}/notes", post(notes_form))
        .route("/team/{id}/routines", post(routine_form))
        .route("/team/{id}/files", post(file_add))
        .route("/team/{id}/files/{file}", get(file_page))
        .route("/team/{id}/files/{file}/download", get(file_download))
        .route("/team/{id}/files/{file}/delete", post(file_delete))
        .route("/team-routines/{id}", post(routine_change))
        .route("/team-chats/{id}", get(chat_page).post(chat_say))
        .route("/team-chats/{id}/answer", post(chat_answer))
        .route("/team-chats/{id}/stop", post(chat_stop))
        .route("/team-chats/{id}/delete", post(chat_delete))
}

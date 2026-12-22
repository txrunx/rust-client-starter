//! Pages for making surveys and reading the answers.

use super::{public, results};
use super::*;
use crate::clock::time;
use crate::date::Date;
use crate::export::{csv_file, quoted, Cell::{Plain, Text}};
use crate::ui::{badge, checkbox, confirm, error_text, field, heading, select, site, stat, textarea, Page, PageResult, Visitor};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/surveys", "Surveys", Role::Viewer);

/// More would make a page slow. The spreadsheet has them all.
const MOST_SHOWN: usize = 100;

fn page(title: &str) -> Page<'_> {
    Page { title, current: "/surveys", refresh_secs: None }
}

fn status(survey: &Survey) -> Markup {
    match survey.status {
        Status::Draft => badge("", "✎", "Draft"),
        Status::Open => badge("up", "✓", "Open"),
        Status::Closed => badge("", "■", "Closed"),
    }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let rows = app.db.read(|r| {
        let surveys: Vec<Survey> = r.list(SURVEYS)?;
        surveys.into_iter().rev().map(|s| { let n = count_answers(r, s.id)?; Ok((s, n)) }).collect::<Result<Vec<_>>>()
    })?;
    let add = html! { @if user.role >= Role::Editor { a class="btn primary" href="/surveys/new" { "New survey" } } };
    Ok(page("Surveys").show(&app, &user, html! {
        (heading("Surveys", "Ask people, and see what they say", add))
        @if rows.is_empty() {
            div class="card empty" { h2 { "No surveys yet" } p class="muted" { "Start with two or three short questions. More people finish a short survey." } }
        } @else { div class="card scroll" { table {
            thead { tr { th { "Survey" } th { "Status" } th { "Made on" } th class="num" { "Answers" } } }
            tbody { @for (survey, answers) in &rows { tr {
                td { a href={ "/surveys/" (survey.id) } { (survey.content.title) } }
                td { (status(survey)) }
                td { (Date::at(&app.config, survey.created)) }
                td class="num" { (answers) }
            } } }
        } } }
    }))
}

fn chart(q: &Question, answers: &[Answer]) -> Markup {
    let people = results::answered(q, answers);
    let rows = results::tally(q, answers);
    let most = rows.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
    html! { table {
        thead { tr { th { "Answer" } th { span class="unseen" { "As a bar" } } th class="num" { "People" } th class="num" { "Share" } } }
        tbody { @for (label, n) in &rows { tr {
            td { (label) }
            td class="share-cell" { svg class="share" aria-hidden="true" { @if *n > 0 { rect width={ (n * 100 / most) "%" } height="14" rx="4" {} } } }
            td class="num" { (n) }
            td class="num" { ((n * 100 + people / 2) / people.max(1)) "%" }
        } } }
    } }
}

fn question_results(q: &Question, answers: &[Answer]) -> Markup {
    let people = results::answered(q, answers);
    html! { div class="card scroll" {
        h2 { (q.text) }
        p class="muted small" {
            (people) " of " (answers.len()) " answered"
            @if q.kind == Kind::Many { ". People could choose more than one" }
        }
        @if let Some(summary) = results::summary(q, answers) { p class="stat" { (summary) } }
        @if q.kind == Kind::Text {
            @for answer in answers.iter().rev().filter(|a| a.replies.contains_key(&q.id)).take(10) {
                p class="note lines-kept" { (results::as_text(answer.replies.get(&q.id))) }
            }
            @if people > 10 { p class="muted small" { "These are the newest 10" } }
        } @else if people > 0 { (chart(q, answers)) }
    } }
}

/// The questions with buttons to change them.
fn questions(survey: &Survey, can_edit: bool, is_fixed: bool) -> Markup {
    let here = format!("/surveys/{}", survey.id);
    let last = survey.content.questions.len();
    html! { div class="card scroll" {
        div class="row between" { h2 { "Questions" }
            @if can_edit && !is_fixed { a class="btn" href={ (here) "/questions/new" } { "Add question" } }
        }
        @if last == 0 { p class="muted" { "None yet. Add the first one." } } @else { table { tbody {
            @for (i, q) in survey.content.questions.iter().enumerate() { tr {
                td class="wide" { b { (i + 1) ". " (q.text) }
                    div class="muted small" { (q.kind.label()) @if q.required { ", required" } @if !q.options.is_empty() { ": " (q.options.join(", ")) } } }
                @if can_edit { td class="num" { div class="row" {
                    form method="post" action={ (here) "/questions/" (q.id) "/up" } { button class="btn" disabled[i == 0] aria-label={ "Move question " (i + 1) " up" } { "↑" } }
                    form method="post" action={ (here) "/questions/" (q.id) "/down" } { button class="btn" disabled[i + 1 == last] aria-label={ "Move question " (i + 1) " down" } { "↓" } }
                    a class="btn" href={ (here) "/questions/" (q.id) } { "Edit" }
                } } }
            } }
        } } }
        @if can_edit && is_fixed { p class="muted small" { "People already answered, so you can only fix the wording and the order. Make a copy to ask something new." } }
    } }
}

fn show_survey(app: &App, headers: &HeaderMap, user: &User, id: u64, error: &str) -> PageResult {
    let (survey, answers) = app.db.read(|r| Ok((find(r, id)?, load_answers(r, id)?)))?;
    let here = format!("/surveys/{id}");
    let can_edit = user.role >= Role::Editor;
    let is_open = survey.status == Status::Open;
    let actions = html! { div class="row" {
        a class="btn" href={ (here) "/preview" } { "Preview" }
        @if can_edit {
            a class="btn" href={ (here) "/edit" } { "Edit texts" }
            form method="post" action={ (here) "/copy" } { button class="btn" { "Copy" } }
            @if is_open { form method="post" action={ (here) "/close" } { button class="btn" { "Close" } } }
            @else { form method="post" action={ (here) "/open" } { button class="btn primary" disabled[survey.content.questions.is_empty()] { "Open" } } }
            a class="btn danger" href={ (here) "/delete" } { "Delete" }
        }
    } };
    Ok(page(&survey.content.title).show(app, user, html! {
        (heading(&survey.content.title, "", actions))
        (error_text(error))
        div class="card" { dl class="facts" {
            dt { "Status" } dd { (status(&survey)) }
            dt { "Link" } dd {
                @if is_open { span class="copy" { (site(app, headers)) "/s/" (survey.code) } } @else { "You get it when the survey is open" }
            }
        } }
        @if answers.is_empty() {
            (questions(&survey, can_edit, false))
            @if is_open { div class="card empty" { h2 { "No answers yet" } p class="muted" { "Send people the link, or put it behind a QR code." } } }
        } @else {
            div class="stats" {
                (stat("Answers", &answers.len().to_string()))
                (stat("Newest", &answers.last().map_or(String::new(), |a| Date::at(&app.config, a.at).to_string())))
            }
            @for q in &survey.content.questions { (question_results(q, &answers)) }
            div class="row" {
                a class="btn" href={ (here) "/answers" } { "Answers one by one" }
                a class="btn" href={ (here) "/export.csv" } { "Download as spreadsheet (CSV)" }
            }
            br;
            details { summary { "Change the questions" } br; (questions(&survey, can_edit, true)) }
        }
        p class="muted small" { "Answers are anonymous unless you ask for a name. The same person can answer more than once." }
    }))
}

async fn survey_page(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    show_survey(&app, &headers, &user, id, "")
}

async fn preview(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult {
    Ok(public::form(&app, &load(&app, id)?, &vec![], "", false))
}

#[derive(Deserialize, Default)]
struct TextsForm {
    title: String,
    intro: String,
    thanks: String,
}

fn texts_form(app: &App, user: &User, form: &TextsForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Edit texts" } else { "New survey" };
    let back = id.map_or_else(|| "/surveys".into(), |id| format!("/surveys/{id}"));
    page(title).show(app, user, html! {
        (heading(title, "", html! {}))
        form method="post" class="card narrow" {
            (field("Title", "title", &form.title).hint("People see it at the top, like \"How was your visit?\""))
            (textarea("Introduction", "intro", &form.intro, "Why you ask and how long it takes. Say what happens with the answers. (optional)"))
            (textarea("Thank-you text", "thanks", &form.thanks, "Shown after sending (optional)"))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(texts_form(&app, &user, &TextsForm::default(), None, ""))
}

async fn new_send(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<TextsForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let content = Content { title: form.title.clone(), intro: form.intro.clone(), thanks: form.thanks.clone(), questions: vec![] };
    Ok(match create(&app, &user, content) {
        Ok(survey) => Redirect::to(&format!("/surveys/{}/questions/new", survey.id)).into_response(),
        Err(e) => (e.status, texts_form(&app, &user, &form, None, &e.message)).into_response(),
    })
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let content = load(&app, id)?.content;
    Ok(texts_form(&app, &user, &TextsForm { title: content.title, intro: content.intro, thanks: content.thanks }, Some(id), ""))
}

async fn edit_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<TextsForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let saved = change(&app, &user, id, |content| {
        (content.title, content.intro, content.thanks) = (form.title.clone(), form.intro.clone(), form.thanks.clone());
        Ok(())
    });
    Ok(match saved {
        Ok(_) => Redirect::to(&format!("/surveys/{id}")).into_response(),
        Err(e) => (e.status, texts_form(&app, &user, &form, Some(id), &e.message)).into_response(),
    })
}

#[derive(Deserialize)]
struct QuestionForm {
    text: String,
    kind: Kind,
    #[serde(default)]
    options: String,
    required: Option<String>,
}

impl QuestionForm {
    fn question(&self, id: u64) -> Question {
        Question { id, text: self.text.clone(), kind: self.kind, options: self.options.lines().map(str::to_owned).collect(), required: self.required.is_some() }
    }
}

/// `q.id` is 0 for a new question.
fn question_form(app: &App, user: &User, survey: u64, q: &Question, error: &str) -> Markup {
    let title = if q.id == 0 { "New question" } else { "Edit question" };
    let back = format!("/surveys/{survey}");
    let kinds = Kind::ALL.map(|(_, key, label)| (key, label));
    let delete = html! { @if q.id != 0 { a class="btn danger" href={ (back) "/questions/" (q.id) "/delete" } { "Delete" } } };
    page(title).show(app, user, html! {
        (heading(title, "", delete))
        form method="post" class="card narrow" {
            (field("Question", "text", &q.text))
            (select("Kind of answer", "kind", &kinds, q.kind.key()))
            (textarea("Options", "options", &q.options.join("\n"), "One per line, only for \"Choose one\" and \"Choose any\""))
            (checkbox("People must answer this", "required", q.required))
            (error_text(error))
            div class="row" { button class="btn primary" { "Save" } a class="btn" href=(back) { "Cancel" } }
        }
    })
}

async fn new_question(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    load(&app, id)?;
    let empty = Question { id: 0, text: String::new(), kind: Kind::Rating, options: vec![], required: false };
    Ok(question_form(&app, &user, id, &empty, ""))
}

fn after_question(app: &App, user: &User, id: u64, q: &Question, saved: Result<Survey>) -> Response {
    match saved {
        Ok(_) => Redirect::to(&format!("/surveys/{id}")).into_response(),
        Err(e) => (e.status, question_form(app, user, id, q, &e.message)).into_response(),
    }
}

async fn new_question_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<QuestionForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let q = form.question(0);
    let saved = change(&app, &user, id, |content| { content.questions.push(q.clone()); Ok(()) });
    Ok(after_question(&app, &user, id, &q, saved))
}

fn position(content: &Content, question: u64) -> Result<usize> {
    require(content.questions.iter().position(|q| q.id == question), "Question")
}

async fn edit_question(State(app): State<App>, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let content = load(&app, id)?.content;
    Ok(question_form(&app, &user, id, &content.questions[position(&content, question)?], ""))
}

async fn edit_question_send(
    State(app): State<App>, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>, Form(form): Form<QuestionForm>,
) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let q = form.question(question);
    let saved = change(&app, &user, id, |content| {
        let at = position(content, question)?;
        content.questions[at] = q.clone();
        Ok(())
    });
    Ok(after_question(&app, &user, id, &q, saved))
}

/// Moves a question by one place. At the end of the list nothing happens.
fn move_question(app: &App, user: &User, id: u64, question: u64, down: bool) -> PageResult<Redirect> {
    change(app, user, id, |content| {
        let at = position(content, question)?;
        let to = if down { at + 1 } else { at.saturating_sub(1) };
        if to < content.questions.len() {
            content.questions.swap(at, to);
        }
        Ok(())
    })?;
    Ok(Redirect::to(&format!("/surveys/{id}")))
}

async fn question_up(State(app): State<App>, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>) -> PageResult<Redirect> {
    move_question(&app, &user, id, question, false)
}

async fn question_down(State(app): State<App>, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>) -> PageResult<Redirect> {
    move_question(&app, &user, id, question, true)
}

async fn delete_question(State(app): State<App>, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let content = load(&app, id)?.content;
    let q = &content.questions[position(&content, question)?];
    Ok(page("Delete question").show(&app, &user, confirm("Delete this question?", &q.text, "Delete", &format!("/surveys/{id}"))))
}

async fn delete_question_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path((id, question)): Path<(u64, u64)>) -> PageResult<Response> {
    let saved = change(&app, &user, id, |content| { let at = position(content, question)?; content.questions.remove(at); Ok(()) });
    after_action(&app, &headers, &user, id, saved)
}

/// Back to the survey, with the reason when something wasn't possible.
fn after_action(app: &App, headers: &HeaderMap, user: &User, id: u64, done: Result<Survey>) -> PageResult<Response> {
    Ok(match done {
        Ok(_) => Redirect::to(&format!("/surveys/{id}")).into_response(),
        Err(e) => (e.status, show_survey(app, headers, user, id, &e.message)?).into_response(),
    })
}

async fn open_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after_action(&app, &headers, &user, id, set_status(&app, &user, id, Status::Open))
}

async fn close_send(State(app): State<App>, headers: HeaderMap, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    after_action(&app, &headers, &user, id, set_status(&app, &user, id, Status::Closed))
}

async fn copy_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    let mut content = load(&app, id)?.content;
    content.title = format!("{} (copy)", content.title.chars().take(110).collect::<String>());
    Ok(Redirect::to(&format!("/surveys/{}", create(&app, &user, content)?.id)))
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let (survey, answers) = app.db.read(|r| Ok((find(r, id)?, count_answers(r, id)?)))?;
    let text = format!("The survey and its {answers} answers are deleted, and the link stops working. This can't be undone. Closing keeps everything.");
    Ok(page("Delete survey").show(&app, &user, confirm(&format!("Delete {}?", survey.content.title), &text, "Delete", &format!("/surveys/{id}"))))
}

async fn delete_send(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    remove(&app, &user, id)?;
    Ok(Redirect::to("/surveys"))
}

async fn answers_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    let (survey, answers) = app.db.read(|r| Ok((find(r, id)?, load_answers(r, id)?)))?;
    let back = html! { a class="btn" href={ "/surveys/" (id) } { "Back to the results" } };
    Ok(page("Answers").show(&app, &user, html! {
        (heading(&survey.content.title, "Answers one by one, newest first", back))
        @if answers.len() > MOST_SHOWN { p class="muted small" { "These are the newest " (MOST_SHOWN) " of " (answers.len()) ". The spreadsheet has them all." } br; }
        @for answer in answers.iter().rev().take(MOST_SHOWN) { div class="card" {
            div class="row between" {
                h2 { (time(&app.config, answer.at)) }
                @if user.role >= Role::Editor { a class="btn danger" href={ "/surveys/" (id) "/answers/" (answer.id) "/delete" } { "Delete" } }
            }
            dl class="facts" { @for q in &survey.content.questions { @if let Some(reply) = answer.replies.get(&q.id) {
                dt { (q.text) } dd class="lines-kept" { (results::as_text(Some(reply))) }
            } } }
        } }
    }))
}

async fn delete_answer(State(app): State<App>, Visitor(user): Visitor, Path((id, _)): Path<(u64, u64)>) -> PageResult {
    user.need(Role::Editor)?;
    let text = "It is taken out of the results too. This can't be undone.";
    Ok(page("Delete answer").show(&app, &user, confirm("Delete this person's answers?", text, "Delete", &format!("/surveys/{id}/answers"))))
}

async fn delete_answer_send(State(app): State<App>, Visitor(user): Visitor, Path((id, answer)): Path<(u64, u64)>) -> PageResult<Redirect> {
    remove_answer(&app, &user, id, answer)?;
    Ok(Redirect::to(&format!("/surveys/{id}")))
}

async fn export(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let (survey, answers) = app.db.read(|r| Ok((find(r, id)?, load_answers(r, id)?)))?;
    let questions = &survey.content.questions;
    let titles: String = questions.iter().map(|q| format!(",{}", quoted(&q.text))).collect();
    let rows: Vec<(String, Vec<String>)> = answers.iter()
        .map(|a| (time(&app.config, a.at), questions.iter().map(|q| results::as_text(a.replies.get(&q.id))).collect())).collect();
    Ok(csv_file("answers.csv", &format!("Time{titles}"), rows.iter().map(|(at, replies)| {
        std::iter::once(Plain(quoted(at))).chain(replies.iter().map(|r| Text(r))).collect()
    })))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/surveys", get(list_page))
        .route("/surveys/new", get(new_page).post(new_send))
        .route("/surveys/{id}", get(survey_page))
        .route("/surveys/{id}/preview", get(preview))
        .route("/surveys/{id}/edit", get(edit_page).post(edit_send))
        .route("/surveys/{id}/copy", post(copy_send))
        .route("/surveys/{id}/open", post(open_send))
        .route("/surveys/{id}/close", post(close_send))
        .route("/surveys/{id}/delete", get(delete_page).post(delete_send))
        .route("/surveys/{id}/export.csv", get(export))
        .route("/surveys/{id}/answers", get(answers_page))
        .route("/surveys/{id}/answers/{answer}/delete", get(delete_answer).post(delete_answer_send))
        .route("/surveys/{id}/questions/new", get(new_question).post(new_question_send))
        .route("/surveys/{id}/questions/{question}", get(edit_question).post(edit_question_send))
        .route("/surveys/{id}/questions/{question}/up", post(question_up))
        .route("/surveys/{id}/questions/{question}/down", post(question_down))
        .route("/surveys/{id}/questions/{question}/delete", get(delete_question).post(delete_question_send))
}

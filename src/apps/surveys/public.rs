//! The page where people answer. No sign-in needed.

use super::*;
use crate::ui::{bare, brand, error_text, PageResult};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Form;
use maud::{html, Markup};

/// Names can come more than once, one for each ticked box.
type Sent = Vec<(String, String)>;

fn around(app: &App, title: &str, body: Markup) -> Markup {
    bare(app, title, None, html! { div class="survey" { (brand(app)) (body) } })
}

fn question(q: &Question, sent: &Sent) -> Markup {
    let name = format!("q{}", q.id);
    let has = |value: &str| sent.iter().any(|(n, v)| *n == name && v == value);
    let written = sent.iter().find(|(n, _)| *n == name).map_or("", |(_, v)| v);
    let title = html! { (q.text) @if !q.required { span class="muted small" { " (optional)" } } };
    html! { div class="card" {
        @match q.kind {
            Kind::Text => label { (title) textarea name=(name) rows="4" maxlength="2000" required[q.required] { (written) } },
            Kind::Rating | Kind::Recommend => fieldset {
                legend { (title) }
                div class="scale" { @for n in q.kind.scale() { label {
                    input type="radio" name=(name) value=(n) checked[has(&n.to_string())] required[q.required];
                    span { (n) }
                } } }
                div class="ends muted small" {
                    @if q.kind == Kind::Rating { span { "Bad" } span { "Great" } } @else { span { "Not at all likely" } span { "Very likely" } }
                }
            },
            // Browsers can't require one box out of many, so that is checked here.
            Kind::One | Kind::Many => fieldset {
                legend { (title) @if q.kind == Kind::Many { span class="muted small" { " Choose any that fit" } } }
                @for option in &q.options { label class="check" {
                    input type=(if q.kind == Kind::One { "radio" } else { "checkbox" }) name=(name) value=(option)
                        checked[has(option)] required[q.required && q.kind == Kind::One];
                    span { (option) }
                } }
            },
        }
    } }
}

/// `is_real` is false for the preview, which can't be sent.
pub fn form(app: &App, survey: &Survey, sent: &Sent, error: &str, is_real: bool) -> Markup {
    let content = &survey.content;
    around(app, &content.title, html! {
        @if !is_real { p class="notice" { "Preview. Nothing is saved. " a href={ "/surveys/" (survey.id) } { "Back" } } }
        div class="head" { h1 { (content.title) } }
        @if !content.intro.is_empty() { p class="lines-kept" { (content.intro) } br; }
        form method="post" {
            @for q in &content.questions { (question(q, sent)) }
            // People don't see this one. Programs that fill in everything do.
            div class="unseen" aria-hidden="true" { input name="website" tabindex="-1" autocomplete="off"; }
            (error_text(error))
            button class="btn primary" disabled[!is_real] { "Send answers" }
        }
    })
}

fn by_code(app: &App, code: &str) -> Result<Option<Survey>> {
    app.db.read(|r| {
        let id = r.0.open_table(CODES)?.get(code)?.map(|v| v.value());
        let survey: Option<Survey> = id.map_or(Ok(None), |id| r.get(SURVEYS, id))?;
        Ok(survey.filter(|s| s.status == Status::Open))
    })
}

fn not_open(app: &App) -> Response {
    let body = around(app, "Not open", html! { div class="card" { h1 { "This survey isn't open" } br; p { "It may have ended. Thank you for wanting to help." } } });
    (StatusCode::NOT_FOUND, body).into_response()
}

async fn show(State(app): State<App>, Path(code): Path<String>) -> PageResult<Response> {
    Ok(match by_code(&app, &code)? {
        Some(survey) => form(&app, &survey, &vec![], "", true).into_response(),
        None => not_open(&app),
    })
}

/// Only answers that the form could have sent are accepted.
fn read_replies(questions: &[Question], sent: &Sent) -> Result<BTreeMap<u64, Reply>> {
    let mut replies = BTreeMap::new();
    for q in questions {
        let name = format!("q{}", q.id);
        let values: Vec<&str> = sent.iter().filter(|(n, v)| *n == name && !v.trim().is_empty()).map(|(_, v)| v.as_str()).collect();
        let wrong = || AppError::invalid(format!("Please answer \"{}\" again", q.text));
        let Some(first) = values.first() else {
            if q.required {
                return Err(AppError::invalid(format!("Please answer \"{}\"", q.text)));
            }
            continue;
        };
        let reply = match q.kind {
            Kind::Text => Reply::Text(text(first, "An answer", 2000)?),
            Kind::Rating | Kind::Recommend => Reply::Number(first.parse().ok().filter(|n| q.kind.scale().contains(n)).ok_or_else(wrong)?),
            Kind::One | Kind::Many => {
                let picked: Vec<String> = q.options.iter().filter(|o| values.contains(&o.as_str())).cloned().collect();
                if picked.len() != values.len() || (q.kind == Kind::One && picked.len() != 1) {
                    return Err(wrong());
                }
                Reply::Picked(picked)
            }
        };
        replies.insert(q.id, reply);
    }
    if replies.is_empty() { Err(AppError::invalid("Please answer at least one question")) } else { Ok(replies) }
}

fn save(app: &App, survey: u64, sent: &Sent) -> Result<()> {
    app.db.write(|w| {
        // Read again, so nothing is added to a survey that was just closed or changed.
        let survey: Survey = require(w.get(SURVEYS, survey)?, "Survey")?;
        if survey.status != Status::Open {
            return Err(AppError::conflict("This survey was just closed"));
        }
        let replies = read_replies(&survey.content.questions, sent)?;
        let mut answers = w.0.open_table(ANSWERS)?;
        if answers.range((survey.id, 0)..=(survey.id, u64::MAX))?.count() >= MOST_ANSWERS {
            return Err(AppError::conflict("This survey has all the answers it can hold"));
        }
        let answer = Answer { id: w.next_id("survey_answers")?, at: now_ms(), replies };
        answers.insert((survey.id, answer.id), serde_json::to_vec(&answer)?.as_slice())?;
        Ok(())
    })
}

async fn send(State(app): State<App>, Path(code): Path<String>, Form(sent): Form<Sent>) -> PageResult<Response> {
    let Some(survey) = by_code(&app, &code)? else { return Ok(not_open(&app)) };
    let is_program = sent.iter().any(|(n, v)| n == "website" && !v.is_empty());
    if !is_program {
        if let Err(e) = save(&app, survey.id, &sent) {
            return Ok((e.status, form(&app, &survey, &sent, &e.message, true)).into_response());
        }
    }
    let thanks = if survey.content.thanks.is_empty() { "Your answers were sent." } else { &survey.content.thanks };
    Ok(around(&app, "Thank you", html! { div class="card" { h1 { "Thank you" } br; p class="lines-kept" { (thanks) } } }).into_response())
}

pub fn routes() -> Router<App> {
    Router::new().route("/s/{code}", get(show).post(send))
}

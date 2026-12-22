//! What the chat says next. Nothing here reads or writes the database.

use super::*;
use crate::date::Date;

/// Stops chats that lead in circles.
const MOST_LINES: usize = 200;

/// Puts earlier answers into "{Label}".
fn fill(text: &str, chat: &Chat) -> String {
    let mut out = String::new();
    let mut rest = text;
    // Walks through the text once, so an answer that contains "{Label}" is left as it is.
    while let Some(start) = rest.find('{') {
        out += &rest[..start];
        rest = &rest[start..];
        let answer = rest.find('}').and_then(|end| {
            let label = &rest[1..end];
            let found = chat.answers().rev().find(|(line, _)| !line.label.is_empty() && line.label == label)?;
            Some((found.1, end + 1))
        });
        let (put, skip) = answer.unwrap_or(("{", 1));
        out += put;
        rest = &rest[skip..];
    }
    out + rest
}

/// Says everything up to the next question, or to the end.
fn go_on(steps: &[Step], chat: &mut Chat, mut at: Option<usize>) {
    while let Some(step) = at.and_then(|at| steps.get(at)) {
        if chat.lines.len() >= MOST_LINES {
            break;
        }
        chat.lines.push(Line { step: step.id, said: fill(&step.text, chat), label: step.label.clone(), answer: None });
        if step.kind != Kind::Say {
            return;
        }
        at = target(steps, step, None);
    }
    chat.done = true;
}

/// The place in the list where `step` leads. None is the end.
fn target(steps: &[Step], step: &Step, choice: Option<&Choice>) -> Option<usize> {
    let place = |id: u64| steps.iter().position(|s| s.id == id);
    match choice.and_then(|c| c.goto).or(step.goto) {
        Some(END) => None,
        Some(id) => place(id),
        None => place(step.id).map(|at| at + 1),
    }
}

pub fn begin(content: &Content) -> Chat {
    let mut chat = Chat::default();
    go_on(&content.steps, &mut chat, Some(0));
    chat
}

/// The step that waits for an answer. None when it was deleted meanwhile.
pub fn waiting<'a>(content: &'a Content, chat: &Chat) -> Option<&'a Step> {
    let line = chat.lines.last().filter(|l| !chat.done && l.answer.is_none())?;
    content.steps.iter().find(|s| s.id == line.step && s.kind != Kind::Say)
}

fn check(step: &Step, answer: &str) -> Result<String> {
    let answer = required(answer, "The answer", 1000)?;
    let ok = match step.kind {
        Kind::Say | Kind::Text => true,
        Kind::Email => answer.split_once('@').is_some_and(|(name, host)| !name.is_empty() && host.contains('.') && !answer.contains(char::is_whitespace)),
        Kind::Phone => answer.chars().filter(char::is_ascii_digit).count() >= 6 && answer.chars().all(|c| c.is_ascii_digit() || " +-/().".contains(c)),
        Kind::Number => answer.replace(',', ".").parse::<f64>().is_ok_and(f64::is_finite),
        Kind::Date => Date::parse(&answer).is_some(),
        Kind::Choice => step.options.iter().any(|o| o.text == answer),
    };
    let wrong = match step.kind {
        Kind::Email => "That doesn't look like an email address",
        Kind::Phone => "That doesn't look like a phone number",
        Kind::Number => "Please enter a number",
        Kind::Date => "Please choose a date",
        _ => "Please choose one of the buttons",
    };
    if ok { Ok(answer) } else { Err(AppError::invalid(wrong)) }
}

pub fn answer(content: &Content, chat: &mut Chat, given: &str) -> Result<()> {
    let Some(step) = waiting(content, chat) else {
        // The question is gone, so there is nothing left to ask.
        chat.done = true;
        return Ok(());
    };
    let given = check(step, given)?;
    let choice = step.options.iter().find(|o| o.text == given);
    let next = target(&content.steps, step, choice);
    if let Some(line) = chat.lines.last_mut() {
        line.answer = Some(given);
    }
    go_on(&content.steps, chat, next);
    Ok(())
}

/// Takes the last answer back.
pub fn back(chat: &mut Chat) {
    if let Some(at) = chat.lines.iter().rposition(|l| l.answer.is_some()) {
        chat.lines.truncate(at + 1);
        chat.lines[at].answer = None;
        chat.done = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: u64, kind: Kind, text: &str, goto: Goto) -> Step {
        let options = if kind == Kind::Choice { vec![Choice { text: "Yes".into(), goto: Some(3) }, Choice { text: "No".into(), goto: None }] } else { vec![] };
        Step { id, text: text.into(), kind, label: format!("L{id}"), options, goto }
    }

    fn content(steps: Vec<Step>) -> Content {
        Content { title: "T".into(), ending: String::new(), steps }
    }

    fn said(chat: &Chat) -> Vec<&str> {
        chat.lines.iter().map(|l| l.said.as_str()).collect()
    }

    #[test]
    fn a_choice_can_skip_ahead() {
        let c = content(vec![step(1, Kind::Choice, "a", None), step(2, Kind::Text, "b", None), step(3, Kind::Text, "c", None)]);
        let mut chat = begin(&c);
        answer(&c, &mut chat, "Yes").unwrap();
        assert_eq!(said(&chat), ["a", "c"]);
        back(&mut chat);
        answer(&c, &mut chat, "No").unwrap();
        assert_eq!(said(&chat), ["a", "b"]);
    }

    #[test]
    fn answers_are_put_into_later_texts_once() {
        let c = content(vec![step(1, Kind::Text, "Name?", None), step(2, Kind::Say, "Hi {L1}, {x} {L2}", None)]);
        let mut chat = begin(&c);
        answer(&c, &mut chat, "{L1}").unwrap();
        assert_eq!((said(&chat)[1], chat.done), ("Hi {L1}, {x} {L2}", true));
    }

    #[test]
    fn a_circle_of_messages_ends() {
        let c = content(vec![step(1, Kind::Say, "a", Some(1))]);
        let chat = begin(&c);
        assert!(chat.done && chat.lines.len() == MOST_LINES);
    }

    #[test]
    fn answers_are_checked() {
        for (kind, good, bad) in [(Kind::Email, "a@b.example", "a@b"), (Kind::Phone, "+49 (30) 123-45", "call me"), (Kind::Number, "2,5", "two"), (Kind::Date, "2026-12-24", "24.12."), (Kind::Choice, "Yes", "Maybe")] {
            let s = step(1, kind, "?", None);
            assert!(check(&s, good).is_ok() && check(&s, bad).is_err(), "{kind:?}");
        }
    }

    #[test]
    fn a_deleted_question_ends_the_chat() {
        let mut chat = begin(&content(vec![step(1, Kind::Text, "a", None)]));
        answer(&content(vec![]), &mut chat, "x").unwrap();
        assert!(chat.done);
    }
}

//! Emails to the people who sign. They wait in a list, so none is lost when the mail server or this program is down.

use super::*;
use crate::mail::{Mail, Problem};
use maud::html;
use std::time::Duration;

const MAILS: &str = "sign_mails";
const PAUSE_MS: u64 = 10 * 60_000;
/// About two days.
const MOST_TRIES: u32 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum About {
    Ask,
    Done,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Waiting {
    id: u64,
    doc: u64,
    person: usize,
    about: About,
    due: u64,
    tries: u32,
}

/// Email needs a mail server and the public address for the links.
pub fn is_ready(app: &App) -> bool {
    app.apps.signing.mailer.is_some() && !app.config.server.site.is_empty()
}

pub fn add(w: &Writer, doc: u64, person: usize, about: About) -> Result<()> {
    let id = w.next_id(MAILS)?;
    w.put(MAILS, id, &Waiting { id, doc, person, about, due: 0, tries: 0 })
}

fn is_needed(doc: &Doc, mail: &Waiting) -> bool {
    match mail.about { About::Ask => doc.is_turn_of(mail.person), About::Done => doc.stage == Stage::Done }
}

fn texts(app: &App, doc: &Doc, person: &Person, about: About) -> (String, String, String) {
    let (company, title) = (&app.config.client.name, &doc.details.title);
    let link = format!("{}/sign/{}", app.config.server.site, person.token);
    let (subject, first, action) = match about {
        About::Ask => (format!("Please sign: {title}"), format!("{company} asks you to read and sign \"{title}\"."), "Read and sign"),
        About::Done => (format!("Signed: {title}"), format!("Everyone has signed \"{title}\". Your copy is ready."), "Get your copy"),
    };
    let message = if about == About::Ask { doc.details.message.as_str() } else { "" };
    let last = "This link is only for you, so please don't pass it on.";
    let hello = format!("Hello {},", person.name);
    let text = [hello.as_str(), &first, message, &format!("{action}:\n{link}"), last].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    let html = html! {
        div style="font: 16px/1.5 sans-serif; max-width: 560px" {
            p { (hello) } p { (first) }
            @if !message.is_empty() { p style="white-space: pre-line" { (message) } }
            p { a href=(link) style={ "display: inline-block; padding: 10px 18px; border-radius: 8px; text-decoration: none; background: " (app.config.colors.primary) "; color: " (crate::ui::ink_on(&app.config.colors.primary)) } { (action) } }
            p style="color: #666; font-size: 14px" { (last) }
        }
    };
    (subject, text, html.into_string())
}

/// Sends one email that is due. Returns whether there was one.
pub async fn send_next(app: &App) -> Result<bool> {
    let Some(mailer) = app.apps.signing.mailer.as_ref().filter(|_| is_ready(app)) else { return Ok(false) };
    let now = now_ms();
    let next = app.db.read(|r| {
        let Some(mail) = r.list::<Waiting>(MAILS)?.into_iter().find(|m| m.due <= now) else { return Ok(None) };
        let doc: Option<Doc> = r.get(DOCS, mail.doc)?;
        Ok(Some((mail, doc)))
    })?;
    let Some((mail, doc)) = next else { return Ok(false) };
    let Some(doc) = doc.filter(|d| is_needed(d, &mail)) else {
        app.db.write(|w| w.delete(MAILS, mail.id))?;
        return Ok(true);
    };
    let person = &doc.details.people[mail.person];
    let (subject, text, html) = texts(app, &doc, person, mail.about);
    let result = mailer.send(Mail { to: &person.email, name: &person.name, subject: &subject, text, html, leave: None }).await;
    app.db.write(|w| {
        let again = matches!(result, Err(Problem::Server(_))) && mail.tries < MOST_TRIES;
        if again {
            w.put(MAILS, mail.id, &Waiting { due: now_ms() + PAUSE_MS, tries: mail.tries + 1, ..mail.clone() })?;
        } else {
            w.delete(MAILS, mail.id)?;
        }
        // Someone may have deleted the document or changed the address meanwhile.
        let Some(mut doc) = w.get::<Doc>(DOCS, mail.doc)? else { return Ok(()) };
        let now_person = &mut doc.details.people[mail.person];
        if now_person.email == person.email {
            match &result {
                Ok(()) => {
                    now_person.problem.clear();
                    if mail.about == About::Ask {
                        now_person.mailed = Some(now_ms());
                    }
                }
                Err(e) => now_person.problem = format!("{}{}", e.text(), if again { " (trying again every 10 minutes)" } else { "" }),
            }
        }
        w.put(DOCS, mail.doc, &doc)
    })?;
    Ok(true)
}

pub async fn send_mails(app: App) {
    loop {
        let sent = send_next(&app).await.unwrap_or_else(|e| {
            eprintln!("sending a signing email failed: {}", e.message);
            false
        });
        if !sent {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

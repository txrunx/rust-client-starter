//! Emails answers to visitors who left the page.

use super::*;
use crate::mail::{Mail, Problem};
use maud::html;
use std::time::Duration;

/// Someone who still has the page open sees the answer long before this.
pub const WAIT_MS: u64 = 60_000;
const PAUSE_MS: u64 = 10 * 60_000;

/// Email needs a mail server and the public address for the link.
pub fn is_ready(app: &App) -> bool {
    app.apps.inbox.mailer.is_some() && !app.config.server.site.is_empty()
}

/// Sends one email that is due at `now`. Returns whether there was one.
pub async fn send_next(app: &App, now: u64) -> Result<bool> {
    let Some(mailer) = app.apps.inbox.mailer.as_ref().filter(|_| is_ready(app)) else { return Ok(false) };
    let found = app.db.read(|r| {
        let Some(talk) = r.list::<Talk>(TALKS)?.into_iter().find(|t| t.mail_due.is_some_and(|due| due <= now)) else { return Ok(None) };
        let unseen = talk.unseen.unwrap_or(u64::MAX);
        let texts: Vec<Message> = messages(r, talk.id)?.into_iter().filter(|m| m.from == Author::Team && m.id >= unseen).collect();
        let channel: Option<Channel> = r.get(CHANNELS, talk.channel)?;
        Ok(Some((talk, texts, channel.map_or_else(String::new, |c| c.code))))
    })?;
    let Some((talk, texts, code)) = found else { return Ok(false) };
    let company = &app.config.client.name;
    let link = format!("{}/talk/{code}/{}", app.config.server.site, talk.token);
    let hello = if talk.name.is_empty() { "Hello,".to_owned() } else { format!("Hello {},", talk.name) };
    let last = "Please answer on that page. Emails to this address may not be read.";
    let answers = texts.iter().map(|m| format!("{}:\n{}", m.name, m.text)).collect::<Vec<_>>().join("\n\n");
    let html = html! { div style="font: 16px/1.5 sans-serif; max-width: 560px" {
        p { (hello) } p { (company) " answered your message:" }
        @for m in &texts { p style="white-space: pre-line; border-left: 3px solid #ccc; padding-left: 12px" { b { (m.name) } br; (m.text) } }
        p { a href=(link) { "Open the conversation" } } p style="color: #666; font-size: 14px" { (last) }
    } };
    let result = mailer.send(Mail {
        to: &talk.email, name: &talk.name, subject: &format!("{company} answered your message"),
        text: format!("{hello}\n\n{company} answered your message:\n\n{answers}\n\nOpen the conversation:\n{link}\n\n{last}"),
        html: html.into_string(), leave: None,
    }).await;
    let newest = texts.last().map_or(0, |m| m.id);
    app.db.write(|w| {
        // It may have been deleted meanwhile.
        let Some(mut talk) = w.get::<Talk>(TALKS, talk.id)? else { return Ok(()) };
        match &result {
            Ok(()) => {
                // An answer written while this one was sent gets its own email.
                let later = w.0.open_table(MESSAGES)?.range((talk.id, newest + 1)..=(talk.id, u64::MAX))?
                    .map(|row| Ok(serde_json::from_slice::<Message>(row?.1.value())?)).collect::<Result<Vec<_>>>()?;
                talk.unseen = talk.unseen.and(later.iter().find(|m| m.from == Author::Team).map(|m| m.id));
                talk.mail_due = talk.unseen.map(|_| now + WAIT_MS);
                talk.problem.clear();
            }
            Err(e) => {
                let again = matches!(e, Problem::Server(_));
                talk.mail_due = talk.mail_due.filter(|_| again).map(|_| now + PAUSE_MS);
                talk.problem = format!("{}{}", e.text(), if again { " (trying again every 10 minutes)" } else { "" });
            }
        }
        w.put(TALKS, talk.id, &talk)
    })?;
    Ok(true)
}

pub async fn send_mails(app: App) {
    loop {
        let sent = send_next(&app, now_ms()).await.unwrap_or_else(|e| {
            eprintln!("sending an inbox email failed: {}", e.message);
            false
        });
        if !sent {
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    }
}

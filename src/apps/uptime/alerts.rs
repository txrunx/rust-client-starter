use super::{Change, Monitor};
use crate::error::{AppError, Result};
use crate::ui::duration;
use crate::{now_ms, App};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const ALERTS: &str = "uptime_alerts";
const LAST_DELIVERY: &str = "uptime_alert_delivery";
const ONLY: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Json,
    Slack,
    Discord,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Json => "json",
            Format::Slack => "slack",
            Format::Discord => "discord",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: bool,
    pub format: Format,
    pub url: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { enabled: false, format: Format::Json, url: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivery {
    pub at: u64,
    pub ok: bool,
    pub message: String,
}

pub fn load(app: &App) -> Result<(Settings, Option<Delivery>)> {
    app.db.read(|r| Ok((r.get(ALERTS, ONLY)?.unwrap_or_default(), r.get(LAST_DELIVERY, ONLY)?)))
}

pub fn save(app: &App, mut settings: Settings) -> Result<()> {
    settings.url = settings.url.trim().to_owned();
    if settings.enabled || !settings.url.is_empty() {
        super::check_url(&settings.url)?;
    }
    app.db.write(|w| w.put(ALERTS, ONLY, &settings))
}

pub fn text(monitor: &Monitor, change: &Change) -> String {
    match change {
        Change::WentDown { reason } => format!("DOWN: {} ({}). {reason}", monitor.name, monitor.target),
        Change::Recovered { down_ms } => {
            format!("UP: {} ({}) is back after {}", monitor.name, monitor.target, duration(*down_ms))
        }
    }
}

fn payload(format: Format, event: &str, text: &str) -> Value {
    match format {
        Format::Json => json!({ "event": event, "text": text, "at": now_ms() }),
        Format::Slack => json!({ "text": text }),
        // Monitor names must not be able to ping a whole Discord server.
        Format::Discord => json!({ "content": text, "allowed_mentions": { "parse": [] } }),
    }
}

/// Sends one message, trying three times, and remembers how it went.
async fn deliver(app: &App, settings: &Settings, event: &str, text: &str, pause: Duration) -> Result<Delivery> {
    let body = payload(settings.format, event, text);
    let mut message = String::new();
    let mut ok = false;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(pause * attempt).await;
        }
        let sent = app.uptime.http.post(&settings.url).timeout(Duration::from_secs(10)).json(&body).send().await;
        (ok, message) = match sent {
            Ok(r) => (r.status().is_success(), format!("HTTP {}", r.status().as_u16())),
            Err(e) if e.is_timeout() => (false, "No answer within 10 s".into()),
            Err(_) => (false, "Could not connect".into()),
        };
        if ok {
            break;
        }
    }
    let delivery = Delivery { at: now_ms(), ok, message };
    app.db.write(|w| w.put(LAST_DELIVERY, ONLY, &delivery))?;
    Ok(delivery)
}

pub async fn notify(app: App, monitor: Monitor, change: Change) {
    let result = async {
        let (settings, _) = load(&app)?;
        if settings.enabled {
            let event = if matches!(change, Change::WentDown { .. }) { "down" } else { "up" };
            deliver(&app, &settings, event, &text(&monitor, &change), Duration::from_secs(5)).await?;
        }
        Ok::<_, AppError>(())
    }
    .await;
    if let Err(e) = result {
        eprintln!("alert failed: {}", e.message);
    }
}

pub async fn send_test(app: &App) -> Result<Delivery> {
    let (settings, _) = load(app)?;
    if settings.url.is_empty() {
        return Err(AppError::invalid("Save a webhook address first"));
    }
    let text = format!("Test alert from {}", app.config.client.name);
    deliver(app, &settings, "test", &text, Duration::from_millis(500)).await
}

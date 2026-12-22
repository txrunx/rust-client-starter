//! The look every page shares: layout, menu, form fields and small text helpers.
//! Pages are plain HTML made by Rust. There is no JavaScript.

use crate::auth::{Role, User};
use crate::config::Config;
use crate::error::AppError;
use crate::{apps, App};
use axum::extract::{FromRequestParts, State};
use axum::http::{header, request::Parts, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use maud::{html, Markup, DOCTYPE};

/// An error on a page: signed-out visitors go to sign-in, others see the reason.
pub struct PageError(AppError);
pub type PageResult<T = Markup> = Result<T, PageError>;

impl<E: Into<AppError>> From<E> for PageError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl IntoResponse for PageError {
    fn into_response(self) -> Response {
        if self.0.status == StatusCode::UNAUTHORIZED {
            return Redirect::to("/login").into_response();
        }
        let body = html! {
            (DOCTYPE) html lang="en" {
                (head_tags("Problem", None))
                body { div class="center" { div class="card" {
                    h1 { "That didn't work" } br;
                    p { (self.0.message) } br;
                    a class="btn" href="/" { "Back to the dashboard" }
                } } }
            }
        };
        (self.0.status, body).into_response()
    }
}

/// Like `User`, but sends signed-out visitors to the sign-in page.
pub struct Visitor(pub User);

impl FromRequestParts<App> for Visitor {
    type Rejection = PageError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> PageResult<Self> {
        Ok(Self(User::from_request_parts(parts, app).await?))
    }
}

fn head_tags(title: &str, refresh_secs: Option<u32>) -> Markup {
    html! { head {
        meta charset="utf-8";
        meta name="viewport" content="width=device-width, initial-scale=1";
        @if let Some(secs) = refresh_secs { meta http-equiv="refresh" content=(secs); }
        title { (title) }
        link rel="icon" href="/logo";
        link rel="stylesheet" href="/assets/app.css";
        link rel="stylesheet" href="/theme.css";
    } }
}

pub fn brand(app: &App) -> Markup {
    let client = &app.config.client;
    html! { div class="brand" {
        @if app.logo.is_some() { img src="/logo" alt=""; }
        span { (client.name) @if !client.tagline.is_empty() { small { (client.tagline) } } }
    } }
}

/// A page inside the dashboard. `current` is the menu address to highlight.
pub struct Page<'a> {
    pub title: &'a str,
    pub current: &'a str,
    pub refresh_secs: Option<u32>,
}

impl Page<'_> {
    pub fn show(&self, app: &App, user: &User, body: Markup) -> Markup {
        let mut menu = apps::menu(&app.config);
        menu.extend([("/alerts", "Alerts", Role::Admin), ("/users", "Users", Role::Admin), ("/account", "Account", Role::Viewer)]);
        html! { (DOCTYPE) html lang="en" {
            (head_tags(&format!("{} · {}", self.title, app.config.client.name), self.refresh_secs))
            body { div class="shell" {
                nav class="sidebar" aria-label="Main" {
                    (brand(app))
                    @for (address, label, role) in menu {
                        @if user.role >= role {
                            a href=(address) aria-current=[(address == self.current).then_some("page")] { (label) }
                        }
                    }
                    div class="who" { (user.name) br; (user.role.name()) }
                    form method="post" action="/logout" { button { "Sign out" } }
                }
                main { (body) }
            } }
        } }
    }
}

/// A page without the menu, for sign-in and the public status page.
pub fn bare(app: &App, title: &str, refresh_secs: Option<u32>, body: Markup) -> Markup {
    html! { (DOCTYPE) html lang="en" {
        (head_tags(&format!("{title} · {}", app.config.client.name), refresh_secs))
        body { (body) }
    } }
}

pub fn heading(title: &str, subtitle: &str, actions: Markup) -> Markup {
    html! { div class="head" {
        div { h1 { (title) } p class="muted" { (subtitle) } }
        span class="spacer" {}
        (actions)
    } }
}

pub fn error_text(message: &str) -> Markup {
    html! { @if !message.is_empty() { p class="error" role="alert" { (message) } } }
}

pub fn stat(label: &str, value: &str) -> Markup {
    html! { div class="card" { p class="muted small" { (label) } p class="stat" { (value) } } }
}

/// A status with an icon, so it never depends on colour alone.
pub fn badge(class: &str, icon: &str, text: &str) -> Markup {
    html! { span class={ "badge " (class) } { i aria-hidden="true" { (icon) } (text) } }
}

/// One labelled input. Start with `field`, then set what differs.
pub struct Field<'a> {
    label: &'a str,
    name: &'a str,
    kind: &'a str,
    value: &'a str,
    hint: &'a str,
    autocomplete: &'a str,
    optional: bool,
    range: Option<(u32, u32)>,
}

pub fn field<'a>(label: &'a str, name: &'a str, value: &'a str) -> Field<'a> {
    Field { label, name, kind: "text", value, hint: "", autocomplete: "off", optional: false, range: None }
}

impl<'a> Field<'a> {
    pub fn email(mut self) -> Self {
        self.kind = "email";
        self
    }
    /// `autocomplete` tells password managers whether this is a new password.
    pub fn password(mut self, autocomplete: &'a str) -> Self {
        (self.kind, self.autocomplete) = ("password", autocomplete);
        self
    }
    pub fn number(mut self, min: u32, max: u32) -> Self {
        (self.kind, self.range) = ("number", Some((min, max)));
        self
    }
    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }
    pub fn autocomplete(mut self, value: &'a str) -> Self {
        self.autocomplete = value;
        self
    }
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

impl maud::Render for Field<'_> {
    fn render(&self) -> Markup {
        html! { label {
            (self.label)
            @if !self.hint.is_empty() { span class="muted small" { (self.hint) } }
            input name=(self.name) type=(self.kind) value=(self.value) autocomplete=(self.autocomplete)
                min=[self.range.map(|r| r.0)] max=[self.range.map(|r| r.1)]
                minlength=[(self.autocomplete == "new-password").then_some(10)] required[!self.optional];
        } }
    }
}

pub fn select(label: &str, name: &str, options: &[(&str, &str)], chosen: &str) -> Markup {
    html! { label { (label) select name=(name) {
        @for (value, text) in options { option value=(value) selected[*value == chosen] { (text) } }
    } } }
}

pub fn textarea(label: &str, name: &str, value: &str, hint: &str) -> Markup {
    html! { label { (label) span class="muted small" { (hint) } textarea name=(name) rows="3" { (value) } } }
}

pub fn checkbox(label: &str, name: &str, checked: bool) -> Markup {
    html! { label class="check" { input type="checkbox" name=(name) checked[checked]; span { (label) } } }
}

/// A page that asks before something is deleted for good.
pub fn confirm(title: &str, text: &str, button: &str, back: &str) -> Markup {
    html! {
        (heading(title, "", html! {}))
        div class="card narrow" {
            p { (text) } br;
            form method="post" class="row" {
                button class="btn danger" { (button) }
                a class="btn" href=(back) { "Cancel" }
            }
        }
    }
}

/// Black or white, whichever reads better on `hex` (a checked "#rrggbb").
fn ink_on(hex: &str) -> &'static str {
    let part = |i: usize| {
        let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let light = 0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5);
    if 1.05 / (light + 0.05) >= (light + 0.05) / 0.05 { "#ffffff" } else { "#000000" }
}

pub async fn theme(State(app): State<App>) -> impl IntoResponse {
    let (primary, sidebar) = (&app.config.colors.primary, &app.config.colors.sidebar);
    let css = format!(
        ":root {{ --primary: {primary}; --on-primary: {}; --sidebar: {sidebar}; --on-sidebar: {}; }}\n",
        ink_on(primary), ink_on(sidebar)
    );
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], css)
}

/// "22 Dec 2026, 14:05" in the client's time zone.
pub fn time(config: &Config, ms: u64) -> String {
    let (y, m, d, minutes) = civil(config, ms);
    let zone = if config.client.utc_offset.0 == 0 { " UTC" } else { "" };
    format!("{d} {} {y}, {:02}:{:02}{zone}", MONTHS[m - 1], minutes / 60, minutes % 60)
}

/// A short chart label: the day for long ranges, the clock for short ones.
pub fn short_time(config: &Config, ms: u64, show_day: bool) -> String {
    let (_, m, d, minutes) = civil(config, ms);
    if show_day { format!("{d} {}", MONTHS[m - 1]) } else { format!("{:02}:{:02}", minutes / 60, minutes % 60) }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Year, month, day and minute of the day. Uses the standard days-to-date formula.
fn civil(config: &Config, ms: u64) -> (i64, usize, i64, i64) {
    let minutes = (ms / 60_000) as i64 + config.client.utc_offset.0;
    let days = minutes.div_euclid(1440) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as usize, doy - (153 * mp + 2) / 5 + 1, minutes.rem_euclid(1440))
}

/// "3 min", "2 h 5 min" or "4 d 1 h".
pub fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    match secs {
        0..=59 => format!("{secs} s"),
        60..=3599 => format!("{} min", secs / 60),
        3600..=86_399 => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
        _ => format!("{} d {} h", secs / 86_400, secs % 86_400 / 3600),
    }
}

/// Rounded down, so 99.999% never shows as a perfect 100%.
pub fn percent(value: Option<f64>) -> String {
    match value {
        None => "–".into(),
        Some(v) if v >= 100.0 => "100%".into(),
        Some(v) => format!("{:.2}%", (v * 100.0).floor() / 100.0),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_follow_the_client_time_zone() {
        let config = |offset: &str| Config::parse(&format!("[client]\nname = \"A\"\nutc_offset = \"{offset}\"")).unwrap();
        // 2024-02-29 20:00 UTC, a leap day.
        assert_eq!(time(&config("+00:00"), 1_709_236_800_000), "29 Feb 2024, 20:00 UTC");
        assert_eq!(time(&config("+05:30"), 1_709_236_800_000), "1 Mar 2024, 01:30");
        assert_eq!(time(&config("-08:00"), 1_709_236_800_000), "29 Feb 2024, 12:00");
    }

    #[test]
    fn text_on_brand_colors_stays_readable() {
        assert_eq!((ink_on("#101828"), ink_on("#ffe066")), ("#ffffff", "#000000"));
    }

    #[test]
    fn almost_perfect_uptime_is_not_shown_as_perfect() {
        assert_eq!(percent(Some(99.999)), "99.99%");
    }
}

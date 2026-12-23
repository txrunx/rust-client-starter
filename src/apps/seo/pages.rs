//! The web pages of the website checks.

use super::*;
use crate::clock::time;
use crate::export::{csv_file, quoted, Cell};
use crate::ui::{badge, bare, brand, confirm, error_text, field, heading, select, site as address_of, stat, textarea, Page, PageResult, Visitor};
use axum::extract::Multipart;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect, Response};
use axum::Form;
use maud::{html, Markup};

pub const MENU: (&str, &str, Role) = ("/seo", "Being found", Role::Viewer);
/// Pages shown for each problem in the report for clients.
const SHOWN_IN_REPORT: usize = 8;

fn page(title: &str, refresh: bool) -> Page<'_> {
    Page { title, current: MENU.0, refresh_secs: refresh.then_some(4) }
}

fn count(n: usize, one: &str, many: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {many}") } }

fn level_badge(level: Level) -> Markup {
    match level { Level::High => badge("down", "!", "Important"), Level::Medium => badge("retry", "!", "Worth fixing"), Level::Low => badge("", "i", "Small") }
}

fn score_text(state: &SiteState) -> String {
    match (state.score, state.score_before) {
        (None, _) => "–".into(),
        (Some(now), Some(before)) if now > before => format!("{now} (+{})", now - before),
        (Some(now), Some(before)) if now < before => format!("{now} (−{})", before - now),
        (Some(now), _) => now.to_string(),
    }
}

/// "3 of 8", or a dash if nothing was asked.
fn named(said: &[Said]) -> String {
    let good: Vec<_> = said.iter().filter(|s| s.error.is_empty()).collect();
    if good.is_empty() { "–".into() } else { format!("{} of {}", good.iter().filter(|s| s.place.is_some()).count(), good.len()) }
}

async fn list_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    let all: Vec<(Site, SiteState, Vec<Said>)> = app.db.read(|r| r.list::<Site>(SITES)?.into_iter().map(|s| {
        let said = latest(&s.settings, &newest(r, SAID, s.id, 300)?);
        Ok((r.get(STATES, s.id)?.unwrap_or_default(), said, s))
    }).map(|x: Result<_>| x.map(|(state, said, s)| (s, state, said))).collect())?;
    let is_editor = user.need(Role::Editor).is_ok();
    Ok(page("Being found", all.iter().any(|s| s.1.is_running)).show(&app, &user, html! {
        (heading("Being found", "How well Google and AI assistants can find a website", html! { @if is_editor { a class="btn primary" href="/seo/new" { "Check a website" } } }))
        @if all.is_empty() { div class="card empty" { h2 { "No websites yet" } p class="muted" { "Enter an address. A few minutes later you have a list of what to fix, in plain words, and a report to share." } } }
        @else { div class="card scroll" { table {
            thead { tr { th { "Website" } th class="num" { "Score" } th class="num" { "Pages" } th class="num" { "Named by AI" } th { "Last check" } } }
            tbody { @for (site, state, said) in &all { tr {
                td { a href={ "/seo/" (site.id) } { (site.settings.name) } p class="muted small" { (site.settings.url) } }
                td class="num" { (score_text(state)) } td class="num" { (state.pages) } td class="num" { (named(said)) }
                td { @if state.is_running { (badge("retry", "…", "Being checked")) } @else if !state.error.is_empty() { (badge("down", "!", "Failed")) } @else if state.checked > 0 { (time(&app.config, state.checked)) } @else { "–" } }
            } } }
        } } }
    }))
}

// ---- Settings ----

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct SiteForm { url: String, name: String, most_pages: String, every_days: String, names: String, rivals: String, questions: String, ask_days: String }

const EVERY: [(&str, &str); 4] = [("0", "Only when I say so"), ("1", "Every day"), ("7", "Every week"), ("30", "Every month")];

fn every(label: &str, name: &str, chosen: &str) -> Markup {
    let own = format!("Every {chosen} days");
    let mut options = EVERY.to_vec();
    if !chosen.is_empty() && !EVERY.iter().any(|e| e.0 == chosen) { options.push((chosen, &own)); }
    select(label, name, &options, if chosen.is_empty() { "0" } else { chosen })
}

impl SiteForm {
    fn of(s: &SiteSettings) -> Self {
        Self { url: s.url.clone(), name: s.name.clone(), most_pages: s.most_pages.to_string(), every_days: s.every_days.to_string(), names: s.names.clone(), rivals: s.rivals.clone(), questions: s.questions.clone(), ask_days: s.ask_days.to_string() }
    }

    fn settings(&self) -> Result<SiteSettings> {
        let number = |text: &str, label: &str, empty: u32| if text.trim().is_empty() { Ok(empty) } else { text.trim().parse().map_err(|_| AppError::invalid(format!("Enter a whole number for \"{label}\""))) };
        Ok(SiteSettings { url: self.url.clone(), name: self.name.clone(), most_pages: number(&self.most_pages, "Pages at most", most_pages())?, every_days: number(&self.every_days, "Check again", 0)?, names: self.names.clone(), rivals: self.rivals.clone(), questions: self.questions.clone(), ask_days: number(&self.ask_days, "Ask again", 0)? })
    }
}

fn form_view(app: &App, user: &User, form: &SiteForm, id: Option<u64>, error: &str) -> Markup {
    let title = if id.is_some() { "Settings" } else { "Check a website" };
    page(title, false).show(app, user, html! {
        (heading(title, "", html! { @if let Some(id) = id { a class="btn danger" href={ "/seo/" (id) "/delete" } { "Delete" } } }))
        form method="post" class="card narrow" {
            (field("Address", "url", &form.url).hint("Like example.com."))
            (field("Name of the business", "name", &form.name).hint("Also looked for in AI answers.").optional())
            (field("Pages at most", "most_pages", &form.most_pages).number(1, 1000).hint("Each page takes about a second."))
            (every("Check again", "every_days", &form.every_days))
            details class="below" open[!form.questions.is_empty() || !form.rivals.is_empty()] { summary { "What AI assistants say" }
                br;
                (textarea("Questions", "questions", &form.questions, "What a customer would ask, one per line. Like: Who repairs bicycles in Leeds?"))
                (textarea("Competitors", "rivals", &form.rivals, "One name per line."))
                (textarea("Other names of the business", "names", &form.names, "Short forms and old names, one per line."))
                (every("Ask again", "ask_days", &form.ask_days))
                p class="muted small" { "Each question costs a few cents of AI use. This needs a key for the AI." }
            }
            (error_text(error))
            div class="row" { button class="btn primary" { (if id.is_some() { "Save" } else { "Start" }) } a class="btn" href=(id.map_or("/seo".into(), |id| format!("/seo/{id}"))) { "Cancel" } }
        }
    })
}

async fn new_page(State(app): State<App>, Visitor(user): Visitor) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &SiteForm { most_pages: most_pages().to_string(), ..Default::default() }, None, ""))
}

async fn new_form(State(app): State<App>, Visitor(user): Visitor, Form(form): Form<SiteForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match form.settings().and_then(|s| save(&app, None, s)) {
        Ok(site) => { let to = format!("/seo/{}", site.id); begin(&app, site); Ok(Redirect::to(&to).into_response()) }
        Err(e) => Ok((e.status, form_view(&app, &user, &form, None, &e.message)).into_response()),
    }
}

async fn edit_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    Ok(form_view(&app, &user, &SiteForm::of(&load(&app, id)?.0.settings), Some(id), ""))
}

async fn edit_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<SiteForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match form.settings().and_then(|s| save(&app, Some(id), s)) {
        Ok(_) => Ok(Redirect::to(&format!("/seo/{id}")).into_response()),
        Err(e) => Ok((e.status, form_view(&app, &user, &form, Some(id), &e.message)).into_response()),
    }
}

async fn delete_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    user.need(Role::Editor)?;
    let site = load(&app, id)?.0;
    Ok(page("Delete website", false).show(&app, &user, confirm("Delete website", &format!("The checks, search words and AI answers of \"{}\" will be deleted.", site.settings.name), "Delete", &format!("/seo/{id}"))))
}

async fn delete_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    remove(&app, id)?;
    Ok(Redirect::to("/seo"))
}

// ---- One website ----

fn top(site: &Site, current: usize, actions: Markup) -> Markup {
    let tabs = [("", "Website"), ("/words", "Search words"), ("/answers", "AI answers")];
    html! {
        (heading(&site.settings.name, &site.settings.url, actions))
        div class="tabs below" { @for (n, (path, label)) in tabs.iter().enumerate() { a href={ "/seo/" (site.id) (path) } aria-current=[(n == current).then_some("page")] { (label) } } }
    }
}

fn place_view(place: &(String, String)) -> Markup {
    html! { li { a class="plain" href=(place.0) rel="noreferrer nofollow" { (place.0) } @if !place.1.is_empty() { p class="muted small" { (place.1) } } } }
}

fn problem_view(problem: &Problem, is_new: bool) -> Markup {
    let Some(kind) = problem.about() else { return html! {} };
    html! { div class="card problem" {
        div class="head" { h2 { (kind.title) } @if is_new { span class="muted small" { "New since the last check" } } span class="spacer" {} (level_badge(kind.level)) }
        p { (kind.why) }
        p { b { "What to do: " } (kind.fix) }
        details { summary { @if problem.is_of_the_whole() { "Where" } @else { (count(problem.count as usize, "place", "places")) } }
            ul class="places" { @for place in &problem.places { (place_view(place)) } }
            @if problem.count as usize > problem.places.len() { p class="muted small" { "And " (problem.count as usize - problem.places.len()) " more." } }
        }
    } }
}

async fn site_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, headers: HeaderMap) -> PageResult {
    let (site, state) = load(&app, id)?;
    let reports: Vec<Report> = app.db.read(|r| newest(r, REPORTS, id, KEPT))?;
    let is_editor = user.need(Role::Editor).is_ok();
    let here = format!("/seo/{id}");
    let before: HashSet<&str> = reports.get(1).into_iter().flat_map(|r| r.problems.iter().map(|p| p.kind.as_str())).collect();
    let actions = html! { @if is_editor { div class="row" {
        @if state.is_running { form method="post" action={ (here) "/stop" } { button class="btn" { "Stop" } } } @else { form method="post" action={ (here) "/check" } { button class="btn primary" { "Check now" } } }
        a class="btn" href={ (here) "/edit" } { "Settings" }
    } } };
    Ok(page(&site.settings.name, state.is_running).show(&app, &user, html! {
        (top(&site, 0, actions))
        @if state.is_running { div class="card" { (badge("retry", "…", "Being checked")) br; p class="muted" { (count(state.done as usize, "page", "pages")) " read, " (state.waiting) " waiting. This page refreshes by itself." } } }
        @if !state.error.is_empty() && !state.is_running { div class="card" { (error_text(&state.error)) @if !reports.is_empty() { p class="muted" { "Below is the last check that worked." } } } }
        @if let Some(report) = reports.first() {
            div class="stats" { (stat("Score", &score_text(&state))) (stat("Pages", &report.pages.to_string())) (stat("Important", &of_level(report, Level::High).to_string())) (stat("Worth fixing", &(report.problems.len() - of_level(report, Level::High)).to_string())) }
            @if report.whole.is_part { p class="muted below" { "The website has more pages than were checked. You can raise the limit in the settings." } }
            @if report.problems.is_empty() { div class="card empty" { h2 { "Nothing to fix" } p class="muted" { "None of the 25 checks found a problem." } } }
            @for problem in &report.problems { (problem_view(problem, reports.len() > 1 && !before.contains(problem.kind.as_str()))) }
            div class="row below" { a class="btn" href={ (here) "/problems/csv" } { "Problems for Excel" } a class="btn" href={ (here) "/pages/csv" } { "All pages for Excel" } }
            @if is_editor { div class="card" {
                h2 { "Report for the client" }
                @if let Some(token) = &site.share {
                    p { "Everyone with this link sees the newest result:" } p class="copy" { (address_of(&app, &headers)) "/report/" (token) } br;
                    form method="post" action={ (here) "/share" } { input type="hidden" name="on" value="no"; button class="btn danger" { "Stop sharing" } }
                } @else {
                    p class="muted" { "A page with your logo, the score and what to do. It can be printed or saved as a PDF." } br;
                    form method="post" action={ (here) "/share" } { input type="hidden" name="on" value="yes"; button class="btn" { "Make a link" } }
                }
            } }
            @if reports.len() > 1 { div class="card scroll" { h2 { "Earlier checks" } table {
                thead { tr { th { "When" } th class="num" { "Score" } th class="num" { "Pages" } th class="num" { "Problems" } } }
                tbody { @for r in &reports { tr { td { (time(&app.config, r.at)) } td class="num" { (r.score) } td class="num" { (r.pages) } td class="num" { (r.problems.len()) } } } }
            } } }
        }
    }))
}

fn of_level(report: &Report, level: Level) -> usize {
    report.problems.iter().filter(|p| p.about().is_some_and(|k| k.level == level)).count()
}

async fn check_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    begin(&app, load(&app, id)?.0);
    Ok(Redirect::to(&format!("/seo/{id}")))
}

async fn stop_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    stop(&app, id)?;
    Ok(Redirect::to(&format!("/seo/{id}")))
}

#[derive(Deserialize)]
struct ShareForm { on: String }

async fn share_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<ShareForm>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    share(&app, id, form.on == "yes")?;
    Ok(Redirect::to(&format!("/seo/{id}")))
}

fn last_report(app: &App, id: u64) -> Result<(Site, Report)> {
    let site = load(app, id)?.0;
    let report = app.db.read(|r| newest(r, REPORTS, id, 1))?.pop();
    Ok((site, require(report, "Check")?))
}

async fn problems_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let report = last_report(&app, id)?.1;
    let titles = ["No.", "Problem", "Page", "Detail", "What to do"].map(quoted).join(",");
    let rows = report.problems.iter().filter_map(|p| Some((p, p.about()?))).flat_map(|(p, k)| p.places.iter().map(move |x| (k, x)));
    Ok(csv_file("problems.csv", &titles, rows.enumerate().map(|(n, (k, x))| vec![Cell::Plain((n + 1).to_string()), Cell::Text(k.title), Cell::Text(&x.0), Cell::Text(&x.1), Cell::Text(k.fix)])))
}

async fn pages_file(State(app): State<App>, Visitor(_): Visitor, Path(id): Path<u64>) -> PageResult<Response> {
    let report = last_report(&app, id)?.1;
    let titles = ["Page", "Title", "Description", "Answer", "Words", "Milliseconds", "Clicks from the first page"].map(quoted).join(",");
    let row = |f: &Facts| [f.status.to_string(), f.words.to_string(), f.ms.to_string(), f.clicks.map_or(String::new(), |c| c.to_string())];
    Ok(csv_file("pages.csv", &titles, report.facts.iter().map(|f| [Cell::Text(&f.url), Cell::Text(&f.title), Cell::Text(&f.about)].into_iter().chain(row(f).map(Cell::Plain)).collect())))
}

/// For people without an account. The secret in the address is their key.
async fn report_page(State(app): State<App>, Path(token): Path<String>) -> PageResult<Response> {
    let sites: Vec<Site> = app.db.read(|r| r.list(SITES))?;
    let site = require(sites.into_iter().find(|s| s.share.as_deref() == Some(token.as_str())), "Report")?;
    let report = last_report(&app, site.id)?.1;
    let said = latest(&site.settings, &app.db.read(|r| newest(r, SAID, site.id, 300))?);
    let words: Option<List> = app.db.read(|r| newest(r, WORDS, site.id, 1))?.pop();
    let chances: Vec<Word> = words.iter().flat_map(|l| words::chances(&l.words)).take(5).cloned().collect();
    let body = html! { div class="shared-board report" {
        (brand(&app))
        div class="head" { div { h1 { "How well " (site.settings.name) " can be found" } p class="muted" { (site.settings.url) ", checked on " (time(&app.config, report.at)) } } }
        div class="stats" { (stat("Score out of 100", &report.score.to_string())) (stat("Pages checked", &report.pages.to_string())) (stat("Things to fix", &report.problems.len().to_string())) @if !said.is_empty() { (stat("Named by AI assistants", &named(&said))) } }
        @if report.problems.is_empty() { div class="card" { h2 { "Nothing to fix" } p { "None of the 25 checks found a problem." } } }
        @for (p, k) in report.problems.iter().filter_map(|p| Some((p, p.about()?))) { div class="card problem" {
            div class="head" { h2 { (k.title) } span class="spacer" {} (level_badge(k.level)) }
            p { (k.why) } p { b { "What to do: " } (k.fix) }
            @if !p.is_of_the_whole() { ul class="places" { @for place in p.places.iter().take(SHOWN_IN_REPORT) { (place_view(place)) } @if p.count as usize > SHOWN_IN_REPORT { li class="muted small" { "And " (p.count as usize - SHOWN_IN_REPORT) " more" } } } }
        } }
        @if !chances.is_empty() { div class="card" { h2 { "Searches where a little work can bring visitors" } ul class="places" { @for w in &chances { li { b { (w.word) } ": place " (format!("{:.0}", w.place)) ", shown " (w.shown) " times" } } } } }
        @if !said.is_empty() { div class="card" { h2 { "What AI assistants were asked" } ul class="places" { @for s in said.iter().filter(|s| s.error.is_empty()) { li { (s.question) p class="muted small" { (s.who) ": " (verdict(s)) } } } } p class="muted small" { "These answers change from day to day." } } }
    } };
    Ok(([("x-robots-tag", "noindex")], bare(&app, &site.settings.name, None, body)).into_response())
}

// ---- Search words ----

fn words_view(title: &str, about: &str, words: &[&Word], before: Option<&List>) -> Markup {
    html! { @if !words.is_empty() { div class="card scroll" { h2 { (title) } p class="muted" { (about) } table {
        thead { tr { th { "Search" } th class="num" { "Shown" } th class="num" { "Clicks" } th class="num" { "Place" } @if before.is_some() { th class="num" { "Before" } } } }
        tbody { @for w in words { tr { td class="wide" { (w.word) } td class="num" { (w.shown) } td class="num" { (w.clicks) } td class="num" { (format!("{:.1}", w.place)) }
            @if let Some(b) = before { td class="num muted" { (b.words.iter().find(|o| o.word == w.word).map_or("–".into(), |o| format!("{:.1}", o.place))) } } } } }
    } } } }
}

fn words_page_view(app: &App, user: &User, site: &Site, error: &str) -> Result<Markup> {
    let lists: Vec<List> = app.db.read(|r| newest(r, WORDS, site.id, 2))?;
    let (now, before) = (lists.first(), lists.get(1));
    let is_editor = user.need(Role::Editor).is_ok();
    Ok(page(&site.settings.name, false).show(app, user, html! {
        (top(site, 1, html! {}))
        @if let Some(list) = now {
            @let clicks = list.words.iter().map(|w| u64::from(w.clicks)).sum::<u64>(); @let shown = list.words.iter().map(|w| u64::from(w.shown)).sum::<u64>();
            div class="stats" { (stat("Searches", &list.words.len().to_string())) (stat("Shown", &shown.to_string())) (stat("Clicks", &clicks.to_string())) (stat("On the first page", &list.words.iter().filter(|w| w.place <= 10.0).count().to_string())) }
            (words_view("Nearly at the top", "Shown often, but on places 4 to 20. Improve the page that fits: answer the question better, and use these words in the title and headings.", &words::chances(&list.words), before))
            (words_view("Seen, but not clicked", "Near the top, but fewer than 2 in 100 click. Write a title and a description that fit the search.", &words::ignored(&list.words), before))
            (words_view("All searches", "The first 100, most clicks first.", &list.words.iter().take(100).collect::<Vec<_>>(), before))
        } @else { div class="card empty" { h2 { "No search words yet" } p class="muted" { "Google shows the owner of a website which searches lead there. It's free." } } }
        @if is_editor { div class="card narrow" {
            h2 { "Add a file from Google" }
            ol class="places" { li { "Open Google Search Console and choose the website." } li { "Open Performance (Search results) and choose the time, like the last 28 days." } li { "Choose Export, then Download CSV, and enter that file here. No need to unpack it." } }
            br;
            form method="post" enctype="multipart/form-data" { label { "File" input type="file" name="file" required accept=".zip,.csv"; } (error_text(error)) button class="btn primary" { "Add" } }
            @if let Some(list) = now { br; p class="muted small" { "The last one was added on " (time(&app.config, list.at)) ". Places are compared with the file before it." } }
        } }
    }))
}

async fn words_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    Ok(words_page_view(&app, &user, &load(&app, id)?.0, "")?)
}

async fn words_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, mut form: Multipart) -> PageResult<Response> {
    user.need(Role::Editor)?;
    let site = load(&app, id)?.0;
    let mut file = Bytes::new();
    while let Some(part) = form.next_field().await.map_err(|_| AppError::invalid("The upload was interrupted. Please try again"))? {
        if part.name() == Some("file") { file = part.bytes().await.map_err(|_| AppError::invalid("The file is larger than 20 MB"))?; }
    }
    match add_words(&app, id, &file) {
        Ok(_) => Ok(Redirect::to(&format!("/seo/{id}/words")).into_response()),
        Err(e) => Ok((e.status, words_page_view(&app, &user, &site, &e.message)?).into_response()),
    }
}

// ---- AI answers ----

fn verdict(said: &Said) -> String {
    match said.place { Some(1) if said.others.is_empty() => "Named".into(), Some(1) => "Named first".into(), Some(n) => format!("Named, after {}", count(n as usize - 1, "competitor", "competitors")), None if said.others.is_empty() => "Not named".into(), None => format!("Not named, but {}", said.others.join(", ")) }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct AnswerForm { who: String, question: String, answer: String }

/// The websites that are quoted most, with how often.
fn quoted_most(said: &[Said]) -> Vec<(String, usize)> {
    let mut all: Vec<(String, usize)> = Vec::new();
    for s in said {
        let hosts: HashSet<String> = s.sources.iter().filter_map(|x| host(&x.1)).collect();
        for h in hosts { match all.iter_mut().find(|a| a.0 == h) { Some(a) => a.1 += 1, None => all.push((h, 1)) } }
    }
    all.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    all.truncate(10);
    all
}

fn answers_view(app: &App, user: &User, site: &Site, form: &AnswerForm, error: &str) -> Result<Markup> {
    let all: Vec<Said> = app.db.read(|r| newest(r, SAID, site.id, KEPT_ANSWERS))?;
    let is_asking = app.apps.seo.asks.claim(site.id).is_none();
    let now = latest(&site.settings, &all);
    let good: Vec<&Said> = now.iter().filter(|s| s.error.is_empty()).collect();
    let is_editor = user.need(Role::Editor).is_ok();
    let here = format!("/seo/{}", site.id);
    let mut ranks: Vec<(String, usize, bool)> = site.settings.competitors().into_iter().map(|n| (n.clone(), good.iter().filter(|s| s.others.contains(&n)).count(), false)).collect();
    ranks.push((site.settings.name.clone(), good.iter().filter(|s| s.place.is_some()).count(), true));
    ranks.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    let mut rounds: Vec<(u64, Vec<&Said>)> = Vec::new();
    for s in all.iter().filter(|s| s.error.is_empty() && s.who == answers::CLAUDE) { match rounds.iter_mut().find(|r| r.0 == s.round) { Some(r) => r.1.push(s), None => rounds.push((s.round, vec![s])) } }
    let sources = quoted_most(&now);
    let own = host(&site.settings.url).unwrap_or_default();
    let has_questions = !site.settings.questions().is_empty();
    let actions = html! { @if is_editor { div class="row" { @if has_questions && !is_asking { form method="post" action={ (here) "/ask" } { button class="btn primary" { "Ask now" } } } a class="btn" href={ (here) "/edit" } { "Questions" } } } };
    Ok(page(&site.settings.name, is_asking).show(app, user, html! {
        (top(site, 2, actions))
        @if is_asking { div class="card" { (badge("retry", "…", "Asking the AI")) br; p class="muted" { "Each question takes up to a minute. This page refreshes by itself." } } }
        @if now.is_empty() { @if !is_asking { div class="card empty" { h2 { "No answers yet" } p class="muted" { "Enter what customers ask, like \"Who repairs bicycles in Leeds?\". Then see whether AI assistants name the business or a competitor." } } } }
        @else {
            div class="stats" { (stat("Named", &named(&now))) (stat("Named first", &good.iter().filter(|s| s.place == Some(1)).count().to_string())) (stat("Quoted as a source", &good.iter().filter(|s| s.sources.iter().any(|x| host(&x.1).as_deref() == Some(own.as_str()))).count().to_string())) (stat("Cost so far", &format!("${:.2}", all.iter().map(|s| s.cost).sum::<f64>()))) }
            @for s in &now { div class="card problem" {
                div class="head" { h2 { (s.question) } span class="spacer" {} @if !s.error.is_empty() { (badge("down", "!", "No answer")) } @else if s.place.is_some() { (badge("up", "✓", &verdict(s))) } @else { (badge("retry", "–", "Not named")) } }
                p class="muted small" { (s.who) ", " (time(&app.config, s.at)) @if s.place.is_none() && !s.others.is_empty() { ". Named instead: " (s.others.join(", ")) } }
                (error_text(&s.error))
                @if !s.text.is_empty() { details { summary { "Answer" } p class="page-text" { (s.text) } @if !s.sources.is_empty() { br; b { "Sources" } ul class="places" { @for (title, url) in &s.sources { li { a class="plain" href=(url) rel="noreferrer nofollow" { (if title.is_empty() { url } else { title }) } } } } } } }
            } }
            div class="pair" {
                div class="card" { h2 { "Who is named" } table { tbody { @for (name, n, is_own) in &ranks { tr { td { @if *is_own { b { (name) } } @else { (name) } } td class="num" { (n) " of " (good.len()) } } } } } }
                @if !sources.is_empty() { div class="card" { h2 { "Where the AI looks" } p class="muted" { "Being listed on these websites helps." } table { tbody { @for (host, n) in &sources { tr { td { (host) } td class="num" { (count(*n, "answer", "answers")) } } } } } } }
            }
            @if rounds.len() > 1 { div class="card scroll" { h2 { "Over time" } p class="muted" { "Answers change from day to day. Look at the trend, not at a single one." } table { thead { tr { th { "Asked" } th class="num" { "Named" } } } tbody { @for (at, said) in &rounds { tr { td { (time(&app.config, *at)) } td class="num" { (said.iter().filter(|s| s.place.is_some()).count()) " of " (said.len()) } } } } } } }
        }
        @if is_editor { div class="card narrow" {
            h2 { "Add an answer from another assistant" }
            p class="muted" { "Ask ChatGPT, Gemini or another one yourself and copy the answer. It's counted with the others." } br;
            form method="post" action={ (here) "/answers" } { (field("Assistant", "who", &form.who).hint("Like ChatGPT.")) (field("Question", "question", &form.question)) (textarea("Answer", "answer", &form.answer, "")) (error_text(error)) button class="btn" { "Add" } }
        } }
    }))
}

async fn answers_page(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult {
    Ok(answers_view(&app, &user, &load(&app, id)?.0, &AnswerForm::default(), "")?)
}

async fn answers_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>, Form(form): Form<AnswerForm>) -> PageResult<Response> {
    user.need(Role::Editor)?;
    match add_answer(&app, id, &form.who, &form.question, &form.answer) {
        Ok(_) => Ok(Redirect::to(&format!("/seo/{id}/answers")).into_response()),
        Err(e) => Ok((e.status, answers_view(&app, &user, &load(&app, id)?.0, &form, &e.message)?).into_response()),
    }
}

async fn ask_form(State(app): State<App>, Visitor(user): Visitor, Path(id): Path<u64>) -> PageResult<Redirect> {
    user.need(Role::Editor)?;
    begin_asking(&app, load(&app, id)?.0)?;
    Ok(Redirect::to(&format!("/seo/{id}/answers")))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/seo", get(list_page))
        .route("/seo/new", get(new_page).post(new_form))
        .route("/seo/{id}", get(site_page))
        .route("/seo/{id}/edit", get(edit_page).post(edit_form))
        .route("/seo/{id}/delete", get(delete_page).post(delete_form))
        .route("/seo/{id}/check", post(check_form))
        .route("/seo/{id}/stop", post(stop_form))
        .route("/seo/{id}/share", post(share_form))
        .route("/seo/{id}/problems/csv", get(problems_file))
        .route("/seo/{id}/pages/csv", get(pages_file))
        .route("/seo/{id}/words", get(words_page).post(words_form))
        .route("/seo/{id}/answers", get(answers_page).post(answers_form))
        .route("/seo/{id}/ask", post(ask_form))
        .route("/report/{token}", get(report_page))
}

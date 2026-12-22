//! Reads a website page by page, slowly and by its rules.

use super::page::{self, Page};
use super::robots::{addresses, Rules, NAME};
use super::*;
use crate::jobs::Claim;
use crate::public_web::literal_is_private;
use crate::web::{decode, explain, read_body};
use reqwest::Url;
use std::collections::{HashSet, VecDeque};

const MAX_BODY: usize = 3 * 1024 * 1024;
const MAX_ALL: usize = 60_000_000;
const MOST_IN_LINE: usize = 20_000;
const MOST_PROBLEMS: usize = 50;
/// After this many failures in a row, the website doesn't want to be read or is down.
const GIVE_UP: usize = 5;
const LIMIT: Duration = Duration::from_secs(30);

struct Answer { url: Url, kind: String, body: Vec<u8> }

struct Refused { why: String, status: u16 }

async fn get(app: &App, url: &Url, max: usize) -> std::result::Result<Answer, Refused> {
    let refused = |why: String| Refused { why, status: 0 };
    if !app.config.webtext.allow_private_addresses && literal_is_private(url) { return Err(refused("Private network addresses are not allowed".into())) }
    let agent = format!("{NAME}/{}", env!("CARGO_PKG_VERSION"));
    let load = async {
        let mut response = app.apps.webtext.http.get(url.clone()).header("user-agent", agent).send().await.map_err(|e| refused(explain(&e)))?;
        let status = response.status();
        if !status.is_success() { return Err(Refused { why: format!("The website answered {}", status.as_u16()), status: status.as_u16() }) }
        let kind = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("text/html").to_ascii_lowercase();
        Ok(Answer { url: response.url().clone(), kind, body: read_body(&mut response, max).await.map_err(refused)? })
    };
    tokio::time::timeout(LIMIT, load).await.unwrap_or_else(|_| Err(refused(format!("No answer within {} s", LIMIT.as_secs()))))
}

/// No file means that everything is allowed. A broken server means that we don't know, so nothing is.
async fn rules(app: &App, url: &Url) -> std::result::Result<Rules, String> {
    let Ok(address) = url.join("/robots.txt") else { return Ok(Rules::default()) };
    match get(app, &address, 500_000).await {
        Ok(answer) => Ok(Rules::parse(&String::from_utf8_lossy(&answer.body))),
        Err(r) if (400..500).contains(&r.status) && r.status != 429 => Ok(Rules::default()),
        Err(r) => Err(format!("The rules of the website (robots.txt) can't be read. {}", r.why)),
    }
}

fn path_of(url: &Url) -> String {
    url.query().map_or_else(|| url.path().to_owned(), |q| format!("{}?{q}", url.path()))
}

type Read = (Page, Vec<Url>);

async fn load(app: &App, url: &Url, site: &SiteSettings) -> std::result::Result<Option<Read>, Refused> {
    let answer = get(app, url, MAX_BODY).await?;
    let kind = answer.kind.split(';').next().unwrap_or("").trim().to_owned();
    let is_html = matches!(kind.as_str(), "text/html" | "application/xhtml+xml");
    if !is_html && kind != "text/plain" && kind != "text/markdown" { return Ok(None) }
    let (rows, fields) = (site.rows.clone(), site.fields.clone());
    // Taking a big page apart takes a while, so it runs off the async threads.
    let done = tokio::task::spawn_blocking(move || {
        let text = decode(&answer.body, &answer.kind, is_html);
        if !is_html { return Ok((Page { url: answer.url.to_string(), text, ..Default::default() }, vec![])) }
        let document = page::parse(&text)?;
        Ok((page::read(&document, &answer.url, &rows, &fields)?, page::links(&document, &answer.url)))
    });
    done.await.map_err(|_| "The page could not be read".to_owned()).and_then(|r| r).map(Some).map_err(|why| Refused { why, status: 0 })
}

/// Reads one page right away, for other programs and for setting up a table.
pub async fn one(app: &App, address: &str) -> std::result::Result<Page, String> {
    let url = Url::parse(address).map_err(|_| "The address is not valid")?;
    if !rules(app, &url).await?.allow(&path_of(&url)) { return Err("The website doesn't allow programs to read this page (robots.txt)".into()) }
    let site = SiteSettings { name: String::new(), url: address.to_owned(), whole: false, most_pages: 1, only: String::new(), skip: String::new(), every_hours: 0, rows: String::new(), fields: vec![] };
    load(app, &url, &site).await.map_err(|r| r.why)?.map(|r| r.0).ok_or_else(|| "This is not a web page or text".into())
}

/// The page itself, to find its repeated parts.
pub async fn html(app: &App, address: &str) -> std::result::Result<(String, Url), String> {
    let url = Url::parse(address).map_err(|_| "The address is not valid")?;
    if !rules(app, &url).await?.allow(&path_of(&url)) { return Err("The website doesn't allow programs to read this page (robots.txt)".into()) }
    let answer = get(app, &url, MAX_BODY).await.map_err(|r| r.why)?;
    Ok((decode(&answer.body, &answer.kind, true), answer.url))
}

/// The same page under the same name: without the part after # and the marks of advertising.
fn plain(mut url: Url) -> Url {
    url.set_fragment(None);
    let is_mark = |k: &str| k.starts_with("utm_") || matches!(k, "fbclid" | "gclid" | "msclkid" | "mc_cid" | "mc_eid");
    if url.query_pairs().any(|(k, _)| is_mark(&k)) {
        let rest: Vec<(String, String)> = url.query_pairs().filter(|(k, _)| !is_mark(k)).map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        url.set_query(None);
        if !rest.is_empty() { url.query_pairs_mut().extend_pairs(rest); }
    }
    url
}

fn host_of(url: &Url) -> (String, Option<u16>) {
    (url.host_str().unwrap_or("").trim_start_matches("www.").to_owned(), url.port_or_known_default().filter(|p| *p != 80 && *p != 443))
}

fn is_file(url: &Url) -> bool {
    const FILES: [&str; 28] = ["jpg", "jpeg", "png", "gif", "webp", "svg", "ico", "pdf", "zip", "gz", "rar", "7z", "mp3", "mp4", "mov", "avi", "webm", "css", "js", "json", "xml", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "exe"];
    url.path().rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(_, end)| FILES.contains(&end.to_lowercase().as_str()))
}

struct Line { waiting: VecDeque<Url>, seen: HashSet<String>, only: Vec<String>, skip: Vec<String> }

impl Line {
    fn wants(&self, url: &Url) -> bool {
        let text = url.as_str().to_lowercase();
        (self.only.is_empty() || self.only.iter().any(|o| text.contains(o))) && !self.skip.iter().any(|s| text.contains(s))
    }

    fn add(&mut self, home: &Url, urls: impl IntoIterator<Item = Url>) {
        for url in urls {
            let url = plain(url);
            if self.waiting.len() >= MOST_IN_LINE || host_of(&url) != host_of(home) || is_file(&url) || !self.wants(&url) { continue }
            if self.seen.insert(url.to_string()) { self.waiting.push_back(url); }
        }
    }
}

/// Follows the site's own list of pages, up to 5 files of it.
async fn listed(app: &App, home: &Url, rules: &Rules) -> Vec<Url> {
    let mut files: VecDeque<Url> = rules.sitemaps.iter().filter_map(|s| home.join(s).ok()).collect();
    if files.is_empty() { files.extend(home.join("/sitemap.xml").ok()); }
    let mut out = Vec::new();
    for _ in 0..5 {
        let Some(file) = files.pop_front() else { break };
        if host_of(&file) != host_of(home) { continue }
        let Ok(answer) = get(app, &file, 10_000_000).await else { continue };
        for url in addresses(&String::from_utf8_lossy(&answer.body)).iter().filter_map(|a| home.join(a).ok()) {
            if url.path().ends_with(".xml") { files.push_back(url); } else { out.push(url); }
        }
    }
    out
}

fn note(app: &App, id: u64, edit: impl FnOnce(&mut SiteState)) -> Result<()> {
    app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return Ok(()) }
        let mut state: SiteState = w.get(STATES, id)?.unwrap_or_default();
        edit(&mut state);
        w.put(STATES, id, &state)
    })
}

pub async fn run(app: App, claim: Claim, site: Site) {
    let id = site.id;
    // Set before waiting for a turn, so the page shows it at once.
    let started = note(&app, id, |s| { (s.is_running, s.done, s.waiting, s.started) = (true, 0, 0, now_ms()); });
    let Ok(_turn) = claim.turn().await else { return };
    let number = now_ms();
    let result = match started { Ok(()) => read_all(&app, &site, number).await, Err(e) => Err(e.message) };
    app.apps.webtext.stops.lock().unwrap().remove(&id);
    if let Err(e) = finish(&app, id, number, result) { eprintln!("a website could not be saved: {}", e.message); }
}

/// Swaps the new pages in. When nothing could be read, the old ones stay.
fn finish(app: &App, id: u64, number: u64, result: std::result::Result<Vec<(String, String)>, String>) -> Result<()> {
    app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return forget_pages(w, id, None) }
        let mut state: SiteState = w.get(STATES, id)?.unwrap_or_default();
        (state.is_running, state.waiting) = (false, 0);
        match result {
            Ok(problems) => { (state.current, state.pages, state.error, state.problems, state.finished) = (number, state.done, String::new(), problems, now_ms()); }
            Err(error) => state.error = error,
        }
        forget_pages(w, id, Some(state.current))?;
        w.put(STATES, id, &state)
    })
}

async fn read_all(app: &App, site: &Site, number: u64) -> std::result::Result<Vec<(String, String)>, String> {
    let settings = &site.settings;
    let start = plain(Url::parse(&settings.url).map_err(|_| "The address is not valid")?);
    let mut rules = rules(app, &start).await?;
    if !rules.allow(&path_of(&start)) { return Err("The website doesn't allow programs to read this page (robots.txt)".into()) }
    let words = |text: &str| text.lines().map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
    let mut line = Line { waiting: VecDeque::from([start.clone()]), seen: HashSet::from([start.to_string()]), only: words(&settings.only), skip: words(&settings.skip) };
    let mut home = start.clone();
    let mut kept = HashSet::new();
    let mut texts = HashSet::new();
    let (mut problems, mut saved, mut failures, mut size, mut is_start) = (Vec::new(), 0u32, 0, 0, true);
    while let Some(url) = line.waiting.pop_front() {
        if saved >= settings.most_pages || size > MAX_ALL || app.apps.webtext.stops.lock().unwrap().contains(&site.id) { break }
        if !is_start {
            if !rules.allow(&path_of(&url)) { continue }
            let pause = app.config.webtext.pause_ms.max(rules.delay_secs.unwrap_or(0) * 1000);
            tokio::time::sleep(Duration::from_millis(pause)).await;
        }
        match load(app, &url, settings).await {
            Ok(Some((page, links))) => {
                failures = 0;
                let there = plain(Url::parse(&page.url).unwrap_or_else(|_| url.clone()));
                if is_start && host_of(&there) != host_of(&home) {
                    // "example.com" may lead to another name. Then the rules of that one count.
                    rules = self::rules(app, &there).await?;
                    if !rules.allow(&path_of(&there)) { return Err("The website doesn't allow programs to read this page (robots.txt)".into()) }
                }
                if is_start { home = there.clone(); }
                let is_inside = host_of(&there) == host_of(&home);
                if is_inside && settings.whole { line.add(&home, links); }
                if is_start && settings.whole { let more = listed(app, &home, &rules).await; line.add(&home, more); }
                // The first page may only be the way to the wanted ones.
                if is_inside && (!settings.whole || line.wants(&there)) && kept.insert(there.to_string())
                    // "/" and "/index.html" are often the same page.
                    && (page.text.is_empty() || texts.insert(page.text.clone())) {
                    saved += 1;
                    size += page.text.len() + page.rows.iter().flatten().map(String::len).sum::<usize>();
                    let waiting = line.waiting.len() as u32;
                    save_page(app, site.id, number, saved, &page, waiting).map_err(|e| e.message)?;
                }
            }
            Ok(None) if is_start => return Err("This is not a web page or text".into()),
            Ok(None) => {}
            Err(r) if is_start => return Err(r.why),
            Err(r) => {
                failures += 1;
                if problems.len() < MOST_PROBLEMS { problems.push((url.to_string(), r.why)); }
                if failures == GIVE_UP { problems.push((home.to_string(), "Stopped early, because five pages in a row could not be read".into())); break }
            }
        }
        is_start = false;
    }
    if saved == 0 { return Err("No page was found that fits. Check the words for the addresses".into()) }
    Ok(problems)
}

fn save_page(app: &App, id: u64, number: u64, n: u32, page: &Page, waiting: u32) -> Result<()> {
    app.db.write(|w| {
        if w.get::<Site>(SITES, id)?.is_none() { return Err(AppError::not_found("Website")) }
        w.0.open_table(PAGES)?.insert((id, number, n), serde_json::to_vec(page)?.as_slice())?;
        let mut state: SiteState = w.get(STATES, id)?.unwrap_or_default();
        (state.done, state.waiting) = (n, waiting);
        w.put(STATES, id, &state)
    })
}

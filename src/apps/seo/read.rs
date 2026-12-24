//! Reads the pages of a website and notes what search engines and AI assistants see.

use super::*;
use crate::public_web::literal_is_private;
use crate::web::{decode, explain, read_body};
use crate::robots::{path_of, Rules};
use crate::website::{addresses, base, host_of, is_file, one_line, parse, plain, shown_text};
use reqwest::Url;
use scraper::{Html, Selector};
use std::collections::VecDeque;
use std::time::Instant;

/// What we call ourselves. Websites can address us by this name.
const NAME: &str = "website-audit";
const MAX_BODY: usize = 5 * 1024 * 1024;
const LIMIT: Duration = Duration::from_secs(30);
/// Links kept of each page, to find broken ones.
const MOST_LINKS: usize = 1000;
const GIVE_UP: usize = 5;
/// The programs of AI companies that read websites for answers or training.
pub const AI_READERS: [(&str, &str); 7] = [("GPTBot", "ChatGPT, for training"), ("OAI-SearchBot", "ChatGPT, for search"), ("ClaudeBot", "Claude, for training"), ("Claude-SearchBot", "Claude, for search"), ("PerplexityBot", "Perplexity"), ("Google-Extended", "Google Gemini"), ("CCBot", "Common Crawl, used by many")];

/// What was found on one page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Facts {
    pub url: String,
    /// 0 if there was no answer.
    pub status: u16,
    pub error: String,
    pub ms: u64,
    /// Clicks from the first page. Nothing if no page links to it.
    pub clicks: Option<u32>,
    pub is_page: bool,
    pub title: String,
    pub about: String,
    pub h1: u32,
    pub words: u32,
    /// Stands for the text, to find pages with the same one.
    pub text: String,
    /// Another page is named as the original.
    pub is_copy: bool,
    pub is_hidden: bool,
    pub has_phone_view: bool,
    pub has_data: bool,
    pub has_scripts: bool,
    pub pictures_without_words: u32,
    /// The first picture or script that comes without a secure connection.
    pub insecure: String,
    /// The pages of this website it links to.
    #[serde(skip)]
    pub links: Vec<String>,
}

/// What counts for the website as a whole.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Whole {
    pub has_rules: bool,
    pub has_list: bool,
    pub google_is_shut_out: bool,
    pub shut_out_ai: Vec<String>,
    /// A page that doesn't exist is answered as if it did.
    pub missing_looks_fine: bool,
    /// The address without https doesn't lead to the secure one.
    pub stays_insecure: bool,
    /// Not everything was read, because the website is larger than the limit.
    pub is_part: bool,
    /// Address -> where it leads to.
    pub moved: Vec<(String, String)>,
}

struct Answer { url: Url, status: u16, kind: String, robots: String, body: Vec<u8>, ms: u64 }

async fn get(app: &App, url: &Url) -> std::result::Result<Answer, String> {
    if !app.config.seo.allow_private_addresses && literal_is_private(url) { return Err("Private network addresses are not allowed".into()) }
    let began = Instant::now();
    let load = async {
        let mut response = app.apps.seo.http.get(url.clone()).header("user-agent", format!("{NAME}/{}", env!("CARGO_PKG_VERSION"))).send().await.map_err(|e| explain(&e))?;
        let ms = began.elapsed().as_millis() as u64;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let (kind, robots, status, url) = (header("content-type"), header("x-robots-tag"), response.status().as_u16(), response.url().clone());
        Ok(Answer { url, status, kind, robots, ms, body: read_body(&mut response, MAX_BODY).await? })
    };
    tokio::time::timeout(LIMIT, load).await.unwrap_or_else(|_| Err(format!("No answer within {} s", LIMIT.as_secs())))
}

fn is_html(kind: &str) -> bool {
    matches!(kind.split(';').next().unwrap_or("").trim(), "" | "text/html" | "application/xhtml+xml")
}

/// What the page itself says, with the pages it links to.
fn facts(html: &str, url: &Url, robots: &str) -> std::result::Result<Facts, String> {
    let document = parse(html)?;
    let all = |part: &str| Selector::parse(part).map(|s| document.select(&s).collect::<Vec<_>>()).unwrap_or_default();
    let first = |part: &str, name: &str| all(part).first().and_then(|e| e.attr(name)).map(one_line).unwrap_or_default();
    let base = base(&document, url);
    let text = one_line(&shown_text(document.root_element()));
    let words = text.split(' ').filter(|w| w.chars().any(char::is_alphanumeric)).count();
    // Chinese, Japanese and Thai are written without spaces.
    let letters = text.chars().filter(|c| ('\u{0e00}'..='\u{0e7f}').contains(c) || ('\u{3040}'..='\u{9fff}').contains(c)).count();
    let canonical = base.join(&first("link[rel=canonical]", "href")).ok().filter(|_| !first("link[rel=canonical]", "href").is_empty());
    let says_hidden = |t: &str| t.to_lowercase().split([',', ':', ' ']).any(|w| w == "noindex" || w == "none");
    let is_secure = url.scheme() == "https";
    let insecure = ["img[src]", "script[src]", "iframe[src]"].iter().flat_map(|p| all(p)).filter_map(|e| e.attr("src")).chain(all("link[rel=stylesheet]").into_iter().filter_map(|e| e.attr("href"))).find(|a| is_secure && a.trim().to_ascii_lowercase().starts_with("http://"));
    let mut seen = HashSet::new();
    let links = all("a[href]").into_iter().filter_map(|a| base.join(a.attr("href")?.trim()).ok()).filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| plain(u).to_string()).filter(|u| seen.insert(u.clone())).take(MOST_LINKS).collect();
    Ok(Facts {
        url: url.to_string(), is_page: true, title: title(&document), about: first("meta[name=description i]", "content"), h1: all("h1").len() as u32, words: (words + letters / 2) as u32,
        text: if text.is_empty() { String::new() } else { token_key(&text) }, is_copy: canonical.is_some_and(|c| plain(c) != plain(url.clone())),
        is_hidden: says_hidden(robots) || all("meta[name=robots i], meta[name=googlebot i]").iter().any(|m| says_hidden(m.attr("content").unwrap_or(""))),
        has_phone_view: !all("meta[name=viewport i]").is_empty(), has_data: !all("script[type='application/ld+json'], [itemscope]").is_empty(), has_scripts: !all("script").is_empty(),
        // An empty text says on purpose that the picture is only decoration.
        pictures_without_words: all("img:not([alt])").len() as u32, insecure: insecure.unwrap_or("").chars().take(300).collect(), links, ..Default::default()
    })
}

/// Drawings inside the page have titles of their own.
fn title(document: &Html) -> String {
    let Ok(part) = Selector::parse("head > title") else { return String::new() };
    document.select(&part).next().map(|t| one_line(&t.text().collect::<String>())).unwrap_or_default()
}

async fn load(app: &App, url: &Url) -> (Facts, Option<Url>) {
    let answer = match get(app, url).await { Ok(a) => a, Err(error) => return (Facts { url: url.to_string(), error, ..Default::default() }, None) };
    let (status, ms, there) = (answer.status, answer.ms, answer.url.clone());
    let plain_facts = Facts { url: there.to_string(), status, ms, ..Default::default() };
    if !(200..300).contains(&status) || !is_html(&answer.kind) { return (plain_facts, Some(there)) }
    let done = tokio::task::spawn_blocking(move || facts(&decode(&answer.body, &answer.kind, true), &answer.url, &answer.robots)).await;
    match done { Ok(Ok(found)) => (Facts { status, ms, ..found }, Some(there)), Ok(Err(error)) => (Facts { error, ..plain_facts }, Some(there)), Err(_) => (Facts { error: "The page could not be read".into(), ..plain_facts }, Some(there)) }
}

/// The pages in the website's own list, up to 5 files of it.
async fn listed(app: &App, home: &Url, rules: &Rules) -> (bool, Vec<Url>) {
    let mut files: VecDeque<Url> = rules.sitemaps.iter().filter_map(|s| home.join(s).ok()).collect();
    if files.is_empty() { files.extend(home.join("/sitemap.xml").ok()); }
    let (mut out, mut has_list) = (Vec::new(), false);
    for _ in 0..5 {
        let Some(file) = files.pop_front() else { break };
        if host_of(&file) != host_of(home) { continue }
        let Ok(answer) = get(app, &file).await else { continue };
        if answer.status != 200 { continue }
        for url in addresses(&String::from_utf8_lossy(&answer.body)).iter().filter_map(|a| home.join(a).ok()) {
            has_list = true;
            if url.path().ends_with(".xml") { files.push_back(url); } else { out.push(url); }
        }
    }
    (has_list, out)
}

async fn whole(app: &App, home: &Url) -> std::result::Result<(Whole, Rules), String> {
    let address = home.join("/robots.txt").map_err(|e| e.to_string())?;
    let answer = get(app, &address).await.map_err(|e| format!("The rules of the website (robots.txt) can't be read. {e}"))?;
    if answer.status == 429 || answer.status >= 500 { return Err(format!("The rules of the website (robots.txt) can't be read. The website answered {}", answer.status)) }
    // Some websites show their normal page for everything.
    let has_rules = answer.status == 200 && !(is_html(&answer.kind) && !answer.kind.is_empty());
    let text = if has_rules { String::from_utf8_lossy(&answer.body).into_owned() } else { String::new() };
    let shut_out = |name: &str| !Rules::parse(&text, name).allow(&path_of(home));
    let mut whole = Whole { has_rules, google_is_shut_out: shut_out("Googlebot"), shut_out_ai: AI_READERS.iter().filter(|r| shut_out(r.0)).map(|r| r.0.to_owned()).collect(), ..Default::default() };
    if let Ok(nowhere) = home.join("/this-page-does-not-exist-7d1f0a") { whole.missing_looks_fine = get(app, &nowhere).await.is_ok_and(|a| a.status == 200); }
    if home.scheme() == "https" {
        let mut open = home.clone();
        if open.set_scheme("http").is_ok() { whole.stays_insecure = get(app, &open).await.is_ok_and(|a| a.url.scheme() == "http" && a.status < 400); }
    }
    Ok((whole, Rules::parse(&text, NAME)))
}

/// Everything about a website. `heard` is told after each page how many are done and waiting.
pub async fn read_all(app: &App, settings: &SiteSettings, heard: impl Fn(u32, u32) -> bool) -> std::result::Result<(Whole, Vec<Facts>), String> {
    let start = plain(Url::parse(&settings.url).map_err(|_| "The address is not valid")?);
    // "example.com" may lead to "www.example.com", and then that one counts.
    let first = get(app, &start).await?;
    if first.status >= 400 { return Err(format!("The first page of the website answered {}", first.status)) }
    let home = plain(first.url);
    let (mut whole, rules) = whole(app, &home).await?;
    if !rules.allow(&path_of(&home)) { return Err("The website doesn't allow programs to read it (robots.txt). Its owner can allow \"website-audit\" there".into()) }
    let pause = Duration::from_millis(app.config.seo.pause_ms.max(rules.delay_secs.unwrap_or(0) * 1000));
    let mut seen: HashSet<String> = [home.to_string()].into();
    let mut waiting: VecDeque<(Url, Option<u32>)> = [(home.clone(), Some(0))].into();
    let (list_found, listed) = listed(app, &home, &rules).await;
    whole.has_list = list_found;
    let mut listed: VecDeque<Url> = listed.into_iter().map(plain).collect();
    let mut pages: Vec<Facts> = Vec::new();
    let mut places: HashSet<String> = HashSet::new();
    let mut failures = 0;
    loop {
        // Pages that links lead to come first, so the clicks are counted right.
        let Some((url, clicks)) = waiting.pop_front().or_else(|| {
            loop { let url = listed.pop_front()?; if host_of(&url) == host_of(&home) && !is_file(&url) && seen.insert(url.to_string()) { return Some((url, None)) } }
        }) else { break };
        if pages.len() as u32 >= settings.most_pages { whole.is_part = true; break }
        if !rules.allow(&path_of(&url)) { continue }
        if !pages.is_empty() { tokio::time::sleep(pause).await; }
        let (mut page, there) = load(app, &url).await;
        page.clicks = clicks;
        failures = if page.status == 0 { failures + 1 } else { 0 };
        if let Some(there) = there.map(plain) {
            // "/shop" that leads to "/shop/" is no detour worth fixing by hand.
            let differs = there.as_str().trim_end_matches('/') != url.as_str().trim_end_matches('/');
            if differs { whole.moved.push((url.to_string(), there.to_string())); }
            if host_of(&there) != host_of(&home) { continue }
            seen.insert(there.to_string());
            if !places.insert(there.to_string()) { continue }
        }
        page.links.retain(|l| Url::parse(l).is_ok_and(|u| host_of(&u) == host_of(&home)));
        for link in &page.links {
            let Ok(url) = Url::parse(link) else { continue };
            if !is_file(&url) && seen.insert(link.clone()) { waiting.push_back((url, clicks.map(|c| c + 1))); }
        }
        // The one that was asked for is what other pages link to.
        if page.status == 0 || page.status >= 400 { page.url = url.to_string(); }
        pages.push(page);
        if !heard(pages.len() as u32, waiting.len() as u32) { return Err("It was stopped".into()) }
        if failures == GIVE_UP { return Err("Five pages in a row didn't answer, so the check was stopped".into()) }
    }
    Ok((whole, pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(html: &str) -> Facts {
        facts(html, &Url::parse("https://a.example/shop").unwrap(), "").unwrap()
    }

    #[test]
    fn words_are_counted_without_scripts() {
        assert_eq!(read("<p>One two – three</p><script>four five</script>").words, 3);
    }

    #[test]
    fn titles_of_drawings_do_not_count() {
        assert_eq!(read("<body><svg><title>Logo</title></svg></body>").title, "");
    }

    #[test]
    fn hidden_pages_are_noticed() {
        assert!(read("<meta name='ROBOTS' content='NoIndex, follow'>").is_hidden);
    }

    #[test]
    fn an_empty_text_for_a_picture_is_fine() {
        assert_eq!(read("<img src=a><img src=b alt=''>").pictures_without_words, 1);
    }

    #[test]
    fn a_page_that_names_itself_is_no_copy() {
        assert!(!read("<link rel=canonical href='/shop'>").is_copy);
        assert!(read("<link rel=canonical href='/other'>").is_copy);
    }

    #[test]
    fn insecure_parts_are_found() {
        assert_eq!(read("<img alt='' src='http://b.example/x.png'>").insecure, "http://b.example/x.png");
    }
}

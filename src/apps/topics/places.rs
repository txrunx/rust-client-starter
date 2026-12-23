//! Searches places on the internet that let programs do so without an account.

use super::*;
use crate::date::Date;
use crate::feed::plain;
use crate::public_web::literal_is_private;
use crate::web::{explain, read_body};
use tokio::time::Instant;

const MAX_BODY: usize = 5_000_000;
/// Lemmy needs a while for a search.
const LIMIT: Duration = Duration::from_secs(45);
const MAX_TEXT: usize = 1500;

pub struct Kind {
    pub word: &'static str, pub name: &'static str, pub about: &'static str,
    /// Milliseconds between two requests, so that nobody is bothered.
    gap: u64,
}

const fn kind(word: &'static str, name: &'static str, gap: u64, about: &'static str) -> Kind { Kind { word, name, about, gap } }

pub const KINDS: [Kind; 8] = [
    kind("bluesky", "Bluesky", 1500, "Posts of the social network"),
    kind("mastodon", "Mastodon", 1500, "Posts that have your words as a hashtag"),
    kind("lemmy", "Lemmy", 3000, "Discussions, similar to Reddit"),
    kind("stack", "Stack Exchange", 2500, "Questions about trades, hobbies and technology"),
    kind("hackernews", "Hacker News", 1500, "Founders and developers"),
    kind("github", "GitHub", 7000, "Questions and problems about software"),
    kind("youtube", "YouTube", 1000, "New videos. Needs a free key from Google"),
    kind("feeds", "Feeds", 500, "News, blogs, podcasts and YouTube channels you choose"),
];

pub fn name_of(word: &str) -> &'static str { KINDS.iter().find(|k| k.word == word).map_or("Other", |k| k.name) }

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub place: String,
    pub url: String,
    pub title: String,
    pub text: String,
    pub author: String,
    pub at: u64,
    pub score: i64,
    pub answers: i64,
}

/// When each place may be asked again.
#[derive(Default)]
pub struct Turns(HashMap<&'static str, tokio::sync::Mutex<Option<Instant>>>);

impl Turns {
    pub fn new() -> Self { Self(KINDS.iter().map(|k| (k.word, Default::default())).collect()) }

    /// Waits until this place may be asked.
    async fn wait(&self, word: &str) {
        let (Some(turn), Some(kind)) = (self.0.get(word), KINDS.iter().find(|k| k.word == word)) else { return };
        let mut next = turn.lock().await;
        if let Some(at) = *next { tokio::time::sleep_until(at).await; }
        *next = Some(Instant::now() + Duration::from_millis(kind.gap));
    }

    async fn rest(&self, word: &str, seconds: u64) {
        let Some(turn) = self.0.get(word) else { return };
        let mut next = turn.lock().await;
        *next = Some(Instant::now() + Duration::from_secs(seconds.min(120)));
    }
}

/// In tests, all places are played by one server.
fn address(app: &App, real: &str) -> String {
    #[cfg(test)]
    if !app.config.topics.pretend.is_empty() { return real.replacen("https://", &format!("{}/", app.config.topics.pretend), 1) }
    let _ = app;
    real.to_owned()
}

pub struct Answer { pub url: url::Url, pub kind: String, pub body: Vec<u8> }

/// Asks one address. The errors are for people.
pub async fn get(app: &App, place: &str, url: &str, query: &[(&str, &str)], headers: &[(&'static str, &str)]) -> std::result::Result<Answer, String> {
    let mut url = url::Url::parse(&address(app, url)).map_err(|_| "The address is not valid")?;
    if !query.is_empty() { url.query_pairs_mut().extend_pairs(query); }
    if !app.config.topics.allow_private_addresses && literal_is_private(&url) { return Err("Private network addresses are not allowed".into()) }
    #[cfg(test)]
    let is_pretend = !app.config.topics.pretend.is_empty();
    #[cfg(not(test))]
    let is_pretend = false;
    if !is_pretend { app.apps.topics.turns.wait(place).await; }
    let load = async {
        let mut request = app.apps.topics.http.get(url).header("user-agent", format!("topic-watch/{}", env!("CARGO_PKG_VERSION")));
        for (name, value) in headers { request = request.header(*name, *value); }
        let mut response = request.send().await.map_err(|e| explain(&e))?;
        let status = response.status().as_u16();
        let kind = response.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        let wanted = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        match status {
            200..=299 => Ok(Answer { url: response.url().clone(), kind, body: read_body(&mut response, MAX_BODY).await? }),
            429 | 503 => { if !is_pretend { app.apps.topics.turns.rest(place, wanted.unwrap_or(60)).await; } Err("It asks for a break. The next round tries again".into()) }
            401 | 403 => Err("It doesn't let this server in".into()),
            404 => Err("There is nothing at this address".into()),
            _ => Err(format!("It answered {status}")),
        }
    };
    tokio::time::timeout(LIMIT, load).await.unwrap_or_else(|_| Err(format!("No answer within {} s", LIMIT.as_secs())))
}

pub async fn json(app: &App, place: &str, url: &str, query: &[(&str, &str)], headers: &[(&'static str, &str)]) -> std::result::Result<Value, String> {
    let answer = get(app, place, url, query, headers).await?;
    serde_json::from_slice(&answer.body).map_err(|_| "Its answer can't be used".into())
}

// ---- Times ----

/// Milliseconds of "2026-12-23T16:35:06.000Z" or "Wed, 23 Dec 2026 16:35:06 +0100".
pub fn when(text: &str) -> Option<u64> {
    let text = text.trim();
    let day_ms = |date: Date| u64::try_from(date.days_after(Date::parse("1970-01-01")?)).ok().map(|d| d * DAY);
    let clock = |text: &str| -> Option<u64> {
        let mut parts = text.split(':').map(|p| p.split('.').next().unwrap_or("").parse::<u64>().ok());
        let (h, m, s) = (parts.next()??, parts.next()??, parts.next().flatten().unwrap_or(0));
        (h < 24 && m < 60 && s < 61).then_some((h * 3600 + m * 60 + s) * 1000)
    };
    let zone = |text: &str| -> i64 {
        let digits: Vec<i64> = text.chars().filter_map(|c| c.to_digit(10)).map(i64::from).collect();
        let minutes = if let [a, b, c, d] = digits[..] { (a * 10 + b) * 60 + c * 10 + d } else { 0 };
        let named = match text { "EST" | "CDT" => -300, "EDT" => -240, "CST" | "MDT" => -360, "PST" => -480, "PDT" | "MST" => -420, _ => 0 };
        if text.starts_with('-') { -minutes } else if minutes > 0 { minutes } else { named }
    };
    let (day, time, zone) = if let Some((date, rest)) = text.split_once('T').filter(|(d, _)| d.len() == 10) {
        let at = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
        (day_ms(Date::parse(date)?)?, clock(&rest[..at])?, zone(&rest[at..]))
    } else if let Some(date) = Date::parse(text) {
        (day_ms(date)?, 0, 0)
    } else {
        let text = text.split_once(',').map_or(text, |t| t.1);
        let parts: Vec<&str> = text.split_whitespace().collect();
        let [day, month, year, time, rest @ ..] = &parts[..] else { return None };
        let month = crate::date::MONTHS.iter().position(|m| month.starts_with(m))? + 1;
        (day_ms(Date::parse(&format!("{year}-{month:02}-{day:0>2}"))?)?, clock(time)?, zone(rest.first().unwrap_or(&"")))
    };
    u64::try_from((day + time) as i64 - zone * 60_000).ok()
}

/// "2026-12-23T16:35:06Z"
pub fn stamp(ms: u64) -> String {
    let days = Date::parse("1970-01-01").unwrap().plus_days((ms / DAY) as u32);
    let s = ms % DAY / 1000;
    format!("{}T{:02}:{:02}:{:02}Z", days.iso(), s / 3600, s / 60 % 60, s % 60)
}

// ---- Words ----

/// Letters around the first word where the others must be. Far apart, they rarely belong together.
const NEAR: usize = 100;

/// Whether every word begins a word of the text, all near each other: "bike" is also in "bikes".
pub fn has_words(text: &str, words: &str) -> bool {
    let text = text.to_lowercase();
    // Without spaces between words, like in Japanese, a word can begin anywhere.
    let begins = |at: usize, word: &str| !word.is_ascii() || !text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let places: Vec<Vec<usize>> = words.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| { let w = w.to_lowercase(); text.match_indices(&w).map(|m| m.0).filter(|at| begins(*at, &w)).collect() }).collect();
    let Some((first, others)) = places.split_first() else { return false };
    first.iter().any(|at| others.iter().all(|o| o.iter().any(|b| b.abs_diff(*at) <= NEAR)))
}

fn short(text: &str, most: usize) -> String {
    if text.chars().count() <= most { return text.to_owned() }
    format!("{}…", text.chars().take(most).collect::<String>().trim_end())
}

fn text(v: &Value) -> String { v.as_str().unwrap_or("").trim().to_owned() }
fn list(v: &Value) -> impl Iterator<Item = &Value> { v.as_array().into_iter().flatten() }

// ---- Places ----

type All = std::result::Result<Vec<Found>, String>;

async fn hackernews(app: &App, words: &str, since: u64) -> All {
    let after = format!("created_at_i>{}", since / 1000);
    let answer = json(app, "hackernews", "https://hn.algolia.com/api/v1/search_by_date", &[("query", words), ("tags", "(story,comment)"), ("hitsPerPage", "50"), ("numericFilters", &after)], &[]).await?;
    Ok(list(&answer["hits"]).map(|h| Found {
        url: format!("https://news.ycombinator.com/item?id={}", h["objectID"].as_str().unwrap_or("")),
        title: plain(h["title"].as_str().or(h["story_title"].as_str()).unwrap_or("")), text: plain(h["comment_text"].as_str().or(h["story_text"].as_str()).unwrap_or("")),
        author: text(&h["author"]), at: h["created_at_i"].as_u64().unwrap_or(0) * 1000, score: h["points"].as_i64().unwrap_or(0), answers: h["num_comments"].as_i64().unwrap_or(0), ..Default::default()
    }).collect())
}

async fn stack(app: &App, site: &str, words: &str, since: u64) -> All {
    let after = (since / 1000).to_string();
    let answer = json(app, "stack", "https://api.stackexchange.com/2.3/search/advanced", &[("q", words), ("site", site), ("order", "desc"), ("sort", "creation"), ("filter", "withbody"), ("pagesize", "50"), ("fromdate", &after)], &[]).await?;
    if let Some(seconds) = answer["backoff"].as_u64() { app.apps.topics.turns.rest("stack", seconds).await; }
    Ok(list(&answer["items"]).map(|q| Found {
        url: text(&q["link"]), title: plain(&text(&q["title"])), text: plain(&text(&q["body"])), author: plain(&text(&q["owner"]["display_name"])),
        at: q["creation_date"].as_u64().unwrap_or(0) * 1000, score: q["score"].as_i64().unwrap_or(0), answers: q["answer_count"].as_i64().unwrap_or(0), ..Default::default()
    }).collect())
}

async fn github(app: &App, words: &str, since: u64) -> All {
    let query = format!("{words} is:issue created:>={}", &stamp(since)[..10]);
    let answer = json(app, "github", "https://api.github.com/search/issues", &[("q", &query), ("sort", "created"), ("order", "desc"), ("per_page", "50")], &[("accept", "application/vnd.github+json")]).await?;
    // Programs write a lot there, and nobody waits for an answer.
    Ok(list(&answer["items"]).filter(|i| i["user"]["type"] != "Bot").map(|i| Found {
        url: text(&i["html_url"]), title: text(&i["title"]), text: text(&i["body"]), author: text(&i["user"]["login"]), at: when(&text(&i["created_at"])).unwrap_or(0),
        score: i["reactions"]["total_count"].as_i64().unwrap_or(0), answers: i["comments"].as_i64().unwrap_or(0), ..Default::default()
    }).collect())
}

async fn bluesky(app: &App, words: &str, since: u64) -> All {
    let after = stamp(since);
    let answer = json(app, "bluesky", "https://api.bsky.app/xrpc/app.bsky.feed.searchPosts", &[("q", words), ("sort", "latest"), ("limit", "50"), ("since", &after)], &[]).await?;
    Ok(list(&answer["posts"]).filter_map(|p| Some(Found {
        url: format!("https://bsky.app/profile/{}/post/{}", p["author"]["handle"].as_str()?, p["uri"].as_str()?.rsplit('/').next()?),
        text: text(&p["record"]["text"]), author: text(&p["author"]["handle"]), at: when(&text(&p["record"]["createdAt"]))?,
        score: p["likeCount"].as_i64().unwrap_or(0), answers: p["replyCount"].as_i64().unwrap_or(0), ..Default::default()
    })).collect())
}

async fn mastodon(app: &App, words: &str) -> All {
    let tag: String = words.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    let answer = json(app, "mastodon", &format!("{}/api/v1/timelines/tag/{tag}", app.config.topics.mastodon), &[("limit", "40")], &[]).await?;
    Ok(list(&answer).filter_map(|p| Some(Found {
        url: text(&p["url"]), text: plain(p["content"].as_str()?), author: text(&p["account"]["acct"]), at: when(&text(&p["created_at"]))?,
        score: p["favourites_count"].as_i64().unwrap_or(0), answers: p["replies_count"].as_i64().unwrap_or(0), ..Default::default()
    })).collect())
}

async fn lemmy(app: &App, words: &str) -> All {
    let answer = json(app, "lemmy", &format!("{}/api/v3/search", app.config.topics.lemmy), &[("q", words), ("type_", "Posts"), ("sort", "New"), ("limit", "40")], &[]).await?;
    Ok(list(&answer["posts"]).filter_map(|p| Some(Found {
        url: text(&p["post"]["ap_id"]), title: text(&p["post"]["name"]), text: text(&p["post"]["body"]), author: text(&p["creator"]["name"]), at: when(p["post"]["published"].as_str()?)?,
        score: p["counts"]["score"].as_i64().unwrap_or(0), answers: p["counts"]["comments"].as_i64().unwrap_or(0), ..Default::default()
    })).collect())
}

async fn youtube(app: &App, words: &str, since: u64) -> All {
    let Some(key) = std::env::var("YOUTUBE_KEY").ok().filter(|k| !k.trim().is_empty()) else { return Err("Set YOUTUBE_KEY on the server first".into()) };
    let after = stamp(since);
    let answer = json(app, "youtube", "https://www.googleapis.com/youtube/v3/search", &[("part", "snippet"), ("type", "video"), ("order", "date"), ("maxResults", "50"), ("q", words), ("publishedAfter", &after)], &[("x-goog-api-key", key.trim())]).await?;
    Ok(list(&answer["items"]).filter_map(|v| Some(Found {
        url: format!("https://www.youtube.com/watch?v={}", v["id"]["videoId"].as_str()?), title: plain(&text(&v["snippet"]["title"])), text: plain(&text(&v["snippet"]["description"])),
        author: plain(&text(&v["snippet"]["channelTitle"])), at: when(&text(&v["snippet"]["publishedAt"]))?, ..Default::default()
    })).collect())
}

/// A channel of YouTube has a feed too, at another address.
fn feed_address(address: &str) -> String {
    match address.split_once("youtube.com/channel/") { Some((_, id)) => format!("https://www.youtube.com/feeds/videos.xml?channel_id={}", id.split(['/', '?']).next().unwrap_or("")), None => address.to_owned() }
}

async fn feed(app: &App, address: &str) -> All {
    let answer = get(app, "feeds", &feed_address(address), &[], &[]).await?;
    let host = url::Url::parse(address).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned())).unwrap_or_default();
    let items = crate::feed::read(&crate::web::decode(&answer.body, &answer.kind, false))?;
    Ok(items.into_iter().filter(|i| i.link.starts_with("http")).map(|i| Found { url: i.link, title: i.title, text: i.text, author: host.clone(), at: when(&i.date).unwrap_or_else(now_ms), ..Default::default() }).collect())
}

pub struct Wish<'a> { pub words: Vec<String>, pub without: Vec<String>, pub stack: Vec<String>, pub feeds: Vec<String>, pub since: u64, pub place: &'a str }

/// Everything one place has for these words, the newest first, and what went wrong.
pub async fn search(app: &App, wish: &Wish<'_>) -> (Vec<Found>, Option<String>) {
    let (mut found, mut problem) = (Vec::new(), None);
    let mut take = |all: All, words: Option<&str>| match all {
        Ok(all) => found.extend(all.into_iter().filter(|f| words.is_none_or(|w| has_words(&format!("{} {}", f.title, f.text), w)))),
        Err(e) => problem = Some(e),
    };
    if wish.place == "feeds" {
        for feed_url in &wish.feeds {
            let all = feed(app, feed_url).await.map_err(|e| format!("{feed_url}: {e}"));
            take(all.map(|a| a.into_iter().filter(|f| wish.words.iter().any(|w| has_words(&format!("{} {}", f.title, f.text), w))).collect()), None);
        }
    }
    for words in &wish.words {
        match wish.place {
            "hackernews" => take(hackernews(app, words, wish.since).await, Some(words)),
            // These sites search well, and their topic is already narrow.
            "stack" => for site in &wish.stack { take(stack(app, site, words, wish.since).await.map_err(|e| format!("{site}: {e}")), None); },
            "github" => take(github(app, words, wish.since).await, Some(words)),
            "bluesky" => take(bluesky(app, words, wish.since).await, Some(words)),
            // The hashtag already fits.
            "mastodon" => take(mastodon(app, words).await, None),
            "lemmy" => take(lemmy(app, words).await, Some(words)),
            "youtube" => take(youtube(app, words, wish.since).await, Some(words)),
            _ => {}
        }
    }
    let mut seen = HashSet::new();
    let now = now_ms();
    found.retain(|f| {
        let all = format!("{} {}", f.title, f.text);
        f.url.starts_with("http") && f.at >= wish.since && !wish.without.iter().any(|w| has_words(&all, w)) && seen.insert(f.url.clone())
    });
    for f in &mut found { (f.at, f.place, f.title, f.text, f.author) = (f.at.min(now), wish.place.to_owned(), short(&f.title, 300), short(&f.text, MAX_TEXT), short(&f.author, 80)); }
    found.sort_by_key(|f| std::cmp::Reverse(f.at));
    (found, problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_the_web_are_read() {
        assert_eq!(when("2026-12-23T16:35:06.123Z"), Some(1_798_043_706_000));
    }

    #[test]
    fn times_of_feeds_follow_their_zone() {
        assert_eq!(when("Wed, 23 Dec 2026 17:35:06 +0100"), when("2026-12-23T16:35:06Z"));
    }

    #[test]
    fn a_time_without_sense_is_nothing() {
        assert_eq!(when("yesterday"), None);
    }

    #[test]
    fn stamps_can_be_read_again() {
        assert_eq!(when(&stamp(1_798_043_706_000)), Some(1_798_043_706_000));
    }

    #[test]
    fn words_may_be_longer_and_in_another_order() {
        assert!(has_words("Leeds has many bikes, repaired well", "bike repair leeds"));
    }

    #[test]
    fn words_do_not_begin_inside_others() {
        assert!(!has_words("A motorbike", "bike"));
    }

    #[test]
    fn words_far_apart_do_not_count() {
        assert!(!has_words(&format!("My bike. {} Repair the roof.", "Long story. ".repeat(20)), "bike repair"));
    }

    #[test]
    fn channels_become_feeds() {
        assert_eq!(feed_address("https://www.youtube.com/channel/UCx/videos"), "https://www.youtube.com/feeds/videos.xml?channel_id=UCx");
    }
}

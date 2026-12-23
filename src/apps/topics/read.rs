//! Reads one address as clean text: a discussion with its answers, or any web page.

use super::places::{get, json};
use super::*;
use crate::web::decode;
use crate::website::{one_line, parse, path_of, Rules};

/// More than an assistant can use at once.
const MOST_TEXT: usize = 60_000;
const DEEPEST: usize = 8;

#[derive(Debug, Default, Serialize)]
pub struct Read { pub url: String, pub title: String, pub text: String }

type Done = std::result::Result<Read, String>;

fn clean(html: &str) -> String {
    let Ok(base) = url::Url::parse("https://example.com/") else { return String::new() };
    parse(html).map(|d| crate::markdown::markdown(&d, &base).trim().to_owned()).unwrap_or_default()
}

fn s(v: &Value) -> &str { v.as_str().unwrap_or("") }

fn say(out: &mut String, depth: usize, who: &str, text: &str) {
    if text.is_empty() || out.len() > MOST_TEXT { return }
    let gap = "  ".repeat(depth);
    *out += &format!("{gap}- {who}: {}\n", text.replace('\n', &format!("\n{gap}  ")));
}

async fn hackernews(app: &App, id: &str) -> Done {
    fn walk(item: &Value, depth: usize, out: &mut String) {
        for child in item["children"].as_array().into_iter().flatten() {
            say(out, depth, s(&child["author"]), &clean(s(&child["text"])));
            if depth < DEEPEST { walk(child, depth + 1, out); }
        }
    }
    let item = json(app, "hackernews", &format!("https://hn.algolia.com/api/v1/items/{id}"), &[], &[]).await?;
    let mut text = format!("{}\n{}\n\nAnswers:\n", s(&item["url"]), clean(s(&item["text"])));
    walk(&item, 0, &mut text);
    Ok(Read { title: s(&item["title"]).into(), text, ..Default::default() })
}

async fn stack(app: &App, site: &str, id: &str) -> Done {
    let start = format!("https://api.stackexchange.com/2.3/questions/{id}");
    let query = [("site", site), ("filter", "withbody")];
    let question = json(app, "stack", &start, &query, &[]).await?["items"][0].take();
    if question.is_null() { return Err("This question doesn't exist".into()) }
    let answers = json(app, "stack", &format!("{start}/answers"), &[query[0], query[1], ("order", "desc"), ("sort", "votes")], &[]).await?;
    let mut text = clean(s(&question["body"]));
    for a in answers["items"].as_array().into_iter().flatten() {
        text += &format!("\n\n## Answer with {} votes{}\n\n{}", a["score"], if a["is_accepted"] == true { ", accepted" } else { "" }, clean(s(&a["body"])));
    }
    Ok(Read { title: crate::feed::plain(s(&question["title"])), text, ..Default::default() })
}

const GITHUB: (&str, &str) = ("accept", "application/vnd.github+json");

async fn github_issue(app: &App, repo: &str, number: &str) -> Done {
    let start = format!("https://api.github.com/repos/{repo}/issues/{number}");
    let issue = json(app, "github", &start, &[], &[GITHUB]).await?;
    let mut text = format!("{} by {}\n\n{}\n\nAnswers:\n", s(&issue["state"]), s(&issue["user"]["login"]), s(&issue["body"]));
    if issue["comments"].as_u64() > Some(0) {
        let comments = json(app, "github", &format!("{start}/comments"), &[("per_page", "100")], &[GITHUB]).await?;
        for c in comments.as_array().into_iter().flatten() { say(&mut text, 0, s(&c["user"]["login"]), s(&c["body"])); }
    }
    Ok(Read { title: s(&issue["title"]).into(), text, ..Default::default() })
}

async fn github_repo(app: &App, repo: &str) -> Done {
    let about = json(app, "github", &format!("https://api.github.com/repos/{repo}"), &[], &[GITHUB]).await?;
    // Not every project has one.
    let readme = get(app, "github", &format!("https://api.github.com/repos/{repo}/readme"), &[], &[("accept", "application/vnd.github.raw+json")]).await.map(|a| String::from_utf8_lossy(&a.body).into_owned()).unwrap_or_default();
    let text = format!("{}\n\n{} stars, language {}, licence {}, last change {}\n\n{readme}", s(&about["description"]), about["stargazers_count"], about["language"].as_str().unwrap_or("unknown"), about["license"]["name"].as_str().unwrap_or("not stated"), s(&about["pushed_at"]));
    Ok(Read { title: repo.into(), text, ..Default::default() })
}

async fn bluesky(app: &App, who: &str, id: &str) -> Done {
    fn walk(post: &Value, depth: usize, out: &mut String) {
        for reply in post["replies"].as_array().into_iter().flatten() {
            say(out, depth, s(&reply["post"]["author"]["handle"]), s(&reply["post"]["record"]["text"]));
            if depth < DEEPEST { walk(reply, depth + 1, out); }
        }
    }
    let answer = json(app, "bluesky", "https://api.bsky.app/xrpc/app.bsky.feed.getPostThread", &[("uri", &format!("at://{who}/app.bsky.feed.post/{id}")), ("depth", "8"), ("parentHeight", "0")], &[]).await?;
    let post = &answer["thread"];
    let mut text = format!("{}\n\nAnswers:\n", s(&post["post"]["record"]["text"]));
    walk(post, 0, &mut text);
    Ok(Read { title: format!("Post by {who}"), text, ..Default::default() })
}

/// Follows the rules of the website (robots.txt).
async fn page(app: &App, url: &url::Url) -> Done {
    let rules = match url.join("/robots.txt") {
        Ok(at) => match get(app, "", at.as_str(), &[], &[]).await {
            Ok(answer) => Rules::parse(&String::from_utf8_lossy(&answer.body), "topic-watch"),
            Err(e) if e.contains("break") || e.contains("connect") || e.contains("Private") || e.starts_with("No answer") || e.starts_with("It answered 5") => return Err(e),
            Err(_) => Rules::default(),
        },
        Err(_) => Rules::default(),
    };
    if !rules.allow(&path_of(url)) { return Err("The website doesn't allow programs to read this page (robots.txt)".into()) }
    let answer = get(app, "", url.as_str(), &[], &[]).await?;
    let kind = answer.kind.split(';').next().unwrap_or("").trim().to_owned();
    let is_html = matches!(kind.as_str(), "" | "text/html" | "application/xhtml+xml");
    if !is_html && !kind.starts_with("text/") && kind != "application/json" { return Err("This is not a web page or text".into()) }
    let done = tokio::task::spawn_blocking(move || {
        let text = decode(&answer.body, &answer.kind, is_html);
        if !is_html { return Ok(Read { text, ..Default::default() }) }
        let document = parse(&text)?;
        let title = scraper::Selector::parse("title").ok().and_then(|t| document.select(&t).next().map(|t| one_line(&t.text().collect::<String>()))).unwrap_or_default();
        Ok(Read { title, text: crate::markdown::markdown(&document, &crate::website::base(&document, &answer.url)), ..Default::default() })
    });
    done.await.map_err(|_| "The page could not be read".to_owned())?
}

pub async fn read(app: &App, address: &str) -> Done {
    let url = url::Url::parse(address.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https")).ok_or("Enter an address like https://example.com/page")?;
    let host = url.host_str().unwrap_or("").trim_start_matches("www.").to_owned();
    let path: Vec<&str> = url.path_segments().into_iter().flatten().filter(|p| !p.is_empty()).collect();
    let is_number = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    // Those of its own have short names, the others are called by their address.
    let is_stack = host.ends_with(".stackexchange.com") || matches!(host.as_str(), "stackoverflow.com" | "superuser.com" | "serverfault.com" | "askubuntu.com");
    let done = match (host.as_str(), &path[..]) {
        ("news.ycombinator.com", ["item"]) => match url.query_pairs().find(|q| q.0 == "id").filter(|q| is_number(&q.1)) { Some((_, id)) => hackernews(app, &id).await, None => page(app, &url).await },
        (_, ["questions" | "q", id, ..]) if is_stack && is_number(id) => stack(app, host.trim_end_matches(".com").trim_end_matches(".stackexchange"), id).await,
        ("github.com", [owner, repo, "issues" | "pull", number]) if is_number(number) => github_issue(app, &format!("{owner}/{repo}"), number).await,
        ("github.com", [owner, repo]) => github_repo(app, &format!("{owner}/{repo}")).await,
        ("bsky.app", ["profile", who, "post", id]) => bluesky(app, who, id).await,
        _ => page(app, &url).await,
    }?;
    let text = done.text.trim();
    let cut = text.char_indices().nth(MOST_TEXT).map(|c| c.0);
    let text = cut.map_or_else(|| text.to_owned(), |at| format!("{}\n\n(The text was cut here.)", &text[..at]));
    if text.is_empty() { return Err("There is no text at this address".into()) }
    Ok(Read { url: url.to_string(), title: done.title, text })
}

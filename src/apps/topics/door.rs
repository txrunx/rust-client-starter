//! Lets AI assistants search and read, over the Model Context Protocol.

use super::*;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

/// The newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn new_key(app: &App) -> Result<String> {
    let key = random_token()?;
    app.db.write(|w| w.put(KEYS, ONLY, &token_key(&key)))?;
    Ok(key)
}

pub fn has_key(app: &App) -> Result<bool> { app.db.read(|r| Ok(r.get::<String>(KEYS, ONLY)?.is_some())) }

fn tools() -> Value {
    let places: Vec<&str> = KINDS.iter().map(|k| k.word).filter(|w| *w != "feeds").collect();
    let tool = |name: &str, about: &str, needed: &[&str], fields: Value| json!({ "name": name, "description": about, "annotations": { "readOnlyHint": true, "openWorldHint": true }, "inputSchema": { "type": "object", "required": needed, "properties": fields } });
    let days = json!({ "type": "integer", "description": "How far back, 1 to 30. 7 if left out" });
    json!([
        tool("search_places", "Searches social networks and forums for new posts. All words must stand near each other in a post, so use few. Gives title, address, author, time and text.", &["words"], json!({
            "words": { "type": "string", "description": "2 to 4 words, like: bike repair" }, "places": { "type": "array", "items": { "type": "string", "enum": places }, "description": "Where to search. Bluesky, Lemmy and Hacker News if left out" },
            "site": { "type": "string", "description": "The Stack Exchange site for \"stack\", like diy or bicycles" }, "days": days })),
        tool("read_page", "Reads one address as clean text. Discussions on Hacker News, Stack Exchange, GitHub and Bluesky come with their answers.", &["address"], json!({ "address": { "type": "string" } })),
        tool("list_topics", "Lists the topics that are watched here.", &[], json!({})),
        tool("topic_posts", "Gives the collected posts of a watched topic, the newest first.", &["topic"], json!({ "topic": { "type": "integer", "description": "Its number from list_topics" }, "days": days, "only_questions": { "type": "boolean" } })),
    ])
}

fn written(found: &[Found]) -> String {
    if found.is_empty() { return "Nothing was found.".into() }
    found.iter().map(|f| {
        let text: String = f.text.chars().take(700).collect();
        format!("## {}\n{}\n{} by {}, {}, {} points, {} answers\n{text}\n", if f.title.is_empty() { "Post" } else { &f.title }, f.url, places::name_of(&f.place), f.author, places::stamp(f.at), f.score, f.answers)
    }).collect::<Vec<_>>().join("\n")
}

/// Searches several places at once.
pub async fn search(app: &App, words: &str, chosen: &[String], site: &str, days: u64) -> Result<(Vec<Found>, Vec<String>)> {
    let _turn = app.apps.topics.asked.acquire().await.map_err(AppError::internal)?;
    let settings = TopicSettings { words: words.into(), places: chosen.iter().filter(|p| *p != "feeds").cloned().collect(), stack: site.into(), ..Default::default() }.cleaned()?;
    let since = now_ms() - days.clamp(1, OLDEST_DAYS) * DAY;
    let asked = settings.places.iter().map(|place| { let (app, settings, place) = (app.clone(), settings.clone(), place.clone()); tokio::spawn(async move { (places::search(&app, &settings.wish(&place, since)).await, place) }) }).collect::<Vec<_>>();
    let (mut all, mut problems) = (Vec::new(), Vec::new());
    for one in asked {
        let ((found, problem), place) = one.await.map_err(AppError::internal)?;
        all.extend(found);
        if let Some(why) = problem { problems.push(format!("{}: {why}", places::name_of(&place))); }
    }
    all.sort_by_key(|f| std::cmp::Reverse(f.at));
    Ok((all, problems))
}

async fn use_tool(app: &App, params: &Value) -> Result<String> {
    let input = &params["arguments"];
    let days = input["days"].as_u64().unwrap_or(7).clamp(1, OLDEST_DAYS);
    match params["name"].as_str().unwrap_or("") {
        "search_places" => {
            let mut chosen: Vec<String> = input["places"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_owned)).collect();
            if chosen.is_empty() { chosen = ["bluesky", "lemmy", "hackernews"].map(str::to_owned).to_vec(); }
            let (mut found, problems) = search(app, input["words"].as_str().unwrap_or(""), &chosen, input["site"].as_str().unwrap_or(""), days).await?;
            found.truncate(40);
            Ok(problems.iter().map(|p| format!("Not complete. {p}\n")).collect::<String>() + &written(&found))
        }
        "read_page" => {
            let _turn = app.apps.topics.asked.acquire().await.map_err(AppError::internal)?;
            let page = read::read(app, input["address"].as_str().unwrap_or("")).await.map_err(AppError::invalid)?;
            Ok(format!("# {}\n{}\n\n{}", page.title, page.url, page.text))
        }
        "list_topics" => {
            let all: Vec<Topic> = app.db.read(|r| r.list(TOPICS))?;
            Ok(if all.is_empty() { "There are no topics yet.".into() } else { all.iter().map(|t| format!("{}: {} ({})", t.id, t.settings.name, lines(&t.settings.words).join("; "))).collect::<Vec<_>>().join("\n") })
        }
        "topic_posts" => {
            let id = load(app, input["topic"].as_u64().unwrap_or(0))?.0.id;
            let (since, only_questions) = (now_ms() - days * DAY, input["only_questions"] == true);
            let posts = app.db.read(|r| posts(r, id))?.into_iter().map(|p| p.1).filter(|p| p.mark != Mark::Hidden && p.found.at >= since && (!only_questions || p.is_question())).map(|p| p.found).take(60).collect::<Vec<_>>();
            Ok(written(&posts))
        }
        other => Err(AppError::invalid(format!("There is no tool \"{other}\""))),
    }
}

pub async fn hear(State(app): State<App>, headers: HeaderMap, Json(asked): Json<Value>) -> Result<Response> {
    let given = headers.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).unwrap_or("");
    let saved: Option<String> = app.db.read(|r| r.get(KEYS, ONLY))?;
    if given.is_empty() || saved != Some(token_key(given)) { return Err(AppError::new(StatusCode::UNAUTHORIZED, "The key is missing or wrong")) }
    // Messages without an id want no answer.
    let Some(id) = asked.get("id").filter(|id| !id.is_null()) else { return Ok(StatusCode::ACCEPTED.into_response()) };
    let params = &asked["params"];
    let result = match asked["method"].as_str().unwrap_or("") {
        "initialize" => {
            let version = VERSIONS.iter().find(|v| params["protocolVersion"] == **v).unwrap_or(&VERSIONS[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": app.config.client.name, "version": env!("CARGO_PKG_VERSION") } })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            // The assistant should read what went wrong, so it is an answer and not an error.
            let (text, is_bad) = match use_tool(&app, params).await { Ok(text) => (text, false), Err(e) => (e.message, true) };
            json!({ "content": [{ "type": "text", "text": text }], "isError": is_bad })
        }
        other => return Ok(Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("There is no method \"{other}\"") } })).into_response()),
    };
    Ok(Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response())
}

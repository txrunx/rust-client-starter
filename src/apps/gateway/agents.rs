//! The same services for AI assistants, over the Model Context Protocol. Each service is one tool.

use super::call::{key_of, make, service_of, Asked};
use super::*;
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::response::{IntoResponse, Response};

/// The newest first.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// An assistant can't use more than this at once.
const MOST_TEXT: usize = 50_000;

fn tool(service: &Service) -> Value {
    let s = &service.settings;
    let methods: &[&str] = if s.only_reads { &["GET"] } else { &["GET", "POST", "PUT", "PATCH", "DELETE"] };
    let mut about = format!("{}. {} Sends a request to {}.", s.name, s.about, s.url);
    if !s.paths.is_empty() { about += &format!(" Paths must begin with: {}.", s.paths.replace('\n', ", ")); }
    json!({
        "name": s.word, "title": s.name, "description": about, "annotations": { "readOnlyHint": s.only_reads, "openWorldHint": true },
        "inputSchema": { "type": "object", "required": ["path"], "properties": {
            "method": { "type": "string", "enum": methods, "description": "GET if left out" },
            "path": { "type": "string", "description": "What comes after the address above, like items/5" },
            "query": { "type": "object", "description": "The part after the question mark, as names and values" },
            "body": { "description": "JSON to send" },
        } },
    })
}

#[derive(Deserialize)]
struct Input { #[serde(default)] method: String, path: String, #[serde(default)] query: serde_json::Map<String, Value>, #[serde(default)] body: Value }

async fn use_tool(app: &App, key: &Key, params: &Value) -> Result<(String, bool)> {
    let service = service_of(app, key, params["name"].as_str().unwrap_or(""))?;
    let input: Input = serde_json::from_value(params["arguments"].clone()).map_err(|e| AppError::invalid(e.to_string()))?;
    let method = if input.method.is_empty() { Method::GET } else { Method::from_bytes(input.method.to_uppercase().as_bytes()).map_err(|_| AppError::invalid("This method doesn't exist"))? };
    let (path, own_query) = input.path.split_once('?').unwrap_or((&input.path, ""));
    let query = {
        let mut query = url::form_urlencoded::Serializer::new(own_query.to_owned());
        for (name, value) in &input.query { query.append_pair(name, &value.as_str().map_or_else(|| value.to_string(), str::to_owned)); }
        query.finish()
    };
    let mut headers = HeaderMap::from_iter([(axum::http::header::ACCEPT, HeaderValue::from_static("application/json, text/*;q=0.9, */*;q=0.5"))]);
    let body = match &input.body { Value::Null => String::new(), Value::String(text) => text.clone(), other => other.to_string() };
    if !body.is_empty() { headers.insert(axum::http::header::CONTENT_TYPE, HeaderValue::from_static("application/json")); }
    let answer = make(app, key, &service, Asked { method, path, query: Some(&query), headers, body: body.into() }).await?;
    let text = match std::str::from_utf8(&answer.body) {
        Ok(text) if text.chars().count() > MOST_TEXT => format!("{}\n(The answer was cut here. Ask for less.)", text.chars().take(MOST_TEXT).collect::<String>()),
        Ok(text) => text.to_owned(),
        Err(_) => format!("{} bytes that aren't text", answer.body.len()),
    };
    Ok((format!("Status {}\n{text}", answer.status.as_u16()), answer.status.as_u16() >= 400))
}

pub async fn hear(State(app): State<App>, headers: HeaderMap, Json(asked): Json<Value>) -> Result<Response> {
    let key = key_of(&app, &headers)?;
    // Messages without an id want no answer.
    let Some(id) = asked.get("id").filter(|id| !id.is_null()) else { return Ok(StatusCode::ACCEPTED.into_response()) };
    let params = &asked["params"];
    let result = match asked["method"].as_str().unwrap_or("") {
        "initialize" => {
            let version = VERSIONS.iter().find(|v| params["protocolVersion"] == **v).unwrap_or(&VERSIONS[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": app.config.client.name, "version": env!("CARGO_PKG_VERSION") } })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": app.db.read(|r| r.list::<Service>(SERVICES))?.iter().filter(|s| key.settings.may_use(s)).map(tool).collect::<Vec<_>>() }),
        "tools/call" => {
            // The assistant should read what went wrong, so it is an answer and not an error.
            let (text, is_bad) = use_tool(&app, &key, params).await.unwrap_or_else(|e| (e.message, true));
            json!({ "content": [{ "type": "text", "text": text }], "isError": is_bad })
        }
        other => return Ok(Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("There is no method \"{other}\"") } })).into_response()),
    };
    Ok(Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response())
}

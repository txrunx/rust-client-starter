//! Where trackers and phones arrive: one port for each kind of box, and an address for phones.

use super::talk::{self, Kind, Message};
use super::*;
use axum::body::Bytes;
use axum::extract::DefaultBodyLimit;
use axum::http::{header, HeaderMap, StatusCode};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::time::timeout;

const MOST_CONNECTIONS: usize = 2000;
/// Trackers keep their connection open, and call at least this often.
const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// For saying who they are.
const HELLO: Duration = Duration::from_secs(30);

/// Opens the ports from the settings.
pub fn start(app: &App) {
    let ports = [(Kind::Gt06, &app.config.fleet.gt06), (Kind::Teltonika, &app.config.fleet.teltonika)];
    for (kind, address) in ports.into_iter().filter(|p| !p.1.is_empty()) {
        let (app, address) = (app.clone(), address.clone());
        tokio::spawn(async move {
            match TcpListener::bind(&address).await {
                Ok(listener) => serve(app, kind, listener).await,
                Err(e) => eprintln!("trackers can't connect, because {address} can't be used: {e}"),
            }
        });
    }
}

pub async fn serve(app: App, kind: Kind, listener: TcpListener) {
    let places = Arc::new(Semaphore::new(MOST_CONNECTIONS));
    loop {
        let Ok(place) = places.clone().acquire_owned().await else { return };
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let app = app.clone();
        tokio::spawn(async move {
            talk_to(app, kind, stream).await;
            drop(place);
        });
    }
}

/// Ends when the tracker hangs up, isn't added here, or says something that can't be understood.
async fn talk_to(app: App, kind: Kind, mut stream: TcpStream) -> Option<()> {
    let mut vehicle = None;
    let mut waiting = Vec::new();
    let mut chunk = [0; 2048];
    loop {
        while let Some(length) = talk::length(kind, &waiting).ok()? {
            let bytes: Vec<u8> = waiting.drain(..length).collect();
            let Message { key, heard, answer } = talk::read(kind, &bytes);
            if let Some(key) = key { vehicle = Some(known(&app, &key).ok()??); }
            if !heard.is_empty() {
                let (app, id) = (app.clone(), vehicle?);
                // No answer if it wasn't saved: the tracker then keeps it and tries again.
                work(move || save(&app, id, &heard)).await.ok()?;
            }
            if !answer.is_empty() { timeout(HELLO, stream.write_all(&answer)).await.ok()?.ok()?; }
        }
        let patience = if vehicle.is_some() { PATIENCE } else { HELLO };
        let count = timeout(patience, stream.read(&mut chunk)).await.ok()?.ok()?;
        if count == 0 { return None }
        waiting.extend_from_slice(&chunk[..count]);
    }
}

/// For phone apps: a position in the address, in a form or as JSON.
async fn track(State(app): State<App>, Query(query): Query<HashMap<String, String>>, headers: HeaderMap, body: Bytes) -> Result<StatusCode> {
    let is_json = headers.get(header::CONTENT_TYPE).and_then(|t| t.to_str().ok()).is_some_and(|t| t.starts_with("application/json"));
    let found = if is_json {
        serde_json::from_slice(&body).ok().and_then(|b| talk::from_json(&b))
    } else if query.is_empty() {
        talk::from_query(&url::form_urlencoded::parse(&body).into_owned().collect())
    } else {
        talk::from_query(&query)
    };
    let (key, heard) = found.ok_or_else(|| AppError::new(StatusCode::BAD_REQUEST, "This is not a position"))?;
    let id = require(known(&app, &key)?, "Tracker")?;
    work(move || save(&app, id, &[heard])).await?;
    Ok(StatusCode::OK)
}

pub fn routes() -> Router<App> {
    Router::new().route("/track", get(track).post(track)).layer(DefaultBodyLimit::max(64 * 1024))
}

//! Map pictures. They are fetched by this server and kept, so browsers only talk to this site.

use super::*;
use crate::web::{builder, read_body};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tokio::sync::Semaphore;

const KEEP: Duration = Duration::from_secs(30 * 86_400);
/// About 300 MB.
const MOST: usize = 15_000;
const MOST_BYTES: usize = 1024 * 1024;

pub struct Tiles {
    http: reqwest::Client,
    /// Map servers ask not to be hurried.
    slots: Semaphore,
    folder: PathBuf,
}

fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn is_fresh(meta: &std::fs::Metadata) -> bool {
    meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).is_none_or(|age| age < KEEP)
}

impl Tiles {
    pub fn new(config: &Config) -> std::result::Result<Self, String> {
        let http = builder().pool_max_idle_per_host(4).timeout(Duration::from_secs(20)).build().map_err(|e| format!("cannot start the HTTP client: {e}"))?;
        Ok(Self { http, slots: Semaphore::new(4), folder: config.server.data_file.with_file_name("tiles") })
    }

    fn kept(&self, name: &str, also_old: bool) -> Option<Vec<u8>> {
        let path = self.folder.join(name);
        let meta = std::fs::metadata(&path).ok()?;
        if also_old || is_fresh(&meta) { std::fs::read(path).ok() } else { None }
    }

    async fn fetch(&self, url: &str) -> Option<Vec<u8>> {
        let mut answer = self.http.get(url).send().await.ok()?;
        if !answer.status().is_success() { return None }
        read_body(&mut answer, MOST_BYTES).await.ok().filter(|b| kind(b).is_some())
    }

    /// Written under another name first, so nobody reads half a picture. A full disk only makes maps slower.
    fn keep(&self, name: &str, bytes: &[u8]) {
        let (path, part) = (self.folder.join(name), self.folder.join(format!("{name}.part")));
        let _ = std::fs::create_dir_all(&self.folder).and_then(|_| std::fs::write(&part, bytes)).and_then(|_| std::fs::rename(&part, &path));
    }

    pub fn tidy(&self) {
        let Ok(files) = std::fs::read_dir(&self.folder) else { return };
        let mut files: Vec<_> = files.flatten().filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect();
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (i, (at, path)) in files.iter().enumerate() {
            if i >= MOST || at.elapsed().is_ok_and(|age| age > KEEP * 2) { let _ = std::fs::remove_file(path); }
        }
    }
}

pub async fn picture(app: &App, (zoom, x, y): (u8, u32, u32)) -> Result<Response> {
    if !map::ZOOMS.contains(&zoom) || x >= 1 << zoom || y >= 1 << zoom { return Err(AppError::not_found("Map")); }
    let tiles = &app.apps.fleet.tiles;
    let name = format!("{zoom}-{x}-{y}");
    let bytes = match tiles.kept(&name, false) {
        Some(bytes) => bytes,
        None => {
            let _slot = tiles.slots.acquire().await.map_err(AppError::internal)?;
            // Somebody else may have fetched it while this one was waiting.
            match tiles.kept(&name, false) {
                Some(bytes) => bytes,
                None => {
                    let url = app.config.fleet.tiles.replace("{z}", &zoom.to_string()).replace("{x}", &x.to_string()).replace("{y}", &y.to_string());
                    match tiles.fetch(&url).await {
                        Some(bytes) => { tiles.keep(&name, &bytes); bytes }
                        None => tiles.kept(&name, true).ok_or_else(|| AppError::new(StatusCode::BAD_GATEWAY, "The map server doesn't answer"))?,
                    }
                }
            }
        }
    };
    let kind = kind(&bytes).unwrap_or("application/octet-stream");
    Ok(([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "private, max-age=604800")], bytes).into_response())
}

async fn tile(State(app): State<App>, _: User, Path(at): Path<(u8, u32, u32)>) -> Result<Response> {
    picture(&app, at).await
}

pub fn routes() -> Router<App> {
    Router::new().route("/map/tiles/{zoom}/{x}/{y}", get(tile))
}

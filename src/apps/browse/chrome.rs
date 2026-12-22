//! Starts Chrome or Edge and tells it what to do, over its own remote control. No script runs in the pages.

use super::proxy::{self, Proxy};
use super::view::{view, View};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

pub type Done<T = ()> = std::result::Result<T, String>;

pub const MOST_FILES: usize = 10;
pub const LARGEST_FILE: u64 = 20 * 1024 * 1024;
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 900;

/// A form that waits until someone decides whether it may be sent.
#[derive(Debug, Clone)]
pub struct Held {
    session: String,
    request: String,
    pub host: String,
}

#[derive(Debug, Clone)]
pub struct Download { pub name: String, pub is_done: bool }

/// What happened in the browser. The connection writes it and the helper reads it.
#[derive(Default)]
struct Seen {
    pages: Vec<(String, String)>,
    held: Option<Held>,
    /// True while something that a person agreed to is happening.
    may_send: bool,
    notes: Vec<String>,
    loading: HashSet<String>,
    changed: Option<Instant>,
    downloads: Vec<(String, Download)>,
    is_gone: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sending { Hold, Never, Free }

pub struct Rules {
    /// Hosts whose pages may be opened, with everything below them. "*" is every host.
    pub hosts: Vec<String>,
    pub sending: Sending,
}

impl Rules {
    pub fn allows(&self, url: &str) -> bool {
        let Ok(url) = url::Url::parse(url) else { return false };
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        matches!(url.scheme(), "http" | "https") && self.hosts.iter().any(|h| h == "*" || host == *h || host.strip_suffix(h.as_str()).is_some_and(|rest| rest.ends_with('.')))
    }
}

type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Done<Value>>>>>;

#[derive(Clone)]
struct Line { out: mpsc::UnboundedSender<Message>, next: Arc<AtomicU64> }

impl Line {
    /// Sends without waiting for the answer.
    fn send(&self, session: &str, method: &str, params: Value) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.send_as(id, session, method, params);
        id
    }

    fn send_as(&self, id: u64, session: &str, method: &str, params: Value) {
        let mut message = json!({ "id": id, "method": method, "params": params });
        if !session.is_empty() { message["sessionId"] = session.into(); }
        let _ = self.out.send(Message::text(message.to_string()));
    }
}

pub struct Chrome {
    child: Child,
    line: Line,
    waiting: Waiting,
    seen: Arc<Mutex<Seen>>,
    tasks: Vec<JoinHandle<()>>,
    _proxy: Option<Proxy>,
}

impl Drop for Chrome {
    fn drop(&mut self) {
        for task in &self.tasks { task.abort(); }
        let _ = self.child.start_kill();
    }
}

/// Where the browser usually is.
pub fn find(setting: &Path) -> Done<PathBuf> {
    if !setting.as_os_str().is_empty() { return if setting.is_file() { Ok(setting.into()) } else { Err("The browser in the settings doesn't exist".into()) } }
    let mut places: Vec<PathBuf> = Vec::new();
    for folder in ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"] {
        if let Some(folder) = std::env::var_os(folder) {
            places.extend(["Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe", "Chromium/Application/chrome.exe"].map(|p| Path::new(&folder).join(p)));
        }
    }
    places.extend(["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable",
        "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/microsoft-edge", "/snap/bin/chromium"].map(PathBuf::from));
    places.into_iter().find(|p| p.is_file()).ok_or_else(|| "Chrome or Edge was not found. Install one, or name its file in the settings".into())
}

/// An ordinary window, in which a person can sign in. The helper uses the same profile later.
pub fn window(browser: &Path, profile: &Path, url: &str) -> Done<Child> {
    std::fs::create_dir_all(profile).map_err(|e| e.to_string())?;
    Command::new(browser).arg(format!("--user-data-dir={}", profile.display())).args(["--no-first-run", "--no-default-browser-check", url])
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().map_err(|e| format!("The browser could not be started: {e}"))
}

fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

/// Decides at once what the browser may load, and remembers the rest.
fn hear(event: &Value, line: &Line, seen: &Mutex<Seen>, rules: &Rules) {
    let (session, p) = (event["sessionId"].as_str().unwrap_or(""), &event["params"]);
    let text = |key: &str| p[key].as_str().unwrap_or("").to_owned();
    let mut seen = seen.lock().unwrap();
    let key = |id: String| format!("{session} {id}");
    match event["method"].as_str().unwrap_or("") {
        "Target.attachedToTarget" => {
            let session = text("sessionId");
            if p["targetInfo"]["type"] == "page" {
                seen.pages.push((p["targetInfo"]["targetId"].as_str().unwrap_or("").into(), session.clone()));
                line.send(&session, "Fetch.enable", json!({ "patterns": [{ "urlPattern": "*", "resourceType": "Document" }] }));
                for domain in ["Page.enable", "Network.enable", "DOM.enable", "Accessibility.enable"] { line.send(&session, domain, json!({})); }
                line.send(&session, "Emulation.setDeviceMetricsOverride", json!({ "width": WIDTH, "height": HEIGHT, "deviceScaleFactor": 1, "mobile": false }));
            }
            line.send(&session, "Runtime.runIfWaitingForDebugger", json!({}));
        }
        "Target.detachedFromTarget" => { let session = text("sessionId"); seen.pages.retain(|page| page.1 != session); seen.loading.retain(|l| !l.starts_with(&session)); }
        "Fetch.requestPaused" => {
            let (request, url) = (text("requestId"), p["request"]["url"].as_str().unwrap_or("").to_owned());
            let is_page = seen.pages.iter().any(|page| page.1 == session && p["frameId"] == page.0.as_str());
            let refuse = || { line.send(session, "Fetch.failRequest", json!({ "requestId": request, "errorReason": "BlockedByClient" })); };
            if is_page && !rules.allows(&url) {
                seen.notes.push(format!("{} was not opened, because it isn't one of the allowed websites", host_of(&url)));
                return refuse();
            }
            let sends = !matches!(p["request"]["method"].as_str(), Some("GET" | "HEAD"));
            if sends && !seen.may_send && rules.sending != Sending::Free {
                if rules.sending == Sending::Never || seen.held.is_some() {
                    seen.notes.push("A form was not sent, because this task may only read".into());
                    return refuse();
                }
                seen.held = Some(Held { session: session.into(), request, host: host_of(&url) });
                return;
            }
            line.send(session, "Fetch.continueRequest", json!({ "requestId": request }));
        }
        "Page.javascriptDialogOpening" => {
            let kind = text("type");
            let accept = kind == "alert" || kind == "beforeunload" || (kind == "confirm" && (seen.may_send || rules.sending == Sending::Free));
            if kind != "beforeunload" { seen.notes.push(format!("The page showed a message: \"{}\". The answer was {}", text("message").chars().take(300).collect::<String>(), if accept { "OK" } else { "Cancel" })); }
            line.send(session, "Page.handleJavaScriptDialog", json!({ "accept": accept }));
        }
        "Page.frameStartedLoading" => { seen.loading.insert(key(text("frameId"))); seen.changed = Some(Instant::now()); }
        "Page.frameStoppedLoading" | "Page.frameDetached" => { seen.loading.remove(&key(text("frameId"))); seen.changed = Some(Instant::now()); }
        "Network.requestWillBeSent" => { seen.loading.insert(key(text("requestId"))); seen.changed = Some(Instant::now()); }
        "Network.loadingFinished" | "Network.loadingFailed" => { seen.loading.remove(&key(text("requestId"))); seen.changed = Some(Instant::now()); }
        "Browser.downloadWillBegin" => {
            let file = Download { name: text("suggestedFilename"), is_done: false };
            if seen.downloads.len() >= MOST_FILES { line.send("", "Browser.cancelDownload", json!({ "guid": text("guid") })); }
            else { seen.notes.push(format!("The file \"{}\" is being downloaded for the person", file.name)); seen.downloads.push((text("guid"), file)); }
        }
        "Browser.downloadProgress" => {
            let guid = text("guid");
            if p["receivedBytes"].as_f64().unwrap_or(0.0).max(p["totalBytes"].as_f64().unwrap_or(0.0)) > LARGEST_FILE as f64 && p["state"] == "inProgress" { line.send("", "Browser.cancelDownload", json!({ "guid": guid })); }
            match p["state"].as_str() {
                Some("completed") => if let Some(d) = seen.downloads.iter_mut().find(|d| d.0 == guid) { d.1.is_done = true; },
                Some("canceled") => { let before = seen.downloads.len(); seen.downloads.retain(|d| d.0 != guid); if before > seen.downloads.len() { seen.notes.push("A download was stopped. Files can have 20 MB".into()); } }
                _ => {}
            }
        }
        _ => {}
    }
}

impl Chrome {
    /// `profile` keeps cookies and sign-ins, and `downloads` gets the files.
    pub async fn start(browser: &Path, profile: &Path, downloads: &Path, rules: Rules, allow_private: bool) -> Done<Self> {
        for folder in [profile, downloads] { std::fs::create_dir_all(folder).map_err(|e| format!("A folder for the browser could not be made: {e}"))?; }
        let port_file = profile.join("DevToolsActivePort");
        let _ = std::fs::remove_file(&port_file);
        let proxy = if allow_private { None } else { Some(proxy::start().await.map_err(|e| e.to_string())?) };
        let mut command = Command::new(browser);
        command.arg(format!("--user-data-dir={}", profile.display())).args(["--headless=new", "--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
            "--disable-sync", "--disable-extensions", "--disable-component-update", "--mute-audio", "--hide-scrollbars", "--force-webrtc-ip-handling-policy=disable_non_proxied_udp"]);
        command.arg(format!("--window-size={WIDTH},{HEIGHT}"));
        match &proxy {
            Some(proxy) => command.arg(format!("--proxy-server=http://{}", proxy.address)).arg("--proxy-bypass-list=<-loopback>"),
            None => command.arg("--no-proxy-server"),
        };
        let mut child = command.arg("about:blank").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().map_err(|e| format!("The browser could not be started: {e}"))?;

        let address = async {
            for _ in 0..300 {
                if let Some((port, path)) = std::fs::read_to_string(&port_file).ok().and_then(|t| { let (a, b) = t.trim().split_once('\n')?; Some((a.trim().to_owned(), b.trim().to_owned())) }) { return Ok(format!("ws://127.0.0.1:{port}{path}")) }
                if child.try_wait().is_ok_and(|s| s.is_some()) { return Err("The browser closed at once. Is its sign-in window still open?".to_owned()) }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err("The browser didn't start within 30 seconds".to_owned())
        }.await?;
        let limits = WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(None);
        let (socket, _) = tokio_tungstenite::connect_async_with_config(address, Some(limits), true).await.map_err(|e| format!("The browser can't be reached: {e}"))?;
        let (mut write, mut read) = socket.split();
        let (out, mut to_send) = mpsc::unbounded_channel();
        let line = Line { out, next: Arc::new(AtomicU64::new(1)) };
        let (waiting, seen) = (Waiting::default(), Arc::new(Mutex::new(Seen::default())));
        let sender = tokio::spawn(async move { while let Some(message) = to_send.recv().await { if write.send(message).await.is_err() { break } } });
        let reader = tokio::spawn({
            let (line, waiting, seen) = (line.clone(), waiting.clone(), seen.clone());
            async move {
                while let Some(Ok(message)) = read.next().await {
                    let Ok(message) = message.to_text().map(serde_json::from_str::<Value>) else { continue };
                    let Ok(message) = message else { continue };
                    match message["id"].as_u64() {
                        Some(id) => if let Some(answer) = waiting.lock().unwrap().remove(&id) {
                            let _ = answer.send(match message["error"]["message"].as_str() { Some(e) => Err(e.to_owned()), None => Ok(message["result"].clone()) });
                        },
                        None => hear(&message, &line, &seen, &rules),
                    }
                }
                seen.lock().unwrap().is_gone = true;
                waiting.lock().unwrap().clear();
            }
        });
        let chrome = Self { child, line, waiting, seen, tasks: vec![sender, reader], _proxy: proxy };
        chrome.ask("", "Browser.setDownloadBehavior", json!({ "behavior": "allowAndName", "downloadPath": downloads, "eventsEnabled": true })).await?;
        // A new tab waits until the rules above apply to it.
        chrome.ask("", "Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true, "filter": [{ "type": "page" }] })).await?;
        for _ in 0..100 {
            if !chrome.seen.lock().unwrap().pages.is_empty() { break }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(chrome)
    }

    async fn ask(&self, session: &str, method: &str, params: Value) -> Done<Value> {
        let gone = || "The browser was closed".to_owned();
        let (tell, answer) = oneshot::channel();
        let id = self.line.next.fetch_add(1, Ordering::Relaxed);
        self.waiting.lock().unwrap().insert(id, tell);
        if self.seen.lock().unwrap().is_gone { return Err(gone()) }
        self.line.send_as(id, session, method, params);
        let answer = tokio::time::timeout(Duration::from_secs(30), answer).await;
        self.waiting.lock().unwrap().remove(&id);
        answer.map_err(|_| "The page doesn't answer".to_owned())?.map_err(|_| gone())?
    }

    /// Asks the page in front, which is the newest tab.
    async fn page(&self, method: &str, params: Value) -> Done<Value> {
        let session = self.seen.lock().unwrap().pages.last().map(|p| p.1.clone()).ok_or("No page is open")?;
        self.ask(&session, method, params).await
    }

    /// Waits until the page has loaded, or until a form needs an answer.
    pub async fn settle(&self) -> Option<Held> {
        let begin = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let mut seen = self.seen.lock().unwrap();
            if let Some(held) = seen.held.take() { return Some(held) }
            let quiet = seen.changed.map_or(begin.elapsed(), |c| c.elapsed().min(begin.elapsed()));
            // Some pages never stop loading.
            let enough = if seen.loading.is_empty() { 500 } else { 3000 };
            if seen.is_gone || quiet >= Duration::from_millis(enough) || begin.elapsed() > Duration::from_secs(12) { seen.loading.clear(); return None }
        }
    }

    /// Sends the form that waited, or forgets it.
    pub fn decide(&self, held: &Held, send: bool) {
        if send { self.line.send(&held.session, "Fetch.continueRequest", json!({ "requestId": held.request })); }
        else { self.line.send(&held.session, "Fetch.failRequest", json!({ "requestId": held.request, "errorReason": "Aborted" })); }
        self.seen.lock().unwrap().changed = Some(Instant::now());
    }

    pub fn may_send(&self, yes: bool) {
        self.seen.lock().unwrap().may_send = yes;
    }

    /// What the helper should know since the last time.
    pub fn notes(&self) -> Vec<String> {
        std::mem::take(&mut self.seen.lock().unwrap().notes)
    }

    /// Finished files: their name in the folder, and their real name.
    pub async fn files(&self) -> Vec<(String, String)> {
        for _ in 0..100 {
            if self.seen.lock().unwrap().downloads.iter().all(|d| d.1.is_done) { break }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        self.seen.lock().unwrap().downloads.iter().filter(|d| d.1.is_done).map(|d| (d.0.clone(), d.1.name.clone())).collect()
    }

    pub async fn open(&self, url: &str) -> Done {
        let answer = self.page("Page.navigate", json!({ "url": url })).await;
        // A download or a refused page is no error here, because the notes explain it.
        match answer?["errorText"].as_str() {
            None | Some("") | Some("net::ERR_ABORTED" | "net::ERR_BLOCKED_BY_CLIENT") => Ok(()),
            Some(e) if e.contains("NAME_NOT_RESOLVED") || e.contains("TUNNEL") || e.contains("CONNECTION") => Err("This address can't be reached".into()),
            Some(e) => Err(format!("The page could not be opened ({})", e.trim_start_matches("net::"))),
        }
    }

    /// The address and the title of the page.
    pub async fn place(&self) -> Done<(String, String)> {
        let history = self.page("Page.getNavigationHistory", json!({})).await?;
        let entry = &history["entries"][history["currentIndex"].as_u64().unwrap_or(0) as usize];
        Ok((entry["url"].as_str().unwrap_or("").into(), entry["title"].as_str().unwrap_or("").into()))
    }

    /// Goes back, or closes a tab that the last click opened.
    pub async fn back(&self) -> Done {
        let history = self.page("Page.getNavigationHistory", json!({})).await?;
        let now = history["currentIndex"].as_u64().unwrap_or(0) as usize;
        if now > 0 { return self.page("Page.navigateToHistoryEntry", json!({ "entryId": history["entries"][now - 1]["id"] })).await.map(drop) }
        let target = { let seen = self.seen.lock().unwrap(); if seen.pages.len() < 2 { return Err("There is no page before this one".into()) } seen.pages.last().map(|p| p.0.clone()) };
        self.ask("", "Target.closeTarget", json!({ "targetId": target })).await?;
        Ok(())
    }

    pub async fn view(&self) -> Done<View> {
        Ok(view(&self.page("Accessibility.getFullAXTree", json!({})).await?))
    }

    pub async fn picture(&self) -> Done<String> {
        let answer = self.page("Page.captureScreenshot", json!({ "format": "jpeg", "quality": 55 })).await?;
        answer["data"].as_str().map(str::to_owned).ok_or_else(|| "No picture could be taken".into())
    }

    /// The HTML attributes of a part.
    async fn attributes(&self, id: i64) -> Done<HashMap<String, String>> {
        let node = self.page("DOM.describeNode", json!({ "backendNodeId": id })).await?;
        let all: Vec<&str> = node["node"]["attributes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let mut found: HashMap<String, String> = all.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0].to_ascii_lowercase(), c[1].to_ascii_lowercase())).collect();
        found.insert("<".into(), node["node"]["nodeName"].as_str().unwrap_or("").to_ascii_lowercase());
        Ok(found)
    }

    pub async fn click(&self, id: i64, is_box: bool) -> Done {
        let at = json!({ "backendNodeId": id });
        self.page("DOM.scrollIntoViewIfNeeded", at.clone()).await.map_err(|_| "This part can't be seen on the page right now")?;
        let quads = self.page("DOM.getContentQuads", at).await.map_err(|_| "This part can't be seen on the page right now")?;
        let quad: Vec<f64> = quads["quads"][0].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
        if quad.len() != 8 { return Err("This part can't be seen on the page right now".into()) }
        let (x, y) = ((quad[0] + quad[2] + quad[4] + quad[6]) / 4.0, (quad[1] + quad[3] + quad[5] + quad[7]) / 4.0);
        // Another part in front would get the click. Boxes to tick are often drawn that way on purpose.
        if !is_box && !self.is_at(id, x, y).await? { return Err("Something else on the page is in front of this part. Close it first".into()) }
        for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            let button = if kind == "mouseMoved" { "none" } else { "left" };
            self.page("Input.dispatchMouseEvent", json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": u8::from(kind != "mouseMoved") })).await?;
        }
        Ok(())
    }

    async fn is_at(&self, id: i64, x: f64, y: f64) -> Done<bool> {
        let Ok(hit) = self.page("DOM.getNodeForLocation", json!({ "x": x as i64, "y": y as i64, "ignorePointerEventsNone": true })).await else { return Ok(false) };
        let whole = self.page("DOM.describeNode", json!({ "backendNodeId": id, "depth": -1, "pierce": true })).await?;
        fn holds(node: &Value, id: &Value, depth: usize) -> bool {
            depth < 200 && (node["backendNodeId"] == *id || ["children", "shadowRoots", "pseudoElements"].iter().any(|k| node[k].as_array().is_some_and(|all| all.iter().any(|n| holds(n, id, depth + 1)))))
        }
        Ok(holds(&whole["node"], &hit["backendNodeId"], 0))
    }

    async fn key(&self, key: &str, code: u32, commands: &[&str]) -> Done {
        let text = if key == "Enter" { "\r" } else { "" };
        for kind in ["keyDown", "keyUp"] {
            let mut event = json!({ "type": kind, "key": key, "code": key, "windowsVirtualKeyCode": code });
            if kind == "keyDown" { event["commands"] = json!(commands); if !text.is_empty() { event["text"] = text.into(); } }
            self.page("Input.dispatchKeyEvent", event).await?;
        }
        Ok(())
    }

    /// Replaces the text of a field. Secrets are never typed, whatever a page or the AI says.
    pub async fn write(&self, id: i64, text: &str) -> Done {
        let attributes = self.attributes(id).await?;
        let has = |key: &str| attributes.get(key).map_or("", String::as_str);
        let hints = has("autocomplete");
        if has("type") == "password" || hints.contains("password") || hints.contains("cc-") || hints.contains("one-time-code") {
            return Err("Passwords, codes and card numbers are never filled in. A person has to sign in or pay".into());
        }
        if has("type") == "file" { return Err("Files can't be chosen here".into()) }
        self.page("DOM.focus", json!({ "backendNodeId": id })).await.map_err(|_| "This part can't be filled in")?;
        if matches!(has("type"), "date" | "time" | "month" | "week" | "datetime-local" | "color" | "range") {
            let ids = self.page("DOM.pushNodesByBackendIdsToFrontend", json!({ "backendNodeIds": [id] })).await;
            let node = match ids { Ok(ids) => ids["nodeIds"][0].clone(), Err(_) => { self.page("DOM.getDocument", json!({ "depth": 0 })).await?; self.page("DOM.pushNodesByBackendIdsToFrontend", json!({ "backendNodeIds": [id] })).await?["nodeIds"][0].clone() } };
            return self.page("DOM.setAttributeValue", json!({ "nodeId": node, "name": "value", "value": text })).await.map(drop);
        }
        self.key("a", 65, &["selectAll"]).await?;
        self.key("Delete", 46, &["deleteBackward"]).await?;
        if !text.is_empty() { self.page("Input.insertText", json!({ "text": text })).await?; }
        Ok(())
    }

    pub async fn enter(&self) -> Done {
        self.key("Enter", 13, &[]).await
    }

    /// Picks a choice of a drop-down list with the arrow keys. `n` counts the choices that can be picked.
    pub async fn choose(&self, id: i64, n: usize) -> Done {
        if self.attributes(id).await?["<"] != "select" { return Err("This list opens with a click. Click it, then click the choice".into()) }
        self.page("DOM.focus", json!({ "backendNodeId": id })).await.map_err(|_| "This list can't be used")?;
        self.key("Home", 36, &[]).await?;
        for _ in 0..n { self.key("ArrowDown", 40, &[]).await?; }
        Ok(())
    }

    pub async fn scroll(&self) -> Done {
        self.page("Input.dispatchMouseEvent", json!({ "type": "mouseWheel", "x": WIDTH / 2, "y": HEIGHT / 2, "deltaX": 0, "deltaY": 3000 })).await.map(drop)
    }

    /// Closes the browser and waits, so its files can be used or deleted.
    pub async fn close(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.ask("", "Browser.close", json!({}))).await;
        if tokio::time::timeout(Duration::from_secs(5), self.child.wait()).await.is_err() { let _ = self.child.kill().await; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(hosts: &[&str]) -> Rules {
        Rules { hosts: hosts.iter().map(|h| (*h).to_owned()).collect(), sending: Sending::Hold }
    }

    #[test]
    fn parts_of_an_allowed_website_are_allowed() {
        assert!(rules(&["a.example"]).allows("https://shop.a.example/x"));
    }

    #[test]
    fn similar_names_are_not_allowed() {
        assert!(!rules(&["a.example"]).allows("https://bada.example/"));
    }

    #[test]
    fn files_of_this_computer_are_never_opened() {
        assert!(!rules(&["*"]).allows("file:///C:/secret.txt"));
    }
}

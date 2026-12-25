//! Watches the cameras: one connection and one worker for each. The worker records, looks, and notes who comes.

use super::clip::{self, Clip};
use super::follow::{Follow, Seen, Step, Visitor};
use super::look::KINDS;
use super::scene::{self, Motion, Opener, Place};
use super::stream::{self, Look, News, Shot};
use super::*;
use crate::clock::clock;
use crate::picture;
use image::RgbImage;
use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, TrySendError};

/// Seconds that a clip shows before somebody comes, and after they went.
const BEFORE: f64 = 5.0;
const AFTER: f64 = 5.0;
/// A longer visit goes on in another clip.
const LONGEST: f64 = 180.0;
/// Seconds in one file of the recording.
const PIECE: f64 = 300.0;
/// Seconds between two looks for movement, and between two looks for people and things.
const GLANCE: f64 = 0.19;
const STUDY: f64 = 0.45;
/// Seconds between two pictures for the overview when nobody watches live.
const PORTRAIT: f64 = 10.0;
/// How sure the model has to be before something is followed. What counts is decided later.
const LEAST: f32 = 0.3;
/// Pictures that wait for the worker.
const QUEUE: usize = 200;
const GREEN: [u8; 3] = [34, 197, 94];

#[derive(Debug, Clone, Default, PartialEq)]
pub enum State { #[default] Starting, Fine { wide: u32, high: u32 }, Broken(String) }

/// What pages see of a running camera.
pub struct Live { pub state: Mutex<(State, u64)>, pub now: tokio::sync::watch::Sender<Option<Arc<Vec<u8>>>> }

impl Default for Live { fn default() -> Self { Self { state: Mutex::new((State::Starting, now_ms())), now: tokio::sync::watch::Sender::new(None) } } }

impl Live {
    pub fn state(&self) -> (State, u64) { self.state.lock().unwrap_or_else(|e| e.into_inner()).clone() }
    fn set(&self, new: State) { let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner()); if s.0 != new { *s = (new, now_ms()); } }
}

/// Starts and stops cameras when their settings change.
pub async fn run_cameras(app: App) {
    let engine = &app.apps.cams;
    let mut tasks: HashMap<u64, (u64, tokio::task::AbortHandle)> = HashMap::new();
    loop {
        let all: Vec<Camera> = app.db.read(|r| r.list(CAMERAS)).unwrap_or_default();
        tasks.retain(|id, (version, task)| {
            let stays = all.iter().any(|c| c.id == *id && c.is_on && c.version == *version);
            if !stays { task.abort(); engine.lives().remove(id); }
            stays
        });
        for c in all.into_iter().filter(|c| c.is_on) {
            if tasks.contains_key(&c.id) { continue }
            let live = Arc::new(Live::default());
            engine.lives().insert(c.id, live.clone());
            tasks.insert(c.id, (c.version, tokio::spawn(run_camera(app.clone(), c, live)).abort_handle()));
        }
        tokio::select! { () = engine.wake.notified() => {} () = tokio::time::sleep(Duration::from_secs(60)) => {} }
        let there = app.clone();
        let _ = tokio::task::spawn_blocking(move || if let Err(e) = files::make_room(&there) { eprintln!("cameras: {}", e.message) }).await;
    }
}

/// Connects again and again. The team hears about it when a camera is gone for a minute, and when it is back.
async fn run_camera(app: App, camera: Camera, live: Arc<Live>) {
    let (mut wait, mut lost, mut has_told) = (2, None, false);
    loop {
        let (to, from) = sync_channel(QUEUE);
        let worker = { let (app, camera, live) = (app.clone(), camera.clone(), live.clone()); tokio::task::spawn_blocking(move || work(&app, camera, &live, &from)) };
        let mut came = 0;
        let (mut is_behind, mut told_back) = (false, false);
        let each = |news: News| {
            came += 1;
            if came > 20 && has_told && !told_back { told_back = true; alerts::send(&app, "camera", format!("{}: the picture is back", camera.name)); }
            let news = match news { News::Shot(s) => Some((None, Some(s), is_behind)), News::Look(l) => Some((Some(l), None, false)) };
            match to.try_send(news.unwrap_or_default()) { Ok(()) => { is_behind = false; true } Err(TrySendError::Full(_)) => { is_behind = true; true } Err(TrySendError::Disconnected(_)) => false }
        };
        let end = if camera.address.starts_with("rtsp") { stream::watch(&camera.address, &camera.user, &camera.password, each).await } else { still::watch(&app.http, &camera, each).await };
        drop(to);
        let _ = worker.await;
        if app.apps.cams.is_over.load(Ordering::Relaxed) { return }
        if told_back { has_told = false; }
        if came > 20 { wait = 2; lost = None; }
        let since = *lost.get_or_insert_with(now_ms);
        let why = end.err().unwrap_or_else(|| "The camera stopped".into());
        if !has_told && now_ms() - since > 60_000 { has_told = true; alerts::send(&app, "camera", format!("{}: no picture. {why}", camera.name)); }
        live.set(State::Broken(why));
        tokio::time::sleep(Duration::from_secs(wait)).await;
        wait = (wait * 2).min(60);
    }
}

pub type Parcel = (Option<Look>, Option<Shot>, bool);

fn work(app: &App, camera: Camera, live: &Live, from: &Receiver<Parcel>) {
    let engine = &app.apps.cams;
    engine.workers.fetch_add(1, Ordering::Relaxed);
    let mut worker: Option<Worker> = None;
    while !engine.is_over.load(Ordering::Relaxed) {
        let (look, shot, is_behind) = match from.recv_timeout(Duration::from_secs(1)) { Ok(p) => p, Err(RecvTimeoutError::Timeout) => continue, Err(_) => break };
        if let Some(look) = look {
            if let Some(mut old) = worker.take() { old.end(); }
            live.set(State::Fine { wide: look.width, high: look.height });
            worker = Some(Worker::new(app, camera.clone(), live, look));
        }
        if let (Some(w), Some(shot)) = (&mut worker, shot) { w.shot(shot, is_behind); }
    }
    if let Some(mut w) = worker { w.end(); }
    engine.workers.fetch_sub(1, Ordering::Relaxed);
}

/// Those who are here now, with the clip that is being written.
struct Visit { who: Vec<u64>, sight: Sight, clip: Option<Clip>, best: f32, picture: Option<RgbImage>, begun: f64, ends: Option<f64> }

pub struct Worker<'a> {
    app: &'a App,
    camera: Camera,
    live: &'a Live,
    look: Look,
    /// The time of the first picture.
    start: u64,
    opener: Opener,
    motion: Motion,
    follow: Follow,
    /// The last seconds, so that a clip can begin before somebody comes.
    past: VecDeque<Shot>,
    visits: Vec<Visit>,
    tape: Option<Clip>,
    glanced: f64,
    studied: f64,
    shown: f64,
    /// Seconds that the last look took.
    took: f64,
    moving: Option<Place>,
}

fn joined(a: Option<Place>, b: Place) -> Place { a.map_or(b, |a| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]) }

impl<'a> Worker<'a> {
    pub fn new(app: &'a App, camera: Camera, live: &'a Live, look: Look) -> Self {
        Self { app, camera, live, opener: Opener::new(look.is_h265), look, start: now_ms(), motion: Motion::default(), follow: Follow::default(), past: VecDeque::new(), visits: vec![], tape: None, glanced: -9.0, studied: -9.0, shown: -99.0, took: 0.0, moving: None }
    }

    fn time(&self, at: f64) -> u64 { self.start + (at.max(0.0) * 1000.0) as u64 }

    pub fn shot(&mut self, shot: Shot, is_behind: bool) {
        let at = shot.at;
        self.record(&shot);
        for v in &mut self.visits { if v.clip.as_mut().is_some_and(|c| c.push(&shot).is_err()) { v.clip = None; } }
        if is_behind { self.opener.skip(); }
        let frame = self.opener.open(&shot.data, shot.is_key);
        self.past.push_back(shot);
        // The first one always has to be a key picture.
        while self.past.iter().skip(1).find(|s| s.is_key).is_some_and(|s| at - s.at >= BEFORE) || self.past.front().is_some_and(|s| !s.is_key || at - s.at > 60.0) { self.past.pop_front(); }
        if let Some(frame) = frame {
            if at - self.glanced >= GLANCE {
                self.glanced = at;
                if let Some(place) = self.motion.see(&frame) { self.moving = Some(joined(self.moving, place)); }
            }
            if at - self.studied >= STUDY.max(self.took * 2.0) && (self.moving.is_some() || self.follow.is_busy()) {
                self.studied = at;
                if let Some(eyes) = self.app.apps.cams.eyes(self.app) { let start = std::time::Instant::now(); self.study(&frame, at, &eyes); self.took = start.elapsed().as_secs_f64(); }
                self.motion.rest();
                self.moving = None;
            }
            let pause = if self.live.now.receiver_count() > 0 { GLANCE } else { PORTRAIT };
            if at - self.shown >= pause { self.shown = at; self.show(&frame); }
        }
        let over: Vec<usize> = (0..self.visits.len()).rev().filter(|i| self.visits[*i].ends.is_some_and(|e| at >= e)).collect();
        for i in over { let v = self.visits.remove(i); self.close(v); }
        for i in 0..self.visits.len() {
            if at - self.visits[i].begun < LONGEST || self.visits[i].ends.is_some() { continue }
            let v = self.visits.swap_remove(i);
            let next = Sight { most: v.who.len() as u32, from: self.time(at), ..v.sight.clone() };
            let who = v.who.clone();
            self.close(v);
            self.begin(next, who, at);
            break;
        }
    }

    /// Records everything, if the camera is set up that way.
    fn record(&mut self, shot: &Shot) {
        if !self.camera.records { return }
        if self.tape.as_ref().is_some_and(|t| shot.is_key && (t.seconds() >= PIECE || t.is_full())) { self.close_tape(); }
        if self.tape.is_none() && shot.is_key { self.tape = Clip::new(&files::tape(self.app, self.camera.id, self.time(shot.at)), &self.look).map_err(|e| eprintln!("cameras: can't record: {e}")).ok(); }
        if self.tape.as_mut().is_some_and(|t| t.push(shot).is_err()) { self.tape = None; }
    }

    fn close_tape(&mut self) { if let Some(t) = self.tape.take() { if let Err(e) = t.finish() { eprintln!("cameras: can't save the recording: {e}"); } } }

    fn study(&mut self, frame: &rusty_h264::YuvFrame, at: f64, eyes: &super::look::Eyes) {
        let picture = scene::colours(frame, 1280);
        let mut place = self.moving;
        for v in self.follow.all.iter().filter(|v| v.is_event) { place = Some(joined(place, v.at)); }
        let Some(place) = place else { return };
        let (part, of) = scene::around(&picture, place, 416);
        let (w, h) = (of[2] - of[0], of[3] - of[1]);
        let seen: Vec<Seen> = eyes(&part, LEAST).into_iter().filter(|s| !scene::is_cut(&s.at, &of)).map(|s| { let at = [of[0] + s.at[0] * w, of[1] + s.at[1] * h, of[0] + s.at[2] * w, of[1] + s.at[3] * h]; Seen { at, moves: self.motion.is_at(&at), ..s } }).collect();
        let camera = &self.camera;
        for step in self.follow.see(at, &seen, |v| camera.wants(v)) {
            match step {
                Step::Comes(n) => if let Some(v) = self.follow.all.iter().find(|v| v.number == n).cloned() { self.open(&v, at); },
                Step::Goes(n) => for v in self.visits.iter_mut().filter(|v| v.who.contains(&n)) { v.who.retain(|w| *w != n); if v.who.is_empty() { v.ends = Some(at + AFTER); } },
            }
        }
        for v in &mut self.visits {
            let who: Vec<&Visitor> = self.follow.all.iter().filter(|f| v.who.contains(&f.number) && f.last == at).collect();
            // Large and sure makes a good picture, and so do many.
            let worth: f32 = who.iter().map(|w| w.sure * ((w.at[2] - w.at[0]) * (w.at[3] - w.at[1])).sqrt()).sum();
            if who.is_empty() || worth < v.best * 1.15 { continue }
            let is_first = v.picture.is_none();
            v.best = worth;
            v.sight.sure = v.sight.sure.max(who.iter().map(|w| (w.sure * 100.0) as u32).max().unwrap_or(0));
            let mut p = picture.clone();
            for w in &who { scene::mark(&mut p, w.at, GREEN); }
            if is_first { files::save_picture(self.app, &v.sight, &p); }
            v.picture = Some(p);
        }
    }

    fn open(&mut self, v: &Visitor, at: f64) {
        let Some(kind) = KINDS.iter().find(|k| k.0 == v.kind) else { return };
        let area = self.camera.area(&v.at).unwrap_or_default();
        // Those who are here together are one visit, and so is somebody who was out of sight for a moment.
        if let Some(old) = self.visits.iter_mut().find(|o| o.sight.kind == kind.1 && o.sight.area == area) {
            old.ends = None;
            old.who.push(v.number);
            let most = old.who.len() as u32;
            if most > old.sight.most {
                old.sight.most = most;
                let id = old.sight.id;
                if let Err(e) = self.app.db.write(|w| { if let Some(s) = w.get::<Sight>(SIGHTS, id)? { w.put(SIGHTS, id, &Sight { most, ..s })?; } Ok(()) }) { eprintln!("cameras: {}", e.message); }
            }
            return
        }
        let sight = Sight { camera: self.camera.id, kind: kind.1.into(), area: area.into(), sure: (v.sure * 100.0) as u32, most: 1, from: self.time(v.since.max(at - BEFORE)), ..Sight::default() };
        self.tell(&sight, kind.2, at);
        self.begin(sight, vec![v.number], at);
    }

    fn begin(&mut self, sight: Sight, who: Vec<u64>, at: f64) {
        let sight = match self.app.db.write(|w| { let s = Sight { id: w.next_id(SIGHTS)?, ..sight }; w.put(SIGHTS, s.id, &s)?; Ok(s) }) { Ok(s) => s, Err(e) => { eprintln!("cameras: {}", e.message); return } };
        let clip = Clip::new(&files::clip(self.app, &sight), &self.look).and_then(|mut c| { for s in &self.past { c.push(s)?; } Ok(c) });
        let clip = clip.map_err(|e| eprintln!("cameras: can't write the clip: {e}")).ok();
        self.visits.push(Visit { who, sight, clip, best: 0.0, picture: None, begun: at, ends: None });
    }

    fn tell(&self, sight: &Sight, kind: &str, at: f64) {
        let now = self.time(at);
        let minute = (now / 60_000) as i64 + self.app.config.client.utc_offset.0;
        if !self.camera.tells(&sight.kind, minute.rem_euclid(1440) as u64) { return }
        let mut told = self.app.apps.cams.told.lock().unwrap_or_else(|e| e.into_inner());
        if told.get(&self.camera.id).is_some_and(|t| now < t + u64::from(self.camera.pause) * 60_000) { return }
        told.insert(self.camera.id, now);
        let place = if sight.area.is_empty() { String::new() } else { format!(" ({})", sight.area) };
        alerts::send(self.app, "sighting", format!("{}{place}: {} at {}", self.camera.name, kind.to_lowercase(), clock(&self.app.config, now)));
    }

    fn close(&mut self, mut v: Visit) {
        let has_clip = v.clip.take().is_some_and(|c| c.finish().unwrap_or(false));
        if let Some(p) = &v.picture { files::save_picture(self.app, &v.sight, p); }
        let to = v.ends.map_or_else(now_ms, |e| self.time(e - AFTER)).max(v.sight.from);
        let saved = self.app.db.write(|w| { if let Some(s) = w.get::<Sight>(SIGHTS, v.sight.id)? { w.put(SIGHTS, s.id, &Sight { to, has_clip, sure: v.sight.sure, most: v.sight.most, ..s })?; } Ok(()) });
        if let Err(e) = saved { eprintln!("cameras: {}", e.message); }
    }

    fn show(&self, frame: &rusty_h264::YuvFrame) {
        let mut p = scene::colours(frame, 960);
        for v in self.follow.all.iter().filter(|v| v.is_event) { scene::mark(&mut p, v.at, GREEN); }
        self.live.now.send_replace(Some(Arc::new(picture::jpg(&p, 75))));
    }

    /// Saves what is open.
    pub fn end(&mut self) {
        self.close_tape();
        for v in std::mem::take(&mut self.visits) { self.close(v); }
    }
}

/// Cameras that only give single pictures. One a second is fetched, and squeezed like the others.
pub mod still {
    use super::*;
    use rusty_h264::{Encoder, EncoderConfig};

    const MOST: u64 = 12_000_000;

    async fn fetch(http: &reqwest::Client, c: &Camera) -> std::result::Result<RgbImage, String> {
        let mut ask = http.get(&c.address).timeout(Duration::from_secs(10));
        if !c.user.is_empty() { ask = ask.basic_auth(&c.user, Some(&c.password)); }
        let mut answer = ask.send().await.map_err(|_| "The camera can't be reached. Is it on, and in the same network?")?;
        match answer.status().as_u16() { 200 => {} 401 | 403 => return Err("The camera wants another name or password".into()), n => return Err(format!("The camera gives no picture at this address (answer {n})")) }
        let mut data = vec![];
        while let Some(piece) = answer.chunk().await.map_err(|_| "The connection to the camera was lost")? { data.extend(piece); if data.len() as u64 > MOST { return Err("This is not a single picture. For a film, use the address that begins with rtsp://".into()) } }
        tokio::task::spawn_blocking(move || picture::open(&data)).await.map_err(|e| e.to_string())?.map_err(|_| "This address gives no JPG or PNG picture".into())
    }

    pub async fn watch(http: &reqwest::Client, c: &Camera, mut each: impl FnMut(News) -> bool) -> std::result::Result<(), String> {
        let start = std::time::Instant::now();
        let mut clock = tokio::time::interval(Duration::from_secs(1));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut encoder: Option<(Encoder, usize, usize)> = None;
        let mut look = None;
        loop {
            clock.tick().await;
            let picture = fetch(http, c).await?;
            let at = start.elapsed().as_secs_f64();
            let mut old = encoder.take();
            let (e, wide, high, data) = tokio::task::spawn_blocking(move || {
                let wide = picture.width().min(1920);
                let high = (picture.height() * wide / picture.width().max(1)).max(16);
                let picture = if wide == picture.width() { picture } else { image::imageops::thumbnail(&picture, wide, high) };
                let frame = scene::frame(&picture);
                let (w, h) = (frame.width, frame.height);
                let e = match old.take() { Some((e, ow, oh)) if (ow, oh) == (w, h) => e, _ => { let mut s = EncoderConfig::new(w, h); s.gop_size = 5; s.framerate = 1.0; s.qp = 26; s.level_idc = 40; Encoder::new(s).map_err(|e| format!("{e:?}"))? } };
                let data = e.encode_all(&[frame]).map_err(|e| format!("{e:?}"))?.concat();
                Ok::<_, String>((e, w, h, data))
            }).await.map_err(|e| e.to_string())??;
            encoder = Some((e, wide, high));
            let is_key = clip::pieces(&data).iter().any(|p| p[0] & 31 == 5);
            if let Some(new) = clip::look_of(&data, wide as u32, high as u32).filter(|l| is_key && look.as_ref() != Some(l)) {
                look = Some(new.clone());
                if !each(News::Look(new)) { return Ok(()) }
            }
            if !each(News::Shot(Shot { at, is_key, data })) { return Ok(()) }
        }
    }
}

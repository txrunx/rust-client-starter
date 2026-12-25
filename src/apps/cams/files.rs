//! Where pictures and recordings are kept, and what goes first when the room gets short.

use super::*;
use crate::picture;
use image::RgbImage;
use std::path::PathBuf;

pub fn folder(app: &App) -> PathBuf {
    let own = &app.config.cams.folder;
    if own.as_os_str().is_empty() { app.config.server.data_file.parent().unwrap_or(std::path::Path::new(".")).join("cameras") } else { own.clone() }
}
fn of(app: &App, camera: u64) -> PathBuf { folder(app).join(camera.to_string()) }
pub fn clip(app: &App, s: &Sight) -> PathBuf { of(app, s.camera).join("visits").join(format!("{}.mp4", s.id)) }
pub fn photo(app: &App, s: &Sight) -> PathBuf { clip(app, s).with_extension("jpg") }
pub fn tape(app: &App, camera: u64, from: u64) -> PathBuf { of(app, camera).join("all").join(format!("{from}.mp4")) }

pub fn save_picture(app: &App, s: &Sight, p: &RgbImage) {
    let path = photo(app, s);
    let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, picture::jpg(p, 82)));
    if let Err(e) = saved { eprintln!("cameras: can't save a picture: {e}"); }
}

pub fn remove(app: &App, s: &Sight) { for path in [clip(app, s), photo(app, s)] { let _ = std::fs::remove_file(path); } }
pub fn remove_camera(app: &App, camera: u64) { let _ = std::fs::remove_dir_all(of(app, camera)); }

/// The files of the recording: when each begins, and how large it is. The oldest first.
pub fn tapes(app: &App, camera: u64) -> Vec<(u64, u64)> {
    let Ok(all) = std::fs::read_dir(of(app, camera).join("all")) else { return vec![] };
    let mut all: Vec<_> = all.flatten().filter_map(|f| Some((f.file_name().to_str()?.strip_suffix(".mp4")?.parse().ok()?, f.metadata().ok()?.len()))).collect();
    all.sort_unstable();
    all
}

fn size(path: PathBuf) -> u64 { std::fs::metadata(path).map_or(0, |m| m.len()) }

/// Removes what is too old, and then the oldest until everything fits. What somebody kept stays.
pub fn make_room(app: &App) -> Result<()> {
    let c = &app.config.cams;
    let (cameras, mut visits): (Vec<Camera>, Vec<Sight>) = app.db.read(|r| Ok((r.list(CAMERAS)?, r.list(SIGHTS)?)))?;
    let old = |days: u32| now_ms().saturating_sub(u64::from(days) * 86_400_000);
    let mut tapes: Vec<(u64, u64, u64)> = cameras.iter().flat_map(|c| tapes(app, c.id).into_iter().map(|(from, size)| (from, c.id, size))).collect();
    tapes.sort_unstable();
    let mut used: u64 = tapes.iter().map(|t| t.2).sum::<u64>() + visits.iter().map(|s| size(clip(app, s)) + size(photo(app, s))).sum::<u64>();
    let most = u64::from(c.most_gigabytes) * 1_000_000_000;
    for (from, camera, size) in tapes {
        if from >= old(c.keep_recordings) && used <= most { break }
        if std::fs::remove_file(tape(app, camera, from)).is_ok() { used -= size; }
    }
    visits.retain(|s| !s.is_kept && s.to > 0);
    visits.sort_by_key(|s| s.from);
    let mut gone = vec![];
    for s in visits {
        if s.from >= old(c.keep_visits) && used <= most { break }
        used = used.saturating_sub(size(clip(app, &s)) + size(photo(app, &s)));
        gone.push(s);
    }
    if gone.is_empty() { return Ok(()) }
    app.db.write(|w| { for s in &gone { w.delete(SIGHTS, s.id)?; } Ok(()) })?;
    for s in &gone { remove(app, s); }
    Ok(())
}

/// After a power cut: visits that never ended, and files that were never finished.
pub fn after_restart(app: &App) -> Result<()> {
    app.db.write(|w| {
        for s in w.list::<Sight>(SIGHTS)?.into_iter().filter(|s| s.to == 0) { w.put(SIGHTS, s.id, &Sight { to: s.from, ..s.clone() })?; }
        Ok(())
    })?;
    let Ok(cameras) = std::fs::read_dir(folder(app)) else { return Ok(()) };
    for place in cameras.flatten().flat_map(|c| ["visits", "all"].map(|f| c.path().join(f))) {
        for file in std::fs::read_dir(place).into_iter().flatten().flatten() {
            if file.path().extension().is_some_and(|e| e == "rough" || e == "part") { let _ = std::fs::remove_file(file.path()); }
        }
    }
    Ok(())
}

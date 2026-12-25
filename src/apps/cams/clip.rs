//! Writes the pictures of a camera into an MP4 file, exactly as they came. So a recording costs hardly any work.

use super::stream::{Look, Shot};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// Ticks a second.
const RATE: u32 = 90_000;
/// The largest file, in bytes. Older players can't go further.
const MOST: u64 = 3_900_000_000;

pub struct Clip { path: PathBuf, rough: PathBuf, file: BufWriter<File>, look: Look, first: f64, last: f64, steps: Vec<u32>, sizes: Vec<u32>, keys: Vec<u32>, bytes: u64 }

fn numbers(all: &[u32]) -> Vec<u8> { all.iter().flat_map(|n| n.to_be_bytes()).collect() }
fn part(name: &[u8; 4], body: &[u8]) -> Vec<u8> { [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat() }
const STRAIGHT: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

/// The pieces between the marks 0 0 1.
pub fn pieces(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() { if data[i + 2] > 1 { i += 3; } else if data[i..i + 3] == [0, 0, 1] { starts.push(i + 3); i += 3; } else { i += 1; } }
    starts.iter().enumerate().map(|(n, s)| {
        let mut end = starts.get(n + 1).map_or(data.len(), |e| e - 3);
        while end > *s && data[end - 1] == 0 { end -= 1; }
        &data[*s..end]
    }).filter(|p| !p.is_empty()).collect()
}

/// What a file says about H.264 pictures, made from their settings. Only for pictures that this program squeezed itself.
pub fn look_of(data: &[u8], width: u32, height: u32) -> Option<Look> {
    let all = pieces(data);
    let set = |kind: u8| all.iter().copied().find(move |p| p[0] & 31 == kind);
    let (first, second) = (set(7).filter(|s| s.len() > 4)?, set(8)?);
    let long = |p: &[u8]| (p.len() as u16).to_be_bytes();
    let mut settings = [&[1, first[1], first[2], first[3], 0xff, 0xe1][..], &long(first), first, &[1], &long(second), second].concat();
    if first[1] >= 100 { settings.extend([0xfd, 0xf8, 0xf8, 0]); }
    let mut entry = [&[0; 6][..], &[0, 1], &[0; 16], &(width as u16).to_be_bytes(), &(height as u16).to_be_bytes(), &[0, 0x48, 0, 0, 0, 0x48, 0, 0, 0, 0, 0, 0, 0, 1], &[0; 32], &[0, 0x18, 0xff, 0xff]].concat();
    entry.extend(part(b"avcC", &settings));
    Some(Look { is_h265: false, width, height, entry: part(b"avc1", &entry) })
}

impl Clip {
    pub fn new(path: &Path, look: &Look) -> std::io::Result<Clip> {
        if let Some(folder) = path.parent() { std::fs::create_dir_all(folder)?; }
        let rough = path.with_extension("rough");
        Ok(Clip { path: path.into(), file: BufWriter::new(File::create(&rough)?), rough, look: look.clone(), first: 0.0, last: 0.0, steps: vec![], sizes: vec![], keys: vec![], bytes: 0 })
    }

    pub fn seconds(&self) -> f64 { self.last - self.first }
    pub fn is_full(&self) -> bool { self.bytes > MOST }

    pub fn push(&mut self, shot: &Shot) -> std::io::Result<()> {
        // A file has to begin with a picture that can be shown on its own.
        if self.sizes.is_empty() { if !shot.is_key { return Ok(()) } self.first = shot.at; }
        else { self.steps.push(((shot.at - self.last).clamp(0.0, 60.0) * f64::from(RATE)).round() as u32); }
        self.last = shot.at.max(self.last);
        if self.sizes.is_empty() { self.last = shot.at; }
        let mut size = 0;
        for p in pieces(&shot.data) {
            // The settings are in the head of the file.
            let is_setting = if self.look.is_h265 { matches!(p[0] >> 1 & 63, 32..=35) } else { matches!(p[0] & 31, 7..=9) };
            if is_setting { continue }
            self.file.write_all(&(p.len() as u32).to_be_bytes())?;
            self.file.write_all(p)?;
            size += p.len() as u32 + 4;
        }
        self.sizes.push(size);
        if shot.is_key { self.keys.push(self.sizes.len() as u32); }
        self.bytes += u64::from(size);
        Ok(())
    }

    /// Puts the head in front. Says false if there was nothing to write.
    pub fn finish(mut self) -> std::io::Result<bool> {
        if self.sizes.is_empty() { return Ok(false) }
        // Nobody knows how long the last picture is shown. As long as the one before.
        self.steps.push(self.steps.last().copied().unwrap_or(RATE / 10));
        self.file.flush()?;
        let start = self.head(0).len() as u32 + 8;
        let head = self.head(start);
        let done = self.path.with_extension("part");
        let mut out = BufWriter::new(File::create(&done)?);
        out.write_all(&head)?;
        out.write_all(&((8 + self.bytes) as u32).to_be_bytes())?;
        out.write_all(b"mdat")?;
        std::io::copy(&mut File::open(&self.rough)?, &mut out)?;
        out.flush()?;
        drop(out);
        crate::fetched::rename(&done, &self.path)?;
        Ok(true)
    }

    fn head(&self, start: u32) -> Vec<u8> {
        let ticks: u64 = self.steps.iter().map(|s| u64::from(*s)).sum();
        let millis = (ticks * 1000 / u64::from(RATE)) as u32;
        let count = self.sizes.len() as u32;
        let mut tkhd = numbers(&[3, 0, 0, 1, 0, millis, 0, 0]);
        tkhd.extend([0; 8]); tkhd.extend(numbers(&STRAIGHT)); tkhd.extend(numbers(&[self.look.width << 16, self.look.height << 16]));
        let mut mdhd = numbers(&[0, 0, 0, RATE, ticks as u32]); mdhd.extend([0x55, 0xc4, 0, 0]);
        let hdlr = [&[0; 8][..], b"vide", &[0; 12], b"Video\0"].concat();
        let place = part(b"dinf", &part(b"dref", &[numbers(&[0, 1]), part(b"url ", &[0, 0, 0, 1])].concat()));
        let mut runs: Vec<[u32; 2]> = vec![];
        for s in &self.steps { match runs.last_mut() { Some(r) if r[1] == *s => r[0] += 1, _ => runs.push([1, *s]) } }
        let mut at = start;
        let places: Vec<u32> = self.sizes.iter().map(|s| { let here = at; at = at.wrapping_add(*s); here }).collect();
        let table = [
            part(b"stsd", &[numbers(&[0, 1]), self.look.entry.clone()].concat()),
            part(b"stts", &[numbers(&[0, runs.len() as u32]), numbers(runs.as_flattened())].concat()),
            part(b"stss", &[numbers(&[0, self.keys.len() as u32]), numbers(&self.keys)].concat()),
            part(b"stsc", &numbers(&[0, 1, 1, 1, 1])),
            part(b"stsz", &[numbers(&[0, 0, count]), numbers(&self.sizes)].concat()),
            part(b"stco", &[numbers(&[0, count]), numbers(&places)].concat()),
        ].concat();
        let minf = [part(b"vmhd", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]), place, part(b"stbl", &table)].concat();
        let mdia = [part(b"mdhd", &mdhd), part(b"hdlr", &hdlr), part(b"minf", &minf)].concat();
        let mut mvhd = numbers(&[0, 0, 0, 1000, millis, 0x10000]);
        mvhd.extend([1, 0, 0, 0, 0, 0, 0, 0, 0, 0]); mvhd.extend(numbers(&STRAIGHT)); mvhd.extend([0; 24]); mvhd.extend(numbers(&[2]));
        let trak = [part(b"tkhd", &tkhd), part(b"mdia", &mdia)].concat();
        [part(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41"), part(b"moov", &[part(b"mvhd", &mvhd), part(b"trak", &trak)].concat())].concat()
    }
}

impl Drop for Clip { fn drop(&mut self) { let _ = std::fs::remove_file(&self.rough); } }

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::formats::{probe::Hint, TrackType};
    use symphonia::core::io::MediaSourceStream;

    fn squeezed(count: usize) -> Vec<Vec<u8>> {
        let mut settings = rusty_h264::EncoderConfig::new(64, 48);
        settings.gop_size = 5;
        let frames: Vec<_> = (0..count).map(|n| rusty_h264::YuvFrame { width: 64, height: 48, y: vec![n as u8 * 9; 64 * 48], u: vec![128; 32 * 24], v: vec![128; 32 * 24] }).collect();
        rusty_h264::Encoder::new(settings).unwrap().encode_all(&frames).unwrap()
    }

    /// Writes pictures at these times, and reads the file again: seconds, and how many pictures.
    fn written(times: &[f64]) -> (f64, usize) {
        let all = squeezed(times.len());
        let path = std::env::temp_dir().join(format!("clip-{}-{}-{}.mp4", std::process::id(), times.len(), (times[times.len() - 1] * 100.0) as u32));
        let mut c = Clip::new(&path, &look_of(&all[0], 64, 48).unwrap()).unwrap();
        for (at, data) in times.iter().zip(all) { c.push(&Shot { at: *at, is_key: pieces(&data).iter().any(|p| p[0] & 31 == 5), data }).unwrap(); }
        assert!(c.finish().unwrap());
        let file = Box::new(File::open(&path).unwrap());
        let mut read = symphonia::default::get_probe().probe(&Hint::new(), MediaSourceStream::new(file, Default::default()), Default::default(), Default::default()).unwrap();
        let track = read.first_track(TrackType::Video).unwrap();
        let seconds = track.time_base.unwrap().calc_duration(track.duration.unwrap()).unwrap().as_secs_f64();
        let mut count = 0;
        while let Ok(Some(_)) = read.next_packet() { count += 1; }
        drop(read);
        let _ = std::fs::remove_file(&path);
        (seconds, count)
    }

    #[test]
    fn every_picture_is_in_the_file() { assert_eq!(written(&[0.0, 0.1, 0.2, 0.3]).1, 4); }

    #[test]
    fn pictures_keep_their_time() { assert!((written(&[10.0, 10.5, 12.0, 12.2]).0 - 2.4).abs() < 0.01); }

    #[test]
    fn a_clip_begins_with_a_key_picture() {
        let all = squeezed(2);
        let mut c = Clip::new(&std::env::temp_dir().join(format!("clip-key-{}.mp4", std::process::id())), &look_of(&all[0], 64, 48).unwrap()).unwrap();
        c.push(&Shot { at: 0.0, is_key: false, data: all[1].clone() }).unwrap();
        assert!(!c.finish().unwrap());
    }

    #[test]
    fn pieces_are_found() { assert_eq!(pieces(&[0, 0, 0, 1, 7, 8, 0, 0, 1, 9]), [&[7u8, 8][..], &[9]]); }
}

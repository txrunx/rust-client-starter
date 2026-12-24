//! Opens recordings, and writes sound files.

use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error;
use symphonia::core::formats::{probe::Hint, TrackType};
use symphonia::core::io::MediaSourceStream;

/// What the listener wants: this many values a second, one channel.
pub const RATE: usize = 16_000;

/// Changes the number of values a second, piece by piece.
struct Slower { up: usize, down: usize, reach: usize, weights: Vec<Vec<f32>>, waiting: Vec<f32>, at: usize }

impl Slower {
    fn new(from: usize, to: usize) -> Self {
        let mut both = (from, to);
        while both.1 > 0 { both = (both.1, both.0 % both.1); }
        let (up, down) = (to / both.0, from / both.0);
        // Everything above the new limit is taken out first, or it comes back as noise.
        let cut = (to as f64 / from as f64).min(1.0) * 0.95;
        let reach = (12.0 / cut).ceil() as usize;
        let weights = (0..up).map(|phase| {
            let shift = phase as f64 / up as f64;
            let all: Vec<f64> = (0..2 * reach).map(|k| {
                let x = k as f64 - (reach - 1) as f64 - shift;
                let wave = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * cut * x).sin() / (std::f64::consts::PI * cut * x) };
                wave * (std::f64::consts::PI * x / (2 * reach) as f64).cos().powi(2)
            }).collect();
            let sum: f64 = all.iter().sum();
            all.iter().map(|w| (w / sum) as f32).collect()
        }).collect();
        Self { up, down, reach, weights, waiting: vec![0.0; reach - 1], at: 0 }
    }

    fn push(&mut self, sound: &[f32], out: &mut Vec<i16>) {
        self.waiting.extend_from_slice(sound);
        while self.at / self.up + 2 * self.reach <= self.waiting.len() {
            let start = self.at / self.up;
            let value: f32 = self.weights[self.at % self.up].iter().zip(&self.waiting[start..]).map(|(w, x)| w * x).sum();
            out.push((value.clamp(-1.0, 1.0) * 32767.0) as i16);
            self.at += self.down;
        }
        let used = (self.at / self.up).min(self.waiting.len());
        self.waiting.drain(..used);
        self.at -= used * self.up;
    }

    fn finish(&mut self, out: &mut Vec<i16>) { self.push(&vec![0.0; self.reach], out); }
}

fn codecs() -> CodecRegistry {
    let mut all = CodecRegistry::new();
    symphonia::default::register_enabled_codecs(&mut all);
    // Voice messages and recordings made in a browser use this one.
    all.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    all
}

/// The sound of an audio or video file.
pub fn open(path: &Path, name: &str, most_minutes: u64) -> Result<Vec<i16>, String> {
    let strange = || "There is no sound in this file that can be read. Save it as MP3, M4A or WAV and add it again".to_owned();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some((_, end)) = name.rsplit_once('.') { hint.with_extension(&end.to_lowercase()); }
    let mut format = symphonia::default::get_probe().probe(&hint, MediaSourceStream::new(Box::new(file), Default::default()), Default::default(), Default::default()).map_err(|_| strange())?;
    let track = format.default_track(TrackType::Audio).ok_or_else(strange)?;
    let id = track.id;
    let mut decoder = track.codec_params.as_ref().and_then(|p| p.audio()).and_then(|p| codecs().make_audio_decoder(p, &AudioDecoderOptions::default()).ok()).ok_or_else(strange)?;
    let (mut all, mut one, mut out, mut slower): (Vec<f32>, Vec<f32>, Vec<i16>, Option<(usize, Slower)>) = Default::default();
    // The end of a file is often cut off, so an error there only ends the reading.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id { continue }
        let sound = match decoder.decode(&packet) { Ok(sound) => sound, Err(Error::DecodeError(_) | Error::IoError(_)) => continue, Err(_) => break };
        let (rate, channels) = (sound.spec().rate() as usize, sound.spec().channels().count().max(1));
        if rate == 0 { continue }
        all.resize(sound.samples_interleaved(), 0.0);
        sound.copy_to_slice_interleaved(&mut all);
        one.clear();
        one.extend(all.chunks_exact(channels).map(|c| c.iter().sum::<f32>() / channels as f32));
        if slower.as_ref().is_none_or(|s| s.0 != rate) { slower = Some((rate, Slower::new(rate, RATE))); }
        if let Some((_, s)) = &mut slower { s.push(&one, &mut out); }
        if out.len() as u64 > most_minutes * 60 * RATE as u64 { return Err(format!("This recording is longer than {most_minutes} minutes. Cut it into parts")) }
    }
    if let Some((_, s)) = &mut slower { s.finish(&mut out); }
    if out.len() < RATE / 10 { Err(strange()) } else { Ok(out) }
}

/// A WAV file with one channel.
pub fn wav(sound: &[i16], rate: u32) -> Vec<u8> {
    let size = sound.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend(b"RIFF"); out.extend((36 + size).to_le_bytes()); out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes()); out.extend(1u16.to_le_bytes()); out.extend(1u16.to_le_bytes());
    out.extend(rate.to_le_bytes()); out.extend((rate * 2).to_le_bytes()); out.extend(2u16.to_le_bytes()); out.extend(16u16.to_le_bytes());
    out.extend(b"data"); out.extend(size.to_le_bytes());
    out.extend(sound.iter().flat_map(|v| v.to_le_bytes()));
    out
}

/// Speaks faster (above 1) or slower without changing how high the voice is.
pub fn stretch(sound: &[f32], speed: f32) -> Vec<f32> {
    const PIECE: usize = 960;
    const HALF: usize = PIECE / 2;
    const LOOK: usize = 300;
    if (speed - 1.0).abs() < 0.01 || sound.len() < 4 * PIECE { return sound.to_vec() }
    let mut out = sound[..PIECE].to_vec();
    let mut next = HALF;
    for n in 1.. {
        let wanted = (n as f32 * HALF as f32 * speed) as usize;
        if wanted + LOOK + PIECE + HALF >= sound.len() || next + HALF >= sound.len() { break }
        // Of the places near the wanted one, the one that goes on best from what was said last.
        let last = &sound[next..next + HALF];
        let fits = |from: usize| {
            let (mut same, mut size) = (0.0f32, 1e-6f32);
            for (a, b) in last.iter().zip(&sound[from..from + HALF]).step_by(2) { same += a * b; size += b * b; }
            same / size.sqrt()
        };
        let best = (wanted.saturating_sub(LOOK)..wanted + LOOK).step_by(4).max_by(|a, b| fits(*a).total_cmp(&fits(*b))).unwrap_or(wanted);
        let start = out.len() - HALF;
        for i in 0..HALF {
            let share = i as f32 / HALF as f32;
            out[start + i] = out[start + i] * (1.0 - share) + sound[best + i] * share;
        }
        out.extend_from_slice(&sound[best + HALF..best + PIECE]);
        next = best + HALF;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: usize, seconds: f32) -> Vec<f32> { (0..(rate as f32 * seconds) as usize).map(|i| (i as f32 * hz * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect() }
    /// How often the wave goes up through zero in a second.
    fn height(sound: &[f32], rate: usize) -> f32 { sound.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / sound.len() as f32 * rate as f32 }

    fn opened(sound: &[f32], rate: usize, most_minutes: u64) -> Result<Vec<i16>, String> {
        let path = std::env::temp_dir().join(format!("client-starter-sound-{}-{:?}.wav", std::process::id(), std::thread::current().id()));
        std::fs::write(&path, wav(&sound.iter().map(|v| (v * 32767.0) as i16).collect::<Vec<_>>(), rate as u32)).unwrap();
        let out = open(&path, "a.wav", most_minutes);
        std::fs::remove_file(path).unwrap();
        out
    }

    #[test]
    fn a_recording_keeps_its_length() { let n = opened(&tone(440.0, 44_100, 2.0), 44_100, 5).unwrap().len(); assert!(n.abs_diff(2 * RATE) < 50, "{n}"); }

    #[test]
    fn a_tone_keeps_its_height() {
        let sound: Vec<f32> = opened(&tone(440.0, 48_000, 2.0), 48_000, 5).unwrap().iter().map(|v| f32::from(*v)).collect();
        assert!((height(&sound, RATE) - 440.0).abs() < 2.0);
    }

    #[test]
    fn tones_that_are_too_high_disappear() { assert!(opened(&tone(11_000.0, 48_000, 1.0), 48_000, 5).unwrap()[200..15_000].iter().all(|v| v.abs() < 200)); }

    #[test]
    fn long_recordings_are_refused() { assert!(opened(&tone(440.0, 8000, 61.0), 8000, 1).unwrap_err().contains("longer than 1 minutes")); }

    #[test]
    fn a_file_without_sound_is_explained() {
        let path = std::env::temp_dir().join(format!("client-starter-no-sound-{}", std::process::id()));
        std::fs::write(&path, "just words").unwrap();
        assert!(open(&path, "a.mp3", 5).unwrap_err().contains("no sound"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn faster_speech_is_shorter() { let n = stretch(&tone(220.0, 24_000, 4.0), 1.25).len() as f32 / 24_000.0; assert!((n - 3.2).abs() < 0.1, "{n}"); }

    #[test]
    fn faster_speech_is_not_higher() { assert!((height(&stretch(&tone(220.0, 24_000, 4.0), 1.25), 24_000) - 220.0).abs() < 4.0); }
}

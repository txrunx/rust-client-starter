use super::*;
use crate::tests::{server_with, Server};
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use std::sync::Arc;

struct Setup { s: Server, admin: String }

fn word(text: &str, start: f32, end: f32, sure: f32) -> Word { Word { start, end, text: text.into(), sure } }

/// Ann asks something, and Ben answers. Whoever listens hears always the same.
fn heard(wish: &Wish) -> Heard {
    Heard { language: if wish.language.is_empty() { "de".into() } else { wish.language.clone() }, lines: vec![
        Line { speaker: 0, words: vec![word(" How", 0.0, 0.2, 0.9), word(" are", 0.2, 0.4, 0.9), word(" you?", 0.4, 1.0, 0.9)] },
        Line { speaker: 1, words: vec![word(" Fine", 2.0, 2.5, 0.9), word(" & <well>.", 2.5, 3.0, 0.1)] },
    ] }
}

async fn setup() -> Setup {
    let s = server_with("").await;
    let admin = s.setup().await;
    // Each word takes half a second.
    s.app.apps.speech.speech.pretend(Arc::new(|_, wish, _| Ok(heard(wish))), Arc::new(|text, _| Ok(vec![0.5; text.split_whitespace().count() * voice::RATE / 2])));
    Setup { s, admin }
}

fn sound_of(seconds: usize) -> Vec<u8> { sound::wav(&vec![900; seconds * sound::RATE], sound::RATE as u32) }

impl Setup {
    async fn send(&self, cookie: &str, bytes: Vec<u8>, fields: &[(&'static str, &'static str)]) -> u16 {
        let form = fields.iter().fold(Form::new(), |f, (name, value)| f.text(*name, *value)).part("file", Part::bytes(bytes).file_name("Talk.wav"));
        self.s.request(cookie, Method::POST, "/api/speech/recordings").multipart(form).send().await.unwrap().status().as_u16()
    }
    /// Adds a recording of four seconds, and writes it down.
    async fn add(&self, fields: &[(&'static str, &'static str)]) {
        assert_eq!(self.send(&self.admin, sound_of(4), fields).await, 200);
        self.work().await;
    }
    async fn say(&self, text: &str) {
        assert_eq!(self.s.call(&self.admin, Method::POST, "/api/speech/voiceovers", json!({ "name": "Greeting", "text": text, "voice": "bf_emma" })).await.0, 200);
        self.work().await;
    }
    async fn work(&self) { while work_next(&self.s.app).await.unwrap() {} }
    async fn get(&self, id: u64) -> Value { self.s.call(&self.admin, Method::GET, &format!("/api/speech/{id}"), Value::Null).await.1 }
    async fn page(&self, path: &str) -> String { self.s.page(&self.admin, path).await.1 }
    async fn form(&self, path: &str, form: &'static str) -> u16 { self.s.send_form(&self.admin, path, form).await.0 }
}

// ---- Recordings ----

#[tokio::test]
async fn a_recording_is_written_down() { let t = setup().await; t.add(&[]).await; assert_eq!(t.get(1).await["lines"][0]["text"], "How are you?"); }

#[tokio::test]
async fn the_length_is_known() { let t = setup().await; t.add(&[]).await; assert!((t.get(1).await["item"]["seconds"].as_f64().unwrap() - 4.0).abs() < 0.01); }

#[tokio::test]
async fn a_page_shows_how_far_it_is() {
    let t = setup().await;
    t.send(&t.admin, sound_of(1), &[]).await;
    t.s.app.apps.speech.far().insert(1, 0.42);
    assert!(t.page("/speech/1").await.contains("42 %"));
}

#[tokio::test]
async fn the_list_shows_how_far_it_is() {
    let t = setup().await;
    t.send(&t.admin, sound_of(1), &[]).await;
    t.s.app.apps.speech.far().insert(1, 0.42);
    assert!(t.page("/speech").await.contains("42 %"));
}

#[tokio::test]
async fn a_chosen_language_is_used() { let t = setup().await; t.add(&[("language", "fr")]).await; assert_eq!(t.get(1).await["item"]["what"]["heard"], "fr"); }

#[tokio::test]
async fn an_unknown_language_is_refused() { let t = setup().await; assert_eq!(t.send(&t.admin, sound_of(1), &[("language", "xx")]).await, 422); }

#[tokio::test]
async fn a_file_without_sound_says_what_to_do() {
    let t = setup().await;
    t.send(&t.admin, b"no sound".to_vec(), &[]).await;
    t.work().await;
    assert!(t.get(1).await["item"]["problem"].as_str().unwrap().contains("Save it as MP3"));
}

#[tokio::test]
async fn a_refused_file_leaves_nothing_behind() {
    let t = setup().await;
    t.send(&t.admin, sound_of(1), &[("speakers", "99")]).await;
    assert_eq!(std::fs::read_dir(folder(&t.s.app)).unwrap().count(), 0);
}

#[tokio::test]
async fn too_large_files_are_explained() {
    let s = server_with("[speech]\nmost_megabytes = 1\n").await;
    let admin = s.setup().await;
    let t = Setup { s, admin };
    assert_eq!(t.send(&t.admin, vec![0; 2 * 1024 * 1024], &[]).await, 422);
}

#[tokio::test]
async fn viewers_cannot_add_recordings() { let t = setup().await; let viewer = t.s.add_user(&t.admin, "viewer").await; assert_eq!(t.send(&viewer, sound_of(1), &[]).await, 403); }

#[tokio::test]
async fn private_recordings_stay_private() {
    let t = setup().await;
    t.add(&[]).await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.page(&editor, "/speech/1/sound").await.0, 404);
}

#[tokio::test]
async fn shared_recordings_can_be_read_by_viewers() {
    let t = setup().await;
    t.add(&[("shared", "on")]).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert!(t.s.page(&viewer, "/speech/1").await.1.contains("How are you?"));
}

#[tokio::test]
async fn viewers_cannot_correct_shared_recordings() {
    let t = setup().await;
    t.add(&[("shared", "on")]).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.send_form(&viewer, "/speech/1/lines/0", "text=No&speaker=0").await.0, 403);
}

#[tokio::test]
async fn unsure_words_are_marked() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech/1").await.contains("<mark>&amp; &lt;well&gt;.</mark>")); }

#[tokio::test]
async fn speakers_can_get_names() { let t = setup().await; t.add(&[]).await; t.form("/speech/1/names", "name=Ann&name=Ben").await; assert_eq!(t.get(1).await["lines"][1]["speaker"], "Ben"); }

#[tokio::test]
async fn a_corrected_line_keeps_the_times_of_its_words() {
    let t = setup().await;
    t.add(&[]).await;
    t.form("/speech/1/lines/0", "text=Who+are+you%3F&speaker=0").await;
    let word = t.get(1).await["lines"][0]["words"][1].clone();
    assert_eq!((word["text"].as_str().unwrap(), word["start"].as_f64().unwrap() as f32), (" are", 0.2));
}

#[tokio::test]
async fn new_words_share_the_time_of_the_line() {
    let t = setup().await;
    t.add(&[]).await;
    t.form("/speech/1/lines/0", "text=Hey+you&speaker=0").await;
    assert_eq!(t.get(1).await["lines"][0]["words"][1]["start"], 0.5);
}

#[tokio::test]
async fn a_line_can_belong_to_someone_new() { let t = setup().await; t.add(&[]).await; t.form("/speech/1/lines/0", "text=How+are+you%3F&speaker=2").await; assert_eq!(t.get(1).await["lines"][0]["speaker"], "Speaker 3"); }

#[tokio::test]
async fn an_empty_line_is_deleted() { let t = setup().await; t.add(&[]).await; t.form("/speech/1/lines/0", "text=&speaker=0").await; assert_eq!(t.get(1).await["lines"].as_array().unwrap().len(), 1); }

#[tokio::test]
async fn words_are_found_in_all_recordings() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech?q=FINE").await.contains("/speech/1?at=2#player")); }

#[tokio::test]
async fn a_translation_is_a_new_text() { let t = setup().await; t.add(&[]).await; t.form("/speech/1/translate", "").await; t.work().await; assert_eq!(t.get(2).await["item"]["what"]["to_english"], true); }

#[tokio::test]
async fn listening_again_forgets_corrections() {
    let t = setup().await;
    t.add(&[]).await;
    t.form("/speech/1/lines/0", "text=No&speaker=0").await;
    t.form("/speech/1/again", "").await;
    t.work().await;
    assert_eq!(t.get(1).await["lines"][0]["text"], "How are you?");
}

#[tokio::test]
async fn what_is_deleted_leaves_no_file() { let t = setup().await; t.add(&[]).await; t.form("/speech/1/delete", "").await; assert!(!place(&t.s.app, 1).exists()); }

#[tokio::test]
async fn deleting_stops_the_work() {
    let t = setup().await;
    // It is deleted while someone listens.
    let app = t.s.app.clone();
    let ears = move |_: &[i16], wish: &Wish, going: crate::ears::Going| { let before = going(0.1); erase(&app, 1).map_err(|e| e.message)?; if before && !going(0.2) { Err("Stopped".into()) } else { Ok(heard(wish)) } };
    t.s.app.apps.speech.speech.pretend(Arc::new(ears), Arc::new(|_, _| Ok(Vec::new())));
    t.add(&[]).await;
    assert_eq!(t.s.page(&t.admin, "/speech/1").await.0, 404);
}

#[tokio::test]
async fn what_stops_the_program_is_not_tried_forever() {
    let t = setup().await;
    t.send(&t.admin, sound_of(1), &[]).await;
    update(&t.s.app, 1, |i| i.tries = TRIES).unwrap();
    t.work().await;
    assert_eq!(t.get(1).await["item"]["stage"], "failed");
}

#[tokio::test]
async fn old_recordings_are_deleted_when_wanted() {
    let s = server_with("[speech]\nkeep_days = 30\n").await;
    let admin = s.setup().await;
    let t = Setup { s, admin };
    t.send(&t.admin, sound_of(1), &[]).await;
    update(&t.s.app, 1, |i| i.added -= 31 * 24 * 3600 * 1000).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.s.page(&t.admin, "/speech/1").await.0, 404);
}

// ---- Files ----

#[tokio::test]
async fn a_player_gets_the_part_it_asks_for() {
    let t = setup().await;
    t.add(&[]).await;
    let answer = t.s.request(&t.admin, Method::GET, "/speech/1/sound").header("range", "bytes=8-11").send().await.unwrap();
    assert_eq!((answer.status().as_u16(), answer.text().await.unwrap()), (206, "WAVE".into()));
}

#[tokio::test]
async fn a_part_behind_the_end_is_refused() { let t = setup().await; t.add(&[]).await; assert_eq!(t.s.request(&t.admin, Method::GET, "/speech/1/sound").header("range", "bytes=999999999-").send().await.unwrap().status(), 416); }

#[tokio::test]
async fn a_whole_file_can_be_read() { let t = setup().await; t.add(&[]).await; assert_eq!(t.s.request(&t.admin, Method::GET, "/speech/1/sound").send().await.unwrap().bytes().await.unwrap(), sound_of(4)); }

#[tokio::test]
async fn the_page_may_play_sound() {
    let t = setup().await;
    t.add(&[]).await;
    let answer = t.s.request(&t.admin, Method::GET, "/speech/1").send().await.unwrap();
    assert!(answer.headers()["content-security-policy"].to_str().unwrap().contains("media-src 'self'"));
}

#[tokio::test]
async fn the_text_says_who_speaks_when() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech/1/text").await.starts_with("[0:00] Speaker 1: How are you?")); }

#[tokio::test]
async fn subtitles_have_times() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech/1/srt").await.starts_with("1\n00:00:00,000 --> 00:00:01,200\nHow are you?\n")); }

#[tokio::test]
async fn subtitles_for_websites_are_safe() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech/1/vtt").await.contains("<v Speaker 2>Fine &amp; &lt;well&gt;.")); }

#[tokio::test]
async fn excel_gets_a_row_for_each_line() { let t = setup().await; t.add(&[]).await; assert!(t.page("/speech/1/csv").await.contains("2.00,3.00,\"Speaker 2\",\"Fine & <well>.\"")); }

#[test]
fn a_long_subtitle_is_cut_into_two_rows() {
    let line = Line { speaker: 0, words: spread(0.0, 5.0, "This is a sentence that is too long for only one row".split(' ').map(|w| format!(" {w}")).collect()) };
    assert_eq!(texts::srt(&[line]).lines().nth(3), Some("too long for only one row"));
}

#[test]
fn long_speech_becomes_many_subtitles() {
    let line = Line { speaker: 0, words: spread(0.0, 60.0, vec![" word".into(); 120]) };
    assert!(texts::srt(&[line]).lines().filter(|l| l.contains("word")).all(|l| l.len() <= 42));
}

// ---- Voice-overs ----

#[tokio::test]
async fn a_text_is_spoken() { let t = setup().await; t.say("Hello you.").await; assert_eq!(t.get(1).await["item"]["what"]["spoken"][0]["end"], 1.0); }

#[tokio::test]
async fn the_sound_can_be_downloaded() { let t = setup().await; t.say("Hello you.").await; assert!(t.s.request(&t.admin, Method::GET, "/speech/1/file").send().await.unwrap().headers()["content-disposition"].to_str().unwrap().contains("Greeting.wav")); }

#[tokio::test]
async fn an_unknown_voice_is_refused() { let t = setup().await; assert_eq!(t.s.call(&t.admin, Method::POST, "/api/speech/voiceovers", json!({ "name": "A", "text": "Hi", "voice": "x" })).await.0, 422); }

#[tokio::test]
async fn a_text_without_words_is_refused() { let t = setup().await; assert_eq!(t.form("/voiceovers/new", "name=A&text=...&voice=bf_emma&speed=100").await, 422); }

#[tokio::test]
async fn a_changed_text_is_spoken_again() {
    let t = setup().await;
    t.say("Hello you.").await;
    t.form("/speech/1/edit", "name=Greeting&text=One+two+three&voice=bm_george&speed=100").await;
    t.work().await;
    assert_eq!(t.get(1).await["item"]["what"]["spoken"][0]["end"], 1.5);
}

#[tokio::test]
async fn words_are_said_the_way_someone_wrote() {
    let t = setup().await;
    t.form("/voiceovers/words", "words=Nguyen+%3D+a+b+c+d").await;
    t.say("Nguyen").await;
    assert_eq!(t.get(1).await["item"]["what"]["spoken"][0]["end"], 2.0);
}

#[tokio::test]
async fn a_word_without_a_sound_is_refused() { let t = setup().await; assert_eq!(t.form("/voiceovers/words", "words=Nguyen").await, 422); }

/// An English recording that is spoken again.
async fn dubbed() -> Setup {
    let t = setup().await;
    t.add(&[("language", "en")]).await;
    t.form("/speech/1/dub", "voice=af_heart&voice=bm_george").await;
    t.work().await;
    t
}

#[tokio::test]
async fn a_recording_is_spoken_at_the_same_times() { assert_eq!(dubbed().await.get(2).await["item"]["what"]["spoken"][1]["start"], 2.0); }

#[tokio::test]
async fn a_spoken_recording_has_the_same_length() { let t = dubbed().await; assert!((t.get(2).await["item"]["seconds"].as_f64().unwrap() - 4.0).abs() < 0.01); }

#[tokio::test]
async fn every_speaker_has_an_own_voice() { assert_eq!(dubbed().await.get(2).await["item"]["what"]["spoken"][1]["voice"], "bm_george"); }

#[tokio::test]
async fn only_english_can_be_spoken() { let t = setup().await; t.add(&[]).await; assert_eq!(t.form("/speech/1/dub", "voice=af_heart").await, 422); }

#[test]
fn long_sentences_are_spoken_faster() {
    let cue = |start, end, text: &str| Cue { start, end, text: text.into(), voice: "af_heart".into() };
    let v = Voice { recording: 1, cues: vec![cue(0.0, 1.0, "one two three four five"), cue(2.0, 3.0, "six")], ..Voice::default() };
    let mouth: Mouth = Arc::new(|text, _| Ok(vec![0.5; text.split_whitespace().count() * voice::RATE / 2]));
    let (_, spoken) = speak(&mouth, &v, &[], 4.0, &|_| true).unwrap();
    assert!((spoken[1].start - 2.0).abs() < 0.1);
}

// ---- Speech files ----

#[tokio::test]
async fn without_the_files_a_recording_waits() {
    let s = server_with("").await;
    let admin = s.setup().await;
    let t = Setup { s, admin };
    t.add(&[]).await;
    assert!(t.page("/speech/1").await.contains("Get the speech files"));
}

#[tokio::test]
async fn only_admins_get_the_files() { let t = setup().await; let editor = t.s.add_user(&t.admin, "editor").await; assert_eq!(t.s.page(&editor, "/speech/setup").await.0, 403); }

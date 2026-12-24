![An interview, written down with times and the names of the speakers](/docs/speech.jpg)

# Recordings and voice-overs

Inspired by [WhisperX](https://github.com/m-bain/whisperX) and [Voice Studio](https://github.com/debpalash/VoiceStudio), and written from scratch.

## What it does

- Writes down interviews, meetings, voice messages and videos in about 100 languages, or in English from any of them.
- Finds out who speaks. You give the speakers names, and correct what was misheard. Doubtful words are marked, and a click on the time plays them.
- Knows the time of every word. That makes subtitles for videos and websites, a text with times, and a table for Excel.
- Finds what was said in all recordings at once.
- Reads English texts aloud with 8 voices, American and British, at the speed you like. You can say how names are pronounced.
- Speaks an English transcript again with a voice for each speaker, every sentence at its time, for a video in English.
- Does all of this on your own computer. No recording and no text is sent to anyone, and nothing is paid per minute.

## Set it up

1. Start the program in the fast way, with `cargo run --release`. Without `--release` it is many times slower.
2. Sign in as an admin and open **Speech files**. Download what you need: 329 MB for writing down, 345 MB for speaking. After that it works without the internet, apart from alerts that you set up.
3. Add a recording under **Recordings**, or write a text under **Voice-overs**.

```toml
[speech]
keep_days = 0                  # recordings and voice-overs are deleted after so many days, 0 keeps them
most_minutes = 120             # the longest recording
most_megabytes = 500           # the largest file
```

The recordings are in the folder `speech` next to the data file, and the speech files in the folder `models`. Back up `speech` together with the data file.

It opens MP3, M4A, AAC, WAV, AIFF, OGG, Opus, FLAC, MP4, MOV, MKV and WebM. It does one recording after the other, and the rest waits.

**Alerts** tell you when a recording is written down.

Editors and admins add recordings and voice-overs. Private ones are seen only by who added them.

## Before you record people

- Ask everyone first. In many places it is forbidden to record someone who doesn't know it.
- A transcript is personal data. Delete it when it is no longer needed, or set `keep_days`.
- Say that a voice-over is a computer voice where people could think it is a person. In some places this is the law.

## For programs

Sign in first, like in the starter's guide.

| Address | What it does |
|---|---|
| `GET /api/speech` | Lists recordings and voice-overs |
| `POST /api/speech/recordings` | Adds recordings from a form with `file`, and if you like `language` (`en`), `speakers` (`2`), `to_english` and `shared` |
| `POST /api/speech/voiceovers` | `{"name", "text", "voice": "bf_emma", "speed": 100}` |
| `GET /api/speech/{id}` | One of them, with every line and every word. `percent` says how far it is |
| `DELETE /api/speech/{id}` | Deletes it |
| `GET /speech/{id}/srt` · `/vtt` · `/text` · `/csv` · `/file` | The files |

The voices are `af_heart`, `af_bella`, `am_michael`, `am_fenrir`, `bf_emma`, `bf_isabella`, `bm_george` and `bm_fable`.

## Know the limits

- Read a transcript before you rely on it. Names, numbers and unclear passages are often wrong.
- On our computer with 16 threads, ten minutes took about two minutes. A small server takes much longer. Plan 4 GB of free memory.
- It was tried with MP3, M4A, WAV, OGG and WebM files, and with clear recordings in English and Spanish. Small languages, dialects, noise and people who talk at the same time give worse results.
- Speakers are told apart by their voice. Very short answers sometimes go to the wrong person.
- The voices speak English only. They are ready-made, and it can't copy the voice of a real person.
- A spoken recording is a sound file. Put it under the video with a video program.
- It doesn't write along live.

## Who made the speech files

Whisper by OpenAI (Apache 2.0), Kokoro by hexgrad (Apache 2.0), and the voice comparison by the WeSpeaker project (CC BY 4.0). They are downloaded from Hugging Face and GitHub, and are not part of this program.

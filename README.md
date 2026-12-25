# Rust Client Starter

A ready-made client dashboard written in Rust. Change one settings file and you have a branded site with sign-in, roles and the apps you switch on.

![Deals on a board](docs/crm.jpg)

## The apps

Each one works in this dashboard, and also has its own repository with only that app.

| App | What it does | Guide | On its own |
|---|---|---|---|
| CRM | People, deals on a board, notes, follow-ups | [Guide](src/apps/crm/README.md) | [rust-crm](https://github.com/txrunx/rust-crm) (with invoicing) |
| Invoicing | Clients, invoices, PDFs, payments | [Guide](src/apps/invoices/README.md) | [rust-invoicing](https://github.com/txrunx/rust-invoicing) |
| Short links | Links with QR codes and click counts | [Guide](src/apps/links/README.md) | [rust-short-links](https://github.com/txrunx/rust-short-links) |
| Newsletters | Lists, sign-up with confirmation, sending, unsubscribe | [Guide](src/apps/news/README.md) | [rust-newsletters](https://github.com/txrunx/rust-newsletters) |
| Surveys | Ratings, choices and written answers, with results | [Guide](src/apps/surveys/README.md) | [rust-surveys](https://github.com/txrunx/rust-surveys) |
| Chat forms | One question at a time, with branches, for quotes and bookings | [Guide](src/apps/chats/README.md) | [rust-chat-forms](https://github.com/txrunx/rust-chat-forms) |
| Signing | Send a PDF, collect signatures, keep the proof | [Guide](src/apps/signing/README.md) | [rust-document-signing](https://github.com/txrunx/rust-document-signing) |
| Inbox | Website chat that the team answers together | [Guide](src/apps/inbox/README.md) | [rust-shared-inbox](https://github.com/txrunx/rust-shared-inbox) |
| Staff | Staff records, leave requests, clocking in and out | [Guide](src/apps/staff/README.md) | [rust-staff-records](https://github.com/txrunx/rust-staff-records) |
| Stock | Items, places, labels, parts lists, purchase orders | [Guide](src/apps/stock/README.md) | [rust-stock-keeping](https://github.com/txrunx/rust-stock-keeping) |
| Map | Vehicles on a live map, trips, places, sharing | [Guide](src/apps/fleet/README.md) | [rust-vehicle-map](https://github.com/txrunx/rust-vehicle-map) |
| My time | Time spent per program, window and project on a Windows computer | [Guide](src/apps/mytime/README.md) | [rust-computer-time](https://github.com/txrunx/rust-computer-time) |
| Automations | Steps that run by themselves when an order, a form, news or a time comes | [Guide](src/apps/flows/README.md) | [rust-automations](https://github.com/txrunx/rust-automations) |
| Browser helper | An AI that does tasks on websites and asks before anything important | [Guide](src/apps/browse/README.md) | [rust-browser-helper](https://github.com/txrunx/rust-browser-helper) |
| Being found | Checks a website for Google and AI assistants, with what to do and a report for clients | [Guide](src/apps/seo/README.md) | [rust-seo-audit](https://github.com/txrunx/rust-seo-audit) |
| Assistants | Answer questions from your own documents, with sources, on your website or for the team | [Guide](src/apps/bots/README.md) | [rust-company-assistant](https://github.com/txrunx/rust-company-assistant) |
| Notebooks | Ask your own documents, let the AI write notes from them, and practise with cards | [Guide](src/apps/study/README.md) | [rust-study-notebook](https://github.com/txrunx/rust-study-notebook) |
| Topics | What people say and ask about a topic, a weekly summary, and a door for AI assistants to search and read | [Guide](src/apps/topics/README.md) | [rust-topic-watch](https://github.com/txrunx/rust-topic-watch) |
| Services | One key for many paid services, with limits, costs and a door for AI assistants | [Guide](src/apps/gateway/README.md) | [rust-api-gateway](https://github.com/txrunx/rust-api-gateway) |
| Websites as text | Websites as clean text and tables, for chatbots, moving content or lists of products | [Guide](src/apps/webtext/README.md) | [rust-website-reader](https://github.com/txrunx/rust-website-reader) |
| Documents | Turn PDFs, scans and Office files into clean text and tables, and a folder of them into one list | [Guide](src/apps/convert/README.md) | [rust-document-reader](https://github.com/txrunx/rust-document-reader) |
| Presentations | Turn a text or a document into slides in the company's design, as PowerPoint and PDF | [Guide](src/apps/slides/README.md) | [rust-slide-maker](https://github.com/txrunx/rust-slide-maker) |
| AI team | AI helpers with their own job, notes, files and routines, who ask before anything is sent | [Guide](src/apps/team/README.md) | [rust-ai-team](https://github.com/txrunx/rust-ai-team) |
| Archive | Search PDFs, photos and scans by the words in them | [Guide](src/apps/archive/README.md) | [rust-document-archive](https://github.com/txrunx/rust-document-archive) |
| Charts | Charts and shared boards from Excel files and Google Sheets | [Guide](src/apps/charts/README.md) | [rust-sheet-charts](https://github.com/txrunx/rust-sheet-charts) |
| Social posts | Plan posts in a calendar and publish them on several networks | [Guide](src/apps/posts/README.md) | [rust-social-planner](https://github.com/txrunx/rust-social-planner) |
| Uptime monitor | Website and port checks, outages, status page | [Guide](src/apps/uptime/README.md) | [rust-uptime-monitor](https://github.com/txrunx/rust-uptime-monitor) |
| Page tracker | Shows and sends what changed on a web page | [Guide](src/apps/changes/README.md) | [rust-page-tracker](https://github.com/txrunx/rust-page-tracker) |
| Recordings and voice-overs | Writes down recordings with times and speakers, makes subtitles, reads texts aloud | [Guide](src/apps/speech/README.md) | [rust-speech-studio](https://github.com/txrunx/rust-speech-studio) |
| Videos and clips | Cuts clips with subtitles out of long videos, and makes videos from texts, photos and a voice | [Guide](src/apps/video/README.md) | [rust-video-studio](https://github.com/txrunx/rust-video-studio) |
| Cameras | Records network cameras, recognises people, vehicles and animals, and tells the team | [Guide](src/apps/cams/README.md) | [rust-camera-watch](https://github.com/txrunx/rust-camera-watch) |
| Pictures | Gives many product photos the same look, and paints places and pictures with AI | [Guide](src/apps/pictures/README.md) | [rust-picture-studio](https://github.com/txrunx/rust-picture-studio) |
| 3D parts | Designs parts for 3D printing and cutting, checks them, and lets customers choose a size and ask for it | [Guide](src/apps/cad/README.md) | [rust-part-maker](https://github.com/txrunx/rust-part-maker) |
| Phone assistant | Answers calls, notes requests and connects callers to a person | [Guide](src/apps/phone/README.md) | [rust-phone-assistant](https://github.com/txrunx/rust-phone-assistant) |

## What they share

- **Sign-in and roles:** viewer, editor and admin.
- **Branding:** name, logo, colours and time zone, all in `client.toml`.
- **Clients:** one list for the CRM and invoicing.
- **Alerts:** one setting for all apps. Slack, Discord or any JSON webhook.
- **JSON API** under `/api` for everything the pages do.

It is one program with one database file. The pages are HTML and CSS made by Rust, with no JavaScript.

## Run it on Windows

You need [Rust](https://rustup.rs) and nothing else. The first build downloads the right toolchain and takes a few minutes.

```powershell
cargo run --release
```

Open <http://127.0.0.1:8080> and create the admin account.

## Run it on Linux

The Linux build has not been tested yet. It needs a C compiler, `pkg-config` and the OpenSSL headers.

```sh
RUSTUP_TOOLCHAIN=stable cargo run --release
```

## Set it up for a client

1. Copy this repository.
2. Edit `client.toml`: name, colours, time zone, and which apps are on.
3. Replace `branding/logo.svg`.
4. Start it and create the admin account **before** the site is reachable from the internet. Until then, the first visitor could create it.
5. Put it behind a web server that provides HTTPS, pass on the original `Host` header, and set `secure_cookies = true`.

Back up the `data` folder while the program is stopped. It holds everything.

## Add another app

1. Create a folder in `src/apps`, using one of the others as the example.
2. Add its switch and settings to `src/config.rs` and `client.toml`.
3. Connect it in `src/apps/mod.rs`, the only file that knows all apps.
4. Add it to `examples/split.rs` to give it its own repository too:

```powershell
cargo run --example split -- crm ../rust-crm
```

[ROADMAP.md](ROADMAP.md) lists what comes next.

## Test it

```powershell
cargo test
```

The tests start the real server on a free port and use it like a browser would.

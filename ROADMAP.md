# Roadmap: everything in Rust

The goal is a Rust version of each project below, on top of this starter.

**How each one is built:** its main features are written fresh in Rust, one working slice at a time. Source code is not copied or translated from the original, because a translation stays under the original license. Projects marked † have licenses with extra limits, so check them before reusing any of their code, names or logos.

A first version covers the features named here, not everything the original does.

## Done

Each of these also has its own repository, linked in the [README](README.md).

| Inspired by | First version |
|---|---|
| Uptime Kuma | Website and port checks, history, outages, alerts, public status page |
| changedetection.io | Page versions, comparison, page parts, ignored lines, alerts |
| Invoice Ninja † | Clients, invoices, PDF, part payments, client links, spreadsheet export |
| Twenty † | People, clients, deal board, notes, follow-ups, won deal to invoice |
| Dub † | Short links, QR codes, clicks per day, devices and sources |
| Listmonk † | Lists, confirmed sign-up, newsletters, unsubscribe, refused addresses |
| Formbricks † | Surveys by link, five kinds of questions, results, spreadsheet export |
| Typebot † | Chats that ask one question at a time, branches, unfinished answers, alerts |
| Documenso † | Send a PDF by email, collect signatures, signature page, declined and cancelled |
| Chatwoot † | Website chat, shared inbox, saved answers, notes, answers by email |
| Frappe HR † | Staff records, leave requests and approval, calendar, working hours, spreadsheets |
| InvenTree | Items, places, QR labels, parts lists, low-stock warnings, purchase orders |
| Paperless-ngx † | Upload, photos and scanner folder, reading scans, full-text search, rules, private papers |
| Postiz † | Calendar, Bluesky, Mastodon, Telegram, Discord, reminders for other networks, pictures, approval |
| Metabase † | Excel, CSV and Google Sheets, charts without formulas, boards, sharing by link |
| Traccar | Vehicles on a live map from phones and two kinds of trackers, trips, places, alerts, sharing |
| ActivityWatch † | Time per program, window and project on Windows, time by hand, reports, spreadsheet export |
| Activepieces † | Flows with ten kinds of steps, web addresses, times, feeds, checks, loops, waiting, tables, history |
| Firecrawl †, Scrapling | Whole websites as Markdown, tables from repeated parts by clicking, spreadsheets, one address for programs |
| Browser Use | Tasks in plain words in Chrome or Edge, pictures of every step, approval before sending, answers as tables, repeats |
| Treg | Services behind one key, limits per minute, day and month, costs, answers used again, tools for AI assistants |
| OpenSEO, Elmo | 25 checks of a whole website, search words from Google, answers of AI assistants, report by link, repeats, alerts |
| Agent Reach | Posts and questions from eight open places, weekly summary with links, page for clients, tools for AI assistants |
| Dify † | Answers from files and websites with sources, open questions, tools, website chat, limits, one address for programs |
| Open Notebook, DeepTutor | Notebooks with sources, answers and lessons, notes from documents, practice cards that come back in time, progress |
| Docling | Text, tables and lists from PDF, scans and Office files, one list from a whole folder, one address for programs |
| Presenton | Slides from a text or a document in the company's design, as PowerPoint and PDF |
| OpenMausBot | AI helpers with a job, notes, files and routines, chats with several of them, a yes before emails and unknown addresses |
| Pipecat | Answers phone calls by voice through Twilio, notes requests, connects to a person, practice in writing |
| WhisperX, Voice Studio † | Recordings as text with speakers and times, subtitles, translation to English, English voice-overs, all on the own computer |
| OpenShorts, OpenMontage †, HyperFrames | Clips with subtitles from long videos, videos from scenes with photos, music and a computer voice, all on the own computer |
| Text-to-CAD | Parts for 3D printing and cutting from a description or a draft, checks, prices, drawings, page for customers |
| Frigate | Network cameras: live picture, recordings, visits by people, vehicles and animals, areas, messages |
| ComfyUI † | The same steps for many photos: cut out, backgrounds, light, words, logo, larger, and pictures painted by AI on the own computer |

## About AI models

The app around each AI model can be all Rust. The models themselves are data files, and the fastest programs that run them are often C++ underneath.

## No rewrite needed

| Project | Why |
|---|---|
| Impeccable | Already mostly Rust |
| Security Audit Skill, Knowledge Work Plugins, Financial Services | Mainly written instructions for AI agents, not apps |

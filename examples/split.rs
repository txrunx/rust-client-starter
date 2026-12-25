//! Makes a standalone project with only the chosen app, from the files in this repository:
//!
//!     cargo run --example split -- uptime ../rust-uptime-monitor
//!
//! Run it again to pass fixes on. It replaces the files it knows, so make
//! client changes in a copy, not in a project this tool writes to.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

struct Product {
    /// Which folders of `src/apps` it has. The first one is the main one.
    apps: &'static [&'static str],
    title: &'static str,
    intro: &'static str,
}

const PRODUCTS: [Product; 34] = [
    Product { apps: &["pictures"], title: "Rust Picture Studio", intro: "The same look for all product photos: cut out, new backgrounds, light, words and logo, and pictures painted by AI, all on your own computer. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["uptime"], title: "Rust Uptime Monitor", intro: "Know when a website or server goes down, before the customers do. One small Rust program with a web dashboard, sign-in, alerts and a public status page." },
    Product { apps: &["changes"], title: "Rust Page Tracker", intro: "Get told when a web page changes: prices, stock, job lists, rules or tenders. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["invoices"], title: "Rust Invoicing", intro: "Clients, invoices, PDFs and payments in one small Rust program with a web dashboard and sign-in." },
    Product { apps: &["links"], title: "Rust Short Links", intro: "Short links and QR codes that you can redirect later, with click counts. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["news"], title: "Rust Newsletters", intro: "Newsletters for people who asked for them: lists, confirmed sign-up, sending and unsubscribe. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["surveys"], title: "Rust Surveys", intro: "Ask people a few questions by link and see the results: ratings, choices and written answers. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["chats"], title: "Rust Chat Forms", intro: "Forms that ask one question at a time, like a chat, for quote requests, bookings and first questions. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["signing"], title: "Rust Document Signing", intro: "Send a PDF to people and collect their signatures, with a signature page as proof. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["inbox"], title: "Rust Shared Inbox", intro: "A chat for your website and one inbox where the team answers together. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["staff"], title: "Rust Staff Records", intro: "Staff records, leave requests and working hours. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["stock"], title: "Rust Stock Keeping", intro: "Know what you have, where it is and what to order next. One small Rust program with a web dashboard, sign-in, QR labels and alerts." },
    Product { apps: &["archive"], title: "Rust Document Archive", intro: "Find any paper by the words in it: PDFs, photos and scans, read on your own computer. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["posts"], title: "Rust Social Planner", intro: "Plan social posts in a calendar and publish them on several networks at the right time. One small Rust program with a web dashboard, sign-in and alerts." },
    Product { apps: &["charts"], title: "Rust Sheet Charts", intro: "Turn Excel files and Google Sheets into charts that stay up to date, and share them by link. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["fleet"], title: "Rust Vehicle Map", intro: "See where your vehicles are, with trips, stops, places and alerts, from phones and built-in trackers. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["mytime"], title: "Rust Computer Time", intro: "See where the time at your computer goes, sorted into projects, with hours for your invoices. One small Rust program for Windows that keeps everything on your own computer." },
    Product { apps: &["flows"], title: "Rust Automations", intro: "Work that runs by itself: when an order, a form or some news comes in, the steps you drew do the rest. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["webtext"], title: "Rust Website Reader", intro: "Turn websites into clean text and tables, for chatbots, moving content or lists of products. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["browse"], title: "Rust Browser Helper", intro: "An AI helper that does tasks on websites in a real browser, and asks you before it sends, buys or deletes anything. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["gateway"], title: "Rust API Gateway", intro: "One key for many paid services: your programs and AI assistants share them with limits, costs and a list of every call. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["seo"], title: "Rust SEO Audit", intro: "Check how well a website can be found: 25 checks with what to do, search words from Google, and what AI assistants say about the business. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["slides"], title: "Rust Slide Maker", intro: "Turn a few words, a text or a document into slides in the design of the company, as PowerPoint and PDF. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["convert"], title: "Rust Document Reader", intro: "Turn PDFs, scans and Office files into clean text and tables, and a folder of them into one list. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["study"], title: "Rust Study Notebook", intro: "Ask your own documents, let the AI write notes from them, and practise with cards. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["bots"], title: "Rust Company Assistant", intro: "A chat that answers questions from your own documents and shows its sources, for your website or your team. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["team"], title: "Rust AI Team", intro: "AI helpers with their own job, notes, files and routines that you chat with. They ask before anything is sent. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["phone"], title: "Rust Phone Assistant", intro: "An AI voice that answers your phone, notes what callers want and connects them to a person. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["video"], title: "Rust Video Studio", intro: "Short clips with subtitles from long videos, and videos made from texts, photos and a computer voice, all on your own computer. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["cams"], title: "Rust Camera Watch", intro: "Network cameras in the browser: live pictures, recordings, and a message when a person comes, not when a branch moves. Everything on your own computer. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["cad"], title: "Rust Part Maker", intro: "Parts for 3D printing and cutting from a description or a ready-made start, with sizes, checks, prices, drawings and a page where customers choose their size. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["speech"], title: "Rust Speech Studio", intro: "Recordings as text with times and speakers, subtitles, and texts read aloud, all on your own computer. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["topics"], title: "Rust Topic Watch", intro: "See what people say and ask about a topic on open networks and forums, with a weekly summary, and let AI assistants search and read there. One small Rust program with a web dashboard and sign-in." },
    Product { apps: &["crm", "invoices"], title: "Rust CRM", intro: "Contacts, deals, follow-ups and invoices in one small Rust program with a web dashboard and sign-in." },
];

const APPS: [&str; 34] = ["pictures", "cams", "cad", "video", "bots", "speech", "phone", "team", "study", "convert", "slides", "gateway", "browse", "uptime", "changes", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts", "fleet", "mytime", "flows", "seo", "topics", "webtext", "crm", "invoices"];

/// Parts that several apps share: the name, who uses it, and its files.
const SHARED: [(&str, &[&str], &[&str]); 34] = [
    ("fetched", &["pictures", "cams", "video", "speech"], &["fetched"]),
    ("uploads", &["pictures", "video", "speech"], &["uploads"]),
    ("letters", &["pictures", "cad", "video"], &["letters"]),
    ("speech_kit", &["video", "speech"], &["speech_kit"]),
    ("ears", &["video", "speech"], &["ears"]),
    ("voice", &["video", "speech"], &["voice"]),
    ("sound", &["video", "speech"], &["sound"]),
    ("media", &["pictures", "cams", "video", "speech"], &["media"]),
    ("addresses", &["bots", "team"], &["addresses"]),
    ("rich", &["study", "team"], &["rich"]),
    ("shelf", &["bots", "study"], &["shelf", "shelf_pages"]),
    ("cited", &["bots", "study"], &["cited"]),
    ("document", &["team", "slides", "bots", "study"], &["document"]),
    ("packed", &["team", "slides", "bots", "study", "convert"], &["packed"]),
    ("eyes", &["convert", "archive"], &["eyes"]),
    ("passages", &["bots", "study"], &["passages"]),
    ("words", &["slides", "convert", "bots", "study", "archive"], &["words"]),
    ("markdown", &["team", "slides", "convert", "bots", "study", "topics", "webtext"], &["markdown"]),
    ("feed", &["topics", "flows"], &["feed"]),
    ("ai", &["cad", "video", "phone", "team", "slides", "convert", "bots", "study", "browse", "seo", "topics"], &["ai"]),
    ("picture", &["pictures", "cams", "video", "slides", "convert", "archive", "posts"], &["picture"]),
    ("paper", &["cad", "slides", "invoices", "signing"], &["paper"]),
    ("alerts", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "bots", "gateway", "seo", "topics", "browse", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "posts"], &["alerts"]),
    ("robots", &["bots", "study", "seo", "topics", "webtext"], &["robots"]),
    ("website", &["team", "slides", "convert", "bots", "study", "seo", "topics", "webtext"], &["website"]),
    ("web", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"], &["web"]),
    ("jobs", &["cad", "video", "team", "slides", "convert", "bots", "study", "browse", "seo", "topics", "webtext", "uptime", "changes", "charts"], &["jobs"]),
    ("public_web", &["team", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "changes", "charts"], &["public_web"]),
    ("mail", &["team", "flows", "news", "signing", "inbox"], &["mail"]),
    ("clock", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "uptime", "changes", "crm", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"], &["clock"]),
    ("clients", &["crm", "invoices"], &["clients"]),
    ("money", &["cad", "crm", "invoices", "stock", "charts"], &["money"]),
    ("qr", &["links", "stock"], &["qr"]),
    ("export", &["pictures", "cams", "video", "speech", "phone", "convert", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "staff", "stock", "archive", "charts"], &["export"]),
];

/// Functions in shared files that are only there for some apps.
const HELPERS: [(&str, &str, &[&str]); 128] = [
    ("src/uploads.rs", "pub fn kind_of(", &["video", "speech"]),
    ("src/picture.rs", "pub fn open_clear(", &["pictures"]),
    ("src/sound.rs", "fn faster_speech_is_shorter", &["speech"]),
    ("src/sound.rs", "fn faster_speech_is_not_higher", &["speech"]),
    ("src/voice.rs", "fn words_can_be_said_in_another_way", &["speech"]),
    ("src/sound.rs", "pub fn stretch(", &["speech"]),
    ("src/voice.rs", "pub fn respell(", &["speech"]),
    ("src/media.rs", "pub fn with_player(", &["cams", "video", "speech"]),
    ("src/apps/mod.rs", "pub fn stop(", &["cams"]),
    ("src/ai.rs", "pub async fn ask(", &["cad", "video", "team", "slides", "convert", "bots", "study", "browse", "seo", "topics"]),
    ("src/export.rs", "pub fn quoted(", &["speech", "phone", "convert", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "staff", "stock", "archive", "charts"]),
    ("src/export.rs", "pub enum Cell<", &["speech", "phone", "convert", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "staff", "stock", "archive", "charts"]),
    ("src/export.rs", "pub fn csv_file<", &["speech", "phone", "convert", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "staff", "stock", "archive", "charts"]),
    ("src/export.rs", "pub fn file(", &["pictures", "cams", "video", "convert", "speech"]),
    ("src/sound.rs", "pub fn part(", &["video"]),
    ("src/export.rs", "pub fn stem(", &["pictures", "video", "convert", "speech"]),
    ("src/ai.rs", "pub fn quick(", &["phone"]),
    ("src/ai.rs", "pub async fn listen(", &["phone"]),
    ("src/markdown.rs", "pub fn title_and_text(", &["team", "slides", "convert", "bots", "study", "topics"]),
    ("src/robots.rs", "pub sitemaps: ", &["seo", "webtext"]),
    ("src/robots.rs", "let mut sitemaps", &["seo", "webtext"]),
    ("src/robots.rs", "if key == \"sitemap\"", &["seo", "webtext"]),
    ("src/robots.rs", "rules.sitemaps = ", &["seo", "webtext"]),
    ("src/website.rs", "pub fn base(", &["team", "bots", "study", "seo", "topics", "webtext"]),
    ("src/picture.rs", "pub fn small(", &["pictures", "archive", "posts"]),
    ("src/picture.rs", "pub fn jpg(", &["pictures", "cams", "video", "slides", "archive", "posts"]),
    ("src/website.rs", "pub fn addresses(", &["seo", "webtext"]),
    ("src/website.rs", "pub fn plain(", &["bots", "study", "seo", "webtext"]),
    ("src/website.rs", "pub fn host_of(", &["bots", "study", "seo", "webtext"]),
    ("src/website.rs", "pub fn is_file(", &["bots", "study", "seo", "webtext"]),
    ("src/ai.rs", "pub fn shaped(", &["cad", "video", "slides", "convert", "study", "topics"]),
    ("src/feed.rs", "impl Item {", &["flows"]),
    ("src/website.rs", "pub fn links(", &["bots", "study", "webtext"]),
    ("src/clock.rs", "pub fn time(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "crm", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/clock.rs", "fn times_follow_the_client_time_zone", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "crm", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/picture.rs", "pub fn fit(", &["pictures", "video", "slides", "posts"]),
    ("src/picture.rs", "fn a_noisy_picture", &["pictures", "video", "slides", "posts"]),
    ("src/qr.rs", "pub fn png(", &["links"]),
    ("src/qr.rs", "const PNG_SQUARE", &["links"]),
    ("src/qr.rs", "mod tests {", &["links"]),
    ("src/money.rs", "pub const RATE_DECIMALS", &["invoices"]),
    ("src/money.rs", "pub fn sums<", &["crm", "invoices"]),
    ("src/money.rs", "pub fn currency_select(", &["crm", "invoices"]),
    ("src/money.rs", "pub const QUANTITY_DECIMALS", &["crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn parse(", &["crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn short(", &["crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn show(", &["cad", "crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn grouped(", &["cad", "crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn divide(", &["crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn amount(", &["crm", "invoices", "stock"]),
    ("src/money.rs", "pub fn currency_decimals(", &["crm", "invoices", "stock"]),
    ("src/money.rs", "mod tests {", &["crm", "invoices", "stock"]),
    ("src/date.rs", "pub fn days_after(", &["study", "topics", "mytime", "fleet", "charts"]),
    ("src/date.rs", "pub fn start_ms(", &["cams", "flows", "mytime", "fleet", "staff", "posts"]),
    ("src/date.rs", "pub fn weekday(", &["phone", "team", "flows", "mytime", "staff", "posts", "charts"]),
    ("src/date.rs", "pub fn month_start(", &["mytime", "staff", "posts", "charts"]),
    ("src/auth.rs", "pub fn accounts(", &["study", "staff"]),
    ("src/auth.rs", "pub fn is_account(", &["staff"]),
    ("src/config.rs", "pub websites: Vec<String>,", &["bots", "chats", "inbox", "charts"]),
    ("src/config.rs", "fn check_websites(", &["bots", "chats", "inbox", "charts"]),
    ("src/config.rs", "config.server.check_websites()", &["bots", "chats", "inbox", "charts"]),
    ("client.toml", "websites = ", &["bots", "chats", "inbox", "charts"]),
    ("src/ui.rs", "pub fn framed(", &["bots", "chats", "inbox", "charts"]),
    ("src/input.rs", "pub fn text(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/input.rs", "pub fn required(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "webtext", "flows", "mytime", "fleet", "crm", "invoices", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/web.rs", "pub fn explain(", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "changes"]),
    ("src/web.rs", "pub fn decode(", &["team", "slides", "convert", "bots", "study", "seo", "topics", "webtext", "changes"]),
    ("src/input.rs", "pub fn clock_minutes(", &["cams", "phone", "team", "flows", "mytime"]),
    ("src/alerts.rs", "crate::apps::heard(", &["flows"]),
    ("src/apps/mod.rs", "pub fn heard(", &["flows"]),
    ("src/apps/mod.rs", "pub fn events(", &["flows"]),
    ("src/input.rs", "pub fn email(", &["cad", "team", "flows", "crm", "invoices", "news", "signing", "inbox", "staff", "stock"]),
    ("src/input.rs", "pub fn date(", &["cams", "mytime", "fleet", "crm", "invoices", "links", "staff", "archive", "charts"]),
    ("src/input.rs", "pub fn select_id(", &["cams", "mytime", "crm", "invoices", "staff", "stock"]),
    ("src/input.rs", "pub fn search_box(", &["speech", "crm", "invoices", "links", "news", "stock"]),
    ("src/input.rs", "pub fn check_url(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "links", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("src/date.rs", "pub fn minus_days(", &["gateway", "mytime", "fleet", "links", "staff", "posts", "charts"]),
    ("src/apps/mod.rs", "pub fn finish(", &["cams", "mytime", "links"]),
    ("src/ui.rs", "pub fn site(", &["cad", "slides", "convert", "bots", "gateway", "seo", "topics", "webtext", "flows", "fleet", "links", "surveys", "chats", "signing", "inbox", "stock", "charts"]),
    ("src/config.rs", "pub enum Security", &["team", "flows", "news", "signing", "inbox"]),
    ("src/config.rs", "pub site: String,", &["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("src/config.rs", "fn is_site(", &["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("src/ui.rs", "pub fn badge(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "uptime", "changes", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "crm", "invoices"]),
    ("src/paper.rs", "pub const WIDTH", &["invoices", "signing"]),
    ("src/paper.rs", "pub const HEIGHT", &["invoices", "signing"]),
    ("src/paper.rs", "pub const LEFT", &["invoices", "signing"]),
    ("src/paper.rs", "pub const RIGHT", &["invoices", "signing"]),
    ("src/paper.rs", "pub const LAST_LINE", &["invoices", "signing"]),
    ("src/paper.rs", "pub const BLACK", &["invoices", "signing"]),
    ("src/paper.rs", "pub const GRAY", &["invoices", "signing"]),
    ("src/paper.rs", "pub struct Canvas", &["invoices", "signing"]),
    ("src/paper.rs", "impl Canvas {", &["invoices", "signing"]),
    ("src/paper.rs", "use pdf_writer::", &["cad", "invoices", "signing"]),
    ("src/paper.rs", "pub fn rgb(", &["slides", "invoices", "signing"]),
    ("src/paper.rs", "pub fn right(", &["invoices"]),
    ("src/ui.rs", "pub fn stat(", &["video", "speech", "phone", "convert", "study", "gateway", "seo", "webtext", "mytime", "fleet", "uptime", "changes", "links", "news", "surveys", "chats", "crm", "invoices", "inbox", "staff", "stock"]),
    ("src/paper.rs", "pub fn script(", &["signing"]),
    ("src/web.rs", "pub async fn read_body(", &["team", "convert", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "archive", "posts", "charts"]),
    ("src/web.rs", "use reqwest::", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/web.rs", "pub fn builder(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/web.rs", "pub fn open_client(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/config.rs", "impl Server {", &["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("src/config.rs", "config.server.check()", &["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("client.toml", "site = ", &["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]),
    ("src/clock.rs", "pub fn duration(", &["cams", "phone", "browse", "fleet", "uptime", "changes", "inbox"]),
    ("src/ui.rs", "pub fn checkbox(", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "seo", "topics", "browse", "webtext", "flows", "fleet", "uptime", "changes", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("src/ui.rs", "pub fn textarea(", &["cad", "phone", "team", "slides", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "changes", "crm", "invoices", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "archive"]),
    ("src/ui.rs", "pub fn date(mut self)", &["cams", "mytime", "crm", "invoices", "links", "staff", "archive", "posts"]),
    ("src/ui.rs", "pub fn number(mut self", &["cams", "cad", "phone", "gateway", "browse", "seo", "webtext", "fleet", "uptime", "invoices", "staff", "stock"]),
    ("src/config.rs", "pub struct Material {", &["cad"]),
    ("src/apps/invoices/mod.rs", "pub use pages::link;", &["crm"]),
    ("src/apps/invoices/mod.rs", "pub fn status_for_write(", &["crm"]),
    ("src/apps/invoices/mod.rs", "pub fn default_currency(", &["crm"]),
    ("src/apps/invoices/pages.rs", "pub fn link(", &["crm"]),
    ("src/auth.rs", "pub fn editors(", &["crm", "inbox"]),
    ("src/auth.rs", "pub fn is_editor(", &["team", "crm", "inbox"]),
    ("src/apps/mod.rs", "pub fn client_sections(", &["crm", "invoices"]),
    ("src/apps/mod.rs", "pub fn release_client(", &["crm", "invoices"]),
    ("src/public_web.rs", "pub fn public_builder(", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "pub fn public_client(", &["team", "bots", "study", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "pub fn literal_is_private(", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "fn unusual_spellings_of_an_address", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "struct PublicOnly;", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "impl Resolve for", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "use crate::web::builder;", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "use reqwest::", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/public_web.rs", "use std::sync::Arc;", &["team", "bots", "study", "gateway", "seo", "topics", "webtext", "flows", "changes", "charts"]),
    ("src/apps/mod.rs", "pub fn tidy(", &["pictures", "cams", "video", "speech", "phone", "team", "convert", "bots", "gateway", "browse", "flows", "mytime", "fleet", "uptime", "news", "chats"]),
];

/// Dependencies that only some apps need.
const DEPENDENCIES: [(&str, &[&str]); 41] = [
    ("retina", &["cams"]),
    ("ab_glyph", &["pictures", "cad", "video"]), ("manifold-rust", &["cad"]), ("rusty_aac", &["video"]), ("rusty_h264", &["cams", "video"]), ("rusty_h265", &["cams", "video"]), ("rusty_vp9", &["video"]),
    ("misaki-rs", &["video", "speech"]), ("rten-generate", &["video", "speech"]), ("rten-tensor", &["pictures", "cams", "video", "speech"]), ("rustfft", &["video", "speech"]), ("symphonia", &["cams", "video", "speech"]), ("symphonia-opus", &["video", "speech"]),
    ("base64", &["pictures", "cams", "phone"]), ("hmac", &["phone"]), ("sha1", &["phone"]),
    ("anthropic", &["cad", "video", "phone", "team", "slides", "convert", "bots", "study", "browse", "seo", "topics"]), ("tokio-tungstenite", &["phone", "browse"]), ("futures-util", &["pictures", "cams", "video", "speech", "phone", "browse"]),
    ("lopdf", &["signing"]), ("calamine", &["team", "slides", "convert", "bots", "study", "charts"]), ("csv", &["convert", "seo", "charts"]), ("zip", &["pictures", "cad", "team", "slides", "convert", "bots", "study", "seo", "webtext", "charts"]),
    ("hayro", &["convert", "archive"]), ("image", &["pictures", "cams", "cad", "video", "slides", "convert", "archive", "posts"]), ("unicode-segmentation", &["posts"]), ("ocrs", &["convert", "archive"]), ("pdf-extract", &["team", "slides", "bots", "study", "archive"]), ("rten", &["pictures", "cams", "video", "speech", "convert", "archive"]),
    ("quick-xml", &["team", "slides", "convert", "bots", "study", "topics", "flows"]), ("lettre", &["team", "flows", "news", "signing", "inbox"]), ("pulldown-cmark", &["team", "study", "news"]),
    ("qrcodegen", &["links", "stock"]), ("png", &["links"]), ("rqrr", &["links"]), ("url", &["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "links", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]),
    ("scraper", &["team", "slides", "convert", "bots", "study", "seo", "topics", "webtext", "changes"]), ("ego-tree", &["team", "slides", "convert", "bots", "study", "seo", "topics", "webtext", "changes"]), ("similar", &["changes"]),
    ("encoding_rs", &["cad", "team", "slides", "convert", "bots", "study", "seo", "topics", "webtext", "changes", "invoices", "signing", "charts"]), ("pdf-writer", &["cad", "slides", "invoices", "signing"]),
];

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Removes the lines that match, and the whole block when such a line opens one.
fn drop_lines(text: &str, matches: impl Fn(&str) -> bool) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut closing: Option<usize> = None;
    for line in text.lines() {
        if let Some(depth) = closing {
            if indent(line) == depth && line.trim_start().starts_with('}') {
                closing = None;
            }
            continue;
        }
        if matches(line) {
            // Comments and attributes right above belong to it.
            while out.last().is_some_and(|l| l.trim_start().starts_with("///") || l.trim_start().starts_with("#[")) {
                out.pop();
            }
            if line.trim_end().ends_with('{') {
                closing = Some(indent(line));
            }
            continue;
        }
        // Don't leave two empty lines, or one right after an opening brace.
        if line.is_empty() && out.last().is_none_or(|l| l.is_empty() || l.ends_with('{')) {
            continue;
        }
        out.push(line);
    }
    out.join("\n") + "\n"
}

/// Takes one part of a list like `{alerts, clients, App}` out.
fn drop_import(text: &str, name: &str) -> String {
    text.lines().map(|l| if l.starts_with("use crate::{") { l.replace(&format!("{name}, "), "") } else { l.to_owned() } + "\n").collect()
}

fn mentions(line: &str, name: &str) -> bool {
    let line = line.trim_start();
    let type_name = name[..1].to_uppercase() + &name[1..];
    let starts = [
        format!("pub mod {name};"), format!("mod {name};"), format!("pub {name}: "), format!("{name}: "), format!("self.{name},"),
        format!("config.{name}."), format!("{name}::"), format!("pub fn use_{name}("), format!("pub struct {type_name} {{"),
        format!("impl {type_name} {{"), format!("impl Default for {type_name} {{"), format!("{name} = "),
    ];
    starts.iter().any(|s| line.starts_with(s))
        || line.contains(&format!("({name}::")) || line.contains(&format!(" {name}::"))
        || line.contains(&format!(".apps.{name} {{")) || line.contains(&format!(".apps.use_{name}() {{"))
}

/// Removes a `[section]` from a settings file.
fn drop_section(text: &str, name: &str) -> String {
    let head = format!("[{name}]");
    let kept: Vec<&str> = text.split("\n\n").filter(|part| !part.trim_start().starts_with(&head)).collect();
    kept.join("\n\n").trim_end().to_owned() + "\n"
}

/// The text of one `## heading` in a guide, heading included.
fn section<'a>(guide: &'a str, heading: &str) -> &'a str {
    let start = guide.find(&format!("## {heading}\n")).unwrap_or_else(|| panic!("the guide has no section {heading:?}"));
    let end = guide[start + 3..].find("\n## ").map_or(guide.len(), |i| start + 3 + i);
    guide[start..end].trim_end()
}

fn readme(product: &Product) -> String {
    let guide = std::fs::read_to_string("README.md").unwrap();
    let mut out = format!("# {}\n\n{}\n", product.title, product.intro);
    for app in product.apps {
        let own = std::fs::read_to_string(format!("src/apps/{app}/README.md")).unwrap();
        if product.apps.len() > 1 && *app != product.apps[0] {
            out += &format!("\n# Included: {app}\n");
        }
        out += &format!("\n{}\n", own.trim_end());
    }
    for heading in ["Run it on Windows", "Run it on Linux", "Set it up for a client", "Test it"] {
        out += &format!("\n{}\n", section(&guide, heading));
    }
    out + "\n## More apps\n\nThis project is made from [rust-client-starter](https://github.com/txrunx/rust-client-starter), which has all apps together in one dashboard.\n"
}

fn git_files(folder: &Path) -> Vec<String> {
    let out = Command::new("git").arg("-C").arg(folder).args(["ls-files", "--cached", "--others", "--exclude-standard"]).output().unwrap();
    String::from_utf8(out.stdout).unwrap().lines().map(str::to_owned).collect()
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [name, target] = arguments.as_slice() else { panic!("usage: split <app> <folder>") };
    let product = PRODUCTS.iter().find(|p| p.apps[0] == name).expect("no such app");
    let target = Path::new(target);
    let used = |users: &[&str]| users.iter().any(|u| product.apps.contains(u));

    let mut gone: Vec<&str> = APPS.into_iter().filter(|a| !product.apps.contains(a)).collect();
    let mut skip: BTreeSet<String> = ["ROADMAP.md", "README.md", "examples/split.rs"].map(String::from).into();
    // Only the library for cameras needs help to find parts of Windows.
    if !used(&["cams"]) { skip.insert("build.rs".into()); }
    for (name, users, files) in SHARED {
        if !used(users) {
            gone.push(name);
            skip.extend(files.iter().map(|f| format!("src/{f}.rs")));
        }
    }
    let modules: Vec<&str> = SHARED.iter().filter(|s| !used(s.1)).flat_map(|s| s.2.iter().copied()).collect();
    let has_jobs = used(&["pictures", "cams", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "mytime", "fleet", "uptime", "changes", "links", "news", "signing", "inbox", "archive", "posts", "charts"]);
    let has_tables = has_jobs || used(&["surveys", "chats", "staff", "stock"]);
    let calls_out = used(&["pictures", "cams", "cad", "video", "speech", "phone", "team", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "uptime", "changes", "chats", "signing", "inbox", "staff", "stock", "archive", "posts", "charts"]);
    let own_guides = product.apps.iter().map(|a| std::fs::read_to_string(format!("src/apps/{a}/README.md")).unwrap()).collect::<String>();

    // Only a repository, or a new folder, is written to; its old files go first.
    if target.exists() {
        assert!(target.join(".git").exists(), "{} exists and is not a repository", target.display());
        for file in git_files(target) {
            let _ = std::fs::remove_file(target.join(file));
        }
    }
    for file in git_files(Path::new(".")) {
        let is_gone_app = APPS.iter().any(|a| gone.contains(a) && file.starts_with(&format!("src/apps/{a}/")));
        let is_other_picture = file.starts_with("docs/") && !own_guides.contains(&file);
        if skip.contains(&file) || (file.starts_with("src/letters/") && !used(&["pictures", "cad", "video"])) || is_gone_app || is_other_picture || file.ends_with("README.md") {
            continue;
        }
        let to = target.join(&file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        let Ok(mut text) = std::fs::read_to_string(&file) else {
            std::fs::copy(&file, &to).unwrap();
            continue;
        };
        for (_, start, _) in HELPERS.iter().filter(|(at, _, users)| *at == file && !used(users)) {
            text = drop_lines(&text, |l| l.trim_start().starts_with(start));
        }
        match file.as_str() {
            "src/apps/mod.rs" | "src/config.rs" => {
                for name in &gone {
                    text = drop_import(&drop_lines(&text, |l| mentions(l, name)), name);
                }
                if !has_jobs {
                    let unused = ["pub struct Running", "impl Running", "pub fn start_jobs("];
                    text = drop_lines(&text, |l| unused.iter().any(|u| l.starts_with(u)));
                }
                if product.apps == ["gateway"] {
                    text = drop_lines(&text, |l| l.starts_with("pub fn start_jobs("));
                }
                if !has_tables {
                    text = drop_lines(&text, |l| l.starts_with("pub fn create_tables("));
                }
                // Parameters that only a missing app needed.
                if !used(&["bots", "chats", "inbox", "charts"]) {
                    text = text.replace(", websites: vec![] }", " }");
                }
                if !used(&["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "links", "news", "surveys", "chats", "signing", "inbox", "staff", "stock", "posts", "charts"]) {
                    text = text.replace(", site: String::new() }", " }");
                }
                if !used(&["pictures", "cad", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "gateway", "browse", "seo", "topics", "webtext", "flows", "fleet", "changes", "news", "signing", "inbox"]) {
                    text = text.replace("pub fn new(config: &Config)", "pub fn new(_: &Config)");
                }
                if product.apps == ["flows"] && file == "src/apps/mod.rs" {
                    let start = text.find("    let mut events = Vec::new();").expect("the list of events");
                    let end = start + text[start..].find("    events\n}").unwrap();
                    text.replace_range(start..end + "    events\n".len(), "    Vec::new()\n");
                    text = text.replace("pub fn events(config: &Config)", "pub fn events(_: &Config)");
                }
                if !product.apps.contains(&"crm") {
                    text = text.replace("app: &App, user: &User, client", "app: &App, _: &User, client");
                }
            }
            "src/export.rs" if ["study", "convert", "phone"].contains(&product.apps[0]) => {
                text = text.replace("    /// Written as it is, so only for values this program made itself.\n    Plain(String),\n", "").replace(", Cell::Plain(p) => p }", " }");
            }
            "src/robots.rs" if !used(&["seo", "webtext"]) => {
                text = text.replace("        let mut rules = ours.unwrap_or(everyone);\n        rules\n", "        ours.unwrap_or(everyone)\n");
            }
            "src/main.rs" => {
                if !used(&["cams"]) {
                    text = text.replace("            apps::stop(&running);\n", "").replace("    let running = app.clone();\n", "").replace("with_graceful_shutdown(async move {", "with_graceful_shutdown(async {");
                }
                for name in &modules {
                    text = drop_lines(&text, |l| l == format!("mod {name};"));
                }
                if !used(&["pictures", "cams", "video", "speech", "phone", "team", "convert", "bots", "gateway", "browse", "flows", "mytime", "fleet", "uptime", "news", "chats"]) {
                    text = text.replace(".and_then(|_| apps::tidy(&app))", "");
                }
                if product.apps == ["gateway"] {
                    text = drop_lines(&text, |l| l.trim_start().starts_with("apps::start_jobs(app);"));
                }
                if !used(&["cams", "links", "mytime"]) {
                    text = text.replace("axum::serve(listener, router(app.clone()))", "axum::serve(listener, router(app))");
                    text = text.replace("        .map_err(|e| e.to_string())?;\n    apps::finish(&app).map_err(|e| e.message)?;\n    Ok(())\n", "        .map_err(|e| e.to_string())\n");
                }
                if !calls_out {
                    text = drop_lines(&text, |l| ["pub http: ", "http: web::"].iter().any(|u| l.trim_start().starts_with(u)));
                }
                if !has_tables {
                    text = text.replace("auth::create_tables(w)?;\n        apps::create_tables(w)\n", "auth::create_tables(w)\n");
                }
                if !has_jobs {
                    let unused = ["pub apps: apps::Running,", "let apps = apps::", "apps,", "apps::start_jobs(app);"];
                    text = drop_lines(&text, |l| unused.iter().any(|u| l.trim_start().starts_with(u)));
                    text = text.replace("/// Starts each app's own jobs, and tidies up every hour.", "/// Tidies up every hour.");
                }
            }
            // Only some tests look inside the program.
            "src/tests.rs" if product.apps == ["charts"] || (!has_jobs && !used(&["crm", "invoices", "staff"])) => {
                text = drop_lines(&text, |l| l.trim_start() == "pub app: App,");
                text = text.replace("router(app.clone())", "router(app)").replace("Server { url, app, folder }", "Server { url, folder }");
            }
            "client.toml" => {
                for name in &gone {
                    text = drop_lines(&drop_section(&text, name), |l| l.starts_with(&format!("{name} = ")));
                }
            }
            "Cargo.toml" => {
                let package = product.title.to_lowercase().replace(' ', "-");
                text = text.replace("name = \"client-starter\"", &format!("name = \"{package}\""));
                let about = text.lines().find(|l| l.starts_with("description = ")).unwrap().to_owned();
                text = text.replace(&about, &format!("description = {:?}", product.intro));
                for (name, _) in DEPENDENCIES.iter().filter(|d| !used(d.1)) {
                    text = drop_lines(&text, |l| l.starts_with(&format!("{name} = ")));
                }
                if !used(&["cams", "video"]) {
                    text = drop_lines(&text, |l| l.starts_with("package.rusty_") || l.starts_with("# Pictures of a video"));
                }
                if !used(&["video"]) {
                    text = drop_lines(&text, |l| l.starts_with("package.rusty_aac"));
                }
                // The cameras only read films in their tests.
                if !used(&["video", "speech"]) {
                    text = drop_lines(&text, |l| l.starts_with("symphonia = "));
                    if used(&["cams"]) { text = text.replace("[dev-dependencies]\n", "[dev-dependencies]\nsymphonia = { version = \"0.6\", default-features = false, features = [\"isomp4\"] }\n"); }
                }
                if !used(&["mytime"]) {
                    text = drop_lines(&text, |l| l.starts_with("[target.") || l.starts_with("windows-sys = "));
                }
                // Without the browser helper, only the tests open these connections.
                if !used(&["browse"]) {
                    for name in ["futures-util = ", "tokio-tungstenite = "].into_iter().filter(|n| !(used(&["pictures", "cams", "video", "speech"]) && n.starts_with("futures-util"))) {
                        let Some(line) = text.lines().find(|l| l.starts_with(name)).map(str::to_owned) else { continue };
                        text = drop_lines(&text, |l| l == line).replace("[dev-dependencies]\n", &format!("[dev-dependencies]\n{line}\n"));
                    }
                }
                if !used(&["phone"]) {
                    text = text.replace("[\"multipart\", \"ws\"]", "[\"multipart\"]");
                }
                let features: Vec<_> = [("mmap", used(&["pictures"])), ("random", used(&["video", "speech"]))].into_iter().filter(|f| f.1).map(|f| format!("\"{}\"", f.0)).collect();
                let rten = if features.is_empty() { "rten = \"0.28\"".to_owned() } else { format!("rten = {{ version = \"0.28\", features = [{}] }}", features.join(", ")) };
                text = text.replace("rten = { version = \"0.28\", features = [\"mmap\", \"random\"] }", &rten);
                if !used(&["fleet"]) {
                    text = text.replace("\"io-util\", ", "");
                }
                if !used(&["pictures", "video", "speech", "phone", "team", "slides", "convert", "bots", "study", "seo", "signing", "archive", "posts", "charts"]) {
                    text = text.replace("\"json\", \"multipart\"", "\"json\"");
                    text = text.replace("features = [\"multipart\", \"ws\"]", "features = [\"ws\"]").replace("axum = { version = \"0.8\", features = [\"multipart\"] }", "axum = \"0.8\"");
                }
                if !calls_out {
                    let line = text.lines().find(|l| l.starts_with("reqwest = ")).unwrap().to_owned();
                    text = drop_lines(&text, |l| l == line).replace("[dev-dependencies]\n", &format!("[dev-dependencies]\n{line}\n"));
                }
                if let Some(rest) = text.trim_end().strip_suffix("[dev-dependencies]") {
                    text = rest.trim_end().to_owned() + "\n";
                }
            }
            _ => {}
        }
        std::fs::write(to, text).unwrap();
    }
    std::fs::write(target.join("README.md"), readme(product)).unwrap();
    // The compiler knows best which imports are left over.
    let fix = Command::new("cargo").args(["fix", "--quiet", "--allow-no-vcs", "--allow-dirty", "--tests"]).current_dir(target).status().unwrap();
    assert!(fix.success(), "the new project doesn't compile");
    println!("{} is in {}", product.title, target.display());
}

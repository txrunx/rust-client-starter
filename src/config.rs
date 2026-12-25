use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Everything that changes from one client to the next, read from `client.toml`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub client: Client,
    #[serde(default)]
    pub colors: Colors,
    #[serde(default)]
    pub server: Server,
    #[serde(default)]
    pub apps: Apps,
    #[serde(default)]
    pub uptime: Uptime,
    #[serde(default)]
    pub changes: Changes,
    #[serde(default)]
    pub news: News,
    #[serde(default)]
    pub mail: Mail,
    #[serde(default)]
    pub crm: Crm,
    #[serde(default)]
    pub stock: Stock,
    #[serde(default)]
    pub archive: Archive,
    #[serde(default)]
    pub posts: Posts,
    #[serde(default)]
    pub charts: Charts,
    #[serde(default)]
    pub fleet: Fleet,
    #[serde(default)]
    pub mytime: Mytime,
    #[serde(default)]
    pub flows: Flows,
    #[serde(default)]
    pub webtext: Webtext,
    #[serde(default)]
    pub gateway: Gateway,
    #[serde(default)]
    pub seo: Seo,
    #[serde(default)]
    pub topics: Topics,
    #[serde(default)]
    pub study: Study,
    #[serde(default)]
    pub convert: Convert,
    #[serde(default)]
    pub slides: Slides,
    #[serde(default)]
    pub team: Team,
    #[serde(default)]
    pub phone: Phone,
    #[serde(default)]
    pub speech: Speech,
    #[serde(default)]
    pub video: Video,
    #[serde(default)]
    pub cad: Cad,
    #[serde(default)]
    pub cams: Cams,
    #[serde(default)]
    pub pictures: Pictures,
    #[serde(default)]
    pub bots: Bots,
    #[serde(default)]
    pub ai: Ai,
    #[serde(default)]
    pub browse: Browse,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Client {
    pub name: String,
    #[serde(default)]
    pub tagline: String,
    /// Image path, relative to the settings file.
    pub logo: Option<PathBuf>,
    /// Time zone for dates on the pages, like "+05:30".
    #[serde(default)]
    pub utc_offset: UtcOffset,
}

/// Minutes ahead of UTC.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(try_from = "String")]
pub struct UtcOffset(pub i64);

impl TryFrom<String> for UtcOffset {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        let bad = || format!("utc_offset must look like +05:30, got {text:?}");
        let (sign, rest) = match text.as_bytes().first() {
            Some(b'+') => (1, &text[1..]),
            Some(b'-') => (-1, &text[1..]),
            _ => return Err(bad()),
        };
        let (hours, minutes) = rest.split_once(':').ok_or_else(bad)?;
        let digits = |s: &str| if s.len() == 2 { s.parse::<u8>().ok() } else { None };
        match (digits(hours), digits(minutes)) {
            (Some(h), Some(m)) if h <= 14 && m < 60 => Ok(Self(sign * (i64::from(h) * 60 + i64::from(m)))),
            _ => Err(bad()),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Colors {
    pub primary: String,
    pub sidebar: String,
}

impl Default for Colors {
    fn default() -> Self {
        Self { primary: "#2563eb".into(), sidebar: "#101828".into() }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    pub address: String,
    pub data_file: PathBuf,
    /// Turn on when the site is served over HTTPS.
    pub secure_cookies: bool,
    /// The address people type, like "https://example.com". Used in links that leave this site.
    pub site: String,
    /// Other websites that may show the public chat pages inside their own.
    pub websites: Vec<String>,
}

/// "https://example.com", without anything after the name.
fn is_site(address: &str) -> bool {
    let host = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://")).unwrap_or("");
    !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c))
}

impl Server {
    fn check(&self) -> Result<(), String> {
        if self.site.is_empty() || is_site(&self.site) { return Ok(()) }
        Err("server.site must look like https://example.com, with nothing after the name".into())
    }

    fn check_websites(&self) -> Result<(), String> {
        match self.websites.iter().find(|w| !is_site(w)) {
            Some(wrong) => Err(format!("server.websites: {wrong:?} must look like https://example.com, with nothing after the name")),
            None => Ok(()),
        }
    }
}

impl Default for Server {
    fn default() -> Self {
        Self { address: "127.0.0.1:8080".into(), data_file: "data/app.redb".into(), secure_cookies: false, site: String::new(), websites: vec![] }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Apps {
    pub uptime: bool,
    pub changes: bool,
    pub links: bool,
    pub news: bool,
    pub surveys: bool,
    pub chats: bool,
    pub signing: bool,
    pub inbox: bool,
    pub staff: bool,
    pub stock: bool,
    pub archive: bool,
    pub posts: bool,
    pub charts: bool,
    pub fleet: bool,
    pub mytime: bool,
    pub flows: bool,
    pub webtext: bool,
    pub browse: bool,
    pub gateway: bool,
    pub seo: bool,
    pub topics: bool,
    pub study: bool,
    pub convert: bool,
    pub slides: bool,
    pub team: bool,
    pub phone: bool,
    pub speech: bool,
    pub video: bool,
    pub cad: bool,
    pub cams: bool,
    pub pictures: bool,
    pub bots: bool,
    pub invoices: bool,
    pub crm: bool,
}

impl Apps {
    pub fn use_clients(&self) -> bool {
        let users = [
            self.crm,
            self.invoices,
        ];
        users.contains(&true)
    }

    pub fn use_alerts(&self) -> bool {
        let users = [
            self.uptime,
            self.team,
            self.phone,
            self.speech,
            self.video,
            self.cad,
            self.cams,
            self.pictures,
            self.changes,
            self.chats,
            self.signing,
            self.inbox,
            self.staff,
            self.stock,
            self.posts,
            self.fleet,
            self.flows,
            self.browse,
            self.gateway,
            self.seo,
            self.topics,
            self.bots,
        ];
        users.contains(&true)
    }
}

impl Default for Apps {
    fn default() -> Self {
        Self {
            uptime: true,
            changes: true,
            links: true,
            news: true,
            surveys: true,
            chats: true,
            signing: true,
            inbox: true,
            staff: true,
            stock: true,
            archive: true,
            posts: true,
            charts: true,
            fleet: true,
            mytime: true,
            flows: true,
            webtext: true,
            browse: true,
            gateway: true,
            seo: true,
            topics: true,
            study: true,
            convert: true,
            slides: true,
            team: true,
            phone: true,
            speech: true,
            video: true,
            cad: true,
            cams: true,
            pictures: true,
            bots: true,
            invoices: true,
            crm: true,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Charts {
    /// Lets editors read tables from addresses inside the server's own network.
    pub allow_private_addresses: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fleet {
    /// Where built-in trackers connect, like "0.0.0.0:5023". Empty is off.
    pub gt06: String,
    pub teltonika: String,
    /// The map server, with {z}, {x} and {y} for the piece of the map.
    pub tiles: String,
    /// Whose map it is. Map makers ask for this under every map.
    pub tiles_by: String,
    /// Positions older than this are deleted.
    pub keep_days: u64,
    /// Miles instead of kilometres.
    pub miles: bool,
}

impl Default for Fleet {
    fn default() -> Self {
        Self {
            gt06: String::new(), teltonika: String::new(), tiles: "https://tile.openstreetmap.org/{z}/{x}/{y}.png".into(),
            tiles_by: "© OpenStreetMap contributors".into(), keep_days: 90, miles: false,
        }
    }
}

impl Fleet {
    fn check(&self) -> Result<(), String> {
        for address in [&self.gt06, &self.teltonika] {
            if !address.is_empty() && address.parse::<std::net::SocketAddr>().is_err() {
                return Err(format!("fleet: {address:?} must look like 0.0.0.0:5023"));
            }
        }
        if !self.tiles.starts_with("http") || ["{z}", "{x}", "{y}"].iter().any(|part| !self.tiles.contains(part)) {
            return Err("fleet.tiles must be an address with {z}, {x} and {y} in it".into());
        }
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("fleet.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mytime {
    /// Without mouse and keyboard for this long, nobody is there.
    pub away_minutes: u64,
    /// What was recorded before that is deleted.
    pub keep_days: u32,
}

impl Default for Mytime {
    fn default() -> Self {
        Self { away_minutes: 3, keep_days: 365 }
    }
}

impl Mytime {
    fn check(&self) -> Result<(), String> {
        if !(1..=120).contains(&self.away_minutes) { return Err("mytime.away_minutes must be between 1 and 120".into()) }
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("mytime.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gateway {
    /// Lets services be inside the server's own network.
    pub allow_private_addresses: bool,
    /// The list of calls is kept this long. The totals stay longer.
    pub keep_days: u64,
    /// Stands before every cost.
    pub currency: String,
}

impl Default for Gateway {
    fn default() -> Self {
        Self { allow_private_addresses: false, keep_days: 30, currency: "$".into() }
    }
}

impl Gateway {
    fn check(&self) -> Result<(), String> {
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("gateway.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Seo {
    /// Lets websites inside the server's own network be checked.
    pub allow_private_addresses: bool,
    /// Between two pages of a website.
    pub pause_ms: u64,
    /// Whether the AI may search the web. An AI of your own often can't.
    pub search_web: bool,
    /// What one web search costs, in US dollars.
    pub search_price: f64,
    /// Questions stop when a round has cost this much, in US dollars.
    pub most_cost: f64,
}

impl Default for Seo {
    fn default() -> Self {
        Self { allow_private_addresses: false, pause_ms: 500, search_web: true, search_price: 0.01, most_cost: 5.0 }
    }
}

impl Seo {
    fn check(&self) -> Result<(), String> {
        if self.pause_ms > 60_000 { return Err("seo.pause_ms must be 60000 at most".into()) }
        if self.search_price >= 0.0 && self.most_cost > 0.0 { Ok(()) } else { Err("seo.search_price and seo.most_cost can't be below 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Topics {
    /// Lets feeds and pages inside the server's own network be read.
    pub allow_private_addresses: bool,
    /// The servers of these networks that are searched.
    pub mastodon: String,
    pub lemmy: String,
    /// Plays all places in tests.
    #[cfg(test)]
    pub pretend: String,
}

impl Default for Topics {
    fn default() -> Self {
        Self {
            allow_private_addresses: false,
            mastodon: "https://mastodon.social".into(),
            lemmy: "https://lemmy.world".into(),
            #[cfg(test)]
            pretend: String::new(),
        }
    }
}

impl Topics {
    fn check(&self) -> Result<(), String> {
        let is_good = |url: &str| url.starts_with("https://") && !url.ends_with('/') && !url[8..].contains('/');
        if is_good(&self.mastodon) && is_good(&self.lemmy) { Ok(()) } else { Err("topics.mastodon and topics.lemmy must look like https://example.com".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bots {
    /// Lets websites and tools inside the server's own network be used.
    pub allow_private_addresses: bool,
    /// Conversations are deleted so many days after the last question.
    pub keep_days: u64,
}

impl Default for Bots {
    fn default() -> Self {
        Self { allow_private_addresses: false, keep_days: 90 }
    }
}

impl Bots {
    fn check(&self) -> Result<(), String> {
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("bots.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Study {
    /// Lets websites inside the server's own network be read.
    pub allow_private_addresses: bool,
    /// Questions, notes and sets of cards that one person can ask for in a day.
    pub most_per_day: u32,
    /// What the AI may cost for all notebooks together, in US dollars.
    pub most_per_month: f64,
}

impl Default for Study {
    fn default() -> Self {
        Self { allow_private_addresses: false, most_per_day: 100, most_per_month: 50.0 }
    }
}

impl Study {
    fn check(&self) -> Result<(), String> {
        if self.most_per_day > 0 && self.most_per_month > 0.0 { Ok(()) } else { Err("study.most_per_day and study.most_per_month must be more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Convert {
    /// Documents are deleted after this many days. 0 keeps them.
    pub keep_days: u64,
    /// What the AI may cost for filling in lists, in US dollars.
    pub most_per_month: f64,
}

impl Default for Convert {
    fn default() -> Self {
        Self { keep_days: 0, most_per_month: 50.0 }
    }
}

impl Convert {
    fn check(&self) -> Result<(), String> {
        if self.keep_days <= 3650 && self.most_per_month > 0.0 { Ok(()) } else { Err("convert.keep_days must be 3650 at most, and convert.most_per_month more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Slides {
    /// What the AI may cost for writing slides, in US dollars.
    pub most_per_month: f64,
}

impl Default for Slides {
    fn default() -> Self {
        Self { most_per_month: 50.0 }
    }
}

impl Slides {
    fn check(&self) -> Result<(), String> {
        if self.most_per_month > 0.0 { Ok(()) } else { Err("slides.most_per_month must be more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Team {
    /// Lets helpers read pages inside your network.
    pub allow_private_addresses: bool,
    /// Chats are deleted after this many days without a new message. 0 keeps them.
    pub keep_days: u64,
    /// What the AI may cost for one answer, in US dollars.
    pub most_per_answer: f64,
    /// And for all helpers together.
    pub most_per_month: f64,
}

impl Default for Team {
    fn default() -> Self {
        Self { allow_private_addresses: false, keep_days: 0, most_per_answer: 2.0, most_per_month: 50.0 }
    }
}

impl Team {
    fn check(&self) -> Result<(), String> {
        if self.keep_days <= 3650 && self.most_per_answer > 0.0 && self.most_per_month > 0.0 { Ok(()) } else { Err("team.keep_days must be 3650 at most, and the highest costs more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Phone {
    /// Calls are deleted after this many days. 0 keeps them.
    pub keep_days: u64,
    /// The assistant says goodbye after this time.
    pub most_minutes: u64,
    /// What the AI may cost, in US dollars.
    pub most_per_month: f64,
}

impl Default for Phone {
    fn default() -> Self {
        Self { keep_days: 90, most_minutes: 10, most_per_month: 50.0 }
    }
}

impl Phone {
    fn check(&self) -> Result<(), String> {
        if self.keep_days <= 3650 && (1..=60).contains(&self.most_minutes) && self.most_per_month > 0.0 { Ok(()) } else { Err("phone.keep_days must be 3650 at most, phone.most_minutes 1 to 60, and phone.most_per_month more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Speech {
    /// Recordings and voice-overs are deleted after this many days. 0 keeps them.
    pub keep_days: u64,
    /// The longest recording.
    pub most_minutes: u64,
    /// The largest file.
    pub most_megabytes: usize,
}

impl Default for Speech {
    fn default() -> Self {
        Self { keep_days: 0, most_minutes: 120, most_megabytes: 500 }
    }
}

impl Speech {
    fn check(&self) -> Result<(), String> {
        if self.keep_days <= 3650 && (1..=300).contains(&self.most_minutes) && (1..=4000).contains(&self.most_megabytes) { Ok(()) } else { Err("speech.keep_days must be 3650 at most, speech.most_minutes 1 to 300, and speech.most_megabytes 1 to 4000".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Video {
    /// Videos, and the long ones that clips are cut from, are deleted after this many days. 0 keeps them.
    pub keep_days: u64,
    /// The longest video that clips can be cut from.
    pub most_minutes: u64,
    /// The largest file.
    pub most_megabytes: usize,
    /// The longest video that is made.
    pub most_film_minutes: u64,
    /// What the AI may cost, in US dollars.
    pub most_per_month: f64,
}

impl Default for Video {
    fn default() -> Self {
        Self { keep_days: 0, most_minutes: 180, most_megabytes: 2000, most_film_minutes: 10, most_per_month: 50.0 }
    }
}

impl Video {
    fn check(&self) -> Result<(), String> {
        if self.keep_days <= 3650 && (1..=600).contains(&self.most_minutes) && (1..=4000).contains(&self.most_megabytes) && (1..=30).contains(&self.most_film_minutes) && self.most_per_month > 0.0 { Ok(()) } else { Err("video.keep_days must be 3650 at most, video.most_minutes 1 to 600, video.most_megabytes 1 to 4000, video.most_film_minutes 1 to 30, and video.most_per_month more than 0".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pictures {
    /// Sets are deleted after this many days. 0 keeps them.
    pub keep_days: u64,
    /// How many photos a set can have.
    pub most_photos: usize,
    /// All photos of a set together.
    pub most_megabytes: usize,
    /// Another computer that paints, like "http://192.168.1.20:7860". Empty paints on this one.
    pub server: String,
}

impl Default for Pictures {
    fn default() -> Self {
        Self { keep_days: 0, most_photos: 100, most_megabytes: 500, server: String::new() }
    }
}

impl Pictures {
    fn check(&self) -> Result<(), String> {
        if !self.server.is_empty() && !self.server.starts_with("http://") && !self.server.starts_with("https://") { return Err("pictures.server must begin with http:// or https://".into()) }
        if self.keep_days <= 3650 && (1..=1000).contains(&self.most_photos) && (1..=4000).contains(&self.most_megabytes) { Ok(()) } else { Err("pictures.keep_days must be 3650 at most, pictures.most_photos 1 to 1000, and pictures.most_megabytes 1 to 4000".into()) }
    }
}

/// What the 3D printer can do, and what parts cost.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cad {
    /// Room in the printer: width, depth and height in millimetres.
    pub bed: [f64; 3],
    /// Thinner walls get a warning, in millimetres.
    pub thinnest_wall: f64,
    /// Cubic millimetres that the printer makes in a second.
    pub speed: f64,
    pub currency: String,
    /// For preparing each piece.
    pub start_price: f64,
    pub hour_price: f64,
    /// What the AI may cost, in US dollars.
    pub most_per_month: f64,
    pub materials: Vec<Material>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    /// Grams in a cubic centimetre.
    pub density: f64,
    /// For a kilogram.
    pub price: f64,
}

impl Default for Cad {
    fn default() -> Self {
        let materials = [("PLA", 1.24, 20.0), ("PETG", 1.27, 22.0), ("ABS", 1.04, 22.0), ("TPU (soft)", 1.21, 35.0)].map(|(name, density, price)| Material { name: name.into(), density, price });
        Self { bed: [220.0, 220.0, 250.0], thinnest_wall: 1.2, speed: 8.0, currency: "EUR".into(), start_price: 5.0, hour_price: 3.0, most_per_month: 50.0, materials: materials.into() }
    }
}

impl Cad {
    fn check(&self) -> Result<(), String> {
        let is_price = |v: f64| (0.0..=1e6).contains(&v);
        if !self.bed.iter().all(|v| (10.0..=5000.0).contains(v)) || !(0.1..=20.0).contains(&self.thinnest_wall) || !(0.1..=1000.0).contains(&self.speed) || self.most_per_month <= 0.0 { return Err("cad.bed must be 10 to 5000 mm, cad.thinnest_wall 0.1 to 20, cad.speed 0.1 to 1000, and cad.most_per_month more than 0".into()) }
        if !is_price(self.start_price) || !is_price(self.hour_price) || crate::money::decimals(&self.currency).is_none() { return Err("cad.currency must be a currency like EUR, and prices can't be less than 0".into()) }
        if self.materials.is_empty() || !self.materials.iter().all(|m| !m.name.is_empty() && (0.01..=30.0).contains(&m.density) && is_price(m.price)) { return Err("cad.materials needs at least one material with a name, a density of 0.01 to 30 and a price".into()) }
        Ok(())
    }
}

/// What cameras keep.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cams {
    /// Where films and pictures go. Empty: next to the data file.
    pub folder: PathBuf,
    /// Films and pictures of visits are deleted after this many days, unless somebody keeps them.
    pub keep_visits: u32,
    /// Everything else, for cameras that record all the time.
    pub keep_recordings: u32,
    /// For all cameras together. The oldest films go first.
    pub most_gigabytes: u32,
    /// Looks faster, and misses more. For computers with many cameras.
    pub is_quick: bool,
}

impl Default for Cams {
    fn default() -> Self { Self { folder: PathBuf::new(), keep_visits: 14, keep_recordings: 3, most_gigabytes: 20, is_quick: false } }
}

impl Cams {
    fn check(&self) -> Result<(), String> {
        let is_days = |d: u32| (1..=3650).contains(&d);
        if is_days(self.keep_visits) && is_days(self.keep_recordings) && (1..=100_000).contains(&self.most_gigabytes) { Ok(()) } else { Err("cams.keep_visits and cams.keep_recordings must be 1 to 3650 days, and cams.most_gigabytes 1 to 100000".into()) }
    }
}

/// The AI. Its key comes from the environment variable ANTHROPIC_API_KEY, or AI_KEY for another server.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    pub model: String,
    /// How long it thinks: low, medium, high, xhigh or max.
    pub effort: String,
    /// Another server that understands the same requests. Empty is Claude.
    pub base_url: String,
    /// US dollars per million tokens.
    pub price_in: f64,
    pub price_cached: f64,
    pub price_out: f64,
}

impl Default for Ai {
    fn default() -> Self {
        Self { model: "claude-opus-5-6".into(), effort: "medium".into(), base_url: String::new(), price_in: 4.0, price_cached: 0.2, price_out: 20.0 }
    }
}

impl Ai {
    fn check(&self) -> Result<(), String> {
        if self.model.trim().is_empty() { return Err("ai.model must not be empty".into()) }
        if !["low", "medium", "high", "xhigh", "max"].contains(&self.effort.as_str()) { return Err("ai.effort must be low, medium, high, xhigh or max".into()) }
        if [self.price_in, self.price_cached, self.price_out].iter().any(|p| !(0.0..=10_000.0).contains(p)) { return Err("The prices in [ai] must be 0 or more".into()) }
        if self.base_url.is_empty() || self.base_url.starts_with("http://") || self.base_url.starts_with("https://") { Ok(()) } else { Err("ai.base_url must start with http:// or https://".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Browse {
    /// The program file of Chrome, Edge or Chromium. Empty looks in the usual places.
    pub browser: PathBuf,
    /// Lets the helper open addresses inside the server's own network.
    pub allow_private_addresses: bool,
    /// The history of finished runs is deleted after this.
    pub keep_days: u64,
    /// A run stops when the AI has cost this much, in US dollars.
    pub most_cost: f64,
}

impl Default for Browse {
    fn default() -> Self {
        Self { browser: PathBuf::new(), allow_private_addresses: false, keep_days: 30, most_cost: 2.0 }
    }
}

impl Browse {
    fn check(&self) -> Result<(), String> {
        if !(1..=3650).contains(&self.keep_days) { return Err("browse.keep_days must be between 1 and 3650".into()) }
        if (0.01..=1000.0).contains(&self.most_cost) { Ok(()) } else { Err("browse.most_cost must be between 0.01 and 1000".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Webtext {
    /// Lets editors read addresses inside the server's own network.
    pub allow_private_addresses: bool,
    /// The pause between two pages of a website.
    pub pause_ms: u64,
}

impl Default for Webtext {
    fn default() -> Self {
        Self { allow_private_addresses: false, pause_ms: 1000 }
    }
}

impl Webtext {
    fn check(&self) -> Result<(), String> {
        if self.pause_ms <= 60_000 { Ok(()) } else { Err("webtext.pause_ms must be 60000 at most".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Flows {
    /// Lets editors call addresses inside the server's own network.
    pub allow_private_addresses: bool,
    /// The history of finished runs is deleted after this time.
    pub keep_days: u64,
}

impl Default for Flows {
    fn default() -> Self {
        Self { allow_private_addresses: false, keep_days: 30 }
    }
}

impl Flows {
    fn check(&self) -> Result<(), String> {
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("flows.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Uptime {
    pub public_status_page: bool,
    pub keep_days: u64,
}

impl Default for Uptime {
    fn default() -> Self {
        Self { public_status_page: false, keep_days: 90 }
    }
}

impl Uptime {
    fn check(&self) -> Result<(), String> {
        if (1..=3650).contains(&self.keep_days) { Ok(()) } else { Err("uptime.keep_days must be between 1 and 3650".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    /// How many versions of each page to keep.
    pub keep_versions: usize,
    /// Lets people track pages inside the server's own network and read them here.
    pub allow_private_addresses: bool,
}

impl Default for Changes {
    fn default() -> Self {
        Self { keep_versions: 50, allow_private_addresses: false }
    }
}

impl Changes {
    fn check(&self) -> Result<(), String> {
        if (2..=1000).contains(&self.keep_versions) { Ok(()) } else { Err("changes.keep_versions must be between 2 and 1000".into()) }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct News {
    /// Printed under every newsletter. Many countries require the sender's postal address.
    pub address: String,
    pub per_minute: u32,
}

impl Default for News {
    fn default() -> Self {
        Self { address: String::new(), per_minute: 60 }
    }
}

impl News {
    fn check(&self) -> Result<(), String> {
        if (1..=1000).contains(&self.per_minute) { Ok(()) } else { Err("news.per_minute must be between 1 and 1000".into()) }
    }
}

/// How to send email. The password comes from the environment variable MAIL_PASSWORD.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mail {
    pub server: String,
    pub port: u16,
    pub security: Security,
    pub user: String,
    /// Like "Harbor Café <hello@example.com>".
    pub from: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    Starttls,
    Tls,
    /// Only for a mail server on this computer.
    None,
}

impl Default for Mail {
    fn default() -> Self {
        Self { server: String::new(), port: 587, security: Security::Starttls, user: String::new(), from: String::new() }
    }
}

impl Mail {
    fn check(&self) -> Result<(), String> {
        if self.security == Security::None && !["", "localhost", "127.0.0.1", "::1"].contains(&self.server.as_str()) {
            return Err("mail.security can only be \"none\" for a mail server on this computer".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Crm {
    /// The steps an open deal goes through, in order.
    pub stages: Vec<String>,
}

impl Default for Crm {
    fn default() -> Self {
        Self { stages: ["New", "Contacted", "Proposal sent", "Negotiation"].map(String::from).into() }
    }
}

impl Crm {
    fn check(&self) -> Result<(), String> {
        let stages = &self.stages;
        let is_good = |(i, s): (usize, &String)| s.trim() == s && (1..=30).contains(&s.chars().count()) && !stages[..i].contains(s);
        if (1..=8).contains(&stages.len()) && stages.iter().enumerate().all(is_good) { return Ok(()) }
        Err("crm.stages must be 1 to 8 different names of at most 30 characters".into())
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Archive {
    /// Files put in this folder are added by themselves. Empty is off.
    pub folder: PathBuf,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Posts {
    /// Posts by editors wait until an admin says yes.
    pub approval: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Stock {
    /// For the prices of items and orders.
    pub currency: String,
}

impl Default for Stock {
    fn default() -> Self {
        Self { currency: "USD".into() }
    }
}

impl Stock {
    fn check(&self) -> Result<(), String> {
        if crate::money::decimals(&self.currency).is_some() { return Ok(()) }
        Err(format!("stock.currency: {:?} is not a known currency code like USD", self.currency))
    }
}

pub struct Logo {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if config.client.name.trim().is_empty() {
            return Err("client.name must not be empty".into());
        }
        for (key, value) in [("primary", &config.colors.primary), ("sidebar", &config.colors.sidebar)] {
            let hex = value.strip_prefix('#').unwrap_or("");
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!("colors.{key} must look like #2563eb, got {value:?}"));
            }
        }
        config.uptime.check()?;
        config.changes.check()?;
        config.server.check()?;
        config.news.check()?;
        config.server.check_websites()?;
        config.mail.check()?;
        config.crm.check()?;
        config.stock.check()?;
        config.fleet.check()?;
        config.mytime.check()?;
        config.flows.check()?;
        config.webtext.check()?;
        config.gateway.check()?;
        config.seo.check()?;
        config.topics.check()?;
        config.study.check()?;
        config.convert.check()?;
        config.slides.check()?;
        config.team.check()?;
        config.phone.check()?;
        config.speech.check()?;
        config.video.check()?;
        config.cad.check()?;
        config.cams.check()?;
        config.pictures.check()?;
        config.bots.check()?;
        config.ai.check()?;
        config.browse.check()?;
        Ok(config)
    }

    /// Reads the file and makes its relative paths relative to its own folder.
    pub fn load(path: &Path) -> Result<(Self, Option<Logo>), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut config = Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let folder = path.parent().unwrap_or(Path::new(""));
        config.server.data_file = folder.join(&config.server.data_file);
        let logo = match &config.client.logo {
            None => None,
            Some(file) => Some(Logo::load(&folder.join(file))?),
        };
        Ok((config, logo))
    }
}

impl Logo {
    fn load(path: &Path) -> Result<Self, String> {
        let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let content_type = match extension.as_str() {
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            _ => return Err(format!("client.logo must be svg, png, jpg or webp: {}", path.display())),
        };
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read logo {}: {e}", path.display()))?;
        Ok(Self { content_type, bytes })
    }
}

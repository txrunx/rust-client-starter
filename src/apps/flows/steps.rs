//! What a flow is made of: a start and a tree of steps.

use super::*;

const MOST_STEPS: usize = 100;
const MOST_NESTED: usize = 4;
pub const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "when", rename_all = "lowercase")]
pub enum Start {
    /// Only when someone presses the button.
    Hand,
    /// Something is sent to the flow's own web address.
    Web,
    Every { minutes: u64 },
    /// `days` begins on Monday.
    Daily { at: String, days: [bool; 7] },
    /// Something new in a news feed, once for each item.
    Feed { url: String, minutes: u64 },
    /// Another app of this dashboard has news.
    Event { event: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Never changes, because other steps use it: {{step3.title}}.
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub name: String,
    /// Go on with the next step when this one fails.
    #[serde(default)]
    pub go_on: bool,
    #[serde(flatten)]
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Action {
    Request { method: String, url: String, #[serde(default)] headers: String, #[serde(default)] body: String, #[serde(default)] kind: Body },
    Message { to: alerts::Format, url: String, text: String },
    Email { to: String, subject: String, text: String },
    /// Makes values for later steps, one per line: "name = text".
    Set { values: String },
    Check { left: String, test: Test, #[serde(default)] right: String, #[serde(default)] yes: Vec<Step>, #[serde(default)] no: Vec<Step> },
    Each { list: String, #[serde(default)] steps: Vec<Step> },
    Wait { minutes: u64 },
    /// Adds a row to a table of this app. One value per line: "column = text".
    Row { table: String, values: String },
    /// Looks for a row, so nothing is done twice.
    Find { table: String, column: String, value: String },
    Stop,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Body {
    #[default]
    Json,
    /// One field per line: "name = text".
    Form,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Test { Is, Not, Has, Hasnt, Filled, Empty, More, Less }

impl Test {
    pub const ALL: [(&str, &str); 8] = [
        ("is", "is"), ("not", "is not"), ("has", "contains"), ("hasnt", "doesn't contain"),
        ("filled", "has a value"), ("empty", "is empty"), ("more", "is more than"), ("less", "is less than"),
    ];

    pub fn passes(self, left: &Value, right: &Value) -> std::result::Result<bool, String> {
        let (a, b) = (fill::text_of(left), fill::text_of(right));
        let (a, b) = (a.trim().to_lowercase(), b.trim().to_lowercase());
        let is_empty = a.is_empty() || a == "[]" || a == "{}";
        let number = |text: &str| text.parse::<f64>().map_err(|_| format!("\"{}\" is not a number", short(text, 40)));
        Ok(match self {
            // 5 and 5.0 are the same number.
            Test::Is | Test::Not => (a == b || matches!((a.parse::<f64>(), b.parse::<f64>()), (Ok(x), Ok(y)) if x == y)) == (self == Test::Is),
            Test::Has => a.contains(&b),
            Test::Hasnt => !a.contains(&b),
            Test::Filled => !is_empty,
            Test::Empty => is_empty,
            Test::More => number(&a)? > number(&b)?,
            Test::Less => number(&a)? < number(&b)?,
        })
    }
}

/// The kinds of steps, for the page where one is chosen: name in the address, title and what it is for.
pub const KINDS: [(&str, &str, &str); 10] = [
    ("message", "Send a chat message", "To Slack or Discord"),
    ("email", "Send an email", "To you, a customer or a colleague"),
    ("request", "Call a web address", "Read or send data to another program"),
    ("row", "Add a row to a table", "Keep what happened, for Excel too"),
    ("find", "Look in a table", "To do nothing twice"),
    ("check", "Check something", "Two ways to go on: yes and no"),
    ("each", "Repeat for each", "The same steps for everything in a list"),
    ("wait", "Wait", "Minutes, hours or days"),
    ("set", "Prepare values", "Put texts together for later steps"),
    ("stop", "Stop here", "End the flow"),
];

/// A step of this kind with nothing filled in.
pub fn empty(kind: &str) -> Option<Action> {
    let s = String::new;
    Some(match kind {
        "message" => Action::Message { to: alerts::Format::Slack, url: s(), text: s() },
        "email" => Action::Email { to: s(), subject: s(), text: s() },
        "request" => Action::Request { method: "GET".into(), url: s(), headers: s(), body: s(), kind: Body::Json },
        "row" => Action::Row { table: s(), values: s() },
        "find" => Action::Find { table: s(), column: s(), value: s() },
        "check" => Action::Check { left: s(), test: Test::Is, right: s(), yes: vec![], no: vec![] },
        "each" => Action::Each { list: s(), steps: vec![] },
        "wait" => Action::Wait { minutes: 60 },
        "set" => Action::Set { values: s() },
        "stop" => Action::Stop,
        _ => return None,
    })
}

impl Action {
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Request { .. } => "request", Action::Message { .. } => "message", Action::Email { .. } => "email", Action::Set { .. } => "set",
            Action::Check { .. } => "check", Action::Each { .. } => "each", Action::Wait { .. } => "wait", Action::Row { .. } => "row",
            Action::Find { .. } => "find", Action::Stop => "stop",
        }
    }

    pub fn title(&self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self.kind()).map_or("", |k| k.1)
    }

    /// One line that says what it does.
    pub fn about(&self) -> String {
        match self {
            // The address of a chat is as good as a password.
            Action::Message { text, .. } => text.clone(),
            Action::Email { to, subject, .. } => format!("{to}: {subject}"),
            Action::Request { method, url, .. } => format!("{method} {}", url.split('?').next().unwrap_or("")),
            Action::Row { table, .. } => format!("Table \"{table}\""),
            Action::Find { table, column, value } => format!("\"{table}\": {column} is {value}"),
            Action::Check { left, test, right, .. } => {
                let test_name = Test::ALL.iter().find(|t| json!(t.0) == json!(test)).map_or("", |t| t.1);
                format!("{left} {test_name} {}", if matches!(test, Test::Filled | Test::Empty) { "" } else { right })
            }
            Action::Each { list, .. } => list.clone(),
            Action::Wait { minutes } => length(*minutes),
            Action::Set { values } => values.lines().filter_map(|l| l.split_once('=')).map(|l| l.0.trim()).collect::<Vec<_>>().join(", "),
            Action::Stop => String::new(),
        }
    }

    pub fn lists(&self) -> Vec<&Vec<Step>> {
        match self {
            Action::Check { yes, no, .. } => vec![yes, no],
            Action::Each { steps, .. } => vec![steps],
            _ => vec![],
        }
    }

    fn lists_mut(&mut self) -> Vec<&mut Vec<Step>> {
        match self {
            Action::Check { yes, no, .. } => vec![yes, no],
            Action::Each { steps, .. } => vec![steps],
            _ => vec![],
        }
    }

    /// Takes over the steps inside when only the fields were edited.
    pub fn with_steps_of(mut self, old: &Action) -> Self {
        if self.kind() == old.kind() {
            for (new, old) in self.lists_mut().into_iter().zip(old.lists()) { new.clone_from(old); }
        }
        self
    }

    fn check(&self) -> Result<()> {
        let filled = |text: &str, label: &str, max: usize| required(text, label, max).map(|_| ());
        match self {
            Action::Request { method, url, headers, body, kind } => {
                if !METHODS.contains(&method.as_str()) { return Err(AppError::invalid("Choose a method")) }
                address(url)?;
                for line in headers.lines().filter(|l| !l.trim().is_empty()) {
                    let (name, _) = line.split_once(':').ok_or_else(|| AppError::invalid("Write each header like \"Name: value\""))?;
                    if reqwest::header::HeaderName::try_from(name.trim()).is_err() { return Err(AppError::invalid(format!("\"{}\" can't be the name of a header", name.trim()))) }
                }
                text(headers, "Headers", 5000)?;
                text(body, "Content", 50_000)?;
                match kind {
                    Body::Json if !body.trim().is_empty() => { serde_json::from_str::<Value>(body).map_err(|e| AppError::invalid(format!("The content is not valid JSON: {e}. Values need quotes too, like {{\"price\": \"{{{{trigger.price}}}}\"}}")))?; }
                    Body::Form => { pairs(body)?; }
                    _ => {}
                }
                Ok(())
            }
            Action::Message { to, url, text } => {
                if *to == alerts::Format::Json { return Err(AppError::invalid("Choose Slack or Discord")) }
                address(url)?;
                filled(text, "Message", 3000)
            }
            Action::Email { to, subject, text } => { filled(to, "To", 300)?; filled(subject, "Subject", 200)?; filled(text, "Text", 20_000) }
            Action::Set { values } => if pairs(values)?.is_empty() { Err(AppError::invalid("Write at least one line like \"name = text\"")) } else { Ok(()) },
            Action::Check { left, test, right, .. } => {
                filled(left, "What to check", 1000)?;
                if matches!(test, Test::Filled | Test::Empty) { Ok(()) } else { text(right, "Compare with", 1000).map(|_| ()) }
            }
            Action::Each { list, .. } => if fill::is_one(list) { Ok(()) } else { Err(AppError::invalid("The list must be one value in brackets, like {{trigger.items}}")) },
            Action::Wait { minutes } => if (1..=43_200).contains(minutes) { Ok(()) } else { Err(AppError::invalid("Wait 1 minute to 30 days")) },
            Action::Row { table, values } => {
                filled(table, "Table", 60)?;
                if pairs(values)?.is_empty() { Err(AppError::invalid("Write at least one line like \"column = text\"")) } else { Ok(()) }
            }
            Action::Find { table, column, value } => { filled(table, "Table", 60)?; filled(column, "Column", 60)?; filled(value, "Value", 1000) }
            Action::Stop => Ok(()),
        }
    }
}

/// An address that is written out, or one that comes from a value or a secret.
fn address(url: &str) -> Result<()> {
    if url.trim_start().starts_with("{{") { return text(url, "Address", 2000).map(|_| ()) }
    check_url(url)?;
    // The name of the server is fixed, so nobody can send the data somewhere else from outside.
    let host = url.split_once("://").map_or("", |u| u.1).split(['/', '?', '#']).next().unwrap_or("");
    if host.contains("{{") { Err(AppError::invalid("The name of the website can't be a value. Put the whole address into a secret instead")) } else { Ok(()) }
}

/// Lines like "name = text".
pub fn pairs(text: &str) -> Result<Vec<(String, String)>> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (name, value) = line.split_once('=').ok_or_else(|| AppError::invalid(format!("\"{}\" needs a = in it, like \"name = text\"", short(line, 40))))?;
        let name = required(name, "The name before =", 60)?;
        if name.contains(['.', '{', '}', '|']) { return Err(AppError::invalid(format!("\"{name}\" can't have dots or brackets"))) }
        if out.iter().any(|o| o.0.to_lowercase() == name.to_lowercase()) { return Err(AppError::invalid(format!("\"{name}\" is there twice"))) }
        out.push((name, value.trim().to_owned()));
    }
    if out.len() > 50 { Err(AppError::invalid("That is more than 50 lines")) } else { Ok(out) }
}

pub fn short(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most { return text }
    text.chars().take(most - 1).collect::<String>() + "…"
}

pub fn length(minutes: u64) -> String {
    let (n, unit) = match minutes { m if m % 1440 == 0 => (m / 1440, "day"), m if m % 60 == 0 => (m / 60, "hour"), m => (m, "minute") };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

impl Start {
    pub fn about(&self, app: &App) -> String {
        const NAMES: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        match self {
            Start::Hand => "When you press \"Run now\"".into(),
            Start::Web => "When something is sent to its web address".into(),
            Start::Every { minutes } => format!("Every {}", length(*minutes)),
            Start::Daily { at, days } if days.iter().all(|d| *d) => format!("Every day at {at}"),
            Start::Daily { at, days } => format!("{} at {at}", NAMES.iter().zip(days).filter(|d| *d.1).map(|d| *d.0).collect::<Vec<_>>().join(", ")),
            Start::Feed { url, .. } => format!("When there is something new on {}", url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()),
            Start::Event { event } => crate::apps::events(&app.config).into_iter().find(|e| e.0 == event).map_or_else(|| "When an app that is switched off has news".into(), |e| format!("When {}", e.1)),
        }
    }

    pub fn check(&self) -> Result<()> {
        match self {
            Start::Every { minutes } if !(1..=43_200).contains(minutes) => Err(AppError::invalid("Choose 1 minute to 30 days")),
            Start::Feed { minutes, .. } if !(5..=43_200).contains(minutes) => Err(AppError::invalid("Look at a feed every 5 minutes at most")),
            Start::Feed { url, .. } => check_url(url),
            Start::Daily { at, .. } if clock_minutes(at).is_none() => Err(AppError::invalid("Enter a time like 09:00")),
            Start::Daily { days, .. } if !days.contains(&true) => Err(AppError::invalid("Choose at least one day")),
            _ => Ok(()),
        }
    }

    /// The next time after `now`, for the starts that have one.
    pub fn next(&self, app: &App, now: u64) -> Option<u64> {
        match self {
            Start::Every { minutes } | Start::Feed { minutes, .. } => Some(now + minutes * 60_000),
            Start::Daily { at, days } => {
                let (today, minute) = (Date::at(&app.config, now), clock_minutes(at)?);
                (0..8).map(|n| today.plus_days(n)).filter(|d| days[d.weekday()]).map(|d| d.start_ms(&app.config) + minute * 60_000).find(|at| *at > now)
            }
            _ => None,
        }
    }
}

// ---- The tree ----

pub fn all(steps: &[Step]) -> Vec<&Step> {
    steps.iter().flat_map(|s| std::iter::once(s).chain(s.action.lists().into_iter().flat_map(|l| all(l)))).collect()
}

fn depth(steps: &[Step]) -> usize {
    steps.iter().map(|s| s.action.lists().into_iter().map(|l| depth(l)).max().unwrap_or(0) + 1).max().unwrap_or(0)
}

/// Checks every step and gives new ones a number.
pub fn cleaned(steps: &mut [Step]) -> Result<()> {
    if all(steps).len() > MOST_STEPS { return Err(AppError::invalid("A flow can have 100 steps")) }
    if depth(steps) > MOST_NESTED + 1 { return Err(AppError::invalid("Steps can be inside each other 4 times at most")) }
    let mut seen = BTreeSet::new();
    let mut next = all(steps).iter().map(|s| s.id).max().unwrap_or(0) + 1;
    clean_list(steps, &mut seen, &mut next)
}

fn clean_list(steps: &mut [Step], seen: &mut BTreeSet<u64>, next: &mut u64) -> Result<()> {
    for step in steps {
        step.name = text(&step.name, "Name", 60)?;
        step.action.check().map_err(|e| AppError::invalid(if step.name.is_empty() { e.message } else { format!("{}: {}", step.name, e.message) }))?;
        if step.id == 0 || !seen.insert(step.id) {
            step.id = *next;
            *next += 1;
            seen.insert(step.id);
        }
        for list in step.action.lists_mut() { clean_list(list, seen, next)?; }
    }
    Ok(())
}

/// A list of steps: the flow itself, or a way inside a step. In addresses it is "0" or like "3-1".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot { pub step: u64, pub way: usize }

impl Spot {
    pub fn parse(text: &str) -> Self {
        let (step, way) = text.split_once('-').unwrap_or((text, "0"));
        Self { step: step.parse().unwrap_or(0), way: way.parse().unwrap_or(0) }
    }
}

impl std::fmt::Display for Spot {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.step == 0 { write!(f, "0") } else { write!(f, "{}-{}", self.step, self.way) }
    }
}

pub fn list_mut(steps: &mut Vec<Step>, into: Spot) -> Option<&mut Vec<Step>> {
    if into.step == 0 { return Some(steps) }
    for step in steps.iter_mut() {
        let is_it = step.id == into.step;
        for (way, list) in step.action.lists_mut().into_iter().enumerate() {
            if is_it { if way == into.way { return Some(list) } } else if let Some(found) = list_mut(list, into) { return Some(found) }
        }
    }
    None
}

/// The list that holds this step.
pub fn home(steps: &[Step], id: u64) -> Option<(Spot, usize)> {
    fn look(steps: &[Step], id: u64, here: Spot) -> Option<(Spot, usize)> {
        if let Some(at) = steps.iter().position(|s| s.id == id) { return Some((here, at)) }
        steps.iter().find_map(|s| s.action.lists().into_iter().enumerate().find_map(|(way, l)| look(l, id, Spot { step: s.id, way })))
    }
    look(steps, id, Spot { step: 0, way: 0 })
}

/// Like `short`, but keeps the line breaks.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most { text.to_owned() } else { text.chars().take(most - 1).collect::<String>() + "…" }
}

//! Puts values into texts: "Hello {{trigger.name}}".

use super::*;
use std::sync::Mutex;

/// Everything a step can use.
pub struct Values<'a> {
    pub app: &'a App,
    pub known: &'a Map<String, Value>,
    /// The current one of "Repeat for each", and its number from 1.
    pub item: Option<(&'a Value, usize)>,
    pub secrets: &'a BTreeMap<String, String>,
    /// Names that led to nothing, to help find typing mistakes.
    pub missing: Mutex<BTreeSet<String>>,
}

pub fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

enum Piece<'a> { Text(&'a str), Name(&'a str) }

fn pieces(template: &str) -> Vec<Piece<'_>> {
    let (mut out, mut rest) = (Vec::new(), template);
    while let Some(start) = rest.find("{{") {
        let Some(end) = rest[start..].find("}}") else { break };
        if start > 0 { out.push(Piece::Text(&rest[..start])); }
        out.push(Piece::Name(rest[start + 2..start + end].trim()));
        rest = &rest[start + end + 2..];
    }
    if !rest.is_empty() { out.push(Piece::Text(rest)); }
    out
}

pub fn is_one(template: &str) -> bool {
    matches!(pieces(template.trim()).as_slice(), [Piece::Name(name)] if !name.is_empty())
}

pub fn encoded(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn inside<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    path.split('.').try_fold(value, |value, part| match value {
        Value::Array(list) => list.get(part.parse::<usize>().ok()?),
        Value::Object(map) => map.get(part).or_else(|| map.iter().find(|(k, _)| k.eq_ignore_ascii_case(part)).map(|(_, v)| v)),
        _ => None,
    })
}

fn changed(value: Value, how: &str) -> Value {
    let text = || text_of(&value);
    match (how, &value) {
        ("upper", _) => text().to_uppercase().into(),
        ("lower", _) => text().to_lowercase().into(),
        ("trim", _) => text().trim().into(),
        ("count", Value::Array(list)) => list.len().into(),
        ("count", _) => text().chars().count().into(),
        ("first", Value::Array(list)) => list.first().cloned().unwrap_or(Value::Null),
        ("last", Value::Array(list)) => list.last().cloned().unwrap_or(Value::Null),
        ("first", _) => text().split_whitespace().next().unwrap_or("").into(),
        ("last", _) => text().split_whitespace().last().unwrap_or("").into(),
        _ => value,
    }
}

impl Values<'_> {
    fn find(&self, name: &str) -> Value {
        let mut parts = name.split('|').map(str::trim);
        let path = parts.next().unwrap_or("");
        let (root, rest) = path.split_once('.').unwrap_or((path, ""));
        let within = |value: &Value| if rest.is_empty() { Some(value.clone()) } else { inside(value, rest).cloned() };
        let found = match root {
            "secret" => self.secrets.get(rest).map(|s| Value::from(s.as_str())),
            "today" => Some(Date::today(&self.app.config).iso().into()),
            "now" => Some(crate::clock::time(&self.app.config, now_ms()).into()),
            "item" => self.item.and_then(|i| within(i.0)),
            "number" => self.item.map(|i| i.1.into()),
            _ => self.known.get(root).and_then(within),
        };
        if found.is_none() { self.missing.lock().unwrap().insert(path.to_owned()); }
        parts.fold(found.unwrap_or(Value::Null), changed)
    }

    /// A single name keeps its kind, like a number or a list. Anything else becomes a text.
    pub fn value(&self, template: &str) -> Value {
        match pieces(template.trim()).as_slice() {
            [Piece::Name(name)] => self.find(name),
            _ => self.text(template).into(),
        }
    }

    pub fn text(&self, template: &str) -> String {
        pieces(template).iter().map(|p| match p { Piece::Text(t) => (*t).to_owned(), Piece::Name(n) => text_of(&self.find(n)) }).collect()
    }

    /// Values inside an address can't change where it leads: "a/b" becomes "a%2Fb".
    pub fn address(&self, template: &str) -> String {
        pieces(template.trim()).iter().enumerate().map(|(i, p)| match p {
            Piece::Text(t) => (*t).to_owned(),
            Piece::Name(n) => { let text = text_of(&self.find(n)); if i == 0 { text } else { encoded(&text) } }
        }).collect()
    }

    /// Fills the texts inside JSON, so a quote in a value can't break it.
    pub fn json(&self, template: &Value) -> Value {
        match template {
            Value::String(s) => self.value(s),
            Value::Array(list) => list.iter().map(|v| self.json(v)).collect(),
            Value::Object(map) => map.iter().map(|(k, v)| (self.text(k), self.json(v))).collect::<Map<_, _>>().into(),
            other => other.clone(),
        }
    }
}

/// Names and values for the help next to a form: "body.name" -> "Ann".
pub fn names(value: &Value, most: usize) -> Vec<(String, String)> {
    fn walk(value: &Value, path: String, most: usize, out: &mut Vec<(String, String)>) {
        if out.len() >= most { return }
        let join = |part: &str| if path.is_empty() { part.to_owned() } else { format!("{path}.{part}") };
        match value {
            Value::Object(map) if !map.is_empty() => for (k, v) in map { walk(v, join(k), most, out); },
            Value::Array(list) if !list.is_empty() => {
                out.push((path.clone(), format!("List of {}", list.len())));
                walk(&list[0], join("0"), most, out);
            }
            Value::Object(_) if !path.is_empty() => {}
            other => out.push((path, steps::short(&text_of(other), 60))),
        }
    }
    let mut out = Vec::new();
    walk(value, String::new(), most, &mut out);
    out
}

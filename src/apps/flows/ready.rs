//! Ready-made flows to begin with.

use super::*;

pub struct Ready {
    pub key: &'static str,
    pub name: &'static str,
    pub about: &'static str,
}

pub const ALL: [Ready; 4] = [
    Ready { key: "empty", name: "Empty", about: "Choose the start and add your own steps." },
    Ready { key: "orders", name: "Orders from a web shop", about: "Each order goes into a table. Big ones send an email too." },
    Ready { key: "news", name: "News to the team chat", about: "Each new article of a blog or news page goes to Slack or Discord." },
    Ready { key: "remind", name: "Follow up after two days", about: "Someone fills in a form. Two days later, they get an email." },
];

/// Addresses and secrets that the person still has to fill in are left as examples.
pub fn settings(key: &str) -> Option<FlowSettings> {
    let table = json!({ "do": "row", "table": "Orders", "values": "Number = {{trigger.body.number}}\nCustomer = {{trigger.body.customer.name}}\nTotal = {{trigger.body.total}}" });
    let value = match key {
        "empty" => json!({ "name": "New automation", "start": { "when": "hand" } }),
        "orders" => json!({ "name": "Orders from a web shop", "start": { "when": "web" }, "steps": [
            { "name": "Already there?", "do": "find", "table": "Orders", "column": "Number", "value": "{{trigger.body.number}}" },
            { "name": "Is it new?", "do": "check", "left": "{{step1.found}}", "test": "not", "right": "true", "yes": [
                table.as_object().map(|t| { let mut t = t.clone(); t.insert("name".into(), "Keep the order".into()); t }),
                { "name": "A big order?", "do": "check", "left": "{{trigger.body.total}}", "test": "more", "right": "500", "yes": [
                    { "name": "Tell the owner", "do": "email", "to": "you@example.com", "subject": "Big order from {{trigger.body.customer.name}}", "text": "Order {{trigger.body.number}} over {{trigger.body.total}}." },
                ] },
            ] },
        ] }),
        "news" => json!({ "name": "News to the team chat", "start": { "when": "feed", "url": "https://example.com/feed.xml", "minutes": 60 }, "steps": [
            { "name": "Post it", "do": "message", "to": "slack", "url": "{{secret.chat}}", "text": "{{trigger.title}}\n{{trigger.link}}" },
        ] }),
        "remind" => json!({ "name": "Follow up after two days", "start": { "when": "web" }, "steps": [
            { "name": "Two days", "do": "wait", "minutes": 2880 },
            { "name": "Ask how it went", "do": "email", "to": "{{trigger.body.email}}", "subject": "Did you find what you need?", "text": "Hello {{trigger.body.name}},\n\ntwo days ago you wrote to us. Is there anything else we can do?" },
        ] }),
        _ => return None,
    };
    serde_json::from_value(value).ok()
}

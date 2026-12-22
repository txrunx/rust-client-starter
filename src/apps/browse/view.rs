//! A page the way a screen reader sees it: text, with a number on everything that can be used.

use serde_json::Value;
use std::collections::HashMap;

/// Something on the page that can be clicked or filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub role: String,
    pub name: String,
    pub value: String,
    pub options: Vec<String>,
}

#[derive(Debug, Default)]
pub struct View {
    pub text: String,
    pub parts: HashMap<i64, Part>,
}

const USABLE: [&str; 19] = ["button", "link", "textbox", "searchbox", "combobox", "checkbox", "radio", "switch", "tab", "menuitem", "menuitemcheckbox", "menuitemradio",
    "option", "slider", "spinbutton", "Date", "DateTime", "InputTime", "ColorWell"];
const DEEPEST: usize = 400;

struct Reader<'a> {
    nodes: HashMap<&'a str, &'a Value>,
    view: View,
    line: String,
}

fn word<'a>(node: &'a Value, key: &str) -> &'a str {
    node[key]["value"].as_str().unwrap_or("")
}

fn one_line(text: &str) -> String {
    // Websites draw their icons with letters that mean nothing.
    let text: String = text.chars().map(|c| if ('\u{e000}'..='\u{f8ff}').contains(&c) { ' ' } else { c }).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_on(node: &Value, property: &str) -> bool {
    node["properties"].as_array().into_iter().flatten().any(|p| p["name"] == property && (p["value"]["value"] == true || p["value"]["value"] == "true"))
}

impl<'a> Reader<'a> {
    fn children(&self, node: &'a Value) -> Vec<&'a Value> {
        node["childIds"].as_array().into_iter().flatten().filter_map(|id| self.nodes.get(id.as_str()?).copied()).collect()
    }

    fn end_line(&mut self) {
        let line = one_line(&std::mem::take(&mut self.line));
        if !line.is_empty() { self.view.text.push_str(&line); self.view.text.push('\n'); }
    }

    fn options(&self, node: &'a Value, depth: usize, found: &mut Vec<String>) {
        for child in self.children(node) {
            if word(child, "role") == "option" && !is_on(child, "disabled") { found.push(one_line(word(child, "name"))); }
            else if depth < 5 { self.options(child, depth + 1, found); }
        }
    }

    fn usable(&mut self, node: &'a Value, role: &str, id: i64) {
        let name = one_line(word(node, "name"));
        let value = one_line(&node["value"]["value"].as_str().map_or_else(|| match &node["value"]["value"] { Value::Null => String::new(), other => other.to_string() }, str::to_owned));
        let mut options = Vec::new();
        if role == "combobox" { self.options(node, 0, &mut options); }
        let mut text = format!("[{id}] {role} \"{name}\"");
        if !value.is_empty() && value != name { text += &format!(" = \"{value}\""); }
        for (property, label) in [("checked", "checked"), ("selected", "selected"), ("expanded", "open"), ("disabled", "can't be used"), ("required", "required")] {
            if is_on(node, property) { text += &format!(" ({label})"); }
        }
        if !options.is_empty() {
            text += &format!(" choices: {}", options.iter().take(60).cloned().collect::<Vec<_>>().join(" | "));
            if options.len() > 60 { text += &format!(" and {} more", options.len() - 60); }
        }
        if role == "link" { self.line.push_str(&format!(" {text} ")); } else { self.end_line(); self.line = text; self.end_line(); }
        self.view.parts.insert(id, Part { role: role.into(), name, value, options });
    }

    fn walk(&mut self, node: &'a Value, depth: usize) {
        if depth > DEEPEST { return }
        let role = word(node, "role");
        let is_ignored = node["ignored"] == true;
        if !is_ignored {
            match role {
                "StaticText" => return self.line.push_str(word(node, "name")),
                "InlineTextBox" | "ListMarker" => return,
                "LineBreak" => return self.end_line(),
                "image" | "img" => { let name = one_line(word(node, "name")); if !name.is_empty() { self.line.push_str(&format!(" (picture: {name}) ")); } return }
                "heading" => { self.end_line(); self.line = format!("# {}", word(node, "name")); let line = std::mem::take(&mut self.line); for child in self.children(node) { self.walk_parts(child, depth + 1); } let parts = std::mem::take(&mut self.line);
                    // A heading that is one link has the same words twice.
                    self.line = if parts.trim_end().ends_with(&format!("\"{}\"", one_line(&line[1..]))) { format!("# {parts}") } else { line + " " + &parts };
                    return self.end_line() }
                "Iframe" => { self.end_line(); self.line = "(a part from another page that can't be read here)".into(); return self.end_line() }
                _ => if let (true, Some(id)) = (USABLE.contains(&role), node["backendDOMNodeId"].as_i64()) { return self.usable(node, role, id) },
            }
        }
        // Pages use many boxes just for looks. Only these begin a new line.
        let is_cell = matches!(role, "cell" | "gridcell" | "columnheader" | "rowheader");
        let is_block = !is_ignored && !is_cell && !matches!(role, "strong" | "emphasis" | "code" | "mark" | "time" | "subscript" | "superscript" | "LabelText" | "Abbr" | "insertion" | "deletion" | "none" | "");
        if is_block { self.end_line(); }
        if is_cell && !self.line.is_empty() { self.line.push_str(" | "); }
        for child in self.children(node) { self.walk(child, depth + 1); }
        if is_block { self.end_line(); }
    }

    /// The usable parts inside a heading, whose text is there already.
    fn walk_parts(&mut self, node: &'a Value, depth: usize) {
        let role = word(node, "role");
        if let (true, Some(id)) = (USABLE.contains(&role), node["backendDOMNodeId"].as_i64()) { return self.usable(node, role, id) }
        if depth < DEEPEST { for child in self.children(node) { self.walk_parts(child, depth + 1); } }
    }
}

/// Turns the accessibility tree of the browser into text.
pub fn view(tree: &Value) -> View {
    let nodes: Vec<&Value> = tree["nodes"].as_array().into_iter().flatten().collect();
    let mut reader = Reader { nodes: nodes.iter().filter_map(|n| Some((n["nodeId"].as_str()?, *n))).collect(), view: View::default(), line: String::new() };
    if let Some(root) = nodes.first() { reader.walk(root, 0); }
    reader.end_line();
    reader.view
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Children follow their parent: (depth, role, name).
    fn read(parts: &[(usize, &str, &str)]) -> View {
        let mut nodes: Vec<Value> = vec![json!({ "nodeId": "0", "role": { "value": "RootWebArea" }, "childIds": [] })];
        let mut path = vec![0];
        for (n, (depth, role, name)) in parts.iter().enumerate() {
            path.truncate(*depth);
            nodes[*path.last().unwrap()]["childIds"].as_array_mut().unwrap().push(json!((n + 1).to_string()));
            nodes.push(json!({ "nodeId": (n + 1).to_string(), "backendDOMNodeId": n + 1, "role": { "value": role }, "name": { "value": name }, "childIds": [] }));
            path.push(n + 1);
        }
        view(&json!({ "nodes": nodes }))
    }

    #[test]
    fn buttons_get_a_number() {
        assert_eq!(read(&[(1, "button", "Send")]).text, "[1] button \"Send\"\n");
    }

    #[test]
    fn text_in_one_paragraph_stays_together() {
        assert_eq!(read(&[(1, "paragraph", ""), (2, "StaticText", "Hello "), (2, "strong", ""), (3, "StaticText", "world")]).text, "Hello world\n");
    }

    #[test]
    fn cells_are_separated() {
        assert_eq!(read(&[(1, "row", ""), (2, "cell", ""), (3, "StaticText", "A"), (2, "cell", ""), (3, "StaticText", "B")]).text, "A | B\n");
    }

    #[test]
    fn choices_are_listed() {
        assert_eq!(read(&[(1, "combobox", "Size"), (2, "MenuListPopup", ""), (3, "option", "S"), (3, "option", "M")]).parts[&1].options, ["S", "M"]);
    }

    #[test]
    fn icons_are_left_out() {
        assert_eq!(read(&[(1, "paragraph", ""), (2, "StaticText", "\u{f005}\u{f005}")]).text, "");
    }

    #[test]
    fn a_heading_that_is_a_link_is_not_doubled() {
        assert_eq!(read(&[(1, "heading", "News"), (2, "link", "News")]).text, "# [2] link \"News\"\n");
    }

    #[test]
    fn a_link_in_a_heading_can_be_clicked() {
        assert!(read(&[(1, "heading", "News today"), (2, "link", "today")]).text.contains("# News today [2] link"));
    }

    #[test]
    fn very_deep_pages_do_not_crash() {
        let parts: Vec<_> = (1..5000).map(|n| (n, "generic", "")).collect();
        assert_eq!(read(&parts).text, "");
    }
}

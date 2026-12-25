//! Turns a description into the numbers that the picture model reads (the byte pair encoding of CLIP).

use std::collections::HashMap;

/// The model reads this many pieces at once.
pub const ROOM: usize = 77;
const BEGIN: i32 = 49406;
const END: i32 = 49407;

pub struct Words { ids: HashMap<String, i32>, order: HashMap<(String, String), usize>, letters: [char; 256] }

impl Words {
    /// `ids` is vocab.json, `merges` is merges.txt.
    pub fn new(ids: &str, merges: &str) -> Option<Words> {
        let ids = serde_json::from_str(ids).ok()?;
        let order = merges.lines().skip(1).filter_map(|l| l.split_once(' ')).enumerate().map(|(n, (a, b))| ((a.to_owned(), b.to_owned()), n)).collect();
        // Every byte gets a letter that can be shown. Those that can't be shown come after 256.
        let (mut letters, mut next) = (['\0'; 256], 256);
        for (b, letter) in letters.iter_mut().enumerate() {
            *letter = if matches!(b, 33..=126 | 161..=172 | 174..=255) { b as u8 as char } else { next += 1; char::from_u32(next - 1)? };
        }
        Some(Words { ids, order, letters })
    }

    /// Always `ROOM` numbers. What doesn't fit is left out.
    pub fn numbers(&self, text: &str) -> Vec<i32> {
        let mut out = vec![BEGIN];
        for word in split(&text.to_lowercase()) { out.extend(self.pieces(&word)); }
        out.truncate(ROOM - 1);
        out.resize(ROOM, END);
        out
    }

    fn pieces(&self, word: &str) -> Vec<i32> {
        let mut parts: Vec<String> = word.bytes().map(|b| self.letters[b as usize].to_string()).collect();
        if let Some(last) = parts.last_mut() { last.push_str("</w>"); }
        loop {
            let best = parts.windows(2).enumerate().filter_map(|(at, p)| Some((*self.order.get(&(p[0].clone(), p[1].clone()))?, at))).min();
            let Some((_, at)) = best else { break };
            let second = parts.remove(at + 1);
            parts[at].push_str(&second);
        }
        parts.iter().map(|p| self.ids.get(p).copied().unwrap_or(END)).collect()
    }
}

/// Words, single digits, and signs that stand together.
fn split(text: &str) -> Vec<String> {
    let kind = |c: char| if c.is_alphabetic() { 0 } else if c.is_numeric() { 1 } else { 2 };
    let mut out: Vec<String> = vec![];
    for part in text.split_whitespace() {
        let mut last = None;
        for c in part.chars() {
            let k = kind(c);
            if last == Some(k) && k != 1 { out.last_mut().unwrap().push(c); } else { out.push(c.into()); }
            last = Some(k);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Words { Words::new(r#"{"c</w>": 1, "ab": 2, "abc</w>": 3, "1</w>": 4, "2</w>": 5, "Ã": 6, "¤</w>": 7}"#, "#version\na b\nab c</w>").unwrap() }

    #[test]
    fn letters_that_belong_together_are_one_piece() { assert_eq!(words().numbers("ABC")[..3], [BEGIN, 3, END]); }

    #[test]
    fn digits_stand_alone() { assert_eq!(words().numbers("12")[1..3], [4, 5]); }

    #[test]
    fn other_letters_become_their_bytes() { assert_eq!(words().numbers("ä")[1..3], [6, 7]); }

    #[test]
    fn a_long_text_is_cut_off() { assert_eq!(words().numbers(&"abc ".repeat(200)).len(), ROOM); }
}

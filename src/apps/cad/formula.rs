//! Sizes that are calculated from other sizes, like "width / 2 - 5".

use std::collections::BTreeMap;

pub type Values = BTreeMap<String, f64>;

/// "Wall thickness" -> "wall_thickness"
pub fn name(text: &str) -> Result<String, String> {
    let name = text.trim().to_lowercase().replace([' ', '-'], "_");
    let fits = name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !fits || name.len() > 40 { return Err(format!("\"{}\" can't be the name of a size. Use the letters a to z and numbers, like wall_2", text.trim())) }
    if ["min", "max"].contains(&name.as_str()) { return Err(format!("\"{name}\" is a word that formulas use. Choose another name")) }
    Ok(name)
}

pub fn calculate(text: &str, known: &Values) -> Result<f64, String> {
    if text.len() > 200 { return Err("This formula is too long".into()) }
    let mut at = Reader { left: text.trim(), known, deep: 0 };
    let value = at.sum()?;
    if !at.left.is_empty() { return Err(format!("\"{}\" can't be understood here", at.left)) }
    if value.is_finite() && value.abs() < 1e6 { Ok(value) } else { Err("This gives no size that can be used".into()) }
}

struct Reader<'a> { left: &'a str, known: &'a Values, deep: usize }

impl Reader<'_> {
    fn take(&mut self, what: char) -> bool {
        let found = self.left.strip_prefix(what);
        if let Some(rest) = found { self.left = rest.trim_start(); }
        found.is_some()
    }

    fn sum(&mut self) -> Result<f64, String> {
        self.deep += 1;
        if self.deep > 40 { return Err("This formula has too many brackets".into()) }
        let mut value = self.product()?;
        loop {
            if self.take('+') { value += self.product()? } else if self.take('-') { value -= self.product()? } else { self.deep -= 1; return Ok(value) }
        }
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut value = self.single()?;
        loop {
            if self.take('*') { value *= self.single()? } else if self.take('/') {
                let by = self.single()?;
                if by == 0.0 { return Err("Nothing can be divided by 0".into()) }
                value /= by;
            } else { return Ok(value) }
        }
    }

    fn single(&mut self) -> Result<f64, String> {
        let mut sign = 1.0;
        while self.take('-') { sign = -sign; }
        if self.take('(') {
            let value = self.sum()?;
            return if self.take(')') { Ok(sign * value) } else { Err("A closing bracket is missing".into()) }
        }
        let end = self.left.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).unwrap_or(self.left.len());
        let (word, rest) = self.left.split_at(end);
        if word.is_empty() { return Err(if self.left.is_empty() { "Something is missing at the end".into() } else { format!("\"{}\" can't be understood here", self.left) }) }
        self.left = rest.trim_start();
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') { return word.parse::<f64>().map(|v| sign * v).map_err(|_| format!("\"{word}\" is not a number")) }
        let word = word.to_lowercase();
        if ["min", "max"].contains(&word.as_str()) {
            if !self.take('(') { return Err(format!("Write {word}(first, second)")) }
            let first = self.sum()?;
            if !self.take(',') { return Err(format!("Write {word}(first, second)")) }
            let second = self.sum()?;
            if !self.take(')') { return Err("A closing bracket is missing".into()) }
            return Ok(sign * if word == "min" { first.min(second) } else { first.max(second) })
        }
        self.known.get(&word).map(|v| sign * v).ok_or_else(|| format!("There is no size with the name \"{word}\""))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> Result<f64, String> { calculate(text, &Values::from([("width".into(), 80.0)])) }

    #[test]
    fn points_come_before_lines() { assert_eq!(value("2 + 3 * 4"), Ok(14.0)); }

    #[test]
    fn sizes_have_names() { assert_eq!(value("(Width - 10) / 2"), Ok(35.0)); }

    #[test]
    fn a_minus_can_come_first() { assert_eq!(value("-width/2"), Ok(-40.0)); }

    #[test]
    fn the_smaller_one_is_chosen() { assert_eq!(value("min(width, 50) + 1"), Ok(51.0)); }

    #[test]
    fn an_unknown_name_is_told() { assert_eq!(value("widht"), Err("There is no size with the name \"widht\"".into())); }

    #[test]
    fn nothing_is_divided_by_nothing() { assert!(value("5 / (width - 80)").is_err()); }

    #[test]
    fn unfinished_formulas_are_refused() { assert!(value("5 +").is_err()); }

    #[test]
    fn many_brackets_do_no_harm() { assert!(value(&"(".repeat(200)).is_err()); }

    #[test]
    fn names_get_a_simple_form() { assert_eq!(name("Wall thickness"), Ok("wall_thickness".into())); }
}

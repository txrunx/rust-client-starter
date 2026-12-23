//! The words people searched for, from the file that Google Search Console exports.

use crate::web::decode;
use serde::{Deserialize, Serialize};
use std::io::Read;

const MOST: usize = 25_000;
const MAX_FILE: u64 = 20 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub word: String,
    pub clicks: u32,
    /// How often it was shown in the results.
    pub shown: u32,
    /// The usual place in the results. 1 is the top.
    pub place: f64,
}

/// "1,234", "1.234" and "1 234" are the same whole number.
fn whole(text: &str) -> Option<u32> {
    text.chars().filter(|c| !matches!(c, ',' | '.' | ' ' | '\u{a0}' | '\u{202f}' | '\'')).collect::<String>().parse().ok()
}

/// The titles are in the language of the user, but the columns are always in this order:
/// word, clicks, times shown, clicks per view, place.
fn table(bytes: &[u8]) -> Option<Vec<Word>> {
    let text = decode(bytes, "", false);
    let read = |separator: u8| {
        let rows = csv::ReaderBuilder::new().delimiter(separator).flexible(true).trim(csv::Trim::All).from_reader(text.as_bytes()).into_records();
        rows.filter_map(|row| {
            let row = row.ok()?;
            if row.len() != 5 || row[0].is_empty() || row[0].starts_with("http") { return None }
            Some(Word { word: row[0].to_owned(), clicks: whole(&row[1])?, shown: whole(&row[2])?, place: row[4].replace(',', ".").parse().ok().filter(|p: &f64| *p >= 0.0 && p.is_finite())? })
        }).take(MOST).collect::<Vec<_>>()
    };
    [b',', b';', b'\t'].into_iter().map(read).max_by_key(Vec::len).filter(|w| !w.is_empty())
}

/// Google packs several tables together. The one with the words is called "Queries" in English,
/// and is the first one in every language.
pub fn read(bytes: &[u8]) -> Result<Vec<Word>, String> {
    let wrong = "This isn't the file from Google Search Console. Open Performance there, choose Export and then CSV";
    let mut found = if bytes.starts_with(b"PK") {
        let mut files = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| wrong)?;
        let mut first = None;
        for n in 0..files.len().min(20) {
            let Ok(file) = files.by_index(n) else { continue };
            let is_named = file.name().is_ok_and(|n| n.to_lowercase().ends_with("queries.csv"));
            let mut inside = Vec::new();
            if file.take(MAX_FILE).read_to_end(&mut inside).is_err() { continue }
            let Some(words) = table(&inside) else { continue };
            if is_named { first = Some(words); break }
            first.get_or_insert(words);
        }
        first
    } else { table(bytes) }.ok_or(wrong)?;
    found.sort_by(|a, b| b.clicks.cmp(&a.clicks).then(b.shown.cmp(&a.shown)));
    Ok(found)
}

/// Words where a little work can bring many visitors: shown often, but just below the top.
pub fn chances(words: &[Word]) -> Vec<&Word> {
    let mut all: Vec<&Word> = words.iter().filter(|w| w.shown >= 20 && w.place > 3.0 && w.place <= 20.0).collect();
    all.sort_by_key(|w| std::cmp::Reverse(w.shown));
    all.truncate(15);
    all
}

/// Near the top, but almost nobody clicks: title and description don't fit.
pub fn ignored(words: &[Word]) -> Vec<&Word> {
    let mut all: Vec<&Word> = words.iter().filter(|w| w.shown >= 100 && w.place <= 5.0 && f64::from(w.clicks) < f64::from(w.shown) * 0.02).collect();
    all.sort_by_key(|w| std::cmp::Reverse(w.shown));
    all.truncate(15);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: &str = "Top queries,Clicks,Impressions,CTR,Position\nshoe repair,\"1,200\",40000,3%,4.2\nold boots,3,90,3.33%,12\n";

    #[test]
    fn the_export_is_read() {
        assert_eq!(read(ENGLISH.as_bytes()).unwrap()[0], Word { word: "shoe repair".into(), clicks: 1200, shown: 40000, place: 4.2 });
    }

    #[test]
    fn other_languages_work() {
        assert_eq!(read("Häufigste Suchanfragen;Klicks;Impressionen;CTR;Position\nschuhe;5;1.000;0,5 %;7,5\n".as_bytes()).unwrap()[0].place, 7.5);
    }

    #[test]
    fn other_files_are_refused() {
        assert!(read(b"Name,Price\nShoe,5\n").is_err());
    }

    #[test]
    fn words_just_below_the_top_are_chances() {
        assert_eq!(chances(&read(ENGLISH.as_bytes()).unwrap()).iter().map(|w| w.word.as_str()).collect::<Vec<_>>(), ["shoe repair", "old boots"]);
    }
}

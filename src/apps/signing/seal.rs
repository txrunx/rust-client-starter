//! Adds the page with the signatures. The uploaded file stays in the result byte for byte; the new page comes after it.

use super::Doc;
use crate::clock::time;
use crate::config::Config;
use crate::error::{AppError, Result};
use crate::paper::{rgb, wrap, Canvas, BLACK, GRAY, HEIGHT, LAST_LINE, LEFT, RIGHT, WIDTH};
use lopdf::{dictionary, Dictionary, Document, IncrementalDocument, ObjectId, Stream};

fn open(bytes: &[u8]) -> Result<Document> {
    let pdf = Document::load_mem(bytes).map_err(|_| AppError::invalid("This file can't be read. Choose a PDF that opens without a password"))?;
    if pdf.is_encrypted() || pdf.encryption_state.is_some() || pdf.trailer.has(b"Encrypt") {
        return Err(AppError::invalid("This PDF is protected. Save it without a password first"));
    }
    if pdf.get_pages().is_empty() { Err(AppError::invalid("This PDF has no pages")) } else { Ok(pdf) }
}

/// Counts the pages, and makes sure that signatures can be added later.
pub fn check(config: &Config, doc: &Doc, bytes: &[u8]) -> Result<u32> {
    if bytes.is_empty() {
        return Err(AppError::invalid("Choose a PDF file"));
    }
    let pages = open(bytes)?.get_pages().len();
    let trial = open(&seal(config, doc, bytes.to_vec())?)?;
    if trial.get_pages().len() == pages + 1 { Ok(pages as u32) } else { Err(unusable("page count")) }
}

fn unusable(detail: impl std::fmt::Display) -> AppError {
    eprintln!("a PDF can't be signed: {detail}");
    AppError::invalid("Signatures can't be added to this PDF. Print it to a new PDF and try that one")
}

/// The top of the page tree, where the new page is added.
fn root(pdf: &Document) -> lopdf::Result<ObjectId> {
    pdf.catalog()?.get(b"Pages")?.as_reference()
}

pub fn seal(config: &Config, doc: &Doc, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let before = open(&bytes)?;
    add(before, bytes, draw(config, doc)).map_err(unusable)
}

fn add(before: Document, bytes: Vec<u8>, new_pages: Vec<Vec<u8>>) -> std::result::Result<Vec<u8>, Box<dyn std::error::Error>> {
    let top = root(&before)?;
    let count = before.get_pages().len() + new_pages.len();
    let mut kids = before.get_dictionary(top)?.get_deref(b"Kids", &before)?.as_array()?.clone();
    let mut both = IncrementalDocument::create_from(bytes, before);
    both.opt_clone_object_to_new_document(top)?;
    let new = &mut both.new_document;
    let mut fonts = Dictionary::new();
    for (name, base) in [("Regular", "Helvetica"), ("Bold", "Helvetica-Bold"), ("Script", "Times-Italic")] {
        fonts.set(name, new.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => base, "Encoding" => "WinAnsiEncoding" }));
    }
    for content in new_pages {
        let content = new.add_object(Stream::new(Dictionary::new(), content));
        let page = new.add_object(dictionary! {
            "Type" => "Page", "Parent" => top, "Contents" => content, "Rotate" => 0,
            "MediaBox" => vec![0.into(), 0.into(), WIDTH.into(), HEIGHT.into()],
            "CropBox" => vec![0.into(), 0.into(), WIDTH.into(), HEIGHT.into()],
            "Resources" => dictionary! { "Font" => fonts.clone() },
        });
        kids.push(page.into());
    }
    let tree = new.get_dictionary_mut(top)?;
    tree.set("Kids", kids);
    tree.set("Count", count as i64);
    let mut out = Vec::new();
    both.save_to(&mut out)?;
    Ok(out)
}

fn draw(config: &Config, doc: &Doc) -> Vec<Vec<u8>> {
    let accent = rgb(&config.colors.primary);
    let when = |ms: Option<u64>| ms.map_or_else(|| "-".into(), |ms| time(config, ms));
    let mut c = Canvas::new();
    c.rule(50.0, 3.0, accent);
    c.text(LEFT, 88.0, 22.0, true, BLACK, "Signatures");
    c.y = 118.0;
    let pages = format!("{} ({} {})", doc.file, doc.pages, if doc.pages == 1 { "page" } else { "pages" });
    let facts = [
        ("Document", doc.details.title.as_str()), ("File", &pages), ("Sent by", &config.client.name),
        ("Sent", &when(doc.sent)), ("Completed", &when(doc.finished)), ("Fingerprint", &doc.fingerprint),
    ];
    for (label, value) in facts {
        let y = c.y;
        c.text(LEFT, y, 9.5, false, GRAY, label);
        for text in wrap(value, RIGHT - LEFT - 80.0, 9.5, false) {
            let y = c.y;
            c.text(LEFT + 80.0, y, 9.5, false, BLACK, &text);
            c.y += 14.0;
        }
    }
    c.y += 12.0;
    for person in &doc.details.people {
        if c.y + 105.0 > LAST_LINE {
            c.next_page();
        }
        let y = c.y;
        c.script(LEFT, y + 34.0, 24.0, BLACK, &person.signature);
        c.rule(y + 44.0, 0.8, GRAY);
        c.text(LEFT, y + 60.0, 10.5, true, BLACK, &person.name);
        let details = [
            person.email.clone(),
            format!("Signed: {}", when(person.signed)),
            match person.mailed {
                Some(_) => format!("Link sent to this email address: {}", when(person.mailed)),
                None => format!("Link passed on by {}", config.client.name),
            },
        ];
        for (i, text) in details.iter().enumerate() {
            let text = wrap(text, RIGHT - LEFT, 9.5, false).into_iter().next().unwrap_or_default();
            c.text(LEFT, y + 74.0 + i as f32 * 13.0, 9.5, false, GRAY, &text);
        }
        c.y += 122.0;
    }
    let note = "Each person typed their name and agreed to sign this document electronically. The pages before this one are the uploaded file, \
                unchanged. The fingerprint is the SHA-256 value of that file.";
    let lines = wrap(note, RIGHT - LEFT, 8.5, false);
    if c.y + lines.len() as f32 * 12.0 > LAST_LINE + 20.0 {
        c.next_page();
    }
    for text in lines {
        let y = c.y;
        c.text(LEFT, y, 8.5, false, GRAY, &text);
        c.y += 12.0;
    }
    c.pages.into_iter().map(|p| p.finish().to_vec()).collect()
}

use super::*;
use crate::eyes::Eyes;
use crate::tests::{listen, server_with, Server};
use reqwest::multipart::{Form, Part as Piece};
use reqwest::Method;

/// A PDF with one page for each list of (left, bottom, text).
fn pdf(pages: &[&[(u32, u32, &str)]]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_owned(),
    ];
    for (i, texts) in pages.iter().enumerate() {
        let drawing: String = texts.iter().map(|(x, y, text)| format!("BT /F1 12 Tf {x} {y} Td ({text}) Tj ET\n")).collect();
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + i * 2));
        objects.push(format!("<< /Length {} >>\nstream\n{drawing}\nendstream", drawing.len()));
    }
    let (mut out, mut places) = ("%PDF-1.4\n".to_owned(), Vec::new());
    for (i, object) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    places.iter().for_each(|p| out += &format!("{p:010} 00000 n \n"));
    out += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF", objects.len() + 1);
    out.into_bytes()
}

const INVOICE: &[(u32, u32, &str)] = &[(50, 700, "Invoice 2026-17 of Harbour Paper"), (50, 640, "Item"), (300, 640, "Pieces"), (450, 640, "Price"), (50, 620, "Paper"), (300, 620, "10"), (450, 620, "40.00"), (50, 600, "Pens"), (300, 600, "5"), (450, 600, "9.50")];

fn photo() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(60, 80, image::Rgb([120; 3])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

struct Setup { s: Server, admin: String }

/// A shared folder. The AI always says that the total is this text on page 1.
async fn with(total: &str) -> Setup {
    let answer = json!({ "v1": { "text": total, "page": 1 } }).to_string();
    let answer = json!({ "id": "msg_1", "type": "message", "role": "assistant", "model": "test", "stop_reason": "end_turn", "stop_sequence": null, "content": [{ "type": "text", "text": answer }], "usage": { "input_tokens": 1000, "output_tokens": 100 } });
    let ai = listen(Router::new().fallback(move || async move { Json(answer) })).await;
    let s = server_with(&format!("[ai]\nbase_url = \"http://{ai}\"\n")).await;
    let admin = s.setup().await;
    assert_eq!(s.call(&admin, Method::POST, "/api/folders", json!({ "name": "Invoices", "shared": true })).await.0, 200);
    Setup { s, admin }
}

impl Setup {
    /// Adds a file and reads it.
    async fn add(&self, name: &str, bytes: Vec<u8>) {
        assert_eq!(self.s.request(&self.admin, Method::POST, &format!("/api/folders/1?file={name}")).body(bytes).send().await.unwrap().status(), 200);
        while read_next(&self.s.app).await.unwrap() {}
    }
    async fn doc(&self) -> Value { self.s.call(&self.admin, Method::GET, "/api/folders/1/1", Value::Null).await.1 }
    async fn page(&self, path: &str) -> String { self.s.page(&self.admin, path).await.1 }

    /// Asks for the total and waits for the answer.
    async fn fill(&self) -> Value {
        self.s.send_form(&self.admin, "/convert/1/columns", "columns=Total").await;
        self.filled().await
    }
    async fn filled(&self) -> Value {
        for _ in 0..200 {
            let doc = self.doc().await["document"].clone();
            if doc["is_filling"] == false { return doc }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("filling in never ended")
    }
    fn switch_on_scans(&self) {
        let eyes: Eyes = Arc::new(|_| Ok(vec![vec![Word { text: "Warranty".into(), right: 80.0, bottom: 10.0, ..Word::default() }]]));
        self.s.app.apps.convert.sight.set(eyes);
    }
}

#[tokio::test]
async fn a_table_in_a_pdf_is_found() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert_eq!(t.doc().await["parts"][1]["rows"][2], json!(["Pens", "5", "9.50"]));
}

#[tokio::test]
async fn text_comes_as_markdown() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert!(t.doc().await["markdown"].as_str().unwrap().contains("| Item | Pieces | Price |\n| --- | --- | --- |"));
}

#[tokio::test]
async fn parts_know_their_page() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[&[(50, 700, "The first page has these words")], &[(50, 700, "Another page with other words")]])).await;
    assert_eq!(t.doc().await["parts"][1]["page"], 2);
}

#[tokio::test]
async fn photos_wait_until_reading_scans_is_on() {
    let t = with("").await;
    t.add("a.png", photo()).await;
    assert_eq!(t.doc().await["document"]["unread"], 1);
}

#[tokio::test]
async fn photos_are_read_when_scans_are_on() {
    let t = with("").await;
    t.switch_on_scans();
    t.add("a.png", photo()).await;
    assert_eq!(t.doc().await["markdown"], "Warranty\n");
}

#[tokio::test]
async fn empty_pages_are_not_scans() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE, &[]])).await;
    assert_eq!(t.doc().await["document"]["unread"], 0);
}

#[tokio::test]
async fn a_damaged_file_says_so() {
    let t = with("").await;
    t.add("a.pdf", b"nonsense".to_vec()).await;
    assert_eq!(t.doc().await["document"]["problem"], "This PDF is damaged");
}

#[tokio::test]
async fn other_files_are_refused() {
    let t = with("").await;
    assert_eq!(t.s.request(&t.admin, Method::POST, "/api/folders/1?file=a.exe").body("x").send().await.unwrap().status(), 422);
}

#[tokio::test]
async fn a_file_that_stops_the_program_is_given_up() {
    let t = with("").await;
    t.s.app.db.write(|w| { w.put(DOCS, 1, &Doc { id: 1, folder: 1, tries: TRIES, ..Doc::default() }) }).unwrap();
    read_next(&t.s.app).await.unwrap();
    assert_eq!(t.doc().await["document"]["stage"], "failed");
}

// ---- The list ----

#[tokio::test]
async fn the_ai_fills_in_the_list() {
    let t = with("40.00").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert_eq!(t.fill().await["values"][0], json!({ "name": "Total", "text": "40.00", "page": 1, "is_sure": true }));
}

#[tokio::test]
async fn values_that_are_not_in_the_document_must_be_checked() {
    let t = with("77.31").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert_eq!(t.fill().await["values"][0]["is_sure"], false);
}

#[tokio::test]
async fn a_corrected_value_counts_as_checked() {
    let t = with("77.31").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    t.fill().await;
    t.s.send_form(&t.admin, "/convert/1/1/values", "value=49.50").await;
    assert_eq!(t.doc().await["document"]["values"][0]["is_sure"], true);
}

#[tokio::test]
async fn new_documents_are_filled_in_too() {
    let t = with("40.00").await;
    t.s.send_form(&t.admin, "/convert/1/columns", "columns=Total").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert_eq!(t.filled().await["values"][0]["text"], "40.00");
}

#[tokio::test]
async fn the_list_names_what_to_check() {
    let t = with("77.31").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    t.fill().await;
    assert!(t.page("/convert/1/csv").await.contains("\"a.pdf\",\"77.31\",\"Total\""));
}

#[tokio::test]
async fn it_stops_when_the_money_is_used() {
    let t = with("40.00").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    t.s.app.db.write(|w| w.put(USES, ONLY, &json!({ "month": &Date::today(&t.s.app.config).iso()[..7], "cost": 50.0 }))).unwrap();
    assert!(t.fill().await["fill_problem"].as_str().unwrap().contains("used up"));
}

#[tokio::test]
async fn the_same_column_twice_is_refused() {
    let t = with("").await;
    assert_eq!(t.s.send_form(&t.admin, "/convert/1/columns", "columns=Total%0Atotal").await.0, 422);
}

// ---- Who may do what ----

#[tokio::test]
async fn programs_need_the_key() {
    let t = with("").await;
    assert_eq!(t.s.request("", Method::POST, "/api/convert?file=a.txt").body("Hi").send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn programs_get_the_text_back() {
    let t = with("").await;
    let key = new_key(&t.s.app).unwrap();
    let answer: Value = t.s.request("", Method::POST, "/api/convert?file=a.txt").bearer_auth(key).body("Hi").send().await.unwrap().json().await.unwrap();
    assert_eq!(answer["markdown"], "Hi\n");
}

#[tokio::test]
async fn private_folders_are_hidden() {
    let t = with("").await;
    t.s.send_form(&t.admin, "/convert/1/edit", "name=Mine").await;
    let other = t.s.add_user(&t.admin, "admin").await;
    assert_eq!(t.s.page(&other, "/convert/1").await.0, 404);
}

#[tokio::test]
async fn viewers_cannot_add_documents() {
    let t = with("").await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.request(&viewer, Method::POST, "/api/folders/1?file=a.txt").body("Hi").send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn a_document_is_only_found_in_its_folder() {
    let t = with("").await;
    t.add("a.txt", b"Hi".to_vec()).await;
    t.s.send_form(&t.admin, "/convert/new", "name=Other").await;
    assert_eq!(t.s.page(&t.admin, "/convert/2/1").await.0, 404);
}

// ---- Files ----

#[tokio::test]
async fn several_files_can_be_uploaded_at_once() {
    let t = with("").await;
    let piece = |name: &str| Piece::bytes(b"Hi".to_vec()).file_name(name.to_owned());
    t.s.request(&t.admin, Method::POST, "/convert/1/files").multipart(Form::new().part("files", piece("a.txt")).part("files", piece("b.txt"))).send().await.unwrap();
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/folders/1", Value::Null).await.1["documents"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_table_can_be_downloaded() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    assert!(t.page("/convert/1/1/tables/1").await.contains("\"Pens\",\"5\",\"9.50\""));
}

#[tokio::test]
async fn everything_comes_in_one_zip() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    let bytes = t.s.request(&t.admin, Method::GET, "/convert/1/zip").send().await.unwrap().bytes().await.unwrap();
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(zip.file_names().map(|n| n.unwrap().into_owned()).collect::<Vec<_>>(), ["0001 a.md", "0001 a - table 1.csv"]);
}

#[tokio::test]
async fn every_page_opens() {
    let t = with("40.00").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    t.fill().await;
    for path in ["", "/new", "/scans", "/key", "/1", "/1/edit", "/1/delete", "/1/columns", "/1/1", "/1/1/file", "/1/1/text"] {
        assert_eq!(t.s.page(&t.admin, &format!("/convert{path}")).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn deleting_a_folder_leaves_nothing() {
    let t = with("").await;
    t.add("a.pdf", pdf(&[INVOICE])).await;
    t.s.send_form(&t.admin, "/convert/1/delete", "").await;
    let left = t.s.app.db.read(|r| Ok((r.list::<Doc>(DOCS)?.len(), r.0.open_table(FILES)?.iter()?.count() + r.0.open_table(PARTS)?.iter()?.count()))).unwrap();
    assert_eq!(left, (0, 0));
}

#[tokio::test]
async fn old_documents_are_forgotten() {
    let s = server_with("[convert]\nkeep_days = 1").await;
    s.app.db.write(|w| w.put(DOCS, 1, &Doc { id: 1, added: 1, ..Doc::default() })).unwrap();
    forget_old(&s.app).unwrap();
    assert!(s.app.db.read(|r| r.get::<Doc>(DOCS, 1)).unwrap().is_none());
}

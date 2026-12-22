use super::mails::send_next;
use crate::mail::fake::{mail_server, Inbox};
use crate::tests::{server_with, Server};
use lopdf::Document;
use pdf_writer::{Pdf, Rect, Ref};
use reqwest::multipart::{Form, Part};
use reqwest::Method;
use serde_json::{json, Value};

fn blank_pdf(pages: i32) -> Vec<u8> {
    let (catalog, tree) = (Ref::new(1), Ref::new(2));
    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree).kids((0..pages).map(|i| Ref::new(3 + i))).count(pages).media_box(Rect::new(0.0, 0.0, 300.0, 400.0));
    for i in 0..pages {
        pdf.page(Ref::new(3 + i)).parent(tree);
    }
    pdf.finish()
}

struct Setup { s: Server, admin: String, inbox: Inbox }

impl Setup {
    /// Document 1 has two pages, and Eve and Bo sign it.
    async fn new(settings: &str, in_order: bool) -> Self {
        let (port, inbox) = mail_server().await;
        let s = server_with(&settings.replace("PORT", &port.to_string())).await;
        let admin = s.setup().await;
        let this = Self { s, admin, inbox };
        assert_eq!(this.upload("Contract", blank_pdf(2)).await.0, 200);
        let people = json!([{ "name": "Eve Moor", "email": "eve@people.example" }, { "name": "Bo Ek", "email": "bo@people.example" }]);
        this.s.call(&this.admin, Method::PUT, "/api/signing/1", json!({ "title": "Contract", "in_order": in_order, "people": people })).await;
        this
    }

    async fn sent(in_order: bool) -> Self {
        let this = Self::new("", in_order).await;
        assert_eq!(this.post("/api/signing/1/send").await, 200);
        this
    }

    async fn mailed(in_order: bool) -> Self {
        let mail = "[server]\nsite = \"https://sign.example\"\n[mail]\nserver = \"127.0.0.1\"\nport = PORT\nsecurity = \"none\"\nfrom = \"Test <hello@sign.example>\"";
        let this = Self::new(mail, in_order).await;
        this.post("/api/signing/1/send").await;
        this.send_mails().await;
        this
    }

    async fn upload(&self, title: &str, pdf: Vec<u8>) -> (u16, Value) {
        let answer = self.s.request(&self.admin, Method::POST, &format!("/api/signing?title={title}&file=c.pdf")).body(pdf).send().await.unwrap();
        (answer.status().as_u16(), answer.json().await.unwrap())
    }

    async fn post(&self, path: &str) -> u16 {
        self.s.call(&self.admin, Method::POST, path, Value::Null).await.0
    }

    async fn doc(&self) -> Value {
        self.s.call(&self.admin, Method::GET, "/api/signing/1", Value::Null).await.1
    }

    async fn link(&self, person: usize) -> String {
        format!("/sign/{}", self.doc().await["people"][person]["token"].as_str().unwrap())
    }

    /// Returns the status and the page.
    async fn form(&self, cookie: &str, path: &str, form: &str) -> (u16, String) {
        let request = self.s.request(cookie, Method::POST, path).header("content-type", "application/x-www-form-urlencoded");
        let answer = request.body(form.to_owned()).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    }

    async fn sign(&self, link: &str, name: &str) -> u16 {
        self.form("", link, &format!("signature={name}&agree=on")).await.0
    }

    async fn sign_all(&self) {
        for (i, name) in ["Eve+Moor", "Bo+Ek"].into_iter().enumerate() {
            assert_eq!(self.sign(&self.link(i).await, name).await, 303);
        }
    }

    async fn pdf(&self, path: &str) -> Vec<u8> {
        self.s.request(&self.admin, Method::GET, path).send().await.unwrap().bytes().await.unwrap().to_vec()
    }

    async fn send_mails(&self) {
        while send_next(&self.s.app).await.unwrap() {}
    }

    fn mails(&self) -> Vec<(String, String)> {
        self.inbox.lock().unwrap().iter().map(|(to, mail)| {
            let subject = mail.lines().find_map(|l| l.strip_prefix("Subject: ")).unwrap_or("");
            (to.clone(), subject.to_owned())
        }).collect()
    }
}

#[tokio::test]
async fn the_signed_pdf_is_the_original_plus_one_page() {
    let t = Setup::sent(false).await;
    t.sign_all().await;
    let (before, after) = (t.pdf("/signing/1/original.pdf").await, t.pdf("/signing/1/signed.pdf").await);
    assert!(before == blank_pdf(2) && after.starts_with(&before));
    assert_eq!(Document::load_mem(&after).unwrap().get_pages().len(), 3);
}

#[tokio::test]
async fn the_last_page_names_everyone() {
    let t = Setup::sent(false).await;
    t.sign_all().await;
    let text = Document::load_mem(&t.pdf("/signing/1/signed.pdf").await).unwrap().extract_text(&[3]).unwrap();
    assert!(text.contains("Eve Moor") && text.contains("bo@people.example"), "{text}");
}

#[tokio::test]
async fn compact_pdfs_can_be_signed_too() {
    let t = Setup::sent(false).await;
    let mut compact = Vec::new();
    Document::load_mem(&blank_pdf(4)).unwrap().save_modern(&mut compact).unwrap();
    assert_eq!(t.upload("Compact", compact).await.1["pages"], 4);
}

#[tokio::test]
async fn files_that_are_no_pdf_are_refused() {
    let t = Setup::sent(false).await;
    for wrong in [vec![], b"hello".to_vec(), b"%PDF-1.7\ntrailer <</Root 1 0 R>>\n%%EOF".to_vec(), blank_pdf(0)] {
        assert_eq!(t.upload("Wrong", wrong).await.0, 422);
    }
}

#[tokio::test]
async fn people_can_be_asked_one_after_the_other() {
    let t = Setup::sent(true).await;
    let second = t.link(1).await;
    assert!(t.s.page("", &second).await.1.contains("your turn yet"));
    t.sign(&second, "Bo+Ek").await;
    assert_eq!(t.doc().await["people"][1]["signed"], Value::Null);
    t.sign_all().await;
    assert_eq!(t.doc().await["stage"], "done");
}

#[tokio::test]
async fn nobody_signs_without_agreeing() {
    let t = Setup::sent(false).await;
    let (status, page) = t.form("", &t.link(0).await, "signature=Eve+Moor").await;
    assert_eq!(status, 422);
    assert!(page.contains("value=\"Eve Moor\"") && page.contains("Tick the box"));
}

#[tokio::test]
async fn letters_the_pdf_cannot_show_are_named() {
    let t = Setup::sent(false).await;
    let (status, page) = t.form("", &t.link(0).await, "signature=%C5%81ucja&agree=on").await;
    assert!(status == 422 && page.contains("these letters: Ł"));
}

#[tokio::test]
async fn a_second_signature_changes_nothing() {
    let t = Setup::sent(false).await;
    let link = t.link(0).await;
    t.sign(&link, "Eve+Moor").await;
    t.sign(&link, "Someone+Else").await;
    assert_eq!(t.doc().await["people"][0]["signature"], "Eve Moor");
}

#[tokio::test]
async fn the_last_two_can_sign_at_the_same_moment() {
    let t = Setup::sent(false).await;
    let (a, b) = (t.link(0).await, t.link(1).await);
    let both = tokio::join!(t.sign(&a, "Eve+Moor"), t.sign(&b, "Bo+Ek"));
    assert_eq!((both, t.doc().await["stage"].as_str()), ((303, 303), Some("done")));
}

#[tokio::test]
async fn declining_ends_it_for_everyone() {
    let t = Setup::sent(false).await;
    t.form("", &format!("{}/decline", t.link(0).await), "reason=Wrong+price").await;
    let doc = t.doc().await;
    assert_eq!((&doc["stage"], &doc["people"][0]["reason"]), (&json!("declined"), &json!("Wrong price")));
    let other = format!("{}/document.pdf", t.link(1).await);
    assert_eq!(t.s.page("", &other).await.0, 404);
}

#[tokio::test]
async fn cancelled_documents_cannot_be_signed() {
    let t = Setup::sent(false).await;
    t.post("/api/signing/1/cancel").await;
    t.sign(&t.link(0).await, "Eve+Moor").await;
    assert_eq!(t.doc().await["people"][0]["signed"], Value::Null);
}

#[tokio::test]
async fn sent_documents_stay_as_they_are() {
    let t = Setup::sent(false).await;
    let change = json!({ "title": "Other", "people": [] });
    assert_eq!(t.s.call(&t.admin, Method::PUT, "/api/signing/1", change).await.0, 409);
}

#[tokio::test]
async fn only_admins_delete_signed_documents() {
    let t = Setup::sent(false).await;
    t.sign_all().await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&editor, Method::DELETE, "/api/signing/1", Value::Null).await.0, 403);
    let link = t.link(0).await;
    assert_eq!(t.s.call(&t.admin, Method::DELETE, "/api/signing/1", Value::Null).await.0, 200);
    assert_eq!(t.s.page("", &link).await.0, 404);
}

#[tokio::test]
async fn viewers_see_no_documents() {
    let t = Setup::sent(false).await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    for path in ["/signing", "/signing/1", "/signing/1/original.pdf", "/api/signing/1"] {
        assert_eq!(t.s.page(&viewer, path).await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn emails_go_out_when_it_is_their_turn() {
    let t = Setup::mailed(true).await;
    assert_eq!(t.mails(), [("eve@people.example".into(), "Please sign: Contract".into())]);
}

/// The path of the link in the last email.
fn mailed_link(t: &Setup) -> String {
    let inbox = t.inbox.lock().unwrap();
    let mail = &inbox.last().unwrap().1;
    let from = mail.find("/sign/").unwrap();
    mail[from..from + "/sign/".len() + 64].to_owned()
}

#[tokio::test]
async fn everyone_gets_an_email_at_the_end() {
    let t = Setup::mailed(true).await;
    for name in ["Eve+Moor", "Bo+Ek"] {
        assert_eq!(t.sign(&mailed_link(&t), name).await, 303);
        t.send_mails().await;
    }
    let subjects: Vec<String> = t.mails().into_iter().map(|m| m.1).collect();
    assert_eq!(subjects, ["Please sign: Contract", "Please sign: Contract", "Signed: Contract", "Signed: Contract"]);
}

#[tokio::test]
async fn staff_do_not_see_links_that_were_emailed() {
    let t = Setup::mailed(false).await;
    assert_eq!(t.doc().await["people"][0]["token"], "");
    assert!(!t.s.page(&t.admin, "/signing/1").await.1.contains("/sign/"));
}

#[tokio::test]
async fn a_new_address_gets_a_new_link() {
    let t = Setup::mailed(true).await;
    let old = mailed_link(&t);
    t.form(&t.admin, "/signing/1/people/0", "email=eve%40new.example").await;
    t.send_mails().await;
    assert_eq!(t.mails().last().unwrap().0, "eve@new.example");
    assert_eq!(t.s.page("", &old).await.0, 404);
}

#[tokio::test]
async fn a_refused_address_is_shown() {
    let t = Setup::mailed(true).await;
    t.form(&t.admin, "/signing/1/people/0", "email=refused%40new.example").await;
    t.send_mails().await;
    assert!(t.doc().await["people"][0]["problem"].as_str().unwrap().contains("no such person"));
}

#[tokio::test]
async fn emails_wait_while_the_mail_server_is_down() {
    let t = Setup::mailed(true).await;
    t.form(&t.admin, "/signing/1/people/0", "email=broken%40new.example").await;
    t.send_mails().await;
    assert!(t.doc().await["people"][0]["problem"].as_str().unwrap().contains("trying again"));
}

#[tokio::test]
async fn a_pdf_can_be_uploaded_on_the_page() {
    let t = Setup::sent(false).await;
    let upload = |bytes: Vec<u8>| Form::new().text("title", "").part("file", Part::bytes(bytes).file_name("Lease_2027.pdf"));
    let answer = t.s.request(&t.admin, Method::POST, "/signing/new").multipart(upload(blank_pdf(1))).send().await.unwrap();
    assert_eq!(answer.headers()["location"], "/signing/2/edit");
    assert!(t.s.page(&t.admin, "/signing/2/edit").await.1.contains("value=\"Lease 2027\""));
    let answer = t.s.request(&t.admin, Method::POST, "/signing/new").multipart(upload(vec![0; super::MOST_BYTES + 200_000])).send().await.unwrap();
    assert_eq!(answer.status(), 422);
}

#[tokio::test]
async fn the_pdf_may_only_be_shown_inside_this_site() {
    let t = Setup::sent(false).await;
    let answer = t.s.request("", Method::GET, &format!("{}/document.pdf", t.link(0).await)).send().await.unwrap();
    assert_eq!(answer.headers()["content-security-policy"], "frame-ancestors 'self'");
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::sent(false).await;
    t.form(&t.admin, "/signing/1/copy", "").await;
    for path in ["/signing", "/signing/new", "/signing/1", "/signing/1/cancel", "/signing/2", "/signing/2/edit", "/signing/2/delete", &t.link(0).await] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

use crate::tests::{server, Server};
use reqwest::Method;
use serde_json::{json, Value};

/// One survey with a question of each kind, numbered 1 to 5.
fn survey() -> Value {
    json!({ "title": "Your visit", "questions": [
        { "text": "How was it?", "kind": "rating", "required": true },
        { "text": "Recommend us?", "kind": "recommend" },
        { "text": "How did you hear of us?", "kind": "one", "options": ["Friend", "Search"] },
        { "text": "What did you use?", "kind": "many", "options": ["Pool", "Bar & grill"] },
        { "text": "Anything else?", "kind": "text" },
    ] })
}

struct Setup { s: Server, admin: String, link: String }

impl Setup {
    async fn new() -> Self {
        let s = server().await;
        let admin = s.setup().await;
        let made = s.call(&admin, Method::POST, "/api/surveys", survey()).await.1;
        let link = format!("/s/{}", made["code"].as_str().unwrap());
        s.call(&admin, Method::POST, "/api/surveys/1/open", Value::Null).await;
        Self { s, admin, link }
    }

    async fn send_to(&self, cookie: &str, path: &str, form: &'static str) -> (u16, String) {
        let request = self.s.request(cookie, Method::POST, path).header("content-type", "application/x-www-form-urlencoded");
        let answer = request.body(form).send().await.unwrap();
        (answer.status().as_u16(), answer.text().await.unwrap())
    }

    async fn answer(&self, form: &'static str) -> (u16, String) {
        self.send_to("", &self.link, form).await
    }

    async fn answers(&self) -> Value {
        self.s.call(&self.admin, Method::GET, "/api/surveys/1/answers", Value::Null).await.1
    }

    async fn put(&self, body: Value) -> u16 {
        self.s.call(&self.admin, Method::PUT, "/api/surveys/1", body).await.0
    }
}

#[tokio::test]
async fn every_kind_of_answer_is_kept() {
    let t = Setup::new().await;
    assert_eq!(t.answer("q1=4&q2=10&q3=Search&q4=Bar+%26+grill&q4=Pool&q5=Nice+staff").await.0, 200);
    assert_eq!(t.answers().await[0]["replies"], json!({ "1": 4, "2": 10, "3": ["Search"], "4": ["Pool", "Bar & grill"], "5": "Nice staff" }));
}

#[tokio::test]
async fn optional_questions_can_be_skipped() {
    let t = Setup::new().await;
    assert_eq!(t.answer("q1=4&q5=").await.0, 200);
    assert_eq!(t.answers().await[0]["replies"], json!({ "1": 4 }));
}

#[tokio::test]
async fn answers_the_form_cannot_give_are_refused() {
    let t = Setup::new().await;
    for form in ["", "q5=Hi", "q1=6", "q1=0", "q1=x", "q1=4&q2=11", "q1=4&q3=Radio", "q1=4&q3=Friend&q3=Search", "q1=4&q4=Pool&q4=Spa"] {
        assert_eq!(t.answer(form).await.0, 422, "{form}");
    }
    assert_eq!(t.answers().await, json!([]));
}

#[tokio::test]
async fn a_refused_form_keeps_what_was_typed() {
    let t = Setup::new().await;
    assert!(t.answer("q5=Long+story").await.1.contains("Long story"));
}

#[tokio::test]
async fn closed_surveys_take_no_answers() {
    let t = Setup::new().await;
    t.s.call(&t.admin, Method::POST, "/api/surveys/1/close", Value::Null).await;
    assert_eq!(t.answer("q1=4").await.0, 404);
    assert_eq!(t.s.page("", &t.link).await.0, 404);
}

#[tokio::test]
async fn programs_that_fill_in_everything_are_ignored() {
    let t = Setup::new().await;
    assert_eq!(t.answer("q1=4&website=spam").await.0, 200);
    assert_eq!(t.answers().await, json!([]));
}

#[tokio::test]
async fn questions_are_fixed_once_people_answered() {
    let t = Setup::new().await;
    t.answer("q1=4").await;
    let mut now = t.s.call(&t.admin, Method::GET, "/api/surveys/1", Value::Null).await.1;
    now["questions"][0]["text"] = json!("How was your stay?");
    now["questions"].as_array_mut().unwrap().swap(0, 1);
    assert_eq!(t.put(now.clone()).await, 200, "wording and order can change");
    now["questions"][2]["options"] = json!(["Friend", "Radio"]);
    assert_eq!(t.put(now.clone()).await, 409);
    now["questions"].as_array_mut().unwrap().remove(2);
    assert_eq!(t.put(now).await, 409);
}

#[tokio::test]
async fn a_survey_needs_questions_and_options() {
    let t = Setup::new().await;
    assert_eq!(t.put(json!({ "title": "Empty" })).await, 409, "it is open");
    assert_eq!(t.put(json!({ "title": "A", "questions": [{ "text": "?", "kind": "one", "options": ["Same", " Same "] }] })).await, 422);
}

#[tokio::test]
async fn results_show_the_average_and_the_words() {
    let t = Setup::new().await;
    t.answer("q1=5&q5=%3Cb%3EGreat").await;
    t.answer("q1=4").await;
    let page = t.s.page(&t.admin, "/surveys/1").await.1;
    assert!(page.contains("4.5 of 5 on average"));
    assert!(page.contains("&lt;b&gt;Great"));
}

#[tokio::test]
async fn one_answer_can_be_deleted() {
    let t = Setup::new().await;
    t.answer("q1=5").await;
    t.answer("q1=1").await;
    t.send_to(&t.admin, "/surveys/1/answers/2/delete", "").await;
    assert_eq!(t.answers().await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_spreadsheet_does_not_run_what_people_wrote() {
    let t = Setup::new().await;
    t.answer("q1=5&q5=%3D1%2B1").await;
    assert!(t.s.page(&t.admin, "/surveys/1/export.csv").await.1.contains("\"'=1+1\""));
}

#[tokio::test]
async fn questions_can_be_added_and_moved_on_the_pages() {
    let t = Setup::new().await;
    assert_eq!(t.send_to(&t.admin, "/surveys/1/questions/new", "text=Where%3F&kind=one&options=Here%0D%0AThere&required=on").await.0, 303);
    t.send_to(&t.admin, "/surveys/1/questions/6/up", "").await;
    let now = t.s.call(&t.admin, Method::GET, "/api/surveys/1", Value::Null).await.1;
    assert_eq!(now["questions"][4], json!({ "id": 6, "text": "Where?", "kind": "one", "options": ["Here", "There"], "required": true }));
}

#[tokio::test]
async fn a_copy_starts_without_answers() {
    let t = Setup::new().await;
    t.answer("q1=5").await;
    assert_eq!(t.send_to(&t.admin, "/surveys/1/copy", "").await.0, 303);
    assert_eq!(t.s.call(&t.admin, Method::GET, "/api/surveys/2/answers", Value::Null).await.1, json!([]));
}

#[tokio::test]
async fn viewers_can_read_but_not_change() {
    let t = Setup::new().await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.page(&viewer, "/surveys/1").await.0, 200);
    for path in ["/surveys/1/close", "/surveys/1/delete", "/surveys/1/copy", "/surveys/new", "/surveys/1/questions/1/down", "/surveys/1/answers/1/delete"] {
        assert_eq!(t.send_to(&viewer, path, "title=A&intro=&thanks=").await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::new().await;
    t.answer("q1=5&q2=3&q3=Friend&q4=Pool&q5=Hi").await;
    for path in ["/surveys", "/surveys/new", "/surveys/1", "/surveys/1/preview", "/surveys/1/edit", "/surveys/1/delete", "/surveys/1/answers",
        "/surveys/1/answers/1/delete", "/surveys/1/questions/new", "/surveys/1/questions/3", "/surveys/1/questions/3/delete", &t.link] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

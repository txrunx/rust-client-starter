use super::*;
use crate::tests::{listen, server, server_with, Server};
use axum::http::StatusCode;
use reqwest::multipart::{Form, Part};
use reqwest::Method;

const SALES: &str = "Day,Region,Product,Amount\n2026-01-05,North,Bike,$100\n2026-01-20,South,Bike,$50\n2026-03-02,North,Lock,$20\n2026-03-09,North,Bike,$200\n";

struct Setup { s: Server, admin: String }

impl Setup {
    async fn new() -> Self {
        let s = server().await;
        let admin = s.setup().await;
        let t = Self { s, admin };
        assert_eq!(t.upload(SALES).await.0, 200);
        t
    }

    async fn upload(&self, text: &str) -> (u16, Value) {
        let answer = self.s.request(&self.admin, Method::POST, "/api/data/file?name=Sales.csv").body(text.to_owned()).send().await.unwrap();
        (answer.status().as_u16(), answer.json().await.unwrap())
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.s.call(&self.admin, method, path, body).await;
        (status, body)
    }

    /// Puts one chart on a new board and returns the board's address.
    async fn board(&self, chart: Value) -> String {
        let id = self.call(Method::POST, "/api/boards", json!({ "name": "Sales" })).await.1["id"].clone();
        assert_eq!(self.call(Method::POST, &format!("/api/boards/{id}/charts"), chart).await.0, 200);
        format!("/api/boards/{id}")
    }

    /// Labels and values of a chart, like "North 320, South 50".
    async fn numbers(&self, chart: Value) -> String {
        let board = self.board(chart).await;
        rows(&self.call(Method::GET, &board, Value::Null).await.1)
    }
}

fn rows(board: &Value) -> String {
    let text = |v: &Value| v["values"].as_array().unwrap().iter().map(|n| if n.is_null() { "-".into() } else { n.as_f64().unwrap().to_string() }).collect::<Vec<_>>().join("+");
    board["charts"][0]["rows"].as_array().unwrap().iter().map(|r| format!("{} {}", r["label"].as_str().unwrap(), text(r)).trim().to_owned()).collect::<Vec<_>>().join(", ")
}

fn total_by(by: &str) -> Value {
    json!({ "source": 1, "shape": "bars", "how": "sum", "what": "Amount", "by": by })
}

#[tokio::test]
async fn totals_are_added_up_by_name() {
    assert_eq!(Setup::new().await.numbers(total_by("Region")).await, "North 320, South 50");
}

#[tokio::test]
async fn quiet_months_are_shown_as_zero() {
    let mut chart = total_by("Day");
    chart["step"] = json!("month");
    assert_eq!(Setup::new().await.numbers(chart).await, "Jan 2026 150, Feb 2026 0, Mar 2026 220");
}

#[tokio::test]
async fn an_average_of_nothing_is_left_open() {
    let mut chart = total_by("Day");
    (chart["how"], chart["step"]) = (json!("average"), json!("month"));
    assert_eq!(Setup::new().await.numbers(chart).await, "Jan 2026 75, Feb 2026 -, Mar 2026 110");
}

#[tokio::test]
async fn totals_can_be_split_by_a_column() {
    let mut chart = total_by("Product");
    chart["split"] = json!("Region");
    assert_eq!(Setup::new().await.numbers(chart).await, "Bike 300+50, Lock 20+0");
}

#[tokio::test]
async fn filters_leave_rows_out() {
    let mut chart = total_by("Region");
    chart["filters"] = json!([{ "column": "Amount", "op": "min", "value": "60" }]);
    assert_eq!(Setup::new().await.numbers(chart).await, "North 300");
}

#[tokio::test]
async fn small_groups_are_put_together() {
    let t = Setup::new().await;
    let many: String = (1..=5).map(|n| format!("Shop {n},{}\n", 10 * n)).collect();
    t.upload(&format!("Shop,Visits\n{many}")).await;
    let chart = json!({ "source": 2, "how": "sum", "what": "Visits", "by": "Shop", "most": 2 });
    assert_eq!(t.numbers(chart).await, "Shop 5 50, Shop 4 40, Other (3 more) 60");
}

#[tokio::test]
async fn different_values_are_counted_once() {
    let chart = json!({ "source": 1, "shape": "number", "how": "different", "what": "Product" });
    assert_eq!(Setup::new().await.numbers(chart).await, "2");
}

#[tokio::test]
async fn chosen_days_change_the_board() {
    let t = Setup::new().await;
    let board = t.board(total_by("Region")).await;
    let shown = t.call(Method::GET, &format!("{board}?from=2026-01-01&to=2026-01-31"), Value::Null).await.1;
    assert_eq!(rows(&shown), "North 100, South 50");
}

#[tokio::test]
async fn a_month_that_is_cut_off_says_so() {
    let t = Setup::new().await;
    let mut chart = total_by("Day");
    chart["step"] = json!("month");
    let board = t.board(chart).await;
    let shown = t.call(Method::GET, &format!("{board}?from=2026-01-10&to=2026-01-31"), Value::Null).await.1;
    assert_eq!(rows(&shown), "Jan 2026, in part 50");
}

#[tokio::test]
async fn a_number_is_compared_with_the_days_before() {
    let t = Setup::new().await;
    let board = t.board(json!({ "source": 1, "shape": "number", "how": "sum", "what": "Amount" })).await;
    let shown = t.call(Method::GET, &format!("{board}?from=2026-03-05&to=2026-03-11"), Value::Null).await.1;
    assert_eq!(shown["charts"][0]["before"], 20.0);
}

#[tokio::test]
async fn days_before_the_first_number_are_not_compared() {
    let t = Setup::new().await;
    let board = t.board(json!({ "source": 1, "shape": "number", "how": "sum", "what": "Amount" })).await;
    let shown = t.call(Method::GET, &format!("{board}?from=2026-01-05&to=2026-03-11"), Value::Null).await.1;
    assert_eq!(shown["charts"][0]["before"], Value::Null);
}

#[tokio::test]
async fn a_chart_that_cannot_be_drawn_is_refused() {
    let t = Setup::new().await;
    t.call(Method::POST, "/api/boards", json!({ "name": "Sales" })).await;
    let chart = json!({ "source": 1, "how": "sum", "what": "Region", "by": "Product" });
    assert_eq!(t.call(Method::POST, "/api/boards/1/charts", chart).await.0, 422);
}

#[tokio::test]
async fn the_first_board_is_made_from_the_columns() {
    let t = Setup::new().await;
    let board = t.call(Method::POST, "/api/boards", json!({ "source": 1 })).await.1;
    let titles: Vec<&str> = board["charts"].as_array().unwrap().iter().map(|c| c["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Amount, total", "Number of entries", "Amount over time", "Amount by Region", "Amount by Product"]);
}

#[tokio::test]
async fn a_newer_file_changes_the_charts() {
    let t = Setup::new().await;
    let board = t.board(total_by("Region")).await;
    t.call(Method::GET, &board, Value::Null).await;
    // Other order of columns, on purpose.
    let answer = t.s.request(&t.admin, Method::PUT, "/api/data/1/file").body("Amount,Region\n$7,West\n").send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(rows(&t.call(Method::GET, &board, Value::Null).await.1), "West 7");
}

#[tokio::test]
async fn a_missing_column_is_named() {
    let t = Setup::new().await;
    let board = t.board(total_by("Region")).await;
    t.s.request(&t.admin, Method::PUT, "/api/data/1/file").body("Amount,Area\n$7,West\n").send().await.unwrap();
    assert_eq!(t.call(Method::GET, &board, Value::Null).await.1["charts"][0]["error"], "The data has no column \"Region\" any more");
}

#[tokio::test]
async fn a_chosen_kind_of_column_is_kept() {
    let t = Setup::new().await;
    t.call(Method::PUT, "/api/data/1", json!({ "name": "Sales", "columns": [{ "name": "Amount", "kind": "text" }] })).await;
    let answer = t.s.request(&t.admin, Method::PUT, "/api/data/1/file").body(SALES).send().await.unwrap();
    assert_eq!(answer.json::<Value>().await.unwrap()["columns"][3]["kind"], "text");
}

#[tokio::test]
async fn a_chosen_unit_is_kept() {
    let t = Setup::new().await;
    t.call(Method::PUT, "/api/data/1", json!({ "name": "Sales", "columns": [{ "name": "Amount", "kind": "number", "unit": "EUR" }] })).await;
    let answer = t.s.request(&t.admin, Method::PUT, "/api/data/1/file").body(SALES).send().await.unwrap();
    assert_eq!(answer.json::<Value>().await.unwrap()["columns"][3]["unit"], "EUR");
}

#[tokio::test]
async fn data_in_use_cannot_be_deleted() {
    let t = Setup::new().await;
    t.board(total_by("Region")).await;
    assert_eq!(t.call(Method::DELETE, "/api/data/1", Value::Null).await.0, 409);
}

/// A website whose table can be changed during a test.
async fn website(table: Arc<Mutex<(u16, String)>>) -> String {
    let router = Router::new().fallback(move || {
        let (status, text) = table.lock().unwrap().clone();
        async move { (StatusCode::from_u16(status).unwrap(), text) }
    });
    format!("http://{}/table.csv", listen(router).await)
}

async fn linked() -> (Setup, Arc<Mutex<(u16, String)>>) {
    let s = server_with("[charts]\nallow_private_addresses = true").await;
    let admin = s.setup().await;
    let table = Arc::new(Mutex::new((200, SALES.to_owned())));
    let url = website(table.clone()).await;
    let t = Setup { s, admin };
    assert_eq!(t.call(Method::POST, "/api/data", json!({ "name": "Online", "url": url, "every_hours": 1 })).await.0, 200);
    (t, table)
}

#[tokio::test]
async fn a_link_is_read_again() {
    let (t, table) = linked().await;
    table.lock().unwrap().1 = "Region,Amount\nWest,5\n".into();
    assert_eq!(t.call(Method::POST, "/api/data/1/refresh", Value::Null).await.1["rows"], 1);
}

#[tokio::test]
async fn numbers_stay_when_a_link_breaks() {
    let (t, table) = linked().await;
    table.lock().unwrap().0 = 403;
    let source = t.call(Method::POST, "/api/data/1/refresh", Value::Null).await.1;
    assert_eq!((&source["rows"], source["error"].is_string()), (&json!(4), true));
}

#[tokio::test]
async fn links_into_the_own_network_are_refused() {
    let t = Setup::new().await;
    let url = website(Arc::default()).await;
    let answer = t.call(Method::POST, "/api/data", json!({ "name": "A", "url": url, "every_hours": 1 })).await;
    assert_eq!(answer.1["error"], "Private network addresses are not allowed");
}

#[test]
fn links_are_read_again_when_their_time_has_come() {
    let link = Some(Link { url: String::new(), every_hours: 2 });
    let source = Source { id: 1, name: String::new(), link, sheet: String::new(), file: String::new(), columns: vec![], rows: 0, revision: 1, updated: 0, tried: 0, error: None };
    assert_eq!((is_due(&source, 7_199_999), is_due(&source, 7_200_000)), (false, true));
}

#[test]
fn google_links_lead_to_the_table() {
    let url = direct("https://docs.google.com/spreadsheets/d/AbC/edit?usp=sharing#gid=42").unwrap();
    assert_eq!(url.as_str(), "https://docs.google.com/spreadsheets/d/AbC/export?format=csv&gid=42");
}

#[test]
fn published_google_links_lead_to_the_table() {
    let url = direct("https://docs.google.com/spreadsheets/d/e/2PACX-1/pubhtml").unwrap();
    assert_eq!(url.as_str(), "https://docs.google.com/spreadsheets/d/e/2PACX-1/pub?output=csv");
}

#[tokio::test]
async fn viewers_cannot_add_data() {
    let t = Setup::new().await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    let answer = t.s.request(&viewer, Method::POST, "/api/data/file?name=a.csv").body(SALES).send().await.unwrap();
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_shared_board_opens_without_an_account() {
    let t = Setup::new().await;
    let board = t.board(total_by("Region")).await;
    let token = t.call(Method::PUT, &format!("{board}/share"), json!(true)).await.1;
    assert!(t.s.page("", &format!("/board/{}", token.as_str().unwrap())).await.1.contains("$320.00"));
}

#[tokio::test]
async fn a_stopped_link_shows_nothing() {
    let t = Setup::new().await;
    let board = t.board(total_by("Region")).await;
    let token = t.call(Method::PUT, &format!("{board}/share"), json!(true)).await.1;
    t.call(Method::PUT, &format!("{board}/share"), json!(false)).await;
    assert_eq!(t.s.page("", &format!("/board/{}", token.as_str().unwrap())).await.0, 404);
}

#[tokio::test]
async fn names_from_a_file_are_never_run_as_code() {
    let t = Setup::new().await;
    t.upload("Shop,Visits\n<script>alert(1)</script>,3\n").await;
    t.board(json!({ "source": 2, "how": "sum", "what": "Visits", "by": "Shop" })).await;
    assert!(!t.s.page(&t.admin, "/boards/1").await.1.contains("<script"));
}

#[tokio::test]
async fn a_file_can_be_uploaded_on_the_page() {
    let t = Setup::new().await;
    let form = Form::new().text("name", "").text("url", "").part("file", Part::text(SALES).file_name("January.csv"));
    let answer = t.s.request(&t.admin, Method::POST, "/data/new").multipart(form).send().await.unwrap();
    assert_eq!(answer.headers()["location"], "/data/2");
}

#[tokio::test]
async fn a_chart_can_be_saved_on_the_page() {
    let t = Setup::new().await;
    t.call(Method::POST, "/api/boards", json!({ "name": "Sales" })).await;
    let form = "source=1&title=&shape=lines&how=sum&what=Amount&by=Day&step=month&split=&most=&column0=Region&op0=is&value0=north&action=save";
    assert_eq!(t.s.send_form(&t.admin, "/boards/1/charts/0", form).await.0, 303);
    assert_eq!(rows(&t.call(Method::GET, "/api/boards/1", Value::Null).await.1), "Jan 2026 100, Feb 2026 0, Mar 2026 220");
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::new().await;
    t.call(Method::POST, "/api/boards", json!({ "source": 1 })).await;
    for path in ["/boards", "/boards/new", "/boards/1", "/boards/1?range=year", "/boards/1/edit", "/boards/1/delete", "/boards/1/charts/0", "/boards/1/charts/3", "/boards/1/charts/3/numbers.csv", "/data", "/data/new", "/data/1", "/data/1/delete"] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

use super::*;
use crate::mail::fake::mail_server;
use crate::tests::{listen, server, server_with, Server};
use axum::routing::any;
use reqwest::Method;

type Shared<T> = Arc<Mutex<T>>;

/// Another program that keeps what it gets and answers with the texts in line, the last one again and again.
async fn other(answers: &[(u16, &str)]) -> (String, Shared<Vec<(String, HeaderMap, String)>>) {
    let got: Shared<Vec<(String, HeaderMap, String)>> = Default::default();
    let line: Shared<Vec<(u16, String)>> = Arc::new(Mutex::new(answers.iter().rev().map(|a| (a.0, a.1.to_owned())).collect()));
    let kept = got.clone();
    let answer = move |uri: axum::http::Uri, headers: HeaderMap, body: String| async move {
        kept.lock().unwrap().push((uri.to_string(), headers, body));
        let mut line = line.lock().unwrap();
        let (status, text) = if line.len() > 1 { line.pop().unwrap() } else { line.first().cloned().unwrap_or((200, "{}".into())) };
        (StatusCode::from_u16(status).unwrap(), text)
    };
    let address = listen(Router::new().fallback(any(answer))).await;
    (format!("http://{address}"), got)
}

struct Setup { s: Server, cookie: String }

async fn setup_with(settings: &str) -> Setup {
    let s = server_with(&format!("[flows]\nallow_private_addresses = true\n{settings}")).await;
    let cookie = s.setup().await;
    tokio::spawn(run_flows(s.app.clone()));
    Setup { s, cookie }
}

async fn setup() -> Setup {
    setup_with("").await
}

impl Setup {
    async fn add(&self, start: Value, steps: Value) -> Value {
        let body = json!({ "name": "Test", "on": true, "start": start, "steps": steps });
        let (status, flow, _) = self.s.call(&self.cookie, Method::POST, "/api/flows", body).await;
        assert_eq!(status, 200, "{flow}");
        flow
    }

    async fn refused(&self, start: Value, steps: Value) -> bool {
        let body = json!({ "name": "Test", "on": true, "start": start, "steps": steps });
        self.s.call(&self.cookie, Method::POST, "/api/flows", body).await.0 == 422
    }

    async fn get(&self, path: &str) -> Value {
        self.s.call(&self.cookie, Method::GET, path, Value::Null).await.1
    }

    async fn send(&self, flow: &Value, body: Value) -> u16 {
        self.s.call("", Method::POST, &format!("/hook/{}", flow["token"].as_str().unwrap()), body).await.0
    }

    /// The newest run of this flow, once it is over or waits.
    async fn run(&self, flow: &Value) -> Value {
        for _ in 0..500 {
            let runs = self.get(&format!("/api/flows/{}/runs", flow["id"])).await;
            if let Some(run) = runs.get(0).filter(|r| r["stage"] != "running") { return self.get(&format!("/api/runs/{}", run["id"])).await }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the run didn't end");
    }

    /// Runs these steps with this content and gives back the whole run.
    async fn try_steps(&self, body: Value, steps: Value) -> Value {
        let flow = self.add(json!({ "when": "web" }), steps).await;
        assert_eq!(self.send(&flow, body).await, 200);
        self.run(&flow).await
    }
}

fn set(values: &str) -> Value {
    json!({ "do": "set", "values": values })
}

fn request(url: &str) -> Value {
    json!({ "do": "request", "method": "GET", "url": url })
}

fn steps_of(run: &Value) -> Vec<u64> {
    run["steps"].as_array().unwrap().iter().map(|s| s["step"].as_u64().unwrap()).collect()
}

// ---- Values ----

#[tokio::test]
async fn sent_values_can_be_used_in_steps() {
    let run = setup().await.try_steps(json!({ "customer": { "name": "Ann" } }), json!([set("a = Hello {{trigger.body.customer.name}}")])).await;
    assert_eq!(run["steps"][1]["gave"]["a"], "Hello Ann");
}

#[tokio::test]
async fn a_single_value_keeps_its_kind() {
    let run = setup().await.try_steps(json!({ "n": 5 }), json!([set("a = {{trigger.body.n}}")])).await;
    assert_eq!(run["steps"][1]["gave"]["a"], 5);
}

#[tokio::test]
async fn values_of_earlier_steps_can_be_used() {
    let run = setup().await.try_steps(json!({}), json!([set("a = one"), set("b = {{step1.a | upper}}")])).await;
    assert_eq!(run["steps"][2]["gave"]["b"], "ONE");
}

#[tokio::test]
async fn a_name_that_leads_to_nothing_is_reported() {
    let run = setup().await.try_steps(json!({}), json!([set("a = {{trigger.body.nmae}}")])).await;
    assert_eq!(run["steps"][1]["missing"], json!(["trigger.body.nmae"]));
}

#[tokio::test]
async fn brackets_inside_a_value_are_not_filled_in() {
    let t = setup().await;
    save_secret(&t.s.app, "key", "very-secret").unwrap();
    let run = t.try_steps(json!({ "name": "{{secret.key}}" }), json!([set("a = {{trigger.body.name}}")])).await;
    assert_eq!(run["steps"][1]["gave"]["a"], "{{secret.key}}");
}

#[tokio::test]
async fn forms_are_understood() {
    let t = setup().await;
    let flow = t.add(json!({ "when": "web" }), json!([set("a = {{trigger.body.name}}")])).await;
    let path = format!("/hook/{}", flow["token"].as_str().unwrap());
    t.s.send_form("", &path, "name=Ann+Lee").await;
    assert_eq!(t.run(&flow).await["steps"][1]["gave"]["a"], "Ann Lee");
}

// ---- Requests ----

#[tokio::test]
async fn an_answer_can_be_used_later() {
    let (url, _) = other(&[(200, r#"{"price": 12}"#)]).await;
    let run = setup().await.try_steps(json!({}), json!([request(&url), set("a = {{step1.body.price}}")])).await;
    assert_eq!(run["steps"][2]["gave"]["a"], 12);
}

#[tokio::test]
async fn a_quote_in_a_value_does_not_break_json() {
    let (url, got) = other(&[]).await;
    setup().await.try_steps(json!({ "name": "A \"B\"" }), json!([{ "do": "request", "method": "POST", "url": url, "body": "{\"n\": \"{{trigger.body.name}}\"}" }])).await;
    assert_eq!(serde_json::from_str::<Value>(&got.lock().unwrap()[0].2).unwrap(), json!({ "n": "A \"B\"" }));
}

#[tokio::test]
async fn a_value_in_an_address_stays_one_part() {
    let (url, got) = other(&[]).await;
    setup().await.try_steps(json!({ "id": "../admin?x" }), json!([request(&format!("{url}/orders/{{{{trigger.body.id}}}}"))])).await;
    assert_eq!(got.lock().unwrap()[0].0, "/orders/..%2Fadmin%3Fx");
}

#[tokio::test]
async fn headers_are_sent() {
    let (url, got) = other(&[]).await;
    let t = setup().await;
    save_secret(&t.s.app, "shop", "abcdef").unwrap();
    t.try_steps(json!({}), json!([{ "do": "request", "method": "GET", "url": url, "headers": "Authorization: Bearer {{secret.shop}}" }])).await;
    assert_eq!(got.lock().unwrap()[0].1["authorization"], "Bearer abcdef");
}

#[tokio::test]
async fn a_busy_server_is_asked_again() {
    let (url, got) = other(&[(503, ""), (200, "{}")]).await;
    let run = setup().await.try_steps(json!({}), json!([request(&url)])).await;
    assert_eq!((run["run"]["stage"].as_str(), got.lock().unwrap().len()), (Some("done"), 2));
}

#[tokio::test]
async fn a_refusal_is_not_repeated() {
    let (url, got) = other(&[(400, "no")]).await;
    setup().await.try_steps(json!({}), json!([request(&url)])).await;
    assert_eq!(got.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn private_addresses_are_refused() {
    let s = server().await;
    let cookie = s.setup().await;
    tokio::spawn(run_flows(s.app.clone()));
    let run = Setup { s, cookie }.try_steps(json!({}), json!([request("http://127.0.0.1:9/")])).await;
    assert_eq!(run["steps"][1]["gave"]["error"], "Addresses inside the own network are not allowed");
}

#[tokio::test]
async fn chat_messages_are_sent() {
    let (url, got) = other(&[]).await;
    setup().await.try_steps(json!({ "n": 7 }), json!([{ "do": "message", "to": "slack", "url": url, "text": "Order {{trigger.body.n}}" }])).await;
    assert_eq!(got.lock().unwrap()[0].2, r#"{"text":"Order 7"}"#);
}

#[tokio::test]
async fn emails_are_sent() {
    let (port, inbox) = mail_server().await;
    let t = setup_with(&format!("[mail]\nserver = \"127.0.0.1\"\nport = {port}\nsecurity = \"none\"\nfrom = \"Shop <shop@example.com>\"")).await;
    let run = t.try_steps(json!({ "mail": "kim@example.com" }), json!([{ "do": "email", "to": "{{trigger.body.mail}}", "subject": "Hi", "text": "Thanks" }])).await;
    assert_eq!(inbox.lock().unwrap().first().map(|m| m.0.clone()).as_deref(), Some("kim@example.com"), "{run}");
}

// ---- The way through ----

#[tokio::test]
async fn a_check_takes_one_way() {
    let steps = json!([{ "do": "check", "left": "{{trigger.body.total}}", "test": "more", "right": "100", "yes": [set("a = big")], "no": [set("a = small")] }]);
    let run = setup().await.try_steps(json!({ "total": 250 }), steps).await;
    assert_eq!(steps_of(&run), [0, 1, 2]);
}

#[tokio::test]
async fn steps_after_a_check_run_too() {
    let steps = json!([{ "do": "check", "left": "a", "test": "is", "right": "b", "yes": [set("a = 1")] }, set("a = 2")]);
    assert_eq!(steps_of(&setup().await.try_steps(json!({}), steps).await), [0, 1, 3]);
}

#[tokio::test]
async fn each_entry_gets_its_turn() {
    let steps = json!([{ "do": "each", "list": "{{trigger.body}}", "steps": [set("a = {{number}}: {{item.n}}")] }]);
    let run = setup().await.try_steps(json!([{ "n": "x" }, { "n": "y" }]), steps).await;
    assert_eq!((&run["steps"][2]["gave"]["a"], &run["steps"][3]["gave"]["a"]), (&json!("1: x"), &json!("2: y")));
}

#[tokio::test]
async fn stop_ends_the_run() {
    let run = setup().await.try_steps(json!({}), json!([{ "do": "stop" }, set("a = 1")])).await;
    assert_eq!(steps_of(&run), [0, 1]);
}

#[tokio::test]
async fn a_failed_step_ends_the_run() {
    let (url, _) = other(&[(404, "")]).await;
    let run = setup().await.try_steps(json!({}), json!([request(&url), set("a = 1")])).await;
    assert_eq!((run["run"]["stage"].as_str(), steps_of(&run)), (Some("failed"), vec![0, 1]));
}

#[tokio::test]
async fn a_failed_step_can_be_passed_over() {
    let (url, _) = other(&[(404, "")]).await;
    let mut step = request(&url);
    step["go_on"] = json!(true);
    assert_eq!(setup().await.try_steps(json!({}), json!([step, set("a = 1")])).await["run"]["stage"], "done");
}

#[tokio::test]
async fn a_failure_is_reported() {
    let (hook, got) = other(&[]).await;
    let t = setup().await;
    alerts::save(&t.s.app, alerts::Settings { enabled: true, format: alerts::Format::Json, url: hook }).unwrap();
    t.try_steps(json!({}), json!([{ "do": "each", "list": "{{trigger}}", "steps": [] }])).await;
    for _ in 0..200 { if !got.lock().unwrap().is_empty() { break } tokio::time::sleep(Duration::from_millis(10)).await; }
    assert!(got.lock().unwrap()[0].2.contains("automation_failed"));
}

#[tokio::test]
async fn a_waiting_run_goes_on_later() {
    let t = setup().await;
    let flow = t.add(json!({ "when": "web" }), json!([{ "do": "wait", "minutes": 60 }, set("a = 1")])).await;
    t.send(&flow, json!({})).await;
    assert_eq!(t.run(&flow).await["run"]["stage"], "waiting");
    run::hurry(&t.s.app);
    for _ in 0..500 { if t.run(&flow).await["run"]["stage"] == "done" { return } tokio::time::sleep(Duration::from_millis(10)).await; }
    panic!("still waiting");
}

#[tokio::test]
async fn a_waiting_run_can_be_stopped() {
    let t = setup().await;
    let run = t.try_steps(json!({}), json!([{ "do": "wait", "minutes": 60 }])).await;
    t.s.call(&t.cookie, Method::POST, &format!("/api/runs/{}/stop", run["run"]["id"]), Value::Null).await;
    assert_eq!(t.get(&format!("/api/runs/{}", run["run"]["id"])).await["run"]["stage"], "stopped");
}

#[tokio::test]
async fn a_run_that_was_cut_off_is_marked() {
    let s = server().await;
    let cookie = s.setup().await;
    let t = Setup { s, cookie };
    let flow = t.add(json!({ "when": "web" }), json!([set("a = 1")])).await;
    t.send(&flow, json!({})).await;
    run::break_off(&t.s.app);
    run::after_restart(&t.s.app).unwrap();
    assert_eq!(t.run(&flow).await["run"]["stage"], "failed");
}

#[tokio::test]
async fn a_run_in_line_survives_a_restart() {
    let s = server().await;
    let cookie = s.setup().await;
    let t = Setup { s, cookie };
    let flow = t.add(json!({ "when": "web" }), json!([set("a = 1")])).await;
    t.send(&flow, json!({})).await;
    tokio::spawn(run_flows(t.s.app.clone()));
    assert_eq!(t.run(&flow).await["run"]["stage"], "done");
}

#[tokio::test]
async fn a_run_can_be_repeated_with_the_same_values() {
    let t = setup().await;
    let run = t.try_steps(json!({ "n": 3 }), json!([set("a = {{trigger.body.n}}")])).await;
    let id = again(&t.s.app, run["run"]["id"].as_u64().unwrap()).unwrap();
    assert_eq!(t.run(&json!({ "id": run["run"]["flow"] })).await["steps"][1]["gave"]["a"], 3, "run {id}");
}

#[tokio::test]
async fn old_runs_are_forgotten() {
    let t = setup().await;
    let run = t.try_steps(json!({}), json!([set("a = 1")])).await;
    run::forget_before(&t.s.app, now_ms() + 1).unwrap();
    assert_eq!(t.s.call(&t.cookie, Method::GET, &format!("/api/runs/{}", run["run"]["id"]), Value::Null).await.0, 404);
}

// ---- What starts a flow ----

#[tokio::test]
async fn a_flow_that_is_off_does_not_run() {
    let t = setup().await;
    let (_, flow, _) = t.s.call(&t.cookie, Method::POST, "/api/flows", json!({ "name": "A", "start": { "when": "web" }, "steps": [set("a = 1")] })).await;
    t.send(&flow, json!({})).await;
    assert_eq!(t.get(&format!("/api/flows/{}/runs", flow["id"])).await, json!([]));
}

#[tokio::test]
async fn a_wrong_address_is_not_found() {
    assert_eq!(setup().await.send(&json!({ "token": "wrong" }), json!({})).await, 404);
}

#[tokio::test]
async fn a_flow_starts_when_its_time_has_come() {
    let t = setup().await;
    let flow = t.add(json!({ "when": "every", "minutes": 5 }), json!([set("a = 1")])).await;
    let id = flow["id"].as_u64().unwrap();
    t.s.app.db.write(|w| { let mut f: Flow = w.get(FLOWS, id)?.unwrap(); f.next = Some(1); w.put(FLOWS, id, &f) }).unwrap();
    assert_eq!(t.run(&flow).await["run"]["stage"], "done");
}

#[tokio::test]
async fn daily_flows_skip_days_that_are_not_chosen() {
    let s = server().await;
    let start = Start::Daily { at: "09:00".into(), days: [false, false, false, false, false, true, false] };
    // 2026-12-22 is a Tuesday, so the next Saturday is the 26th.
    let next = start.next(&s.app, 1_797_897_600_000).unwrap();
    assert_eq!(crate::clock::time(&s.app.config, next), "26 Dec 2026, 09:00 UTC");
}

#[tokio::test]
async fn the_first_look_at_a_feed_only_remembers() {
    let (url, _) = other(&[(200, "<rss><item><title>Old</title></item></rss>")]).await;
    let t = setup().await;
    let flow = load(&t.s.app, t.add(json!({ "when": "feed", "url": url, "minutes": 60 }), json!([set("a = 1")])).await["id"].as_u64().unwrap()).unwrap();
    look_at_feed(&t.s.app, &flow, &url).await.unwrap();
    assert_eq!(t.get(&format!("/api/flows/{}/runs", flow.id)).await, json!([]));
}

#[tokio::test]
async fn a_new_item_of_a_feed_starts_a_run() {
    let old = "<rss><item><title>Old</title></item></rss>";
    let (url, _) = other(&[(200, old), (200, "<rss><item><title>New</title></item><item><title>Old</title></item></rss>")]).await;
    let t = setup().await;
    let flow = load(&t.s.app, t.add(json!({ "when": "feed", "url": url, "minutes": 60 }), json!([set("a = {{trigger.title}}")])).await["id"].as_u64().unwrap()).unwrap();
    look_at_feed(&t.s.app, &flow, &url).await.unwrap();
    look_at_feed(&t.s.app, &flow, &url).await.unwrap();
    assert_eq!(t.run(&json!({ "id": flow.id })).await["steps"][1]["gave"]["a"], "New");
}

#[tokio::test]
async fn news_of_the_dashboard_starts_a_run() {
    let t = setup().await;
    let Some((event, _)) = crate::apps::events(&t.s.app.config).first().copied() else { return };
    let flow = t.add(json!({ "when": "event", "event": event }), json!([set("a = {{trigger.text}}")])).await;
    alerts::send(&t.s.app, event, "It happened".into());
    assert_eq!(t.run(&flow).await["steps"][1]["gave"]["a"], "It happened");
}

// ---- Tables ----

fn row(values: &str) -> Value {
    json!({ "do": "row", "table": "Orders", "values": values })
}

#[tokio::test]
async fn rows_are_added_to_a_table() {
    let t = setup().await;
    t.try_steps(json!({ "n": 7 }), json!([row("Number = {{trigger.body.n}}")])).await;
    assert_eq!(t.get("/api/flow-tables/1").await["rows"][0]["Number"], 7);
}

#[tokio::test]
async fn a_row_can_be_found_again() {
    let find = json!({ "do": "find", "table": "orders", "column": "number", "value": "{{trigger.body.n}}" });
    let run = setup().await.try_steps(json!({ "n": 7 }), json!([row("Number = {{trigger.body.n}}\nWho = Ann"), find])).await;
    assert_eq!(run["steps"][2]["gave"]["row"]["Who"], "Ann");
}

#[tokio::test]
async fn a_table_can_be_downloaded() {
    let t = setup().await;
    t.try_steps(json!({}), json!([row("Who = =1+1")])).await;
    assert!(t.s.page(&t.cookie, "/flows/tables/1/csv").await.1.contains("'=1+1"));
}

// ---- Secrets ----

#[tokio::test]
async fn secrets_are_hidden_in_the_history() {
    let t = setup().await;
    save_secret(&t.s.app, "key", "very-secret").unwrap();
    let run = t.try_steps(json!({}), json!([set("a = {{secret.key}}")])).await;
    assert!(!run.to_string().contains("very-secret"));
}

#[tokio::test]
async fn secrets_in_addresses_are_hidden_too() {
    let (url, _) = other(&[]).await;
    let t = setup().await;
    save_secret(&t.s.app, "key", "very/secret").unwrap();
    let run = t.try_steps(json!({}), json!([request(&format!("{url}/?key={{{{secret.key}}}}"))])).await;
    assert!(!run.to_string().contains("very%2Fsecret"));
}

#[tokio::test]
async fn a_saved_secret_is_not_shown() {
    let t = setup().await;
    t.s.send_form(&t.cookie, "/flows/secrets", "name=key&value=very-secret").await;
    let page = t.s.page(&t.cookie, "/flows/secrets").await.1;
    assert!(page.contains("{{secret.key}}") && !page.contains("very-secret"));
}

// ---- Mistakes ----

#[tokio::test]
async fn broken_steps_are_refused() {
    let t = setup().await;
    let bad = [
        json!({ "do": "request", "method": "GET", "url": "nonsense" }), json!({ "do": "request", "method": "GET", "url": "https://{{trigger.body.host}}/" }),
        json!({ "do": "request", "method": "POST", "url": "https://a.example", "body": "{oops" }), set("no equals sign"), json!({ "do": "each", "list": "text" }),
        json!({ "do": "wait", "minutes": 0 }), row(""), json!({ "do": "message", "to": "json", "url": "https://a.example", "text": "a" }),
    ];
    for step in bad { assert!(t.refused(json!({ "when": "web" }), json!([step])).await, "{step}"); }
}

#[tokio::test]
async fn broken_starts_are_refused() {
    let t = setup().await;
    for start in [json!({ "when": "every", "minutes": 0 }), json!({ "when": "daily", "at": "25:00", "days": [true, true, true, true, true, true, true] }), json!({ "when": "feed", "url": "x", "minutes": 60 }), json!({ "when": "event", "event": "nothing" })] {
        assert!(t.refused(start.clone(), json!([set("a = 1")])).await, "{start}");
    }
}

#[tokio::test]
async fn a_flow_without_steps_cannot_be_on() {
    assert!(setup().await.refused(json!({ "when": "web" }), json!([])).await);
}

#[tokio::test]
async fn viewers_do_not_see_automations() {
    let t = setup().await;
    let viewer = t.s.add_user(&t.cookie, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::GET, "/api/flows", Value::Null).await.0, 403);
}

// ---- Pages ----

#[tokio::test]
async fn every_ready_made_flow_can_be_opened() {
    let t = setup().await;
    for (n, ready) in ready::ALL.iter().enumerate() {
        create(&t.s.app, ready::settings(ready.key).unwrap()).unwrap();
        assert_eq!(t.s.page(&t.cookie, &format!("/flows/{}", n + 1)).await.0, 200, "{}", ready.name);
    }
}

#[tokio::test]
async fn every_kind_of_step_has_a_form() {
    let t = setup().await;
    create(&t.s.app, ready::settings("empty").unwrap()).unwrap();
    for kind in steps::KINDS { assert_eq!(t.s.page(&t.cookie, &format!("/flows/1/add?do={}", kind.0)).await.0, 200, "{}", kind.0); }
}

#[tokio::test]
async fn only_values_of_earlier_steps_are_suggested() {
    let t = setup().await;
    t.try_steps(json!({}), json!([set("a = 1"), set("b = 2"), set("c = 3")])).await;
    let page = t.s.page(&t.cookie, "/flows/1/steps/2").await.1;
    assert!(page.contains("{{step1.a}}") && !page.contains("{{step3.c}}"));
}

#[tokio::test]
async fn a_step_is_added_where_it_was_asked_for() {
    let t = setup().await;
    create(&t.s.app, ready::settings("orders").unwrap()).unwrap();
    t.s.send_form(&t.cookie, "/flows/1/add?into=2-1&at=0&do=set", "values=a+%3D+1").await;
    assert_eq!(home(&t, 6).await, Some("2-1".into()));
}

async fn home(t: &Setup, step: u64) -> Option<String> {
    steps::home(&load(&t.s.app, 1).unwrap().steps, step).map(|h| h.0.to_string())
}

#[tokio::test]
async fn editing_a_check_keeps_the_steps_inside() {
    let t = setup().await;
    create(&t.s.app, ready::settings("orders").unwrap()).unwrap();
    t.s.send_form(&t.cookie, "/flows/1/steps/2", "left=a&test=is&right=b").await;
    assert_eq!(home(&t, 3).await, Some("2-0".into()));
}

#[tokio::test]
async fn a_step_can_be_moved() {
    let t = setup().await;
    t.add(json!({ "when": "web" }), json!([set("a = 1"), set("b = 2")])).await;
    t.s.send_form(&t.cookie, "/flows/1/steps/2/up", "").await;
    assert_eq!(load(&t.s.app, 1).unwrap().steps[0].id, 2);
}

#[tokio::test]
async fn a_rejected_step_keeps_what_was_typed() {
    let t = setup().await;
    create(&t.s.app, ready::settings("empty").unwrap()).unwrap();
    let page = t.s.request(&t.cookie, Method::POST, "/flows/1/add?do=request").header("content-type", "application/x-www-form-urlencoded").body("method=GET&url=nonsense&kind=json").send().await.unwrap();
    assert!(page.text().await.unwrap().contains("value=\"nonsense\""));
}

#[tokio::test]
async fn the_start_can_be_changed() {
    let t = setup().await;
    create(&t.s.app, ready::settings("empty").unwrap()).unwrap();
    t.s.send_form(&t.cookie, "/flows/1/start", "name=A&when=daily&at=08%3A30&mon=on").await;
    assert_eq!(load(&t.s.app, 1).unwrap().start, Start::Daily { at: "08:30".into(), days: [true, false, false, false, false, false, false] });
}

#[tokio::test]
async fn a_run_page_shows_what_went_wrong() {
    let t = setup().await;
    let run = t.try_steps(json!({ "x": 1 }), json!([{ "do": "each", "list": "{{trigger.body.x}}", "steps": [] }])).await;
    assert!(t.s.page(&t.cookie, &format!("/flows/runs/{}", run["run"]["id"])).await.1.contains("This is not a list: 1"));
}

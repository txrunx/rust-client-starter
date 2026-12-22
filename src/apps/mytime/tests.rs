use super::look::Seen;
use super::*;
use crate::tests::{server_with, Server};
use reqwest::Method;

const MINUTE: u64 = 60_000;

struct Setup { s: Server, admin: String }

impl Setup {
    async fn new() -> Self {
        let s = server_with("").await;
        let admin = s.setup().await;
        Self { s, admin }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.s.call(&self.admin, method, path, body).await;
        (status, body)
    }

    /// Yesterday, so no test depends on the time of day.
    fn day(&self) -> Date {
        Date::today(&self.s.app.config).minus_days(1)
    }

    fn at(&self, minute: u64) -> u64 {
        self.day().start_ms(&self.s.app.config) + minute * MINUTE
    }

    fn engine(&self) -> &Engine {
        &self.s.app.apps.mytime
    }

    /// One look every 10 seconds, from one minute of the day to another.
    fn watch(&self, from: u64, to: u64, app: &str, title: &str) {
        for now in (self.at(from)..=self.at(to)).step_by(10_000) {
            self.engine().see(now, Seen::Window { app: app.into(), title: title.into() }, &["Secret".into()]);
        }
    }

    async fn summary(&self) -> Value {
        self.call(Method::GET, &format!("/api/time/days/{}", self.day().iso()), Value::Null).await.1
    }

    /// Minutes in total.
    async fn total(&self) -> u64 {
        self.summary().await["total_ms"].as_u64().unwrap() / MINUTE
    }

    async fn project(&self, name: &str, words: &[&str]) -> (u16, Value) {
        self.call(Method::POST, "/api/time/projects", json!({ "name": name, "words": words })).await
    }

    async fn entry(&self, from: &str, to: &str) -> (u16, Value) {
        self.call(Method::POST, "/api/time/entries", json!({ "date": self.day(), "from": from, "to": to, "what": "Meeting" })).await
    }
}

#[tokio::test]
async fn recording_is_off_until_someone_starts_it() {
    let t = Setup::new().await;
    assert_eq!(t.call(Method::GET, "/api/time/recording", Value::Null).await.1["on"], false);
}

#[tokio::test]
async fn only_admins_see_the_time() {
    let t = Setup::new().await;
    let editor = t.s.add_user(&t.admin, "editor").await;
    assert_eq!(t.s.call(&editor, Method::GET, "/api/time/report", Value::Null).await.0, 403);
    assert_eq!(t.s.page(&editor, "/time").await.0, 403);
}

#[tokio::test]
async fn time_in_front_is_added_up() {
    let t = Setup::new().await;
    t.watch(600, 625, "Word", "Offer");
    assert_eq!(t.total().await, 25);
}

#[tokio::test]
async fn each_program_gets_its_own_time() {
    let t = Setup::new().await;
    t.watch(600, 620, "Word", "Offer");
    t.watch(620, 625, "Excel", "Prices");
    let programs = t.summary().await["programs"].clone();
    assert_eq!((programs[0]["name"].clone(), programs[1]["ms"].clone()), (json!("Word"), json!(5 * MINUTE)));
}

#[tokio::test]
async fn sleep_is_not_counted() {
    let t = Setup::new().await;
    t.watch(600, 610, "Word", "Offer");
    t.watch(700, 710, "Word", "Offer");
    assert_eq!(t.total().await, 20);
}

#[tokio::test]
async fn time_ends_when_the_last_key_was_pressed() {
    let t = Setup::new().await;
    t.watch(600, 613, "Word", "Offer");
    t.engine().see(t.at(613), Seen::Away { since: t.at(610) }, &[]);
    assert_eq!(t.total().await, 10);
}

#[tokio::test]
async fn time_away_goes_even_when_it_was_saved_already() {
    let t = Setup::new().await;
    t.watch(600, 611, "Word", "Offer");
    save_now(&t.s.app).unwrap();
    t.watch(612, 613, "Excel", "Prices");
    save_now(&t.s.app).unwrap();
    t.engine().see(t.at(613), Seen::Away { since: t.at(610) }, &[]);
    assert_eq!(t.total().await, 10);
}

#[tokio::test]
async fn coming_back_starts_the_time_again() {
    let t = Setup::new().await;
    t.watch(600, 610, "Word", "Offer");
    t.engine().see(t.at(610), Seen::Away { since: t.at(607) }, &[]);
    t.watch(620, 625, "Word", "Offer");
    assert_eq!(t.total().await, 12);
}

#[tokio::test]
async fn two_short_absences_before_a_save_are_both_left_out() {
    let t = Setup::new().await;
    t.watch(600, 610, "Word", "Offer");
    save_now(&t.s.app).unwrap();
    t.engine().see(t.at(610), Seen::Away { since: t.at(605) }, &[]);
    t.watch(611, 613, "Word", "Offer");
    t.engine().see(t.at(613), Seen::Away { since: t.at(613) }, &[]);
    assert_eq!(t.total().await, 7);
}

#[tokio::test]
async fn private_windows_keep_only_their_time() {
    let t = Setup::new().await;
    t.watch(600, 605, "Browser", "My secret page");
    assert_eq!(t.summary().await["programs"], json!([{ "name": "Private", "ms": 5 * MINUTE }]));
}

#[tokio::test]
async fn words_sort_time_from_the_past_too() {
    let t = Setup::new().await;
    t.watch(600, 610, "Browser", "Prices - Harbor Bikes");
    t.project("Harbor", &["harbor bikes"]).await;
    assert_eq!(t.summary().await["projects"][0]["name"], "Harbor");
}

#[tokio::test]
async fn the_longer_word_wins() {
    let t = Setup::new().await;
    t.watch(600, 610, "Browser", "Harbor shop");
    t.project("Shops", &["shop"]).await;
    t.project("Harbor", &["harbor shop"]).await;
    assert_eq!(t.summary().await["projects"][0]["name"], "Harbor");
}

#[tokio::test]
async fn a_word_belongs_to_one_project() {
    let t = Setup::new().await;
    t.project("Harbor", &["bikes"]).await;
    assert_eq!(t.project("Shops", &["Bikes"]).await.0, 409);
}

#[tokio::test]
async fn words_of_one_letter_are_refused() {
    let t = Setup::new().await;
    assert_eq!(t.project("Harbor", &["a"]).await.0, 422);
}

#[tokio::test]
async fn projects_get_different_colors() {
    let t = Setup::new().await;
    let (a, b) = (t.project("A", &[]).await.1, t.project("B", &[]).await.1);
    assert_ne!(a["color"], b["color"]);
}

#[tokio::test]
async fn time_of_a_deleted_project_stays() {
    let t = Setup::new().await;
    t.watch(600, 610, "Word", "Offer");
    t.project("Office", &["word"]).await;
    t.call(Method::DELETE, "/api/time/projects/1", Value::Null).await;
    assert_eq!(t.summary().await["projects"][0]["name"], "Not sorted");
}

#[tokio::test]
async fn time_by_hand_replaces_what_was_recorded() {
    let t = Setup::new().await;
    t.watch(600, 660, "Word", "Offer");
    t.entry("10:15", "11:15").await;
    assert_eq!(t.total().await, 75);
}

#[tokio::test]
async fn time_by_hand_cannot_be_added_twice() {
    let t = Setup::new().await;
    t.entry("10:00", "11:00").await;
    assert_eq!(t.entry("10:30", "11:30").await.0, 409);
}

#[tokio::test]
async fn time_by_hand_must_end_after_its_start() {
    let t = Setup::new().await;
    assert_eq!(t.entry("11:00", "10:00").await.0, 422);
}

#[tokio::test]
async fn time_by_hand_can_last_until_midnight() {
    let t = Setup::new().await;
    t.entry("23:00", "00:00").await;
    assert_eq!(t.total().await, 60);
}

#[tokio::test]
async fn a_window_open_at_midnight_counts_for_both_days() {
    let t = Setup::new().await;
    let midnight = t.day().start_ms(&t.s.app.config);
    for now in (midnight - 10 * MINUTE..=midnight + 5 * MINUTE).step_by(10_000) {
        t.engine().see(now, Seen::Window { app: "Word".into(), title: "Offer".into() }, &[]);
    }
    assert_eq!(t.total().await, 5);
}

#[tokio::test]
async fn short_pauses_do_not_end_a_stretch_of_work() {
    let t = Setup::new().await;
    for (from, to) in [(600, 610), (613, 620), (640, 650)] { t.watch(from, to, "Word", "Offer"); }
    assert_eq!(t.summary().await["longest_ms"], 20 * MINUTE);
}

#[tokio::test]
async fn deleted_days_are_gone() {
    let t = Setup::new().await;
    t.watch(600, 610, "Word", "Offer");
    let day = t.day().iso();
    t.call(Method::DELETE, &format!("/api/time/recording?from={day}&to={day}"), Value::Null).await;
    // The window that was in front must not come back.
    save_now(&t.s.app).unwrap();
    assert_eq!(t.total().await, 0);
}

#[tokio::test]
async fn nothing_is_deleted_without_both_days() {
    let t = Setup::new().await;
    assert_eq!(t.call(Method::DELETE, &format!("/api/time/recording?from={}", t.day().iso()), Value::Null).await.0, 422);
}

#[tokio::test]
async fn old_recordings_are_deleted() {
    let t = Setup::new().await;
    let long_ago = t.at(600) - 400 * 1440 * MINUTE;
    t.s.app.db.write(|w| Ok(w.0.open_table(SPANS)?.insert(long_ago, br#"[1,"Word","Offer"]"#.as_slice()).map(|_| ())?)).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(t.s.app.db.read(|r| Ok(r.0.open_table(SPANS)?.iter()?.count())).unwrap(), 0);
}

#[tokio::test]
async fn reports_are_limited_to_three_months() {
    let t = Setup::new().await;
    assert_eq!(t.call(Method::GET, "/api/time/report?from=2026-01-01&to=2026-06-01", Value::Null).await.0, 422);
}

#[tokio::test]
async fn the_spreadsheet_counts_hours_as_decimals() {
    let t = Setup::new().await;
    t.watch(600, 645, "Word", "Offer");
    let day = t.day().iso();
    let (_, csv) = t.s.page(&t.admin, &format!("/time/report/csv?from={day}&to={day}")).await;
    assert!(csv.contains(&format!("{day},\"Not sorted\",\"Word\",0.75")), "{csv}");
}

#[tokio::test]
async fn the_spreadsheet_has_no_window_titles() {
    let t = Setup::new().await;
    t.watch(600, 645, "Word", "Offer for Ann");
    let day = t.day().iso();
    assert!(!t.s.page(&t.admin, &format!("/time/report/csv?from={day}&to={day}")).await.1.contains("Ann"));
}

#[tokio::test]
async fn the_day_page_shows_windows() {
    let t = Setup::new().await;
    t.watch(600, 645, "Word", "Offer <b>");
    assert!(t.s.page(&t.admin, &format!("/time?day={}", t.day().iso())).await.1.contains("Offer &lt;b&gt;"));
}

#[tokio::test]
async fn unsorted_time_suggests_the_name_of_the_website() {
    let t = Setup::new().await;
    t.watch(600, 645, "Browser", "Prices - Harbor Bikes");
    assert!(t.s.page(&t.admin, "/time/projects/sort").await.1.contains("value=\"Harbor Bikes\""));
}

#[tokio::test]
async fn sorting_can_make_a_new_project() {
    let t = Setup::new().await;
    t.s.send_form(&t.admin, "/time/projects/sort", "word=Harbor+Bikes&project=0&name=Harbor").await;
    assert_eq!(t.call(Method::GET, "/api/time/projects", Value::Null).await.1[0]["words"], json!(["Harbor Bikes"]));
}

#[tokio::test]
async fn a_refused_form_keeps_what_was_typed() {
    let t = Setup::new().await;
    let response = t.s.request(&t.admin, Method::POST, "/time/entries/new").header("content-type", "application/x-www-form-urlencoded")
        .body("what=Call+with+Ann&date=2026-12-01&from=11:00&to=10:00").send().await.unwrap();
    assert_eq!(response.status(), 422);
    assert!(response.text().await.unwrap().contains("Call with Ann"));
}

#[tokio::test]
async fn pages_open_without_any_time() {
    let t = Setup::new().await;
    for path in ["/time", "/time/report", "/time/projects", "/time/projects/new", "/time/projects/sort", "/time/entries/new", "/time/recording"] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn time_far_in_the_past_is_no_problem() {
    let t = Setup::new().await;
    assert_eq!(t.s.page(&t.admin, "/time?day=1900-01-01").await.0, 200);
}

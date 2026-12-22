use super::*;
use crate::tests::{listen, server, server_with, Server};
use axum::http::{header, StatusCode};
use reqwest::Method;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Metres to the north as degrees.
const METRE: f64 = 1.0 / 111_195.0;

struct Setup { s: Server, admin: String }

impl Setup {
    /// With one vehicle that has the number "van-1".
    async fn new() -> Self {
        Self::with("").await
    }

    async fn with(settings: &str) -> Self {
        let s = server_with(settings).await;
        let admin = s.setup().await;
        let t = Self { s, admin };
        assert_eq!(t.call(Method::POST, "/api/map/vehicles", json!({ "name": "Van 1", "key": "van-1", "limit": 90 })).await.0, 200);
        t
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let (status, body, _) = self.s.call(&self.admin, method, path, body).await;
        (status, body)
    }

    async fn get(&self, path: &str) -> Value {
        self.call(Method::GET, path, Value::Null).await.1
    }

    /// Sends a position like a phone does: minutes ago, metres north of the depot, km/h.
    async fn send(&self, ago: u64, metres: f64, kmh: f64) -> u16 {
        let at = now_ms() / 1000 - ago * 60;
        let query = format!("/track?id=van-1&timestamp={at}&lat={}&lon=10&speed={}", 50.0 + metres * METRE, kmh / 1.852);
        self.s.request("", Method::GET, &query).send().await.unwrap().status().as_u16()
    }

    async fn vehicle(&self) -> Value {
        self.get("/api/map/vehicles/1").await
    }

    async fn depot(&self) {
        assert_eq!(self.call(Method::POST, "/api/map/places", json!({ "name": "Depot", "lat": 50.0, "lon": 10.0, "radius": 200 })).await.0, 200);
    }

    /// What happened, over the last two days.
    async fn events(&self) -> Vec<String> {
        let today = Date::today(&self.s.app.config);
        let mut out = vec![];
        for date in [today.minus_days(1), today] {
            let day = self.get(&format!("/api/map/vehicles/1/days/{}", date.iso())).await;
            out.extend(day["events"].as_array().unwrap().iter().map(|e| e["text"].as_str().unwrap().to_owned()));
        }
        out
    }

    /// Answers of a tracker's port, one for each message.
    async fn tracker(&self, kind: talk::Kind, messages: &[&str]) -> Vec<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(listen::serve(self.s.app.clone(), kind, listener));
        let mut stream = TcpStream::connect(address).await.unwrap();
        let mut answers = vec![];
        for message in messages {
            let bytes: Vec<u8> = (0..message.len()).step_by(2).map(|i| u8::from_str_radix(&message[i..i + 2], 16).unwrap()).collect();
            stream.write_all(&bytes).await.unwrap();
            let mut answer = [0; 64];
            let count = stream.read(&mut answer).await.unwrap_or(0);
            answers.push(answer[..count].iter().map(|b| format!("{b:02x}")).collect());
        }
        answers
    }
}

#[tokio::test]
async fn a_phone_puts_its_vehicle_on_the_map() {
    let t = Setup::new().await;
    assert_eq!(t.send(0, 0.0, 50.0).await, 200);
    assert_eq!(t.vehicle().await["status"], "driving");
}

#[tokio::test]
async fn a_phone_can_send_its_position_in_a_form() {
    let t = Setup::new().await;
    assert_eq!(t.s.send_form("", "/track", "id=van-1&lat=50&lon=10").await.0, 200);
}

#[tokio::test]
async fn the_newer_phone_app_sends_json() {
    let t = Setup::new().await;
    let body = json!({ "device_id": "van-1", "location": { "timestamp": "2026-12-01T10:00:00Z", "coords": { "latitude": 50.0, "longitude": 10.0 }, "battery": { "level": 0.8 } } });
    t.s.call("", Method::POST, "/track", body).await;
    assert_eq!(t.vehicle().await["battery"], 80);
}

#[tokio::test]
async fn unknown_trackers_are_remembered_for_the_editors() {
    let t = Setup::new().await;
    assert_eq!(t.s.request("", Method::GET, "/track?id=867530912345678&lat=1&lon=1").send().await.unwrap().status(), 404);
    assert_eq!(t.get("/api/map/unknown").await[0]["key"], "867530912345678");
}

#[tokio::test]
async fn older_positions_do_not_move_the_vehicle_back() {
    let t = Setup::new().await;
    t.send(0, 5000.0, 0.0).await;
    t.send(30, 0.0, 0.0).await;
    assert!(t.vehicle().await["last"]["lat"].as_f64().unwrap() > 50.01);
}

#[tokio::test]
async fn positions_from_the_future_are_refused() {
    let t = Setup::new().await;
    let at = now_ms() / 1000 + 8 * 3600;
    t.s.request("", Method::GET, &format!("/track?id=van-1&timestamp={at}&lat=50&lon=10")).send().await.unwrap();
    let vehicle = t.vehicle().await;
    assert_eq!((vehicle["wrong_clock"].clone(), vehicle["last"].clone()), (json!(true), Value::Null));
}

#[tokio::test]
async fn arriving_and_leaving_is_written_down() {
    let t = Setup::new().await;
    t.depot().await;
    for (ago, metres) in [(9, 3000.0), (8, 100.0), (7, 210.0), (6, 100.0), (5, 900.0)] { t.send(ago, metres, 20.0).await; }
    assert_eq!(t.events().await, ["Arrived at Depot", "Left Depot"]);
}

#[tokio::test]
async fn a_new_place_makes_no_arrival_for_vehicles_that_are_there() {
    let t = Setup::new().await;
    t.send(2, 0.0, 0.0).await;
    t.depot().await;
    t.send(1, 5.0, 0.0).await;
    assert!(t.events().await.is_empty());
}

#[tokio::test]
async fn one_high_speed_alone_is_not_believed() {
    let t = Setup::new().await;
    for (ago, kmh) in [(5, 130.0), (4, 50.0), (3, 95.0), (2, 104.0), (1, 110.0)] { t.send(ago, 0.0, kmh).await; }
    assert_eq!(t.events().await, ["Drove 104 km/h, the limit is 90 km/h"]);
}

#[tokio::test]
async fn trips_are_added_up() {
    let t = Setup::new().await;
    for (ago, metres) in [(60, 0.0), (50, 0.0), (49, 1000.0), (48, 2000.0), (47, 3000.0), (30, 3000.0)] { t.send(ago, metres, 60.0).await; }
    let report = t.get("/api/map/trips").await;
    assert_eq!((report[0]["totals"]["trips"].clone(), report[0]["totals"]["metres"].as_f64().unwrap().round()), (json!(1), 3000.0));
}

#[tokio::test]
async fn a_parked_vehicle_stood_there_all_day() {
    let t = Setup::new().await;
    let today = Date::today(&t.s.app.config);
    let ago = (now_ms() - today.minus_days(1).start_ms(&t.s.app.config)) / MINUTE;
    t.send(ago + 60, 0.0, 0.0).await;
    t.send(0, 10.0, 0.0).await;
    let day = t.get(&format!("/api/map/vehicles/1/days/{}", today.minus_days(1).iso())).await;
    assert_eq!(day["parts"][0]["to"].as_u64().unwrap() - day["parts"][0]["from"].as_u64().unwrap(), DAY);
}

#[tokio::test]
async fn a_gt06_tracker_is_heard() {
    let t = Setup::new().await;
    t.call(Method::POST, "/api/map/vehicles", json!({ "name": "Truck", "key": "123456789012345" })).await;
    let answers = t.tracker(talk::Kind::Gt06, &["78780d01012345678901234500018cdd0d0a", "78780a13020604000100025dc80d0a"]).await;
    assert_eq!(answers[0], "787805010001d9dc0d0a");
    assert_eq!(t.get("/api/map/vehicles/2").await["battery"], 100);
}

#[tokio::test]
async fn a_teltonika_tracker_hears_how_many_positions_were_saved() {
    let t = Setup::with("[fleet]\nkeep_days = 3650").await;
    t.call(Method::POST, "/api/map/vehicles", json!({ "name": "Truck", "key": "123456789012345" })).await;
    let data = "00000000000000528e01000001a11df939f8010898823c1ddabd9a00fc00260800000000000b000500150300450000715f00f000064000000500430f9200440000004600f800b503e800b603e8000103200000000000000000010000418f";
    assert_eq!(t.tracker(talk::Kind::Teltonika, &["000f313233343536373839303132333435", data]).await, ["01", "00000001"]);
}

#[tokio::test]
async fn trackers_that_are_not_added_are_hung_up_on() {
    let t = Setup::new().await;
    assert_eq!(t.tracker(talk::Kind::Teltonika, &["000f313233343536373839303132333435"]).await, [""]);
}

#[tokio::test]
async fn old_positions_are_deleted() {
    let t = Setup::with("[fleet]\nkeep_days = 2").await;
    t.send(47 * 60, 0.0, 0.0).await;
    let count = || t.s.app.db.read(|r| Ok(r.0.open_table(POSITIONS)?.range((1, 0)..=(1, u64::MAX))?.count())).unwrap();
    assert_eq!(count(), 1);
    t.s.app.db.write(|w| { w.0.open_table(POSITIONS)?.insert((1, now_ms() - 3 * DAY), [0; 14].as_slice())?; Ok(()) }).unwrap();
    forget_old(&t.s.app).unwrap();
    assert_eq!(count(), 1);
}

#[tokio::test]
async fn a_deleted_vehicle_leaves_no_positions() {
    let t = Setup::new().await;
    t.send(0, 0.0, 0.0).await;
    t.call(Method::DELETE, "/api/map/vehicles/1", Value::Null).await;
    assert_eq!(t.s.app.db.read(|r| Ok(r.0.open_table(POSITIONS)?.range((1, 0)..=(1, u64::MAX))?.count())).unwrap(), 0);
}

#[tokio::test]
async fn two_vehicles_cannot_have_one_tracker() {
    let t = Setup::new().await;
    assert_eq!(t.call(Method::POST, "/api/map/vehicles", json!({ "name": "Van 2", "key": "van-1" })).await.0, 409);
}

#[tokio::test]
async fn a_phone_gets_a_number_that_cannot_be_guessed() {
    let t = Setup::new().await;
    assert_eq!(t.call(Method::POST, "/api/map/vehicles", json!({ "name": "Phone" })).await.1["key"].as_str().unwrap().len(), 12);
}

#[tokio::test]
async fn viewers_see_the_map_but_not_the_tracker_numbers() {
    let t = Setup::new().await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    assert_eq!(t.s.call(&viewer, Method::GET, "/api/map/vehicles/1", Value::Null).await.1.get("key"), None);
}

#[tokio::test]
async fn viewers_cannot_change_anything() {
    let t = Setup::new().await;
    let viewer = t.s.add_user(&t.admin, "viewer").await;
    for path in ["/map/vehicles/new", "/map/vehicles/1/edit", "/map/vehicles/1/share", "/map/vehicles/1/delete", "/map/places/new"] {
        assert_eq!(t.s.page(&viewer, path).await.0, 403, "{path}");
    }
}

#[tokio::test]
async fn a_shared_link_shows_the_vehicle_without_an_account() {
    let t = Setup::new().await;
    let path = t.call(Method::POST, "/api/map/vehicles/1/share", json!({ "hours": 1 })).await.1["path"].as_str().unwrap().to_owned();
    assert!(t.s.page("", &path).await.1.contains("Van 1"));
}

#[tokio::test]
async fn a_stopped_link_shows_nothing() {
    let t = Setup::new().await;
    let path = t.call(Method::POST, "/api/map/vehicles/1/share", json!({ "hours": 1 })).await.1["path"].as_str().unwrap().to_owned();
    t.call(Method::POST, "/api/map/vehicles/1/share", json!({ "hours": 0 })).await;
    assert_eq!(t.s.page("", &path).await.0, 404);
}

#[tokio::test]
async fn a_click_on_the_map_chooses_the_place() {
    let t = Setup::new().await;
    // The piece of the map with the Brandenburg Gate.
    let page = t.s.page(&t.admin, "/map/places/new?name=Gate&radius=100&lat=52.5&lon=13.4&zoom=16&piece_35203_21493.x=80&piece_35203_21493.y=120").await.1;
    let value = |name: &str| page.split(&format!("name=\"{name}\" value=\"")).nth(1).unwrap().split('"').next().unwrap().parse::<f64>().unwrap();
    assert!((value("spot_lat") - 52.5163).abs() < 0.003 && (value("spot_lon") - 13.3777).abs() < 0.006);
}

#[tokio::test]
async fn a_place_needs_a_spot_on_the_map() {
    let t = Setup::new().await;
    assert_eq!(t.s.send_form(&t.admin, "/map/places/new", "name=Depot&radius=100").await.0, 422);
}

#[tokio::test]
async fn every_page_opens() {
    let t = Setup::new().await;
    t.depot().await;
    for (ago, metres) in [(20, 0.0), (10, 0.0), (9, 3000.0), (1, 3000.0)] { t.send(ago, metres, 40.0).await; }
    for path in ["/map", "/map?lat=50&lon=10&zoom=12", "/map/trips", "/map/trips.csv", "/map/places", "/map/places/new", "/map/places/1/edit", "/map/places/1/delete",
        "/map/vehicles/1", "/map/vehicles/1?day=2026-01-01", "/map/vehicles/1/edit", "/map/vehicles/1/share", "/map/vehicles/1/delete"] {
        assert_eq!(t.s.page(&t.admin, path).await.0, 200, "{path}");
    }
}

#[tokio::test]
async fn map_pictures_are_fetched_once() {
    static ASKED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let map = Router::new().route("/{z}/{x}/{y}", get(|| async {
        ASKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ([(header::CONTENT_TYPE, "image/png")], [0x89, b'P', b'N', b'G', 1])
    }));
    let t = Setup::with(&format!("[fleet]\ntiles = \"http://{}/{{z}}/{{x}}/{{y}}\"", listen(map).await)).await;
    for _ in 0..3 { t.s.page(&t.admin, "/map/tiles/3/1/2").await; }
    assert_eq!(ASKED.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[tokio::test]
async fn strangers_cannot_use_the_map_server() {
    let s = server().await;
    s.setup().await;
    assert_eq!(s.page("", "/map/tiles/3/1/2").await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn impossible_map_pictures_are_refused() {
    let t = Setup::new().await;
    assert_eq!(t.s.page(&t.admin, "/map/tiles/3/8/2").await.0, 404);
}

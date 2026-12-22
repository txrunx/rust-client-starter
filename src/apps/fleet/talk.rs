//! How trackers talk: two kinds of boxes over TCP, and phone apps over HTTP.

use super::{Heard, Position};
use crate::date::Date;
use crate::now_ms;
use serde_json::Value;
use std::collections::HashMap;

pub const KNOT: f64 = 1.852;
/// Phones without satellites guess by mobile network. Such guesses would draw wild lines.
const WORST_ACCURACY: f64 = 300.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// The most copied protocol, used by many cheap trackers.
    Gt06,
    Teltonika,
}

/// What one message means, and what to answer.
#[derive(Debug, Default, PartialEq)]
pub struct Message {
    /// The number of the tracker, when it introduces itself.
    pub key: Option<String>,
    pub heard: Vec<Heard>,
    /// Sent after the positions are saved, because the tracker then forgets them.
    pub answer: Vec<u8>,
}

/// Reads from the front, and gives nothing once there is too little left.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(part)
    }
    fn number(&mut self, size: usize) -> Option<u64> {
        self.take(size).map(|b| b.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
    }
    fn signed(&mut self) -> Option<i32> {
        self.number(4).map(|n| n as u32 as i32)
    }
}

/// How long the first message is. None means that more has to come, and an error that this is no such tracker.
pub fn length(kind: Kind, bytes: &[u8]) -> Result<Option<usize>, ()> {
    let whole = |length: usize| if bytes.len() >= length { Ok(Some(length)) } else { Ok(None) };
    match kind {
        Kind::Gt06 => {
            let Some(head) = bytes.get(..4) else { return Ok(None) };
            let length = match head[..2] {
                [0x78, 0x78] => 5 + usize::from(head[2]),
                [0x79, 0x79] => 6 + usize::from(u16::from_be_bytes([head[2], head[3]])),
                _ => return Err(()),
            };
            // Number, kind, checksum and end always fit in.
            if length < 10 { return Err(()) }
            if bytes.len() >= length && bytes[length - 2..length] != *b"\r\n" { Err(()) } else { whole(length) }
        }
        Kind::Teltonika => {
            // A single byte that keeps the connection open.
            if bytes.first() == Some(&0xff) { return Ok(Some(1)) }
            let Some(head) = bytes.get(..2) else { return Ok(None) };
            let name = usize::from(u16::from_be_bytes([head[0], head[1]]));
            if name > 0 { return if name <= 20 { whole(2 + name) } else { Err(()) } }
            let Some(head) = bytes.get(..8) else { return Ok(None) };
            let data = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if head[..4] != [0; 4] || !(3..=super::LONGEST).contains(&data) { return Err(()) }
            whole(12 + data)
        }
    }
}

pub fn read(kind: Kind, message: &[u8]) -> Message {
    match kind { Kind::Gt06 => gt06(message), Kind::Teltonika => teltonika(message) }.unwrap_or_default()
}

fn moment(year: i64, month: u64, day: u64, hour: u64, minute: u64, second: u64) -> Option<u64> {
    let days = Date::parse(&format!("{year:04}-{month:02}-{day:02}"))?.days_after(Date::parse("1970-01-01")?);
    if hour > 23 || minute > 59 || second > 60 { return None }
    Some(u64::try_from(days).ok()? * 86_400_000 + (hour * 3600 + minute * 60 + second) * 1000)
}

fn position(at: u64, lat: f64, lon: f64, speed: f64, course: f64) -> Option<Position> {
    // Trackers send zeros when they don't know where they are.
    let ok = lat.abs() <= 85.0 && lon.abs() <= 180.0 && (lat.abs() > 0.001 || lon.abs() > 0.001) && speed.is_finite() && course.is_finite();
    ok.then(|| Position { at, lat, lon, speed: speed.clamp(0.0, 1000.0) as f32, course: course.rem_euclid(360.0) as u16 })
}

fn check_x25(bytes: &[u8]) -> u16 {
    !bytes.iter().fold(0xffffu16, |sum, b| (0..8).fold(sum ^ u16::from(*b), |s, _| if s & 1 == 1 { s >> 1 ^ 0x8408 } else { s >> 1 }))
}

fn check_ibm(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |sum, b| (0..8).fold(sum ^ u16::from(*b), |s, _| if s & 1 == 1 { s >> 1 ^ 0xa001 } else { s >> 1 }))
}

fn gt06(message: &[u8]) -> Option<Message> {
    let long = message[0] == 0x79;
    let mut data = Bytes(message.get(if long { 4 } else { 3 }..message.len() - 6)?);
    let number = &message[message.len() - 6..message.len() - 4];
    let kind = data.number(1)? as u8;
    let answer = |content: &[u8]| {
        let size = 5 + content.len();
        let mut out = if long { vec![0x79, 0x79, (size >> 8) as u8, size as u8] } else { vec![0x78, 0x78, size as u8] };
        out.push(kind);
        out.extend_from_slice(content);
        out.extend_from_slice(number);
        let check = check_x25(&out[2..]);
        out.extend_from_slice(&check.to_be_bytes());
        out.extend_from_slice(b"\r\n");
        out
    };
    let mut out = Message::default();
    match kind {
        // Hello. The number is written with two digits in each byte, and a zero in front.
        0x01 => {
            let key: String = data.take(8)?.iter().map(|b| format!("{b:02x}")).collect();
            out.key = Some(key.strip_prefix('0').unwrap_or(&key).to_owned());
            out.answer = answer(&[]);
        }
        // Still here.
        0x13 | 0x23 => {
            let state = data.number(1)?;
            let power = data.number(1)?;
            out.heard.push(Heard { position: None, ignition: Some(state & 2 != 0), battery: (kind == 0x13 && power <= 6).then_some((power * 100 / 6) as u8) });
            out.answer = answer(&[]);
        }
        0x10 | 0x11 | 0x12 | 0x16 | 0x22 | 0x26 | 0x27 | 0x2d | 0x37 | 0xa0 => {
            let time = data.take(6)?;
            let [year, month, day, hour, minute, second] = std::array::from_fn(|i| u64::from(time[i]));
            let at = moment(2000 + year as i64, month, day, hour, minute, second)?;
            data.number(1)?; // satellites
            let (lat, lon) = (data.number(4)? as f64 / 1_800_000.0, data.number(4)? as f64 / 1_800_000.0);
            let speed = data.number(1)? as f64;
            let flags = data.number(2)?;
            let has = |bit: u32| flags & 1 << bit != 0;
            let (lat, lon) = (if has(10) { lat } else { -lat }, if has(11) { -lon } else { lon });
            let place = if has(12) { position(at, lat, lon, speed, (flags & 0x3ff) as f64) } else { None };
            out.heard.push(Heard { position: place, ignition: has(14).then(|| has(15)), battery: None });
            out.answer = answer(&[]);
        }
        // What time is it?
        0x8a => {
            let now = now_ms() / 1000;
            let (year, month, day) = Date::parse("1970-01-01")?.plus_days((now / 86_400) as u32).parts();
            out.answer = answer(&[(year - 2000) as u8, month as u8, day as u8, (now / 3600 % 24) as u8, (now / 60 % 60) as u8, (now % 60) as u8]);
        }
        _ => {}
    }
    Some(out)
}

fn teltonika(message: &[u8]) -> Option<Message> {
    if message.len() == 1 { return None }
    if message[..2] != [0, 0] {
        let key = std::str::from_utf8(&message[2..]).ok()?.to_owned();
        return key.bytes().all(|b| b.is_ascii_digit()).then(|| Message { key: Some(key), heard: vec![], answer: vec![1] });
    }
    let (body, check) = message[8..].split_at(message.len() - 12);
    // Zero saved positions: the tracker sends them again.
    let again = Some(Message { answer: vec![0; 4], ..Message::default() });
    if u32::from(check_ibm(body)) != u32::from_be_bytes(check.try_into().ok()?) { return again }
    let mut data = Bytes(body);
    let codec = data.number(1)?;
    if !matches!(codec, 0x08 | 0x8e | 0x10) { return None }
    let count = data.number(1)?;
    let heard: Option<Vec<Heard>> = (0..count).map(|_| teltonika_record(&mut data, codec)).collect();
    // What can't be read this time can't be read the next time either, so it's accepted too.
    Some(Message { key: None, heard: heard.unwrap_or_default(), answer: (count as u32).to_be_bytes().to_vec() })
}

fn teltonika_record(data: &mut Bytes, codec: u64) -> Option<Heard> {
    let (wide, wide_name) = (if codec == 0x8e { 2 } else { 1 }, if codec == 0x08 { 1 } else { 2 });
    let at = data.number(8)?;
    data.number(1)?; // priority
    let (lon, lat) = (f64::from(data.signed()?) / 1e7, f64::from(data.signed()?) / 1e7);
    data.number(2)?; // altitude
    let course = data.number(2)? as f64;
    let satellites = data.number(1)?;
    let speed = data.number(2)? as f64;
    data.number(wide_name)?; // the reason for this record
    if codec == 0x10 { data.number(1)?; }
    data.number(wide)?; // how many values follow
    let (mut ignition, mut battery) = (None, None);
    for size in [1, 2, 4, 8] {
        for _ in 0..data.number(wide)? {
            let (name, value) = (data.number(wide_name)?, data.number(size)?);
            match (name, size) {
                (239, 1) => ignition = Some(value == 1),
                (113, 1) if value <= 100 => battery = Some(value as u8),
                _ => {}
            }
        }
    }
    if codec == 0x8e {
        for _ in 0..data.number(2)? {
            data.number(2)?;
            let size = data.number(2)? as usize;
            data.take(size)?;
        }
    }
    let position = if satellites > 0 { position(at, lat, lon, speed, course) } else { None };
    Some(Heard { position, ignition, battery })
}

/// "2026-12-22T13:45:12.862Z"
fn iso(text: &str) -> Option<u64> {
    let part = |range: std::ops::Range<usize>| text.get(range)?.parse::<u64>().ok();
    let at = moment(part(0..4)? as i64, part(5..7)?, part(8..10)?, part(11..13)?, part(14..16)?, part(17..19)?)?;
    let zone = text[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let minutes = |z: &str| Some(z.get(..2)?.parse::<u64>().ok()? * 60 + z.get(z.len().checked_sub(2)?..)?.parse::<u64>().ok()?);
    match zone.as_bytes().first() {
        Some(b'+') => at.checked_sub(minutes(&zone[1..])? * 60_000),
        Some(b'-') => Some(at + minutes(&zone[1..])? * 60_000),
        _ => Some(at),
    }
}

/// `id=…&lat=…&lon=…`, as many apps and the older Traccar Client send it. Speed is in knots.
pub fn from_query(query: &HashMap<String, String>) -> Option<(String, Heard)> {
    let get = |name: &str| query.get(name).map(|v| v.trim());
    let number = |name: &str| get(name).and_then(|v| v.parse::<f64>().ok()).filter(|n| n.is_finite());
    let key = get("id").or_else(|| get("deviceid"))?.to_owned();
    let at = match get("timestamp") {
        // Seconds or thousandths of seconds.
        Some(t) => t.parse::<u64>().map(|n| if n < 100_000_000_000 { n * 1000 } else { n }).ok().or_else(|| iso(t))?,
        None => now_ms(),
    };
    let place = get("location").and_then(|l| l.split_once(',')).and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
    let place = place.or_else(|| Some((number("lat")?, number("lon")?)));
    let position = place.filter(|_| number("accuracy").is_none_or(|a| a <= WORST_ACCURACY))
        .and_then(|(lat, lon)| position(at, lat, lon, number("speed").unwrap_or(0.0) * KNOT, number("bearing").or_else(|| number("heading")).unwrap_or(0.0)));
    Some((key, Heard { position, ignition: None, battery: number("batt").map(|b| b.clamp(0.0, 100.0) as u8) }))
}

/// What the newer Traccar Client sends. Speed is in metres per second.
pub fn from_json(body: &Value) -> Option<(String, Heard)> {
    let key = match &body["device_id"] { Value::String(text) => text.trim().to_owned(), Value::Number(n) => n.to_string(), _ => return None };
    let (location, coords) = (&body["location"], &body["location"]["coords"]);
    let number = |name: &str| coords[name].as_f64();
    let place = || {
        if number("accuracy").is_some_and(|a| a > WORST_ACCURACY) { return None }
        position(iso(location["timestamp"].as_str()?)?, number("latitude")?, number("longitude")?, number("speed").unwrap_or(0.0).max(0.0) * 3.6, number("heading").unwrap_or(0.0).max(0.0))
    };
    let battery = location["battery"]["level"].as_f64().filter(|l| (0.0..=1.0).contains(l)).map(|l| (l * 100.0).round() as u8);
    Some((key, Heard { position: place(), ignition: None, battery }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    const TELTONIKA: &str = "00000000000000528e01000001a11df939f8010898823c1ddabd9a00fc00260800000000000b000500150300450000715f00f000064000000500430f9200440000004600f800b503e800b603e8000103200000000000000000010000418f";
    const GT06: &str = "78783536190c1d0f1724cf026cc9140c367d4000940001cc0025ef0540e88c01000000000064051428000006c3000001453f9201003477560d0a";

    #[test]
    fn a_gt06_tracker_says_its_number() {
        // The example from the maker's document, with the answer it asks for.
        let message = read(Kind::Gt06, &hex("78780d01012345678901234500018cdd0d0a"));
        assert_eq!((message.key.unwrap().as_str(), message.answer), ("123456789012345", hex("787805010001d9dc0d0a")));
    }

    #[test]
    fn gt06_positions_are_read() {
        let message = "78782aa015041007350eca027ac8a20c4658be00140081cc00000000287d0000000002ea5e010004000009dffc0d0a";
        let position = read(Kind::Gt06, &hex(message)).heard[0].position.unwrap();
        assert_eq!((format!("{:.4}", position.lat), format!("{:.4}", position.lon)), ("23.1118".into(), "114.4094".into()));
    }

    #[test]
    fn a_teltonika_tracker_says_its_number() {
        assert_eq!(read(Kind::Teltonika, &hex("000F313233343536373839303132333435")).key.unwrap(), "123456789012345");
    }

    #[test]
    fn teltonika_positions_are_read() {
        let position = read(Kind::Teltonika, &hex(TELTONIKA)).heard[0].position.unwrap();
        assert_eq!((position.lat, position.lon), (50.087_465, 14.421_254));
    }

    #[test]
    fn damaged_teltonika_data_is_asked_for_again() {
        let mut bytes = hex(TELTONIKA);
        bytes[20] ^= 1;
        assert_eq!(read(Kind::Teltonika, &bytes), Message { answer: vec![0; 4], ..Message::default() });
    }

    #[test]
    fn half_a_message_waits_for_the_rest() {
        assert_eq!((length(Kind::Teltonika, &hex(TELTONIKA)[..40]), length(Kind::Gt06, &hex(GT06))), (Ok(None), Ok(Some(58))));
    }

    #[test]
    fn other_programs_are_sent_away() {
        assert_eq!((length(Kind::Gt06, b"GET / HTTP/1.1"), length(Kind::Teltonika, b"GET / HTTP/1.1")), (Err(()), Err(())));
    }

    #[test]
    fn broken_messages_never_stop_the_program() {
        for text in [TELTONIKA, GT06] {
            let bytes = hex(text);
            for kind in [Kind::Gt06, Kind::Teltonika] {
                for i in 0..bytes.len() {
                    for value in [0, 1, 0x78, 0xff] {
                        let mut broken = bytes.clone();
                        broken[i] = value;
                        if let Ok(Some(n)) = length(kind, &broken) { read(kind, &broken[..n]); }
                    }
                }
            }
        }
    }

    #[test]
    fn times_with_a_zone_are_understood() {
        assert_eq!((iso("1970-01-02T00:00:00.123Z"), iso("1970-01-02T05:30:00+05:30")), (Some(86_400_000), Some(86_400_000)));
    }

    #[test]
    fn speeds_from_apps_become_kilometres_per_hour() {
        let query = [("id", "7"), ("lat", "1"), ("lon", "2"), ("speed", "10")].map(|(k, v)| (k.to_owned(), v.to_owned())).into();
        assert_eq!(from_query(&query).unwrap().1.position.unwrap().speed, 18.52);
    }

    #[test]
    fn the_newer_phone_app_is_understood() {
        let body = serde_json::json!({ "device_id": "7", "location": { "timestamp": "2026-12-22T10:00:00.000Z",
            "coords": { "latitude": 37.4, "longitude": -122.0, "accuracy": 5, "speed": 10, "heading": -1 }, "battery": { "level": 0.5 } } });
        let heard = from_json(&body).unwrap().1;
        assert_eq!((heard.position.unwrap().speed, heard.battery), (36.0, Some(50)));
    }
}

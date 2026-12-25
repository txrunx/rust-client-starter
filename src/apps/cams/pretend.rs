//! A pretend camera for the tests. It speaks RTSP like a real one, and shows the same few seconds again and again.

use base64::Engine;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

/// The pieces between the marks 0 0 1.
fn pieces(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= data.len() { if data[i..i + 3] == [0, 0, 1] { starts.push(i + 3); i += 3; } else { i += 1; } }
    starts.iter().enumerate().map(|(n, s)| {
        let mut end = starts.get(n + 1).map_or(data.len(), |e| e - 3);
        while end > *s && data[end - 1] == 0 { end -= 1; }
        &data[*s..end]
    }).collect()
}

/// `pictures` are H.264, as an encoder gives them. `login` is "name:password", or empty.
pub async fn camera(pictures: Vec<Vec<u8>>, fps: u32, login: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = format!("rtsp://{}/live", listener.local_addr().unwrap());
    serve(listener, pictures, fps, login);
    at
}

pub fn serve(listener: TcpListener, pictures: Vec<Vec<u8>>, fps: u32, login: &'static str) {
    let pictures = Arc::new(pictures);
    tokio::spawn(async move { while let Ok((to, _)) = listener.accept().await { let p = pictures.clone(); tokio::spawn(async move { let _ = talk(to, &p, fps, login).await; }); } });
}

async fn talk(to: TcpStream, pictures: &[Vec<u8>], fps: u32, login: &str) -> std::io::Result<()> {
    let (from, mut to) = to.into_split();
    let mut from = BufReader::new(from);
    let code = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    loop {
        let (mut first, mut number, mut is_in) = (String::new(), String::new(), login.is_empty());
        loop {
            let mut line = String::new();
            if from.read_line(&mut line).await? == 0 { return Ok(()) }
            let line = line.trim();
            if line.is_empty() { break }
            if first.is_empty() { first = line.into(); }
            if let Some(n) = line.strip_prefix("CSeq: ") { number = n.into(); }
            if line == format!("Authorization: Basic {}", code(login.as_bytes())) { is_in = true; }
        }
        let what = first.split(' ').next().unwrap_or_default();
        let address = first.split(' ').nth(1).unwrap_or_default();
        if !is_in { to.write_all(format!("RTSP/1.0 401 Unauthorized\r\nCSeq: {number}\r\nWWW-Authenticate: Basic realm=\"camera\"\r\n\r\n").as_bytes()).await?; continue; }
        let (head, body) = match what {
            "DESCRIBE" => {
                let sets: Vec<_> = pieces(&pictures[0]).into_iter().filter(|p| matches!(p[0] & 31, 7 | 8)).collect();
                let kind: String = sets[0][1..4].iter().map(|b| format!("{b:02X}")).collect();
                (format!("Content-Base: {address}/\r\nContent-Type: application/sdp\r\n"), format!("v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=Pretend\r\nt=0 0\r\na=control:*\r\nm=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\na=fmtp:96 packetization-mode=1;profile-level-id={kind};sprop-parameter-sets={}\r\na=control:track1\r\n", sets.iter().map(|s| code(s)).collect::<Vec<_>>().join(",")))
            }
            "SETUP" => ("Transport: RTP/AVP/TCP;unicast;interleaved=0-1;ssrc=0000002A\r\nSession: 1;timeout=60\r\n".into(), String::new()),
            "PLAY" => (format!("Session: 1\r\nRange: npt=0-\r\nRTP-Info: url={address}track1;seq=1;rtptime=0\r\n"), String::new()),
            _ => ("Public: OPTIONS, DESCRIBE, SETUP, PLAY, TEARDOWN\r\n".into(), String::new()),
        };
        let long = if body.is_empty() { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
        to.write_all(format!("RTSP/1.0 200 OK\r\nCSeq: {number}\r\n{head}{long}\r\n{body}").as_bytes()).await?;
        if what == "PLAY" { break }
    }
    // From time to time the other side asks whether the camera is still there.
    let (asked, mut asks) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut line = vec![];
        while matches!(from.read_until(b'\n', &mut line).await, Ok(n) if n > 0) { if let Some((_, n)) = String::from_utf8_lossy(&line).split_once("CSeq: ") { let _ = asked.send(n.trim().to_owned()); } line.clear(); }
    });
    let mut clock = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(fps)));
    let mut number = 0u16;
    for (n, picture) in pictures.iter().cycle().enumerate() {
        clock.tick().await;
        let time = (n as u32).wrapping_mul(90_000 / fps);
        let all = pieces(picture);
        let mut out = vec![];
        let mut send = |is_last: bool, load: &[&[u8]]| {
            number = number.wrapping_add(1);
            let size: usize = 12 + load.iter().map(|l| l.len()).sum::<usize>();
            out.extend([b'$', 0]); out.extend((size as u16).to_be_bytes());
            out.extend([0x80, 96 | u8::from(is_last) << 7]); out.extend(number.to_be_bytes()); out.extend(time.to_be_bytes()); out.extend(42u32.to_be_bytes());
            for l in load { out.extend(*l); }
        };
        for (i, p) in all.iter().enumerate() {
            let is_last = i + 1 == all.len();
            if p.len() <= 1400 { send(is_last, &[p]); continue; }
            let parts: Vec<_> = p[1..].chunks(1400).collect();
            for (k, part) in parts.iter().enumerate() {
                let mark = u8::from(k == 0) << 7 | u8::from(k + 1 == parts.len()) << 6 | p[0] & 31;
                send(is_last && k + 1 == parts.len(), &[&[p[0] & 0xe0 | 28, mark], part]);
            }
        }
        while let Ok(n) = asks.try_recv() { to.write_all(format!("RTSP/1.0 200 OK\r\nCSeq: {n}\r\nSession: 1\r\n\r\n").as_bytes()).await?; }
        to.write_all(&out).await?;
    }
    Ok(())
}

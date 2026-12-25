//! Gets the pictures of a camera over the network, as the camera made them (H.264 or H.265, over RTSP).

use futures_util::StreamExt;
use retina::client::{Credentials, PlayOptions, Session, SessionOptions, SetupOptions};
use retina::codec::{CodecItem, FrameFormat, ParameterSetInsertion, ParametersRef};
use std::time::Duration;

/// What the pictures look like. `entry` is what an MP4 file says about them.
#[derive(Debug, Clone, PartialEq)]
pub struct Look { pub is_h265: bool, pub width: u32, pub height: u32, pub entry: Vec<u8> }

/// One picture, squeezed. A key picture can be shown on its own, the others build on the ones before.
#[derive(Debug, Clone)]
pub struct Shot { pub at: f64, pub is_key: bool, pub data: Vec<u8> }

pub enum News { Look(Look), Shot(Shot) }

/// Films need the settings in the form for files. Decoders want them in front of each key picture.
const FORMAT: FrameFormat = FrameFormat { parameter_set_insertion: ParameterSetInsertion::EachKeyFrame, ..FrameFormat::MP4 };

/// Puts the mark 0 0 0 1 in front of each piece, where its length was.
fn marked(mut data: Vec<u8>) -> Vec<u8> {
    let mut at = 0;
    while let Some(size) = data.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize) { data[at..at + 4].copy_from_slice(&[0, 0, 0, 1]); at += 4 + size; }
    data
}

/// How long a camera may be silent.
const PATIENCE: Duration = Duration::from_secs(12);

/// Says it in the words of the people who set up the camera.
fn plain(e: impl std::fmt::Display) -> String {
    let e = e.to_string();
    let low = e.to_lowercase();
    if low.contains("401") || low.contains("unauthorized") || low.contains("credentials") { return "The camera wants another name or password".into() }
    if low.contains("404") || low.contains("not found") { return "The camera is there, but it doesn't know this address. Look up the part after the last / in its manual".into() }
    if low.contains("refused") { return "Nothing answers at this address and port".into() }
    if low.contains("connect") { return "The camera can't be reached. Is it on, and in the same network?".into() }
    format!("The camera sent something that can't be read: {}", e.lines().next().unwrap_or_default().chars().take(160).collect::<String>())
}

async fn soon<T, E: std::fmt::Display>(work: impl std::future::Future<Output = Result<T, E>>) -> Result<T, String> {
    tokio::time::timeout(PATIENCE, work).await.map_err(|_| "The camera doesn't answer".to_owned())?.map_err(plain)
}

/// Runs until the camera stops, or `each` says false. Always ends with a reason.
pub async fn watch(address: &str, name: &str, password: &str, mut each: impl FnMut(News) -> bool) -> Result<(), String> {
    let url = url::Url::parse(address).map_err(|_| "This is not an address")?;
    let login = (!name.is_empty()).then(|| Credentials { username: name.into(), password: password.into() });
    let mut session = soon(Session::describe(url, SessionOptions::default().creds(login).user_agent("camera-watch".into()))).await?;
    let video = session.streams().iter().position(|s| s.media() == "video" && matches!(s.encoding_name(), "h264" | "h265"));
    let Some(video) = video else { return Err("This camera sends no H.264 or H.265. Choose one of them in its settings".into()) };
    let is_h265 = session.streams()[video].encoding_name() == "h265";
    soon(session.setup(video, SetupOptions::default().frame_format(FORMAT))).await?;
    let playing = soon(session.play(PlayOptions::default().initial_timestamp(retina::client::InitialTimestampPolicy::Permissive))).await?;
    let mut pictures = std::pin::pin!(playing.demuxed().map_err(plain)?);
    let (mut look, mut first, mut is_going) = (None, None, false);
    loop {
        let item = tokio::time::timeout(PATIENCE, pictures.next()).await.map_err(|_| "The camera stopped sending")?;
        let Some(item) = item else { return Err("The camera ended the connection".into()) };
        let CodecItem::VideoFrame(f) = item.map_err(plain)? else { continue };
        if look.is_none() || f.has_new_parameters() {
            if let Some(ParametersRef::Video(p)) = pictures.streams()[video].parameters() {
                let (width, height) = p.pixel_dimensions();
                let new = Look { is_h265, width, height, entry: p.mp4_sample_entry().build().map_err(plain)? };
                if look.as_ref() != Some(&new) { look = Some(new.clone()); if !each(News::Look(new)) { return Ok(()) } }
            }
        }
        // After a gap, the next pictures would be smeared.
        if f.loss() > 0 { is_going = false; }
        is_going |= f.is_random_access_point();
        if look.is_none() || !is_going { continue }
        let time = f.timestamp();
        let now = time.timestamp() as f64 / f64::from(time.clock_rate().get());
        let at = now - *first.get_or_insert(now);
        if !each(News::Shot(Shot { at, is_key: f.is_random_access_point(), data: marked(f.into_data()) })) { return Ok(()) }
    }
}

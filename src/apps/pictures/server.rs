//! Lets another computer paint, with the interface that Stable Diffusion WebUI, Forge and SD.Next share.

use super::brush::{Going, Order, STOPPED};
use super::tools::Painter;
use crate::App;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, RgbImage};
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

fn png(picture: impl Into<image::DynamicImage>) -> Result<String, String> {
    let mut out = Cursor::new(vec![]);
    picture.into().write_to(&mut out, ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(out.into_inner()))
}

fn asked(order: &Order) -> Result<(&'static str, Value), String> {
    let mut body = json!({ "prompt": order.words, "width": order.width, "height": order.height, "seed": order.seed % 4_000_000_000, "steps": 25, "cfg_scale": 6.0 });
    let Some((start, share)) = &order.start else { return Ok(("txt2img", body)) };
    body["init_images"] = json!([png(start.clone())?]);
    body["denoising_strength"] = json!(share);
    Ok(("img2img", body))
}

pub fn painter(app: &App) -> Result<Painter, String> {
    let (site, http, now) = (app.config.pictures.server.trim_end_matches('/').to_owned(), app.http.clone(), tokio::runtime::Handle::current());
    Ok(Arc::new(move |order: &Order, going: Going| {
        if !going(0.1) { return Err(STOPPED.into()) }
        let (what, body) = asked(order)?;
        let answer: Value = now.block_on(async {
            let sent = http.post(format!("{site}/sdapi/v1/{what}")).timeout(Duration::from_secs(900)).json(&body).send().await.map_err(|_| "The picture server doesn't answer")?;
            if !sent.status().is_success() { return Err(format!("The picture server says no ({})", sent.status().as_u16())) }
            sent.json().await.map_err(|_| "The picture server gave an answer that can't be read".to_owned())
        })?;
        let bytes = answer["images"][0].as_str().and_then(|p| STANDARD.decode(p.rsplit(',').next().unwrap_or("")).ok()).ok_or("The picture server gave no picture")?;
        let made: RgbImage = crate::picture::open(&bytes)?;
        if made.dimensions() == (order.width, order.height) { Ok(made) } else { Ok(super::draw::cover(&made, order.width, order.height)) }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sketch_goes_along() {
        let (what, body) = asked(&Order { width: 64, height: 64, start: Some((RgbImage::new(64, 64), 0.9)), ..Order::default() }).unwrap();
        assert!(what == "img2img" && body["init_images"][0].is_string());
    }
}

//! What a computer has to learn first: cutting things out, making pictures larger, and painting. The files are fetched once.

use super::brush::{Brush, Files, Going, Order};
use crate::fetched::{are_here, folder, Fetch, Part};
use crate::App;
use image::{GrayImage, Luma, Rgb, RgbImage};
use rten::{Model, ModelOptions, RunOptions, ThreadPool};
use rten_tensor::{prelude::*, NdTensor, Tensor};
use std::path::Path;
use std::sync::{Arc, RwLock};

type Done<T> = Result<T, String>;
/// Says for each pixel how much it belongs to the main thing.
pub type Cutter = Arc<dyn Fn(&RgbImage) -> Done<GrayImage> + Send + Sync>;
/// Makes a picture four times as wide and high.
pub type Lens = Arc<dyn Fn(&RgbImage, Going) -> Done<RgbImage> + Send + Sync>;
pub type Painter = Arc<dyn Fn(&Order, Going) -> Done<RgbImage> + Send + Sync>;
/// Says how sure it is that a picture shows sex or nudity.
pub type Guard = Arc<dyn Fn(&RgbImage) -> Done<f32> + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skill { Cutting, Growing, Painting }
pub const SKILLS: [Skill; 3] = [Skill::Cutting, Skill::Growing, Skill::Painting];

const PAINT: &str = "https://huggingface.co/SimianLuo/LCM_Dreamshaper_v7/resolve/a85df6a8bd976cdd08b4fd8f3b73f229c9e54df5";

impl Skill {
    pub fn parts(self) -> Vec<Part> {
        let part = |name: &str, from: String, print| Part { name: name.into(), from, print };
        match self {
            Self::Cutting => vec![part("picture-cut.onnx", "https://huggingface.co/BritishWerewolf/IS-Net/resolve/9783722d9f964c0286a411e7e8e6fede947d5a53/onnx/model.onnx".into(), "60920e99c45464f2ba57bee2ad08c919a52bbf852739e96947fbb4358c0d964a")],
            Self::Growing => vec![part("picture-larger.onnx", "https://huggingface.co/gagni/real-esrgan-general-x4v3-onnx/resolve/b77f084c68ef4b18f12967194db7a35577cb57f3/realesr-general-x4v3.onnx".into(), "83adcbbe5f96dc323c839abef6ca540e719bbdbd4c1bc91ffc7526f83073bedf")],
            Self::Painting => vec![
                part("picture-words.json", format!("{PAINT}/tokenizer/vocab.json"), "e089ad92ba36837a0d31433e555c8f45fe601ab5c221d4f607ded32d9f7a4349"), part("picture-merges.txt", format!("{PAINT}/tokenizer/merges.txt"), "9fd691f7c8039210e0fced15865466c65820d09b63988b0174bfe25de299051a"),
                part("picture-guard.onnx", "https://huggingface.co/onnx-community/nsfw_image_detection-ONNX/resolve/1ceb3c7fe1e9f3f2507e6df577437f23a9149fd5/onnx/model_q4.onnx".into(), "6c68b125d5d8f557329a8c8fc88cc38c06a12c27ee45aaa03a554d07a89180d3"),
                part("picture-text.onnx", format!("{PAINT}/text_encoder/model.onnx"), "767d3fad6f9d5c0067f420f7227cb2b9816b6237216d35dcad006bcad9a1f65c"), part("picture-pack.onnx", format!("{PAINT}/vae_encoder/model.onnx"), "f90150f8c77f4d7087939b1cbb74cc0fbcc2997b02559e750776cec0e210be52"), part("picture-unpack.onnx", format!("{PAINT}/vae_decoder/model.onnx"), "0ea3df9f76ff9de5cea29106f246bf9b71297d418b013404f91dae5a0ddba98e"),
                // The first file asks for the second one by this name.
                part("picture-paint.onnx", format!("{PAINT}/unet/model.onnx"), "01c5869bc7cbf3fef1ec4a40415b1798860bb4bff4798bbef3c53e2f681471dd"), part("model.onnx_data", format!("{PAINT}/unet/model.onnx_data"), "ef99ccc336de0e79f247fcb3d1398b3f3d1a02796916b88a351d7a83f570a31a"),
            ],
        }
    }
    pub fn name(self) -> &'static str { match self { Self::Cutting => "cutting", Self::Growing => "growing", Self::Painting => "painting" } }
    pub fn megabytes(self) -> u64 { match self { Self::Cutting => 179, Self::Growing => 5, Self::Painting => 4327 } }
}

#[derive(Default)]
pub struct Tools { cutter: RwLock<Option<Cutter>>, lens: RwLock<Option<Lens>>, painter: RwLock<Option<Painter>>, guard: RwLock<Option<Guard>>, fetches: [Fetch; 3] }

/// Opens something once, and gives it to everyone who asks.
fn opened<T: Clone>(place: &RwLock<Option<T>>, open: impl FnOnce() -> Done<T>) -> Done<T> {
    if let Some(open) = place.read().unwrap_or_else(|e| e.into_inner()).clone() { return Ok(open) }
    let new = open()?;
    *place.write().unwrap_or_else(|e| e.into_inner()) = Some(new.clone());
    Ok(new)
}

impl Tools {
    #[cfg(test)]
    pub fn pretend(&self, cutter: Cutter, lens: Lens, painter: Painter, guard: Guard) {
        *self.cutter.write().unwrap() = Some(cutter);
        *self.lens.write().unwrap() = Some(lens);
        *self.painter.write().unwrap() = Some(painter);
        *self.guard.write().unwrap() = Some(guard);
    }

    pub fn is_on(&self, app: &App, skill: Skill) -> bool {
        let is_open = match skill { Skill::Cutting => self.cutter.read().is_ok_and(|c| c.is_some()), Skill::Growing => self.lens.read().is_ok_and(|l| l.is_some()), Skill::Painting => self.painter.read().is_ok_and(|p| p.is_some()) };
        is_open || (skill == Skill::Painting && !app.config.pictures.server.is_empty()) || are_here(app, &skill.parts())
    }

    pub fn fetch(&self, skill: Skill) -> &Fetch { &self.fetches[skill as usize] }

    pub fn cutter(&self, app: &App) -> Done<Cutter> {
        opened(&self.cutter, || { let model = Net::open(&folder(app).join("picture-cut.onnx"))?; Ok(Arc::new(move |p: &RgbImage| cut(&model, p))) })
    }
    pub fn lens(&self, app: &App) -> Done<Lens> {
        opened(&self.lens, || { let model = Net::open(&folder(app).join("picture-larger.onnx"))?; Ok(Arc::new(move |p: &RgbImage, going: Going| larger(&model, p, going))) })
    }
    /// The painter of the settings, or the one on this computer.
    pub fn painter(&self, app: &App) -> Done<Painter> {
        opened(&self.painter, || {
            if !app.config.pictures.server.is_empty() { return super::server::painter(app) }
            let at = |name: &str| folder(app).join(name);
            let brush = Brush::open(&Files { ids: &at("picture-words.json"), merges: &at("picture-merges.txt"), text: &at("picture-text.onnx"), paint: &at("picture-paint.onnx"), pack: &at("picture-pack.onnx"), unpack: &at("picture-unpack.onnx") })?;
            Ok(Arc::new(move |order: &Order, going: Going| brush.paint(order, going)))
        })
    }
    /// Nothing when another server paints and the file isn't here.
    pub fn guard(&self, app: &App) -> Done<Option<Guard>> {
        let file = folder(app).join("picture-guard.onnx");
        if !file.exists() && self.guard.read().is_ok_and(|g| g.is_none()) { return Ok(None) }
        opened(&self.guard, || { let model = Net::open(&file)?; Ok(Arc::new(move |p: &RgbImage| shows_skin(&model, p))) }).map(Some)
    }

    /// Gives the memory back when there is nothing to do.
    pub fn rest(&self) {
        *self.cutter.write().unwrap_or_else(|e| e.into_inner()) = None;
        *self.lens.write().unwrap_or_else(|e| e.into_inner()) = None;
        *self.painter.write().unwrap_or_else(|e| e.into_inner()) = None;
        *self.guard.write().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

struct Net { model: Model, pool: Arc<ThreadPool> }

impl Net {
    fn open(file: &Path) -> Done<Net> {
        let model = ModelOptions::with_all_ops().load_file(file).map_err(|e| format!("The file {} can't be used: {e}", file.display()))?;
        let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
        Ok(Net { model, pool: Arc::new(ThreadPool::with_num_threads(threads)) })
    }

    /// Gives the picture to the model, with its colours changed by `f`. Gets the size and the numbers of the answer.
    fn ask(&self, picture: &RgbImage, f: impl Fn(f32) -> f32) -> Done<(Vec<usize>, Vec<f32>)> {
        let (w, h) = (picture.width() as usize, picture.height() as usize);
        let mut data = vec![0.0; 3 * w * h];
        for (x, y, p) in picture.enumerate_pixels() { for c in 0..3 { data[c * w * h + y as usize * w + x as usize] = f(f32::from(p[c]) / 255.0); } }
        let plain = |e: &dyn std::fmt::Display| format!("The picture model doesn't work here: {e}");
        let (input, output) = (self.model.input_ids().first().ok_or("The model is broken")?, self.model.output_ids().first().ok_or("The model is broken")?);
        let out = self.model.run(vec![(*input, NdTensor::from_data([1, 3, h, w], data).into())], &[*output], Some(RunOptions::default().with_thread_pool(Some(self.pool.clone())))).map_err(|e| plain(&e))?;
        let out: Tensor<f32> = out.into_iter().next().ok_or("The model is broken")?.try_into().map_err(|e| plain(&e))?;
        Ok((out.shape().to_vec(), out.to_vec()))
    }
}

fn scaled(picture: &RgbImage, width: u32, height: u32) -> RgbImage { image::imageops::resize(picture, width, height, image::imageops::FilterType::Triangle) }

/// The model looks at 1024 by 1024 pixels.
const LOOK: u32 = 1024;

fn cut(model: &Net, picture: &RgbImage) -> Done<GrayImage> {
    let (_, seen) = model.ask(&scaled(picture, LOOK, LOOK), |v| v - 0.5)?;
    if seen.len() < (LOOK * LOOK) as usize { return Err("The model gave a picture of another size".into()) }
    // The surest place counts as completely inside.
    let (low, high) = seen.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    if high < 0.3 { return Err("There is no clear main thing on this photo".into()) }
    let mask = GrayImage::from_fn(LOOK, LOOK, |x, y| Luma([((seen[(y * LOOK + x) as usize] - low) / (high - low) * 255.0).round() as u8]));
    Ok(image::imageops::resize(&mask, picture.width(), picture.height(), image::imageops::FilterType::Triangle))
}

/// The model always takes 128 by 128 pixels. So it works on pieces, with some pixels around each that are cut off again.
const PIECE: u32 = 104;
const RIM: u32 = 12;

fn larger(model: &Net, picture: &RgbImage, going: Going) -> Done<RgbImage> {
    let (w, h) = picture.dimensions();
    let mut out = RgbImage::new(w * 4, h * 4);
    let (across, down) = (w.div_ceil(PIECE), h.div_ceil(PIECE));
    for n in 0..across * down {
        if !going(n as f32 / (across * down) as f32) { return Err(super::brush::STOPPED.into()) }
        let (x, y) = (n % across * PIECE, n / across * PIECE);
        let (pw, ph) = (PIECE.min(w - x), PIECE.min(h - y));
        let part = RgbImage::from_fn(PIECE + 2 * RIM, PIECE + 2 * RIM, |px, py| *picture.get_pixel((x + px).saturating_sub(RIM).min(w - 1), (y + py).saturating_sub(RIM).min(h - 1)));
        let (_, data) = model.ask(&part, |v| v)?;
        let (wide, size) = ((part.width() * 4) as usize, (part.width() * part.height() * 16) as usize);
        if data.len() != size * 3 { return Err("The model gave a picture of another size".into()) }
        for py in 0..ph * 4 { for px in 0..pw * 4 {
            let i = (py + RIM * 4) as usize * wide + (px + RIM * 4) as usize;
            out.put_pixel(x * 4 + px, y * 4 + py, Rgb([0, 1, 2].map(|c| (data[c * size + i] * 255.0).round().clamp(0.0, 255.0) as u8)));
        } }
    }
    Ok(out)
}

fn shows_skin(model: &Net, picture: &RgbImage) -> Done<f32> {
    let (_, said) = model.ask(&scaled(picture, 224, 224), |v| v * 2.0 - 1.0)?;
    let [no, yes] = said[..] else { return Err("The model gave another answer".into()) };
    Ok(1.0 / (1.0 + (no - yes).exp()))
}

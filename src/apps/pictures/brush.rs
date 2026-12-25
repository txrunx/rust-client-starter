//! Makes pictures from words on this computer, with the LCM Dreamshaper model.
//!
//! The model works on a small form of the picture, an eighth as wide and high. It begins with noise,
//! says what part of it is noise, and gets a cleaner one back, four to eight times.

use super::prompt::Words;
use image::{Rgb, RgbImage};
use rten::{Model, ModelOptions, NodeId, RunOptions, ThreadPool, ValueOrView};
use rten_tensor::{prelude::*, NdTensor, Tensor};
use std::path::Path;
use std::sync::Arc;

/// What should be painted.
#[derive(Debug, Clone, Default)]
pub struct Order {
    pub words: String,
    pub width: u32,
    pub height: u32,
    /// The same number gives the same picture.
    pub seed: u64,
    pub steps: usize,
    /// Begins with this picture. The share says how much may change, from 0 to 1.
    pub start: Option<(RgbImage, f32)>,
}

/// How far it is, from 0 to 1. Says no when it should stop.
pub type Going<'a> = &'a dyn Fn(f32) -> bool;
pub const STOPPED: &str = "stopped";

pub struct Files<'a> { pub ids: &'a Path, pub merges: &'a Path, pub text: &'a Path, pub paint: &'a Path, pub pack: &'a Path, pub unpack: &'a Path }

pub struct Brush { words: Words, text: Model, paint: Model, pack: Model, unpack: Model, pool: Arc<ThreadPool>, keeps: Vec<f32> }

/// The small form is stored with this factor.
const SCALE: f32 = 0.18215;
/// How closely the picture follows the words.
const GUIDE: f32 = 7.5;

fn plain(e: impl std::fmt::Display) -> String { format!("The picture model doesn't work here: {e}") }

impl Brush {
    pub fn open(files: &Files) -> Result<Brush, String> {
        let read = |p: &Path| std::fs::read_to_string(p).map_err(plain);
        let load = |p: &Path| Model::load_file(p).map_err(plain);
        // This one has 3.4 GB. The system reads what is needed, and can take the memory back.
        // Safety: nobody changes the file while the program runs. It was checked after the download.
        let paint = unsafe { ModelOptions::with_all_ops().load_mmap(files.paint) }.map_err(plain)?;
        // How much of the picture is left after each of the 1000 steps in which the model learned to add noise.
        let (from, to, mut left) = (0.00085f32.sqrt(), 0.012f32.sqrt(), 1.0);
        let keeps = (0..1000).map(|n| { let b = from + (to - from) * n as f32 / 999.0; left *= 1.0 - b * b; left }).collect();
        let threads = std::thread::available_parallelism().map_or(2, |n| (n.get() * 3 / 4).max(1));
        Ok(Brush { words: Words::new(&read(files.ids)?, &read(files.merges)?).ok_or("The word list of the picture model is broken")?, text: load(files.text)?, paint, pack: load(files.pack)?, unpack: load(files.unpack)?, pool: Arc::new(ThreadPool::with_num_threads(threads)), keeps })
    }

    fn run(&self, model: &Model, inputs: Vec<(NodeId, ValueOrView)>) -> Result<Tensor<f32>, String> {
        let first = *model.output_ids().first().ok_or("The picture model is broken")?;
        let out = model.run(inputs, &[first], Some(RunOptions::default().with_thread_pool(Some(self.pool.clone())))).map_err(plain)?;
        out.into_iter().next().ok_or("The picture model is broken")?.try_into().map_err(plain)
    }

    /// Sides must be multiples of 64.
    pub fn paint(&self, order: &Order, going: Going) -> Result<RgbImage, String> {
        let (w, h) = (order.width as usize / 8, order.height as usize / 8);
        let mut dice = Dice(order.seed);
        let mut noise = || (0..4 * w * h).map(|_| dice.bell()).collect::<Vec<f32>>();
        let words = self.run(&self.text, vec![(self.text.input_ids()[0], NdTensor::from_data([1, super::prompt::ROOM], self.words.numbers(&order.words)).into())])?;
        let share = order.start.as_ref().map_or(1.0, |s| s.1.clamp(0.05, 1.0));
        let start = order.start.as_ref().map(|s| self.small(&s.0, order)).transpose()?;
        let times = times(order.steps, share);
        let mut now = noise();
        if let (Some(start), true) = (&start, share < 1.0) { let k = self.keeps[times[0]]; for (v, s) in now.iter_mut().zip(start) { *v = k.sqrt() * s + (1.0 - k).sqrt() * *v; } }
        for (n, &time) in times.iter().enumerate() {
            if !going(n as f32 / (times.len() + 1) as f32) { return Err(STOPPED.into()) }
            let guess = self.noise_in(&now, w, h, time, &words)?;
            let k = self.keeps[time];
            let far = time as f32 * 10.0;
            let (old, new) = (0.25 / (far * far + 0.25), far / (far * far + 0.25).sqrt());
            for (v, e) in now.iter_mut().zip(guess) { *v = new * (*v - (1.0 - k).sqrt() * e) / k.sqrt() + old * *v; }
            if let Some(&next) = times.get(n + 1) { let k = self.keeps[next]; for (v, e) in now.iter_mut().zip(noise()) { *v = k.sqrt() * *v + (1.0 - k).sqrt() * e; } }
        }
        if !going(times.len() as f32 / (times.len() + 1) as f32) { return Err(STOPPED.into()) }
        for v in &mut now { *v /= SCALE; }
        let out = self.run(&self.unpack, vec![(self.unpack.input_ids()[0], NdTensor::from_data([1, 4, h, w], now).into())])?;
        let (data, size) = (out.to_vec(), w * h * 64);
        if data.len() != size * 3 { return Err("The picture model gave a picture of another size".into()) }
        Ok(RgbImage::from_fn(order.width, order.height, |x, y| { let i = (y * order.width + x) as usize; Rgb([0, 1, 2].map(|c| ((data[c * size + i] / 2.0 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8)) }))
    }

    fn noise_in(&self, now: &[f32], w: usize, h: usize, time: usize, words: &Tensor<f32>) -> Result<Vec<f32>, String> {
        let input = |name: &str| self.paint.find_node(name).ok_or_else(|| plain(format!("{name} is missing")));
        Ok(self.run(&self.paint, vec![
            (input("sample")?, NdTensor::from_data([1, 4, h, w], now.to_vec()).into()), (input("timestep")?, NdTensor::from_data([1], vec![time as i32]).into()),
            (input("encoder_hidden_states")?, words.view().into()), (input("timestep_cond")?, NdTensor::from_data([1, 256], guide()).into()),
        ])?.to_vec())
    }

    fn small(&self, picture: &RgbImage, order: &Order) -> Result<Vec<f32>, String> {
        let fit = image::imageops::resize(picture, order.width, order.height, image::imageops::FilterType::Triangle);
        let (w, h) = (order.width as usize, order.height as usize);
        let mut data = vec![0.0; 3 * w * h];
        for (x, y, p) in fit.enumerate_pixels() { for c in 0..3 { data[c * w * h + y as usize * w + x as usize] = f32::from(p[c]) / 127.5 - 1.0; } }
        let out = self.run(&self.pack, vec![(self.pack.input_ids()[0], NdTensor::from_data([1, 3, h, w], data).into())])?;
        let mut out = out.to_vec();
        // Some models also say how sure they are, after the picture.
        out.truncate(4 * w * h / 64);
        if out.len() != 4 * w * h / 64 { return Err("The picture model gave a picture of another size".into()) }
        Ok(out.into_iter().map(|v| v * SCALE).collect())
    }
}

/// The steps to go, from noise to the picture. The model knows 50 of the 1000.
fn times(steps: usize, share: f32) -> Vec<usize> {
    let known: Vec<usize> = (1..=((50.0 * share) as usize).max(1)).rev().map(|n| n * 20 - 1).collect();
    let steps = steps.clamp(1, known.len());
    (0..steps).map(|n| known[n * known.len() / steps]).collect()
}

/// Tells the model how closely to follow the words.
fn guide() -> Vec<f32> {
    let part = |n: usize| (-(10_000f32.ln()) / 127.0 * n as f32).exp() * (GUIDE - 1.0) * 1000.0;
    (0..128).map(|n| part(n).sin()).chain((0..128).map(|n| part(n).cos())).collect()
}

/// Random numbers that are the same everywhere for the same seed.
struct Dice(u64);
impl Dice {
    fn one(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Most are near 0, few are far away.
    fn bell(&mut self) -> f32 { (-2.0 * (1.0 - self.one()).ln()).sqrt() * (std::f32::consts::TAU * self.one()).cos() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_picture_begins_with_pure_noise() { assert_eq!(times(4, 1.0), [999, 759, 499, 259]); }

    #[test]
    fn a_small_change_begins_late() { assert_eq!(times(4, 0.1), [99, 79, 59, 39]); }

    #[test]
    fn noise_is_the_same_for_the_same_seed() { assert_eq!(Dice(7).bell().to_bits(), Dice(7).bell().to_bits()); }
}

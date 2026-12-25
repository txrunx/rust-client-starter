//! Recognises people, vehicles and animals on a picture. The work is done on this computer, no picture leaves it.

use super::follow::{overlap, Seen};
use image::RgbImage;
use rten::{Model, RunOptions, ThreadPool};
use rten_tensor::{prelude::*, NdTensor};
use std::path::Path;
use std::sync::Arc;

/// Finds things on a picture that are at least this sure.
pub type Eyes = Arc<dyn Fn(&RgbImage, f32) -> Vec<Seen> + Send + Sync>;

/// The file, its address, its fingerprint and how large its pictures are. YOLOX by Megvii, Apache License 2.0.
pub struct Skill { pub file: &'static str, pub from: &'static str, pub print: &'static str, pub megabytes: u64, pub side: usize }
pub const EXACT: Skill = Skill { file: "see-exact.onnx", from: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_s.onnx", print: "c5c2d13e59ae883e6af3b45daea64af4833a4951c92d116ec270d9ddbe998063", megabytes: 36, side: 640 };
pub const QUICK: Skill = Skill { file: "see-quick.onnx", from: "https://github.com/Megvii-BaseDetection/YOLOX/releases/download/0.1.1rc0/yolox_tiny.onnx", print: "427cc366d34e27ff7a03e2899b5e3671425c262ea2291f88bb942bc1cc70b0f7", megabytes: 20, side: 416 };

/// What cameras can look for: the number that the model uses, the name for programs, one and many of them.
pub const KINDS: [(usize, &str, &str, &str); 14] = [
    (0, "person", "Person", "People"), (1, "bicycle", "Bicycle", "Bicycles"), (2, "car", "Car", "Cars"), (3, "motorcycle", "Motorcycle", "Motorcycles"), (5, "bus", "Bus", "Buses"), (7, "truck", "Truck", "Trucks"),
    (8, "boat", "Boat", "Boats"), (16, "dog", "Dog", "Dogs"), (15, "cat", "Cat", "Cats"), (14, "bird", "Bird", "Birds"), (17, "horse", "Horse", "Horses"), (18, "sheep", "Sheep", "Sheep"), (19, "cow", "Cow", "Cows"), (21, "bear", "Bear", "Bears"),
];
/// How many kinds the model knows.
const ALL: usize = 80;

/// Opening takes a moment, so it is done once.
pub fn open(file: &Path, side: usize) -> Result<Eyes, String> {
    let model = Model::load_file(file).map_err(|e| format!("The file {} can't be used: {e}", file.display()))?;
    // All cameras share these threads, so the rest of the computer stays free for other work.
    let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 8).clamp(1, 4));
    let pool = Arc::new(ThreadPool::with_num_threads(threads));
    Ok(Arc::new(move |picture: &RgbImage, least: f32| look(&model, &pool, side, picture, least).unwrap_or_else(|e| { eprintln!("cameras: {e}"); vec![] })))
}

fn look(model: &Model, pool: &Arc<ThreadPool>, n: usize, picture: &RgbImage, least: f32) -> Result<Vec<Seen>, String> {
    let (w, h) = (picture.width() as f32, picture.height() as f32);
    let scale = (n as f32 / w).min(n as f32 / h);
    let small = image::imageops::resize(picture, ((w * scale) as u32).max(1), ((h * scale) as u32).max(1), image::imageops::FilterType::Triangle);
    // The model was trained with gray edges, and with blue before green and red.
    let mut data = vec![114.0f32; 3 * n * n];
    for (x, y, p) in small.enumerate_pixels() { for c in 0..3 { data[c * n * n + y as usize * n + x as usize] = f32::from(p[2 - c]); } }
    let input = NdTensor::from_data([1, 3, n, n], data);
    let out: NdTensor<f32, 3> = model.run_one(input.view().into(), Some(RunOptions::default().with_thread_pool(Some(pool.clone())))).map_err(|e| e.to_string())?.try_into().map_err(|_| "the model gave an answer of another kind")?;
    if out.shape() != [1, [8, 16, 32].iter().map(|s| (n / s).pow(2)).sum(), ALL + 5] { return Err("the model gave an answer of another size".into()) }
    let mut found = vec![];
    let mut row = 0;
    for step in [8, 16, 32] { for gy in 0..n / step { for gx in 0..n / step {
        let o = |i: usize| out[[0, row, i]];
        let (kind, best) = (0..ALL).map(|k| (k, o(5 + k))).fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a });
        let sure = o(4) * best;
        if sure >= least && KINDS.iter().any(|k| k.0 == kind) {
            let s = step as f32;
            let (x, y, bw, bh) = ((o(0) + gx as f32) * s, (o(1) + gy as f32) * s, o(2).exp() * s, o(3).exp() * s);
            let part = |v: f32, of: f32| (v / scale / of).clamp(0.0, 1.0);
            found.push(Seen { kind, sure, at: [part(x - bw / 2.0, w), part(y - bh / 2.0, h), part(x + bw / 2.0, w), part(y + bh / 2.0, h)], moves: false });
        }
        row += 1;
    } } }
    Ok(best_of(found))
}

/// The model says everything several times. The surest one of each is kept. A car that could also be a truck is one thing.
fn best_of(mut found: Vec<Seen>) -> Vec<Seen> {
    found.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut kept: Vec<Seen> = vec![];
    for f in found { if kept.iter().all(|k| overlap(&k.at, &f.at) < if k.kind == f.kind { 0.45 } else if super::follow::alike(k.kind, f.kind) { 0.6 } else { 1.1 }) { kept.push(f); } }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(kind: usize, sure: f32, x: f32) -> Seen { Seen { kind, sure, at: [x, 0.2, x + 0.2, 0.6], moves: false } }

    #[test]
    fn the_surest_of_the_same_is_kept() { assert_eq!(best_of(vec![seen(0, 0.5, 0.1), seen(0, 0.9, 0.11)]), [seen(0, 0.9, 0.11)]); }

    #[test]
    fn a_car_isnt_a_truck_as_well() { assert_eq!(best_of(vec![seen(2, 0.6, 0.1), seen(7, 0.5, 0.1)]), [seen(2, 0.6, 0.1)]); }

    #[test]
    fn a_person_on_a_bicycle_is_two_things() { assert_eq!(best_of(vec![seen(0, 0.6, 0.1), seen(1, 0.5, 0.1)]).len(), 2); }

    #[test]
    fn two_people_are_kept() { assert_eq!(best_of(vec![seen(0, 0.6, 0.1), seen(0, 0.5, 0.6)]).len(), 2); }

    #[test]
    fn a_broken_file_says_so() {
        let file = std::env::temp_dir().join(format!("broken-model-{}.onnx", std::process::id()));
        std::fs::write(&file, "no model").unwrap();
        let answer = open(&file, 416);
        std::fs::remove_file(&file).unwrap();
        assert!(answer.is_err_and(|e| e.contains("can't be used")));
    }
}

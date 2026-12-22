//! Open-weight face detection for the native face-crop filter.
//!
//! YuNet (MIT, OpenCV Zoo) runs through tract in a worker thread. The
//! compositor sends a small BGRA frame at most a few times a second and
//! reads the latest normalized face box without blocking on inference.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::Instant;

use parking_lot::Mutex;
use serde_json::json;
use tract_onnx::prelude::*;

use crate::data::DataStore;

const MODEL: &[u8] = include_bytes!("../models/yunet/face_detection_yunet_2026may.onnx");

/// Width of the model input capture.
pub const INPUT_WIDTH: usize = 640;
/// Height of the model input capture.
pub const INPUT_HEIGHT: usize = 384;
const STRIDES: [usize; 3] = [8, 16, 32];
const NMS_IOU: f32 = 0.3;

/// A face rectangle in normalized source coordinates (0 to 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaceBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl FaceBox {
    pub fn area(&self) -> f32 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.width * 0.5, self.y + self.height * 0.5)
    }
}

fn intersection(a: &FaceBox, b: &FaceBox) -> f32 {
    let x1 = a.x.max(b.x);
    let y1 = a.y.max(b.y);
    let x2 = (a.x + a.width).min(b.x + b.width);
    let y2 = (a.y + a.height).min(b.y + b.height);
    (x2 - x1).max(0.0) * (y2 - y1).max(0.0)
}

fn iou(a: &FaceBox, b: &FaceBox) -> f32 {
    let inter = intersection(a, b);
    let union = a.area() + b.area() - inter;
    if union <= 0.0 { 0.0 } else { inter / union }
}

/// Latest face observation from the tracker.
#[derive(Clone, Copy, Debug, Default)]
pub struct FaceState {
    pub bbox: Option<FaceBox>,
    pub score: f32,
    pub last_seen: Option<Instant>,
}

/// A worker that detects faces in BGRA frames.
pub struct FaceTracker {
    jobs: Option<SyncSender<Vec<u8>>>,
    state: Arc<Mutex<FaceState>>,
}

impl FaceTracker {
    /// Spawn a worker for `source`, optionally publishing face keys to `data`.
    pub fn spawn(source: String, data: Option<Arc<DataStore>>, threshold: f32) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let state = Arc::new(Mutex::new(FaceState::default()));
        let worker_state = state.clone();
        thread::Builder::new()
            .name(format!("face-tracker:{source}"))
            .spawn(move || {
                let mut model = load_model().ok();
                while let Ok(mut bgra) = rx.recv() {
                    // Latest frame wins: discard frames queued during inference.
                    while let Ok(newer) = rx.try_recv() {
                        bgra = newer;
                    }
                    let Some(loaded) = model.as_mut() else {
                        continue;
                    };
                    let Some((bbox, score)) = detect(loaded, &bgra, threshold) else {
                        publish(&source, &data, None, 0.0);
                        continue;
                    };
                    {
                        let mut latest = worker_state.lock();
                        latest.bbox = Some(bbox);
                        latest.score = score;
                        latest.last_seen = Some(Instant::now());
                    }
                    publish(&source, &data, Some(bbox), score);
                }
            })
            .ok();
        Self {
            jobs: Some(tx),
            state,
        }
    }

    /// Return the latest tracker state.
    pub fn state(&self) -> FaceState {
        *self.state.lock()
    }

    /// Send one BGRA frame at [`INPUT_WIDTH`] × [`INPUT_HEIGHT`] to the worker.
    pub fn submit(&self, bgra: Vec<u8>) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send(bgra).is_ok())
    }
}

fn publish(source: &str, data: &Option<Arc<DataStore>>, bbox: Option<FaceBox>, score: f32) {
    let Some(data) = data else {
        return;
    };
    let prefix = format!("stage.face.{source}");
    let mut values = BTreeMap::new();
    values.insert(format!("{prefix}.found"), json!(bbox.is_some()));
    values.insert(format!("{prefix}.score"), json!(score));
    if let Some(bbox) = bbox {
        values.insert(format!("{prefix}.x"), json!(bbox.x));
        values.insert(format!("{prefix}.y"), json!(bbox.y));
        values.insert(format!("{prefix}.w"), json!(bbox.width));
        values.insert(format!("{prefix}.h"), json!(bbox.height));
    }
    let _ = data.set(values, None);
}

fn load_model() -> TractResult<impl Runnable + Send + Sync> {
    let mut reader = Cursor::new(MODEL);
    tract_onnx::onnx()
        .model_for_read(&mut reader)?
        .with_input_fact(0, f32::fact([1, 3, INPUT_HEIGHT, INPUT_WIDTH]).into())?
        .into_optimized()?
        .into_runnable()
}

fn detect(
    model: &mut (impl Runnable + Send + Sync),
    bgra: &[u8],
    threshold: f32,
) -> Option<(FaceBox, f32)> {
    if bgra.len() < INPUT_WIDTH * INPUT_HEIGHT * 4 {
        return None;
    }
    // YuNet takes BGR planar f32 in 0..255. A BGRA capture already has the
    // channels in B, G, R order.
    let mut planar = vec![0.0f32; 3 * INPUT_WIDTH * INPUT_HEIGHT];
    let plane = INPUT_WIDTH * INPUT_HEIGHT;
    for (index, pixel) in bgra.chunks_exact(4).take(plane).enumerate() {
        planar[index] = f32::from(pixel[0]);
        planar[plane + index] = f32::from(pixel[1]);
        planar[2 * plane + index] = f32::from(pixel[2]);
    }
    let input = Tensor::from_shape(&[1, 3, INPUT_HEIGHT, INPUT_WIDTH], &planar).ok()?;
    let outputs = model.run(tvec!(input.into())).ok()?;
    if outputs.len() < 12 {
        return None;
    }
    let floats = |index: usize| -> Option<Vec<f32>> {
        outputs[index]
            .to_plain_array_view::<f32>()
            .ok()?
            .as_slice()
            .map(|slice| slice.to_vec())
    };
    let cls = [floats(0)?, floats(1)?, floats(2)?];
    let obj = [floats(3)?, floats(4)?, floats(5)?];
    let bbox = [floats(6)?, floats(7)?, floats(8)?];
    let mut candidates: Vec<(FaceBox, f32)> = Vec::new();
    for (level, stride) in STRIDES.into_iter().enumerate() {
        let cols = INPUT_WIDTH / stride;
        let rows = INPUT_HEIGHT / stride;
        for row in 0..rows {
            for col in 0..cols {
                let index = row * cols + col;
                if index >= cls[level].len()
                    || index >= obj[level].len()
                    || index * 4 + 3 >= bbox[level].len()
                {
                    continue;
                }
                let class_score = cls[level][index].clamp(0.0, 1.0);
                let object_score = obj[level][index].clamp(0.0, 1.0);
                let score = (class_score * object_score).sqrt();
                if score < threshold {
                    continue;
                }
                let cx = (col as f32 + bbox[level][index * 4]) * stride as f32;
                let cy = (row as f32 + bbox[level][index * 4 + 1]) * stride as f32;
                let width = bbox[level][index * 4 + 2].exp() * stride as f32;
                let height = bbox[level][index * 4 + 3].exp() * stride as f32;
                let x = (cx - width * 0.5) / INPUT_WIDTH as f32;
                let y = (cy - height * 0.5) / INPUT_HEIGHT as f32;
                let boxed = FaceBox {
                    x: x.clamp(0.0, 1.0),
                    y: y.clamp(0.0, 1.0),
                    width: (width / INPUT_WIDTH as f32).clamp(0.0, 1.0),
                    height: (height / INPUT_HEIGHT as f32).clamp(0.0, 1.0),
                };
                if boxed.width > 0.0 && boxed.height > 0.0 {
                    candidates.push((boxed, score));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut kept: Vec<(FaceBox, f32)> = Vec::new();
    for candidate in candidates {
        if kept
            .iter()
            .all(|(boxed, _)| iou(boxed, &candidate.0) < NMS_IOU)
        {
            kept.push(candidate);
            if kept.len() >= 8 {
                break;
            }
        }
    }
    // Choose the largest face among the strong detections. For one speaker
    // this is the primary face; a small background face does not steal the crop.
    kept.into_iter().max_by(|a, b| {
        (a.0.area() * a.1)
            .partial_cmp(&(b.0.area() * b.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_the_face_in_the_avatar() {
        let image = image::load_from_memory(include_bytes!("../../../samples/avatar.jpeg"))
            .expect("avatar JPEG")
            .to_rgba8();
        let (width, height) = image.dimensions();
        let mut bgra = vec![0u8; INPUT_WIDTH * INPUT_HEIGHT * 4];
        for y in 0..INPUT_HEIGHT {
            for x in 0..INPUT_WIDTH {
                let sx = x * width as usize / INPUT_WIDTH;
                let sy = y * height as usize / INPUT_HEIGHT;
                let pixel = image.get_pixel(sx as u32, sy as u32);
                let at = (y * INPUT_WIDTH + x) * 4;
                bgra[at] = pixel[2];
                bgra[at + 1] = pixel[1];
                bgra[at + 2] = pixel[0];
                bgra[at + 3] = pixel[3];
            }
        }
        let mut model = load_model().expect("YuNet loads in tract");
        let (face, score) = detect(&mut model, &bgra, 0.6).expect("face detected");
        assert!(score > 0.7, "score {score}");
        assert!(face.width > 0.15 && face.height > 0.25, "box {face:?}");
        let (cx, cy) = face.center();
        assert!((0.35..=0.65).contains(&cx), "center x {cx}");
        assert!((0.3..=0.75).contains(&cy), "center y {cy}");
    }
}

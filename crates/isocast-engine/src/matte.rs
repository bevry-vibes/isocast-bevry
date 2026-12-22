//! Open-weight human matting for the native matte filter.
//!
//! PP-HumanSeg (Apache-2.0, OpenCV Zoo) runs through tract in a worker
//! thread. The compositor sends small frames at a reduced rate and uploads
//! the newest soft alpha mask to a GPU texture.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread;

use parking_lot::Mutex;
use tract_onnx::prelude::*;

const MODEL: &[u8] =
    include_bytes!("../models/pphumanseg/human_segmentation_pphumanseg_2023mar.onnx");

/// Square side of the model input and output mask.
pub const MASK_SIZE: usize = 192;

/// Latest soft alpha mask from the worker.
pub struct MatteMask {
    pub alpha: Vec<u8>,
    pub generation: u64,
}

/// A worker that turns BGRA[192 × 192] frames into person alpha masks.
pub struct MatteTracker {
    jobs: Option<SyncSender<Vec<u8>>>,
    state: Arc<Mutex<MatteMask>>,
}

impl MatteTracker {
    pub fn spawn(temporal: f32) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let state = Arc::new(Mutex::new(MatteMask {
            alpha: vec![255; MASK_SIZE * MASK_SIZE],
            generation: 0,
        }));
        let worker_state = state.clone();
        thread::Builder::new()
            .name("matte-tracker".into())
            .spawn(move || {
                let mut model = load_model().ok();
                let mut previous: Option<Vec<f32>> = None;
                while let Ok(mut bgra) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        bgra = newer;
                    }
                    let Some(loaded) = model.as_mut() else {
                        continue;
                    };
                    let Some(probabilities) = infer(loaded, &bgra) else {
                        continue;
                    };
                    let current: Vec<f32> = match previous.as_mut() {
                        Some(old) => {
                            for (slot, value) in old.iter_mut().zip(&probabilities) {
                                *slot += (*value - *slot) * temporal;
                            }
                            old.clone()
                        }
                        None => {
                            previous = Some(probabilities.clone());
                            probabilities
                        }
                    };
                    let alpha: Vec<u8> = current
                        .iter()
                        .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8)
                        .collect();
                    let mut latest = worker_state.lock();
                    latest.alpha = alpha;
                    latest.generation = latest.generation.wrapping_add(1);
                }
            })
            .ok();
        Self {
            jobs: Some(tx),
            state,
        }
    }

    /// Copy the newest mask when its generation is newer than `seen`.
    pub fn latest(&self, seen: u64) -> Option<(Vec<u8>, u64)> {
        let state = self.state.lock();
        (state.generation != seen).then(|| (state.alpha.clone(), state.generation))
    }

    /// Send one 192 × 192 BGRA frame to the worker when it is idle.
    pub fn submit(&self, bgra: Vec<u8>) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send(bgra).is_ok())
    }
}

fn load_model() -> TractResult<impl Runnable + Send + Sync> {
    let mut reader = Cursor::new(MODEL);
    tract_onnx::onnx()
        .model_for_read(&mut reader)?
        .with_input_fact(0, f32::fact([1, 3, MASK_SIZE, MASK_SIZE]).into())?
        .into_optimized()?
        .into_runnable()
}

fn infer(model: &mut (impl Runnable + Send + Sync), bgra: &[u8]) -> Option<Vec<f32>> {
    if bgra.len() < MASK_SIZE * MASK_SIZE * 4 {
        return None;
    }
    // PPHumanSeg expects RGB in [-1, 1]: (value / 127.5) - 1.
    let plane = MASK_SIZE * MASK_SIZE;
    let mut planar = vec![0.0f32; 3 * plane];
    for (index, pixel) in bgra.chunks_exact(4).take(plane).enumerate() {
        planar[index] = f32::from(pixel[2]) / 127.5 - 1.0;
        planar[plane + index] = f32::from(pixel[1]) / 127.5 - 1.0;
        planar[2 * plane + index] = f32::from(pixel[0]) / 127.5 - 1.0;
    }
    let input = Tensor::from_shape(&[1, 3, MASK_SIZE, MASK_SIZE], &planar).ok()?;
    let outputs = model.run(tvec!(input.into())).ok()?;
    let view = outputs.first()?.to_plain_array_view::<f32>().ok()?;
    let slice = view.as_slice()?;
    if slice.len() < 2 * plane {
        return None;
    }
    // Channel 1 is the person probability (channel 0 is background).
    Some(
        slice[plane..2 * plane]
            .iter()
            .map(|p| p.clamp(0.0, 1.0))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_matte_keeps_the_person_and_drops_the_corner() {
        let image = image::load_from_memory(include_bytes!("../../../samples/avatar.jpeg"))
            .expect("avatar JPEG")
            .to_rgba8();
        let (width, height) = image.dimensions();
        let mut bgra = vec![0u8; MASK_SIZE * MASK_SIZE * 4];
        for y in 0..MASK_SIZE {
            for x in 0..MASK_SIZE {
                let sx = x * width as usize / MASK_SIZE;
                let sy = y * height as usize / MASK_SIZE;
                let pixel = image.get_pixel(sx as u32, sy as u32);
                let at = (y * MASK_SIZE + x) * 4;
                bgra[at] = pixel[2];
                bgra[at + 1] = pixel[1];
                bgra[at + 2] = pixel[0];
                bgra[at + 3] = pixel[3];
            }
        }
        let mut model = load_model().expect("PPHumanSeg loads in tract");
        let alpha = infer(&mut model, &bgra).expect("mask");
        let center = alpha[(MASK_SIZE / 2) * MASK_SIZE + MASK_SIZE / 2];
        let corner = alpha[0];
        println!("center {center} corner {corner}");
        assert!(center > 0.8, "center alpha {center}");
        assert!(corner < 0.2, "corner alpha {corner}");
    }
}

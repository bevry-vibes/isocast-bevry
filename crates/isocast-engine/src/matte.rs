//! Human matting for the native matte filter.
//!
//! The default backend is MODNet (Apache-2.0) through the in-process tract
//! ONNX runtime (pure Rust, no Python helper). PP-HumanSeg (Apache-2.0,
//! OpenCV Zoo) through tract remains available as an alternative backend. The
//! compositor sends small frames and uploads the newest soft alpha mask to
//! a GPU texture.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::thread;

use crate::record::Lock as Mutex;
use isocast_protocol::BackgroundRemovalBackend;
use tract_onnx::prelude::*;

const MODEL: &[u8] =
    include_bytes!("../models/pphumanseg/human_segmentation_pphumanseg_2023mar.onnx");
const MODNET_MODEL: &[u8] = include_bytes!("../models/modnet/modnet_photographic.onnx");

/// Square side of the output mask texture.
pub const MASK_SIZE: usize = 192;
/// MODNet input width (multiple of 32) holding 16:9 content.
pub const MODNET_WIDTH: usize = 320;
/// MODNet input height (multiple of 32).
pub const MODNET_HEIGHT: usize = 192;
/// Top of the 16:9 content inside the letterboxed 320x192 capture.
pub const MODNET_CONTENT_Y: usize = 6;
/// Height of the 16:9 content inside the letterboxed 320x192 capture.
pub const MODNET_CONTENT_H: usize = 180;

/// Latest soft alpha mask from the worker.
pub struct MatteMask {
    pub alpha: Vec<u8>,
    pub generation: u64,
}

enum Worker {
    Tract(Box<dyn Runnable>),
    ModNet(ModNetWorker),
}

struct ModNetWorker {
    tract: Option<Box<dyn Runnable>>,
}

impl ModNetWorker {
    fn new() -> Self {
        Self { tract: None }
    }

    fn infer(&mut self, bgra: &[u8]) -> Option<Vec<f32>> {
        if self.tract.is_none() {
            self.tract = load_modnet()
                .ok()
                .map(|model| Box::new(model) as Box<dyn Runnable>);
        }
        infer_modnet(self.tract.as_deref_mut()?, bgra)
    }
}

impl Worker {
    fn infer(&mut self, bgra: &[u8], capture: (usize, usize)) -> Option<Vec<f32>> {
        match self {
            Self::Tract(model) => infer(model.as_mut(), bgra),
            Self::ModNet(worker) => {
                debug_assert_eq!(capture, (MODNET_WIDTH, MODNET_HEIGHT));
                worker.infer(bgra)
            }
        }
    }
}

/// A worker that turns small BGRA frames into 192 × 192 person alpha masks.
pub struct MatteTracker {
    jobs: Option<SyncSender<(u64, Vec<u8>)>>,
    state: Arc<Mutex<MatteMask>>,
    capture: (usize, usize),
    backend: BackgroundRemovalBackend,
    /// Results older than this generation belong to a cut and are ignored.
    fresh_from: Arc<AtomicU64>,
}

impl MatteTracker {
    /// Start a worker for the requested open-weight matte backend.
    pub fn spawn(temporal: f32, effective: BackgroundRemovalBackend) -> Self {
        let capture = match effective {
            BackgroundRemovalBackend::ModNet => (MODNET_WIDTH, MODNET_HEIGHT),
            BackgroundRemovalBackend::PpHumanSeg => (MASK_SIZE, MASK_SIZE),
        };
        let (tx, rx) = mpsc::sync_channel::<(u64, Vec<u8>)>(1);
        let state = Arc::new(Mutex::new(MatteMask {
            alpha: vec![255; MASK_SIZE * MASK_SIZE],
            generation: 0,
        }));
        let fresh_from = Arc::new(AtomicU64::new(1));
        let worker_state = state.clone();
        let worker_fresh = fresh_from.clone();
        thread::Builder::new()
            .name("matte-tracker".into())
            .spawn(move || {
                let mut worker = match effective {
                    BackgroundRemovalBackend::ModNet => Some(Worker::ModNet(ModNetWorker::new())),
                    BackgroundRemovalBackend::PpHumanSeg => load_model()
                        .ok()
                        .map(|model| Worker::Tract(Box::new(model))),
                };
                let mut previous: Option<Vec<f32>> = None;
                while let Ok((mut generation, mut bgra)) = rx.recv() {
                    while let Ok((newer_generation, newer)) = rx.try_recv() {
                        generation = newer_generation;
                        bgra = newer;
                    }
                    if generation < worker_fresh.load(Ordering::SeqCst) {
                        previous = None;
                        continue;
                    }
                    let Some(active) = worker.as_mut() else {
                        continue;
                    };
                    let Some(probabilities) = active.infer(&bgra, capture) else {
                        continue;
                    };
                    if generation < worker_fresh.load(Ordering::SeqCst) {
                        previous = None;
                        continue;
                    }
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
                    latest.generation = generation;
                }
            })
            .ok();
        Self {
            jobs: Some(tx),
            state,
            capture,
            backend: effective,
            fresh_from,
        }
    }

    /// Capture dimensions the compositor should render for this worker.
    pub fn capture_size(&self) -> (usize, usize) {
        self.capture
    }

    /// Whether the capture is aspect-fit letterboxed (MODNet) or stretched.
    pub fn letterboxed(&self) -> bool {
        self.backend == BackgroundRemovalBackend::ModNet
    }

    /// Forget results from before a cut; the next capture generation is next_seq.
    pub fn reset(&self, next_seq: u64) {
        self.fresh_from.store(next_seq.max(1), Ordering::SeqCst);
        let mut state = self.state.lock();
        state.alpha.fill(0);
        state.generation = 0;
    }

    /// Copy the newest mask when its generation is newer than `seen`.
    pub fn latest(&self, seen: u64) -> Option<(Vec<u8>, u64)> {
        let fresh = self.fresh_from.load(Ordering::SeqCst);
        let state = self.state.lock();
        (state.generation >= fresh && state.generation != seen)
            .then(|| (state.alpha.clone(), state.generation))
    }

    /// Send one captured frame, tagged with its sequence number, when the worker is idle.
    pub fn submit(&self, generation: u64, bgra: Vec<u8>) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send((generation, bgra)).is_ok())
    }
}

fn load_model() -> TractResult<impl Runnable> {
    let mut reader = Cursor::new(MODEL);
    tract_onnx::onnx()
        .model_for_read(&mut reader)?
        .with_input_fact(0, f32::fact([1, 3, MASK_SIZE, MASK_SIZE]).into())?
        .into_optimized()?
        .into_runnable()
}

fn load_modnet() -> TractResult<impl Runnable> {
    let mut reader = Cursor::new(MODNET_MODEL);
    tract_onnx::onnx()
        .model_for_read(&mut reader)?
        .with_input_fact(0, f32::fact([1, 3, MODNET_HEIGHT, MODNET_WIDTH]).into())?
        .into_optimized()?
        .into_runnable()
}

fn infer_modnet(model: &mut (impl Runnable + ?Sized), bgra: &[u8]) -> Option<Vec<f32>> {
    let plane = MODNET_WIDTH * MODNET_HEIGHT;
    if bgra.len() < plane * 4 {
        return None;
    }
    // MODNet expects RGB in [-1, 1]; capture is 320x192 with 16:9 content centered.
    let mut planar = vec![0.0f32; 3 * plane];
    for (index, pixel) in bgra.as_chunks::<4>().0.iter().take(plane).enumerate() {
        planar[index] = f32::from(pixel[2]) / 127.5 - 1.0;
        planar[plane + index] = f32::from(pixel[1]) / 127.5 - 1.0;
        planar[2 * plane + index] = f32::from(pixel[0]) / 127.5 - 1.0;
    }
    let input = Tensor::from_shape(&[1, 3, MODNET_HEIGHT, MODNET_WIDTH], &planar).ok()?;
    let outputs = model.run(tvec!(input.into())).ok()?;
    let view = outputs.first()?.to_plain_array_view::<f32>().ok()?;
    let alpha = view.as_slice()?;
    if alpha.len() < plane {
        return None;
    }
    // Bilinear resample the 16:9 content rows of the 320x192 matte to 192x192.
    let scale_x = MODNET_WIDTH as f32 / MASK_SIZE as f32;
    let scale_y = MODNET_HEIGHT as f32 / MASK_SIZE as f32;
    let mut mask = Vec::with_capacity(MASK_SIZE * MASK_SIZE);
    for y in 0..MASK_SIZE {
        let sy = ((y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (MODNET_HEIGHT - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(MODNET_HEIGHT - 1);
        let fy = sy - y0 as f32;
        for x in 0..MASK_SIZE {
            let sx = ((x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (MODNET_WIDTH - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(MODNET_WIDTH - 1);
            let fx = sx - x0 as f32;
            let top =
                alpha[y0 * MODNET_WIDTH + x0] * (1.0 - fx) + alpha[y0 * MODNET_WIDTH + x1] * fx;
            let bottom =
                alpha[y1 * MODNET_WIDTH + x0] * (1.0 - fx) + alpha[y1 * MODNET_WIDTH + x1] * fx;
            mask.push((top * (1.0 - fy) + bottom * fy).clamp(0.0, 1.0));
        }
    }
    Some(mask)
}

fn infer(model: &mut (impl Runnable + ?Sized), bgra: &[u8]) -> Option<Vec<f32>> {
    if bgra.len() < MASK_SIZE * MASK_SIZE * 4 {
        return None;
    }
    // PPHumanSeg expects RGB in [-1, 1]: (value / 127.5) - 1.
    let plane = MASK_SIZE * MASK_SIZE;
    let mut planar = vec![0.0f32; 3 * plane];
    for (index, pixel) in bgra.as_chunks::<4>().0.iter().take(plane).enumerate() {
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

    fn avatar_bgra(width: usize, height: usize) -> Vec<u8> {
        let image = image::load_from_memory(include_bytes!("../../../samples/avatar.jpeg"))
            .expect("avatar JPEG")
            .to_rgba8();
        let (source_width, source_height) = image.dimensions();
        let mut bgra = vec![0u8; width * height * 4];
        for y in 0..height {
            for x in 0..width {
                let sx = x * source_width as usize / width;
                let sy = y * source_height as usize / height;
                let pixel = image.get_pixel(sx as u32, sy as u32);
                let at = (y * width + x) * 4;
                bgra[at] = pixel[2];
                bgra[at + 1] = pixel[1];
                bgra[at + 2] = pixel[0];
                bgra[at + 3] = pixel[3];
            }
        }
        bgra
    }

    #[test]
    fn avatar_matte_keeps_the_person_and_drops_the_corner() {
        let bgra = avatar_bgra(MASK_SIZE, MASK_SIZE);
        let mut model = load_model().expect("PPHumanSeg loads in tract");
        let alpha = infer(&mut model, &bgra).expect("mask");
        let center = alpha[(MASK_SIZE / 2) * MASK_SIZE + MASK_SIZE / 2];
        let corner = alpha[0];
        println!("center {center} corner {corner}");
        assert!(center > 0.8, "center alpha {center}");
        assert!(corner < 0.2, "corner alpha {corner}");
    }

    #[test]
    #[ignore]
    fn modnet_segments_the_avatar() {
        let bgra = avatar_bgra(MODNET_WIDTH, MODNET_HEIGHT);
        let mut model = load_modnet().expect("MODNet loads in tract");
        let mask = infer_modnet(&mut model, &bgra).expect("mask");
        let center = mask[(MASK_SIZE / 2) * MASK_SIZE + MASK_SIZE / 2];
        let corner = mask[0];
        println!("modnet center {center} corner {corner}");
        assert!(center > 0.8, "center alpha {center}");
        assert!(corner < 0.2, "corner alpha {corner}");
    }

    #[test]
    fn reset_ignores_generations_from_before_the_cut() {
        let tracker = MatteTracker {
            jobs: None,
            state: Arc::new(Mutex::new(MatteMask {
                alpha: vec![200; MASK_SIZE * MASK_SIZE],
                generation: 7,
            })),
            capture: (MASK_SIZE, MASK_SIZE),
            backend: BackgroundRemovalBackend::PpHumanSeg,
            fresh_from: Arc::new(AtomicU64::new(1)),
        };
        assert!(tracker.latest(0).is_some());
        tracker.reset(8);
        assert!(tracker.latest(0).is_none());
        {
            let mut state = tracker.state.lock();
            state.alpha.fill(230);
            state.generation = 7;
        }
        assert!(tracker.latest(0).is_none());
        {
            let mut state = tracker.state.lock();
            state.alpha.fill(240);
            state.generation = 8;
        }
        let (alpha, generation) = tracker.latest(0).expect("fresh generation");
        assert_eq!(generation, 8);
        assert!(alpha.iter().all(|value| *value == 240));
    }
}

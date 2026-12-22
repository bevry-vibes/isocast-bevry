//! Human matting for the native matte filter.
//!
//! The default backend is PP-HumanSeg (Apache-2.0, OpenCV Zoo) through
//! tract. An optional macOS backend runs Apple Vision person segmentation
//! in a persistent local Swift worker. The compositor sends small frames
//! at a reduced rate and uploads the newest soft alpha mask to a GPU
//! texture.

use std::io::{Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, SyncSender};
use std::thread;

use isocast_protocol::MatteBackend;
use parking_lot::Mutex;
use tract_onnx::prelude::*;

const MODEL: &[u8] =
    include_bytes!("../models/pphumanseg/human_segmentation_pphumanseg_2023mar.onnx");

/// Square side of the output mask texture.
pub const MASK_SIZE: usize = 192;
/// Vision worker input width in pixels (16:9, preserving face proportions).
pub const VISION_WIDTH: usize = 320;
/// Vision worker input height in pixels.
pub const VISION_HEIGHT: usize = 180;
const VISION_SCRIPT: &str = include_str!("../../../sidecar/apple/vision_matte_service.swift");

/// Latest soft alpha mask from the worker.
pub struct MatteMask {
    pub alpha: Vec<u8>,
    pub generation: u64,
}

enum Worker {
    Tract(Box<dyn Runnable>),
    Vision(VisionService),
}

impl Worker {
    fn infer(&mut self, bgra: &[u8], capture: (usize, usize)) -> Option<Vec<f32>> {
        match self {
            Self::Tract(model) => infer(model.as_mut(), bgra),
            Self::Vision(service) => {
                debug_assert_eq!(capture, (VISION_WIDTH, VISION_HEIGHT));
                service
                    .infer(bgra)
                    .map(|mask| mask.into_iter().map(|v| f32::from(v) / 255.0).collect())
            }
        }
    }
}

struct VisionService {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    script: PathBuf,
}

impl VisionService {
    fn spawn() -> std::io::Result<Self> {
        let script = embedded_script()?;
        Self::with_script(script)
    }

    fn with_script(script: PathBuf) -> std::io::Result<Self> {
        let mut child = Command::new("swift")
            .arg(&script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("Vision worker stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("Vision worker stdout"))?;
        Ok(Self {
            child,
            stdin,
            stdout,
            script,
        })
    }

    fn restart(&mut self) -> std::io::Result<()> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        *self = Self::with_script(self.script.clone())?;
        Ok(())
    }

    fn infer(&mut self, bgra: &[u8]) -> Option<Vec<u8>> {
        let needed = VISION_WIDTH * VISION_HEIGHT * 4;
        if bgra.len() < needed {
            return None;
        }
        for attempt in 0..2 {
            let result = (|| -> std::io::Result<Vec<u8>> {
                self.stdin.write_all(&bgra[..needed])?;
                self.stdin.flush()?;
                let mut mask = vec![0u8; MASK_SIZE * MASK_SIZE];
                self.stdout.read_exact(&mut mask)?;
                Ok(mask)
            })();
            match result {
                Ok(mask) => return Some(mask),
                Err(err) if attempt == 0 => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: Vision matte worker failed ({err}); restarting"
                    );
                    if let Err(restart) = self.restart() {
                        isocast_diagnostics::diagnostic!(
                            "warn";
                            "isocastd: could not restart Vision matte worker: {restart}"
                        );
                        return None;
                    }
                }
                Err(err) => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: Vision matte worker failed again: {err}"
                    );
                    return None;
                }
            }
        }
        None
    }
}

impl Drop for VisionService {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn embedded_script() -> std::io::Result<PathBuf> {
    let hash = VISION_SCRIPT.bytes().fold(2166136261u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(16777619)
    });
    let path = std::env::temp_dir().join(format!("isocast-vision-matte-{hash:08x}.swift"));
    let current = std::fs::read_to_string(&path).ok();
    if current.as_deref() != Some(VISION_SCRIPT) {
        std::fs::write(&path, VISION_SCRIPT)?;
    }
    Ok(path)
}

/// A worker that turns small BGRA frames into 192 × 192 person alpha masks.
pub struct MatteTracker {
    jobs: Option<SyncSender<Vec<u8>>>,
    state: Arc<Mutex<MatteMask>>,
    capture: (usize, usize),
}

impl MatteTracker {
    /// Start a worker. If the Vision backend is requested but its helper
    /// cannot start, this falls back to PP-HumanSeg with its 192 × 192 input.
    pub fn spawn(temporal: f32, backend: MatteBackend) -> Self {
        let (mut vision, mut effective) = (None, backend);
        if backend == MatteBackend::Vision {
            match VisionService::spawn() {
                Ok(service) => vision = Some(service),
                Err(err) => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: Apple Vision matte helper unavailable ({err}); using PPHumanSeg"
                    );
                    effective = MatteBackend::PpHumanSeg;
                }
            }
        }
        let capture = match effective {
            MatteBackend::Vision => (VISION_WIDTH, VISION_HEIGHT),
            MatteBackend::PpHumanSeg => (MASK_SIZE, MASK_SIZE),
        };
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let state = Arc::new(Mutex::new(MatteMask {
            alpha: vec![255; MASK_SIZE * MASK_SIZE],
            generation: 0,
        }));
        let worker_state = state.clone();
        thread::Builder::new()
            .name("matte-tracker".into())
            .spawn(move || {
                let mut worker = match effective {
                    MatteBackend::Vision => vision.map(Worker::Vision),
                    MatteBackend::PpHumanSeg => load_model()
                        .ok()
                        .map(|model| Worker::Tract(Box::new(model))),
                };
                let mut previous: Option<Vec<f32>> = None;
                while let Ok(mut bgra) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        bgra = newer;
                    }
                    let Some(active) = worker.as_mut() else {
                        continue;
                    };
                    let Some(probabilities) = active.infer(&bgra, capture) else {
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
            capture,
        }
    }

    /// Capture dimensions the compositor should render for this worker.
    pub fn capture_size(&self) -> (usize, usize) {
        self.capture
    }

    /// Copy the newest mask when its generation is newer than `seen`.
    pub fn latest(&self, seen: u64) -> Option<(Vec<u8>, u64)> {
        let state = self.state.lock();
        (state.generation != seen).then(|| (state.alpha.clone(), state.generation))
    }

    /// Send one BGRA frame of the worker's capture size when it is idle.
    pub fn submit(&self, bgra: Vec<u8>) -> bool {
        self.jobs
            .as_ref()
            .is_some_and(|jobs| jobs.try_send(bgra).is_ok())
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

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn vision_service_segments_the_avatar() {
        let mut service = VisionService::spawn().expect("Vision helper starts");
        let bgra = avatar_bgra(VISION_WIDTH, VISION_HEIGHT);
        let mask = service.infer(&bgra).expect("Vision mask");
        let center = mask[(MASK_SIZE / 2) * MASK_SIZE + MASK_SIZE / 2];
        let corner = mask[0];
        println!("vision center {center} corner {corner}");
        assert!(center > 200, "center alpha {center}");
        assert!(corner < 52, "corner alpha {corner}");
    }
}

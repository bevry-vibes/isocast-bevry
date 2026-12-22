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
const MODNET_MODEL: &[u8] = include_bytes!("../models/modnet/modnet_photographic.onnx");

/// Square side of the output mask texture.
pub const MASK_SIZE: usize = 192;
/// MODNet input width (multiple of 32) holding 16:9 content.
pub const MODNET_WIDTH: usize = 224;
/// MODNet input height (multiple of 32).
pub const MODNET_HEIGHT: usize = 128;
/// Top of the 16:9 content inside the letterboxed 224x128 capture.
pub const MODNET_CONTENT_Y: usize = 1;
/// Height of the 16:9 content inside the letterboxed 224x128 capture.
pub const MODNET_CONTENT_H: usize = 126;
/// Vision worker input width in pixels (16:9, preserving face proportions).
pub const VISION_WIDTH: usize = 320;
/// Vision worker input height in pixels.
pub const VISION_HEIGHT: usize = 180;
const VISION_SCRIPT: &str = include_str!("../../../sidecar/apple/vision_matte_service.swift");
const MODNET_SCRIPT: &str = include_str!("../../../sidecar/apple/modnet_onnx_service.py");

/// Latest soft alpha mask from the worker.
pub struct MatteMask {
    pub alpha: Vec<u8>,
    pub generation: u64,
}

enum Worker {
    Tract(Box<dyn Runnable>),
    ModNet(ModNetWorker),
    Vision(VisionService),
}

struct ModNetWorker {
    python: Option<ModnetPyService>,
    tract: Option<Box<dyn Runnable>>,
}

impl ModNetWorker {
    fn new() -> Self {
        match ModnetPyService::spawn() {
            Ok(service) => Self {
                python: Some(service),
                tract: None,
            },
            Err(err) => {
                isocast_diagnostics::diagnostic!(
                    "warn";
                    "isocastd: MODNet ONNX Runtime helper unavailable ({err}); using tract fallback"
                );
                Self {
                    python: None,
                    tract: None,
                }
            }
        }
    }

    fn infer(&mut self, bgra: &[u8]) -> Option<Vec<f32>> {
        if let Some(service) = self.python.as_mut() {
            match service.infer(bgra) {
                Some(mask) => {
                    return Some(mask.into_iter().map(|v| f32::from(v) / 255.0).collect());
                }
                None => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: MODNet ONNX Runtime helper failed; using tract fallback"
                    );
                    self.python = None;
                }
            }
        }
        if self.tract.is_none() {
            self.tract = load_modnet()
                .ok()
                .map(|model| Box::new(model) as Box<dyn Runnable>);
        }
        infer_modnet(self.tract.as_deref_mut()?, bgra)
    }
}

struct ModnetPyService {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    uv: PathBuf,
    script: PathBuf,
    model: PathBuf,
}

impl ModnetPyService {
    fn spawn() -> Result<Self, String> {
        let uv = find_uv().ok_or_else(|| "uv was not found".to_string())?;
        let script = cache_file("isocast-modnet-service", MODNET_SCRIPT.as_bytes())
            .map_err(|err| err.to_string())?;
        let model =
            cache_file("isocast-modnet-model", MODNET_MODEL).map_err(|err| err.to_string())?;
        Self::with_files(uv, script, model)
    }

    fn with_files(uv: PathBuf, script: PathBuf, model: PathBuf) -> Result<Self, String> {
        let mut child = Command::new(&uv)
            .args([
                "run",
                "--quiet",
                "--no-project",
                "--with",
                "onnxruntime",
                "--with",
                "numpy",
                "python",
            ])
            .arg(&script)
            .arg(&model)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| format!("could not start uv: {err}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "MODNet helper stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "MODNet helper stdout".to_string())?;
        Ok(Self {
            child,
            stdin,
            stdout,
            uv,
            script,
            model,
        })
    }

    fn restart(&mut self) -> Result<(), String> {
        let _ = self.child.kill();
        let _ = self.child.wait();
        *self = Self::with_files(self.uv.clone(), self.script.clone(), self.model.clone())?;
        Ok(())
    }

    fn infer(&mut self, bgra: &[u8]) -> Option<Vec<u8>> {
        let needed = MODNET_WIDTH * MODNET_HEIGHT * 4;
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
                        "isocastd: MODNet helper failed ({err}); restarting"
                    );
                    if let Err(restart) = self.restart() {
                        isocast_diagnostics::diagnostic!(
                            "warn";
                            "isocastd: could not restart MODNet helper: {restart}"
                        );
                        return None;
                    }
                }
                Err(err) => {
                    isocast_diagnostics::diagnostic!(
                        "warn";
                        "isocastd: MODNet helper failed again: {err}"
                    );
                    return None;
                }
            }
        }
        None
    }
}

impl Drop for ModnetPyService {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find_uv() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("ISOCAST_UV") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let names = ["uv", "/opt/homebrew/bin/uv", "/usr/local/bin/uv"];
    for name in names {
        if name.contains('/') {
            if PathBuf::from(name).is_file() {
                return Some(PathBuf::from(name));
            }
        } else if Command::new(name)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Some(PathBuf::from(name));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        for suffix in [".local/bin/uv", ".cargo/bin/uv"] {
            let path = PathBuf::from(&home).join(suffix);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn cache_file(prefix: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let hash = bytes.iter().fold(2166136261u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(16777619)
    });
    let extension = if prefix.contains("service") {
        "py"
    } else {
        "onnx"
    };
    let path = std::env::temp_dir().join(format!("{prefix}-{hash:08x}.{extension}"));
    let current_size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    if current_size != bytes.len() as u64 {
        std::fs::write(&path, bytes)?;
    }
    Ok(path)
}

impl Worker {
    fn infer(&mut self, bgra: &[u8], capture: (usize, usize)) -> Option<Vec<f32>> {
        match self {
            Self::Tract(model) => infer(model.as_mut(), bgra),
            Self::ModNet(worker) => {
                debug_assert_eq!(capture, (MODNET_WIDTH, MODNET_HEIGHT));
                worker.infer(bgra)
            }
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
    backend: MatteBackend,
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
            MatteBackend::ModNet => (MODNET_WIDTH, MODNET_HEIGHT),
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
                    MatteBackend::ModNet => Some(Worker::ModNet(ModNetWorker::new())),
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
            backend: effective,
        }
    }

    /// Capture dimensions the compositor should render for this worker.
    pub fn capture_size(&self) -> (usize, usize) {
        self.capture
    }

    /// Whether the capture is aspect-fit letterboxed (MODNet) or stretched.
    pub fn letterboxed(&self) -> bool {
        self.backend == MatteBackend::ModNet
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
    // Bilinear resample the 512x288 matte to the 192x192 mask texture.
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
    use std::time::Instant;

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

    #[test]
    #[ignore]
    fn modnet_python_service_segments_the_avatar() {
        let mut service = ModnetPyService::spawn().expect("MODNet Python helper starts");
        let bgra = avatar_bgra(MODNET_WIDTH, MODNET_HEIGHT);
        let started = Instant::now();
        let mask = service.infer(&bgra).expect("first mask");
        let cold_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = Instant::now();
        let mask = service.infer(&bgra).map(|_| mask).expect("second mask");
        let warm_ms = started.elapsed().as_secs_f64() * 1000.0;
        let center = mask[(MASK_SIZE / 2) * MASK_SIZE + MASK_SIZE / 2];
        let corner = mask[0];
        println!(
            "modnet python center {center} corner {corner} cold {cold_ms:.0}ms warm {warm_ms:.0}ms"
        );
        assert!(center > 200, "center alpha {center}");
        assert!(corner < 52, "corner alpha {corner}");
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
}

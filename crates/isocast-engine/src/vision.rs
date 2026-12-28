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

use crate::record::Lock as Mutex;
use isocast_protocol::FaceModel;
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

/// One normalized YuNet landmark.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FacePoint {
    pub x: f32,
    pub y: f32,
}

/// The five YuNet facial landmarks (right eye, left eye, nose, right mouth
/// corner, left mouth corner) in normalized source coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FaceLandmarks {
    pub right_eye: FacePoint,
    pub left_eye: FacePoint,
    pub nose: FacePoint,
    pub right_mouth: FacePoint,
    pub left_mouth: FacePoint,
}

impl FaceLandmarks {
    /// The head's horizontal center: the midpoint between the eyes. Unlike
    /// the detection box, this stays centered when the speaker turns
    /// sideways, because YuNet's box slides toward the visible side of the
    /// face while the eyes remain on the head. The vertical center follows
    /// the box, which already covers eyes to chin.
    pub fn center(&self, bbox: &FaceBox) -> (f32, f32) {
        let (box_x, box_y) = bbox.center();
        let eye_x = (self.right_eye.x + self.left_eye.x) * 0.5;
        let cx = if eye_x.is_finite() {
            eye_x.clamp(bbox.x, bbox.x + bbox.width)
        } else {
            box_x
        };
        (cx, box_y)
    }

    /// Whole-head center for a crop: the face box center moved back from
    /// the side the speaker is facing, plus a little upward for hair above
    /// the detector box.
    ///
    /// YuNet's face box covers the visible facial features, not the whole
    /// head. In profile it slides toward the nose while the back of the
    /// head, hair and headphones extend the other way, so centering on the
    /// box or the eye midpoint leaves the head clipped on the back side.
    /// The nose offset from the eye midpoint measures the turn; at a
    /// strong angle the whole head is about 28% of the physical face box
    /// height behind the box center. In front view the correction
    /// vanishes so the box center stays centered.
    pub fn head_center(&self, bbox: &FaceBox, aspect: f32) -> (f32, f32) {
        let (box_x, box_y) = bbox.center();
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            16.0 / 9.0
        };
        let eye_x = (self.right_eye.x + self.left_eye.x) * 0.5;
        let sep = (self.left_eye.x - self.right_eye.x).abs();
        let nose = self.nose.x;
        let turn = if eye_x.is_finite() && sep.is_finite() && nose.is_finite() && sep > 1e-4 {
            ((nose - eye_x) / sep).clamp(-1.5, 1.5)
        } else {
            0.0
        };
        // Turned faces move the nose well off the eye midpoint; a front
        // view stays under about 0.16 even with detector jitter.
        let t = ((turn.abs() - 0.16) / 0.74).clamp(0.0, 1.0);
        let strength = t * t * (3.0 - 2.0 * t);
        let shift = turn.signum() * 0.28 * (bbox.height / aspect) * strength;
        let cx = (box_x - shift).clamp(0.0, 1.0);
        let cy = (box_y - 0.065 * bbox.height).clamp(0.0, 1.0);
        (cx, cy)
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
    /// Eye-midpoint center from the landmarks (falls back to the box center).
    pub center: Option<(f32, f32)>,
    /// Facial landmarks for whole-head centering.
    pub landmarks: Option<FaceLandmarks>,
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
    /// When `reference` is a Face Avatar photo path, Face Lookup is on: the worker
    /// picks the detected face most similar to that reference face, or reports no face when
    /// none matches. Without a reference, it picks the primary (largest/strongest) face.
    /// `model` chooses the built-in YuNet tracker or the optional Desert Ant Face CLI model.
    pub fn spawn(
        source: String,
        data: Option<Arc<DataStore>>,
        threshold: f32,
        reference: Option<String>,
        model: FaceModel,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let state = Arc::new(Mutex::new(FaceState::default()));
        let worker_state = state.clone();
        thread::Builder::new()
            .name(format!("face-tracker:{source}"))
            .spawn(move || {
                let lookup = reference.is_some();
                let use_desert = match model {
                    FaceModel::Builtin => false,
                    FaceModel::DesertAnt => {
                        if crate::desertant::available() {
                            true
                        } else {
                            isocast_diagnostics::diagnostic!(
                                "warn"; "face tracker {source}: Desert Ant CLI not found; using built-in YuNet"
                            );
                            false
                        }
                    }
                };
                let mut loaded = if use_desert { None } else { load_model().ok() };
                let builtin_reference = if !use_desert && lookup {
                    reference.as_deref().and_then(|path| {
                        let model = loaded.as_mut()?;
                        reference_descriptor(model, path, threshold)
                    })
                } else {
                    None
                };
                let mut desert_warned = !use_desert;
                let desert_reference = if use_desert && lookup {
                    reference.as_deref().and_then(|path| {
                        match crate::desertant::faceprint(std::path::Path::new(path), threshold) {
                            Ok(faceprint) => faceprint,
                            Err(err) => {
                                isocast_diagnostics::diagnostic!(
                                    "warn"; "face tracker {source}: Desert Ant reference failed: {err:#}"
                                );
                                None
                            }
                        }
                    })
                } else {
                    None
                };
                while let Ok(mut bgra) = rx.recv() {
                    // Latest frame wins: discard frames queued during inference.
                    while let Ok(newer) = rx.try_recv() {
                        bgra = newer;
                    }
                    let selected = if use_desert {
                        match desert_ant_select(
                            &bgra,
                            threshold,
                            lookup,
                            desert_reference.as_deref(),
                        ) {
                            Ok(selected) => selected,
                            Err(err) => {
                                if !desert_warned {
                                    desert_warned = true;
                                    isocast_diagnostics::diagnostic!(
                                        "warn"; "face tracker {source}: Desert Ant Face failed: {err:#}"
                                    );
                                }
                                None
                            }
                        }
                    } else {
                        let Some(loaded) = loaded.as_mut() else {
                            continue;
                        };
                        let faces = detect_all(loaded, &bgra, threshold);
                        select_face(&faces, &bgra, lookup, builtin_reference.as_ref())
                    };
                    let Some((bbox, landmarks, score)) = selected else {
                        let mut latest = worker_state.lock();
                        latest.bbox = None;
                        latest.center = None;
                        latest.landmarks = None;
                        latest.score = 0.0;
                        latest.last_seen = None;
                        drop(latest);
                        publish(&source, &data, None, 0.0);
                        continue;
                    };
                    let center = landmarks.center(&bbox);
                    {
                        let mut latest = worker_state.lock();
                        latest.bbox = Some(bbox);
                        latest.center = Some(center);
                        latest.landmarks = Some(landmarks);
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

fn load_model() -> TractResult<impl Runnable> {
    let mut reader = Cursor::new(MODEL);
    tract_onnx::onnx()
        .model_for_read(&mut reader)?
        .with_input_fact(0, f32::fact([1, 3, INPUT_HEIGHT, INPUT_WIDTH]).into())?
        .into_optimized()?
        .into_runnable()
}

/// A compact open-weight appearance descriptor for one detected face:
/// normalized luminance layout plus colour layout. Used only to pick the
/// face matching an optional reference photo; it is not a recognition model.
#[derive(Clone, Debug)]
struct FaceDescriptor {
    values: Vec<f32>,
}

fn face_descriptor(bgra: &[u8], bbox: &FaceBox) -> FaceDescriptor {
    if bgra.len() < INPUT_WIDTH * INPUT_HEIGHT * 4 {
        return FaceDescriptor { values: Vec::new() };
    }
    let cx = (bbox.x + bbox.width * 0.5) * INPUT_WIDTH as f32;
    let cy = (bbox.y + bbox.height * 0.5) * INPUT_HEIGHT as f32;
    let side = (bbox.width * INPUT_WIDTH as f32).max(bbox.height * INPUT_HEIGHT as f32) * 1.15;
    let half = (side * 0.5).max(4.0);
    let left = cx - half;
    let top = cy - half;
    let sample = |u: f32, v: f32| -> [f32; 4] {
        let x = (left + u * side).clamp(0.0, (INPUT_WIDTH - 1) as f32) as usize;
        let y = (top + v * side).clamp(0.0, (INPUT_HEIGHT - 1) as f32) as usize;
        let i = (y * INPUT_WIDTH + x) * 4;
        [
            bgra[i + 2] as f32 / 255.0,
            bgra[i + 1] as f32 / 255.0,
            bgra[i] as f32 / 255.0,
            bgra[i + 3] as f32 / 255.0,
        ]
    };
    let mut gray = Vec::with_capacity(12 * 12);
    for j in 0..12 {
        for i in 0..12 {
            let mut lum = 0.0;
            for &(u, v) in &[(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let c = sample((i as f32 + u) / 12.0, (j as f32 + v) / 12.0);
                lum += 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            }
            gray.push(lum * 0.25);
        }
    }
    let mut color = Vec::with_capacity(6 * 6 * 3);
    for j in 0..6 {
        for i in 0..6 {
            let mut rgb = [0.0f32; 3];
            for &(u, v) in &[(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let c = sample((i as f32 + u) / 6.0, (j as f32 + v) / 6.0);
                rgb[0] += c[0] * 0.25;
                rgb[1] += c[1] * 0.25;
                rgb[2] += c[2] * 0.25;
            }
            color.extend(rgb);
        }
    }
    normalize(&mut gray);
    normalize(&mut color);
    let mut values = Vec::with_capacity(gray.len() + color.len());
    values.extend(gray.iter().map(|v| v * 0.75));
    values.extend(color.iter().map(|v| v * 0.25));
    normalize(&mut values);
    FaceDescriptor { values }
}

fn normalize(values: &mut [f32]) {
    let mean = values.iter().sum::<f32>() / values.len().max(1) as f32;
    for value in values.iter_mut() {
        *value -= mean;
    }
    let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for value in values.iter_mut() {
            *value /= norm;
        }
    }
}

fn similarity(a: &FaceDescriptor, b: &FaceDescriptor) -> f32 {
    a.values
        .iter()
        .zip(&b.values)
        .map(|(x, y)| x * y)
        .sum::<f32>()
        .clamp(-1.0, 1.0)
}

/// Load a reference face photo (stretched into the detector's BGRA input
/// format like a frame) and describe its primary face.
fn reference_descriptor(
    model: &mut impl Runnable,
    path: &str,
    threshold: f32,
) -> Option<FaceDescriptor> {
    let full = crate::record::expand_home(path);
    let image = image::open(&full).ok()?.to_rgba8();
    let (w, h) = (image.width().max(1), image.height().max(1));
    // The built-in YuNet detector expects the same stretched input as the
    // live face tracker capture, so the reference photo uses that layout too.
    let mut bgra = vec![0u8; INPUT_WIDTH * INPUT_HEIGHT * 4];
    for y in 0..INPUT_HEIGHT {
        for x in 0..INPUT_WIDTH {
            let sx = (x * w as usize / INPUT_WIDTH).min(w as usize - 1) as u32;
            let sy = (y * h as usize / INPUT_HEIGHT).min(h as usize - 1) as u32;
            let p = image.get_pixel(sx, sy);
            let at = (y * INPUT_WIDTH + x) * 4;
            bgra[at] = p[2];
            bgra[at + 1] = p[1];
            bgra[at + 2] = p[0];
            bgra[at + 3] = p[3];
        }
    }
    let faces = detect_all(model, &bgra, threshold);
    let (bbox, _, _) = faces.first()?;
    Some(face_descriptor(&bgra, bbox))
}

const REFERENCE_MIN_SIMILARITY: f32 = 0.08;

fn select_face(
    faces: &[(FaceBox, FaceLandmarks, f32)],
    bgra: &[u8],
    lookup: bool,
    reference: Option<&FaceDescriptor>,
) -> Option<(FaceBox, FaceLandmarks, f32)> {
    if !lookup {
        return faces.first().copied();
    }
    // Face Lookup is on: a missing or unreadable reference matches nobody,
    // so the fallback avatar/background shows instead of the wrong person.
    let reference = reference.filter(|r| !r.values.is_empty())?;
    faces
        .iter()
        .map(|face| (similarity(reference, &face_descriptor(bgra, &face.0)), face))
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|(score, _)| *score >= REFERENCE_MIN_SIMILARITY)
        .map(|(_, face)| *face)
}

/// Face Lookup threshold for Desert Ant Face embeddings (cosine similarity).
const DESERT_ANT_MATCH_THRESHOLD: f32 = 0.4;

/// Run the Desert Ant Face CLI model on a captured BGRA frame and choose one
/// face: the primary (largest/strongest) face, or with Face Lookup the face
/// whose 128-number faceprint best matches the Face Avatar faceprint.
fn desert_ant_select(
    bgra: &[u8],
    threshold: f32,
    lookup: bool,
    reference: Option<&[f32]>,
) -> anyhow::Result<Option<(FaceBox, FaceLandmarks, f32)>> {
    let temp = crate::desertant::TempFile::new("png");
    crate::desertant::write_bgra_png(&temp.0, INPUT_WIDTH, INPUT_HEIGHT, bgra)?;
    let faces = crate::desertant::face_detect(&temp.0, threshold)?;
    let mut candidates: Vec<(FaceBox, FaceLandmarks, f32, Option<Vec<f32>>)> = faces
        .into_iter()
        .map(|face| {
            let bbox = FaceBox {
                x: face.x,
                y: face.y,
                width: face.width,
                height: face.height,
            };
            let center = (face.x + face.width * 0.5, face.y + face.height * 0.5);
            let point = |i: usize| {
                let (x, y) = face.landmarks.get(i).copied().unwrap_or(center);
                FacePoint { x, y }
            };
            let landmarks = FaceLandmarks {
                right_eye: point(0),
                left_eye: point(1),
                nose: point(2),
                right_mouth: point(3),
                left_mouth: point(4),
            };
            (bbox, landmarks, face.confidence, face.faceprint)
        })
        .collect();
    candidates.sort_by(|a, b| {
        (b.0.area() * b.2)
            .partial_cmp(&(a.0.area() * a.2))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if !lookup {
        return Ok(candidates
            .into_iter()
            .next()
            .map(|(bbox, landmarks, score, _)| (bbox, landmarks, score)));
    }
    let Some(reference) = reference else {
        return Ok(None);
    };
    let mut best: Option<(f32, (FaceBox, FaceLandmarks, f32))> = None;
    for (bbox, landmarks, score, faceprint) in candidates {
        let Some(faceprint) = faceprint else {
            continue;
        };
        let similarity = crate::desertant::match_score(reference, &faceprint);
        if similarity >= DESERT_ANT_MATCH_THRESHOLD
            && best.as_ref().is_none_or(|(top, _)| similarity > *top)
        {
            best = Some((similarity, (bbox, landmarks, score)));
        }
    }
    Ok(best.map(|(_, face)| face))
}

#[cfg(test)]
fn detect(
    model: &mut impl Runnable,
    bgra: &[u8],
    threshold: f32,
) -> Option<(FaceBox, FaceLandmarks, f32)> {
    detect_all(model, bgra, threshold).into_iter().next()
}

fn detect_all(
    model: &mut impl Runnable,
    bgra: &[u8],
    threshold: f32,
) -> Vec<(FaceBox, FaceLandmarks, f32)> {
    if bgra.len() < INPUT_WIDTH * INPUT_HEIGHT * 4 {
        return Vec::new();
    }
    // YuNet takes BGR planar f32 in 0..255. A BGRA capture already has the
    // channels in B, G, R order.
    let mut planar = vec![0.0f32; 3 * INPUT_WIDTH * INPUT_HEIGHT];
    let plane = INPUT_WIDTH * INPUT_HEIGHT;
    for (index, pixel) in bgra.as_chunks::<4>().0.iter().take(plane).enumerate() {
        planar[index] = f32::from(pixel[0]);
        planar[plane + index] = f32::from(pixel[1]);
        planar[2 * plane + index] = f32::from(pixel[2]);
    }
    let Ok(input) = Tensor::from_shape(&[1, 3, INPUT_HEIGHT, INPUT_WIDTH], &planar) else {
        return Vec::new();
    };
    let Some(outputs) = model.run(tvec!(input.into())).ok() else {
        return Vec::new();
    };
    if outputs.len() < 12 {
        return Vec::new();
    }
    let floats = |index: usize| -> Option<Vec<f32>> {
        outputs[index]
            .to_plain_array_view::<f32>()
            .ok()?
            .as_slice()
            .map(|slice| slice.to_vec())
    };
    let (
        Some(c0),
        Some(c1),
        Some(c2),
        Some(o0),
        Some(o1),
        Some(o2),
        Some(b0),
        Some(b1),
        Some(b2),
        Some(k0),
        Some(k1),
        Some(k2),
    ) = (
        floats(0),
        floats(1),
        floats(2),
        floats(3),
        floats(4),
        floats(5),
        floats(6),
        floats(7),
        floats(8),
        floats(9),
        floats(10),
        floats(11),
    )
    else {
        return Vec::new();
    };
    let cls = [c0, c1, c2];
    let obj = [o0, o1, o2];
    let bbox = [b0, b1, b2];
    let kps = [k0, k1, k2];
    let mut candidates: Vec<(FaceBox, FaceLandmarks, f32)> = Vec::new();
    for (level, stride) in STRIDES.into_iter().enumerate() {
        let cols = INPUT_WIDTH / stride;
        let rows = INPUT_HEIGHT / stride;
        for row in 0..rows {
            for col in 0..cols {
                let index = row * cols + col;
                if index >= cls[level].len()
                    || index >= obj[level].len()
                    || index * 4 + 3 >= bbox[level].len()
                    || index * 10 + 9 >= kps[level].len()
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
                let mut points = [FacePoint::default(); 5];
                for (point, slot) in points.iter_mut().enumerate() {
                    *slot = FacePoint {
                        x: (col as f32 + kps[level][index * 10 + point * 2]) * stride as f32
                            / INPUT_WIDTH as f32,
                        y: (row as f32 + kps[level][index * 10 + point * 2 + 1]) * stride as f32
                            / INPUT_HEIGHT as f32,
                    };
                }
                let landmarks = FaceLandmarks {
                    right_eye: points[0],
                    left_eye: points[1],
                    nose: points[2],
                    right_mouth: points[3],
                    left_mouth: points[4],
                };
                if boxed.width > 0.0 && boxed.height > 0.0 {
                    candidates.push((boxed, landmarks, score));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    let mut kept: Vec<(FaceBox, FaceLandmarks, f32)> = Vec::new();
    for candidate in candidates {
        if kept
            .iter()
            .all(|(boxed, _, _)| iou(boxed, &candidate.0) < NMS_IOU)
        {
            kept.push(candidate);
            if kept.len() >= 8 {
                break;
            }
        }
    }
    // Primary face first: the largest face among the strong detections. For
    // one speaker this is the crop; a small background face does not steal it.
    // Other kept faces stay available for "Which face?" reference matching.
    kept.sort_by(|a, b| {
        (b.0.area() * b.2)
            .partial_cmp(&(a.0.area() * a.2))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    kept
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
        let (face, landmarks, score) = detect(&mut model, &bgra, 0.6).expect("face detected");
        assert!(score > 0.7, "score {score}");
        assert!(face.width > 0.15 && face.height > 0.25, "box {face:?}");
        let (cx, cy) = landmarks.center(&face);
        assert!((0.35..=0.65).contains(&cx), "center x {cx}");
        assert!((0.3..=0.75).contains(&cy), "center y {cy}");
        assert!(
            landmarks.right_eye.y < landmarks.right_mouth.y,
            "landmarks {landmarks:?}"
        );
        assert!(
            landmarks.left_eye.y < landmarks.left_mouth.y,
            "landmarks {landmarks:?}"
        );
    }

    #[test]
    fn landmark_center_stays_centered_when_the_box_shifts_in_profile() {
        let bbox = FaceBox {
            x: 0.20,
            y: 0.25,
            width: 0.30,
            height: 0.45,
        };
        let landmarks = FaceLandmarks {
            right_eye: FacePoint { x: 0.40, y: 0.38 },
            left_eye: FacePoint { x: 0.50, y: 0.38 },
            nose: FacePoint { x: 0.47, y: 0.47 },
            right_mouth: FacePoint { x: 0.41, y: 0.58 },
            left_mouth: FacePoint { x: 0.49, y: 0.58 },
        };
        let (cx, cy) = landmarks.center(&bbox);
        assert!(
            (cx - 0.45).abs() < 0.001,
            "eye center {cx} vs box {}",
            bbox.center().0
        );
        assert_eq!(cy, bbox.center().1);
        assert!(cx > bbox.center().0 + 0.05);
    }

    #[test]
    fn head_center_follows_the_whole_head_in_profile_and_front_views() {
        let aspect = 16.0 / 9.0;
        let landmarks =
            |right_eye: (f32, f32), left_eye: (f32, f32), nose: (f32, f32)| FaceLandmarks {
                right_eye: FacePoint {
                    x: right_eye.0,
                    y: right_eye.1,
                },
                left_eye: FacePoint {
                    x: left_eye.0,
                    y: left_eye.1,
                },
                nose: FacePoint {
                    x: nose.0,
                    y: nose.1,
                },
                right_mouth: FacePoint::default(),
                left_mouth: FacePoint::default(),
            };
        // Samples from the owner's side-centering recording
        // (2026-12-25 16-24-23 floating.mov, 1920x1080).
        let front_box = FaceBox {
            x: 0.397,
            y: 0.181,
            width: 0.217,
            height: 0.465,
        };
        let front = landmarks((0.462, 0.346), (0.558, 0.333), (0.522, 0.441));
        let (fx, fy) = front.head_center(&front_box, aspect);
        let (bx, by) = front_box.center();
        assert!(
            (fx - bx).abs() < 0.003,
            "front stays box-centered: {fx} vs {bx}"
        );
        assert!(fy < by && (by - fy - 0.065 * front_box.height).abs() < 0.002);

        // Three-quarter turn to screen right: the whole head sits left of
        // the face box center.
        let three_box = FaceBox {
            x: 0.430,
            y: 0.178,
            width: 0.206,
            height: 0.479,
        };
        let three = landmarks((0.531, 0.357), (0.608, 0.341), (0.607, 0.448));
        let (sx, _) = three.head_center(&three_box, aspect);
        let three_center = three_box.center().0;
        assert!(
            (three_center - sx - 0.031).abs() < 0.005,
            "three-quarter whole-head center {sx} from box center {three_center}"
        );

        // Strong profile: the correction grows as the nose moves away
        // from the eye midpoint relative to the projected eye separation.
        let profile_box = FaceBox {
            x: 0.555,
            y: 0.244,
            width: 0.140,
            height: 0.339,
        };
        let profile = landmarks((0.644, 0.368), (0.673, 0.363), (0.686, 0.416));
        let (px, _) = profile.head_center(&profile_box, aspect);
        let profile_center = profile_box.center().0;
        assert!(
            (profile_center - px - 0.050).abs() < 0.010,
            "profile whole-head center {px} from box center {profile_center}"
        );

        // Mirroring the head mirrors the correction.
        let mirrored = FaceBox {
            x: 1.0 - profile_box.x - profile_box.width,
            y: profile_box.y,
            width: profile_box.width,
            height: profile_box.height,
        };
        let mirrored_landmarks = FaceLandmarks {
            right_eye: FacePoint {
                x: 1.0 - profile.left_eye.x,
                y: profile.left_eye.y,
            },
            left_eye: FacePoint {
                x: 1.0 - profile.right_eye.x,
                y: profile.right_eye.y,
            },
            nose: FacePoint {
                x: 1.0 - profile.nose.x,
                y: profile.nose.y,
            },
            ..profile
        };
        let (mx, _) = mirrored_landmarks.head_center(&mirrored, aspect);
        assert!(
            (mx - (1.0 - px)).abs() < 0.002,
            "mirrored profile center {mx} vs {}",
            1.0 - px
        );
    }

    #[test]
    fn reference_avatar_faceprint_matches_itself_for_face_lookup() {
        let avatar = concat!(env!("CARGO_MANIFEST_DIR"), "/../../samples/avatar.jpeg");
        let image = image::load_from_memory(include_bytes!("../../../samples/avatar.jpeg"))
            .expect("avatar JPEG")
            .to_rgba8();
        let (width, height) = image.dimensions();
        let mut bgra = vec![0u8; INPUT_WIDTH * INPUT_HEIGHT * 4];
        for y in 0..INPUT_HEIGHT {
            for x in 0..INPUT_WIDTH {
                let sx = (x as u32 * width / INPUT_WIDTH as u32).min(width - 1);
                let sy = (y as u32 * height / INPUT_HEIGHT as u32).min(height - 1);
                let pixel = image.get_pixel(sx, sy);
                let at = (y * INPUT_WIDTH + x) * 4;
                bgra[at] = pixel[2];
                bgra[at + 1] = pixel[1];
                bgra[at + 2] = pixel[0];
                bgra[at + 3] = pixel[3];
            }
        }
        let mut model = load_model().expect("YuNet loads in tract");
        let reference = reference_descriptor(&mut model, avatar, 0.6).expect("avatar faceprint");
        assert!(!reference.values.is_empty());
        assert!((similarity(&reference, &reference) - 1.0).abs() < 1e-4);
        let faces = detect_all(&mut model, &bgra, 0.6);
        assert!(!faces.is_empty());
        assert!(
            select_face(&faces, &bgra, true, Some(&reference)).is_some(),
            "Face Lookup should pick the matching face"
        );
        assert!(
            select_face(&faces, &bgra, true, None).is_none(),
            "Face Lookup without a usable reference matches nobody"
        );
    }
}

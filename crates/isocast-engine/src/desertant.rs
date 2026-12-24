//! Optional Desert Ant Labs model integration through the installed
//! `desertant` CLI. Models stay in the CLI's own cache and run through the SDK it
//! ships; Isocast only invokes the documented command and reads its JSON.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};
use serde_json::Value;

static TEMP_NEXT: AtomicU64 = AtomicU64::new(0);

/// Locate the Desert Ant CLI: an explicit override, PATH, then common
/// install locations (Finder-launched apps have a minimal PATH).
pub(crate) fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ISOCAST_DESERTANT_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(if cfg!(windows) {
                "desertant.exe"
            } else {
                "desertant"
            });
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut candidates = vec![
        crate::record::expand_home("~/.local/bin/desertant"),
        PathBuf::from("/opt/homebrew/bin/desertant"),
        PathBuf::from("/usr/local/bin/desertant"),
        PathBuf::from("/usr/bin/desertant"),
    ];
    if cfg!(windows) {
        candidates.iter_mut().for_each(|p| {
            let mut name = p.as_os_str().to_os_string();
            name.push(".exe");
            *p = PathBuf::from(name);
        });
    }
    candidates.into_iter().find(|p| p.is_file())
}

pub(crate) fn available() -> bool {
    binary().is_some()
}

/// A temporary file removed when dropped.
pub(crate) struct TempFile(pub PathBuf);

impl TempFile {
    pub(crate) fn new(extension: &str) -> Self {
        let n = TEMP_NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "isocast-desertant-{}-{n}.{extension}",
            std::process::id()
        ));
        Self(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run `desertant` with arguments and parse its JSON output.
pub(crate) fn run_json(args: &[impl AsRef<OsStr>]) -> Result<Value> {
    let bin = binary().context(
        "Desert Ant CLI is not installed (install desertant or set ISOCAST_DESERTANT_BIN)",
    )?;
    let output = Command::new(&bin)
        .args(args)
        .output()
        .with_context(|| format!("could not run {}", bin.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        bail!(
            "desertant failed{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        );
    }
    serde_json::from_slice(&output.stdout).context("desertant returned invalid JSON")
}

/// One face detected by the Desert Ant Face model.
#[derive(Debug, Clone)]
pub(crate) struct DesertAntFace {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub confidence: f32,
    pub landmarks: Vec<(f32, f32)>,
    pub faceprint: Option<Vec<f32>>,
}

/// Run the Desert Ant Face model on an image or video frame.
pub(crate) fn face_detect(path: &Path, threshold: f32) -> Result<Vec<DesertAntFace>> {
    let path = path.to_string_lossy().into_owned();
    let threshold = format!("{:.3}", threshold.clamp(0.0, 1.0));
    let value = run_json(&[
        "face".to_string(),
        "--json".to_string(),
        "--faceprints".to_string(),
        "--min-confidence".to_string(),
        threshold,
        path,
    ])?;
    parse_face_output(&value)
}

fn parse_face_output(value: &Value) -> Result<Vec<DesertAntFace>> {
    let entry = match value {
        Value::Array(items) => items.first().cloned().unwrap_or(Value::Null),
        Value::Object(_) => value.clone(),
        _ => bail!("unexpected desertant face output"),
    };
    let Some(faces) = entry.get("faces").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    let number =
        |value: &Value, key: &str| value.get(key).and_then(Value::as_f64).map(|v| v as f32);
    let mut out = Vec::with_capacity(faces.len());
    for face in faces {
        let Some(bbox) = face.get("box") else {
            continue;
        };
        let (Some(x0), Some(x1), Some(y0), Some(y1)) = (
            number(bbox, "x0"),
            number(bbox, "x1"),
            number(bbox, "y0"),
            number(bbox, "y1"),
        ) else {
            continue;
        };
        let x = x0.clamp(0.0, 1.0);
        let y = y0.clamp(0.0, 1.0);
        let width = (x1.clamp(0.0, 1.0) - x).max(0.0);
        let height = (y1.clamp(0.0, 1.0) - y).max(0.0);
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let landmarks = face
            .get("landmarks")
            .and_then(Value::as_array)
            .map(|points| {
                points
                    .iter()
                    .filter_map(|p| Some((number(p, "x")?, number(p, "y")?)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let faceprint = face
            .get("faceprint")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_f64)
                    .map(|v| v as f32)
                    .collect::<Vec<_>>()
            })
            .filter(|values: &Vec<f32>| !values.is_empty());
        out.push(DesertAntFace {
            x,
            y,
            width,
            height,
            confidence: number(face, "confidence").unwrap_or(0.0),
            landmarks,
            faceprint,
        });
    }
    Ok(out)
}

/// The first face's 128-number faceprint in an avatar/reference photo.
pub(crate) fn faceprint(path: &Path, threshold: f32) -> Result<Option<Vec<f32>>> {
    let expanded = crate::record::expand_home(&path.to_string_lossy());
    Ok(face_detect(&expanded, threshold)?
        .into_iter()
        .find_map(|face| face.faceprint))
}

/// Cosine similarity of two faceprints (Desert Ant prints them normalized).
pub(crate) fn match_score(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return -1.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na: f32 = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    let nb: f32 = b.iter().map(|v| v * v).sum::<f32>().sqrt();
    if na <= 1e-6 || nb <= 1e-6 {
        -1.0
    } else {
        dot / (na * nb)
    }
}

/// Write a BGRA frame as a PNG for a CLI model input.
pub(crate) fn write_bgra_png(path: &Path, width: usize, height: usize, bgra: &[u8]) -> Result<()> {
    let expected = width * height * 4;
    if bgra.len() < expected {
        bail!("frame is too small for {width}x{height}");
    }
    let mut rgba = Vec::with_capacity(expected);
    for px in bgra[..expected].as_chunks::<4>().0 {
        rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let file = std::fs::File::create(path)
        .with_context(|| format!("could not create {}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .context("could not write PNG header")?;
    writer
        .write_image_data(&rgba)
        .context("could not write PNG")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_single_and_array_face_output() {
        let one = json!({
            "input": "a.png",
            "faces": [{
                "box": {"x0": 0.1, "x1": 0.4, "y0": 0.2, "y1": 0.5},
                "confidence": 0.8,
                "landmarks": [{"x": 0.2, "y": 0.3}],
                "faceprint": [1.0, 0.0]
            }]
        });
        let faces = parse_face_output(&one).unwrap();
        assert_eq!(faces.len(), 1);
        assert!((faces[0].x - 0.1).abs() < 1e-6);
        assert!((faces[0].width - 0.3).abs() < 1e-6);
        assert_eq!(faces[0].faceprint.as_deref(), Some(&[1.0, 0.0][..]));
        let list = json!([one]);
        assert_eq!(parse_face_output(&list).unwrap().len(), 1);
    }

    #[test]
    fn faceprints_match_by_cosine() {
        assert!((match_score(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(match_score(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(match_score(&[1.0], &[1.0, 0.0]), -1.0);
    }
}

//! Echo-Air English TTS through the installed ptts helper CLI.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail};

use crate::offline::read_wav_mono;
use crate::registry::ModelRegistry;
use crate::tts::TtsAudio;
use crate::vad::resample;

static TEMP_NEXT: AtomicU64 = AtomicU64::new(0);

/// Locate the ptts helper: an explicit override, PATH, then common install
/// locations (Finder-launched apps have a minimal PATH).
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ISOCAST_PTTS_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) { "ptts.exe" } else { "ptts" };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        candidates.push(PathBuf::from(home).join(".local").join("bin").join(name));
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        candidates.push(PathBuf::from(dir).join(name));
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn available() -> bool {
    binary().is_some()
}

/// Ensure the Echo-Air GGUF and its required config, tokenizer and voice files
/// are cached. Returns the model directory to pass to ptts.
pub fn ensure_model(registry: &ModelRegistry) -> Result<PathBuf> {
    let spec = ModelRegistry::spec("echo-air")?;
    registry.ensure(spec, &mut |_, _| {})?;
    Ok(registry.dir(spec))
}

/// Synthesize English speech with Echo-Air through the local ptts CLI and
/// return 48 kHz mono samples.
pub fn synthesize(text: &str, registry: &ModelRegistry) -> Result<TtsAudio> {
    let began = std::time::Instant::now();
    let dir = ensure_model(registry)?;
    let bin =
        binary().context("Echo-Air needs the ptts CLI (install ptts or set ISOCAST_PTTS_BIN)")?;
    let n = TEMP_NEXT.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("isocast-echo-air-{}-{n}.wav", std::process::id()));
    let mut args: Vec<OsString> = vec![
        "--model".into(),
        dir.into_os_string(),
        "--lang".into(),
        "en".into(),
        "--device".into(),
        "cpu".into(),
        "--quant".into(),
        "q4k".into(),
        "--voice".into(),
        "default".into(),
        "-o".into(),
        path.clone().into_os_string(),
    ];
    args.push(text.into());
    let output = Command::new(&bin)
        .args(&args)
        .output()
        .with_context(|| format!("could not run {}", bin.display()))?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        bail!(
            "ptts failed{}",
            if detail.is_empty() {
                String::new()
            } else {
                format!(": {detail}")
            }
        );
    }
    let read = read_wav_mono(&path);
    let _ = std::fs::remove_file(&path);
    let (rate, samples) = read?;
    let samples = if rate == 48_000 {
        samples
    } else {
        resample(&samples, rate, 48_000)
    };
    if samples.is_empty() {
        bail!("Echo-Air returned no audio");
    }
    Ok(TtsAudio {
        samples,
        elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
    })
}

//! atlas-tts English TTS through the installed native atlas-tts helper.
//!
//! The helper ships in the atlas-tts Python wheel (`atlas_tts/bin/atlas-macos-arm64`
//! or `atlas-linux-x86_64`). It reads 4-byte little-endian length-prefixed text
//! on stdin, writes 4-byte little-endian length-prefixed 24 kHz signed 16-bit
//! mono PCM chunks on stdout, and terminates each response with a zero length.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::registry::ModelRegistry;
use crate::tts::TtsAudio;
use crate::vad::resample;

/// Locate the atlas-tts helper: an explicit override, PATH, then common install
/// locations (Finder-launched apps have a minimal PATH).
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ISOCAST_ATLAS_TTS_BIN") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let names: &[&str] = if cfg!(target_os = "macos") {
        &["atlas-macos-arm64"]
    } else if cfg!(target_os = "linux") {
        &["atlas-linux-x86_64"]
    } else {
        &[]
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        for name in names {
            candidates.push(PathBuf::from(&home).join(".local").join("bin").join(name));
        }
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        for name in names {
            candidates.push(PathBuf::from(dir).join(name));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn available() -> bool {
    binary().is_some()
}

/// Ensure the atlas-tts weights and frontend data are cached. Returns the
/// model directory containing `weights.bin` and `front.bin`.
pub fn ensure_model(registry: &ModelRegistry) -> Result<PathBuf> {
    let spec = ModelRegistry::spec("atlas-tts")?;
    registry.ensure(spec, &mut |_, _| {})?;
    Ok(registry.dir(spec))
}

pub fn model_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("atlas-tts")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

/// Synthesize English speech with atlas-tts through the local native helper
/// and return 48 kHz mono samples.
pub fn synthesize(text: &str, registry: &ModelRegistry) -> Result<TtsAudio> {
    let began = std::time::Instant::now();
    let dir = ensure_model(registry)?;
    let bin = binary().context(
        "atlas-tts needs the atlas-macos-arm64 or atlas-linux-x86_64 helper (install the atlas-tts package or set ISOCAST_ATLAS_TTS_BIN)",
    )?;
    let front = dir.join("front.bin");
    let mut child = Command::new(&bin)
        .arg(&dir)
        .arg(&front)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run {}", bin.display()))?;
    let mut stdin = child.stdin.take().context("atlas-tts helper stdin")?;
    let mut stdout = child.stdout.take().context("atlas-tts helper stdout")?;
    let bytes = text.as_bytes();
    let input_len = u32::try_from(bytes.len()).context("atlas-tts text is too long")?;
    if let Err(err) = (|| -> std::io::Result<()> {
        stdin.write_all(&input_len.to_le_bytes())?;
        stdin.write_all(bytes)?;
        stdin.flush()
    })() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(err).context("writing text to atlas-tts helper");
    }
    let mut pcm = Vec::new();
    loop {
        let mut len_buf = [0u8; 4];
        match stdout.read_exact(&mut len_buf) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => {
                let _ = child.kill();
                let output = child.wait_with_output().ok();
                let detail = output
                    .as_ref()
                    .map(|out| String::from_utf8_lossy(&out.stderr).trim().to_string())
                    .filter(|text| !text.is_empty())
                    .map(|text| format!(": {text}"))
                    .unwrap_or_default();
                bail!("atlas-tts helper stopped before completing audio{detail}");
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err).context("reading atlas-tts helper output");
            }
        }
        let len = u32::from_le_bytes(len_buf) as usize;
        if len == 0 {
            break;
        }
        if pcm.len().saturating_add(len) > 64 * 1024 * 1024 {
            let _ = child.kill();
            let _ = child.wait();
            bail!("atlas-tts helper returned more than 64 MiB of audio");
        }
        let start = pcm.len();
        pcm.resize(start + len, 0);
        if let Err(err) = stdout.read_exact(&mut pcm[start..]) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(err).context("reading atlas-tts audio chunk");
        }
    }
    drop(stdin);
    let status = child.wait().context("waiting for atlas-tts helper")?;
    if !status.success() {
        bail!("atlas-tts helper exited with {status}");
    }
    if pcm.len() < 2 {
        bail!("atlas-tts returned no audio");
    }
    let mut samples = Vec::with_capacity(pcm.len() / 2);
    for chunk in pcm.as_chunks::<2>().0 {
        samples.push(i16::from_le_bytes(*chunk) as f32 / 32768.0);
    }
    let samples = resample(&samples, 24_000, 48_000);
    if samples.is_empty() {
        bail!("atlas-tts returned no audio");
    }
    Ok(TtsAudio {
        samples,
        elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
    })
}

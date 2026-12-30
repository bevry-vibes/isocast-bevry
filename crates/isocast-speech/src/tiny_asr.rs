//! TinyASR native Rust ASR backend and tinylid spoken-language detection.

use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result, anyhow, bail};

use crate::asr::{Transcript, TranscriptSegment};
use crate::registry::ModelRegistry;

/// Map the Isocast language code to the TinyASR pack model id and its
/// in-pack language code. The English pack covers en/es/it/pt; the
/// Indonesian pack covers id/ms.
pub fn pack(language: &str) -> Result<(&'static str, &'static str)> {
    match language.trim().to_ascii_lowercase().as_str() {
        "en" | "eng" | "english" => Ok(("tinyasr-en", "en")),
        "id" | "ind" | "indonesian" => Ok(("tinyasr-id", "id")),
        other => bail!("TinyASR supports English (en) and Indonesian (id), not {other:?}"),
    }
}

fn ensure_spec(
    id: &str,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf> {
    let spec = ModelRegistry::spec(id)?;
    registry.ensure(spec, progress)
}

/// Ensure the TinyASR recognizer pack and Silero VAD needed for a language
/// are cached and verified.
pub fn ensure(
    language: &str,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(String, PathBuf, PathBuf)> {
    let (pack_id, code) = pack(language)?;
    let asr = ensure_spec(pack_id, registry, progress)?;
    let vad = ensure_spec("tinyasr-vad", registry, progress)?;
    Ok((code.to_string(), asr, vad))
}

/// Loaded TinyASR recognizer for one language.
pub struct TinyAsr {
    models: tinyasr::Models,
    language: &'static str,
}

impl TinyAsr {
    /// Load the TinyASR model for a language from the model cache.
    pub fn load(language: &str, registry: &ModelRegistry) -> Result<Self> {
        let (code, asr_path, vad_path) = ensure(language, registry, &mut |_, _| {})?;
        let code: &'static str = match code.as_str() {
            "en" => "en",
            "id" => "id",
            _ => unreachable!(),
        };
        let mut models = tinyasr::Models::load_file(&asr_path, &vad_path)
            .map_err(|err| anyhow!("loading TinyASR model: {err}"))?;
        models.set_threads(4);
        Ok(Self {
            models,
            language: code,
        })
    }

    pub fn language(&self) -> &'static str {
        self.language
    }

    /// Transcribe 16 kHz mono f32 audio (full-context pass).
    pub fn transcribe(&self, samples_16k: &[f32]) -> Result<Transcript> {
        let began = std::time::Instant::now();
        let mut transcription = tinyasr::Transcription::new(&self.models, self.language, 4)
            .map_err(|err| anyhow!("TinyASR transcription: {err}"))?;
        transcription.push(samples_16k);
        transcription.finish();
        let mut words = Vec::new();
        for piece in transcription {
            words.extend(piece);
        }
        let mut text = String::new();
        for (index, word) in words.iter().enumerate() {
            if index > 0 && !word.join && !text.ends_with('\n') {
                text.push(' ');
            }
            text.push_str(&word.text);
        }
        let elapsed_ms = began.elapsed().as_secs_f64() * 1000.0;
        let segments = if text.trim().is_empty() {
            Vec::new()
        } else {
            let start_ms = words
                .first()
                .map(|word| (word.start.max(0.0) * 1000.0).round() as u64)
                .unwrap_or(0);
            let end_ms = words
                .last()
                .map(|word| (word.end.max(0.0) * 1000.0).round() as u64)
                .unwrap_or(start_ms);
            vec![TranscriptSegment {
                start_ms,
                end_ms: end_ms.max(start_ms),
                text: text.trim().to_owned(),
            }]
        };
        Ok(Transcript {
            segments,
            elapsed_ms,
            language: Some(self.language.to_owned()),
        })
    }
}

/// Loaded tinylid spoken-language model, restricted to the languages Isocast
/// recognises.
pub struct TinyLanguageId {
    model: tinyasr::lid::Model,
}

impl TinyLanguageId {
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        let model_path = ensure_spec("tinyasr-lid", registry, &mut |_, _| {})?;
        let vad_path = ensure_spec("tinyasr-vad", registry, &mut |_, _| {})?;
        let mut model = tinyasr::lid::Model::from_file(&model_path)
            .map_err(|err| anyhow!("loading tinylid model: {err}"))?;
        let vad = fs::read(&vad_path).with_context(|| format!("reading {}", vad_path.display()))?;
        model
            .set_vad(&vad)
            .map_err(|err| anyhow!("loading tinylid VAD: {err}"))?;
        model.set_threads(4);
        Ok(Self { model })
    }

    /// Detect en or id from 16 kHz mono audio.
    pub fn detect(&self, samples_16k: &[f32]) -> Option<(String, f32)> {
        self.model.detect(samples_16k, &["en", "id"])
    }
}

/// The TinyASR model specs needed for the given language, for status
/// reporting and UI notes.
pub fn model_ids(language: Option<&str>) -> Vec<&'static str> {
    match language {
        Some(language) => match pack(language) {
            Ok((pack_id, _)) => vec![pack_id, "tinyasr-vad"],
            Err(_) => Vec::new(),
        },
        None => vec!["tinyasr-en", "tinyasr-id", "tinyasr-vad", "tinyasr-lid"],
    }
}

/// Whether every TinyASR model needed for the given language is cached.
pub fn ready(registry: &ModelRegistry, language: Option<&str>) -> bool {
    let ids = model_ids(language);
    !ids.is_empty()
        && ids.iter().all(|id| {
            ModelRegistry::spec(id)
                .map(|spec| registry.status(spec).installed)
                .unwrap_or(false)
        })
}

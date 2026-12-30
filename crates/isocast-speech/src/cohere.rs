//! Cohere Transcribe 2.0 Nano (4-bit ONNX) English/multilingual ASR.
//!
//! Uses the 4-bit ONNX encoder and fused ONNX decoder exported by Earshot,
//! run natively through ONNX Runtime. The model covers 14 languages
//! including English and does not support Indonesian.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;

use crate::asr::{Transcript, TranscriptSegment};
use crate::mel128::{Mel128, N_MELS, SAMPLE_RATE};
use crate::ort::{OrtInput, OrtSession};
use crate::registry::ModelRegistry;

const DECODER_START: i64 = 13764;
const EOS: i64 = 3;
const MAX_LENGTH: usize = 512;
const LAYERS: usize = 4;
const KV_HEADS: usize = 4;
const HEAD_DIM: usize = 128;
const CHUNK_S: usize = 35;
const OVERLAP_S: usize = 5;
const ENERGY_WIN: usize = 1600;

const PAST_K: [&str; LAYERS] = ["past_k_0", "past_k_1", "past_k_2", "past_k_3"];
const PAST_V: [&str; LAYERS] = ["past_v_0", "past_v_1", "past_v_2", "past_v_3"];
const DECODER_OUTPUTS: [&str; 1 + LAYERS * 2] = [
    "logits",
    "present_k_0",
    "present_v_0",
    "present_k_1",
    "present_v_1",
    "present_k_2",
    "present_v_2",
    "present_k_3",
    "present_v_3",
];

/// Cohere Transcribe 2 languages from the model card.
pub const LANGUAGES: [&str; 14] = [
    "ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh",
];

/// Map an Isocast speech language to the Cohere prompt language.
pub fn prompt_language(language: &str) -> Result<Option<&'static str>> {
    match language.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(None),
        "en" | "eng" | "english" => Ok(Some("en")),
        "id" | "ind" | "indonesian" => {
            bail!(
                "Cohere Transcribe 2 does not support Indonesian; choose English or another engine"
            )
        }
        other => {
            if let Some(code) = LANGUAGES.iter().find(|code| **code == other) {
                Ok(Some(code))
            } else {
                bail!(
                    "Cohere Transcribe 2 supports 14 languages (including English), not {other:?}"
                )
            }
        }
    }
}

#[derive(Deserialize)]
struct TokenizerJson {
    vocab: Vec<String>,
    special: Vec<usize>,
    ids: HashMap<String, usize>,
}

struct Tokenizer {
    vocab: Vec<String>,
    special: HashSet<usize>,
    ids: HashMap<String, usize>,
}

impl Tokenizer {
    fn load(path: &Path) -> Result<Self> {
        let raw =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let json: TokenizerJson =
            serde_json::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?;
        Ok(Self {
            vocab: json.vocab,
            special: json.special.into_iter().collect(),
            ids: json.ids,
        })
    }

    fn id(&self, token: &str) -> Result<i64> {
        self.ids
            .get(token)
            .map(|id| *id as i64)
            .ok_or_else(|| anyhow!("Cohere tokenizer is missing token {token}"))
    }

    fn decode(&self, tokens: &[i64]) -> String {
        let mut bytes = Vec::new();
        for &token in tokens {
            let index = token.max(0) as usize;
            if self.special.contains(&index) {
                continue;
            }
            let Some(piece) = self.vocab.get(index) else {
                continue;
            };
            if piece.len() == 6
                && piece.starts_with("<0x")
                && piece.ends_with('>')
                && let Ok(value) = u8::from_str_radix(&piece[3..5], 16)
            {
                bytes.push(value);
            } else {
                bytes.extend_from_slice(piece.replace('▁', " ").as_bytes());
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        text.strip_prefix(' ').unwrap_or(&text).to_string()
    }

    fn heard_language<'a>(&self, tokens: &'a [i64]) -> (Option<String>, &'a [i64]) {
        let Some(&first) = tokens.first() else {
            return (None, tokens);
        };
        let index = first.max(0) as usize;
        if !self.special.contains(&index) {
            return (None, tokens);
        }
        let Some(piece) = self.vocab.get(index) else {
            return (None, tokens);
        };
        let Some(inner) = piece.strip_prefix("<|").and_then(|p| p.strip_suffix("|>")) else {
            return (None, tokens);
        };
        if (inner.len() == 2 || inner.len() == 3)
            && inner.bytes().all(|byte| byte.is_ascii_lowercase())
        {
            (Some(inner.to_string()), &tokens[1..])
        } else {
            (None, tokens)
        }
    }
}

/// Loaded Cohere Transcribe 2.0 Nano model.
pub struct CohereAsr {
    encoder: OrtSession,
    decoder: OrtSession,
    tokenizer: Tokenizer,
    mel: Mel128,
}

impl CohereAsr {
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        let spec = ModelRegistry::spec("cohere-nano")?;
        registry.ensure(spec, &mut |_, _| {})?;
        let dir = registry.dir(spec);
        let encoder =
            OrtSession::open(&dir.join("encoder.onnx"), 4).context("loading Cohere encoder")?;
        let decoder =
            OrtSession::open(&dir.join("decoder.onnx"), 4).context("loading Cohere decoder")?;
        let tokenizer = Tokenizer::load(&dir.join("tokenizer.json"))?;
        Ok(Self {
            encoder,
            decoder,
            tokenizer,
            mel: Mel128::new(),
        })
    }

    fn prompt(&self, language: Option<&str>, mode: &str) -> Result<Vec<i64>> {
        let mut prompt = vec![DECODER_START];
        for token in ["<|startofcontext|>", "<|startoftranscript|>", "<|pnc|>"] {
            prompt.push(self.tokenizer.id(token)?);
        }
        prompt.push(self.tokenizer.id(&format!("<|{mode}|>"))?);
        if let Some(language) = language {
            prompt.push(self.tokenizer.id(&format!("<|{language}|>"))?);
        }
        Ok(prompt)
    }

    fn transcribe_chunk(
        &self,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<(Option<String>, String)> {
        let (features, frames) = self.mel.features(samples);
        if frames == 0 {
            return Ok((language.map(str::to_string), String::new()));
        }
        let encoder = self.encoder.run_many(
            &[(
                "features",
                OrtInput::F32 {
                    shape: vec![1, frames as i64, N_MELS as i64],
                    data: features,
                },
            )],
            &["cross_k", "cross_v"],
        )?;
        let cross_k = encoder
            .first()
            .ok_or_else(|| anyhow!("Cohere encoder returned no cross_k"))?;
        let cross_v = encoder
            .get(1)
            .ok_or_else(|| anyhow!("Cohere encoder returned no cross_v"))?;
        let cross_k_shape = cross_k.shape.clone();
        let cross_v_shape = cross_v.shape.clone();
        let cross_k_data = cross_k.as_f32()?.to_vec();
        let cross_v_data = cross_v.as_f32()?.to_vec();

        let prompt = self.prompt(language, "verbatim")?;
        let empty = vec![1, KV_HEADS as i64, 0, HEAD_DIM as i64];
        let mut cache: Vec<(Vec<i64>, Vec<f32>)> = (0..LAYERS * 2)
            .map(|_| (empty.clone(), Vec::new()))
            .collect();
        let mut ids = prompt.clone();
        let mut past = 0i64;
        let mut tokens = Vec::new();
        while prompt.len() + tokens.len() < MAX_LENGTH {
            let mut inputs: Vec<(&str, OrtInput)> = Vec::with_capacity(13);
            inputs.push((
                "input_ids",
                OrtInput::I64 {
                    shape: vec![1, ids.len() as i64],
                    data: ids.clone(),
                },
            ));
            for layer in 0..LAYERS {
                let (k_shape, k_data) = cache[layer * 2].clone();
                let (v_shape, v_data) = cache[layer * 2 + 1].clone();
                inputs.push((
                    PAST_K[layer],
                    OrtInput::F32 {
                        shape: k_shape,
                        data: k_data,
                    },
                ));
                inputs.push((
                    PAST_V[layer],
                    OrtInput::F32 {
                        shape: v_shape,
                        data: v_data,
                    },
                ));
            }
            inputs.push((
                "cross_k",
                OrtInput::F32 {
                    shape: cross_k_shape.clone(),
                    data: cross_k_data.clone(),
                },
            ));
            inputs.push((
                "cross_v",
                OrtInput::F32 {
                    shape: cross_v_shape.clone(),
                    data: cross_v_data.clone(),
                },
            ));
            inputs.push((
                "seqlens_k",
                OrtInput::I32 {
                    shape: vec![1],
                    data: vec![(past + ids.len() as i64 - 1) as i32],
                },
            ));
            inputs.push((
                "total_seq_len",
                OrtInput::I32 {
                    shape: vec![],
                    data: vec![(past + ids.len() as i64) as i32],
                },
            ));
            let result = self.decoder.run_many(&inputs, &DECODER_OUTPUTS)?;
            let logits = result[0].as_f32()?;
            let best = logits
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(index, _)| index as i64)
                .unwrap_or(0);
            for index in 0..LAYERS * 2 {
                let output = &result[1 + index];
                cache[index] = (output.shape.clone(), output.as_f32()?.to_vec());
            }
            past += ids.len() as i64;
            if best == EOS {
                break;
            }
            tokens.push(best);
            ids = vec![best];
        }
        let (detected, body) = self.tokenizer.heard_language(&tokens);
        let text = self.tokenizer.decode(body).trim().to_string();
        Ok((detected.or_else(|| language.map(str::to_string)), text))
    }

    /// Transcribe 16 kHz mono audio. `language` is `None` for auto-detect or a
    /// supported language code such as `en`.
    pub fn transcribe(&self, samples_16k: &[f32], language: Option<&str>) -> Result<Transcript> {
        let began = Instant::now();
        if samples_16k.is_empty() {
            return Ok(Transcript {
                segments: Vec::new(),
                elapsed_ms: 0.0,
                language: language.map(str::to_string),
            });
        }
        let mut segments = Vec::new();
        let mut detected: Option<String> = None;
        for (start, end) in split_audio(samples_16k) {
            let (chunk_language, text) =
                self.transcribe_chunk(&samples_16k[start..end], language)?;
            if detected.is_none() {
                detected = chunk_language;
            }
            if !text.is_empty() {
                segments.push(TranscriptSegment {
                    start_ms: (start as u64 * 1000) / SAMPLE_RATE as u64,
                    end_ms: (end as u64 * 1000) / SAMPLE_RATE as u64,
                    text,
                });
            }
        }
        Ok(Transcript {
            segments,
            elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
            language: language.map(str::to_string).or(detected),
        })
    }
}

/// Split long audio at the quietest 0.1 s window in the last 5 s of each
/// 35 s chunk, matching the model's training chunking.
fn split_audio(samples: &[f32]) -> Vec<(usize, usize)> {
    let size = CHUNK_S * SAMPLE_RATE;
    let overlap = OVERLAP_S * SAMPLE_RATE;
    if samples.len() <= (CHUNK_S - OVERLAP_S) * SAMPLE_RATE {
        return vec![(0, samples.len())];
    }
    let mut chunks = Vec::new();
    let mut index = 0usize;
    while index < samples.len() {
        if index + size >= samples.len() {
            chunks.push((index, samples.len()));
            break;
        }
        let start = index + size - overlap;
        let end = index + size;
        let mut split = (start + end) / 2;
        if end - start > ENERGY_WIN {
            let mut best = f32::INFINITY;
            let mut at = start;
            while at + ENERGY_WIN <= end {
                let energy: f32 = samples[at..at + ENERGY_WIN]
                    .iter()
                    .map(|value| value * value)
                    .sum();
                if energy < best {
                    best = energy;
                    split = at;
                }
                at += ENERGY_WIN;
            }
        }
        split = split.max(index + 1).min(samples.len());
        chunks.push((index, split));
        index = split;
    }
    chunks
}

/// Whether the Cohere model files are cached.
pub fn ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("cohere-nano")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

//! Parakeet Ultra (4-bit ONNX) multilingual European ASR.
//!
//! Uses the 128-bin Slaney log-mel frontend, a FastConformer encoder and a
//! combined TDT decoder/joint ONNX graph from Discourse's ONNX conversion of
//! NVIDIA's parakeet-tdt-0.6b-v3. Covers 25 European languages and does not
//! support Indonesian.

use std::fs;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};

use crate::asr::{Transcript, TranscriptSegment};
use crate::mel128::{Mel128, N_MELS, SAMPLE_RATE};
use crate::ort::{OrtInput, OrtSession};
use crate::registry::ModelRegistry;

const DECODER_HIDDEN: usize = 640;
const PRED_LAYERS: usize = 2;
const MAX_TOKENS_PER_STEP: usize = 10;
const SUBSAMPLING: usize = 8;
const FRAME_STRIDE_SECONDS: f64 = 0.01;
const MAX_AUDIO_SAMPLES: usize = 30 * SAMPLE_RATE;
const CHUNK_OVERLAP_SAMPLES: usize = 2 * SAMPLE_RATE;

/// Parakeet Ultra / Redux language count (European languages only).
pub const LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "ru", "sk", "sl", "es", "sv", "uk",
];

/// Parakeet accepts English/European languages, not Indonesian.
pub fn prompt_language(language: &str) -> Result<Option<&'static str>> {
    match language.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => Ok(None),
        "en" | "eng" | "english" => Ok(Some("en")),
        "id" | "ind" | "indonesian" => {
            bail!("Parakeet Ultra covers 25 European languages and does not support Indonesian")
        }
        other => {
            if let Some(code) = LANGUAGES.iter().find(|code| **code == other) {
                Ok(Some(code))
            } else {
                bail!(
                    "Parakeet Ultra supports 25 European languages (including English), not {other:?}"
                )
            }
        }
    }
}

/// Loaded Parakeet Ultra model.
pub struct ParakeetAsr {
    encoder: OrtSession,
    decoder: OrtSession,
    vocab: Vec<String>,
    blank: usize,
    mel: Mel128,
}

impl ParakeetAsr {
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        Self::load_model(registry, "parakeet-ultra")
    }

    /// Load either Parakeet Ultra or the smaller Parakeet Redux model.
    pub fn load_model(registry: &ModelRegistry, model_id: &str) -> Result<Self> {
        let spec = ModelRegistry::spec(model_id)?;
        registry.ensure(spec, &mut |_, _| {})?;
        let dir = registry.dir(spec);
        let encoder = OrtSession::open(&dir.join("encoder-model.onnx"), 4)
            .context("loading Parakeet encoder")?;
        let decoder = OrtSession::open(&dir.join("decoder_joint-model.int8.onnx"), 4)
            .context("loading Parakeet decoder")?;
        let vocab = load_vocab(&dir.join("vocab.txt"))?;
        let blank = vocab
            .iter()
            .position(|token| token == "<blk>")
            .unwrap_or(8192);
        Ok(Self {
            encoder,
            decoder,
            vocab,
            blank,
            mel: Mel128::new(),
        })
    }

    fn decode_chunk(&self, chunk: &[f32], chunk_start: f64) -> Result<Vec<(usize, f64)>> {
        let (frame_major, frames) = self.mel.features(chunk);
        if frames == 0 {
            return Ok(Vec::new());
        }
        let mut features = vec![0.0f32; N_MELS * frames];
        for t in 0..frames {
            for m in 0..N_MELS {
                features[m * frames + t] = frame_major[t * N_MELS + m];
            }
        }
        let encoder = self.encoder.run_many(
            &[
                (
                    "audio_signal",
                    OrtInput::F32 {
                        shape: vec![1, N_MELS as i64, frames as i64],
                        data: features,
                    },
                ),
                (
                    "length",
                    OrtInput::I64 {
                        shape: vec![1],
                        data: vec![frames as i64],
                    },
                ),
            ],
            &["outputs", "encoded_lengths"],
        )?;
        let enc_out = encoder
            .first()
            .ok_or_else(|| anyhow!("Parakeet encoder returned no outputs"))?;
        let enc_lengths = encoder
            .get(1)
            .ok_or_else(|| anyhow!("Parakeet encoder returned no lengths"))?;
        let enc = enc_out.as_f32()?;
        let shape = &enc_out.shape;
        if shape.len() != 3 || shape[1] <= 0 || shape[2] <= 0 {
            bail!("unexpected Parakeet encoder shape {shape:?}");
        }
        let time = shape[2] as usize;
        let dim = shape[1] as usize;
        if enc.len() < dim * time {
            bail!("truncated Parakeet encoder output");
        }
        let enc_len = (enc_lengths
            .as_i64()?
            .first()
            .copied()
            .unwrap_or(time as i64) as usize)
            .min(time);

        let zero_states = vec![0.0f32; PRED_LAYERS * DECODER_HIDDEN];
        let mut state1 = zero_states.clone();
        let mut state2 = zero_states;
        let mut tokens = Vec::new();
        let mut t = 0usize;
        let mut emitted = 0usize;
        let mut previous = self.blank;
        let mut frame = vec![0.0f32; dim];
        while t < enc_len {
            for (channel, value) in frame.iter_mut().enumerate() {
                *value = enc[channel * time + t];
            }
            let result = self.decoder.run_many(
                &[
                    (
                        "encoder_outputs",
                        OrtInput::F32 {
                            shape: vec![1, dim as i64, 1],
                            data: frame.clone(),
                        },
                    ),
                    (
                        "targets",
                        OrtInput::I32 {
                            shape: vec![1, 1],
                            data: vec![previous as i32],
                        },
                    ),
                    (
                        "target_length",
                        OrtInput::I32 {
                            shape: vec![1],
                            data: vec![1],
                        },
                    ),
                    (
                        "input_states_1",
                        OrtInput::F32 {
                            shape: vec![PRED_LAYERS as i64, 1, DECODER_HIDDEN as i64],
                            data: state1.clone(),
                        },
                    ),
                    (
                        "input_states_2",
                        OrtInput::F32 {
                            shape: vec![PRED_LAYERS as i64, 1, DECODER_HIDDEN as i64],
                            data: state2.clone(),
                        },
                    ),
                ],
                &[
                    "outputs",
                    "output_states_1",
                    "output_states_2",
                    "duration_logits",
                ],
            )?;
            let logits = result[0].as_f32()?;
            let best = logits
                .iter()
                .take(self.vocab.len())
                .enumerate()
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(index, _)| index)
                .unwrap_or(self.blank);
            let duration = result[3].as_f32()?;
            let step = duration
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(index, _)| index)
                .unwrap_or(0);
            if best != self.blank {
                let states1 = result[1].as_f32()?;
                let states2 = result[2].as_f32()?;
                if states1.len() == state1.len() && states2.len() == state2.len() {
                    state1 = states1.to_vec();
                    state2 = states2.to_vec();
                }
                let timestamp = chunk_start + t as f64 * SUBSAMPLING as f64 * FRAME_STRIDE_SECONDS;
                tokens.push((best, timestamp));
                previous = best;
                emitted += 1;
            }
            if step > 0 {
                t += step;
                emitted = 0;
            } else if best == self.blank || emitted >= MAX_TOKENS_PER_STEP {
                t += 1;
                emitted = 0;
            }
        }
        Ok(tokens)
    }

    /// Transcribe 16 kHz mono audio. Parakeet has no prompt language control;
    /// explicit Indonesian is rejected.
    pub fn transcribe(&self, samples_16k: &[f32], language: Option<&str>) -> Result<Transcript> {
        let began = Instant::now();
        if samples_16k.is_empty() {
            return Ok(Transcript {
                segments: Vec::new(),
                elapsed_ms: 0.0,
                language: language.map(str::to_string),
            });
        }
        let mut starts = Vec::new();
        let mut pos = 0usize;
        while pos < samples_16k.len() {
            starts.push(pos);
            if pos + MAX_AUDIO_SAMPLES >= samples_16k.len() {
                break;
            }
            pos += MAX_AUDIO_SAMPLES - CHUNK_OVERLAP_SAMPLES;
        }
        let half_overlap = (CHUNK_OVERLAP_SAMPLES / 2) as f64 / SAMPLE_RATE as f64;
        let mut ids = Vec::new();
        for (index, start) in starts.iter().copied().enumerate() {
            let end = (start + MAX_AUDIO_SAMPLES).min(samples_16k.len());
            let chunk_start = start as f64 / SAMPLE_RATE as f64;
            let chunk_end = end as f64 / SAMPLE_RATE as f64;
            let tokens = self.decode_chunk(&samples_16k[start..end], chunk_start)?;
            let lo = if index > 0 {
                chunk_start + half_overlap
            } else {
                f64::NEG_INFINITY
            };
            let hi = if index + 1 < starts.len() {
                chunk_end - half_overlap
            } else {
                f64::INFINITY
            };
            for (token, timestamp) in tokens {
                if timestamp >= lo && timestamp < hi {
                    ids.push(token);
                }
            }
        }
        let text = self.decode_tokens(&ids);
        let duration_ms = (samples_16k.len() as u64 * 1000) / SAMPLE_RATE as u64;
        let segments = if text.is_empty() {
            Vec::new()
        } else {
            vec![TranscriptSegment {
                start_ms: 0,
                end_ms: duration_ms,
                text,
            }]
        };
        Ok(Transcript {
            segments,
            elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
            language: language.map(str::to_string),
        })
    }

    fn decode_tokens(&self, ids: &[usize]) -> String {
        let mut raw = String::new();
        for &id in ids {
            if let Some(token) = self.vocab.get(id) {
                raw.push_str(token);
            }
        }
        let spaced = raw.replace('▁', " ");
        let mut text = String::with_capacity(spaced.len());
        for ch in spaced.chars() {
            if ch.is_whitespace() {
                if !text.ends_with(' ') {
                    text.push(' ');
                }
            } else if matches!(ch, ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '}') {
                if text.ends_with(' ') {
                    text.pop();
                }
                text.push(ch);
            } else {
                text.push(ch);
            }
        }
        text.trim().to_string()
    }
}

fn load_vocab(path: &Path) -> Result<Vec<String>> {
    let raw = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut entries = Vec::new();
    let mut max = 0usize;
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(token) = parts.next() else {
            continue;
        };
        let Some(id) = parts.next().and_then(|id| id.parse::<usize>().ok()) else {
            continue;
        };
        max = max.max(id);
        entries.push((id, token.to_owned()));
    }
    let mut vocab = vec![String::new(); max + 1];
    for (id, token) in entries {
        vocab[id] = token;
    }
    Ok(vocab)
}

/// Whether the Parakeet Ultra model files are cached.
pub fn ready(registry: &ModelRegistry) -> bool {
    ready_model(registry, "parakeet-ultra")
}

/// Whether the Parakeet Redux model files are cached.
pub fn ready_redux(registry: &ModelRegistry) -> bool {
    ready_model(registry, "parakeet-redux")
}

fn ready_model(registry: &ModelRegistry, model_id: &str) -> bool {
    ModelRegistry::spec(model_id)
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

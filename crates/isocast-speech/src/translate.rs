//! Native OPUS-MT translation through ONNX Runtime with a Rust Unigram
//! tokenizer (no Python/transformers runtime).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::Value;

use crate::ort::{OrtInput, OrtSession};
use crate::registry::ModelRegistry;

/// Supported OPUS-MT directions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    EnId,
    IdEn,
}

impl Direction {
    pub fn parse(source: &str, target: &str) -> Result<Option<Self>> {
        if source == target {
            return Ok(None);
        }
        match (source, target) {
            ("en", "id") => Ok(Some(Self::EnId)),
            ("id", "en") => Ok(Some(Self::IdEn)),
            other => bail!("unsupported translation direction {:?}", other),
        }
    }

    pub fn subdir(self) -> &'static str {
        match self {
            Self::EnId => "opus-mt-en-id",
            Self::IdEn => "opus-mt-id-en",
        }
    }
}

struct Unigram {
    id_to_token: Vec<String>,
    scores: HashMap<String, f64>,
    token_to_id: HashMap<String, i64>,
    unknown_id: i64,
    min_score: f64,
    max_piece_chars: usize,
}

impl Unigram {
    fn load(path: &Path) -> Result<Self> {
        let json: Value = serde_json::from_str(
            &fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
        )?;
        let vocab = json["model"]["vocab"]
            .as_array()
            .ok_or_else(|| anyhow!("tokenizer.json has no model.vocab"))?;
        let mut id_to_token: Vec<String> = Vec::new();
        let mut scores = HashMap::new();
        let mut token_to_id = HashMap::new();
        for (index, entry) in vocab.iter().enumerate() {
            let pair = entry.as_array().ok_or_else(|| anyhow!("bad vocab entry"))?;
            let token = pair[0].as_str().unwrap_or_default().to_string();
            let score = pair[1].as_f64().unwrap_or(-100.0);
            if index >= id_to_token.len() {
                id_to_token.resize(index + 1, String::new());
            }
            id_to_token[index] = token.clone();
            token_to_id.insert(token.clone(), index as i64);
            scores.insert(token, score);
        }
        let mut max_piece_chars = 1;
        for token in scores.keys() {
            max_piece_chars = max_piece_chars.max(token.chars().count());
        }
        let unknown_id = json["model"]["unk_id"].as_i64().unwrap_or(1);
        // Added tokens (like <pad>) live outside model.vocab.
        if let Some(added) = json["added_tokens"].as_array() {
            for token in added {
                let id = token["id"].as_u64().unwrap_or(0) as usize;
                let content = token["content"].as_str().unwrap_or_default().to_string();
                if id >= id_to_token.len() {
                    id_to_token.resize(id + 1, String::new());
                }
                id_to_token[id] = content;
            }
        }
        let min_score = scores.values().copied().fold(0.0, f64::min);
        Ok(Self {
            id_to_token,
            scores,
            token_to_id,
            unknown_id,
            min_score,
            max_piece_chars,
        })
    }

    fn encode(&self, text: &str) -> Vec<i64> {
        let mut ids = Vec::new();
        for word in text.split_whitespace() {
            let piece = format!("▁{word}");
            let chars: Vec<char> = piece.chars().collect();
            let n = chars.len();
            let mut best = vec![f64::NEG_INFINITY; n + 1];
            let mut back: Vec<(usize, i64)> = vec![(0, self.unknown_id); n + 1];
            best[0] = 0.0;
            for start in 0..n {
                if !best[start].is_finite() {
                    continue;
                }
                let max_end = (start + self.max_piece_chars).min(n);
                for end in start + 1..=max_end {
                    let piece: String = chars[start..end].iter().collect();
                    let (id, score) = match self.scores.get(&piece) {
                        Some(score) => (
                            self.token_to_id
                                .get(&piece)
                                .copied()
                                .unwrap_or(self.unknown_id),
                            *score,
                        ),
                        None => (self.unknown_id, self.min_score - 10.0),
                    };
                    let candidate = best[start] + score;
                    if candidate > best[end] {
                        best[end] = candidate;
                        back[end] = (start, id);
                    }
                }
            }
            let mut at = n;
            let mut word_ids = Vec::new();
            while at > 0 {
                let (prev, id) = back[at];
                word_ids.push(id);
                at = prev;
            }
            word_ids.reverse();
            ids.extend(word_ids);
        }
        ids.push(0); // </s>
        ids
    }

    fn decode(&self, ids: &[i64]) -> String {
        let mut out = String::new();
        for &id in ids {
            if id == 0 {
                break;
            }
            if let Some(token) = self.id_to_token.get(id as usize) {
                out.push_str(token);
            }
        }
        out.replace('▁', " ").trim().to_string()
    }
}

/// A warm native OPUS-MT model pair.
pub struct OpusMt {
    direction: Direction,
    encoder: OrtSession,
    decoder: OrtSession,
    tokenizer: Unigram,
}

impl OpusMt {
    pub fn load(direction: Direction, registry: &ModelRegistry) -> Result<Self> {
        let prefix = match direction {
            Direction::EnId => "opus-mt-en-id",
            Direction::IdEn => "opus-mt-id-en",
        };
        let path = |suffix: &str| -> Result<PathBuf> {
            let id = format!("{prefix}-{suffix}");
            let spec = ModelRegistry::spec(&id)?;
            let path = registry.path(spec);
            if !path.is_file() || !registry.verify(spec).unwrap_or(false) {
                registry.ensure(spec, &mut |_, _| {})?;
            }
            Ok(path)
        };
        let encoder_path = path("encoder")?;
        let decoder_path = path("decoder")?;
        let tokenizer_path = path("tokenizer")?;
        let encoder = OrtSession::open(&encoder_path, 2)
            .with_context(|| format!("loading {}", encoder_path.display()))?;
        let decoder = OrtSession::open(&decoder_path, 2)
            .with_context(|| format!("loading {}", decoder_path.display()))?;
        let tokenizer = Unigram::load(&tokenizer_path)?;
        Ok(Self {
            direction,
            encoder,
            decoder,
            tokenizer,
        })
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// Translate text with greedy Marian decoding.
    pub fn translate(&self, text: &str) -> Result<String> {
        let source = self.tokenizer.encode(&text.to_lowercase());
        if source.is_empty() {
            return Ok(String::new());
        }
        let source_len = source.len() as i64;
        let mask = vec![1i64; source.len()];
        let encoder_output = self.encoder.run(
            &[
                (
                    "input_ids",
                    OrtInput::I64 {
                        shape: vec![1, source_len],
                        data: source.clone(),
                    },
                ),
                (
                    "attention_mask",
                    OrtInput::I64 {
                        shape: vec![1, source_len],
                        data: mask.clone(),
                    },
                ),
            ],
            "last_hidden_state",
        )?;
        let hidden_len = encoder_output.bytes.len() / 4;
        let hidden = encoder_output
            .as_f32()
            .context("encoder output is not float32")?
            .to_vec();
        if hidden.is_empty() {
            bail!("encoder returned no hidden states");
        }
        let _ = hidden_len;
        let d_model = encoder_output.shape.last().copied().unwrap_or(512).max(1) as usize;
        let mut decoder_ids = vec![54795i64]; // decoder_start_token_id (pad)
        let mut generated = Vec::new();
        let max_new = 128;
        for _ in 0..max_new {
            let dec_len = decoder_ids.len() as i64;
            let logits = self.decoder.run(
                &[
                    (
                        "input_ids",
                        OrtInput::I64 {
                            shape: vec![1, dec_len],
                            data: decoder_ids.clone(),
                        },
                    ),
                    (
                        "encoder_attention_mask",
                        OrtInput::I64 {
                            shape: vec![1, source_len],
                            data: mask.clone(),
                        },
                    ),
                    (
                        "encoder_hidden_states",
                        OrtInput::F32 {
                            shape: vec![1, source_len, d_model as i64],
                            data: hidden.clone(),
                        },
                    ),
                ],
                "logits",
            )?;
            let values = logits.as_f32()?;
            let vocab = logits.shape.last().copied().unwrap_or(0) as usize;
            if vocab == 0 || values.len() < vocab {
                bail!(
                    "decoder returned an unexpected logits shape {:?}",
                    logits.shape
                );
            }
            let last = &values[values.len() - vocab..];
            let mut best_id = 0i64;
            let mut best = f32::NEG_INFINITY;
            for (index, &score) in last.iter().enumerate() {
                if index == 54795 {
                    continue;
                }
                if score > best {
                    best = score;
                    best_id = index as i64;
                }
            }
            if best_id == 0 {
                break;
            }
            generated.push(best_id);
            decoder_ids.push(best_id);
        }
        Ok(self.tokenizer.decode(&generated))
    }
}

/// Convenience for translating once between language codes.
pub fn translate_text(
    source_language: &str,
    target_language: &str,
    text: &str,
    registry: &ModelRegistry,
) -> Result<String> {
    let Some(direction) = Direction::parse(source_language, target_language)? else {
        return Ok(text.to_string());
    };
    let model = OpusMt::load(direction, registry)?;
    model.translate(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_parses_supported_pairs() {
        assert_eq!(Direction::parse("en", "id").unwrap(), Some(Direction::EnId));
        assert_eq!(Direction::parse("en", "en").unwrap(), None);
        assert!(Direction::parse("en", "fr").is_err());
    }
}

//! Native ArboTTS synthesis (Apache-2.0 ONNX weights, MIT frontend rules)
//! through ONNX Runtime, emitting 48 kHz mono f32 PCM directly.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};

use crate::ort::{OrtInput, OrtSession};
use crate::registry::ModelRegistry;

const SAMPLE_RATE: u32 = 22_050;
const OUT_RATE: u32 = 48_000;
const MODEL_MAX_TOKENS: usize = 512;
const CLAUSE_PAUSE_SEC: f32 = 0.140;
const SENTENCE_PAUSE_SEC: f32 = 0.300;
const PEAK_TARGET: f32 = 0.85;

/// One of the open-weight ArboTTS voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArboVoice {
    Nina,
    Omar,
}

impl ArboVoice {
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim().to_lowercase().as_str() {
            "nina" | "nina-v3" | "female" | "damayanti" => Ok(Self::Nina),
            "omar" | "omar-v3" | "male" => Ok(Self::Omar),
            other => bail!("unsupported ArboTTS voice {other:?}; choose nina or omar"),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Nina => "arbotts-nina",
            Self::Omar => "arbotts-omar",
        }
    }

    pub fn config_filename(self) -> &'static str {
        match self {
            Self::Nina => "arbotts_v3_nina_fp32.onnx.json",
            Self::Omar => "arbotts_v3_omar_fp32.onnx.json",
        }
    }

    fn config_url(self) -> &'static str {
        match self {
            Self::Nina => {
                "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.0.0/arbotts_v3_nina_fp32.onnx.json"
            }
            Self::Omar => {
                "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.1.0/arbotts_v3_omar_fp32.onnx.json"
            }
        }
    }

    fn config_sha256(self) -> &'static str {
        match self {
            Self::Nina => "47c6130b488d67a73d9e3fe07c46f6909f8eb49973b1eb462b46d3a70474e456",
            Self::Omar => "5769b555c62bb40f27e24fffbda7f2ef87755c5cf4791ed2c343b9ca8fd2959d",
        }
    }

    fn noise_scale(self) -> f32 {
        match self {
            Self::Nina => 0.45,
            Self::Omar => 0.50,
        }
    }

    fn noise_w(self) -> f32 {
        match self {
            Self::Nina => 0.65,
            Self::Omar => 0.70,
        }
    }
}

/// Synthesized speech ready to schedule into a dub track.
#[derive(Debug, Clone)]
pub struct TtsAudio {
    /// Mono 48 kHz samples in [-1, 1].
    pub samples: Vec<f32>,
    pub elapsed_ms: f64,
}

/// A warm native ArboTTS voice.
pub struct ArboTts {
    voice: ArboVoice,
    session: OrtSession,
    id_map: HashMap<char, i64>,
}

impl ArboTts {
    /// Load a voice from the model registry, downloading the weights and
    /// config when missing. The returned session stays warm for reuse.
    pub fn load(voice: ArboVoice, registry: &ModelRegistry) -> Result<Self> {
        let spec = ModelRegistry::spec(voice.id())?;
        let model_path = registry.path(spec);
        if !model_path.is_file() {
            registry.ensure(spec, &mut |_, _| {})?;
        } else if !registry.verify(spec).unwrap_or(false) {
            registry.ensure(spec, &mut |_, _| {})?;
        }
        let config_path = ensure_config(voice, &model_path)?;
        let config: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(&config_path)
                .with_context(|| format!("reading {}", config_path.display()))?,
        )?;
        let mut id_map = HashMap::new();
        if let Some(map) = config.get("phoneme_id_map").and_then(|v| v.as_object()) {
            for (key, ids) in map {
                if let Some(id) = ids
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|v| v.as_i64())
                    && let Some(ch) = key.chars().next()
                {
                    id_map.insert(ch, id);
                }
            }
        }
        if id_map.is_empty() {
            bail!("{} has no phoneme_id_map", config_path.display());
        }
        let session = OrtSession::open(&model_path, 4)
            .with_context(|| format!("loading {}", model_path.display()))?;
        Ok(Self {
            voice,
            session,
            id_map,
        })
    }

    pub fn voice(&self) -> ArboVoice {
        self.voice
    }

    /// Synthesize speech at 48 kHz mono.
    pub fn synthesize(&mut self, text: &str, speed: f32) -> Result<TtsAudio> {
        let started = Instant::now();
        let cleaned = normalize_id_text(text);
        let chunks = split_chunks(&cleaned);
        if chunks.is_empty() {
            return Ok(TtsAudio {
                samples: Vec::new(),
                elapsed_ms: 0.0,
            });
        }
        let mut pieces = Vec::new();
        for (chunk, pause) in chunks {
            let ids = self.text_to_ids(&chunk)?;
            let mut piece = self.run_ids(&ids, speed.max(0.1))?;
            piece = trim_silence(&piece, -55.0, 45.0);
            piece = cosine_fade(&piece, 8.0);
            pieces.push((piece, pause));
        }
        let mut audio = Vec::new();
        for (index, (piece, pause)) in pieces.iter().enumerate() {
            audio.extend_from_slice(piece);
            if index + 1 < pieces.len() {
                let samples = (*pause * SAMPLE_RATE as f32).round() as usize;
                audio.extend(std::iter::repeat_n(0.0, samples));
            }
        }
        studio_cleanup(&mut audio);
        let peak = audio.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        if peak > 1e-6 {
            let gain = PEAK_TARGET / peak;
            audio.iter_mut().for_each(|s| *s *= gain);
        }
        let samples = resample_linear(&audio, SAMPLE_RATE, OUT_RATE);
        Ok(TtsAudio {
            samples,
            elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        })
    }

    fn run_ids(&self, ids: &[i64], speed: f32) -> Result<Vec<f32>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let len = ids.len() as i64;
        let input = OrtInput::I64 {
            shape: vec![1, len],
            data: ids.to_vec(),
        };
        let lengths = OrtInput::I64 {
            shape: vec![1],
            data: vec![len],
        };
        let scales = OrtInput::F32 {
            shape: vec![3],
            data: vec![
                self.voice.noise_scale(),
                1.0 / speed.max(0.1),
                self.voice.noise_w(),
            ],
        };
        let output = self.session.run(
            &[
                ("input", input),
                ("input_lengths", lengths),
                ("scales", scales),
            ],
            "output",
        )?;
        let samples = output.as_f32()?;
        Ok(samples.to_vec())
    }

    fn text_to_ids(&self, text: &str) -> Result<Vec<i64>> {
        let phonemes = id_text_to_phonemes(text);
        let mut ids = Vec::with_capacity(phonemes.len() + 8);
        ids.push(1);
        ids.push(0);
        for ch in phonemes.chars() {
            if let Some(id) = self.id_map.get(&ch) {
                ids.push(*id);
                ids.push(0);
            } else if ch.is_whitespace() {
                if let Some(id) = self.id_map.get(&' ') {
                    ids.push(*id);
                    ids.push(0);
                }
            }
        }
        ids.push(2);
        if ids.len() > MODEL_MAX_TOKENS {
            bail!("text is too long for one ArboTTS chunk");
        }
        Ok(ids)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex(&hasher.finalize()))
}

fn ensure_config(voice: ArboVoice, model_path: &Path) -> Result<PathBuf> {
    let config_path = model_path.with_file_name(voice.config_filename());
    if config_path.is_file()
        && sha256_file(&config_path)
            .map(|sha| sha.eq_ignore_ascii_case(voice.config_sha256()))
            .unwrap_or(false)
    {
        return Ok(config_path);
    }
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = config_path.with_extension("json.part");
    let mut response = ureq::get(voice.config_url())
        .call()
        .map_err(|err| anyhow!("downloading {}: {err}", voice.config_filename()))?;
    let mut reader = response.body_mut().as_reader();
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|err| anyhow!("downloading {}: {err}", voice.config_filename()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual = hex(&hasher.finalize());
    if !actual.eq_ignore_ascii_case(voice.config_sha256()) {
        bail!(
            "{} checksum mismatch: got {actual}, expected {}",
            voice.config_filename(),
            voice.config_sha256()
        );
    }
    let mut file = fs::File::create(&partial)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&partial, &config_path)?;
    Ok(config_path)
}

/// Split text into sentence/clause chunks up to 18 words, as the ArboTTS
/// Python helper did, pairing each piece with its trailing pause.
pub fn split_chunks(text: &str) -> Vec<(String, f32)> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut sentences = Vec::new();
    let mut current = String::new();
    for ch in cleaned.chars() {
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                sentences.push(trimmed.to_string());
            }
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_string());
    }
    let mut chunks = Vec::new();
    for sentence in sentences
        .into_iter()
        .flat_map(|s| s.split('\n').map(str::to_string).collect::<Vec<_>>())
    {
        let sentence = sentence.trim().to_string();
        if sentence.is_empty() {
            continue;
        }
        let words: Vec<&str> = sentence.split_whitespace().collect();
        if words.len() <= 18 {
            chunks.push((sentence, SENTENCE_PAUSE_SEC));
            continue;
        }
        let clauses: Vec<String> = sentence
            .split_inclusive(|c| matches!(c, ',' | ';' | ':'))
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        let clauses = if clauses.is_empty() {
            vec![sentence.clone()]
        } else {
            clauses
        };
        let total = clauses.len();
        for (index, clause) in clauses.into_iter().enumerate() {
            let pause = if index + 1 == total {
                SENTENCE_PAUSE_SEC
            } else {
                CLAUSE_PAUSE_SEC
            };
            let words: Vec<&str> = clause.split_whitespace().collect();
            if words.len() <= 18 {
                chunks.push((clause, pause));
                continue;
            }
            for (slice_index, slice) in words.chunks(18).enumerate() {
                let piece_pause = if (slice_index + 1) * 18 >= words.len() {
                    pause
                } else {
                    CLAUSE_PAUSE_SEC
                };
                chunks.push((slice.join(" "), piece_pause));
            }
        }
    }
    chunks
}

fn trim_silence(audio: &[f32], threshold_db: f32, margin_ms: f32) -> Vec<f32> {
    if audio.is_empty() {
        return Vec::new();
    }
    let threshold = 10f32.powf(threshold_db / 20.0);
    let Some(first) = audio.iter().position(|s| s.abs() >= threshold) else {
        return audio.to_vec();
    };
    let last = audio
        .iter()
        .rposition(|s| s.abs() >= threshold)
        .unwrap_or(first);
    let margin = (SAMPLE_RATE as f32 * margin_ms / 1000.0).round() as usize;
    let start = first.saturating_sub(margin);
    let end = (last + 1 + margin).min(audio.len());
    audio[start..end].to_vec()
}

fn cosine_fade(audio: &[f32], fade_ms: f32) -> Vec<f32> {
    let mut out = audio.to_vec();
    let count = ((SAMPLE_RATE as f32 * fade_ms / 1000.0).round() as usize).min(out.len() / 2);
    if count == 0 {
        return out;
    }
    for i in 0..count {
        let ramp = 0.5 * (1.0 - (std::f32::consts::PI * (i + 1) as f32 / count as f32).cos());
        out[i] *= ramp;
        let end = out.len() - 1 - i;
        out[end] *= ramp;
    }
    out
}

fn studio_cleanup(audio: &mut [f32]) {
    if audio.is_empty() {
        return;
    }
    let mean = audio.iter().sum::<f32>() / audio.len() as f32;
    audio.iter_mut().for_each(|s| *s -= mean);
    let high = biquad_highpass(audio, 65.0, 2);
    let presence = biquad_highpass(audio, 3500.0, 1);
    for (dst, (h, p)) in audio.iter_mut().zip(high.into_iter().zip(presence)) {
        *dst = (h + 0.10 * p).clamp(-4.0, 4.0);
    }
}

fn biquad_highpass(audio: &[f32], cutoff: f32, order: u8) -> Vec<f32> {
    let mut out = audio.to_vec();
    for _ in 0..order {
        let w0 = 2.0 * std::f32::consts::PI * cutoff / SAMPLE_RATE as f32;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / std::f32::consts::SQRT_2;
        let a0 = 1.0 + alpha;
        let b0 = ((1.0 + cos) / 2.0) / a0;
        let b1 = -(1.0 + cos) / a0;
        let b2 = ((1.0 + cos) / 2.0) / a0;
        let a1 = (-2.0 * cos) / a0;
        let a2 = (1.0 - alpha) / a0;
        let mut z1 = 0.0f32;
        let mut z2 = 0.0f32;
        for sample in out.iter_mut() {
            let x = *sample;
            let y = b0 * x + z1;
            z1 = b1 * x - a1 * y + z2;
            z2 = b2 * x - a2 * y;
            *sample = y;
        }
    }
    out
}

fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if input.is_empty() || from == to {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let count = ((input.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let pos = i as f64 * ratio;
        let index = pos.floor() as usize;
        let frac = (pos - index as f64) as f32;
        let a = input.get(index).copied().unwrap_or(0.0);
        let b = input.get(index + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Simple Indonesian text normalizer for speech synthesis.
pub fn normalize_id_text(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        let word = word
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, '.' | ',' | '!' | '?' | '-' | ':' | ';'))
            .collect::<String>();
        if word.is_empty() {
            continue;
        }
        out.push_str(&word);
        out.push(' ');
    }
    out.trim().to_string()
}

const KNOWN_TALING: &[&str] = &[
    "bebek", "meja", "sore", "capek", "sate", "tempe", "lele", "tante", "nenek", "kakek", "kolega",
    "model", "modern", "konser", "paket", "tiket", "presiden", "hotel", "kafe", "periode", "tema",
    "teks", "pesta", "desa", "daerah", "merah", "lewat", "pena", "belok", "tenda", "level",
    "elemen",
];

const PEPET_PREFIXES: &[&str] = &[
    "ber", "bel", "be", "men", "mem", "meng", "me", "per", "pel", "pe", "ter", "te", "se", "ke",
];

fn id_word_to_phonemes(word: &str) -> String {
    let original = word.to_lowercase();
    let mut w = original.clone();
    if w.ends_with('k') && w.chars().count() > 2 {
        w.truncate(w.len() - 1);
        w.push('ʔ');
    }
    w = w.replace("ng", "ŋ");
    w = w.replace("ny", "ɲ");
    w = w.replace("sy", "ʃ");
    w = w.replace("kh", "x");
    w = w.replace("ai", "aj");
    w = w.replace("au", "aw");
    w = w.replace("oi", "oj");
    if KNOWN_TALING.contains(&original.as_str()) {
        return w;
    }
    let mut chars: Vec<char> = w.chars().collect();
    if let Some(prefix) = PEPET_PREFIXES
        .iter()
        .find(|prefix| original.starts_with(**prefix))
    {
        if let Some(index) = prefix.chars().position(|c| c == 'e')
            && index < chars.len()
        {
            chars[index] = 'ə';
        }
    }
    for ch in &mut chars {
        if *ch == 'e' {
            *ch = 'ə';
        }
    }
    chars.into_iter().collect()
}

fn en_word_to_phonemes(word: &str) -> String {
    let rules = [
        ("the", "ðə"),
        ("is", "ɪz"),
        ("are", "ɑr"),
        ("and", "ænd"),
        ("to", "tu"),
        ("of", "əv"),
        ("in", "ɪn"),
        ("that", "ðæt"),
        ("it", "ɪt"),
        ("for", "fɔr"),
        ("on", "ɑn"),
        ("with", "wɪð"),
        ("as", "æz"),
        ("at", "æt"),
        ("by", "baɪ"),
        ("this", "ðɪs"),
        ("fast", "fæst"),
        ("speech", "spitʃ"),
        ("clear", "klɪr"),
        ("natural", "nætʃərəl"),
        ("intelligence", "ɪntɛlɪdʒəns"),
        ("artificial", "ɑrtəfɪʃəl"),
        ("model", "mɑdəl"),
    ];
    let lower = word.to_lowercase();
    for (key, value) in rules {
        if lower == key {
            return value.into();
        }
    }
    lower
}

/// Convert Indonesian text to an IPA-like phoneme string compatible with
/// the ArboTTS phoneme table.
pub fn id_text_to_phonemes(text: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '\'' {
            word.push(ch);
        } else {
            if !word.is_empty() {
                if word.chars().all(|c| c.is_ascii_alphabetic() || c == '\'') {
                    out.push_str(&id_word_to_phonemes(&word));
                } else {
                    out.push_str(&en_word_to_phonemes(&word));
                }
                word.clear();
            }
            out.push(ch);
        }
    }
    if !word.is_empty() {
        if word.chars().all(|c| c.is_ascii_alphabetic() || c == '\'') {
            out.push_str(&id_word_to_phonemes(&word));
        } else {
            out.push_str(&en_word_to_phonemes(&word));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_split_long_text_and_indonesian_phonemes_use_pepet() {
        let chunks = split_chunks("Bab pertama Kejadian.");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].0, "Bab pertama Kejadian.");
        let phon = id_text_to_phonemes("Bab pertama Kejadian.");
        assert!(phon.contains('ə'), "{phon}");
        let long = (0..40)
            .map(|i| format!("kata{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(split_chunks(&long).len() > 1);
    }

    #[test]
    fn voice_aliases_resolve() {
        assert_eq!(ArboVoice::parse("nina").unwrap(), ArboVoice::Nina);
        assert_eq!(ArboVoice::parse("omar-v3").unwrap(), ArboVoice::Omar);
        assert!(ArboVoice::parse("unknown").is_err());
    }
}

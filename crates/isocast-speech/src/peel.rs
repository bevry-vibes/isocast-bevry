//! Peel Listen 1 English ASR through ONNX Runtime.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::asr::{Transcript, TranscriptSegment};
use crate::ort::{OrtInput, OrtOutput, OrtSession};
use crate::registry::ModelRegistry;

const SAMPLE_RATE: usize = 16_000;
const FRAME_LEN: usize = 400;
const FRAME_SHIFT: usize = 160;
const FFT_LEN: usize = 512;
const MEL_BINS: usize = 80;
const VOCAB: usize = 500;

pub(crate) struct Fft {
    bit_reverse: [usize; FFT_LEN],
    cos: [f64; FFT_LEN / 2],
    sin: [f64; FFT_LEN / 2],
}

impl Fft {
    pub(crate) fn new() -> Self {
        let bits = FFT_LEN.trailing_zeros();
        let mut bit_reverse = [0usize; FFT_LEN];
        for (i, slot) in bit_reverse.iter_mut().enumerate() {
            *slot = i.reverse_bits() >> (usize::BITS - bits);
        }
        let mut cos = [0.0f64; FFT_LEN / 2];
        let mut sin = [0.0f64; FFT_LEN / 2];
        for (k, (c, s)) in cos.iter_mut().zip(sin.iter_mut()).enumerate() {
            let angle = -2.0 * std::f64::consts::PI * k as f64 / FFT_LEN as f64;
            *c = angle.cos();
            *s = angle.sin();
        }
        Self {
            bit_reverse,
            cos,
            sin,
        }
    }

    pub(crate) fn forward(&self, re: &mut [f64; FFT_LEN], im: &mut [f64; FFT_LEN]) {
        for (i, &j) in self.bit_reverse.iter().enumerate() {
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2usize;
        while len <= FFT_LEN {
            let half = len / 2;
            let step = FFT_LEN / len;
            let mut start = 0usize;
            while start < FFT_LEN {
                for k in 0..half {
                    let twiddle = k * step;
                    let wr = self.cos[twiddle];
                    let wi = self.sin[twiddle];
                    let i = start + k;
                    let j = i + half;
                    let tr = re[j] * wr - im[j] * wi;
                    let ti = re[j] * wi + im[j] * wr;
                    re[j] = re[i] - tr;
                    im[j] = im[i] - ti;
                    re[i] += tr;
                    im[i] += ti;
                }
                start += len;
            }
            len <<= 1;
        }
    }
}

fn mel(freq: f32) -> f32 {
    1127.0 * (1.0 + freq / 700.0).ln()
}

struct FeatureExtractor {
    window: [f32; FRAME_LEN],
    mel_banks: Vec<Vec<f32>>,
    fft: Fft,
}

impl FeatureExtractor {
    fn new() -> Self {
        let mut window = [0.0f32; FRAME_LEN];
        for (i, value) in window.iter_mut().enumerate() {
            let angle = 2.0 * std::f32::consts::PI * i as f32 / (FRAME_LEN - 1) as f32;
            *value = (0.5 - 0.5 * angle.cos()).powf(0.85);
        }
        let low = mel(20.0);
        let high = mel(SAMPLE_RATE as f32 / 2.0 - 400.0);
        let delta = (high - low) / (MEL_BINS + 1) as f32;
        let fft_bin_width = SAMPLE_RATE as f32 / FFT_LEN as f32;
        let mut mel_banks = Vec::with_capacity(MEL_BINS);
        for bin in 0..MEL_BINS {
            let left = low + bin as f32 * delta;
            let center = low + (bin + 1) as f32 * delta;
            let right = low + (bin + 2) as f32 * delta;
            let mut weights = vec![0.0f32; FFT_LEN / 2];
            for (i, weight) in weights.iter_mut().enumerate() {
                let m = mel(fft_bin_width * i as f32);
                if m > left && m < right {
                    *weight = if m <= center {
                        (m - left) / (center - left)
                    } else {
                        (right - m) / (right - center)
                    };
                }
            }
            mel_banks.push(weights);
        }
        Self {
            window,
            mel_banks,
            fft: Fft::new(),
        }
    }

    fn features(&self, samples: &[f32]) -> Vec<f32> {
        let n = samples.len();
        if n == 0 {
            return Vec::new();
        }
        let frames = (n + FRAME_SHIFT / 2) / FRAME_SHIFT;
        let mut out = vec![0.0f32; frames * MEL_BINS];
        for frame_index in 0..frames {
            let start =
                (frame_index * FRAME_SHIFT + FRAME_SHIFT / 2) as isize - (FRAME_LEN / 2) as isize;
            let mut frame = [0.0f32; FRAME_LEN];
            for (s, value) in frame.iter_mut().enumerate() {
                let mut idx = start + s as isize;
                while idx < 0 || idx >= n as isize {
                    if idx < 0 {
                        idx = -idx - 1;
                    } else {
                        idx = 2 * n as isize - 1 - idx;
                    }
                }
                *value = samples[idx as usize];
            }
            let mean = frame.iter().sum::<f32>() / FRAME_LEN as f32;
            for value in &mut frame {
                *value -= mean;
            }
            for i in (1..FRAME_LEN).rev() {
                frame[i] -= 0.97 * frame[i - 1];
            }
            frame[0] -= 0.97 * frame[0];
            for (value, window) in frame.iter_mut().zip(self.window.iter()) {
                *value *= window;
            }
            let mut re = [0.0f64; FFT_LEN];
            let mut im = [0.0f64; FFT_LEN];
            for (i, value) in frame.iter().enumerate() {
                re[i] = *value as f64;
            }
            self.fft.forward(&mut re, &mut im);
            let power: Vec<f32> = (0..FFT_LEN / 2)
                .map(|i| (re[i] * re[i] + im[i] * im[i]) as f32)
                .collect();
            let row = &mut out[frame_index * MEL_BINS..(frame_index + 1) * MEL_BINS];
            for (bin, weights) in self.mel_banks.iter().enumerate() {
                let mut energy = 0.0f32;
                for (p, w) in power.iter().zip(weights.iter()) {
                    energy += *p * *w;
                }
                row[bin] = energy.max(f32::EPSILON).ln();
            }
        }
        out
    }
}

/// Loaded Peel Listen 1 English ASR model.
pub struct PeelAsr {
    encoder: OrtSession,
    decoder: OrtSession,
    joiner: OrtSession,
    tokens: Vec<String>,
    unk: usize,
    features: FeatureExtractor,
}

impl PeelAsr {
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        let spec = ModelRegistry::spec("peel-listen-1")?;
        registry.ensure(spec, &mut |_, _| {})?;
        let dir = registry.dir(spec);
        let encoder =
            OrtSession::open(&dir.join("encoder.int8.onnx"), 4).context("loading Peel encoder")?;
        let decoder =
            OrtSession::open(&dir.join("decoder.int8.onnx"), 4).context("loading Peel decoder")?;
        let joiner =
            OrtSession::open(&dir.join("joiner.int8.onnx"), 4).context("loading Peel joiner")?;
        let tokens = load_tokens(&dir.join("tokens.txt"))?;
        let unk = tokens
            .iter()
            .position(|token| token == "<unk>")
            .unwrap_or(7);
        Ok(Self {
            encoder,
            decoder,
            joiner,
            tokens,
            unk,
            features: FeatureExtractor::new(),
        })
    }

    fn run_decoder(&self, tokens: &[i64]) -> Result<Vec<f32>> {
        let output = self.decoder.run(
            &[(
                "y",
                OrtInput::I64 {
                    shape: vec![1, 3],
                    data: tokens.to_vec(),
                },
            )],
            "decoder_out",
        )?;
        Ok(output.as_f32()?.to_vec())
    }

    fn transcribe_chunk(&self, samples: &[f32]) -> Result<String> {
        let mut padded = samples.to_vec();
        if padded.len() < SAMPLE_RATE {
            padded.resize(SAMPLE_RATE, 0.0);
        }
        let features = self.features.features(&padded);
        let frames = features.len() / MEL_BINS;
        if frames == 0 {
            return Ok(String::new());
        }
        let encoder = self.encoder.run_many(
            &[
                (
                    "x",
                    OrtInput::F32 {
                        shape: vec![1, frames as i64, MEL_BINS as i64],
                        data: features,
                    },
                ),
                (
                    "x_lens",
                    OrtInput::I64 {
                        shape: vec![1],
                        data: vec![frames as i64],
                    },
                ),
            ],
            &["encoder_out", "encoder_out_lens"],
        )?;
        let enc_out: &OrtOutput = encoder
            .first()
            .ok_or_else(|| anyhow!("Peel encoder returned no output"))?;
        let enc_lens = encoder
            .get(1)
            .ok_or_else(|| anyhow!("Peel encoder returned no lengths"))?;
        let enc = enc_out.as_f32()?;
        let shape = &enc_out.shape;
        if shape.len() != 3 || shape[2] <= 0 {
            bail!("unexpected Peel encoder output shape {shape:?}");
        }
        let dim = shape[2] as usize;
        let time = (shape[1] as usize).min(enc.len() / dim);
        let lengths = enc_lens.as_i64()?;
        let length = (lengths.first().copied().unwrap_or(time as i64) as usize).min(time);
        let mut history = vec![-1i64, -1, 0];
        let mut decoder_out = self.run_decoder(&history)?;
        let mut emitted = Vec::new();
        for step in 0..length {
            let frame = &enc[step * dim..(step + 1) * dim];
            let logits = self.joiner.run(
                &[
                    (
                        "encoder_out",
                        OrtInput::F32 {
                            shape: vec![1, dim as i64],
                            data: frame.to_vec(),
                        },
                    ),
                    (
                        "decoder_out",
                        OrtInput::F32 {
                            shape: vec![1, decoder_out.len() as i64],
                            data: decoder_out.clone(),
                        },
                    ),
                ],
                "logit",
            )?;
            let logits = logits.as_f32()?;
            let limit = VOCAB.min(logits.len());
            let mut best = 0usize;
            let mut best_value = f32::NEG_INFINITY;
            for (i, value) in logits[..limit].iter().enumerate() {
                if *value > best_value {
                    best_value = *value;
                    best = i;
                }
            }
            if best != 0 && best != self.unk {
                emitted.push(best);
                history.remove(0);
                history.push(best as i64);
                decoder_out = self.run_decoder(&history)?;
            }
        }
        let mut raw = String::new();
        for id in emitted {
            if let Some(token) = self.tokens.get(id) {
                raw.push_str(token);
            }
        }
        Ok(tidy(&raw.replace('\u{2581}', " ")))
    }

    pub fn transcribe(&self, samples_16k: &[f32]) -> Result<Transcript> {
        let began = std::time::Instant::now();
        if samples_16k.is_empty() {
            return Ok(Transcript {
                segments: Vec::new(),
                elapsed_ms: 0.0,
                language: Some("en".into()),
            });
        }
        let mut texts = Vec::new();
        let mut rest = samples_16k;
        // Keep pieces under 25 s like Peel Listen 1's own chunker, cutting at
        // the quietest point between 15 s and 25 s.
        while rest.len() > 25 * SAMPLE_RATE {
            let shortest = 15 * SAMPLE_RATE;
            let longest = 25 * SAMPLE_RATE;
            let step = SAMPLE_RATE / 5;
            let window = &rest[shortest..longest];
            let mut best_pos = shortest;
            let mut best_energy = f64::INFINITY;
            let mut pos = 0usize;
            while pos + step <= window.len() {
                let energy: f64 = window[pos..pos + step]
                    .iter()
                    .map(|s| (*s as f64) * (*s as f64))
                    .sum();
                if energy < best_energy {
                    best_energy = energy;
                    best_pos = shortest + pos + step / 2;
                }
                pos += step / 2;
            }
            texts.push(self.transcribe_chunk(&rest[..best_pos])?);
            rest = &rest[best_pos..];
        }
        if !rest.is_empty() {
            texts.push(self.transcribe_chunk(rest)?);
        }
        let text = texts
            .into_iter()
            .map(|part| part.trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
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
            language: Some("en".into()),
        })
    }
}

fn load_tokens(path: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut tokens = vec![String::new(); VOCAB];
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        let Some((symbol, id)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(id) = id.trim().parse::<usize>() else {
            continue;
        };
        if id < tokens.len() {
            tokens[id] = symbol.trim_end().to_owned();
        }
    }
    Ok(tokens)
}

fn tidy(raw: &str) -> String {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            let mut marker = String::from(ch);
            for next in chars.by_ref() {
                marker.push(next);
                if next == '>' {
                    break;
                }
            }
            words.push(marker);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    let mut out: Vec<String> = Vec::new();
    for word in words {
        if word == "<cap>" {
            if let Some(last) = out.last_mut()
                && let Some(pos) = last.find(|c: char| c.is_ascii_lowercase())
            {
                let mut chars: Vec<char> = last.chars().collect();
                // find byte-to-char index for ASCII lowercase
                let byte_prefix = last[..pos].chars().count();
                chars[byte_prefix] = chars[byte_prefix].to_ascii_uppercase();
                *last = chars.into_iter().collect();
            }
        } else if word == "<upp>" {
            if let Some(last) = out.last_mut() {
                *last = last.to_uppercase();
            }
        } else if matches!(word.as_str(), "<.>" | "<,>" | "<?>") {
            if let Some(last) = out.last_mut() {
                last.push(word.chars().nth(1).unwrap_or(' '));
            }
        } else if !matches!(word.as_str(), "<unk>" | "<cap>" | "<upp>")
            && !word.starts_with("<sos/eos>")
            && !word.starts_with("<blk>")
        {
            out.push(word);
        }
    }
    out.join(" ")
}

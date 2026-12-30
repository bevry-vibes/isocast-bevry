//! Kirinki-110M English ASR through ONNX Runtime.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::asr::{Transcript, TranscriptSegment};
use crate::ort::{OrtInput, OrtSession};
use crate::peel::Fft;
use crate::registry::ModelRegistry;

const SAMPLE_RATE: usize = 16_000;
const MAX_AUDIO_SAMPLES: usize = 240_000;
const CHUNK_OVERLAP_SAMPLES: usize = 32_000;
const CHUNK_STEP_SAMPLES: usize = MAX_AUDIO_SAMPLES - CHUNK_OVERLAP_SAMPLES;
const FRAME_DURATION_SECONDS: f64 = 0.08;
const BLANK_ID: i32 = 1024;
const DECODER_HIDDEN: usize = 640;
const MAX_SYMBOLS_PER_STEP: usize = 10;
const MEL_BINS: usize = 80;
const N_FFT: usize = 512;
const WIN_LENGTH: usize = 400;
const HOP_LENGTH: usize = 160;
const WIN_PAD: usize = 56;
const LOG_ZERO_GUARD: f32 = 5.960_464_5e-8;
const NORM_EPS: f32 = 1e-5;

fn reflect_index(index: isize, n: usize) -> usize {
    if n <= 1 {
        return 0;
    }
    let period = 2 * (n as isize - 1);
    let mut value = index % period;
    if value < 0 {
        value += period;
    }
    if value >= n as isize {
        value = period - value;
    }
    value as usize
}

struct MelFrontend {
    fb: Vec<f32>,
    window: Vec<f32>,
    fft: Fft,
}

impl MelFrontend {
    fn load(dir: &Path) -> Result<Self> {
        let fb = fs::read(dir.join("fb.bin")).context("reading Kirinki fb.bin")?;
        let window = fs::read(dir.join("window.bin")).context("reading Kirinki window.bin")?;
        if fb.len() != MEL_BINS * (N_FFT / 2 + 1) * 4 {
            bail!("unexpected Kirinki fb.bin size {}", fb.len());
        }
        if window.len() != WIN_LENGTH * 4 {
            bail!("unexpected Kirinki window.bin size {}", window.len());
        }
        let floats = |bytes: &[u8]| -> Vec<f32> {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|chunk| f32::from_le_bytes(*chunk))
                .collect()
        };
        Ok(Self {
            fb: floats(&fb),
            window: floats(&window),
            fft: Fft::new(),
        })
    }

    fn features(&self, samples: &[f32]) -> Vec<f32> {
        let n = samples.len();
        if n == 0 {
            return Vec::new();
        }
        let mut pre = vec![0.0f32; n];
        pre[0] = samples[0];
        for i in 1..n {
            pre[i] = samples[i] - 0.97 * samples[i - 1];
        }
        let pad = N_FFT / 2;
        let mut padded = vec![0.0f32; n + 2 * pad];
        padded[pad..pad + n].copy_from_slice(&pre);
        if n > 1 {
            for i in 0..pad {
                let left_src = pad as isize - i as isize;
                padded[i] = pre[reflect_index(left_src, n)];
                let right_src = n as isize - 2 - i as isize;
                padded[pad + n + i] = pre[reflect_index(right_src, n)];
            }
        } else {
            padded[..pad].fill(pre[0]);
            padded[pad + n..].fill(pre[0]);
        }
        let t_mel = 1 + n / HOP_LENGTH;
        let n_bins = N_FFT / 2 + 1;
        let mut log_mel = vec![0.0f32; MEL_BINS * t_mel];
        let mut re = [0.0f64; N_FFT];
        let mut im = [0.0f64; N_FFT];
        let mut power = vec![0.0f32; n_bins];
        for t in 0..t_mel {
            let start = t * HOP_LENGTH;
            re.fill(0.0);
            im.fill(0.0);
            for i in 0..WIN_LENGTH {
                re[WIN_PAD + i] = (padded[start + WIN_PAD + i] * self.window[i]) as f64;
            }
            self.fft.forward(&mut re, &mut im);
            for (k, value) in power.iter_mut().enumerate() {
                *value = (re[k] * re[k] + im[k] * im[k]) as f32;
            }
            for m in 0..MEL_BINS {
                let weights = &self.fb[m * n_bins..(m + 1) * n_bins];
                let mut energy = 0.0f32;
                for (value, weight) in power.iter().zip(weights.iter()) {
                    energy += *value * *weight;
                }
                log_mel[m * t_mel + t] = (energy + LOG_ZERO_GUARD).ln();
            }
        }
        let denom_mean = t_mel.max(1) as f64;
        let denom_var = t_mel.saturating_sub(1).max(1) as f64;
        let mut out = vec![0.0f32; t_mel * MEL_BINS];
        for m in 0..MEL_BINS {
            let row = &log_mel[m * t_mel..(m + 1) * t_mel];
            let sum: f64 = row.iter().map(|value| *value as f64).sum();
            let mean = (sum / denom_mean) as f32;
            let vsum: f64 = row
                .iter()
                .map(|value| {
                    let diff = (*value as f64) - mean as f64;
                    diff * diff
                })
                .sum();
            let std_v = ((vsum / denom_var) as f32).sqrt();
            let inv_std = 1.0 / (std_v + NORM_EPS);
            for (t, value) in row.iter().enumerate() {
                out[t * MEL_BINS + m] = (*value - mean) * inv_std;
            }
        }
        out
    }
}

/// Loaded Kirinki-110M English ASR model.
pub struct KirinkiAsr {
    encoder: OrtSession,
    decoder: OrtSession,
    joiner: OrtSession,
    vocab: Vec<String>,
    frontend: MelFrontend,
}

impl KirinkiAsr {
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        let spec = ModelRegistry::spec("kirinki-110m")?;
        registry.ensure(spec, &mut |_, _| {})?;
        let dir = registry.dir(spec);
        let encoder = OrtSession::open(&dir.join("encoder.int8.onnx"), 4)
            .context("loading Kirinki encoder")?;
        let decoder =
            OrtSession::open(&dir.join("decoder.onnx"), 4).context("loading Kirinki decoder")?;
        let joiner = OrtSession::open(&dir.join("joint_decision.onnx"), 4)
            .context("loading Kirinki joint")?;
        let vocab = load_vocab(&dir.join("parakeet_vocab.json"))?;
        let frontend = MelFrontend::load(&dir)?;
        Ok(Self {
            encoder,
            decoder,
            joiner,
            vocab,
            frontend,
        })
    }

    fn decode_chunk(&self, chunk: &[f32], chunk_start: f64) -> Result<Vec<(i32, f64)>> {
        let feats = self.frontend.features(chunk);
        let frames = feats.len() / MEL_BINS;
        if frames == 0 {
            return Ok(Vec::new());
        }
        let mut transposed = vec![0.0f32; MEL_BINS * frames];
        for t in 0..frames {
            for m in 0..MEL_BINS {
                transposed[m * frames + t] = feats[t * MEL_BINS + m];
            }
        }
        let encoder = self.encoder.run_many(
            &[
                (
                    "audio_signal",
                    OrtInput::F32 {
                        shape: vec![1, MEL_BINS as i64, frames as i64],
                        data: transposed,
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
            .ok_or_else(|| anyhow!("Kirinki encoder returned no output"))?;
        let enc_lengths = encoder
            .get(1)
            .ok_or_else(|| anyhow!("Kirinki encoder returned no lengths"))?;
        let enc = enc_out.as_f32()?;
        let shape = &enc_out.shape;
        if shape.len() != 3 || shape[1] <= 0 || shape[2] <= 0 {
            bail!("unexpected Kirinki encoder shape {shape:?}");
        }
        let time = shape[2] as usize;
        let dim = shape[1] as usize;
        if enc.len() < dim * time {
            bail!("truncated Kirinki encoder output");
        }
        let enc_len = (enc_lengths
            .as_i64()?
            .first()
            .copied()
            .unwrap_or(time as i64) as usize)
            .min(time);
        let zeros = vec![0.0f32; DECODER_HIDDEN];
        let decoder = self.decoder.run_many(
            &[
                (
                    "targets",
                    OrtInput::I32 {
                        shape: vec![1, 1],
                        data: vec![BLANK_ID],
                    },
                ),
                (
                    "h_in",
                    OrtInput::F32 {
                        shape: vec![1, 1, DECODER_HIDDEN as i64],
                        data: zeros.clone(),
                    },
                ),
                (
                    "c_in",
                    OrtInput::F32 {
                        shape: vec![1, 1, DECODER_HIDDEN as i64],
                        data: zeros.clone(),
                    },
                ),
            ],
            &["decoder", "h_out", "c_out"],
        )?;
        let mut dec_step = decoder[0].as_f32()?.to_vec();
        let mut h_state = zeros.clone();
        let mut c_state = zeros;
        let mut tokens = Vec::new();
        let mut t = 0usize;
        let mut emitted_at_t = 0usize;
        let mut step_frame = vec![0.0f32; dim];
        while t < enc_len {
            for (channel, value) in step_frame.iter_mut().enumerate() {
                *value = enc[channel * time + t];
            }
            let joint = self.joiner.run_many(
                &[
                    (
                        "encoder_step",
                        OrtInput::F32 {
                            shape: vec![1, dim as i64, 1],
                            data: step_frame.clone(),
                        },
                    ),
                    (
                        "decoder_step",
                        OrtInput::F32 {
                            shape: vec![1, DECODER_HIDDEN as i64, 1],
                            data: dec_step.clone(),
                        },
                    ),
                ],
                &["token_id", "token_prob", "duration"],
            )?;
            let token = joint[0].as_i32()?.first().copied().unwrap_or(BLANK_ID);
            let duration = joint[2].as_i32()?.first().copied().unwrap_or(1).max(0) as usize;
            if token == BLANK_ID {
                t += duration.max(1);
                emitted_at_t = 0;
            } else {
                tokens.push((token, chunk_start + t as f64 * FRAME_DURATION_SECONDS));
                let decoded = self.decoder.run_many(
                    &[
                        (
                            "targets",
                            OrtInput::I32 {
                                shape: vec![1, 1],
                                data: vec![token],
                            },
                        ),
                        (
                            "h_in",
                            OrtInput::F32 {
                                shape: vec![1, 1, DECODER_HIDDEN as i64],
                                data: h_state,
                            },
                        ),
                        (
                            "c_in",
                            OrtInput::F32 {
                                shape: vec![1, 1, DECODER_HIDDEN as i64],
                                data: c_state,
                            },
                        ),
                    ],
                    &["decoder", "h_out", "c_out"],
                )?;
                dec_step = decoded[0].as_f32()?.to_vec();
                h_state = decoded[1].as_f32()?.to_vec();
                c_state = decoded[2].as_f32()?.to_vec();
                if duration > 0 {
                    t += duration;
                    emitted_at_t = 0;
                } else {
                    emitted_at_t += 1;
                    if emitted_at_t >= MAX_SYMBOLS_PER_STEP {
                        t += 1;
                        emitted_at_t = 0;
                    }
                }
            }
        }
        Ok(tokens)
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
        let mut starts = Vec::new();
        let mut pos = 0usize;
        while pos < samples_16k.len() {
            starts.push(pos);
            if pos + MAX_AUDIO_SAMPLES >= samples_16k.len() {
                break;
            }
            pos += CHUNK_STEP_SAMPLES;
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
        let mut raw = String::new();
        for id in ids {
            if let Some(token) = self.vocab.get(id as usize) {
                raw.push_str(token);
            }
        }
        let replaced = raw.replace('\u{2581}', " ");
        let text = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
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

fn load_vocab(path: &Path) -> Result<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
    )
    .with_context(|| format!("parsing {}", path.display()))?;
    match value {
        serde_json::Value::Array(items) => Ok(items
            .into_iter()
            .map(|item| item.as_str().unwrap_or_default().to_owned())
            .collect()),
        serde_json::Value::Object(map) => {
            let max = map
                .keys()
                .filter_map(|key| key.parse::<usize>().ok())
                .max()
                .unwrap_or(0);
            let mut vocab = vec![String::new(); max + 1];
            for (key, value) in map {
                if let Ok(index) = key.parse::<usize>()
                    && let Some(value) = value.as_str()
                {
                    vocab[index] = value.to_owned();
                }
            }
            Ok(vocab)
        }
        _ => bail!("unexpected Kirinki vocabulary JSON"),
    }
}

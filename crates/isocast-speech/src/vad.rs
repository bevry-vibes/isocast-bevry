//! Bounded energy and Silero voice-activity detection and utterance slicing
//! for live speech.

use std::collections::VecDeque;

use anyhow::{Context, Result, anyhow};

use crate::registry::ModelRegistry;

/// Configuration for EnergyVad. Times are milliseconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    pub frame_ms: u64,
    /// RMS over the 20 ms frame that counts as speech.
    pub threshold_rms: f32,
    /// Audio kept before speech starts.
    pub pre_roll_ms: u64,
    /// Silence after which an utterance ends.
    pub silence_ms: u64,
    /// Longest utterance before it is cut.
    pub max_speech_ms: u64,
    /// Interval between interim clips while someone keeps speaking.
    pub partial_interval_ms: u64,
    /// Shortest speech before an interim clip is emitted.
    pub min_partial_ms: u64,
}

impl VadConfig {
    /// Tuned for live captions: cut continuous speech into short chunks and
    /// end utterances after a shorter pause while keeping a small pre-roll.
    pub fn live() -> Self {
        Self {
            silence_ms: 300,
            max_speech_ms: 2_000,
            partial_interval_ms: 550,
            min_partial_ms: 450,
            ..Self::default()
        }
    }
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_ms: 20,
            threshold_rms: 0.012,
            pre_roll_ms: 250,
            silence_ms: 450,
            max_speech_ms: 6_000,
            partial_interval_ms: 900,
            min_partial_ms: 900,
        }
    }
}

/// One event from the streaming VAD.
#[derive(Debug, Clone, PartialEq)]
pub enum VadEvent {
    /// Speech started at at_ms.
    Started { at_ms: u64 },
    /// An interim clip while speech continues.
    Partial {
        samples_16k: Vec<f32>,
        start_ms: u64,
        end_ms: u64,
    },
    /// A completed utterance.
    Utterance {
        samples_16k: Vec<f32>,
        start_ms: u64,
        end_ms: u64,
        /// True when the utterance ended by reaching the maximum length.
        truncated: bool,
    },
    /// Speech ended without any samples worth sending.
    Ended { at_ms: u64 },
}

/// Resamples mono f32 audio with linear interpolation, or 3:1 averaging when
/// downsampling by three, which lightly low-passes for 48 kHz to 16 kHz.
pub fn resample(input: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if input.is_empty() || from_rate == 0 || to_rate == 0 {
        return Vec::new();
    }
    if from_rate == to_rate {
        return input.to_vec();
    }
    if from_rate == to_rate * 3 {
        let mut out = Vec::with_capacity(input.len().div_ceil(3));
        for chunk in input.chunks(3) {
            let sum: f32 = chunk.iter().sum();
            out.push(sum / chunk.len() as f32);
        }
        return out;
    }
    let ratio = from_rate as f64 / to_rate as f64;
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

/// Streaming energy VAD over 48 kHz mono audio.
pub struct EnergyVad {
    config: VadConfig,
    sample_rate: u32,
    frame_len: usize,
    max_silence_frames: usize,
    pre_roll_frames: usize,
    max_speech_samples: usize,
    partial_interval_frames: usize,
    min_partial_frames: usize,
    pending: Vec<f32>,
    pending_start_ms: u64,
    pre_roll: VecDeque<Vec<f32>>,
    in_speech: bool,
    utterance: Vec<f32>,
    utterance_start_ms: u64,
    speech_frames: usize,
    silence_frames: usize,
    last_voice_samples: usize,
    next_partial_frames: usize,
    last_partial_samples: usize,
}

impl EnergyVad {
    pub fn new(sample_rate: u32, config: VadConfig) -> Self {
        let frame_len = ((sample_rate as u64 * config.frame_ms.max(1)) / 1000).max(1) as usize;
        let frames = |ms: u64| ((ms + config.frame_ms - 1) / config.frame_ms.max(1)) as usize;
        Self {
            config,
            sample_rate,
            frame_len,
            max_silence_frames: frames(config.silence_ms).max(1),
            pre_roll_frames: frames(config.pre_roll_ms),
            max_speech_samples: ((sample_rate as u64 * config.max_speech_ms) / 1000) as usize,
            partial_interval_frames: frames(config.partial_interval_ms).max(1),
            min_partial_frames: frames(config.min_partial_ms),
            pending: Vec::new(),
            pending_start_ms: 0,
            pre_roll: VecDeque::new(),
            in_speech: false,
            utterance: Vec::new(),
            utterance_start_ms: 0,
            speech_frames: 0,
            silence_frames: 0,
            last_voice_samples: 0,
            next_partial_frames: 1,
            last_partial_samples: 0,
        }
    }

    pub fn config(&self) -> VadConfig {
        self.config
    }

    /// Feed mono 48 kHz (or configured-rate) samples whose first sample is at
    /// session time start_ms. Returns any events completed by this call.
    pub fn push(&mut self, samples: &[f32], start_ms: u64) -> Vec<VadEvent> {
        let mut events = Vec::new();
        if self.pending.is_empty() {
            self.pending_start_ms = start_ms;
        }
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= self.frame_len {
            let frame: Vec<f32> = self.pending.drain(..self.frame_len).collect();
            let frame_ms = (self.frame_len as u64 * 1000 / self.sample_rate.max(1) as u64).max(1);
            let at_ms = self.pending_start_ms;
            self.pending_start_ms += frame_ms;
            self.process_frame(frame, at_ms, &mut events);
        }
        events
    }

    fn process_frame(&mut self, frame: Vec<f32>, at_ms: u64, events: &mut Vec<VadEvent>) {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32).sqrt();
        let voice = rms >= self.config.threshold_rms;
        if !self.in_speech {
            if self.pre_roll_frames > 0 {
                self.pre_roll.push_back(frame.clone());
                while self.pre_roll.len() > self.pre_roll_frames {
                    self.pre_roll.pop_front();
                }
            }
            if voice {
                self.in_speech = true;
                self.silence_frames = 0;
                self.speech_frames = 0;
                self.utterance.clear();
                let roll_frames = self.pre_roll.len().saturating_sub(1);
                self.utterance_start_ms =
                    at_ms.saturating_sub(roll_frames as u64 * self.frame_ms());
                for old in self.pre_roll.drain(..) {
                    self.utterance.extend_from_slice(&old);
                }
                self.speech_frames += 1;
                self.last_voice_samples = self.utterance.len();
                self.next_partial_frames = self.partial_interval_frames;
                self.last_partial_samples = 0;
                events.push(VadEvent::Started {
                    at_ms: self.utterance_start_ms,
                });
            } else {
                return;
            }
        } else {
            self.utterance.extend_from_slice(&frame);
            if voice {
                self.speech_frames += 1;
                self.silence_frames = 0;
                self.last_voice_samples = self.utterance.len();
            } else {
                self.silence_frames += 1;
            }
        }

        if self.in_speech
            && self.speech_frames >= self.next_partial_frames
            && self.silence_frames == 0
            && self.utterance.len() > self.last_partial_samples
            && self.config.partial_interval_ms > 0
            && self.speech_frames >= self.min_partial_frames
        {
            self.next_partial_frames = self.speech_frames + self.partial_interval_frames;
            self.last_partial_samples = self.utterance.len();
            let voiced = &self.utterance[..self.last_voice_samples.min(self.utterance.len())];
            let samples = resample(voiced, self.sample_rate, 16_000);
            let end_ms = self.utterance_start_ms
                + (voiced.len() as u64 * 1000) / self.sample_rate.max(1) as u64;
            events.push(VadEvent::Partial {
                samples_16k: samples,
                start_ms: self.utterance_start_ms,
                end_ms,
            });
        }

        let truncated = self.utterance.len() >= self.max_speech_samples;
        if truncated || self.silence_frames >= self.max_silence_frames {
            let voiced = &self.utterance[..self.last_voice_samples.min(self.utterance.len())];
            let samples = resample(voiced, self.sample_rate, 16_000);
            let end_ms = self.utterance_start_ms
                + (voiced.len() as u64 * 1000) / self.sample_rate.max(1) as u64;
            let had_speech = self.speech_frames >= 2 && !samples.is_empty();
            let start_ms = self.utterance_start_ms;
            self.in_speech = false;
            self.utterance.clear();
            self.speech_frames = 0;
            self.silence_frames = 0;
            self.last_voice_samples = 0;
            self.pre_roll.clear();
            if had_speech {
                events.push(VadEvent::Utterance {
                    samples_16k: samples,
                    start_ms,
                    end_ms,
                    truncated,
                });
            } else {
                events.push(VadEvent::Ended { at_ms: end_ms });
            }
        }
    }

    fn frame_ms(&self) -> u64 {
        (self.frame_len as u64 * 1000 / self.sample_rate.max(1) as u64).max(1)
    }
}

/// Streaming Silero VAD v5 backend using the cached `tinyasr-vad` model.
///
/// Accepts the engine's 48 kHz mono input (resampled to 16 kHz) and emits the
/// same `VadEvent` shape as `EnergyVad`. Loading the ONNX model is done in
/// pure Rust through the tinyasr crate, so it needs no ONNX Runtime library.
pub struct SileroVad {
    model: tinyasr::Vad,
    state: tinyasr::VadState,
    config: VadConfig,
    pending: Vec<f32>,
    pending_start_ms: u64,
    pre_roll: VecDeque<Vec<f32>>,
    in_speech: bool,
    utterance: Vec<f32>,
    utterance_start_ms: u64,
    speech_frames: usize,
    silence_frames: usize,
    last_voice_samples: usize,
    next_partial_frames: usize,
    last_partial_samples: usize,
    max_silence_frames: usize,
    pre_roll_frames: usize,
    max_speech_samples: usize,
    partial_interval_frames: usize,
    min_partial_frames: usize,
}

impl SileroVad {
    /// Build from the raw `silero_vad.onnx` bytes and a live VAD config.
    pub fn new(model_bytes: &[u8], config: VadConfig) -> Result<Self> {
        let model = tinyasr::Vad::from_onnx(model_bytes)
            .map_err(|err| anyhow!("loading Silero VAD ONNX model: {err}"))?;
        let frames = |ms: u64| ms.div_ceil(32).max(1) as usize;
        Ok(Self {
            model,
            state: tinyasr::VadState::new(),
            config,
            pending: Vec::new(),
            pending_start_ms: 0,
            pre_roll: VecDeque::new(),
            in_speech: false,
            utterance: Vec::new(),
            utterance_start_ms: 0,
            speech_frames: 0,
            silence_frames: 0,
            last_voice_samples: 0,
            next_partial_frames: 1,
            last_partial_samples: 0,
            max_silence_frames: frames(config.silence_ms),
            pre_roll_frames: frames(config.pre_roll_ms),
            max_speech_samples: ((16_000u64 * config.max_speech_ms) / 1000) as usize,
            partial_interval_frames: frames(config.partial_interval_ms),
            min_partial_frames: frames(config.min_partial_ms),
        })
    }

    /// Ensure the cached model is present and build a Silero VAD.
    pub fn load(registry: &ModelRegistry, config: VadConfig) -> Result<Self> {
        let path = ensure_model(registry)?;
        let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        Self::new(&bytes, config)
    }

    pub fn config(&self) -> VadConfig {
        self.config
    }

    /// Feed 48 kHz mono samples whose first sample is at `start_ms`.
    pub fn push(&mut self, samples: &[f32], start_ms: u64) -> Vec<VadEvent> {
        let mut events = Vec::new();
        if samples.is_empty() {
            return events;
        }
        let mono16 = resample(samples, 48_000, 16_000);
        if self.pending.is_empty() {
            self.pending_start_ms = start_ms;
        }
        self.pending.extend_from_slice(&mono16);
        while self.pending.len() >= 512 {
            let frame: Vec<f32> = self.pending.drain(..512).collect();
            let at_ms = self.pending_start_ms;
            self.pending_start_ms += 32;
            let probability = self.model.chunk(&mut self.state, &frame);
            self.process_frame(probability >= 0.5, frame, at_ms, &mut events);
        }
        events
    }

    fn process_frame(
        &mut self,
        voice: bool,
        frame: Vec<f32>,
        at_ms: u64,
        events: &mut Vec<VadEvent>,
    ) {
        if !self.in_speech {
            if self.pre_roll_frames > 0 {
                self.pre_roll.push_back(frame.clone());
                while self.pre_roll.len() > self.pre_roll_frames {
                    self.pre_roll.pop_front();
                }
            }
            if voice {
                self.in_speech = true;
                self.silence_frames = 0;
                self.speech_frames = 0;
                self.utterance.clear();
                let roll_frames = self.pre_roll.len().saturating_sub(1);
                self.utterance_start_ms = at_ms.saturating_sub(roll_frames as u64 * 32);
                for old in self.pre_roll.drain(..) {
                    self.utterance.extend_from_slice(&old);
                }
                self.speech_frames += 1;
                self.last_voice_samples = self.utterance.len();
                self.next_partial_frames = self.partial_interval_frames;
                self.last_partial_samples = 0;
                events.push(VadEvent::Started {
                    at_ms: self.utterance_start_ms,
                });
            } else {
                return;
            }
        } else {
            self.utterance.extend_from_slice(&frame);
            if voice {
                self.speech_frames += 1;
                self.silence_frames = 0;
                self.last_voice_samples = self.utterance.len();
            } else {
                self.silence_frames += 1;
            }
        }

        if self.in_speech
            && self.speech_frames >= self.next_partial_frames
            && self.silence_frames == 0
            && self.utterance.len() > self.last_partial_samples
            && self.config.partial_interval_ms > 0
            && self.speech_frames >= self.min_partial_frames
        {
            self.next_partial_frames = self.speech_frames + self.partial_interval_frames;
            self.last_partial_samples = self.utterance.len();
            let voiced = &self.utterance[..self.last_voice_samples.min(self.utterance.len())];
            let end_ms = self.utterance_start_ms + (voiced.len() as u64 * 1000) / 16_000u64;
            events.push(VadEvent::Partial {
                samples_16k: voiced.to_vec(),
                start_ms: self.utterance_start_ms,
                end_ms,
            });
        }

        let truncated = self.utterance.len() >= self.max_speech_samples;
        if truncated || self.silence_frames >= self.max_silence_frames {
            let voiced =
                self.utterance[..self.last_voice_samples.min(self.utterance.len())].to_vec();
            let end_ms = self.utterance_start_ms + (voiced.len() as u64 * 1000) / 16_000u64;
            let had_speech = self.speech_frames >= 2 && !voiced.is_empty();
            let start_ms = self.utterance_start_ms;
            self.in_speech = false;
            self.utterance.clear();
            self.speech_frames = 0;
            self.silence_frames = 0;
            self.last_voice_samples = 0;
            self.pre_roll.clear();
            if had_speech {
                events.push(VadEvent::Utterance {
                    samples_16k: voiced,
                    start_ms,
                    end_ms,
                    truncated,
                });
            } else {
                events.push(VadEvent::Ended { at_ms: end_ms });
            }
        }
    }
}

/// Ensure the cached Silero VAD ONNX model is available and return its path.
pub fn ensure_model(registry: &ModelRegistry) -> Result<std::path::PathBuf> {
    let spec = ModelRegistry::spec("tinyasr-vad")?;
    registry.ensure(spec, &mut |_, _| {})?;
    Ok(registry.path(spec))
}

/// Whether the Silero VAD model is cached.
pub fn model_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("tinyasr-vad")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, ms: u64, amp: f32) -> Vec<f32> {
        let count = (rate as u64 * ms / 1000) as usize;
        (0..count).map(|i| amp * (i as f32 * 0.1).sin()).collect()
    }

    #[test]
    fn resample_converts_48k_to_16k_and_keeps_shape() {
        let input = tone(48_000, 100, 0.5);
        let out = resample(&input, 48_000, 16_000);
        assert_eq!(out.len(), 1600);
        assert!(out.iter().any(|s| s.abs() > 0.1));
    }

    #[test]
    fn vad_emits_partial_and_final_utterances_at_the_right_times() {
        let mut vad = EnergyVad::new(48_000, VadConfig::default());
        let mut events = vad.push(&tone(48_000, 1200, 0.2), 1000);
        assert!(matches!(
            events.first(),
            Some(VadEvent::Started { at_ms: 1000 })
        ));
        assert!(events.iter().any(|e| matches!(e, VadEvent::Partial { .. })));
        let silence = vec![0.0; 48_000 * 600 / 1000];
        events.extend(vad.push(&silence, 2200));
        let (samples, start, end) = events
            .into_iter()
            .find_map(|e| match e {
                VadEvent::Utterance {
                    samples_16k,
                    start_ms,
                    end_ms,
                    ..
                } => Some((samples_16k, start_ms, end_ms)),
                _ => None,
            })
            .expect("utterance");
        assert_eq!(start, 1000);
        assert!((2100..=2250).contains(&end), "{end}");
        assert!((samples.len() as i64 - 16_000 * 12 / 10).abs() < 2000);
    }

    #[test]
    fn live_config_emits_partials_and_cuts_long_speech_sooner() {
        let config = VadConfig::live();
        assert_eq!(config.max_speech_ms, 2_000);
        let mut vad = EnergyVad::new(48_000, config);
        let events = vad.push(&tone(48_000, 2_400, 0.2), 0);
        assert!(
            events
                .iter()
                .filter(|event| matches!(event, VadEvent::Partial { .. }))
                .count()
                >= 2,
            "{events:?}"
        );
        let end = events
            .into_iter()
            .find_map(|event| match event {
                VadEvent::Utterance { end_ms, .. } => Some(end_ms),
                _ => None,
            })
            .expect("long speech is cut at the live maximum");
        assert!((1_900..=2_100).contains(&end), "{end}");
    }

    #[test]
    fn silence_does_not_start_an_utterance() {
        let mut vad = EnergyVad::new(48_000, VadConfig::default());
        let events = vad.push(&vec![0.0; 48_000], 0);
        assert!(events.is_empty());
    }
}

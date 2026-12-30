//! Shared 128-bin Slaney log-mel frontend for Cohere Transcribe and Parakeet.
//!
//! Matches the torchaudio/NeMo feature extraction used by the upstream
//! models: 16 kHz mono, 512-point FFT, 400-sample symmetric Hann window,
//! 160-sample hop, pre-emphasis 0.97, 128 Slaney-normalized mel bins,
//! log guard 2^-24 and per-feature mean/std normalization over time.

use std::f64::consts::PI;

use crate::peel::Fft;

pub(crate) const SAMPLE_RATE: usize = 16_000;
pub(crate) const N_MELS: usize = 128;
const N_FFT: usize = 512;
const WIN: usize = 400;
const HOP: usize = 160;
const N_BINS: usize = N_FFT / 2 + 1;
const WIN_OFF: usize = (N_FFT - WIN) / 2;
const PREEMPH: f32 = 0.97;
const LOG_GUARD: f32 = 5.960_464_5e-8;
const EPS: f32 = 1e-5;
const F_SP: f32 = 200.0 / 3.0;
const MIN_LOG_HZ: f32 = 1000.0;
const MIN_LOG_MEL: f32 = MIN_LOG_HZ / F_SP;

fn hz_to_mel(freq: f32) -> f32 {
    if freq >= MIN_LOG_HZ {
        let log_step = 6.4_f32.ln() / 27.0;
        MIN_LOG_MEL + (freq / MIN_LOG_HZ).ln() / log_step
    } else {
        freq / F_SP
    }
}

fn mel_to_hz(mel: f32) -> f32 {
    if mel >= MIN_LOG_MEL {
        let log_step = 6.4_f32.ln() / 27.0;
        MIN_LOG_HZ * (log_step * (mel - MIN_LOG_MEL)).exp()
    } else {
        mel * F_SP
    }
}

fn slaney_filters() -> Vec<f32> {
    let all_freqs: Vec<f32> = (0..N_BINS)
        .map(|i| 8000.0 * i as f32 / (N_BINS - 1) as f32)
        .collect();
    let mel_min = hz_to_mel(0.0);
    let mel_max = hz_to_mel(8000.0);
    let points = N_MELS + 2;
    let hz: Vec<f32> = (0..points)
        .map(|i| mel_to_hz(mel_min + (mel_max - mel_min) * i as f32 / (points - 1) as f32))
        .collect();
    let diff: Vec<f32> = (0..points - 1).map(|i| hz[i + 1] - hz[i]).collect();
    let mut fb = vec![0.0f32; N_MELS * N_BINS];
    for m in 0..N_MELS {
        let enorm = 2.0 / (hz[m + 2] - hz[m]);
        for (k, &freq) in all_freqs.iter().enumerate() {
            let down = (freq - hz[m]) / diff[m];
            let up = (hz[m + 2] - freq) / diff[m + 1];
            fb[m * N_BINS + k] = down.min(up).max(0.0) * enorm;
        }
    }
    fb
}

pub(crate) struct Mel128 {
    filters: Vec<f32>,
    window: Vec<f64>,
    fft: Fft,
}

impl Mel128 {
    pub(crate) fn new() -> Self {
        let window = (0..WIN)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / (WIN - 1) as f64).cos())
            .collect();
        Self {
            filters: slaney_filters(),
            window,
            fft: Fft::new(),
        }
    }

    /// Return frame-major normalized features (frames * 128) plus the frame count.
    pub(crate) fn features(&self, samples: &[f32]) -> (Vec<f32>, usize) {
        let n = samples.len();
        let frames = n / HOP;
        if frames < 2 {
            return (Vec::new(), 0);
        }
        let mut x = vec![0.0f32; n];
        x[0] = samples[0];
        for i in 1..n {
            x[i] = samples[i] - PREEMPH * samples[i - 1];
        }
        let mut raw = vec![0.0f32; frames * N_MELS];
        let mut re = [0.0f64; N_FFT];
        let mut im = [0.0f64; N_FFT];
        for f in 0..frames {
            re.fill(0.0);
            im.fill(0.0);
            let start = f as isize * HOP as isize - (N_FFT / 2) as isize + WIN_OFF as isize;
            for k in 0..WIN {
                let idx = start + k as isize;
                if idx >= 0 && (idx as usize) < n {
                    re[WIN_OFF + k] = f64::from(x[idx as usize]) * self.window[k];
                }
            }
            self.fft.forward(&mut re, &mut im);
            let row = &mut raw[f * N_MELS..(f + 1) * N_MELS];
            for m in 0..N_MELS {
                let weights = &self.filters[m * N_BINS..(m + 1) * N_BINS];
                let mut energy = 0.0f32;
                for k in 0..N_BINS {
                    let power = (re[k] * re[k] + im[k] * im[k]) as f32;
                    energy += power * weights[k];
                }
                row[m] = (energy + LOG_GUARD).ln();
            }
        }
        let denom = frames as f64;
        let vdenom = (frames - 1) as f64;
        let mut out = vec![0.0f32; frames * N_MELS];
        for m in 0..N_MELS {
            let mut sum = 0.0f64;
            for f in 0..frames {
                sum += f64::from(raw[f * N_MELS + m]);
            }
            let mean = (sum / denom) as f32;
            let mut variance = 0.0f64;
            for f in 0..frames {
                let diff = f64::from(raw[f * N_MELS + m] - mean);
                variance += diff * diff;
            }
            let inv = 1.0f32 / (((variance / vdenom) as f32).sqrt() + EPS);
            for f in 0..frames {
                out[f * N_MELS + m] = (raw[f * N_MELS + m] - mean) * inv;
            }
        }
        (out, frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_are_finite_for_a_tone() {
        let samples: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
        let (features, frames) = Mel128::new().features(&samples);
        assert_eq!(frames, 100);
        assert_eq!(features.len(), frames * N_MELS);
        assert!(features.iter().all(|value| value.is_finite()));
    }
}

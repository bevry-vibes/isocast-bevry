//! Live audio spectrum analysis for visualizers.
//!
//! The mixer feeds mono samples into an [`Analyzer`]. Every hop, it computes a
//! Hann-windowed FFT and stores 64 log-spaced band levels for a source id.
//! The GPU filters read the latest [`Bands`] through [`SpectrumStore`].

use realfft::num_complex::Complex32;
use realfft::{RealFftPlanner, RealToComplex};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::{Arc, LazyLock, RwLock};

/// Number of frequency bands exposed to visualizers.
pub const BANDS: usize = 64;
/// FFT window size in samples.
pub const FFT_SIZE: usize = 1024;
/// Samples between FFT updates.
pub const HOP: usize = 512;
/// Lowest analysed frequency in hertz.
pub const MIN_HZ: f32 = 40.0;
/// Highest analysed frequency in hertz.
pub const MAX_HZ: f32 = 16_000.0;
/// Audio sample rate used by the mixer.
const SAMPLE_RATE: f32 = 48_000.0;

/// The latest spectrum bands for one audio source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    /// Normalized levels from 0 to 1 for [`BANDS`] log-spaced frequencies.
    pub values: [f32; BANDS],
    /// Loudest mono sample in the last processed block, linear 0 to 1.
    pub peak: f32,
    /// RMS level in the last processed block, linear 0 to 1.
    pub rms: f32,
}

impl Default for Bands {
    fn default() -> Self {
        Self {
            values: [0.0; BANDS],
            peak: 0.0,
            rms: 0.0,
        }
    }
}

impl Bands {
    /// 64 band values followed by `[peak, rms, 0, 0]`, ready for a uniform
    /// buffer of 17 `vec4<f32>` values.
    pub fn uniform(&self) -> [f32; 68] {
        let mut out = [0.0; 68];
        out[..BANDS].copy_from_slice(&self.values);
        out[BANDS] = self.peak;
        out[BANDS + 1] = self.rms;
        out
    }
}

/// Shared latest bands by source id, plus `"program"` for the program mix.
#[derive(Default)]
pub struct SpectrumStore {
    bands: RwLock<HashMap<String, Bands>>,
}

impl SpectrumStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Store the newest bands for `source`.
    pub fn set(&self, source: &str, bands: Bands) {
        self.bands
            .write()
            .unwrap_or_else(|err| err.into_inner())
            .insert(source.to_string(), bands);
    }

    /// Read the latest bands for `source`; silence when none have arrived.
    pub fn get(&self, source: &str) -> Bands {
        self.bands
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .get(source)
            .copied()
            .unwrap_or_default()
    }
}

static PLAN: LazyLock<Arc<dyn RealToComplex<f32>>> =
    LazyLock::new(|| RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE));

/// A mono analyzer with a sliding FFT window and per-band smoothing.
pub struct Analyzer {
    window: Vec<f32>,
    window_sum: f32,
    ring: Vec<f32>,
    write_at: usize,
    since_hop: usize,
    input: Vec<f32>,
    output: Vec<Complex32>,
    scratch: Vec<Complex32>,
    bands: [(usize, usize); BANDS],
    smoothed: [f32; BANDS],
    peak: f32,
    rms: f32,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let window: Vec<f32> = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos())
            .collect();
        let window_sum: f32 = window.iter().sum();
        let mut bands = [(0usize, 1usize); BANDS];
        let bin_hz = SAMPLE_RATE / FFT_SIZE as f32;
        let ratio = MAX_HZ / MIN_HZ;
        for (i, slot) in bands.iter_mut().enumerate() {
            let low_hz = MIN_HZ * ratio.powf(i as f32 / BANDS as f32);
            let high_hz = MIN_HZ * ratio.powf((i + 1) as f32 / BANDS as f32);
            let low = ((low_hz / bin_hz).floor() as usize).max(1);
            let high = ((high_hz / bin_hz).ceil() as usize).max(low + 1);
            *slot = (low.min(FFT_SIZE / 2), high.min(FFT_SIZE / 2 + 1));
        }
        let plan = PLAN.clone();
        Self {
            window,
            window_sum,
            ring: vec![0.0; FFT_SIZE],
            write_at: 0,
            since_hop: 0,
            input: plan.make_input_vec(),
            output: plan.make_output_vec(),
            scratch: plan.make_scratch_vec(),
            bands,
            smoothed: [0.0; BANDS],
            peak: 0.0,
            rms: 0.0,
        }
    }

    /// Push mono samples from `source`. Compute a new spectrum every
    /// [`HOP`] samples and write it into `store`.
    pub fn push(
        &mut self,
        samples: impl Iterator<Item = f32>,
        store: &SpectrumStore,
        source: &str,
    ) {
        let mut block_peak = 0.0f32;
        let mut block_power = 0.0f32;
        let mut block_count = 0usize;
        for sample in samples {
            let sample = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            block_peak = block_peak.max(sample.abs());
            block_power += sample * sample;
            block_count += 1;
            self.ring[self.write_at] = sample;
            self.write_at = (self.write_at + 1) % FFT_SIZE;
            self.since_hop += 1;
            if self.since_hop >= HOP {
                self.since_hop = 0;
                self.analyze();
            }
        }
        self.peak = block_peak;
        self.rms = if block_count > 0 {
            (block_power / block_count as f32).sqrt()
        } else {
            0.0
        };
        store.set(
            source,
            Bands {
                values: self.smoothed,
                peak: self.peak,
                rms: self.rms,
            },
        );
    }

    fn analyze(&mut self) {
        let oldest = self.write_at;
        for (i, slot) in self.input.iter_mut().enumerate() {
            let index = (oldest + i) % FFT_SIZE;
            *slot = self.ring[index] * self.window[i];
        }
        let plan = PLAN.clone();
        if plan
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .is_err()
        {
            return;
        }
        let scale = 2.0 / self.window_sum.max(1e-6);
        for (i, slot) in self.bands.iter().enumerate() {
            let mut peak = 0.0f32;
            let (low, high) = *slot;
            for value in &self.output[low..high.min(self.output.len())] {
                peak = peak.max(value.norm());
            }
            let mag = peak * scale;
            let db = 20.0 * (mag.max(1e-6)).log10();
            let target = ((db + 70.0) / 70.0).clamp(0.0, 1.0);
            let previous = self.smoothed[i];
            self.smoothed[i] = if target > previous {
                previous + (target - previous) * 0.6
            } else {
                previous * 0.86 + target * 0.14
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence(analyzer: &mut Analyzer, store: &SpectrumStore) {
        for _ in 0..50 {
            analyzer.push(std::iter::repeat_n(0.0, 480), store, "test");
        }
    }

    #[test]
    fn bands_peak_at_the_sine_frequency() {
        let store = SpectrumStore::default();
        let mut analyzer = Analyzer::new();
        let frequency = 1_000.0f32;
        for block in 0..40 {
            let samples = (0..480).map(|i| {
                let t = (block * 480 + i) as f32 / SAMPLE_RATE;
                0.5 * (2.0 * PI * frequency * t).sin()
            });
            analyzer.push(samples, &store, "test");
        }
        let bands = store.get("test");
        let (loudest, level) = bands
            .values
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .expect("bands");
        assert!(level > &0.5, "sine 1000 Hz peak was only {level}");
        let low_band = bands.values[0];
        assert!(
            level > &(low_band + 0.1),
            "peak {level}, low band {low_band}"
        );
        assert!(bands.peak > 0.4 && bands.rms > 0.2);
        let index = loudest as f32;
        assert!((30.0..=40.0).contains(&index), "loudest band index {index}");
    }

    #[test]
    fn silence_decays_to_zero() {
        let store = SpectrumStore::default();
        let mut analyzer = Analyzer::new();
        for block in 0..20 {
            let samples = (0..480).map(|i| {
                let t = (block * 480 + i) as f32 / SAMPLE_RATE;
                0.5 * (2.0 * PI * 440.0 * t).sin()
            });
            analyzer.push(samples, &store, "test");
        }
        assert!(store.get("test").values.iter().any(|v| *v > 0.2));
        silence(&mut analyzer, &store);
        let bands = store.get("test");
        assert!(
            bands.values.iter().all(|v| *v < 0.03),
            "bands did not decay: {bands:?}"
        );
        assert_eq!(bands.peak, 0.0);
    }

    #[test]
    fn uniform_packs_bands_and_meters() {
        let mut bands = Bands::default();
        bands.values[7] = 0.5;
        bands.peak = 0.8;
        bands.rms = 0.4;
        let uniform = bands.uniform();
        assert_eq!(uniform[7], 0.5);
        assert_eq!(uniform[BANDS], 0.8);
        assert_eq!(uniform[BANDS + 1], 0.4);
        assert_eq!(uniform.len(), 68);
    }
}

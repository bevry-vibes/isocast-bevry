//! Speaker embeddings and online cosine clustering for shared microphones.
//!
//! `OnlineDiarizer` is pure Rust. `EcapaEmbedder` runs the Apache-2.0
//! ECAPA-TDNN VoxCeleb ONNX conversion in-process through ONNX Runtime;
//! checkpoints or Python SpeechBrain are not required.

use anyhow::{Context, Result, bail};

use crate::ort::{OrtInput, OrtSession};
use crate::registry::ModelRegistry;

/// A speaker embedding model.
pub trait SpeakerEmbedder: Send {
    fn embed(&mut self, pcm_16k: &[f32]) -> Result<Vec<f32>>;
}

/// Online speaker clustering with first-heard slot numbering.
pub struct OnlineDiarizer {
    threshold: f32,
    max_speakers: usize,
    centroids: Vec<Vec<f32>>,
    counts: Vec<usize>,
    pending: Option<u64>,
}

impl OnlineDiarizer {
    pub fn new(threshold: f32) -> Self {
        Self::with_limit(threshold, 0)
    }

    /// A diarizer that creates at most `max_speakers` slots; 0 means no
    /// fixed limit. Once the limit is reached, an embedding below the
    /// threshold stays with the nearest existing speaker.
    pub fn with_limit(threshold: f32, max_speakers: usize) -> Self {
        Self {
            threshold,
            max_speakers: if max_speakers == 0 {
                usize::MAX
            } else {
                max_speakers
            },
            centroids: Vec::new(),
            counts: Vec::new(),
            pending: None,
        }
    }

    /// Cosine similarity of two embeddings, in -1..=1.
    pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
        let len = a.len().min(b.len());
        if len == 0 {
            return 0.0;
        }
        let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
        for i in 0..len {
            let (x, y) = (f64::from(a[i]), f64::from(b[i]));
            dot += x * y;
            na += x * x;
            nb += y * y;
        }
        if na == 0.0 || nb == 0.0 {
            return 0.0;
        }
        (dot / (na.sqrt() * nb.sqrt())) as f32
    }

    fn normalize(embedding: &[f32]) -> Vec<f32> {
        let norm = embedding
            .iter()
            .map(|v| f64::from(*v) * f64::from(*v))
            .sum::<f64>()
            .sqrt();
        if norm <= f64::EPSILON {
            return vec![0.0; embedding.len()];
        }
        embedding
            .iter()
            .map(|v| (f64::from(*v) / norm) as f32)
            .collect()
    }

    /// Assign an embedding to a speaker slot (0-based), creating a new slot
    /// when no centroid reaches the threshold. The slot is recorded as
    /// pending until `confirm` or `reject` is called, so a rejected final
    /// ASR result does not leave an empty speaker slot.
    pub fn assign(&mut self, embedding: &[f32]) -> usize {
        let normalized = Self::normalize(embedding);
        let mut best = None;
        let mut best_score = f32::NEG_INFINITY;
        for (index, centroid) in self.centroids.iter().enumerate() {
            let score = Self::cosine(&normalized, centroid);
            if score > best_score {
                best_score = score;
                best = Some(index);
            }
        }
        let slot = match best {
            Some(index) if best_score >= self.threshold => index,
            Some(index) if self.centroids.len() >= self.max_speakers => index,
            _ => {
                self.centroids.push(normalized.clone());
                self.counts.push(0);
                self.centroids.len() - 1
            }
        };
        self.pending = Some(slot as u64);
        slot
    }

    /// Accept the pending assignment: update its running centroid.
    pub fn confirm(&mut self, embedding: &[f32]) -> Option<usize> {
        let slot = self.pending.take()? as usize;
        if let Some(centroid) = self.centroids.get_mut(slot) {
            let normalized = Self::normalize(embedding);
            self.counts[slot] += 1;
            let n = self.counts[slot] as f32;
            for (c, v) in centroid.iter_mut().zip(normalized) {
                *c = (*c * (n - 1.0) + v) / n;
            }
        }
        Some(slot)
    }

    /// Drop a pending assignment that produced no usable speech.
    pub fn reject(&mut self) -> Option<usize> {
        let slot = self.pending.take()? as usize;
        if self.counts[slot] == 0 && slot + 1 == self.centroids.len() {
            self.centroids.pop();
            self.counts.pop();
        }
        Some(slot)
    }

    pub fn speakers(&self) -> usize {
        self.centroids.len()
    }
}

/// Placeholder embedder used when the ECAPA ONNX model is not installed.
pub struct MissingEmbedder;

impl SpeakerEmbedder for MissingEmbedder {
    fn embed(&mut self, _pcm_16k: &[f32]) -> Result<Vec<f32>> {
        bail!(
            "ECAPA ONNX model is not configured; set ISOCAST_ECAPA_MODEL to an exported ECAPA ONNX file"
        )
    }
}

/// Native ECAPA-TDNN speaker embedder.
///
/// `ecapa-any-length.onnx` accepts mono 16 kHz samples (`wav`) and the
/// valid fraction per clip (`lens`), and returns one 192-dimensional
/// embedding (`emb`). Clips shorter than 0.5 s are zero-padded.
pub struct EcapaEmbedder {
    session: OrtSession,
}

impl EcapaEmbedder {
    /// Load the model from the registry, downloading it when missing.
    pub fn load(registry: &ModelRegistry) -> Result<Self> {
        let spec = ModelRegistry::spec("ecapa-voxceleb")?;
        let path = registry.path(spec);
        if !path.is_file() || !registry.verify(spec).unwrap_or(false) {
            registry
                .ensure(spec, &mut |_, _| {})
                .with_context(|| format!("preparing {}", spec.name))?;
        }
        let session =
            OrtSession::open(&path, 2).with_context(|| format!("loading {}", path.display()))?;
        Ok(Self { session })
    }

    /// Embed 16 kHz mono audio, returning an L2-normalized vector.
    pub fn embed_audio(&mut self, pcm_16k: &[f32]) -> Result<Vec<f32>> {
        let valid = pcm_16k.len() as f32;
        if pcm_16k.is_empty() || valid == 0.0 {
            bail!("cannot embed empty audio");
        }
        let minimum = 8_000usize; // 0.5 seconds at 16 kHz
        let (audio, lens) = if pcm_16k.len() < minimum {
            let mut padded = pcm_16k.to_vec();
            padded.resize(minimum, 0.0);
            (padded, valid / minimum as f32)
        } else {
            (pcm_16k.to_vec(), 1.0)
        };
        let len = audio.len() as i64;
        let output = self.session.run(
            &[
                (
                    "wav",
                    OrtInput::F32 {
                        shape: vec![1, len],
                        data: audio,
                    },
                ),
                (
                    "lens",
                    OrtInput::F32 {
                        shape: vec![1],
                        data: vec![lens],
                    },
                ),
            ],
            "emb",
        )?;
        let embedding = output.as_f32()?;
        if embedding.is_empty() {
            bail!("ECAPA returned an empty embedding");
        }
        let norm = embedding
            .iter()
            .map(|value| f64::from(*value) * f64::from(*value))
            .sum::<f64>()
            .sqrt();
        if norm <= f64::EPSILON {
            bail!("ECAPA returned a zero embedding");
        }
        Ok(embedding
            .iter()
            .map(|value| (f64::from(*value) / norm) as f32)
            .collect())
    }
}

impl SpeakerEmbedder for EcapaEmbedder {
    fn embed(&mut self, pcm_16k: &[f32]) -> Result<Vec<f32>> {
        self.embed_audio(pcm_16k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_similarity_handles_identical_and_orthogonal_vectors() {
        assert!((OnlineDiarizer::cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(OnlineDiarizer::cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(OnlineDiarizer::cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    }

    #[test]
    fn online_clustering_assigns_first_heard_slots_and_thresholds() {
        let mut diarizer = OnlineDiarizer::new(0.45);
        let a = [1.0f32, 0.0, 0.0];
        let b = [0.0f32, 1.0, 0.0];
        assert_eq!(diarizer.assign(&a), 0);
        assert_eq!(diarizer.confirm(&a), Some(0));
        assert_eq!(diarizer.assign(&[0.9, 0.1, 0.0]), 0);
        assert_eq!(diarizer.confirm(&[0.9, 0.1, 0.0]), Some(0));
        assert_eq!(diarizer.assign(&b), 1);
        assert_eq!(diarizer.reject(), Some(1));
        assert_eq!(diarizer.speakers(), 1);
        assert!(MissingEmbedder.embed(&[0.0; 160]).is_err());
        // With a limit, a distant embedding stays on the nearest slot
        // instead of creating another speaker.
        let mut limited = OnlineDiarizer::with_limit(0.45, 1);
        assert_eq!(limited.assign(&a), 0);
        assert_eq!(limited.confirm(&a), Some(0));
        assert_eq!(limited.assign(&b), 0);
        assert_eq!(limited.confirm(&b), Some(0));
        assert_eq!(limited.speakers(), 1);
    }
}

//! Speaker embeddings and online cosine clustering for shared microphones.
//!
//! The clustering algorithm is pure Rust and unit-tested; an ONNX ECAPA
//! embedder plugs into the same trait when its model files are installed.

use anyhow::{Result, bail};

/// A speaker embedding model.
pub trait SpeakerEmbedder: Send {
    fn embed(&mut self, pcm_16k: &[f32]) -> Result<Vec<f32>>;
}

/// Online speaker clustering with first-heard slot numbering.
pub struct OnlineDiarizer {
    threshold: f32,
    centroids: Vec<Vec<f32>>,
    counts: Vec<usize>,
    pending: Option<u64>,
}

impl OnlineDiarizer {
    pub fn new(threshold: f32) -> Self {
        Self {
            threshold,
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
    }
}

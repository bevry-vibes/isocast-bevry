//! Native open-weight speech subsystem for Isocast.
//!
//! This crate holds provider traits and native implementations for automatic
//! speech recognition (whisper.cpp), speech translation, dubbing synthesis,
//! speaker embeddings and the model registry. It has no Python runtime and no
//! socket service boundary: the engine feeds it pre-mix audio buffers and
//! receives cues and PCM directly.

pub mod asr;
pub mod registry;
pub mod vad;

pub use asr::{Transcript, TranscriptSegment, WhisperAsr, clean_transcript, whisper_available};
pub use registry::{ModelKind, ModelRegistry, ModelSpec, default_cache_root};
pub use vad::{EnergyVad, VadConfig, VadEvent, resample};

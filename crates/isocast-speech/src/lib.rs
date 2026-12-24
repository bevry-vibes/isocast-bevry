//! Native open-weight speech subsystem for Isocast.
//!
//! This crate holds provider traits and native implementations for automatic
//! speech recognition (whisper.cpp), speech translation, dubbing synthesis,
//! speaker embeddings and the model registry. It has no Python runtime and no
//! socket service boundary: the engine feeds it pre-mix audio buffers and
//! receives cues and PCM directly.

pub mod asr;
pub mod diarize;
pub mod offline;
pub mod ort;
pub mod registry;
pub mod translate;
pub mod tts;
pub mod vad;

pub use asr::{Transcript, TranscriptSegment, WhisperAsr, clean_transcript, whisper_available};
pub use diarize::{EcapaEmbedder, MissingEmbedder, OnlineDiarizer, SpeakerEmbedder};
pub use offline::{
    Diarization, DiarizedSegment, diarize_file, ensure_whisper, read_wav_mono, say_voice,
    speak_file, transcribe_file, translate_once, write_wav_mono,
};
pub use registry::{ModelKind, ModelRegistry, ModelSpec, default_cache_root};
pub use translate::{Direction, OpusMt, translate_text};
pub use tts::{ArboTts, ArboVoice, TtsAudio};
pub use vad::{EnergyVad, VadConfig, VadEvent, resample};

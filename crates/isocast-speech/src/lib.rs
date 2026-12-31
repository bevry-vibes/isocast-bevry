//! Native open-weight speech subsystem for Isocast.
//!
//! This crate holds provider traits and native implementations for automatic
//! speech recognition (whisper.cpp), speech translation, dubbing synthesis,
//! speaker embeddings and the model registry. It has no Python runtime and no
//! socket service boundary: the engine feeds it pre-mix audio buffers and
//! receives cues and PCM directly.

pub mod asr;
pub mod atlas_tts;
pub mod cohere;
pub mod diarize;
pub mod echo_air;
pub mod kirinki;
mod mel128;
pub mod offline;
pub mod ort;
pub mod parakeet;
pub mod peel;
pub mod registry;
pub mod tiny_asr;
pub mod translate;
pub mod tts;
pub mod vad;
pub mod zonos3;

pub use asr::{Transcript, TranscriptSegment, WhisperAsr, clean_transcript, whisper_available};
pub use atlas_tts as atlas_tts_tts;
pub use cohere::CohereAsr;
pub use diarize::{EcapaEmbedder, MissingEmbedder, OnlineDiarizer, SpeakerEmbedder};
pub use echo_air as echo_air_tts;
pub use kirinki::KirinkiAsr;
pub use offline::{
    Diarization, DiarizedSegment, diarize_file, ensure_whisper, read_wav_mono, say_voice,
    speak_file, speak_file_with_engine, transcribe_file, transcribe_file_with_engine,
    translate_once, write_wav_mono,
};
pub use parakeet::ParakeetAsr;
pub use peel::PeelAsr;
pub use registry::{ModelKind, ModelRegistry, ModelSpec, default_cache_root};
pub use tiny_asr::{TinyAsr, TinyLanguageId};
pub use translate::{Direction, OpusMt, translate_text};
pub use tts::{ArboTts, ArboVoice, TtsAudio};
pub use vad::{EnergyVad, SileroVad, VadConfig, VadEvent, resample};
pub use zonos3::Zonos3;

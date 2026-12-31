//! Offline file-based speech operations shared by the CLI, daemon and MCP.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::asr::{Transcript, WhisperAsr, clean_transcript, whisper_available};
use crate::diarize::{EcapaEmbedder, OnlineDiarizer};
use crate::registry::ModelRegistry;
use crate::translate::translate_text;
use crate::tts::{ArboTts, ArboVoice, TtsAudio};
use crate::vad::{EnergyVad, VadConfig, VadEvent, resample};

/// Read a 16-bit PCM or 32-bit float WAV file, mixing channels to mono.
#[allow(clippy::chunks_exact_to_as_chunks)]
pub fn read_wav_mono(path: &Path) -> Result<(u32, Vec<f32>)> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("{} is not a WAV file", path.display());
    }
    let mut offset = 12;
    let mut rate = 0u32;
    let mut channels = 1u16;
    let mut bits = 16u16;
    let mut format = 1u16;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let len = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if offset + 8 + len > bytes.len() {
            break;
        }
        let body = &bytes[offset + 8..offset + 8 + len];
        if id == b"fmt " && body.len() >= 16 {
            format = u16::from_le_bytes(body[0..2].try_into().unwrap());
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap()).max(1);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
        } else if id == b"data" {
            let ch = channels as usize;
            let mut samples = Vec::new();
            match (format, bits) {
                (1, 16) => {
                    for frame in body.chunks_exact(2 * ch) {
                        let sum: i32 = frame
                            .chunks_exact(2)
                            .map(|s| i16::from_le_bytes(s.try_into().unwrap()) as i32)
                            .sum();
                        samples.push(sum as f32 / (ch as f32 * 32768.0));
                    }
                }
                (3, 32) => {
                    for frame in body.chunks_exact(4 * ch) {
                        let sum: f32 = frame
                            .chunks_exact(4)
                            .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
                            .sum();
                        samples.push(sum / ch as f32);
                    }
                }
                _ => bail!("only 16-bit PCM and 32-bit float WAV files are supported"),
            }
            return Ok((rate, samples));
        }
        offset += 8 + len + (len % 2);
    }
    bail!("{} has no audio data", path.display())
}

/// Write mono samples as a 16-bit PCM WAV file, creating parent folders.
pub fn write_wav_mono(path: &Path, rate: u32, samples: &[f32]) -> Result<()> {
    let channels = 1u16;
    let bits = 16u16;
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Ensure the Whisper model for `language` (`en` uses small.en; other
/// languages use multilingual small) is cached and verified.
pub fn ensure_whisper(
    language: &str,
    translate: bool,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf> {
    if !whisper_available() {
        bail!(
            "Whisper is not linked in this build (whisper.cpp headers/library missing at build time)"
        );
    }
    let model_id = if language.starts_with("en") && !translate {
        "whisper-small-en"
    } else {
        "whisper-small"
    };
    let spec = ModelRegistry::spec(model_id)?;
    let path = registry.path(spec);
    if !path.is_file() || !registry.verify(spec).unwrap_or(false) {
        registry.ensure(spec, progress)?;
    }
    Ok(path)
}

/// Synthesize speech with macOS's built-in `say` voice adapter, returning
/// 48 kHz mono samples. Other platforms return an unsupported error.
#[cfg(target_os = "macos")]
pub fn say_voice(text: &str, voice: &str) -> Result<Vec<f32>> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let voice = voice.trim();
    if voice.is_empty() {
        bail!("say voice name is empty");
    }
    let unique = SEQ.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("isocast-say-{}-{unique}.wav", std::process::id()));
    let status = std::process::Command::new("/usr/bin/say")
        .arg("-v")
        .arg(voice)
        .args(["--file-format=WAVE", "--data-format=LEI16@48000", "-o"])
        .arg(&path)
        .arg(text)
        .status()
        .with_context(|| "running /usr/bin/say")?;
    if !status.success() {
        let _ = fs::remove_file(&path);
        bail!("/usr/bin/say failed with {status}");
    }
    let result = read_wav_mono(&path);
    let _ = fs::remove_file(&path);
    let (rate, samples) = result?;
    Ok(if rate == 48_000 {
        samples
    } else {
        resample(&samples, rate, 48_000)
    })
}

/// The macOS `say` adapter is only available on macOS.
#[cfg(not(target_os = "macos"))]
pub fn say_voice(_text: &str, _voice: &str) -> Result<Vec<f32>> {
    bail!("macOS say voices are only available on macOS")
}

/// Transcribe a WAV file with the selected ASR engine.
pub fn transcribe_file_with_engine(
    path: &Path,
    language: &str,
    translate: bool,
    engine: &str,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Transcript> {
    let engine = engine.trim().to_ascii_lowercase().replace('-', "_");
    match engine.as_str() {
        "" | "whisper" => {
            let model = ensure_whisper(language, translate, registry, progress)?;
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = WhisperAsr::new(model, 6, cfg!(target_os = "macos"));
            asr.transcribe(&pcm, language, translate)
        }
        "tiny_asr" | "tinyasr" => {
            if translate {
                bail!("TinyASR does not support translate; transcribe and use speech translate");
            }
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::tiny_asr::TinyAsr::load(language, registry)?;
            asr.transcribe(&pcm)
        }
        "peel" | "peel_listen_1" => {
            if translate {
                bail!(
                    "Peel Listen 1 does not support translate; transcribe and use speech translate"
                );
            }
            if !language.trim().to_ascii_lowercase().starts_with("en") {
                bail!("Peel Listen 1 understands English only");
            }
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::peel::PeelAsr::load(registry)?;
            asr.transcribe(&pcm)
        }
        "kirinki" | "kirinki_110m" => {
            if translate {
                bail!(
                    "Kirinki-110M does not support translate; transcribe and use speech translate"
                );
            }
            if !language.trim().to_ascii_lowercase().starts_with("en") {
                bail!("Kirinki-110M understands English only");
            }
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::kirinki::KirinkiAsr::load(registry)?;
            asr.transcribe(&pcm)
        }
        "cohere" | "cohere_nano" | "cohere-nano" => {
            if translate {
                bail!(
                    "Cohere Transcribe 2 does not support translate; transcribe and use speech translate"
                );
            }
            let prompt = crate::cohere::prompt_language(language)?;
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::cohere::CohereAsr::load(registry)?;
            asr.transcribe(&pcm, prompt)
        }
        "parakeet" | "parakeet_ultra" | "parakeet-ultra" => {
            if translate {
                bail!(
                    "Parakeet Ultra does not support translate; transcribe and use speech translate"
                );
            }
            let prompt = crate::parakeet::prompt_language(language)?;
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::parakeet::ParakeetAsr::load(registry)?;
            asr.transcribe(&pcm, prompt)
        }
        "parakeet_redux" | "parakeet-redux" => {
            if translate {
                bail!(
                    "Parakeet Redux does not support translate; transcribe and use speech translate"
                );
            }
            let prompt = crate::parakeet::prompt_language(language)?;
            let (rate, mono) = read_wav_mono(path)?;
            let pcm = resample(&mono, rate, 16_000);
            let asr = crate::parakeet::ParakeetAsr::load_model(registry, "parakeet-redux")?;
            asr.transcribe(&pcm, prompt)
        }
        other => {
            bail!(
                "unknown ASR engine {other:?}; choose whisper, tiny_asr, peel, kirinki, cohere, parakeet, or parakeet_redux"
            )
        }
    }
}

/// Transcribe a WAV file with Whisper; `translate` asks Whisper for English.
pub fn transcribe_file(
    path: &Path,
    language: &str,
    translate: bool,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Transcript> {
    transcribe_file_with_engine(path, language, translate, "whisper", registry, progress)
}

/// Translate text with the local OPUS-MT pair.
pub fn translate_once(
    text: &str,
    from: &str,
    to: &str,
    registry: &ModelRegistry,
) -> Result<String> {
    translate_text(from, to, text, registry)
}

/// Synthesize text to a 48 kHz mono WAV file with the selected TTS engine.
pub fn speak_file_with_engine(
    text: &str,
    voice: &str,
    speed: f32,
    engine: &str,
    output: &Path,
    registry: &ModelRegistry,
) -> Result<TtsAudio> {
    let engine = engine.trim().to_ascii_lowercase().replace('-', "_");
    match engine.as_str() {
        "" | "arbo" => {
            let voice = ArboVoice::parse(voice)?;
            let mut tts = ArboTts::load(voice, registry)?;
            let audio = tts.synthesize(text, speed)?;
            write_wav_mono(output, 48_000, &audio.samples)?;
            Ok(audio)
        }
        "echo_air" | "echoair" => {
            if (speed - 1.0).abs() > 1e-6 {
                bail!("Echo-Air does not support speed control");
            }
            let audio = crate::echo_air::synthesize(text, registry)?;
            write_wav_mono(output, 48_000, &audio.samples)?;
            Ok(audio)
        }
        "zonos3" | "zonos3_mini" | "zonos3-mini" => {
            if (speed - 1.0).abs() > 1e-6 {
                bail!("ZONOS3-Mini does not support speed control");
            }
            let server = crate::zonos3::Zonos3::start(registry)?;
            let audio = server.synthesize(text)?;
            write_wav_mono(output, 48_000, &audio.samples)?;
            Ok(audio)
        }
        "atlas" | "atlas_tts" => {
            if (speed - 1.0).abs() > 1e-6 {
                bail!("atlas-tts does not support speed control");
            }
            let audio = crate::atlas_tts::synthesize(text, registry)?;
            write_wav_mono(output, 48_000, &audio.samples)?;
            Ok(audio)
        }
        other => bail!("unknown TTS engine {other:?}; choose arbo, echo_air, zonos3, or atlas"),
    }
}

/// Synthesize text to a 48 kHz mono WAV file with ArboTTS.
pub fn speak_file(
    text: &str,
    voice: &str,
    speed: f32,
    output: &Path,
    registry: &ModelRegistry,
) -> Result<TtsAudio> {
    speak_file_with_engine(text, voice, speed, "arbo", output, registry)
}

/// One diarized utterance from a batch file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiarizedSegment {
    /// Zero-based speaker slot, assigned in first-heard order.
    pub speaker: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Batch diarization result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diarization {
    pub segments: Vec<DiarizedSegment>,
    pub speakers: usize,
    pub elapsed_ms: f64,
}

/// Voice-activity slice a WAV file, embed each utterance with ECAPA, cluster
/// speakers online, and transcribe each utterance with Whisper.
pub fn diarize_file(
    path: &Path,
    language: &str,
    threshold: f32,
    registry: &ModelRegistry,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Diarization> {
    let started = std::time::Instant::now();
    let model = ensure_whisper(language, false, registry, progress)?;
    let (rate, mono) = read_wav_mono(path)?;
    let pcm = resample(&mono, rate, 16_000);
    let mut vad = EnergyVad::new(
        16_000,
        VadConfig {
            max_speech_ms: 10_000,
            ..VadConfig::default()
        },
    );
    let mut utterances = Vec::new();
    for event in vad.push(&pcm, 0) {
        if let VadEvent::Utterance {
            samples_16k,
            start_ms,
            end_ms,
            ..
        } = event
        {
            utterances.push((samples_16k, start_ms, end_ms));
        }
    }
    // Flush speech still open at the end of the file.
    let tail = vec![0.0f32; 16_000];
    for event in vad.push(&tail, (pcm.len() as u64 * 1000) / 16_000) {
        if let VadEvent::Utterance {
            samples_16k,
            start_ms,
            end_ms,
            ..
        } = event
        {
            utterances.push((samples_16k, start_ms, end_ms));
        }
    }
    let mut embedder = EcapaEmbedder::load(registry)?;
    let asr = WhisperAsr::new(model, 6, cfg!(target_os = "macos"));
    let mut diarizer = OnlineDiarizer::new(threshold);
    let mut segments = Vec::new();
    for (samples, start_ms, end_ms) in utterances {
        let transcript = asr.transcribe(&samples, language, false)?;
        let text = clean_transcript(&transcript.text());
        if text.is_empty() {
            continue;
        }
        let embedding = embedder.embed_audio(&samples)?;
        let speaker = diarizer.assign(&embedding);
        diarizer.confirm(&embedding);
        segments.push(DiarizedSegment {
            speaker,
            start_ms,
            end_ms,
            text,
        });
    }
    Ok(Diarization {
        segments,
        speakers: diarizer.speakers(),
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_say_produces_audio() {
        let samples = say_voice("Hello from Isocast", "Samantha").unwrap();
        assert!(samples.len() > 4_000, "expected speech samples");
        assert!(samples.iter().any(|sample| sample.abs() > 0.01));
    }

    #[test]
    fn wav_round_trip_keeps_mono_samples() {
        let path =
            std::env::temp_dir().join(format!("isocast-speech-wav-{}.wav", std::process::id()));
        let samples = vec![0.0f32, 0.5, -0.5, 0.25];
        write_wav_mono(&path, 48_000, &samples).unwrap();
        let (rate, read) = read_wav_mono(&path).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(read.len(), 4);
        for (a, b) in samples.iter().zip(read) {
            assert!((a - b).abs() < 1e-4);
        }
        let _ = fs::remove_file(path);
    }
}

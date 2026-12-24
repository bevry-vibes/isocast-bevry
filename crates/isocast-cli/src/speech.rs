//! Offline native speech operations shared with the engine backends.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use isocast_speech::{
    ArboTts, ArboVoice, ModelRegistry, WhisperAsr, resample, translate_text, whisper_available,
};

#[derive(Subcommand)]
pub enum Command {
    /// Transcribe a 16-bit PCM WAV file with Whisper.
    Transcribe {
        input: PathBuf,
        /// Spoken language code: en or id.
        #[arg(long, default_value = "en")]
        language: String,
        /// Translate the transcript to English (Whisper translate).
        #[arg(long)]
        translate: bool,
        #[arg(long)]
        json: bool,
    },
    /// Translate text with the local OPUS-MT model (en/id directions).
    Translate {
        text: String,
        #[arg(long, default_value = "en")]
        from: String,
        #[arg(long, default_value = "id")]
        to: String,
        #[arg(long)]
        json: bool,
    },
    /// Synthesize speech into a 48 kHz mono 16-bit WAV with ArboTTS.
    Speak {
        text: String,
        #[arg(long, short)]
        output: Option<PathBuf>,
        #[arg(long, default_value = "nina")]
        voice: String,
        #[arg(long, default_value_t = 1.0)]
        speed: f32,
        #[arg(long)]
        json: bool,
    },
    /// List the native speech models and whether they are cached and ready.
    Models {
        #[arg(long)]
        json: bool,
    },
}

pub fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Transcribe {
            input,
            language,
            translate,
            json,
        } => transcribe(&input, &language, translate, json)?,
        Command::Translate {
            text,
            from,
            to,
            json,
        } => translate(&text, &from, &to, json)?,
        Command::Speak {
            text,
            output,
            voice,
            speed,
            json,
        } => speak(&text, output.as_deref(), &voice, speed, json)?,
        Command::Models { json } => models(json)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn read_wav(path: &Path) -> Result<(u32, Vec<f32>)> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        bail!("{} is not a WAV file", path.display());
    }
    let mut offset = 12;
    let mut rate = 0u32;
    let mut channels = 1u16;
    let mut bits = 16u16;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let len = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        if offset + 8 + len > bytes.len() {
            break;
        }
        let body = &bytes[offset + 8..offset + 8 + len];
        if id == b"fmt " {
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
        } else if id == b"data" {
            let ch = channels.max(1) as usize;
            let mut samples = Vec::new();
            match bits {
                16 => {
                    for frame in body.chunks_exact(2 * ch) {
                        let sum: i32 = frame
                            .chunks_exact(2)
                            .map(|s| i16::from_le_bytes(s.try_into().unwrap()) as i32)
                            .sum();
                        samples.push(sum as f32 / (ch as f32 * 32768.0));
                    }
                }
                32 => {
                    for frame in body.chunks_exact(4 * ch) {
                        let sum: f32 = frame
                            .chunks_exact(4)
                            .map(|s| f32::from_le_bytes(s.try_into().unwrap()))
                            .sum();
                        samples.push(sum / ch as f32);
                    }
                }
                _ => bail!("only 16-bit and 32-bit float WAV files are supported"),
            }
            return Ok((rate, samples));
        }
        offset += 8 + len + (len % 2);
    }
    bail!("{} has no audio data", path.display())
}

fn transcribe(input: &Path, language: &str, translate: bool, json: bool) -> Result<()> {
    if !whisper_available() {
        bail!("Whisper is not linked in this build");
    }
    let registry = ModelRegistry::default();
    let model_id = if language == "en" {
        "whisper-small-en"
    } else {
        "whisper-small"
    };
    let spec = ModelRegistry::spec(model_id)?;
    let model_path = registry.path(spec);
    if !model_path.is_file() {
        registry.ensure(spec, &mut |read, total| {
            if total > 0 {
                eprint!(
                    "\rDownloading {}: {:.0}%",
                    spec.name,
                    read as f64 * 100.0 / total as f64
                );
            }
        })?;
        eprintln!();
    }
    let (rate, mono) = read_wav(input)?;
    let pcm = resample(&mono, rate, 16_000);
    let asr = WhisperAsr::new(model_path, 4, false);
    let transcript = asr.transcribe(&pcm, language, translate)?;
    let text = transcript.text();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "text": text,
                "elapsed_ms": transcript.elapsed_ms,
                "segments": transcript.segments.iter().map(|s| serde_json::json!({
                    "start_ms": s.start_ms,
                    "end_ms": s.end_ms,
                    "text": s.text,
                })).collect::<Vec<_>>(),
            })
        );
    } else {
        println!("{text}");
    }
    Ok(())
}

fn translate(text: &str, from: &str, to: &str, json: bool) -> Result<()> {
    let registry = ModelRegistry::default();
    let translated = translate_text(from, to, text, &registry)?;
    if json {
        println!(
            "{}",
            serde_json::json!({"text": translated, "from": from, "to": to})
        );
    } else {
        println!("{translated}");
    }
    Ok(())
}

fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + samples.len() * 2);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&48_000u32.to_le_bytes());
    bytes.extend_from_slice(&(48_000u32 * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)?;
    Ok(())
}

fn speak(text: &str, output: Option<&Path>, voice: &str, speed: f32, json: bool) -> Result<()> {
    let registry = ModelRegistry::default();
    let voice = ArboVoice::parse(voice)?;
    let mut tts = ArboTts::load(voice, &registry)?;
    let audio = tts.synthesize(text, speed)?;
    let path = output
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("speech.wav"));
    write_wav(&path, &audio.samples)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "path": path,
                "samples": audio.samples.len(),
                "duration_seconds": audio.samples.len() as f64 / 48_000.0,
                "elapsed_ms": audio.elapsed_ms,
                "voice": voice.id(),
            })
        );
    } else {
        println!(
            "Wrote {} ({:.2} s, {:.0} ms)",
            path.display(),
            audio.samples.len() as f64 / 48_000.0,
            audio.elapsed_ms
        );
    }
    Ok(())
}

fn models(json: bool) -> Result<()> {
    let registry = ModelRegistry::default();
    let statuses = registry.statuses();
    if json {
        println!("{}", serde_json::to_string_pretty(&statuses)?);
    } else {
        for status in statuses {
            println!(
                "{:<30} {:<10} {:<12} {}",
                status.id,
                status.license,
                if status.installed { "ready" } else { "missing" },
                status.path.as_deref().unwrap_or("")
            );
        }
    }
    Ok(())
}

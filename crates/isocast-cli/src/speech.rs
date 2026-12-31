//! Offline native speech operations shared with the engine backends.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Subcommand;
use isocast_speech::{
    ModelRegistry, diarize_file, speak_file_with_engine, transcribe_file_with_engine,
    translate_once,
};

#[derive(Subcommand)]
pub enum Command {
    /// Transcribe a 16-bit PCM WAV file with Whisper, TinyASR, Peel, Kirinki, Cohere, Parakeet, or Parakeet Redux.
    Transcribe {
        input: PathBuf,
        /// Spoken language code: en or id.
        #[arg(long, default_value = "en")]
        language: String,
        /// ASR engine: whisper, tiny_asr, peel, kirinki, cohere, parakeet, or parakeet_redux.
        #[arg(long = "asr-engine", default_value = "whisper")]
        asr_engine: String,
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
    /// Synthesize speech into a 48 kHz mono 16-bit WAV with ArboTTS, Echo-Air, atlas-tts, or ZONOS3-Mini.
    Speak {
        text: String,
        #[arg(long, short)]
        output: Option<PathBuf>,
        /// TTS engine: arbo, echo_air, atlas, or zonos3.
        #[arg(long = "tts-engine", default_value = "arbo")]
        tts_engine: String,
        #[arg(long, default_value = "nina")]
        voice: String,
        #[arg(long, default_value_t = 1.0)]
        speed: f32,
        #[arg(long)]
        json: bool,
    },
    /// Slice speech with VAD, cluster speakers with ECAPA embeddings, and
    /// transcribe each utterance with Whisper.
    Diarize {
        input: PathBuf,
        #[arg(long, default_value = "en")]
        language: String,
        #[arg(long, default_value_t = 0.45)]
        threshold: f32,
        #[arg(long)]
        json: bool,
    },
    /// List the native speech models and whether they are cached and ready.
    Models {
        #[arg(long)]
        json: bool,
    },
}

fn progress(read: u64, total: u64) {
    if total > 0 {
        eprint!(
            "\rDownloading model: {:.0}%",
            read as f64 * 100.0 / total as f64
        );
    }
}

fn transcribe(
    input: &Path,
    language: &str,
    engine: &str,
    translate: bool,
    registry: &ModelRegistry,
    json: bool,
) -> Result<()> {
    let mut printed = false;
    let transcript = transcribe_file_with_engine(
        input,
        language,
        translate,
        engine,
        registry,
        &mut |read, total| {
            progress(read, total);
            printed = true;
        },
    )?;
    if printed {
        eprintln!();
    }
    let text = transcript.text();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "text": text,
                "language": language,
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

fn translate(text: &str, from: &str, to: &str, registry: &ModelRegistry, json: bool) -> Result<()> {
    let translated = translate_once(text, from, to, registry)?;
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

fn speak(
    text: &str,
    output: Option<&Path>,
    engine: &str,
    voice: &str,
    speed: f32,
    registry: &ModelRegistry,
    json: bool,
) -> Result<()> {
    let path = output
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("speech.wav"));
    let audio = speak_file_with_engine(text, voice, speed, engine, &path, registry)?;
    let normalized = engine.trim().to_ascii_lowercase().replace('-', "_");
    let spoken_voice = if matches!(
        normalized.as_str(),
        "echo_air" | "echoair" | "zonos3" | "zonos3_mini" | "atlas" | "atlas_tts"
    ) {
        "default".to_string()
    } else {
        isocast_speech::ArboVoice::parse(voice)?.id().to_string()
    };
    if json {
        println!(
            "{}",
            serde_json::json!({
                "path": path,
                "engine": normalized,
                "samples": audio.samples.len(),
                "duration_seconds": audio.samples.len() as f64 / 48_000.0,
                "elapsed_ms": audio.elapsed_ms,
                "voice": spoken_voice,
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

fn diarize(
    input: &Path,
    language: &str,
    threshold: f32,
    registry: &ModelRegistry,
    json: bool,
) -> Result<()> {
    if !(0.0..=1.0).contains(&threshold) {
        bail!("--threshold must be between 0 and 1");
    }
    let mut printed = false;
    let result = diarize_file(input, language, threshold, registry, &mut |read, total| {
        progress(read, total);
        printed = true;
    })?;
    if printed {
        eprintln!();
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&result)?);
    } else {
        for segment in &result.segments {
            println!(
                "[{:.2}-{:.2}] SPEAKER_{:02}: {}",
                segment.start_ms as f64 / 1000.0,
                segment.end_ms as f64 / 1000.0,
                segment.speaker + 1,
                segment.text
            );
        }
        println!(
            "{} speaker(s), {} segment(s), {:.0} ms",
            result.speakers,
            result.segments.len(),
            result.elapsed_ms
        );
    }
    Ok(())
}

pub fn run(command: Command) -> Result<ExitCode> {
    let registry = ModelRegistry::default();
    match command {
        Command::Transcribe {
            input,
            language,
            asr_engine,
            translate,
            json,
        } => transcribe(&input, &language, &asr_engine, translate, &registry, json)?,
        Command::Translate {
            text,
            from,
            to,
            json,
        } => translate(&text, &from, &to, &registry, json)?,
        Command::Speak {
            text,
            output,
            tts_engine,
            voice,
            speed,
            json,
        } => speak(
            &text,
            output.as_deref(),
            &tts_engine,
            &voice,
            speed,
            &registry,
            json,
        )?,
        Command::Diarize {
            input,
            language,
            threshold,
            json,
        } => diarize(&input, &language, threshold, &registry, json)?,
        Command::Models { json } => {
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
        }
    }
    Ok(ExitCode::SUCCESS)
}

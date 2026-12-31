//! Offline native speech operations exposed through the daemon method table.

use anyhow::{Context, Result};
use isocast_protocol::speech::{
    SpeechDiarization, SpeechDiarizeParams, SpeechDiarizedSegment, SpeechSegment,
    SpeechSpeakParams, SpeechSpoken, SpeechTranscribeParams, SpeechTranscription,
    SpeechTranslateParams, SpeechTranslation,
};
use isocast_speech::{
    ArboVoice, ModelRegistry, diarize_file, speak_file_with_engine, transcribe_file_with_engine,
    translate_once,
};

pub(crate) fn transcribe(params: SpeechTranscribeParams) -> Result<SpeechTranscription> {
    let registry = ModelRegistry::default();
    let transcript = transcribe_file_with_engine(
        &params.path,
        &params.language,
        params.translate,
        &params.engine,
        &registry,
        &mut |_, _| {},
    )
    .with_context(|| format!("transcribing {}", params.path.display()))?;
    Ok(SpeechTranscription {
        text: transcript.text(),
        language: params.language,
        segments: transcript
            .segments
            .into_iter()
            .map(|segment| SpeechSegment {
                start_ms: segment.start_ms,
                end_ms: segment.end_ms,
                text: segment.text,
            })
            .collect(),
        elapsed_ms: transcript.elapsed_ms,
    })
}

pub(crate) fn translate(params: SpeechTranslateParams) -> Result<SpeechTranslation> {
    let registry = ModelRegistry::default();
    let text = translate_once(&params.text, &params.from, &params.to, &registry)?;
    Ok(SpeechTranslation {
        text,
        from: params.from,
        to: params.to,
    })
}

pub(crate) fn speak(params: SpeechSpeakParams) -> Result<SpeechSpoken> {
    if params.speed <= 0.0 || !params.speed.is_finite() {
        anyhow::bail!("speed must be a positive number");
    }
    let registry = ModelRegistry::default();
    let audio = speak_file_with_engine(
        &params.text,
        &params.voice,
        params.speed,
        &params.engine,
        &params.output,
        &registry,
    )?;
    let engine = params.engine.trim().to_ascii_lowercase().replace('-', "_");
    let voice = if matches!(
        engine.as_str(),
        "echo_air" | "echoair" | "zonos3" | "zonos3_mini" | "atlas" | "atlas_tts"
    ) {
        "default".to_string()
    } else {
        ArboVoice::parse(&params.voice)?.id().to_string()
    };
    Ok(SpeechSpoken {
        path: params.output,
        voice,
        samples: audio.samples.len(),
        duration_seconds: audio.samples.len() as f64 / 48_000.0,
        elapsed_ms: audio.elapsed_ms,
    })
}

pub(crate) fn diarize(params: SpeechDiarizeParams) -> Result<SpeechDiarization> {
    if !(0.0..=1.0).contains(&params.threshold) {
        anyhow::bail!("threshold must be between 0 and 1");
    }
    let registry = ModelRegistry::default();
    let result = diarize_file(
        &params.path,
        &params.language,
        params.threshold,
        &registry,
        &mut |_, _| {},
    )
    .with_context(|| format!("diarizing {}", params.path.display()))?;
    Ok(SpeechDiarization {
        speakers: result.speakers,
        segments: result
            .segments
            .into_iter()
            .map(|segment| SpeechDiarizedSegment {
                speaker: segment.speaker,
                start_ms: segment.start_ms,
                end_ms: segment.end_ms,
                text: segment.text,
            })
            .collect(),
        elapsed_ms: result.elapsed_ms,
    })
}

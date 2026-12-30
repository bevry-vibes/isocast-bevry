use std::path::Path;

use isocast_speech::{ModelRegistry, SileroVad, VadConfig, VadEvent, read_wav_mono, resample};

#[test]
fn silero_vad_detects_speech_when_cached() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("tinyasr-vad").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Silero VAD model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample).expect("wav");
    let pcm48 = resample(&mono, rate, 48_000);
    let mut vad = SileroVad::load(&registry, VadConfig::live()).expect("load silero vad");
    let mut events = Vec::new();
    let mut start_ms = 0u64;
    for chunk in pcm48.chunks(960) {
        events.extend(vad.push(chunk, start_ms));
        start_ms += (chunk.len() as u64 * 1000) / 48_000;
    }
    let utterances: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            VadEvent::Utterance {
                start_ms,
                end_ms,
                samples_16k,
                ..
            } => Some((*start_ms, *end_ms, samples_16k.len())),
            _ => None,
        })
        .collect();
    let partials = events
        .iter()
        .filter(|event| matches!(event, VadEvent::Partial { .. }))
        .count();
    eprintln!(
        "silero vad: {} utterances, {} partials, first={:?}",
        utterances.len(),
        partials,
        utterances.first()
    );
    assert!(!utterances.is_empty(), "expected at least one utterance");
    assert!(
        utterances
            .iter()
            .any(|(start, end, samples)| end > start && *samples > 8_000),
        "expected utterance audio, got {utterances:?}"
    );
}

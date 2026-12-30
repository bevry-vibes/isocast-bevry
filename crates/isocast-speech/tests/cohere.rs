use std::path::Path;

use isocast_speech::{CohereAsr, ModelRegistry, read_wav_mono, resample};

#[test]
fn transcribes_english_with_cohere_when_cached() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("cohere-nano").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Cohere Transcribe 2.0 Nano model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample).expect("wav");
    let pcm = resample(&mono, rate, 16_000);
    let asr = CohereAsr::load(&registry).expect("load cohere");
    let transcript = asr.transcribe(&pcm, Some("en")).expect("transcribe");
    let text = transcript.text().to_lowercase();
    eprintln!("cohere: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(text.contains("hello"), "expected greeting, got {text}");
    assert!(
        text.contains("shared microphone"),
        "expected caption phrase, got {text}"
    );
    assert!(text.contains("welcome"), "expected welcome, got {text}");
    let auto = asr.transcribe(&pcm, None).expect("auto transcribe");
    assert_eq!(auto.language.as_deref(), Some("en"));
    assert!(auto.text().to_lowercase().contains("shared microphone"));
}

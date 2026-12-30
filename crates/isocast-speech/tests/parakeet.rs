use std::path::Path;

use isocast_speech::{ModelRegistry, ParakeetAsr, read_wav_mono, resample};

#[test]
fn transcribes_english_with_parakeet_when_cached() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("parakeet-ultra").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Parakeet Ultra model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample).expect("wav");
    let pcm = resample(&mono, rate, 16_000);
    let asr = ParakeetAsr::load(&registry).expect("load parakeet");
    let transcript = asr.transcribe(&pcm, Some("en")).expect("transcribe");
    let text = transcript.text().to_lowercase();
    eprintln!("parakeet: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(text.contains("hello"), "expected greeting, got {text}");
    assert!(
        text.contains("microphone"),
        "expected microphone phrase, got {text}"
    );
    assert!(text.contains("welcome"), "expected welcome, got {text}");
}

#[test]
fn transcribes_english_with_parakeet_redux_when_cached() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("parakeet-redux").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Parakeet Redux model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample).expect("wav");
    let pcm = resample(&mono, rate, 16_000);
    let asr = ParakeetAsr::load_model(&registry, "parakeet-redux").expect("load parakeet redux");
    let transcript = asr.transcribe(&pcm, Some("en")).expect("transcribe");
    let text = transcript.text().to_lowercase();
    eprintln!("parakeet redux: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(text.contains("hello"), "expected greeting, got {text}");
    assert!(
        text.contains("microphone"),
        "expected microphone phrase, got {text}"
    );
    assert!(text.contains("welcome"), "expected welcome, got {text}");
}

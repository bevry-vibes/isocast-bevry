use std::path::Path;

use isocast_speech::{ModelRegistry, PeelAsr, read_wav_mono, resample};

#[test]
fn transcribes_english_with_peel_when_cached() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("peel-listen-1").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Peel model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample).expect("wav");
    let pcm = resample(&mono, rate, 16_000);
    let asr = PeelAsr::load(&registry).expect("load peel");
    let transcript = asr.transcribe(&pcm).expect("transcribe");
    let text = transcript.text().to_lowercase();
    eprintln!("peel: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(text.contains("hello"), "expected greeting, got {text}");
    assert!(text.contains("welcome"), "expected welcome, got {text}");
}

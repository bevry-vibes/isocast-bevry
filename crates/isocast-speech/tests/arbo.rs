use std::env;

use isocast_speech::tts::{id_text_to_phonemes, normalize_id_text};
use isocast_speech::{ArboTts, ArboVoice, ModelRegistry, WhisperAsr, resample};

#[test]
fn arbo_tts_synthesizes_recognizable_indonesian_when_configured() {
    let Ok(onnx_lib) = env::var("ISOCAST_ONNXRUNTIME_LIB") else {
        eprintln!("skip: ISOCAST_ONNXRUNTIME_LIB is not set");
        return;
    };
    unsafe { env::set_var("ISOCAST_ONNXRUNTIME_LIB", &onnx_lib) };
    let registry = ModelRegistry::default();
    let mut tts = ArboTts::load(ArboVoice::Nina, &registry).expect("arbo tts loads");
    let text = "Halo semua, selamat datang ke show ini.";
    eprintln!("normalized: {:?}", normalize_id_text(text));
    eprintln!(
        "phonemes: {:?}",
        id_text_to_phonemes(&normalize_id_text(text))
    );
    let audio = tts.synthesize(text, 1.0).expect("synthesize");
    eprintln!(
        "arbo {} samples ({:.2}s) in {:.0} ms",
        audio.samples.len(),
        audio.samples.len() as f32 / 48_000.0,
        audio.elapsed_ms
    );
    assert!(
        audio.samples.len() > 48_000,
        "expected more than one second"
    );
    assert!(audio.samples.iter().all(|s| s.is_finite()));
    let peak = audio.samples.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    assert!((peak - 0.85).abs() < 0.05, "peak {peak}");
    let whisper_spec = ModelRegistry::spec("whisper-small").unwrap();
    let whisper_path = registry.path(whisper_spec);
    if whisper_path.is_file() {
        let pcm = resample(&audio.samples, 48_000, 16_000);
        let asr = WhisperAsr::new(whisper_path, 4, false);
        let transcript = asr.transcribe(&pcm, "id", false).expect("whisper");
        let text = transcript.text().to_lowercase();
        eprintln!("transcript: {text}");
        assert!(
            text.contains("halo") || text.contains("selamat") || text.contains("datang"),
            "expected recognizable greeting, got {text}"
        );
    }
}

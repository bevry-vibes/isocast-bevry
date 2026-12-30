use std::fs;
use std::path::Path;

use isocast_speech::{ModelRegistry, TinyAsr, TinyLanguageId, resample};

fn read_wav_mono(path: &Path) -> (u32, Vec<f32>) {
    let bytes = fs::read(path).expect("wav bytes");
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut offset = 12;
    let mut rate = 0u32;
    let mut channels = 1u16;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let len = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let body = &bytes[offset + 8..offset + 8 + len];
        if id == b"fmt " {
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            assert_eq!(u16::from_le_bytes(body[14..16].try_into().unwrap()), 16);
        } else if id == b"data" {
            let mut out = Vec::with_capacity(body.len() / 2 / channels as usize);
            for frame in body.chunks_exact(2 * channels as usize) {
                let sum: i32 = frame
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| i16::from_le_bytes(*s) as i32)
                    .sum();
                out.push(sum as f32 / (channels as f32 * 32768.0));
            }
            return (rate, out);
        }
        offset += 8 + len + (len % 2);
    }
    panic!("no data chunk");
}

#[test]
fn transcribes_english_and_indonesian_with_tinyasr_when_cached() {
    let registry = ModelRegistry::default();
    let en_spec = ModelRegistry::spec("tinyasr-en").unwrap();
    let id_spec = ModelRegistry::spec("tinyasr-id").unwrap();
    let vad_spec = ModelRegistry::spec("tinyasr-vad").unwrap();
    if !registry.status(en_spec).installed
        || !registry.status(id_spec).installed
        || !registry.status(vad_spec).installed
    {
        eprintln!("skip: TinyASR models are not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample);
    let pcm = resample(&mono, rate, 16_000);
    let en = TinyAsr::load("en", &registry).expect("load tinyasr en");
    let transcript = en.transcribe(&pcm).expect("transcribe en");
    let text = transcript.text().to_lowercase();
    eprintln!("tinyasr en: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(
        text.contains("hello") || text.contains("welcome"),
        "expected English greeting, got {text}"
    );

    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/expected/genesis-1-1-id.wav");
    let (rate, mono) = read_wav_mono(&sample);
    let pcm = resample(&mono, rate, 16_000);
    let id = TinyAsr::load("id", &registry).expect("load tinyasr id");
    let transcript = id.transcribe(&pcm).expect("transcribe id");
    let text = transcript.text().to_lowercase();
    eprintln!("tinyasr id: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(
        text.contains("allah") || text.contains("bumi"),
        "expected Indonesian verse, got {text}"
    );

    let lid_spec = ModelRegistry::spec("tinyasr-lid").unwrap();
    if registry.status(lid_spec).installed {
        let lid = TinyLanguageId::load(&registry).expect("load tinylid");
        let detected = lid.detect(&pcm).expect("detect language");
        eprintln!("tinylid detected: {detected:?}");
        assert_eq!(detected.0, "id");
    }
}

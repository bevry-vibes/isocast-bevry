use std::fs;
use std::path::Path;

use isocast_speech::{ModelRegistry, WhisperAsr, resample, whisper_available};

#[allow(clippy::chunks_exact_to_as_chunks)]
fn read_wav_pcm16_mono(path: &Path) -> (u32, Vec<f32>) {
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
                    .chunks_exact(2)
                    .map(|s| i16::from_le_bytes(s.try_into().unwrap()) as i32)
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
fn transcribes_the_shared_mic_sample_when_a_model_is_configured() {
    if !whisper_available() {
        eprintln!("skip: whisper.cpp is not linked");
        return;
    }
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("whisper-small").unwrap();
    let model = registry.path(spec);
    if !model.is_file() {
        eprintln!("skip: whisper-small is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_pcm16_mono(&sample);
    let pcm = resample(&mono, rate, 16_000);
    let asr = WhisperAsr::new(model, 4, false);
    let transcript = asr.transcribe(&pcm, "id", false).expect("transcribe");
    let text = transcript.text();
    eprintln!("transcript: {text} ({:.0} ms)", transcript.elapsed_ms);
    assert!(!text.trim().is_empty(), "expected speech text");
}

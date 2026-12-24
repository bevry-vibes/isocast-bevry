use std::env;
use std::fs;
use std::path::Path;

use isocast_speech::{EcapaEmbedder, ModelRegistry, OnlineDiarizer, resample};

#[allow(clippy::chunks_exact_to_as_chunks)]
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
fn ecapa_embeds_shared_mic_speech_when_configured() {
    if env::var("ISOCAST_ONNXRUNTIME_LIB").is_err() {
        eprintln!("skip: ISOCAST_ONNXRUNTIME_LIB is not set");
        return;
    }
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("ecapa-voxceleb").unwrap();
    if !registry.path(spec).is_file() {
        eprintln!("skip: ecapa-voxceleb model is not cached");
        return;
    }
    let sample =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/shared-mic-conversation.wav");
    let (rate, mono) = read_wav_mono(&sample);
    let pcm = resample(&mono, rate, 16_000);
    let mut embedder = EcapaEmbedder::load(&registry).expect("load ecapa");
    let first = embedder
        .embed_audio(&pcm[16_000..48_000])
        .expect("embed first");
    let again = embedder
        .embed_audio(&pcm[16_000..48_000])
        .expect("embed again");
    assert_eq!(first.len(), 192);
    let norm = first.iter().map(|v| v * v).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-3, "norm {norm}");
    let similarity = OnlineDiarizer::cosine(&first, &again);
    eprintln!("ecapa self similarity: {similarity:.6}");
    assert!(similarity > 0.999);
    let later = embedder
        .embed_audio(&pcm[64_000..96_000])
        .expect("embed later");
    let cross = OnlineDiarizer::cosine(&first, &later);
    eprintln!("ecapa cross similarity: {cross:.6}");
}

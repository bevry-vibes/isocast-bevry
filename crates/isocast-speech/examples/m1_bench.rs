//! Warm/cold timings for the native speech models on one file.
//!
//! Usage (cached models, from the repo root):
//!   cargo run --release --target aarch64-apple-darwin -p isocast-speech \
//!     --example m1_bench -- samples/shared-mic-conversation.wav
//!
//! `BENCH_THREADS` and `BENCH_GPU=0|1` override the Whisper defaults
//! (6 threads, GPU on macOS).

use std::path::PathBuf;
use std::time::Instant;

use isocast_speech::{
    ArboTts, ArboVoice, Direction, EcapaEmbedder, ModelRegistry, OpusMt, WhisperAsr,
    ensure_whisper, read_wav_mono, resample,
};

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn main() -> anyhow::Result<()> {
    let wav = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("samples/shared-mic-conversation.wav"));
    let registry = ModelRegistry::default();
    let (rate, mono) = read_wav_mono(&wav)?;
    let pcm16 = resample(&mono, rate, 16_000);
    let clip16: Vec<f32> = pcm16.into_iter().take(16_000 * 2).collect();

    let started = Instant::now();
    let whisper_path = ensure_whisper("id", false, &registry, &mut |_, _| {})?;
    let threads = std::env::var("BENCH_THREADS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(6usize);
    let gpu = std::env::var("BENCH_GPU")
        .map(|value| value == "1")
        .unwrap_or(cfg!(target_os = "macos"));
    let asr = WhisperAsr::new(whisper_path, threads, gpu);
    let load = ms(started);
    let started = Instant::now();
    let transcript = asr.transcribe(&clip16, "id", false)?;
    let first = ms(started);
    let started = Instant::now();
    let transcript2 = asr.transcribe(&clip16, "id", false)?;
    let warm = ms(started);
    println!(
        "whisper load {load:.1} ms, first {first:.1} ms, warm {warm:.1} ms, text={:?}",
        transcript2.text()
    );
    let _ = transcript;

    let started = Instant::now();
    let opus = OpusMt::load(Direction::EnId, &registry)?;
    let load = ms(started);
    let text = "Hello everyone, welcome to the show. Thank you for joining us today.";
    let started = Instant::now();
    let translated = opus.translate(text)?;
    let first = ms(started);
    let started = Instant::now();
    let translated2 = opus.translate(text)?;
    let warm = ms(started);
    println!(
        "opus-mt-en-id load {load:.1} ms, first {first:.1} ms, warm {warm:.1} ms, text={:?}",
        translated2
    );
    let _ = translated;

    let started = Instant::now();
    let mut tts = ArboTts::load(ArboVoice::Nina, &registry)?;
    let load = ms(started);
    let text = "Halo semua, selamat datang ke show ini.";
    let started = Instant::now();
    let audio = tts.synthesize(text, 1.0)?;
    let first = ms(started);
    let started = Instant::now();
    let audio2 = tts.synthesize(text, 1.0)?;
    let warm = ms(started);
    println!(
        "arbo-nina load {load:.1} ms, first {first:.1} ms, warm {warm:.1} ms, samples={} ({:.2}s)",
        audio2.samples.len(),
        audio2.samples.len() as f64 / 48_000.0
    );
    let _ = audio;

    let started = Instant::now();
    let mut ecapa = EcapaEmbedder::load(&registry)?;
    let load = ms(started);
    let started = Instant::now();
    let e1 = ecapa.embed_audio(&clip16)?;
    let first = ms(started);
    let started = Instant::now();
    let e2 = ecapa.embed_audio(&clip16)?;
    let warm = ms(started);
    println!(
        "ecapa load {load:.1} ms, first {first:.1} ms, warm {warm:.1} ms, dim={} norm={:.3}",
        e2.len(),
        e2.iter().map(|v| v * v).sum::<f32>().sqrt()
    );
    let _ = (e1, transcript2);

    let started = Instant::now();
    let _resampled = resample(&mono, rate, 16_000);
    println!(
        "resample {} Hz -> 16 kHz: {:.1} ms ({} samples)",
        rate,
        ms(started),
        mono.len()
    );
    Ok(())
}

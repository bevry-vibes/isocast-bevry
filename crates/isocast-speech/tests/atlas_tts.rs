use isocast_speech::ModelRegistry;
use isocast_speech::atlas_tts;

#[test]
fn synthesizes_english_with_atlas_tts_when_configured() {
    let registry = ModelRegistry::default();
    if !atlas_tts::model_ready(&registry) {
        eprintln!("skip: atlas-tts model is not cached");
        return;
    }
    if !atlas_tts::available() {
        eprintln!("skip: atlas-tts helper is not installed");
        return;
    }
    let audio = atlas_tts::synthesize("Hello world.", &registry).expect("atlas-tts synthesis");
    eprintln!(
        "atlas-tts {} samples ({:.2}s) in {:.0} ms",
        audio.samples.len(),
        audio.samples.len() as f32 / 48_000.0,
        audio.elapsed_ms
    );
    assert!(audio.samples.len() > 24_000);
    assert!(audio.samples.iter().all(|sample| sample.is_finite()));
}

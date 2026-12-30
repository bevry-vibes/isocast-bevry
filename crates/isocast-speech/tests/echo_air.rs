use isocast_speech::ModelRegistry;
use isocast_speech::echo_air_tts;

#[test]
fn synthesizes_english_with_echo_air_when_configured() {
    let registry = ModelRegistry::default();
    let spec = ModelRegistry::spec("echo-air").unwrap();
    if !registry.status(spec).installed {
        eprintln!("skip: Echo-Air model is not cached");
        return;
    }
    if !echo_air_tts::available() {
        eprintln!("skip: ptts helper is not installed");
        return;
    }
    let audio = echo_air_tts::synthesize("Hello world.", &registry).expect("echo-air synthesis");
    eprintln!(
        "echo-air {} samples ({:.2}s) in {:.0} ms",
        audio.samples.len(),
        audio.samples.len() as f32 / 48_000.0,
        audio.elapsed_ms
    );
    assert!(audio.samples.len() > 24_000);
    assert!(audio.samples.iter().all(|sample| sample.is_finite()));
}

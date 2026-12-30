use isocast_speech::ModelRegistry;
use isocast_speech::zonos3::{self, Zonos3};

#[test]
fn synthesizes_with_zonos3_server_when_configured() {
    if !zonos3::available() {
        eprintln!("skip: zonos3-server helper is not installed");
        return;
    }
    let registry = ModelRegistry::default();
    if !zonos3::model_ready(&registry) {
        eprintln!("skip: ZONOS3-Mini model is not cached");
        return;
    }
    let server = Zonos3::start(&registry).expect("start zonos3-server");
    let audio = server
        .synthesize("Hello, welcome to the show.")
        .expect("synthesize");
    eprintln!(
        "zonos3 {} samples ({:.2}s) in {:.0} ms",
        audio.samples.len(),
        audio.samples.len() as f32 / 48_000.0,
        audio.elapsed_ms
    );
    assert!(audio.samples.len() > 24_000);
    assert!(audio.samples.iter().all(|sample| sample.is_finite()));
}

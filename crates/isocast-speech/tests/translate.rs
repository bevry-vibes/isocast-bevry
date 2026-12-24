use std::env;

use isocast_speech::{Direction, ModelRegistry, OpusMt};

#[test]
fn translates_english_to_indonesian_when_configured() {
    if env::var("ISOCAST_ONNXRUNTIME_LIB").is_err() {
        eprintln!("skip: ISOCAST_ONNXRUNTIME_LIB is not set");
        return;
    }
    if ModelRegistry::default()
        .path(ModelRegistry::spec("opus-mt-en-id-decoder").unwrap())
        .is_file()
        == false
    {
        eprintln!("skip: OPUS-MT files are not cached");
        return;
    }
    let registry = ModelRegistry::default();
    let model = OpusMt::load(Direction::EnId, &registry).expect("load opus-mt");
    for input in [
        "Hello everyone, welcome to the show. Thank you for joining us today.",
        "Thank you for joining us today.",
        "hello everyone, welcome to the show. thank you for joining us today.",
    ] {
        let out = model.translate(input).expect("translate");
        eprintln!("translation of {input:?}: {out}");
    }
    let out = model
        .translate("Hello everyone, welcome to the show. Thank you for joining us today.")
        .expect("translate");
    let lower = out.to_lowercase();
    assert!(
        lower.contains("selamat") || lower.contains("datang") || lower.contains("terima kasih"),
        "expected Indonesian translation, got {out}"
    );
}

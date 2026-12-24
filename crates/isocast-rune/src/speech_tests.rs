//! Rune interaction tests for speech sources, subtitle textboxes, audio
//! and video filters, audio spectrum sources and fork-only audio controls.

use isocast_protocol::change::merge_patch;
use serde_json::{Value, json};

use crate::desk::Desk;

fn serve(desk: &mut Desk) {
    while let Some(at) = desk.calls.iter().position(|(_, name, _)| name == "apply") {
        let (id, _, params) = desk.calls.remove(at);
        desk.setup = match params.get("patch") {
            Some(patch) => merge_patch(&desk.setup, patch),
            None => params["setup"].clone(),
        };
        desk.revision += 1;
        let applied = json!({"revision": desk.revision, "changes": [], "notes": []});
        desk.answer(id, applied);
    }
    desk.settle();
}

fn take_apply(desk: &mut Desk) -> (u64, Value) {
    let at = desk
        .calls
        .iter()
        .position(|(_, name, _)| name == "apply")
        .unwrap_or_else(|| panic!("no apply call; calls: {:?}", desk.calls));
    let (id, _, params) = desk.calls.remove(at);
    (id, params)
}

fn answer(desk: &mut Desk, id: u64) {
    desk.revision += 1;
    let applied = json!({"revision": desk.revision, "changes": [], "notes": []});
    desk.answer(id, applied);
    desk.settle();
}

fn has_key(desk: &Desk, key: &str) -> bool {
    desk.rt
        .elements()
        .into_iter()
        .any(|e| e.key.as_deref() == Some(key))
}

/// Add an Audio Subtitles & Dubbing source referencing the desk's mic.
fn with_speech(desk: &mut Desk, target: &str, embed: bool, diarize: bool) -> Value {
    let mut speech = json!({
        "id": "speech",
        "name": "Speech",
        "kind": "speech",
        "source": "mic",
        "source_language": "en",
        "diarize": diarize,
        "speaker_count": if diarize { 2 } else { 0 },
        "diarizer_threshold": 0.45,
        "subtitles": {
            "target_language": target,
            "embed_container": embed,
            "embed_file": embed
        }
    });
    if diarize {
        speech["dubbing"] = json!({
            "target_language": "id",
            "voice": "nina",
            "separate_track": true,
            "replace_original": false
        });
    }
    desk.setup["sources"]
        .as_array_mut()
        .unwrap()
        .push(speech.clone());
    desk.changed("speech");
    desk.wait(1.);
    speech
}

#[test]
fn speaker_stage_sample_setups_validate() {
    for (name, text) in [
        (
            "floating.toml",
            include_str!("../../../examples/speaker-stage/floating.toml"),
        ),
        (
            "multi.toml",
            include_str!("../../../examples/speaker-stage/multi.toml"),
        ),
        (
            "shared-mic.toml",
            include_str!("../../../examples/speaker-stage/shared-mic.toml"),
        ),
        (
            "dub.toml",
            include_str!("../../../examples/speaker-stage/dub.toml"),
        ),
        (
            "samples.toml",
            include_str!("../../../examples/speaker-stage/samples.toml"),
        ),
    ] {
        let setup = isocast_protocol::Setup::from_toml(text)
            .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        let issues = setup.validate();
        assert!(issues.is_empty(), "{name}: {issues:?}");
    }
}

#[test]
fn add_source_lists_speech_pipelines_and_creates_a_subtitle_textbox() {
    let mut desk = Desk::new();
    with_speech(&mut desk, "none", false, false);
    desk.click("sources:add");
    desk.shows("Subtitles");
    desk.click("source:add:subtitles");
    desk.shows("Audio Subtitles & Dubbing source");
    desk.shows("Speech · en → none");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let patch = &params["patch"];
    let source = &patch["sources"][0];
    assert_eq!(source["kind"], "subtitles");
    assert_eq!(source["source"], "speech");
    assert_eq!(source["language"], "en");
    // No audio filter is attached to the new subtitles source.
    assert!(source.get("audio_filters").is_none());
    assert!(source.get("filter").is_none());
    let item = &patch["scenes"][0]["items"][0];
    assert_eq!(item["source"], source["id"]);
    assert_eq!(item["fit"], "none");
    desk.setup = merge_patch(&desk.setup, patch);
    answer(&mut desk, id);
    // Creating a subtitle textbox opens its Properties with the pipeline picker.
    desk.shows("Subtitle pipeline source");
    desk.shows("Language");
    desk.shows("Outline");
    desk.hides("Subtitle pipeline filter");
}

#[test]
fn add_source_creates_audio_subtitles_and_dubbing_source() {
    let mut desk = Desk::new();
    desk.click("sources:add");
    desk.shows("Audio Subtitles & Dubbing");
    desk.click("source:add:speech");
    desk.shows("Audio source");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let source = &params["patch"]["sources"][0];
    assert_eq!(source["kind"], "speech");
    assert_eq!(source["source"], "mic");
    assert!(source["subtitles"].is_object());
    assert!(source["dubbing"].is_object());
    let added = source["id"].as_str().unwrap();
    assert!(
        params["patch"]["recording"]["program"]["audio"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == added),
        "new speech audio is added to the program mix"
    );
    answer(&mut desk, id);
    assert!(has_key(&desk, &format!("mixer:M:{added}")));
}

#[test]
fn speech_properties_show_subtitles_dubbing_and_disable_translator_for_none() {
    let mut desk = Desk::sized((1280., 2400.));
    with_speech(&mut desk, "none", true, true);
    desk.rt.update(|s, _| crate::properties::open(s, "speech"));
    desk.settle();
    desk.shows("Subtitles");
    desk.shows("Dubbing");
    desk.shows("Embed container");
    desk.shows("Embed file");
    desk.shows("None / Do not translate");
    desk.shows("TTS engine");
    desk.shows("Voice");
    desk.shows("Separate track");
    desk.shows("Replace original");
    let translator = "properties/source/translator_backend";
    let disabled = desk
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(translator))
        .is_some_and(|e| e.disabled);
    assert!(
        disabled,
        "translator backend is disabled when subtitles target is none"
    );
    let mut translated = Desk::new();
    with_speech(&mut translated, "id", true, true);
    translated
        .rt
        .update(|s, _| crate::properties::open(s, "speech"));
    translated.settle();
    let disabled = translated
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(translator))
        .map(|e| e.disabled);
    assert_eq!(
        disabled,
        Some(false),
        "translator is enabled for an Indonesian target"
    );
}

#[test]
fn audio_filters_do_not_offer_subtitles_or_dubbing() {
    let mut desk = Desk::new();
    desk.rt.update(|s, _| crate::properties::open(s, "mic"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.click("properties/source/add-audio_filters");
    desk.shows("Gain");
    desk.hides("Dubbing");
    desk.hides("Subtitles");
    desk.rt.update(|s, _| s.close_dialog());
    desk.settle();
}

#[test]
fn video_filter_menu_uses_streamlined_fork_names() {
    let mut desk = Desk::new();
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.click("properties/source/add-filters");
    desk.shows("Background Removal");
    desk.shows("Face Crop");
    desk.shows("Face Avatar Fallback");
    desk.shows("Circle & Spectrum");
    desk.hides("Spectrum (legacy)");
}

#[test]
fn diarization_fields_and_speaker_picker_are_shown_in_rune() {
    let mut desk = Desk::sized((1280., 1400.));
    with_speech(&mut desk, "id", true, true);
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "captions",
        "kind": "subtitles",
        "source": "speech",
        "language": "id",
        "speaker": 2
    }));
    desk.changed("captions");
    desk.wait(1.);

    desk.rt.update(|s, _| crate::properties::open(s, "speech"));
    desk.settle();
    desk.shows("Diarize");
    desk.shows("Speaker count");
    desk.shows("Diarizer threshold");

    desk.rt
        .update(|s, _| crate::properties::open(s, "captions"));
    desk.settle();
    desk.shows("Speaker");
    desk.shows("Speaker 2");
}

#[test]
fn subtitles_source_properties_select_pipeline_language_and_style() {
    let mut desk = Desk::new();
    with_speech(&mut desk, "id", true, false);
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "captions",
        "kind": "subtitles",
        "source": "speech",
        "language": "id"
    }));
    desk.changed("captions");
    desk.wait(1.);
    desk.rt
        .update(|s, _| crate::properties::open(s, "captions"));
    desk.settle();
    desk.shows("Subtitle pipeline source");
    desk.hides("Subtitle pipeline filter");
    desk.shows("Font");
    desk.shows("Outline");
    desk.shows("Language");
}

#[test]
fn active_speaker_focus_fields_are_shown_in_rune() {
    let mut desk = Desk::sized((1280., 1400.));
    with_speech(&mut desk, "id", false, true);
    desk.setup["sources"][0]["filters"] = json!([{
        "id": "dim",
        "kind": "color_correction",
        "brightness": -0.18,
        "focus_speaker": 1,
        "focus_source": "speech"
    }]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Color correction");
    desk.shows("Focus speaker");
    desk.shows("Focus source");
}

#[test]
fn follow_scene_is_in_advanced_audio_properties() {
    let mut desk = Desk::new();
    desk.rt.update(|s, _| s.open_dialog("mixer", ""));
    desk.settle();
    desk.shows("Follow scene");
    desk.click("mixer:follow:mic");
    let (id, params) = take_apply(&mut desk);
    assert_eq!(
        params["patch"],
        json!({"sources": [{"id": "mic", "audio": {"follow_scene": true}}]})
    );
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
    serve(&mut desk);
}

#[test]
fn follow_scene_audio_is_listed_in_mixer_only_while_the_scene_shows_it() {
    let mut desk = Desk::new();
    desk.setup["sources"][3]["audio"] = json!({"follow_scene": true});
    desk.status["scene"] = json!("main");
    desk.changed("follow");
    desk.wait(1.);
    assert!(
        !has_key(&desk, "mixer:M:mic"),
        "follow-scene mic is not shown in a scene that does not use it"
    );
    desk.setup["scenes"][0]["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "mic-item", "source": "mic"}));
    desk.changed("follow-use");
    desk.wait(1.);
    assert!(
        has_key(&desk, "mixer:M:mic"),
        "follow-scene mic appears while the scene shows it"
    );
    desk.status["scene"] = json!("intro");
    desk.rt
        .update(|s, _| s.session.scene = Some("intro".into()));
    desk.changed("follow-intro");
    desk.wait(1.);
    assert!(
        !has_key(&desk, "mixer:M:mic"),
        "follow-scene mic disappears on a scene that does not show it"
    );
}

#[test]
fn add_source_creates_audio_spectrum_with_audio_picker_and_layers() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.click("sources:add");
    desk.shows("Audio Spectrum");
    desk.click("source:add:audio_spectrum");
    desk.shows("Audio source");
    desk.shows("Program mix");
    desk.click("source:new:choice:1");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let source = &params["patch"]["sources"][0];
    assert_eq!(source["kind"], "audio_spectrum");
    assert_eq!(source["audio_source"], "mic");
    let added = source["id"].as_str().unwrap().to_owned();
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
    desk.changed("audio-spectrum");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, &added));
    desk.settle();
    eprintln!("SOURCES {:?}", desk.setup["sources"]);
    desk.shows("Audio source");
    desk.shows("Spectra");
    desk.shows("Style");
    desk.shows("Bars");
    desk.shows("Add spectrum layer");
    desk.click("properties/spectra/add");
    desk.shows("Spectrum 2");
}

#[test]
fn face_avatar_filter_exposes_its_avatar_path_and_detection_fields() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.setup["sources"][0]["filters"] = json!([
        {"id": "face-crop", "kind": "face_crop"},
        {"id": "face-avatar", "kind": "face_avatar", "path": "../../samples/avatar.jpeg"},
        {"id": "circle-spectrum", "kind": "circle_spectrum", "spectrum": false}
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Face Avatar Fallback");
    desk.shows("Circle & Spectrum");
    desk.click("properties/filters/face-avatar");
    desk.shows("Path");
    desk.shows("Threshold");
    desk.shows("Detect frame rate");
    desk.shows("Hold (ms)");
    desk.click("properties/filters/circle-spectrum");
    desk.shows("Radius");
    desk.shows("Spectrum");
    desk.hides("Bars");
}

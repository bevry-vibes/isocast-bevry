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
    assert_eq!(item["fit"], "stretch");
    assert_eq!(item["rect"]["x"], 0);
    assert_eq!(item["rect"]["width"], 1920);
    assert_eq!(item["rect"]["height"], 240);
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
    desk.shows("Subtitles Generation");
    desk.shows("Dub Generation");
    desk.shows("Embed inside the streaming container");
    desk.shows("Embed inside the recording container");
    desk.shows("Save as files alongside the recording");
    desk.shows("None / Do not translate");
    desk.shows("TTS engine");
    desk.shows("Voice");
    desk.shows("Retain Background Audio");
    desk.hides("Separate track");
    desk.hides("Replace original");
    let retain = desk
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("properties/source/dubbing.retain_background_audio"))
        .expect("Retain Background Audio toggle");
    assert!(
        retain.disabled,
        "Retain Background Audio is disabled until vocal removal is supported"
    );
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
    desk.shows("Background Processing");
    desk.shows("Face Crop");
    desk.hides("Background Removal");
    desk.hides("Face Avatar Fallback");
    desk.hides("Circle & Spectrum");
    desk.hides("Floating Face");
    desk.hides("Face Video");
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

#[test]
fn add_source_creates_floating_face_square_and_exposes_properties() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.click("sources:add");
    desk.shows("Face Video");
    desk.click("source:add:floating_face");
    desk.shows("Video source");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let source = &params["patch"]["sources"][0];
    assert_eq!(source["kind"], "floating_face");
    assert_eq!(source["source"], "camera");
    assert_eq!(source["fallback_avatar"], false);
    let item = &params["patch"]["scenes"][0]["items"][0];
    assert_eq!(item["source"], source["id"]);
    assert_eq!(item["fit"], "none");
    assert_eq!(item["rect"]["width"], item["rect"]["height"]);
    let added = source["id"].as_str().unwrap().to_owned();
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
    desk.changed("floating-face");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, &added));
    desk.settle();
    desk.shows("Video source");
    desk.shows("Avatar");
    desk.shows("Face detection");
    desk.shows("Face model");
    desk.shows("Circle crop");
    desk.shows("Border");
    desk.shows("Spectrum");
    desk.shows("Audio source");
}

#[test]
fn floating_face_filter_exposes_combined_controls_and_visibility() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.setup["sources"][0]["filters"] = json!([
        {
            "id": "floating-face",
            "kind": "floating_face",
            "avatar": "../../samples/avatar.jpeg",
            "face_detection": true,
            "face_model": "desert_ant",
            "face_lookup": true,
            "face_crop": true,
            "fallback_avatar": true,
            "circle_crop": true,
            "border": true,
            "border_width": 0.03,
            "spectrum": true,
            "audio_source": "program"
        }
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Face Video");
    desk.click("properties/filters/floating-face");
    desk.shows("Face Detection");
    desk.shows("Face Avatar");
    desk.shows("Radial Audio Spectrum");
    desk.shows("Face detection");
    desk.shows("Face model");
    desk.shows("Desert Ant Face");
    desk.shows("Face Lookup");
    desk.shows("Face crop");
    desk.shows("Fallback to Face Avatar");
    desk.shows("Avatar");
    desk.shows("Circle crop");
    desk.shows("Radius");
    desk.shows("Border");
    desk.shows("Border width");
    desk.shows("Border color");
    desk.shows("Spectrum");
    desk.shows("Audio source");
    desk.shows("Bars");
}

#[test]
fn floating_face_detection_off_shows_avatar_and_hides_detection_controls() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.setup["sources"][0]["filters"] = json!([
        {
            "id": "floating-face",
            "kind": "floating_face",
            "avatar": "../../samples/avatar.jpeg",
            "face_detection": false,
            "face_lookup": true,
            "face_crop": true,
            "fallback_avatar": true,
            "circle_crop": true,
            "border": true,
            "spectrum": true
        }
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.click("properties/filters/floating-face");
    desk.shows("Avatar");
    desk.shows("Face detection");
    desk.hides("Face model");
    desk.hides("Face Lookup");
    desk.hides("Face crop");
    desk.hides("Fallback to Face Avatar");
    desk.shows("Circle crop");
}

#[test]
fn add_subtitles_lists_pipelines_available_to_the_scene_and_names_live() {
    let mut desk = Desk::new();
    for (id, name, source) in [
        ("reading-speech", "Reading Subtitles & Dubbing", "mic"),
        ("second-speech", "Second Subtitles & Dubbing", "mic"),
        ("intro-speech", "Intro Speech", "intro-audio"),
    ] {
        desk.setup["sources"].as_array_mut().unwrap().push(json!({
            "id": id,
            "name": name,
            "kind": "speech",
            "source": source,
            "audio": {"follow_scene": true},
            "subtitles": {}
        }));
    }
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "intro-audio",
        "name": "Intro Audio",
        "kind": "tone",
        "audio": {"follow_scene": true}
    }));
    let intro = desk.setup["scenes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|scene| scene["id"] == "intro")
        .unwrap();
    intro["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "intro-audio-item", "source": "intro-audio"}));
    desk.changed("speech");
    desk.wait(1.);
    desk.click("sources:add");
    desk.click("source:add:subtitles");
    // Mic is an Audio Mixer source available to all scenes; the intro-only
    // source is not available to the main scene.
    desk.shows("Reading Subtitles & Dubbing · auto → id");
    desk.shows("Second Subtitles & Dubbing · auto → id");
    desk.hides("Intro Speech · auto → id");
    desk.click("source:new:choice:1");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let source = &params["patch"]["sources"][0];
    assert_eq!(source["kind"], "subtitles");
    assert_eq!(source["source"], "second-speech");
    assert_eq!(source["name"], "Second Subtitles");
    answer(&mut desk, id);
}

#[test]
fn background_processing_and_face_crop_expose_their_controls() {
    let mut desk = Desk::sized((1280., 1600.));
    desk.setup["sources"][0]["filters"] = json!([
        {
            "id": "background-processing",
            "kind": "background_processing",
            "mode": "blur",
            "blur": 0.08,
            "fps": 30,
            "temporal": 1.0,
            "feather": 0.06,
            "threshold": 0.6,
            "backend": "modnet"
        },
        {"id": "face-crop", "kind": "face_crop"}
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Background Processing");
    desk.shows("Face Crop");
    desk.click("properties/filters/background-processing");
    desk.shows("Background Blur");
    desk.shows("Blur");
    desk.shows("Matting");
    desk.click("properties/filters/face-crop");
    desk.shows("Face Crop");
    desk.shows("Zoom");
    desk.shows("Face size");
}

#[test]
fn face_crop_zoom_presets_configure_face_fraction_and_custom_keeps_prior_value() {
    let mut desk = Desk::sized((1280., 1600.));
    desk.setup["sources"][0]["filters"] = json!([
        {
            "id": "face-crop",
            "kind": "face_crop",
            "zoom": "eyes",
            "face_fraction": 0.6
        }
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.click("properties/filters/face-crop");
    desk.shows("Eyes");
    desk.hides("Face size");
    desk.click("properties/filters/face-crop/zoom");
    desk.shows("Neck");
    desk.shows("Shoulders");
    desk.shows("Bust");
    desk.shows("Hips");
    desk.shows("Knees");
    desk.shows("Toes");
    desk.shows("Custom");
    desk.rt.wheel(800., 960., -200.);
    for _ in 0..8 {
        desk.settle();
    }
    // Selecting Custom after Eyes keeps the Eyes fraction (2.5) as the
    // custom starting value instead of jumping to the old 0.6 value.
    desk.click("properties/filters/face-crop/zoom/7");
    desk.shows("Face size");
    desk.click("properties/apply");
    let (id, params) = take_apply(&mut desk);
    let filters = &params["patch"]["sources"][0]["filters"];
    assert_eq!(filters[0]["id"], "face-crop");
    assert_eq!(filters[0]["zoom"], "custom");
    assert!((filters[0]["face_fraction"].as_f64().unwrap() - 2.5).abs() < 1e-6);
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);

    // Selecting a preset writes both the preset and its face fraction.
    desk.click("properties/filters/face-crop/zoom");
    desk.click("properties/filters/face-crop/zoom/4");
    desk.shows("Hips");
    desk.hides("Face size");
    desk.click("properties/apply");
    let (id, params) = take_apply(&mut desk);
    let filters = &params["patch"]["sources"][0]["filters"];
    assert_eq!(filters[0]["zoom"], "hips");
    assert!((filters[0]["face_fraction"].as_f64().unwrap() - 0.28).abs() < 1e-6);
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
}

#[test]
fn floating_face_source_property_edits_preview_live_and_revert_on_cancel() {
    let mut desk = Desk::sized((1280., 2400.));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "face-video",
        "name": "Face Video",
        "kind": "floating_face",
        "source": "camera",
        "avatar": "../../samples/avatar.jpeg"
    }));
    desk.changed("face-video");
    desk.wait(1.);
    desk.rt
        .update(|s, _| crate::properties::open(s, "face-video"));
    desk.settle();
    desk.shows("Face Detection");
    desk.shows("Face Avatar");
    desk.shows("Circle");
    desk.shows("Radial Audio Spectrum");
    desk.click("properties/source/face_detection");
    let (id, params) = take_apply(&mut desk);
    assert_eq!(
        params["patch"],
        json!({"sources": [{"id": "face-video", "face_detection": false}]})
    );
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
    desk.click("properties/cancel");
    let (id, params) = take_apply(&mut desk);
    assert_eq!(
        params["patch"],
        json!({"sources": [{"id": "face-video", "face_detection": true}]})
    );
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
}

#[test]
fn advanced_audio_properties_lists_scenes_and_header_help() {
    let mut desk = Desk::sized((1280., 1600.));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "speech",
        "name": "Speech",
        "kind": "speech",
        "source": "mic",
        "subtitles": {}
    }));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "spare",
        "name": "Spare Tone",
        "kind": "tone"
    }));
    desk.setup["scenes"][0]["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "mic-item", "source": "mic"}));
    desk.status["scene"] = json!("main");
    desk.changed("scenes");
    desk.wait(1.);
    desk.rt.update(|s, _| s.open_dialog("mixer", ""));
    desk.settle();
    desk.shows("Scenes");
    desk.shows("Main");
    desk.shows("Not in any scene");
    let helps: Vec<String> = desk
        .rt
        .elements()
        .into_iter()
        .filter_map(|e| e.help)
        .collect();
    for needle in [
        "Name:",
        "Scenes:",
        "Volume:",
        "Mute:",
        "Mono:",
        "Balance:",
        "Sync Offset:",
        "Audio Monitoring:",
        "Tracks:",
        "Follow scene:",
    ] {
        assert!(
            helps.iter().any(|help| help.contains(needle)),
            "header tooltip missing for {needle}: {helps:?}"
        );
    }
}

#[test]
fn follow_scene_on_speech_tracks_the_underlying_source_scene() {
    let mut desk = Desk::new();
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "speech",
        "name": "Speech",
        "kind": "speech",
        "source": "mic",
        "audio": {"follow_scene": true},
        "subtitles": {}
    }));
    desk.status["scene"] = json!("main");
    desk.changed("speech-follow");
    desk.wait(1.);
    assert!(
        !has_key(&desk, "mixer:M:speech"),
        "follow-scene speech is hidden while no scene shows the source it listens to"
    );
    desk.setup["scenes"][0]["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "mic-item", "source": "mic"}));
    desk.changed("show-mic");
    desk.wait(1.);
    assert!(
        has_key(&desk, "mixer:M:speech"),
        "follow-scene speech appears while the scene shows its underlying source"
    );
    desk.rt.update(|s, _| s.open_dialog("mixer", ""));
    desk.settle();
    desk.click("mixer:follow:speech");
    let (id, params) = take_apply(&mut desk);
    assert_eq!(
        params["patch"],
        json!({"sources": [{"id": "speech", "audio": {"follow_scene": false}}]})
    );
    desk.setup = merge_patch(&desk.setup, &params["patch"]);
    answer(&mut desk, id);
    desk.changed("follow-off");
    serve(&mut desk);
    desk.click("mixer:close");
    desk.status["scene"] = json!("intro");
    desk.changed("intro");
    desk.wait(1.);
    assert!(
        has_key(&desk, "mixer:M:speech"),
        "follow-scene off shows speech in every scene"
    );
}

#[test]
fn speech_properties_offer_original_language_autodetect_generation_groups_and_model_summaries() {
    let mut desk = Desk::sized((1280., 2400.));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "speech",
        "name": "Speech",
        "kind": "speech",
        "source": "mic",
        "source_language": "auto",
        "subtitles": {
            "target_language": "id",
            "embed_stream_container": true,
            "embed_record_container": false,
            "embed_file": true
        },
        "dubbing": {
            "target_language": "id",
            "tts_engine": "arbo",
            "voice": "nina",
            "separate_track": true,
            "replace_original": false
        }
    }));
    desk.changed("speech");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "speech"));
    desk.settle();
    desk.shows("Original Language");
    desk.shows("Autodetect");
    desk.shows("Subtitles Generation");
    desk.shows("Dub Generation");
    desk.shows("Enabled");
    desk.shows("Embed inside the streaming container");
    desk.shows("Embed inside the recording container");
    desk.shows("Save as files alongside the recording");
    desk.hides("Embed container");
    desk.hides("Embed file");
    // Selected model summaries appear below their dropdowns.
    desk.shows("Maker: OpenAI Whisper");
    desk.shows("Maker: Helsinki-NLP OPUS-MT");
    desk.shows("Maker: ARBO-TEAM ArboTTS");
    desk.shows("Maker: ARBO-TEAM · License: Apache-2.0");
    // Opening the language dropdown offers Autodetect and supported languages.
    desk.click("properties/source/source_language");
    desk.shows("Autodetect");
    desk.shows("English");
    desk.shows("Indonesian");
    desk.click("properties/source/source_language");
    // The model option hover help carries the same maker/licence/runtime note.
    desk.click("properties/source/asr_engine");
    let helps: Vec<String> = desk
        .rt
        .elements()
        .into_iter()
        .filter_map(|e| e.help)
        .collect();
    assert!(
        helps.iter().any(|h| h.contains("Maker: Trelis")),
        "ASR option hover summary missing: {helps:?}"
    );
    assert!(
        helps.iter().any(|h| h.contains("Maker: OpenAI Whisper")),
        "selected ASR summary missing: {helps:?}"
    );
    desk.click("properties/source/asr_engine");
    // Generation groups can be disabled and enabled.
    desk.click("properties/source/subtitles");
    desk.hides("Embed inside the streaming container");
    desk.click("properties/source/subtitles");
    desk.shows("Embed inside the streaming container");
    desk.click("properties/source/dubbing");
    desk.hides("TTS engine");
    desk.click("properties/source/dubbing");
    desk.shows("TTS engine");
}

#[test]
fn subtitles_source_properties_put_source_speaker_language_first_and_use_max_font_size() {
    let mut desk = Desk::sized((1280., 2400.));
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
    desk.shows("Source");
    desk.shows("Style");
    desk.shows("Max font size");
    desk.hides("Line height");
    desk.hides("Wrap width");
    assert!(!has_key(&desk, "properties/source/line_height"));
    assert!(!has_key(&desk, "properties/source/wrap_width"));
    assert!(has_key(&desk, "properties/source/max_font_size"));
    let top = |key: &str| {
        desk.rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0[1]
    };
    assert!(top("properties/source/source") < top("properties/source/speaker"));
    assert!(top("properties/source/speaker") < top("properties/source/language"));
    assert!(top("properties/source/language") < top("properties/source/font"));
    assert!(top("properties/source/font") < top("properties/source/max_font_size"));
}

#[test]
fn filter_model_dropdowns_show_model_summaries() {
    let mut desk = Desk::sized((1280., 1600.));
    desk.setup["sources"][0]["filters"] = json!([
        {
            "id": "background-processing",
            "kind": "background_processing",
            "mode": "blur",
            "backend": "modnet"
        },
        {
            "id": "face-crop",
            "kind": "face_crop",
            "zoom": "custom"
        }
    ]);
    desk.changed("camera");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "camera"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.click("properties/filters/background-processing");
    desk.shows("Maker: MODNet");
    desk.shows("License: Apache-2.0");
    desk.click("properties/filters/background-processing/backend");
    let helps: Vec<String> = desk
        .rt
        .elements()
        .into_iter()
        .filter_map(|e| e.help)
        .collect();
    assert!(
        helps
            .iter()
            .any(|h| h.contains("Maker: PaddleSeg PP-HumanSeg")),
        "backend option summary missing: {helps:?}"
    );
}

#[test]
fn subtitles_dubbing_dock_shows_three_panes_autoscroll_delays_and_dub_transcript() {
    let mut desk = Desk::sized((1280., 900.));
    desk.rt.update(|s, _| {
        s.layout.dubbing = true;
        s.dubbing.original = vec![json!({
            "source": "speech",
            "language": "en",
            "time_ms": 5000,
            "delay_ms": 120,
            "text": "Original caption line",
            "state": "final"
        })];
        s.dubbing.translated = vec![json!({
            "source": "speech",
            "language": "id",
            "time_ms": 5000,
            "delay_ms": 1800,
            "text": "Baris terjemahan",
            "state": "partial"
        })];
        s.dubbing.dub = vec![json!({
            "source": "mic",
            "target_language": "id",
            "language": "id",
            "voice": "nina",
            "engine": "arbo",
            "time_ms": 5000,
            "delay_ms": 640,
            "text": "Baris sulih suara",
            "state": "final"
        })];
        s.dubbing.subtitle_stats = json!({
            "total": 2, "finals": 1, "partials": 1,
            "average_delay_ms": 960, "max_delay_ms": 1800,
            "original_lines": 1, "translated_lines": 1,
            "original_average_delay_ms": 120,
            "translated_average_delay_ms": 1800
        });
        s.dubbing.dubbing_stats = json!({
            "clips": 2, "audio_ms": 3400,
            "average_synthesis_ms": 420, "average_delay_ms": 640,
            "last_synthesis_ms": 380, "last_delay_ms": 640,
            "last_target_language": "id",
            "last_voice": "nina", "last_engine": "arbo"
        });
        assert!(s.dubbing.auto_scroll("original"));
        assert!(s.dubbing.auto_scroll("translated"));
        assert!(s.dubbing.auto_scroll("dub"));
    });
    desk.settle();
    for key in [
        "dubbing-dock",
        "dubbing-pane-original",
        "dubbing-pane-translated",
        "dubbing-pane-dub",
        "dubbing:original:0",
        "dubbing:translated:0",
        "dubbing:dub:0",
        "dubbing:original:0:delay",
        "dubbing:translated:0:delay",
        "dubbing:dub:0:delay",
        "dubbing:original:delay-summary",
        "dubbing:translated:delay-summary",
        "dubbing:dub:delay-summary",
        "dubbing:original:auto-scroll",
        "dubbing:translated:auto-scroll",
        "dubbing:dub:auto-scroll",
    ] {
        assert!(has_key(&desk, key), "dock missing {key}");
    }
    assert!(!has_key(&desk, "dubbing-pane-stats"));
    assert!(!has_key(&desk, "dubbing-stats-delay"));
    desk.shows("Original Language");
    desk.shows("Translated Language");
    desk.shows("Dubbing");
    desk.shows("Auto-scroll");
    desk.shows("Current");
    desk.shows("Average");
    desk.shows("Original caption line");
    desk.shows("Baris terjemahan");
    desk.shows("Baris sulih suara");
    desk.shows("0:05.0");
    desk.shows("120 ms");
    desk.shows("1.8s");
    desk.shows("640 ms");
    desk.shows("nina (arbo)");
    desk.hides("Statistics");
    desk.hides("2 · 3.4 s audio");
    desk.hides("Last dub");
    // Auto-scroll is a checkbox per pane, on by default, and toggles off/on.
    desk.click("dubbing:original:auto-scroll");
    desk.rt.update(|s, _| {
        assert!(!s.dubbing.auto_scroll("original"));
        assert!(s.dubbing.auto_scroll("translated"));
    });
    desk.click("dubbing:original:auto-scroll");
    desk.rt.update(|s, _| {
        assert!(s.dubbing.auto_scroll("original"));
    });
    // The dock sits on the right of the video stage, not below the docks.
    let dock = desk.rt.presented("dubbing-dock").unwrap().0;
    assert!(dock[2] > 200. && dock[0] + dock[2] <= 1281., "{dock:?}");
    // Hiding the panel removes it from the workspace.
    desk.rt.update(|s, _| s.layout.dubbing = false);
    desk.wait(1.);
    assert!(desk.rt.presented("dubbing-dock").is_none());
}

#[test]
fn audio_mixer_and_advanced_audio_properties_remove_sources_with_dependents() {
    let make = || {
        let mut desk = Desk::sized((1280., 900.));
        let sources = desk.setup["sources"].as_array_mut().unwrap();
        sources.insert(
            0,
            json!({"id": "spare", "name": "Spare Tone", "kind": "tone"}),
        );
        sources.insert(
            0,
            json!({
                "id": "spare-speech",
                "name": "Spare Speech",
                "kind": "speech",
                "source": "spare",
                "subtitles": {}
            }),
        );
        sources.insert(
            0,
            json!({
                "id": "spare-captions",
                "name": "Spare Captions",
                "kind": "subtitles",
                "source": "spare-speech",
                "language": "id"
            }),
        );
        if let Some(audio) = desk.setup["recording"]["program"]["audio"].as_array_mut() {
            audio.push(json!("spare"));
        } else {
            desk.setup["recording"]["program"]["audio"] = json!(["spare"]);
        }
        desk.changed("spare");
        desk.wait(1.);
        desk
    };
    let mut desk = make();
    let [x, y, w, h] = desk.rt.presented("mixer:row:spare").unwrap().0;
    desk.rt.secondary_down(x + w * 0.5, y + h * 0.5);
    desk.rt.secondary_up(x + w * 0.5, y + h * 0.5);
    desk.settle();
    desk.shows("Remove source…");
    desk.click("mixer:remove");
    desk.shows("Remove “Spare Tone”?");
    desk.click("confirm");
    serve(&mut desk);
    let sources = desk.setup["sources"].as_array().unwrap();
    assert!(sources.iter().all(|s| s["id"] != "spare"));
    assert!(sources.iter().all(|s| s["id"] != "spare-speech"));
    assert!(sources.iter().all(|s| s["id"] != "spare-captions"));
    assert!(
        desk.setup["recording"]["program"]["audio"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v != "spare")
    );
    let setup: isocast_protocol::Setup =
        serde_json::from_value(desk.setup.clone()).expect("cleaned setup");
    assert!(setup.validate().is_empty(), "{:?}", setup.validate());

    let mut desk = make();
    desk.rt.update(|s, _| s.open_dialog("mixer", ""));
    desk.settle();
    let [x, y, _w, h] = desk.rt.presented("mixer:audio-row:spare").unwrap().0;
    desk.rt.secondary_down(x + 30., y + h * 0.5);
    desk.rt.secondary_up(x + 30., y + h * 0.5);
    desk.settle();
    desk.shows("Remove “Spare Tone”?");
    desk.click("confirm");
    serve(&mut desk);
    assert!(
        desk.setup["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["id"] != "spare")
    );
}

#[test]
fn floating_face_audio_source_lists_only_sources_available_to_the_scene() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "intro-mic",
        "name": "Intro Mic",
        "kind": "microphone",
        "audio": {"follow_scene": true}
    }));
    let intro = desk.setup["scenes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|scene| scene["id"] == "intro")
        .unwrap();
    intro["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "intro-mic-item", "source": "intro-mic"}));
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "face-video",
        "name": "Face Video",
        "kind": "floating_face",
        "source": "camera",
        "fallback_avatar": false
    }));
    desk.changed("face-scope");
    desk.wait(1.);
    desk.rt
        .update(|s, _| crate::properties::open(s, "face-video"));
    desk.settle();
    desk.rt.wheel(640., 800., -1200.);
    for _ in 0..8 {
        desk.settle();
    }
    desk.click("properties/source/audio_source");
    desk.shows("Program mix");
    desk.shows("Mic · Tone");
    desk.hides("Intro Mic · Microphone");
}

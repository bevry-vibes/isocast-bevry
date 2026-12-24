//! Rune interaction tests for subtitle pipelines, subtitle textboxes,
//! dubbing filters and fork-only audio controls.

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

fn with_subtitles(desk: &mut Desk, target: &str, embed: bool) {
    let mut filter = json!({
        "id": "subs",
        "kind": "subtitles",
        "source_language": "en",
        "target_language": target,
    });
    if embed {
        filter["embed_container"] = json!(true);
        filter["embed_file"] = json!(true);
    }
    desk.setup["sources"][3]["audio_filters"] = json!([filter]);
    desk.changed("subtitles");
    desk.wait(1.);
}

fn key_with_text(desk: &Desk, prefix: &str, text: &str) -> Option<String> {
    let matches: Vec<_> = desk
        .rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with(prefix)))
        .collect();
    matches
        .iter()
        .find(|e| e.text.as_deref().is_some_and(|t| t.contains(text)))
        .or_else(|| matches.iter().find(|e| format!("{:?}", e).contains(text)))
        .and_then(|e| e.key.clone())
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
    ] {
        let setup = isocast_protocol::Setup::from_toml(text)
            .unwrap_or_else(|err| panic!("{name}: {err:?}"));
        let issues = setup.validate();
        assert!(issues.is_empty(), "{name}: {issues:?}");
    }
}

#[test]
fn add_source_lists_pipelines_and_creates_a_subtitle_textbox() {
    let mut desk = Desk::new();
    with_subtitles(&mut desk, "none", false);
    desk.click("sources:add");
    desk.shows("Subtitles");
    desk.click("source:add:subtitles");
    desk.shows("Subtitles audio filter");
    desk.shows("Mic · subs · en → none");
    desk.click("source:new:add");
    let (id, params) = take_apply(&mut desk);
    let patch = &params["patch"];
    let source = &patch["sources"][0];
    assert_eq!(source["kind"], "subtitles");
    assert_eq!(source["source"], "mic");
    assert_eq!(source["filter"], "subs");
    assert_eq!(source["language"], "en");
    // No audio filter is attached to the new subtitles source.
    assert!(source.get("audio_filters").is_none());
    let item = &patch["scenes"][0]["items"][0];
    assert_eq!(item["source"], source["id"]);
    assert_eq!(item["fit"], "none");
    desk.setup = merge_patch(&desk.setup, patch);
    answer(&mut desk, id);
    // Creating a subtitle textbox opens its Properties with pipeline pickers.
    desk.shows("Subtitle pipeline source");
    desk.shows("Subtitle pipeline filter");
    desk.shows("Language");
    desk.shows("Outline");
}

#[test]
fn subtitles_filter_shows_embedding_fields_and_disables_translator_for_none() {
    let mut desk = Desk::new();
    with_subtitles(&mut desk, "none", true);
    desk.rt.update(|s, _| crate::properties::open(s, "mic"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Audio Filters");
    desk.shows("Subtitles");
    desk.shows("Embed container");
    desk.shows("Embed file");
    desk.shows("None / Do not translate");
    let translator = "properties/audio_filters/subs/translator_backend";
    let disabled = desk
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(translator))
        .is_some_and(|e| e.disabled);
    assert!(
        disabled,
        "translator backend is disabled when target is none"
    );
    let language = key_with_text(&desk, "properties/audio_filters/subs/", "Target language")
        .expect("target language field");
    desk.click(&language);
    let option =
        key_with_text(&desk, &format!("{language}/"), "Indonesian").expect("Indonesian option");
    desk.click(&option);
    let disabled = desk
        .rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(translator))
        .map(|e| e.disabled);
    assert_eq!(
        disabled,
        Some(false),
        "translator is enabled for Indonesian"
    );
}

#[test]
fn dubbing_filter_is_offered_and_edited_from_the_filters_tab() {
    let mut desk = Desk::new();
    desk.rt.update(|s, _| crate::properties::open(s, "mic"));
    desk.settle();
    desk.click("properties/tab/Filters");
    let add = "properties/source/add-audio_filters";
    desk.click(add);
    desk.shows("Dubbing");
    desk.shows("Subtitles");
    desk.rt.update(|s, _| s.close_dialog());
    desk.settle();
    desk.setup["sources"][3]["audio_filters"] = json!([{
        "id": "dub",
        "kind": "dubbing",
        "separate_track": true,
        "replace_original": false
    }]);
    desk.changed("dub");
    desk.wait(1.);
    desk.rt.update(|s, _| crate::properties::open(s, "mic"));
    desk.settle();
    desk.click("properties/tab/Filters");
    desk.shows("Dubbing");
    desk.shows("TTS engine");
    desk.shows("Voice");
    desk.shows("Separate track");
    desk.shows("Replace original");
    desk.shows("Target language");
}

#[test]
fn diarization_fields_and_speaker_picker_are_shown_in_rune() {
    let mut desk = Desk::sized((1280., 1400.));
    with_subtitles(&mut desk, "id", true);
    if let Some(filter) = desk.setup["sources"][3]["audio_filters"]
        .as_array_mut()
        .and_then(|filters| filters.first_mut())
    {
        filter["diarize"] = json!(true);
        filter["speaker_count"] = json!(2);
        filter["diarizer_threshold"] = json!(0.45);
    }
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "captions",
        "kind": "subtitles",
        "source": "mic",
        "filter": "subs",
        "language": "id",
        "speaker": 2
    }));
    desk.changed("captions");
    desk.wait(1.);

    desk.rt.update(|s, _| crate::properties::open(s, "mic"));
    desk.settle();
    desk.click("properties/tab/Filters");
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
fn subtitles_source_properties_select_pipeline_language_and_style() {
    let mut desk = Desk::new();
    with_subtitles(&mut desk, "id", true);
    desk.setup["sources"].as_array_mut().unwrap().push(json!({
        "id": "captions",
        "kind": "subtitles",
        "source": "mic",
        "filter": "subs",
        "language": "id"
    }));
    desk.changed("captions");
    desk.wait(1.);
    desk.rt
        .update(|s, _| crate::properties::open(s, "captions"));
    desk.settle();
    desk.shows("Subtitle pipeline source");
    desk.shows("Subtitle pipeline filter");
    desk.shows("Font");
    desk.shows("Outline");
    desk.shows("Language");
}

#[test]
fn active_speaker_focus_fields_are_shown_in_rune() {
    let mut desk = Desk::sized((1280., 1400.));
    desk.setup["sources"][0]["filters"] = json!([{
        "id": "dim",
        "kind": "color_correction",
        "brightness": -0.18,
        "focus_speaker": 1,
        "focus_source": "mic"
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

//! Rune controls over the same protocol schema as the other desktop client.
use isocast_protocol::{Codec, Color, SourceKind, hello::EngineOs};
use rune::{El, FileDialogOptions, Tx, col, el, row};
use serde_json::{Value, json};

use super::schema::{self, Field, FieldType};
use super::{
    Options, State, Tab, choice, choice_noted, devices, filters, form, input, line, section, vst3,
};
use crate::{App, engine, kit, model, model_info, zoom};

pub(super) fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub(super) fn set(obj: &mut Value, path: &str, value: Value) {
    if let Some((parent, child)) = path.split_once('.') {
        set(&mut obj[parent], child, value);
    } else if value.is_null() {
        if let Some(fields) = obj.as_object_mut() {
            fields.remove(path);
        }
    } else {
        obj[path] = value;
    }
}

/// A choice in one row can replace another row's value. Clear that row's
/// unfinished input too, so a hidden setting cannot block Apply.
pub(super) fn write(p: &mut State, path: &str, value: Value) {
    let scope = p.scope();
    let obj = if p.tab == Tab::Filters {
        let Some(f) = filters::selected_mut(p) else {
            return;
        };
        f
    } else {
        &mut p.source
    };
    let kind = obj["kind"].as_str().unwrap_or_default();
    let shape_changed = kind == "shape_mask" && path == "shape";
    let clear: &[&str] = match (kind, path, value.is_null()) {
        ("text", "file" | "text" | "data" | "countdown_seconds", false) => {
            &["text", "file", "data", "countdown_seconds"]
        }
        ("browser", "url" | "file", false) => &["url", "file"],
        ("source_mask", "mask_source" | "mask_scene", false) => &["mask_source", "mask_scene"],
        ("crop_pad", "area", false) => &["left", "top", "right", "bottom"],
        ("scaling", "aspect", false) => &["width", "height"],
        ("scaling", "width" | "height", false) => &["aspect"],
        (
            "color" | "camera" | "image" | "slideshow" | "text" | "scaling",
            "width" | "height",
            true,
        ) => &["width", "height"],
        _ => &[],
    };
    for name in clear.iter().copied().filter(|k| *k != path) {
        set(obj, name, Value::Null);
    }
    set(obj, path, value);
    p.inputs.remove(&format!("{scope}{path}"));
    if shape_changed {
        for field in ["points", "inner_radius", "sides", "radius"] {
            p.inputs.remove(&format!("{scope}{field}"));
        }
    }
    for name in clear.iter().copied().filter(|k| *k != path) {
        p.inputs.remove(&format!("{scope}{name}"));
        if name == "text" {
            p.paragraph = rune::TextEdit::default();
        }
    }
    p.error.clear();
}

// A source has at most one paragraph editor. Its model owns the selection
// and composition across view updates, including incoming preview frames.
pub(super) fn seed_paragraph(p: &mut State) {
    let key = match p.kind() {
        "text" => "text",
        "browser" => "css",
        _ => return,
    };
    let initial = p
        .source
        .get(key)
        .or_else(|| p.fields.iter().find(|f| f.name == key)?.default.as_ref())
        .and_then(Value::as_str)
        .unwrap_or_default();
    p.paragraph = rune::TextEdit::new(initial);
}

fn write_app(s: &mut crate::App, path: &str, value: Value) {
    write(&mut s.properties, path, value);
    super::preview_live(s);
}

fn paragraph(s: &App, key: String, label: &str, path: String) -> El {
    let field = rune::text_input(
        &s.properties.paragraph,
        rune::TextStyle::new(12., 300.).lh(16.),
    )
    .key(key)
    .label(label)
    .w_full()
    .min_w(0.)
    .min_h(76.)
    .padding(8.)
    .return_inserts_newline(true)
    .focusable(true)
    .focus_ring(2., 1., kit::accent())
    .cursor(rune::Cursor::Text)
    .color(kit::ink())
    .fill(kit::inset())
    .border(1., kit::control())
    .radius(6.)
    .focus_border(kit::accent())
    .on_edit(|s: &mut App| &mut s.properties.paragraph)
    .on_input_change(move |s: &mut App, _| {
        let value = json!(s.properties.paragraph.text);
        write_app(s, &path, value);
    });
    rune::auto_grow(field, 4, 8)
}

/// Width and height are one optional setting. When just one was entered,
/// take the other from the source's current format or the canvas.
pub(super) fn pair_size(s: &App, draft: &mut Value) {
    if !matches!(
        s.properties.kind(),
        "color" | "camera" | "image" | "slideshow" | "text" | "subtitles"
    ) {
        return;
    }
    let Some(setup) = s.session.setup.as_deref() else {
        return;
    };
    let running = s.session.running.get(&s.arg);
    match (draft["width"].is_null(), draft["height"].is_null()) {
        (true, false) => {
            draft["width"] = json!(
                running
                    .and_then(|r| r.width)
                    .filter(|w| *w > 0)
                    .unwrap_or(setup.canvas.width)
            )
        }
        (false, true) => {
            draft["height"] = json!(
                running
                    .and_then(|r| r.height)
                    .filter(|h| *h > 0)
                    .unwrap_or(setup.canvas.height)
            )
        }
        _ => {}
    }
}

pub(super) fn properties(s: &App) -> El {
    let p = &s.properties;
    let mut body = form().child(line(
        "Name",
        row().child(
            kit::field(
                "properties/name",
                p.source["name"].as_str().unwrap_or_default(),
                &s.arg,
                |s, name| {
                    let value = if name.trim().is_empty() {
                        Value::Null
                    } else {
                        json!(name)
                    };
                    set(&mut s.properties.source, "name", value);
                },
            )
            .label("Source name"),
        ),
    ));
    body = devices::append(s, body);
    body = append(s, body, &p.source, &p.fields);
    if p.kind() == "camera" {
        body = devices::camera_power(s, body);
    }
    let screen = s.session.setup.as_deref().and_then(|x| x.source(&s.arg));
    if screen.is_some_and(zoom::able) {
        body = mouse_zoom(s, body);
    }
    if p.video
        && let Some(setup) = s.session.setup.as_deref()
    {
        let encoder = &setup.recording.iso.encoder;
        let depth = &p.source["encoder"]["bit_depth"];
        if matches!(encoder.codec, Codec::H264 | Codec::Hevc) || !depth.is_null() {
            let screen = matches!(p.kind(), "display" | "window" | "application");
            let ten = encoder.codec == Codec::Hevc && (!screen || engine::os() == EngineOs::Macos);
            let mut options = vec![
                (
                    Value::Null,
                    format!("Follow Recording Settings · {}-bit", encoder.depth()),
                ),
                (json!(8), "8-bit".into()),
            ];
            if ten || depth == &json!(10) {
                options.push((json!(10), "10-bit".into()));
            }
            body = body.child(section("Recording")).child(line(
                "ISO color depth",
                choice(s, "depth", "ISO color depth", depth, options, |s, v| {
                    let value = if v.is_null() {
                        Value::Null
                    } else {
                        json!({ "bit_depth": v })
                    };
                    write_app(s, "encoder", value);
                }),
            ));
        }
    }
    body
}

fn mouse_zoom(s: &App, body: El) -> El {
    let now = zoom::settings(&s.properties.source);
    let toggle = |path: &'static str, label: &str, on: bool| {
        let key = format!("{}{path}", s.properties.scope());
        let toggle = kit::toggle(key, label, on, move |s| {
            write_app(s, path, json!(!on));
        });
        line("", toggle)
    };
    body.child(section("Zoom to Mouse"))
        .child(line(
            "Zoom",
            choice(
                s,
                "mouse_zoom.amount",
                "Zoom",
                &json!(now.amount),
                zoom::amounts(now.amount),
                |s, amount| write_app(s, "mouse_zoom.amount", amount),
            ),
        ))
        .child(toggle("mouse_zoom.follow", "Follow the mouse", now.follow))
        .child(toggle("mouse_zoom.clicks", "Show clicks", now.clicks))
}

/// A cue rather than a setting: the engine does it once and forgets it.
fn after_countdown(s: &App) -> El {
    let label = "When it ends, switch to";
    let now = crate::cues::after_countdown(s, &s.arg);
    let current = s.properties.cue.clone().unwrap_or_else(|| now.clone());
    let mut options: Options = vec![(Value::Null, "Nothing".into())];
    if let Some(setup) = s.session.setup.as_deref() {
        options.extend(
            setup
                .scenes
                .iter()
                .map(|sc| (json!(sc.id), model::scene_name(sc).to_owned())),
        );
    }
    let mut control = col().gap(4.).child(choice(
        s,
        "cue",
        label,
        &current,
        options,
        move |s, scene| {
            s.properties.cue = (scene != now).then_some(scene);
        },
    ));
    if !current.is_null() {
        control.push_child(kit::muted("Happens once."));
    }
    line(label, control)
}

fn visible(s: &App, obj: &Value, key: &str) -> bool {
    if key == "embed_stream_container" {
        return false;
    }
    if matches!(
        key,
        "id" | "enabled"
            | "name"
            | "filters"
            | "audio_filters"
            | "audio"
            | "encoder"
            | "mouse_zoom"
    ) {
        return false;
    }
    if s.properties.tab == Tab::Properties {
        if obj["kind"].as_str() == Some("speech")
            && matches!(key, "speaker_count" | "diarizer_threshold")
        {
            return obj["diarize"].as_bool().unwrap_or(false);
        }
        return !devices::handled(s, key);
    }
    match (obj["kind"].as_str().unwrap_or_default(), key) {
        ("shape_mask", "sides") => obj["shape"] == "polygon",
        ("shape_mask", "points" | "inner_radius") => obj["shape"] == "star",
        ("shape_mask", "radius") => matches!(
            obj["shape"].as_str(),
            None | Some("rectangle" | "polygon" | "star")
        ),
        ("crop_pad", "left" | "top" | "right" | "bottom") => obj["area"].is_null(),
        (
            "floating_face",
            "face_model" | "face_lookup" | "face_crop" | "fallback_avatar" | "threshold"
            | "detect_fps" | "hold_ms",
        ) => obj["face_detection"].as_bool().unwrap_or(true),
        ("floating_face", "fallback_hold_ms") => {
            obj["face_detection"].as_bool().unwrap_or(true)
                && obj["fallback_avatar"].as_bool().unwrap_or(true)
        }
        ("floating_face", "mode" | "face_fraction" | "smoothing" | "deadband") => {
            obj["face_detection"].as_bool().unwrap_or(true)
                && obj["face_crop"].as_bool().unwrap_or(true)
        }
        ("floating_face", "radius" | "border") => obj["circle_crop"].as_bool().unwrap_or(true),
        ("floating_face", "border_width" | "border_color") => {
            obj["circle_crop"].as_bool().unwrap_or(true) && obj["border"].as_bool().unwrap_or(false)
        }
        (
            "floating_face",
            "audio_source" | "bars" | "bar_length" | "bar_width" | "rotation" | "glow"
            | "color_low" | "color_high" | "opacity",
        ) => obj["spectrum"].as_bool() != Some(false),
        ("background_processing", "blur") => obj["mode"] == "blur",
        ("face_crop", "face_fraction") => obj["zoom"].as_str().is_none_or(|zoom| zoom == "custom"),
        // The rest has controls of its own, or is the plugin's alone to read.
        (vst3::KIND, key) => key == "sidechain_source" && vst3::takes_sidechain(s, obj),
        (_, "animations") => false,
        _ => true,
    }
}

struct FieldGroup {
    title: &'static str,
    fields: &'static [&'static str],
}

const FLOATING_FACE_GROUPS: &[FieldGroup] = &[
    FieldGroup {
        title: "Source",
        fields: &["source"],
    },
    FieldGroup {
        title: "Face Detection",
        fields: &[
            "face_detection",
            "face_model",
            "face_lookup",
            "face_crop",
            "fallback_avatar",
            "mode",
            "face_fraction",
            "threshold",
            "detect_fps",
            "smoothing",
            "deadband",
        ],
    },
    FieldGroup {
        title: "Face Avatar",
        fields: &["avatar", "fallback_hold_ms", "hold_ms"],
    },
    FieldGroup {
        title: "Circle",
        fields: &[
            "circle_crop",
            "radius",
            "border",
            "border_width",
            "border_color",
        ],
    },
    FieldGroup {
        title: "Radial Audio Spectrum",
        fields: &[
            "spectrum",
            "audio_source",
            "bars",
            "bar_length",
            "bar_width",
            "rotation",
            "glow",
            "color_low",
            "color_high",
            "opacity",
        ],
    },
];

const BACKGROUND_GROUPS: &[FieldGroup] = &[
    FieldGroup {
        title: "Effect",
        fields: &["mode", "blur", "backend"],
    },
    FieldGroup {
        title: "Matting",
        fields: &["fps", "temporal", "threshold", "feather"],
    },
];

const FACE_CROP_GROUPS: &[FieldGroup] = &[
    FieldGroup {
        title: "Zoom",
        fields: &["zoom", "face_fraction"],
    },
    FieldGroup {
        title: "Tracking",
        fields: &[
            "mode",
            "threshold",
            "detect_fps",
            "smoothing",
            "deadband",
            "hold_ms",
        ],
    },
];

const SUBTITLES_GROUPS: &[FieldGroup] = &[
    FieldGroup {
        title: "Source",
        fields: &["source", "speaker", "language"],
    },
    FieldGroup {
        title: "Style",
        fields: &[
            "font",
            "max_font_size",
            "weight",
            "italic",
            "color",
            "outline",
            "shadow",
            "background",
            "align",
            "padding",
            "width",
            "height",
        ],
    },
];

fn groups_for(kind: &str) -> &'static [FieldGroup] {
    match kind {
        "floating_face" => FLOATING_FACE_GROUPS,
        "background_processing" => BACKGROUND_GROUPS,
        "face_crop" => FACE_CROP_GROUPS,
        "subtitles" => SUBTITLES_GROUPS,
        _ => &[],
    }
}

pub(super) fn append(s: &App, mut body: El, value: &Value, fields: &[Field]) -> El {
    let kind = value["kind"].as_str().unwrap_or_default();
    if kind == "speech" && s.properties.tab == Tab::Properties {
        return speech_properties(s, body, value, fields);
    }
    let groups = groups_for(kind);
    if groups.is_empty() {
        for f in fields.iter().filter(|f| visible(s, value, &f.name)) {
            body = field(s, body, value, f, &f.name);
            if f.name == "countdown_seconds" && !value[&f.name].is_null() {
                body = body.child(after_countdown(s));
            }
        }
        return body;
    }
    let mut used = Vec::new();
    for group in groups {
        let shown: Vec<&Field> = group
            .fields
            .iter()
            .filter_map(|name| fields.iter().find(|f| f.name == *name))
            .filter(|f| visible(s, value, &f.name))
            .collect();
        if shown.is_empty() {
            continue;
        }
        body = body.child(section(group.title));
        for f in shown {
            used.push(f.name.as_str());
            body = field(s, body, value, f, &f.name);
        }
    }
    for f in fields
        .iter()
        .filter(|f| !used.contains(&f.name.as_str()) && visible(s, value, &f.name))
    {
        body = field(s, body, value, f, &f.name);
        if f.name == "countdown_seconds" && !value[&f.name].is_null() {
            body = body.child(after_countdown(s));
        }
    }
    body
}

fn speech_properties(s: &App, mut body: El, value: &Value, fields: &[Field]) -> El {
    let pick = |name: &str| fields.iter().find(|f| f.name == name);
    body = body.child(section("Source"));
    for name in [
        "source",
        "source_language",
        "vad",
        "asr_engine",
        "translator_backend",
        "diarize",
        "speaker_count",
        "diarizer_threshold",
    ] {
        if let Some(f) = pick(name).filter(|f| visible(s, value, &f.name)) {
            body = field(s, body, value, f, &f.name);
        }
    }
    for (name, title) in [
        ("subtitles", "Subtitles Generation"),
        ("dubbing", "Dub Generation"),
    ] {
        if let Some(f) = pick(name).filter(|f| visible(s, value, &f.name)) {
            body = speech_generation(s, body, value, f, name, title);
        }
    }
    let handled = [
        "source",
        "source_language",
        "vad",
        "asr_engine",
        "translator_backend",
        "diarize",
        "speaker_count",
        "diarizer_threshold",
        "subtitles",
        "dubbing",
    ];
    for f in fields
        .iter()
        .filter(|f| !handled.contains(&f.name.as_str()) && visible(s, value, &f.name))
    {
        body = field(s, body, value, f, &f.name);
    }
    body
}

fn speech_generation(s: &App, mut body: El, obj: &Value, f: &Field, path: &str, title: &str) -> El {
    let raw = &obj[path];
    let on = !raw.is_null();
    let key = format!("{}{path}", s.properties.scope());
    let dest = path.to_owned();
    let start = schema::start_value(f);
    let toggle = kit::toggle(key, "Enabled", on, move |s| {
        s.properties
            .discard_inputs(&format!("{}{}.", s.properties.scope(), dest));
        write_app(s, &dest, if on { Value::Null } else { start.clone() });
    });
    body = body.child(
        row()
            .w_full()
            .center_y()
            .gap(10.)
            .h(30.)
            .child(kit::title(title).shrink().truncate())
            .child(el().grow(1.).h(1.).fill(kit::line()))
            .child(toggle),
    );
    if on && let FieldType::Object(inner) = &f.ty {
        for child in inner {
            if path == "subtitles" && child.name == "embed_stream_container" {
                continue;
            }
            if path == "dubbing"
                && child.name == "speaker"
                && !s.properties.source["diarize"].as_bool().unwrap_or(false)
            {
                continue;
            }
            let name = format!("{path}.{}", child.name);
            body = field(s, body, raw, child, &name);
            if path == "dubbing" && child.name == "voice" {
                body = body.child(line("", retain_background_audio(s)));
            }
        }
    }
    body
}

/// A future feature, shown disabled so the dub options explain why original
/// background audio cannot be kept yet.
fn retain_background_audio(s: &App) -> El {
    let key = format!("{}dubbing.retain_background_audio", s.properties.scope());
    kit::toggle(key, "Retain Background Audio", false, |_| {})
        .disabled(true)
        .inert()
        .opacity(0.45)
        .help(
            "Future stretch goal: remove vocals from the original audio and mix the dub over the retained background audio at the right timestamp. Current dubbing models do not support this yet.",
        )
}

fn voice_choices(engine: &str) -> (Options, Vec<Option<String>>) {
    let values: &[&str] = match engine {
        "arbo" => &["nina", "omar"],
        "say" => &["Samantha", "Damayanti"],
        "echo_air" | "atlas" | "zonos3" => &["default"],
        _ => &[],
    };
    let mut options = Vec::new();
    let mut notes = Vec::new();
    for value in values {
        let label = match *value {
            "nina" => "Nina".to_owned(),
            "omar" => "Omar".to_owned(),
            other => other.to_string(),
        };
        options.push((json!(value), label));
        notes.push(model_info::summary("voice", value));
    }
    (options, notes)
}

fn field(s: &App, mut body: El, obj: &Value, f: &Field, path: &str) -> El {
    let raw = &obj[&f.name];
    let v = if raw.is_null() {
        f.default.as_ref().unwrap_or(raw)
    } else {
        raw
    };
    let key = format!("{}{path}", s.properties.scope());
    let dest = path.to_owned();
    // Nested object fields carry no kind of their own; keep the sheet's
    // source kind so labels and model pickers know they are speech fields.
    let kind = match obj["kind"].as_str() {
        Some(kind) if !kind.is_empty() => kind,
        _ => s.properties.kind(),
    };
    let label = if f.name == "burn_in" {
        "Burn into live program (late; off by default)".to_owned()
    } else if kind == "speech" {
        match path.rsplit('.').next().unwrap_or(path) {
            "source_language" => "Original Language".to_owned(),
            "vad" => "Speech Detection".to_owned(),
            "embed_stream_container" => "Embed inside the streaming container".to_owned(),
            "embed_record_container" => "Embed inside the recording container".to_owned(),
            "embed_file" => "Save as files alongside the recording".to_owned(),
            "subtitles" => "Subtitles Generation".to_owned(),
            "dubbing" => "Dub Generation".to_owned(),
            _ if f.unit.is_empty() => f.label.clone(),
            _ => format!("{} ({})", f.label, f.unit),
        }
    } else if f.unit.is_empty() {
        f.label.clone()
    } else {
        format!("{} ({})", f.label, f.unit)
    };
    if s.properties.tab == Tab::Properties && kind == "audio_spectrum" && path == "spectra" {
        return body.child(line("Spectra", spectrum_options(s, "spectra")));
    }
    let control = if s.properties.tab == Tab::Properties
        && kind == "audio_spectrum"
        && path == "audio_source"
    {
        let mut options: Options = vec![(json!("program"), "Program mix".into())];
        if let Some(setup) = s.session.setup.as_deref() {
            let scene = s.session.editing_scene();
            for src in setup.sources.iter().filter(|src| {
                src.kind.has_audio()
                    && src.id != s.arg
                    && crate::sources::audio_available_in_scene(setup, scene.as_deref(), src)
            }) {
                options.push((
                    json!(src.id),
                    format!(
                        "{} · {}",
                        model::source_name(src),
                        model::kind_info(src.kind.label()).label
                    ),
                ));
            }
        }
        choice(s, path, "Audio source", v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if s.properties.tab == Tab::Properties && kind == "speech" && path == "source" {
        let mut options: Options = Vec::new();
        if let Some(setup) = s.session.setup.as_deref() {
            for src in setup.sources.iter().filter(|src| {
                src.kind.has_audio()
                    && !matches!(src.kind, SourceKind::Speech(_))
                    && src.id != s.arg
            }) {
                options.push((
                    json!(src.id),
                    format!(
                        "{} · {}",
                        model::source_name(src),
                        model::kind_info(src.kind.label()).label
                    ),
                ));
            }
        }
        choice(s, path, "Audio source", v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if s.properties.tab == Tab::Properties && kind == "floating_face" && path == "source" {
        let mut options: Options = Vec::new();
        if let Some(setup) = s.session.setup.as_deref() {
            for src in setup
                .sources
                .iter()
                .filter(|src| src.kind.can_feed_floating_face() && src.id != s.arg)
            {
                options.push((
                    json!(src.id),
                    format!(
                        "{} · {}",
                        model::source_name(src),
                        model::kind_info(src.kind.label()).label
                    ),
                ));
            }
        }
        choice(s, path, "Video source", v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if kind == "floating_face" && path == "audio_source" {
        let mut options: Options = vec![(json!("program"), "Program mix".into())];
        if let Some(setup) = s.session.setup.as_deref() {
            let scene = s.session.editing_scene();
            for src in setup.sources.iter().filter(|src| {
                src.kind.has_audio()
                    && crate::sources::audio_available_in_scene(setup, scene.as_deref(), src)
            }) {
                options.push((
                    json!(src.id),
                    format!(
                        "{} · {}",
                        model::source_name(src),
                        model::kind_info(src.kind.label()).label
                    ),
                ));
            }
        }
        choice(s, path, "Audio source", v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if s.properties.tab == Tab::Properties && kind == "subtitles" && path == "source" {
        let setup = s.session.setup.as_deref();
        let mut options: Options = Vec::new();
        if let Some(setup) = setup {
            let scene = s.session.editing_scene();
            for src in &setup.sources {
                let SourceKind::Speech(speech) = &src.kind else {
                    continue;
                };
                if !crate::sources::speech_available_in_scene(setup, scene.as_deref(), src) {
                    continue;
                }
                let Some(settings) = speech.subtitles_settings() else {
                    continue;
                };
                let target = match settings.target_language {
                    isocast_protocol::SubtitlesTargetLanguage::None => "none",
                    isocast_protocol::SubtitlesTargetLanguage::English => "en",
                    isocast_protocol::SubtitlesTargetLanguage::Indonesian => "id",
                };
                options.push((
                    json!(src.id),
                    format!(
                        "{} · {} → {target}",
                        model::source_name(src),
                        settings.source_language.code()
                    ),
                ));
            }
        }
        choice(
            s,
            path,
            "Subtitle pipeline source",
            v,
            options,
            move |s, value| write_app(s, &dest, value),
        )
    } else if s.properties.tab == Tab::Properties && kind == "subtitles" && path == "speaker" {
        let mut max = 2u8;
        if let Some(setup) = s.session.setup.as_deref()
            && let Some(source) = obj["source"].as_str().and_then(|id| setup.source(id))
            && let SourceKind::Speech(speech) = &source.kind
            && speech.subtitles.is_some()
            && speech.speaker_count > 0
        {
            max = speech.speaker_count.clamp(1, 32);
        }
        let mut options: Options = vec![(Value::Null, "Any speaker".into())];
        for slot in 1..=max {
            options.push((json!(slot), format!("Speaker {slot}")));
        }
        choice(s, path, "Speaker", v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if s.properties.tab == Tab::Properties
        && kind == "speech"
        && path.ends_with(".voice")
        && obj["tts_engine"].as_str().is_some_and(|engine| {
            matches!(engine, "arbo" | "say" | "echo_air" | "atlas" | "zonos3")
        })
    {
        let engine = obj["tts_engine"].as_str().unwrap_or("arbo");
        let (mut options, mut notes) = voice_choices(engine);
        let current = text(v);
        if !options
            .iter()
            .any(|(value, _)| value.as_str() == Some(current.as_str()))
        {
            options.insert(0, (v.clone(), format!("{current} · custom")));
            notes.insert(
                0,
                Some(format!(
                    "{current} · custom voice name · availability and licence depend on the selected TTS engine; performance unmeasured."
                )),
            );
        }
        choice_noted(s, path, &label, v, options, notes, move |s, value| {
            write_app(s, &dest, value)
        })
    } else if kind == "face_crop" && path == "zoom" {
        let current = v.as_str().unwrap_or("custom").to_owned();
        let options: Options = vec![
            (json!("eyes"), "Eyes".into()),
            (json!("neck"), "Neck".into()),
            (json!("shoulders"), "Shoulders".into()),
            (json!("bust"), "Bust".into()),
            (json!("hips"), "Hips".into()),
            (json!("knees"), "Knees".into()),
            (json!("toes"), "Toes".into()),
            (json!("custom"), "Custom".into()),
        ];
        choice(
            s,
            path,
            &label,
            &json!(current),
            options,
            move |s, value| {
                let selected = value.as_str().unwrap_or("custom");
                if selected == "custom" {
                    let previous = s.properties.source["zoom"]
                        .as_str()
                        .unwrap_or(current.as_str());
                    if previous != "custom"
                        && let Ok(zoom) = serde_json::from_value::<isocast_protocol::FaceCropZoom>(
                            json!(previous),
                        )
                        && let Some(fraction) = zoom.fraction()
                    {
                        write(&mut s.properties, "face_fraction", json!(fraction));
                    }
                    write(&mut s.properties, "zoom", value);
                } else {
                    write(&mut s.properties, "zoom", value.clone());
                    if let Ok(zoom) =
                        serde_json::from_value::<isocast_protocol::FaceCropZoom>(value)
                        && let Some(fraction) = zoom.fraction()
                    {
                        write(&mut s.properties, "face_fraction", json!(fraction));
                    }
                }
                super::preview_live(s);
            },
        )
    } else if f.name == "transition" && kind == "slideshow" {
        let kinds = vec![(json!("cut"), "Cut".into()), (json!("fade"), "Fade".into())];
        let kind = v["kind"].as_str().unwrap_or("fade");
        let picker = choice(
            s,
            "transition-kind",
            "Transition",
            &json!(kind),
            kinds,
            |s, kind| {
                s.properties
                    .discard_inputs(&format!("{}transition.", s.properties.scope()));
                write_app(s, "transition", json!({"kind": kind}));
            },
        );
        body = body.child(line("Transition", picker));
        if kind == "fade" {
            let duration = v["duration_ms"].as_u64().unwrap_or(300);
            body = body.child(line(
                "Duration (ms)",
                row().child(input(
                    s,
                    "transition.duration_ms",
                    "Fade duration",
                    &duration.to_string(),
                    "300",
                    |s, raw| {
                        let duration = raw
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| "Enter a duration in milliseconds.")?;
                        write_app(
                            s,
                            "transition",
                            json!({"kind":"fade","duration_ms":duration}),
                        );
                        Ok(())
                    },
                )),
            ));
        }
        return body;
    } else if matches!(path, "sidechain_source" | "mask_source" | "mask_scene") {
        let mut options: Options = vec![(Value::Null, "None".into())];
        if let Some(setup) = s.session.setup.as_deref() {
            if path == "mask_scene" {
                options.extend(
                    setup
                        .scenes
                        .iter()
                        .map(|sc| (json!(sc.id), model::scene_name(sc).to_owned())),
                );
            } else {
                let audio = path == "sidechain_source";
                options.extend(
                    setup
                        .sources
                        .iter()
                        .filter(|src| {
                            src.id != s.arg
                                && if audio {
                                    src.kind.has_audio()
                                } else {
                                    src.kind.has_video()
                                }
                        })
                        .map(|src| (json!(src.id), model::source_name(src).to_owned())),
                );
            }
        }
        choice(s, path, &label, v, options, move |s, value| {
            write_app(s, &dest, value)
        })
    } else {
        match &f.ty {
            FieldType::Boolean => {
                let on = v.as_bool().unwrap_or(false);
                kit::toggle(key, &label, on, move |s| write_app(s, &dest, json!(!on)))
            }
            FieldType::Enum(options) => {
                let language = matches!(
                    f.name.as_str(),
                    "language" | "source_language" | "target_language"
                );
                let mut opts: Options = Vec::new();
                let mut notes: Vec<Option<String>> = Vec::new();
                for o in options {
                    let value = o.as_str().unwrap_or_default();
                    let label = match (f.name.as_str(), value) {
                        (_, _) if language && value == "auto" => "Autodetect".to_owned(),
                        (_, _) if language && value == "en" => "English".to_owned(),
                        (_, _) if language && value == "id" => "Indonesian".to_owned(),
                        (_, _) if language && value == "none" => {
                            "None / Do not translate".to_owned()
                        }
                        ("face_model", "builtin") => "Built-in YuNet".to_owned(),
                        ("face_model", "desert_ant") => "Desert Ant Face".to_owned(),
                        ("asr_engine", "tiny_asr") => "TinyASR".to_owned(),
                        ("asr_engine", "peel") => "Peel Listen 1".to_owned(),
                        ("asr_engine", "kirinki") => "Kirinki-110M".to_owned(),
                        ("asr_engine", "cohere") => "Cohere Transcribe 2.0 Nano".to_owned(),
                        ("asr_engine", "parakeet") => {
                            "Parakeet Ultra (25 European languages)".to_owned()
                        }
                        ("asr_engine", "parakeet_redux") => {
                            "Parakeet Redux (smaller, 25 European languages)".to_owned()
                        }
                        ("vad", "energy") => "Energy (fast, default)".to_owned(),
                        ("vad", "silero") => "Silero VAD v5 (noise-robust)".to_owned(),
                        ("asr_engine", "desert_ant") => "Desert Ant Voz".to_owned(),
                        ("tts_engine", "echo_air") => "Echo-Air (English)".to_owned(),
                        ("tts_engine", "atlas") => "atlas-tts (English CPU)".to_owned(),
                        ("tts_engine", "zonos3") => "ZONOS3-Mini (en/id)".to_owned(),
                        ("mode", "remove") if kind == "background_processing" => {
                            "Background Removal".to_owned()
                        }
                        ("mode", "blur") if kind == "background_processing" => {
                            "Background Blur".to_owned()
                        }
                        _ => schema::humanize(&text(o)),
                    };
                    opts.push((o.clone(), label));
                    notes.push(model_info::summary(f.name.as_str(), value));
                }
                if notes.iter().any(Option::is_some) {
                    choice_noted(s, path, &label, v, opts, notes, move |s, value| {
                        write_app(s, &dest, value)
                    })
                } else {
                    choice(s, path, &label, v, opts, move |s, value| {
                        write_app(s, &dest, value)
                    })
                }
            }
            FieldType::Object(inner) => {
                let on = !raw.is_null();
                let start = schema::start_value(f);
                let toggle = kit::toggle(key, &label, on, move |s| {
                    s.properties
                        .discard_inputs(&format!("{}{dest}.", s.properties.scope()));
                    write_app(s, &dest, if on { Value::Null } else { start.clone() });
                });
                body = body.child(line("", toggle).help(&f.description));
                if on {
                    for child in inner {
                        if path == "dubbing"
                            && child.name == "speaker"
                            && !s.properties.source["diarize"].as_bool().unwrap_or(false)
                        {
                            continue;
                        }
                        let name = format!("{path}.{}", child.name);
                        body = field(s, body, raw, child, &name);
                    }
                }
                return body;
            }
            FieldType::Strings if path == "files" => files(s, v, path),
            FieldType::String if matches!(path, "text" | "css") => paragraph(s, key, &label, dest),
            FieldType::String => {
                let optional = f.optional;
                let file = matches!(
                    f.name.as_str(),
                    "path" | "file" | "image" | "matte" | "avatar"
                );
                let hint = if file {
                    "File path"
                } else if optional {
                    "None"
                } else {
                    &label
                };
                let mut field = row().center_y().gap(6.).child(input(
                    s,
                    path,
                    &label,
                    &text(v),
                    hint,
                    move |s, text| {
                        let value = if optional && text.is_empty() {
                            Value::Null
                        } else {
                            json!(text)
                        };
                        write_app(s, &dest, value);
                        Ok(())
                    },
                ));
                if file && engine::is_local() {
                    field = field.child(browse(s, path, false));
                }
                field
            }
            FieldType::Color => {
                let optional = f.optional;
                color(s, path, &label, &text(v), optional, move |s, value| {
                    write_app(s, &dest, value)
                })
            }
            FieldType::Number { .. } | FieldType::Json | FieldType::Strings => {
                let optional = f.optional;
                let number = match &f.ty {
                    FieldType::Number { integer, .. } => Some(*integer),
                    _ => None,
                };
                let hint = if number.is_none() {
                    "JSON"
                } else if optional {
                    "Auto"
                } else {
                    "0"
                };
                let name = label.clone();
                row().child(input(s, path, &label, &text(v), hint, move |s, raw| {
                    let raw = raw.trim();
                    let value = if raw.is_empty() && optional {
                        Value::Null
                    } else {
                        match number {
                            Some(true) => raw.parse::<i64>().ok().map(|v| json!(v)),
                            Some(false) => raw
                                .parse::<f64>()
                                .ok()
                                .filter(|v| v.is_finite())
                                .map(|v| json!(v)),
                            None => serde_json::from_str::<Value>(raw).ok(),
                        }
                        .ok_or_else(|| {
                            format!(
                                "{name}: enter {}.",
                                match number {
                                    Some(true) => "a whole number",
                                    Some(false) => "a number",
                                    None => "valid JSON",
                                }
                            )
                        })?
                    };
                    write_app(s, &dest, value);
                    Ok(())
                }))
            }
        }
    };
    let disabled_translator = (kind == "subtitles"
        && f.name == "translator_backend"
        && obj["target_language"].as_str() == Some("none"))
        || (kind == "speech"
            && path == "translator_backend"
            && obj["subtitles"]["target_language"].as_str() == Some("none"));
    let control = if disabled_translator {
        control.disabled(true).opacity(0.45).inert()
    } else {
        control
    };
    let description = if disabled_translator {
        format!(
            "{} Not used while the target language is None / Do not translate.",
            f.description
        )
    } else {
        f.description.clone()
    };
    let caption = if matches!(f.ty, FieldType::Boolean) {
        ""
    } else {
        &label
    };
    body.child(line(caption, control).help(&description))
}

pub(super) fn color(
    s: &App,
    key: &str,
    label: &str,
    value: &str,
    optional: bool,
    update: impl Fn(&mut App, Value) + 'static,
) -> El {
    let swatch = Color(value.to_owned())
        .rgba()
        .map(|rgba| {
            let [r, g, b, a] = rgba.map(|v| (v * 255.).round() as u8);
            rune::Color::srgba_u8(r, g, b, a)
        })
        .unwrap_or_else(kit::inset);
    let name = label.to_owned();
    row()
        .center_y()
        .gap(8.)
        .child(
            el().size(22., 22.)
                .radius(3.)
                .fill(swatch)
                .border(1., kit::line()),
        )
        .child(input(
            s,
            key,
            label,
            value,
            if optional { "None" } else { "#rrggbb" },
            move |s, text| {
                let text = text.trim();
                if optional && text.is_empty() {
                    update(s, Value::Null);
                } else if Color(text.to_owned()).rgba().is_some() {
                    update(s, json!(text));
                } else {
                    return Err(format!("{name}: use #rgb, #rrggbb or #rrggbbaa."));
                }
                Ok(())
            },
        ))
}

fn spectrum_set(s: &mut App, dest: &str, i: usize, name: &str, value: Value) {
    if let Some(list) = s.properties.source[dest].as_array_mut()
        && let Some(Value::Object(option)) = list.get_mut(i)
    {
        if value.is_null() {
            option.remove(name);
        } else {
            option.insert(name.to_owned(), value);
        }
    }
}

fn spectrum_number(
    s: &App,
    dest: &str,
    i: usize,
    name: &str,
    label: &str,
    default: Value,
    integer: bool,
) -> El {
    let raw = s.properties.source[dest]
        .get(i)
        .and_then(|option| option.get(name))
        .cloned()
        .unwrap_or(default);
    let text = text(&raw);
    let dest = dest.to_owned();
    let name = name.to_owned();
    let label = label.to_owned();
    let error_label = label.clone();
    let field = input(
        s,
        &format!("spectra[{i}].{name}"),
        &label,
        &text,
        "Auto",
        move |s, raw| {
            let raw = raw.trim();
            let value = if integer {
                raw.parse::<i64>().ok().map(|v| json!(v))
            } else {
                raw.parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map(|v| json!(v))
            }
            .ok_or_else(|| {
                format!(
                    "{error_label}: enter a {}.",
                    if integer { "whole number" } else { "number" }
                )
            })?;
            spectrum_set(s, &dest, i, &name, value);
            Ok(())
        },
    );
    line(&label, row().child(field))
}

fn spectrum_options(s: &App, dest: &str) -> El {
    let options = s.properties.source[dest]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut view = col().w_full().gap(8.);
    for (i, option) in options.iter().enumerate() {
        let style = option["style"].as_str().unwrap_or("bars").to_owned();
        let styles: Options = vec![
            (json!("bars"), "Bars".into()),
            (json!("mirrored"), "Mirrored bars".into()),
            (json!("horizontal"), "Horizontal bars".into()),
            (json!("wave"), "Wave".into()),
            (json!("circular"), "Circular".into()),
        ];
        let picker = choice(
            s,
            &format!("spectra[{i}].style"),
            "Style",
            &json!(style),
            styles,
            {
                let dest = dest.to_owned();
                move |s, value| spectrum_set(s, &dest, i, "style", value)
            },
        );
        let mut header = row()
            .w_full()
            .center_y()
            .gap(4.)
            .child(kit::label(format!("Spectrum {}", i + 1)).grow(1.));
        if i > 0 {
            header = header.child(kit::icon(
                format!("properties/spectra/{i}/up"),
                "chevron-up",
                "Move spectrum layer up",
                {
                    let dest = dest.to_owned();
                    move |s: &mut App| {
                        if let Some(list) = s.properties.source[dest.as_str()].as_array_mut()
                            && i < list.len()
                        {
                            list.swap(i, i - 1);
                        }
                    }
                },
            ));
        }
        if i + 1 < options.len() {
            header = header.child(kit::icon(
                format!("properties/spectra/{i}/down"),
                "chevron-down",
                "Move spectrum layer down",
                {
                    let dest = dest.to_owned();
                    move |s: &mut App| {
                        if let Some(list) = s.properties.source[dest.as_str()].as_array_mut()
                            && i + 1 < list.len()
                        {
                            list.swap(i, i + 1);
                        }
                    }
                },
            ));
        }
        header = header.child(kit::icon(
            format!("properties/spectra/{i}/remove"),
            "minus",
            "Remove spectrum layer",
            {
                let dest = dest.to_owned();
                move |s: &mut App| {
                    if let Some(list) = s.properties.source[dest.as_str()].as_array_mut()
                        && i < list.len()
                    {
                        list.remove(i);
                    }
                }
            },
        ));
        let circular = style == "circular";
        let mut card = col()
            .w_full()
            .gap(5.)
            .padding(8.)
            .fill(kit::inset())
            .radius(6.)
            .child(header)
            .child(line("Style", picker))
            .child(spectrum_number(s, dest, i, "bars", "Bars", json!(48), true))
            .child(spectrum_number(
                s,
                dest,
                i,
                "bar_width",
                "Bar width",
                json!(0.58),
                false,
            ))
            .child(spectrum_number(
                s,
                dest,
                i,
                "bar_length",
                "Bar length",
                json!(0.75),
                false,
            ));
        if circular {
            card = card
                .child(spectrum_number(
                    s,
                    dest,
                    i,
                    "inner_radius",
                    "Inner radius",
                    json!(0.55),
                    false,
                ))
                .child(spectrum_number(
                    s,
                    dest,
                    i,
                    "rotation",
                    "Rotation",
                    json!(0.0),
                    false,
                ))
                .child(spectrum_number(
                    s,
                    dest,
                    i,
                    "glow",
                    "Glow",
                    json!(0.5),
                    false,
                ));
        }
        let low = option["color_low"].as_str().unwrap_or("#6cc5ff").to_owned();
        let high = option["color_high"]
            .as_str()
            .unwrap_or("#b388ff")
            .to_owned();
        let low_control = color(
            s,
            &format!("spectra[{i}].color_low"),
            "Low colour",
            &low,
            false,
            {
                let dest = dest.to_owned();
                move |s, value| spectrum_set(s, &dest, i, "color_low", value)
            },
        );
        let high_control = color(
            s,
            &format!("spectra[{i}].color_high"),
            "High colour",
            &high,
            false,
            {
                let dest = dest.to_owned();
                move |s, value| spectrum_set(s, &dest, i, "color_high", value)
            },
        );
        card = card
            .child(line("Low colour", low_control))
            .child(line("High colour", high_control))
            .child(spectrum_number(
                s,
                dest,
                i,
                "opacity",
                "Opacity",
                json!(1.0),
                false,
            ));
        view = view.child(card);
    }
    if options.is_empty() {
        view = view.child(kit::muted("No spectrum layers yet."));
    }
    view.child(kit::button(
        "properties/spectra/add",
        "Add spectrum layer",
        move |s| {
            let dest = &mut s.properties.source;
            if !dest["spectra"].is_array() {
                dest["spectra"] = json!([]);
            }
            if let Some(list) = dest["spectra"].as_array_mut() {
                list.push(json!({ "style": "bars" }));
            }
        },
    ))
}

fn files(s: &App, v: &Value, path: &str) -> El {
    let files = v.as_array().map(Vec::as_slice).unwrap_or_default();
    let mut view = col().gap(5.);
    for (i, value) in files.iter().enumerate() {
        let key = format!("properties/file/{i}");
        let mut entry = row().gap(4.).center_y().child(
            kit::field(&key, &text(value), "File path", move |s, path| {
                if let Some(v) = s.properties.source["files"].get_mut(i) {
                    *v = json!(path);
                }
            })
            .label(format!("File {}", i + 1)),
        );
        if i > 0 {
            entry = entry.child(kit::icon(
                format!("{key}/up"),
                "chevron-up",
                "Move file up",
                move |s| {
                    if let Some(files) = s.properties.source["files"]
                        .as_array_mut()
                        .filter(|v| i < v.len())
                    {
                        files.swap(i, i - 1);
                    }
                },
            ));
        }
        view = view.child(entry.child(kit::icon(
            format!("{key}/remove"),
            "minus",
            "Remove file",
            move |s| {
                if let Some(files) = s.properties.source["files"]
                    .as_array_mut()
                    .filter(|v| i < v.len())
                {
                    files.remove(i);
                }
            },
        )));
    }
    let mut actions = row().gap(6.);
    if engine::is_local() {
        actions = actions.child(browse(s, path, true));
    }
    actions = actions.child(kit::button("properties/files/path", "Add path", |s| {
        add_paths(&mut s.properties, [String::new()])
    }));
    view.child(actions)
}

fn add_paths(p: &mut State, paths: impl IntoIterator<Item = String>) {
    if !p.source["files"].is_array() {
        p.source["files"] = json!([]);
    }
    if let Some(files) = p.source["files"].as_array_mut() {
        files.extend(paths.into_iter().map(Value::String));
    }
}

/// A local engine can use Rune's system picker. Remote paths are entered
/// as the engine sees them, never taken from this machine's filesystem.
fn browse(s: &App, path: &str, multiple: bool) -> El {
    let title = if multiple {
        "Add files…"
    } else {
        "Browse…"
    };
    let key = s.properties.scope();
    let generation = s.properties.generation;
    let path = path.to_owned();
    row()
        .key(format!("{key}{path}/browse"))
        .role("button")
        .label(title)
        .focusable(true)
        .tab_always(true)
        .focus_ring(2., 1., kit::accent())
        .press_on_return()
        .cursor(rune::Cursor::Pointer)
        .h(28.)
        .center_y()
        .px(10.)
        .fill(kit::control())
        .hover_fill(kit::hover())
        .radius(6.)
        .child(kit::label(title))
        .on_press(move |_: &mut App, tx: &mut Tx| {
            let options = FileDialogOptions {
                title: title.into(),
                ..Default::default()
            };
            let scope = key.clone();
            let path = path.clone();
            let answer = move |s: &mut App, result: rune::FileDialogFilesResult, _: &mut Tx| {
                if s.dialog != "properties"
                    || s.properties.saving
                    || s.properties.generation != generation
                    || s.properties.scope() != scope
                {
                    return;
                }
                match result {
                    Ok(Some(paths)) => {
                        let mut paths = paths.into_iter().map(|p| p.to_string_lossy().into_owned());
                        if multiple {
                            add_paths(&mut s.properties, paths);
                        } else if let Some(name) = paths.next() {
                            write_app(s, &path, json!(name));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => s.error(e.to_string()),
                }
            };
            if multiple {
                tx.open_files(options, answer);
            } else {
                tx.open_file(options, move |s: &mut App, result, tx| {
                    answer(s, result.map(|p| p.map(|p| vec![p])), tx)
                });
            }
        })
}

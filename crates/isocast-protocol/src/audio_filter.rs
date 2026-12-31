//! Audio filters on a source's sound, as OBS has them, by `kind`. The
//! engine runs a source's enabled audio filters in order before the program
//! mix (and in ISO files with `recording.iso.filtered`).
//!
//! To add one: a settings struct whose doc comments describe each field
//! (they become the JSON Schema), an `impl Check`, and a line in
//! `audio_filter_kinds!` at the bottom; then its processor in the engine's
//! `audio_filter` module.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::filter::{Check, is_true, within, yes};
use crate::{Issues, Source, is_valid_id};

/// One filter in a source's audio chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(remote = "Self")]
pub struct AudioFilter {
    /// Identifies the filter for patches; its kind if absent. Unique within
    /// its source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// A filter that is off is skipped.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(flatten)]
    pub kind: AudioFilterKind,
    /// Fields its kind doesn't have, kept for validation to report.
    #[serde(flatten)]
    #[schemars(skip)]
    pub unknown: crate::UnknownFields,
}

impl serde::Serialize for AudioFilter {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        AudioFilter::serialize(self, serializer)
    }
}

/// As [`crate::fields::keep_unknown_fields`], except that a plugin's kind
/// keeps all its fields as its params (the setup's checks know none).
impl<'de> serde::Deserialize<'de> for AudioFilter {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[inline(never)]
        fn from_value(value: &serde_json::Value) -> Result<AudioFilter, crate::located::Located> {
            let mut read =
                crate::located::read(value, |de| AudioFilter::deserialize(de)).map_err(|err| {
                    crate::located::kinded(
                        err,
                        value,
                        AudioFilterKind::NAMES,
                        AudioFilterKind::locate,
                    )
                })?;
            match &read.kind {
                AudioFilterKind::Plugin(_) => read.unknown.clear(),
                kind => crate::fields::keep_unknown(&mut read.unknown, kind.fields()),
            }
            Ok(read)
        }
        let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
        from_value(&value).map_err(crate::located::Located::into_error)
    }
}

impl AudioFilter {
    /// What patches call it: its id, else its kind.
    pub fn key(&self) -> &str {
        self.id.as_deref().unwrap_or(self.kind.label())
    }

    /// The source whose sound drives it instead of its own, if any.
    pub fn sidechain(&self) -> Option<&str> {
        match &self.kind {
            AudioFilterKind::Compressor(compressor) => compressor.sidechain_source.as_deref(),
            AudioFilterKind::Vst3(vst3) => vst3.sidechain_source.as_deref(),
            AudioFilterKind::Plugin(plugin) => plugin
                .params
                .get(crate::plugin::SIDECHAIN_PARAM)
                .and_then(serde_json::Value::as_str),
            _ => None,
        }
    }
}

/// Raises or lowers the volume (OBS's Gain).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Gain {
    /// −30 to 30 dB.
    #[serde(default)]
    pub gain_db: f32,
}

impl Check for Gain {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "gain_db", self.gain_db, -30.0, 30.0);
    }
}

/// Flips the waveform upside down, to fix a microphone that cancels
/// another out (OBS's Invert Polarity).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InvertPolarity {}

impl Check for InvertPolarity {}

/// Silences the sound while it is quieter than a threshold, cutting
/// background noise between words (OBS's Noise Gate).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoiseGate {
    /// −96 to 0 dBFS: an open gate closes when the sound falls below this.
    /// Set it above the background noise.
    #[serde(default = "gate_close")]
    pub close_threshold_db: f32,
    /// −96 to 0 dBFS: a closed gate opens when the sound rises above this.
    /// Set it a little below your voice.
    #[serde(default = "gate_open")]
    pub open_threshold_db: f32,
    /// 1 to 10000 ms to fade in when opening.
    #[serde(default = "gate_attack")]
    pub attack_ms: f32,
    /// 0 to 10000 ms to stay open after the sound falls below the close
    /// threshold, so pauses between words don't close it.
    #[serde(default = "gate_hold")]
    pub hold_ms: f32,
    /// 1 to 10000 ms to fade out when closing.
    #[serde(default = "gate_release")]
    pub release_ms: f32,
}

impl Default for NoiseGate {
    fn default() -> Self {
        Self {
            close_threshold_db: gate_close(),
            open_threshold_db: gate_open(),
            attack_ms: gate_attack(),
            hold_ms: gate_hold(),
            release_ms: gate_release(),
        }
    }
}

impl Check for NoiseGate {
    fn check(&self, path: &str, issues: &mut Issues) {
        let (close, open) = (self.close_threshold_db, self.open_threshold_db);
        within(issues, path, "close_threshold_db", close, -96.0, 0.0);
        within(issues, path, "open_threshold_db", open, -96.0, 0.0);
        within(issues, path, "attack_ms", self.attack_ms, 1.0, 10_000.0);
        within(issues, path, "hold_ms", self.hold_ms, 0.0, 10_000.0);
        within(issues, path, "release_ms", self.release_ms, 1.0, 10_000.0);
        if close > open {
            issues.add(
                format!("{path}.close_threshold_db"),
                format!(
                    "{close} dB is above open_threshold_db ({open} dB), so the gate would \
                     flutter open and shut; make it lower"
                ),
            );
        }
    }
}

/// Removes background noise (fans, hum, hiss) while keeping voices, with
/// RNNoise, a small neural network (OBS's Noise Suppression, RNNoise
/// method). It works 20 ms behind, which the program mix and filtered ISO
/// files make up for, so the sound stays in sync.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoiseSuppression {}

impl Check for NoiseSuppression {}

/// Turns down the sound above a threshold, evening out loud and quiet
/// parts; or, with a sidechain source, turns this source down while that
/// one makes sound (ducking music under a voice) (OBS's Compressor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Compressor {
    /// 1 to 32: how much sound above the threshold is reduced; at 4, 8 dB
    /// over comes out 2 dB over.
    #[serde(default = "compressor_ratio")]
    pub ratio: f32,
    /// −60 to 0 dBFS: where reduction starts.
    #[serde(default = "compressor_threshold")]
    pub threshold_db: f32,
    /// 1 to 500 ms to react when the sound gets louder.
    #[serde(default = "compressor_attack")]
    pub attack_ms: f32,
    /// 1 to 1000 ms to recover when it gets quieter.
    #[serde(default = "compressor_release")]
    pub release_ms: f32,
    /// −32 to 32 dB added afterwards to bring the level back up; not
    /// applied when ducking with a sidechain source.
    #[serde(default)]
    pub output_gain_db: f32,
    /// The id of another audio source whose sound drives the reduction
    /// instead of this one's (ducking).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain_source: Option<String>,
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            ratio: compressor_ratio(),
            threshold_db: compressor_threshold(),
            attack_ms: compressor_attack(),
            release_ms: compressor_release(),
            output_gain_db: 0.0,
            sidechain_source: None,
        }
    }
}

impl Check for Compressor {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "ratio", self.ratio, 1.0, 32.0);
        within(issues, path, "threshold_db", self.threshold_db, -60.0, 0.0);
        within(issues, path, "attack_ms", self.attack_ms, 1.0, 500.0);
        within(issues, path, "release_ms", self.release_ms, 1.0, 1000.0);
        within(
            issues,
            path,
            "output_gain_db",
            self.output_gain_db,
            -32.0,
            32.0,
        );
    }
}

/// Keeps peaks from ever going over a level (OBS's Limiter). Best last in
/// the chain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Limiter {
    /// −60 to 0 dBFS: no sample comes out louder than this.
    #[serde(default = "limiter_threshold")]
    pub threshold_db: f32,
    /// 1 to 1000 ms to recover after a peak.
    #[serde(default = "limiter_release")]
    pub release_ms: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            threshold_db: limiter_threshold(),
            release_ms: limiter_release(),
        }
    }
}

impl Check for Limiter {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "threshold_db", self.threshold_db, -60.0, 0.0);
        within(issues, path, "release_ms", self.release_ms, 1.0, 1000.0);
    }
}

/// How a level-driven filter measures the sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detection {
    /// The average power over the last 10 ms: steadier, a tone reads 3 dB
    /// under its peak.
    #[default]
    Rms,
    /// The highest sample: quicker to react.
    Peak,
}

/// Turns down the sound below a threshold, more the quieter it is: a
/// gentler noise gate (OBS's Expander).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expander {
    /// 1 to 20: at 2, sound 10 dB under the threshold comes out 20 dB
    /// under; high ratios act like a gate.
    #[serde(default = "expander_ratio")]
    pub ratio: f32,
    /// −60 to 0 dBFS: sound above this is left alone.
    #[serde(default = "expander_threshold")]
    pub threshold_db: f32,
    /// 1 to 100 ms to open up when the sound gets louder.
    #[serde(default = "expander_attack")]
    pub attack_ms: f32,
    /// 1 to 1000 ms to turn down when it gets quieter.
    #[serde(default = "expander_release")]
    pub release_ms: f32,
    /// −32 to 32 dB added afterwards.
    #[serde(default)]
    pub output_gain_db: f32,
    #[serde(default)]
    pub detection: Detection,
}

impl Default for Expander {
    fn default() -> Self {
        Self {
            ratio: expander_ratio(),
            threshold_db: expander_threshold(),
            attack_ms: expander_attack(),
            release_ms: expander_release(),
            output_gain_db: 0.0,
            detection: Detection::default(),
        }
    }
}

impl Check for Expander {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "ratio", self.ratio, 1.0, 20.0);
        within(issues, path, "threshold_db", self.threshold_db, -60.0, 0.0);
        within(issues, path, "attack_ms", self.attack_ms, 1.0, 100.0);
        within(issues, path, "release_ms", self.release_ms, 1.0, 1000.0);
        within(
            issues,
            path,
            "output_gain_db",
            self.output_gain_db,
            -32.0,
            32.0,
        );
    }
}

/// Turns up the sound below a threshold, bringing quiet parts closer to
/// loud ones (OBS's Upward Compressor). Sound under −60 dBFS is raised no
/// more than sound at −60 dBFS, so silence and hiss aren't raised without
/// limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UpwardCompressor {
    /// 1 to 20: at 2, sound 20 dB under the threshold comes out 10 dB
    /// under.
    #[serde(default = "upward_ratio")]
    pub ratio: f32,
    /// −60 to 0 dBFS: sound above this is left alone.
    #[serde(default = "upward_threshold")]
    pub threshold_db: f32,
    /// 1 to 100 ms to back off when the sound gets louder.
    #[serde(default = "expander_attack")]
    pub attack_ms: f32,
    /// 1 to 1000 ms to raise it when it gets quieter.
    #[serde(default = "expander_release")]
    pub release_ms: f32,
    /// −32 to 32 dB added afterwards.
    #[serde(default)]
    pub output_gain_db: f32,
    #[serde(default)]
    pub detection: Detection,
}

impl Default for UpwardCompressor {
    fn default() -> Self {
        Self {
            ratio: upward_ratio(),
            threshold_db: upward_threshold(),
            attack_ms: expander_attack(),
            release_ms: expander_release(),
            output_gain_db: 0.0,
            detection: Detection::default(),
        }
    }
}

impl Check for UpwardCompressor {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "ratio", self.ratio, 1.0, 20.0);
        within(issues, path, "threshold_db", self.threshold_db, -60.0, 0.0);
        within(issues, path, "attack_ms", self.attack_ms, 1.0, 100.0);
        within(issues, path, "release_ms", self.release_ms, 1.0, 1000.0);
        within(
            issues,
            path,
            "output_gain_db",
            self.output_gain_db,
            -32.0,
            32.0,
        );
    }
}

/// Turns the lows, mids and highs up or down (OBS's 3-Band Equalizer).
/// The bands meet at 250 Hz and 4 kHz; at 0 dB each, the sound is
/// unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Equalizer {
    /// −20 to 20 dB below 250 Hz.
    #[serde(default)]
    pub low_db: f32,
    /// −20 to 20 dB from 250 Hz to 4 kHz.
    #[serde(default)]
    pub mid_db: f32,
    /// −20 to 20 dB above 4 kHz.
    #[serde(default)]
    pub high_db: f32,
}

impl Check for Equalizer {
    fn check(&self, path: &str, issues: &mut Issues) {
        within(issues, path, "low_db", self.low_db, -20.0, 20.0);
        within(issues, path, "mid_db", self.mid_db, -20.0, 20.0);
        within(issues, path, "high_db", self.high_db, -20.0, 20.0);
    }
}

/// A native VST3 audio effect plugin, hosted in an isolated `isocast-vst3`
/// helper process. Run `isocast vst3 list` (or `vst3_list`) to see installed
/// effects in the machine's standard VST3 folders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Vst3Filter {
    /// Path to the `.vst3` bundle inside a standard VST3 folder (or
    /// `ISOCAST_VST3_PATH`). Omitted: the filter passes audio through until a
    /// plugin is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Canonical 32-character hex VST3 class id (from `vst3_list`). Required
    /// when a bundle contains more than one audio effect; optional when it
    /// contains only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_id: Option<String>,
    /// Display name recorded when the plugin was picked, shown if the bundle
    /// is missing on another machine. Never used to locate or load code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_name: Option<String>,
    /// The id of another audio source routed into the plugin's auxiliary
    /// (sidechain) input bus, for plugins that expose one (for example,
    /// ducking music under a microphone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain_source: Option<String>,
    /// Base64-encoded VST3 component state (`IComponent::getState`), at most
    /// 1 MiB decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Base64-encoded VST3 edit-controller state (`IEditController::getState`),
    /// when separate from `state`, at most 1 MiB decoded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_state: Option<String>,
}

impl Check for Vst3Filter {
    fn check(&self, path: &str, issues: &mut Issues) {
        if let Some(plugin) = &self.plugin {
            if plugin.trim().is_empty() || plugin.contains('\0') {
                issues.add(
                    format!("{path}.plugin"),
                    "give a .vst3 bundle path from `isocast vst3 list`, or omit it",
                );
            } else if !plugin.to_ascii_lowercase().ends_with(".vst3") {
                issues.add(
                    format!("{path}.plugin"),
                    format!("{plugin:?} must end with `.vst3`"),
                );
            }
        }
        if let Some(cid) = &self.class_id
            && !crate::vst3::is_valid_class_id(cid)
        {
            issues.add(
                format!("{path}.class_id"),
                format!("{cid:?} must be 32 hexadecimal digits (from `isocast vst3 list`)"),
            );
        }
        if let Some(name) = &self.plugin_name
            && name.len() > 256
        {
            issues.add(format!("{path}.plugin_name"), "must be at most 256 bytes");
        }
        if let Some(state) = &self.state
            && let Err(why) = crate::vst3::check_state_base64(state)
        {
            issues.add(format!("{path}.state"), why);
        }
        if let Some(state) = &self.controller_state
            && let Err(why) = crate::vst3::check_state_base64(state)
        {
            issues.add(format!("{path}.controller_state"), why);
        }
    }
}

/// Check source `source`'s audio filters (at `path`, like `sources[2]`):
/// that it has sound, ids, settings, and sidechain sources among `audio`.
pub(crate) fn check_chain(path: &str, source: &Source, audio: &[&str], issues: &mut Issues) {
    if !source.audio_filters.is_empty() && !source.kind.has_audio() {
        issues.add(
            format!("{path}.audio_filters"),
            format!(
                "audio filters change sound, and {:?} has none; remove them",
                source.id
            ),
        );
    }
    let mut keys = HashSet::new();
    for (j, filter) in source.audio_filters.iter().enumerate() {
        let path = format!("{path}.audio_filters[{j}]");
        if let Some(id) = &filter.id
            && !is_valid_id(id)
        {
            issues.add(
                format!("{path}.id"),
                format!("{id:?} must use lowercase letters, digits and dashes"),
            );
        }
        if !keys.insert(filter.key()) {
            issues.add(
                format!("{path}.id"),
                format!(
                    "another audio filter of this source is already called {:?}; give this \
                     one its own id",
                    filter.key()
                ),
            );
        }
        filter.kind.check(&path, issues);
        crate::fields::report(
            issues,
            &path,
            &filter.unknown,
            &format!("a {} audio filter", filter.kind.label()),
            filter.kind.fields(),
            crate::filter::FILTER_FIELDS,
        );
        if let Some(sidechain) = filter.sidechain() {
            let others: Vec<&str> = audio
                .iter()
                .copied()
                .filter(|id| *id != source.id)
                .collect();
            if !others.contains(&sidechain) {
                issues.add(
                    format!("{path}.sidechain_source"),
                    format!(
                        "{sidechain:?} is not another audio source; valid: {}",
                        others.join(", ")
                    ),
                );
            }
        }
    }
}

fn gate_close() -> f32 {
    -32.0
}

fn gate_open() -> f32 {
    -26.0
}

fn gate_attack() -> f32 {
    25.0
}

fn gate_hold() -> f32 {
    200.0
}

fn gate_release() -> f32 {
    150.0
}

fn compressor_ratio() -> f32 {
    10.0
}

fn compressor_threshold() -> f32 {
    -18.0
}

fn compressor_attack() -> f32 {
    6.0
}

fn compressor_release() -> f32 {
    60.0
}

fn limiter_threshold() -> f32 {
    -6.0
}

fn limiter_release() -> f32 {
    60.0
}

fn expander_ratio() -> f32 {
    2.0
}

fn expander_threshold() -> f32 {
    -40.0
}

fn expander_attack() -> f32 {
    10.0
}

fn expander_release() -> f32 {
    50.0
}

fn upward_ratio() -> f32 {
    2.0
}

fn upward_threshold() -> f32 {
    -20.0
}

macro_rules! audio_filter_kinds {
    ($($name:literal => $variant:ident($settings:ident),)*) => {
        /// What an audio filter does, by `kind`: a built-in kind, or an
        /// installed plugin's (`<plugin id>/<kind id>`, its params beside
        /// it; `isocast plugin list` lists them).
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(remote = "Self", tag = "kind")]
        pub enum AudioFilterKind {
            $(#[serde(rename = $name)] $variant($settings),)*
            /// A plugin's audio filter (a WebAssembly component), kept as
            /// given: bypassed where the plugin isn't installed.
            #[serde(skip)]
            #[schemars(skip)]
            Plugin(crate::plugin::PluginKind),
        }

        impl serde::Serialize for AudioFilterKind {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                match self {
                    Self::Plugin(plugin) => plugin.serialize(serializer),
                    builtin => AudioFilterKind::serialize(builtin, serializer),
                }
            }
        }

        impl<'de> serde::Deserialize<'de> for AudioFilterKind {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                #[inline(never)]
                fn from_value(value: serde_json::Value) -> Result<AudioFilterKind, String> {
                    if let Some(plugin) = crate::plugin::PluginKind::from_value(&value) {
                        return Ok(AudioFilterKind::Plugin(plugin));
                    }
                    AudioFilterKind::deserialize(value).map_err(|err| {
                        let message = err.to_string();
                        match message.starts_with("unknown variant") {
                            true => format!(
                                "{message}, or a plugin's audio filter, `<plugin id>/<kind id>`"
                            ),
                            false => message,
                        }
                    })
                }
                let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
                from_value(value).map_err(serde::de::Error::custom)
            }
        }

        impl AudioFilterKind {
            /// Every built-in kind's name, as setups write it.
            pub const NAMES: &[&str] = &[$($name),*];

            /// Where `value`, an object of the kind named `name`, is wrong
            /// in that kind's fields (see [`crate::located`]).
            pub(crate) fn locate(
                name: &str,
                value: &serde_json::Value,
            ) -> Option<crate::located::Located> {
                match name {
                    $($name => crate::located::from_value::<$settings>(value).err(),)*
                    _ => None,
                }
            }

            /// The kind's name, as setups write it.
            pub fn label(&self) -> &str {
                match self {
                    $(Self::$variant(_) => $name,)*
                    Self::Plugin(plugin) => &plugin.kind,
                }
            }

            /// Check the kind's settings for the filter at `path` (a
            /// plugin's only by its name: isocastd checks its params
            /// against the plugin's manifest).
            pub(crate) fn check(&self, path: &str, issues: &mut Issues) {
                match self {
                    $(Self::$variant(settings) => settings.check(path, issues),)*
                    Self::Plugin(plugin) => {
                        if let Some(message) = plugin.name_problem() {
                            issues.add(format!("{path}.kind"), message);
                        }
                    }
                }
            }

            /// The kind's own fields, as setups write them (none known for
            /// a plugin's).
            pub fn fields(&self) -> &'static [String] {
                static FIELDS: std::sync::OnceLock<Vec<Vec<String>>> = std::sync::OnceLock::new();
                let table = FIELDS.get_or_init(|| vec![$(crate::fields::names::<$settings>()),*]);
                match Self::NAMES.iter().position(|name| *name == self.label()) {
                    Some(index) => &table[index],
                    None => &[],
                }
            }
        }
    };
}

/// Caption output settings of an Audio Subtitles & Dubbing source: native
/// speech recognition and optional translation publish timed cues and live
/// text under `caption.<speech-source>.<language>` data keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Subtitles {
    /// Speech recognition engine: `whisper` (default; local open-weight
    /// Whisper), `trelis` (Trelis streaming-transcription-1), `tiny_asr`
    /// (local TinyASR English/Indonesian Rust models), `peel` (local Peel
    /// Listen 1 English ONNX transducer), `kirinki` (local Kirinki-110M
    /// English ONNX recogniser), `cohere` (local Cohere Transcribe 2.0 Nano
    /// 4-bit ONNX, 14 languages including English and excluding Indonesian),
    /// `parakeet` (local Parakeet Ultra 4-bit ONNX, 25 European languages
    /// including English and excluding Indonesian), `parakeet_redux` (smaller
    /// 2-bit Parakeet Redux, same languages), or `desert_ant` (Desert Ant Voz through
    /// the installed desertant CLI).
    #[serde(default)]
    pub asr_engine: SubtitlesAsr,
    /// Translation engine: `opus` (default; local OPUS-MT) or
    /// `foundation` (Apple Foundation Models, macOS 26+ with Apple
    /// Intelligence, slower but cleaner).
    #[serde(default)]
    pub translator_backend: SubtitlesTranslator,
    /// Spoken language in this source's sound: `auto` (default; detect it),
    /// `en`, or `id`.
    #[serde(default)]
    pub source_language: SpeechLanguage,
    /// Language the captions are translated into: `id` (default), `en`, or
    /// `none` to show only the original-language captions without a translator backend.
    #[serde(default = "subtitles_target_language")]
    pub target_language: SubtitlesTargetLanguage,
    /// Retired: RTMP/FLV has no standard timed-text track and this flag is
    /// ignored. Kept for loading older setups.
    #[serde(default)]
    pub embed_stream_container: bool,
    /// Embed subtitle cues in the recording container where the container
    /// supports a timed-text track (MOV/MP4 recordings).
    #[serde(default)]
    pub embed_record_container: bool,
    /// Write a subtitle sidecar file (for example `.srt`) alongside
    /// each recording file.
    #[serde(default)]
    pub embed_file: bool,
    /// Identify speakers on a shared microphone with ECAPA embeddings and
    /// publish per-speaker caption keys (`caption.<source>.s<N>.<lang>`).
    #[serde(default)]
    pub diarize: bool,
    /// Expected number of speakers for diarization (0 = automatic).
    #[serde(default)]
    pub speaker_count: u8,
    /// Cosine similarity threshold for diarizer clustering (0 to 1);
    /// 0.45 matches the shared-mic baseline.
    #[serde(default = "default_diarizer_threshold")]
    pub diarizer_threshold: f32,
}

/// Dubbing output settings of an Audio Subtitles & Dubbing source: speech
/// recognition and synthesis produce a native dub audio track. Shares
/// recognition and translation with the source's subtitles output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Dubbing {
    /// Speech recognition engine: `whisper` (default), `trelis`, `tiny_asr`,
    /// `peel`, `kirinki`, `cohere`, `parakeet`, `parakeet_redux`, or
    /// `desert_ant` (Desert Ant Voz through the installed desertant CLI).
    #[serde(default)]
    pub asr_engine: SubtitlesAsr,
    /// Translation engine: `opus` (default) or `foundation`.
    #[serde(default)]
    pub translator_backend: SubtitlesTranslator,
    /// Spoken language in this source's sound: `auto` (default; detect it),
    /// `en`, or `id`.
    #[serde(default)]
    pub source_language: SpeechLanguage,
    /// Language the dub speaks: `id` (default) or `en`.
    #[serde(default = "dubbing_target_language")]
    pub target_language: SubtitlesLanguage,
    /// Speech synthesis engine: `arbo` (default; local open-weight
    /// ArboTTS), `say` (optional macOS voice), `echo_air` (optional
    /// English Echo-Air through the installed ptts helper), `atlas` (optional
    /// English atlas-tts through the installed native atlas helper), `zonos3`
    /// (optional multilingual ZONOS3-Mini through the native zonos3-server
    /// helper), or `siri` (optional macOS voice).
    #[serde(default)]
    pub tts_engine: DubbingTts,
    /// Voice name for the selected synthesis engine, such as `nina` or
    /// `omar` for ArboTTS.
    #[serde(default = "dubbing_voice")]
    pub voice: String,
    /// Identify speakers on a shared microphone with ECAPA embeddings and
    /// route dubs by speaker slot.
    #[serde(default)]
    pub diarize: bool,
    /// Expected number of speakers for diarization (0 = automatic).
    #[serde(default)]
    pub speaker_count: u8,
    /// Cosine similarity threshold for diarizer clustering (0 to 1);
    /// 0.45 matches the shared-mic baseline.
    #[serde(default = "default_diarizer_threshold")]
    pub diarizer_threshold: f32,
    /// When diarizing, only synthesize this speaker slot (1-based);
    /// absent synthesizes every speaker on this dub track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
    /// Play dubs live in the program mix (late unless a live delay is used).
    #[serde(default)]
    pub live: bool,
}

/// Live speech-activity detection backend for a speech source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeechVad {
    /// Energy/RMS VAD (default; no model required).
    #[default]
    Energy,
    /// Silero VAD v5 through the cached `tinyasr-vad` ONNX model, run natively
    /// in pure Rust; more robust in noisy rooms with slightly more compute.
    Silero,
}

/// Speech synthesis engine for a speech source dubbing output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DubbingTts {
    /// Local open-weight ArboTTS (default).
    #[default]
    Arbo,
    /// Optional macOS `say` voice adapter.
    Say,
    /// Optional Echo-Air English GGUF model through the installed ptts helper.
    EchoAir,
    /// Optional atlas-tts English native voice through the installed atlas-tts helper.
    Atlas,
    /// Optional ZONOS3-Mini multilingual GGUF model through the native zonos3-server helper.
    Zonos3,
    /// Optional macOS Siri voice adapter.
    Siri,
}

/// Speech-to-text engine for a speech source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlesAsr {
    /// Local whisper.cpp `small.en` (fast, default).
    #[default]
    Whisper,
    /// Trelis streaming-transcription-1 (20 languages, slow model load).
    Trelis,
    /// TinyASR native Rust models (English/Indonesian; tinylid autodetects language).
    TinyAsr,
    /// Peel Listen 1 English-only ONNX transducer (ONNX Runtime in-process).
    Peel,
    /// Kirinki-110M English-only ONNX TDT recogniser (ONNX Runtime in-process).
    Kirinki,
    /// Cohere Transcribe 2.0 Nano 4-bit ONNX (14 languages including English; no Indonesian).
    Cohere,
    /// Parakeet Ultra 4-bit ONNX (25 European languages including English; no Indonesian).
    Parakeet,
    /// Parakeet Redux 2-bit ONNX (25 European languages including English; smaller/faster cache than Ultra, no Indonesian).
    ParakeetRedux,
    /// Desert Ant Voz via the installed `desertant` CLI (25 languages, auto-detected language).
    DesertAnt,
}

/// Translation engine for a speech source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlesTranslator {
    /// Local OPUS-MT (fast, default).
    #[default]
    Opus,
    /// Apple Foundation Models (macOS 26+, slower, cleaner).
    Foundation,
}

/// Spoken or caption language for a speech source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlesLanguage {
    #[default]
    #[serde(rename = "en")]
    English,
    #[serde(rename = "id")]
    Indonesian,
}

/// Language captions are translated into for a speech source subtitles output; none disables translation and the translator backend.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitlesTargetLanguage {
    /// Do not translate: original-language captions only, no translator
    /// backend loaded.
    #[serde(rename = "none")]
    None,
    #[serde(rename = "en")]
    English,
    #[default]
    #[serde(rename = "id")]
    Indonesian,
}

impl SubtitlesLanguage {
    /// The short language code used in caption data keys.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Indonesian => "id",
        }
    }

    /// Parse a recognized language code (including the aliases Whisper uses).
    pub fn parse_code(code: &str) -> Option<Self> {
        let code = code.trim().to_ascii_lowercase();
        match code.as_str() {
            "en" | "eng" | "english" => Some(Self::English),
            "id" | "ind" | "indonesian" => Some(Self::Indonesian),
            _ => None,
        }
    }
}

/// Spoken language setting for a speech source, including automatic
/// detection from the audio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeechLanguage {
    /// Detect the spoken language from the audio (multilingual model).
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "en")]
    English,
    #[serde(rename = "id")]
    Indonesian,
}

impl SpeechLanguage {
    /// The stored language code, including `auto`.
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::English => "en",
            Self::Indonesian => "id",
        }
    }

    /// The explicit language, or none when detection decides per utterance.
    pub fn language(self) -> Option<SubtitlesLanguage> {
        match self {
            Self::Auto => None,
            Self::English => Some(SubtitlesLanguage::English),
            Self::Indonesian => Some(SubtitlesLanguage::Indonesian),
        }
    }
}

impl From<SubtitlesLanguage> for SpeechLanguage {
    fn from(language: SubtitlesLanguage) -> Self {
        match language {
            SubtitlesLanguage::English => Self::English,
            SubtitlesLanguage::Indonesian => Self::Indonesian,
        }
    }
}

fn subtitles_target_language() -> SubtitlesTargetLanguage {
    SubtitlesTargetLanguage::Indonesian
}

fn dubbing_target_language() -> SubtitlesLanguage {
    SubtitlesLanguage::Indonesian
}

fn dubbing_voice() -> String {
    "nina".into()
}

fn default_diarizer_threshold() -> f32 {
    0.45
}

impl Default for Subtitles {
    fn default() -> Self {
        Self {
            asr_engine: SubtitlesAsr::Whisper,
            translator_backend: SubtitlesTranslator::Opus,
            source_language: SpeechLanguage::English,
            target_language: SubtitlesTargetLanguage::Indonesian,
            embed_stream_container: false,
            embed_record_container: false,
            embed_file: false,
            diarize: false,
            speaker_count: 0,
            diarizer_threshold: default_diarizer_threshold(),
        }
    }
}

fn check_diarization(path: &str, speaker_count: u8, threshold: f32, issues: &mut Issues) {
    if !threshold.is_finite() || !(0.0..=1.0).contains(&threshold) {
        issues.add(
            format!("{path}.diarizer_threshold"),
            "threshold must be between 0 and 1",
        );
    }
    if speaker_count > 32 {
        issues.add(
            format!("{path}.speaker_count"),
            "speaker_count must be between 0 and 32",
        );
    }
}

impl Check for Subtitles {
    fn check(&self, path: &str, issues: &mut Issues) {
        check_diarization(path, self.speaker_count, self.diarizer_threshold, issues);
    }
}

impl Default for Dubbing {
    fn default() -> Self {
        Self {
            asr_engine: SubtitlesAsr::Whisper,
            translator_backend: SubtitlesTranslator::Opus,
            source_language: SpeechLanguage::English,
            target_language: dubbing_target_language(),
            tts_engine: DubbingTts::Arbo,
            voice: dubbing_voice(),
            diarize: false,
            speaker_count: 0,
            diarizer_threshold: default_diarizer_threshold(),
            speaker: None,
            live: false,
        }
    }
}

impl Check for Dubbing {
    fn check(&self, path: &str, issues: &mut Issues) {
        check_diarization(path, self.speaker_count, self.diarizer_threshold, issues);
        if self.speaker == Some(0) {
            issues.add(format!("{path}.speaker"), "speaker slots start at 1");
        }
        if let Some(speaker) = self.speaker {
            if !self.diarize {
                issues.add(
                    format!("{path}.speaker"),
                    "turn on diarize to route a dub filter to one speaker",
                );
            }
            if self.speaker_count > 0 && speaker > self.speaker_count {
                issues.add(
                    format!("{path}.speaker"),
                    format!(
                        "speaker {speaker} exceeds speaker_count {}",
                        self.speaker_count
                    ),
                );
            }
        }
        if self.voice.trim().is_empty() {
            issues.add(format!("{path}.voice"), "give a voice name");
        }
        if self.voice.chars().count() > 64 {
            issues.add(
                format!("{path}.voice"),
                "voice names are at most 64 characters",
            );
        }
    }
}

audio_filter_kinds! {
    "gain" => Gain(Gain),
    "invert_polarity" => InvertPolarity(InvertPolarity),
    "noise_gate" => NoiseGate(NoiseGate),
    "noise_suppression" => NoiseSuppression(NoiseSuppression),
    "compressor" => Compressor(Compressor),
    "limiter" => Limiter(Limiter),
    "expander" => Expander(Expander),
    "upward_compressor" => UpwardCompressor(UpwardCompressor),
    "equalizer" => Equalizer(Equalizer),
    "vst3" => Vst3(Vst3Filter),
}

#[cfg(test)]
mod tests {
    use crate::Setup;

    #[test]
    fn audio_filters_are_checked_for_sound_ranges_and_sidechains() {
        let setup: Setup = toml::from_str(
            r##"
            version = 1
            name = "t"
            canvas = { width = 16, height = 16, fps = 30 }
            [[sources]]
            id = "pattern"
            kind = "test_pattern"
            audio_filters = [{ kind = "gain" }]
            [[sources]]
            id = "music"
            kind = "tone"
            audio_filters = [
              { kind = "compressor", sidechain_source = "pattern" },
              { id = "duck", kind = "compressor", sidechain_source = "voice", ratio = 40 },
              { kind = "limiter" },
            ]
            [[sources]]
            id = "voice"
            kind = "tone"
            [recording]
            folder = "."
            program = { enabled = false, encoder = { codec = "hevc" } }
            "##,
        )
        .unwrap();
        let found = setup.validate();
        let at = |path: &str| found.iter().find(|i| i.path == path).map(|i| &i.message);
        assert!(at("sources.pattern.audio_filters").is_some(), "{found:?}");
        let sidechain = at("sources.music.audio_filters[0].sidechain_source").unwrap();
        assert!(sidechain.ends_with("valid: voice"), "{sidechain}");
        assert!(at("sources.music.audio_filters[1].ratio").is_some());
        assert_eq!(found.len(), 3, "{found:?}");
    }

    #[test]
    fn vst3_filter_validates_fields_and_sidechain() {
        let setup: Setup = toml::from_str(
            r##"
            version = 1
            name = "t"
            canvas = { width = 16, height = 16, fps = 30 }
            [[sources]]
            id = "music"
            kind = "tone"
            audio_filters = [
              { id = "empty", kind = "vst3" },
              { id = "ok", kind = "vst3", plugin = "/Library/Audio/Plug-Ins/VST3/Comp.vst3", class_id = "0123456789abcdef0123456789ABCDEF", plugin_name = "Comp", sidechain_source = "voice", state = "AQID", controller_state = "BA==" },
              { id = "bad", kind = "vst3", plugin = "/tmp/not-a-bundle.dylib", class_id = "xyz", sidechain_source = "music", state = "not base64!", controller_state = "A=B=" },
            ]
            [[sources]]
            id = "voice"
            kind = "tone"
            [recording]
            folder = "."
            program = { enabled = false, encoder = { codec = "hevc" } }
            "##,
        )
        .unwrap();
        assert_eq!(setup.sources[0].audio_filters[0].sidechain(), None);
        assert_eq!(setup.sources[0].audio_filters[1].sidechain(), Some("voice"));
        let found = setup.validate();
        let paths: Vec<&str> = found.iter().map(|i| i.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "sources.music.audio_filters[2].plugin",
                "sources.music.audio_filters[2].class_id",
                "sources.music.audio_filters[2].state",
                "sources.music.audio_filters[2].controller_state",
                "sources.music.audio_filters[2].sidechain_source",
            ],
            "{found:?}"
        );
    }
}

//! Timed speech cues shared by the protocol, engine speech pipeline and
//! clients. A cue is one recognized (and optionally translated) utterance
//! on a source's subtitle pipeline. The engine derives live
//! `caption.<source>.<language>` data keys from the active cue.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SubtitlesLanguage;

/// Whether a cue is still being refined or is final.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleCueState {
    /// An interim caption while speech is still being recognized.
    #[default]
    Partial,
    /// A finished utterance. Later partials for the same utterance are stale.
    Final,
}

/// One timed caption cue for a source's subtitle pipeline in one language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleCue {
    /// Audio source id whose `subtitles` audio filter produced the cue.
    pub source: String,
    /// Filter id (or `subtitles` when unnamed) of the pipeline.
    pub filter: String,
    /// Language of the cue text.
    pub language: SubtitlesLanguage,
    /// Start time in milliseconds on the session timeline.
    pub start_ms: u64,
    /// End time in milliseconds on the session timeline.
    pub end_ms: u64,
    /// Caption text (empty cues clear the caption).
    pub text: String,
    /// Whether the cue is interim or final.
    #[serde(default)]
    pub state: SubtitleCueState,
}

impl SubtitleCue {
    /// The data key this cue drives, such as `caption.mic.id`.
    pub fn data_key(&self) -> String {
        format!("caption.{}.{}", self.source, self.language.code())
    }

    /// Whether `at_ms` falls inside this cue.
    pub fn active_at(&self, at_ms: u64) -> bool {
        self.start_ms <= at_ms && at_ms < self.end_ms
    }

    /// Duration in milliseconds, zero when empty or inverted.
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }
}

/// Status of one native speech model, for CLI, daemon and UI reporting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechModelStatus {
    /// Registry model id, such as `whisper-small`.
    pub id: String,
    /// Human-readable model name.
    pub name: String,
    /// What the model does: `asr`, `translate`, `tts`, `speaker`, or `matte`.
    pub kind: String,
    /// Licence name, such as `MIT` or `Apache-2.0`.
    pub license: String,
    /// Whether the model file is cached locally and verified.
    pub installed: bool,
    /// Local cache path when installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Download progress from 0 to 1 while a download runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
    /// Last error while preparing the model, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Status of one source's subtitle or dubbing pipeline.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechPipelineStatus {
    /// Audio source id.
    pub source: String,
    /// Filter id or kind of the pipeline.
    pub filter: String,
    /// `subtitles` or `dubbing`.
    pub kind: String,
    /// Whether the pipeline is enabled and running.
    pub enabled: bool,
    /// Warm model names currently loaded for this pipeline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// Current state or warning, for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Overall native speech subsystem status, for status and UI reporting.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechStatus {
    /// Every known model and whether it is ready.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<SpeechModelStatus>,
    /// Every configured subtitle or dubbing pipeline.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipelines: Vec<SpeechPipelineStatus>,
    /// Non-fatal warnings, such as an optional platform voice not installed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cue_names_its_caption_key_and_active_window() {
        let cue = SubtitleCue {
            source: "mic".into(),
            filter: "subtitles".into(),
            language: SubtitlesLanguage::Indonesian,
            start_ms: 100,
            end_ms: 900,
            text: "Halo".into(),
            state: SubtitleCueState::Final,
        };
        assert_eq!(cue.data_key(), "caption.mic.id");
        assert!(!cue.active_at(99));
        assert!(cue.active_at(100));
        assert!(cue.active_at(899));
        assert!(!cue.active_at(900));
        assert_eq!(cue.duration_ms(), 800);
    }

    fn subtitle_setup(filter: &str, subtitles_source: &str) -> crate::Setup {
        crate::Setup::from_toml(&format!(
            r##"
version = 1
name = "t"
canvas = {{ width = 1280, height = 720, fps = 30 }}
[[sources]]
id = "mic"
kind = "tone"
[[sources.audio_filters]]
kind = "subtitles"
{filter}
[[sources]]
id = "captions"
kind = "subtitles"
{subtitles_source}
[recording]
folder = "."
program = {{ enabled = false, encoder = {{ codec = "hevc" }} }}
"##
        ))
        .unwrap()
    }

    #[test]
    fn subtitles_source_renders_a_bound_text_source() {
        let source: crate::SubtitlesSource = toml::from_str(
            r##"
source = "mic"
filter = "subtitles"
language = "id"
size = 42.0
background = "#112233cc"
"##
            .trim_start(),
        )
        .unwrap();
        assert_eq!(source.data_key(), "caption.mic.id");
        let text = source.text_source();
        assert_eq!(text.data.as_deref(), Some("caption.mic.id"));
        assert_eq!(text.size, 42.0);
        assert_eq!(text.background.unwrap().0, "#112233cc");
        assert!(text.text.is_none());
    }

    #[test]
    fn subtitles_sources_validate_their_pipeline_and_language() {
        let valid = subtitle_setup(
            r#"target_language = "id""#,
            r#"source = "mic"
filter = "subtitles"
language = "id""#,
        );
        assert!(valid.validate().is_empty(), "{:?}", valid.validate());

        let missing = subtitle_setup(
            r#"target_language = "id""#,
            r#"source = "missing"
filter = "subtitles"
language = "en""#,
        );
        let issues = missing.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.source" && i.message.contains("not a source")),
            "{issues:?}"
        );

        let wrong_filter = subtitle_setup(
            r#"target_language = "id""#,
            r#"source = "mic"
filter = "other"
language = "en""#,
        );
        let issues = wrong_filter.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.captions.filter"
                && i.message.contains("no subtitles audio filter called")),
            "{issues:?}"
        );

        let disabled = subtitle_setup(
            r#"enabled = false
target_language = "id""#,
            r#"source = "mic"
filter = "subtitles"
language = "en""#,
        );
        let issues = disabled.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.filter" && i.message.contains("disabled")),
            "{issues:?}"
        );

        let unavailable = subtitle_setup(
            r#"target_language = "none""#,
            r#"source = "mic"
filter = "subtitles"
language = "id""#,
        );
        let issues = unavailable.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.captions.language"),
            "{issues:?}"
        );
    }

    #[test]
    fn dubbing_round_trips_and_needs_an_output() {
        let setup = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources.audio_filters]]
kind = "subtitles"
embed_container = true
embed_file = true
[[sources.audio_filters]]
id = "dub"
kind = "dubbing"
target_language = "en"
tts_engine = "say"
voice = "Samantha"
replace_original = true
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());
        let crate::AudioFilterKind::Subtitles(subtitles) = &setup.sources[0].audio_filters[0].kind
        else {
            panic!("subtitles filter");
        };
        assert!(subtitles.embed_container && subtitles.embed_file);
        let crate::AudioFilterKind::Dubbing(dubbing) = &setup.sources[0].audio_filters[1].kind
        else {
            panic!("dubbing filter");
        };
        assert_eq!(dubbing.target_language, SubtitlesLanguage::English);
        assert_eq!(dubbing.tts_engine, crate::DubbingTts::Say);
        assert_eq!(dubbing.voice, "Samantha");
        assert!(dubbing.separate_track);
        assert!(dubbing.replace_original);
        let round_trip = crate::Setup::from_json(&serde_json::to_string(&setup).unwrap()).unwrap();
        assert_eq!(round_trip, setup);

        let invalid = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources.audio_filters]]
kind = "dubbing"
separate_track = false
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        let issues = invalid.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("audio_filters[0].replace_original")),
            "{issues:?}"
        );
    }
}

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
    /// Speaker slot (1-based) when the subtitle pipeline diarizes a shared
    /// microphone; absent for the mixed microphone key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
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
    /// The data key this cue drives, such as `caption.mic.id` or
    /// `caption.mic.s1.id` for a diarized speaker slot.
    pub fn data_key(&self) -> String {
        match self.speaker {
            Some(speaker) => format!(
                "caption.{}.s{}.{}",
                self.source,
                speaker,
                self.language.code()
            ),
            None => format!("caption.{}.{}", self.source, self.language.code()),
        }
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

/// Parameters of `speech_transcribe`: a WAV file to recognize with Whisper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeechTranscribeParams {
    /// WAV file path (16-bit PCM or 32-bit float, any channel count).
    pub path: std::path::PathBuf,
    /// Spoken language code: `en` (default) or `id`.
    #[serde(default = "speech_language")]
    pub language: String,
    /// Ask Whisper for an English translation of the speech.
    #[serde(default)]
    pub translate: bool,
}

/// Parameters of `speech_translate`: text to translate locally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeechTranslateParams {
    pub text: String,
    /// Source language code (`en` or `id`).
    #[serde(default = "speech_language")]
    pub from: String,
    /// Target language code (`id` or `en`).
    #[serde(default = "speech_target_language")]
    pub to: String,
}

/// Parameters of `speech_speak`: synthesize text into a WAV file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeechSpeakParams {
    pub text: String,
    /// Output WAV path (48 kHz mono 16-bit PCM).
    pub output: std::path::PathBuf,
    /// ArboTTS voice: `nina` (default) or `omar`.
    #[serde(default = "speech_voice")]
    pub voice: String,
    /// Speaking speed multiplier (default 1.0).
    #[serde(default = "speech_speed")]
    pub speed: f32,
}

/// Parameters of `speech_diarize`: cluster speakers and transcribe a WAV.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeechDiarizeParams {
    /// WAV file path (16-bit PCM or 32-bit float, any channel count).
    pub path: std::path::PathBuf,
    /// Spoken language code: `en` (default) or `id`.
    #[serde(default = "speech_language")]
    pub language: String,
    /// Cosine similarity threshold for an existing speaker slot (0..=1).
    #[serde(default = "speech_threshold")]
    pub threshold: f32,
}

fn speech_language() -> String {
    "en".into()
}

fn speech_target_language() -> String {
    "id".into()
}

fn speech_voice() -> String {
    "nina".into()
}

fn speech_speed() -> f32 {
    1.0
}

fn speech_threshold() -> f32 {
    0.45
}

/// One recognized segment of a transcription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Result of `speech_transcribe`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechTranscription {
    pub text: String,
    pub language: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<SpeechSegment>,
    pub elapsed_ms: f64,
}

/// Result of `speech_translate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechTranslation {
    pub text: String,
    pub from: String,
    pub to: String,
}

/// Result of `speech_speak`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechSpoken {
    pub path: std::path::PathBuf,
    pub voice: String,
    pub samples: usize,
    pub duration_seconds: f64,
    pub elapsed_ms: f64,
}

/// One diarized utterance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechDiarizedSegment {
    /// Zero-based speaker slot, assigned in first-heard order.
    pub speaker: usize,
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Result of `speech_diarize`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechDiarization {
    pub speakers: usize,
    pub segments: Vec<SpeechDiarizedSegment>,
    pub elapsed_ms: f64,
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
            speaker: None,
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

    #[test]
    fn speaker_slots_select_caption_keys_and_validate() {
        let cue = SubtitleCue {
            source: "mic".into(),
            filter: "captions".into(),
            language: SubtitlesLanguage::English,
            speaker: Some(2),
            start_ms: 0,
            end_ms: 500,
            text: "Hello".into(),
            state: SubtitleCueState::Final,
        };
        assert_eq!(cue.data_key(), "caption.mic.s2.en");
        let source: crate::SubtitlesSource = toml::from_str(
            "source = \"mic\"\nfilter = \"captions\"\nlanguage = \"en\"\nspeaker = 2",
        )
        .unwrap();
        assert_eq!(source.data_key(), "caption.mic.s2.en");
        assert_eq!(
            source.text_source().data.as_deref(),
            Some("caption.mic.s2.en")
        );

        let valid = subtitle_setup(
            "target_language = \"id\"\ndiarize = true\nspeaker_count = 2\ndiarizer_threshold = 0.45",
            "source = \"mic\"\nfilter = \"subtitles\"\nlanguage = \"id\"\nspeaker = 2",
        );
        assert!(valid.validate().is_empty(), "{:?}", valid.validate());

        let not_diarized = subtitle_setup(
            "target_language = \"id\"",
            "source = \"mic\"\nfilter = \"subtitles\"\nlanguage = \"id\"\nspeaker = 1",
        );
        let issues = not_diarized.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.speaker" && i.message.contains("diarize")),
            "{issues:?}"
        );

        let too_high = subtitle_setup(
            "target_language = \"id\"\ndiarize = true\nspeaker_count = 1",
            "source = \"mic\"\nfilter = \"subtitles\"\nlanguage = \"id\"\nspeaker = 2",
        );
        let issues = too_high.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.speaker" && i.message.contains("exceeds")),
            "{issues:?}"
        );
    }

    #[test]
    fn dubbing_diarization_fields_validate() {
        let setup = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources.audio_filters]]
id = "dub-a"
kind = "dubbing"
diarize = true
speaker_count = 2
diarizer_threshold = 0.45
speaker = 1
[[sources.audio_filters]]
id = "dub-b"
kind = "dubbing"
diarize = true
speaker_count = 2
speaker = 2
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());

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
diarize = false
speaker = 1
speaker_count = 1
diarizer_threshold = 1.5
[[sources.audio_filters]]
kind = "dubbing"
diarize = true
speaker_count = 1
speaker = 2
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
                .any(|i| i.path.ends_with("audio_filters[0].speaker")
                    && i.message.contains("diarize")),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("audio_filters[0].diarizer_threshold")),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("audio_filters[1].speaker")
                    && i.message.contains("exceeds")),
            "{issues:?}"
        );
    }
}

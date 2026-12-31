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

/// Measured processing stages for one caption or dub event, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CueStageTimings {
    /// Speech recognition duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asr_ms: Option<u64>,
    /// Machine translation duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translate_ms: Option<u64>,
    /// Speech synthesis duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tts_ms: Option<u64>,
    /// Time from speech capture to publication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish_ms: Option<u64>,
}

/// One canonical alignment record for a caption or dub event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AlignmentRecord {
    /// Underlying audio source id.
    pub source: String,
    /// Speech source/pipeline id.
    pub pipeline: String,
    /// Event kind: `subtitle` or `dub`.
    pub kind: String,
    /// Caption/dub language code when known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// Diarized speaker slot when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
    /// Caption state when this is a subtitle record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SubtitleCueState>,
    /// Speech start on the session timeline in milliseconds.
    pub speech_start_ms: u64,
    /// Speech end on the session timeline in milliseconds.
    pub speech_end_ms: u64,
    /// When the event was published/available, in session milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_ms: Option<u64>,
    /// Intended presentation start on the session timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_start_ms: Option<u64>,
    /// Intended presentation end on the session timeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presentation_end_ms: Option<u64>,
    /// Actual presentation start minus the output's intended speech time in
    /// milliseconds (positive is late; for `stream` the intended time is
    /// `speech_start_ms + stream delay`).
    pub drift_ms: i64,
    /// Output class this record describes: `preview`, `recording`, `vod`,
    /// `stream`, or `platform_vod`.
    pub output: String,
    /// Stage durations for this event.
    #[serde(default)]
    pub stage_ms: CueStageTimings,
}

/// Summary of recent alignment records for status, doctor and MCP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechAlignmentStatus {
    /// Total recorded events in this session.
    #[serde(default)]
    pub records: usize,
    /// Average live preview/caption delay in milliseconds.
    #[serde(default)]
    pub preview_average_delay_ms: u64,
    /// Maximum live preview/caption delay in milliseconds.
    #[serde(default)]
    pub preview_max_delay_ms: u64,
    /// Average live dub scheduling delay in milliseconds.
    #[serde(default)]
    pub dub_average_delay_ms: u64,
    /// Maximum live dub scheduling delay in milliseconds.
    #[serde(default)]
    pub dub_max_delay_ms: u64,
    /// Program-wide pre-composition live delay in milliseconds (0 = off).
    #[serde(default)]
    pub stream_delay_ms: u64,
    /// Most recent alignment records, newest last (bounded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<AlignmentRecord>,
}

/// One timed caption cue for a speech source's subtitle pipeline in one language.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitleCue {
    /// Speech source id whose subtitles pipeline produced the cue.
    pub source: String,
    /// Pipeline kind label (`speech`).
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
    /// End time of the recognized speech on the session timeline, when it
    /// differs from the display window `end_ms` (which stays open long
    /// enough for a late cue to be read live). Timed-text outputs such as
    /// SRT and tx3g use this for accurate speech-aligned cue ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speech_end_ms: Option<u64>,
    /// Caption text (empty cues clear the caption).
    pub text: String,
    /// Whether the cue is interim or final.
    #[serde(default)]
    pub state: SubtitleCueState,
    /// How long after the speech started this cue was delivered, in milliseconds.
    #[serde(default)]
    pub delay_ms: u64,
    /// Whether this is the translated target-language cue rather than the
    /// original spoken-language cue.
    #[serde(default)]
    pub translated: bool,
    /// When the cue was published on the session timeline, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_ms: Option<u64>,
    /// Measured processing stages for this cue, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_ms: Option<CueStageTimings>,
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
    /// Underlying audio source id.
    pub source: String,
    /// Speech source id or pipeline label.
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
    /// Recent alignment/telemetry summary for live speech outputs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alignment: Option<SpeechAlignmentStatus>,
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
    /// ASR engine: `whisper` (default), `tiny_asr`, `peel`, `kirinki`, `cohere`, `parakeet`, or `parakeet_redux`.
    #[serde(default = "speech_asr_engine")]
    pub engine: String,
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
    /// TTS engine: `arbo` (default), `echo_air`, `atlas`, or `zonos3`.
    #[serde(default = "speech_tts_engine")]
    pub engine: String,
    /// Voice name: `nina` (default) or `omar` for ArboTTS; `default` for Echo-Air, atlas-tts, or ZONOS3-Mini.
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

/// Parameters of `take_render_vod`: render an aligned offline VOD export
/// from a finished take and its recorded speech artifacts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TakeRenderVodParams {
    /// Take folder or session manifest path.
    pub take: std::path::PathBuf,
    /// Output movie path; defaults to `<program stem>.vod.<extension>` beside
    /// the recorded program file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<std::path::PathBuf>,
    /// Write the aligned alternate dub WAV beside the output (default true).
    #[serde(default = "default_true")]
    pub dub_track: bool,
    /// Embed timed-text subtitle tracks into the output movie when the
    /// container supports them (default true). SRT sidecars are always
    /// written for each caption language in the take's speech artifacts.
    #[serde(default = "default_true")]
    pub subtitles: bool,
}

/// Result of `take_render_vod`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VodRendered {
    /// Rendered/copied program movie path.
    pub output: std::path::PathBuf,
    /// Subtitle languages embedded as timed-text tracks.
    #[serde(default)]
    pub subtitles: Vec<String>,
    /// Aligned alternate dub WAV path, when clips were present and requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dub_audio: Option<std::path::PathBuf>,
    /// Subtitle cues exported.
    #[serde(default)]
    pub cues: usize,
    /// Dub clips placed.
    #[serde(default)]
    pub dub_clips: usize,
    /// Non-fatal notes, such as a container that cannot carry timed text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn speech_language() -> String {
    "en".into()
}

fn speech_target_language() -> String {
    "id".into()
}

fn speech_asr_engine() -> String {
    "whisper".into()
}

fn speech_tts_engine() -> String {
    "arbo".into()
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
            source: "speech".into(),
            filter: "speech".into(),
            language: SubtitlesLanguage::Indonesian,
            speaker: None,
            start_ms: 100,
            end_ms: 900,
            speech_end_ms: None,
            text: "Halo".into(),
            state: SubtitleCueState::Final,
            delay_ms: 0,
            translated: false,
            published_ms: None,
            stage_ms: None,
        };
        assert_eq!(cue.data_key(), "caption.speech.id");
        assert!(!cue.active_at(99));
        assert!(cue.active_at(100));
        assert!(cue.active_at(899));
        assert!(!cue.active_at(900));
        assert_eq!(cue.duration_ms(), 800);
    }

    fn subtitle_setup(speech_settings: &str, subtitles_source: &str) -> crate::Setup {
        crate::Setup::from_toml(&format!(
            r##"
version = 1
name = "t"
canvas = {{ width = 1280, height = 720, fps = 30 }}
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
{speech_settings}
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
source = "speech"
language = "id"
burn_in = true
max_font_size = 42.0
background = "#112233cc"
"##
            .trim_start(),
        )
        .unwrap();
        assert_eq!(source.data_key(), "caption.speech.id");
        assert_eq!(source.style.max_font_size, 42.0);
        let text = source.text_source();
        assert_eq!(text.data.as_deref(), Some("caption.speech.id"));
        assert_eq!(text.size, 42.0);
        assert_eq!(text.wrap_width, None);
        assert_eq!(text.line_height, 1.0);
        assert_eq!(text.background.unwrap().0, "#112233cc");
        let serialized = serde_json::to_value(&source).unwrap();
        assert!(serialized.get("max_font_size").is_some(), "{serialized}");
        assert!(text.text.is_none());
    }

    #[test]
    fn subtitles_sources_validate_their_pipeline_and_language() {
        let valid = subtitle_setup(
            "[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        assert!(valid.validate().is_empty(), "{:?}", valid.validate());

        let missing = subtitle_setup(
            "[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"missing\"\nlanguage = \"en\"",
        );
        let issues = missing.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.source" && i.message.contains("not a source")),
            "{issues:?}"
        );

        let wrong_kind = subtitle_setup(
            "[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"mic\"\nlanguage = \"en\"",
        );
        let issues = wrong_kind.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.captions.source"
                && i.message
                    .contains("not an Audio Subtitles & Dubbing source")),
            "{issues:?}"
        );

        let no_subtitles = subtitle_setup(
            "[sources.dubbing]\ntarget_language = \"en\"",
            "source = \"speech\"\nlanguage = \"en\"",
        );
        let issues = no_subtitles.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.source"
                    && i.message.contains("subtitles disabled")),
            "{issues:?}"
        );

        let unavailable = subtitle_setup(
            "source_language = \"en\"\n[sources.subtitles]\ntarget_language = \"none\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = unavailable.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.captions.language"),
            "{issues:?}"
        );
    }

    #[test]
    fn speech_source_round_trips_and_needs_a_valid_target_and_output() {
        let setup = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
source_language = "id"

[sources.subtitles]
target_language = "en"
embed_stream_container = true
embed_record_container = true
embed_file = true

[sources.dubbing]
target_language = "en"
tts_engine = "say"
voice = "Samantha"
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());
        let crate::SourceKind::Speech(speech) = &setup.sources[1].kind else {
            panic!("speech source");
        };
        let subtitles = speech.subtitles_settings().expect("subtitles settings");
        assert!(
            subtitles.embed_stream_container
                && subtitles.embed_record_container
                && subtitles.embed_file
        );
        assert_eq!(subtitles.source_language, crate::SpeechLanguage::Indonesian);
        assert_eq!(
            subtitles.target_language,
            crate::SubtitlesTargetLanguage::English
        );
        let dubbing = speech.dubbing_settings().expect("dubbing settings");
        assert_eq!(dubbing.target_language, SubtitlesLanguage::English);
        assert_eq!(dubbing.tts_engine, crate::DubbingTts::Say);
        assert_eq!(dubbing.voice, "Samantha");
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
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
[sources.dubbing]
voice = ""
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
                .any(|i| i.path.ends_with("sources.speech.dubbing.voice")),
            "{issues:?}"
        );

        let no_output = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        let issues = no_output.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.speech.subtitles")),
            "{issues:?}"
        );

        let bad_target = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
source_language = "en"

[sources.subtitles]
target_language = "id"

[sources.dubbing]
target_language = "id"

[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        assert!(
            bad_target.validate().is_empty(),
            "{:?}",
            bad_target.validate()
        );
        let mut bad = bad_target.clone();
        if let crate::SourceKind::Speech(speech) = &mut bad.sources[1].kind {
            speech.source = "missing".into();
        }
        let issues = bad.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.speech.source")
                    && i.message.contains("not a source")),
            "{issues:?}"
        );
    }

    #[test]
    fn speech_languages_autodetect_and_separate_container_embed_flags_round_trip() {
        let setup = crate::Setup::from_toml(
            r#"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
source_language = "auto"
[sources.subtitles]
target_language = "id"
embed_stream_container = true
embed_record_container = false
embed_file = true
[sources.dubbing]
target_language = "en"
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());
        let crate::SourceKind::Speech(speech) = &setup.sources[1].kind else {
            panic!("speech");
        };
        assert_eq!(speech.source_language, crate::SpeechLanguage::Auto);
        assert_eq!(speech.source_language.code(), "auto");
        assert_eq!(speech.source_language.language(), None);
        let subtitles = speech.subtitles_settings().unwrap();
        assert!(subtitles.embed_stream_container);
        assert!(!subtitles.embed_record_container);
        assert!(subtitles.embed_file);
        assert_eq!(subtitles.source_language, crate::SpeechLanguage::Auto);
        let value = serde_json::to_value(speech).unwrap();
        assert_eq!(value["source_language"], "auto");
        assert_eq!(value["subtitles"]["embed_stream_container"], true);
        assert_eq!(value["subtitles"]["embed_record_container"], false);
        let round_trip: crate::SpeechSource = serde_json::from_value(value).unwrap();
        assert_eq!(&round_trip, speech);
        assert_eq!(
            crate::SpeechLanguage::default(),
            crate::SpeechLanguage::Auto
        );
        assert_eq!(
            crate::SubtitlesLanguage::parse_code("id"),
            Some(crate::SubtitlesLanguage::Indonesian)
        );
    }

    #[test]
    fn speaker_slots_select_caption_keys_and_validate() {
        let cue = SubtitleCue {
            source: "speech".into(),
            filter: "speech".into(),
            language: SubtitlesLanguage::English,
            speaker: Some(2),
            start_ms: 0,
            end_ms: 500,
            speech_end_ms: None,
            text: "Hello".into(),
            state: SubtitleCueState::Final,
            delay_ms: 0,
            translated: false,
            published_ms: None,
            stage_ms: None,
        };
        assert_eq!(cue.data_key(), "caption.speech.s2.en");
        let source: crate::SubtitlesSource =
            toml::from_str("source = \"speech\"\nlanguage = \"en\"\nspeaker = 2").unwrap();
        assert_eq!(source.data_key(), "caption.speech.s2.en");
        assert!(source.text_source().data.is_none());
        let source: crate::SubtitlesSource =
            toml::from_str("source = \"speech\"\nlanguage = \"en\"\nspeaker = 2\nburn_in = true")
                .unwrap();
        assert_eq!(
            source.text_source().data.as_deref(),
            Some("caption.speech.s2.en")
        );

        let valid = subtitle_setup(
            "diarize = true\nspeaker_count = 2\ndiarizer_threshold = 0.45\n[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"speech\"\nlanguage = \"id\"\nspeaker = 2",
        );
        assert!(valid.validate().is_empty(), "{:?}", valid.validate());

        let not_diarized = subtitle_setup(
            "[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"speech\"\nlanguage = \"id\"\nspeaker = 1",
        );
        let issues = not_diarized.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.captions.speaker" && i.message.contains("diarize")),
            "{issues:?}"
        );

        let too_high = subtitle_setup(
            "diarize = true\nspeaker_count = 1\n[sources.subtitles]\ntarget_language = \"id\"",
            "source = \"speech\"\nlanguage = \"id\"\nspeaker = 2",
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
[[sources]]
id = "dub-a"
kind = "speech"
source = "mic"
diarize = true
speaker_count = 2
diarizer_threshold = 0.45
[sources.dubbing]
speaker = 1
[[sources]]
id = "dub-b"
kind = "speech"
source = "mic"
diarize = true
speaker_count = 2
[sources.dubbing]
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
[[sources]]
id = "dub-a"
kind = "speech"
source = "mic"
diarize = false
speaker_count = 1
diarizer_threshold = 1.5
[sources.dubbing]
speaker = 1
[[sources]]
id = "dub-b"
kind = "speech"
source = "mic"
diarize = true
speaker_count = 1
[sources.dubbing]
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
                .any(|i| i.path.ends_with("sources.dub-a.dubbing.speaker")
                    && i.message.contains("diarize")),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.dub-a.diarizer_threshold")),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.dub-b.dubbing.speaker")
                    && i.message.contains("exceeds")),
            "{issues:?}"
        );
    }

    #[test]
    fn active_speaker_focus_requires_a_diarizing_speech_source() {
        let setup = crate::Setup::from_toml(
            r##"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "face"
kind = "color"
color = "#162033"
filters = [{ id = "dim", kind = "color_correction", focus_speaker = 1, focus_source = "speech" }]
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
diarize = true
speaker_count = 2
[sources.subtitles]
target_language = "en"
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"##,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());

        let mut wrong = setup.clone();
        if let crate::SourceKind::Speech(speech) = &mut wrong.sources[2].kind {
            speech.diarize = false;
        }
        let issues = wrong.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.face.filters[0].focus_source")),
            "{issues:?}"
        );

        let mut wrong_target = setup;
        if let crate::SourceKind::Speech(speech) = &mut wrong_target.sources[2].kind {
            speech.subtitles = None;
            speech.dubbing = None;
        }
        let issues = wrong_target.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with("sources.speech.subtitles")),
            "{issues:?}"
        );
    }

    #[test]
    fn audio_spectrum_source_validates_audio_reference_and_layers() {
        let setup = crate::Setup::from_toml(
            r##"
version = 1
name = "t"
canvas = { width = 1280, height = 720, fps = 30 }
[[sources]]
id = "mic"
kind = "tone"
[[sources]]
id = "spectrum"
kind = "audio_spectrum"
audio_source = "mic"
width = 800
height = 800
spectra = [
  { style = "circular", bars = 64, inner_radius = 0.5, bar_length = 0.4, bar_width = 0.5, glow = 0.6, color_low = "#6cc5ff", color_high = "#b388ff", opacity = 0.9 },
  { style = "mirrored", bars = 32, bar_length = 0.2 },
]
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"##,
        )
        .unwrap();
        assert!(setup.validate().is_empty(), "{:?}", setup.validate());

        let mut bad = setup.clone();
        if let crate::SourceKind::AudioSpectrum(spectrum) = &mut bad.sources[1].kind {
            spectrum.audio_source = "missing".into();
            spectrum.spectra[0].bars = 4;
            spectrum.spectra[0].opacity = 2.0;
            spectrum.spectra[1].style = crate::AudioSpectrumStyle::Wave;
        }
        let issues = bad.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with(".audio_source") && i.message.contains("not a source")),
            "{issues:?}"
        );
        assert!(
            issues.iter().any(|i| i.path.ends_with(".spectra[0].bars")),
            "{issues:?}"
        );
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with(".spectra[0].opacity")),
            "{issues:?}"
        );
        let mut program = setup;
        if let crate::SourceKind::AudioSpectrum(spectrum) = &mut program.sources[1].kind {
            spectrum.audio_source = "program".into();
            spectrum.spectra.clear();
        }
        let issues = program.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path.ends_with(".spectra") && i.message.contains("at least one")),
            "{issues:?}"
        );
    }

    #[test]
    fn english_only_models_reject_indonesian_outputs() {
        let setup = subtitle_setup(
            "source_language = \"id\"\nasr_engine = \"peel\"\n[sources.subtitles]\ntarget_language = \"none\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = setup.validate();
        assert!(
            issues.iter().any(
                |i| i.path == "sources.speech.asr_engine" && i.message.contains("English only")
            ),
            "{issues:?}"
        );
        let kirinki = subtitle_setup(
            "source_language = \"id\"\nasr_engine = \"kirinki\"\n[sources.subtitles]\ntarget_language = \"none\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = kirinki.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.speech.asr_engine"
                && i.message.contains("Kirinki-110M understands English only")),
            "{issues:?}"
        );
        let cohere = subtitle_setup(
            "source_language = \"id\"\nasr_engine = \"cohere\"\n[sources.subtitles]\ntarget_language = \"none\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = cohere.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.speech.asr_engine"
                && i.message
                    .contains("Cohere Transcribe 2.0 Nano does not support Indonesian")),
            "{issues:?}"
        );
        let parakeet = subtitle_setup(
            "source_language = \"id\"\nasr_engine = \"parakeet\"\n[sources.subtitles]\ntarget_language = \"none\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = parakeet.validate();
        assert!(
            issues.iter().any(|i| i.path == "sources.speech.asr_engine"
                && i.message
                    .contains("Parakeet Ultra covers 25 European languages")),
            "{issues:?}"
        );
        let dubbing = subtitle_setup(
            "source_language = \"en\"\n[sources.dubbing]\ntarget_language = \"id\"\ntts_engine = \"echo_air\"\nvoice = \"default\"",
            "source = \"speech\"\nlanguage = \"id\"",
        );
        let issues = dubbing.validate();
        assert!(
            issues
                .iter()
                .any(|i| i.path == "sources.speech.dubbing.tts_engine"
                    && i.message.contains("Echo-Air speaks English only")),
            "{issues:?}"
        );
    }
}

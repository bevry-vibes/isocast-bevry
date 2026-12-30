//! Subtitle outputs written alongside finished recordings: SRT sidecar
//! files and embedded tx3g timed-text tracks in MOV/MP4 movies.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use isocast_mux::timed_text::{TimedTextTrack, embed_timed_text_tracks};
use isocast_protocol::manifest::{Pause, SessionManifest};
use isocast_protocol::{
    Setup, SourceKind, SubtitleCue, SubtitleCueState, SubtitlesLanguage, SubtitlesTargetLanguage,
};

use crate::speech::CueStore;

#[derive(Clone)]
struct Pipeline {
    /// Underlying audio source, matched to its ISO file.
    source: String,
    /// Audio Subtitles & Dubbing source id, matched to cue.source.
    pipeline: String,
    languages: Vec<SubtitlesLanguage>,
    embed_file: bool,
    embed_record_container: bool,
}

impl Pipeline {
    fn covers(&self, source: &str, language: SubtitlesLanguage) -> bool {
        self.pipeline == source && self.languages.contains(&language)
    }
}

fn pipelines(setup: &Setup) -> Vec<Pipeline> {
    let mut out = Vec::new();
    for source in &setup.sources {
        let SourceKind::Speech(speech) = &source.kind else {
            continue;
        };
        let Some(settings) = speech.subtitles_settings() else {
            continue;
        };
        if !settings.embed_file && !settings.embed_record_container {
            continue;
        }
        let mut languages: Vec<SubtitlesLanguage> = match settings.source_language.language() {
            Some(language) => vec![language],
            None => vec![SubtitlesLanguage::English, SubtitlesLanguage::Indonesian],
        };
        let target = match settings.target_language {
            SubtitlesTargetLanguage::None => None,
            SubtitlesTargetLanguage::English => Some(SubtitlesLanguage::English),
            SubtitlesTargetLanguage::Indonesian => Some(SubtitlesLanguage::Indonesian),
        };
        if let Some(target) = target
            && !languages.contains(&target)
        {
            languages.push(target);
        }
        out.push(Pipeline {
            source: speech.source.clone(),
            pipeline: source.id.clone(),
            languages,
            embed_file: settings.embed_file,
            embed_record_container: settings.embed_record_container,
        });
    }
    out
}

fn timestamp(ms: u64) -> String {
    let millis = ms % 1000;
    let total_seconds = ms / 1000;
    let seconds = total_seconds % 60;
    let total_minutes = total_seconds / 60;
    let minutes = total_minutes % 60;
    let hours = total_minutes / 60;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

/// Format cues as SubRip (.srt).
pub fn format_srt(cues: &[(u64, u64, String)]) -> String {
    let mut out = String::new();
    for (index, (start, end, text)) in cues.iter().enumerate() {
        if text.trim().is_empty() || end <= start {
            continue;
        }
        out.push_str(&format!("{}", index + 1));
        out.push('\n');
        out.push_str(&format!("{} --> {}\n", timestamp(*start), timestamp(*end)));
        for line in text.lines() {
            out.push_str(line.trim());
            out.push('\n');
        }
        out.push('\n');
    }
    out
}

/// Map a raw take-local time in seconds to the saved timeline by removing
/// paused spans.
pub fn map_pause(raw: f64, pauses: &[Pause]) -> f64 {
    let mut cut = 0.0;
    for pause in pauses {
        if raw <= pause.start_seconds {
            continue;
        }
        let end = pause.end_seconds.unwrap_or(raw);
        cut += (raw.min(end) - pause.start_seconds).max(0.0);
    }
    (raw - cut).max(0.0)
}

/// The sidecar path for a recording file with one language: `stem.srt`.
pub fn sidecar_path(recording: &Path, languages: &[SubtitlesLanguage]) -> PathBuf {
    let stem = recording
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = recording.parent().unwrap_or_else(|| Path::new("."));
    if languages.len() <= 1 {
        parent.join(format!("{stem}.srt"))
    } else {
        parent.join(format!(
            "{stem}.{}.srt",
            languages.first().map(|l| l.code()).unwrap_or("und")
        ))
    }
}

fn sidecar_path_for(recording: &Path, language: SubtitlesLanguage) -> PathBuf {
    let stem = recording
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = recording.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{stem}.{}.srt", language.code()))
}

fn languages_of(pipelines: &[&Pipeline]) -> Vec<SubtitlesLanguage> {
    let mut languages = Vec::new();
    for pipeline in pipelines {
        for language in &pipeline.languages {
            if !languages.contains(language) {
                languages.push(*language);
            }
        }
    }
    languages
}

fn cues_for_language(
    all_cues: &[SubtitleCue],
    matching: &[&Pipeline],
    language: SubtitlesLanguage,
    take_start_ms: i64,
    pauses: &[Pause],
    duration: f64,
    program_delay_ms: u64,
) -> Vec<(u64, u64, String)> {
    let mut cues: Vec<(u64, u64, String)> = Vec::new();
    let mut seen = HashSet::new();
    for cue in all_cues {
        if cue.state != SubtitleCueState::Final || cue.language != language {
            continue;
        }
        if !matching
            .iter()
            .any(|pipeline| pipeline.covers(&cue.source, language))
        {
            continue;
        }
        if cue.text.trim().is_empty() {
            continue;
        }
        let key = (cue.start_ms, cue.end_ms, cue.text.clone());
        if !seen.insert(key) {
            continue;
        }
        let raw_start =
            (cue.start_ms.saturating_add(program_delay_ms) as f64 - take_start_ms as f64) / 1000.0;
        // Timed-text outputs match the speech itself, not the longer live
        // display hold that keeps a late final cue readable on screen.
        let cue_end = cue.speech_end_ms.unwrap_or(cue.end_ms);
        let raw_end =
            (cue_end.saturating_add(program_delay_ms) as f64 - take_start_ms as f64) / 1000.0;
        let start = map_pause(raw_start.max(0.0), pauses);
        let end = map_pause(raw_end.max(0.0), pauses);
        if end <= 0.0 || start >= duration {
            continue;
        }
        let start_ms = (start.min(duration) * 1000.0).round() as u64;
        let end_ms = (end.min(duration) * 1000.0).round() as u64;
        if end_ms <= start_ms {
            continue;
        }
        cues.push((start_ms, end_ms, cue.text.clone()));
    }
    cues.sort_by_key(|(start, ..)| *start);
    // Avoid overlapping cues in the sidecar and embedded track.
    for i in 1..cues.len() {
        let previous_end = cues[i - 1].1;
        if cues[i].0 < previous_end {
            cues[i - 1].1 = cues[i].0;
        }
    }
    cues.retain(|(start, end, _)| end > start);
    cues
}

/// Files written by one finished take.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SubtitleOutputs {
    pub sidecars: Vec<PathBuf>,
    /// Recording path and the language tags added to its container.
    pub embedded: Vec<(PathBuf, Vec<String>)>,
    pub warnings: Vec<String>,
}

fn supports_timed_text(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("mov")
                || extension.eq_ignore_ascii_case("mp4")
                || extension.eq_ignore_ascii_case("m4v")
        })
}

/// Write every enabled `subtitles` filter output for each finished file of
/// `manifest`: SRT sidecars when `embed_file` is set and a tx3g timed-text
/// track inside MOV/MP4 movies when `embed_record_container` is set.
pub fn write_outputs(
    folder: &Path,
    manifest: &SessionManifest,
    setup: &Setup,
    cues: &CueStore,
    engine_epoch_ns: i64,
) -> anyhow::Result<SubtitleOutputs> {
    let mut outputs = SubtitleOutputs::default();
    let pipelines = pipelines(setup);
    if pipelines.is_empty() || engine_epoch_ns == i64::MIN {
        return Ok(outputs);
    }
    let all_cues = cues.cues();
    let take_start_ms = (manifest.host_time_ns - engine_epoch_ns) / 1_000_000;
    for file in &manifest.files {
        let Some(duration) = file.duration_seconds else {
            continue;
        };
        if duration <= 0.0 {
            continue;
        }
        let is_program = file.source == isocast_protocol::PROGRAM || file.kind == "program";
        let program_delay_ms = if is_program {
            u64::from(setup.stream_delay_ms())
        } else {
            0
        };
        let matching: Vec<&Pipeline> = pipelines
            .iter()
            .filter(|pipeline| is_program || pipeline.source == file.source)
            .collect();
        if matching.is_empty() {
            continue;
        }
        let recording = folder.join(&file.path);

        let sidecar_pipelines: Vec<&Pipeline> = matching
            .iter()
            .copied()
            .filter(|pipeline| pipeline.embed_file)
            .collect();
        let sidecar_languages = languages_of(&sidecar_pipelines);
        for language in &sidecar_languages {
            let language = *language;
            let cues_for_language = cues_for_language(
                &all_cues,
                &sidecar_pipelines,
                language,
                take_start_ms,
                &manifest.pauses,
                duration,
                program_delay_ms,
            );
            if cues_for_language.is_empty() {
                continue;
            }
            let path = if sidecar_languages.len() > 1 {
                sidecar_path_for(&recording, language)
            } else {
                sidecar_path(&recording, &[language])
            };
            let body = format_srt(&cues_for_language);
            let partial = path.with_extension("srt.part");
            std::fs::write(&partial, body)?;
            std::fs::rename(&partial, &path)?;
            outputs.sidecars.push(path);
        }

        let container_pipelines: Vec<&Pipeline> = matching
            .iter()
            .copied()
            .filter(|pipeline| pipeline.embed_record_container)
            .collect();
        let container_languages = languages_of(&container_pipelines);
        if container_languages.is_empty() {
            continue;
        }
        if !supports_timed_text(&recording) {
            outputs.warnings.push(format!(
                "subtitles: {} is not a MOV or MP4 file; container subtitles were skipped",
                recording.display()
            ));
            continue;
        }
        let mut tracks = Vec::new();
        for language in &container_languages {
            let language = *language;
            let cues_for_language = cues_for_language(
                &all_cues,
                &container_pipelines,
                language,
                take_start_ms,
                &manifest.pauses,
                duration,
                program_delay_ms,
            );
            if cues_for_language.is_empty() {
                continue;
            }
            tracks.push(TimedTextTrack {
                language: language.code().to_string(),
                cues: cues_for_language,
            });
        }
        if tracks.is_empty() {
            continue;
        }
        match embed_timed_text_tracks(&recording, &tracks) {
            Ok(added) if !added.is_empty() => {
                outputs.embedded.push((recording, added));
            }
            Ok(_) => {}
            Err(error) => outputs.warnings.push(format!(
                "subtitles: could not embed timed text in {}: {error:#}",
                recording.display()
            )),
        }
    }
    Ok(outputs)
}

/// Group cues by language for status/preview: (language code, count).
pub fn cue_counts(cues: &[SubtitleCue]) -> std::collections::BTreeMap<&'static str, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for cue in cues {
        *counts.entry(cue.language.code()).or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use isocast_protocol::manifest::{MANIFEST_VERSION, ManifestFile, SessionStatus};
    use isocast_protocol::{SubtitleCue, SubtitleCueState};

    fn setup(target: &str, embed_file: bool, embed_record_container: bool) -> Setup {
        let mut setup = Setup::from_toml(
            r##"
version = 1
name = "Subtitles test"
[canvas]
width = 640
height = 360
fps = 30
[[sources]]
id = "mic"
kind = "media"
files = ["missing.wav"]
[[sources]]
id = "speech"
kind = "speech"
source = "mic"
source_language = "en"

[sources.subtitles]
target_language = "id"
embed_file = false
embed_record_container = false
[[scenes]]
id = "main"
items = []
[recording]
folder = "."
[recording.program]
enabled = false
encoder = { codec = "h264", quality = 70 }
"##,
        )
        .unwrap();
        if let isocast_protocol::SourceKind::Speech(speech) = &mut setup.sources[1].kind
            && let Some(settings) = &mut speech.subtitles
        {
            settings.target_language = match target {
                "none" => SubtitlesTargetLanguage::None,
                "en" => SubtitlesTargetLanguage::English,
                _ => SubtitlesTargetLanguage::Indonesian,
            };
            settings.embed_file = embed_file;
            settings.embed_record_container = embed_record_container;
        }
        setup
    }

    fn manifest(path: &str, duration: f64, pauses: Vec<Pause>) -> SessionManifest {
        SessionManifest {
            version: MANIFEST_VERSION,
            setup: "Subtitles test".into(),
            status: SessionStatus::Complete,
            started_at: "2026-12-24T12:00:00.000Z".into(),
            host_time_ns: 1_000_000_000,
            duration_seconds: Some(duration),
            files: vec![ManifestFile {
                path: path.into(),
                part: None,
                source: isocast_protocol::PROGRAM.into(),
                kind: "program".into(),
                width: 640,
                height: 360,
                fps: 30,
                audio: Vec::new(),
                start_offset_seconds: Some(0.0),
                duration_seconds: Some(duration),
                frames: Some((duration * 30.0) as u64),
                frames_captured: None,
                repeated_frames: Some(0),
                dropped_frames: Some(0),
                audio_dropouts: Some(0),
                audio_stops: Vec::new(),
                encoder: None,
            }],
            video_recovery: None,
            markers: Vec::new(),
            scenes: Vec::new(),
            vertical_scenes: Vec::new(),
            canvas_scenes: Default::default(),
            covers: Vec::new(),
            zooms: Vec::new(),
            pointer: None,
            pauses,
            warnings: Vec::new(),
            errors: Vec::new(),
            cameras: Default::default(),
        }
    }

    fn cue(start_ms: u64, end_ms: u64, language: SubtitlesLanguage, text: &str) -> SubtitleCue {
        SubtitleCue {
            source: "speech".into(),
            filter: "speech".into(),
            language,
            speaker: None,
            start_ms,
            end_ms,
            speech_end_ms: None,
            text: text.into(),
            state: SubtitleCueState::Final,
            delay_ms: 0,
            translated: false,
            published_ms: None,
            stage_ms: None,
        }
    }

    #[test]
    fn sidecars_are_named_and_pause_mapped_for_multiple_languages() {
        let dir =
            std::env::temp_dir().join(format!("isocast-subtitle-sidecar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let setup = setup("id", true, false);
        let cues = CueStore::new(crate::data::DataStore::new());
        // Engine epoch is zero; the take starts at 1 s. Pause 1.5..2.5 s of
        // the take maps raw 1.0..3.0 s to 1.0..2.0 s.
        cues.publish(cue(2_000, 4_000, SubtitlesLanguage::English, "Hello"), 0);
        cues.publish(cue(2_000, 4_000, SubtitlesLanguage::Indonesian, "Halo"), 0);
        let pauses = vec![Pause {
            start_seconds: 1.5,
            end_seconds: Some(2.5),
            time_seconds: 1.5,
            recoverable_seconds_at_pause: None,
        }];
        let manifest = manifest("program.mov", 5.0, pauses);
        let outputs = write_outputs(&dir, &manifest, &setup, &cues, 0).unwrap();
        assert!(outputs.embedded.is_empty());
        assert_eq!(outputs.sidecars.len(), 2);
        let en = std::fs::read_to_string(dir.join("program.en.srt")).unwrap();
        let id = std::fs::read_to_string(dir.join("program.id.srt")).unwrap();
        assert!(en.contains("00:00:01,000 --> 00:00:02,000\nHello"));
        assert!(id.contains("00:00:01,000 --> 00:00:02,000\nHalo"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn none_target_writes_only_the_source_language() {
        let dir =
            std::env::temp_dir().join(format!("isocast-subtitle-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let setup = setup("none", true, false);
        let cues = CueStore::new(crate::data::DataStore::new());
        cues.publish(cue(1_000, 2_000, SubtitlesLanguage::English, "Hello"), 0);
        let outputs = write_outputs(
            &dir,
            &manifest("program.mov", 5.0, Vec::new()),
            &setup,
            &cues,
            0,
        )
        .unwrap();
        assert_eq!(outputs.sidecars, vec![dir.join("program.srt")]);
        let text = std::fs::read_to_string(dir.join("program.srt")).unwrap();
        assert!(text.contains("00:00:00,000 --> 00:00:01,000\nHello"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn program_delay_shifts_program_sidecar_and_artifacts_but_not_iso_sidecars() {
        let dir =
            std::env::temp_dir().join(format!("isocast-subtitle-delay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut setup = setup("en", true, false);
        setup.stream = Some(
            serde_json::from_value(serde_json::json!({
                "service": "custom",
                "server": "rtmp://localhost/live",
                "delay_ms": 2000
            }))
            .unwrap(),
        );
        let cues = CueStore::new(crate::data::DataStore::new());
        cues.publish(cue(1_000, 2_000, SubtitlesLanguage::English, "Hello"), 0);
        let mut manifest = manifest("program.mov", 5.0, Vec::new());
        let mut iso = manifest.files[0].clone();
        iso.path = "mic.mov".into();
        iso.source = "mic".into();
        iso.kind = "iso".into();
        manifest.files.push(iso);
        let outputs = write_outputs(&dir, &manifest, &setup, &cues, 0).unwrap();
        assert_eq!(outputs.sidecars.len(), 2);
        let text = std::fs::read_to_string(dir.join("program.srt")).unwrap();
        assert!(
            text.contains("00:00:02,000 --> 00:00:03,000\nHello"),
            "{text}"
        );
        let iso_text = std::fs::read_to_string(dir.join("mic.srt")).unwrap();
        assert!(
            iso_text.contains("00:00:00,000 --> 00:00:01,000\nHello"),
            "{iso_text}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(setup.stream_delay_ms(), 2_000);
    }

    #[test]
    fn timed_text_ends_at_the_speech_not_the_live_display_hold() {
        let dir =
            std::env::temp_dir().join(format!("isocast-subtitle-speechend-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let setup = setup("en", true, false);
        let cues = CueStore::new(crate::data::DataStore::new());
        let mut cue = cue(1_000, 4_500, SubtitlesLanguage::English, "Hello");
        cue.speech_end_ms = Some(2_250);
        cues.publish(cue, 2_500);
        let outputs = write_outputs(
            &dir,
            &manifest("program.mov", 5.0, Vec::new()),
            &setup,
            &cues,
            0,
        )
        .unwrap();
        assert_eq!(outputs.sidecars.len(), 1);
        let text = std::fs::read_to_string(dir.join("program.srt")).unwrap();
        assert!(
            text.contains("00:00:00,000 --> 00:00:01,250\nHello"),
            "{text}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn embed_record_container_adds_timed_text_tracks_to_a_finished_movie() {
        use isocast_mux::mp4::{FragmentTrack, Track, TrackKind, Writer, aac_sample_entry};
        use isocast_protocol::Container;
        use std::time::SystemTime;

        let dir =
            std::env::temp_dir().join(format!("isocast-subtitle-embed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("program.mov");
        let mut writer = Writer::create(&path, Container::Mov, SystemTime::now()).unwrap();
        writer
            .set_tracks(vec![Track {
                kind: TrackKind::Audio {
                    channels: 2,
                    sample_rate: 48_000,
                },
                timescale: 48_000,
                skip: 0,
                fragment_shift: 0,
                sample_entry: aac_sample_entry(Container::Mov, 2, 48_000).unwrap(),
            }])
            .unwrap();
        writer
            .write_fragment(&[FragmentTrack {
                samples: &[(1, 0, 24_000, true)],
                data: &[0],
            }])
            .unwrap();
        writer.finish().unwrap();

        let setup = setup("en", false, true);
        let cues = CueStore::new(crate::data::DataStore::new());
        cues.publish(cue(1_000, 2_000, SubtitlesLanguage::English, "Hello"), 0);
        let outputs = write_outputs(
            &dir,
            &manifest("program.mov", 5.0, Vec::new()),
            &setup,
            &cues,
            0,
        )
        .unwrap();
        assert!(outputs.sidecars.is_empty());
        assert_eq!(outputs.embedded.len(), 1);
        assert_eq!(outputs.embedded[0].0, path);
        assert_eq!(outputs.embedded[0].1, vec!["en".to_string()]);
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"tx3g"));
        assert!(bytes.windows(5).any(|w| w == b"Hello"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn srt_timestamps_and_blocks_format() {
        let text = format_srt(&[
            (0, 1500, "Hello".into()),
            (3_725_004, 3_725_999, "World\nagain".into()),
        ]);
        assert!(text.contains("00:00:00,000 --> 00:00:01,500\nHello\n"));
        assert!(text.contains("01:02:05,004 --> 01:02:05,999\nWorld\nagain\n"));
    }

    #[test]
    fn pause_mapping_subtracts_paused_spans() {
        let pauses = vec![Pause {
            start_seconds: 2.0,
            end_seconds: Some(4.0),
            time_seconds: 2.0,
            recoverable_seconds_at_pause: None,
        }];
        assert_eq!(map_pause(1.0, &pauses), 1.0);
        assert_eq!(map_pause(3.0, &pauses), 2.0);
        assert_eq!(map_pause(5.0, &pauses), 3.0);
    }

    #[test]
    fn sidecar_names_use_language_suffixes_only_for_multi_language() {
        let recording = Path::new("/tmp/show.mov");
        assert_eq!(
            sidecar_path(recording, &[SubtitlesLanguage::English]),
            PathBuf::from("/tmp/show.srt")
        );
        assert_eq!(
            sidecar_path_for(recording, SubtitlesLanguage::Indonesian),
            PathBuf::from("/tmp/show.id.srt")
        );
    }

    #[test]
    fn speech_artifacts_persist_pause_mapped_cues_and_dub_clips() {
        let dir =
            std::env::temp_dir().join(format!("isocast-speech-artifacts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let setup = setup("en", false, false);
        let cues = CueStore::new(crate::data::DataStore::new());
        let mut cue = cue(2_000, 4_500, SubtitlesLanguage::English, "Hello aligned");
        cue.speech_end_ms = Some(3_000);
        cues.publish(cue, 0);
        let pauses = vec![Pause {
            start_seconds: 1.5,
            end_seconds: Some(2.5),
            time_seconds: 1.5,
            recoverable_seconds_at_pause: None,
        }];
        let manifest = manifest("program.mov", 5.0, pauses);
        let clip = crate::dub::DubClip {
            track_id: "dub:mic:speech".into(),
            source: "mic".into(),
            pipeline: "speech".into(),
            target_language: "id".into(),
            engine: "arbo".into(),
            voice: "nina".into(),
            speech_start_ms: 2_000,
            speech_end_ms: 3_000,
            playback_start_ms: None,
            audio_ms: 1_000,
            synth_ms: 50,
            samples: vec![0.25; 48_000],
            text: "Halo".into(),
        };
        let paths = write_speech_artifacts(&dir, &manifest, &setup, &cues, &[clip], 0).unwrap();
        assert_eq!(paths, vec![dir.join("program.speech.json")]);
        let artifacts: SpeechArtifacts =
            serde_json::from_slice(&std::fs::read(&paths[0]).unwrap()).unwrap();
        assert_eq!(artifacts.cues.len(), 1);
        assert_eq!(artifacts.cues[0].start_ms, 1_000);
        assert_eq!(artifacts.cues[0].end_ms, 1_500);
        assert_eq!(artifacts.dub_clips.len(), 1);
        assert_eq!(artifacts.dub_clips[0].speech_start_ms, 1_000);
        assert_eq!(artifacts.dub_clips[0].language, "id");
        assert!(dir.join(&artifacts.dub_clips[0].file).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// One take-local caption cue persisted in a speech artifact file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpeechArtifactCue {
    pub source: String,
    pub pipeline: String,
    pub language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub speech_end_ms: u64,
    pub text: String,
    #[serde(default)]
    pub translated: bool,
}

/// One take-local synthesized dub clip persisted for offline VOD export.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpeechArtifactClip {
    pub track_id: String,
    pub source: String,
    pub pipeline: String,
    pub language: String,
    pub engine: String,
    pub voice: String,
    pub speech_start_ms: u64,
    pub speech_end_ms: u64,
    pub duration_ms: u64,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playback_start_ms: Option<u64>,
}

fn artifact_version() -> u32 {
    1
}

/// Speech artifacts written beside a finished program recording, used by the
/// offline VOD renderer to place captions and dub clips at speech time.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SpeechArtifacts {
    #[serde(default = "artifact_version")]
    pub version: u32,
    pub take_duration_ms: u64,
    #[serde(default)]
    pub cues: Vec<SpeechArtifactCue>,
    #[serde(default)]
    pub dub_clips: Vec<SpeechArtifactClip>,
}

impl Default for SpeechArtifacts {
    fn default() -> Self {
        Self {
            version: artifact_version(),
            take_duration_ms: 0,
            cues: Vec::new(),
            dub_clips: Vec::new(),
        }
    }
}

fn artifact_pipelines(setup: &Setup) -> Vec<Pipeline> {
    let mut out = Vec::new();
    for source in &setup.sources {
        let SourceKind::Speech(speech) = &source.kind else {
            continue;
        };
        let Some(settings) = speech.subtitles_settings() else {
            continue;
        };
        let mut languages: Vec<SubtitlesLanguage> = match settings.source_language.language() {
            Some(language) => vec![language],
            None => vec![SubtitlesLanguage::English, SubtitlesLanguage::Indonesian],
        };
        let target = match settings.target_language {
            SubtitlesTargetLanguage::None => None,
            SubtitlesTargetLanguage::English => Some(SubtitlesLanguage::English),
            SubtitlesTargetLanguage::Indonesian => Some(SubtitlesLanguage::Indonesian),
        };
        if let Some(target) = target
            && !languages.contains(&target)
        {
            languages.push(target);
        }
        out.push(Pipeline {
            source: speech.source.clone(),
            pipeline: source.id.clone(),
            languages,
            embed_file: true,
            embed_record_container: true,
        });
    }
    out
}

/// Persist a take's final cues with speech start/end timestamps and its
/// synthesized dub clips as WAV files beside the program recording. Returns
/// the artifact paths written.
pub fn write_speech_artifacts(
    folder: &Path,
    manifest: &SessionManifest,
    setup: &Setup,
    cues: &CueStore,
    clips: &[crate::dub::DubClip],
    engine_epoch_ns: i64,
) -> anyhow::Result<Vec<PathBuf>> {
    let mut written = Vec::new();
    if engine_epoch_ns == i64::MIN {
        return Ok(written);
    }
    let pipelines = artifact_pipelines(setup);
    let all_cues = cues.cues();
    let take_start_ms = (manifest.host_time_ns - engine_epoch_ns) / 1_000_000;
    let program_delay_ms = u64::from(setup.stream_delay_ms());
    for file in &manifest.files {
        if file.source != isocast_protocol::PROGRAM && file.kind != "program" {
            continue;
        }
        let Some(duration) = file.duration_seconds else {
            continue;
        };
        if duration <= 0.0 {
            continue;
        }
        let recording = folder.join(&file.path);
        let stem = recording
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let clip_dir = recording.with_extension("dub");
        let mut artifact = SpeechArtifacts {
            take_duration_ms: (duration * 1000.0).round() as u64,
            ..Default::default()
        };
        let mut seen = HashSet::new();
        for cue in &all_cues {
            if cue.state != SubtitleCueState::Final || cue.text.trim().is_empty() {
                continue;
            }
            if !pipelines
                .iter()
                .any(|pipeline| pipeline.covers(&cue.source, cue.language))
            {
                continue;
            }
            let raw_start = (cue.start_ms.saturating_add(program_delay_ms) as f64
                - take_start_ms as f64)
                / 1000.0;
            let cue_end = cue.speech_end_ms.unwrap_or(cue.end_ms);
            let raw_end =
                (cue_end.saturating_add(program_delay_ms) as f64 - take_start_ms as f64) / 1000.0;
            let start = map_pause(raw_start.max(0.0), &manifest.pauses);
            let end = map_pause(raw_end.max(0.0), &manifest.pauses);
            if end <= 0.0 || start >= duration {
                continue;
            }
            let start_ms = (start.min(duration) * 1000.0).round() as u64;
            let end_ms = (end.min(duration) * 1000.0).round() as u64;
            if end_ms <= start_ms {
                continue;
            }
            if !seen.insert((
                cue.source.clone(),
                cue.language,
                cue.speaker,
                start_ms,
                end_ms,
                cue.text.clone(),
            )) {
                continue;
            }
            artifact.cues.push(SpeechArtifactCue {
                source: pipelines
                    .iter()
                    .find(|pipeline| pipeline.pipeline == cue.source)
                    .map(|pipeline| pipeline.source.clone())
                    .unwrap_or_default(),
                pipeline: cue.source.clone(),
                language: cue.language.code().to_string(),
                speaker: cue.speaker,
                start_ms,
                end_ms,
                speech_end_ms: end_ms,
                text: cue.text.clone(),
                translated: cue.translated,
            });
        }
        artifact
            .cues
            .sort_by_key(|cue| (cue.start_ms, cue.pipeline.clone()));
        for (index, clip) in clips.iter().enumerate() {
            if !clips_overlap_take(
                clip,
                take_start_ms,
                duration,
                &manifest.pauses,
                program_delay_ms,
            ) {
                continue;
            }
            let start_seconds = map_pause(
                ((clip.speech_start_ms.saturating_add(program_delay_ms) as f64
                    - take_start_ms as f64)
                    / 1000.0)
                    .max(0.0),
                &manifest.pauses,
            );
            let end_seconds = map_pause(
                ((clip.speech_end_ms.saturating_add(program_delay_ms) as f64
                    - take_start_ms as f64)
                    / 1000.0)
                    .max(0.0),
                &manifest.pauses,
            );
            let start_ms = (start_seconds.min(duration) * 1000.0).round() as u64;
            let end_ms = (end_seconds.min(duration) * 1000.0).round() as u64;
            if end_ms < start_ms {
                continue;
            }
            std::fs::create_dir_all(&clip_dir)?;
            let filename = format!("{stem}-{index:03}.wav");
            let clip_path = clip_dir.join(&filename);
            isocast_speech::write_wav_mono(&clip_path, 48_000, &clip.samples)?;
            let relative = clip_path
                .strip_prefix(folder)
                .unwrap_or(&clip_path)
                .to_string_lossy()
                .replace('\\', "/");
            artifact.dub_clips.push(SpeechArtifactClip {
                track_id: clip.track_id.clone(),
                source: clip.source.clone(),
                pipeline: clip.pipeline.clone(),
                language: clip.target_language.clone(),
                engine: clip.engine.clone(),
                voice: clip.voice.clone(),
                speech_start_ms: start_ms,
                speech_end_ms: end_ms.max(start_ms),
                duration_ms: clip.audio_ms,
                file: relative,
                playback_start_ms: clip.playback_start_ms,
            });
        }
        if artifact.cues.is_empty() && artifact.dub_clips.is_empty() {
            continue;
        }
        let path = recording.with_extension("speech.json");
        let partial = path.with_extension("speech.json.part");
        std::fs::write(&partial, serde_json::to_vec_pretty(&artifact)?)?;
        std::fs::rename(&partial, &path)?;
        written.push(path);
    }
    Ok(written)
}

fn clips_overlap_take(
    clip: &crate::dub::DubClip,
    take_start_ms: i64,
    duration: f64,
    pauses: &[Pause],
    program_delay_ms: u64,
) -> bool {
    let start = map_pause(
        ((clip.speech_start_ms.saturating_add(program_delay_ms) as f64 - take_start_ms as f64)
            / 1000.0)
            .max(0.0),
        pauses,
    );
    let end = map_pause(
        ((clip.speech_end_ms.saturating_add(program_delay_ms) as f64 - take_start_ms as f64)
            / 1000.0)
            .max(0.0),
        pauses,
    );
    end > 0.0 && start < duration
}

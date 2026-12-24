//! Subtitle sidecar files written alongside finished recordings.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use isocast_protocol::manifest::{Pause, SessionManifest};
use isocast_protocol::{
    AudioFilterKind, Setup, SubtitleCue, SubtitleCueState, SubtitlesLanguage,
    SubtitlesTargetLanguage,
};

use crate::speech::CueStore;

struct Pipeline {
    source: String,
    filter: String,
    languages: Vec<SubtitlesLanguage>,
}

fn pipelines(setup: &Setup) -> Vec<Pipeline> {
    let mut out = Vec::new();
    for source in &setup.sources {
        for filter in &source.audio_filters {
            if !filter.enabled {
                continue;
            }
            if let AudioFilterKind::Subtitles(settings) = &filter.kind {
                if !settings.embed_file {
                    continue;
                }
                let mut languages = vec![settings.source_language];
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
                    source: source.id.clone(),
                    filter: filter.key().to_string(),
                    languages,
                });
            }
        }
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

/// The sidecar paths for a recording file: `stem.srt` for one language,
/// `stem.<code>.srt` when a pipeline produces several languages.
pub fn sidecar_path(recording: &Path, languages: &[SubtitlesLanguage]) -> PathBuf {
    let stem = recording
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = recording.parent().unwrap_or_else(|| Path::new("."));
    if languages.len() <= 1 {
        parent.join(format!("{stem}.srt"))
    } else {
        // Multiple languages need a suffix per file; callers iterate each.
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

/// Write sidecar SRT files for every finished recording file in `manifest`
/// that matches an enabled `subtitles` filter with `embed_file`.
pub fn write_sidecars(
    folder: &Path,
    manifest: &SessionManifest,
    setup: &Setup,
    cues: &CueStore,
    engine_epoch_ns: i64,
) -> anyhow::Result<Vec<PathBuf>> {
    let pipelines = pipelines(setup);
    if pipelines.is_empty() || engine_epoch_ns == i64::MIN {
        return Ok(Vec::new());
    }
    let all_cues = cues.cues();
    let mut written = Vec::new();
    let take_start_ms = (manifest.host_time_ns - engine_epoch_ns) / 1_000_000;
    for file in &manifest.files {
        let Some(duration) = file.duration_seconds else {
            continue;
        };
        if duration <= 0.0 {
            continue;
        }
        let is_program = file.source == isocast_protocol::PROGRAM;
        let recording = folder.join(&file.path);
        let matching: Vec<&Pipeline> = pipelines
            .iter()
            .filter(|pipeline| is_program || pipeline.source == file.source)
            .collect();
        if matching.is_empty() {
            continue;
        }
        let mut languages: Vec<SubtitlesLanguage> = Vec::new();
        for pipeline in &matching {
            for language in &pipeline.languages {
                if !languages.contains(language) {
                    languages.push(*language);
                }
            }
        }
        let setup_has_several = languages.len() > 1;
        for language in &languages {
            let language = *language;
            let mut cues_for_language: Vec<(u64, u64, String)> = Vec::new();
            let mut seen = HashSet::new();
            for cue in &all_cues {
                if cue.state != SubtitleCueState::Final
                    || cue.language != language
                    || !matching.iter().any(|pipeline| {
                        pipeline.source == cue.source && pipeline.filter == cue.filter
                    })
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
                let raw_start = (cue.start_ms as f64 - take_start_ms as f64) / 1000.0;
                let raw_end = (cue.end_ms as f64 - take_start_ms as f64) / 1000.0;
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
                cues_for_language.push((start_ms, end_ms, cue.text.clone()));
            }
            cues_for_language.sort_by_key(|(start, ..)| *start);
            // Avoid overlapping cues in the sidecar.
            for i in 1..cues_for_language.len() {
                let previous_end = cues_for_language[i - 1].1;
                if cues_for_language[i].0 < previous_end {
                    cues_for_language[i - 1].1 = cues_for_language[i].0;
                }
            }
            cues_for_language.retain(|(start, end, _)| end > start);
            if cues_for_language.is_empty() {
                continue;
            }
            let path = if setup_has_several {
                sidecar_path_for(&recording, language)
            } else {
                sidecar_path(&recording, &languages)
            };
            let body = format_srt(&cues_for_language);
            let partial = path.with_extension("srt.part");
            std::fs::write(&partial, body)?;
            std::fs::rename(&partial, &path)?;
            written.push(path);
        }
    }
    Ok(written)
}

/// Group cues by language for status/preview: (language code, count).
pub fn cue_counts(cues: &[SubtitleCue]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    for cue in cues {
        *counts.entry(cue.language.code()).or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;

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
}

//! Offline VOD export: take a finished recording plus its speech artifacts
//! and produce an audience-aligned export with timed-text subtitle tracks,
//! SRT sidecars and an alternate dub WAV placed at the original speech times.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use isocast_mux::timed_text::{TimedTextTrack, embed_timed_text_tracks};
use isocast_protocol::manifest::SessionManifest;
use isocast_protocol::{PROGRAM, TakeRenderVodParams, VodRendered};

use crate::subtitles::{SpeechArtifacts, format_srt};

/// Find the session manifest from a take folder or manifest path.
fn resolve_manifest(path: &Path) -> Result<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    if path.is_dir() {
        let mut manifests: Vec<PathBuf> = fs::read_dir(path)
            .with_context(|| format!("reading take folder {}", path.display()))?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(".session.json"))
            })
            .collect();
        manifests.sort();
        if let Some(last) = manifests.pop() {
            return Ok(last);
        }
        bail!("no *.session.json manifest found in {}", path.display());
    }
    bail!("take path not found: {}", path.display());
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

fn write_wav_stereo(path: &Path, rate: u32, samples: &[f32]) -> Result<()> {
    let data_len = samples.len() * 2;
    let mut bytes = Vec::with_capacity(44 + data_len);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for &sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

/// Place 48 kHz mono clips at their speech-start timestamps into a stereo
/// 48 kHz buffer, returning the buffer and the total duration in ms.
pub fn place_dub_clips(duration_ms: u64, clips: &[(u64, Vec<f32>)]) -> (Vec<f32>, u64) {
    let mut total_ms = duration_ms;
    for (start_ms, samples) in clips {
        let end_ms = start_ms.saturating_add((samples.len() as u64 * 1000) / 48_000);
        total_ms = total_ms.max(end_ms);
    }
    let total_samples = ((total_ms as usize) * 48) + 1;
    let mut out = vec![0.0f32; total_samples * 2];
    for (start_ms, samples) in clips {
        let start = (*start_ms as usize) * 48;
        for (index, &sample) in samples.iter().enumerate() {
            let at = (start + index) * 2;
            if at + 1 < out.len() {
                out[at] += sample;
                out[at + 1] += sample;
            }
        }
    }
    (out, total_ms)
}

/// Render an aligned offline VOD export from a finished take.
pub fn render(params: &TakeRenderVodParams) -> Result<VodRendered> {
    let manifest_path = resolve_manifest(&params.take)?;
    let folder = manifest_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let manifest: SessionManifest = serde_json::from_slice(
        &fs::read(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?,
    )
    .with_context(|| format!("parsing {}", manifest_path.display()))?;
    let program = manifest
        .files
        .iter()
        .find(|file| {
            file.source == PROGRAM
                && file.duration_seconds.is_some_and(|duration| duration > 0.0)
                && folder.join(&file.path).is_file()
        })
        .context("the take has no finished program movie")?;
    let program_path = folder.join(&program.path);
    let artifact_path = program_path.with_extension("speech.json");
    if !artifact_path.is_file() {
        bail!(
            "no speech artifacts found at {}; record with subtitles or dubbing enabled to create them",
            artifact_path.display()
        );
    }
    let artifacts: SpeechArtifacts = serde_json::from_slice(
        &fs::read(&artifact_path)
            .with_context(|| format!("reading {}", artifact_path.display()))?,
    )
    .with_context(|| format!("parsing {}", artifact_path.display()))?;
    let output = match &params.output {
        Some(output) => output.clone(),
        None => {
            let stem = program_path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "program".into());
            let extension = program_path
                .extension()
                .map(|extension| extension.to_string_lossy().into_owned())
                .unwrap_or_else(|| "mov".into());
            folder.join(format!("{stem}.vod.{extension}"))
        }
    };
    if output == program_path {
        bail!("output must differ from the recorded program file");
    }
    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    fs::copy(&program_path, &output)
        .with_context(|| format!("copying {} to {}", program_path.display(), output.display()))?;

    let mut warnings = Vec::new();
    let mut embedded = Vec::new();

    let mut by_language: BTreeMap<String, Vec<(u64, u64, String)>> = BTreeMap::new();
    for cue in &artifacts.cues {
        if cue.text.trim().is_empty() || cue.end_ms <= cue.start_ms {
            continue;
        }
        by_language.entry(cue.language.clone()).or_default().push((
            cue.start_ms,
            cue.end_ms,
            cue.text.clone(),
        ));
    }
    for cues in by_language.values_mut() {
        cues.sort_by_key(|(start, ..)| *start);
    }
    let output_stem = output
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "program".into());
    let output_parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let multiple = by_language.len() > 1;
    for (language, cues) in &by_language {
        let sidecar = if multiple {
            output_parent.join(format!("{output_stem}.{language}.srt"))
        } else {
            output_parent.join(format!("{output_stem}.srt"))
        };
        let partial = sidecar.with_extension("srt.part");
        fs::write(&partial, format_srt(cues))
            .with_context(|| format!("writing {}", partial.display()))?;
        fs::rename(&partial, &sidecar)
            .with_context(|| format!("installing {}", sidecar.display()))?;
    }
    if params.subtitles && !by_language.is_empty() {
        if supports_timed_text(&output) {
            let tracks: Vec<TimedTextTrack> = by_language
                .iter()
                .map(|(language, cues)| TimedTextTrack {
                    language: language.clone(),
                    cues: cues.clone(),
                })
                .collect();
            match embed_timed_text_tracks(&output, &tracks) {
                Ok(languages) => embedded = languages,
                Err(error) => warnings.push(format!("could not embed timed text: {error:#}")),
            }
        } else {
            warnings.push(format!(
                "{} is not a MOV or MP4 file; timed-text tracks were skipped and SRT sidecars written",
                output.display()
            ));
        }
    }

    let mut dub_audio = None;
    let mut dub_clips = 0usize;
    if params.dub_track && !artifacts.dub_clips.is_empty() {
        let mut placed = Vec::new();
        for clip in &artifacts.dub_clips {
            let path = folder.join(&clip.file);
            match isocast_speech::read_wav_mono(&path) {
                Ok((rate, samples)) => {
                    let samples = if rate == 48_000 {
                        samples
                    } else {
                        isocast_speech::resample(&samples, rate, 48_000)
                    };
                    if !samples.is_empty() {
                        placed.push((clip.speech_start_ms, samples));
                        dub_clips += 1;
                    }
                }
                Err(error) => warnings.push(format!(
                    "dub clip {} could not be read: {error:#}",
                    path.display()
                )),
            }
        }
        if !placed.is_empty() {
            let (samples, _) = place_dub_clips(artifacts.take_duration_ms, &placed);
            let path = output_parent.join(format!("{output_stem}.dub.wav"));
            write_wav_stereo(&path, 48_000, &samples)?;
            dub_audio = Some(path);
        }
    }

    Ok(VodRendered {
        output,
        subtitles: embedded,
        dub_audio,
        cues: artifacts.cues.len(),
        dub_clips,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use isocast_mux::mp4::{FragmentTrack, Track, TrackKind, Writer, aac_sample_entry};
    use isocast_protocol::Container;
    use isocast_protocol::manifest::{MANIFEST_VERSION, ManifestFile, SessionStatus};
    use std::time::SystemTime;

    fn movie(path: &Path) {
        let mut writer = Writer::create(path, Container::Mov, SystemTime::now()).unwrap();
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
                samples: &[(1, 0, 48_000, true)],
                data: &[0],
            }])
            .unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn dub_clips_are_placed_at_their_speech_timestamps() {
        let (samples, total) = place_dub_clips(1500, &[(500, vec![0.5; 48_000])]);
        assert_eq!(total, 1500);
        assert!(samples[..500 * 48 * 2].iter().all(|v| *v == 0.0));
        let onset = 500 * 48 * 2;
        assert_eq!(samples[onset], 0.5);
        assert_eq!(samples[onset + 1], 0.5);
    }

    #[test]
    fn render_writes_timed_text_srt_and_dub_track() {
        let dir = std::env::temp_dir().join(format!("isocast-vod-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program.mov");
        movie(&program);
        let manifest = SessionManifest {
            version: MANIFEST_VERSION,
            setup: "VOD test".into(),
            status: SessionStatus::Complete,
            started_at: "2026-12-31T12:00:00.000Z".into(),
            host_time_ns: 0,
            duration_seconds: Some(2.0),
            files: vec![ManifestFile {
                path: "program.mov".into(),
                part: None,
                source: PROGRAM.into(),
                kind: "program".into(),
                width: 640,
                height: 360,
                fps: 30,
                audio: Vec::new(),
                start_offset_seconds: Some(0.0),
                duration_seconds: Some(2.0),
                frames: Some(60),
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
            pauses: Vec::new(),
            warnings: Vec::new(),
            errors: Vec::new(),
            cameras: Default::default(),
        };
        fs::write(
            dir.join("program.session.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(dir.join("program.dub")).unwrap();
        isocast_speech::write_wav_mono(
            &dir.join("program.dub/clip-000.wav"),
            48_000,
            &vec![0.25; 24_000],
        )
        .unwrap();
        let artifacts = SpeechArtifacts {
            version: 1,
            take_duration_ms: 2000,
            cues: vec![crate::subtitles::SpeechArtifactCue {
                source: "mic".into(),
                pipeline: "speech".into(),
                language: "en".into(),
                speaker: None,
                start_ms: 500,
                end_ms: 900,
                speech_end_ms: 900,
                text: "Hello aligned".into(),
                translated: false,
            }],
            dub_clips: vec![crate::subtitles::SpeechArtifactClip {
                track_id: "dub:mic:speech".into(),
                source: "mic".into(),
                pipeline: "speech".into(),
                language: "id".into(),
                engine: "arbo".into(),
                voice: "nina".into(),
                speech_start_ms: 500,
                speech_end_ms: 900,
                duration_ms: 500,
                file: "program.dub/clip-000.wav".into(),
                playback_start_ms: None,
            }],
        };
        fs::write(
            dir.join("program.speech.json"),
            serde_json::to_vec(&artifacts).unwrap(),
        )
        .unwrap();
        let rendered = render(&TakeRenderVodParams {
            take: dir.clone(),
            output: None,
            dub_track: true,
            subtitles: true,
        })
        .unwrap();
        assert_eq!(rendered.subtitles, vec!["en".to_string()]);
        assert_eq!(rendered.cues, 1);
        assert_eq!(rendered.dub_clips, 1);
        assert!(
            rendered
                .dub_audio
                .as_ref()
                .is_some_and(|path| path.exists())
        );
        assert!(dir.join("program.vod.srt").exists());
        let srt = fs::read_to_string(dir.join("program.vod.srt")).unwrap();
        assert!(srt.contains("00:00:00,500 --> 00:00:00,900\nHello aligned"));
        let bytes = fs::read(dir.join("program.vod.mov")).unwrap();
        assert!(bytes.windows(4).any(|window| window == b"tx3g"));
        assert!(bytes.windows(13).any(|window| window == b"Hello aligned"));
        let _ = fs::remove_dir_all(&dir);
    }
}

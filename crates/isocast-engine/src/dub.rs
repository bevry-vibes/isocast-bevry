//! Native dub audio buses: scheduled synthesized speech per dubbing
//! pipeline, rendered into each Audio Subtitles & Dubbing source feed.

use std::collections::HashMap;
use std::sync::Arc;

use crate::record::Lock as Mutex;
use isocast_protocol::{DubbingTts, Setup, SourceKind};

/// One dubbing pipeline's output track.
#[derive(Debug, Clone, PartialEq)]
pub struct DubTrackSpec {
    /// Stable track number for diagnostics and manifests.
    pub index: usize,
    /// Stable route/manifest id, such as dub:mic:dub.
    pub id: String,
    pub source: String,
    /// Speech source id (Audio Subtitles & Dubbing source) owning this track.
    pub pipeline: String,
    pub source_language: String,
    pub target_language: String,
    pub tts_engine: DubbingTts,
    pub voice: String,
}

pub fn dub_track_id(source: &str, pipeline: &str) -> String {
    format!("dub:{source}:{pipeline}")
}

/// One synthesized dub clip retained for offline VOD export and alignment
/// diagnostics. Times are on the session timeline in milliseconds; `samples`
/// are 48 kHz mono PCM.
#[derive(Debug, Clone)]
pub struct DubClip {
    pub track_id: String,
    pub source: String,
    pub pipeline: String,
    pub target_language: String,
    pub engine: String,
    pub voice: String,
    pub speech_start_ms: u64,
    pub speech_end_ms: u64,
    /// Actual live playback start when scheduled into the live dub bus;
    /// absent when the clip is offline-only (the default).
    pub playback_start_ms: Option<u64>,
    pub audio_ms: u64,
    pub synth_ms: u64,
    pub samples: Vec<f32>,
    pub text: String,
}

/// The native dub tracks a setup asks for, in stable order.
pub fn dubbing_tracks(setup: &Setup) -> Vec<DubTrackSpec> {
    let mut out = Vec::new();
    for source in &setup.sources {
        let SourceKind::Speech(speech) = &source.kind else {
            continue;
        };
        let Some(settings) = speech.dubbing_settings() else {
            continue;
        };
        out.push(DubTrackSpec {
            index: out.len() + 1,
            id: dub_track_id(&speech.source, &source.id),
            source: speech.source.clone(),
            pipeline: source.id.clone(),
            source_language: settings.source_language.code().to_string(),
            target_language: settings.target_language.code().to_string(),
            tts_engine: settings.tts_engine,
            voice: settings.voice.clone(),
        });
    }
    out
}

/// PCM scheduled for one dub track.
struct Chunk {
    start: i64,
    samples: Vec<f32>,
}

struct TrackQueue {
    chunks: Vec<Chunk>,
    end: i64,
    /// Newest sample both readers (mixer and the speech source audio feed)
    /// have passed; old chunks stay a little longer so either can lag.
    frontier: i64,
}

impl Default for TrackQueue {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            end: 0,
            frontier: i64::MIN,
        }
    }
}

struct State {
    tracks: Vec<DubTrackSpec>,
    queues: HashMap<String, TrackQueue>,
    archive: Vec<DubClip>,
    revision: u64,
}

/// Mix one track's scheduled chunks into a stereo block and drop chunks
/// well past both readers.
fn render_queue(queue: &mut TrackQueue, at: i64, count: usize) -> Vec<f32> {
    let mut buffer = vec![0.0f32; count * 2];
    for chunk in &queue.chunks {
        let chunk_end = chunk.start + chunk.samples.len() as i64;
        let from = at.max(chunk.start);
        let until = (at + count as i64).min(chunk_end);
        if from >= until {
            continue;
        }
        for t in from..until {
            let sample = chunk.samples[(t - chunk.start) as usize];
            let i = (t - at) as usize;
            buffer[i * 2] += sample;
            buffer[i * 2 + 1] += sample;
        }
    }
    let block_end = at + count as i64;
    queue.end = queue.end.max(block_end);
    queue.frontier = queue.frontier.max(block_end);
    let keep_after = queue
        .frontier
        .saturating_sub(10 * crate::SAMPLE_RATE as i64);
    queue
        .chunks
        .retain(|chunk| chunk.start + chunk.samples.len() as i64 > keep_after);
    buffer
}

/// The engine's dub buses. Scheduling is lock-protected and allocation-free
/// when no dub audio is queued (mixer calls process every block).
pub struct DubBus {
    state: Mutex<State>,
}

impl DubBus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                tracks: Vec::new(),
                queues: HashMap::new(),
                archive: Vec::new(),
                revision: 0,
            }),
        })
    }

    pub fn sync_tracks(&self, tracks: Vec<DubTrackSpec>) {
        let mut state = self.state.lock();
        if state.tracks != tracks {
            state.tracks = tracks;
            let keep: std::collections::HashSet<String> =
                state.tracks.iter().map(|t| t.id.clone()).collect();
            state.queues.retain(|id, _| keep.contains(id));
            state.revision = state.revision.wrapping_add(1);
        }
    }

    pub fn tracks(&self) -> Vec<DubTrackSpec> {
        self.state.lock().tracks.clone()
    }

    /// Schedule mono 48 kHz speech for track id at session sample start.
    /// Clips are queued sequentially so a later utterance never cuts off an
    /// earlier one on the same track.
    pub fn schedule(&self, track_id: &str, start: i64, samples: Vec<f32>) -> i64 {
        if samples.is_empty() {
            return start;
        }
        let mut state = self.state.lock();
        if !state.tracks.iter().any(|track| track.id == track_id) {
            return start;
        }
        let queue = state.queues.entry(track_id.to_string()).or_default();
        let start = start.max(queue.end);
        let end = start + samples.len() as i64;
        queue.end = end;
        queue.chunks.push(Chunk { start, samples });
        start
    }

    /// Render one track's stereo block for its Audio Subtitles & Dubbing
    /// source audio feed.
    pub fn render(&self, track_id: &str, at: i64, count: usize) -> Arc<[f32]> {
        let mut state = self.state.lock();
        if !state.tracks.iter().any(|track| track.id == track_id) {
            return Arc::from(vec![0.0f32; count * 2]);
        }
        match state.queues.get_mut(track_id) {
            Some(queue) => Arc::from(render_queue(queue, at, count)),
            None => Arc::from(vec![0.0f32; count * 2]),
        }
    }

    /// Retain a synthesized clip for offline VOD export and alignment
    /// diagnostics. Bounded to the newest 512 clips so long sessions do not
    /// grow without limit.
    pub fn archive_clip(&self, clip: DubClip) {
        let mut state = self.state.lock();
        if state.archive.len() >= 512 {
            let excess = state.archive.len() + 1 - 512;
            state.archive.drain(..excess);
        }
        state.archive.push(clip);
    }

    /// All retained clips, oldest first.
    pub fn clips(&self) -> Vec<DubClip> {
        self.state.lock().archive.clone()
    }

    /// Drop retained clips, for example after a recording session ends.
    pub fn clear_clips(&self) {
        self.state.lock().archive.clear();
    }

    pub fn revision(&self) -> u64 {
        self.state.lock().revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> DubTrackSpec {
        DubTrackSpec {
            index: 1,
            id: "dub:mic:dub".into(),
            source: "mic".into(),
            pipeline: "dub".into(),
            source_language: "en".into(),
            target_language: "en".into(),
            tts_engine: DubbingTts::Arbo,
            voice: "nina".into(),
        }
    }

    #[test]
    fn scheduled_speech_renders_into_source_feed_and_paces_clips() {
        let bus = DubBus::new();
        bus.sync_tracks(vec![track()]);
        assert_eq!(bus.schedule("dub:mic:dub", 0, vec![0.5; 480]), 0);
        assert_eq!(bus.schedule("dub:mic:dub", 0, vec![0.25; 480]), 480);
        let first = bus.render("dub:mic:dub", 0, 480);
        assert_eq!(first[0], 0.5);
        assert_eq!(first[2], 0.5);
        let second = bus.render("dub:mic:dub", 480, 480);
        assert_eq!(second[0], 0.25);
        assert_eq!(second[2], 0.25);
        let silence = bus.render("dub:mic:dub", 960, 480);
        assert!(silence.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn speech_sources_define_dub_tracks() {
        let setup = Setup::from_toml(include_str!(
            "../../../examples/speaker-stage/shared-mic.toml"
        ))
        .unwrap();
        let tracks = dubbing_tracks(&setup);
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().all(|track| track.id.starts_with("dub:")));
    }
}

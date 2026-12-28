//! Native dub audio buses: scheduled synthesized speech per dubbing
//! pipeline, mixed into the program and exposed as separate recording tracks.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::record::Lock as Mutex;
use isocast_protocol::{DubbingTts, Setup, SourceKind};

/// One block of stereo PCM per native dub track, keyed by track index.
pub(crate) type DubMix = BTreeMap<usize, Arc<[f32]>>;

/// One dubbing pipeline's output track.
#[derive(Debug, Clone, PartialEq)]
pub struct DubTrackSpec {
    /// Track number in program recordings (1 is the first dub track).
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
    /// Legacy flag kept for internal track routing tests. Speech sources are
    /// already their own Audio Mixer source, so no new setup requests extra
    /// native dub recording tracks.
    pub separate_track: bool,
    pub replace_original: bool,
}

pub fn dub_track_id(source: &str, pipeline: &str) -> String {
    format!("dub:{source}:{pipeline}")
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
            separate_track: false,
            replace_original: settings.replace_original,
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

    /// Whether any active dubbing pipeline replaces the original dialogue of
    /// source id.
    pub fn replace_original(&self, source: &str) -> bool {
        self.state
            .lock()
            .tracks
            .iter()
            .any(|track| track.source == source && track.replace_original)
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

    /// Produce one block of stereo dub audio per track, keyed by track
    /// number, for separate recording and streaming tracks.
    pub fn process(&self, at: i64, count: usize) -> DubMix {
        let mut out = BTreeMap::new();
        let mut state = self.state.lock();
        if state.tracks.is_empty() {
            return out;
        }
        let tracks = state.tracks.clone();
        for track in tracks {
            let buffer = match state.queues.get_mut(&track.id) {
                Some(queue) => render_queue(queue, at, count),
                None => vec![0.0f32; count * 2],
            };
            out.insert(track.index, Arc::from(buffer));
        }
        out
    }

    /// Render one track's stereo block for the Audio Subtitles & Dubbing
    /// source audio feed. Non-destructive: the mixer also reads the track.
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
            separate_track: true,
            replace_original: false,
        }
    }

    #[test]
    fn scheduled_speech_mixes_into_source_feed_and_separate_track() {
        let bus = DubBus::new();
        bus.sync_tracks(vec![track()]);
        bus.schedule("dub:mic:dub", 480, vec![0.25; 240]);
        let feed = bus.render("dub:mic:dub", 480, 480);
        assert_eq!(feed[0], 0.25);
        assert_eq!(feed[2], 0.25);
        assert_eq!(feed[480], 0.0);
        let out = bus.process(480, 480);
        let sep = out.get(&1).expect("separate track");
        assert_eq!(sep[0], 0.25);
        assert_eq!(sep[2], 0.25);
        assert_eq!(sep[480], 0.0);
        // Next block is silence and no stale samples return.
        let feed = bus.render("dub:mic:dub", 960, 480);
        assert!(feed.iter().all(|s| *s == 0.0));
        let out = bus.process(960, 480);
        assert!(out[&1].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn schedule_paces_clips_and_replace_original_is_reported() {
        let bus = DubBus::new();
        let mut spec = track();
        spec.replace_original = true;
        bus.sync_tracks(vec![spec]);
        assert!(bus.replace_original("mic"));
        assert!(!bus.replace_original("other"));
        assert_eq!(bus.schedule("dub:mic:dub", 0, vec![0.5; 480]), 0);
        assert_eq!(bus.schedule("dub:mic:dub", 0, vec![0.25; 480]), 480);
        let first = bus.process(0, 480);
        assert_eq!(first[&1][0], 0.5);
        let second = bus.process(480, 480);
        assert_eq!(second[&1][0], 0.25);
    }

    #[test]
    fn speech_source_tracks_never_request_extra_separate_dub_tracks() {
        let setup = Setup::from_toml(include_str!(
            "../../../examples/speaker-stage/shared-mic.toml"
        ))
        .unwrap();
        let tracks = dubbing_tracks(&setup);
        assert!(!tracks.is_empty());
        assert!(tracks.iter().all(|track| !track.separate_track));
    }
}

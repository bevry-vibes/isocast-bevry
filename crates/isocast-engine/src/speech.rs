//! Native speech state in the engine: timed subtitle cues, the live
//! `caption.<source>.<language>` data keys derived from them, and the
//! pre-mix audio taps that feed speech workers.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use isocast_protocol::{
    AlignmentRecord, CueStageTimings, Dubbing, DubbingTts, Setup, SourceKind,
    SpeechAlignmentStatus, SpeechLanguage, SpeechPipelineStatus, SpeechStatus, SpeechVad,
    SubtitleCue, SubtitleCueState, Subtitles, SubtitlesAsr, SubtitlesLanguage,
    SubtitlesTargetLanguage, SubtitlesTranslator,
};
use isocast_speech::{
    ArboTts, ArboVoice, CohereAsr, Direction, EcapaEmbedder, EnergyVad, KirinkiAsr, ModelRegistry,
    OnlineDiarizer, OpusMt, ParakeetAsr, PeelAsr, SileroVad, TinyAsr, TinyLanguageId, Transcript,
    TranscriptSegment, VadConfig, VadEvent, WhisperAsr, clean_transcript, whisper_available,
};
use std::sync::Condvar;

use crate::record::Lock as Mutex;
use serde_json::{Value, json};

use crate::data::DataStore;
use crate::record::{PcmFeed, Routes};

/// How often the ticker checks whether a cue became active or expired.
const TICK: Duration = Duration::from_millis(20);

#[derive(Default)]
struct State {
    /// Cues by caption data key, in time order.
    cues: BTreeMap<String, Vec<SubtitleCue>>,
    /// The cue currently shown for each key.
    active: BTreeMap<String, SubtitleCue>,
    /// The last text written to each data key, so unchanged cues don't wake
    /// text sources again.
    written: BTreeMap<String, String>,
    /// Last observed timeline position in milliseconds.
    now_ms: u64,
    /// Active diarized speaker slot per source, with its expiry time and
    /// activation generation (so a newer utterance wins).
    speakers: BTreeMap<String, (u8, u64, u64)>,
    /// Last written speaker data values.
    written_speakers: BTreeMap<String, u64>,
    written_global: Option<u64>,
    speaker_generation: u64,
    /// Counts cue publishes and active-cue changes.
    revision: u64,
    /// Recent canonical alignment records (captions and dubs).
    alignment: VecDeque<AlignmentRecord>,
}

/// Timed subtitle cues and the live data keys derived from them.
///
/// A cue is active from its `start_ms` until its `end_ms`. The active cue
/// for each `(source, pipeline, language)` writes its text (or an empty
/// string when none is active) to `caption.<source>.<language>`, which
/// subtitle textboxes and user text items bound to that key draw.
pub struct CueStore {
    data: Arc<DataStore>,
    state: Mutex<State>,
    wake: Condvar,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// Program-wide pre-composition delay: caption data keys for the live
    /// program become active this many milliseconds after their speech
    /// timestamps, matching delayed source video/audio. Canonical cue times
    /// and dock history are not shifted.
    program_delay_ms: AtomicU64,
}

impl CueStore {
    /// A cue store that writes live caption keys to `data`.
    pub fn new(data: Arc<DataStore>) -> Arc<Self> {
        Arc::new(Self {
            data,
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            thread: Mutex::new(None),
            program_delay_ms: AtomicU64::new(0),
        })
    }

    /// Set the program-wide pre-composition delay used to project caption
    /// keys onto the live program timeline.
    pub fn set_program_delay_ms(&self, delay_ms: u64) {
        self.program_delay_ms.store(delay_ms, Ordering::SeqCst);
        let now = self.now_ms();
        let _ = self.refresh(now);
        self.wake.notify_all();
    }

    /// The program-wide pre-composition delay in milliseconds.
    pub fn program_delay_ms(&self) -> u64 {
        self.program_delay_ms.load(Ordering::SeqCst)
    }

    /// Start a background ticker reading the current timeline position in
    /// milliseconds from `now_ms`, so cues expire without a new cue arriving.
    /// Starting it twice keeps the first ticker.
    pub fn start_ticker(self: &Arc<Self>, now_ms: impl Fn() -> u64 + Send + 'static) {
        let mut thread_slot = self.thread.lock();
        if thread_slot.is_some() {
            return;
        }
        let store = self.clone();
        let handle = thread::Builder::new()
            .name("speech-cues".into())
            .spawn(move || {
                let now = Arc::new(now_ms);
                while !store.stop.load(Ordering::SeqCst) {
                    let at = now();
                    let wait = store.refresh(at);
                    let wait = wait.min(TICK);
                    if wait.is_zero() && store.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let guard = store.state.lock();
                    if !store.stop.load(Ordering::SeqCst) {
                        let _ = store
                            .wake
                            .wait_timeout(guard, wait.max(Duration::from_millis(1)));
                    }
                }
            })
            .expect("could not start speech cue ticker");
        *thread_slot = Some(handle);
    }

    /// Stop the ticker, if one is running.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake.notify_all();
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
    }

    /// Publish a cue. Partial cues are replaced by a later cue with the same
    /// start; a final cue replaces overlapping partials. Stale partials that
    /// overlap a final cue are ignored.
    pub fn publish(&self, cue: SubtitleCue, now_ms: u64) {
        if cue.end_ms < cue.start_ms {
            return;
        }
        let key = cue.data_key();
        {
            let mut state = self.state.lock();
            let list = state.cues.entry(key).or_default();
            if cue.state == SubtitleCueState::Partial {
                // A final cue keeps its display window open past the
                // utterance, so only the same utterance's partial (same
                // start time) is stale; a later utterance overlaps that
                // display window and must still show its own partials.
                let covered_by_final = list.iter().any(|old| {
                    old.state == SubtitleCueState::Final && old.start_ms == cue.start_ms
                });
                if covered_by_final {
                    state.revision = state.revision.wrapping_add(1);
                    drop(state);
                    self.wake.notify_all();
                    return;
                }
            }
            list.retain(|old| {
                if old.start_ms == cue.start_ms {
                    return false;
                }
                // A final replaces stale partials from its own or earlier
                // speech, never a newer utterance's partial that merely
                // overlaps the final's longer live display window.
                if cue.state == SubtitleCueState::Final
                    && old.state == SubtitleCueState::Partial
                    && old.start_ms <= cue.start_ms
                    && old.end_ms > cue.start_ms
                {
                    return false;
                }
                true
            });
            list.push(cue);
            list.sort_by_key(|cue| (cue.start_ms, cue.state == SubtitleCueState::Final));
            state.revision = state.revision.wrapping_add(1);
        }
        self.refresh(now_ms);
        self.write_dock();
        self.wake.notify_all();
    }

    /// Remove every cue for one source and filter (for example when its
    /// filter is disabled or removed).
    pub fn clear_pipeline(&self, source: &str, filter: &str, now_ms: u64) {
        {
            let mut state = self.state.lock();
            for list in state.cues.values_mut() {
                list.retain(|cue| !(cue.source == source && cue.filter == filter));
            }
            state.cues.retain(|_, list| !list.is_empty());
            state.revision = state.revision.wrapping_add(1);
        }
        self.refresh(now_ms);
        self.write_dock();
        self.wake.notify_all();
    }

    /// Remove every cue for `source`.
    pub fn clear_source(&self, source: &str, now_ms: u64) {
        {
            let mut state = self.state.lock();
            for list in state.cues.values_mut() {
                list.retain(|cue| cue.source != source);
            }
            state.cues.retain(|_, list| !list.is_empty());
            state.active.retain(|_, cue| cue.source != source);
            state.speakers.remove(source);
            state.revision = state.revision.wrapping_add(1);
        }
        self.refresh(now_ms);
        self.write_dock();
        self.wake.notify_all();
    }

    /// Mark a diarized source's speaker slot active until until_ms, so
    /// active-speaker focus filters can dim the other slots.
    pub fn activate_speaker(&self, source: &str, slot: u8, until_ms: u64, now_ms: u64) {
        if slot == 0 {
            return;
        }
        {
            let mut state = self.state.lock();
            state.speaker_generation = state.speaker_generation.wrapping_add(1);
            let generation = state.speaker_generation;
            state
                .speakers
                .insert(source.to_string(), (slot, until_ms, generation));
            state.revision = state.revision.wrapping_add(1);
        }
        self.refresh(now_ms);
        self.wake.notify_all();
    }

    /// Update the active cues for `now_ms` and write changed caption keys.
    /// Returns how long until the next cue boundary, capped at one tick.
    pub fn refresh(&self, now_ms: u64) -> Duration {
        let delay_ms = self.program_delay_ms();
        let (updates, wait) = {
            let mut state = self.state.lock();
            state.now_ms = now_ms;
            let mut updates: Vec<(String, Value)> = Vec::new();
            let mut next_boundary: Option<u64> = None;
            let mut keys: Vec<String> = state
                .cues
                .keys()
                .chain(state.active.keys())
                .chain(state.written.keys())
                .cloned()
                .collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let active = state.cues.get(&key).and_then(|list| {
                    list.iter()
                        .filter(|cue| {
                            let start = cue.start_ms.saturating_add(delay_ms);
                            let end = cue.end_ms.saturating_add(delay_ms);
                            start <= now_ms && now_ms < end
                        })
                        .max_by_key(|cue| (cue.start_ms, cue.state == SubtitleCueState::Final))
                        .cloned()
                });
                if let Some(cue) = &active {
                    for boundary in [cue.start_ms, cue.end_ms] {
                        let boundary = boundary.saturating_add(delay_ms);
                        if boundary > now_ms {
                            next_boundary =
                                Some(next_boundary.map_or(boundary, |b| b.min(boundary)));
                        }
                    }
                }
                for list in state.cues.values() {
                    for cue in list {
                        let boundary = cue.start_ms.saturating_add(delay_ms);
                        if boundary > now_ms {
                            next_boundary =
                                Some(next_boundary.map_or(boundary, |b| b.min(boundary)));
                        }
                    }
                }
                let text = active
                    .as_ref()
                    .map(|cue| cue.text.clone())
                    .unwrap_or_default();
                let changed_active = match (&active, state.active.get(&key)) {
                    (Some(new), Some(old)) => new != old,
                    (None, None) => false,
                    _ => true,
                };
                if changed_active {
                    match active.clone() {
                        Some(cue) => {
                            state.active.insert(key.clone(), cue);
                        }
                        None => {
                            state.active.remove(&key);
                        }
                    }
                }
                let changed_text = state.written.get(&key).is_none_or(|old| *old != text);
                if changed_active || changed_text {
                    state.written.insert(key.clone(), text.clone());
                    updates.push((key, json!(text)));
                    state.revision = state.revision.wrapping_add(1);
                }
            }
            let sources: Vec<String> = state.speakers.keys().cloned().collect();
            for source in sources {
                let active = state
                    .speakers
                    .get(&source)
                    .filter(|(_, until, _)| *until > now_ms)
                    .map(|(slot, until, _)| {
                        next_boundary = Some(next_boundary.map_or(*until, |b| b.min(*until)));
                        u64::from(*slot)
                    })
                    .unwrap_or(0);
                if active == 0 {
                    state.speakers.remove(&source);
                }
                let previous = state.written_speakers.get(&source).copied();
                if previous != Some(active) && (active != 0 || previous.is_some()) {
                    updates.push((format!("speaker.{source}.active"), json!(active)));
                    state.written_speakers.insert(source, active);
                    state.revision = state.revision.wrapping_add(1);
                }
            }
            let global = state
                .speakers
                .values()
                .filter(|(_, until, _)| *until > now_ms)
                .max_by_key(|(_, _, generation)| *generation)
                .map(|(slot, _, _)| u64::from(*slot))
                .unwrap_or(0);
            if state.written_global != Some(global)
                && (global != 0 || state.written_global.is_some())
            {
                updates.push(("speaker.active".into(), json!(global)));
                state.written_global = Some(global);
                state.revision = state.revision.wrapping_add(1);
            }
            let wait = next_boundary
                .map(|boundary| Duration::from_millis(boundary.saturating_sub(now_ms)))
                .unwrap_or(TICK)
                .min(TICK);
            (updates, wait)
        };
        if !updates.is_empty() {
            let changed: BTreeMap<String, Value> = updates.into_iter().collect();
            let _ = self.data.set(changed, None);
        }
        wait
    }

    /// Publish the dock's overall subtitle history and delay statistics for
    /// clients polling `speech.dock.*` from the data store.
    fn write_dock(&self) {
        const MAX_LINES: usize = 80;
        let state = self.state.lock();
        let mut original: Vec<SubtitleCue> = Vec::new();
        let mut translated: Vec<SubtitleCue> = Vec::new();
        let (mut total, mut finals, mut partials, mut delay_sum, mut max_delay) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut original_sum, mut original_total, mut translated_sum, mut translated_total) =
            (0u64, 0u64, 0u64, 0u64);
        for list in state.cues.values() {
            for cue in list {
                if cue.text.trim().is_empty() {
                    continue;
                }
                total += 1;
                match cue.state {
                    SubtitleCueState::Final => finals += 1,
                    SubtitleCueState::Partial => partials += 1,
                }
                delay_sum = delay_sum.saturating_add(cue.delay_ms);
                max_delay = max_delay.max(cue.delay_ms);
                if cue.translated {
                    translated_total += 1;
                    translated_sum = translated_sum.saturating_add(cue.delay_ms);
                    translated.push(cue.clone());
                } else {
                    original_total += 1;
                    original_sum = original_sum.saturating_add(cue.delay_ms);
                    original.push(cue.clone());
                }
            }
        }
        let key = |cue: &SubtitleCue| {
            (
                cue.start_ms,
                cue.source.clone(),
                cue.language.code(),
                cue.speaker,
            )
        };
        original.sort_by_key(key);
        translated.sort_by_key(key);
        if original.len() > MAX_LINES {
            original.drain(..original.len() - MAX_LINES);
        }
        if translated.len() > MAX_LINES {
            translated.drain(..translated.len() - MAX_LINES);
        }
        let lines = |cues: Vec<SubtitleCue>| -> Value {
            Value::Array(
                cues.into_iter()
                    .map(|cue| {
                        json!({
                            "source": cue.source,
                            "language": cue.language.code(),
                            "speaker": cue.speaker,
                            "time_ms": cue.start_ms,
                            "start_ms": cue.start_ms,
                            "end_ms": cue.end_ms,
                            "speech_end_ms": cue.speech_end_ms,
                            "published_ms": cue.published_ms,
                            "delay_ms": cue.delay_ms,
                            "text": cue.text,
                            "state": cue.state,
                        })
                    })
                    .collect(),
            )
        };
        let current = |cues: &[SubtitleCue]| cues.last().map_or(0, |cue| cue.delay_ms);
        let stats = json!({
            "total": total,
            "finals": finals,
            "partials": partials,
            "average_delay_ms": delay_sum.checked_div(total).unwrap_or(0),
            "max_delay_ms": max_delay,
            "original_lines": original.len(),
            "translated_lines": translated.len(),
            "original_average_delay_ms": original_sum.checked_div(original_total).unwrap_or(0),
            "translated_average_delay_ms": translated_sum.checked_div(translated_total).unwrap_or(0),
            "original_current_delay_ms": current(&original),
            "translated_current_delay_ms": current(&translated),
        });
        drop(state);
        let mut values = BTreeMap::new();
        values.insert("speech.dock.original".to_string(), lines(original));
        values.insert("speech.dock.translated".to_string(), lines(translated));
        values.insert("speech.dock.stats".to_string(), stats);
        let _ = self.data.set(values, None);
    }

    /// Record one canonical alignment event, publish it for the dock, and
    /// append it to the optional trace file (`ISOCAST_SPEECH_TRACE`).
    pub fn record_alignment(&self, record: AlignmentRecord) {
        const MAX_ALIGNMENT: usize = 120;
        let recent = {
            let mut state = self.state.lock();
            state.alignment.push_back(record.clone());
            while state.alignment.len() > MAX_ALIGNMENT {
                state.alignment.pop_front();
            }
            state.alignment.iter().cloned().collect::<Vec<_>>()
        };
        let mut values = BTreeMap::new();
        values.insert(
            "speech.dock.alignment".to_string(),
            serde_json::to_value(&recent).unwrap_or(Value::Null),
        );
        let _ = self.data.set(values, None);
        if let Some(path) = std::env::var_os("ISOCAST_SPEECH_TRACE")
            && let Ok(line) = serde_json::to_string(&record)
        {
            use std::io::Write;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                let _ = writeln!(file, "{line}");
            }
        }
    }

    /// Summary of recent alignment records for status, doctor and MCP.
    pub fn alignment_status(&self) -> SpeechAlignmentStatus {
        let state = self.state.lock();
        let records = state.alignment.len();
        let mut preview_total = 0u64;
        let mut preview_count = 0u64;
        let mut preview_max = 0u64;
        let mut dub_total = 0i64;
        let mut dub_count = 0i64;
        let mut dub_max = 0u64;
        for record in &state.alignment {
            if record.kind == "subtitle"
                && record.output == "preview"
                && record.state == Some(SubtitleCueState::Final)
            {
                let delay = record.drift_ms.max(0) as u64;
                preview_total = preview_total.saturating_add(delay);
                preview_count += 1;
                preview_max = preview_max.max(delay);
            } else if record.kind == "dub" && record.output == "preview" {
                let delay = record.drift_ms.max(0);
                dub_total += delay;
                dub_count += 1;
                dub_max = dub_max.max(delay.max(0) as u64);
            }
        }
        let recent: Vec<AlignmentRecord> = state
            .alignment
            .iter()
            .rev()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        SpeechAlignmentStatus {
            records,
            preview_average_delay_ms: preview_total.checked_div(preview_count).unwrap_or(0),
            preview_max_delay_ms: preview_max,
            dub_average_delay_ms: (dub_total.max(0) as u64)
                .checked_div(dub_count.max(1) as u64)
                .unwrap_or(0),
            dub_max_delay_ms: dub_max,
            stream_delay_ms: self.program_delay_ms(),
            recent,
        }
    }

    /// Publish dubbing synthesis statistics and recent dub transcript lines.
    pub fn publish_dubbing(&self, stats: Value, lines: Value) {
        let mut values = BTreeMap::new();
        values.insert("speech.dock.dubbing".to_string(), stats);
        values.insert("speech.dock.dub".to_string(), lines);
        let _ = self.data.set(values, None);
    }

    /// The active cue for a data key, if any.
    pub fn active(&self, key: &str) -> Option<SubtitleCue> {
        self.state.lock().active.get(key).cloned()
    }

    /// Every active cue, in data-key order.
    pub fn active_cues(&self) -> Vec<SubtitleCue> {
        self.state.lock().active.values().cloned().collect()
    }

    /// Every known cue (including future and expired ones), in data-key order.
    pub fn cues(&self) -> Vec<SubtitleCue> {
        self.state
            .lock()
            .cues
            .values()
            .flat_map(|list| list.iter().cloned())
            .collect()
    }

    /// Counts publishes and active-cue changes.
    pub fn revision(&self) -> u64 {
        self.state.lock().revision
    }

    /// The last timeline position refreshed.
    pub fn now_ms(&self) -> u64 {
        self.state.lock().now_ms
    }
}

impl Drop for CueStore {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake.notify_all();
        if let Some(handle) = self.thread.lock().take() {
            let _ = handle.join();
        }
    }
}

/// One enabled subtitles pipeline on a source.
#[derive(Clone, PartialEq)]
struct SubtitlePipeline {
    /// Audio Subtitles & Dubbing source id (caption key namespace).
    pipeline: String,
    settings: Subtitles,
}

/// One enabled dubbing pipeline on a source.
#[derive(Clone, PartialEq)]
struct DubbingPipeline {
    /// Audio Subtitles & Dubbing source id (dubbing track namespace).
    pipeline: String,
    settings: Dubbing,
}

/// Shared diarization settings for one source's speech pipelines.
#[derive(Clone, PartialEq)]
struct DiarizationConfig {
    threshold: f32,
    max_speakers: usize,
}

/// All speech pipelines fed by one source's pre-mix sound.
#[derive(Clone, PartialEq)]
struct WorkerConfig {
    source: String,
    vad: SpeechVad,
    subtitles: Vec<SubtitlePipeline>,
    dubbing: Vec<DubbingPipeline>,
    diarization: Option<DiarizationConfig>,
}

fn worker_configs(setup: &Setup) -> Vec<WorkerConfig> {
    let mut grouped: BTreeMap<String, WorkerConfig> = BTreeMap::new();
    for source in &setup.sources {
        let SourceKind::Speech(speech) = &source.kind else {
            continue;
        };
        let subtitles = speech.subtitles_settings();
        let dubbing = speech.dubbing_settings();
        if subtitles.is_none() && dubbing.is_none() {
            continue;
        }
        let config = grouped
            .entry(speech.source.clone())
            .or_insert_with(|| WorkerConfig {
                source: speech.source.clone(),
                vad: speech.vad,
                subtitles: Vec::new(),
                dubbing: Vec::new(),
                diarization: None,
            });
        let mut merge = |diarize: bool, speaker_count: u8, threshold: f32| {
            if !diarize {
                return;
            }
            let count = speaker_count as usize;
            match &mut config.diarization {
                Some(existing) => {
                    if existing.max_speakers == 0 {
                        existing.max_speakers = count;
                    } else if count > 0 {
                        existing.max_speakers = existing.max_speakers.max(count);
                    }
                }
                None => {
                    config.diarization = Some(DiarizationConfig {
                        threshold,
                        max_speakers: count,
                    });
                }
            }
        };
        if let Some(settings) = subtitles {
            merge(
                settings.diarize,
                settings.speaker_count,
                settings.diarizer_threshold,
            );
            config.subtitles.push(SubtitlePipeline {
                pipeline: source.id.clone(),
                settings,
            });
        }
        if let Some(settings) = dubbing {
            merge(
                settings.diarize,
                settings.speaker_count,
                settings.diarizer_threshold,
            );
            config.dubbing.push(DubbingPipeline {
                pipeline: source.id.clone(),
                settings,
            });
        }
    }
    grouped.into_values().collect()
}
fn whisper_model_id(language: SpeechLanguage) -> &'static str {
    match language {
        SpeechLanguage::English => "whisper-small-en",
        SpeechLanguage::Indonesian | SpeechLanguage::Auto => "whisper-small",
    }
}

fn tinyasr_ready(registry: &ModelRegistry, language: SpeechLanguage) -> bool {
    isocast_speech::tiny_asr::ready(registry, language.language().map(|l| l.code()))
}

fn tinyasr_models(language: SpeechLanguage) -> Vec<String> {
    isocast_speech::tiny_asr::model_ids(language.language().map(|l| l.code()))
        .into_iter()
        .map(str::to_owned)
        .collect()
}

fn peel_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("peel-listen-1")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

fn kirinki_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("kirinki-110m")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

fn cohere_ready(registry: &ModelRegistry) -> bool {
    isocast_speech::cohere::ready(registry)
}

fn parakeet_ready(registry: &ModelRegistry) -> bool {
    isocast_speech::parakeet::ready(registry)
}

fn parakeet_redux_ready(registry: &ModelRegistry) -> bool {
    isocast_speech::parakeet::ready_redux(registry)
}

fn push_vad_status(registry: &ModelRegistry, vad: SpeechVad, models: &mut Vec<String>) {
    if vad == SpeechVad::Silero {
        if isocast_speech::vad::model_ready(registry) {
            models.push("tinyasr-vad".to_string());
        } else {
            models.push("tinyasr-vad-missing".to_string());
        }
    }
}

#[derive(Default)]
struct DubbingDock {
    clips: u64,
    audio_ms: u64,
    synth_ms: u64,
    delay_sum: u64,
    last_synth_ms: Option<u64>,
    last_delay_ms: Option<u64>,
    last_target: String,
    last_voice: String,
    last_engine: String,
    lines: Vec<Value>,
}

/// One synthesized dub transcript entry published for the dock.
struct DubRecord<'a> {
    source: &'a str,
    pipeline: &'a str,
    engine: &'a str,
    target: &'a str,
    voice: &'a str,
    synth_ms: u64,
    audio_ms: u64,
    delay_ms: u64,
    time_ms: u64,
    speech_end_ms: u64,
    playback_ms: u64,
    live: bool,
    text: &'a str,
}

struct Shared {
    cues: Arc<CueStore>,
    registry: ModelRegistry,
    epoch: Arc<AtomicI64>,
    asr: Mutex<Option<(PathBuf, Arc<WhisperAsr>)>>,
    tiny_asr: Mutex<HashMap<&'static str, Arc<Mutex<TinyAsr>>>>,
    tiny_lid: Mutex<Option<Arc<Mutex<TinyLanguageId>>>>,
    peel: Mutex<Option<Arc<PeelAsr>>>,
    kirinki: Mutex<Option<Arc<KirinkiAsr>>>,
    cohere: Mutex<Option<Arc<CohereAsr>>>,
    parakeet: Mutex<Option<Arc<ParakeetAsr>>>,
    parakeet_redux: Mutex<Option<Arc<ParakeetAsr>>>,
    zonos3: Mutex<Option<Arc<Mutex<isocast_speech::zonos3::Zonos3>>>>,
    translators: Mutex<HashMap<(String, String), Arc<OpusMt>>>,
    tts: Mutex<Option<(ArboVoice, Arc<Mutex<ArboTts>>)>>,
    ecapa: Mutex<Option<Arc<Mutex<EcapaEmbedder>>>>,
    dub: Arc<crate::dub::DubBus>,
    dubbing: Mutex<DubbingDock>,
    warnings: Mutex<Vec<String>>,
}

impl Shared {
    fn record_dub(&self, record: &DubRecord<'_>) {
        const MAX_DUB_LINES: usize = 80;
        let mut dubs = self.dubbing.lock();
        dubs.clips += 1;
        dubs.audio_ms = dubs.audio_ms.saturating_add(record.audio_ms);
        dubs.synth_ms = dubs.synth_ms.saturating_add(record.synth_ms);
        dubs.delay_sum = dubs.delay_sum.saturating_add(record.delay_ms);
        dubs.last_synth_ms = Some(record.synth_ms);
        dubs.last_delay_ms = Some(record.delay_ms);
        dubs.last_target = record.target.to_owned();
        dubs.last_voice = record.voice.to_owned();
        dubs.last_engine = record.engine.to_owned();
        dubs.lines.push(json!({
            "source": record.source,
            "pipeline": record.pipeline,
            "language": record.target,
            "target_language": record.target,
            "voice": record.voice,
            "engine": record.engine,
            "time_ms": record.time_ms,
            "speech_start_ms": record.time_ms,
            "speech_end_ms": record.speech_end_ms,
            "playback_ms": record.playback_ms,
            "live": record.live,
            "delay_ms": record.delay_ms,
            "audio_ms": record.audio_ms,
            "synthesis_ms": record.synth_ms,
            "text": record.text,
            "state": "final",
        }));
        if dubs.lines.len() > MAX_DUB_LINES {
            let excess = dubs.lines.len() - MAX_DUB_LINES;
            dubs.lines.drain(..excess);
        }
        let stats = json!({
            "clips": dubs.clips,
            "audio_ms": dubs.audio_ms,
            "average_synthesis_ms": dubs.synth_ms.checked_div(dubs.clips).unwrap_or(0),
            "average_delay_ms": dubs.delay_sum.checked_div(dubs.clips).unwrap_or(0),
            "last_synthesis_ms": dubs.last_synth_ms,
            "last_delay_ms": dubs.last_delay_ms,
            "last_target_language": dubs.last_target,
            "last_voice": dubs.last_voice,
            "last_engine": dubs.last_engine,
        });
        let lines = Value::Array(dubs.lines.clone());
        drop(dubs);
        self.cues.publish_dubbing(stats, lines);
    }

    fn warn(&self, message: String) {
        let mut warnings = self.warnings.lock();
        if !warnings.contains(&message) {
            warnings.push(message);
        }
    }

    fn epoch_ms(&self, pts: crate::Time) -> u64 {
        let epoch = self.epoch.load(Ordering::SeqCst);
        if epoch == i64::MIN {
            0
        } else {
            pts.saturating_since(crate::Time::from_nanos(epoch))
                .as_millis() as u64
        }
    }

    fn asr(&self, language: SpeechLanguage) -> Arc<WhisperAsr> {
        let model_id = whisper_model_id(language);
        let path = ModelRegistry::spec(model_id)
            .map(|spec| self.registry.path(spec))
            .unwrap_or_else(|_| PathBuf::from("missing-whisper-model"));
        let mut guard = self.asr.lock();
        if let Some((existing, asr)) = guard.as_ref()
            && *existing == path
        {
            return asr.clone();
        }
        let asr = Arc::new(WhisperAsr::new(path.clone(), 6, cfg!(target_os = "macos")));
        *guard = Some((path, asr.clone()));
        asr
    }

    fn tiny_asr(&self, language: &'static str) -> anyhow::Result<Arc<Mutex<TinyAsr>>> {
        let mut guard = self.tiny_asr.lock();
        if let Some(existing) = guard.get(language) {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(Mutex::new(TinyAsr::load(language, &self.registry)?));
        guard.insert(language, loaded.clone());
        Ok(loaded)
    }

    fn tiny_lid(&self) -> anyhow::Result<Arc<Mutex<TinyLanguageId>>> {
        let mut guard = self.tiny_lid.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(Mutex::new(TinyLanguageId::load(&self.registry)?));
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn peel(&self) -> anyhow::Result<Arc<PeelAsr>> {
        let mut guard = self.peel.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(PeelAsr::load(&self.registry)?);
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn kirinki(&self) -> anyhow::Result<Arc<KirinkiAsr>> {
        let mut guard = self.kirinki.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(KirinkiAsr::load(&self.registry)?);
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn cohere(&self) -> anyhow::Result<Arc<CohereAsr>> {
        let mut guard = self.cohere.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(CohereAsr::load(&self.registry)?);
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn parakeet(&self) -> anyhow::Result<Arc<ParakeetAsr>> {
        let mut guard = self.parakeet.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(ParakeetAsr::load(&self.registry)?);
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn parakeet_redux(&self) -> anyhow::Result<Arc<ParakeetAsr>> {
        let mut guard = self.parakeet_redux.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(ParakeetAsr::load_model(&self.registry, "parakeet-redux")?);
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn zonos3(&self) -> anyhow::Result<Arc<Mutex<isocast_speech::zonos3::Zonos3>>> {
        let mut guard = self.zonos3.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(Mutex::new(isocast_speech::zonos3::Zonos3::start(
            &self.registry,
        )?));
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn tiny_asr_transcribe(
        &self,
        requested: SpeechLanguage,
        samples: &[f32],
    ) -> anyhow::Result<Transcript> {
        let code: &'static str = match requested.language() {
            Some(language) => language.code(),
            None => {
                let lid = self.tiny_lid()?;
                let detected = lid.lock().detect(samples);
                let Some((detected, _)) = detected else {
                    anyhow::bail!(
                        "TinyASR language detection found no English or Indonesian speech"
                    );
                };
                match detected.as_str() {
                    "en" => "en",
                    "id" => "id",
                    other => anyhow::bail!("TinyASR cannot transcribe detected language {other:?}"),
                }
            }
        };
        let model = self.tiny_asr(code)?;
        model.lock().transcribe(samples)
    }

    fn ecapa(&self) -> anyhow::Result<Arc<Mutex<EcapaEmbedder>>> {
        let mut guard = self.ecapa.lock();
        if let Some(existing) = guard.as_ref() {
            return Ok(existing.clone());
        }
        let loaded = Arc::new(Mutex::new(EcapaEmbedder::load(&self.registry)?));
        *guard = Some(loaded.clone());
        Ok(loaded)
    }

    fn arbo(&self, voice: ArboVoice) -> anyhow::Result<Arc<Mutex<ArboTts>>> {
        let mut guard = self.tts.lock();
        if let Some((loaded, tts)) = guard.as_ref()
            && *loaded == voice
        {
            return Ok(tts.clone());
        }
        let tts = Arc::new(Mutex::new(ArboTts::load(voice, &self.registry)?));
        *guard = Some((voice, tts.clone()));
        Ok(tts)
    }

    fn translate(&self, source: &str, target: &str, text: &str) -> anyhow::Result<String> {
        if source == target {
            return Ok(text.to_string());
        }
        let direction = Direction::parse(source, target)?
            .ok_or_else(|| anyhow::anyhow!("unsupported translation {source} -> {target}"))?;
        let key = (source.to_string(), target.to_string());
        let mut guard = self.translators.lock();
        let model = if let Some(model) = guard.get(&key) {
            model.clone()
        } else {
            let model = Arc::new(OpusMt::load(direction, &self.registry)?);
            guard.insert(key, model.clone());
            model
        };
        drop(guard);
        model.translate(text)
    }

    /// Load a translation model now so the first live line does not pay the
    /// cold model-load cost after ASR finishes.
    fn warm_translate(&self, source: &str, target: &str) -> anyhow::Result<()> {
        if source == target {
            return Ok(());
        }
        let Some(direction) = Direction::parse(source, target)? else {
            return Ok(());
        };
        let key = (source.to_string(), target.to_string());
        let mut guard = self.translators.lock();
        if guard.contains_key(&key) {
            return Ok(());
        }
        let model = Arc::new(OpusMt::load(direction, &self.registry)?);
        guard.insert(key, model);
        Ok(())
    }

    /// Warm models and voices before the first speech job runs, so cold
    /// model loads do not add to the first caption or dub delay.
    fn warm(&self, config: &WorkerConfig) {
        if config.vad == SpeechVad::Silero {
            let _ = isocast_speech::vad::ensure_model(&self.registry);
        }
        let mut engines: Vec<(SpeechLanguage, SubtitlesAsr)> = Vec::new();
        for pipeline in config
            .subtitles
            .iter()
            .map(|pipeline| {
                (
                    &pipeline.settings.source_language,
                    pipeline.settings.asr_engine,
                )
            })
            .chain(config.dubbing.iter().map(|pipeline| {
                (
                    &pipeline.settings.source_language,
                    pipeline.settings.asr_engine,
                )
            }))
        {
            let pair = (pipeline.0.to_owned(), pipeline.1);
            if engines.contains(&pair) {
                continue;
            }
            engines.push(pair);
            if matches!(pair.1, SubtitlesAsr::Whisper | SubtitlesAsr::Trelis) {
                let _ = self.asr(pair.0).warm();
            } else if pair.1 == SubtitlesAsr::TinyAsr {
                match pair.0.language() {
                    Some(language) => {
                        let _ = self.tiny_asr(language.code());
                    }
                    None => {
                        let _ = self.tiny_lid();
                        let _ = self.tiny_asr("en");
                        let _ = self.tiny_asr("id");
                    }
                }
            } else if pair.1 == SubtitlesAsr::Peel {
                let _ = self.peel();
            } else if pair.1 == SubtitlesAsr::Kirinki {
                let _ = self.kirinki();
            } else if pair.1 == SubtitlesAsr::Cohere {
                let _ = self.cohere();
            } else if pair.1 == SubtitlesAsr::Parakeet {
                let _ = self.parakeet();
            } else if pair.1 == SubtitlesAsr::ParakeetRedux {
                let _ = self.parakeet_redux();
            }
        }
        let targets = config
            .subtitles
            .iter()
            .map(|pipeline| {
                (
                    pipeline.settings.source_language,
                    pipeline.settings.target_language,
                )
            })
            .chain(config.dubbing.iter().map(|pipeline| {
                (
                    pipeline.settings.source_language,
                    match pipeline.settings.target_language {
                        SubtitlesLanguage::English => SubtitlesTargetLanguage::English,
                        SubtitlesLanguage::Indonesian => SubtitlesTargetLanguage::Indonesian,
                    },
                )
            }));
        for (source, target) in targets {
            let Some(target) = target_language(target) else {
                continue;
            };
            let sources: Vec<SubtitlesLanguage> = match source.language() {
                Some(language) => vec![language],
                None => vec![SubtitlesLanguage::English, SubtitlesLanguage::Indonesian],
            };
            for source in sources {
                if source != target {
                    let _ = self.warm_translate(source.code(), target.code());
                }
            }
        }
        for pipeline in &config.dubbing {
            match pipeline.settings.tts_engine {
                DubbingTts::Arbo => {
                    if let Ok(voice) = ArboVoice::parse(&pipeline.settings.voice) {
                        let _ = self.arbo(voice);
                    }
                }
                DubbingTts::EchoAir => {
                    let _ = isocast_speech::echo_air_tts::ensure_model(&self.registry);
                }
                DubbingTts::Atlas => {
                    let _ = isocast_speech::atlas_tts::ensure_model(&self.registry);
                }
                DubbingTts::Zonos3 => {
                    let _ = self.zonos3();
                }
                DubbingTts::Say | DubbingTts::Siri => {}
            }
        }
    }

    /// Transcribe one utterance with the optional Desert Ant Voz model
    /// through the installed `desertant` CLI.
    fn desert_ant_transcribe(&self, samples: &[f32]) -> anyhow::Result<Transcript> {
        let temp = crate::desertant::TempFile::new("wav");
        isocast_speech::write_wav_mono(&temp.0, 16_000, samples)?;
        let started = std::time::Instant::now();
        let value = crate::desertant::run_json(&[
            "voz".to_string(),
            "--json".to_string(),
            temp.0.to_string_lossy().into_owned(),
        ])?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        Ok(parse_desert_ant_transcript(&value, elapsed_ms))
    }
}

fn parse_desert_ant_transcript(value: &Value, elapsed_ms: f64) -> Transcript {
    let entries = value
        .get("sentences")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .or_else(|| value.get("captions").and_then(Value::as_array));
    let mut segments = Vec::new();
    if let Some(entries) = entries {
        for entry in entries {
            let text = entry
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let seconds = |key: &str| entry.get(key).and_then(Value::as_f64).unwrap_or(0.0);
            segments.push(TranscriptSegment {
                start_ms: (seconds("start").max(0.0) * 1000.0).round() as u64,
                end_ms: (seconds("end").max(0.0) * 1000.0).round() as u64,
                text,
            });
        }
    }
    if segments.is_empty()
        && let Some(text) = value.get("text").and_then(Value::as_str)
    {
        let text = text.trim().to_string();
        if !text.is_empty() {
            segments.push(TranscriptSegment {
                start_ms: 0,
                end_ms: 0,
                text,
            });
        }
    }
    let language = value
        .get("language")
        .or_else(|| value.get("detected_language"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    Transcript {
        segments,
        elapsed_ms,
        language,
    }
}

struct WorkerHandle {
    config: WorkerConfig,
    route: usize,
    stop: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Owns the native speech workers, their pre-mix source taps, and status.
pub(crate) struct SpeechRuntime {
    shared: Arc<Shared>,
    workers: Mutex<HashMap<String, WorkerHandle>>,
    statuses: Mutex<Vec<SpeechPipelineStatus>>,
}

impl SpeechRuntime {
    pub(crate) fn new(
        cues: Arc<CueStore>,
        registry: ModelRegistry,
        epoch: Arc<AtomicI64>,
        dub: Arc<crate::dub::DubBus>,
    ) -> Arc<Self> {
        Arc::new(Self {
            shared: Arc::new(Shared {
                cues,
                registry,
                epoch,
                asr: Mutex::new(None),
                tiny_asr: Mutex::new(HashMap::new()),
                tiny_lid: Mutex::new(None),
                peel: Mutex::new(None),
                kirinki: Mutex::new(None),
                cohere: Mutex::new(None),
                parakeet: Mutex::new(None),
                parakeet_redux: Mutex::new(None),
                zonos3: Mutex::new(None),
                translators: Mutex::new(HashMap::new()),
                tts: Mutex::new(None),
                ecapa: Mutex::new(None),
                dub,
                dubbing: Mutex::new(DubbingDock::default()),
                warnings: Mutex::new(Vec::new()),
            }),
            workers: Mutex::new(HashMap::new()),
            statuses: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn cues(&self) -> &Arc<CueStore> {
        &self.shared.cues
    }

    /// Reconcile workers with the setup and the currently running sources.
    /// A source's tap is created only when a worker needs (re)starting.
    pub(crate) fn sync<F: Clone + Send + 'static>(
        &self,
        setup: &Setup,
        routes: &HashMap<String, (Arc<Routes<F>>, u32)>,
        from: crate::Time,
    ) {
        self.shared
            .dub
            .sync_tracks(crate::dub::dubbing_tracks(setup));
        let configs = worker_configs(setup);
        let by_source: HashMap<String, WorkerConfig> = configs
            .iter()
            .cloned()
            .map(|config| (config.source.clone(), config))
            .collect();
        let mut workers = self.workers.lock();
        let mut removed = Vec::new();
        let existing_sources: Vec<String> = workers.keys().cloned().collect();
        for source in existing_sources {
            let should_remove = by_source.contains_key(&source) && {
                let handle = workers.get(&source).unwrap();
                let route = routes.get(&source).map(|(r, _)| Arc::as_ptr(r) as usize);
                let same = handle.config == by_source[&source]
                    && route == Some(handle.route)
                    && handle.alive.load(Ordering::SeqCst);
                !same
            };
            if should_remove {
                if let Some(mut old) = workers.remove(&source) {
                    old.stop();
                    removed.push(old.config);
                }
            } else if !by_source.contains_key(&source)
                && let Some(mut old) = workers.remove(&source)
            {
                old.stop();
                removed.push(old.config);
            }
        }
        for config in &configs {
            if workers
                .get(&config.source)
                .is_some_and(|handle| handle.alive.load(Ordering::SeqCst))
            {
                continue;
            }
            let Some((route, channels)) = routes.get(&config.source) else {
                continue;
            };
            match route.tap_pcm(*channels, from) {
                Ok(feed) => {
                    let shared = self.shared.clone();
                    let worker_config = config.clone();
                    let stop = Arc::new(AtomicBool::new(false));
                    let alive = Arc::new(AtomicBool::new(true));
                    let thread_stop = stop.clone();
                    let thread_alive = alive.clone();
                    let thread_config = worker_config.clone();
                    let thread_shared = shared;
                    let thread = thread::Builder::new()
                        .name(format!("speech:{}", config.source))
                        .spawn(move || {
                            run_worker(thread_shared, thread_config, feed, thread_stop);
                            thread_alive.store(false, Ordering::SeqCst);
                        })
                        .ok();
                    workers.insert(
                        config.source.clone(),
                        WorkerHandle {
                            config: config.clone(),
                            route: Arc::as_ptr(route) as usize,
                            stop,
                            alive,
                            thread,
                        },
                    );
                }
                Err(err) => {
                    self.shared
                        .warn(format!("speech: could not tap {}: {err:#}", config.source));
                }
            }
        }
        drop(workers);
        let now = self.shared.epoch_ms(from);
        for config in removed {
            for pipeline in &config.subtitles {
                self.shared.cues.clear_source(&pipeline.pipeline, now);
            }
            for pipeline in &config.dubbing {
                self.shared.cues.clear_source(&pipeline.pipeline, now);
            }
        }
        self.shared.warnings.lock().clear();
        for config in &configs {
            for pipeline in &config.subtitles {
                if pipeline.settings.asr_engine == SubtitlesAsr::Trelis {
                    self.shared.warn(format!(
                        "speech: {} ({}): Trelis ASR is not included in this build; using native Whisper",
                        config.source, pipeline.pipeline
                    ));
                }
                if pipeline.settings.asr_engine == SubtitlesAsr::DesertAnt
                    && !crate::desertant::available()
                {
                    self.shared.warn(format!(
                        "speech: {} ({}): Desert Ant Voz needs the desertant CLI installed",
                        config.source, pipeline.pipeline
                    ));
                }
                let translates =
                    target_language(pipeline.settings.target_language).is_some_and(|target| {
                        pipeline.settings.source_language.language() != Some(target)
                    });
                if translates
                    && pipeline.settings.translator_backend == SubtitlesTranslator::Foundation
                {
                    self.shared.warn(format!(
                        "speech: {} ({}): Apple Foundation Models translation is not included in this build; using native OPUS-MT",
                        config.source, pipeline.pipeline
                    ));
                }
            }
            for pipeline in &config.dubbing {
                if pipeline.settings.asr_engine == SubtitlesAsr::Trelis {
                    self.shared.warn(format!(
                        "speech: {} ({}): Trelis ASR is not included in this build; using native Whisper",
                        config.source, pipeline.pipeline
                    ));
                }
                if pipeline.settings.asr_engine == SubtitlesAsr::DesertAnt
                    && !crate::desertant::available()
                {
                    self.shared.warn(format!(
                        "speech: {} ({}): Desert Ant Voz needs the desertant CLI installed",
                        config.source, pipeline.pipeline
                    ));
                }
                let translates = pipeline.settings.source_language.language()
                    != Some(pipeline.settings.target_language);
                if translates
                    && pipeline.settings.translator_backend == SubtitlesTranslator::Foundation
                {
                    self.shared.warn(format!(
                        "speech: {} ({}): Apple Foundation Models translation is not included in this build; using native OPUS-MT",
                        config.source, pipeline.pipeline
                    ));
                }
                if pipeline.settings.tts_engine == DubbingTts::Siri {
                    self.shared.warn(format!(
                        "speech: {} ({}): Siri voice synthesis is not available; choose Arbo or macOS say",
                        config.source, pipeline.pipeline
                    ));
                }
                if pipeline.settings.tts_engine == DubbingTts::EchoAir {
                    if !isocast_speech::echo_air_tts::available() {
                        self.shared.warn(format!(
                            "speech: {} ({}): Echo-Air needs the ptts CLI installed or ISOCAST_PTTS_BIN set",
                            config.source, pipeline.pipeline
                        ));
                    }
                    if pipeline.settings.target_language != SubtitlesLanguage::English {
                        self.shared.warn(format!(
                            "speech: {} ({}): Echo-Air speaks English only; choose English or ArboTTS",
                            config.source, pipeline.pipeline
                        ));
                    }
                }
                if pipeline.settings.tts_engine == DubbingTts::Atlas {
                    if !isocast_speech::atlas_tts::available() {
                        self.shared.warn(format!(
                            "speech: {} ({}): atlas-tts needs the atlas-tts helper installed or ISOCAST_ATLAS_TTS_BIN set",
                            config.source, pipeline.pipeline
                        ));
                    }
                    if pipeline.settings.target_language != SubtitlesLanguage::English {
                        self.shared.warn(format!(
                            "speech: {} ({}): atlas-tts speaks English only; choose English or ArboTTS",
                            config.source, pipeline.pipeline
                        ));
                    }
                }
            }
        }
        let mut statuses = Vec::new();
        for config in &configs {
            let running = self
                .workers
                .lock()
                .get(&config.source)
                .is_some_and(|handle| handle.alive.load(Ordering::SeqCst));
            for pipeline in &config.subtitles {
                let desert = pipeline.settings.asr_engine == SubtitlesAsr::DesertAnt;
                let tiny = pipeline.settings.asr_engine == SubtitlesAsr::TinyAsr;
                let peel = pipeline.settings.asr_engine == SubtitlesAsr::Peel;
                let kirinki = pipeline.settings.asr_engine == SubtitlesAsr::Kirinki;
                let cohere = pipeline.settings.asr_engine == SubtitlesAsr::Cohere;
                let parakeet = pipeline.settings.asr_engine == SubtitlesAsr::Parakeet;
                let parakeet_redux = pipeline.settings.asr_engine == SubtitlesAsr::ParakeetRedux;
                let model_id = whisper_model_id(pipeline.settings.source_language);
                let model = ModelRegistry::spec(model_id)
                    .map(|spec| self.shared.registry.status(spec))
                    .ok();
                let installed = if desert {
                    crate::desertant::available()
                } else if tiny {
                    tinyasr_ready(&self.shared.registry, pipeline.settings.source_language)
                } else if peel {
                    peel_ready(&self.shared.registry)
                } else if kirinki {
                    kirinki_ready(&self.shared.registry)
                } else if cohere {
                    cohere_ready(&self.shared.registry)
                } else if parakeet {
                    parakeet_ready(&self.shared.registry)
                } else if parakeet_redux {
                    parakeet_redux_ready(&self.shared.registry)
                } else {
                    model.as_ref().is_some_and(|m| m.installed)
                };
                let diarizes = pipeline.settings.diarize;
                let ecapa_ready = ecapa_model_ready(&self.shared.registry);
                let mut detail = if desert && !installed {
                    "waiting for the desertant CLI: install Desert Ant or choose Whisper"
                        .to_string()
                } else if desert {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Desert Ant Voz".to_string()
                    } else {
                        "listening; using Desert Ant Voz".to_string()
                    }
                } else if tiny && !installed {
                    "waiting for TinyASR models: not cached".to_string()
                } else if tiny {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with TinyASR".to_string()
                    } else {
                        "listening; using TinyASR".to_string()
                    }
                } else if peel && !installed {
                    "waiting for Peel Listen 1 models: not cached".to_string()
                } else if peel {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Peel Listen 1".to_string()
                    } else {
                        "listening; using Peel Listen 1".to_string()
                    }
                } else if kirinki && !installed {
                    "waiting for Kirinki-110M models: not cached".to_string()
                } else if kirinki {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Kirinki-110M".to_string()
                    } else {
                        "listening; using Kirinki-110M".to_string()
                    }
                } else if cohere && !installed {
                    "waiting for Cohere Transcribe models: not cached".to_string()
                } else if cohere {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Cohere Transcribe 2.0 Nano".to_string()
                    } else {
                        "listening; using Cohere Transcribe 2.0 Nano".to_string()
                    }
                } else if parakeet && !installed {
                    "waiting for Parakeet Ultra models: not cached".to_string()
                } else if parakeet {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Parakeet Ultra".to_string()
                    } else {
                        "listening; using Parakeet Ultra".to_string()
                    }
                } else if parakeet_redux && !installed {
                    "waiting for Parakeet Redux models: not cached".to_string()
                } else if parakeet_redux {
                    if !running {
                        "source audio is not running yet".to_string()
                    } else if diarizes && !ecapa_ready {
                        "listening; waiting for ECAPA speaker model".to_string()
                    } else if diarizes {
                        "listening; diarizing with Parakeet Redux".to_string()
                    } else {
                        "listening; using Parakeet Redux".to_string()
                    }
                } else if !whisper_available() {
                    "whisper.cpp is not linked in this build".to_string()
                } else if !installed {
                    format!(
                        "waiting for {}: not cached",
                        model.as_ref().map_or(model_id, |m| m.name.as_str())
                    )
                } else if !running {
                    "source audio is not running yet".to_string()
                } else if diarizes && !ecapa_ready {
                    "listening; waiting for ECAPA speaker model".to_string()
                } else if running {
                    if diarizes {
                        "listening; diarizing".to_string()
                    } else {
                        "listening".to_string()
                    }
                } else {
                    "source audio is not running yet".to_string()
                };
                let mut models = if desert {
                    if installed {
                        vec!["desert-ant-voz".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if tiny {
                    if installed {
                        tinyasr_models(pipeline.settings.source_language)
                    } else {
                        Vec::new()
                    }
                } else if peel {
                    if installed {
                        vec!["peel-listen-1".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if kirinki {
                    if installed {
                        vec!["kirinki-110m".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if cohere {
                    if installed {
                        vec!["cohere-nano".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if parakeet {
                    if installed {
                        vec!["parakeet-ultra".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if parakeet_redux {
                    if installed {
                        vec!["parakeet-redux".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if installed {
                    vec![model_id.to_string()]
                } else {
                    Vec::new()
                };
                if diarizes && ecapa_ready {
                    models.push("ecapa-voxceleb".to_string());
                }
                push_vad_status(&self.shared.registry, config.vad, &mut models);
                if let Some(target) = target_language(pipeline.settings.target_language)
                    && pipeline.settings.source_language.language() != Some(target)
                {
                    if translation_models_ready_for(
                        &self.shared.registry,
                        pipeline.settings.source_language,
                        target,
                    ) {
                        detail.push_str("; translating");
                        if let Some(prefix) =
                            opus_prefix_for(pipeline.settings.source_language, target)
                        {
                            models.push(prefix.to_string());
                        }
                    } else {
                        detail.push_str("; waiting for OPUS-MT models");
                    }
                }
                statuses.push(SpeechPipelineStatus {
                    source: config.source.clone(),
                    filter: pipeline.pipeline.clone(),
                    kind: "subtitles".into(),
                    enabled: true,
                    models,
                    detail: Some(detail),
                });
            }
            for pipeline in &config.dubbing {
                let desert = pipeline.settings.asr_engine == SubtitlesAsr::DesertAnt;
                let tiny = pipeline.settings.asr_engine == SubtitlesAsr::TinyAsr;
                let peel = pipeline.settings.asr_engine == SubtitlesAsr::Peel;
                let kirinki = pipeline.settings.asr_engine == SubtitlesAsr::Kirinki;
                let cohere = pipeline.settings.asr_engine == SubtitlesAsr::Cohere;
                let parakeet = pipeline.settings.asr_engine == SubtitlesAsr::Parakeet;
                let parakeet_redux = pipeline.settings.asr_engine == SubtitlesAsr::ParakeetRedux;
                let model_id = whisper_model_id(pipeline.settings.source_language);
                let model = ModelRegistry::spec(model_id)
                    .map(|spec| self.shared.registry.status(spec))
                    .ok();
                let installed = if desert {
                    crate::desertant::available()
                } else if tiny {
                    tinyasr_ready(&self.shared.registry, pipeline.settings.source_language)
                } else if peel {
                    peel_ready(&self.shared.registry)
                } else if kirinki {
                    kirinki_ready(&self.shared.registry)
                } else if cohere {
                    cohere_ready(&self.shared.registry)
                } else if parakeet {
                    parakeet_ready(&self.shared.registry)
                } else if parakeet_redux {
                    parakeet_redux_ready(&self.shared.registry)
                } else {
                    model.as_ref().is_some_and(|m| m.installed)
                };
                let target = pipeline.settings.target_language;
                let needs_translation =
                    pipeline.settings.source_language.language() != Some(target);
                let translation_ready = !needs_translation
                    || translation_models_ready_for(
                        &self.shared.registry,
                        pipeline.settings.source_language,
                        target,
                    );
                let arbo_ready = arbo_model_ready(&self.shared.registry, &pipeline.settings.voice);
                let echo = pipeline.settings.tts_engine == DubbingTts::EchoAir;
                let echo_model_ready = ModelRegistry::spec("echo-air")
                    .map(|spec| self.shared.registry.status(spec).installed)
                    .unwrap_or(false);
                let echo_ready =
                    echo && echo_model_ready && isocast_speech::echo_air_tts::available();
                let atlas = pipeline.settings.tts_engine == DubbingTts::Atlas;
                let atlas_model_ready = ModelRegistry::spec("atlas-tts")
                    .map(|spec| self.shared.registry.status(spec).installed)
                    .unwrap_or(false);
                let atlas_ready =
                    atlas && atlas_model_ready && isocast_speech::atlas_tts::available();
                let zonos = pipeline.settings.tts_engine == DubbingTts::Zonos3;
                let zonos_ready = zonos
                    && isocast_speech::zonos3::model_ready(&self.shared.registry)
                    && isocast_speech::zonos3::available();
                let diarizes = pipeline.settings.diarize;
                let ecapa_ready = ecapa_model_ready(&self.shared.registry);
                let mut detail = if desert && !installed {
                    "waiting for the desertant CLI: install Desert Ant or choose Whisper"
                        .to_string()
                } else if tiny && !installed {
                    "waiting for TinyASR models: not cached".to_string()
                } else if peel && !installed {
                    "waiting for Peel Listen 1 models: not cached".to_string()
                } else if kirinki && !installed {
                    "waiting for Kirinki-110M models: not cached".to_string()
                } else if cohere && !installed {
                    "waiting for Cohere Transcribe models: not cached".to_string()
                } else if parakeet && !installed {
                    "waiting for Parakeet Ultra models: not cached".to_string()
                } else if parakeet_redux && !installed {
                    "waiting for Parakeet Redux models: not cached".to_string()
                } else if !installed {
                    format!("waiting for {}: not cached", model_id)
                } else if !running {
                    "source audio is not running yet".to_string()
                } else if diarizes && !ecapa_ready {
                    "listening; waiting for ECAPA speaker model".to_string()
                } else if needs_translation && !translation_ready {
                    "listening; waiting for OPUS-MT models".to_string()
                } else if echo && !echo_ready {
                    "listening; waiting for Echo-Air model or ptts CLI".to_string()
                } else if atlas && !atlas_ready {
                    "listening; waiting for atlas-tts model or helper".to_string()
                } else if zonos && !zonos_ready {
                    "listening; waiting for ZONOS3-Mini model or zonos3-server".to_string()
                } else if !echo && !zonos && !atlas && !arbo_ready {
                    "listening; waiting for ArboTTS model".to_string()
                } else if desert {
                    if diarizes {
                        "listening; diarizing and dubbing with Desert Ant Voz".to_string()
                    } else {
                        "listening; dubbing with Desert Ant Voz".to_string()
                    }
                } else if tiny {
                    if diarizes {
                        "listening; diarizing and dubbing with TinyASR".to_string()
                    } else {
                        "listening; dubbing with TinyASR".to_string()
                    }
                } else if peel {
                    if diarizes {
                        "listening; diarizing and dubbing with Peel Listen 1".to_string()
                    } else {
                        "listening; dubbing with Peel Listen 1".to_string()
                    }
                } else if kirinki {
                    if diarizes {
                        "listening; diarizing and dubbing with Kirinki-110M".to_string()
                    } else {
                        "listening; dubbing with Kirinki-110M".to_string()
                    }
                } else if cohere {
                    if diarizes {
                        "listening; diarizing and dubbing with Cohere Transcribe 2.0 Nano"
                            .to_string()
                    } else {
                        "listening; dubbing with Cohere Transcribe 2.0 Nano".to_string()
                    }
                } else if parakeet {
                    if diarizes {
                        "listening; diarizing and dubbing with Parakeet Ultra".to_string()
                    } else {
                        "listening; dubbing with Parakeet Ultra".to_string()
                    }
                } else if parakeet_redux {
                    if diarizes {
                        "listening; diarizing and dubbing with Parakeet Redux".to_string()
                    } else {
                        "listening; dubbing with Parakeet Redux".to_string()
                    }
                } else if echo {
                    if diarizes {
                        "listening; diarizing and dubbing with Echo-Air".to_string()
                    } else {
                        "listening; dubbing with Echo-Air".to_string()
                    }
                } else if atlas {
                    if diarizes {
                        "listening; diarizing and dubbing with atlas-tts".to_string()
                    } else {
                        "listening; dubbing with atlas-tts".to_string()
                    }
                } else if zonos {
                    if diarizes {
                        "listening; diarizing and dubbing with ZONOS3-Mini".to_string()
                    } else {
                        "listening; dubbing with ZONOS3-Mini".to_string()
                    }
                } else if diarizes {
                    "listening; diarizing and dubbing".to_string()
                } else {
                    "listening; dubbing".to_string()
                };
                if echo && !echo_ready {
                    detail.push_str(" (Echo-Air model or ptts CLI missing)");
                } else if atlas && !atlas_ready {
                    detail.push_str(" (atlas-tts model or helper missing)");
                } else if zonos && !zonos_ready {
                    detail.push_str(" (ZONOS3-Mini model or zonos3-server missing)");
                } else if !echo && !atlas && !zonos && !arbo_ready {
                    detail.push_str(" (ArboTTS weights not cached)");
                }
                let mut models = if desert {
                    if installed {
                        vec!["desert-ant-voz".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if tiny {
                    if installed {
                        tinyasr_models(pipeline.settings.source_language)
                    } else {
                        Vec::new()
                    }
                } else if peel {
                    if installed {
                        vec!["peel-listen-1".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if kirinki {
                    if installed {
                        vec!["kirinki-110m".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if cohere {
                    if installed {
                        vec!["cohere-nano".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if parakeet {
                    if installed {
                        vec!["parakeet-ultra".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if parakeet_redux {
                    if installed {
                        vec!["parakeet-redux".to_string()]
                    } else {
                        Vec::new()
                    }
                } else if installed {
                    vec![model_id.to_string()]
                } else {
                    Vec::new()
                };
                if diarizes && ecapa_ready {
                    models.push("ecapa-voxceleb".to_string());
                }
                push_vad_status(&self.shared.registry, config.vad, &mut models);
                if translation_ready
                    && let Some(prefix) = opus_prefix_for(pipeline.settings.source_language, target)
                {
                    models.push(prefix.to_string());
                }
                if pipeline.settings.tts_engine == DubbingTts::Arbo
                    && arbo_ready
                    && let Ok(voice) = ArboVoice::parse(&pipeline.settings.voice)
                {
                    models.push(voice.id().to_string());
                }
                if echo {
                    if echo_model_ready {
                        models.push("echo-air".to_string());
                    }
                    if isocast_speech::echo_air_tts::available() {
                        models.push("ptts".to_string());
                    }
                }
                if atlas {
                    if atlas_model_ready {
                        models.push("atlas-tts".to_string());
                    }
                    if isocast_speech::atlas_tts::available() {
                        models.push("atlas-tts-helper".to_string());
                    }
                }
                if zonos {
                    if isocast_speech::zonos3::model_ready(&self.shared.registry) {
                        models.push("zonos3-mini".to_string());
                    }
                    if isocast_speech::zonos3::available() {
                        models.push("zonos3-server".to_string());
                    }
                }
                statuses.push(SpeechPipelineStatus {
                    source: config.source.clone(),
                    filter: pipeline.pipeline.clone(),
                    kind: "dubbing".into(),
                    enabled: true,
                    models,
                    detail: Some(detail),
                });
            }
        }
        *self.statuses.lock() = statuses;
    }

    pub(crate) fn status(&self) -> SpeechStatus {
        SpeechStatus {
            models: self.shared.registry.statuses(),
            pipelines: self.statuses.lock().clone(),
            warnings: self.shared.warnings.lock().clone(),
            alignment: Some(self.shared.cues.alignment_status()),
        }
    }

    /// Stop every worker and remove its tap.
    pub(crate) fn stop(&self) {
        let mut workers = self.workers.lock();
        for (_, mut worker) in workers.drain() {
            worker.stop();
        }
        self.statuses.lock().clear();
    }
}

impl Drop for SpeechRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

fn opus_prefix(source: SubtitlesLanguage, target: SubtitlesLanguage) -> Option<&'static str> {
    match (source, target) {
        (SubtitlesLanguage::English, SubtitlesLanguage::Indonesian) => Some("opus-mt-en-id"),
        (SubtitlesLanguage::Indonesian, SubtitlesLanguage::English) => Some("opus-mt-id-en"),
        _ => None,
    }
}

fn opus_prefix_for(source: SpeechLanguage, target: SubtitlesLanguage) -> Option<&'static str> {
    match source.language() {
        Some(source) => opus_prefix(source, target),
        None => match target {
            SubtitlesLanguage::English => Some("opus-mt-id-en"),
            SubtitlesLanguage::Indonesian => Some("opus-mt-en-id"),
        },
    }
}

fn translation_models_ready_for(
    registry: &ModelRegistry,
    source: SpeechLanguage,
    target: SubtitlesLanguage,
) -> bool {
    let source_ready = match source.language() {
        Some(source) => source == target || translation_models_ready(registry, source, target),
        // Automatic detection may be the target language already, or the
        // one other supported language, which needs its translation pair.
        None => target == SubtitlesLanguage::English || target == SubtitlesLanguage::Indonesian,
    };
    source_ready
        && opus_prefix_for(source, target).is_none_or(|prefix| {
            ["encoder", "decoder", "tokenizer"].iter().all(|suffix| {
                ModelRegistry::spec(&format!("{prefix}-{suffix}"))
                    .map(|spec| registry.status(spec).installed)
                    .unwrap_or(false)
            })
        })
}

fn translation_models_ready(
    registry: &ModelRegistry,
    source: SubtitlesLanguage,
    target: SubtitlesLanguage,
) -> bool {
    let Some(prefix) = opus_prefix(source, target) else {
        return false;
    };
    ["encoder", "decoder", "tokenizer"].iter().all(|suffix| {
        ModelRegistry::spec(&format!("{prefix}-{suffix}"))
            .map(|spec| registry.status(spec).installed)
            .unwrap_or(false)
    })
}

fn ecapa_model_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("ecapa-voxceleb")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

fn arbo_model_ready(registry: &ModelRegistry, voice: &str) -> bool {
    ArboVoice::parse(voice)
        .ok()
        .and_then(|voice| ModelRegistry::spec(voice.id()).ok())
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

fn target_language(target: SubtitlesTargetLanguage) -> Option<SubtitlesLanguage> {
    match target {
        SubtitlesTargetLanguage::None => None,
        SubtitlesTargetLanguage::English => Some(SubtitlesLanguage::English),
        SubtitlesTargetLanguage::Indonesian => Some(SubtitlesLanguage::Indonesian),
    }
}

/// Which speaker keys a subtitle cue should publish for. A diarized
/// pipeline publishes both its speaker slot and the mixed key (so a textbox
/// with no speaker selected still shows the active speaker); partial cues
/// and utterances without a speaker are skipped.
fn subtitle_cue_speakers(
    settings: &Subtitles,
    state: SubtitleCueState,
    speaker: Option<u8>,
) -> Option<Vec<Option<u8>>> {
    if !settings.diarize {
        return Some(vec![None]);
    }
    if state != SubtitleCueState::Final {
        return None;
    }
    speaker.map(|speaker| vec![Some(speaker), None])
}

/// Whether a dubbing pipeline should synthesize an utterance assigned to
/// `speaker`.
fn dubbing_routes(settings: &Dubbing, speaker: Option<u8>) -> bool {
    if !settings.diarize {
        return true;
    }
    let Some(speaker) = speaker else {
        return false;
    };
    settings.speaker.is_none_or(|wanted| wanted == speaker)
}

fn assign_speaker(
    shared: &Shared,
    diarizer: &mut OnlineDiarizer,
    samples: &[f32],
    source: &str,
) -> Option<u8> {
    let ecapa = match shared.ecapa() {
        Ok(ecapa) => ecapa,
        Err(err) => {
            shared.warn(format!(
                "speech: {source}: ECAPA speaker model unavailable: {err:#}"
            ));
            return None;
        }
    };
    let embedding = match ecapa.lock().embed_audio(samples) {
        Ok(embedding) => embedding,
        Err(err) => {
            shared.warn(format!(
                "speech: {source}: speaker embedding failed: {err:#}"
            ));
            return None;
        }
    };
    let slot = diarizer.assign(&embedding);
    diarizer.confirm(&embedding);
    Some((slot + 1).min(u8::MAX as usize) as u8)
}

#[derive(Clone)]
struct SpeechJob {
    samples: Vec<f32>,
    start_ms: u64,
    end_ms: u64,
    current_ms: u64,
    state: SubtitleCueState,
    seq: u64,
}

/// How long a partial cue stays active after it is published. It is longer
/// than the VAD partial interval so a transcription round that skips a
/// partial never leaves a blank caption while someone is talking.
const PARTIAL_HOLD_MS: u64 = 2_500;

/// Longest a synthesized dub clip may run past its source utterance before
/// ArboTTS is asked to speak it faster, so back-to-back speech does not grow
/// a queue that pushes later clips past the realtime target.
const DUB_MAX_EXTRA_MS: u64 = 150;
const DUB_MAX_SPEED: f32 = 1.5;

fn dub_speed(audio_ms: u64, speech_ms: u64) -> f32 {
    let budget = speech_ms.saturating_add(DUB_MAX_EXTRA_MS).max(500);
    if audio_ms <= budget {
        1.0
    } else {
        (audio_ms as f32 / budget as f32).clamp(1.0, DUB_MAX_SPEED)
    }
}

fn speech_hold(state: SubtitleCueState, duration_ms: u64) -> u64 {
    match state {
        SubtitleCueState::Partial => PARTIAL_HOLD_MS,
        SubtitleCueState::Final => (duration_ms + 1_500).clamp(3_000, 8_000),
    }
}

#[allow(clippy::chunks_exact_to_as_chunks)]
fn run_worker(shared: Arc<Shared>, config: WorkerConfig, feed: PcmFeed, stop: Arc<AtomicBool>) {
    let queue: Arc<(Mutex<VecDeque<SpeechJob>>, Condvar)> =
        Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
    let done = Arc::new(AtomicBool::new(false));
    let latest = Arc::new(AtomicU64::new(0));
    let processor = {
        let shared = shared.clone();
        let config = config.clone();
        let stop = stop.clone();
        let queue = queue.clone();
        let done = done.clone();
        let latest = latest.clone();
        thread::Builder::new()
            .name(format!("speech-process:{}", config.source))
            .spawn(move || {
                shared.warm(&config);
                let mut diarizer = config
                    .diarization
                    .as_ref()
                    .map(|cfg| OnlineDiarizer::with_limit(cfg.threshold, cfg.max_speakers));
                loop {
                    let job = {
                        let mut jobs = queue.0.lock();
                        loop {
                            if stop.load(Ordering::SeqCst) {
                                return;
                            }
                            if let Some(job) = jobs.pop_front() {
                                break job;
                            }
                            if done.load(Ordering::SeqCst) {
                                return;
                            }
                            jobs = queue
                                .1
                                .wait_timeout(jobs, Duration::from_millis(50))
                                .unwrap_or_else(|err| err.into_inner())
                                .0;
                        }
                    };
                    if job.state == SubtitleCueState::Partial
                        && job.seq < latest.load(Ordering::Relaxed)
                    {
                        continue;
                    }
                    process_speech_job(&shared, &config, &mut diarizer, &job, &latest);
                }
            })
            .ok()
    };
    enum VadBackend {
        Energy(Box<EnergyVad>),
        Silero(Box<SileroVad>),
    }
    impl VadBackend {
        fn push(&mut self, samples: &[f32], start_ms: u64) -> Vec<VadEvent> {
            match self {
                Self::Energy(vad) => vad.push(samples, start_ms),
                Self::Silero(vad) => vad.push(samples, start_ms),
            }
        }
    }
    let mut vad = match config.vad {
        SpeechVad::Energy => VadBackend::Energy(Box::new(EnergyVad::new(
            crate::SAMPLE_RATE,
            VadConfig::live(),
        ))),
        SpeechVad::Silero => match SileroVad::load(&shared.registry, VadConfig::live()) {
            Ok(vad) => VadBackend::Silero(Box::new(vad)),
            Err(err) => {
                shared.warn(format!(
                    "speech: {}: Silero VAD unavailable ({err:#}); using energy VAD",
                    config.source
                ));
                VadBackend::Energy(Box::new(EnergyVad::new(
                    crate::SAMPLE_RATE,
                    VadConfig::live(),
                )))
            }
        },
    };
    let mut seq = 0u64;
    while !stop.load(Ordering::SeqCst) {
        let chunk = match feed_chunks(&feed).recv_timeout(Duration::from_millis(50)) {
            Ok(chunk) => chunk,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mono: Vec<f32> = chunk
            .samples
            .chunks_exact(2)
            .map(|frame| (frame[0] + frame[1]) * 0.5)
            .collect();
        let start_ms = shared.epoch_ms(chunk.pts);
        let current_ms = start_ms + (mono.len() as u64 * 1000 / u64::from(crate::SAMPLE_RATE));
        let events = vad.push(&mono, start_ms);
        for event in events {
            let (samples, start_ms, end_ms, state) = match event {
                VadEvent::Partial {
                    samples_16k,
                    start_ms,
                    end_ms,
                } => (samples_16k, start_ms, end_ms, SubtitleCueState::Partial),
                VadEvent::Utterance {
                    samples_16k,
                    start_ms,
                    end_ms,
                    ..
                } => (samples_16k, start_ms, end_ms, SubtitleCueState::Final),
                VadEvent::Started { .. } | VadEvent::Ended { .. } => continue,
            };
            seq = seq.wrapping_add(1);
            latest.store(seq, Ordering::Relaxed);
            let mut jobs = queue.0.lock();
            // Partials are best-effort: replace any waiting partial with the
            // newest one, and a final utterance supersedes pending partials of
            // the same speech. The audio reader never blocks on a model.
            jobs.retain(|job| job.state != SubtitleCueState::Partial);
            jobs.push_back(SpeechJob {
                samples,
                start_ms,
                end_ms,
                current_ms,
                state,
                seq,
            });
            drop(jobs);
            queue.1.notify_one();
        }
    }
    done.store(true, Ordering::SeqCst);
    queue.1.notify_all();
    if let Some(processor) = processor {
        let _ = processor.join();
    }
}

fn job_window(job: &SpeechJob, hold_ms: u64, now_ms: u64) -> (u64, u64) {
    // Timestamp the display window against the live timeline. If model or
    // translation latency made the audio timestamp late, the cue still gets
    // its full hold from now instead of expiring before it is shown.
    let start = job.start_ms.min(now_ms);
    let end = job
        .current_ms
        .max(job.end_ms)
        .max(now_ms)
        .saturating_add(hold_ms);
    (start, end)
}

fn resolve_spoken_language(requested: SpeechLanguage, detected: Option<&str>) -> SubtitlesLanguage {
    requested
        .language()
        .or_else(|| detected.and_then(SubtitlesLanguage::parse_code))
        .unwrap_or(SubtitlesLanguage::English)
}

#[allow(clippy::too_many_arguments)]
fn complete_dub(
    shared: &Shared,
    config: &WorkerConfig,
    pipeline: &DubbingPipeline,
    engine: &str,
    target: SubtitlesLanguage,
    voice: &str,
    synth_ms: u64,
    samples: Vec<f32>,
    text: &str,
    job: &SpeechJob,
    asr_ms: Option<u64>,
    translate_ms: Option<u64>,
) {
    if samples.is_empty() {
        return;
    }
    let audio_ms = (samples.len() as u64 * 1000) / 48_000;
    let track_id = crate::dub::dub_track_id(&config.source, &pipeline.pipeline);
    let live = pipeline.settings.live;
    let now = shared.cues.now_ms();
    let stream_delay_ms = shared.cues.program_delay_ms();
    let (playback_ms, delay_ms, output, expected_start_ms) = if live {
        let target_ms = job.start_ms.saturating_add(stream_delay_ms);
        let requested_ms = if stream_delay_ms > 0 {
            target_ms.max(now.saturating_add(40))
        } else {
            now.saturating_add(40)
        };
        let start = shared
            .dub
            .schedule(&track_id, (requested_ms as i64) * 48, samples.clone());
        let playback_ms = (start.max(0) as u64) / 48;
        (
            playback_ms,
            playback_ms.saturating_sub(job.start_ms),
            if stream_delay_ms > 0 {
                "stream"
            } else {
                "preview"
            },
            target_ms,
        )
    } else {
        (job.start_ms, 0, "vod", job.start_ms)
    };
    shared.record_dub(&DubRecord {
        source: &config.source,
        pipeline: &pipeline.pipeline,
        engine,
        target: target.code(),
        voice,
        synth_ms,
        audio_ms,
        delay_ms,
        time_ms: job.start_ms,
        speech_end_ms: job.end_ms,
        playback_ms,
        live,
        text,
    });
    shared.dub.archive_clip(crate::dub::DubClip {
        track_id,
        source: config.source.clone(),
        pipeline: pipeline.pipeline.clone(),
        target_language: target.code().to_string(),
        engine: engine.to_string(),
        voice: voice.to_string(),
        speech_start_ms: job.start_ms,
        speech_end_ms: job.end_ms,
        playback_start_ms: live.then_some(playback_ms),
        audio_ms,
        synth_ms,
        samples,
        text: text.to_string(),
    });
    let stage_ms = CueStageTimings {
        asr_ms,
        translate_ms,
        tts_ms: Some(synth_ms),
        publish_ms: Some(now.saturating_sub(job.start_ms)),
    };
    shared.cues.record_alignment(AlignmentRecord {
        source: config.source.clone(),
        pipeline: pipeline.pipeline.clone(),
        kind: "dub".into(),
        language: target.code().into(),
        speaker: None,
        state: None,
        speech_start_ms: job.start_ms,
        speech_end_ms: job.end_ms,
        published_ms: Some(now),
        presentation_start_ms: Some(playback_ms),
        presentation_end_ms: Some(playback_ms.saturating_add(audio_ms)),
        drift_ms: playback_ms as i64 - expected_start_ms as i64,
        output: output.into(),
        stage_ms,
    });
}

#[allow(clippy::too_many_arguments)]
fn process_speech_job(
    shared: &Shared,
    config: &WorkerConfig,
    diarizer: &mut Option<OnlineDiarizer>,
    job: &SpeechJob,
    latest: &AtomicU64,
) {
    let samples = &job.samples;
    let start_ms = job.start_ms;
    let end_ms = job.end_ms;
    let state = job.state;
    let duration = end_ms.saturating_sub(start_ms);
    let hold = speech_hold(state, duration);
    let stream_delay_ms = shared.cues.program_delay_ms();
    let mut language_engines: Vec<(SpeechLanguage, SubtitlesAsr)> = Vec::new();
    for pipeline in &config.subtitles {
        let pair = (
            pipeline.settings.source_language,
            pipeline.settings.asr_engine,
        );
        if !language_engines.contains(&pair) {
            language_engines.push(pair);
        }
    }
    for pipeline in &config.dubbing {
        let pair = (
            pipeline.settings.source_language,
            pipeline.settings.asr_engine,
        );
        if !language_engines.contains(&pair) {
            language_engines.push(pair);
        }
    }
    // Try automatic detection first, so explicit pipelines with the same
    // engine can reuse its transcript instead of running ASR twice.
    language_engines.sort_by_key(|(language, _)| u8::from(*language != SpeechLanguage::Auto));
    let mut translations: HashMap<
        (SubtitlesLanguage, SubtitlesLanguage),
        (Option<String>, Option<u64>),
    > = HashMap::new();
    let mut done_languages: Vec<(SubtitlesAsr, SubtitlesLanguage)> = Vec::new();
    let mut utterance_speaker: Option<Option<u8>> = None;
    for (requested_language, engine) in language_engines {
        if state == SubtitleCueState::Partial && job.seq < latest.load(Ordering::Relaxed) {
            return;
        }
        if let Some(language) = requested_language.language()
            && done_languages.contains(&(engine, language))
        {
            continue;
        }
        // Diarized subtitles publish only final utterances, and dubbing
        // never publishes partials.
        if state == SubtitleCueState::Partial
            && !config.subtitles.iter().any(|pipeline| {
                pipeline.settings.asr_engine == engine
                    && !pipeline.settings.diarize
                    && (pipeline.settings.source_language.language().is_none()
                        || requested_language.language().is_none()
                        || pipeline.settings.source_language == requested_language)
            })
        {
            continue;
        }
        let asr_began = std::time::Instant::now();
        let transcript_result = match engine {
            SubtitlesAsr::Whisper | SubtitlesAsr::Trelis => {
                let code = requested_language.language().map_or("", |lang| lang.code());
                shared
                    .asr(requested_language)
                    .transcribe_live(samples, code, false)
            }
            SubtitlesAsr::TinyAsr => shared.tiny_asr_transcribe(requested_language, samples),
            SubtitlesAsr::Peel => match requested_language.language() {
                Some(SubtitlesLanguage::Indonesian) => {
                    Err(anyhow::anyhow!("Peel Listen 1 understands English only"))
                }
                _ => shared.peel().and_then(|asr| asr.transcribe(samples)),
            },
            SubtitlesAsr::Kirinki => match requested_language.language() {
                Some(SubtitlesLanguage::Indonesian) => {
                    Err(anyhow::anyhow!("Kirinki-110M understands English only"))
                }
                _ => shared.kirinki().and_then(|asr| asr.transcribe(samples)),
            },
            SubtitlesAsr::Cohere => match requested_language.language() {
                Some(SubtitlesLanguage::Indonesian) => Err(anyhow::anyhow!(
                    "Cohere Transcribe 2.0 Nano does not support Indonesian"
                )),
                Some(SubtitlesLanguage::English) => shared
                    .cohere()
                    .and_then(|asr| asr.transcribe(samples, Some("en"))),
                None => shared
                    .cohere()
                    .and_then(|asr| asr.transcribe(samples, None)),
            },
            SubtitlesAsr::Parakeet => match requested_language.language() {
                Some(SubtitlesLanguage::Indonesian) => Err(anyhow::anyhow!(
                    "Parakeet Ultra covers 25 European languages and does not support Indonesian"
                )),
                Some(SubtitlesLanguage::English) => shared
                    .parakeet()
                    .and_then(|asr| asr.transcribe(samples, Some("en"))),
                None => shared
                    .parakeet()
                    .and_then(|asr| asr.transcribe(samples, None)),
            },
            SubtitlesAsr::ParakeetRedux => match requested_language.language() {
                Some(SubtitlesLanguage::Indonesian) => Err(anyhow::anyhow!(
                    "Parakeet Redux covers 25 European languages and does not support Indonesian"
                )),
                Some(SubtitlesLanguage::English) => shared
                    .parakeet_redux()
                    .and_then(|asr| asr.transcribe(samples, Some("en"))),
                None => shared
                    .parakeet_redux()
                    .and_then(|asr| asr.transcribe(samples, None)),
            },
            SubtitlesAsr::DesertAnt => shared.desert_ant_transcribe(samples),
        };
        let asr_ms = asr_began.elapsed().as_millis() as u64;
        let transcript = match transcript_result {
            Ok(transcript) => transcript,
            Err(err) => {
                shared.warn(format!(
                    "speech: {} ({}): {err:#}",
                    config.source,
                    requested_language.code()
                ));
                continue;
            }
        };
        let language = resolve_spoken_language(requested_language, transcript.language.as_deref());
        if done_languages.contains(&(engine, language)) {
            continue;
        }
        let text = clean_transcript(&transcript.text());
        if text.is_empty() {
            continue;
        }
        done_languages.push((engine, language));
        if state == SubtitleCueState::Partial && job.seq < latest.load(Ordering::Relaxed) {
            return;
        }
        let speaker = if state == SubtitleCueState::Final && config.diarization.is_some() {
            if utterance_speaker.is_none() {
                let assigned = diarizer
                    .as_mut()
                    .map(|diarizer| assign_speaker(shared, diarizer, samples, &config.source));
                utterance_speaker = Some(assigned.flatten());
            }
            utterance_speaker.flatten()
        } else {
            None
        };
        let mut translate = |source: SubtitlesLanguage,
                             target: SubtitlesLanguage,
                             text: &str|
         -> (Option<String>, Option<u64>) {
            if target == source {
                return (Some(text.to_owned()), Some(0));
            }
            let key = (source, target);
            if let Some(cached) = translations.get(&key) {
                return cached.clone();
            }
            let began = std::time::Instant::now();
            let result = match shared.translate(source.code(), target.code(), text) {
                Ok(translated) => {
                    let translated = clean_transcript(&translated);
                    if translated.is_empty() {
                        shared.warn(format!(
                            "speech: {} translation {} -> {} returned empty text",
                            config.source,
                            source.code(),
                            target.code()
                        ));
                        None
                    } else {
                        Some(translated)
                    }
                }
                Err(err) => {
                    shared.warn(format!(
                        "speech: {} translation {} -> {}: {err:#}",
                        config.source,
                        source.code(),
                        target.code()
                    ));
                    None
                }
            };
            let result = (result, Some(began.elapsed().as_millis() as u64));
            translations.insert(key, result.clone());
            result
        };
        if state == SubtitleCueState::Final
            && let Some(slot) = speaker
        {
            let now = shared.cues.now_ms();
            let (_, until) = job_window(job, hold, now);
            let mut diarizing: Vec<&str> = config
                .subtitles
                .iter()
                .filter(|pipeline| pipeline.settings.diarize)
                .map(|pipeline| pipeline.pipeline.as_str())
                .chain(
                    config
                        .dubbing
                        .iter()
                        .filter(|pipeline| pipeline.settings.diarize)
                        .map(|pipeline| pipeline.pipeline.as_str()),
                )
                .collect();
            diarizing.sort();
            diarizing.dedup();
            for pipeline in diarizing {
                shared.cues.activate_speaker(pipeline, slot, until, now);
            }
        }
        for pipeline in &config.subtitles {
            if pipeline.settings.asr_engine != engine
                || pipeline
                    .settings
                    .source_language
                    .language()
                    .is_some_and(|source| source != language)
            {
                continue;
            }
            if state == SubtitleCueState::Partial && job.seq < latest.load(Ordering::Relaxed) {
                return;
            }
            let Some(cue_speakers) = subtitle_cue_speakers(&pipeline.settings, state, speaker)
            else {
                continue;
            };
            for cue_speaker in cue_speakers {
                let now = shared.cues.now_ms();
                let (start, end) = job_window(job, hold, now);
                let stage = CueStageTimings {
                    asr_ms: Some(asr_ms),
                    translate_ms: None,
                    tts_ms: None,
                    publish_ms: Some(now.saturating_sub(job.start_ms)),
                };
                let cue = SubtitleCue {
                    source: pipeline.pipeline.clone(),
                    filter: "speech".into(),
                    language,
                    speaker: cue_speaker,
                    start_ms: start,
                    end_ms: end,
                    speech_end_ms: Some(job.end_ms),
                    text: text.clone(),
                    state,
                    delay_ms: now.saturating_sub(job.start_ms),
                    translated: false,
                    published_ms: Some(now),
                    stage_ms: Some(stage),
                };
                shared.cues.publish(cue.clone(), now);
                shared.cues.record_alignment(AlignmentRecord {
                    source: config.source.clone(),
                    pipeline: pipeline.pipeline.clone(),
                    kind: "subtitle".into(),
                    language: language.code().into(),
                    speaker: cue_speaker,
                    state: Some(state),
                    speech_start_ms: start,
                    speech_end_ms: job.end_ms,
                    published_ms: Some(now),
                    presentation_start_ms: Some(now),
                    presentation_end_ms: Some(end),
                    drift_ms: now as i64 - start as i64,
                    output: "preview".into(),
                    stage_ms: stage,
                });
                if stream_delay_ms > 0 {
                    let target_ms = start.saturating_add(stream_delay_ms);
                    let presentation = now.max(target_ms);
                    shared.cues.record_alignment(AlignmentRecord {
                        source: config.source.clone(),
                        pipeline: pipeline.pipeline.clone(),
                        kind: "subtitle".into(),
                        language: language.code().into(),
                        speaker: cue_speaker,
                        state: Some(state),
                        speech_start_ms: start,
                        speech_end_ms: job.end_ms,
                        published_ms: Some(now),
                        presentation_start_ms: Some(presentation),
                        presentation_end_ms: Some(end.saturating_add(stream_delay_ms)),
                        drift_ms: presentation as i64 - target_ms as i64,
                        output: "stream".into(),
                        stage_ms: stage,
                    });
                }
                if let Some(target) = target_language(pipeline.settings.target_language)
                    && target != language
                {
                    let (translated, translate_ms) = translate(language, target, &text);
                    if let Some(translated) = translated {
                        let now = shared.cues.now_ms();
                        let (start, end) = job_window(job, hold, now);
                        let stage = CueStageTimings {
                            asr_ms: Some(asr_ms),
                            translate_ms,
                            tts_ms: None,
                            publish_ms: Some(now.saturating_sub(job.start_ms)),
                        };
                        let cue = SubtitleCue {
                            source: pipeline.pipeline.clone(),
                            filter: "speech".into(),
                            language: target,
                            speaker: cue_speaker,
                            start_ms: start,
                            end_ms: end,
                            speech_end_ms: Some(job.end_ms),
                            text: translated,
                            state,
                            delay_ms: now.saturating_sub(job.start_ms),
                            translated: true,
                            published_ms: Some(now),
                            stage_ms: Some(stage),
                        };
                        shared.cues.publish(cue, now);
                        shared.cues.record_alignment(AlignmentRecord {
                            source: config.source.clone(),
                            pipeline: pipeline.pipeline.clone(),
                            kind: "subtitle".into(),
                            language: target.code().into(),
                            speaker: cue_speaker,
                            state: Some(state),
                            speech_start_ms: start,
                            speech_end_ms: job.end_ms,
                            published_ms: Some(now),
                            presentation_start_ms: Some(now),
                            presentation_end_ms: Some(end),
                            drift_ms: now as i64 - start as i64,
                            output: "preview".into(),
                            stage_ms: stage,
                        });
                        if stream_delay_ms > 0 {
                            let target_ms = start.saturating_add(stream_delay_ms);
                            let presentation = now.max(target_ms);
                            shared.cues.record_alignment(AlignmentRecord {
                                source: config.source.clone(),
                                pipeline: pipeline.pipeline.clone(),
                                kind: "subtitle".into(),
                                language: target.code().into(),
                                speaker: cue_speaker,
                                state: Some(state),
                                speech_start_ms: start,
                                speech_end_ms: job.end_ms,
                                published_ms: Some(now),
                                presentation_start_ms: Some(presentation),
                                presentation_end_ms: Some(end.saturating_add(stream_delay_ms)),
                                drift_ms: presentation as i64 - target_ms as i64,
                                output: "stream".into(),
                                stage_ms: stage,
                            });
                        }
                    }
                }
            }
        }
        if state == SubtitleCueState::Final {
            for pipeline in &config.dubbing {
                if pipeline.settings.asr_engine != engine
                    || pipeline
                        .settings
                        .source_language
                        .language()
                        .is_some_and(|source| source != language)
                {
                    continue;
                }
                if !dubbing_routes(&pipeline.settings, speaker) {
                    continue;
                }
                let target = pipeline.settings.target_language;
                let (dub_text, translate_ms) = translate(language, target, &text);
                let Some(dub_text) = dub_text else {
                    continue;
                };
                match pipeline.settings.tts_engine {
                    DubbingTts::Arbo => {
                        let voice = match ArboVoice::parse(&pipeline.settings.voice) {
                            Ok(voice) => voice,
                            Err(err) => {
                                shared.warn(format!(
                                    "speech: {} ({}): {err}",
                                    config.source, pipeline.pipeline
                                ));
                                continue;
                            }
                        };
                        match shared.arbo(voice) {
                            Ok(tts) => {
                                let began = std::time::Instant::now();
                                let speech_ms = job.end_ms.saturating_sub(job.start_ms);
                                let mut synthesized = {
                                    let mut tts = tts.lock();
                                    tts.synthesize(&dub_text, 1.0)
                                };
                                if let Ok(audio) = &synthesized {
                                    let audio_ms =
                                        (audio.samples.len() as u64 * 1000).saturating_div(48_000);
                                    let speed = dub_speed(audio_ms, speech_ms);
                                    if speed > 1.0
                                        && let Ok(faster) = {
                                            let mut tts = tts.lock();
                                            tts.synthesize(&dub_text, speed)
                                        }
                                        && !faster.samples.is_empty()
                                    {
                                        synthesized = Ok(faster);
                                    }
                                }
                                let synth_ms = began.elapsed().as_millis() as u64;
                                match synthesized {
                                    Ok(audio) if !audio.samples.is_empty() => complete_dub(
                                        shared,
                                        config,
                                        pipeline,
                                        "arbo",
                                        target,
                                        &pipeline.settings.voice,
                                        synth_ms,
                                        audio.samples,
                                        &dub_text,
                                        job,
                                        Some(asr_ms),
                                        translate_ms,
                                    ),
                                    Ok(_) => {}
                                    Err(err) => shared.warn(format!(
                                        "speech: {} ({}): synthesis failed: {err:#}",
                                        config.source, pipeline.pipeline
                                    )),
                                }
                            }
                            Err(err) => shared.warn(format!(
                                "speech: {} ({}): ArboTTS unavailable: {err:#}",
                                config.source, pipeline.pipeline
                            )),
                        }
                    }
                    DubbingTts::Say => {
                        let requested = pipeline.settings.voice.trim();
                        let voice = if requested.is_empty() || matches!(requested, "nina" | "omar")
                        {
                            match target {
                                SubtitlesLanguage::English => "Samantha",
                                SubtitlesLanguage::Indonesian => "Damayanti",
                            }
                        } else {
                            requested
                        };
                        let began = std::time::Instant::now();
                        let spoken = isocast_speech::say_voice(&dub_text, voice);
                        let synth_ms = began.elapsed().as_millis() as u64;
                        match spoken {
                            Ok(samples) if !samples.is_empty() => complete_dub(
                                shared,
                                config,
                                pipeline,
                                "say",
                                target,
                                voice,
                                synth_ms,
                                samples,
                                &dub_text,
                                job,
                                Some(asr_ms),
                                translate_ms,
                            ),
                            Ok(_) => {}
                            Err(err) => shared.warn(format!(
                                "speech: {} ({}): macOS say voice {voice:?} failed: {err:#}",
                                config.source, pipeline.pipeline
                            )),
                        }
                    }
                    DubbingTts::EchoAir => {
                        if target != SubtitlesLanguage::English {
                            shared.warn(format!(
                                "speech: {} ({}): Echo-Air speaks English only; choose English or ArboTTS",
                                config.source, pipeline.pipeline
                            ));
                            continue;
                        }
                        match isocast_speech::echo_air_tts::synthesize(&dub_text, &shared.registry)
                        {
                            Ok(audio) if !audio.samples.is_empty() => {
                                let synth_ms = audio.elapsed_ms.round() as u64;
                                complete_dub(
                                    shared,
                                    config,
                                    pipeline,
                                    "echo_air",
                                    target,
                                    "default",
                                    synth_ms,
                                    audio.samples,
                                    &dub_text,
                                    job,
                                    Some(asr_ms),
                                    translate_ms,
                                );
                            }
                            Ok(_) => {}
                            Err(err) => shared.warn(format!(
                                "speech: {} ({}): Echo-Air unavailable: {err:#}",
                                config.source, pipeline.pipeline
                            )),
                        }
                    }
                    DubbingTts::Atlas => {
                        if target != SubtitlesLanguage::English {
                            shared.warn(format!(
                                "speech: {} ({}): atlas-tts speaks English only; choose English or ArboTTS",
                                config.source, pipeline.pipeline
                            ));
                            continue;
                        }
                        match isocast_speech::atlas_tts::synthesize(&dub_text, &shared.registry) {
                            Ok(audio) if !audio.samples.is_empty() => {
                                let synth_ms = audio.elapsed_ms.round() as u64;
                                complete_dub(
                                    shared,
                                    config,
                                    pipeline,
                                    "atlas",
                                    target,
                                    "default",
                                    synth_ms,
                                    audio.samples,
                                    &dub_text,
                                    job,
                                    Some(asr_ms),
                                    translate_ms,
                                );
                            }
                            Ok(_) => {}
                            Err(err) => shared.warn(format!(
                                "speech: {} ({}): atlas-tts unavailable: {err:#}",
                                config.source, pipeline.pipeline
                            )),
                        }
                    }
                    DubbingTts::Zonos3 => match shared.zonos3() {
                        Ok(server) => {
                            let synthesized = server.lock().synthesize(&dub_text);
                            match synthesized {
                                Ok(audio) if !audio.samples.is_empty() => {
                                    let synth_ms = audio.elapsed_ms.round() as u64;
                                    complete_dub(
                                        shared,
                                        config,
                                        pipeline,
                                        "zonos3",
                                        target,
                                        "default",
                                        synth_ms,
                                        audio.samples,
                                        &dub_text,
                                        job,
                                        Some(asr_ms),
                                        translate_ms,
                                    );
                                }
                                Ok(_) => {}
                                Err(err) => shared.warn(format!(
                                    "speech: {} ({}): ZONOS3-Mini synthesis failed: {err:#}",
                                    config.source, pipeline.pipeline
                                )),
                            }
                        }
                        Err(err) => shared.warn(format!(
                            "speech: {} ({}): ZONOS3-Mini unavailable: {err:#}",
                            config.source, pipeline.pipeline
                        )),
                    },
                    DubbingTts::Siri => {
                        shared.warn(format!(
                            "speech: {} ({}): optional Siri voice adapter is not available",
                            config.source, pipeline.pipeline
                        ));
                    }
                }
            }
        }
    }
}
fn feed_chunks(feed: &PcmFeed) -> &std::sync::mpsc::Receiver<crate::record::PcmChunk> {
    &feed.chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use isocast_protocol::SubtitlesLanguage;
    use std::sync::atomic::AtomicU64;

    fn cue(start_ms: u64, end_ms: u64, text: &str, state: SubtitleCueState) -> SubtitleCue {
        SubtitleCue {
            source: "mic".into(),
            filter: "subtitles".into(),
            language: SubtitlesLanguage::Indonesian,
            speaker: None,
            start_ms,
            end_ms,
            speech_end_ms: None,
            text: text.into(),
            state,
            delay_ms: 0,
            translated: false,
            published_ms: None,
            stage_ms: None,
        }
    }

    #[test]
    fn automatic_language_resolution_uses_transcript_detection_and_shares_models() {
        assert_eq!(
            resolve_spoken_language(SpeechLanguage::Auto, Some("id")),
            SubtitlesLanguage::Indonesian
        );
        assert_eq!(
            resolve_spoken_language(SpeechLanguage::Auto, Some("en")),
            SubtitlesLanguage::English
        );
        assert_eq!(
            resolve_spoken_language(SpeechLanguage::English, Some("id")),
            SubtitlesLanguage::English
        );
        assert_eq!(whisper_model_id(SpeechLanguage::Auto), "whisper-small");
        assert_eq!(
            whisper_model_id(SpeechLanguage::English),
            "whisper-small-en"
        );
    }

    #[test]
    fn cue_store_publishes_dock_transcripts_delays_and_dubbing_stats() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        let mut original = cue(1000, 2000, "Hello", SubtitleCueState::Final);
        original.language = SubtitlesLanguage::English;
        original.delay_ms = 420;
        cues.publish(original, 1000);
        let mut translated = cue(1000, 2000, "Halo", SubtitleCueState::Final);
        translated.language = SubtitlesLanguage::Indonesian;
        translated.delay_ms = 780;
        translated.translated = true;
        cues.publish(translated, 1000);
        let original_dock = data
            .get("speech.dock.original")
            .expect("original dock data");
        let translated_dock = data
            .get("speech.dock.translated")
            .expect("translated dock data");
        assert_eq!(original_dock[0]["text"], "Hello");
        assert_eq!(original_dock[0]["delay_ms"], 420);
        assert_eq!(original_dock[0]["time_ms"], 1000);
        assert_eq!(translated_dock[0]["text"], "Halo");
        assert_eq!(translated_dock[0]["delay_ms"], 780);
        let stats = data.get("speech.dock.stats").expect("subtitle stats");
        assert_eq!(stats["total"], 2);
        assert_eq!(stats["average_delay_ms"], 600);
        assert_eq!(stats["max_delay_ms"], 780);
        assert_eq!(stats["original_average_delay_ms"], 420);
        assert_eq!(stats["translated_average_delay_ms"], 780);
        assert_eq!(stats["original_current_delay_ms"], 420);
        assert_eq!(stats["translated_current_delay_ms"], 780);
        cues.publish_dubbing(
            json!({"clips": 1, "audio_ms": 1200, "average_delay_ms": 640}),
            json!([{"time_ms": 1000, "text": "Halo", "delay_ms": 640}]),
        );
        assert_eq!(
            data.get("speech.dock.dubbing").expect("dubbing stats")["clips"],
            1
        );
        assert_eq!(
            data.get("speech.dock.dub").expect("dub transcript")[0]["text"],
            "Halo"
        );
    }

    #[test]
    fn desert_ant_voz_json_becomes_transcript_segments() {
        let value = serde_json::json!({
            "text": "Hello world",
            "sentences": [
                {"start": 1.5, "end": 2.25, "text": "Hello"},
                {"start": 2.25, "end": 3.0, "text": "world"}
            ]
        });
        let transcript = parse_desert_ant_transcript(&value, 12.5);
        assert_eq!(transcript.text(), "Hello world");
        assert_eq!(transcript.segments.len(), 2);
        assert_eq!(transcript.segments[0].start_ms, 1500);
        assert_eq!(transcript.segments[1].end_ms, 3000);
        assert_eq!(transcript.elapsed_ms, 12.5);
        let fallback = parse_desert_ant_transcript(&serde_json::json!({"text": "Only"}), 1.0);
        assert_eq!(fallback.text(), "Only");
    }

    #[test]
    fn active_speaker_slots_write_scoped_and_global_keys_and_expire() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.activate_speaker("shared-mic", 1, 2000, 1000);
        assert_eq!(
            data.get("speaker.shared-mic.active")
                .and_then(|v| v.as_u64()),
            Some(1)
        );
        assert_eq!(data.get("speaker.active").and_then(|v| v.as_u64()), Some(1));
        cues.activate_speaker("shared-mic", 2, 3000, 1500);
        assert_eq!(
            data.get("speaker.shared-mic.active")
                .and_then(|v| v.as_u64()),
            Some(2)
        );
        assert_eq!(data.get("speaker.active").and_then(|v| v.as_u64()), Some(2));
        cues.refresh(2500);
        assert_eq!(
            data.get("speaker.shared-mic.active")
                .and_then(|v| v.as_u64()),
            Some(2)
        );
        cues.refresh(3000);
        assert_eq!(
            data.get("speaker.shared-mic.active")
                .and_then(|v| v.as_u64()),
            Some(0)
        );
        assert_eq!(data.get("speaker.active").and_then(|v| v.as_u64()), Some(0));
    }

    #[test]
    fn active_cues_drive_caption_keys_and_expire() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.publish(cue(100, 500, "Halo", SubtitleCueState::Final), 100);
        assert_eq!(data.text("caption.mic.id"), "Halo");
        assert_eq!(cues.active("caption.mic.id").unwrap().text, "Halo");

        cues.refresh(250);
        assert_eq!(data.text("caption.mic.id"), "Halo");

        cues.refresh(500);
        assert_eq!(data.text("caption.mic.id"), "");
        assert!(cues.active("caption.mic.id").is_none());
        assert_eq!(cues.cues().len(), 1);
    }

    #[test]
    fn final_cues_replace_interim_ones_and_stale_partials_are_ignored() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.publish(cue(100, 800, "Halo sem", SubtitleCueState::Partial), 100);
        assert_eq!(data.text("caption.mic.id"), "Halo sem");
        cues.publish(cue(100, 800, "Halo semua", SubtitleCueState::Partial), 150);
        assert_eq!(data.text("caption.mic.id"), "Halo semua");
        cues.publish(cue(100, 800, "Halo semua.", SubtitleCueState::Final), 200);
        assert_eq!(data.text("caption.mic.id"), "Halo semua.");
        // A late partial from the same utterance must not overwrite the final.
        cues.publish(cue(100, 800, "Halo semu", SubtitleCueState::Partial), 220);
        assert_eq!(data.text("caption.mic.id"), "Halo semua.");
        assert_eq!(cues.cues().len(), 1);
    }

    #[test]
    fn a_new_utterances_partial_is_not_hidden_by_the_previous_final_hold() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        // The previous final keeps its live display window open past the
        // next utterance, but must not suppress that utterance's partials.
        cues.publish(cue(100, 5_000, "First", SubtitleCueState::Final), 300);
        cues.publish(
            cue(2_000, 4_500, "Second", SubtitleCueState::Partial),
            2_300,
        );
        assert_eq!(data.text("caption.mic.id"), "Second");
        assert!(
            cues.cues()
                .iter()
                .any(|cue| { cue.state == SubtitleCueState::Partial && cue.text == "Second" })
        );
    }

    #[test]
    fn a_late_final_for_earlier_speech_keeps_the_newer_partial() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.publish(
            cue(2_000, 4_500, "Second", SubtitleCueState::Partial),
            2_300,
        );
        cues.publish(cue(100, 5_000, "First", SubtitleCueState::Final), 2_400);
        assert_eq!(data.text("caption.mic.id"), "Second");
        assert!(
            cues.cues()
                .iter()
                .any(|cue| { cue.state == SubtitleCueState::Partial && cue.text == "Second" })
        );
    }

    #[test]
    fn clearing_a_pipeline_clears_its_key_and_keeps_other_pipelines() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.publish(cue(0, 1000, "Halo", SubtitleCueState::Final), 0);
        let mut english = cue(0, 1000, "Hello", SubtitleCueState::Final);
        english.language = SubtitlesLanguage::English;
        cues.publish(english, 0);
        cues.clear_pipeline("mic", "subtitles", 0);
        assert_eq!(data.text("caption.mic.id"), "");
        assert_eq!(data.text("caption.mic.en"), "");
    }

    #[test]
    fn the_ticker_activates_and_clears_cues_as_time_passes() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        let now = Arc::new(AtomicU64::new(0));
        let clock = now.clone();
        cues.start_ticker(move || clock.load(Ordering::SeqCst));
        cues.publish(cue(100, 300, "Halo", SubtitleCueState::Final), 0);
        assert_eq!(data.text("caption.mic.id"), "");
        now.store(150, Ordering::SeqCst);
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while data.text("caption.mic.id") != "Halo" && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(data.text("caption.mic.id"), "Halo");
        now.store(350, Ordering::SeqCst);
        while !data.text("caption.mic.id").is_empty() && std::time::Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(data.text("caption.mic.id"), "");
        cues.stop();
    }

    #[test]
    fn diarized_pipelines_publish_per_speaker_keys_and_route_dubs() {
        let mut settings = Subtitles::default();
        assert_eq!(
            subtitle_cue_speakers(&settings, SubtitleCueState::Final, None),
            Some(vec![None])
        );
        settings.diarize = true;
        assert_eq!(
            subtitle_cue_speakers(&settings, SubtitleCueState::Partial, Some(1)),
            None
        );
        assert_eq!(
            subtitle_cue_speakers(&settings, SubtitleCueState::Final, None),
            None
        );
        assert_eq!(
            subtitle_cue_speakers(&settings, SubtitleCueState::Final, Some(2)),
            Some(vec![Some(2), None])
        );

        let mut dub = Dubbing::default();
        assert!(dubbing_routes(&dub, None));
        dub.diarize = true;
        assert!(!dubbing_routes(&dub, None));
        assert!(dubbing_routes(&dub, Some(1)));
        dub.speaker = Some(2);
        assert!(!dubbing_routes(&dub, Some(1)));
        assert!(dubbing_routes(&dub, Some(2)));

        let setup = Setup::from_toml(
            r#"
version = 1
name = "shared"
canvas = { width = 640, height = 360, fps = 30 }
[[sources]]
id = "shared-mic"
kind = "tone"
[[sources]]
id = "captions"
kind = "speech"
source = "shared-mic"
source_language = "id"
diarize = true
speaker_count = 2
diarizer_threshold = 0.4
[sources.subtitles]
target_language = "en"
[[sources]]
id = "dub-a"
kind = "speech"
source = "shared-mic"
source_language = "id"
diarize = true
speaker_count = 2
[sources.dubbing]
target_language = "en"
speaker = 1
[[sources]]
id = "dub-b"
kind = "speech"
source = "shared-mic"
source_language = "id"
diarize = true
speaker_count = 2
[sources.dubbing]
target_language = "en"
speaker = 2
[recording]
folder = "."
program = { enabled = false, encoder = { codec = "hevc" } }
"#,
        )
        .unwrap();
        let configs = worker_configs(&setup);
        assert_eq!(configs.len(), 1);
        let config = &configs[0];
        assert_eq!(config.subtitles.len(), 1);
        assert_eq!(config.dubbing.len(), 2);
        assert_eq!(
            config
                .diarization
                .as_ref()
                .map(|c| (c.threshold, c.max_speakers)),
            Some((0.4, 2))
        );

        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        let mut first = cue(0, 1000, "Halo", SubtitleCueState::Final);
        first.speaker = Some(1);
        let mut second = cue(0, 1000, "Hai", SubtitleCueState::Final);
        second.speaker = Some(2);
        cues.publish(first, 0);
        cues.publish(second, 0);
        assert_eq!(data.text("caption.mic.s1.id"), "Halo");
        assert_eq!(data.text("caption.mic.s2.id"), "Hai");
        assert_eq!(data.text("caption.mic.id"), "");
        cues.refresh(1000);
        assert_eq!(data.text("caption.mic.s1.id"), "");
        assert_eq!(data.text("caption.mic.s2.id"), "");
    }

    #[test]
    fn late_speech_publishes_keep_continuous_captions_active() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        // Continuous speech: VAD partials every 900 ms, each taking long
        // enough for Whisper and translation that it publishes 1.5 s late.
        let mut next_publish = 1_500u64;
        for i in 0..24u64 {
            let audio_start = i * 900;
            let audio_end = audio_start + 900;
            let job = SpeechJob {
                samples: Vec::new(),
                start_ms: audio_start,
                end_ms: audio_end,
                current_ms: audio_end,
                state: SubtitleCueState::Partial,
                seq: i + 1,
            };
            let (start, end) = job_window(&job, PARTIAL_HOLD_MS, next_publish);
            cues.publish(
                cue(start, end, &format!("word {i}"), SubtitleCueState::Partial),
                next_publish,
            );
            next_publish += 900;
        }
        let mut active = 0;
        let mut total = 0;
        let mut at = 1_500;
        while at <= 24 * 900 {
            cues.refresh(at);
            total += 1;
            if !data.text("caption.mic.id").is_empty() {
                active += 1;
            }
            at += 100;
        }
        assert!(
            active * 100 >= total * 90,
            "captions were active for {active}/{total} samples while speech continued"
        );
    }

    #[test]
    fn long_dub_clips_speed_up_within_the_capped_realtime_budget() {
        assert_eq!(dub_speed(1_500, 2_000), 1.0);
        assert_eq!(dub_speed(2_100, 2_000), 1.0);
        assert!((dub_speed(2_716, 2_000) - 2_716.0 / 2_150.0).abs() < 1e-6);
        assert_eq!(dub_speed(4_000, 2_000), DUB_MAX_SPEED);
        assert_eq!(dub_speed(600, 500), 1.0);
        assert_eq!(dub_speed(1_000, 500), DUB_MAX_SPEED);
    }

    #[test]
    fn program_delay_projects_caption_keys_without_shifting_canonical_times() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.set_program_delay_ms(1_500);
        cues.publish(cue(1_000, 2_000, "Halo", SubtitleCueState::Final), 0);
        cues.refresh(2_000);
        assert!(cues.active("caption.mic.id").is_none());
        cues.refresh(2_500);
        assert_eq!(
            cues.active("caption.mic.id").map(|cue| cue.text),
            Some("Halo".into())
        );
        let dock = data.get("speech.dock.original").expect("dock lines");
        assert_eq!(dock[0]["time_ms"], 1_000);
        assert_eq!(dock[0]["start_ms"], 1_000);
        cues.refresh(3_600);
        assert!(cues.active("caption.mic.id").is_none());
    }

    #[test]
    fn cue_boundaries_set_the_ticker_wait() {
        let data = DataStore::new();
        let cues = CueStore::new(data);
        cues.publish(cue(100, 200, "Halo", SubtitleCueState::Final), 0);
        let wait = cues.refresh(90);
        assert_eq!(wait, Duration::from_millis(10));
        let wait = cues.refresh(150);
        assert_eq!(wait, Duration::from_millis(20));
    }

    #[test]
    fn alignment_records_summarize_preview_and_dub_drift() {
        let data = DataStore::new();
        let cues = CueStore::new(data.clone());
        cues.record_alignment(AlignmentRecord {
            source: "mic".into(),
            pipeline: "speech".into(),
            kind: "subtitle".into(),
            language: "en".into(),
            speaker: None,
            state: Some(SubtitleCueState::Final),
            speech_start_ms: 1_000,
            speech_end_ms: 2_000,
            published_ms: Some(1_400),
            presentation_start_ms: Some(1_400),
            presentation_end_ms: Some(4_000),
            drift_ms: 400,
            output: "preview".into(),
            stage_ms: CueStageTimings {
                asr_ms: Some(320),
                translate_ms: Some(40),
                tts_ms: None,
                publish_ms: Some(100),
            },
        });
        cues.record_alignment(AlignmentRecord {
            source: "mic".into(),
            pipeline: "speech".into(),
            kind: "dub".into(),
            language: "id".into(),
            speaker: None,
            state: None,
            speech_start_ms: 1_000,
            speech_end_ms: 2_000,
            published_ms: Some(1_500),
            presentation_start_ms: Some(1_600),
            presentation_end_ms: Some(2_600),
            drift_ms: 600,
            output: "preview".into(),
            stage_ms: CueStageTimings {
                asr_ms: Some(320),
                translate_ms: Some(40),
                tts_ms: Some(80),
                publish_ms: Some(160),
            },
        });
        let status = cues.alignment_status();
        assert_eq!(status.records, 2);
        assert_eq!(status.preview_average_delay_ms, 400);
        assert_eq!(status.preview_max_delay_ms, 400);
        assert_eq!(status.dub_average_delay_ms, 600);
        assert_eq!(status.dub_max_delay_ms, 600);
        assert_eq!(status.recent.len(), 2);
        let stored = data.get("speech.dock.alignment").expect("alignment key");
        assert_eq!(stored.as_array().map(Vec::len), Some(2));
    }
}

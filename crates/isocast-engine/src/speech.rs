//! Native speech state in the engine: timed subtitle cues, the live
//! `caption.<source>.<language>` data keys derived from them, and the
//! pre-mix audio taps that feed speech workers.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use isocast_protocol::{SubtitleCue, SubtitleCueState};
use parking_lot::{Condvar, Mutex};
use serde_json::json;

use crate::data::DataStore;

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
    /// Counts cue publishes and active-cue changes.
    revision: u64,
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
        })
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
                    let mut guard = store.state.lock();
                    if !store.stop.load(Ordering::SeqCst) {
                        store
                            .wake
                            .wait_for(&mut guard, wait.max(Duration::from_millis(1)));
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
                let covered_by_final = list.iter().any(|old| {
                    old.state == SubtitleCueState::Final
                        && old.start_ms <= cue.start_ms
                        && cue.start_ms < old.end_ms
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
                if cue.state == SubtitleCueState::Final
                    && old.state == SubtitleCueState::Partial
                    && old.end_ms > cue.start_ms
                    && old.start_ms < cue.end_ms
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
            state.revision = state.revision.wrapping_add(1);
        }
        self.refresh(now_ms);
        self.wake.notify_all();
    }

    /// Update the active cues for `now_ms` and write changed caption keys.
    /// Returns how long until the next cue boundary, capped at one tick.
    pub fn refresh(&self, now_ms: u64) -> Duration {
        let (updates, wait) = {
            let mut state = self.state.lock();
            state.now_ms = now_ms;
            let mut updates = Vec::new();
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
                        .filter(|cue| cue.start_ms <= now_ms && now_ms < cue.end_ms)
                        .max_by_key(|cue| (cue.start_ms, cue.state == SubtitleCueState::Final))
                        .cloned()
                });
                if let Some(cue) = &active {
                    for boundary in [cue.start_ms, cue.end_ms] {
                        if boundary > now_ms {
                            next_boundary =
                                Some(next_boundary.map_or(boundary, |b| b.min(boundary)));
                        }
                    }
                }
                for list in state.cues.values() {
                    for cue in list {
                        if cue.start_ms > now_ms {
                            next_boundary =
                                Some(next_boundary.map_or(cue.start_ms, |b| b.min(cue.start_ms)));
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
                    updates.push((key, text));
                    state.revision = state.revision.wrapping_add(1);
                }
            }
            let wait = next_boundary
                .map(|boundary| Duration::from_millis(boundary.saturating_sub(now_ms)))
                .unwrap_or(TICK)
                .min(TICK);
            (updates, wait)
        };
        for (key, text) in updates {
            let _ = self.data.set(BTreeMap::from([(key, json!(text))]), None);
        }
        wait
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
            start_ms,
            end_ms,
            text: text.into(),
            state,
        }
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
        cues.publish(cue(120, 800, "Halo semu", SubtitleCueState::Partial), 220);
        assert_eq!(data.text("caption.mic.id"), "Halo semua.");
        assert_eq!(cues.cues().len(), 1);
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
    fn cue_boundaries_set_the_ticker_wait() {
        let data = DataStore::new();
        let cues = CueStore::new(data);
        cues.publish(cue(100, 200, "Halo", SubtitleCueState::Final), 0);
        let wait = cues.refresh(90);
        assert_eq!(wait, Duration::from_millis(10));
        let wait = cues.refresh(150);
        assert_eq!(wait, Duration::from_millis(20));
    }
}

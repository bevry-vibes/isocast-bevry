//! The Subtitles & Dubbing dock beside the program video: selectable
//! streaming original, translated and dubbed transcripts, auto-scroll toggles
//! per pane, and fixed current/average delay summaries under each header.
//!
//! The engine publishes `speech.dock.original`, `speech.dock.translated`,
//! `speech.dock.stats`, `speech.dock.dubbing` and `speech.dock.dub` in the
//! data store; this module polls that prefix while the dock is visible.

use std::collections::BTreeMap;
use std::time::Duration;

use isocast_protocol::api::Method;
use isocast_protocol::data::{DataGetParams, DataValues};
use rune::{Color, El, TextStyle, Tx, col, el, row};
use serde_json::{Value, json};

use crate::{App, kit};

/// How often the dock asks the engine for its speech data while visible.
const POLL: f64 = 0.25;
const PANE_COUNT: usize = 3;

pub struct State {
    pub original: Vec<Value>,
    pub translated: Vec<Value>,
    pub dub: Vec<Value>,
    pub subtitle_stats: Value,
    pub dubbing_stats: Value,
    pub alignment: Vec<Value>,
    auto_scroll: [bool; PANE_COUNT],
    pending: bool,
    next: f64,
    dirty: bool,
    request: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            original: Vec::new(),
            translated: Vec::new(),
            dub: Vec::new(),
            subtitle_stats: json!({}),
            dubbing_stats: json!({}),
            alignment: Vec::new(),
            auto_scroll: [true; PANE_COUNT],
            pending: false,
            next: 0.0,
            dirty: false,
            request: 0,
        }
    }
}

fn pane_index(pane: &str) -> Option<usize> {
    match pane {
        "original" => Some(0),
        "translated" => Some(1),
        "dub" => Some(2),
        _ => None,
    }
}

impl State {
    /// Whether `pane` follows its newest lines. Every pane defaults to on.
    pub(crate) fn auto_scroll(&self, pane: &str) -> bool {
        pane_index(pane).is_none_or(|index| self.auto_scroll[index])
    }

    pub(crate) fn toggle_auto_scroll(&mut self, pane: &str) {
        if let Some(index) = pane_index(pane) {
            self.auto_scroll[index] = !self.auto_scroll[index];
        }
    }

    fn is_empty(&self) -> bool {
        self.original.is_empty() && self.translated.is_empty() && self.dub.is_empty()
    }

    fn clear(&mut self) {
        self.original.clear();
        self.translated.clear();
        self.dub.clear();
        self.subtitle_stats = json!({});
        self.dubbing_stats = json!({});
        self.alignment.clear();
        self.pending = false;
        self.request = self.request.wrapping_add(1);
    }

    fn apply(&mut self, values: &BTreeMap<String, Value>) -> bool {
        let lines = |key: &str| -> Vec<Value> {
            values
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let original = lines("speech.dock.original");
        let translated = lines("speech.dock.translated");
        let dub = lines("speech.dock.dub");
        let subtitle_stats = values
            .get("speech.dock.stats")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let dubbing_stats = values
            .get("speech.dock.dubbing")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let alignment = lines("speech.dock.alignment");
        let changed = original != self.original
            || translated != self.translated
            || dub != self.dub
            || subtitle_stats != self.subtitle_stats
            || dubbing_stats != self.dubbing_stats
            || alignment != self.alignment;
        self.original = original;
        self.translated = translated;
        self.dub = dub;
        self.subtitle_stats = subtitle_stats;
        self.dubbing_stats = dubbing_stats;
        self.alignment = alignment;
        changed
    }
}

/// Poll the dock's engine data when connected and visible; returns whether
/// a reply changed what the dock shows.
pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    if !s.client.attached() {
        return false;
    }
    if !s.layout.dubbing || !s.connected() {
        if !s.connected() && !s.dubbing.is_empty() {
            s.dubbing.clear();
            return true;
        }
        return false;
    }
    let mut changed = std::mem::take(&mut s.dubbing.dirty);
    if !s.dubbing.pending && now >= s.dubbing.next {
        s.dubbing.next = now + POLL;
        s.dubbing.pending = true;
        let request = s.dubbing.request;
        let params = DataGetParams {
            prefix: Some("speech.dock.".into()),
            ..Default::default()
        };
        s.call(Method::DataGet(Some(params)), move |s, result| {
            if s.dubbing.request != request {
                return;
            }
            s.dubbing.pending = false;
            if let Ok(value) = result
                && let Ok(values) = serde_json::from_value::<DataValues>(value)
                && s.dubbing.apply(&values.values)
            {
                s.dubbing.dirty = true;
            }
        });
    }
    if !s.dubbing.pending {
        let wait = (s.dubbing.next - now).max(0.0);
        if wait > 0.0 {
            tx.wake_after(Duration::from_secs_f64(wait));
        }
    }
    changed |= std::mem::take(&mut s.dubbing.dirty);
    changed
}

fn time_label(ms: u64) -> String {
    let total = ms / 1000;
    let tenths = (ms % 1000) / 100;
    format!("{}:{:02}.{tenths}", total / 60, total % 60)
}

fn delay_label(ms: u64) -> String {
    if ms >= 1000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        format!("{ms} ms")
    }
}

fn delay_value(ms: Option<u64>) -> String {
    ms.map_or_else(|| "—".into(), delay_label)
}

/// Green at little delay, amber around a second, red at two seconds or more.
fn delay_color(ms: u64) -> Color {
    let t = (ms as f32 / 2000.0).clamp(0.0, 1.0);
    let mix = |a: [u8; 3], b: [u8; 3], t: f32| -> [u8; 3] {
        [
            (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t).round() as u8,
            (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t).round() as u8,
            (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t).round() as u8,
        ]
    };
    let green = [0x3d, 0xcb, 0x63];
    let amber = [0xf2, 0xc1, 0x4e];
    let red = [0xff, 0x4d, 0x43];
    let rgb = if t < 0.5 {
        mix(green, amber, t * 2.0)
    } else {
        mix(amber, red, (t - 0.5) * 2.0)
    };
    Color::srgb_u8(rgb[0], rgb[1], rgb[2])
}

fn line(_s: &App, pane: &str, index: usize, value: &Value) -> El {
    let time_ms = value["time_ms"].as_u64().unwrap_or(0);
    let delay_ms = value["delay_ms"].as_u64().unwrap_or(0);
    let text = value["text"].as_str().unwrap_or_default().to_owned();
    let state = value["state"].as_str().unwrap_or("partial");
    let source = value["source"].as_str().unwrap_or_default();
    let language = value["language"].as_str().unwrap_or_default();
    let speaker = value["speaker"].as_u64();
    let key = format!("dubbing:{pane}:{index}");
    let meta = if pane == "dub" {
        let voice = value["voice"].as_str().unwrap_or_default();
        let engine = value["engine"].as_str().unwrap_or_default();
        let target = value["target_language"].as_str().unwrap_or(language);
        format!("{target} · {voice} ({engine}) · {state}")
    } else {
        match speaker {
            Some(slot) => format!("{source} · {language} · speaker {slot} · {state}"),
            None => format!("{source} · {language} · {state}"),
        }
    };
    let left = col()
        .w(92.)
        .shrink_by(0.)
        .gap(2.)
        .child(kit::mono(time_label(time_ms)).color(kit::ink()))
        .child(
            row()
                .center_y()
                .gap(4.)
                .child(
                    el().key(format!("{key}:delay"))
                        .w(34.)
                        .h(4.)
                        .radius(2.)
                        .fill(delay_color(delay_ms)),
                )
                .child(kit::mono(delay_label(delay_ms)).color(kit::dim())),
        );
    let body = kit::label(text.clone())
        .w_full()
        .grow(1.)
        .min_w(0.)
        .font(TextStyle::new(12., 400.).lh(16.))
        .wrap()
        .selectable(true)
        .color(if state == "partial" {
            kit::dim()
        } else {
            kit::ink()
        });
    row()
        .key(key)
        .role("listitem")
        .label(format!("{}: {text}", time_label(time_ms)))
        .help(meta)
        .w_full()
        .items_start()
        .gap(8.)
        .padding(6.)
        .radius(4.)
        .hover_fill(kit::hover())
        .child(left)
        .child(body)
}

fn empty_text(pane: &str) -> &'static str {
    match pane {
        "original" => "Waiting for original-language captions…",
        "translated" => "Waiting for translated captions…",
        _ => "Waiting for dubbed lines…",
    }
}

fn line_average(lines: &[Value]) -> Option<u64> {
    let mut sum = 0u64;
    let mut count = 0u64;
    for line in lines {
        if let Some(delay) = line["delay_ms"].as_u64() {
            sum = sum.saturating_add(delay);
            count += 1;
        }
    }
    (count > 0).then(|| sum / count)
}

/// Current (newest line) and average delay for a pane, preferring the
/// engine's all-history averages over the capped displayed lines.
fn pane_delays(s: &App, pane: &str, lines: &[Value]) -> (Option<u64>, Option<u64>) {
    if lines.is_empty() {
        return (None, None);
    }
    let current = lines.last().and_then(|line| line["delay_ms"].as_u64());
    let stats = if pane == "dub" {
        &s.dubbing.dubbing_stats
    } else {
        &s.dubbing.subtitle_stats
    };
    let average_key = match pane {
        "original" => "original_average_delay_ms",
        "translated" => "translated_average_delay_ms",
        _ => "average_delay_ms",
    };
    let current_key = match pane {
        "original" => Some("original_current_delay_ms"),
        "translated" => Some("translated_current_delay_ms"),
        _ => None,
    };
    let average = stats[average_key].as_u64().or_else(|| line_average(lines));
    let current = current.or_else(|| current_key.and_then(|key| stats[key].as_u64()));
    (current, average)
}

fn delay_summary(title: &str, key: &str, current: Option<u64>, average: Option<u64>) -> El {
    let color = delay_color(current.or(average).unwrap_or(0));
    row()
        .key(format!("dubbing:{key}:delay-summary"))
        .w_full()
        .h(24.)
        .px(10.)
        .center_y()
        .gap(5.)
        .fill(kit::panel())
        .border_sides([0., 0., 1., 0.], kit::line())
        .help(format!("Current and average delay for {title}"))
        .child(kit::muted("Current"))
        .child(
            el().key(format!("dubbing:{key}:delay-bar"))
                .w(24.)
                .h(4.)
                .radius(2.)
                .fill(color),
        )
        .child(kit::mono(delay_value(current)))
        .child(kit::muted("·"))
        .child(kit::muted("Average"))
        .child(kit::mono(delay_value(average)))
}

fn pane(
    s: &App,
    key: &str,
    title: &str,
    lines: &[Value],
    current: Option<u64>,
    average: Option<u64>,
) -> El {
    let auto_scroll = s.dubbing.auto_scroll(key);
    let pane_key = key.to_owned();
    let toggle = kit::toggle(
        format!("dubbing:{key}:auto-scroll"),
        "Auto-scroll",
        auto_scroll,
        move |s| s.dubbing.toggle_auto_scroll(&pane_key),
    )
    .help("Follow the newest lines in this pane");
    let header = row()
        .w_full()
        .h(28.)
        .px(10.)
        .center_y()
        .gap(6.)
        .fill(kit::header())
        .border_sides([0., 0., 1., 0.], kit::line())
        .child(kit::title(title).shrink().truncate())
        .child(el().grow(1.))
        .child(kit::muted(format!("{}", lines.len())))
        .child(toggle);
    let mut list = col()
        .key(format!("dubbing:{key}:list"))
        .role("list")
        .label(title)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(2.)
        .padding(6.)
        .scroll(rune::ScrollSpec {
            stick_bottom: auto_scroll,
        });
    if lines.is_empty() {
        list = list.child(kit::muted(empty_text(key)).wrap());
    } else {
        for (index, value) in lines.iter().enumerate() {
            list.push_child(line(s, key, index, value));
        }
    }
    col()
        .key(format!("dubbing-pane-{key}"))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(header)
        .child(delay_summary(title, key, current, average))
        .child(list)
}

pub fn dock(s: &App) -> El {
    let width = s.layout.dubbing_width;
    let (original_current, original_average) = pane_delays(s, "original", &s.dubbing.original);
    let (translated_current, translated_average) =
        pane_delays(s, "translated", &s.dubbing.translated);
    let (dub_current, dub_average) = pane_delays(s, "dub", &s.dubbing.dub);
    col()
        .key("dubbing-dock")
        .w(width)
        .min_w(0.)
        .h_full()
        .min_h(0.)
        .shrink_by(0.)
        .fill(kit::panel())
        .border_sides([1., 0., 0., 0.], kit::line())
        .child(
            row()
                .w_full()
                .h(34.)
                .px(10.)
                .center_y()
                .gap(8.)
                .fill(kit::chrome())
                .border_sides([0., 0., 1., 0.], kit::line())
                .child(kit::title("Subtitles & Dubbing"))
                .child(el().grow(1.))
                .child(kit::muted("Live")),
        )
        .child(pane(
            s,
            "original",
            "Original Language",
            &s.dubbing.original,
            original_current,
            original_average,
        ))
        .child(pane(
            s,
            "translated",
            "Translated Language",
            &s.dubbing.translated,
            translated_current,
            translated_average,
        ))
        .child(pane(
            s,
            "dub",
            "Dubbing",
            &s.dubbing.dub,
            dub_current,
            dub_average,
        ))
        .child(alignment_footer(&s.dubbing.alignment))
}

fn alignment_footer(records: &[Value]) -> El {
    let text = records
        .last()
        .map(|record| {
            let kind = record["kind"].as_str().unwrap_or("event");
            let output = record["output"].as_str().unwrap_or("preview");
            let drift = record["drift_ms"].as_i64().unwrap_or(0);
            let stage = &record["stage_ms"];
            let mut detail = format!("{kind} · {output} · drift {drift:+} ms");
            for (label, key) in [("asr", "asr_ms"), ("mt", "translate_ms"), ("tts", "tts_ms")] {
                if let Some(ms) = stage[key].as_u64() {
                    detail.push_str(&format!(" · {label} {ms} ms"));
                }
            }
            detail
        })
        .unwrap_or_else(|| "No alignment events yet".into());
    row()
        .key("dubbing:alignment")
        .w_full()
        .h(24.)
        .px(10.)
        .center_y()
        .gap(6.)
        .fill(kit::header())
        .border_sides([0., 1., 0., 0.], kit::line())
        .help(
            "Latest canonical speech alignment record: kind, output class, drift and stage timings",
        )
        .child(kit::muted("Alignment"))
        .child(kit::mono(text).truncate())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_indicator_moves_from_green_through_amber_to_red() {
        let green = delay_color(0);
        let amber = delay_color(1000);
        let red = delay_color(2000);
        assert_ne!(green, amber);
        assert_ne!(amber, red);
        assert_eq!(delay_color(3000), red);
        assert_eq!(time_label(5000), "0:05.0");
        assert_eq!(delay_label(120), "120 ms");
        assert_eq!(delay_label(1800), "1.8s");
    }

    #[test]
    fn data_reply_fills_all_three_panes_and_auto_scroll_defaults_enabled() {
        let mut state = State::default();
        assert!(state.auto_scroll("original"));
        assert!(state.auto_scroll("translated"));
        assert!(state.auto_scroll("dub"));
        state.toggle_auto_scroll("original");
        assert!(!state.auto_scroll("original"));
        let mut values = BTreeMap::new();
        values.insert(
            "speech.dock.original".to_string(),
            json!([{"time_ms": 1, "text": "Hello", "delay_ms": 200}]),
        );
        values.insert(
            "speech.dock.translated".to_string(),
            json!([{"time_ms": 1, "text": "Halo", "delay_ms": 700}]),
        );
        values.insert(
            "speech.dock.dub".to_string(),
            json!([{"time_ms": 1, "text": "Halo", "delay_ms": 900, "voice": "nina", "engine": "arbo"}]),
        );
        values.insert(
            "speech.dock.stats".to_string(),
            json!({"total": 2, "average_delay_ms": 450, "original_average_delay_ms": 200, "translated_average_delay_ms": 700}),
        );
        values.insert(
            "speech.dock.dubbing".to_string(),
            json!({"clips": 1, "audio_ms": 900, "average_delay_ms": 900}),
        );
        state.apply(&values);
        assert_eq!(state.original[0]["text"], "Hello");
        assert_eq!(state.translated[0]["text"], "Halo");
        assert_eq!(state.dub[0]["text"], "Halo");
        assert_eq!(state.subtitle_stats["average_delay_ms"], 450);
        assert_eq!(state.dubbing_stats["clips"], 1);
    }
}

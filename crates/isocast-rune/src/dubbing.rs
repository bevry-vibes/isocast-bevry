//! The Subtitles & Dubbing dock beside the program video: selectable
//! streaming original and translated captions, per-line delay indicators,
//! and overall subtitle/dubbing statistics.
//!
//! The engine publishes `speech.dock.original`, `speech.dock.translated`,
//! `speech.dock.stats` and `speech.dock.dubbing` in the data store; this
//! module polls that prefix while the dock is visible.

use std::collections::BTreeMap;
use std::time::Duration;

use isocast_protocol::api::Method;
use isocast_protocol::data::{DataGetParams, DataValues};
use rune::{Color, El, TextStyle, Tx, col, el, row};
use serde_json::{Value, json};

use crate::{App, kit};

/// How often the dock asks the engine for its speech data while visible.
const POLL: f64 = 0.25;

pub struct State {
    pub original: Vec<Value>,
    pub translated: Vec<Value>,
    pub subtitle_stats: Value,
    pub dubbing_stats: Value,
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
            subtitle_stats: Value::Null,
            dubbing_stats: Value::Null,
            pending: false,
            next: 0.0,
            dirty: false,
            request: 0,
        }
    }
}

impl State {
    fn clear(&mut self) {
        self.original.clear();
        self.translated.clear();
        self.subtitle_stats = Value::Null;
        self.dubbing_stats = Value::Null;
        self.pending = false;
        self.request = self.request.wrapping_add(1);
    }

    fn apply(&mut self, values: &BTreeMap<String, Value>) {
        let lines = |key: &str| -> Vec<Value> {
            values
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        self.original = lines("speech.dock.original");
        self.translated = lines("speech.dock.translated");
        self.subtitle_stats = values
            .get("speech.dock.stats")
            .cloned()
            .unwrap_or_else(|| json!({}));
        self.dubbing_stats = values
            .get("speech.dock.dubbing")
            .cloned()
            .unwrap_or_else(|| json!({}));
    }
}

/// Poll the dock's engine data when connected and visible; returns whether
/// a reply changed what the dock shows.
pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    if !s.client.attached() {
        return false;
    }
    if !s.layout.dubbing || !s.connected() {
        if !s.connected() && !s.dubbing.original.is_empty() {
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
            {
                s.dubbing.apply(&values.values);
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
    let meta = match speaker {
        Some(slot) => format!("{source} · {language} · speaker {slot} · {state}"),
        None => format!("{source} · {language} · {state}"),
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
        _ => "",
    }
}

fn pane(s: &App, key: &str, title: &str, lines: &[Value]) -> El {
    let mut list = col()
        .key(format!("dubbing:{key}:list"))
        .role("list")
        .label(title)
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(2.)
        .padding(6.)
        .scroll(rune::ScrollSpec::stick_bottom());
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
        .child(
            row()
                .w_full()
                .h(28.)
                .px(10.)
                .center_y()
                .gap(6.)
                .fill(kit::header())
                .border_sides([0., 0., 1., 0.], kit::line())
                .child(kit::title(title))
                .child(el().grow(1.))
                .child(kit::muted(format!("{}", lines.len()))),
        )
        .child(list)
}

fn stat_row(label: &str, value: String) -> El {
    row()
        .w_full()
        .gap(8.)
        .items_start()
        .child(kit::muted(label).w(112.).shrink_by(0.))
        .child(kit::label(value).grow(1.).min_w(0.).wrap().selectable(true))
}

fn stats(s: &App) -> El {
    let subtitles = &s.dubbing.subtitle_stats;
    let dubs = &s.dubbing.dubbing_stats;
    let count = |stats: &Value, key: &str| stats[key].as_u64().unwrap_or(0);
    let total = count(subtitles, "total");
    let finals = count(subtitles, "finals");
    let partials = count(subtitles, "partials");
    let average = count(subtitles, "average_delay_ms");
    let max = count(subtitles, "max_delay_ms");
    let clips = count(dubs, "clips");
    let audio_ms = count(dubs, "audio_ms");
    let average_synth = count(dubs, "average_synthesis_ms");
    let last_synth = dubs["last_synthesis_ms"].as_u64();
    let last_delay = dubs["last_delay_ms"].as_u64();
    let last_target = dubs["last_target_language"].as_str().unwrap_or_default();
    let last_voice = dubs["last_voice"].as_str().unwrap_or_default();
    let last_engine = dubs["last_engine"].as_str().unwrap_or_default();
    let mut body = col()
        .key("dubbing-stats")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .gap(5.)
        .padding(10.)
        .scroll(rune::ScrollSpec::stick_bottom());
    body = body
        .child(kit::title("Subtitles"))
        .child(stat_row(
            "Lines",
            format!(
                "{} original · {} translated",
                count(subtitles, "original_lines"),
                count(subtitles, "translated_lines")
            ),
        ))
        .child(stat_row(
            "Cues",
            format!("{total} total · {finals} final · {partials} interim"),
        ))
        .child(
            row()
                .w_full()
                .gap(8.)
                .center_y()
                .child(kit::muted("Realtime delay").w(112.).shrink_by(0.))
                .child(
                    el().key("dubbing-stats-delay")
                        .w(42.)
                        .h(5.)
                        .radius(2.5)
                        .fill(delay_color(average)),
                )
                .child(
                    kit::label(format!(
                        "{} avg · {} max",
                        delay_label(average),
                        delay_label(max)
                    ))
                    .grow(1.)
                    .min_w(0.)
                    .wrap(),
                ),
        )
        .child(el().w_full().h(1.).my(4.).fill(kit::line()))
        .child(kit::title("Dubbing"));
    if clips == 0 {
        body = body.child(kit::muted("No dubbed lines yet.").wrap());
    } else {
        body = body
            .child(stat_row(
                "Clips",
                format!("{clips} · {:.1} s audio", audio_ms as f64 / 1000.0),
            ))
            .child(stat_row(
                "Synthesis",
                format!(
                    "{} avg{}",
                    delay_label(average_synth),
                    last_synth
                        .map_or_else(String::new, |ms| format!(" · {} last", delay_label(ms)))
                ),
            ))
            .child(stat_row(
                "Last dub",
                format!(
                    "{last_target} · {last_voice} ({last_engine}){}",
                    last_delay
                        .map_or_else(String::new, |ms| format!(" · {} delay", delay_label(ms)))
                ),
            ));
    }
    if let Some(speech) = s
        .session
        .status
        .as_ref()
        .and_then(|status| status.engine.as_ref())
        .and_then(|engine| engine.speech.as_ref())
    {
        if !speech.pipelines.is_empty() {
            body = body
                .child(el().w_full().h(1.).my(4.).fill(kit::line()))
                .child(kit::title("Pipelines"));
            for pipeline in &speech.pipelines {
                let models = if pipeline.models.is_empty() {
                    String::new()
                } else {
                    format!(" · {}", pipeline.models.join(", "))
                };
                let detail = pipeline.detail.as_deref().unwrap_or("idle");
                body = body.child(
                    kit::muted(format!(
                        "{} {}: {detail}{models}",
                        pipeline.filter, pipeline.kind
                    ))
                    .wrap()
                    .selectable(true),
                );
            }
        }
        for warning in &speech.warnings {
            body = body.child(kit::muted(warning).wrap().color(kit::danger_color()));
        }
    }
    let mut stats = col()
        .key("dubbing-pane-stats")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(
            row()
                .w_full()
                .h(28.)
                .px(10.)
                .center_y()
                .fill(kit::header())
                .border_sides([0., 0., 1., 0.], kit::line())
                .child(kit::title("Statistics")),
        );
    stats = stats.child(body);
    stats
}

pub fn dock(s: &App) -> El {
    let width = s.layout.dubbing_width;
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
        ))
        .child(pane(
            s,
            "translated",
            "Translated Language",
            &s.dubbing.translated,
        ))
        .child(stats(s))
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
    fn data_reply_fills_original_translated_and_stats_panes() {
        let mut state = State::default();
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
            "speech.dock.stats".to_string(),
            json!({"total": 2, "average_delay_ms": 450}),
        );
        values.insert(
            "speech.dock.dubbing".to_string(),
            json!({"clips": 1, "audio_ms": 900}),
        );
        state.apply(&values);
        assert_eq!(state.original[0]["text"], "Hello");
        assert_eq!(state.translated[0]["text"], "Halo");
        assert_eq!(state.subtitle_stats["average_delay_ms"], 450);
        assert_eq!(state.dubbing_stats["clips"], 1);
    }
}

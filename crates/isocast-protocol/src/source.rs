//! Source kinds: each kind's settings and checks, registered in the
//! `source_kinds!` list at the bottom.
//!
//! To add a kind: write its settings struct here (doc comments become the
//! JSON Schema), implement [`Kind`] for it, and add it to the list. Then
//! give the engine a way to open it (`isocast_engine::source`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Color, Issues};

/// Largest picture width or height a source or filter may make, in pixels.
pub const MAX_PICTURE_DIMENSION: u32 = 8192;

/// Longest literal text accepted at apply time, in Unicode scalar values.
/// Existing saved setups with longer text still open and are truncated for drawing.
pub const MAX_TEXT_CHARS: usize = 16_384;

/// What every source kind's settings provide.
pub(crate) trait Kind {
    /// It makes pictures.
    const VIDEO: bool = false;
    /// It makes sound.
    const AUDIO: bool = false;

    /// It makes sound with these settings.
    fn audio(&self) -> bool {
        Self::AUDIO
    }

    /// Check the settings of the source at `path` (like `sources[2]`).
    fn check(&self, _path: &str, _issues: &mut Issues) {}
}

/// A whole display (OBS's macOS Screen Capture, display mode).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DisplaySource {
    /// "main", or a display's name or id from `isocast devices`.
    #[serde(default = "main")]
    pub display: String,
    /// Show the mouse pointer.
    #[serde(default = "yes")]
    pub cursor: bool,
    /// Apps left out of the picture (macOS): you still see them on this
    /// screen, but preview, program, streams, recordings and this source's
    /// own file don't. One that isn't running is left out once it opens.
    /// Its sound isn't changed (`system_audio.exclude` does that).
    /// Notification banners, the Dock and the menu bar aren't the app's own
    /// windows, so they still show. Add one at any time; while something
    /// records or streams, only a person removes one (`unhide_app`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_apps: Vec<HiddenApp>,
}

/// Apps a display source can leave out at most.
pub const MAX_HIDDEN_APPS: usize = 64;

impl Kind for DisplaySource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        let path = format!("{path}.hidden_apps");
        if self.hidden_apps.len() > MAX_HIDDEN_APPS {
            issues.add(&path, format!("at most {MAX_HIDDEN_APPS} apps"));
        }
        for (i, app) in self.hidden_apps.iter().enumerate() {
            if !HiddenApp::is_id(&app.id) {
                issues.add(
                    format!("{path}[{i}].id"),
                    format!(
                        "{:?} is not a bundle id; give one like com.apple.MobileSMS                          (`isocast devices` lists the running apps')",
                        app.id
                    ),
                );
            } else if self.hidden_apps[..i].iter().any(|other| other.is(&app.id)) {
                issues.add(
                    format!("{path}[{i}].id"),
                    format!("{:?} is in the list already", app.id),
                );
            }
        }
    }
}

/// An app a display source leaves out of its picture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HiddenApp {
    /// Its bundle id, like `com.apple.MobileSMS`. Apps whose id goes on
    /// from it (`com.google.Chrome.app.…`, a web app) are left out too.
    pub id: String,
    /// Its name, for people; the id decides what is left out.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

impl HiddenApp {
    /// Its name, or its id without one.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            &self.id
        } else {
            &self.name
        }
    }

    /// Bundle ids are the same whatever their case.
    pub fn is(&self, id: &str) -> bool {
        self.id.eq_ignore_ascii_case(id)
    }

    /// Whether `id` can be a bundle id.
    pub fn is_id(id: &str) -> bool {
        !id.is_empty()
            && id.len() <= 255
            && id.contains('.')
            && !id.contains("..")
            && !id.starts_with('.')
            && !id.ends_with('.')
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }
}

/// The labels of `apps`, for a sentence: "Messages, Slack and Mail".
pub fn app_names<'a>(apps: impl IntoIterator<Item = &'a HiddenApp>) -> String {
    let names: Vec<&str> = apps.into_iter().map(HiddenApp::label).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// One window (OBS's macOS Screen Capture, window mode), matched by its
/// app and optionally its title; the largest match wins. It keeps its size
/// if the window is resized, scaling the window to fit. On Linux the
/// desktop's sharing dialog chooses the window instead, with `isocast
/// screen pick` (method `screen_pick`); until then the source waits
/// (`needs_pick` in `status`). It reopens the window by its id; `app` and
/// `title` only name it there. On Hyprland, xdg-desktop-portal-hyprland
/// 1.4.1 and 1.5.0 do not report a closed window. Its source keeps the
/// last picture until the take stops; a stalled picture is not treated as
/// closure, since a static window can legitimately stop producing frames.
/// Pick the window again, or choose a different one, after closing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WindowSource {
    /// The app's name or bundle id, or part of the name. On Linux, a name
    /// for the window chosen in the desktop's sharing dialog.
    pub app: String,
    /// Part of the window's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Show the mouse pointer.
    #[serde(default = "yes")]
    pub cursor: bool,
}

impl Kind for WindowSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        check_app(path, &self.app, issues);
    }
}

/// Every window of an app on a display (OBS's macOS Screen Capture,
/// application mode), at the display's size.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApplicationSource {
    /// The app's name or bundle id, or part of the name.
    pub app: String,
    /// "main", or a display's name or id.
    #[serde(default = "main")]
    pub display: String,
    /// Show the mouse pointer.
    #[serde(default = "yes")]
    pub cursor: bool,
}

impl Kind for ApplicationSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        check_app(path, &self.app, issues);
    }
}

/// The sound of one app (OBS's Application Audio Capture).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApplicationAudioSource {
    /// A stable app id from `devices`, or the app's name or bundle id, or part of
    /// the name on macOS. macOS matches substrings; Linux names and executable
    /// aliases match exactly, case-insensitively (stable ids are case-sensitive).
    pub app: String,
}

impl Kind for ApplicationAudioSource {
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        check_app(path, &self.app, issues);
    }
}

fn check_app(path: &str, app: &str, issues: &mut Issues) {
    if app.trim().is_empty() {
        issues.add(
            format!("{path}.app"),
            "give the app's name or bundle id (must not be blank)",
        );
    }
}

/// A camera, capture card, Continuity Camera, or an iPhone or iPad screen
/// over USB. Without `width`/`height`/`fps`, the camera's best format is
/// used: the highest frame rate up to the canvas fps, then the largest size
/// that fits on the canvas either way round (else the smallest larger one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CameraSource {
    /// An id from `isocast devices`, a name, or part of a name (the
    /// shortest name containing it wins).
    pub device: String,
    /// Remembered display name of the camera, used as a fallback if its USB
    /// port or cable changes and gives it a new id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Remembered model id of the camera, paired with `device_name` when
    /// falling back after a port change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    /// Keep the camera on when the setup uses it. Set to `false` to close the
    /// device without removing the source, its layout or its filters.
    #[serde(default = "yes", skip_serializing_if = "crate::filter::is_true")]
    pub enabled: bool,
    /// Close the camera while no visible item shows it on any program canvas,
    /// studio mode preview, multiview, projector, virtual camera or active ISO
    /// recording, and open it again when one does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shutdown_when_hidden: bool,
}

impl CameraSource {
    fn check_with_previous(
        &self,
        path: &str,
        issues: &mut Issues,
        check_new_limits: bool,
        prev: Option<&Self>,
    ) {
        if self.device.trim().is_empty() {
            issues.add(
                format!("{path}.device"),
                "give a camera's id or name from `isocast devices`",
            );
        }
        match (self.width, self.height) {
            (None, None) => {}
            (Some(w), Some(h)) => {
                for (field, value, prev_val) in [
                    ("width", w, prev.and_then(|p| p.width)),
                    ("height", h, prev.and_then(|p| p.height)),
                ] {
                    if value == 0
                        || (value > MAX_PICTURE_DIMENSION
                            && check_new_limits
                            && prev_val != Some(value))
                    {
                        issues.add(
                            format!("{path}.{field}"),
                            format!("must be from 1 to {MAX_PICTURE_DIMENSION}, got {value}"),
                        );
                    }
                }
            }
            _ => issues.add(
                format!(
                    "{path}.{}",
                    if self.width.is_none() {
                        "width"
                    } else {
                        "height"
                    }
                ),
                "give both width and height, or neither for the camera's best size",
            ),
        }
        if let Some(fps) = self.fps
            && (fps == 0
                || (fps > 240 && check_new_limits && prev.and_then(|p| p.fps) != Some(fps)))
        {
            issues.add(
                format!("{path}.fps"),
                format!("must be from 1 to 240, got {fps}"),
            );
        }
    }
}

impl Kind for CameraSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        self.check_with_previous(path, issues, true, None);
    }
}

/// A microphone or audio interface input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MicrophoneSource {
    /// "default", or an id, name or part of a name from `isocast devices`.
    /// An iPhone or iPad connected over USB (its screen's sound) goes by its
    /// id or whole name.
    #[serde(default = "default")]
    pub device: String,
    /// Remembered display name of the microphone, used as a fallback if its
    /// USB port or cable changes and gives it a new id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Remembered model id of the microphone, paired with `device_name`
    /// when falling back after a port change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    /// Which of the device's input channels to record, numbered from 1 as
    /// `isocast devices` lists them: one (`[1]`, a mic on input 1) is
    /// recorded as centred mono at full level; two (`[1, 2]`, `[3, 4]`) as
    /// left and right. Absent records inputs 1 and 2 as left and right (a
    /// 1-input device's input as one channel), on larger interfaces too;
    /// pick other inputs here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<Vec<u32>>,
}

impl MicrophoneSource {
    /// A source for `device` with its default channels.
    pub fn new(device: impl Into<String>) -> Self {
        Self {
            device: device.into(),
            device_name: None,
            device_model: None,
            channels: None,
        }
    }
}

impl Kind for MicrophoneSource {
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        let Some(channels) = &self.channels else {
            return;
        };
        let path = format!("{path}.channels");
        if !(1..=2).contains(&channels.len()) {
            issues.add(
                path,
                format!(
                    "give one channel (like [1], recorded as mono) or two (like [1, 2], \
                     recorded as stereo), not {}; or leave it out for the device's first two",
                    channels.len()
                ),
            );
            return;
        }
        for (i, channel) in channels.iter().enumerate() {
            if *channel == 0 {
                issues.add(
                    format!("{path}[{i}]"),
                    "channels are numbered from 1, as `isocast devices` lists them",
                );
            }
        }
        if channels.len() == 2 && channels[0] == channels[1] {
            issues.add(
                format!("{path}[1]"),
                format!(
                    "channel {} is given twice; give it once ([{}]) for mono at full level",
                    channels[0], channels[0]
                ),
            );
        }
    }
}

/// Audio the computer is playing, optionally leaving some apps out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SystemAudioSource {
    /// Apps whose sound is left out: names or bundle ids, or parts of
    /// names, as for `application_audio`'s `app` (`isocast devices` lists
    /// the apps that have opened audio).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
}

impl Kind for SystemAudioSource {
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        for (i, app) in self.exclude.iter().enumerate() {
            if app.trim().is_empty() {
                issues.add(
                    format!("{path}.exclude[{i}]"),
                    "name an app (a name, bundle id or part of a name), or remove the entry",
                );
            }
        }
    }
}

/// Which real device kind a template/init placeholder colour source stands in for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaceholderFor {
    Screen,
    Camera,
}

impl PlaceholderFor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Screen => "screen",
            Self::Camera => "camera",
        }
    }
}

/// A solid colour (OBS's Color Source).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ColorSource {
    /// `#rgb`, `#rrggbb` or `#rrggbbaa`.
    pub color: Color,
    /// Size in pixels; the canvas size if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Set by templates or `init_setup` when this colour stands in for a missing
    /// screen or camera. Survives save, undo, and rename, and clears
    /// automatically when the source is given a real kind (`display` or `camera`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder_for: Option<PlaceholderFor>,
}

impl Kind for ColorSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.color.rgba().is_none() {
            issues.add(
                format!("{path}.color"),
                format!(
                    "{:?} is not a colour; use #rgb, #rrggbb or #rrggbbaa",
                    self.color.0
                ),
            );
        }
        check_size(path, self.width, self.height, issues);
    }
}

/// An image file: PNG, JPEG, GIF (animated ones play), WebP, BMP, TGA or
/// SVG.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImageSource {
    /// The file: absolute, `~/...`, or relative to the setup file.
    pub path: String,
    /// For SVG, the size to draw it at; its own size if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

impl Kind for ImageSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.path.trim().is_empty() {
            issues.add(format!("{path}.path"), "give the image file");
        }
        check_size(path, self.width, self.height, issues);
    }
}

/// Images shown one after another (OBS's Image Slide Show), each fitted
/// inside the slide show's size and centred.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideshowSource {
    /// Image files, in order: absolute, `~/...`, or relative to the setup
    /// file.
    pub files: Vec<String>,
    /// How long each image shows, in milliseconds.
    #[serde(default = "slide_ms")]
    pub slide_ms: u32,
    /// How one image changes to the next (a fade by default).
    #[serde(default = "slide_transition")]
    pub transition: crate::Transition,
    /// Start again after the last image (else stay on it).
    #[serde(default = "yes", rename = "loop")]
    pub repeat: bool,
    /// Show the images in a random order.
    #[serde(default)]
    pub shuffle: bool,
    /// Size in pixels; the first image's size if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

impl SlideshowSource {
    fn check_with_previous(
        &self,
        path: &str,
        issues: &mut Issues,
        check_new_limits: bool,
        prev: Option<&Self>,
    ) {
        if self.files.is_empty() {
            issues.add(format!("{path}.files"), "give at least one image file");
        }
        for (i, file) in self.files.iter().enumerate() {
            if file.trim().is_empty() {
                issues.add(format!("{path}.files[{i}]"), "give the image file");
            }
        }
        if self.slide_ms < 100 {
            issues.add(
                format!("{path}.slide_ms"),
                format!("must be at least 100, got {}", self.slide_ms),
            );
        }
        if !matches!(
            self.transition.kind,
            crate::TransitionKind::Cut | crate::TransitionKind::Fade
        ) {
            issues.add(
                format!("{path}.transition.kind"),
                format!(
                    "slide shows change images with a cut or a fade, not a {}",
                    self.transition.kind.label()
                ),
            );
        }
        self.transition
            .check_unknown(&format!("{path}.transition"), issues);
        if !self.transition.is_cut() && self.transition.duration_ms >= self.slide_ms {
            issues.add(
                format!("{path}.transition.duration_ms"),
                "must be shorter than slide_ms",
            );
        } else if !self.transition.is_cut()
            && self.transition.duration_ms > crate::MAX_TRANSITION_MS
            && check_new_limits
            && prev.map(|p| p.transition.duration_ms) != Some(self.transition.duration_ms)
        {
            issues.add(
                format!("{path}.transition.duration_ms"),
                format!(
                    "must be at most {} (ms), got {}",
                    crate::MAX_TRANSITION_MS,
                    self.transition.duration_ms
                ),
            );
        }
        check_size(path, self.width, self.height, issues);
    }
}

impl Kind for SlideshowSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        self.check_with_previous(path, issues, true, None);
    }
}

/// Text (OBS's Text source), from `text`, a file, a data key or a countdown,
/// in a font, with an optional outline, shadow and background.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TextSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Or a file to read the text from, re-read when it changes: absolute,
    /// `~/...`, or relative to the setup file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Or a data key whose value it shows, drawn again when the value
    /// changes (`isocast data set KEY VALUE`, MCP set_data): strings as
    /// they are, numbers formatted, anything else as JSON; nothing while
    /// the key isn't set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
    /// Or a countdown from this many seconds, as `M:SS`. It starts each
    /// time the program shows it, and shows nothing once it has run out.
    /// Only a text source counts down, not an item's `content`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_seconds: Option<u32>,
    /// A font family installed on this Mac, like "Helvetica Neue" or
    /// "Menlo".
    #[cfg_attr(
        windows,
        schemars(description = "A font family installed on this PC, such as Segoe UI or Arial.")
    )]
    #[serde(default = "font")]
    pub font: String,
    /// Font size in pixels.
    #[serde(default = "text_size")]
    pub size: f32,
    /// 100 (thin) to 900 (black); 400 is regular, 700 bold.
    #[serde(default = "regular")]
    pub weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default = "white")]
    pub color: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<TextOutline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    /// A colour behind the text box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    #[serde(default)]
    pub align: TextAlign,
    /// Wrap lines at this width in pixels; otherwise each line of the text
    /// is one line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap_width: Option<u32>,
    /// Space around the text, in pixels.
    #[serde(default)]
    pub padding: u32,
    /// Line spacing, as a multiple of the font size.
    #[serde(default = "line_height")]
    pub line_height: f32,
    /// A fixed size in pixels; the text's own size if absent. Set it for
    /// text that changes, so the source keeps one size. `align` places
    /// the lines across this width, inside the padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextOutline {
    /// Width in pixels.
    pub width: f32,
    pub color: Color,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextShadow {
    /// Offset in pixels.
    #[serde(default = "two")]
    pub x: f32,
    #[serde(default = "two")]
    pub y: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

impl TextSource {
    /// Check settings, enforcing limits tightened after 0.0.11 only when
    /// `check_new_limits` is true and the value is not unchanged from `prev`.
    pub(crate) fn check_with_previous(
        &self,
        path: &str,
        issues: &mut Issues,
        check_new_limits: bool,
        prev: Option<&Self>,
    ) {
        let given = [
            self.text.is_some(),
            self.file.is_some(),
            self.data.is_some(),
            self.countdown_seconds.is_some(),
        ];
        if given.into_iter().filter(|given| *given).count() != 1 {
            issues.add(path, "give one of text, file, data or countdown_seconds");
        }
        if let Some(file) = &self.file
            && file.trim().is_empty()
        {
            issues.add(format!("{path}.file"), "give the text file");
        }
        if check_new_limits
            && let Some(text) = &self.text
            && prev.and_then(|p| p.text.as_deref()) != Some(text.as_str())
        {
            let chars = text.chars().count();
            if chars > MAX_TEXT_CHARS {
                issues.add(
                    format!("{path}.text"),
                    format!(
                        "{chars} characters exceeds the limit of {MAX_TEXT_CHARS}; shorten the text or read it from a file or data key"
                    ),
                );
            }
        }
        if let Some(seconds) = self.countdown_seconds
            && !(1..=86_400).contains(&seconds)
        {
            issues.add(
                format!("{path}.countdown_seconds"),
                "must be from 1 to 86400 (a day)",
            );
        }
        if let Some(problem) = self.data.as_deref().and_then(crate::data::key_problem) {
            issues.add(format!("{path}.data"), problem);
        }
        if !(1.0..=1000.0).contains(&self.size) {
            issues.add(format!("{path}.size"), "must be from 1 to 1000 pixels");
        }
        if !(100..=900).contains(&self.weight) {
            issues.add(format!("{path}.weight"), "must be from 100 to 900");
        }
        if !(0.5..=3.0).contains(&self.line_height) {
            issues.add(format!("{path}.line_height"), "must be from 0.5 to 3");
        }
        let mut colors = vec![("color", &self.color)];
        colors.extend(self.outline.as_ref().map(|o| ("outline.color", &o.color)));
        colors.extend(self.shadow.as_ref().map(|s| ("shadow.color", &s.color)));
        colors.extend(self.background.as_ref().map(|c| ("background", c)));
        for (field, color) in colors {
            if color.rgba().is_none() {
                issues.add(
                    format!("{path}.{field}"),
                    format!(
                        "{:?} is not a colour; use #rgb, #rrggbb or #rrggbbaa",
                        color.0
                    ),
                );
            }
        }
        if self
            .outline
            .as_ref()
            .is_some_and(|o| !(0.0..=100.0).contains(&o.width))
        {
            issues.add(
                format!("{path}.outline.width"),
                "must be from 0 to 100 pixels",
            );
        }
        if let Some(shadow) = &self.shadow {
            for (field, value, prev_val) in [
                (
                    "shadow.x",
                    shadow.x,
                    prev.and_then(|p| p.shadow.as_ref()).map(|s| s.x),
                ),
                (
                    "shadow.y",
                    shadow.y,
                    prev.and_then(|p| p.shadow.as_ref()).map(|s| s.y),
                ),
            ] {
                if !value.is_finite() {
                    issues.add(
                        format!("{path}.{field}"),
                        "must be from -1000 to 1000 pixels",
                    );
                } else if !(-1000.0..=1000.0).contains(&value)
                    && check_new_limits
                    && prev_val != Some(value)
                {
                    issues.add(
                        format!("{path}.{field}"),
                        format!("must be from -1000 to 1000 pixels, got {value}"),
                    );
                }
            }
        }
        if self.padding > 2048 && check_new_limits && prev.map(|p| p.padding) != Some(self.padding)
        {
            issues.add(
                format!("{path}.padding"),
                format!("must be from 0 to 2048 pixels, got {}", self.padding),
            );
        }
        if let Some(wrap_width) = self.wrap_width {
            if wrap_width == 0 {
                issues.add(
                    format!("{path}.wrap_width"),
                    format!("must be from 1 to {MAX_PICTURE_DIMENSION}, got 0"),
                );
            } else if wrap_width > MAX_PICTURE_DIMENSION
                && check_new_limits
                && prev.and_then(|p| p.wrap_width) != Some(wrap_width)
            {
                issues.add(
                    format!("{path}.wrap_width"),
                    format!("must be from 1 to {MAX_PICTURE_DIMENSION}, got {wrap_width}"),
                );
            }
        }
        check_size(path, self.width, self.height, issues);
    }

    /// Warnings for legacy 0.0.11 values that exceed 0.0.12 limits and are
    /// clamped safely by the renderer.
    pub(crate) fn legacy_limit_warnings(&self, path: &str, out: &mut Issues) {
        if let Some(text) = &self.text {
            let chars = text.chars().count();
            if chars > MAX_TEXT_CHARS {
                out.add(
                    format!("{path}.text"),
                    format!(
                        "legacy text length ({chars} chars) exceeds {MAX_TEXT_CHARS}; clamped when drawing"
                    ),
                );
            }
        }
        if let Some(shadow) = &self.shadow {
            for (field, value) in [("shadow.x", shadow.x), ("shadow.y", shadow.y)] {
                if value.is_finite() && !(-1000.0..=1000.0).contains(&value) {
                    out.add(
                        format!("{path}.{field}"),
                        format!(
                            "legacy {field} ({value}) is outside -1000 to 1000; clamped when drawing"
                        ),
                    );
                }
            }
        }
        if self.padding > 2048 {
            out.add(
                format!("{path}.padding"),
                format!(
                    "legacy padding ({}) exceeds 2048; clamped to 2048 when drawing",
                    self.padding
                ),
            );
        }
        if let Some(w) = self.wrap_width
            && w > MAX_PICTURE_DIMENSION
        {
            out.add(
                format!("{path}.wrap_width"),
                format!(
                    "legacy wrap_width ({w}) exceeds {MAX_PICTURE_DIMENSION}; clamped when drawing"
                ),
            );
        }
    }
}

impl Kind for TextSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        self.check_with_previous(path, issues, true, None);
    }
}

/// The styling fields a subtitle textbox shares with a text source: font,
/// colour, outline, shadow, background, alignment, wrapping, padding and a
/// fixed box size. Placement and transform belong to the scene item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaptionStyle {
    /// A font family installed on this Mac, like "Helvetica Neue" or "Menlo".
    #[serde(default = "font")]
    pub font: String,
    /// Largest font size in pixels. The text shrinks as needed to fit the
    /// box on one line.
    #[serde(default = "text_size")]
    pub max_font_size: f32,
    /// 100 (thin) to 900 (black); 400 is regular, 700 bold.
    #[serde(default = "regular")]
    pub weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default = "white")]
    pub color: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<TextOutline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<TextShadow>,
    /// A colour behind the text box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    #[serde(default)]
    pub align: TextAlign,
    /// Space around the text, in pixels.
    #[serde(default)]
    pub padding: u32,
    /// A fixed width in pixels; defaults to 960 for a subtitle textbox.
    #[serde(default = "caption_width", skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// A fixed height in pixels; defaults to 120 for a subtitle textbox.
    #[serde(default = "caption_height", skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

fn caption_width() -> Option<u32> {
    Some(960)
}

fn caption_height() -> Option<u32> {
    Some(120)
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            font: font(),
            max_font_size: 36.0,
            weight: regular(),
            italic: false,
            color: white(),
            outline: None,
            shadow: None,
            background: Some(Color("#000000b0".into())),
            align: TextAlign::Center,
            padding: 12,
            width: Some(960),
            height: Some(120),
        }
    }
}

impl CaptionStyle {
    fn as_text(&self, text: Option<String>, data: Option<String>) -> TextSource {
        TextSource {
            text,
            file: None,
            data,
            countdown_seconds: None,
            font: self.font.clone(),
            size: self.max_font_size,
            weight: self.weight,
            italic: self.italic,
            color: self.color.clone(),
            outline: self.outline.clone(),
            shadow: self.shadow.clone(),
            background: self.background.clone(),
            align: self.align,
            wrap_width: None,
            padding: self.padding,
            line_height: 1.0,
            width: self.width,
            height: self.height,
        }
    }
}

/// Live caption textbox: shows one subtitle pipeline's active cue in a
/// chosen language, styled like a text source. Unlike a text source it is
/// data-bound to the pipeline's cue store, so it draws nothing while no
/// caption is active. Placement and transform belong to its scene item(s).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitlesSource {
    /// The Audio Subtitles & Dubbing source whose subtitles provide the cues.
    #[serde(default)]
    pub source: String,
    /// Which caption language this textbox shows.
    #[serde(default)]
    pub language: crate::SubtitlesLanguage,
    /// Speaker slot (1-based) for a diarized shared-microphone pipeline;
    /// absent shows the mixed microphone key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
    /// Whether to render live captions into program video. Off by default:
    /// live burned subtitles are late and are dropped as a realtime goal;
    /// use SRT/tx3g tracks or the offline VOD renderer instead.
    #[serde(default)]
    pub burn_in: bool,
    /// Styling fields, as on a text source.
    #[serde(flatten)]
    pub style: CaptionStyle,
}

impl Default for SubtitlesSource {
    fn default() -> Self {
        Self {
            source: String::new(),
            language: crate::SubtitlesLanguage::English,
            speaker: None,
            burn_in: false,
            style: CaptionStyle::default(),
        }
    }
}

impl SubtitlesSource {
    /// The data key derived from the active cue for this pipeline,
    /// language and optional speaker, such as `caption.mic.id` or
    /// `caption.mic.s1.id`.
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

    /// The text-source settings the renderer uses, bound to this
    /// pipeline's derived caption data key. Live burn-in is off by default:
    /// without `burn_in`, the source renders empty and captions stay in the
    /// dock, SRT/tx3g tracks and offline VOD export.
    pub fn text_source(&self) -> TextSource {
        if self.burn_in {
            self.style.as_text(None, Some(self.data_key()))
        } else {
            self.style.as_text(Some(String::new()), None)
        }
    }
}

impl Kind for SubtitlesSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.source.trim().is_empty() {
            issues.add(
                format!("{path}.source"),
                "select an Audio Subtitles & Dubbing source with subtitles enabled",
            );
        }
        if self.speaker == Some(0) {
            issues.add(format!("{path}.speaker"), "speaker slots start at 1");
        }
        self.style
            .as_text(Some(String::new()), None)
            .check_with_previous(path, issues, true, None);
    }
}

/// Audio Subtitles & Dubbing: captions and dubbing for an existing audio
/// source, sharing recognition, translation and diarization. It appears in
/// the Audio Mixer and is selectable by a `subtitles` textbox source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SpeechSource {
    /// Existing audio source whose sound is captioned and dubbed.
    pub source: String,
    /// Speech recognition engine: `whisper` (default; local open-weight
    /// Whisper), `trelis` (Trelis streaming-transcription-1), `tiny_asr`
    /// (local TinyASR English/Indonesian Rust models), `peel` (local Peel
    /// Listen 1 English ONNX transducer), `kirinki` (local Kirinki-110M
    /// English ONNX recogniser), `cohere` (local Cohere Transcribe 2.0 Nano
    /// 4-bit ONNX, 14 languages including English and excluding Indonesian),
    /// `parakeet` (local Parakeet Ultra 4-bit ONNX, 25 European languages
    /// including English and excluding Indonesian), `parakeet_redux` (smaller
    /// 2-bit Parakeet Redux, same languages), or `desert_ant` (Desert Ant Voz
    /// through the installed desertant CLI).
    #[serde(default)]
    pub asr_engine: crate::SubtitlesAsr,
    /// Live speech-activity detection: `energy` (default; fast RMS VAD) or
    /// `silero` (Silero VAD v5, more robust in noise).
    #[serde(default)]
    pub vad: crate::SpeechVad,
    /// Translation engine: `opus` (default; local OPUS-MT) or
    /// `foundation` (Apple Foundation Models, macOS 26+ with Apple
    /// Intelligence, slower but cleaner).
    #[serde(default)]
    pub translator_backend: crate::SubtitlesTranslator,
    /// Spoken language in the audio source: `auto` (default; detect it),
    /// `en`, or `id`.
    #[serde(default)]
    pub source_language: crate::SpeechLanguage,
    /// Identify speakers on a shared microphone with ECAPA embeddings and
    /// publish per-speaker caption keys (`caption.<source>.s<N>.<lang>`).
    #[serde(default)]
    pub diarize: bool,
    /// Expected number of speakers for diarization (0 = automatic).
    #[serde(default)]
    pub speaker_count: u8,
    /// Cosine similarity threshold for diarizer clustering (0 to 1);
    /// 0.45 matches the shared-mic baseline.
    #[serde(default = "speech_diarizer_threshold")]
    pub diarizer_threshold: f32,
    /// Enable live captions, timed cues and subtitle embedding/sidecars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitles: Option<SubtitlesOptions>,
    /// Enable synthesized dubbing into the native dub bus and track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dubbing: Option<DubbingOptions>,
}

fn speech_diarizer_threshold() -> f32 {
    0.45
}

impl Default for SpeechSource {
    fn default() -> Self {
        Self {
            source: String::new(),
            asr_engine: crate::SubtitlesAsr::default(),
            vad: crate::SpeechVad::default(),
            translator_backend: crate::SubtitlesTranslator::default(),
            source_language: crate::SpeechLanguage::default(),
            diarize: false,
            speaker_count: 0,
            diarizer_threshold: speech_diarizer_threshold(),
            subtitles: None,
            dubbing: None,
        }
    }
}

/// Caption output settings of an Audio Subtitles & Dubbing source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SubtitlesOptions {
    /// Language the captions are translated into: `id` (default), `en`, or
    /// `none` to show only the original-language captions without a
    /// translator backend.
    #[serde(default = "speech_subtitles_target")]
    pub target_language: crate::SubtitlesTargetLanguage,
    /// Retired: RTMP/FLV has no standard timed-text track and this flag is
    /// ignored. Kept for loading older setups; use recording tx3g/SRT or
    /// offline VOD export instead.
    #[serde(default)]
    pub embed_stream_container: bool,
    /// Embed subtitle cues in the recording container where the protocol or
    /// container supports a timed-text track (MOV/MP4 recordings).
    #[serde(default)]
    pub embed_record_container: bool,
    /// Write subtitle sidecar files (for example `.srt`) alongside each
    /// recording file.
    #[serde(default)]
    pub embed_file: bool,
}

fn speech_subtitles_target() -> crate::SubtitlesTargetLanguage {
    crate::SubtitlesTargetLanguage::Indonesian
}

impl Default for SubtitlesOptions {
    fn default() -> Self {
        Self {
            target_language: speech_subtitles_target(),
            embed_stream_container: false,
            embed_record_container: false,
            embed_file: false,
        }
    }
}

/// Dubbing output settings of an Audio Subtitles & Dubbing source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DubbingOptions {
    /// Language the dub speaks: `id` (default) or `en`.
    #[serde(default = "speech_dubbing_target")]
    pub target_language: crate::SubtitlesLanguage,
    /// Speech synthesis engine: `arbo` (default; local open-weight
    /// ArboTTS), `say` (optional macOS voice), `echo_air` (optional
    /// English Echo-Air through the installed ptts helper), `atlas` (optional
    /// English atlas-tts through the installed native atlas helper), `zonos3`
    /// (optional multilingual ZONOS3-Mini through the native zonos3-server
    /// helper), or `siri` (optional macOS voice).
    #[serde(default)]
    pub tts_engine: crate::DubbingTts,
    /// Voice name for the selected synthesis engine, such as `nina` or
    /// `omar` for ArboTTS.
    #[serde(default = "speech_dubbing_voice")]
    pub voice: String,
    /// When diarizing, only synthesize this speaker slot (1-based); absent
    /// synthesizes every speaker on this dub track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u8>,
    /// Play synthesized dubs live in the program mix. Off by default: live
    /// playback is queued at publication time and late, while the default
    /// records aligned dub clips for offline VOD export.
    #[serde(default)]
    pub live: bool,
}

fn speech_dubbing_target() -> crate::SubtitlesLanguage {
    crate::SubtitlesLanguage::Indonesian
}

fn speech_dubbing_voice() -> String {
    "nina".into()
}

impl Default for DubbingOptions {
    fn default() -> Self {
        Self {
            target_language: speech_dubbing_target(),
            tts_engine: crate::DubbingTts::Arbo,
            voice: speech_dubbing_voice(),
            speaker: None,
            live: false,
        }
    }
}

impl SpeechSource {
    /// Whether this pipeline runs diarization for at least one output.
    pub fn diarizes(&self) -> bool {
        self.diarize && (self.subtitles.is_some() || self.dubbing.is_some())
    }

    /// Convert the shared pipeline and caption options to the speech
    /// engine's subtitle settings.
    pub fn subtitles_settings(&self) -> Option<crate::Subtitles> {
        let output = self.subtitles.as_ref()?;
        Some(crate::Subtitles {
            asr_engine: self.asr_engine,
            translator_backend: self.translator_backend,
            source_language: self.source_language,
            target_language: output.target_language,
            embed_stream_container: output.embed_stream_container,
            embed_record_container: output.embed_record_container,
            embed_file: output.embed_file,
            diarize: self.diarize,
            speaker_count: self.speaker_count,
            diarizer_threshold: self.diarizer_threshold,
        })
    }

    /// Convert the shared pipeline and dubbing options to the speech
    /// engine's dubbing settings.
    pub fn dubbing_settings(&self) -> Option<crate::Dubbing> {
        let output = self.dubbing.as_ref()?;
        Some(crate::Dubbing {
            asr_engine: self.asr_engine,
            translator_backend: self.translator_backend,
            source_language: self.source_language,
            target_language: output.target_language,
            tts_engine: output.tts_engine,
            voice: output.voice.clone(),
            diarize: self.diarize,
            speaker_count: self.speaker_count,
            diarizer_threshold: self.diarizer_threshold,
            speaker: output.speaker,
            live: output.live,
        })
    }
}

impl Kind for SpeechSource {
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.source.trim().is_empty() {
            issues.add(
                format!("{path}.source"),
                "select an existing audio source to subtitle and dub",
            );
        }
        if self.speaker_count > 32 {
            issues.add(
                format!("{path}.speaker_count"),
                "speaker_count must be between 0 and 32",
            );
        }
        if !self.diarizer_threshold.is_finite() || !(0.0..=1.0).contains(&self.diarizer_threshold) {
            issues.add(
                format!("{path}.diarizer_threshold"),
                "threshold must be between 0 and 1",
            );
        }
        if self.subtitles.is_none() && self.dubbing.is_none() {
            issues.add(
                format!("{path}.subtitles"),
                "enable Subtitles, Dubbing, or both; otherwise this source has no output",
            );
        }
        if matches!(
            self.asr_engine,
            crate::SubtitlesAsr::Peel
                | crate::SubtitlesAsr::Kirinki
                | crate::SubtitlesAsr::Cohere
                | crate::SubtitlesAsr::Parakeet
                | crate::SubtitlesAsr::ParakeetRedux
        ) && self.source_language.language() == Some(crate::SubtitlesLanguage::Indonesian)
        {
            let (engine, detail) = match self.asr_engine {
                crate::SubtitlesAsr::Peel => (
                    "Peel Listen 1",
                    "understands English only; choose English or another engine",
                ),
                crate::SubtitlesAsr::Kirinki => (
                    "Kirinki-110M",
                    "understands English only; choose English or another engine",
                ),
                crate::SubtitlesAsr::Cohere => (
                    "Cohere Transcribe 2.0 Nano",
                    "does not support Indonesian; choose English or another engine",
                ),
                crate::SubtitlesAsr::Parakeet => (
                    "Parakeet Ultra",
                    "covers 25 European languages and does not support Indonesian; choose English or another engine",
                ),
                crate::SubtitlesAsr::ParakeetRedux => (
                    "Parakeet Redux",
                    "covers 25 European languages and does not support Indonesian; choose English or another engine",
                ),
                _ => unreachable!(),
            };
            issues.add(format!("{path}.asr_engine"), format!("{engine} {detail}"));
        }
        if let Some(dubbing) = &self.dubbing {
            let dubbing_path = format!("{path}.dubbing");
            if matches!(
                dubbing.tts_engine,
                crate::DubbingTts::EchoAir | crate::DubbingTts::Atlas
            ) && dubbing.target_language != crate::SubtitlesLanguage::English
            {
                let engine = if dubbing.tts_engine == crate::DubbingTts::Atlas {
                    "atlas-tts"
                } else {
                    "Echo-Air"
                };
                issues.add(
                    format!("{dubbing_path}.tts_engine"),
                    format!(
                        "{engine} speaks English only; select English or ArboTTS for Indonesian"
                    ),
                );
            }
            if dubbing.voice.trim().is_empty() {
                issues.add(format!("{dubbing_path}.voice"), "give a voice name");
            }
            if dubbing.voice.chars().count() > 64 {
                issues.add(
                    format!("{dubbing_path}.voice"),
                    "voice names are at most 64 characters",
                );
            }
            if let Some(speaker) = dubbing.speaker {
                if speaker == 0 {
                    issues.add(
                        format!("{dubbing_path}.speaker"),
                        "speaker slots start at 1",
                    );
                }
                if !self.diarize {
                    issues.add(
                        format!("{dubbing_path}.speaker"),
                        "turn on diarize to route a dub to one speaker",
                    );
                }
                if self.speaker_count > 0 && speaker > self.speaker_count {
                    issues.add(
                        format!("{dubbing_path}.speaker"),
                        format!(
                            "speaker {speaker} exceeds speaker_count {}",
                            self.speaker_count
                        ),
                    );
                }
            }
        }
    }
}

fn font() -> String {
    "Helvetica Neue".into()
}

fn text_size() -> f32 {
    72.0
}

fn regular() -> u16 {
    400
}

fn white() -> Color {
    Color("#ffffff".into())
}

fn line_height() -> f32 {
    1.2
}

fn two() -> f32 {
    2.0
}

/// Video and audio files (OBS's Media Source): one file, or a playlist
/// played in order. Its sound goes into the mixer like any audio source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MediaSource {
    /// Files to play, in order: absolute, `~/...`, or relative to the setup
    /// file. MOV, MP4, M4A, MP3, WAV and anything else macOS can decode.
    pub files: Vec<String>,
    /// Start again after the last file (else hold its last frame).
    #[serde(default, rename = "loop")]
    pub repeat: bool,
    /// Playback speed, 0.25 to 4; sound changes pitch with it.
    #[serde(default = "one_speed")]
    pub speed: f32,
    /// Play from the start each time the program shows it, and not while
    /// it is off air (else it plays all along). Media without video is on
    /// air while a scene on air has an item for it; with no item in any
    /// scene it always plays.
    #[serde(default = "yes")]
    pub restart_on_activate: bool,
}

impl Kind for MediaSource {
    const VIDEO: bool = true;
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.files.is_empty() {
            issues.add(format!("{path}.files"), "give at least one media file");
        }
        for (i, file) in self.files.iter().enumerate() {
            if file.trim().is_empty() {
                issues.add(format!("{path}.files[{i}]"), "give the media file");
            }
        }
        if !(0.25..=4.0).contains(&self.speed) {
            issues.add(format!("{path}.speed"), "must be from 0.25 to 4");
        }
    }
}

fn one_speed() -> f32 {
    1.0
}

/// A web page (OBS's Browser Source), rendered by WebKit at a set size,
/// transparent where the page is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BrowserSource {
    /// An http(s) or file URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Or a local HTML file: absolute, `~/...`, or relative to the setup
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The page's size in CSS pixels.
    #[serde(default = "browser_width")]
    pub width: u32,
    #[serde(default = "browser_height")]
    pub height: u32,
    /// Frames drawn per second.
    #[serde(default = "browser_fps")]
    pub fps: u32,
    /// CSS added to the page (OBS's default makes the page transparent).
    #[serde(default = "browser_css")]
    pub css: String,
    /// Send the page's sound to the mixer as this source's audio, instead
    /// of playing it aloud (OBS's "Control audio via OBS").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control_audio: bool,
    /// Unload the page while the program doesn't show it, and load it
    /// afresh when it does (OBS's "Shutdown source when not visible").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shutdown_when_hidden: bool,
    /// Reload the page each time the program shows it again (OBS's
    /// "Refresh browser when scene becomes active").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refresh_when_shown: bool,
}

impl Kind for BrowserSource {
    const VIDEO: bool = true;

    fn audio(&self) -> bool {
        self.control_audio
    }

    fn check(&self, path: &str, issues: &mut Issues) {
        match (&self.url, &self.file) {
            (Some(url), None) => {
                if !["http://", "https://", "file://"]
                    .iter()
                    .any(|p| url.starts_with(p))
                {
                    issues.add(
                        format!("{path}.url"),
                        "must start with http://, https:// or file://",
                    );
                }
            }
            (None, Some(file)) => {
                if file.trim().is_empty() {
                    issues.add(format!("{path}.file"), "give the HTML file");
                }
            }
            _ => issues.add(path, "give either url or file"),
        }
        check_size(path, Some(self.width), Some(self.height), issues);
        if !(1..=60).contains(&self.fps) {
            issues.add(format!("{path}.fps"), "must be from 1 to 60");
        }
    }
}

fn browser_width() -> u32 {
    800
}

fn browser_height() -> u32 {
    600
}

fn browser_fps() -> u32 {
    30
}

pub(crate) fn browser_css() -> String {
    "body { background-color: rgba(0, 0, 0, 0); margin: 0px auto; overflow: hidden; }".into()
}

/// The service a chat is read from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatService {
    /// Twitch, read anonymously: no account, login or key.
    #[default]
    Twitch,
}

/// A live chat, drawn by Isocast on a transparent background, newest
/// message at the bottom. Twitch's is read anonymously: no login or key,
/// and Isocast can't write in it. Messages moderators delete, and chats
/// they clear, disappear at once. Nothing is kept on disk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChatSource {
    #[serde(default)]
    pub service: ChatService,
    /// The channel's name, as in its address: `twitch.tv/NAME`.
    pub channel: String,
    /// The chat's width in pixels, where messages wrap.
    #[serde(default = "chat_width")]
    pub width: u32,
    /// Its height in pixels: only whole messages that fit show.
    #[serde(default = "chat_height")]
    pub height: u32,
    /// Text size in pixels.
    #[serde(default = "chat_text_size")]
    pub text_size: u32,
    /// The most messages shown at once, however many fit.
    #[serde(default = "chat_messages")]
    pub max_messages: u32,
    /// Show each name in the colour its owner chose, lightened where it
    /// would be too dark to read; else every name is white.
    #[serde(default = "yes")]
    pub name_colors: bool,
    /// Leave out messages that are commands for bots (`!uptime`).
    #[serde(default = "yes")]
    pub hide_commands: bool,
    /// The side messages line up on.
    #[serde(default)]
    pub align: TextAlign,
}

impl ChatSource {
    /// Frames drawn per second while messages come in; none while the
    /// chat is still.
    pub const FPS: u32 = 30;

    /// A chat of `channel` with the default look.
    pub fn new(channel: impl Into<String>) -> Self {
        Self {
            service: ChatService::Twitch,
            channel: channel.into(),
            width: chat_width(),
            height: chat_height(),
            text_size: chat_text_size(),
            max_messages: chat_messages(),
            name_colors: true,
            hide_commands: true,
            align: TextAlign::Left,
        }
    }

    /// The channel as the service spells it: `Name`, `@name`, `#name` and
    /// the channel's address are all `name`. Fails, saying what to give,
    /// if it can't be a channel.
    pub fn login(&self) -> Result<String, String> {
        let given = self.channel.trim();
        let mut name = given;
        for prefix in ["https://", "http://", "www.", "m.", "twitch.tv/"] {
            if let Some(head) = name.get(..prefix.len())
                && head.eq_ignore_ascii_case(prefix)
            {
                name = &name[prefix.len()..];
            }
        }
        let name = name
            .trim_start_matches(['@', '#'])
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if name.is_empty() {
            return Err("give the Twitch channel's name, as in twitch.tv/NAME".into());
        }
        let valid = name.len() <= 25
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !valid {
            return Err(format!(
                "{given:?} is not a Twitch channel; give its name as in twitch.tv/NAME: at most \
                 25 letters, digits and underscores"
            ));
        }
        Ok(name)
    }
}

impl Kind for ChatSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if let Err(problem) = self.login() {
            issues.add(format!("{path}.channel"), problem);
        }
        check_size(path, Some(self.width), Some(self.height), issues);
        if !(8..=400).contains(&self.text_size) {
            issues.add(format!("{path}.text_size"), "must be from 8 to 400 pixels");
        }
        if !(1..=200).contains(&self.max_messages) {
            issues.add(format!("{path}.max_messages"), "must be from 1 to 200");
        }
    }
}

fn chat_width() -> u32 {
    480
}

fn chat_height() -> u32 {
    720
}

fn chat_text_size() -> u32 {
    28
}

fn chat_messages() -> u32 {
    50
}
/// Width and height come together, from 1 to 8192.
fn check_size(path: &str, width: Option<u32>, height: Option<u32>, issues: &mut Issues) {
    match (width, height) {
        (Some(w), Some(h)) if (1..=8192).contains(&w) && (1..=8192).contains(&h) => {}
        (None, None) => {}
        (Some(w), Some(_)) => issues.add(
            format!(
                "{path}.{}",
                if !(1..=8192).contains(&w) {
                    "width"
                } else {
                    "height"
                }
            ),
            "width and height must be from 1 to 8192",
        ),
        _ => issues.add(
            format!(
                "{path}.{}",
                if width.is_none() { "width" } else { "height" }
            ),
            "give both width and height in one source patch, or neither",
        ),
    }
}

fn slide_ms() -> u32 {
    8000
}

fn slide_transition() -> crate::Transition {
    crate::Transition::fade(700)
}

fn yes() -> bool {
    true
}

/// Synthetic video that needs no permissions: moving colour bars, a frame
/// counter and a burnt-in clock. It flashes for 100 ms at every whole
/// second of the session clock, in step with `tone` beeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TestPatternSource {
    #[serde(default = "pattern_width")]
    pub width: u32,
    #[serde(default = "pattern_height")]
    pub height: u32,
    #[serde(default = "pattern_fps")]
    pub fps: u32,
}

impl Default for TestPatternSource {
    fn default() -> Self {
        Self {
            width: pattern_width(),
            height: pattern_height(),
            fps: pattern_fps(),
        }
    }
}

impl Kind for TestPatternSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        for (field, value) in [("width", self.width), ("height", self.height)] {
            if value == 0 || value % 2 != 0 || value > 8192 {
                issues.add(
                    format!("{path}.{field}"),
                    format!("{value} must be an even number from 2 to 8192"),
                );
            }
        }
        if !(1..=240).contains(&self.fps) {
            issues.add(
                format!("{path}.fps"),
                format!("fps must be between 1 and 240, got {}", self.fps),
            );
        }
    }
}

/// Synthetic stereo audio that needs no permissions: a 100 ms beep at
/// every whole second of the session clock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToneSource {
    /// Beep pitch in Hz.
    #[serde(default = "tone_frequency")]
    pub frequency: u32,
}

impl Default for ToneSource {
    fn default() -> Self {
        Self {
            frequency: tone_frequency(),
        }
    }
}

impl Kind for ToneSource {
    const AUDIO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if !(20..=20_000).contains(&self.frequency) {
            issues.add(
                format!("{path}.frequency"),
                format!("{} Hz is out of range; use 20–20000", self.frequency),
            );
        }
    }
}

fn main() -> String {
    "main".into()
}

fn default() -> String {
    "default".into()
}

pub(crate) fn pattern_width() -> u32 {
    1920
}

pub(crate) fn pattern_height() -> u32 {
    1080
}

pub(crate) fn pattern_fps() -> u32 {
    60
}

fn tone_frequency() -> u32 {
    1000
}

/// How one Audio Spectrum layer draws the live bands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AudioSpectrumStyle {
    /// Vertical bars rising from the bottom edge.
    #[default]
    Bars,
    /// Vertical bars mirrored above and below the centre line.
    Mirrored,
    /// Horizontal bars growing from the left edge, one row per band.
    Horizontal,
    /// A smooth waveform-like line across the width.
    Wave,
    /// Radial bars around a circular ring.
    Circular,
}

/// One spectrum layer drawn by an Audio Spectrum source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioSpectrumOption {
    /// How the bands are drawn: bars (bottom-up columns), mirrored (around the centre), horizontal (left-to-right rows), wave (smooth line), or circular (radial ring).
    #[serde(default)]
    pub style: AudioSpectrumStyle,
    /// Number of bars/bands, 8 to 128.
    #[serde(default = "audio_spectrum_bars")]
    pub bars: u32,
    /// Bar width or wave thickness as a fraction of its slot, 0.05 to 1.0.
    #[serde(default = "audio_spectrum_width")]
    pub bar_width: f32,
    /// Longest bar/layer extent as a fraction of the usable height or radius, 0.0 to 1.0.
    #[serde(default = "audio_spectrum_length")]
    pub bar_length: f32,
    /// Radius of the inner hole for circular style, as a fraction of half the smaller side, 0.05 to 0.95.
    #[serde(default = "audio_spectrum_inner")]
    pub inner_radius: f32,
    /// Rotation of the first bar for circular style, in degrees clockwise.
    #[serde(default)]
    pub rotation: f32,
    /// Brightness of the inner ring glow for circular style, 0.0 to 1.0.
    #[serde(default = "audio_spectrum_glow")]
    pub glow: f32,
    /// Colour at the base or inner edge.
    #[serde(default = "audio_spectrum_low")]
    pub color_low: Color,
    /// Colour at the tips or far edge.
    #[serde(default = "audio_spectrum_high")]
    pub color_high: Color,
    /// Overall opacity, 0.0 to 1.0.
    #[serde(default = "audio_spectrum_opacity")]
    pub opacity: f32,
}

fn audio_spectrum_source() -> String {
    "program".into()
}
fn audio_spectrum_bars() -> u32 {
    48
}
fn audio_spectrum_width() -> f32 {
    0.58
}
fn audio_spectrum_length() -> f32 {
    0.75
}
fn audio_spectrum_inner() -> f32 {
    0.55
}
fn audio_spectrum_glow() -> f32 {
    0.5
}
fn audio_spectrum_low() -> Color {
    Color("#6cc5ff".into())
}
fn audio_spectrum_high() -> Color {
    Color("#b388ff".into())
}
fn audio_spectrum_opacity() -> f32 {
    1.0
}

impl Default for AudioSpectrumOption {
    fn default() -> Self {
        Self {
            style: AudioSpectrumStyle::Bars,
            bars: audio_spectrum_bars(),
            bar_width: audio_spectrum_width(),
            bar_length: audio_spectrum_length(),
            inner_radius: audio_spectrum_inner(),
            rotation: 0.0,
            glow: audio_spectrum_glow(),
            color_low: audio_spectrum_low(),
            color_high: audio_spectrum_high(),
            opacity: audio_spectrum_opacity(),
        }
    }
}

impl AudioSpectrumOption {
    fn check(&self, path: &str, issues: &mut Issues) {
        if !(8..=128).contains(&self.bars) {
            issues.add(
                format!("{path}.bars"),
                format!("bars must be between 8 and 128, got {}", self.bars),
            );
        }
        for (field, value, min, max) in [
            ("bar_width", self.bar_width, 0.05, 1.0),
            ("bar_length", self.bar_length, 0.0, 1.0),
            ("inner_radius", self.inner_radius, 0.05, 0.95),
            ("rotation", self.rotation, -3600.0, 3600.0),
            ("glow", self.glow, 0.0, 1.0),
            ("opacity", self.opacity, 0.0, 1.0),
        ] {
            if !value.is_finite() || value < min || value > max {
                issues.add(
                    format!("{path}.{field}"),
                    format!("{field} must be between {min} and {max}, got {value}"),
                );
            }
        }
        for (field, value) in [
            ("color_low", &self.color_low),
            ("color_high", &self.color_high),
        ] {
            if value.rgba().is_none() {
                issues.add(
                    format!("{path}.{field}"),
                    format!(
                        "{:?} is not a colour; use #rgb, #rrggbb or #rrggbbaa",
                        value.0
                    ),
                );
            }
        }
    }
}

fn audio_spectrum_options() -> Vec<AudioSpectrumOption> {
    vec![AudioSpectrumOption::default()]
}

/// A live audio spectrum visualizer source. It selects an audio source (or
/// "program") and draws an array of spectrum layers on a transparent picture,
/// for example bars, a mirrored equalizer, a wave, or a circular ring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioSpectrumSource {
    /// Source id whose audio drives the visualizer, or "program" for the program mix.
    #[serde(default = "audio_spectrum_source")]
    pub audio_source: String,
    /// Size in pixels; the canvas size if absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Spectrum layers to draw, in order.
    #[serde(default = "audio_spectrum_options")]
    pub spectra: Vec<AudioSpectrumOption>,
}

impl Default for AudioSpectrumSource {
    fn default() -> Self {
        Self {
            audio_source: audio_spectrum_source(),
            width: None,
            height: None,
            spectra: audio_spectrum_options(),
        }
    }
}

impl Kind for AudioSpectrumSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.audio_source.trim().is_empty() {
            issues.add(
                format!("{path}.audio_source"),
                "give an audio source id, or 'program' for the program mix",
            );
        }
        check_size(path, self.width, self.height, issues);
        if self.spectra.is_empty() {
            issues.add(
                format!("{path}.spectra"),
                "give at least one spectrum layer, like { style = 'bars' }",
            );
        }
        if self.spectra.len() > 16 {
            issues.add(
                format!("{path}.spectra"),
                format!("at most 16 spectrum layers, got {}", self.spectra.len()),
            );
        }
        for (i, option) in self.spectra.iter().enumerate() {
            option.check(&format!("{path}.spectra[{i}]"), issues);
        }
    }
}

/// Face Video source: a square derived video source that displays a
/// floating face/avatar inside a circle with the live audio spectrum ring,
/// using one combined pipeline over an existing video source. It has the
/// same settings as the combined Face Video filter plus the source it
/// derives from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FloatingFaceSource {
    /// Existing video source whose frames feed this Face Video source.
    pub source: String,
    /// Enable face detection. When off, the Face Avatar picture fills the circle.
    #[serde(default = "yes")]
    pub face_detection: bool,
    /// Face detector/descriptor model: `builtin` (YuNet, default) or `desert_ant` (Desert Ant Face CLI, better Face Lookup matching).
    #[serde(default)]
    pub face_model: crate::FaceModel,
    /// Face Lookup: follow the person in the Face Avatar picture instead of the largest face, so separate Face Video sources can follow separate people.
    #[serde(default)]
    pub face_lookup: bool,
    /// Crop the picture to the detected face. When off, the full frame fills the circle.
    #[serde(default = "yes")]
    pub face_crop: bool,
    /// Show the Face Avatar picture while no face is found (or Face Lookup finds no match).
    #[serde(default = "yes")]
    pub fallback_avatar: bool,
    /// How the crop follows the face: `sitting` (default, relaxed), `standing` (responsive), or `locked` (keeps the first crop).
    #[serde(default)]
    pub mode: crate::FaceCropMode,
    /// Fraction of the square output height the detected face should fill, 0.1 to 0.9.
    #[serde(default = "floating_face_fraction")]
    pub face_fraction: f32,
    /// Minimum YuNet confidence score, 0.1 to 0.95.
    #[serde(default = "floating_face_threshold")]
    pub threshold: f32,
    /// Detections per second, 1 to 30.
    #[serde(default = "floating_face_detect_fps")]
    pub detect_fps: u32,
    /// Per-frame easing toward the target crop at 30 fps, 0.01 to 1.0.
    #[serde(default = "floating_face_smoothing")]
    pub smoothing: f32,
    /// Ignore detector movements smaller than this fraction of the frame, 0.0 to 0.2.
    #[serde(default = "floating_face_deadband")]
    pub deadband: f32,
    /// Time to hold the last face before switching to the avatar, in milliseconds, 0 to 5000.
    #[serde(default = "floating_face_hold_ms")]
    pub hold_ms: u32,
    /// Time without a detected face before switching to the Face Avatar, in milliseconds, 0 to 10000. Default 3000 gives a few seconds of grace so brief detector misses never flash the avatar.
    #[serde(default = "floating_face_fallback_hold_ms")]
    pub fallback_hold_ms: u32,
    /// Face Avatar image path (absolute, `~/...`, or relative to the setup file): shown when face detection is off or the face is missing, and used as the Face Lookup reference when enabled.
    #[serde(default)]
    pub avatar: String,
    /// Mask everything outside the circle. When off, the square picture fills the whole frame.
    #[serde(default = "yes")]
    pub circle_crop: bool,
    /// Circle radius as a fraction of half the square side, 0.05 to 0.95.
    #[serde(default = "floating_face_radius")]
    pub radius: f32,
    /// Draw a border around the circle.
    #[serde(default)]
    pub border: bool,
    /// Circle border thickness as a fraction of half the square side, 0.0 to 0.2.
    #[serde(default = "floating_face_border_width")]
    pub border_width: f32,
    /// Circle border colour.
    #[serde(default = "floating_face_border_color")]
    pub border_color: Color,
    /// Draw the radial audio spectrum ring around the circle. The bars start at the circle radius and stay inside the square bounds.
    #[serde(default = "yes")]
    pub spectrum: bool,
    /// Audio source id whose bands drive the spectrum ring, or "program" for the program mix.
    #[serde(default = "floating_face_audio_source")]
    pub audio_source: String,
    /// Number of radial bars, 8 to 128.
    #[serde(default = "floating_face_bars")]
    pub bars: u32,
    /// Length of the longest bar as a fraction of the space between the circle and the square edge, 0.0 to 1.0.
    #[serde(default = "floating_face_bar_length")]
    pub bar_length: f32,
    /// Angular width of each bar as a fraction of its slot, 0.05 to 1.0.
    #[serde(default = "floating_face_bar_width")]
    pub bar_width: f32,
    /// Rotation of the first bar in degrees clockwise.
    #[serde(default)]
    pub rotation: f32,
    /// Brightness of the inner ring glow, 0.0 to 1.0.
    #[serde(default = "floating_face_glow")]
    pub glow: f32,
    /// Colour near the inner ring.
    #[serde(default = "floating_face_low")]
    pub color_low: Color,
    /// Colour at the bar tips.
    #[serde(default = "floating_face_high")]
    pub color_high: Color,
    /// Overall opacity of the spectrum overlay, 0.0 to 1.0.
    #[serde(default = "floating_face_opacity")]
    pub opacity: f32,
}

fn floating_face_fraction() -> f32 {
    0.62
}
fn floating_face_threshold() -> f32 {
    0.6
}
fn floating_face_detect_fps() -> u32 {
    8
}
fn floating_face_smoothing() -> f32 {
    0.12
}
fn floating_face_deadband() -> f32 {
    0.03
}
fn floating_face_hold_ms() -> u32 {
    500
}
fn floating_face_fallback_hold_ms() -> u32 {
    3000
}
fn floating_face_audio_source() -> String {
    "program".into()
}
fn floating_face_radius() -> f32 {
    0.74
}
fn floating_face_border_width() -> f32 {
    0.025
}
fn floating_face_border_color() -> Color {
    Color("#ffffff".into())
}
fn floating_face_bars() -> u32 {
    48
}
fn floating_face_bar_length() -> f32 {
    0.7
}
fn floating_face_bar_width() -> f32 {
    0.58
}
fn floating_face_glow() -> f32 {
    0.5
}
fn floating_face_low() -> Color {
    Color("#6cc5ff".into())
}
fn floating_face_high() -> Color {
    Color("#b388ff".into())
}
fn floating_face_opacity() -> f32 {
    0.95
}

impl Default for FloatingFaceSource {
    fn default() -> Self {
        Self {
            source: String::new(),
            face_detection: true,
            face_model: crate::FaceModel::default(),
            face_lookup: false,
            face_crop: true,
            fallback_avatar: true,
            mode: crate::FaceCropMode::default(),
            face_fraction: floating_face_fraction(),
            threshold: floating_face_threshold(),
            detect_fps: floating_face_detect_fps(),
            smoothing: floating_face_smoothing(),
            deadband: floating_face_deadband(),
            hold_ms: floating_face_hold_ms(),
            fallback_hold_ms: floating_face_fallback_hold_ms(),
            avatar: String::new(),
            circle_crop: true,
            radius: floating_face_radius(),
            border: false,
            border_width: floating_face_border_width(),
            border_color: floating_face_border_color(),
            spectrum: true,
            audio_source: floating_face_audio_source(),
            bars: floating_face_bars(),
            bar_length: floating_face_bar_length(),
            bar_width: floating_face_bar_width(),
            rotation: 0.0,
            glow: floating_face_glow(),
            color_low: floating_face_low(),
            color_high: floating_face_high(),
            opacity: floating_face_opacity(),
        }
    }
}

impl FloatingFaceSource {
    /// The combined Face Video filter settings represented by this source.
    pub fn filter_settings(&self) -> crate::FloatingFaceFilter {
        crate::FloatingFaceFilter {
            face_detection: self.face_detection,
            face_model: self.face_model,
            face_lookup: self.face_lookup,
            face_crop: self.face_crop,
            fallback_avatar: self.fallback_avatar,
            mode: self.mode,
            face_fraction: self.face_fraction,
            threshold: self.threshold,
            detect_fps: self.detect_fps,
            smoothing: self.smoothing,
            deadband: self.deadband,
            hold_ms: self.hold_ms,
            fallback_hold_ms: self.fallback_hold_ms,
            avatar: self.avatar.clone(),
            circle_crop: self.circle_crop,
            radius: self.radius,
            border: self.border,
            border_width: self.border_width,
            border_color: self.border_color.clone(),
            spectrum: self.spectrum,
            audio_source: self.audio_source.clone(),
            bars: self.bars,
            bar_length: self.bar_length,
            bar_width: self.bar_width,
            rotation: self.rotation,
            glow: self.glow,
            color_low: self.color_low.clone(),
            color_high: self.color_high.clone(),
            opacity: self.opacity,
        }
    }

    /// The synthetic filter that renders this source from its underlying
    /// video frames.
    pub fn synthetic_filter(&self) -> crate::Filter {
        crate::Filter {
            id: Some("floating-face".into()),
            enabled: true,
            kind: crate::FilterKind::FloatingFace(self.filter_settings()),
            unknown: Default::default(),
        }
    }
}

impl Kind for FloatingFaceSource {
    const VIDEO: bool = true;

    fn check(&self, path: &str, issues: &mut Issues) {
        if self.source.trim().is_empty() {
            issues.add(
                format!("{path}.source"),
                "select an existing video source for this Face Video source",
            );
        }
        crate::filter::Check::check(&self.filter_settings(), path, issues);
    }
}

macro_rules! source_kinds {
    ($($name:literal => $variant:ident($settings:ident),)*) => {
        /// What a source records, by `kind`.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
        #[serde(tag = "kind")]
        pub enum SourceKind {
            $(#[serde(rename = $name)] $variant($settings),)*
        }

        impl SourceKind {
            /// Every kind's name, as setups write it.
            pub const NAMES: &[&str] = &[$($name),*];

            /// Where `value`, an object of the kind named `name`, is wrong
            /// in that kind's fields (see [`crate::located`]).
            pub(crate) fn locate(
                name: &str,
                value: &serde_json::Value,
            ) -> Option<crate::located::Located> {
                match name {
                    $($name => crate::located::from_value::<$settings>(value).err(),)*
                    _ => None,
                }
            }

            /// The kind's name, as setups write it.
            pub fn label(&self) -> &'static str {
                match self {
                    $(Self::$variant(_) => $name,)*
                }
            }

            pub fn has_video(&self) -> bool {
                match self {
                    $(Self::$variant(_) => <$settings as Kind>::VIDEO,)*
                }
            }

            pub fn has_audio(&self) -> bool {
                match self {
                    $(Self::$variant(settings) => settings.audio(),)*
                }
            }

            /// Whether this source can be the underlying feed of a Floating
            /// Face source (a real video source, not another derived/text/spectrum source).
            pub fn can_feed_floating_face(&self) -> bool {
                self.has_video()
                    && !matches!(
                        self,
                        Self::FloatingFace(_) | Self::Subtitles(_) | Self::AudioSpectrum(_)
                    )
            }

            /// Check the kind's settings for the source at `path`.
            pub(crate) fn check(&self, path: &str, issues: &mut Issues) {
                match self {
                    $(Self::$variant(settings) => settings.check(path, issues),)*
                }
            }

            /// The kind's own fields, as setups write them.
            pub fn fields(&self) -> &'static [String] {
                static FIELDS: std::sync::OnceLock<Vec<Vec<String>>> = std::sync::OnceLock::new();
                let table = FIELDS.get_or_init(|| vec![$(crate::fields::names::<$settings>()),*]);
                let index = Self::NAMES.iter().position(|name| *name == self.label());
                &table[index.unwrap_or_default()]
            }
        }
    };
}

impl SourceKind {
    /// Check the kind's settings for the source at `path`, grandfathering
    /// limits tightened after 0.0.11 on load (`check_new_limits == false`) or
    /// when unchanged from `prev`.
    pub(crate) fn check_with_previous(
        &self,
        path: &str,
        issues: &mut Issues,
        check_new_limits: bool,
        prev: Option<&Self>,
    ) {
        match self {
            Self::Text(settings) => {
                let prev_text = prev.and_then(|p| match p {
                    Self::Text(t) => Some(t),
                    _ => None,
                });
                settings.check_with_previous(path, issues, check_new_limits, prev_text);
            }
            Self::Camera(settings) => {
                let prev_cam = prev.and_then(|p| match p {
                    Self::Camera(c) => Some(c),
                    _ => None,
                });
                settings.check_with_previous(path, issues, check_new_limits, prev_cam);
            }
            Self::Slideshow(settings) => {
                let prev_slide = prev.and_then(|p| match p {
                    Self::Slideshow(s) => Some(s),
                    _ => None,
                });
                settings.check_with_previous(path, issues, check_new_limits, prev_slide);
            }
            _ => self.check(path, issues),
        }
    }

    /// Whether this source is explicitly turned off (`enabled = false`), so
    /// its device stays closed until turned back on.
    pub fn is_disabled(&self) -> bool {
        matches!(self, Self::Camera(camera) if !camera.enabled)
    }

    pub(crate) fn legacy_limit_warnings(&self, path: &str, out: &mut Issues) {
        if let Self::Text(settings) = self {
            settings.legacy_limit_warnings(path, out);
        }
    }
}

source_kinds! {
    "display" => Display(DisplaySource),
    "window" => Window(WindowSource),
    "application" => Application(ApplicationSource),
    "application_audio" => ApplicationAudio(ApplicationAudioSource),
    "camera" => Camera(CameraSource),
    "microphone" => Microphone(MicrophoneSource),
    "system_audio" => SystemAudio(SystemAudioSource),
    "color" => Color(ColorSource),
    "image" => Image(ImageSource),
    "slideshow" => Slideshow(SlideshowSource),
    "text" => Text(TextSource),
    "subtitles" => Subtitles(SubtitlesSource),
    "speech" => Speech(SpeechSource),
    "audio_spectrum" => AudioSpectrum(AudioSpectrumSource),
    "floating_face" => FloatingFace(FloatingFaceSource),
    "media" => Media(MediaSource),
    "browser" => Browser(BrowserSource),
    "chat" => Chat(ChatSource),
    "test_pattern" => TestPattern(TestPatternSource),
    "tone" => Tone(ToneSource),
}

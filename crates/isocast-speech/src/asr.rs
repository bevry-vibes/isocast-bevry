//! Native Whisper speech recognition.
//!
//! When whisper.cpp is available at build time, this module calls its C API
//! in-process through a small shim. Otherwise it reports the backend as
//! unavailable instead of starting another process.

use std::path::Path;

use anyhow::{Result, anyhow, bail};

/// One segment of recognized speech.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// A complete recognition result and its measured wall time.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub segments: Vec<TranscriptSegment>,
    pub elapsed_ms: f64,
    /// Language code Whisper detected or was given, when known.
    pub language: Option<String>,
}

impl Transcript {
    pub fn text(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Whether whisper.cpp was linked into this build.
pub fn whisper_available() -> bool {
    cfg!(isocast_has_whisper)
}

/// Drop whisper.cpp non-speech markers such as [BLANK_AUDIO] or (music) and
/// collapse whitespace so captions and dubs carry only spoken text.
pub fn clean_transcript(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '[' || c == '(' {
            let close = if c == '[' { ']' } else { ')' };
            let mut inside = String::new();
            let mut closed = false;
            for next in chars.by_ref() {
                if next == close {
                    closed = true;
                    break;
                }
                inside.push(next);
            }
            if !closed {
                out.push(c);
                out.push_str(&inside);
                break;
            }
            let marker = inside.trim().to_lowercase();
            let known = matches!(
                marker.as_str(),
                "music"
                    | "laughter"
                    | "applause"
                    | "silence"
                    | "inaudible"
                    | "blank_audio"
                    | "no speech"
                    | "no_speech"
            );
            if (inside
                .chars()
                .all(|ch| !ch.is_alphabetic() || ch.is_uppercase())
                && !marker.is_empty())
                || known
            {
                out.push(' ');
            } else {
                out.push(c);
                out.push_str(&inside);
                out.push(close);
            }
            continue;
        }
        out.push(c);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(isocast_has_whisper)]
mod native {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    #[repr(C)]
    struct RawSegment {
        t0_ms: i64,
        t1_ms: i64,
        text: *mut c_char,
    }

    unsafe extern "C" {
        fn isocast_whisper_open(path: *const c_char, use_gpu: c_int) -> *mut c_void;
        fn isocast_whisper_close(handle: *mut c_void);
        fn isocast_whisper_transcribe(
            handle: *mut c_void,
            samples: *const f32,
            n_samples: c_int,
            language: *const c_char,
            translate: c_int,
            threads: c_int,
            audio_ctx: c_int,
            low_latency: c_int,
            out_segments: *mut *mut RawSegment,
            out_count: *mut c_int,
            out_language: *mut c_char,
            out_language_size: c_int,
        ) -> c_int;
        fn isocast_whisper_free_segments(segments: *mut RawSegment, count: c_int);
    }

    pub struct WhisperContext {
        raw: *mut c_void,
    }

    // The context is used behind a mutex by WhisperAsr. whisper.cpp allows
    // moving a context between threads when only one thread uses it at a time.
    unsafe impl Send for WhisperContext {}

    impl WhisperContext {
        pub fn open(path: &Path, use_gpu: bool) -> Result<Self> {
            let path = CString::new(path.to_string_lossy().as_bytes())
                .map_err(|_| anyhow!("model path contains a NUL byte"))?;
            let raw = unsafe { isocast_whisper_open(path.as_ptr(), i32::from(use_gpu)) };
            if raw.is_null() {
                bail!("whisper.cpp could not load {}", path.to_string_lossy());
            }
            Ok(Self { raw })
        }

        pub fn transcribe(
            &mut self,
            pcm16k: &[f32],
            language: &str,
            translate: bool,
            threads: usize,
            audio_ctx: usize,
            low_latency: bool,
        ) -> Result<(Vec<TranscriptSegment>, Option<String>)> {
            if pcm16k.is_empty() {
                return Ok((Vec::new(), None));
            }
            let language = if language.trim().is_empty() {
                None
            } else {
                Some(CString::new(language).map_err(|_| anyhow!("language contains a NUL byte"))?)
            };
            let n_samples = c_int::try_from(pcm16k.len())
                .map_err(|_| anyhow!("utterance is too long for whisper.cpp"))?;
            let mut segments: *mut RawSegment = std::ptr::null_mut();
            let mut count: c_int = 0;
            let mut lang_buf = [0u8; 16];
            let rc = unsafe {
                isocast_whisper_transcribe(
                    self.raw,
                    pcm16k.as_ptr(),
                    n_samples,
                    language.as_ref().map_or(std::ptr::null(), |l| l.as_ptr()),
                    i32::from(translate),
                    c_int::try_from(threads.max(1)).unwrap_or(4),
                    c_int::try_from(audio_ctx).unwrap_or(0),
                    i32::from(low_latency),
                    &mut segments,
                    &mut count,
                    lang_buf.as_mut_ptr().cast(),
                    lang_buf.len() as c_int,
                )
            };
            if rc != 0 {
                bail!("whisper.cpp transcription failed with code {rc}");
            }
            let mut out = Vec::with_capacity(count.max(0) as usize);
            if !segments.is_null() && count > 0 {
                for i in 0..count as usize {
                    let raw = unsafe { &*segments.add(i) };
                    let text = if raw.text.is_null() {
                        String::new()
                    } else {
                        unsafe { CStr::from_ptr(raw.text) }
                            .to_string_lossy()
                            .into_owned()
                    };
                    out.push(TranscriptSegment {
                        start_ms: raw.t0_ms.max(0) as u64,
                        end_ms: raw.t1_ms.max(0) as u64,
                        text,
                    });
                }
            }
            if !segments.is_null() {
                unsafe { isocast_whisper_free_segments(segments, count) };
            }
            let detected = if lang_buf[0] == 0 {
                None
            } else {
                Some(
                    unsafe { CStr::from_ptr(lang_buf.as_ptr().cast()) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            Ok((out, detected))
        }
    }

    impl Drop for WhisperContext {
        fn drop(&mut self) {
            unsafe { isocast_whisper_close(self.raw) };
        }
    }
}

#[cfg(isocast_has_whisper)]
use native::WhisperContext;

#[cfg(not(isocast_has_whisper))]
struct WhisperContext;

#[cfg(not(isocast_has_whisper))]
impl WhisperContext {
    fn open(_path: &Path, _use_gpu: bool) -> Result<Self> {
        bail!("whisper.cpp is not linked into this build")
    }

    fn transcribe(
        &mut self,
        _pcm16k: &[f32],
        _language: &str,
        _translate: bool,
        _threads: usize,
        _audio_ctx: usize,
        _low_latency: bool,
    ) -> Result<(Vec<TranscriptSegment>, Option<String>)> {
        bail!("whisper.cpp is not linked into this build")
    }
}

/// A warm native Whisper model. Calls are serialized by an internal lock, so
/// one model can serve several sources without concurrent context misuse.
pub struct WhisperAsr {
    inner: parking_lot::Mutex<Option<WhisperContext>>,
    path: std::path::PathBuf,
    threads: usize,
    use_gpu: bool,
}

impl WhisperAsr {
    pub fn new(path: impl Into<std::path::PathBuf>, threads: usize, use_gpu: bool) -> Self {
        Self {
            inner: parking_lot::Mutex::new(None),
            path: path.into(),
            threads,
            use_gpu,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the model now; later calls reuse it.
    pub fn warm(&self) -> Result<()> {
        let mut guard = self.inner.lock();
        if guard.is_none() {
            if !self.path.is_file() {
                bail!("Whisper model not found: {}", self.path.display());
            }
            *guard = Some(WhisperContext::open(&self.path, self.use_gpu)?);
        }
        Ok(())
    }

    /// Recognize a 16 kHz mono f32 utterance, keeping timestamps and full
    /// audio context for offline transcription.
    pub fn transcribe(
        &self,
        pcm16k: &[f32],
        language: &str,
        translate: bool,
    ) -> Result<Transcript> {
        self.run(pcm16k, language, translate, false)
    }

    /// Recognize a live utterance with a just-large-enough encoder context
    /// and no timestamp decoding, for low-latency captions and dubbing.
    pub fn transcribe_live(
        &self,
        pcm16k: &[f32],
        language: &str,
        translate: bool,
    ) -> Result<Transcript> {
        self.run(pcm16k, language, translate, true)
    }

    fn run(
        &self,
        pcm16k: &[f32],
        language: &str,
        translate: bool,
        live: bool,
    ) -> Result<Transcript> {
        self.warm()?;
        let began = std::time::Instant::now();
        let mut guard = self.inner.lock();
        let context = guard
            .as_mut()
            .ok_or_else(|| anyhow!("Whisper is not loaded"))?;
        let audio_ctx = if live {
            live_audio_context(pcm16k.len())
        } else {
            0
        };
        let (segments, detected) =
            context.transcribe(pcm16k, language, translate, self.threads, audio_ctx, live)?;
        Ok(Transcript {
            segments,
            elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
            language: detected,
        })
    }

    pub fn available(&self) -> bool {
        whisper_available()
    }
}

/// Encoder audio-context tokens for a live clip: cover the clip's mel
/// frames, add one second of padding, round up to a 64-token boundary, and
/// keep the 256-token minimum that keeps Whisper decodes coherent.
fn live_audio_context(samples: usize) -> usize {
    let tokens = samples.div_ceil(320) + 64;
    tokens.div_ceil(64).saturating_mul(64).clamp(256, 1500)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_audio_context_grows_with_the_clip_and_stays_bounded() {
        assert_eq!(live_audio_context(16_000), 256);
        assert_eq!(live_audio_context(16_000 * 2), 256);
        assert_eq!(live_audio_context(16_000 * 4), 320);
        assert_eq!(live_audio_context(16_000 * 6), 384);
        assert_eq!(live_audio_context(16_000 * 31), 1500);
    }

    #[test]
    fn clean_transcript_drops_non_speech_markers() {
        assert_eq!(
            clean_transcript("  [BLANK_AUDIO] Hello   world. (music) [INAUDIBLE] "),
            "Hello world."
        );
        assert_eq!(clean_transcript("(not an aside) ok"), "(not an aside) ok");
    }

    #[test]
    fn missing_model_reports_a_clear_error() {
        let asr = WhisperAsr::new("/nonexistent/ggml-test.bin", 2, false);
        let error = asr.warm().unwrap_err().to_string();
        assert!(error.contains("Whisper model not found"), "{error}");
        assert_eq!(whisper_available(), cfg!(isocast_has_whisper));
    }
}

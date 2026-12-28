# Native speech upstream notes

Status: 2026-12-24. This fork adds the Speaker Stage effects and a native speech subsystem to upstream Isocast. Inherited upstream code stays MIT OR Apache-2.0; new fork code is RPL-1.5.

## Protocol surface

- `SourceKind::Speech` (`kind = "speech"`, Add Source -> Audio Subtitles & Dubbing): references an existing audio source (`source`) and owns shared ASR/translation/language/diarization settings with optional nested `subtitles` (`target_language`, `embed_stream_container`, `embed_record_container`, `embed_file`) and `dubbing` (`target_language`, TTS engine/voice, optional `speaker`) outputs. The Audio Subtitles & Dubbing source is already its own Audio Mixer track; extra separate dub tracks are no longer requested. Rune shows a disabled **Retain Background Audio** control documenting vocal separation and timestamped background mixing as a future stretch goal. Subtitles and dubbing audio filters were removed.
- `SourceKind::AudioSpectrum` (`kind = "audio_spectrum"`): selects an audio source or `"program"` and renders an array of spectrum layers (bars, mirrored, horizontal, wave, circular) on a transparent canvas from live mixer FFT bands.
- `SourceKind::FloatingFace` (`kind = "floating_face"`, UI name **Face Video**): selects an existing non-derived video source and renders a square derived view through the synthetic `floating_face` filter, sharing the underlying capture slot. It has a 3 s default avatar fallback grace and fits the face crop to the circle top/bottom.
- Speech sources default to in-process Whisper/OPUS/ArboTTS/ECAPA; `asr_engine = "desert_ant"` optionally runs Desert Ant Voz through the installed `desertant` CLI. Face Video can optionally use Desert Ant Face (`face_model = "desert_ant"`) for Face Lookup. Neither weights set is bundled.
- `SourceKind::Subtitles`: a styled live textbox referencing a speech source id and language (data keys `caption.<speech-source>.s<N>.<language>`); placement stays on scene items. Items default to full viewport width with a free aspect ratio (`fit = "stretch"`), each item renders its text at the item's own box dimensions, and legacy fit-none items migrate to stretch boxes.
- `SubtitleCue` / `SubtitleCueState` and `EngineInfo.speech` (`SpeechStatus`) report timed cues, model readiness, pipelines and warnings.
- Offline speech methods: `speech_transcribe`, `speech_translate`, `speech_speak`, `speech_diarize`; paths are checked against folder roots for network callers.

## Engine boundaries

- `crates/isocast-speech` loads whisper.cpp/ggml and ONNX Runtime with dlopen at runtime (no Homebrew dylib linked into the app binary) and is a provider crate with no socket service: model registry and SHA-256 cache, whisper.cpp FFI shim, ONNX Runtime dynamic shim, OPUS-MT Unigram decode, ArboTTS Rust G2P/synthesis, ECAPA ONNX embeddings with online cosine clustering, energy VAD, resampling and offline file helpers.
- `crates/isocast-engine/src/speech.rs` groups workers by underlying audio source, taps source audio before the mix, reads PCM on its own thread and queues VAD partial/final jobs for model/translation processing, publishes timed cues anchored to live engine time under the speech source id to `CueStore`, derives `caption.<speech-source>.<language>` data keys, and schedules dub PCM into `dub.rs` buses/tracks. Speech sources open as normal audio feeds backed by the dub bus.
- `crates/isocast-engine/src/filter.rs` provides the offered fork video effects `background_processing` (Background Removal/Background Blur; legacy `background_removal`/`matte` aliases) and `face_crop`, plus the hidden compatibility kinds `face_avatar`, `circle_spectrum`, standalone `floating_face` (used internally by Face Video sources) and legacy `spectrum`. `audio_spectrum.rs` renders Audio Spectrum source layers on the CPU from mixer FFT bands; `desertant.rs` optionally invokes the installed Desert Ant CLI for Face and Voz.
- `crates/isocast-engine/src/subtitles.rs` writes SRT sidecars and calls `isocast-mux::timed_text` to embed tx3g tracks after files finish.
- `crates/isocast-engine/src/matte.rs` runs MODNet and PP-HumanSeg in-process through tract; no Python helper remains.
- Speech dubbing audio is delivered through the Audio Subtitles & Dubbing source in the Audio Mixer; `crates/isocast-engine/src/record/` and `stream/` no longer emit extra dub tracks for setups (legacy internal multi-track support remains for compatibility), and the source-before-mix tap prevents caption/dubbing feedback. The dock publishes `speech.dock.original`, `speech.dock.translated`, `speech.dock.stats`, `speech.dock.dubbing` and `speech.dock.dub` (timestamped dub transcript with delay/voice/engine).

## Optional extensions

Provider types are plain Rust traits/structs in `isocast-speech`, so an upstream plugin or backend tier can wrap ASR, MT, TTS, speaker embeddings or matte models without changing protocol filters. Defaults remain open-weight and offline; optional macOS `say` is an adapter only. Apple Foundation Models translation and Siri voices are not implemented in this pass and emit clear warnings/fallbacks.

## Known limits to document in an upstream PR

- Container subtitle embedding covers finished MOV/MP4/M4V files by rewriting them with tx3g tracks; RTMP/FLV has no universal timed-text track, so live caption data keys and rendered subtitle sources are the fallback.
- Live shared-microphone speaker routing uses ECAPA online clustering in the engine speech worker for per-speaker caption keys, per-speaker dub audio and active-speaker focus (`speaker.<source>.active`/`speaker.active` data keys with `color_correction.focus_speaker`/`focus_source`).
- M1 native component and live recording measurements and stream track checks are recorded in `docs/options-and-hardware.md` and the plan companion; long-duration runs remain unmeasured.
- CI stays disabled on the fork while billing is unresolved.

## Upstream 0.0.17 sync (2026-12-29)

Merged upstream `7b0ca43` (Isocast 0.0.17) into the fork. Inherited code remains MIT OR Apache-2.0; conflict resolutions keep the fork features on the new upstream surfaces:

- Upstream retired `crates/isocast-app` and moved icons to `assets/Isocast.icon`; the fork accepts the retirement (Rune remains the only desktop app) and keeps `isocast-speech` for offline CLI speech commands after adopting the CLI's `isocast-engine` decoupling.
- Upstream removed `parking_lot` from `isocast-engine` and `isocast-platform-macos`; fork modules (`dub`, `matte`, `spectrum`, `speech`, `vision`) now use `record::Lock` and `std::sync` with poison recovery.
- Upstream's size-focused `[profile.dist]` is adopted, with fork hot paths (`isocast-speech`, `tract-*` inference for YuNet and PP-HumanSeg) pinned to opt-level 3 alongside upstream's media, GPU, and codec pins.
- Upstream stream `VodAudio` states, AAC encoder restart, pooled frame caching, mixer nudge and cover-gated pending blocks, and poison-recovering critical sections are adopted while retaining fork dub tracks, spectrum stores, and speech buses. Shader frame/feedback state is keyed by filter key; fork face and matte tracker cleanup is wired into upstream `forget_source`, `drop_chain`, and `retain_sources`; source filter assets pre-decode with fork avatar images included.
- Fork `audio_stream` follows upstream daemon guards (label checks, shutdown, per-request caller scope, and Cover gating), and the exhaustive `Method` lists in protocol, Rune, and CLI MCP are updated for the fork methods.
- `scripts/release.sh` follows upstream's `--build-only`/`--sign-only` flow and `assets/Isocast.icon`, retaining the fork's Cargo target-dir lookup; `scripts/ci_gate.py` classifies `isocast-speech` as shared.

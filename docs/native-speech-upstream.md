# Native speech upstream notes

Status: 2026-12-24. This fork adds the Speaker Stage effects and a native speech subsystem to upstream Isocast. Inherited upstream code stays MIT OR Apache-2.0; new fork code is RPL-1.5.

## Protocol surface

- `AudioFilterKind::Subtitles`: ASR/translation/language settings plus `embed_container`, `embed_file`, and diarization (`diarize`, `speaker_count`, `diarizer_threshold`).
- `AudioFilterKind::Dubbing`: shared ASR/translation settings, TTS engine/voice, `separate_track`, `replace_original`, diarization, and optional `speaker` slot routing.
- `SourceKind::Subtitles`: a styled live textbox referencing an audio source, subtitles filter id/key, language, and optional `speaker` slot (data keys `caption.<source>.s<N>.<language>`); placement stays on scene items.
- `SubtitleCue` / `SubtitleCueState` and `EngineInfo.speech` (`SpeechStatus`) report timed cues, model readiness, pipelines and warnings.
- Offline speech methods: `speech_transcribe`, `speech_translate`, `speech_speak`, `speech_diarize`; paths are checked against folder roots for network callers.

## Engine boundaries

- `crates/isocast-speech` loads whisper.cpp/ggml and ONNX Runtime with dlopen at runtime (no Homebrew dylib linked into the app binary) and is a provider crate with no socket service: model registry and SHA-256 cache, whisper.cpp FFI shim, ONNX Runtime dynamic shim, OPUS-MT Unigram decode, ArboTTS Rust G2P/synthesis, ECAPA ONNX embeddings with online cosine clustering, energy VAD, resampling and offline file helpers.
- `crates/isocast-engine/src/speech.rs` taps source audio before the mix, runs bounded worker queues per source, publishes timed cues to `CueStore`, derives `caption.<source>.<language>` data keys, and schedules dub PCM into `dub.rs` buses/tracks.
- `crates/isocast-engine/src/subtitles.rs` writes SRT sidecars and calls `isocast-mux::timed_text` to embed tx3g tracks after files finish.
- `crates/isocast-engine/src/matte.rs` runs MODNet and PP-HumanSeg in-process through tract; no Python helper remains.
- `crates/isocast-engine/src/record/` records separate dub audio tracks for dubbing filters; `stream/encoder.rs` and `stream/flv.rs` carry them as Enhanced RTMP AAC tracks with language/voice metadata (track 1 reserved for Twitch VOD), and the source-before-mix tap prevents caption/dubbing feedback.

## Optional extensions

Provider types are plain Rust traits/structs in `isocast-speech`, so an upstream plugin or backend tier can wrap ASR, MT, TTS, speaker embeddings or matte models without changing protocol filters. Defaults remain open-weight and offline; optional macOS `say` is an adapter only. Apple Foundation Models translation and Siri voices are not implemented in this pass and emit clear warnings/fallbacks.

## Known limits to document in an upstream PR

- Container subtitle embedding covers finished MOV/MP4/M4V files by rewriting them with tx3g tracks; RTMP/FLV has no universal timed-text track, so live caption data keys and rendered subtitle sources are the fallback.
- Live shared-microphone speaker routing uses ECAPA online clustering in the engine speech worker for per-speaker caption keys, per-speaker dub tracks and active-speaker focus (`speaker.<source>.active`/`speaker.active` data keys with `color_correction.focus_speaker`/`focus_source`).
- M1 native component and live recording measurements and stream track checks are recorded in `docs/options-and-hardware.md` and the plan companion; long-duration runs remain unmeasured.
- CI stays disabled on the fork while billing is unresolved.

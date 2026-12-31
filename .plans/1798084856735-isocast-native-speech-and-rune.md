* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798084856735-isocast-native-speech-and-rune.companion.md](1798084856735-isocast-native-speech-and-rune.companion.md)

# Native speech, Rune-only app, and subtitle/dubbing refinements plan

## Objective

Replace the Python sidecar and legacy Slint desktop with one native Isocast stack:

- A Rune-only desktop app (`crates/isocast-rune`) with fork features migrated and the Slint app removed.
- Speech recognition, translation, dubbing/TTS, diarization, and matte inference inside `isocast-engine` / `isocast-daemon` through a native Rust speech subsystem, with no Python runtime, sidecar CLI, HTTP toggle panel, or file patching.
- Corrected subtitle and dubbing semantics:
  - `subtitles` audio filter = caption pipeline (ASR/translation + container/sidecar embedding options).
  - `dubbing` audio filter = speech synthesis pipeline producing native dub audio track(s).
  - `subtitles` source kind = styled, positional subtitle textbox that references a pipeline and language.
  - Native dub audio tracks in streams and recording containers, with optional replacement of original dialogue.
- Clean upstreamable boundaries so optional speech backends can later fit upstream's plugin system instead of living in a fork-only sidecar.

## Decisions

- **Rune only.** Do not restore or extend Slint. Migrate fork-only UI behavior into `isocast-rune`, then delete the Slint crates/vendor/profiles/scripts.
- **No sidecar product path.** Remove `isocast-sidecar`, `sidecar/` Python helpers, `uv`/`.venv`, `whisper-server` child processes, the HTTP stage panel, JSON toggle configs, and file-patching the `dub` media source. Also remove the embedded Python MODNet helper from engine matte processing.
- **Subtitles filter is the pipeline.** An audio source's `subtitles` filter runs the engine-side speech pipeline and emits timed cues plus live `caption.<source>.<lang>` keys. Its settings include:
  - ASR engine, source language, translator backend, target language (including `None / Do not translate`).
  - `embed_container`: embed subtitle cues in the recording container and stream where the protocol/container supports it.
  - `embed_file`: write a subtitle sidecar file (for example `.srt`) alongside each recording file.
- **Dubbing filter is a sibling pipeline.** An audio source's `dubbing` filter runs ASR -> translation -> TTS and outputs PCM directly into a native dub audio bus/track:
  - Shares cached ASR/translation results with a `subtitles` filter on the same source and language when both are enabled.
  - Has output options for **separate dub audio track** and **replace original dialogue**.
  - The filter's `enabled` state is the toggle; no external `dubbing` or `dub_replaces_original` panel toggles remain.
  - The generated dub track is visible in the Mixer as a normal audio track with mute/gain/monitor/status and metadata (language/voice).
- **Subtitles source is a textbox, not a filter attachment.** `Add Source -> Subtitles` creates a scene source that references an existing subtitle pipeline and language:
  - Renders live caption text in the style of `TextSource` (font, size, weight, italic, color, outline, shadow, background, alignment, wrap width, padding, line height).
  - Uses normal scene item placement and Edit Transform (position, size, scale, rotation, crop) without stretching or bending people/pictures.
  - **Properties** selects which audio filter/pipeline and which language it displays; styling fields belong to the subtitle source; placement/transform belongs to its scene item(s).
  - Multiple subtitle sources may reference the same pipeline/language with different styles/positions.
  - Adding a subtitles filter does **not** auto-create a scene item or attach a filter to a chosen source; remove the incorrect `631fcc6` auto-attach/auto-scene-item/auto-overlay behavior.
- **Dubbing is a real output track.** Program recordings and streams carry separate audio track(s) for dubbing alongside the main program track, with track metadata in containers and Enhanced RTMP where supported. No ISO `source_audio` routing workaround is required.
- **Native model runtimes only in the product.**
  - Default open-weight models: Whisper ASR (embedded `whisper.cpp` or ONNX Whisper), OPUS-MT translation (ONNX + tokenizer), ArboTTS Nina/Omar (ONNX + ported MIT frontend), ECAPA speaker embeddings (ONNX + Rust clustering), MODNet (ONNX Runtime).
  - Apple Foundation Models / macOS voices remain optional native platform adapters only, never required defaults.
  - Keep model downloads/cache out of the repository and app bundle; use a Rust model registry with licence, SHA-256, size, URL, and progress reporting.
  - Trelis Python/torch experiments stay out of the shipped app path unless ported to a native runtime later.
- **Fork conventions remain:** inherited upstream code MIT OR Apache-2.0; new fork work RPL-1.5; open-source code/open-weight models only; no terminal TCC grants; stable signing identity and bundle ids survive rebuilds; measurements only on target M1 Mac mini (16 GB); CI on the fork stays disabled while billing is unresolved.
- **Upstream review path:** keep provider boundaries small and schema-driven; favor upstreamable protocol/engine/Rune changes and document any plugin-shaped extension point for upstream review.

## Workstreams and phases

### Phase 0 — Preflight, branch reconciliation, and format research

- [x] Locate and pull the framework/Fedora push the owner mentioned. Resolved 2026-12-24: Fedora session pushed main 9e3c976..ea99f57 and ea99f57 is already an ancestor of this branch; no Fedora work is missing.
- [x] Merge current `upstream/main` into the fork after the missing push is resolved: merged upstream 7ba99bb (Keep every frame on a busy Mac with the window open) in merge commit b7003fe; workspace checks and tests pass.
- [x] Record baseline behavior/tests for current sidecar, Rune app, and existing sample setups in the companion/verification log (sidecar-era baselines annotated historical in samples/expected and democratic-analysis/isocast/model-trials.md).
- [x] Decide and document exact subtitle output formats: MOV/MP4/M4V get language-tagged tx3g timed-text tracks (one per language); sidecars are `.srt` for one language and `.<lang>.srt` for several, in the recording folder with take/pause mapping; RTMP/FLV fallback is live caption keys and rendered subtitle sources, documented as a limitation.
  - MOV/MP4 embedded timed-text track (for example tx3g/WebVTT/codec choice and language tags).
  - Sidecar naming/location/format (`.srt` default; multi-language suffix rules; take/split/pause timeline mapping).
  - RTMP/FLV stream behavior: confirm what Enhanced RTMP/FLV/streaming destinations support for timed text; define fallback (for example timed metadata/cue events) rather than claiming unsupported container tracks.
- [x] Mark the wrong `631fcc6` Subtitles Add Source flow as superseded: removed auto-attach/auto-scene-item/auto-overlay; Rune Add Source -> Subtitles now creates a styled subtitle textbox referencing a pipeline and language.

### Phase 1 — Protocol and engine models for Subtitles and Dubbing

- [x] Extend `AudioFilterKind::Subtitles` with container-embedding and sidecar-file options (`embed_container`, `embed_file` or clearer schema names), update schema/docs/tests; defaults are safe/off unless decided otherwise.
- [x] Add `AudioFilterKind::Dubbing` with settings for target language, TTS engine/voice, output mode (separate track and/or replace original), optional shared ASR/MT configuration, and validation.
- [x] Add a `SourceKind::Subtitles` source settings model:
  - References the subtitle pipeline (audio source id + filter id/key) and language (source/translated).
  - Carries or shares `TextSource` styling fields needed for caption text.
  - Validates filter reference/language availability and reports clear issues if the pipeline is missing/disabled.
- [x] Introduce timed subtitle cues in the engine speech data model: source/pipeline id, language, start/end time, text, final/partial state. Derive live `caption.<source>.<lang>` keys from the active cue and keep overlays backward-compatible for existing manually data-bound text items.
- [x] Remove automatic caption overlay generation in `record/scenes.rs` and auto-attach/auto-scene-item behavior from the UI path; keep explicit subtitle sources and existing explicit content items as the placement mechanisms.
- [x] Render `SourceKind::Subtitles` as a native video source using the existing text renderer and live data/cue store, updating when active caption text changes; no audio/capture side effects.

### Phase 2 — Subtitle embedding outputs

- [x] Add timed-text track writing to the recording pipeline for MOV/MP4 across platforms (`isocast-mux::timed_text` rewrites finished files with tx3g tracks, language metadata and pause/split/cut timeline mapping).
- [x] Add sidecar subtitle file writing alongside recordings (per take and configured language(s)), with crash-safe/recording-folder conventions and manifest/report integration.
- [x] Add stream subtitle output where supported: no supported stream protocol has a standard timed-text track, so live `caption.<source>.<lang>` data keys and rendered subtitle sources are the documented fallback; RTMP/FLV limitation recorded in DESIGN.
- [x] Wire `Subtitles` filter flags and timed cues through live engine taps, recordings, streams and replay/ISO interactions; tests cover multi-language sidecar naming, target none, pause mapping and container embedding.

### Phase 3 — Dubbing filter and native dub tracks

- [x] Implement native dub audio buses/tracks in the engine: direct PCM scheduling per source/pipeline, pacing, gain/mute/monitor, filters, and status, with no temporary WAV/file-patching source.
- [x] Expose generated dub tracks in Mixer state/UI and recording plans; define grouping for multi-speaker setups (for example one track per dubbing filter/target language, with clear metadata).
- [x] Support **replace original dialogue** as a dubbing filter output mode without deleting the separate dub track requirement; keep source-before-mix caption/dubbing taps free of feedback.
- [x] Extend program recording mux/writer and stream encoder for multiple audio tracks, including dub track metadata and interaction with existing Twitch VOD track numbering/negotiation. Program recordings carry the native separate dub audio tracks (verified live: program track + `dub:shared-mic:dub-a` + `dub-b` in a 15 s recording, 0 drops/audio dropouts). Enhanced RTMP streams carry separate dub tracks with `audioTrackIdInfoMap` metadata (ISO 639-2 `language`, `name` and `voice`), live program track 0, Twitch VOD track 1 reserved and dub IDs starting at 2 on Twitch (1 elsewhere); reconnect repeats headers/layout and explicit server refusal skips extra tracks with a diagnostic warning. Verified live on M1 with a mock Enhanced RTMP receiver: 15 s custom stream sent tracks 0/1/2 (693 frames each, non-silent dub frames differing from live and each other, 0 audio dropouts, target 384 kb/s); 15 s Twitch stream with `leave_out_of_vod` sent tracks 0, VOD 1, dub 2 and 3 (692 frames each, 0 audio dropouts, target 512 kb/s).
- [x] Remove sample dependence on `dub` media sources, JSON `dubbing`/`dub_replaces_original` toggles, and ISO `source_audio` dub routing; update examples to dubbing filters.

### Phase 4 — Native speech subsystem (drop Python)

- [x] Add an `isocast-speech` crate (or equivalent engine module) with provider traits/scheduler for ASR, translation, TTS, speaker embeddings, and matte/model sessions; no network/socket service boundary and no Python runtime.
- [x] Implement engine-side audio tap feeding bounded worker queues directly from pre-mix source buffers; port VAD, partial-interval utterance updates, stale-result sequencing, and per-source/language scheduling.
- [x] Add model registry/download/cache manager in Rust with licence metadata, checksums, progress/status, and platform cache paths; remove `uv`/`pip`/Hugging Face Python tooling.
- [x] Implement native ASR backend (embedded `whisper.cpp` via C shim): implemented and measured on M1. Runtime dlopen shim keeps Homebrew dylibs out of the app bundle. Release benchmark: model load 558 ms, first 696 ms, warm 510 ms per 2 s clip (GPU + 6 threads) versus CPU 4-thread 2.5 s; historical sidecar baseline 414–601 ms/final; long-duration live latency remains unmeasured.
- [x] Implement native translation backend (OPUS-MT ONNX + Rust tokenizer/decoder); honor `None / Do not translate` without loading/warming translator. Add optional native macOS Foundation Models adapter behind the same trait if retained.
- [x] Implement native ArboTTS backend: port MIT frontend/phoneme logic, run Apache-2.0 ONNX weights, resample in Rust, emit PCM straight into dub buses; add optional native macOS voice adapter if practical. Check input text/phonemizer licences and avoid GPL contamination.
- [x] Implement native diarization: ECAPA ONNX embeddings + `OnlineDiarizer` run offline (`isocast speech diarize`/`speech_diarize`) and live in the engine speech worker. Shared-mic `subtitles`/`dubbing` filters set `diarize`, `speaker_count`, `diarizer_threshold`; live captions publish `caption.<source>.s<N>.<lang>` plus mixed keys, and `dubbing` filters with `speaker = N` synthesize that speaker into its own dub track. Verified live on `shared-mic.toml` (speaker 1 and speaker 2 keys appeared). SpeechBrain/Trelis Python dependencies are removed. Automatic active-speaker focus is native: diarized final utterances publish `speaker.<source>.active` and `speaker.active` data keys until the cue hold expires (live release daemon observed 1 -> 0 -> 1 -> 2 -> 0 -> 1), and `color_correction` filters with `focus_speaker`/`focus_source` dim inactive slots only (enabled in `shared-mic.toml` for both speakers and rings; Rune shows the fields; release `frame program` luma check 75.15 at slots 0/1 vs 48.79 at slot 2, restored 75.15).
- [x] Replace Python MODNet ONNX helper with in-process native inference: bundled MODNet runs through tract in `matte.rs` (unit test passes). M1 live measurement: 9 s full-scene release recording 270 frames, 0 dropped frames, 0 audio dropouts, daemon CPU avg ~85% / peak 120% of one core, RSS max ~272 MiB; longer runs unmeasured.
- [x] Expose native speech pipeline statuses/warnings through engine status and Rune UI; remove `isocast-sidecar` CLI, HTTP stage panel, toggle JSON configs, `isocast listen` child workflow, and sidecar work/log directories.
- [x] Move offline operations (`transcribe`, `translate`, `speak`, `diarize`) into `isocast speech` CLI and `speech_transcribe`/`speech_translate`/`speech_speak`/`speech_diarize` engine/MCP methods using the same `isocast-speech` crate; verified against an isolated daemon.

### Phase 5 — Rune-only UI migration and Slint removal

- [x] Port corrected Subtitles source flow into Rune:
  - Add Source list includes **Subtitles**.
  - Creating a Subtitle source opens/uses a textbox-like source with default style and scene placement; Properties selects existing subtitle pipeline/filter and language.
  - Edit Transform/style controls expose text styling and normal placement/transform/crop.
  - Existing subtitle pipelines are listed; no auto-attachment to an audio source and no auto-scene-item creation on filter add.
- [x] Port Dubbing audio filter UI/fields and generated dub track mixer representation into Rune; ensure audio filters list and validation work for both Subtitles and Dubbing.
- [x] Add Subtitles filter embedding checkboxes and align labels/options in Rune; preserve conditional disable of Translator backend when target language is `None / Do not translate`.
- [x] Port remaining fork-only UI/controls to Rune: `follow_scene` in Advanced Audio Properties, any fork filter option labels/conditional fields, Speaker Stage toggles replaced by native filter/mixer/scene controls or presets, and model engine selection/status.
- [x] Add Rune snapshot/interaction tests for Subtitles source, Dubbing filter, embedding options, target None, follow scene, and sample stage setups (6 `speech_tests` pass).
- [x] Switch release/build scripts (including `scripts/bevry-app.sh`, `scripts/release.sh`, notices) to Rune app target; preserve fork bundle ids, support folder, stable signing identity, and TCC permissions.
- [x] Delete legacy Slint artifacts: `crates/isocast-ui`, `crates/isocast-ui-interface`, `vendor/i-slint-renderer-skia`, Slint workspace/profile entries, scripts/docs/DESIGN references, and fork Slint tests.
- [x] Verify Rune app builds/installs/relaunches, permissions/TCC survive rebuild (use CLI checks, never grant terminal permissions), and UI feature parity is reached before deleting the last Slint fallback. Built and installed via `scripts/bevry-app.sh` (build 1798100416, signed with `Bevry Self-Signing`); `codesign --verify --deep --strict` passes, no Slint symbols (contains `isocast_rune::`), bundled CLI works, isolated relaunch ran, and read-only `permissions --json` from the installed bundle reported screen_recording/camera/microphone/system_audio all granted. Full ad-hoc app/DMG built; Developer ID notarization not run.

### Phase 6 — Samples, docs, upstream readiness

- [x] Rewrite `examples/speaker-stage/*` and setup templates to use `subtitles` and `dubbing` audio filters, `subtitles` overlay sources, native dub tracks, and embed options; remove sidecar toggle/dub-source conventions.
- [x] Update `DESIGN.md`, `README.md`, `docs/setup-reference.md`, `docs/cli.md`, `docs/openrpc.json`, `docs/mcp-tools.md`, sidecar docs/removal notes, notices/licences, and generated references.
- [x] Record model licences/attribution and native library notices (Whisper/whisper.cpp, ONNX Runtime/`ort`, OPUS-MT, ArboTTS, ECAPA, MODNet, espeak alternatives) in `THIRD_PARTY_NOTICES`.
- [x] Prepare an upstream-friendly summary/patch series: see docs/native-speech-upstream.md and this branch's commits (protocol filters/sources, engine speech/cue/dub/mux hooks, Rune UI, pod/daemon/MCP speech methods), noting the plain-Rust provider boundary for upstream plugin integration.

## Verification and acceptance criteria

- [x] `cargo fmt --all --check`, targeted clippy, protocol/engine/Rune/CLI tests, sidecar removal checks, and generated-doc checks pass locally (CI remains disabled on the fork). Verified after the final edits: format, protocol 193, engine 343 (3 ignored), mux 7, speech 15 lib + 4 integration, Rune 135, clippy for protocol/mux/speech (all targets) and engine/cli/daemon/rune (libs/bins), generated-doc/notices checks, live release stream/focus measurements; app notarization was not run.
- [x] Subtitles filter behavior:
  - Adding a enabled `subtitles` filter creates a pipeline and timed cues without adding sources/scene items or auto-overlay duplicates.
  - `None / Do not translate` disables and does not load the translator backend; source-language captions still work.
  - `embed_container` produces a readable subtitle track in MOV/MP4 recordings and defined stream output; `embed_file` writes valid sidecar subtitle file(s) aligned with recordings, splits, pauses, and cuts.
- [x] Subtitles source behavior:
  - Add Source -> Subtitles creates a styled caption textbox; Properties selects pipeline/filter + language; text updates live; transform/style controls work (font/outline/background/alignment/placement/crop) and never stretch source media.
  - Multiple subtitle sources for different languages/styles can coexist.
- [x] Dubbing filter behavior: native synthesis into dub buses, program recordings with separate dub tracks (verified live: `dub:shared-mic:dub-a` and `dub-b`, 0 drops/audio dropouts), Enhanced RTMP streams with separate dub tracks and language/voice metadata (verified live on M1 for custom and Twitch destinations), replace-original muting and shared ASR/translation are implemented and tested; source-before-mix taps keep caption/dubbing feedback out.
  - Enabling a `dubbing` filter synthesizes speech into a generated dub audio track with no file patching or sidecar process.
  - Program recordings and streams contain the dub track alongside original/main track with usable language metadata; replacing original dialogue works as an explicit option.
  - Shared ASR/translation with a `subtitles` filter avoids duplicate model work; source-before-mix tap has no caption/dubbing feedback.
- [x] Sidecar elimination: source verification shows no Python `sidecar/`, `uv`, `isocast-sidecar`, HTTP panel, `whisper-server` child, JSON toggle configs or `dub` file-patching source; the rebuilt installed `Isocast (Bevry).app` (build 1798100416) contains no sidecar/Python/uv files and uses the in-process native speech engine. Optional Apple adapters remain optional; Siri/Foundation are not shipped as defaults.
  - Installed app contains no Python venv/uv sidecar, no `isocast-sidecar` execution, no HTTP stage panel, no `whisper-server` external process, and no `dub` media file source requirement.
  - Native speech/matte models run in-process with download/cache/licence checks; optional Apple adapters remain optional.
- [x] Rune-only app: Slint crates/vendor/dependencies/scripts are gone and `isocast-rune` is the only desktop target; installed `Isocast (Bevry).app` is now the Rune build (build 1798100416), codesign-valid, relaunches, and retains all four TCC permissions without granting terminal permissions.
  - Only `isocast-rune` desktop app is built/installed; Slint crates/vendor/dependencies are gone.
  - `Isocast (Bevry).app` retains bundle ids/support folder/signing identity; permissions verified with CLI after rebuild.
- [x] Performance/quality on M1 Mac mini (16 GB): measured 2026-12-24. Warm components: Whisper GPU 510 ms/2 s clip (load 558 ms), OPUS-MT 251 ms/sentence (load 514 ms), ArboTTS 60–68 ms/2.4 s clip (load 398 ms), ECAPA 63–66 ms/utterance (load 284 ms), resample 0.4 ms; peak RSS 1.04 GiB with all models loaded. Live release runs: first shared-mic caption 4.2 s from cold engine start, s1/s2 + mixed keys verified; 15 s shared-mic recording 450 frames 0 drops 0 audio dropouts, program + dub-a + dub-b tracks, daemon CPU avg ~39% / peak 111% one core, RSS max ~1.15 GiB; 9 s full-scene MODNet recording 270 frames 0 drops 0 audio dropouts, CPU avg ~85% / peak 120%, RSS max ~272 MiB. Compared with sidecar baselines in docs/options-and-hardware.md. Long-duration (>15 s) runs remain unmeasured.

## Risks and open questions

- **Framework/Fedora push missing:** must be located before merging to avoid overwriting that work.
- **Subtitle format support:** MOV/MP4 timed text differs across macOS/Windows/Linux muxers; RTMP/FLV streaming has no standard universal subtitle track, so define a concrete fallback and test with actual recordings/streams.
- **Sidecar file semantics:** naming, language suffixes, multiple filters/sources, split takes, pauses/cuts, and recording failure handling need clear rules.
- **Dubbing track topology:** one track per source/filter/target language vs combined language bus for multi-speaker; track numbering with Twitch VOD archive track; metadata shape.
- **Native ML runtime cost/packaging:** `ort`/whisper.cpp binaries and dylibs, model sizes, M1 latency/RSS, licence compatibility (especially phonemizer/espeak-ng), and app signing/notarization.
- **Rune parity:** ensure every fork-only UI behavior is ported before Slint deletion; avoid leaving broken sample setups or stale docs.
- **Upstream divergence:** keep protocol/engine hooks general and documented so upstream review/plugin work remains viable; avoid adding more fork-only sidecar coupling.

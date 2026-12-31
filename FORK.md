# Isocast Bevry

**A speaker-focused, local-AI fork of [Isocast](https://github.com/anomalyco/isocast) — real-time face framing, background processing, audio-reactive visuals, and native captions, translation, and dubbing without OBS or a Python sidecar.**

Isocast Bevry extends the Isocast studio engine with the features a solo presenter or multi-speaker stage actually needs. Everything runs locally in the Rust engine on open-weight defaults, and the same scenes can be recorded, streamed, or driven by the CLI and MCP.

> This document covers the fork's additions. For inherited Isocast features and upstream reference material, see [`README.md`](README.md), [`docs/`](docs/) and the upstream project. For the technical change map, see [`docs/fork-differences.md`](docs/fork-differences.md).

## Highlights

### Face Video — a complete presenter tile in one source

Add **Face Video** (`floating_face`) to turn any existing video source into a square, ready-to-place speaker tile:

- tracked face crop with whole-head centering across front and profile views;
- optional **Face Lookup** using the avatar image as a faceprint, so different Face Video sources can follow different people;
- **Face Avatar** fallback with a configurable grace period (3 seconds by default), so brief detector misses do not flash the avatar;
- optional circle crop and border;
- **Radial Audio Spectrum** that follows the selected audio source or the program mix.

Face Video shares its underlying capture slot, so it never opens a second camera. Built-in detection uses bundled YuNet (MIT); **Face Crop** remains available as a standalone filter with Eyes, Neck, Shoulders, Bust, Hips, Knees, Toes, and Custom zoom presets.

### Background Processing that keeps up with live motion

**Background Processing** offers two modes:

- **Background Removal** with MODNet (Apache-2.0, default) or PP-HumanSeg (Apache-2.0);
- **Background Blur** with a tunable radius (default `0.005`).

The default MODNet path runs natively through tract, pairs each mask with its source frame so fast head turns do not ghost, and works with Face Crop in full-frame scenes. No Python helper, Apple Vision, or cloud service is required.

### Audio Spectrum and active-speaker focus

- **Audio Spectrum** (`audio_spectrum`) is a transparent source with layers of bars, mirrored bars, horizontal bars, waves, or circular spectrum. Drive it from any audio source or the program mix.
- **Active-speaker focus** dims inactive diarized speakers with `color_correction` filters using live `speaker.<source>.active` data keys.

### Native captions, translation, dubbing, and diarization

The fork removes the Python sidecar and HTTP control panel entirely. Speech runs in-process through the new `isocast-speech` crate:

- **Whisper** ASR through whisper.cpp (live partials and finalized cues);
- **OPUS-MT** translation between English and Indonesian;
- **ArboTTS** Nina and Omar voices for natural Indonesian and English dubbing;
- **ECAPA-TDNN** embeddings with online cosine clustering for shared-microphone diarization;
- a model registry with SHA-256 verification and an out-of-repository cache.

Add **Audio Subtitles & Dubbing** (`kind = "speech"`) to any audio source. One pipeline can publish subtitles, translate them, synthesize a dub into its own Audio Mixer track, and drive active-speaker effects. Add **Subtitles** (`kind = "subtitles"`) for a styled, auto-fitting on-screen caption textbox bound to that pipeline and language.

Captions can be embedded as timed-text tracks in MOV/MP4/M4V recordings or written as `.srt` sidecars. Live streams and recordings default to clean program media (no live-late burned captions or mixed dub); `isocast project render-vod` produces aligned offline VOD exports with SRT/timed-text tracks and an alternate dub WAV, and workspaces can opt into aligned live captions/dub with `[stream] delay_ms` pre-composition delay. The **Subtitles & Dubbing** dock shows streaming original-language captions, translated captions, and dub transcripts with per-line timing and delay indicators.

On the target M1 Mac mini (16 GB), live captions and Indonesian dubbing measured **under 3 seconds** with warm models; see [`docs/options-and-hardware.md`](docs/options-and-hardware.md) for the full measurement setup, limits, and unmeasured items.

### Built for the Rune desktop app

The fork keeps one desktop target: `isocast-rune`. Schema-built forms, the Subtitles & Dubbing dock, mixer source removal, Follow Scene controls, live property previews, and grouped Face Video properties are native to Rune. There is no Slint UI and no sidecar service to supervise.

For local macOS builds, `scripts/bevry-app.sh` produces a separate **Isocast (Bevry).app** with its own bundle ids, support folder, and optional stable signing identity, so it can coexist with upstream Isocast and keep macOS permissions across rebuilds. There are no prebuilt fork release downloads yet; build from source.

### Open-weight defaults, optional adapters

Default models are open-weight and run locally: Whisper, OPUS-MT, ArboTTS, ECAPA, YuNet, MODNet, and PP-HumanSeg. Additional selectable models implemented on 2026-12-31 include **TinyASR** (English and Indonesian, native Rust), **Peel Listen 1** and **Kirinki-110M** (English, ONNX Runtime), **Cohere Transcribe 2.0 Nano** (14 languages, ONNX Runtime), **Parakeet Ultra** and **Parakeet Redux** (25 European languages, ONNX Runtime), **Silero VAD** (`vad = "silero"` live option), **Echo-Air** (English, GGUF through the installed `ptts` helper), and **ZONOS3-Mini** (English/Indonesian, GGUF through the native `zonos3-server` helper); see [`isocast/model-trials.md`](https://github.com/bevry-vibes/democratic-analysis/blob/main/isocast/model-trials.md) and [`docs/options-and-hardware.md`](docs/options-and-hardware.md). Optional adapters also include:

- **Desert Ant Labs Face and Voz** through an installed `desertant` CLI (not bundled; defaults stay in-process);
- **macOS speech synthesis** through `say` for English and Indonesian comparison voices.

All bundled model licences and third-party notices are recorded in [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES), with model notes in [`docs/fork-differences.md`](docs/fork-differences.md) and [`isocast/model-trials.md`](https://github.com/bevry-vibes/democratic-analysis/blob/main/isocast/model-trials.md).

## Try it locally

```sh
git clone https://github.com/bevry-vibes/isocast-bevry.git
cd isocast-bevry
scripts/bevry-app.sh
```

Then open `~/Applications/Isocast (Bevry).app`. Speech models are cached outside the repository on first use; see [`examples/speaker-stage/README.md`](examples/speaker-stage/README.md) for scene files, API details, and the manual isolated-engine workflow.

The fork's test fixtures live in public [democratic-analysis `isocast/samples/`](https://github.com/bevry-vibes/democratic-analysis/tree/main/isocast/samples); link them locally as `samples` (see [`docs/fork-differences.md`](docs/fork-differences.md) for the local layout).

## Explore the fork

- [`docs/fork-differences.md`](docs/fork-differences.md) — technical change map, upstreaming notes, licence grant, repository layout, and known gaps.
- [`docs/options-and-hardware.md`](docs/options-and-hardware.md) — measured M1 results, supported models, language coverage, and open items.
- [`isocast/model-trials.md`](https://github.com/bevry-vibes/democratic-analysis/blob/main/isocast/model-trials.md) — models tested, measured results, and why they were or were not integrated.
- [`examples/speaker-stage/README.md`](examples/speaker-stage/README.md) — fork scene examples and running instructions.
- [`DESIGN.md`](DESIGN.md) — evergreen fork architecture and decision register.
- [`docs/`](docs/) — inherited Isocast documentation for the engine, CLI, MCP, scenes, recording, streaming, and platform support.
- [`.plans/`](.plans/) — dated fork plans and AI-export companions.

## Licence

Inherited upstream Isocast code is licensed under [MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE). Fork-authored code, documentation, samples, and test tooling are licensed under the [Reciprocal Public License 1.5](LICENSE.md), unless a file or asset states otherwise.

The Cargo workspace metadata expresses the combined distribution as `(MIT OR Apache-2.0) AND RPL-1.5`; the fork-only `isocast-speech` crate is `RPL-1.5`. Bundled model weights and other third-party assets remain under their own licences in [`THIRD_PARTY_NOTICES`](THIRD_PARTY_NOTICES). If [anomalyco/isocast](https://github.com/anomalyco/isocast) upstreams fork-authored changes, those changes may be released under upstream's existing licences as described in [`docs/fork-differences.md`](docs/fork-differences.md).

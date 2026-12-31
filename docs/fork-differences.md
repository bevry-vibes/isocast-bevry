# Fork differences and upstreaming map

Status: 2026-12-31 · fork of [anomalyco/isocast](https://github.com/anomalyco/isocast) · fork repo [bevry-vibes/isocast-bevry](https://github.com/bevry-vibes/isocast-bevry)

This fork syncs against upstream Isocast `main` (`dbf9397`, after 0.0.18). It keeps inherited upstream code under MIT OR Apache-2.0 and adds fork work under RPL-1.5.

Each table below is a direct comparison with upstream `anomalyco/isocast`:

- **New features to upstream** — capabilities upstream does not have at all.
- **Fixes to upstream** — bugs or flaky behaviour that exist in upstream code and are fixed by this fork.
- **Improvements to upstream behaviour** — changes to upstream functionality or UX, independent of the fork-only feature stack.

Fork-only feature internals, tuning, and UI for fork features are part of their feature rows and are not listed as upstream fixes or improvements.

The fork is prototype-only for its own use: there are no backwards-compatibility paths for older fork configs. Fork-only schema aliases, legacy filters, migrations, and retired multi-track dub paths were removed on 2026-12-29.

## Repository layout and sample fixtures

- `bevry-vibes/isocast-bevry` is a proper GitHub fork of `anomalyco/isocast`. GitHub Actions stays disabled on the fork.
- The main repository contains no sample media. Fixture media and its full Git history live in public [democratic-analysis](https://github.com/bevry-vibes/democratic-analysis) under [`isocast/samples/`](https://github.com/bevry-vibes/democratic-analysis/tree/main/isocast/samples); the main repository history excludes `samples/`.
- Create the ignored local symlink `samples -> ../democratic-analysis/isocast/samples` from a sibling `democratic-analysis` checkout. Local builds and tests that reference `samples/...` resolve through that symlink; fresh public clones work without the fixtures for building the app and engine.
- Full-resolution originals are stored outside the repositories and reached through ignored symlinks under democratic-analysis's `isocast/samples/originals/` directory. Committed sample images have EXIF/XMP/IPTC/GPS/ICC metadata stripped.
- Local cache and scratch paths use environment variables instead of a named volume: `ISOCAST_CACHE_DIR` (default `~/Library/Caches/isocast-bevry` on macOS for fork build output), `ISOCAST_SCRATCH` (defaults to the system temp directory in test scripts), `ISOCAST_CI_DIR`, `ISOCAST_MERGE_DIR`, and `ISOCAST_VCAM_WORK` / `ISOCAST_VCAM_BUILD`.
- `.plans/` is kept in the main repository. Companions are maintained with `ai-export` and their metadata records the source harness, session, message, agent, and timestamp.

## Licence mapping and upstream grant

- Inherited upstream Isocast code stays under MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE`).
- Fork-authored code, documentation, samples, and tooling are under RPL-1.5 (`LICENSE.md`), unless a file or asset states otherwise.
- Cargo workspace metadata declares `(MIT OR Apache-2.0) AND RPL-1.5` for mixed crates; the fork-only `isocast-speech` crate declares `RPL-1.5`. `THIRD_PARTY_NOTICES` and its generator name both licences.
- Bundled models and other third-party assets keep their own licences (`crates/isocast-engine/models/*/LICENSE`, model notes, and `THIRD_PARTY_NOTICES`). The Vatican-sourced text in democratic-analysis's `isocast/samples/` keeps its source citation; it is not claimed under RPL-1.5.
- If [anomalyco/isocast](https://github.com/anomalyco/isocast) chooses to upstream any changes from this fork, the fork-authored code included in those upstreamed changes may be released under upstream's existing licences, MIT OR Apache-2.0. RPL-1.5 applies to this fork's own distribution; it does not apply to code upstreamed into `anomalyco/isocast` under this grant.

## New features to upstream

| Area | Upstream vs fork | Upstream readiness |
| --- | --- | --- |
| Native speech subsystem | Upstream has no native speech stack. Fork adds `crates/isocast-speech`: in-process Whisper (whisper.cpp dlopen), OPUS-MT, ArboTTS, ECAPA speaker embeddings, VAD, model registry/SHA-256 cache, resampling and offline file helpers; no Python sidecar or socket service. | Needs design agreement: bundled models vs downloads, default engines, crate size/deps, MCP/folder-root policy. |
| Audio Subtitles & Dubbing source | Upstream has no speech source. Fork adds `SourceKind::Speech` (`kind = "speech"`): shares ASR, translation, language autodetect, diarization and captions/dubbing outputs over one underlying audio source; source-before-mix tap avoids feedback; speech source is its own Audio Mixer track carrying dub audio. | Needs work (see subtitle/dubbing notes below). |
| Subtitle textboxes | Upstream has no subtitle source. Fork adds `SourceKind::Subtitles` (`kind = "subtitles"`): references a speech pipeline and language (optional speaker slot), renders one-line auto-fit text at each scene item's box size, publishes `caption.<source>.<language>` / per-speaker keys, and suppresses empty boxes. | Strong standalone candidate after the speech protocol is accepted. |
| Native subtitles/dubbing UI | Upstream has no speech UI. Fork adds the Subtitles & Dubbing dock (original/translated/dub transcript panes, per-pane auto-scroll, current/average delay, dub transcript), subtitles-source creation from pipelines, speech model/pipeline status, Retain Background Audio placeholder, model/licence/performance summaries, and speech property controls (Original Language autodetect, Subtitles Generation/Dub Generation groups, translator disabled for target `none`, embed flags, speaker slot picker). | Depends on the speech protocol; dock and reusable UI interactions can follow. |
| Face Crop filter | Upstream has no face tracking. Fork adds YuNet face detection (bundled MIT ONNX via tract), tracked aspect-preserving square crop, sitting/standing/locked modes, deadband, hold time, eye-midpoint whole-head centering, zoom presets (Eyes/Neck/Shoulders/Bust/Hips/Knees/Toes/Custom), and face state data keys (`stage.face.<source>.*`). | **Solid upstream candidate**, staged as a cohesive PR with tracker/data keys/tests. |
| Face Video source | Upstream has no combined face source. Fork adds `SourceKind::FloatingFace` (`kind = "floating_face"`, UI **Face Video**): derived square source sharing the underlying capture slot, Face Detection (built-in YuNet or optional Desert Ant Face CLI), Face Lookup using the Face Avatar picture as reference, Face Crop, 3 s default avatar fallback grace, Circle Crop/Border, Radial Audio Spectrum, grouped Rune properties and live-preview edits that revert on Cancel. | **Solid upstream candidate** after Face Crop; synthetic internal filter detail needs refactoring for upstream. |
| Background Processing filter | Upstream has no native matting or background blur. Fork adds `background_processing`: MODNet default (in-process tract, letterboxed 16:9 capture, frame-aligned mask/frame pairs, bounded delayed-frame ring, reset on cover cuts) or PP-HumanSeg alternative; Background Removal and Background Blur modes; temporal/feather/threshold controls and grouped Rune properties. | **Solid upstream candidate**; ship matte alignment and defaults with tests/measurements. |
| Audio Spectrum source | Upstream has no spectrum visualizer. Fork adds `SourceKind::AudioSpectrum` (`audio_spectrum`): CPU-rendered layers (bars, mirrored, horizontal, wave, circular) driven by mixer FFT bands for a chosen source or `program`. | Good standalone feature candidate; needs engine spectrum analysis bus exposure. |
| Active-speaker focus | Upstream has no diarization/focus filters. Fork adds diarization publishing `speaker.<source>.active` / `speaker.active`, and `color_correction` filters with `focus_speaker`/`focus_source` that dim inactive slots until the cue hold expires. | Depends on speech/diarization; follow-up feature after speech protocol. |
| Optional model adapters | Upstream has none. Fork adds Desert Ant Face/Voz through the installed `desertant` CLI and an optional macOS `say` TTS adapter; defaults remain open-weight and offline. The `foundation` translator and `siri` voice enum values are placeholders that warn and fall back. | Decide separately; keep open-weight in-process defaults upstream. |
| Fork packaging and local tooling | Upstream has no Bevry packaging or fork fixtures. Fork adds `scripts/bevry-app.sh`, fork bundle IDs/support folder/signing and TCC docs, `disable-library-validation` entitlement for the signed engine loading ad-hoc native speech libraries, `dist`-profile pins for `isocast-speech`/`tract-*`, fork third-party notices, motion/visual comparison scripts, speaker-stage examples, model-trial and options docs, and plan companions; sample media lives in public [democratic-analysis `isocast/samples/`](https://github.com/bevry-vibes/democratic-analysis/tree/main/isocast/samples). CI workflows also carry fork-only checkout-credential and timeout adjustments and `scripts/native-app-target.sh` keeps the fork app-target override. | Fork-local; only the dist-profile pins and notices belong with the speech crate upstream. |

## Fixes to upstream

| Area | Upstream issue | Fork fix | Upstream readiness |
| --- | --- | --- | --- |
| Empty inline text captions | Upstream still draws the scene item's style background, border, shadow, and layer frame for empty or whitespace-only data-bound inline text. | Empty/whitespace inline text is marked empty, its picture is `None`, and scene layout hides the item's layer and style completely, so empty caption boxes disappear. | **Ready now**, small isolated engine fix + test. |
| Linux credential-store test race | Upstream's cleanup test names a fixture file `.write-<pid>-0`, which can collide with the process-wide write serial counter in the same test binary. | Fork names that fixture with a `u64::MAX` suffix so it cannot collide with serial 0. | **Ready now**, test-only fix. |

## Improvements to upstream behaviour

| Area | Upstream behaviour | Fork behaviour | Upstream readiness |
| --- | --- | --- | --- |
| Rune source removal | Upstream offers source removal from the source properties sheet, updating placements and recording routes. | Fork also offers removal from Audio Mixer strips and Advanced Audio Properties rows, updates scene placements, recording routes, filter references and virtual-camera references, and recursively removes dependent fork Speech/Subtitles/Face Video sources. | Core removal/reference cleanup is a good upstream UX pull request; recursive pruning of fork source kinds belongs with those features. |
| Advanced Audio Properties | Upstream has no Scenes column or column-header hover help. | Fork shows a Scenes column (for Audio Subtitles & Dubbing, scenes showing the source it listens to) and hover help on every column header. | **Ready now** as a standalone Rune UX improvement (speech wording follows the speech feature). |
| Rune filter Enable toggle | Upstream toggling a filter's Enabled control only edits the draft; the change waits for Apply. | Fork applies the Enabled change live immediately and names default filters with their product labels. | Live-toggle part is ready upstream; product labels cover fork filters. |
| Cargo target-dir tooling | Upstream `scripts/release.sh` and `scripts/reference-docs.py` default to the repo `target` directory unless `CARGO_TARGET_DIR` is set. | Fork reads `target-dir` from Cargo's config when `CARGO_TARGET_DIR` is unset (and expands `~/`), for both scripts. | **Ready now**, small tooling improvement. |

## Subtitle translation and dubbing: work still needed

These remain the least upstream-ready parts of the fork:

- **Sync:** live cue timing (partials/finals, display hold, cue hold), dub scheduling on the current playback timeline, recording SRT/tx3g timing, stream program-mix timing, and the lack of delayed composition means captions/dubs can still drift from recorded/streamed video. The revised 2026-12-31 plan in `.plans/1798211543046-isocast-speech-latency-and-stream-delay.md` drops live burned-in subtitles as a realtime goal, separates preview/recording/VOD/live-stream alignment, and proposes offline VOD rendering plus optional pre-composition stream delay. Implemented: live burn-in off by default (`burn_in = false`), live dub off by default (`dubbing.live = false`), canonical cue/dub alignment records (`speech.dock.alignment`, `SpeechStatus.alignment`, optional `ISOCAST_SPEECH_TRACE` JSONL) and doctor warnings, recording speech artifacts plus `take_render_vod` / `isocast project render-vod` offline VOD export, and program-wide pre-composition `[stream] delay_ms` (source frame/audio delay before composition/mix, delayed caption keys and `dubbing.live` scheduling, stream alignment records, and recording artifact time shifts). Live streams still default to clean program media when `delay_ms = 0`; platform VODs inherit the live stream unless it was delayed.
- **Additional tracks:** fork code now keeps one latest path: dubbing audio is synthesized into the Audio Subtitles & Dubbing source (its own Audio Mixer track/program mix). The retired separate recording/streaming dub track paths, `separate_track` flag, `replace_original`, Enhanced RTMP dub metadata and related tests/fields were removed in this cleanup. Still to evaluate: whether upstream wants any separate dub track option, vocal separation/Retain Background Audio timestamped mixing, and Enhanced RTMP timed-text streaming (`embed_stream_container`).
- **Speech stack scope:** `isocast-speech` + models + CLI/MCP methods + daemon/protocol surface is large. Split upstreaming into model registry/offline API, ASR/translation, TTS, diarization, engine integration, and Rune UI rather than one PR.
- **Model/licence/default choices:** Whisper small/small.en, OPUS-MT, ArboTTS Nina/Omar, ECAPA, YuNet, MODNet/PP-HumanSeg remain defaults; optional implemented engines are TinyASR (en/id, native Rust), Peel Listen 1 and Kirinki-110M (English ONNX), Cohere Transcribe 2.0 Nano (14 languages ONNX), Parakeet Ultra (25 European languages ONNX), Echo-Air (English GGUF via `ptts`), atlas-tts (English CPU native helper), and ZONOS3-Mini (en/id GGUF via `zonos3-server`). Keep Desert Ant/macOS voice/Foundation adapters opt-in and document helper requirements and licences in `THIRD_PARTY_NOTICES`.

## Suggested upstreaming order

1. Isolated upstream fixes and improvements: empty text-caption suppression, Linux credential test race, Cargo target-dir tooling, Rune mixer source removal and Scenes column/help, Rune filter live-toggle.
2. Face stack, as small PRs: Face Crop (YuNet tracker + modes/zoom/whole-head + data keys) → Face Video combined source (lookup/fallback/circle/spectrum) → docs/samples/tests.
3. Native video/audio effects: Background Processing (MODNet/PP-HumanSeg, frame-aligned matte, blur) → Audio Spectrum source → active-speaker focus (after diarization).
4. Speech plumbing after a design pass: model registry/offline speech API → subtitles pipeline/cues/SRT/tx3g → dubbing bus/UI/dock, with the sync/track decisions above resolved first.
5. Keep fork-only: Bevry app packaging/signing/TCC, plans/companions, and fork-local CI/tooling adjustments. Model-trial evidence, research, the trial workspace, and sample fixtures live in [democratic-analysis](https://github.com/bevry-vibes/democratic-analysis).

## Cleanup log (2026-12-29)

Removed fork legacy/backwards-compatibility paths:

- Removed legacy `face_avatar`, `circle_spectrum` and standalone `spectrum` filter kinds/shaders/tests; Face Video sources are the only user path. Standalone `floating_face` filters are rejected in setup validation and remain an internal synthetic render pass only.
- Removed `background_removal`/`matte` filter kind aliases, `face_avatar_fallback` alias, `follow` face-crop mode alias, and legacy `size` caption style alias plus unknown-field cleanup.
- Removed legacy `embed_container` switch, `replace_original` dubbing flag, `separate_track` flag and separate dub recording/streaming/Enhanced RTMP dub track machinery.
- Removed `migrate_subtitle_items` legacy no-bounds subtitle migration and its daemon call sites.
- Removed sidecar-compatible per-model environment overrides; model paths use the cache registry (and `ISOCAST_CACHE_DIR`/`ISOCAST_XDG` style root overrides where applicable).
- Updated speaker-stage examples to current schema (`background_processing`, `max_font_size`, explicit embed flags, Face Video derived sources instead of legacy face avatar/circle spectrum filters).

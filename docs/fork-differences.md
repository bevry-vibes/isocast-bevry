# Fork differences and upstreaming map

Status: 2026-12-29 · fork of [anomalyco/isocast](https://github.com/anomalyco/isocast) · fork repo [bevry-vibes/isocast-bevry](https://github.com/bevry-vibes/isocast-bevry)

This fork syncs against upstream Isocast 0.0.17 (`7b0ca43`; merged into `main` at `a16eaba`). It keeps inherited upstream code under MIT OR Apache-2.0 and adds fork work under RPL-1.5. This document is the inventory of what differs from upstream and what should go upstream next.

The fork is prototype-only for its own use: there are no backwards-compatibility paths for older fork configs. Fork-only schema aliases, legacy filters, migrations, and retired multi-track dub paths were removed on 2026-12-29.

## Features (fork only)

| Area | Difference | Upstream readiness |
| --- | --- | --- |
| Native speech subsystem | `crates/isocast-speech`: in-process Whisper (whisper.cpp dlopen), OPUS-MT, ArboTTS, ECAPA speaker embeddings, VAD, model registry/SHA-256 cache, resampling and offline file helpers. No Python sidecar or socket service. | Needs design agreement: bundled models vs downloads, default engines, crate size/deps, MCP/folder-root policy. |
| Audio Subtitles & Dubbing source | `SourceKind::Speech` (`kind = "speech"`) shares ASR, translation, language autodetect, diarization and captions/dubbing outputs over one underlying audio source; source-before-mix tap avoids feedback; speech source is its own Audio Mixer track carrying dub audio. | Needs work (see timings/sync and track notes below). |
| Subtitle textboxes | `SourceKind::Subtitles` (`kind = "subtitles"`) references a speech pipeline and language (optional speaker slot), renders one-line auto-fit text at each scene item's box size, publishes `caption.<source>.<language>` / per-speaker keys, and suppresses empty boxes entirely. | Strong standalone candidate after speech protocol is accepted; empty-caption fix can go upstream alone. |
| Native subtitles/dubbing UX | Subtitles & Dubbing dock (original/translated/dub transcript panes, per-pane auto-scroll, current/average delay, dub transcript), subtitles source creation from existing pipelines, speech model/pipeline status, Retain Background Audio placeholder, model summaries in dropdowns. | Dock and speech UI depend on speech protocol; model-summary/UX pieces can be split out. |
| Face Crop filter | YuNet face detector (bundled MIT ONNX via tract), tracked aspect-preserving square crop, sitting/standing/locked modes, deadband, hold time, eye-midpoint whole-head centering, zoom presets (Eyes/Neck/Shoulders/Bust/Hips/Knees/Toes/Custom), face state data keys (`stage.face.<source>.*`). | **Solid upstream candidate**, staged as cohesive PR with tracker/data keys/tests. |
| Face Video source | `SourceKind::FloatingFace` (`kind = "floating_face"`, UI **Face Video**): derived square source sharing the underlying capture slot, Face Detection (built-in YuNet or optional Desert Ant Face CLI), Face Lookup using the Face Avatar picture as reference, Face Crop, 3 s default avatar fallback grace, Circle Crop/Border, Radial Audio Spectrum; live-preview property edits revert on Cancel. | **Solid upstream candidate** after Face Crop; includes fork-only synthetic internal filter detail to refactor for upstream. |
| Background Processing filter | `background_processing` with MODNet default (in-process tract, letterboxed 16:9 capture, frame-aligned mask/frame pairs) or PP-HumanSeg alternative; Background Removal and Background Blur modes; temporal/feather/threshold controls. | **Solid upstream candidate**; frame-aligned matte and defaults should ship with tests and measurements. |
| Audio Spectrum source | `SourceKind::AudioSpectrum` (`audio_spectrum`): CPU/WGPU-free layers (bars, mirrored, horizontal, wave, circular) driven by mixer FFT bands for a chosen source or `program`. | Good standalone feature candidate; needs engine spectrum store analysis bus exposure. |
| Active-speaker focus | Diarization publishes `speaker.<source>.active` / `speaker.active`, and `color_correction` filters with `focus_speaker`/`focus_source` dim inactive slots until the cue hold expires. | Depends on speech/diarization; good follow-up feature. |
| Optional model adapters | Desert Ant Face/Voz through installed `desertant` CLI, macOS `say` TTS adapter, optional Foundation Models comparison path; defaults remain open-weight and offline. | Decide separately; open-weight in-process defaults should stay the upstream default. |
| Fork desktop/release packaging | Rune-only app retained; `scripts/bevry-app.sh`, fork bundle IDs/support folder/signing and TCC docs, `disable-library-validation` for signed engine loading ad-hoc native speech libs, dist-profile pins for `isocast-speech`/`tract-*`. | Fork-specific packaging; dist-profile pins can be upstreamed with the speech crate. |

## Fixes

| Area | Difference | Upstream readiness |
| --- | --- | --- |
| Empty inline text captions | Empty or whitespace-only data-bound inline text draws nothing — no background, border, shadow, or picture — so subtitle boxes disappear while silent. | **Ready now**, small isolated engine fix + test. |
| Face tracking stability | Face crop uses an eased target, deadband, mode time constants (sitting drifts slowly for small movements; standing follows responsively; locked holds), eye-midpoint centering for three-quarter/profile views, and pixel-square crop bounds. | **Ready with Face Crop PR.** |
| Avatar fallback grace | Face Video keeps the last face through a configurable `fallback_hold_ms` (default 3 s) and startup grace so brief detector misses never flash the avatar. | **Ready with Face Video PR.** |
| Matte ghost/halo cleanup | Frame-aligned matte pairs masks with copied source frames, keeps a bounded delayed-frame ring, resets held frames/masks/pending vision on cover cuts, and avoids stale off-center views. | **Ready with Background Processing PR.** |
| Speech latency | Shared warm models/pipelines, partial/final cue replacement, queued speech jobs, 1.5× dub overrun speed-up, source-before-mix tap, and <3 s live caption/dub latency target recorded on M1. | Needs sync/timing design cleanup before upstream PR. |
| Recording subtitle timing | SRT sidecars and tx3g timed-text tracks use speech end timing rather than live display hold; sidecar names map to take/pause. | Needs review with upstream recording/subtitle design. |
| Rune dock polling | Dubbing/dock poll marks dirty only when dock data changes and starts with empty stats objects, so idle polls no longer trigger redraws (surfaced by upstream `quit_stopping_poll_redraws_once_after_stall_without_stream`). | **Ready now**, small Rune fix. |
| Scene/audio focus cleanup | Removing a source prunes dependent Speech/Subtitles/Face Video sources, scene placements, recording routes, filter references and virtual-camera references; follow-scene audio handling for speech sources tracks underlying source availability. | Good UX/validation improvement candidate after speech kinds. |
| Rune settings/preview safety | `resettable()` keeps required Subtitles fields; browser `control_audio` route/sidechain sync; exhaustive method guards for `audio_stream` and speech methods with Cover/caller checks. | Small pieces ready independently. |
| Fork merge regressions fixed | 0.0.17 merge adaptations: CLI decoupled from `isocast-engine`, parking_lot removed from engine/macOS and fork modules migrated to poison-recovering std locks, filter-keyed shader feedback/assets, stream `VodAudio`/encoder restart, mixer nudge/cover-gated pending blocks. | Already upstream-aligned; keep in fork diff clean. |

## Improvements

| Area | Difference | Upstream readiness |
| --- | --- | --- |
| Rune property sheets | Schema-driven grouped fork properties (Source/Face Detection/Face Avatar/Circle/Radial Audio Spectrum, Background Processing groups, Face Crop groups, Subtitles Source/Style), streamlined labels, max font size, disabled irrelevant controls, model/licence/performance summaries on hover and under selected fields, live preview/revert for Face Video. | **Strong UX upstream candidates**, split into generic property improvements and fork-effect-specific groups. |
| Rune audio/mixer UX | Audio Mixer and Advanced Audio Properties source removal with dependent pruning; Follow Scene on Audio Subtitles & Dubbing rows scoped to underlying source visibility; audio-source and speech-pipeline pickers scoped to scene; Sources/Subtitles add flows derive live names. | Generic parts (source removal, picker scoping, follow scene) are good upstream candidates; speech-specific parts wait for speech protocol. |
| Rune subtitle options | Original Language autodetect, Subtitles Generation/Dub Generation enable groups, translator disabled for target `none`, embed flags, speaker slot picker, Face Video property live preview. | Depends on speech schema; reusable interaction patterns can go with dock work. |
| Protocol/validation | Validation of speech/subtitles/Face Video/Audio Spectrum references, focus sources, speaker slots, face/audio filter bounds; unknown-field cleanup replaced by strict latest schema (no fork aliases). | Validation patterns and error messages can upstream with each feature. |
| Build/release tooling | Shared Cargo target-dir lookup in `scripts/release.sh`, dist-profile pins for fork hot paths (`isocast-speech`, `tract-*`), `scripts/bevry-app.sh`, reference-doc generator tweaks, motion/visual comparison scripts and sample fixtures. | Most is fork-local; dist-profile pins and reference-doc generator fixes are easy upstream PRs. |
| Documentation and evidence | DESIGN.md, plans/companions, `docs/options-and-hardware.md`, `docs/model-trials.md`, `docs/native-speech-upstream.md`, `docs/obs-parity.md`, speaker-stage example setups and expected frames; M1 measurements and explicit unmeasured cells. | Docs structure and measurement tables can be upstreamed/adapted; model trial and owner sample evidence stays fork-local. |

## Subtitle translation and dubbing: work still needed

These remain the least upstream-ready parts:

- **Sync:** live cue timing (partials/finals, display hold, cue hold), dub scheduling on the current playback timeline, recording SRT/tx3g timing, stream program-mix timing, and the lack of delayed composition means captions/dubs can still drift from recorded/streamed video. Decide the canonical timing model before an upstream PR.
- **Additional tracks:** fork code now keeps one latest path: dubbing audio is synthesized into the Audio Subtitles & Dubbing source (its own Audio Mixer track/program mix). The retired separate recording/streaming dub track paths, `separate_track` flag, `replace_original`, Enhanced RTMP dub metadata and related tests/fields were removed in this cleanup. Still to evaluate: whether upstream wants any separate dub track option, vocal separation/Retain Background Audio timestamped mixing, and Enhanced RTMP timed-text streaming (`embed_stream_container`).
- **Speech stack scope:** `isocast-speech` + models + CLI/MCP methods + daemon/DESIGN surface is large. Split upstreaming into model registry/offline API, ASR/translation, TTS, diarization, engine integration, and Rune UI rather than one PR.
- **Model/licence/default choices:** Whisper small/small.en, OPUS-MT, ArboTTS Nina/Omar, ECAPA, YuNet, MODNet/PP-HumanSeg; keep open-weight defaults and document optional Desert Ant/macOS voice/Foundation adapters as opt-in.

## Suggested upstreaming order

1. Isolated bug fixes and UX polish: empty text-caption draw suppression, Rune dock dirty-flag fix, Rune `resettable`/model summaries/picker scoping, source-removal pruning, release-script target lookup, dist-profile pins.
2. Face stack, as small PRs: Face Crop (YuNet tracker + modes/zoom/whole-head + data keys) → Face Video combined source (lookup/fallback/circle/spectrum) → docs/samples/tests.
3. Native video/audio effects: Background Processing (MODNet/PP-HumanSeg, frame-aligned matte, blur) → Audio Spectrum source → active-speaker focus (after diarization).
4. Speech plumbing after a design pass: model registry/offline speech API → subtitles pipeline/cues/SRT/tx3g → dubbing bus/UI/dock, with the sync/track decisions above resolved first.
5. Keep fork-only: Bevry app packaging/signing/TCC, owner sample fixtures, model-trial evidence, plans/companions, and research docs.

## Cleanup log (2026-12-29)

Removed fork legacy/backwards-compatibility paths:

- Removed legacy `face_avatar`, `circle_spectrum` and standalone `spectrum` filter kinds/shaders/tests; Face Video sources are the only user path. Standalone `floating_face` filters are rejected in setup validation and remain an internal synthetic render pass only.
- Removed `background_removal`/`matte` filter kind aliases, `face_avatar_fallback` alias, `follow` face-crop mode alias, and legacy `size` caption style alias plus unknown-field cleanup.
- Removed legacy `embed_container` switch, `replace_original` dubbing flag, `separate_track` flag and separate dub recording/streaming/Enhanced RTMP dub track machinery.
- Removed `migrate_subtitle_items` legacy no-bounds subtitle migration and its daemon call sites.
- Removed sidecar-compatible per-model environment overrides; model paths use the cache registry (and `ISOCAST_CACHE_DIR`/`ISOCAST_XDG` style root overrides where applicable).
- Updated speaker-stage examples to current schema (`background_processing`, `max_font_size`, explicit embed flags, Face Video derived sources instead of legacy face avatar/circle spectrum filters).

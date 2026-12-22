Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>

# DESIGN.md — Isocast Speaker Stage (Bevry fork)

**Status:** evergreen design reference · last revised 2026-12-23 · fork of <https://github.com/anomalyco/isocast>

This document records what is true now, why it is true, and what would make the fork revisit a decision. It is not a changelog. Dated work lives in [`.plans/`](.plans/).

## 1. Problem and goals

The owner wants real-time speaker effects for a 16 GB Apple Silicon Mac mini (M1). The effects are:

- face auto-crop;
- human-only background removal;
- a circular audio spectrum around the face or avatar;
- multi-speaker per-speaker effects, live captions, translated captions, and dubbing into another audio track.

The base is the MIT OR Apache-2.0 Isocast studio engine, not OBS. The default effects path uses only open-source code and open-weight models. Later-phase comparison prototypes may call Apple Vision and Apple Foundation Models on macOS as opt-in experiments, after the open-weight path works; they are not defaults and do not replace the open-weight path.

Goals for this fork:

- keep an Isocast-native path that records, streams, and composites locally on source media and live devices;
- add a small native effects spine where stock Isocast has no equivalent;
- test every effect with the owner-provided samples in `samples/`;
- keep the fork rebaseable on upstream `anomalyco/isocast`;
- record measured M1 results and mark unmeasured items clearly.

Non-goals:

- keeping OBS in the capture or effects path;
- making Apple Vision, Foundation Models, or other proprietary model pipelines the default;
- copying OBS plugin code;
- shipping a custom app bundle before engine features exist.

## 2. Architecture

| Part | Choice | Reason |
| --- | --- | --- |
| Base engine | Fork of `anomalyco/isocast` at commit `60d13ab` (v0.0.12) | MIT OR Apache-2.0, Rust, wgpu compositor, scenes as data, ISO recording, multi-canvas, CLI, and MCP. |
| Local fork | `bevry-vibes/isocast-bevry` | Keeps upstream reachable as `upstream`; new work stays in this fork under RPL-1.5. |
| App for real runs | Installed signed Isocast 0.0.12 at `/Applications/Isocast.app` | Isocast Engine holds the macOS TCC grants and turns the setup into captures and outputs. |
| Permissions | Isocast Engine (`dev.isocast.isocastd`): Screen Recording, Camera, Microphone, System Audio Recording granted 2026-12-23 | Task-specific app holds the grants. No terminal or harness receives broad permissions. |
| Test fixtures | `samples/speaker-sample-720p.m4v`, `samples/genesis-reading-720p.m4v`, `samples/avatar.jpeg` | Owner-provided real face, avatar, and English reading for repeatable tests. Committed 720p proxies keep files under GitHub's 100 MB cap; full originals stay local in ignored `samples/originals/`. |
| Control plane | Isocast CLI, JSON-RPC, MCP, setup documents, and data store | One method table drives the app, tests, and agents. Runtime values stay out of setup history. |
| Effect pipeline | Planned native engine modules: audio analysis bus, radial spectrum, tracked camera, matte filter, audio tap, and stream-audio source | Stock Isocast lacks these features. Process plugins cannot open cameras or inject video frames today. |
| Language sidecars | External local processes with explicit grants; start with the recorded sample, then add a native audio tap | Keeps heavy ASR, MT, and TTS models out of the wgpu hot path and keeps the compositor stable. |
| OBS | Retired from the capture and effects path | The owner chose Isocast. A virtual-camera bridge is optional later. |

### 2.1 Why the native spine exists

Stock Isocast 0.0.12 has:

- a wgpu compositor and built-in WGSL `shader` filters and transitions;
- a 48 kHz mixer with built-in filters, RNNoise noise suppression, sidechain filters, and WebAssembly audio filters;
- data-bound text, setup revisions, history, and undo;
- ISO recording per source on one clock, NLE export, and multiple canvases;
- shared-frame output to native clients;
- no face detector, person matte, FFT bands, raw PCM tap, or video plugin-source injection.

The fork therefore adds small engine modules, one feature per slice:

1. **Audio analysis bus and radial spectrum.** Compute FFT bands in the mixer, pass them to a WGSL radial visualizer, and expose throttled band data to clients.
2. **Tracked camera / auto-crop.** Run an open-weight face detector at reduced rate, smooth the crop, apply a GPU crop, and publish face state to the data store.
3. **Matte filter.** Run an open-weight person segmentation model and composite soft alpha over Isocast backgrounds.
4. **Captions and dubbing.** Add a read-only PCM audio tap, then run local ASR, MT, and TTS sidecars; write caption keys to the data store and a dubbed track to a new audio source.

### 2.2 Implemented in the fork (2026-12-23)

| Piece | State | Notes |
| --- | --- | --- |
| `spectrum` filter | Implemented | Mixer FFT analyzer with 64 log bands, GPU binding 7, WGSL radial bars, glow, palette, and opacity. No data-store band keys yet. |
| `face_crop` filter | Implemented | YuNet (MIT) via tract, 8 fps default detection, latest-frame-wins worker, aspect-correct eased square crop, hold time, and `stage.face.<source>.*` keys. |
| Circular face mask | Implemented in sample setups | A full-frame `shape_mask` ellipse on the face source, with the item's square rect mapping it to a circle. The face circle and the 64-bar spectrum ring are concentric and match visually. |
| `matte` filter | Implemented for full-frame scenes | PP-HumanSeg (Apache-2.0) via tract, 192×192 soft mask on GPU binding 9, temporal blend, and feather. Used by the `full` scene only, not by the floating face circle. Hair edges show a halo; a stronger matte or optional Vision backend is still a candidate. |
| Floating face circle and avatar fallback | Implemented in sidecar + sample setups | `floating.toml` keeps the original video background inside the circle. When the face is lost, the avatar item covers the still-visible source circle; the source keeps being tracked so the face restores in well under a second. |
| Live toggles | Implemented in sidecar | `isocast-sidecar stage` serves a local panel and API for floating circle, avatar fallback, face crop, full-video background removal, subtitles, dubbing, and dub-replaces-original. |
| Multi-speaker floating stage | Implemented in sample setup | `multi.toml` has two speakers with separate face crops, circles, audio-reactive rings, caption keys, avatar fallbacks, and dub tracks. `multi-toggles.json` exposes per-speaker and shared toggles. |
| Captions and translation | Implemented in `sidecar/` | whisper.cpp `small.en-q5_1` + OPUS-MT `en->id`; writes caption data keys and measured 28.16 s for 73.5 s of audio on the M1. Optional Apple Foundation Models translator measured at 19.48 s for the same 13 segments with cleaner verse text. |
| Dubbing | Prototype | Chatterbox-TTS-Indonesian (Apache-2.0) renders Indonesian verse audio on CPU; the generated clip is routed to ISO files through `recording.iso.source_audio`. Full live streaming dubbing is unmeasured and slow on CPU. |
| Apple Vision experiment | Prototype, optional | Swift helper measures warm Vision face rectangles at 9.92 ms and accurate person segmentation at 72.27 ms on one 1280×720 frame. Mask quality is close to PP-HumanSeg (0.965 IoU at 0.5 threshold). Not wired into the live compositor yet. |
| Audio tap and streaming ASR | Not built | The caption pipeline reads recorded files; a native PCM tap and live microphone captions are still needed. |

## 3. Protocol and data decisions

### 3.1 Permissions

- The signed Isocast release app is the task-specific app for recording permissions.
- On 2026-12-23, `isocast permissions --json` reports `screen_recording`, `camera`, `microphone`, and `system_audio` all `granted`.
- If Screen Recording changes, run `isocast permissions --open screen_recording` and `isocast restart`.
- Use sample media under `samples/` for automated tests. Media sources do not need capture permissions.
- Starting Isocast Virtual Camera may ask the user to activate the Camera Extension. Do not automate that approval.

### 3.2 Samples and privacy

- The sample files live in `samples/` with a manifest in `samples/README.md`.
- Public forks cannot upload new Git LFS objects. The repository stores 720p H.264/AAC proxies under 100 MB each; the exact originals stay local in ignored `samples/originals/`. The avatar stays a normal Git file.
- Copy the transcripts from `samples/genesis-1-1-to-5.txt`.
- Do not edit originals or proxies. Keep generated media, model weights, and caches outside the repository. Put anything over 1 GB under `<SCRATCH_VOLUME>/Projects/isocast/`.
- The caption sidecar produced `samples/expected/genesis-captions.json`: 13 segments from Whisper `small.en-q5_1` plus OPUS-MT `en->id`; measured 28.16 s for 73.5 s of audio (ASR 5.14 s, MT 8.04 s) on the M1.

### 3.3 Licences

- Inherited upstream Isocast code keeps MIT OR Apache-2.0.
- New fork code, docs, and automation are RPL-1.5.
- Model choices must be open-weight and commercially usable. Current shortlist:
  - face crop: YuNet (MIT) or MediaPipe Face Detector (Apache-2.0);
  - matte: MediaPipe SelfieSegmenter, PP-HumanSeg, or MODNet (all Apache-2.0); RVM is GPL-3.0-only and stays optional outside the core;
  - ASR: Whisper family (MIT) or Rumble-2-Flash (Apache-2.0, Indonesian);
  - MT: Hy-MT2/3-1.8B or OPUS-MT (Apache-2.0);
  - TTS: ZONOS3-Mini or Audio8-TTS-Realistic-Air (Apache-2.0, Indonesian); VelvetVoice/Kokoro for English.
- Apple Vision and Apple Foundation Models are opt-in later-phase prototypes in `sidecar/apple/`; the default engine filters and translator stay open-weight. BRIA RMBG, BiRefNet-V2/withoutBG, SAM 3, and non-commercial weights are excluded.

### 3.4 Data and scene contract

- Setup documents hold stable scene/source/filter definitions.
- Runtime tracker values, FFT bands, captions, and translations use the engine data store or live engine state, not setup revisions.
- Caption keys use names such as `caption.en` and `caption.id`; the multi-speaker setup uses `caption.a.en`, `caption.a.id`, `caption.b.en`, and `caption.b.id`. Text content items bind to them with `data = "key"`.
- Floating circle sources use `face_crop` plus a full-frame `shape_mask` ellipse displayed in a square item; `matte` belongs to full-frame scenes only.
- Data-store updates stay at or below its coalesced event rate. Per-frame audio bands go through a uniform path, not the data store.

## 4. Hard-won lessons and revisions

- **2026-12-22:** The first proposal was OBS-first. Field constraints, GPL plugin boundaries, and the lack of clean source-mask and audio-injection paths led to an Isocast-first proposal in `docs/research/isocast-proposal.md`.
- **2026-12-23:** The owner chose Isocast and asked for a fork or new repository. The fork is `bevry-vibes/isocast-bevry`.
- **2026-12-23:** Permissions must go through the signed Isocast app. A CLI-spawned daemon is the bundled Isocast Engine helper, so its permission prompts name the app and the grants persist for later runs.
- **2026-12-23:** Git LFS could not upload to the public fork. The fork now commits 720p proxies and keeps exact originals local. This keeps tests reproducible without a 400 MB unversioned blob.
- **2026-12-23:** A `shape_mask` circle is circular in source pixels, so stretching a 16:9 source into a square item turned it into a tall ellipse. A full-frame ellipse mask in the 16:9 texture becomes a true circle when the square item stretches the texture; `face_crop` now also keeps equal pixel width and height so faces are not squeezed.
- **2026-12-23:** Background removal is a full-frame effect, not part of the floating face circle. The floating circle is only a circular face crop over the original background; the `full` scene uses a separate matte source.
- **2026-12-23:** Hiding the source circle when the face was lost also stopped its face tracker, so restoring a face could stall. Keeping the source circle visible and drawing the avatar above it preserves tracking and gave 0.26–0.51 s recovery in release tests.
- Isocast browser sources cost about 40% of one core at 1080p30 on M2 in upstream tests. Native FFT, WGSL spectrum, and bound text are the default path.
- Shared frames are outbound only in stock Isocast. A reverse frame-injection path is not available today.

## 5. Decision register

| Decision | Reason | Reopen when |
| --- | --- | --- |
| Fork Isocast instead of a separate plugin monorepo | Native effects need camera frames, dynamic uniforms, mixer access, and output integration that plugins cannot reach today. | Upstream ships plugin video sources with frame injection and audio taps. |
| Retire OBS | Owner directive; Isocast gives permissive code, scenes as data, ISO, multi-canvas, and CLI/MCP. | A hard OBS-only requirement appears and the virtual-camera bridge fails. |
| Native Rust/WGSL effects spine | Keeps latency and sync in the compositor; avoids GPL plugin code and browser CPU cost. | Upstream accepts equivalent features or a mature plugin tier covers them. |
| RPL-1.5 for new work, upstream licences for inherited code | Follows Bevry licence policy without removing upstream terms. | Owner changes the licence policy. |
| Committed 720p proxies; originals local | Public forks cannot upload new Git LFS objects, and GitHub caps files at 100 MB. | A non-fork release needs full-resolution fixtures, or LFS works. |
| Start with sample media, then live devices | Samples are deterministic and need no capture permissions; live camera tests follow after the pipeline is stable. | Sample tests no longer represent capture edge cases. |

## 6. Open items

- Build the native live PCM audio tap and streaming Whisper/translation so captions do not depend on extracted files.
- Build live dubbing: streaming TTS, optional additional audio track or replacement, and turn/VAD alignment.
- Active-speaker routing and diarization for multi-speaker scenes; current `multi.toml` keeps per-speaker tracks but does not auto-switch on who is speaking.
- Wire optional Apple Vision segmentation into the matte filter behind a persistent helper if the later comparison still favors it; keep PP-HumanSeg as the open-weight default.
- Measure long-duration (10–15 minute) release CPU/memory and thermal behavior; short 12 s release runs are recorded, long runs are **unmeasured**.
- Test Isocast Virtual Camera and OBS 33.0.3 compatibility only if needed later.

# Proposal: re-imagining the speaker effects stack on Isocast

> **2026-12-29 owner licence correction:** non-commercial and source-available licences count as open-source and are acceptable for the owner's non-commercial use. Record licences as notes, not filters; reassess any exclusion in this proposal that rests on licence alone. Strict OSI-only screening remains only for code shipped or redistributed in public Bevry projects.

Researched 2026-12-22. This is an Isocast-first proposal for the same goal as [obs-findings.md](./obs-findings.md) (open-source/open-weight realtime face auto-crop, human-only background removal, a circular audio spectrum around the speaker's face or avatar, plus later-phase per-speaker effects, live captions, translated captions and dubbing). The OBS-first architecture in obs-findings.md is superseded here as the suggested build path; its model, licence and OBS-plugin evidence remains the reference for model choices and fallbacks.

**Evidence snapshot.** GitHub repo [anomalyco/isocast](https://github.com/anomalyco/isocast) at `main` commit `60d13ab971f6d2580c1b4883563867b1f676170e` (2026-12-22 08:50 -0500, "Isocast 0.0.12: agents can run a show, with history and undo"). `Cargo.toml` and `changelog/0.0.12.md` say 0.0.12; the latest GitHub Release on that date is still v0.0.11 (2026-12-19). GitHub metadata on 2026-12-22: 322 stars, 13 forks, 17 open issues, Rust. The repo was cloned and read only for this proposal; nothing from Isocast was installed or run.

**Target machine (unchanged):** Mac mini (Apple M1, 8 cores, 16 GB unified memory), macOS 27.2.1, OBS Studio 33.0.3 installed, no CUDA. Every performance figure below is from a cited document or vendor and labelled; nothing here was benchmarked on this M1. **Unmeasured** means not measured on this machine.

---

## 0. Recommendation in one page

**Use Isocast as the studio engine and build a thin, upstreamable "effects spine" inside it; use external sidecars for the language models.** Stock Isocast gives the right foundation (permissive licence, Rust/wgpu compositor, scenes as data, GPU shader filters, per-source audio mixer, multiple canvases, per-source ISO recording, virtual camera, CLI/MCP) but it does **not** ship face tracking, ML matting, spectral audio analysis, audio tap or video plugin sources today. Those are the gaps to build, not reasons to keep OBS as the foundation.

| Requirement | Isocast-native design | Stock Isocast today? | What must be built | Licence-safe models / runtime |
| --- | --- | --- | --- | --- |
| Real-time face auto-crop | Native tracked camera (or auto-crop filter): open-weight face detector + tracker + smoothing + GPU crop, publishing face state to the data store | **No** — layout, crop, masks, keyframes and WGSL shader filters exist, but no face detector and no per-frame dynamic filter parameters | Tracker worker + dynamic crop pass + state publishing | YuNet (MIT) or MediaPipe Face Detector (Apache-2.0); Rust via ONNX Runtime/`ort` or `tract` (both MIT OR Apache-2.0) |
| Human-only background removal | Native matte filter: learned person alpha mask + WGSL refinement/compositing; keep raw camera ISO clean | **No** — keys, masks and shader filters only; no person model | Matte inference (WGSL shader network or native Rust inference worker) + alpha compose/refine passes | MediaPipe SelfieSegmenter (Apache-2.0), PP-HumanSeg (Apache-2.0), MODNet (Apache-2.0); RVM is GPL-3.0-only (optional external only) |
| Circular audio spectrum around face/avatar | Native FFT bands in the audio mixer, fed to a WGSL radial visualizer source/filter; ring centre from tracker or avatar geometry | **No** — only scalar peak/RMS `levels` events (~20/s); no FFT/PCM API, no audio uniforms in Shader ABI 1, shader params are set at apply | Mixer FFT analysis + radial WGSL pass + live/uniform binding (+ optional data keys) | Native Rust (`realfft` already in Isocast's dependency tree, MIT) + WGSL |
| Independent per-speaker effects | "Speaker tracks": camera + mic + tracker + overlays + per-source video/audio filter chains, each speaker's stage as nested scene layouts per canvas | **Partial** — per-source video/audio filters, sidechain, RNNoise, masks, nested scenes, multi-canvas, ISO stems exist; multi-face tracking, active-speaker logic, diarization/separation do not | Multi-face track IDs, speaker config/director, diarization integration | As above + FluidAudio/Sortformer open diarization route; realtime multi-speaker separation remains the weak link |
| Realtime captions + translated captions | Audio tap → local ASR/VAD → commit segments → local MT → `data_set` captions rendered by data-bound text items (one key per language), or browser-page captions for rich style; extra canvases carry alternate language video | **Partial** — text bound to data keys, data store, multiple canvases and streams exist; raw audio tap, ASR/MT and rich live components are missing | Read-only PCM audio tap + ASR/MT sidecar + caption layout/template | Whisper family (MIT) / Rumble-2-Flash (Apache-2.0, Indonesian); Inworld SAVA VAD (Apache-2.0); FuseAlign (Apache-2.0); Hy-MT2/3-1.8B or OPUS-MT (Apache-2.0) |
| Dubbing into another audio track | ASR → MT → cloning TTS → new audio source; record as a separate source/ISO stem and export via NLE; live alternate-language audio needs per-canvas audio mix follow-up | **Partial** — ISO recordings on one clock and NLE export exist; TTS audio source and separate per-canvas audio mix are missing | Audio source for synthesized stream + per-canvas audio mix (already listed as a canvas follow-up upstream) | ZONOS3-Mini / Audio8-TTS-Realistic-Air (Apache-2.0, include Indonesian, zero-shot cloning); VelvetVoice (CC-BY-4.0 weights, English), Kokoro (Apache-2.0); MeanVC2 (Apache-2.0) only with fixed-voice TTS |
| "Result must appear in OBS" | Recommended: **Isocast-native primary** (record/stream/virtual camera). If OBS must remain in the chain, Isocast program/scene/source → **Isocast Virtual Camera** → OBS Video Capture Device | **Bridge exists on paper** — virtual camera target can be program/preview/scene/source/canvas; OBS 33.0.3 compatibility and latency are **unmeasured** | Validate the bridge in Phase 0; decide whether OBS is final recorder or retired from the capture/effects path | Isocast is MIT OR Apache-2.0; virtual camera is part of the release app (macOS Camera Extension) |

**Bottom line:** Isocast is the better base if we are willing to write and upstream a small amount of Rust/WGSL in an active alpha codebase. It removes the OBS plugin-ABI/GPL constraints, makes effects part of a code-first, testable setup document, and lets one tracked speaker stage drive multiple canvases, clean ISO stems, captions and virtual-camera output. It does not remove the need to build real-time vision/audio features — it makes where they live much cleaner.

---

## 1. What Isocast is, and what changes because of it

### 1.1 Evidence snapshot

| Fact | Evidence (isocast@60d13ab) |
| --- | --- |
| Licence | **MIT OR Apache-2.0** (`Cargo.toml` workspace `license`, `LICENSE-MIT`, `LICENSE-APACHE`; README says free/open source). Clean-room Rust app, not a fork of OBS, no OBS code read/copied (README FAQ). |
| Platforms | macOS 14+ on Apple silicon; Linux (Ubuntu 24.04, Debian 12); Windows x64 early preview (README, docs/obs-parity.md). The target M1/macOS 27.2.1 qualifies. |
| Engine shape | One `isocastd` engine: setup document (TOML/JSON, JSON Schema, revisions), one clock, scenes, **wgpu GPU compositor**, audio mixer, plugin host; capture via ScreenCaptureKit/AVFoundation/Core Audio; encode via VideoToolbox/AVAssetWriter/RTMP(S); app, CLI, MCP and plugins are thin JSON-RPC clients over a local socket (docs/architecture.md). |
| Setup as data | Every setup is one revisioned document; plan/apply patch by stable ids; history and undo; app, CLI and MCP share one method table; OpenRPC spec; agents get built-in MCP tools (`overview`, `apply`, `snapshot`, `history`, `search`, `call`, `run`) (docs/architecture.md, docs/agents.md). |
| Scene features | Nested scenes, layout (flex/grid/absolute), crop/fit/align, transform, blend, filters, masks (shape/gradient/source, animated), keyframes, transitions, studio mode, projectors/multiview, multiple canvases (docs/scenes.md, docs/obs-parity.md, docs/setup-reference.md). |
| Video filters / shaders | Built-in filters plus **WGSL Shader ABI 1** in main code: `FilterKind::Shader` with `file`, `params`, `feedback`; filter and transition shaders with `time`/`frame` globals, reflected `Params` struct, `prev` feedback texture, naga validation, 4,096-iteration loop guard, background compilation and GPU budget rules (crates/isocast-protocol/src/filter.rs, crates/isocast-engine/src/shader.rs, crates/isocast-engine/src/filter.rs, docs/scenes-as-code.md §5.3). `docs/scenes.md` still calls WGSL effects "not built yet" — the code is ahead of that page; verify in the chosen build. |
| Audio mixer / filters | 48 kHz mixer, per-source filters (gain, noise gate, RNNoise noise suppression, compressor with sidechain, limiter, expander, upward compressor, 3-band EQ, polarity) and **WebAssembly audio filters** (wasm32-wasip2 components, 10 ms blocks, optional sidechain, 64 MB memory, fuel budget; any language that targets the component model) (docs/obs-parity.md, docs/plugins.md, wit/plugin.wit, crates/isocast-engine/src/wasm.rs). |
| Live audio observation | Clients and plugins can `watch` `levels` events (~20/s) containing per-source `peak_db`/`rms_db` (plus L/R for the program mix), and events/types expose `data_changed` etc.; there is no spectral-band or raw PCM stream API (crates/isocast-protocol/src/api.rs, docs/plugins.md). |
| Plugin tiers today | **Process plugins** (any language; JSON-RPC to a scoped socket; macOS Seatbelt sandbox; method/data/network/files/recordings grants; no camera or microphone access; no video-frame injection) and **WebAssembly audio filters**. WGSL plugin filters, WebAssembly video sources, plugin nodes/feeds, TSX/live components and process pixel rings are designed but not built (docs/plugins.md "There are two tiers today" and "Coming"; docs/scenes-as-code.md; docs/coming.md). |
| Shared frames | Native zero-copy frame hand-out: `IOSurface` rings over Mach on macOS (D3D12 shared textures on Windows), 2–8 slots, up to 60 fps, target `program`, `preview`, `vertical-program`, `scene:ID` or a video source id; source frames can be requested `filtered` (docs/shared-frames.md, crates/isocast-protocol/src/api.rs). This is **outbound only**; there is no stock API to write an external process's frames back into a source. |
| Canvases and outputs | Main canvas + `[vertical]` + extra `[[canvases]]`, each with own size/fps/scenes layouts/stream destinations/recording settings (README says up to eight besides main; docs/streaming.md says up to seven plus vertical — wording differs, count not relied on here). Every source can be ISO-recorded on one clock; `recording.iso.filtered` opts into filtered ISO; NLE export for Final Cut/Premiere/Resolve/OpenTimelineIO without re-encode (README, docs/obs-parity.md). |
| Virtual camera | `virtual_camera.target` = `program`, `preview`, `scene`, `source`, `vertical` or an extra canvas; advertised 1920×1080, 1280×720, 2560×1440, 3840×2160, 1080×1920, 720×1280; release app embeds the signed macOS Camera Extension (docs/virtual-camera.md, docs/streaming.md). Docs note actual camera-app compatibility and consumer-held surface lifetime still need installed qualification. |
| OBS relationship | Imports OBS scene collections/profiles and maps supported sources/filters; serves obs-websocket v5 (off by default) so OBS remotes/scripts work. It does **not** run OBS plugins today; "Run real OBS plugins: OBS filters and sources in a helper process" is listed under **Ideas** in docs/coming.md. |
| Browser sources | Local page or URL rendered offscreen by WebKit (macOS, one `WKWebView` per source), transparent background, optional isolated page audio (`control_audio`, default true) captured into the mixer (docs/browser-sources.md). Measured in Isocast's own tests on an M2 at 1920×1080@30: ~40% of one core total across all processes (docs table total 40.27%; `isocastd` 17.36%, WebContent 5.89%, WebKit.GPU 16.72% plus other helpers), about the same total at 320×180 (~40%) — a serious budget item on an M1 that is also running ML. |
| Benchmarks (vendor, not ours) | Isocast vs OBS 32.2.2 synthetic scenes on base M2: 1080p60 program 27.8% vs 67.6% CPU, 88 MiB vs 630 MiB physical footprint; on M4 Max 1080p60 26.6% vs 58.5%, 278 vs 1158 MiB (docs/benchmarks.md, 2026-10-13, median of 4 interleaved runs, synthetic clips; OBS default OpenGL renderer, OBS Metal renderer not compared). No M1 numbers. |
| Shared-frame latency (vendor) | M5 Max release build, 2026-10-12: source frame → client 3.2 ms median / 6.8 ms p99; program frame → client 20.3 ms median (docs/shared-frames.md). No M1 numbers. |

### 1.2 What this unlocks (alternative possibilities compared with the OBS-first plan)

| Unlock | Why it matters for these effects |
| --- | --- |
| **Permissive, clean Rust engine can be extended natively and upstreamed** | The OBS route needed GPL-compatible plugins or an external compositor via Syphon. Isocast is MIT/Apache-2.0; adding a built-in filter or source kind is a small, documented Rust change ("Adding a source kind"/"Adding a filter" in docs/obs-parity.md) and keeps the whole stack under permissive licences. |
| **Scene document = testable program, not UI state** | A "Speaker Stage" can be a setup document that defines sources, filter chains, nested scenes, layouts for 16:9/9:16, captions and outputs. Agents, CLI and tests can plan, apply, snapshot, diff and undo it. High-frequency runtime values (tracker, audio) should stay in engine state/data store, not setup applies. |
| **GPU-native ML inside the compositor is realistic** | wgpu compositor and WGSL filter/transition pipeline are already built in; a segmentation network such as MediaPipe SelfieSegmenter can be implemented as bounded WGSL passes with zero CPU readback (the same general idea as obs-backgroundremoval 2.0's shader network, but as a clean-room Isocast filter), or run in a native Rust inference worker and compose the mask on GPU. No ONNX runtime is mandatory for the smallest model. |
| **Sample-accurate audio reactivity without OBS plugins or a browser workaround** | The mixer already runs on the session clock at 48 kHz. FFT bands per source/program can be computed there and handed to the compositor as uniforms each tick. That gives a ring tied to the exact speaker source, with no duplicate mic capture, no WebSocket, and no 40%-CPU WebKit source. |
| **Data-bound live overlays and captions are a first-class mechanism** | The data store + `data = "key"` text binding is already built for live values; simple captions/stage labels cost almost nothing compared with a browser source. Browser sources remain available only for rich animated overlays. |
| **One stage → many canvases, streams and clean stems** | A tracked speaker stage can have arrangements on multiple canvases (landscape stream, vertical Shorts/TikTok, square) from one set of sources. Raw camera/mic ISO files can stay unfiltered, while the program shows crop/matte/ring; ISO files and NLE export give aligned per-speaker/dub stems on one clock. |
| **External AI sidecars fit the engine's permission model** | The mixer and shared-surface architecture make a native read-only **audio tap** and (later) a permissioned process video-source ring natural extensions. ASR/MT/TTS can run out-of-process in any language under explicit grants, with crash containment, while the compositor stays real-time. |
| **OBS compatibility can be a bridge, not a dependency** | Isocast's virtual camera can expose a program, scene or single source to OBS as a camera; obs-websocket and OBS scene import let existing OBS control tools/layouts come along. If "must appear in OBS" is a hard rule, this bridge preserves it without making OBS the effects engine. |
| **Agent-native operations** | Built-in MCP/CLI and setup history mean the same project can be driven/verified by coding agents: apply a patch, get scene snapshots, benchmark variants, restore versions. An OpenCode skill is still useful for house rules/presets, but it is no longer the only control plane. |
| **Optional future reuse of OBS's plugin ecosystem** | docs/coming.md lists a future idea to run real OBS plugins in a helper process. If that ships, ProMatte/obs-backgroundremoval/waveform/audio-wave could become stopgaps. Today it is only an idea and should not be a dependency. |

### 1.3 What Isocast does **not** give us out of the box

- No face detection/tracking, no person matting, no background inference, no audio spectrum/FFT API, no audio-reactive shader inputs, no raw PCM tap for external ASR, no built-in captions/translation/TTS.
- No stock way for a process or WASM plugin to **produce camera/video frames** into a scene (WASM video sources and process node pixel rings are designed, not built). Process plugins also cannot open the camera or microphone; they can only call granted engine methods and read granted data/events.
- Built-in WGSL shader filter params are static at apply time and receive only `size`, `texel`, `time`, `frame`, `progress`, `Params` and `prev`; they are not bound to data keys, audio or tracker values (crates/isocast-engine/src/filter.rs, shader.rs; `animate_changes` rejects `params` in crates/isocast-protocol/src/animation.rs tests).
- No separate audio mix per canvas (docs/coming.md lists it as a canvas follow-up); current docs say every canvas uses the main program's audio sources with scene-following sources following each canvas's visible scene tree (docs/setup-reference.md, docs/streaming.md). This limits a live alternate-language audio track.
- Alpha maturity: rapid releases (0.0.9 Oct 25 → 0.0.11 Dec 19 → 0.0.12 on main Dec 22), docs/code drift (see §1.1), small ecosystem, no OBS plugin compatibility, Windows preview unsigned, virtual camera compatibility qualification noted in docs.
- Not measured on this M1: engine baseline, ML inference, combined effects, OBS bridge, audio tap latency, ASR/MT/TTS realtime latency.

---

## 2. Where the result appears: Isocast-native vs OBS bridge

The original requirement says the result must appear in OBS but need not be an OBS plugin. With Isocast as the base there are two honest readings; the proposal keeps both possible and recommends testing the bridge before committing.

| Mode | Chain | Advantages | Costs / risks | Verdict |
| --- | --- | --- | --- | --- |
| **A. Isocast-native** | Camera/mic → Isocast + native effects → program/multi-canvas → record, RTMP(S) stream, virtual camera, NLE export | Best latency/sync, one clock, all effects native and testable, ISO stems, no OBS plugin constraints | OBS is no longer the recorder; Isocast is alpha; app UI less mature than OBS | **Recommended primary** |
| **B. Isocast in front of OBS** | Isocast program/scene/source → Isocast Virtual Camera (macOS Camera Extension) → OBS `Video Capture Device` → OBS records/streams | Satisfies "appear in OBS"; all effects/compositing live in Isocast; OBS keeps overlays/alerts/Stream Deck if wanted | Extra camera-extension hop; needs installed qualification; advertised formats include 1080p/720p/1440p/4K + vertical, but **OBS 33.0.3 compatibility, colour, crop and latency are unmeasured** | **Bridge if OBS is mandatory**; validate in Phase 0 |
| **C. OBS in front of Isocast (migration)** | Existing OBS setup with OBS plugins → OBS Virtual Camera → Isocast camera source → Isocast layouts/captions/multi-canvas | Keeps working OBS plugins while moving layout/automation/captions to Isocast | Duplicate capture/encode; OBS virtual camera visibility in Isocast unverified; still relies on old OBS plugins for core effects | Transitional only |
| **D. OBS plugins inside Isocast** | Isocast helper process running OBS filters/sources | Could reuse ProMatte, obs-backgroundremoval, waveform, audio-wave, face tracker | Listed only as an **Idea** in docs/coming.md; not built, no timeline, unknown performance/licence containment | Watchlist; not a plan dependency |
| **E. Stock Isocast + external/browser hacks** | Browser overlay + separate sidecar/BlackHole audio etc. | No engine changes | No face/matte; browser source measured ~40% CPU at 1080p30 on M2; process plugins can't open camera/mic or inject video | Demo only; not sufficient |

If OBS must remain the final output, Mode B is the cleanest bridge and should be tested before any native code: start Isocast Virtual Camera on a processed scene/source and verify OBS 33.0.3 enumerates it, gets the expected format, and holds sync over 10–15 minutes. If that fails, either fix the bridge upstream or treat Isocast as an R&D testbed while keeping OBS as host (with the old Findings restrictions).

---

## 3. Proposed architecture

```text
                      ┌────────────────────────────── isocastd (Rust, wgpu/Metal) ──────────────────────────────┐
 Camera ──capture──▶  │  FrameSlot ─▶ native effect spine (new, MIT/Apache, upstreamable)                       │
 Mic ────CoreAudio──▶  │    ├─ tracker worker: YuNet / MediaPipe face detector (reduced rate, latest-frame-wins) │
                       │    ├─ matte worker / WGSL network: MediaPipe Selfie / PP-HumanSeg / MODNet mask        │
                       │    ├─ mixer FFT: 32–64 log bands + peak/rms per source/program (realfft in tree)       │
                       │    └─ WGSL passes: dynamic crop, matte refine/composite, radial spectrum, masks          │
                       │                                                                                         │
                       │  Compiled scene from setup document:                                                    │
                       │    Speaker Stage scenes (nested): camera+matte+crop, avatar fallback, ring, captions    │
                       │    Layouts per canvas: 16:9 main, 9:16 vertical, square …                               │
                       │                                                                                         │
                       │  Mixer: per-source audio filters (built-in RNNoise/gate, WASM, native VAD/isolator)      │
                       │         sidechain, per-source ISO stems, program mix                                     │
                       └───────────┬─────────────────────────────┬──────────────────────────────┬────────────────┘
                                   │                             │                              │
                         program + extra canvases      ISO files + session.json          virtual camera
                         RTMP(S) destinations          NLE export (one clock)           → OBS / Zoom / Meet
                                   │
    Local sidecars (separate processes, explicit grants):
      audio tap (new) ─▶ VAD/ASR (Whisper / Rumble-2-Flash) ─▶ MT (Hy-MT2/3-1.8B / OPUS-MT)
                             └─▶ data_set("caption.<lang>") ─▶ data-bound text items (stock) or browser overlay
                             └─▶ TTS (ZONOS3-Mini / Audio8 / VelvetVoice) ─▶ new audio source (native) ─▶ dub stem
```

### 3.1 Native "effects spine" (proposed additions to Isocast)

All of these fit existing extension points: settings structs + validation + JSON Schema in `isocast-protocol`, built-in passes/opener logic in `isocast-engine`, and documented recipes in docs/obs-parity.md. They inherit CLI, MCP, OpenRPC, history and tests from the one method table.

| Addition | What it provides | Where it fits | Why native rather than plugin |
| --- | --- | --- | --- |
| **Live uniforms / data-bound filter state** | Named filter/shader params read each tick from engine state (tracker bbox, audio bands, data keys) without re-applying the setup | `shader.rs`/`filter.rs` dynamic uniform path; protocol param binding | Stock status: shader params are static; applying a setup 10–15×/s would churn history and layout. Keep setup stable, feed runtime state. |
| **Audio analysis bus** | Per-source and program FFT bands (e.g. 64 log-spaced bands 40 Hz–16 kHz, Hann-windowed, attack/decay smoothed), peak/RMS, session timestamps; choose audio source by id | `record/mix.rs` + new `spectrum.rs`; data keys throttled (e.g. ≤20/s) and uniform buffer per tick | `realfft` 3.5.0/`rustfft` 6.4.1 are already in `Cargo.lock`; no duplicate mic capture; sample-accurate with video |
| **`spectrum` source / `radial_spectrum` WGSL filter** | Transparent radial bar spectrum with inner hole, bar count/width/height, glow, palette; strict square geometry; reads analysis bus | New source kind or built-in filter; WGSL pass in `filter.rs`; settings in protocol | No stock visualizer; reusable per speaker; optional Shader ABI extension with audio bands for custom shaders |
| **Tracked camera / auto-crop** | Open-weight face detection at reduced rate (e.g. every 3–6 frames, 320–640 px long edge), tracking between detections, One-Euro/EMA smoothing with deadband/hysteresis, GPU crop; publishes face centre, bbox, confidence, track id | New source kind (or filter on camera) + `vision.rs` worker; per-frame uniform crop | Process plugins cannot open camera/inject video; dynamic crop must update per tick; keeps everything on the compositor clock |
| **Matte filter** | Learned person mask + GPU refinement (edge-aware upsample, temporal stabilisation, feather/decontaminate) → premultiplied RGBA; background layers underneath; raw ISO stays unfiltered by default | Built-in filter in `filter.rs` (+ inference worker) | Existing key/mask filters are not human-aware; native filter composes with existing masks, scenes, transitions, filtered-ISO opt-in |
| **Audio tap + sidecar bridge** | Read-only PCM stream per source/program on a local socket/shared ring with host-clock timestamps; explicit plugin permission or method | New protocol method + mixer subscriber; process-plugin permission `audio_tap` (proposed) | ASR/TTS sidecars need audio; sandboxed plugins can't open mic; avoids BlackHole/second capture |
| **Stream audio source** (or WASM source with network) | Lets synthesized/TTS audio enter the mixer as a normal source with its own fader/filters/ISO | New native source kind first; future WASM source tier | Stock browser page audio works only as a heavy workaround; dub needs a clean source |
| **Per-canvas audio mix** | Separate audio program per canvas/destination so original-language and dubbed-language outputs can stream simultaneously | Canvas follow-up already listed in docs/coming.md | Not stock; needed only for live alternate-language audio, not for recorded/post dubbing |

**What stays raw:** apply crop/matte/ring to program/scene filters, not to the raw camera ISO by default (`recording.iso.filtered` is off unless requested). That preserves a clean camera file for editors and lets the post pipeline re-frame; the program and streams show the processed stage.

---

## 4. Effect-by-effect design

### 4.1 Real-time auto-crop around the speaker's face

**Stock gap.** Isocast has `camera` sources, scene item `crop`, `fit: "cover"`, transform, keyframes, masks and WGSL filters, but no face detector and no dynamic filter parameters. A static crop is trivial; a face-following crop needs a new native tracker path.

**Proposed design.**
1. **Detector/tracker (new `vision.rs` worker):** run YuNet (MIT, ONNX, boxes + 5 landmarks, dynamic input) or a MediaPipe face model (Apache-2.0) at 320–640 px long edge every 3–6 frames, with one in-flight frame and latest-frame-wins. Between detections, interpolate/track the box; keep a `face_found`, bbox in source coordinates, confidence and track id.
2. **Smoothing & fallback:** One-Euro or exponential smoothing on crop centre and scale; deadband/hysteresis to avoid micro-jitter; hold the last face for 0.3–1 s on loss, then crossfade the stage to the avatar layout (keyframes/show-hide transitions or a scene switch) and reset the crop when the face returns. This is UI state driven by tracker data, not a detector feature.
3. **GPU crop:** a new tracked source/filter applies a per-frame affine crop in the compositor (scale/translate on the source's GPU picture), so there is no CPU pixel copy and no scene re-layout. Publish normalized face centre/bbox/radius to the data store for the ring and overlay; the tracking updates never alter the setup document/revision history.
4. **Multi-canvas and ring centre:** one tracked source feeds the main 16:9 stage and vertical 9:16 arrangement; each arrangement can have its own crop bias/scale around the same face centre. The ring centres on the current face box (or fixed centre of the cropped stage if the crop is always centred).

**Model choices (unchanged from FINDINGS §2.2).**

| Model | Licence | Role |
| --- | --- | --- |
| YuNet (OpenCV Zoo) | MIT (code + model) | **Default**: tiny, boxes + 5 landmarks, dynamic input; enough for crop centre/radius and ring centre |
| MediaPipe Face Detector (BlazeFace) | Apache-2.0 | Alternative when Google's supported model family is preferred; boxes + 6 keypoints |
| MediaPipe Face Landmarker | Apache-2.0 | Optional if tight ellipse/roll/landmark-driven avatar bounds are needed; heavier |
| Apple Vision | Proprietary framework/models | **Excluded** under open-weight rule (used by Face-Tracker-for-Mac and others) |
| InsightFace SCRFD / dlib 68-point | Weights non-commercial | **Excluded** |

**Integration routes compared.**

| Route | How | Fit |
| --- | --- | --- |
| **Native tracked source/filter (recommended)** | Fork/upstream Rust module in `isocast-engine` + protocol settings + schema | Cleanest, GPU-resident, sample-accurate state, inherits CLI/MCP/schema/tests; requires Rust work |
| Tracker process patching setup | Sidecar reads frames via `shared_frames` (source target), runs tracker, calls `apply` to change crop/shader params 10–15×/s | No stock frame injection needed, but setup re-apply/history churn, layout/scene rebuild per update, higher latency; **not recommended** without a live-uniform/data-binding extension |
| Future process video source ring (design 5.7) | External process draws into IOSurface ring handed by daemon | Great for ML experiments/any language, but not built today |
| External virtual-camera sandwich | Isocast captures camera → external app matte/crop → virtual camera → Isocast camera source | Extra capture/extension/latency; useful only as a stopgap/OBS bridge |
| OBS face plugin via Isocast helper | Reuse stef1949 face tracker in OBS if OBS stays upstream | Only Mode C/D; not a native Isocast solution |

**Status:** all M1 accuracy, latency, stability and CPU/GPU cost are **unmeasured**; Phase 0 only measures stock Isocast, Phase 2 measures tracking.

### 4.2 Human-only background removal

**Stock gap.** Isocast has chroma/luma/color key, shape/gradient/source masks and WGSL shader filters; no person segmentation model and no video-frame plugin injection. The process plugin sandbox explicitly cannot open cameras/microphones.

**Proposed design.** Add a native built-in **`matte` filter** whose output is premultiplied RGBA (the person with soft alpha). It composes with every existing layer: put a color/image/video/slide-show/browser source underneath, or use masks and scene transitions; keep the raw camera ISO untouched. The filter has two viable implementations:

| Implementation | How it works | Pros | Cons / effort |
| --- | --- | --- | --- |
| **A. WGSL shader network** (recommended first for single presenter) | Port the small MediaPipe SelfieSegmenter network (256×144) into Isocast built-in multi-pass WGSL (the same class of approach as obs-backgroundremoval 2.0's hand-written OBS pixel-shader implementation, written clean-room under Isocast's licence) + WGSL guided/edge-aware upsample and temporal blend | No inference runtime dependency, no CPU readback, fully permissive weights/code, portable across wgpu backends, fits Isocast's existing shader/pass architecture | Need to implement/verify conv/depthwise/etc. passes and weights upload; MediaPipe landscape is portrait/single-person; PP-HumanSeg/MODNet larger |
| **B. Native Rust inference worker** | `ort` (ONNX Runtime, MIT) or `tract` (MIT/Apache-2.0) or Burn wgpu backend in a worker thread; latest-frame-wins; mask uploaded to GPU; WGSL refine/composite | Multi-model choice (MediaPipe, PP-HumanSeg, MODNet), faster to prototype; CPU execution may cost milliseconds/thread | New native dependency and model packaging; performance/memory unmeasured on M1; GPU via wgpu/CoreML EP optional |
| **C. Future process video source ring** | External Rust/Python/Swift process reads IOSurface frames, runs model with Metal/PyTorch MPS, writes mask/frames back into an Isocast source ring (design 5.7, not built) | Best model experimentation, crash isolation, any runtime; upstream design already sketched | Blocked on unbuilt Isocast feature; shared-frames today is outbound only |
| **D. Bridge to existing OBS matting** | ProMatte 1.0.3 or obs-backgroundremoval 2.0.0-beta.2 inside OBS (Mode C), or future OBS-plugin helper (Mode D) | Immediate mature-ish open-source results if OBS stays in chain | Only in OBS bridge modes; no native Isocast path; GPL plugin code; still requires OBS |

**Model shortlist (details and exclusions in FINDINGS §3.2).**

| Model | Licence | When to use |
| --- | --- | --- |
| MediaPipe SelfieSegmenter (landscape 256×144, ~244 KB) | Apache-2.0 | **Default single-presenter matte**; binary person/background; tiny and video-call oriented |
| MediaPipe SelfieMulticlass (256×256) | Apache-2.0 | When classes (hair, skin, clothes, accessories) or multi-person handling matter; heavier (Pixel 6 vendor figures 218 ms CPU / 71 ms GPU per FINDINGS) |
| PP-HumanSeg V2-Lite general (192×192) / portrait (256×144) | Apache-2.0 | **Best "human-only" alternative** for wider/multi-person scenes; OpenCV Zoo ONNX port available; unmeasured on M1 |
| MODNet | Apache-2.0 (code/models) | Soft portrait matting fallback for one speaker; older (2022), speed unmeasured |
| RVM MobileNetV3 / ResNet50 | GPL-3.0-only (code + weights) | Strongest open video matting family on paper but GPL-3.0-only; keep out of the MIT/Apache core, optional external component only |
| Mirage, Xiaomi-Lens-0 | Apache-2.0 | **Not replacements** — generative/coarse masks or CUDA-only image model, no soft alpha/temporal state (FINDINGS §3.4) |
| BRIA RMBG, BiRefNet-V2/withoutBG/SAM 3, Apple Vision, NVIDIA | non-commercial/gated/proprietary | **Excluded** under the strict rule |

**Background replacement without extra model code:** the matte filter outputs alpha; Isocast's existing color/image/media/browser sources and masks underneath provide replacement, blur/dim via a duplicate layer or shader pass, and per-scene backgrounds. No OBS "virtual green screen" plugin needed. If the user wants a "human-only" guarantee in wide shots, start with PP-HumanSeg general; MediaPipe landscape can include other prominent people and is single-portrait oriented.

**Performance caveat (not a benchmark on this M1):** obs-backgroundremoval's own outside-OBS test applet measured 5.6–7.4 ms/frame at 30 fps on an M1 Max with a 1552×1552 camera (third-party PR cited in FINDINGS §3.1); ProMatte has no live-camera M1 benchmark. Isocast's own matte cost is **unmeasured** until Phase 3. Use Isocast's existing fail-safe pattern (bypass with a warning; never stop program/ISO) for inference stalls.

### 4.3 Circular audio spectrum around the face or avatar

**Stock gap.** Stock Isocast exposes only about 20 scalar `levels` events per second (peak/RMS) via `watch`; Shader ABI 1 filters get only `size`, `texel`, `time`, `frame`, `progress`, static `Params` and `prev`. There is no FFT, no audio-band uniform and no stock visualizer. Browser sources can draw a page, but on M2 Isocast measured ~40% of one core total for a 1080p30 browser source (docs/browser-sources.md), and feeding live mic audio into a page still needs a workaround.

**Proposed design.**
1. **Mixer FFT analysis:** in the engine's 48 kHz audio mixer, analyze selected sources (e.g. speaker mic or program mix) with a Hann-windowed FFT, grouping bins into 64 log-spaced bands (e.g. 40 Hz–16 kHz) with smoothing/decay per band. The existing tree already includes `realfft`/`rustfft`. Output: 64 band levels + peak/RMS + timestamp per source, at canvas tick rate.
2. **Shader/visual delivery:**
   - Native **`spectrum` source** (or built-in `radial_spectrum` filter) draws a transparent square radial visualizer: 24–96 bars, inner hole, bar width/height, glow, palette; geometry chosen so it surrounds a face crop or avatar without covering the face (ring item over/under the speaker, or avatar image on top with the ring behind).
   - Optional Shader ABI addition: expose the band buffer as a uniform to custom WGSL filters so designers can write their own ring/pulse effects; until then a built-in filter source is enough for the product.
   - Publish the same bands to data keys (throttled, e.g. ≤20/s) so agents, tests and browser overlays can read them without touching the render path.
3. **Geometry and sync:** the ring item is driven by the same tick and audio clock as the speaker, so there is no WebSocket/JS delay. For face mode, centre it on the tracked bbox centre / radius (or on the fixed centre of the auto-cropped stage); for avatar mode, use a square avatar with a circle shape mask / radius and place the ring around it. On face loss, crossfade to the avatar stage (same nested scene layout), keeping the ring anchored to the avatar perimeter. Per-speaker rings read each speaker source's FFT (no duplicate capture). Optional loudness gating lets only the active speaker's ring glow, using the same per-source band/RMS data.
4. **Parameters:** inner radius/hole, bar count, spike width/height, rotation, glow, attack/decay, frequency focus, mirroring, colours; all stored in the setup document so looks are reproducible/agent-editable.

**Alternative routes compared.**

| Route | Fit |
| --- | --- |
| **Native FFT + WGSL radial pass (recommended)** | Best sync, zero duplicate capture, no browser/WebSocket cost, per-source/per-speaker; requires one small engine feature (analysis bus + visual) |
| **Native FFT → browser overlay** | Use native bands for correctness, browser source only for fancy styling/HTML animation; measured browser source cost on M2 (~40% CPU at 1080p30) is the tradeoff; good as an optional customization path, not default |
| **Stock browser overlay + external WebSocket/FFT** | Works conceptually today for a demo if a sidecar captures audio (e.g. virtual loopback device) and serves bands; no mic permission in Isocast browser source documented; adds capture duplication and WebKit CPU; **unmeasured** |
| **OBS waveform 1.9.1 / audio-wave 3.1.0 in OBS Mode C** | Mature native OBS visualizers if OBS stays upstream; GPL plugins and not in Isocast; waveform has radial layout + deadzone; audio-wave Radial Spikes has inner-hole formula and 64 bands (FINDINGS §4) |
| **External visualizer app → virtual camera** | Separate window/Syphon-like pipeline, extra capture/latency; no face awareness; avoid as core |

**Status:** FFT latency, visual smoothness, CPU/GPU cost and audio/video drift on M1 are **unmeasured**; stock browser-source cost above is a vendor measurement on M2, not our M1.

### 4.4 Independent per-speaker effects

Reframe "per-speaker effects" as a **Speaker Track** — one identity that owns a camera (or avatar), a microphone/audio input, tracker id(s), overlays, filter chains and outputs.

| Capability | Stock Isocast | Proposed addition |
| --- | --- | --- |
| Per-speaker video effects | Per-source filter chains (built-in + WGSL shader) on each camera source; nested scenes; per-canvas arrangements | Native tracked/matte filters per speaker; tracker IDs; consistent crop/ring state |
| Per-speaker audio | Multiple audio sources; per-source built-in filters (RNNoise, gate, EQ, compressor with sidechain), WASM audio filters, faders/mute/monitor; sidechain_source for ducking | Native audio analysis per source; optional VAD/voice-isolator stage; per-speaker FFT; audio tap to sidecar |
| Active speaker / layout | Manual scene switches, studio mode, keyframes, data-bound labels; no diarization or face-voice binding | Speaker director: maintain explicit speaker definitions first (source↔mic↔face), then auto active-speaker switching via diarization/face tracks; update layouts/data at low rate, not per-frame |
| Multiple canvases | Vertical + extra canvases with own layouts/scenes/streams/recordings | Per-speaker stage reused in 16:9 and 9:16 arrangements; one speaker highlighted on main, grid on vertical, etc. |
| Clean recordings | One ISO file per source on one clock with own audio; NLE export | Per-speaker ISO camera + mic + dub stems; effects only in program or opt-in filtered ISO |
| Separation of overlapping speech | Built-in RNNoise/gate clean noise, not multi-speaker separation | Inworld Voice Isolator (Apache-2.0, 58M causal streaming, 20 ms lookahead, 48 kHz, voice vs background, **not** a speaker selector) as pre-clean; diarization via open FluidAudio + Nemotron-3/Streaming Sortformer; FastDialogueSidon (Apache-2.0) is offline two-speaker, 6 languages no Indonesian, no documented Mac path; `who` is source-available (excluded strict). **Realtime multi-speaker separation remains unresolved**; use separate mics/inputs where possible. |

**Approach to speaker independence.** Start with explicit setup: each speaker gets an id, `camera` source, `microphone`/interface channel source, and one nested/template stage. Per-speaker effects are just filters on that speaker's sources plus the ring reading that mic's FFT; no automatic diarization is required for the MVP. Add automatic face track IDs for multi-face camera scenes, then diarization/active-speaker selection as a separate phase. This keeps the hard unsolved problem (overlapping speakers sharing one mic) out of the critical path; when it is needed, pair each speaker with a dedicated mic/input. Isocast's microphone source supports selecting input channels from an audio interface (docs/setup-reference.md), though opening the same device in multiple sources is **unverified**.

**Sidechain and effects:** Isocast already supports a sidechain source on audio filters (compressor and WASM plugins) — useful for music ducking and for ducking non-active speakers' beds. Its WASM audio filter tier is a good sandbox for custom DSP (VAD, gate, small spectral filters) because it runs inline with 10 ms blocks and bypasses on failure, but it cannot do heavy models or emit data (host only exposes `data-get`); native filters or external sidecars remain for models.

### 4.5 Live captions, translated captions, and dubbing into another audio track

**Stock pieces.**
- **Data store + bound text:** JSON keys via CLI/MCP/JSON-RPC, atomic multi-key `data_set`, events coalesced to ≤20/s, optional persistence, and text content items with `data = "key"` re-rendered when the key changes (docs/scenes.md, docs/setup-reference.md, crates/isocast-engine/src/data.rs). This is a low-overhead caption path.
- **Scenes/canvases:** text styles, layout, transitions, nested scenes, extra canvases with their own stream destinations; one language can live on the main canvas and another on a secondary canvas.
- **Recording:** ISO files per source with their own sound, session manifest on one clock, NLE export. Good for post-production dub stems.
- **Process plugins:** can be granted `data_write`, `watch`, specific methods, network on/off; useful packaging for a sidecar that writes captions/data. They cannot open the mic (hence the audio tap need).

**Missing stock pieces.**
- No raw PCM/audio stream API for a process; only scalar `levels` events. ASR/TTS sidecars cannot listen through the sandbox.
- No built-in ASR/MT/TTS models or caption pipeline; TSX/live components/feeds are design-only.
- No native synthesized/streaming audio source; browser page audio capture exists but requires a browser source and its measured CPU cost; generated media files are not live.
- No separate audio mix per canvas (docs/coming.md follow-up) and streaming audio is shared via the program mix; a live alternate-language audio stream is therefore not stock.
- No built-in word-level karaoke animation; browser overlay or multiple text items needed for rich styling.

**Proposed pipeline.**

| Stage | Open-weight candidates | Licence/status | Isocast hook |
| --- | --- | --- | --- |
| Audio input / clean-up | Built-in RNNoise/noise gate; optional Inworld Voice Isolator (Apache-2.0, 58M causal streaming, 20 ms lookahead; voice vs background only) | Apache-2.0 / stock built-in | Audio tap per speaker/program; optional native/WASM pre-filter |
| VAD / turn-taking | Silero VAD (open); Inworld SAVA (Apache-2.0, streaming semantic VAD + end-of-turn, 40 ms outputs; vendor claim 3.8 ms per frame on M3 Max CPU) | Open / Apache-2.0 | Sidecar reads audio tap; outputs speech-start/end events used to commit caption segments and TTS chunks |
| ASR + word timing | Whisper family via whisper.cpp/MLX/faster-whisper (MIT) — safe Indonesian coverage; **Rumble-2-Flash** (Apache-2.0, 0.5B, 45 languages incl. Indonesian, not tagged streaming, no MLX/ONNX/CoreML listed); FuseAlign (Apache-2.0, 73-language forced aligner, Q8 GGUF ~0.51 GB) for word timings | MIT/Apache-2.0; unmeasured on M1 | Sidecar; write committed caption text + timing to data keys |
| Translation | Hy-MT2-1.8B or Hy-MT3-1.8B (Apache-2.0; Hy-MT2-1.8B measured chrF 64.35 and 1.00 s/segment on the earlier survey machine); OPUS-MT en↔id (Apache-2.0, 0.18–0.35 s/segment measured); quickmt 185M (CC-BY-4.0) | Commercial-safe; **NLLB / Seamless excluded** (CC-BY-NC-4.0) | Sidecar; translate committed segments only (avoid partial-word flicker); write `caption.id`/`caption.en` keys |
| Caption display | Stock data-bound text items (low cost) or browser page for rich animation; one text source per language/canvas | Stock | `data = "caption.en"` / `data = "caption.id"`; multi-canvas for separate language video streams; styling via setup |
| Dubbing TTS | **Indonesian target:** ZONOS3-Mini (Apache-2.0, 100M active, 43 languages incl. Indonesian, zero-shot cloning, streaming 44.1 kHz, vendor real-time claim), Audio8-TTS-Realistic-Air (Apache-2.0, 0.6B, 23 languages incl. Indonesian, zero-shot cloning, GGUF/llama.cpp streaming). **English target:** VelvetVoice (CC-BY-4.0 weights, Apache-2.0 code, English-only, 1-step flow matching, cloning; vendor claims 2–20× realtime CPU), Kokoro-82M (Apache-2.0, fixed voices), Chatterbox (MIT, cloning, MPS unstable per FINDINGS). **Voice conversion fallback:** MeanVC2 (Apache-2.0, streaming zero-shot conversion) only after fixed-voice TTS. Ming-3.0-tts and Kokoro lack Indonesian. | Open weights; unmeasured Indonesian quality/latency on M1; cloning requires speaker consent | Sidecar synthesizes segment audio → new native stream-audio source (proposed) or page-audio workaround → separate dub ISO/NLE stem. Per-canvas audio mix needed for live alternate-language audio |
| Post-production dubbing | Same TTS/MT chain offline; use recorded ISO speaker mic files and NLE export | Stock ISO/NLE + sidecars | Clean, more reliable than live; recommended first deliverable for dubbing |

**Operating policy for captions/dubbing:**
- Update captions at committed sentence/clause boundaries (VAD/turn-taking), not on every ASR partial, to avoid flicker; keep the previous caption visible until the new committed one arrives.
- Data keys are the contract between sidecar and scene: e.g. `caption.en`, `caption.id`, `speaker.active`, `caption.segment`, plus optional `audio.dub.ready`; each key/value is JSON ≤64 KB and data events are coalesced to ≤20/s (a caption update is well within that).
- Use Isocast text items for normal captions; reserve a browser source for karaoke/word-highlight/rich animation, fed by the sidecar over loopback WebSocket, and remember the measured browser-source CPU cost on M2 (~40% of one core at 1080p30).
- Separate canvases can show original vs translated captions and stream to different destinations; keep in mind all canvases currently share the program audio setup and video destinations share audio settings, so a **live** translated audio track is blocked on the separate-audio-mix follow-up. Recording original mic and synthesized dub as separate ISO/stems + NLE export works today once an audio source exists.
- All chain latency (VAD+ASR+MT+TTS) and naturalness on the M1 are **unmeasured**; do not promise sub-second live dubbing before Phase 5 measurements. Post-production dubbing with the same open models is the lower-risk first milestone.

---

## 5. How the setup looks: stock vs proposed additions

**Stock Isocast today (valid kinds only; illustrative).** A single-speaker stage with a camera, mic, rounded/circle-masked avatar image, bound caption text, and a derived vertical layout can already be expressed as a setup document; Isocast compiles layout/masks/text and exposes data:

```toml
[[sources]]
id = "camera"
kind = "camera"
device = "FaceTime HD Camera"

[[sources]]
id = "mic"
kind = "microphone"
device = "default"

[[sources]]
id = "avatar"
kind = "image"
path = "avatar.png"
filters = [{ id = "round", kind = "shape_mask", shape = "circle", width = 1.0, height = 1.0 }]

[[scenes]]
id = "speaker"
name = "Speaker Stage"

[[scenes.items]]
id = "avatar"
source = "avatar"
rect = { x = 720, y = 220, width = 480, height = 480 }

[[scenes.items]]
id = "caption"
rect = { x = 560, y = 900, width = 800, height = 120 }
content = { kind = "text", data = "caption.en", size = 40 }
```

`isocast data set caption.en "Hello"` (or `data_set` over JSON-RPC) updates the caption; `[scenes.canvases.vertical]` can lay the same scene out 9:16. There is no face crop, matte or spectrum in this snippet because those do not exist stock.

**Proposed native additions (illustrative schema — fields marked *proposed* are not in stock Isocast):**

```toml
[[sources]]
id = "camera"
kind = "tracked_camera"             # proposed: camera + tracker + GPU crop
device = "FaceTime HD Camera"
tracker = "yunet"                   # MIT; alternative "mediapipe"
filters = [
  { id = "matte", kind = "matte", model = "mediapipe_selfie_landscape" },  # proposed (Apache-2.0)
]

[[sources]]
id = "spectrum"
kind = "spectrum"                   # proposed: native radial spectrum source
audio_source = "mic"                # per-source mixer FFT, no duplicate capture
inner_radius = 0.42
bars = 64
palette = ["#6cc5ff", "#b388ff"]

[[scenes]]
id = "speaker"
name = "Speaker Stage"

[[scenes.items]]
id = "ring"
source = "spectrum"
rect = { x = 560, y = 60, width = 800, height = 800 }

[[scenes.items]]
id = "camera"
source = "camera"
rect = { x = 600, y = 100, width = 720, height = 720 }
```

Tracker state keys (proposed names, illustrative): `stage.face.found`, `stage.face.x`, `stage.face.y`, `stage.face.w`, `stage.face.h`, `stage.face.id`. Captions remain stock `data = "caption.en"` / `data = "caption.id"`.

---

## 6. Phased implementation plan and gates

Sizes are qualitative (S/M/L/XL) and are not time estimates. Each phase ends with measurements on the M1 before the next phase is committed.

| Phase | Scope | Deliverable | Exit gate (to agree with owner; numbers marked proposed targets, not measurements) | Size |
| --- | --- | --- | --- | --- |
| **0. Stock Isocast baseline (no code)** | Install Isocast release on the M1; build stock camera/mic stage, nested avatar fallback, bound text caption, extra vertical canvas, ISO recording, stream to local RTMP; test **Isocast Virtual Camera → OBS 33.0.3** and Isocast-native recording/stream | Written baseline report with setup doc, session metrics, OBS bridge result | Program + vertical + ISO hold 30 fps with no dropped program frames over 10–15 min (proposed); memory headroom left for ML; OBS bridge works or is explicitly rejected | S |
| **1. Audio-reactive spine** | Mixer FFT bus; `spectrum` source / `radial_spectrum` WGSL pass; live uniforms/data binding; data keys for bands | Native mic ring around fixed face/avatar on main + vertical canvases, no browser source; template `speaker-stage` draft | Ring stays in sync with audio; zero new browser process; program/stream frames stable; CPU/GPU delta measured on M1; no setup-history spam | S–M |
| **2. Face tracking + auto-crop** | Native tracker worker + `tracked_camera` source/filter; smoothing/hysteresis; face-lost hold + avatar crossfade; publish face keys; ring centre follows face | Native auto-crop stage with avatar fallback and per-canvas arrangements; upstream PR/fork branch with tests | Face stays framed without visible jitter/flaps; recovery from face-lost; baseline + crop + ring stable on M1; accuracy/hold behaviour measured | M–L |
| **3. Human matting** | Built-in `matte` filter: start with WGSL MediaPipe SelfieSegmenter landscape or native `ort` worker whichever prototype is faster; WGSL edge-aware upsample/temporal blend; background replacement via layers; keep raw ISO clean | Native matte + background replacement scene; licence manifest beside weights | Matte + crop + ring at 1080p30 main + vertical + ISO hold with no dropped frames (proposed) on M1 16 GB; compare quality against ProMatte/obs-backgroundremoval reference if OBS available; bypass-on-stall verified | M–L |
| **4. Per-speaker stage** | Explicit speaker tracks (source↔mic↔face) first; then multi-face IDs + diarization/active-speaker director; per-speaker rings/audio chains; optional Inworld Voice Isolator pre-clean | Multi-speaker template scenes (grid, spotlight, vertical variants); ISO stems per speaker | Two speakers with separate mics get independent effects; overlap case documented; active-speaker switching and layout updates measured; no audio break | M–L |
| **5. Captions, translation and dubbing** | Native PCM audio tap; sidecar service (VAD → ASR → MT → data_set captions); bound-text captions for EN/ID on canvases; rich browser caption option; TTS → stream-audio source; per-canvas audio mix upstream or post-production ISO route | Caption/translation template + local sidecar/config; dubbing stem export or live alt-audio canvas | Caption commit latency/accuracy, word/segment timing, MT quality, TTS latency/naturalness and memory on M1 measured; consent flow for voice cloning; live vs post dubbing decision made on data | L |

**Upstream vs fork.** Prefer one small upstream PR per slice (live uniforms, audio analysis/spectrum, tracked source, matte filter, audio tap) because Isocast is moving fast and its protocol/version is central to the product; keep each slice isolated in new modules (`vision.rs`, `spectrum.rs`, `audio_tap.rs`) so a fork stays rebaseable if upstream declines or lags. Pin the exact commit tested. Do not build on the plugin tiers that are still design-only (WASM video sources, process node pixel rings, TSX/feeds) unless they land upstream; the native built-in path is usable now.

---

## 7. Measurement plan: what is known and what is unmeasured

### 7.1 Known numbers (all cited, none measured by us)

| Number | Context / source | Why it matters |
| --- | --- | --- |
| Isocast 27.8% vs OBS 67.6% CPU; 88 MiB vs 630 MiB on base M2, 1080p60 synthetic program | docs/benchmarks.md (2026-10-13, release build; OBS 32.2.2 default OpenGL; synthetic clips, median of 4) | Suggests a lighter baseline than OBS on Apple silicon, but **not M1 and not with ML effects**; leaves room for effects in principle |
| Browser source ~40% total CPU on M2 at 1920×1080@30 (docs table total 40.27%; isocastd 17.36%, WebContent 5.89%, WebKit.GPU 16.72% plus other helpers); ~40% total also at 320×180 in that test | docs/browser-sources.md (M2, macOS 26.7, 62 s, 60 Hz poll vs fps-pacer comparison) | Justifies native FFT/spectrum and bound-text captions over browser sources for the default path |
| Shared frames: source→client 3.2 ms median / 6.8 ms p99; program→client 20.3 ms median on M5 Max | docs/shared-frames.md (release build, 2026-10-12) | Shows zero-copy transport is fast; does not make external sidecars a stock video-input path; **M1 unmeasured** |
| obs-backgroundremoval 2.0 test applet 5.6–7.4 ms/frame at 30 fps on M1 Max, 1552×1552 camera (outside OBS) | FINDINGS §3.1 (third-party PR #1047) | Evidence a small MediaPipe shader network is feasible on Apple silicon; Isocast native implementation **unmeasured** |
| MediaPipe SelfieSegmenter landscape 256×144 ~244 KB; Pixel 6 CPU 34 ms/GPU 34 ms; SelfieMulticlass 218 ms CPU/71 ms GPU | FINDINGS §3.2 (LiteRT/Google model cards) | Model budget context; not M1/OBS/Isocast numbers |
| Rumble-2-Flash English WER 6.60 / RTFx 6338 on H200; SAVA 3.8 ms per 40 ms frame on M3 Max CPU; Hy-MT2 1.00 s/segment and OPUS-MT 0.18–0.35 s/segment on the survey machine; VelvetVoice 2–20× CPU realtime (vendor) | FINDINGS §5.2–5.4 and democratic-ai model cards; translation survey machine | Ceiling checks, not guarantees on M1; all end-to-end chain numbers **unmeasured** |

### 7.2 Everything below is unmeasured on the target M1 and must be measured in phases

- Stock Isocast CPU/memory/dropped frames at 1080p30/60, with/without vertical canvas, ISO files, stream, virtual camera.
- Isocast Virtual Camera visibility/format/colour/latency/stability in OBS 33.0.3, and whether the macOS Camera Extension installs/updates cleanly.
- Browser source cost at the sizes we would actually use (e.g. 720×720 or 1080p) on M1, not M2.
- FFT + radial WGSL source cost/frame time and audio/visual drift.
- YuNet/MediaPipe tracker accuracy, jitter, face-lost recovery, CPU/GPU cost and update latency.
- MediaPipe/PP-HumanSeg/MODNet matte quality, soft-edge stability, memory footprint, frame cost (WGSL network vs ONNX Runtime CPU/CoreML EP vs tract); combined budget with OBS bridge if used.
- Combined effects: crop + matte + ring + captions + vertical canvas + ISO + stream concurrently over 10–15 minutes without dropped program/ISO frames or audio dropouts.
- Inworld Voice Isolator / SAVA / diarization realtime cost on M1; Whisper/Rumble ASR latency/accuracy for Indonesian; MT and TTS quality/latency/memory; end-to-end caption and dubbing delay.
- Multi-speaker separation quality with overlapping speech; multiple microphone sources opening the same device.

### 7.3 Proposed measurement protocol (Phase 0 onward)

1. **Scene set:** (a) camera only; (b) + face crop; (c) + matte/background; (d) + radial spectrum from mic; (e) + English/Indonesian captions; (f) + vertical canvas; (g) + camera/mic ISO; (h) + RTMP stream (local receiver) / virtual camera to OBS. Run each for at least 10–15 minutes with a talking-head loop/camera and real speech; include face-leaves-frame and lighting-change events.
2. **Metrics:** Isocast `status` live counters (program fps, missed/dropped frames, per-file drops, audio levels), CPU per process (isocastd, helpers, WebKit, VideoToolbox separately), physical footprint/RSS, peak memory, GPU/shader timings where exposed, face-found/jitter/flap counts, audio-video offset (clap/beep test), caption update latency, virtual-camera end-to-end latency, and errors/warnings.
3. **Acceptance gates (proposed, to confirm):** 1080p30 program + 1080×1920 vertical canvas + camera/mic ISO + stream/virtual camera with **zero dropped program/ISO frames and zero audio dropouts over 15 min**, leaving headroom for macOS and sidecars on 16 GB; effect-specific quality checks (crop stability, matte edge/motion, ring sync, caption legibility/latency). If a gate fails, step down effect resolution/inference rate or drop optional load rather than dropping program/ISO frames; record the best sustainable configuration.
4. **Keep raw baseline:** record an unfiltered ISO camera and mic at the same time to compare effect output and to feed post dubbing.

---

## 8. Risks and mitigations

| Risk | Evidence | Mitigation |
| --- | --- | --- |
| Isocast is alpha and fast-moving; protocol/schema/docs can change under us | 0.0.9→0.0.12 in two months; docs/scenes.md vs shader code drift; 17 open issues | Pin commit/version; prefer small upstreamable slices; keep new modules isolated; automated setup/snapshot tests; retest on each bump |
| Missing stock capabilities require real Rust/wgpu/ML work | Stock has no tracker/matte/FFT/audio tap/video plugin injection | Phase plan starts with stock baseline and builds only the spine; reuse open model architectures/weights; prototype quickest matte runtime first, then optimise |
| Uncertainty that a 16 GB M1 can run matte + tracker + ring + vertical + ISO + stream | No M1 measurements; browser source costs ~40% CPU on M2 | Measure per phase; reduced-rate/latest-frame-wins inference; WGSL/GPU path; bypass/turn-off ladder; only enable extras after baseline passes |
| Strict "must appear in OBS" may require bridge | Isocast Virtual Camera exists but docs note installed qualification; OBS 33.0.3 compatibility unmeasured | Test Mode B in Phase 0 before building effects; if unreliable, keep OBS in chain initially (Mode C) or fix bridge upstream; native recording/streaming as fallback |
| Plugin permissions block the easy sidecar path | Process plugins can't open camera/mic; WASM sources/process pixel rings not built | Build native audio tap + native effects; propose explicit `audio_tap` grant; don't depend on unbuilt plugin tiers |
| Licence contamination from convenient code/models/plugins | OBS plugins GPL; RVM GPL-3.0-only; Apple Vision proprietary; BRIA/BiRefNet-V2/SAM 3/NLLB etc. excluded; ProMatte optional RVM/MODNet terms | Permissive core only (MIT/Apache-2.0); clear attribution for MediaPipe/PP-HumanSeg/MODNet; optional GPL components isolated outside core with owner approval; licence manifest and source audit per phase |
| Multi-speaker overlapping speech degrades effects and dubbing | No stock separation; open realtime separation on M1 unverified; FastDialogueSidon offline/no Indonesian/no documented Mac path; diarization route open but weak realtime | Explicit speaker tracks/dedicated mics first; Voice Isolator only for voice-vs-background; post-production separation later; measure before promising |
| Live alternate-language audio is blocked by shared canvas audio | docs/setup-reference.md: all canvases use `recording.program.audio`; separate mix is a coming follow-up | Ship video captions/translations per canvas and post-production dubbing stems first; upstream per-canvas audio mix for live alt-language streams |
| ASR/MT/TTS latency/quality on M1 unknown, especially Indonesian | Model cards and survey measurements are on other machines; no Indonesian TTS audition in older TTS showdown | Benchmark Whisper/Rumble, Hy-MT/OPUS, ZONOS3/Audio8 on M1 with Indonesian/English sample set; start with committed segments and post dubbing; require voice-cloning consent |
| Virtual camera/OBS and hardware integration edges | Camera Extension approval, advertised formats vs client requests, producer format wins while connected, docs qualification note | Phase 0 qualification test across OBS/Zoom/Meet; log effective format and PTS; keep formats in advertised list |

---

## 9. Decisions requested and next move

1. **Host/output decision:** accept **Isocast-native primary** (recording/streaming/virtual camera) with Isocast Virtual Camera → OBS as the compatibility bridge when OBS is required — or state that OBS must remain the final recorder, making the bridge validation the first go/no-go gate.
2. **Approve Phase 0** on the M1: install Isocast release (or build pinned main) for stock baseline, build the stock stage, and test Isocast Virtual Camera into OBS 33.0.3. No source changes yet; installation/macOS permission approvals are system changes needing owner consent.
3. **Approve the native-spine direction** (small upstream/fork Rust/WGSL modules) and the runtime licence rule: ONNX Runtime CPU (MIT) / tract (MIT OR Apache-2.0) / WGSL are in; Apple Vision is out; whether the ONNX Runtime CoreML execution provider (open-source runtime using Apple's OS framework) is acceptable under the owner's "no proprietary SDK" rule needs an explicit call.
4. **Confirm priority order:** single-speaker face crop + spectrum + matte first, then multi-speaker, then captions/translation/dubbing; confirm target languages (English + Indonesian) and whether live dubbing is required or post-production ISO/NLE dubbing is acceptable first.

**Immediate next move if approved:** run Phase 0 only — install/pin Isocast, verify devices/permissions, create the stock stage, record the baseline metrics, and test the OBS virtual-camera bridge. Then start Phase 1 (audio FFT + radial spectrum + live uniforms) as the smallest native feature that proves the engine extension path.

---

## 10. Sources

All Isocast code/doc links pinned to commit `60d13ab971f6d2580c1b4883563867b1f676170e` (2026-12-22), repository [anomalyco/isocast](https://github.com/anomalyco/isocast):

- [README.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/README.md)
- [docs/architecture.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/architecture.md)
- [docs/plugins.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/plugins.md)
- [docs/scenes.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/scenes.md) and [docs/scenes-as-code.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/scenes-as-code.md)
- [docs/setup-reference.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/setup-reference.md)
- [docs/shared-frames.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/shared-frames.md)
- [docs/browser-sources.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/browser-sources.md)
- [docs/virtual-camera.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/virtual-camera.md)
- [docs/streaming.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/streaming.md)
- [docs/coming.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/coming.md)
- [docs/obs-parity.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/obs-parity.md)
- [docs/agents.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/agents.md)
- [docs/benchmarks.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/benchmarks.md)
- [docs/gpu-research.md](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/docs/gpu-research.md)
- Code: [crates/isocast-protocol/src/filter.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-protocol/src/filter.rs), [crates/isocast-protocol/src/source.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-protocol/src/source.rs), [crates/isocast-protocol/src/audio_filter.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-protocol/src/audio_filter.rs), [crates/isocast-protocol/src/plugin.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-protocol/src/plugin.rs), [crates/isocast-engine/src/filter.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-engine/src/filter.rs), [crates/isocast-engine/src/shader.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-engine/src/shader.rs), [crates/isocast-engine/src/wasm.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-engine/src/wasm.rs), [crates/isocast-engine/src/data.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-engine/src/data.rs), [crates/isocast-engine/src/mask.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-engine/src/mask.rs), [crates/isocast-protocol/src/api.rs](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/crates/isocast-protocol/src/api.rs), [wit/plugin.wit](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/wit/plugin.wit), [Cargo.toml](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/Cargo.toml), [Cargo.lock](https://github.com/anomalyco/isocast/blob/60d13ab971f6d2580c1b4883563867b1f676170e/Cargo.lock)
- GitHub API metadata and releases read 2026-12-22: [repo](https://api.github.com/repos/anomalyco/isocast), [releases](https://api.github.com/repos/anomalyco/isocast/releases), local shallow clone at commit `60d13ab971f6d2580c1b4883563867b1f676170e`.

Model and licence evidence:

- Local report: [obs-findings.md](./obs-findings.md) — §2 face tracking, §3 background removal + democratic-ai segmentation audit, §4 spectrum, §5 captions/translation/dubbing + democratic-ai model audit, §6–§8 OBS-first plan/measurement/licences.
- Democratic AI catalogue snapshot 2026-12-08 (local `~/Projects/vibes/democratic-ai`, [democratic-ai.bevry.me](https://democratic-ai.bevry.me)); model cards linked in FINDINGS §5.1–§5.6.
- Earlier measured surveys: `<PROJECTS_VOLUME>/Projects/translation-comparison-en-id/docs/model-survey.md`, `<PROJECTS_VOLUME>/Projects/translation-comparison-en-id/docs/recommendation.json`, `<PROJECTS_VOLUME>/Projects/tts-comparison/FINDINGS.md`.
- Rust crates checked on crates.io 2026-12-22: `ort` 2.0.0-rc.15 (MIT OR Apache-2.0), `tract-onnx` 0.23.12 (MIT OR Apache-2.0), `burn-core` 0.23.0-pre.4 (MIT OR Apache-2.0), `realfft` 3.5.1 (MIT; 3.5.0 already in Isocast's `Cargo.lock`); `wgpu` 30.0.1, `rustfft` 6.4.1, `realfft` 3.5.0, `nnnoiseless` 0.5.2, `wasmtime` 49.0.7 in `Cargo.lock`.
- Owner Kagi session archived at `~/AI/kagi/2026-12-08 14-14 - a834a8ec - MacOS M1 Background Removal for OBS.md` (session share [0555c15f-258a-4281-980e-bfdbccafcb5a](https://assistant.kagi.com/share/0555c15f-258a-4281-980e-bfdbccafcb5a)); referenced through obs-findings.md for the OBS plugin/visualizer evidence.

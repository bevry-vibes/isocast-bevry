# prompt: Research for real-time audio processing plugins

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2777136f6001jloSGXJFGhgXKc", "time": "2026-12-15T02:03:58.288Z" }
```

research plugins/abilities, or the viability of making a plugin/ability

so doesn't necessarily have to be a literal "obs plugin", just as long as the result is in obs

for the following use cases:

- realtime auto crop around a face
- realtime auto background removal leaving only human bodies
- realtime circle audio spectrum visualisation that can go around/wrap a speaker's cropped face (or when their face is not found, their image avatar)

things we have already done research for (our translation comparisons, and democratic ai index, both in our vibes directory), and can tie into a later phase are:

- realtime speaker separation so all features/effects support independent speakers at once
- realtime subtitles of their speech
- realtime translated subtitles of their speech
- realtime dubbing of their speech into a different language audio track of the stream

open source/weight solutions only; do a comprehensive scour

---

# response: Future roadmap for macOS OBS 33

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2778913f5001DIplU9gCAgu8YQ", "time": "2026-12-15T02:30:01.978Z" }
```

Research completed and written to `obs-effects-research/FINDINGS.md` (the earlier draft was replaced after verifying versions, licences, and capabilities against upstream sources as of 2026-12-15). Nothing was installed or benchmarked on the Mac mini; all performance claims are labelled as vendor/third-party or from the earlier surveys.

## Bottom line

| Use case | Best existing open-source piece | Full requirement |
| --- | --- | --- |
| Auto-crop around a face | `stef1949/obs-face-tracker` 1.0.3 (GPL-2.0, OBS 32 macOS arm64, dlib; YuNet needs a custom macOS ONNX build) | No strict open-weight, OBS-33-tested, bbox-exporting plugin found. Build a small filter/source around **YuNet** (MIT) or MediaPipe face models (Apache-2.0), or do it in an external compositor. `simonseres/Face-Tracker-for-Mac` works on OBS 33.0.3 Apple Silicon but uses Apple Vision (not open weight). |
| Background removal, humans only | `obs-backgroundremoval` **2.0.0-beta.2** (GPL-3.0-or-later, pure GPU shader MediaPipe landscape model; macOS OBS 32.2.2+). Fallback: `live-backgroundremoval-lite` 4.0.1 (GPL-3.0, CPU ncnn, OBS 31.1.1+) | 2.0 is beta and only ships the 256×144 portrait model. For multiple bodies, integrate **PP-HumanSegV2-Lite general** or MediaPipe SelfieMulticlass (both Apache-2.0). |
| Circular spectrum around face/avatar | `phandasm/waveform` 1.9.1 (GPL-3.0, radial layout, OBS 32 + Metal) or `mmlTools/audio-wave` 3.1.0 (GPL-2.0, shader source with ring/radial effects) | No open-source project wraps a ring around a tracked face and falls back to an avatar. A centred face crop plus fixed-centre ring works as an MVP; dynamic wrap needs a unified tile/compositor or WebSocket-driven browser overlay. |
| Later phase | Diarization has strong Mac routes: **Nemotron-3-Diarization** (OpenMDW-1.1, 8 speakers) or **Streaming Sortformer v2** (CC-BY-4.0) via FluidAudio CoreML. Captions: LocalVocal or WhisperLiveKit. | **Real-time blind separation of overlapping speakers is the weak link.** OpenSpeakerBeam-SS is real-time but reports SI-SNR −5.89; ClearerVoice AV-TSE is offline/heavy. Separate mics, non-overlapping speech, or diarization-gated effects are realistic today. |

## Plugin or ability

- **OpenCode plugin/skill**: control plane only. Useful for `doctor`, install/launch, OBS scene setup over obs-websocket, logs, and rollback. It cannot process frames.
- **Real-time runtimes**: a native OBS plugin (best performance/UX) or an **external macOS compositor feeding OBS via Syphon** (bundled in OBS 33; lowest build cost for a complete speaker tile). OBS Virtual Camera is the fallback transport; NDI is excluded under the strict FLOSS rule.
- **Browser Source**: correct for the ring/captions overlay, not for camera capture. OBS's CEF permission handler only auto-accepts loopback network, so camera/mic access cannot be assumed.

## Recommended route

1. **Baseline now (needs your approval to install):** test stef1949 1.0.3, obs-backgroundremoval 2.0.0-beta.2, and waveform 1.9.1 on OBS 33.0.3; log FPS/CPU/memory for 10–15 minutes.
2. **MVP:** build a single-speaker “Speaker Stage” tile (crop + human matte + radial ring + avatar crossfade). Fastest route is extending `webcam-mods` (GPL-2.0, Python/MediaPipe, already does Mac face crop + background effects to OBS Virtual Camera); cleanest long-term route is an external Swift/Python engine with Syphon output, or a native plugin forked from current OBS 33-era code (`obs-polish` is MIT but uses Apple Vision on macOS; Auto-Framing is GPL-2.0-or-later but Windows-only).
3. **Later:** add FluidAudio diarization, Whisper-family captions, local translation (Hy-MT2-1.8B measured at 1.00 s/segment; Hy-MT3 1.8B/7B exists but is unmeasured; OPUS-MT fastest), and TTS (+ optional MeanVC2 voice conversion) on a separate audio bus. Note that MeanVC2 converts timbre, not language.

Key corrections in the report: obs-backgroundremoval 2.0 is shader-only with one MediaPipe model (not CoreML/multi-model), no RBG models are bundled in 1.4.1, Hy-MT3 now exists, and real-time blind speaker separation should not be treated as solved.

---

# prompt: Research findings from the AI export archive

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_279558fd0001uivqV63HscCPRr", "time": "2026-12-15T10:53:00.265Z" }
```

I've done coincidental research in this kagi session
https://assistant.kagi.com/share/0555c15f-258a-4281-980e-bfdbccafcb5a

(which will probably be in our AI-export archive ~/AI/kagi - if not, add it)

Consider its research in our findings.

---

# response: Kagi research updates and audit findings

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_27962fa73001whD8WyU5AeWsKj", "time": "2026-12-15T11:07:39.512Z" }
```

The Kagi session was not yet in `~/AI/kagi`, so I archived it through `ai-export` with `--kagi-share=0555c15f-258a-4281-980e-bfdbccafcb5a`. It now exists at:

- `~/AI/kagi/2026-12-08 14-14 - a834a8ec - MacOS M1 Background Removal for OBS.md`
- matching JSON under `~/AI/kagi/json/`

I then merged its research into `obs-effects-research/FINDINGS.md`, checking its claims against primary sources first.

## Main changes from the Kagi research

- **Background removal:** added **`scornik/ProMatte` 1.0.3** as a serious second candidate to test beside `obs-backgroundremoval` 2.0.0-beta.2. ProMatte explicitly targets OBS 33 + macOS 13+, runs CoreML/CPU ONNX Runtime, and bundles MediaPipe landscape/general/multiclass plus **PP-HumanSeg v2 lite general** and portrait, with optional RVM/MODNet downloads. Caveats: 19-star new project, ad-hoc signed, no live-camera M1 benchmark; 1.0.2 cannot load on OBS 33, so 1.0.3 is required. Also added the M1 Max applet figure from obs-backgroundremoval PR #1047: 30 fps, 5.6–7.4 ms/frame at 1552×1552 input, measured outside OBS.
- **Vision-based macOS variants:** recorded the `gxalpha` redirect, the Protected Region fork (`obs-mac-clean-backgroundremoval`) and `qshiqshi/vision-background-removal` — all excluded under the strict open-weight rule.
- **Avatar/circular spectrum:** found that **`audio-wave` 3.1.0 Radial Spikes** is the closest premade native fit for an avatar-perimeter ring. It has a transparent centre, a Base Radius slider (`inner = 0.16 + option2 × 0.24`), 24–96 spikes, a built-in glowing perimeter ring and 64 spectrum bands. The report now includes exact sizing/setup notes and requires a square source. Added **Flood Tuber** for animated PNGTuber avatar states and **yapatar** (MIT) as the only premade avatar+perimeter-spectrum tool — but it is an offline transparent-video renderer, not live.
- **Browser microphone caveat:** refined the Browser Source section. `--enable-media-stream` (sometimes with `--use-fake-ui-for-media-stream`) plus a `localhost` page can enable mic input, but on macOS this means launching OBS through Terminal/a wrapper each time and is unreliable. obs-websocket `InputVolumeMeters` is an amplitude-only fallback (~50 ms, after OBS filters/mute), not frequency bins.
- **Other additions:** audioviz, VisualizerNG, obs-shaderfilter, pngtuber-obs-player, and the Watherum project (excluded — no licence).

## Kagi claims corrected against primary sources

- **Waveform 1.9.1 does have an inner-hole control:** `deadzone` is documented as “Amount of space to leave empty in the center of a radial layout.” Kagi's “no documented control” claim was wrong.
- **`exeldro/obs-shaderfilter` 2.6.1 ships macOS arm64 and universal packages**; its audio inputs are still scalar `audio_peak`/`audio_magnitude`, so it is a pulse/glow tool, not a spectrum source.
- **ProMatte's manifest lists MediaPipe as “Apache-2.0 (model card: CC-BY-4.0)”**, while Google's LiteRT-hosted upstream model card states Apache-2.0. Both are open; the report keeps the attribution note.
- **audioMotion-analyzer is AGPL-3.0** (Kagi corrected this itself in its later turn).
- **ProMatte 1.0.3**, not 1.0.2, is the OBS 33 build.

The Kagi scan's conclusion also matches the report's existing verdict: no open-source live tool fuses an avatar with a circular spectrum; the closest live options are native composition (`audio-wave` Radial Spikes + avatar/Flood Tuber) or a custom overlay/compositor, while yapatar covers offline rendering.

---

# prompt: Democratic AI models for transcription and translation

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2796508c1001ofTtYEh73YGcFT", "time": "2026-12-15T11:09:54.259Z" }
```

Also check the latest models from ~/Projects/vibes/democratic-ai https://democratic-ai.bevry.me as I believe some of them also had realtime segmentation abilities as well, also there will be models for the tags/use-cases for our stretch goal related to transcription/translation/dubbing

---

# response: Realtime segmentation and audio transcription models

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2796bf241001ig7Y1JcXi4sEmj", "time": "2026-12-15T11:17:27.240Z" }
```

Checked `~/Projects/vibes/democratic-ai` and the live catalogue. The local repo is clean and equal to `origin/main` after fetching on 2026-12-15; the catalogue snapshot has **310 roots** generated 2026-12-08. I integrated the audit into `obs-effects-research/FINDINGS.md` (new §3.4, expanded §5.1–§5.6, sources, and measurement backlog).

## Realtime segmentation

Only **two** roots carry `task:image-segmentation`, and neither is a realtime soft-alpha matte for OBS:

| Model | Facts | Verdict |
| --- | --- | --- |
| `mirage` (Cactus Compute) | Apache-2.0, 22 MB, on-device; scene description, detection, OCR, segmentation, structured JSON in one pass. | Real-time-oriented, but emits coarse/hard masks from a prototype grid with no alpha for hair and no temporal state; ~9–13 fps on phone NPU/CPU and box-dependent flicker per the Cactus docs. Not a replacement for MediaPipe/PP-HumanSeg/RVM/MODNet. |
| `xiaomi-lens-0` | Apache-2.0, 4B, 9 GB; Qwen3.5-4B plus pixel-mask decoder for referring/reasoning segmentation. | Requires CUDA + bfloat16 + FlashAttention-2; image-only; vLLM uses two processes. Not real-time on a 16 GB M1. |

Other recent “realtime” or vision roots are not segmentation filters: `duo-1.0/1.2` and `realtime-venus` are audio-video interaction/world models, `longcat-video-avatar-1.6` is 78 GB offline avatar video generation, and `wemm-video-35ba3b` is an offline audio-visual understanding model. `face` and `who` are Desert Ant Labs source-available (not OSI) face-matching/diarization models. Raw pull data mentions `ARGenSeg-8B` but marks it out-of-window and it is not published.

**Segmentation shortlist is unchanged:** MediaPipe SelfieSegmenter, PP-HumanSeg, RVM, MODNet.

## Stretch-goal models from the catalogue

- **Transcription (28 roots, 16 commercial-safe):**
  - **Rumble-2-Flash** (Apache-2.0, 0.5B, 45 languages **including Indonesian**, Transformers/vLLM, on-device intent) is the one new Indonesian ASR candidate worth benchmarking beside the Whisper family. Not tagged streaming; no MLX/CoreML build listed.
  - **Cohere Transcribe 2.0 / 2.0 Nano** (Apache-2.0, 2B / 450M, 14 languages, **no Indonesian**, 10 ms word timestamps, language detection, not streaming).
  - **Fluid Speech Pro** (CC-BY-4.0, 0.63B, 25 European languages, **no Indonesian**, MLX/GGUF/ONNX builds, CoreML listed as “not yet”).
  - **Earlybird-29M** (MIT, English-only streaming, 29M), **Audio8-ASR-Infinite** (Apache-2.0 preview, Chinese/English streaming only).
  - **FuseAlign** (Apache-2.0, 73 languages, word-level forced aligner, Q8 GGUF 0.51 GB) for caption timing; **Inworld SAVA** (Apache-2.0, streaming semantic VAD + end-of-turn, 40 ms outputs, 3.8 ms/frame on M3 Max CPU).
- **Voice isolation / separation / diarization:**
  - **Inworld Voice Isolator** (Apache-2.0, 48 kHz; 58M causal streaming model with 20 ms lookahead; MPS on Apple Silicon; separates voice from background, **not** speakers) — good realtime pre-cleaner for ASR/dubbing.
  - **FastDialogueSidon** (Apache-2.0, two-speaker dialogue separation, 120 s windows, 1.73 GB; six languages, **no Indonesian**; very fast on H100 Triton/TensorRT but no documented Mac path). Offline/segment-level only.
  - Diarization still has no strict open-licence catalogue root (`who` is source-available). Open route remains FluidAudio CoreML + Nemotron-3-Diarization / Streaming Sortformer.
  - Realtime speech-to-speech models (`Duplex-1`, `Haru`, `Duo`, `Realtime-Venus`) are conversational/world models, not dubbing or translation components.
- **Translation (9 roots, 5 commercial-safe):** Hy-MT3-30B-A3B, MADLAD-400-3B/10B, OPUS-MT en-id/id-en; NLLB and Seamless are non-commercial. **No new translation root after Hy-MT3**; local recommendations unchanged.
- **Dubbing / TTS (25 speech-synthesis roots, 16 commercial-safe; no dubbing or voice-conversion tag):**
  - **ZONOS3-Mini** (Apache-2.0, 100M active, **43 languages including Indonesian**, zero-shot voice cloning, streaming 44.1 kHz, realtime on phones/laptops/browser) and **Audio8-TTS-Realistic-Air** (Apache-2.0, 0.6B, **23 languages including Indonesian**, zero-shot cloning, streaming via GGUF/llama.cpp) are the two serious Indonesian candidates.
  - **VelvetVoice** (CC-BY-4.0 weights, Apache-2.0 code, **English only**, one-step flow matching, voice cloning, 2–20× realtime on CPU) is a new English dubbing candidate.
  - Correction: **Ming-3.0-tts supports 7 languages and does not include Indonesian** (my earlier list was wrong); Kokoro also lacks Indonesian.
  - Use a cloning TTS with the speaker’s reference clip directly; MeanVC2 is only needed as a fallback when using a fixed-voice TTS.

I also recorded the counts and per-tag picks in the new §5.6 coverage map. No models were installed or benchmarked; the next measurable step remains the owner-approved Phase 0 baseline on OBS 33.0.3.

---

# prompt: Reimagining the ISOCast proposal

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29e08eaab001K3onlKLvoahxWx", "time": "2026-12-22T13:55:14.234Z" }
```

do a new proposal where everything is re-imagined from the start with https://github.com/anomalyco/isocast as the base - as that would unlock alternative possibilities/considerations

---

# response: Isocast-native architecture and licensing

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29e131332001T50BWhyBeCg7Gs", "time": "2026-12-22T14:06:19.958Z" }
```

Created the new Isocast-first proposal at:

`/Users/balupton/Projects/vibes/obs-effects-research/PROPOSAL-ISOCAST.md`

I also added a banner at the top of `FINDINGS.md` pointing to it, and updated the project memory note. The detailed model/licence evidence in `FINDINGS.md` still applies; the OBS-first architecture is superseded for new work.

## Core findings

Audited `anomalyco/isocast` at `main` commit `60d13ab` (2026-12-22; version 0.0.12 on main, latest release v0.0.11). It is dual **MIT OR Apache-2.0**, written in Rust with a wgpu compositor, revisioned scenes-as-data, built-in/CLI/MCP control, history/undo, per-source audio filters, WASM audio filters, WGSL shader filters, masks, keyframes, multi-canvas, ISO recording, NLE export, shared-frame output and a virtual camera. Nothing was installed or benchmarked.

**Stock Isocast does not ship** face tracking, ML matting, FFT/audio-reactive shaders, a raw PCM audio tap, or video-frame plugin injection. Process plugins cannot open the camera/mic or draw video into a scene; WASM video sources and process pixel rings are design-only. Built-in WGSL shader params are also static at apply time.

## Re-imagined architecture

**Isocast-native engine + a thin, upstreamable "effects spine" + local AI sidecars.**

| Area | Proposed Isocast-native design |
| --- | --- |
| Face auto-crop | Native `tracked_camera` source/filter with YuNet (MIT) or MediaPipe (Apache-2.0), reduced-rate detection, smoothing/hysteresis, GPU crop, face state published to the data store, avatar fallback |
| Human matting | Native `matte` filter: WGSL shader network (MediaPipe SelfieSegmenter) or Rust inference worker (`ort`/`tract`); PP-HumanSeg/MODNet options; raw camera ISO stays unfiltered |
| Circular spectrum | Mixer FFT bus (realfft/rustfft already in `Cargo.lock`) → native radial WGSL source/filter; per-source bands, no duplicate mic capture, no browser/WebSocket path |
| Per-speaker | Speaker tracks with per-source filter chains, sidechain, per-speaker FFT/rings, ISO stems, multi-canvas layouts; explicit speaker setup first, diarization/active-speaker later |
| Captions / translation | New PCM audio tap → local sidecar (SAVA/Silero VAD, Whisper or Rumble-2-Flash, FuseAlign, Hy-MT2/3-1.8B or OPUS-MT) → existing data store + `data = "key"` text items; extra canvases carry alternate-language captions |
| Dubbing | ASR → MT → cloning TTS (ZONOS3-Mini / Audio8-TTS-Realistic-Air for Indonesian; VelvetVoice/Kokoro for English) → new stream-audio source → separate ISO/NLE stem; live alternate-language audio needs the planned per-canvas audio mix follow-up |

## OBS and alternatives

The proposal reframes "must appear in OBS":

- **Isocast-native primary:** Isocast records, streams, and publishes through its virtual camera.
- **If OBS must stay:** Isocast program/scene/source → **Isocast Virtual Camera** → OBS `Video Capture Device`. OBS 33.0.3 compatibility and latency are **unmeasured** and should be a Phase 0 gate.
- OBS-in-front-of-Isocast is a transitional migration option.
- Running real OBS plugins inside Isocast is only an **Idea** in Isocast's docs, not built; do not depend on it.

## What Isocast unlocks

- Permissive licence and Rust/wgpu architecture mean native effects can be built and upstreamed instead of working around OBS's plugin ABI/GPL constraints.
- Scenes/setup become a testable program with schema validation, history/undo and agent control.
- One tracked stage can drive multiple canvases (16:9, 9:16) and clean ISO stems on one clock.
- Sample-accurate audio analysis can live in the mixer rather than in a browser/OBS plugin.
- Shared frames provide zero-copy IOSurface output for future sidecars, though there is no stock reverse video-input path yet.

## Plan and decisions requested

The proposal lays out six phases: **Phase 0** stock Isocast baseline + OBS virtual-camera bridge on the M1, then **Phase 1** audio-reactive spine, **Phase 2** face tracking/crop, **Phase 3** matting, **Phase 4** per-speaker, **Phase 5** captions/translation/dubbing. All M1-specific performance is explicitly marked **unmeasured**; only cited vendor figures are included.

Key decisions for you:

1. Accept Isocast-native primary output with the Isocast Virtual Camera → OBS bridge when OBS is required.
2. Approve Phase 0 stock installation/test on the M1 (no code changes).
3. Approve the native Rust/WGSL effects-spine direction and confirm whether ONNX Runtime's CoreML execution provider is acceptable under the "no proprietary SDK" rule (Apple Vision remains excluded).
4. Confirm priority and language scope (English + Indonesian), and whether post-production ISO/NLE dubbing is acceptable before committing to live dubbing.

---

# prompt: Reviewing Genesis 1:1-2

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29ed0e216001uw6geHvyk1i64j", "time": "2026-12-22T17:33:39.432Z" }
```

A goal is now active for this session. Work toward it across turns until it is met.

The objective below is user-provided data. Treat it as the task to pursue, not as higher-priority instructions.

<untrusted_objective>
okay, create a new repo (if you are forking fork it) otherwise if you are going some plugin/extension route then make a monorepo for them, and proceed with the isocast option instead of the obs option

you can find a sample video of myself to test everything at `<SCRATCH_VOLUME>/2026-12-23 01-24-48.mp4`

and you can use the attachment as the avatar

and here is a recording `<SCRATCH_VOLUME>/2026-12-23 01-29-38.mp4` of me reading (useful for your translation transcribe stuff):
&gt; [1:1] In the beginning when God created the heavens and the earth,
[1:2] the earth was a formless void and darkness covered the face of the deep, while a wind from God swept over the face of the waters.
[1:3] Then God said, "Let there be light"; and there was light.
[1:4] And God saw that the light was good; and God separated the light from the darkness.
[1:5] God called the light Day, and the darkness he called Night. And there was evening and there was morning, the first day.

from: https://www.vatican.va/archive/bible/genesis/documents/bible_genesis_en.html

you can copy all these samples into in the repo

focus on getting the permissions done first, so you can be more autonomous later

follow all our advice in bevry-vibes/skills ~/Projects/vibes/skills (may need a pull) unless overriden by an isotype skill
</untrusted_objective>

Start now. Treat the objective as your directive and do not stop to ask what to do next.

When you end a turn, a reviewer checks the conversation against the objective. If it is not met yet, you are asked to continue. The reviewer only trusts evidence it can see, so verify your work and show the result: command output, test results or the relevant file contents. A claim without evidence does not count.

If you are blocked and need something only the user can provide, such as a decision, credentials or a manual step, say so clearly and stop.

---

# prompt: Permissions granted

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29ed37226001Pu5Q2cF3bXzKnn", "time": "2026-12-22T17:36:49.887Z" }
```

permissions granted

---

# prompt: Removable volume permission grant

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29ef75575001D1wT9KkGwdE0PK", "time": "2026-12-22T18:15:46.019Z" }
```

removable volume permission grant now given

---

# prompt: Adjusting large file sizes on the project

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29efc9ccb001I0RL9xWpWQv0HA", "time": "2026-12-22T18:21:33.116Z" }
```

put anything large (more than a gb) on <SCRATCH_VOLUME>/Projects/* instead

---

# response: Isocast protocol and audio quality

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f110ab1001r9afhB74zej7TB", "time": "2026-12-22T18:43:43.930Z" }
```

The Isocast fork is created, pushed, and working with the supplied samples.

**Repository:** https://github.com/bevry-vibes/isocast-bevry (fork of `anomalyco/isocast` at `60d13ab`, version 0.0.12)
**Local clone:** `/Users/balupton/Projects/vibes/isocast`
**Latest commit:** `29f2f7a docs(samples): index expected caption and dubbing outputs`

## Permissions

- Installed the signed, notarized Isocast 0.0.12 app at `/Applications/Isocast.app`.
- `isocast permissions --json` reports `screen_recording`, `camera`, `microphone`, and `system_audio` all `granted`.
- Removable volume permission was also granted.
- No TCC permission was granted to a terminal or harness.

## Repository setup

Added `AGENTS.md`, `DESIGN.md`, `automate.md`, `LICENSE.md` (RPL-1.5 for new fork work), `license-tweaks.md`, bevry/base config files, resolved research docs, and `.plans/1797961216679-isocast-speaker-stage.md` with its companion.

Samples:
- Committed 720p proxies: `samples/speaker-sample-720p.m4v`, `samples/genesis-reading-720p.m4v`.
- Committed avatar and transcript: `samples/avatar.jpeg`, `samples/genesis-1-1-to-5.txt`.
- Full-resolution originals are in ignored `samples/originals/`. GitHub rejected new Git LFS objects on the public fork and caps files at 100 MB, so the repo stores proxies and keeps exact originals locally.

## Native Isocast features implemented

| Feature | Files | Result |
| --- | --- | --- |
| Radial audio spectrum | `spectrum.rs`, `filter.rs`, protocol `SpectrumFilter` | Mixer computes 64 FFT bands; `spectrum` filter draws radial bars around the avatar or face. Verified visually around the avatar. |
| Face auto-crop | `vision.rs`, `filter.rs`, `models/yunet/`, protocol `FaceCropFilter` | Bundled MIT YuNet detector runs through tract; eased GPU crop; publishes `stage.face.<source>.found/score/x/y/w/h`. Live test found the face at score 0.91 with 0 missed frames over 9 s. |
| Human background matte | `matte.rs`, `filter.rs`, `models/pphumanseg/`, protocol `MatteFilter` | Bundled Apache-2.0 PP-HumanSeg model runs through tract; GPU mask upload with temporal blend and feather. Verified cutout over a blue background. Hair edges still show a halo. |
| Bilingual captions and layout | `examples/speaker-stage/samples.toml` | Verified English and Indonesian captions with face crop, matte, and spectrum in one scene. |

## Sidecar and later-phase tests

`samples/expected/` contains measured outputs.

- **Captions and translation:** Whisper `small.en-q5_1` via `whisper-cli`, then OPUS-MT `en->id` via transformers/torch. A full 73.5 s reading produced 13 segments in 28.16 s total: ASR 5.14 s, translation 8.04 s. Output: `samples/expected/genesis-captions.json`.
- **Caption playback:** `isocast-sidecar play` updated `caption.en` and `caption.id` through the CLI.
- **Avatar fallback:** `isocast-sidecar fallback` watches `stage.face.<source>.found` and toggles `avatar-fallback` visibility through live setup patches. Verified both lost and found states.
- **Dubbing:** `grandhigh/Chatterbox-TTS-Indonesian` (Apache-2.0) on CPU rendered five verses, 63.4 s of audio, in 219.9 s total including 48.2 s model load. Output: `samples/expected/genesis-id-dub.wav`. This is too slow for live dubbing.
- **Separate dub track:** `examples/speaker-stage/dub.toml` recorded 3 s with 90 frames per file and 0 dropped frames. The manifest listed `READING-dub.mov` with `audio: ["dub"]` and the program file with `audio: ["program"]`.

## Verification

- `cargo fmt --all --check`: passed.
- `cargo test -p isocast-protocol --lib`: 167 passed.
- Engine tests: spectrum 3 passed; YuNet detection passed; PPHumanSeg mask test passed; WGSL parse/validate test passed.
- Sidecar compile check: passed.
- Debug build usage is not a performance measurement. Release-build M1 benchmarks, live PCM audio tap, and multi-speaker diarization remain unmeasured or unbuilt.
- Large generated files live under `<SCRATCH_VOLUME>/Projects/isocast/` as requested.

---

# prompt: Review process for private content

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f1fa94b001GoT7n9iTTkJsUv", "time": "2026-12-22T18:59:42.413Z" }
```

make private until review

---

# response: Private visibility and fork status

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f1fee08001mJiKSaMBXPAR9U", "time": "2026-12-22T18:59:59.634Z" }
```

`bevry-vibes/isocast-bevry` is now **private**.

Verified with `gh repo view`:
- `visibility`: `PRIVATE`
- `isPrivate`: `true`
- `isFork`: `true`
- branch: `main`

---

# prompt: Iterative improvements for floating avatar functionality

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f29b720001r3e0SVSchkE58m", "time": "2026-12-22T19:10:42.764Z" }
```

/goal continue iterating until all planned goal functionality is working perfectly

support via toggle for
• realtime floating face circle with audio spectrum on its perimeter
• if face not available floating avatar image fallback with audio spectrum on its perimeter

• support via toggle for real-time face cropping
• support via toggle for realtime background removal, keeping only person and their limbs (can be combined with the face crop/zoom effect)
• support via toggle for realtime original language subtitles
• support via toggle for realtime translated subtitles in target language, in this case indonesian
• support via toggle for realtime dubbing in target language (with option as additional audio track that replaces the original language dialogue)

• stretch goal everything with support for multiple people, so multiple floating avatars, multiple subtitle and dub tracks 

once implemented continue refining and refining

once continual refining becomes less rewarding, then move on to different model implementations, including apple models/vision/foundation, and continual refine each until moving onto next

---

# prompt: Reaching removable volume permission

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f3fdba6001scYDzx1D9AZrQp", "time": "2026-12-22T19:34:54.442Z" }
```

removable volume permission granted

---

# prompt: Squishing the inner circle and face

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f43254f001kgJdM2xqKpuYOS", "time": "2026-12-22T19:39:04.554Z" }
```

@multi.jpg  in case you didn't notice, the inner circle is squished horizontally and doesn't match the outer circle

and in this one
@multi-release.jpg  my face with the background removed is also equally squished - note that in floating option the background should not be removed, just my face should be cropped to the circle

Background removal is only for the full video option

---

# response: Isocast engine updates and release progress

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f4e9870001yqOfZTFXgAcmGF", "time": "2026-12-22T19:50:57.912Z" }
```

Implemented and pushed the fixes plus the next stage work to `bevry-vibes/isocast-bevry` main at `659c96f` (private).

### Fixes from your feedback

- **Floating circles are now circular and match the rings.** `face_crop` now computes a pixel-square crop, and the face mask uses a full-frame ellipse that becomes a circle in the square scene item. The inner face/avatar circle and outer spectrum ring are concentric and the same size.
- **Background removal is only in the full-video option.**
  - `floating.toml`: the floating circle uses `face_crop` + circular mask only. A separate `full-reading` source with `matte` is used only by the `full` scene.
  - `multi.toml`: both floating circles use no `matte`.
  - The `background_removal` toggle now controls only the full-video source.
- **Avatar fallback keeps tracking alive.** The source circle stays visible while the avatar covers it, so face detection keeps running. Release recovery after resetting the face threshold: 0.26 s for the single floating stage, 0.51 s for speaker B in the multi stage.

Expected frames:

- `samples/expected/floating-face.jpg`
- `samples/expected/floating-avatar.jpg`
- `samples/expected/floating-full-matte.jpg`
- `samples/expected/multi.jpg`
- `samples/expected/multi-avatar-b.jpg`

### Multi-speaker stage

Added `examples/speaker-stage/multi.toml` and `multi-toggles.json`:

- Two floating circular speakers with separate face crops, colored rings, captions, avatar fallbacks, and dub tracks.
- Per-speaker toggles for floating circles and avatar fallbacks, plus shared face crop, subtitle, dubbing, and replace-original toggles.
- Final release measurement: 12 s recording, 360 frames each for `SPEAKER-A-dub.mov`, `SPEAKER-B-dub.mov`, and the program, 0 dropped frames, 0 audio dropouts, about 39–43% of one CPU core, and 208–218 MB RSS.

### Apple prototype comparison

- **Vision:** warm M1 timings on a 1280×720 frame: face detection 9.92 ms mean, accurate person segmentation 72.27 ms mean. Mask IoU against PP-HumanSeg was 0.965 at threshold 0.5. Not wired into the live compositor yet.
- **Foundation Models:** added `isocast-sidecar translate --backend foundation`; 13 segments translated in 19.48 s, with cleaner verse text than OPUS-MT. Saved as `samples/expected/genesis-foundation-captions.json`. Optional, not the default, and not open-weight.
- Details in `sidecar/apple/README.md`.

### Verification

- `cargo fmt --all --check` passed.
- `cargo clippy -p isocast-engine --lib -- -D warnings` passed.
- Engine tests passed: face crop, WGSL shader validation, matte, vision, spectrum (3).
- Protocol tests: 167 passed.
- Sidecar compile check passed.
- Release floating and multi toggle panels were exercised live, including per-speaker face loss, avatar swap, and recovery.

Still not built: native live PCM audio tap, streaming captions, live dubbing, active-speaker routing/diarization, and optional Vision segmentation wired into the engine.

---

# response: Live audio pipeline updates and limitations

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f838962001JVtNK4W8YayrG6", "time": "2026-12-22T20:48:47.470Z" }
```

Implemented and pushed the next live-stage slice to `main` at `5651417` (private).

### Now working

- **Native live PCM tap:** `isocast listen [program|source]` streams raw 48 kHz stereo f32le PCM through the new `audio_stream` daemon method. Source taps attach before the program mix, so dubbing output does not feed back into captions.
- **Live captions and translation:** `isocast-sidecar stage ... --live` runs RMS VAD on the PCM tap, a warm `whisper-server`, and a warm OPUS-MT translator. Live run: ASR 0.5–0.8 s and MT 0.1–0.5 s per utterance, with captions appearing about 1.2–1.8 s after speech ends. Non-speech markers such as `[BLANK_AUDIO]` are filtered out.
- **Live dubbing with both routing modes:**
  - `dubbing=on`: macOS `say -v Damayanti` generates 48 kHz WAV clips (0.9–1.8 s each) and patches the `dub` source live.
  - `dub_replaces_original=on`: original audio is muted and replaced. Recorded program audio matched generated Indonesian clips at 0.92–1.00 correlation while original English correlation stayed low.
  - Additional-track mode: recorded program audio contained both original English (0.70 correlation) and Indonesian clips (0.92–0.98).
  - Captions continue from the pre-mix source tap while the original is muted.
- **Multi-speaker live:** `multi-toggles.json` has `live` entries for speaker A/B. `stage --live` shares one Whisper server and translator across per-speaker taps, caption keys, and `dub-a`/`dub-b`. Both tracks produced captions, clips, and live source patches in testing.
- **Full-video matte + face crop:** `floating.toml` now has `matte` followed by `face_crop` on the full-video scene; `face_crop` and `background_removal` toggles combine and turn off independently. Floating circles remain matte-free.
- **Matte refinement:** added `matte.threshold` (default 0.5; samples 0.60). It reduces low-confidence halo; 0.68 removed more halo but punched holes in highlights, so 0.60 is used.
- **Apple Foundation refinement:** `foundation_translate_service.swift` keeps one warm session for `--live-translator foundation`. Release warm-up: 3.1 s including a test translation; live utterances translated in 726–750 ms with cleaner phrasing than OPUS-MT.
- **Apple `say`** now serves as the low-latency live dubbing voice; Chatterbox remains the offline pre-render path.

### Verification

- Protocol tests: **168 passed**
- Engine tests passed: shader validation, matte, face crop, vision, spectrum
- `cargo fmt --all --check` passed
- Targeted clippy (`engine`, `protocol`, `client`) passed with `-D warnings`
- Final release toggle matrix passed for all floating toggles: `floating_face`, `avatar_fallback`, `face_crop` (both sources), `background_removal` (full scene only), both subtitle toggles, `dubbing`, and `dub_replaces_original`
- Measured release multi run: 12 s, 360 frames per file, 0 dropped frames, 0 audio dropouts, 39–43% of one core, 208–218 MB RSS

Evidence is in `samples/expected/live-pipeline.md`, `samples/expected/README.md`, and `sidecar/README.md`.

### Remaining limitations

- Matte still leaves a visible hair/shoulder halo; threshold tuning does not fully remove it.
- Live dubbing is usable but arrives about 2.5–3.5 s after an utterance and the `say` voice is synthetic.
- Active-speaker auto-routing/diarization on a shared microphone is not built; multi-speaker live uses configured per-source tracks.
- Apple Vision person segmentation remains a measured prototype, not wired into the live matte filter.
- Long-duration (10–15 minute) release resource measurements are still unmeasured.

---

# prompt: Apple live dubbing voice options

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_29f871e99001RCwGtKBmIc3cG4", "time": "2026-12-22T20:53:50.452Z" }
```

> Apple say now serves as the low-latency live dubbing voice; Chatterbox remains the offline pre-render path.

you can also consider bevry-vibes/say-voice for siri voices

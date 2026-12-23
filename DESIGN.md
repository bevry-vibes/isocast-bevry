Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>

# DESIGN.md — Isocast Speaker Stage (Bevry fork)

**Status:** evergreen design reference · last revised 2026-12-24 · fork of <https://github.com/anomalyco/isocast>

This document records what is true now, why it is true, and what would make the fork revisit a decision. It is not a changelog. Dated work lives in [`.plans/`](.plans/).

## 1. Problem and goals

The owner wants real-time speaker effects for a 16 GB Apple Silicon Mac mini (M1). The effects are:

- face auto-crop;
- human-only background removal;
- a circular audio spectrum around the face or avatar;
- multi-speaker per-speaker effects, live captions, translated captions, and dubbing into another audio track.

The base is the MIT OR Apache-2.0 Isocast studio engine, not OBS. The default effects path uses only open-source code and open-weight models. Apple Foundation Models translation and Siri voices remain opt-in comparison paths; the Apple Vision matte prototype was rejected (poster/wall halo, not realtime) and removed. Background removal must be realtime and clean, or it is a failure.

Goals for this fork:

- keep an Isocast-native path that records, streams, and composites locally on source media and live devices;
- add a small native effects spine where stock Isocast has no equivalent;
- test every effect with the owner-provided samples in `samples/`;
- keep the fork rebaseable on upstream `anomalyco/isocast`;
- record measured M1 results and mark unmeasured items clearly.

Non-goals:

- keeping OBS in the capture or effects path;
- making Foundation Models or other proprietary model pipelines the default;
- copying OBS plugin code;
- shipping a custom app bundle before engine features exist.

## 2. Architecture

| Part | Choice | Reason |
| --- | --- | --- |
| Base engine | Fork of `anomalyco/isocast`, initially at commit `60d13ab` (v0.0.12), merged with upstream 0.0.16 at `52be36d` (merge `84f7aa3`) | MIT OR Apache-2.0, Rust, wgpu compositor, scenes as data, ISO recording, multi-canvas, CLI, and MCP. |
| Local fork | `bevry-vibes/isocast-bevry` | Keeps upstream reachable as `upstream`; new work stays in this fork under RPL-1.5. |
| App for real runs | Installed signed `Isocast (Bevry).app` (fork 0.0.16) at `~/Applications`; original `/Applications/Isocast.app` stays untouched | Isocast Engine holds the macOS TCC grants and turns the setup into captures and outputs. |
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
| `spectrum` filter | Implemented | Mixer FFT analyzer with 64 log bands, GPU binding 7, WGSL radial bars, glow, palette, and opacity. Bars composite over the input picture: a transparent colour source shows only bars, while a camera/face-cropped source keeps its picture underneath. No data-store band keys yet. |
| `face_crop` filter | Implemented | YuNet (MIT) via tract, 8 fps default detection, latest-frame-wins worker, aspect-correct eased square crop, hold time, and `stage.face.<source>.*` keys. Centers horizontally on the midpoint of YuNet's eye landmarks (box center fallback), so sideways/angled faces stay centered. `mode = "sitting"` (default; older `follow` loads here) is relaxed with movement-scaled time constants up to seconds for small shifts; `standing` is responsive; `locked` keeps the first crop. Settings changes apply live. Empty inline text items draw nothing at all, so a subtitle box's background, border, and shadow disappear while its caption key has no words. |
| Circular face mask | Implemented in sample setups | A pixel-space `shape_mask` circle on the face source in a square item with `fit = "cover"`. Uniform cover scaling crops the sides and maps the circle to a true circle matching the spectrum ring; no stretching or squashing. |
| `matte` filter | Implemented for full-frame scenes | Default `backend = "modnet"` (MODNet Apache-2.0 portrait matting via a persistent ONNX Runtime helper with tract fallback), protocol defaults 30 fps, temporal 1.0, feather 0.06, threshold 0.5 (samples use 0.60); legacy `backend = "pphumanseg"` via tract remains. All use the 192×192 mask texture, temporal blend, feather, and probability threshold; used by full-frame scenes and combines with `face_crop`. MODNet 320×192 letterboxed 16:9 capture (content 320×180), about 33 ms warm helper inference, sample threshold 0.60; frame-aligned matte pairs each mask with its copied source frame and presents that lagged pair, eliminating fast-motion halo/ghost patches. Final fork release run: 9 s full scene 270 frames/file, 0 drops; daemon ~26% CPU / 203 MB RSS, helper ~366% CPU / 142 MB RSS. The Apple Vision matte backend was removed after failing realtime quality (poster/wall halo). |
| Floating face circle and avatar fallback | Implemented in sidecar + sample setups | `floating.toml` keeps the original video background inside the circle. When the face is lost, the avatar item covers the still-visible source circle; the source keeps being tracked so the face restores in well under a second. |
| Live toggles | Implemented in sidecar | `isocast-sidecar stage` serves a local panel and API for floating circle, avatar fallback, face crop, full-video background removal, subtitles, dubbing, and dub-replaces-original. Without `--isocast`/`ISOCAST_BIN` it uses the installed `Isocast (Bevry).app` CLI when present, and subtitle toggles show or hide every scene's text items bound to the toggled caption data keys. |
| Filters dialog and microphone subtitles | Implemented in `Isocast (Bevry).app` | Speaker Stage effects live in the standard source Filters → Effect Filters dialog (schema-built fields/dropdowns for every video filter; enable, reorder, remove, reset; `spectrum` overlays its bars). Subtitles are a `subtitles` audio filter on the microphone source (Audio Filters): the app starts/stops the local caption sidecar automatically for the first enabled subtitles filter, using its ASR/translation/language settings. The engine overlays caption.<source>.en/.id only in scenes showing that source, centered at the bottom, unless the scene already has text items bound to those keys. Edit Transform no longer carries effects/subtitles sections. |
| Engine and model choices (preview) | Implemented | Visual choices are dropdowns in the source Filters dialog: Matte → Backend (MODNet realtime / PP-HumanSeg legacy) and Face crop → Mode (Sitting chill / Standing responsive / Locked still). The Subtitles microphone audio filter has dropdowns for ASR engine (Whisper / Trelis), Translation backend (OPUS-MT / Apple Foundation Models), and source/target language (en / id). The `isocast-sidecar stage --live` web panel keeps Models and engines dropdowns for Captions ASR, Caption translation, and Dubbing voice (ArboTTS / macOS say / Siri / Trelis); changing one stops and restarts the live pipeline with that engine and reloads models. Optional runtimes and weights stay outside the app bundle (downloaded/cached under <SCRATCH_VOLUME> or uv envs), so the build stays light; a production release can keep only the defaults. Voxtral is not in the pickers because it lacks Indonesian support and is 3–4× slower than realtime via MLX on this M1. |
| Multi-speaker floating stage | Implemented in sample setup | `multi.toml` has two floating speakers (separate face crops, circles, audio-reactive rings, caption keys, avatar fallbacks, dub tracks) plus a `multi-full` scene where both speakers are MODNet background-removed cutouts in 16:9 cells with both caption pairs; `dim` filters on speakers/rings/full sources support active-speaker focus and `background_removal` toggles the two full-source mattes. `multi-toggles.json` exposes per-speaker and shared toggles. Release 8 s `multi-full` run: 240 frames/file, 0 drops, 0 audio dropouts; daemon 51% CPU / 255 MB RSS, each MODNet helper 286–290% CPU / 117 MB RSS. |
| Captions and translation | Implemented in `sidecar/` | Offline: whisper.cpp `small.en-q5_1` + OPUS-MT `en->id`, 28.16 s for 73.5 s of audio. Live: `stage --live` taps PCM, runs RMS VAD, warm `whisper-server`, and warm OPUS-MT; finalized utterances are prioritized, and while speech is still in progress the tap emits a partial clip every `--partial-interval` (default 0.9 s, 0 disables) so captions update live with stale results discarded by publish sequence. Release 12 s run: 9 partials + 5 finals, 0 failures, partial ASR 426–466 ms / MT 99–184 ms, final ASR 414–480 ms / MT 108–173 ms, 0 drops; `samples/expected/floating-partial.jpg`. Optional Apple Foundation Models translator measured at 19.48 s for 13 offline segments; live `--live-translator foundation` keeps one warm Foundation session (3.1–3.7 s warm-up; 0.67–0.87 s/utterance). |
| Dubbing | Implemented live and offline | Default live path is open-weight ArboTTS (`--dub-engine arbo`): Apache-2.0 Nina v3.0.0 (female) and Omar v3.1.0 (male) ONNX weights through persistent `sidecar/tts/arbotts_tts_service.py` (MIT frontend vendored, SHA-256 verified download to cache), producing 48 kHz WAV clips; warm synthesis 29–405 ms per clip in the 15 s live run (vs 0.9–1.8 s for `say`), with startup pre-warm, a queued dubbing worker, and per-source clip pacing so later utterances do not cut earlier translations off. Recorded program audio matched all five full clips at 0.829–1.000 correlation with 0 drops. Optional `--dub-engine say` (macOS Damayanti) and `--dub-engine siri` (AVSpeechSynthesizer via `siri_tts_service.swift`, English `catherine` 5.0 s cold / 1.6 s warm, no Indonesian Siri voice installed) remain Apple comparisons. Offline Chatterbox-TTS-Indonesian stays useful for pre-rendering. |
| PCM audio tap | Implemented | Engine program tap and source-before-mix tap → daemon `audio_stream` streaming method → `isocast listen [program|source]` raw 48 kHz stereo f32le PCM. Used by the live sidecar. |
| Multi-speaker live tracks | Implemented in sidecar | `multi-toggles.json` has a `live` list with per-speaker `dub_voice` (Speaker A `nina`, Speaker B `omar`); `stage --live` shares one Whisper server and one OPUS-MT model across per-speaker audio taps, caption keys, and dub sources, and pre-warms one ArboTTS voice per speaker. 16 s release run: both speakers captioned and dubbed (28–428 ms warm synthesis), 480 frames/file, 0 drops, 0 audio dropouts; per-source pacing waits kept clips uncut. Live RMS also drives `active_speaker_focus`: the loudest speaking source stays bright while other speakers' `dim` color-correction filter is enabled (1.5× lead hysteresis, 0.15 s confirmation); verified both directions on the release engine (`multi-active-a.jpg`, `multi-active-b.jpg`) and A→B switching in one two-source run. For one shared microphone, `shared_mic.toml` / `shared-mic-toggles.json` use `LiveSharedMicCaptioner`: SpeechBrain ECAPA-VoxCeleb (Apache-2.0, the same ECAPA embedder Trelis Tiron uses for linking) embeds each VAD utterance and online cosine clustering (threshold 0.45, first-heard slot order) routes captions, translations, per-speaker ArboTTS dubs, and active-speaker dimming. 15 s release run: 8 utterances consistently attributed across two synthetic voices (embed 27–146 ms, ASR 784–965 ms, MT 226–364 ms, TTS 80–139 ms), active speaker switched across slots, 450 frames/file, 0 drops, 0 dropouts; 17 s replace-mode run matched generated dub clips at 0.816–0.980 correlation with 510 frames, 0 drops, 0 dropouts (`shared-mic-a.jpg`, `shared-mic-b.jpg`). Trelis Tiron batch diarization is available as `isocast-sidecar diarize` (MPS fp16: 36.0 s load, 36.5 s for 15.79 s, 2 speakers, 7 segments). Trelis streaming-transcription-1 is implemented as optional `transcribe --backend trelis` and `--asr-engine trelis` (20 languages incl. Indonesian; measured 122.9 s helper/model load + 1.31 s transcription on a 2.5 s clip; live 7 s run: 85.1 s load, 1.21–2.04 s/utterance, 210 frames, 0 drops). Trelis streaming-text-to-speech-1 is implemented as `speak` / optional `--dub-engine trelis` (6 languages, no Indonesian; measured 6.54 s load, 10.29 s for 2.40 s at 48 kHz; MPS fp16 unstable). Trelis streaming-multispeaker/speaker-separation weights lack published local inference runtimes, voice-isolator is x86-64 Linux only, and Indonesian remains unsupported by the Trelis TTS/voice options; ArboTTS and Whisper stay defaults. Reference-voice enrollment is not implemented (slots number in first-heard order). |
| Apple Vision matte backend | Removed | Rejected by the owner: the optional `backend = "vision"` helper produced a poster/wall halo and was not realtime-quality background removal. Code, helper, benchmark, and comparison frames were removed; only open-weight matte backends remain (MODNet default, PP-HumanSeg legacy). |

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
- Apple Foundation Models translation and Siri voices are opt-in prototypes in `sidecar/apple/`; Apple Vision was rejected for matte quality and removed. The default engine filters, matte, ASR, MT, and TTS stay open-weight. BRIA RMBG, BiRefNet-V2/withoutBG, SAM 3, and non-commercial weights are excluded.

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
- **2026-12-23:** Live captions must tap the original source before the program mix when dubbing can replace the dialogue; a program-mix tap heard the generated dub clips and could feed them back into ASR. The engine now offers both `program` and source-id taps.
- **2026-12-23:** The engine's monitor-only audio path produced periodic silent gaps in the PCM test; the program audio tap used by recordings gave gap-free audio, so the PCM tap attaches to the program audio routes. A source tap attaches to that source's audio route before the mixer.
- **2026-12-23:** ISO `source_audio` assignments lock the assigned source's files while recording. Live dubbing patches `dub` source files while recording, so the live floating/multi sample setups leave `dub` out of ISO `source_audio`; `dub.toml` remains the ISO routing example. The Chatterbox full track also has about 27 s of leading silence, so short recordings should use generated per-utterance clips or the first-verse clip.
- **2026-12-23:** The 720p speaker-sample fixture has near-silent audio (RMS about 0.005). Multi-speaker live verification therefore used the reading sample on both source tracks to prove independent caption and dub paths.
- **2026-12-23:** Owner rule: never stretch, bend, or squish a human; cropping may cut off any ratio, but only cut. `face_crop` now always keeps the source aspect ratio (zoom rectangle has equal normalized sides), floating circles use a pixel-space `shape_mask circle` in a square item with uniform `fit = "cover"` (no stretch), and MODNet capture letterboxes the 16:9 source (320×192, content 320×180) rather than squashing it. Earlier ellipse-mask stretch and full-video zoom distortion were wrong and are replaced.
- **2026-12-23:** MODNet through tract took roughly 0.25–0.4 s per frame and lagged during fast motion, leaving ghost halo. A persistent ONNX Runtime helper (`sidecar/apple/modnet_onnx_service.py`, 4 threads) brought warm inference to 22 ms at 224×128 and about 33 ms at the final 320×192 letterboxed capture; with frame-aligned matte at 30 fps the sample full scene keeps only the person and limbs with natural aspect, no motion halo, and 0 dropped frames.
- **2026-12-23:** Live dubbing default moved to the open-weight path: ArboTTS Nina/Omar v3 (MIT frontend vendored under `sidecar/tts/arbotts`, Apache-2.0 weights downloaded once and SHA-256 checked) via a persistent helper. Warm synthesis is 29–405 ms instead of `say`'s 0.9–1.8 s; Whisper multilingual transcription of generated clips matched Nina 4/5 sentences vs `say` 2/5. Startup pre-warm avoids a cold first-clip lag, and a queued dubbing worker waits for the current clip on a dub source to finish (`clip + 50 ms`) before patching the next, so later utterances no longer truncate earlier translations. macOS `say` and Siri remain optional comparisons.
- Isocast browser sources cost about 40% of one core at 1080p30 on M2 in upstream tests. Native FFT, WGSL spectrum, and bound text are the default path.
- Shared frames are outbound only in stock Isocast. A reverse frame-injection path is not available today.
- **2026-12-24:** The fork now runs on Fedora 45 x86-64 (Framework 13, Ryzen 5 7640U, Radeon 760M RADV, 14.9 GiB reported RAM, no CUDA). The sidecar uses `ffmpeg` when macOS `afconvert`/`avconvert` are absent, resolves non-macOS model/work paths under `~/.cache/isocast` (or `ISOCAST_CACHE_DIR` and per-model env overrides), defaults Trelis device to `auto` (CUDA, then MPS, then CPU) with bf16 auto dtype on CPU/CUDA, hides and rejects macOS-only engines (`say`, Siri, Apple Foundation Models) on Linux, and resolves the CLI from `ISOCAST_BIN`, the repo/target build, or `PATH`. Measured release runs: 1080p30 floating effects and MODNet/PP-HumanSeg full scenes gave 270 frames/file with 0 drops in 9 s; live Whisper + OPUS-MT + ArboTTS ran 15 s with 0 drops and 5 dub clips (the last truncated by the slower ~2.3 s CPU ASR); shared-mic ECAPA attributed 8 utterances correctly with 478 frames and 2 dropped frames in 16 s. The CPU is slower than M1 for Whisper ASR and faster for the MODNet helper (22.6 ms warm) and Tiron CPU bf16 (1.52× realtime).
- **2026-12-24:** The Trelis streaming ASR loader was OOM-killed on the 16 GB Fedora machine because it built a float32 model and held a second state-dict copy. It now constructs the model on the PyTorch meta device and assigns bf16 weights directly, then rebuilds the non-persistent positional/RoPE buffers; peak RSS dropped to 5.4 GB and load to 4.6 s.
- **2026-12-24:** Linux-only and CPU trials: Trelis voice-isolator (x86-64 Linux ELF) loads in 0.12 s and runs at RTF 0.034 (~29× realtime), but is not integrated; Trelis TTS 1 and 2 run on CPU bf16 at 2.7× and 3.2× slower than realtime; Tiron batch diarization runs at 1.52× realtime on CPU bf16; Voxtral Realtime Q4_K_M via voxtral.cpp runs 1.5× slower than realtime on CPU (Vulkan decoder segfaults on RADV); dodo MicroMatte-v3 WebGPU reaches 55.6 fps pipelined on the Radeon 760M. See `docs/model-trials.md`.

## 5. Decision register

| Decision | Reason | Reopen when |
| --- | --- | --- |
| Fork Isocast instead of a separate plugin monorepo | Native effects need camera frames, dynamic uniforms, mixer access, and output integration that plugins cannot reach today. | Upstream ships plugin video sources with frame injection and audio taps. |
| Retire OBS | Owner directive; Isocast gives permissive code, scenes as data, ISO, multi-canvas, and CLI/MCP. | A hard OBS-only requirement appears and the virtual-camera bridge fails. |
| Native Rust/WGSL effects spine | Keeps latency and sync in the compositor; avoids GPL plugin code and browser CPU cost. | Upstream accepts equivalent features or a mature plugin tier covers them. |
| RPL-1.5 for new work, upstream licences for inherited code | Follows Bevry licence policy without removing upstream terms. | Owner changes the licence policy. |
| Committed 720p proxies; originals local | Public forks cannot upload new Git LFS objects, and GitHub caps files at 100 MB. | A non-fork release needs full-resolution fixtures, or LFS works. |
| Start with sample media, then live devices | Samples are deterministic and need no capture permissions; live camera tests follow after the pipeline is stable. | Sample tests no longer represent capture edge cases. |
| Keep the fork's Slint app (`isocast-ui`) after upstream removed the Slint app in 0.0.16 | The fork's Filters, Subtitles, Follow scene UI, and TCC identity live in `isocast-ui`; upstream's Rune app is schema-driven and should render the protocol's new filter fields, but it lacks the subtitles sidecar lifecycle, auto-added microphone scene item, and Follow scene control. | Rune reaches parity with those fork features, or the fork ports them and switches `scripts/release.sh` and `scripts/bevry-app.sh` to `isocast-rune`. |

## 6. Open items

- Active-speaker routing: per-source taps still support energy-based active-speaker emphasis, and shared-microphone diarization is now implemented with ECAPA online clustering (`shared-mic.toml`). Remaining refinements: reference-voice enrollment for fixed identities, stronger live diarization model if a fast local runtime becomes available, and Trelis streaming-multispeaker local inference if Trelis publishes its FDDT code.
- Live dubbing quality and timing: open-weight ArboTTS now synthesizes in 29–405 ms warm with full-clip playback, and captions now update during speech via interim partials while dubbing waits for the finalized utterance. Next candidates: earlier dubbing triggers from stable partial clauses, tighter endpointing, an Indonesian Siri voice (none installed here), and more natural open-weight Indonesian voices.
- **2026-12-23:** Multi-speaker active routing is energy-based per source tap rather than shared-mic diarization: taps report per-frame RMS, the loudest speaker with hysteresis drives `[active]` state, and StageController enables a `dim` color-correction filter on the other speakers' circle and ring. Two `.m4v`-less audio test sources proved A→B switching; a shared microphone still needs a diarization model if speakers are not on separate tracks.
- Live Apple Foundation translator now uses a persistent warm session (`foundation_translate_service.swift`); remaining work is prompt/quality tuning and deciding when its cleaner output is worth its slower per-utterance latency than OPUS-MT.
- Improve matte edges beyond MODNet/PP-HumanSeg (some hair/chair edge bits remain on the multi-full frame). Apple Vision matte was rejected and removed.
- Refine MODNet matte edges further and compare additional open-weight face, matte, ASR, MT, and TTS models.
- Measure long-duration (10–15 minute) release CPU/memory and thermal behavior with the live pipeline; short clip runs are recorded, long runs are **unmeasured**.
- Test Isocast Virtual Camera and OBS 33.0.3 compatibility only if needed later.
- **2026-12-24:** Fedora follow-ups: build and verify `isocast-browser` (the Rune desktop app `isocast-rune` builds and is linked as `~/.local/bin/isocast-ui` for the launcher); improve CPU Whisper latency (about 2.0–2.3 s/utterance versus M1 0.4–0.8 s) and shared-mic frame budget (2 of 480 frames dropped in one 16 s run); decide whether to integrate Trelis voice-isolator as an optional pre-ASR filter, a dodo WebGPU matte path, or Voxtral GGUF (trial only; Voxtral and TTS options lack Indonesian).


- **2026-12-23:** Background removal is realtime and clean or it is a failure (owner rule). The asynchronous MODNet mask lagged the live frame by a few frames, so fast head turns exposed poster/wall patches. The matte filter now copies frames into a bounded per-source ring, tags each capture with a sequence number, uploads a mask only when its matching frame is in the ring, and renders that paired delayed frame so mask and picture always line up. Sampled multi-full frames through motion are clean with 0 drops; exact added latency is unmeasured (a few frames at 30 fps). The rejected Apple Vision matte backend, helper, benchmark, and comparison images were removed; protocol matte defaults are now modnet, 30 fps, temporal 1.0.
- **2026-12-23:** Interim captions run through the same warm Whisper + OPUS-MT pipeline on newest-only partial clips emitted by the audio tap every 0.9 s. Final utterances take priority and bump a publish sequence so stale partials cannot overwrite them; `--partial-interval 0` disables partials. Release run produced 9 partials + 5 finals in 12 s with 0 failures/drops and left no partial files.

- **2026-12-23:** Multi-person coverage now includes the full-frame option: `multi.toml` adds `full-a`/`full-b` sources with MODNet + `face_crop` + `dim`, a `multi-full` scene placing both 16:9 cells (880×495, uniform cover, no stretch) over the background, and `background_removal`/`face_crop`/subtitle toggles covering both `multi` and `multi-full`. Verified on the release engine with 0 drops; each full-source matte spawns its own MODNet helper.

- **2026-12-23:** Shared-microphone diarization implemented in `sidecar/`: `LiveSharedMicCaptioner` taps one mixed source, embeds each VAD utterance with SpeechBrain ECAPA-VoxCeleb (Apache-2.0), clusters online cosine embeddings (threshold 0.45), and routes warm Whisper + OPUS-MT captions, ArboTTS dubs, and active-speaker dimming per speaker slot. Trelis models were evaluated: `Trelis/tiron` (Apache-2.0) is integrated as batch `isocast-sidecar diarize` with the pinned `TrelisResearch/tiron` harness (measured 36.0 s load + 36.5 s for 15.79 s on M1 MPS fp16, 2 speakers / 7 segments) but is too slow for live per-utterance use; `streaming-multispeaker-transcription-1`, `speaker-separation-1`, `streaming-transcription-1`, and `streaming-text-to-speech-1` were reviewed and not integrated (no published local runtime for the first two, no Indonesian for separation/TTS; streaming-transcription-1 remains a future ASR candidate). See `sidecar/trelis/README.md`.
- **2026-12-23:** The fork app now coexists with upstream: `/Applications/Isocast.app` is the original Developer ID 0.0.12 app restored with its prior state and TCC grants; our build is `~/Applications/Isocast (Bevry).app` (bundle id `dev.isocast.bevry`, helper `dev.isocast.bevry.engine`, dock/menu name `Isocast (Bevry)`), built by `scripts/bevry-app.sh` with protocol `ISOCAST_DEFAULT_SUPPORT` baked to `~/Library/Application Support/Isocast Bevry` (plus runtime `ISOCAST_SUPPORT` override) so state, sockets, and TCC identity stay separate. The script re-signs the app, engine helper, CLI, and camera extension with the stable local `Bevry Self-Signing` identity when present (else ad-hoc): an ad-hoc signature's designated requirement is its cdhash, so every rebuild resets Screen Recording permission and re-prompts; the stable certificate requirement keeps TCC grants across later rebuilds. Fork permissions are granted independently of upstream. When a signature changes or System Settings keeps a stale row, reset only this bundle's grant (`tccutil reset ScreenCapture dev.isocast.bevry`, per `bevry-vibes/macos-tcc`), launch the installed app with `open` rather than its inner binary, and relaunch after granting because TCC caches the decision per process (per `bevry-vibes/skills/automate.md` and `build.md`).

- **2026-12-23:** Implemented all viable Trelis models for the stage: `streaming-transcription-1` (optional 20-language ASR incl. Indonesian, vendored Open ASR Leaderboard 480 ms block-causal helper with transformers 5.27.1 in an isolated uv env), `streaming-text-to-speech-1` (optional 6-language Qwen3-TTS 0.6B voice-clone helper via `qwen-tts` plus the 12 Hz tokenizer; no Indonesian; not realtime on M1), and Tiron batch diarization. Reviewed `streaming-multispeaker-transcription-1` and `speaker-separation-1` (weights only, no local runtime code), `voice-isolator` (x86-64 Linux ELF), and barge-in/duplex models (different task). Trials of other repositories: dodo MicroMatte-v3 (2.6 MB FP16, ran upstream CPU reference + RGB FGF in Deno/PyTorch; 1.57–1.73 s/frame on CPU; soft wall/hair halo worse than MODNet 320×192 threshold 0.60, not integrated; comparison `samples/expected/dodo-matte-comparison.jpg`), NeuTTS (package imports but weights are gated and use the non-OSI NeuTTS Open License v1.1, no Indonesian; excluded by project policy), and Haru (Apache-2.0 Haru-4B 10.54 GB full-duplex dialogue, 9 languages no Indonesian; cloned repo and ran MLX tiny-config tests: 39 passed/3 skipped in 26 s; no 4B checkpoint downloaded; not integrated). See `sidecar/trelis/README.md` and `docs/model-trials.md`.

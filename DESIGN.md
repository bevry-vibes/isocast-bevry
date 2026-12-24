Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>

# DESIGN.md — Isocast Speaker Stage (Bevry fork)

**Status:** evergreen design reference · last revised 2026-12-25 · fork of <https://github.com/anomalyco/isocast>

This document records what is true now, why it is true, and what would make the fork revisit a decision. It is not a changelog. Dated work lives in [`.plans/`](.plans/).

## 1. Problem and goals

The owner wants real-time speaker effects for a 16 GB Apple Silicon Mac mini (M1). The effects are:

- face auto-crop;
- human-only background removal;
- a circular audio spectrum around the face or avatar, plus standalone Audio Spectrum sources with non-circular styles;
- a Face Avatar Fallback for when no face is found;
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
| Native speech subsystem | isocast-speech crate inside the engine; no Python, sidecar process, or socket service | whisper.cpp, ONNX Runtime (ArboTTS, OPUS-MT, ECAPA), energy VAD, timed cues, tx3g/SRT subtitle outputs, dub buses and model registry run in-process. |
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
4. **Captions and dubbing.** Pre-mix source taps feed native speech workers in the engine: VAD -> shared Whisper ASR -> optional OPUS-MT -> timed cues and data keys, or ArboTTS PCM scheduled into a native dub bus and separate recording track.

### 2.2 Implemented in the fork (2026-12-23)

| Piece | State | Notes |
| --- | --- | --- |
| `circle_spectrum` filter | Implemented | Combined aspect-correct pixel-space circular crop and optional radial FFT ring (64 log bands, binding 7). `radius` sets the circle/inner bar edge; `spectrum = false` disables bars and glow so only the circular crop remains. Replaces separate `shape_mask` circle + `spectrum` in speaker-stage samples. Legacy `spectrum` still loads in old setups but is hidden from the Rune Add Filter menu. |
| `face_avatar` filter | Implemented | Shows a preset avatar image while no face is found; face-found state is shared down the ordered filter chain (`crop_rect.face.x`). Consumes an earlier Face Crop tracker when present and otherwise runs its own YuNet detection for later filters. |
| `audio_spectrum` source | Implemented | Selects an audio source (or `"program"`) and renders an array of spectrum layers (`bars`, `mirrored`, `horizontal`, `wave`, `circular`) on a transparent canvas from live mixer FFT bands. Rune exposes the audio-source picker and layer editor. |
| `face_crop` filter | Implemented | YuNet (MIT) via tract, 8 fps default detection, latest-frame-wins worker, aspect-correct eased square crop, hold time, and `stage.face.<source>.*` keys. Centers horizontally on the midpoint of YuNet's eye landmarks (box center fallback), so sideways/angled faces stay centered. `mode = "sitting"` (default; older `follow` loads here) is relaxed with movement-scaled time constants up to seconds for small shifts; `standing` is responsive; `locked` keeps the first crop. Settings changes apply live. Empty inline text items draw nothing at all, so a subtitle box's background, border, and shadow disappear while its caption key has no words. |
| `circle_spectrum` + `face_avatar` sample framing | Implemented in sample setups | `circle_spectrum` uses pixel-space circles (uniform `fit = "cover"` in a square item, no stretching) and optional radial bars; `face_avatar` shows `samples/avatar.jpeg` when no face is found. The face-found state trickles down the ordered chain: after `face_crop` the fallback reuses its detector and starts none; without an earlier provider it runs its own YuNet tracker and exposes face-found to later filters (`crop_rect.face.x`). |
| `background_removal` filter | Implemented for full-frame scenes | Renamed from `matte` (legacy `kind = "matte"` is a serde alias). Default `backend = "modnet"` (MODNet Apache-2.0 portrait matting via a persistent ONNX Runtime helper with tract fallback), protocol defaults 30 fps, temporal 1.0, feather 0.06, threshold 0.5 (samples use 0.60); legacy `backend = "pphumanseg"` via tract remains. All use the 192×192 mask texture, temporal blend, feather, and probability threshold; used by full-frame scenes and combines with `face_crop`. MODNet 320×192 letterboxed 16:9 capture (content 320×180), about 33 ms warm helper inference, sample threshold 0.60; frame-aligned matte pairs each mask with its copied source frame and presents that lagged pair, eliminating fast-motion halo/ghost patches. Final fork release run: 9 s full scene 270 frames/file, 0 drops; daemon ~26% CPU / 203 MB RSS, helper ~366% CPU / 142 MB RSS. The Apple Vision matte backend was removed after failing realtime quality (poster/wall halo). |
| Floating face circle and avatar fallback | Implemented in Rune sample setups | floating.toml uses `face_crop`, `face_avatar` and `circle_spectrum` on the reading source; when the face is lost the preset avatar replaces the picture inside the same circle and tracking restores the face quickly. Scenes use explicit subtitles sources; no auto overlay or sidecar toggles exist. |
| Live controls | Implemented in Rune | Standard Rune Properties/Filters/Mixer/Transform controls replace the retired sidecar panel and JSON toggle files. Follow scene, subtitle filtering, embedding flags, dubbing and replace-original are schema-backed protocol fields. |
| Rune filters and subtitles | Implemented in Rune | Rune renders schema-built source/filter forms with streamlined fork labels (Background Removal, Face Crop, Face Avatar Fallback, Circle & Spectrum, Audio Spectrum) and a spectra layer editor. Add Source -> Audio Subtitles & Dubbing creates a speech source; Add Source -> Subtitles creates a styled subtitle textbox referencing a speech source and language. Old subtitles/dubbing audio filters were removed; Slint crates/vendor were removed. |
| Engine and model choices | Implemented | Dropdowns cover Matte backend (MODNet/PP-HumanSeg) and Face mode, plus Subtitles ASR/translator/language and Dubbing TTS/voice/language/output modes. Native model statuses and warnings appear in isocast status --json under engine.speech and Settings -> Advanced. Optional macOS voices are adapters only; defaults are open-weight. macOS say works through the optional DubbingTts::Say adapter (Damayanti for Indonesian, Samantha for English when no custom voice is set); Siri and Apple Foundation Models adapters are not implemented and warn/fall back. |
| Multi-speaker floating stage | Implemented in sample setup | multi.toml has two floating speakers with Circle & Spectrum, Face Avatar Fallback, speech sources carrying subtitles and dubbing outputs, explicit subtitle sources for each language, and the multi-full Background Removal scene. Program recordings automatically carry separate dub tracks for each separate_track dubbing output. |
| Captions and translation | Implemented natively | isocast-speech runs in-process whisper.cpp with energy VAD/partials and OPUS-MT through ONNX Runtime. The engine shares warm models, publishes timed cues to CueStore and derives live caption keys. none target skips translator loading. Diarized shared-microphone pipelines publish caption.<source>.s<N>.<language> keys and mixed keys. Sidecar files (.srt, or .<lang>.srt for multiple languages) are written alongside recordings when embed_file = true, with take/pause mapping. MOV/MP4/M4V recordings get embedded tx3g timed-text tracks (language-tagged, one per language) when embed_container = true; silent gaps use empty samples. RTMP/FLV has no standard timed-text track, so live caption data keys and rendered subtitle sources remain the fallback; stream subtitle metadata is not implemented. |
| Dubbing | Implemented natively | Speech-source dubbing outputs share ASR/translation with subtitles, synthesize with the native ArboTTS frontend and Apache-2.0 Nina/Omar ONNX weights over ONNX Runtime, and schedule PCM directly into a native dub bus. separate_track adds a dub audio track to program recordings and Enhanced RTMP streams (track 1 reserved for Twitch VOD; audioTrackIdInfoMap carries language, stable name and voice); replace_original mutes the source in the program mix. Output is 48 kHz mono f32; no temporary WAV or file patching. |
| PCM audio tap | Retained as diagnostic | Engine source-before-mix and program taps remain available through audio_stream and isocast listen; the speech subsystem no longer uses an external listen/sidecar child workflow. |
| Multi-speaker diarization | Implemented for live captions/dubs, active-speaker focus and offline batch | isocast-speech::EcapaEmbedder runs the Apache-2.0 ECAPA-VoxCeleb ONNX model in-process through ONNX Runtime and OnlineDiarizer clusters embeddings with online cosine similarity. Shared-microphone speech sources set diarize/speaker_count/diarizer_threshold; live cues publish caption.<source>.s<N>.<language> keys plus the mixed key under the speech source id, and dubbing outputs with speaker = N synthesize only that slot as separate dub tracks. The speech worker publishes speaker.<source>.active (and speaker.active) data keys from final diarized utterances until the cue hold expires; color_correction filters with focus_speaker/focus_source apply only while another slot speaks (enabled on shared-mic.toml speakers and rings). Offline isocast speech diarize and speech_diarize use the same embedder/clusterer (verified on the two-voice sample). |
| Apple Vision matte backend | Removed | Rejected by the owner for poster/wall halo; only open-weight matte backends remain (in-process MODNet via tract default, PP-HumanSeg legacy). Python MODNet helper was removed. |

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
- Do not edit originals or proxies. Keep generated media, model weights, and caches outside the repository. Put anything over 1 GB under `<SCRATCH_VOLUME>/Cache/isocast-bevry/`.
- The previous sidecar captions baseline is kept only as historical measurement in docs/model-trials.md; the native engine now produces cues directly.

### 3.3 Licences

- Inherited upstream Isocast code keeps MIT OR Apache-2.0.
- New fork code, docs, and automation are RPL-1.5.
- Model choices must be open-weight and commercially usable. Current shortlist:
  - face crop: YuNet (MIT) or MediaPipe Face Detector (Apache-2.0);
  - matte: MediaPipe SelfieSegmenter, PP-HumanSeg, or MODNet (all Apache-2.0); RVM is GPL-3.0-only and stays optional outside the core;
  - ASR: Whisper family (MIT) or Rumble-2-Flash (Apache-2.0, Indonesian);
  - MT: Hy-MT2/3-1.8B or OPUS-MT (Apache-2.0);
  - TTS: ZONOS3-Mini or Audio8-TTS-Realistic-Air (Apache-2.0, Indonesian); VelvetVoice/Kokoro for English.
- Apple Foundation Models translation and Siri voices remain optional native platform adapters only; the Python sidecar and its helpers were removed. The default engine filters, matte, ASR, MT, and TTS stay open-weight. BRIA RMBG, BiRefNet-V2/withoutBG, SAM 3, and non-commercial weights are excluded.

### 3.4 Data and scene contract

- Setup documents hold stable scene/source/filter definitions.
- Runtime tracker values, FFT bands, captions, and translations use the engine data store or live engine state, not setup revisions.
- Caption keys use names such as `caption.en` and `caption.id`; the multi-speaker setup uses `caption.a.en`, `caption.a.id`, `caption.b.en`, and `caption.b.id`. Text content items bind to them with `data = "key"`.
- Floating circle sources use `face_crop` + `face_avatar` + `circle_spectrum`; `background_removal` belongs to full-frame scenes only.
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

- **2026-12-24:** Native speech completion pass: removed the remaining sidecar and Slint artifacts; added in-process ECAPA ONNX speaker embeddings (Apache-2.0 `kenrunio/transcriber-speaker-onnx` conversion), offline `speech_diarize` and `isocast speech diarize`; exposed `speech_transcribe`, `speech_translate`, `speech_speak` and `speech_diarize` through the daemon protocol and MCP `call`; added optional macOS `say` dubbing; wrote SRT sidecars with pause mapping and embedded language-tagged tx3g timed-text tracks into finished MOV/MP4/M4V recordings by rewriting them with `isocast-mux::timed_text`. Live shared-microphone diarization in the engine speech worker publishes `caption.<source>.s<N>.<language>` and mixed keys, and routes `dubbing` filters with `speaker = N` to separate dub tracks (verified live; s1/s2 keys and `dub-a`/`dub-b` tracks present). Container embed verified with `avmediainfo`: two tx3g tracks with `eng`/`ind` language codes and intact video/audio media. Rebuilt and installed the Rune app (build 1798095895) with system-only dylib dependencies (whisper.cpp and ONNX Runtime dlopen at runtime), stable `Bevry Self-Signing` signature, working relaunch and all four TCC permissions retained. M1 release measurements: Whisper multilingual GPU warm 510 ms/2 s clip (load 558 ms), OPUS-MT warm 251 ms (load 514 ms), ArboTTS warm 60–68 ms/2.4 s clip (load 398 ms), ECAPA warm 63–66 ms (load 284 ms), all-model RSS ~1.04 GiB; 15 s shared-mic recording 450 frames, 0 drops/0 audio dropouts, CPU avg ~39% / peak 111% one core, RSS ~1.15 GiB; 9 s full-scene MODNet recording 270 frames, 0 drops/0 audio dropouts, CPU avg ~85% / peak 120% one core, RSS ~272 MiB. Long-duration runs are unmeasured; stream dub tracks and active-speaker focus were completed in the follow-up below; RTMP/FLV timed-text fallback and Foundation/Siri adapters remain open.
- **2026-12-24:** Stream dub tracks and active-speaker focus: engine speech workers compress separate dub PCM into program taps; the shared AAC encoder emits main, Twitch VOD and dub frames together, and the RTMP sender writes Enhanced RTMP audioTrackIdInfoMap metadata (ISO 639-2 language, stable track name, voice) with Twitch track 1 reserved for VOD and dub IDs after it (2, 3, … on Twitch; 1, 2, … elsewhere). Reconnects repeat headers/layout; explicit server refusal skips extra tracks with a diagnostic warning. Live mock-RTMP verification on M1: 15 s custom stream with shared-mic.toml sent tracks 0/1/2 (693 frames each, non-silent dub frames differing from live and each other, 0 audio dropouts, target 384 kb/s); 15 s Twitch stream with leave_out_of_vod sent tracks 0, VOD 1, dub 2 and 3 (692 frames each, 0 audio dropouts, target 512 kb/s). Diarized speech now publishes speaker.<source>.active and speaker.active data keys with cue-hold expiry; color_correction filters with focus_speaker/focus_source dim inactive slots only, and shared-mic.toml enables focus dimming on both speakers and rings. Protocol/filter/Rune tests cover the fields and Rune renders Focus speaker/Focus source. Live release daemon published speaker key transitions 1 -> 0 -> 1 -> 2 -> 0 -> 1; a release frame check with a focus dim filter on a static source measured mean luma 75.15 at slots 0/1 vs 48.79 at slot 2, restoring 75.15. Rebuilt and installed the Rune app after these changes (build 1798100416; output 0.0.16-bevry-20261224-162016) with stable signing, system-only dylibs, working relaunch and all four TCC permissions retained.

## 5. Decision register

| Decision | Reason | Reopen when |
| --- | --- | --- |
| Fork Isocast instead of a separate plugin monorepo | Native effects need camera frames, dynamic uniforms, mixer access, and output integration that plugins cannot reach today. | Upstream ships plugin video sources with frame injection and audio taps. |
| Retire OBS | Owner directive; Isocast gives permissive code, scenes as data, ISO, multi-canvas, and CLI/MCP. | A hard OBS-only requirement appears and the virtual-camera bridge fails. |
| Native Rust/WGSL effects spine | Keeps latency and sync in the compositor; avoids GPL plugin code and browser CPU cost. | Upstream accepts equivalent features or a mature plugin tier covers them. |
| RPL-1.5 for new work, upstream licences for inherited code | Follows Bevry licence policy without removing upstream terms. | Owner changes the licence policy. |
| Committed 720p proxies; originals local | Public forks cannot upload new Git LFS objects, and GitHub caps files at 100 MB. | A non-fork release needs full-resolution fixtures, or LFS works. |
| Start with sample media, then live devices | Samples are deterministic and need no capture permissions; live camera tests follow after the pipeline is stable. | Sample tests no longer represent capture edge cases. |
| Rune-only desktop app | Implemented | Slint crates, vendor patches, profiles and scripts were deleted. isocast-rune is the only desktop target; scripts/bevry-app.sh and scripts/release.sh build it. | Upstream changes the Rune target or a new desktop toolkit is chosen. |

## 6. Open items

- Active-speaker routing: shared-microphone diarization now runs ECAPA online clustering live for per-speaker caption keys, per-speaker dub tracks and focus dimming (`shared-mic.toml`: `color_correction` filters with `focus_speaker`/`focus_source` read `speaker.<source>.active`/`speaker.active` data keys from diarized slots). Manual multi-camera setups can still use explicit `dim` filters or scene edits; per-source RMS focus is not automatic. Remaining refinements: reference-voice enrollment for fixed identities, a stronger live diarization model if a fast local runtime becomes available, and Trelis streaming-multispeaker local inference if Trelis publishes its FDDT code.
- Live dubbing quality and timing: open-weight ArboTTS now synthesizes in 29–405 ms warm with full-clip playback, and captions now update during speech via interim partials while dubbing waits for the finalized utterance. Next candidates: earlier dubbing triggers from stable partial clauses, tighter endpointing, an Indonesian Siri voice (none installed here), and more natural open-weight Indonesian voices.
- **2026-12-23:** Multi-speaker active routing is energy-based per source tap rather than shared-mic diarization: taps report per-frame RMS, the loudest speaker with hysteresis drives `[active]` state, and StageController enables a `dim` color-correction filter on the other speakers' circle and ring. Two `.m4v`-less audio test sources proved A→B switching; a shared microphone still needs a diarization model if speakers are not on separate tracks.
- Live Apple Foundation translator now uses a persistent warm session (`foundation_translate_service.swift`); remaining work is prompt/quality tuning and deciding when its cleaner output is worth its slower per-utterance latency than OPUS-MT.
- Improve matte edges beyond MODNet/PP-HumanSeg (some hair/chair edge bits remain on the multi-full frame). Apple Vision matte was rejected and removed.
- Refine MODNet matte edges further and compare additional open-weight face, matte, ASR, MT, and TTS models.
- Measure long-duration (10–15 minute) release CPU/memory and thermal behavior with the live pipeline; short clip runs are recorded, long runs are **unmeasured**.
- Test Isocast Virtual Camera and OBS 33.0.3 compatibility only if needed later.
- **2026-12-24:** Fedora follow-ups: build and verify `isocast-browser` (the Rune desktop app `isocast-rune` builds and is linked as `~/.local/bin/isocast-ui` for the launcher); improve CPU Whisper latency (about 2.0–2.3 s/utterance versus M1 0.4–0.8 s) and shared-mic frame budget (2 of 480 frames dropped in one 16 s run); decide whether to integrate Trelis voice-isolator as an optional pre-ASR filter, a dodo WebGPU matte path, or Voxtral GGUF (trial only; Voxtral and TTS options lack Indonesian).


- **2026-12-25:** Added the shared **Audio Subtitles & Dubbing** speech source (replacing subtitles/dubbing audio filters; Subtitles textboxes select a speech source id and language; speech sources show in the Audio Mixer). Streamlined fork effects to **Background Removal** (renamed from Matte), **Face Crop**, **Face Avatar Fallback** (trickles face-found state down the filter chain and reuses an earlier Face Crop), **Circle & Spectrum** (combined circle crop + optional spectrum ring) and the **Audio Spectrum** source (array of bars/mirrored/horizontal/wave/circular layers). Fixed spectrum aspect ratio on non-square pictures, made filter eye toggles patch live previews, and fixed Audio Mixer listing of audio-only `follow_scene` sources (listed only while the current/preview scene shows them). Updated the owner's live installed-app collection and verified subtitles on its Floating Video and BG-Remove Video scenes.
- **2026-12-23:** Background removal is realtime and clean or it is a failure (owner rule). The asynchronous MODNet mask lagged the live frame by a few frames, so fast head turns exposed poster/wall patches. The matte filter now copies frames into a bounded per-source ring, tags each capture with a sequence number, uploads a mask only when its matching frame is in the ring, and renders that paired delayed frame so mask and picture always line up. Sampled multi-full frames through motion are clean with 0 drops; exact added latency is unmeasured (a few frames at 30 fps). The rejected Apple Vision matte backend, helper, benchmark, and comparison images were removed; protocol matte defaults are now modnet, 30 fps, temporal 1.0.
- **2026-12-23:** Interim captions run through the same warm Whisper + OPUS-MT pipeline on newest-only partial clips emitted by the audio tap every 0.9 s. Final utterances take priority and bump a publish sequence so stale partials cannot overwrite them; `--partial-interval 0` disables partials. Release run produced 9 partials + 5 finals in 12 s with 0 failures/drops and left no partial files.

- **2026-12-23:** Multi-person coverage now includes the full-frame option: `multi.toml` adds `full-a`/`full-b` sources with MODNet + `face_crop` + `dim`, a `multi-full` scene placing both 16:9 cells (880×495, uniform cover, no stretch) over the background, and `background_removal`/`face_crop`/subtitle toggles covering both `multi` and `multi-full`. Verified on the release engine with 0 drops; each full-source matte spawns its own MODNet helper.

- **2026-12-23:** Shared-microphone diarization implemented in `sidecar/`: `LiveSharedMicCaptioner` taps one mixed source, embeds each VAD utterance with SpeechBrain ECAPA-VoxCeleb (Apache-2.0), clusters online cosine embeddings (threshold 0.45), and routes warm Whisper + OPUS-MT captions, ArboTTS dubs, and active-speaker dimming per speaker slot. Trelis models were evaluated: `Trelis/tiron` (Apache-2.0) is integrated as batch `isocast-sidecar diarize` with the pinned `TrelisResearch/tiron` harness (measured 36.0 s load + 36.5 s for 15.79 s on M1 MPS fp16, 2 speakers / 7 segments) but is too slow for live per-utterance use; `streaming-multispeaker-transcription-1`, `speaker-separation-1`, `streaming-transcription-1`, and `streaming-text-to-speech-1` were reviewed and not integrated (no published local runtime for the first two, no Indonesian for separation/TTS; streaming-transcription-1 remains a future ASR candidate). See `sidecar/trelis/README.md`.
- **2026-12-23:** The fork app now coexists with upstream: `/Applications/Isocast.app` is the original Developer ID 0.0.12 app restored with its prior state and TCC grants; our build is `~/Applications/Isocast (Bevry).app` (bundle id `dev.isocast.bevry`, helper `dev.isocast.bevry.engine`, dock/menu name `Isocast (Bevry)`), built by `scripts/bevry-app.sh` with protocol `ISOCAST_DEFAULT_SUPPORT` baked to `~/Library/Application Support/Isocast Bevry` (plus runtime `ISOCAST_SUPPORT` override) so state, sockets, and TCC identity stay separate. The script re-signs the app, engine helper, CLI, and camera extension with the stable local `Bevry Self-Signing` identity when present (else ad-hoc): an ad-hoc signature's designated requirement is its cdhash, so every rebuild resets Screen Recording permission and re-prompts; the stable certificate requirement keeps TCC grants across later rebuilds. Fork permissions are granted independently of upstream. When a signature changes or System Settings keeps a stale row, reset only this bundle's grant (`tccutil reset ScreenCapture dev.isocast.bevry`, per `bevry-vibes/macos-tcc`), launch the installed app with `open` rather than its inner binary, and relaunch after granting because TCC caches the decision per process (per `bevry-vibes/skills/automate.md` and `build.md`).

- **2026-12-23:** Implemented all viable Trelis models for the stage: `streaming-transcription-1` (optional 20-language ASR incl. Indonesian, vendored Open ASR Leaderboard 480 ms block-causal helper with transformers 5.27.1 in an isolated uv env), `streaming-text-to-speech-1` (optional 6-language Qwen3-TTS 0.6B voice-clone helper via `qwen-tts` plus the 12 Hz tokenizer; no Indonesian; not realtime on M1), and Tiron batch diarization. Reviewed `streaming-multispeaker-transcription-1` and `speaker-separation-1` (weights only, no local runtime code), `voice-isolator` (x86-64 Linux ELF), and barge-in/duplex models (different task). Trials of other repositories: dodo MicroMatte-v3 (2.6 MB FP16, ran upstream CPU reference + RGB FGF in Deno/PyTorch; 1.57–1.73 s/frame on CPU; soft wall/hair halo worse than MODNet 320×192 threshold 0.60, not integrated; comparison `samples/expected/dodo-matte-comparison.jpg`), NeuTTS (package imports but weights are gated and use the non-OSI NeuTTS Open License v1.1, no Indonesian; excluded by project policy), and Haru (Apache-2.0 Haru-4B 10.54 GB full-duplex dialogue, 9 languages no Indonesian; cloned repo and ran MLX tiny-config tests: 39 passed/3 skipped in 26 s; no 4B checkpoint downloaded; not integrated). See `sidecar/trelis/README.md` and `docs/model-trials.md`.

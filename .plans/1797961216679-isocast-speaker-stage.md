* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1797961216679-isocast-speaker-stage.companion.md](1797961216679-isocast-speaker-stage.companion.md)

# Isocast Speaker Stage plan

## Objective

Proceed with the Isocast option instead of OBS. Fork Isocast, keep the owner-provided test samples in the repository, build the native Speaker Stage effects, and verify them on the target M1 Mac mini (16 GB) with open-source code and open-weight models only.

## Decisions

- Fork target: `bevry-vibes/isocast-bevry` from `anomalyco/isocast` commit `60d13ab` (v0.0.12). Upstream stays available as the `upstream` remote.
- Licences: inherited Isocast code stays MIT OR Apache-2.0. New fork work is RPL-1.5.
- Permissions: the signed Isocast release app is the task-specific app. On 2026-12-23, `isocast permissions --json` reported Screen Recording, Camera, Microphone, and System Audio Recording all `granted` for Isocast Engine. No terminal or harness grant is needed.
- Samples: copied to `samples/`; full originals stay local under ignored `samples/originals/`. Committed 720p proxies stay below GitHub's 100 MB cap because public forks cannot upload new Git LFS objects.
- OBS is retired from the capture and effects path. Test Isocast Virtual Camera only if a later OBS requirement appears.
- Native effects spine: audio analysis bus + radial spectrum, tracked camera/auto-crop, matte filter, audio tap, and captured caption/dubbing data. Use native Rust/WGSL modules because stock Isocast lacks these paths and process plugins cannot open cameras or inject video.
- Runtime values use the data store or live engine state, not setup revisions. Caption keys use `caption.en` and `caption.id`.

## Permissions evidence (2026-12-23)

```json
{
  "screen_recording": "granted",
  "camera": "granted",
  "microphone": "granted",
  "system_audio": "granted",
  "app": "Isocast"
}
```

`isocast restart` completed after the Screen Recording grant. The app version is `isocast 0.0.12`, engine commit `60d13ab971f6d2580c1b4883563867b1f676170e`.

## Phases

### Phase 0 — Fork, scaffold, samples, baseline

- [x] Fork `anomalyco/isocast` into `bevry-vibes/isocast-bevry`.
- [x] Add AGENTS.md, DESIGN.md, license-tweaks.md, automate.md, LICENSE.md, bevry/base config files, plan + companion.
- [x] Add samples; verify hashes and metadata. Full originals stay local under ignored `samples/originals/`; committed 720p proxies match the 100 MB fork limit.
- [x] Build the fork engine and CLI on the M1 (`cargo build --locked -p isocast-cli -p isocast-daemon`; debug binaries in `/Users/balupton/.cargo/target/debug`).
- [x] Run a stock Isocast setup from `samples/`: media video source, media audio source, avatar image; record a short baseline and collect metrics.
- [x] Record baseline evidence: installed 0.0.12 recorded 5.00 s (150 frames, 0 dropped, 0 audio dropouts, 2 files) from the sample setup; debug fork recorded 4.00 s with 0 dropped frames. CPU/memory profiling over 10–15 minutes remains open.

### Phase 1 — Audio-reactive spine

- [x] Add a mixer FFT analysis bus for selected audio sources and the program mix (`crates/isocast-engine/src/spectrum.rs`, mixer hooks in `record/mix.rs`).
- [x] Add a native radial spectrum WGSL filter or source that reads the band buffer (`FilterKind::Spectrum`, binding 7 in `filter.rs`).
- [ ] Expose throttled band data to the data store for tests and agents.
- [x] Test a circular spectrum around the avatar using `samples/genesis-reading-720p.m4v` and `samples/avatar.jpeg` (live frame showed 64 bars around the avatar).
- [x] Test a circular spectrum around the tracked face (`examples/speaker-stage/floating.toml`; 520 px circle with 700 px 64-bar radial ring). The circle and ring are concentric after fixing face-crop pixel aspect and using a full-frame ellipse mask in the stretched square item.

### Phase 2 — Face tracking and auto-crop

- [x] Add an open-weight face detector (YuNet MIT or MediaPipe Apache-2.0) with reduced-rate detection and smoothing (`vision.rs`, tract inference, latest-frame-wins worker).
- [x] Add a dynamic GPU crop and face-state data keys (`face_crop` filter, binding 8, `stage.face.<source>.*` keys).
- [x] Add face-lost hold and avatar fallback overlay. Hold logic is in the filter; `isocast-sidecar stage` draws the avatar above the still-visible source circle and hides it when the face returns. A crossfade is not built.
- [x] Test with `samples/speaker-sample-720p.m4v`: live engine reported face found (score 0.91, bbox), 0 missed frames over 9 s, and centered face frames.

### Phase 3 — Human-only matting

- [x] Add a native matte filter with PP-HumanSeg (Apache-2.0, OpenCV Zoo, 5.9 MB ONNX) through tract in a latest-frame-wins worker (`matte.rs`, `matte` filter).
- [x] Add GPU linear mask sampling, temporal blend, feather, and background replacement through scene layers.
- [ ] Keep the raw camera ISO unfiltered by default (upstream already keeps ISO unfiltered unless `recording.iso.filtered`; verify in a combined test).
- [ ] Test with `samples/speaker-sample-720p.m4v` and measure M1 cost. Initial live frame showed the person over a blue background; hair edges have a halo. Added a `matte.threshold` parameter (default 0.5; sample setups 0.60); 0.68 removed more halo but punched highlight holes, so 0.60 is the sample value. Background removal applies only to the `full` scene, not to floating circles, and combines with `face_crop`. A 12 s release multi-speaker run without matte used 39–43% of one core and 208–218 MB RSS with 0 drops; isolated release matte cost is still unmeasured.

### Phase 4 — Per-speaker stage and captions

- [x] Define speaker tracks in the sample setup: `examples/speaker-stage/multi.toml` has two camera/face sources, per-speaker rings, caption keys, fallback items, and dub sources. This is a setup-level convention, not a new protocol type.
- [x] Add caption data keys and layout for English and Indonesian (`caption.en`, `caption.id`; example in `examples/speaker-stage/samples.toml`; bilingual frame `stage-live.jpg` verified).
- [x] Build the local transcription/translation sidecar and test with `samples/genesis-reading.mp4` and `samples/genesis-1-1-to-5.txt`: Whisper `small.en-q5_1` via whisper.cpp + OPUS-MT `en->id` via transformers/torch in `sidecar/`; full 73.5 s run took 28.16 s (ASR 5.14 s, MT 8.04 s) and produced 13 segments in `samples/expected/genesis-captions.json`.
- [x] Add a native audio tap and live streaming source: engine program tap (and source-before-mix tap) → daemon `audio_stream` binary chunks → `isocast listen [program|source]` raw 48 kHz stereo f32le PCM.
- [x] Add live sidecar captions/translation: `stage --live` runs RMS VAD over the PCM tap, warm `whisper-server` (ASR 0.5–0.8 s/utterance), warm OPUS-MT (0.1–0.5 s), cleans non-speech markers, and writes caption data keys; captions appear about 1.2–1.8 s after utterances. Verified in `samples/expected/live-pipeline.md`.
- [x] Add live dubbing toggle path: macOS `say -v Damayanti` writes 48 kHz WAV clips (0.9–1.8 s each) and patches the `dub` source files live. Verified additional-track and replaces-original modes by correlating recorded program audio with original and generated clips; source-before-mix tap keeps captions running while original is muted.
- [x] Test dubbing track routing with existing audio-only media source: `examples/speaker-stage/dub.toml` recorded 3 s (90 frames per file, 0 dropped frames); the reading ISO manifest listed `audio: ["dub"]` while the program file listed `audio: ["program"]`.
- [x] Test an open-weight Indonesian TTS candidate: `grandhigh/Chatterbox-TTS-Indonesian` (Apache-2.0) on CPU rendered five verses (63.4 s total audio) in 219.9 s total (48.2 s model load); first clip and full track are in `samples/expected/`. Too slow for live dubbing; live path uses macOS `say -v Damayanti`.

### Phase 5 — Multi-speaker stretch goal

- [x] Add two-speaker floating stage `multi.toml` with two face circles, two spectrum rings, four caption keys, two avatar fallbacks, and two dub audio sources in the program mix. ISO files record the two camera sources; `dub.toml` keeps the ISO dub-routing example because ISO `source_audio` locks the mapped source's files during recording.
- [x] Add `multi-toggles.json` and verify all toggles plus per-speaker avatar loss and recovery in release mode (speaker B restored in 0.51 s while speaker A kept its face circle).
- [x] Record clean release run: 12.0 s, 360 frames each for SPEAKER-A-iso.mov/SPEAKER-B-iso.mov (then named -dub) and program, 0 dropped frames, 0 audio dropouts, about 39–43% of one CPU core, 208–218 MB RSS.
- [x] Add multi-speaker live tracks: `multi-toggles.json` `live` entries share one Whisper server and one OPUS-MT model across per-speaker audio taps, caption keys, and dub sources. Verified both speakers producing captions and generated WAV clips with both sources carrying the reading sample audio.
- [x] Per-source active-speaker emphasis: `LiveAudioTap` reports per-frame RMS, `LiveMultiCaptioner` selects the loudest speaking source with 1.5× lead hysteresis and 0.15 s confirmation, and StageController enables the inactive speakers' `dim` color-correction filters (`active_speaker_focus` toggle in `multi-toggles.json`). Verified release runs in both directions (`multi-active-a.jpg`, `multi-active-b.jpg`) with 0 drops, and A→B switching in a two-source temp run. Shared-microphone diarization is implemented separately below.

### Phase 6 — Later-phase model comparison

- [x] Evaluated Apple Vision face/person segmentation prototype (later rejected and removed with the Vision matte backend; only the notes in history remain).
- [x] Evaluate on-device Apple Foundation Models translation (`sidecar/apple/foundation_translate_json.swift`), add sidecar `translate --backend foundation`, and record `samples/expected/genesis-foundation-captions.json`: 19.48 s for 13 segments vs 8.04 s for OPUS-MT, with cleaner verse translations.
- [x] Refine live Foundation translation: `foundation_translate_service.swift` keeps one Foundation session warm. Debug run ready `translator=3707ms` (with warm-up), MT 668–874 ms/utterance; final release run ready `translator=3107ms`, MT 726–750 ms; outputs were cleaner than OPUS-MT ("Bab pertama Kejadian.").
- [x] Apple Vision person-segmentation matte prototype (`vision_matte_service.swift`, `backend = "vision"`): tested and REJECTED. It kept a large poster/wall halo and did not meet the realtime-quality bar; backend, helper, benchmark, and comparison frame were removed. Open-weight MODNet is the realtime matte default.
- [x] Considered `bevry-vibes/say-voice` for Siri live dubbing: added optional `--dub-engine siri` using `siri_tts_service.swift` (Swift interpreter + AVSpeechSynthesizer) and `say-voice` alias resolution. Verified end-to-end with installed English `catherine` (first clip 5.0 s cold, second 1.6 s, WAVs patched into `dub`). No Indonesian Siri voice is installed here (`say-voice --list --locale id` empty), so `say -v Damayanti` remains the Indonesian default.
- [x] Make MODNet the realtime matte default (protocol defaults: backend modnet, fps 30, temporal 1.0; legacy pphumanseg optional) and remove the rejected Apple Vision matte backend and artifacts.
- [x] Refine full-video background removal with MODNet (Apache-2.0, `models/modnet/`): bundled ONNX model, `MatteBackend::ModNet`, persistent `modnet_onnx_service.py` via `uv` ONNX Runtime (4 threads) with tract fallback. Capture is 224×128 letterboxed 16:9 (content 224×126) so the person is never squished; alpha resampled to 192×192. Debug helper cold 257–399 ms, warm 22–28 ms. Release full scene (`floating.toml`, 9.0 s): 270 frames/file, 0 drops, 0 audio dropouts; daemon 12–24% CPU / 213–215 MB RSS, helper 171–196% CPU / 115–117 MB RSS. Removes the PP-HumanSeg/Vision poster halo; sample setups now use `backend = "modnet"`, fps 30, temporal 1.0, feather 0.06, threshold 0.50.
- [x] Enforce the owner's no-distortion rule: `face_crop` preserves source aspect (zoom rectangle has equal normalized sides, cuts pixels only); floating/multi circles use pixel-space `shape_mask circle` with uniform `fit = "cover"`; MODNet capture letterboxes instead of stretching. Unit test `face_crop_preserves_the_source_aspect_and_stays_inside_the_frame` passes.
- [x] Add open-weight Indonesian live dubbing default: ArboTTS v3 Nina (female, v3.0.0) and Omar (male, v3.1.0), Apache-2.0 ONNX weights downloaded to `~/.cache/isocast/arbotts` with SHA-256 verification, MIT frontend vendored under `sidecar/tts/arbotts/`, persistent helper `sidecar/tts/arbotts_tts_service.py` (ONNX Runtime, 4 threads, 22.05 kHz VITS path, 320/147 resample to 48 kHz WAV). Warm synthesis 29–405 ms per clip vs 0.9–1.8 s for `say`; multilingual Whisper transcript check matched Nina 4/5 sentences vs `say` 2/5.
- [x] Add startup TTS pre-warm and queued live dubbing worker with per-source clip pacing (`clip + 50 ms`). Without pre-warm, cold first dub was 1951 ms and a later clip cut it off; with pre-warm and pacing, a 15 s release run matched all five full clips in recorded program audio (0.829–1.000 correlation, 450 frames/file, 0 drops, 0 audio dropouts) and a 16 s multi-speaker run captioned/dubbed both speakers in Nina/Omar voices (480 frames/file, 0 drops). `say` and `siri` remain optional comparison engines.
- [x] Interim (partial) live captions: `LiveAudioTap` emits a raw 48 kHz clip every 0.9 s while speech is in progress (`--partial-interval`, 0 disables); single and multi captioners process only the newest partial when no finalized utterance is waiting, discard stale results via publish sequence numbers, and clean partial files on final/stop. Release 12 s single run: 9 partials + 5 finals, 0 failures, partial ASR 426–466 ms / MT 99–184 ms, 360 frames/file, 0 drops; 9 s two-speaker run: 7 partials + 8 finals, 0 failures, no leftovers.
- [x] Multi-speaker full-frame background removal: `multi.toml` `full-a`/`full-b` sources (MODNet + face_crop + dim) and `multi-full` scene with two 16:9 cells (880×495) over the background, both caption pairs, `background_removal` toggle, and face/subtitle/active-speaker toggles covering both scenes. Release 7 s run: 210 frames/file, 0 drops; 8 s run with live `background_removal` off/on: 240 frames/file, 0 drops, 0 audio dropouts; daemon 51% CPU / 255 MB RSS, two MODNet helpers 286–290% CPU / 117 MB RSS each. Screenshots `multi-full.jpg`, `multi-full-off.jpg`.
- [x] Realtime-clean matte: upgraded MODNet capture to 320×192 letterboxed (content 320×180, ~33 ms warm) with sample threshold 0.60, changed protocol defaults to modnet/30 fps/temporal 1.0, and added frame-aligned matte delay (bounded 24-frame copied-frame ring per matte source, sequence-tagged captures, mask uploaded only when its matching frame is present, delayed frame rendered with its own mask). Final fork release runs: floating full scene 9 s 270 frames/file, 0 drops, 0 dropouts, daemon 26% CPU/203 MB RSS, helper 366% CPU/142 MB RSS; multi-full 9 s 270 frames/file, 0 drops, 0 dropouts, daemon 63% CPU/258 MB RSS, helpers 210–228% CPU/139–142 MB RSS; sampled frames through fast motion are clean without poster halo. Removed Apple Vision matte backend/helper/benchmark/frames.
- [x] Shared-microphone diarization (live): `shared-mic.toml` + `shared-mic-toggles.json` + `LiveSharedMicCaptioner` with SpeechBrain ECAPA-VoxCeleb embeddings and online cosine clustering (threshold 0.45, first-heard slots), routing captions, translations, ArboTTS dubs, and active-speaker dimming from one mixed source. 15 s release run: 8 utterances consistently assigned across two synthetic voices (embed 27–146 ms, ASR 784–965 ms, MT 226–364 ms, TTS 80–139 ms), 450 frames, 0 drops, 0 dropouts; 17 s replace-mode run matched generated dub clips at 0.816–0.980 correlation, 510 frames, 0 drops, 0 dropouts. Screenshots `shared-mic-a.jpg`, `shared-mic-b.jpg`.
- [x] Trelis models evaluated: integrated `Trelis/tiron` (Apache-2.0) as batch `isocast-sidecar diarize` with pinned `TrelisResearch/tiron` harness (M1 MPS fp16: 36.0 s load, 36.5 s transcription for 15.79 s, 2 speakers, 7 segments; too slow for live per-utterance use). Reviewed `streaming-multispeaker-transcription-1`, `speaker-separation-1`, `streaming-transcription-1`, `streaming-text-to-speech-1`; reasons recorded in `sidecar/trelis/README.md`. Added `speechbrain`, `librosa`, `soundfile`, `tiron` dependencies to sidecar `pyproject.toml`/`uv.lock`.
- [x] Coexist upstream and fork apps: restored original `/Applications/Isocast.app` + prior state (TCC still granted); `scripts/bevry-app.sh` builds `/Applications/Isocast (Bevry)` as standalone `Isocast (Bevry).app` in `~/Applications` with bundle ids `dev.isocast.bevry` / `dev.isocast.bevry.engine`, baked support folder `~/Library/Application Support/Isocast Bevry` via `ISOCAST_SUPPORT`/`ISOCAST_DEFAULT_SUPPORT`, dock/menu name `Isocast (Bevry)`; separate state and permissions.
- [x] Implement viable Trelis models: `streaming-transcription-1` optional ASR (`transcribe --backend trelis`, `stage --asr-engine trelis`, vendored Open ASR Leaderboard helper + persistent `trelis_asr_service.py`; measured 122.9 s load + 1.31 s on 2.5 s clip; live 7 s run 85.1 s load, 1.21–2.04 s/utterance, 210 frames, 0 drops); `streaming-text-to-speech-1` optional TTS (`speak`, `--dub-engine trelis`, `trelis_tts_service.py` + `qwen-tts` + 12 Hz tokenizer; 6.54 s load, 10.29 s for 2.40 s 48 kHz; 6 languages no Indonesian; fp16 MPS NaN); Tiron batch diarization already done. Reviewed not integrated: `streaming-multispeaker-transcription-1` and `speaker-separation-1` (no published local runtime), `voice-isolator` (x86-64 Linux ELF), barge-in/duplex (different task).
- [x] Trial other repositories: BreadGenie/dodo MicroMatte-v3 (MIT, 2.6 MB FP16; upstream TS CPU reference in Deno 1.57–1.73 s/frame; raw sigmoid + RGB FGF composites showed soft wall/hair halo worse than MODNet 320×192 T0.60; not integrated; `samples/expected/dodo-matte-comparison.jpg`); NeuTTS (package imports, but weights gated + NeuTTS Open License v1.1 non-OSI + no Indonesian; excluded by policy; offline load failed LocalEntryNotFoundError); Haru (Apache-2.0 4B full-duplex dialogue, 10.54 GB, no Indonesian; cloned repo and ran MLX tiny-config tests 39 passed/3 skipped in 25.99 s; no 4B download; not integrated). Documented in `docs/model-trials.md`.
- [ ] Continue the refine-then-compare loop for other open-weight matte, face, ASR, MT, and TTS models; open-weight models compared so far: PP-HumanSeg, MODNet, YuNet, Whisper small.en, OPUS-MT, Chatterbox (offline), ArboTTS Nina/Omar.

## Execution log (as of 2026-12-23)

- Permissions: `isocast permissions --json` reported Screen Recording, Camera, Microphone, and System Audio Recording all `granted` after `isocast restart`.
- Installed release: `/Applications/Isocast.app` (0.0.12, Developer ID signed, notarized). Verified media proxy playback and recording from the samples: 5.00 s recording, 150 frames per file, 0 dropped frames, 0 audio dropouts.
- Fork build: `cargo check -p isocast-engine`, `cargo test -p isocast-engine spectrum` (3 passed), `filter_shaders_are_valid_wgsl` (passed), `cargo test -p isocast-protocol --lib` (168 passed), `cargo fmt --all --check` (passed).
- Native spectrum: mixer FFT + `spectrum` filter; 64-bar ring around `samples/avatar.jpeg` over `samples/genesis-reading-720p.m4v`; captured live frame `frame-live2.jpg` proved bars are visible. Not yet measured for long-run load or other canvases.
- Native face crop: `face_crop` filter with bundled MIT YuNet model through tract; live test on `speaker-sample-720p.m4v` reported face found (score 0.91, bbox) and centered face frames.
- Native matte: `matte` filter with bundled Apache-2.0 PP-HumanSeg ONNX model through tract; live test on `speaker-sample-720p.m4v` over a blue background showed the person cut out; hair edges have a halo.
- Floating face circle: `examples/speaker-stage/floating.toml` combines face_crop + circular mask over the original background, spectrum ring, bilingual captions, avatar fallback, and dub source. A separate `full-reading` source (matte then face_crop) drives the `full` scene so background removal can combine with face crop/zoom; floating circles never use matte. Verified frames `floating-face.jpg`, `floating-avatar.jpg`, `floating-full-matte.jpg`, and `floating-full-matte-wide.jpg`.
- Live toggles: `sidecar stage` serves `http://127.0.0.1:8787/` from `floating-toggles.json`. Verified toggles for floating_face, avatar_fallback, face_crop, background_removal, original_subtitles, translated_subtitles, dubbing, dub_replaces_original; face-loss threshold test swapped source for avatar and restored it.
- Caption sidecar: `sidecar/` uses whisper.cpp and OPUS-MT; full `genesis-reading-720p.m4v` run produced 13 segments in 28.16 s (ASR 5.14 s, MT 8.04 s), written to `samples/expected/genesis-captions.json`; `isocast-sidecar play` updated `caption.en` and `caption.id` through the CLI.
- Large artifacts (models, audio extraction, recordings) live under `<SCRATCH_VOLUME>/Projects/isocast/`; the repository holds only small text/config/proxy fixtures.
- Avatar fallback verified with overlay rules: false face keys show `avatar-fallback` above the still-visible source circle; true face keys hide the avatar. The separate legacy fallback command also supports `overlay: true`.
- Live pipeline 2026-12-23: debug/release engines and sidecar tests produced live English/Indonesian captions, generated 48 kHz `say` dub clips, and patched `dub` live. Captions continued while original was muted because the tap targeted source `reading` before the mix. Additional mode: original correlation 0.695 + dub clips 0.92–0.98; replace mode: original best ≤0.355 and dub clips 0.93–1.0 (four of five). Multi live: both speakers captioned and dubbed when speaker A's silent-audio fixture was swapped to the reading sample.
- Final release toggle verification 2026-12-23 (commit 0ec83f7 + 7865999): floating panel toggled face_crop on both reading and full-reading, background_removal only on full-reading, subtitles in both scenes, dubbing/replaces audio rules, floating_face ring/circle/avatar. Live Foundation persistent service and matte threshold 0.60 verified.
- Apple Vision matte + Siri voice 2026-12-23: added optional `backend = "vision"` matte (PP-HumanSeg fallback), `vision_matte_service.swift`, expected files `floating-full-matte-vision.jpg` and `apple-vision-matte-bench.json`; added `--dub-engine siri` and `siri_tts_service.swift`. Vision did not eliminate the poster/wall halo; PP-HumanSeg stays default. Siri path needs an installed Indonesian Siri voice for Indonesian dubbing.
- Gotchas recorded 2026-12-23: engine monitor-audio path had periodic gaps in PCM test, so the PCM tap uses the clean program audio routes; port/sun-path limits require short test socket dirs; `recording.iso.source_audio` locks the mapped source's files during recording, so live floating/multi setups do not map `dub` into ISO; the Chatterbox full track has ~27 s leading silence; `speaker-sample-720p.m4v` has near-silent audio (RMS 0.005).
- Dubbing route verified with `recording.iso.source_audio.reading = ["dub"]`: ISO manifest carried `dub` and program carried `program`, both 90 frames in 3 s with 0 drops.
- Refinement 2026-12-23: `face_crop` now computes an aspect-correct square in pixels; `face_crop_stays_square_in_pixels_and_inside_the_frame` passes. Floating/multi sources use a full-frame `shape_mask` ellipse that becomes a true circle in the square item. Floating circles no longer use `matte`; the `full` scene uses a separate `full-reading` source with `matte`. Verified release frames `samples/expected/floating-face.jpg`, `floating-avatar.jpg`, `floating-full-matte.jpg`, `multi.jpg`, `multi-avatar-b.jpg`.
- Avatar overlay fix: the sidecar keeps the source circle visible while the face is lost and draws the avatar on top; this keeps face tracking alive. Release recovery was 0.26 s (floating) and 0.51 s (multi, speaker B) after resetting the detection threshold, and the fallback toggle hides/shows only the avatar.
- Release measurements: two-speaker `multi.toml` 12.0 s clean run produced 360 frames per file, 0 dropped, 0 audio dropouts, 39–43% of one core and 208–218 MB RSS on the final release build after removing matte from floating circles. A debug 35 s run with matte on both floating circles dropped 23 program frames; do not use that debug run as a release result.
- Apple experiments 2026-12-23 on macOS 27.3.1: Vision warm face 9.92 ms mean, accurate person segmentation 72.27 ms mean, cold process start about 4 s, mask IoU 0.965 vs PP-HumanSeg. Foundation Models translated 13 segments in 19.48 s through the sidecar; first request about 3.5 s; output `samples/expected/genesis-foundation-captions.json` keeps verse text instead of OPUS-MT's commentary-like addition. Both remain optional; Vision is not wired into the live compositor.

- MODNet + aspect preservation 2026-12-23: regenerated expected frames `floating-face.jpg`, `floating-full-matte.jpg` (MODNet + aspect-preserving zoom), `floating-full-matte-wide.jpg` (MODNet only), `multi.jpg`, `multi-avatar-b.jpg`, and `floating-full-matte-vision.jpg`. Verified checks: `cargo fmt --all --check` pass; protocol 168 passed; engine 255 passed, 0 failed, 5 ignored; ignored tests 5 passed (MODNet Python helper center 255 / corner 0, cold 399 ms warm 28 ms; Vision helper; tract MODNet); clippy engine/protocol/client `-D warnings` pass; sidecar compileall pass.

- ArboTTS live dubbing 2026-12-23: vendored MIT frontend + helper; single 15 s release run full-clip correlations 0.980/0.829/0.935/0.986/1.000, 450 frames/file, 0 drops, 0 dropouts; multi 16 s run 480 frames/file, 0 drops, 0 dropouts, Nina/Omar voices, pacing waits 235–3093 ms; helper timings recorded in `sidecar/tts/README.md`. Sidecar compileall passed.

- Interim captions 2026-12-23: verified single (floating.toml, 12 s release, 9 partials/5 finals, partial ASR 426–466 ms MT 99–184 ms, 0 failures, 0 drops, no leftovers, frame samples/expected/floating-partial.jpg) and multi (9 s, 7 partials/8 finals, 0 failures, no leftovers).

- Multi-full 2026-12-23: verified frames `multi-full.jpg` (matte on) and `multi-full-off.jpg` (background_removal toggled off live), 0 drops/dropouts, helper/daemon CPU+RSS recorded; multi-toggles covers both scenes for subtitles and face_crop.

- Realtime-clean matte 2026-12-23: `cargo fmt --all --check`, protocol 168 tests, engine matte tests, clippy engine/protocol `-D warnings` pass; frames regenerated `floating-face.jpg`, `floating-full-matte.jpg`, `floating-full-matte-wide.jpg`, `multi-full.jpg`, `multi-full-off.jpg`.

- Shared-mic + Trelis + app split 2026-12-23: compileall passed; release shared-mic runs 15 s/17 s 0 drops; Tiron CLI run 36.0 s load / 36.5 s transcribe 15.79 s; original app restored and verified Developer ID + all four TCC permissions granted; fork app installed at ~/Applications with distinct bundle ids and support folder; verification details in `samples/expected/live-pipeline.md` and `sidecar/trelis/README.md`.

- Trelis ASR/TTS + trials 2026-12-23: compileall passed; `isocast-sidecar transcribe --backend trelis` exact on 2.5 s fixture (122.9 s load, 1.31 s transcribe), Whisper same clip 1.25 s load + 0.49 s; live `--asr-engine trelis` 7 s run published 5 correct caption pairs, 210 frames 0 drops; `speak` 6.54 s load + 10.29 s for 2.40 s 48 kHz; Haru MLX tests 39 passed/3 skipped; dodo reference CPU + FGF evaluated, not integrated; NeuTTS gated/licence blocked.

## Verification

- Commands and results must be visible in the session log.
- Use `cargo fmt --all --check`, targeted clippy, and tests for each code change.
- Do not claim a measurement without recorded output. Use `unmeasured` where no measurement exists.

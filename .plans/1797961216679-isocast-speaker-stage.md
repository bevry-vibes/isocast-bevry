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
- [x] Test a circular spectrum around the tracked face (`examples/speaker-stage/floating.toml`; 520 px circle with 700 px 64-bar radial ring).

### Phase 2 — Face tracking and auto-crop

- [x] Add an open-weight face detector (YuNet MIT or MediaPipe Apache-2.0) with reduced-rate detection and smoothing (`vision.rs`, tract inference, latest-frame-wins worker).
- [x] Add a dynamic GPU crop and face-state data keys (`face_crop` filter, binding 8, `stage.face.<source>.*` keys).
- [ ] Add face-lost hold and avatar fallback crossfade. Hold logic is in the filter; automatic scene/avatar fallback is not built.
- [x] Test with `samples/speaker-sample-720p.m4v`: live engine reported face found (score 0.91, bbox), 0 missed frames over 9 s, and centered face frames.

### Phase 3 — Human-only matting

- [x] Add a native matte filter with PP-HumanSeg (Apache-2.0, OpenCV Zoo, 5.9 MB ONNX) through tract in a latest-frame-wins worker (`matte.rs`, `matte` filter).
- [x] Add GPU linear mask sampling, temporal blend, feather, and background replacement through scene layers.
- [ ] Keep the raw camera ISO unfiltered by default (upstream already keeps ISO unfiltered unless `recording.iso.filtered`; verify in a combined test).
- [ ] Test with `samples/speaker-sample-720p.m4v` and measure M1 cost. Initial live frame showed the person over a blue background; hair edges have a halo and the debug build is not a performance measurement.

### Phase 4 — Per-speaker stage and captions

- [ ] Define speaker tracks (camera, mic, face id, overlays).
- [x] Add caption data keys and layout for English and Indonesian (`caption.en`, `caption.id`; example in `examples/speaker-stage/samples.toml`; bilingual frame `stage-live.jpg` verified).
- [x] Build the local transcription/translation sidecar and test with `samples/genesis-reading.mp4` and `samples/genesis-1-1-to-5.txt`: Whisper `small.en-q5_1` via whisper.cpp + OPUS-MT `en->id` via transformers/torch in `sidecar/`; full 73.5 s run took 28.16 s (ASR 5.14 s, MT 8.04 s) and produced 13 segments in `samples/expected/genesis-captions.json`.
- [ ] Add a native audio tap and live streaming source.
- [x] Test dubbing track routing with existing audio-only media source: `examples/speaker-stage/dub.toml` recorded 3 s (90 frames per file, 0 dropped frames); the reading ISO manifest listed `audio: ["dub"]` while the program file listed `audio: ["program"]`.
- [x] Test an open-weight Indonesian TTS candidate: `grandhigh/Chatterbox-TTS-Indonesian` (Apache-2.0) on CPU rendered five verses (63.4 s total audio) in 219.9 s total (48.2 s model load); first clip and full track are in `samples/expected/`. Too slow for live dubbing.

## Execution log (as of 2026-12-23)

- Permissions: `isocast permissions --json` reported Screen Recording, Camera, Microphone, and System Audio Recording all `granted` after `isocast restart`.
- Installed release: `/Applications/Isocast.app` (0.0.12, Developer ID signed, notarized). Verified media proxy playback and recording from the samples: 5.00 s recording, 150 frames per file, 0 dropped frames, 0 audio dropouts.
- Fork build: `cargo check -p isocast-engine`, `cargo test -p isocast-engine spectrum` (3 passed), `filter_shaders_are_valid_wgsl` (passed), `cargo test -p isocast-protocol --lib` (167 passed), `cargo fmt --all --check` (passed).
- Native spectrum: mixer FFT + `spectrum` filter; 64-bar ring around `samples/avatar.jpeg` over `samples/genesis-reading-720p.m4v`; captured live frame `frame-live2.jpg` proved bars are visible. Not yet measured for long-run load or other canvases.
- Native face crop: `face_crop` filter with bundled MIT YuNet model through tract; live test on `speaker-sample-720p.m4v` reported face found (score 0.91, bbox) and centered face frames.
- Native matte: `matte` filter with bundled Apache-2.0 PP-HumanSeg ONNX model through tract; live test on `speaker-sample-720p.m4v` over a blue background showed the person cut out; hair edges have a halo.
- Floating face circle: `examples/speaker-stage/floating.toml` combines matte, face_crop, circle mask, spectrum ring, bilingual captions, avatar fallback, and dub audio; verified frames `samples/expected/floating-face.jpg` and `floating-avatar.jpg`.
- Live toggles: `sidecar stage` serves `http://127.0.0.1:8787/` from `floating-toggles.json`. Verified toggles for floating_face, avatar_fallback, face_crop, background_removal, original_subtitles, translated_subtitles, dubbing, dub_replaces_original; face-loss threshold test swapped source for avatar and restored it.
- Caption sidecar: `sidecar/` uses whisper.cpp and OPUS-MT; full `genesis-reading-720p.m4v` run produced 13 segments in 28.16 s (ASR 5.14 s, MT 8.04 s), written to `samples/expected/genesis-captions.json`; `isocast-sidecar play` updated `caption.en` and `caption.id` through the CLI.
- Large artifacts (models, audio extraction, recordings) live under `<SCRATCH_VOLUME>/Projects/isocast/`; the repository holds only small text/config/proxy fixtures.
- Avatar fallback watcher verified with live setup patches: missing/false face keys hide the source and show `avatar-fallback`; true face keys restore the source.
- Dubbing route verified with `recording.iso.source_audio.reading = ["dub"]`: ISO manifest carried `dub` and program carried `program`, both 90 frames in 3 s with 0 drops.

## Verification

- Commands and results must be visible in the session log.
- Use `cargo fmt --all --check`, targeted clippy, and tests for each code change.
- Do not claim a measurement without recorded output. Use `unmeasured` where no measurement exists.

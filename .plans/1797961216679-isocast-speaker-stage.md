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
- [ ] Build the fork engine and CLI on the M1.
- [ ] Run a stock Isocast setup from `samples/`: media video source, media audio source, avatar image; record a short baseline and collect metrics.
- [ ] Record baseline CPU, memory, frame drops, and media decode behaviour. Mark every unmeasured item.

### Phase 1 — Audio-reactive spine

- [ ] Add a mixer FFT analysis bus for selected audio sources and the program mix.
- [ ] Add a native radial spectrum WGSL filter or source that reads the band buffer.
- [ ] Expose throttled band data to the data store for tests and agents.
- [ ] Test a circular spectrum around the avatar and around the tracked face.

### Phase 2 — Face tracking and auto-crop

- [ ] Add an open-weight face detector (YuNet MIT or MediaPipe Apache-2.0) with reduced-rate detection and smoothing.
- [ ] Add a dynamic GPU crop and face-state data keys.
- [ ] Add face-lost hold and avatar fallback crossfade.
- [ ] Test with `samples/speaker-sample.mp4`.

### Phase 3 — Human-only matting

- [ ] Add a native matte filter with MediaPipe SelfieSegmenter (Apache-2.0) or PP-HumanSeg (Apache-2.0).
- [ ] Add edge-aware upsample, temporal blend, and background replacement through layers.
- [ ] Keep the raw camera ISO unfiltered by default.
- [ ] Test with `samples/speaker-sample.mp4` and measure M1 cost.

### Phase 4 — Per-speaker stage and captions

- [ ] Define speaker tracks (camera, mic, face id, overlays).
- [ ] Add caption data keys and layout for English and Indonesian.
- [ ] Build the local transcription/translation sidecar and test with `samples/genesis-reading.mp4` and `samples/genesis-1-1-to-5.txt`.
- [ ] Add the audio tap and dubbing track source; test the open-weight TTS candidates.

## Verification

- Commands and results must be visible in the session log.
- Use `cargo fmt --all --check`, targeted clippy, and tests for each code change.
- Do not claim a measurement without recorded output. Use `unmeasured` where no measurement exists.

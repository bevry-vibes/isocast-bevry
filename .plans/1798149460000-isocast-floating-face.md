* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798149460000-isocast-floating-face.companion.md](1798149460000-isocast-floating-face.companion.md)

# Floating Face, Desert Ant models, subtitles and mixer follow-scene (2026-12-25)

## Objective

Address owner feedback:

1. **Subtitles still don't work in the actual installed app** on any scene, even though isolated tests populate cue keys. Fix default model/ONNX Runtime discovery for the signed GUI app and verify the installed app on Floating Video and BG-Remove Video without test env vars.
2. Add combined **Floating Face** filter (and derived **Floating Face** source) with shared square bounds and these options:
   - **Face Detection**: when enabled permits **Face Lookup**, **Face Cropping**, and **Fallback to Face Avatar if Face Missing**. Optional **Face model**: built-in YuNet or **Desert Ant Face** (installed `desertant` CLI).
   - **Face Avatar**: picture shown when face detection is off or face missing with fallback on; also the reference for **Face Lookup**, so multiple Floating Faces can isolate different people by specifying different Face Avatars.
   - **Circle Crop**: masks everything outside the circle.
   - **Circle Border**: optional customizable border of the circle.
   - **Radial Audio Spectrum**: style/size/colors/glow/opacity; bars start at circle radius and stay inside the square.
   - **Floating Face** Add Source selects an existing non-derived video source, fixed square aspect/placement.
3. **Desert Ant Labs models** as options where appropriate: implemented optional CLI backends for **Face** (face detection + Face Lookup faceprints) and **Voz** (ASR engine). Models are not bundled and run only through the installed `desertant` CLI/cache (source-available license). Defaults remain in-process YuNet and Whisper.
4. **Mixer Follow Scene and Advanced Audio Properties**:
   - Follow Scene works for Audio Subtitles & Dubbing items (scoped by scenes showing their underlying audio source in Rune dock and engine SceneAudio); Advanced toggle now repaints immediately (memo version included missing fields).
   - Advanced Audio Properties adds hover help tooltip to every column header and a **Scenes** column listing attached scenes (underlying source for speech); unattached rows show "Not in any scene".
   - Clean stale sources not in any scene from the live collection (`dub`, `full-reading`, `full-reading-1`).

## Decisions

- Actual-app subtitle fix: hardened runtime library validation blocked dlopen of ad-hoc Homebrew `libwhisper`/`libggml` (and ONNX Runtime); `scripts/release-entitlements.plist` now grants `com.apple.security.cs.disable-library-validation` to CLI and engine helper. Persistent symlinks at default paths `~/Library/Caches/dev.isocast.bevry/models`, `~/.cache/isocast/models`, and `~/.cache/isocast/onnxruntime` to the scratch cache. Verified with release binary without env overrides (captions populated on Floating Video and BG-Remove Video).
- `floating_face` filter/source shares one square output and coordinate space: physical square face crop; aspect-preserving avatar contain-fit; aspect-preserving full-frame cover-fit when no avatar/crop applies; circle mask/border; radial spectrum bounded by the square. Face Avatar doubles as Face Lookup reference; multiple avatars isolate people on one source.
- Floating Face source references existing non-derived video source: opens underlying capture once, aliases its frame slot under derived id in live program, snapshot and ISO paths; synthetic `floating_face` filter prepended in effective filter chains; fixed square Add Source placement.
- Face backend: `FaceModel::Builtin` (YuNet + lightweight descriptor) default; `FaceModel::DesertAnt` runs `desertant face --json --faceprints` per detection frame and caches Face Avatar faceprint, using cosine match threshold 0.4. Missing CLI logs warning and falls back to built-in.
- Speech ASR: `SubtitlesAsr::DesertAnt` runs `desertant voz --json` per VAD utterance for subtitles/dubbing; status reports `desert-ant-voz` or missing CLI. Default Whisper path unchanged.
- Follow Scene for Speech maps to underlying source membership in both engine `SceneAudio` and Rune mixer dock. Advanced property rows include `follow_scene` and attached-scenes label in memo versions so toggles and scene changes repaint immediately.

## Workstreams

### A. Actual app subtitle fix
- [x] Diagnose missing default model cache and ONNX Runtime path for GUI-launched app after cache move.
- [x] Add persistent default-path symlinks to scratch cache models and ONNX Runtime.
- [x] Default-env release verification passed on Floating Video and BG-Remove Video.
- [x] Restart/verify rebuilt installed app without env overrides and capture screenshots/evidence (after adding `com.apple.security.cs.disable-library-validation` so hardened runtime allows dlopen of ad-hoc libwhisper/ONNX Runtime).

### B. Floating Face combined filter + Face Lookup
- [x] Protocol `FloatingFaceFilter` kind `floating_face` with clarified options, validation, path relocation, tests.
- [x] Vision: multi-face YuNet + Face Lookup using Face Avatar reference; optional Desert Ant Face backend; tests.
- [x] Engine single `floating_face` shader/pass square output, shared crop/avatar/circle/border/spectrum bounds; tests and WGSL validation.
- [x] Rune filter UI label, fields, conditional visibility, file picker, audio source picker, enum labels; tests.

### C. Floating Face source
- [x] Protocol `FloatingFaceSource` kind `floating_face` referencing non-derived video source, cross-source validation, relocation, tests.
- [x] Engine derived source sharing underlying frame slot in program/snapshot/ISO paths, synthetic filter injection, square sizing; tests.
- [x] Rune Add Source Floating Face with video-source picker, fixed square placement/size, properties; tests.
- [x] Migrate floating sample and live collection (two floating faces from one source, combined filter/source).

### D. Desert Ant models
- [x] Add `crates/isocast-engine/src/desertant.rs` CLI discovery/JSON/PNG/temp helpers and unit tests.
- [x] Add `face_model = "builtin" | "desert_ant"` to Floating Face filter/source and Rune labels; Face Lookup uses faceprints.
- [x] Add `asr_engine = "desert_ant"` (Desert Ant Voz) for subtitles/dubbing pipeline with status/warnings and transcript parser test.
- [x] Document optional CLI/models/license scope (not bundled).

### E. Mixer follow-scene + Advanced Audio Properties
- [x] Engine `SceneAudio` scopes Speech sources by scenes showing underlying source (and FloatingFace mapping).
- [x] Rune mixer dock displays follow-scene Speech sources when underlying source shown.
- [x] Advanced row memo invalidation includes `follow_scene` and attachments so toggle repaints and updates live.
- [x] Help tooltips on every Advanced Audio Properties column header.
- [x] Add **Scenes** column listing attached scenes (speech uses underlying source; "Not in any scene" otherwise); tests.
- [x] Clean stale live sources (`dub`, `full-reading`, `full-reading-1`) and recording references.

### F. Verification, docs, commits
- [x] Update README, DESIGN, examples README, docs/options-and-hardware, docs/obs-parity, docs/native-speech-upstream.
- [x] Regenerate docs/setup-reference.md, cli.md, mcp-tools.md, openrpc.json with new binary.
- [x] Run full fmt/clippy/tests/docs check/sample validation (fmt clean; clippy --workspace --all-targets clean; protocol 199, engine 354 passed/3 ignored, Rune 145 passed; docs --check clean).
- [x] Rebuild/install Rune app with shared cargo target; verify signature/version/permissions, actual-app subtitles and Floating Face screenshots.
- [x] Commit logical changes.

## Evidence / state

- Installed app build `0.0.16` (`1798154232`, `Bevry Self-Signing`, bundle `dev.isocast.bevry`) at `~/Applications/Isocast (Bevry).app`; `codesign --verify --deep --strict` passes, all TCC permissions read granted, and CLI and engine helper both carry `com.apple.security.cs.disable-library-validation`.
- Actual installed app launched via `open -na` with cleared env ran `verify_installed_floating.sh`:
  - Floating Video captions: `caption.reading-speech.en=Alright, and this is me... Sorry.`, `.id=Baiklah, dan ini aku... maaf.`
  - BG-Remove Video captions: `caption.full-reading-2-speech.en=Alright, and this is me. So let me just close the door`, `.id=Baiklah, dan ini aku. jadi biarkan aku menutup pintu`
  - Sources running: `floating-source` 720×720, `reading`/`full-reading-2` 1280×720, `video-capture-device` 1920×1080; speech pipelines `listening; translating` with Whisper/OPUS models ready. Log: `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-installed-floating.log`; program screenshot `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-installed-floating/floating-live.png`.
- Isolated default-env release verification (no ISOCAST_CACHE_DIR/ISOCAST_ONNXRUNTIME_LIB) passed for Floating Video and BG-Remove Video with live program frame `<SCRATCH_VOLUME>/Cache/isocast-bevry/live-verify-program/program.png` showing both Floating Faces, circular border and radial spectrum bars inside bounds.
- Desert Ant Face backend verified through wrapper log (`face --json --faceprints --min-confidence 0.600 ...`) with `face_model = "desert_ant"`; `stage.face.reading.found=true` (score 0.748) and rendered program screenshot; log `<SCRATCH_VOLUME>/Cache/isocast-bevry/desertant-face-real.log`.
- Desert Ant Voz backend verified through wrapper log (`voz --json ...`) with `asr_engine = "desert_ant"`; caption keys populated on both scenes and pipeline status reported `["desert-ant-voz", "opus-mt-en-id"]` / `listening; using Desert Ant Voz; translating`; log `<SCRATCH_VOLUME>/Cache/isocast-bevry/desertant-voz-real.log`.
- Final test pass: protocol 199 passed; engine 354 passed, 3 ignored; Rune 145 passed. `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets --offline` clean, reference docs regenerated and `--check` clean. Installed app relaunched cleanly on Floating Video (`isocast-ui` pid 72899, helper engine running). Live collection backed up at `<SCRATCH_VOLUME>/Cache/isocast-bevry/backup/live-default-20261225-before-floating-face.toml`; migrated live config removes stale `dub`, `full-reading`, `full-reading-1` and uses combined Floating Face filter/source.

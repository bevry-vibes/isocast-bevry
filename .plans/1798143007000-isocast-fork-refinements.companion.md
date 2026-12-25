# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a990d3300011RkTMA98lToeCs", "time": "2026-12-24T19:39:31.216Z" }
```

the audio spectrum is still incorrectly shaped by default

subtitles and debugging don't make sense anymore as "audio filters" to apply to existing sources, instead they should be their own "Add source" option called "Audio Subtitles & Dubbing" which then select one of the existing audio sources to subtitle and dub. It should then show up in the Audio Mixer. And be selectable by the Sbutitles source when subtitles are enabled. This should make it easier for subtitles and dubbing to share the same pipeline.

another bug is @Screenshot 2026-12-25 at 3.38.26 am.png  pressing the eyeballs to hdie an effect has zero imapct ont he preview above

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9a0fe91001tVeFLee88UlXCo", "time": "2026-12-24T20:01:05.209Z" }
```

let's streamline our fork's video filters into:

Background Removal
Face Crop
Face Avatar Fallback (if no face found, use a preset avatar)
Circle & Spectrum (so let's combine circle and spectrum into one coherent and streamlined filter - where spectrum can be disabled)

Add a source as well called "Audio Spectrum" which selects an audio source, and provides an array of spectrum options (not just circular).

also why is "Audio Input Ccapture" appearing in the "Audio Mixer" for every scene, even though it is already enabled as "Follow Scene"

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9a3c50f001HFBY9LylR4AFMw", "time": "2026-12-24T20:01:10.751Z" }
```

rename out "Matte" video filter to "Background Removal" - it is our forks right?

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9ab05df001SQWYLdGiDeMzhd", "time": "2026-12-24T20:08:07.777Z" }
```

I've just finished updated the `Isotype (Bevry).app` scenes to what I think makes sense - make sure you update this configuration for your latest changes/improvements.

You'll find subtitles added for each scene. You must verify these subtitles are working for the "Floating Video" and "BG-Remove Video" scenes before you hand it back to me.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9acaf4b00121V3cMEW2YkfEl", "time": "2026-12-24T20:09:58.835Z" }
```

Make a new plan to track all these recent changes from my recent prompts (starting with "the audio spectrum is still incorrectly shaped by default" ...), so you don't forget anything.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9b13043001Oj2507egSXi158", "time": "2026-12-24T20:14:53.152Z" }
```

If my fitlers for a video are:
Face Crop
Face Avatar Fallback (if no face found, use a preset avatar)
Circle & Spectrum

Then face avatar fallback should be able to read whetehr "Face Crop" detected a face or not, rather than runnign its own detection.

If the filters are only:
Face Avatar Fallback (if no face found, use a preset avatar)
Circle & Spectrum
(so no Face Crop)

Then Face Avatar Fallback should then run its own face detection, as there wasn't a trickled down property from an earlier filter that exposes whether a face was found - and by it running its own detection, then it should be the one that offers a trickle down property that latter filters can consume.

add this to our active plan

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9bdca14001hRoXiIbTu43k6B", "time": "2026-12-24T20:32:03.813Z" }
```

Cargo cache cleanup note from the workspace maintenance session:

Global Cargo config now lives at ~/.cargo/config.toml with:

[build]
target-dir = "<SCRATCH_VOLUME>/Cache/cargo/target"

Dorothy's CARGO_TARGET_DIR=~/.cargo/target resolves to the same shared directory; the currently running cargo test is already using it.

I cleaned all other stale project target dirs/symlinks under ~/Projects/vibes and /Volumes/*/Projects, but left ~/Projects/vibes/isocast/target alone because this session is active. It is ~37 GiB on the boot volume and is now redundant.

Please, once no Isocast build or tool is using it:
1. Remove /Users/balupton/Projects/vibes/isocast/target (rm -rf /Users/balupton/Projects/vibes/isocast/target) to reclaim the boot space.
2. Check Isocast scripts/tooling that override target dirs (for example CARGO_TARGET_DIR=.../target) so future builds don't recreate a local target; prefer the shared path / global config.
3. Do not run plain `cargo clean` from any project: the target dir is now shared across all projects, so `cargo clean` would wipe everyone's build cache. Use `cargo clean -p <crate>` or remove only specific artifacts instead.

No action needed outside Isocast; please remove the local target when safe.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9c24c99001UTBKeDIwCSEstg", "time": "2026-12-24T20:34:34.865Z" }
```

As `<SCRATCH_VOLUME>/Projects/isocast` is not a repo and seems just temp files related to our fork, move it to `<SCRATCH_VOLUME>/Cache/isocast-bevry`

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a9eb2914001X54NhfQr2bLAl2", "time": "2026-12-24T21:18:10.730Z" }
```

Completed the plan at `.plans/1798143007000-isocast-fork-refinements.md` and committed the changes:

- `a4efe27 feat(protocol,engine,rune): add shared speech sources and streamlined effects`
- `c12b9d7 docs,build: document fork refinements and use shared cargo target`
- `5137117 docs(plan): track 2026-12-25 fork refinements and live subtitle verification`

### What changed

- **Matte was fork-owned code** (`7903c22` and later fork matte work), so it is renamed:
  - kind `background_removal`, UI label **Background Removal**
  - legacy `kind = "matte"` remains accepted as a serde alias
- **Speech pipeline**
  - Removed `subtitles`/`dubbing` audio filters.
  - Added **Audio Subtitles & Dubbing** source (`kind = "speech"`), selecting an existing audio source and sharing ASR/translation/diarization/output settings.
  - Speech sources appear in the Audio Mixer, feed dub tracks/streams, and are selected by **Subtitles** sources by source id + language.
  - Multiple speech sources over one audio source share one engine worker/tap.
- **Streamlined effects**
  - **Background Removal**
  - **Face Crop**
  - **Face Avatar Fallback** (`face_avatar`): shows a preset avatar when no face is found. After `face_crop` it consumes the earlier detector’s face-found state instead of running its own; without an earlier provider it runs its own YuNet detection and exposes face-found to later filters (`crop_rect.face.x`).
  - **Circle & Spectrum** (`circle_spectrum`): combined aspect-correct circular crop + optional spectrum ring (`spectrum = false` disables the ring).
  - Legacy standalone `spectrum` still loads but is hidden from the Rune Add Filter menu.
- **Audio Spectrum source**
  - Added `audio_spectrum` source with audio-source picker and `spectra` array of layers (`bars`, `mirrored`, `horizontal`, `wave`, `circular`), rendered from live FFT bands.
  - Rune Properties has an editable spectra layer list (add/remove/reorder/style/settings).
- **Fixes**
  - Aspect-correct spectrum geometry on non-square pictures.
  - Filter eye/Enabled toggles apply live preview patches immediately.
  - Audio Mixer hides audio-only `follow_scene` sources when the current/preview scene does not show them.

### Verification

- `cargo fmt --all --check`: passed
- Protocol: **197 passed**
- Engine lib: **348 passed, 3 ignored**
- Rune: **140 passed**, including sample validation with `samples.toml`
- Clippy all-targets on protocol/engine/rune/daemon/cli: clean
- `reference-docs.py --check`: passed
- Live installed configuration migrated:
  - backup: `<SCRATCH_VOLUME>/Cache/isocast-bevry/backup/live-default-20261225-before-fork-refinements.toml`
  - migrated: `~/Library/Application Support/Isocast Bevry/setup/collections/default.toml`
- Live subtitle verification using the final installed-build binaries:
  - **Floating Video**: `caption.reading-speech.en` and `.id` populated; rendered snapshot `floating-caption.png`
  - **BG-Remove Video**: `caption.full-reading-2-speech.en` and `.id` populated; rendered snapshot `bg-remove-caption.png`
  - Artifacts/logs: `<SCRATCH_VOLUME>/Cache/isocast-bevry/live-verify-20261225-final/` and `live-verify-20261225-final.log`
  - Effective live merged setup validated with no issues.
- Installed app rebuilt/reinstalled:
  - `~/Applications/Isocast (Bevry).app`
  - version `0.0.16`, build `1798146552`
  - signed `Bevry Self-Signing`, `codesign --verify --deep --strict` valid
  - no Slint symbols, `isocast_rune::` present
  - all four TCC permissions still granted read-only; isolated relaunch `APP_RUNNING`
- `<SCRATCH_VOLUME>/Projects/isocast` moved to `<SCRATCH_VOLUME>/Cache/isocast-bevry`; stale local repo `target/` (37 GiB) removed; build scripts now prefer the configured shared cargo target.

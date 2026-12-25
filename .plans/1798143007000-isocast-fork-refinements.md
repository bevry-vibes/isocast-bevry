* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798143007000-isocast-fork-refinements.companion.md](1798143007000-isocast-fork-refinements.companion.md)

# Isocast fork refinements (2026-12-25 feedback)

## Objective

Track and finish the 2026-12-25 owner feedback on the Bevry Isocast fork:

1. Fix the default audio spectrum shape (was stretched into an ellipse on non-square pictures).
2. Make filter eye toggles in Properties update the live preview.
3. Move subtitles and dubbing out of audio filters into an **Audio Subtitles & Dubbing** Add Source pipeline, shared by Subtitles sources and visible in the Audio Mixer.
4. Streamline the fork's video effects to:
   - **Background Removal** (rename from Matte; keeps open-weight MODNet/PP-HumanSeg backends)
   - **Face Crop**
   - **Face Avatar Fallback** (show a preset avatar while no face is found)
   - **Circle & Spectrum** (one combined filter; circular picture crop plus optional spectrum ring with `spectrum = false` to disable it)
5. Add an **Audio Spectrum** source selecting an audio source, with an array of spectrum layers/options beyond circular (bars, mirrored, horizontal, wave, circular).
6. Fix **Audio Input Capture** appearing in the Audio Mixer for every scene while **Follow Scene** is enabled.
7. Update the live installed `Isocast (Bevry).app` configuration (`~/Library/Application Support/Isocast Bevry/setup/collections/default.toml`) for these changes and verify subtitles work in its **Floating Video** and **BG-Remove Video** scenes.

## Decisions

- Keep generic upstream video/audio filters available in protocol/schema; streamline the fork's own filters in Rune with friendly labels and the combined `circle_spectrum` kind. Keep legacy `spectrum` protocol for old setups but hide it from the Rune Add filter menu and migrate samples.
- Rename Matte kind to `background_removal` with `matte` deserialization alias; keep open-weight default MODNet and legacy PP-HumanSeg.
- Add `face_avatar` filter with an avatar image path, YuNet detector settings, hold time and GPU pass; factor gone => avatar covers the picture.
- Filter face-detection result trickles down the source filter chain: `Face Avatar Fallback` placed after `Face Crop` consumes the already-running `Face Crop` face-found/bbox state and must not run its own detector. If no earlier filter produced face detection, `Face Avatar Fallback` runs its own YuNet detection and exposes that face-found property for later filters in the chain to consume. Later filters must receive the same per-frame face-found state (chain-level provider), with tests for both orderings.
- Add `circle_spectrum` filter with `radius`, `spectrum` boolean, audio source and radial bar settings; aspect-correct pixel-space circular mask and ring.
- Add `audio_spectrum` source kind with `audio_source`, optional width/height, and `spectra: Vec<AudioSpectrumOption>` (style: bars, mirrored, horizontal, wave, circular; shared bars/length/width/radius/colors/opacity/rotation/glow).
- Audio Subtitles & Dubbing source (`kind = "speech"`) references an existing non-speech audio source; owns shared ASR/translation/diarization settings and optional `subtitles`/`dubbing` section outputs. Subtitles sources reference the speech source id and language (no filter id).
- One engine speech worker per underlying audio source; pipelines publish cues keyed by speech source id; dubs feed native dub bus and SpeechSource audio feed; SpeechSource appears in Audio Mixer and can be mixed/recorded/streamed.
- Mixer dock hides audio-only `follow_scene` sources when they are not shown by the current/preview scene, matching their audio behaviour.
- Live app configuration is migrated to the new schema (speech sources + subtitle picker sources, `background_removal`, `face_avatar`, `circle_spectrum`/`audio_spectrum` where useful) without changing the owner's scene names/layout intent.
- Verify subtitles in the installed app's **Floating Video** and **BG-Remove Video** scenes with live cues/caption keys and rendered subtitle sources before handoff.
- Keep inherited upstream code MIT OR Apache-2.0; new fork work RPL-1.5; no terminal TCC grants; never edit sample originals; measurements marked unmeasured unless run on target M1.

## Workstreams

### A. Spectrum aspect shape and live filter-eye preview
- [x] Aspect-correct `spectrum` shader (normalize `uv` by width/height) and pass aspect in `params[5][0]`; add unit test for 1920x1080 and 1080x1920.
- [x] Make filter list eye toggle and Properties Enabled toggle apply the engine patch immediately while updating draft/baseline.
- [x] Update/extend Rune `filters_goes_on_to_the_picture` tests for live enable/disable patches and verify engine spectrum aspect test (engine test passed; existing Rune live-patch test passed; full Rune 140 tests passed).

### B. Audio Subtitles & Dubbing source (shared pipeline)
- [x] Protocol: add `SourceKind::Speech(SpeechSource)` with shared ASR/translator/language/diarization settings and optional `SubtitlesOptions`/`DubbingOptions`; validation for source refs, outputs, speaker slots, thresholds, focus sources and SubtitlesSource references.
- [x] Protocol: remove `Subtitles`/`Dubbing` from `AudioFilterKind`; remove `SubtitlesSource.filter`; keep engine speech settings structs.
- [x] Engine: group speech workers by underlying audio source; publish caption cues under speech source id; activate diarized speakers per pipeline; schedule native dub tracks per speech source.
- [x] Engine: open `SpeechSource` as an audio generator fed by `DubBus`, include it in Audio Mixer and needed-source discovery; keep separate dub tracks/stream metadata and replace-original behaviour.
- [x] Rune: Add Source label **Audio Subtitles & Dubbing** selects existing audio source; auto adds to program audio; Properties nested Subtitles/Dubbing toggles; Subtitles Add Source picker lists SpeechSources with subtitles enabled; speaker picker/config visibility.
- [x] Migrate sample TOMLs (`floating.toml`, `multi.toml`, `shared-mic.toml`, `dub.toml`) and update protocol/engine/Rune tests for speech sources (sample validation passed; protocol 197, engine 348/3 ignored, Rune 140 passed).
- [x] Protocol speech tests rewritten and passing (197 protocol tests passed).

### C. Streamlined video filters
- [x] Protocol: rename MatteFilter/MatteBackend to BackgroundRemoval* with kind `background_removal` and `matte` serde alias; update engine/Rune/docs/tests/samples.
- [x] Protocol+engine: add `face_avatar` filter (avatar image path, threshold/detect_fps/hold_ms, YuNet tracker reuse, GPU pass showing avatar cover when no face).
- [x] Engine: trickle down face-found state along each source's ordered filter chain. `face_avatar` reuses an earlier `face_crop` detector state instead of spawning a second tracker; without an earlier provider it runs detection and exposes face-found for subsequent filters. Engine test `face_avatar_fallback_trickles_face_state_along_filter_chain` covers `face_crop -> face_avatar`, `face_avatar` alone, and disabled Face Crop; `crop_rect.face.x` feeds every pass after the provider.
- [x] Protocol+engine: add `circle_spectrum` filter (radius, spectrum bool, audio source, radial bars/glow/colors/opacity, aspect-correct circular mask combined with optional spectrum overlay).
- [x] Rune: friendly filter labels (**Background Removal**, **Face Crop**, **Face Avatar Fallback**, **Circle & Spectrum**), hide legacy `spectrum` from Add filter, default-kind labels in filter list, property visibility.
- [x] Migrate speaker-stage samples from `shape_mask` circle + `spectrum` to `circle_spectrum`, add `face_avatar` where avatar fallback applies, drop separate hidden avatar/ring sources as appropriate.
- [x] Update protocol/engine/Rune tests and docs for new filters and renames (tests passed; README/DESIGN/example README/options/native-upstream/obs-parity/streaming/app docs updated; generated references refreshed).

### D. Audio Spectrum source
- [x] Protocol: `AudioSpectrumSource` (`audio_source`, optional width/height, `spectra: Vec<AudioSpectrumOption>`), styles, validation; cross-source validation allows `program` or existing audio source ids (including speech sources).
- [x] Engine: CPU frame generator fed by `SpectrumStore` bands; draw bars/mirrored/horizontal/wave/circular layers with colors/opacity/rotation/glow; pass spectrum store through source open path; needed-source discovery opens referenced audio; tests for drawing/validation.
- [x] Rune: **Audio Spectrum** in Add Source menu/kind labels; audio source picker; spectra array editor (add/remove/reorder layers, style + settings); file-less transparent source placement in scene; search words.
- [x] Use Audio Spectrum source in sample setup(s) and document options (samples.toml ring sources; speaker README).

### E. Audio Mixer Follow Scene fix
- [x] Rune mixer dock skips `follow_scene` sources not shown in current/preview scene; keep audio-only sources without follow_scene always listed; update empty label; add Rune test.
- [x] Confirm engine Follow Scene audio already scopes playback (SceneAudio); fix is UI listing.

### F. Live installed app configuration and subtitle verification
- [x] Back up/migrate `~/Library/Application Support/Isocast Bevry/setup/collections/default.toml`: converted subtitles/dubbing audio filters to SpeechSources; updated subtitle textbox `source`/removed `filter`; renamed matte; replaced shape_mask/spectrum with `circle_spectrum`/`face_avatar`; kept scene names/layout intent (backup at `<SCRATCH_VOLUME>/Cache/isocast-bevry/backup/live-default-20261225-before-fork-refinements.toml`; validated merged with profile in isolated engine run).
- [x] Rebuild release engine, CLI, daemon and Rune app; reinstall/relaunch installed app keeping bundle/signing/TCC permissions (final ad-hoc output `0.0.16-bevry-20261225-050912`, installed build `1798146552`, signed `Bevry Self-Signing`, codesign valid, no Slint symbols, isolated relaunch APP_RUNNING).
- [x] Verify live config validates and engine opens; run engine on **Floating Video** and **BG-Remove Video** and confirm subtitle cues/caption keys appear for each caption language and rendered subtitle sources show text. Evidence (final installed build 1798146552 binaries): copied live support merged setup valid; floating keys `caption.reading-speech.en` / `.id` populated (`around while I background` / `sekitar sementara saya latar belakang`) and snapshot renders the English text; BG-Remove keys `caption.full-reading-2-speech.en` / `.id` populated and snapshot renders English and Indonesian text; speech pipelines list all three translators; artifacts in `<SCRATCH_VOLUME>/Cache/isocast-bevry/live-verify-20261225-final/` and `live-verify-20261225-final.log`; installed-app check in `verify-app-20261225.log`.
- [x] Check live app remains signed `Bevry Self-Signing`, version/build updated, no Slint/Python sidecars, permissions intact (version 0.0.16, build 1798146552, Bundle ID dev.isocast.bevry, authority Bevry Self-Signing, all four permissions granted read-only with no TCC request).

### G. Docs, schema checks, verification, commits
- [x] Regenerate schema references/openrpc and update README/DESIGN/docs/samples README/native-upstream/options docs for new model and filters/source (references regenerated and `--check` passed).
- [x] Run fmt, targeted clippy, protocol/engine/speech/rune/daemon tests, docs check, sample validation. Final results: `cargo fmt --all --check` OK; protocol 197 passed; engine lib 348 passed / 3 ignored; Rune 140 passed (including sample validation with `samples.toml` and live-patch eye toggle test); clippy all-targets on protocol/engine/rune/daemon/cli clean; `reference-docs.py --check` passed; live support/merged setup check valid with no issues.
- [x] Commit logical changes (protocol/engine/Rune/live config/docs) with Conventional Commits, unsigned: feature code/samples, docs/build, and plan commits.

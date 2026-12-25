* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798188414562-isocast-subtitles-dock-and-mixer-refinements.companion.md](1798188414562-isocast-subtitles-dock-and-mixer-refinements.companion.md)

# Isocast subtitles dock, face centering and mixer refinements (2026-12-25)

## Objective

Track and implement the owner's next bugfix/refinement batch:

1. **Background Blur default:** change the default background blur strength from `0.06` to `0.005`.
2. **Face Video head centering:** when looking sideways, the head is not centered in the circle and leaves excessive whitespace; after looking sideways then straight ahead, the straight-on head stays off-center. Center the whole head so side and front views are both centered with no excessive whitespace. Test against the owner recording `<SCRATCH_VOLUME>/Recordings/*/2026-12-25 16-24-23 floating.mov`.
3. **Subtitles source property order:** put the critical fields first — **Source**, **Speaker**, **Language** — then all styling options.
4. **Subtitle fit and style simplification:** subtitles must fit within the source width/height by shrinking instead of being cut off (no overflow). Drop properties that interfere (`wrap_width` wrapping and `line_height`); everything stays on one line. Replace fixed font sizing with a **Max font size** setting (no minimum size); auto-fit text down to the box.
5. **Subtitles & Dubbing dock:** add a selectable/streaming transcript dock for realtime subtitle and dubbing stats, docked on the right of the video if possible:
   - three vertical panes: original-language subtitles, translated-language subtitles, overall subtitle + dubbing statistics;
   - each subtitle pane is a streaming transcript with the line's time on the left and subtitle text on the right;
   - beneath each subtitle time, a green-to-red delay indicator for that subtitle's latency;
   - show realtime subtitle delay and dubbing generation statistics.
6. **Subtitles & Dubbing properties redesign** (Speech source):
   - **Original Language**: `Autodetect`, plus the list of supported languages.
   - **Subtitle Generation** group that can be enabled/disabled.
   - **Dub Generation** group that can be enabled/disabled.
   - Reuse/shared processing between Subtitle Generation and Dub Generation when languages coincide or a shared audio/recognition/translation pass is available (including audio-to-audio style models where applicable).
   - Rename ambiguous controls: `Subtitles` -> **Subtitles Generation**, and replace `Embed container` / `Embed file` with **Embed inside the streaming container**, **Embed inside the recording container**, and **Save as files alongside the recording**.
7. **Model dropdown summaries:** every model dropdown for fork features (ASR engine, translator backend, TTS engine/voice models, Face model, matte backend, etc.) must show a short summary on option hover and below the selected field: maker, license, runtime/offline status, and performance notes.
8. **Remove Audio Mixer / Advanced Audio Properties entries:** right-clicking an Audio Mixer strip and an Advanced Audio Properties row must allow removing the source, especially sources with no scene items so those surfaces are the only place they can be removed.
9. Follow `bevry-vibes/skills/plans.md`: keep the plan and AI-export companion updated via `ai-export companion`, build/install/verify on the target M1 16 GB, and commit logically.

## Decisions

- **Blur default:** `BackgroundProcessingFilter::default()`/`matte_blur()` returns `0.005`; update validation tests, setup reference, and live config expectation if needed.
- **Head centering:** investigate the owner recording and FaceTracker/FaceVideo geometry. Use stable whole-head bounds/centering across yaw (avoid eye-midpoint/face-box shift/overshoot in profile: profile references show the head clipped at one side and excess wall/door background on the other), stop stale offsets after returning to front, preserve whole-head visibility in side and front views (hair, headphones/back-of-head through nose, chin/shoulders), and add regression/fixture tests (including the owner recording and desired-crop reference where practical).
- **Subtitle source order/style:** protocol `CaptionStyle` removes `wrap_width` and `line_height` from active subtitle styling, renames/changes font sizing to a max font size with legacy compatibility aliases as needed, and the text renderer measures single-line width and shrinks font size (down as needed, no minimum) to fit inside width/height minus padding/outline/shadow. Rune groups/orders Subtitles source fields: Source, Speaker, Language, then typography/box/effects styling.
- **Subtitles & Dubbing dock:** add engine-visible recent cue/dubbing history and metrics (timing/delay per cue, per-target translation, dubbing synthesis/playback stats) consumed by a new Rune dock placed to the right of the video where layout permits. Include source/language panes, selectable text, and green-to-red delay indicators under times.
- **Speech settings:** add autodetect source language (explicit supported language list; engine chooses multilingual/auto-detect path where available), replace speech output toggles with **Subtitle Generation** and **Dub Generation** groups, split container embedding into streaming vs recording flags with sidecar file flag and legacy aliases, and share ASR/translation/diarization work across subtitle/dub outputs keyed by source/language/target.
- **Model summaries:** central metadata table (protocol/Rune) for each selectable model: maker, license, runtime/location, performance notes; wire to option tooltips and selected-field help for all fork model choices.
- **Mixer removal:** right-click context menu on Audio Mixer strips and Advanced Audio Properties rows with a **Remove source** action that removes the source from the setup, scenes, mix/recording audio lists and speech references; works even if the source is in no scene. Add Rune tests and live-app verification.

## Workstreams

- [x] A. Background Blur default 0.005 and docs/tests.
- [x] B. Face Video/profile head centering fix using the owner recording; regression tests.
- [x] C. Subtitles source property grouping/order (Source, Speaker, Language, styling).
- [x] D. Subtitle single-line auto-fit in box, remove wrap/line-height/interfering properties, Max font size; engine/protocol/Rune tests.
- [x] E. Subtitles & Dubbing dock (engine cue/dubbing metrics/history + Rune 3-pane dock with delay indicators and selectable transcript).
- [x] F. Speech properties redesign (Original Language Autodetect, Subtitle/Dub Generation groups, shared processing, renamed embed/stream/recording/file labels and split flags).
- [x] G. Model dropdown metadata summaries everywhere for fork model controls.
- [x] H. Right-click Remove source in Audio Mixer and Advanced Audio Properties (including unattached sources), with live installed-app verification.
- [x] I. Docs/reference regeneration, tests/clippy/fmt, build/install app, installed-app and recording verification, plan companion refresh, commits.

## References

- Screenshots: 4.10.45 pm (Floating Video sideways head), 4.20.03/4.20.05 pm (Cam on Screen sideways/front head), 4.18.01 pm (Subtitles properties order/overflow), 4.35.31 pm (Subtitles & Dubbing properties), 4.39.07 pm (weird labels), 4.45/4.44.06 pm (Advanced Audio Properties removal).
- Side-centering references copied under `<SCRATCH_VOLUME>/Cache/isocast-bevry/face-centering-refs/`:
  - `2026-12-25-164715-wrong-circle-and-scene.png` — Cam on Screen scene, camera input bottom-left and incorrectly offset face circle top-right.
  - `2026-12-25-165050-wrong-offset-circle.png` — closer view of the incorrectly offset circle (head clipped at left, excess wall/door at right).
  - `2026-12-25-164756-desired-crop.jpg` — desired crop that should fill the face circle: whole head/hair/headphones centered with balanced margins.
  - `2026-12-25-164914-camera-input.jpg` — full camera input at that moment, showing the whole head bounds to use for centering.
- Test recording: `<SCRATCH_VOLUME>/Recordings/*/2026-12-25 16-24-23 floating.mov`.
- Current relevant code: `crates/isocast-protocol/src/filter.rs`, `crates/isocast-engine/src/filter.rs`, `crates/isocast-protocol/src/source.rs` (`CaptionStyle`, `SpeechSource`, `SubtitlesOptions`, `DubbingOptions`), `crates/isocast-engine/src/text.rs`, `content.rs`, `speech.rs`, `subtitles.rs`, `crates/isocast-rune/src/properties.rs`, `properties/fields.rs`, `properties/schema.rs`, `mixer.rs`, `mixer/advanced.rs`, `desktop.rs`, `kit/icons.rs`.

## Evidence / state

- Installed app rebuilt with `scripts/bevry-app.sh`: `0.0.16` build `1798198825` at `~/Applications/Isocast (Bevry).app`; `codesign --verify --deep --strict` passes, the app bundle id is `dev.isocast.bevry`, and the installed-app check reports `load_error: None` with screen recording, camera, microphone and system audio all `granted`.
- **Background Blur:** default `blur` is `0.005` in protocol/default parsing and engine matte/blur passes; `docs/setup-reference.md` regenerated with the new default. Live setup loads cleanly with the new default.
- **Face centering:** `FaceLandmarks::head_center` centers the whole head by moving the crop back from the YuNet box toward the back of the head using the nose/eye-midpoint turn, with a small upward hair allowance and zero front-view correction; Face Crop and Face Video share it. Unit tests cover front, three-quarter, profile, mirrored and aspect handling. Owner recording `<SCRATCH_VOLUME>/Recordings/2026-12-25 16-24-23 Untitled/2026-12-25 16-24-23 floating.mov` was rendered through continuous frames at 5 s, 15 s, 30 s and 49 s (`<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-face-recording/t05.jpg`, `t15.jpg`, `t30.jpg`, `t49.jpg`): front and side views keep the whole head/hair/headphones centered with balanced margins, including front after returning from profile. Installed-app live `floating.jpg` also shows both Face Video circles balanced.
- **Subtitles and speech:** protocol has `max_font_size` with legacy `size` alias, dropped `line_height`/`wrap_width` from active style, legacy field cleanup, `SpeechLanguage` (`auto` default, `en`, `id`), split `embed_stream_container`/`embed_record_container`/`embed_file` with legacy `embed_container` mapping to both container flags, `SubtitleCue` delay/translated fields, and shared ASR/translation/diarization. Engine tests cover single-line shrinking to fit, no overflow, transcript language detection and shared translation, cue-store dock publication and dubbing stats. Live installed-app subtitle frame `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-installed-refinements/bg-subtitle.jpg` shows a long subtitle fitting on one line inside the 960 px box with the live setup reading `max_font_size = 72`; live setup reads split speech language/embed keys.
- **Subtitles & Dubbing dock:** engine publishes `speech.dock.original`, `speech.dock.translated`, `speech.dock.stats` and `speech.dock.dubbing`; Rune adds the right-of-video dock with selectable streaming lines, timestamps, green-to-red delay bars and subtitle/dubbing statistics plus a Docks menu toggle and persisted width. Isolated release engine + installed Rune snapshot `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-dubbing-dock-ui/dock.png` (data in `speech-dock.json`) shows 3 original and 3 translated transcript lines with times, delay bars and live dubbing/synthesis statistics; live installed app also populated `speech.dock.original` and `speech.dock.stats`.
- **Model summaries and source removal:** Rune model info table drives option hover help and selected-field summaries for ASR, translator, TTS/voice, Face model and matte backend controls; Rune tests cover all dropdowns. Right-click Remove source in Audio Mixer strips and Advanced Audio Properties rows (including unattached sources) opens confirmation and removes dependent Speech/Subtitles/Face Video sources, scene placements, recording/ISO routes and filter references; Rune UI tests drive both right-click surfaces and validate the cleaned setup.
- **Live source removal verification:** drove the installed app build `1798198825`'s `isocast-ui` and `Isocast Engine` helper against three isolated setups with actual scripted right-clicks, confirmation buttons, engine-state reads, saved-collection inspection, and fresh-daemon reloads in `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-live-removal/` (script copy `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify_live_removal.py`, output log `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-live-removal.log`):
  - `mixer/`: Audio Mixer strip right-click on unattached `spare` tone (`mixer-menu.png` shows Remove source…, `mixer-confirm.png` shows the confirmation) removed `spare`, `spare-speech`, `spare-captions` and cleaned program/ISO audio routes and `source_audio`; engine state, saved TOML, and fresh reload all passed (`reload.json` load_error None).
  - `advanced/`: Advanced Audio Properties row right-click on attached `host` media (`advanced-confirm.png`) removed `host`, `host-face` (Face Video), `host-speech`, `host-captions`, all scene placements for them, and program/ISO/source_audio routes; engine state, saved TOML, and fresh reload passed.
  - `unattached-advanced/`: Advanced Audio Properties row right-click on unattached `unused` media (absent from the Audio Mixer; `advanced-sheet.png`, `advanced-confirm.png`) removed `unused`, `unused-face` (Face Video), `unused-speech`, `unused-captions` and routes; engine state, saved TOML, and fresh reload passed.
  - These live runs exposed and fixed a `SpeechRuntime::sync`/`PcmFeed::drop` deadlock when removing an active speech source: the bounded PCM feed producer was blocked in `send` while its consumer thread waited in `join`. `PcmFeed` now closes the receiver before joining the producer, with regression test `dropping_a_full_feed_closes_the_channel_and_joins_its_producer`.
- **Tests/quality:** `cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets --offline` clean; `cargo test --offline -p isocast-protocol -p isocast-engine -p isocast-speech -p isocast-rune` passed: protocol 201, engine 363 + 3 ignored (plus 3 integration), speech 15 + 4 integration, Rune 157. `scripts/reference-docs.py` regenerated `docs/setup-reference.md` and `docs/openrpc.json`; `--check` clean.
- **Commits:** `2de08a9` (effects blur + whole-head centering), `60494f6` (speech/subtitle engine & protocol), `8a06f7d` (Rune dock, model summaries, source removal), `44768f0` (PCM feed shutdown deadlock fix), plus this docs/plan commit; plan companion generated via `ai-export companion`.

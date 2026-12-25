* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798157875182-isocast-subtitles-and-effects-bugs.companion.md](1798157875182-isocast-subtitles-and-effects-bugs.companion.md)

# Isocast subtitles and effects bug fixes (2026-12-25)

## Objective

Address the latest owner feedback, starting with the critical subtitle regression:

1. **subtitles only show for a few seconds** in the installed app's **Floating Video** and **BG-Remove Video** scenes, then disappear for most of talking time; they should stay visible nearly continuously while the speaker talks.
2. Changing the properties of a **Floating Face** source does not change its live preview at all; properties also need clear visible grouping so settings are legible.
3. The face crop is still crammed inside the circle; the entire face crop result should start at the circle top and circle bottom instead of the circle having large margins cut off from the crop.
4. Drop all fork custom video filters except **Background Processing**, with options for **Background Removal** and **Background Blur**, and **Face Crop** (kept for the **BG-Remove Video** scene).
5. Rename the **Floating Face** source to **Face Video**.
6. Ensure fork custom sources have unique icons that represent them.
7. Avatar fallback in **Floating Video** and **BG-Remove Video** pops to an avatar for a few frames even though the face stays visible; make avatar fallback less sensitive/responsive, waiting a few seconds of no face, checking every 3 seconds.
8. Subtitles Add Source options should only list Audio Subtitles & Dubbing pipelines available to the current scene (including Audio Mixer sources available to all scenes), and a generic name like `Subtitles 7` should instead live-update from the selected source until Add, Cancel or Back.
9. Keep plans and companions compliant with `bevry-vibes/skills/plans.md`: AI-export companion transcripts generated with `ai-export companion`, current `agent-detect` Assisted-by trailers, and existing non-ai-export companions replaced.

## Decisions

- Subtitle cadence: speech workers must not block the PCM reader on model/translation latency. Queue VAD jobs so partials and finals are processed asynchronously, publish cues with display windows anchored to live engine time (`now_ms`) plus hold, and cover continuous speech without blank gaps. Add regression tests for late publishes and continuous coverage, and verify coverage ratio in the installed app.
- Face Video source: keep `kind = "floating_face"` for compatibility with existing setups, but label the source **Face Video** everywhere (Rune kind list, schema/filter labels, Add Source, error/help text, docs). Its synthetic `floating_face` filter remains internal.
- Effect filters: only expose **Background Processing** and **Face Crop** as fork custom video filters in Rune's Add Filter menu; keep prior legacy kinds loadable and hidden for compatibility, and migrate the live collection and floating sample off standalone Face Avatar/Circle & Spectrum/Floating Face filters. Rename `background_removal` kind/UI to **Background Processing** (`background_processing` with `background_removal`/`matte` aliases) and add a mode choice for **Background Removal** (existing matte path) and **Background Blur** (blur the background behind the matte foreground with the same tracker/mask pipeline).
- Face Video geometry: map the square face crop (and avatar/full-frame fallback) into the circle's bounding square when circle crop is enabled so the crop's top and bottom align with the circle top and bottom, removing the extra outer margin and showing the entire crop inside the circle; keep spectrum bars starting at the circle radius and bounded by the square.
- Live preview: the installed-app logs showed source property field edits were never applied while the sheet stayed open; the preview was static because edits are local until Apply. Add a temporary live preview patch (not undoable) for Face Video (`floating_face`) source fields while the properties sheet is open, and revert it on Cancel/Escape/Revert (committed on Apply/OK). Group Face Video, Background Processing and Face Crop properties with visible `section` headings and test field visibility/live preview.
- Avatar fallback: add a separate fallback grace period (default 3000 ms, exposed as `fallback_hold_ms` / "Avatar fallback delay") used by face-found/avatar visibility, independent of the short crop hold; initialize grace on tracker start so startup frames do not flash the avatar, and keep the last crop during grace. Verify no avatar pop while the face remains visible.
- Custom source icons: add distinct icon glyphs for the fork sources in Rune's icon catalog and map Subtitles, Audio Subtitles & Dubbing, Audio Spectrum and Face Video to unique, representative icons (distinct from each other and every built-in source kind).
- Subtitles Add Source picker: compute scene availability like the Audio Mixer (direct/nested scene sources, sources referenced by derived Speech/Face Video/Audio Spectrum/Subtitles views, plus audio-only sources with Follow Scene off that are available in every scene). In the Add Subtitles dialog (and Subtitle source properties picker), list only speech sources with subtitles enabled that are available to the current scene. Default names derive from the selected source (for Subtitles, strip ` Subtitles & Dubbing` and append ` Subtitles`, deduplicated), staying live while the picker changes until Add/Cancel/Back, then fixed once created.
- Plans: new plan and all plan companions live in `.plans/`; companions are generated/updated only with `ai-export companion` (never hand-written), with Assisted-by generated fresh via `agent-detect trailer assisted-by --all`.

## Workstreams

### A. Subtitle continuous coverage
- [x] Finish refactoring `crates/isocast-engine/src/speech.rs` speech worker queue and live-time cue windows.
- [x] Add regression tests for late cue publish hold and continuous caption coverage.
- [x] Verify installed app coverage on Floating Video and BG-Remove Video for 20+ s talking time.

### B. Face Video rename, geometry, preview, grouping, icons
- [x] Rename Floating Face source labels to Face Video in Rune/protocol/docs while keeping config compatibility.
- [x] Fix face crop/avatar/full-frame mapping into circle bounds (`floating_face` shader) and add shader/geometry tests.
- [x] Diagnose and fix Face Video source live preview updates; test applied property changes.
- [x] Add visible property grouping sections for Face Video/filter controls.
- [x] Add unique Rune icons for fork custom sources.

### C. Filters consolidation and Background Processing
- [x] Hide/drop fork custom video filters except Background Processing; migrate live collection and samples to derived Face Video sources/background processing.
- [x] Add Background Processing mode enum (removal/blur), engine blur shader pass using matte mask, validation/UI labels, and tests.

### D. Avatar fallback stability
- [x] Add configurable fallback grace (default 3 s) and startup grace; keep face crop during brief misses; update live collection/samples and tests.

### F. Subtitle options and live source-based names
- [x] Filter Add Subtitles/Subtitle property options to pipelines available to the current scene, including global Audio Mixer sources.
- [x] Live-update the Add Source name from the selected source until Add/Cancel/Back, and add Rune tests.

### E. Verification and plan compliance
- [x] Build/install Rune app with shared target; verify signed app permissions and actual scenes.
- [x] Run fmt, clippy, targeted/full tests, docs/reference regeneration and checks.
- [x] Regenerate all plan companions with `ai-export companion`; fix existing non-ai-export companions and add missing companions.
- [x] Commit logically with agent-detect co-author trailer and unsigned agent commits.


## Evidence / state

- Installed app rebuilt with `scripts/bevry-app.sh`: version `0.0.16`, build `1798161226` at `~/Applications/Isocast (Bevry).app`; `codesign --verify --deep --strict` passes; `isocast permissions --json` reports screen recording, camera, microphone and system audio granted; no terminal/harness grants.
- Live collection `/Users/balupton/Library/Application Support/Isocast Bevry/setup/collections/default.toml` migrated (backup `.../backup/live-default-20261225-083637-before-effects-cleanup.toml`): `floating-reading` derived Face Video source replaces the removed reading filter, `background_processing` mode `remove` replaces `background_removal`, `face_crop` stays on `full-reading-2`, and Face Video sources carry `fallback_hold_ms = 3000`; `isocast get --json` loads with no error.
- Installed-app caption coverage over 30 s per scene (samples every 0.2 s, engine warm, no env overrides): **Floating Video** `caption.reading-speech.en` 89.0%, `.id` 89.0%, both 87.4%; **BG-Remove Video** `caption.full-reading-2-speech.en` 95.3%, `.id` 95.3%, both 94.5%. Earlier cold-start run also showed captions from ~3.1 s after engine start through the rest of the clip with one short speech pause.
- Installed-app live program evidence: `.../verify-installed-floating/floating-live-final.jpg` (two Face Video crops fitted to circle top/bottom with border, spectrum bars and both subtitle languages) and `.../verify-installed-floating/bg-live-final.jpg` (Background Processing removal + Face Crop + both subtitle languages). Live face tracker keys stayed `found = true` over the capture window (one 0.15 s raw miss on `floating-reading`, absorbed by the 3 s fallback grace).
- Background Blur isolated live render via release daemon: `.../verify-blur/blur.jpg` (smooth two-pass separable Gaussian background, sharp person). Protocol/filter tests cover `background_processing` remove/blur modes and WGSL validation.
- Tests: `cargo test -p isocast-protocol --offline` 199 passed; `cargo test -p isocast-engine --offline` 357 passed, 3 ignored; `cargo test -p isocast-rune --offline` 149 passed; `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --offline` clean; `scripts/reference-docs.py --check` clean after regenerating `docs/setup-reference.md` and `docs/openrpc.json`.
- Companion compliance: generated/refreshed every plan companion with `ai-export companion --no-titles` (titles unavailable/slow; plans.md fallback) from sessions `ses_d888ec909ffdluxuBSYbHVVRpl` and `ses_d59c61f44ffeYnyB25bgn6Omz5`; replaced the hand-written 179808 companion and added missing companions for 1798143007000, 1798149460000 and 1798157875182; every plan starts with fresh `agent-detect trailer assisted-by --all` and Companion bullets.

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a62b248b001pgB1DuDVfgZMbP", "time": "2026-12-24T03:49:34.992Z" }
```

You’re right on both counts.

1. **The Python sidecar is the wrong architectural boundary.** It duplicates the engine’s audio tap, config, data store, overlays, audio playback, and model lifecycle behind a second CLI/HTTP panel/JSON toggle system, and it makes packaging, permissions, model downloads, and Linux support much harder.
2. **Restoring Slint after merging 0.0.16 was a mistake.** The right move was to port the fork’s missing features into `isocast-rune` and delete the Slint app, not keep two UI stacks. The existing `DESIGN.md` decision to preserve Slint should be reversed.

## What “inside Isocast” should mean

One stack:

```text
Rune app ──┐
CLI ───────┼── isocastd / engine
MCP ───────┘      ├─ audio pipeline (PCM taps, filters, mixes, tracks)
                  ├─ speech subsystems (ASR → MT → TTS, diarization)
                  ├─ data store + caption overlays
                  └─ model manager/cache
```

No `isocast-sidecar` process, no Python venv, no `listen` subprocess for captions, no HTTP toggle panel, no file-patching a media source to play TTS. Also remove the hidden Python MODNet helper in `matte.rs` by moving it to the same native model runtime.

## Brainstorm: ways to run speech inside Isocast

### Option A — Native Rust speech subsystem (recommended)

Add a workspace crate such as `isocast-speech`, owned by `isocast-engine`/`isocast-daemon`, with native worker threads and one shared scheduler.

| Sidecar function | Native replacement |
|---|---|
| PCM tap (`isocast listen`) | Engine-side pre-mix tap already exists internally; feed bounded queues directly |
| VAD / partials / utterance ordering | Rust in engine worker; later swap in Silero/SAVA ONNX if needed |
| Whisper ASR | Embed `whisper.cpp` (MIT) via a Rust FFI crate, or ONNX Whisper through `ort`; share one warm model across sources |
| Translation | Native translator trait; default OPUS-MT exported to ONNX via `ort`, `tokenizers` crate; target `none` bypasses it |
| ArboTTS dubbing | Port the MIT ArboTTS frontend/G2P subset to Rust; run the Apache-2.0 VITS ONNX models with `ort`; resample with `rubato`; emit PCM directly into a native dub source/track |
| Speaker diarization | ECAPA exported to ONNX + Rust online cosine clustering; remove SpeechBrain/PyTorch dependency |
| Model downloads/cache | Rust model registry with manifest, licence, SHA-256, progress, cache directories; no `uv`/pip/Hugging Face Python tooling |
| Dubbing playback | Native in-memory speech audio source/track (scheduled clips, gain/mute/monitor, separate output audio track) instead of patching `Source.files` |
| Apple extras | Optional native macOS adapters in `isocast-platform-macos` (Foundation Models / AVSpeechSynthesizer) behind the same traits; never required and not open-weight defaults |
| Trelis experiments | Drop from the shipped app path; keep research scripts outside the product, or port only if a native runtime exists later |

Why this is the best fit:
- Reuses the engine clock, PCM buffers, source filters, mixing, data store, caption overlays, and multi-track output directly.
- No extra process/interface to secure or supervise; failures stay in worker threads and can be reported as source/filter warnings.
- One config surface: the existing `Subtitles` audio filter and the setup schema.
- `isocast speech`/MCP/CLI offline commands can call the same crate or daemon methods.

Tradeoffs:
- Porting the ArboTTS frontend/G2P and ONNX/tokenizer pipelines is real work.
- Need to verify ONNX Runtime/whisper.cpp latency and memory on the base M1 Mac mini, and sign native dylibs inside the app bundle.
- Watch licences when replacing `phonemizer`/`espeak-ng`; prefer permissive Rust G2P/lexicon code or an isolated optional component if GPL becomes a concern.

### Option B — Pure Rust model runtime (`tract`/`candle`/`burn`)

Run everything in pure Rust:
- Pros: no native C++ dylibs, easiest packaging.
- Cons: engine’s `tract` fallback for MODNet is already slower than ONNX Runtime; Whisper/MT/TTS large-model support and performance would be uncertain on M1. Best as a fallback for small models, not the default for all speech.

### Option C — Native plugin tier

Expose ASR/MT/TTS as an internal plugin capability (WASM or native module):
- Pros: isolates optional/experimental models and third-party engines.
- Cons: WASI/Wasmtime is not a good fit for multi-GB ONNX/torch models, Metal/CoreML access, and realtime audio today. Process plugins would recreate the sidecar boundary you want gone.

**Recommendation:** Option A with a small model-runtime abstraction: `ort` for ONNX models (Whisper/OPUS-MT/ArboTTS/ECAPA/MODNet), embedded `whisper.cpp` if ONNX Whisper is not fast enough, and optional macOS-only adapters for Apple extras. No Python anywhere in the app or engine.

## How the UX becomes intuitive

- **Subtitles is one object**: a source’s `Subtitles` audio filter owns ASR engine, source/target language, translator backend (`None / Do not translate`, OPUS-MT, optional Apple), dubbing voice/mode, and status. No separate sidecar panel or toggle JSON files.
- **Dubbing is native audio routing**: synthesized speech feeds a real dub audio source/track in the engine. Mute/replace-original and separate-language-track behavior become normal mixer/track controls instead of external file patches and `apply --live` calls.
- **Captions are already native**: engine data keys and automatic text overlays stay; Rune displays and edits them through normal source/filter/scene UI.
- **Offline work shares the pipeline**: `isocast transcribe`, `translate`, `speak`, `diarize` and MCP tools use the same native code paths, not a second executable.
- **Demo toggles disappear into real controls**: face fallback, filters, subtitle visibility, follow-scene, active-speaker focus, etc. belong in Rune’s Filters/Mixer/Scenes UI or source properties. Sample setups remain plain TOML.

## Rune migration instead of keeping Slint

The Rune app already has schema-driven source/filter forms, audio filter lists, mixer advanced properties, and add-source UI. Port the fork-only pieces into `crates/isocast-rune`:

1. Add Source → **Subtitles** entry and Create Subtitles sheet: pick audio source, configure filter fields, attach filter, add audio-only scene item, open Filters with it selected.
2. Conditional field behavior: disable Translator backend when target is `None / Do not translate`.
3. Add missing `follow_scene` control in Rune’s Advanced Audio Properties.
4. Ensure filter/property forms cover `Subtitles`, `face_crop`, `matte`, `spectrum`, and all fork fields with good labels/options.
5. Replace sidecar panel-only stage toggles with Rune-native controls or scene/source preset setup.
6. Add Rune snapshot/interaction tests for these flows.

Then delete the legacy Slint stack:
- `crates/isocast-ui`, `crates/isocast-ui-interface`, `vendor/i-slint-renderer-skia`
- Slint workspace members/deps/profiles/scripts and `ISOCAST_APP_TARGET=isocast-ui`
- Switch `scripts/bevry-app.sh`/release packaging to Rune (`isocast-rune`), keeping the fork bundle IDs and stable signing identity
- Remove Slint references/decisions from `DESIGN.md`, `README.md`, `THIRD_PARTY_NOTICES`, docs
- Verify Rune app build/install/TCC/permissions on macOS, plus Linux where relevant.

## Suggested order

1. **Rune-only UI migration** and delete Slint; keep the fork bundle/signing flow working.
2. **Native speech foundation**: `isocast-speech` crate + model registry + in-engine tap + Subtitles filter worker + Whisper ASR producing caption keys; remove auto-spawn of sidecar.
3. **Native translation** (OPUS-MT ONNX, target `None`) and optional macOS Foundation adapter.
4. **Native TTS/dubbing** into engine audio sources/tracks; remove file patching.
5. **Diarization + offline CLI/MCP commands + native MODNet**, then delete `sidecar/`, Python helpers, `.venv`/uv docs and samples that depend on them.

This also naturally resolves the earlier “dub as a real additional audio track in streams/containers” requirement: once dubbing is a native engine audio bus, recordings and RTMP can expose it as an actual audio track without ISO routing workarounds.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a6320fdd001cZwpgJWLa1rFna", "time": "2026-12-24T03:57:08.523Z" }
```

> - Add Source → Subtitles: attaches a subtitles filter to the chosen audio source, adds its audio-only scene item, and opens Filters with the new filter selected.

THAT IS NOT WHAT I WANTED AT ALL

the "Add Source -> Subtitles" should attach to an existing subtitles filter, it should function as a textbox to place the subtitles on the screen, with appropriate "Edit Transform" options for customising its style, and "Properties" for selecting which audio filter and which language it is for.

So adding a subtitle filter creates a subtitle pipeline, it should have a checkbox for:
embedding subtitles (.srt, or whatever format the container uses) into the stream and recording container.
embedding subtitles alongside the recording file

Add source subtitles extends textbox to place and position the subtitles on the screen, with transform options for customising its style/location/etc, and properties for customisgin which audio filter and language it is for.

---

As for your recent reply go with your recommendation. You have pulled in our framework/fedora push right?

We'll let upstream review and consider our work for their plugin system.

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a633886b001UZEbxDY948Y2s1", "time": "2026-12-24T03:58:44.849Z" }
```

You’re right — I built the wrong Subtitles flow. The correct model is:

## Subtitles as two separate things

### 1. `subtitles` audio filter = the caption pipeline
Attached to an audio source in Filters. It produces timed caption cues and updates the live `caption.<source>.<lang>` data keys.

It carries the embedding checkboxes:
- **Embed subtitles in the stream and recording container** — mux a timed-text/subtitle track into the output container where the format supports it (and stream subtitle metadata/cues where the streaming format supports it).
- **Write subtitles alongside the recording file** — write a sidecar file (`.srt` or container-appropriate format) next to each recording.

Changing target language to `None / Do not translate` disables translation and the translator backend, as already added.

### 2. Add Source → Subtitles = a subtitle textbox source
It does **not** create or attach a filter. It:
- References an existing subtitles filter pipeline and selects which language it displays (original or translated).
- Behaves like a text source/toolbox for live captions: scene item rect, position, scale, rotation, crop and other Edit Transform controls.
- Has text styling fields like a text source (font, size, weight, italic, color, outline, shadow, background, alignment, wrap, padding, line height).
- In **Properties**, you choose the audio filter/pipeline and language; styling/placement lives in the subtitle source and scene item.
- Multiple subtitle boxes can reference the same pipeline with different placement/styles.

The auto-attach/add-scene-item/auto-overlay behavior from `631fcc6` is wrong and should be removed rather than extended. Existing manually data-bound text items can still work, but explicit Subtitles sources become the way you place captions on screen.

## Framework/Fedora push status

I fetched `origin` and `upstream`. I do **not** see a new Fedora/framework push on `origin`:
- `origin/main` is still `631fcc6` (our subtitle commit).
- No matching branch/commit appears on `origin`; the earlier Fedora work (`61680a1`, `2055d25`, etc.) is already in our history.
- `upstream/main` has advanced from `52be36d` to `7ba99bb` (#390 and #392), which I have not merged yet.

If the framework/Fedora push went to another remote/branch/repo, tell me where and I’ll pull it before changing code.

## Direction

Agreed on the recommendation: Rune-only app, native Rust speech subsystem inside Isocast, no Slint maintenance and no Python sidecar product path. The corrected Subtitles model fits that directly: the pipeline lives in the engine, subtitle boxes are native scene sources, and embedding/sidecar output consumes the pipeline’s timed cues. We can keep the model-backend boundary clean enough that optional engines could later slot into upstream’s plugin system rather than being a separate sidecar application.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a63395040019B6blJBfQYCfrW", "time": "2026-12-24T03:59:21.860Z" }
```

Dub should also be an "Audio filter" alongside the Subtitles audio filter

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a6341917001sdx7HcCG7cXAN7", "time": "2026-12-24T03:59:21.885Z" }
```

Agreed — dubbing belongs in the same Audio Filters model as subtitles, not as a sidecar panel toggle or a patched `dub` media source.

## Revised audio filter model

On an audio source’s **Filters → Audio Filters**:

### `Subtitles` filter — caption pipeline
- ASR engine, source language, translator backend, target language (`None / Do not translate`)
- Checkbox: **Embed subtitles in stream and recording containers**
- Checkbox: **Write subtitles alongside the recording file**
- Produces timed caption cues and live `caption.<source>.<lang>` keys for Subtitle sources.

### `Dubbing` filter — speech synthesis pipeline
- Source language, target language, ASR/translation settings — or automatically shares the ASR/translation work with the source’s `Subtitles` filter when both are enabled for the same language
- TTS engine + voice (ArboTTS Nina/Omar default; optional macOS voices)
- Output mode: **Separate dub audio track** (default) and/or **Replace original dialogue**
- The filter’s `enabled` toggle starts/stops dubbing, replacing the sidecar’s `dubbing` toggle.
- Generated speech goes directly into a native engine dub bus/audio track — no file patching, no `dub` media source, no `dub_replaces_original` panel toggle.
- The dub track is exposed in the Mixer as a normal generated audio track (mute/gain/monitor/status) and sent as a real separate audio track in recordings and streams with language/voice metadata.

If a source has `Subtitles` and `Dubbing` filters that need the same target language, the engine runs one ASR → translation pipeline and feeds both the caption cues and the TTS output.

So the old sample pattern of a `dub` source plus JSON `dubbing`/`dub_replaces_original` toggles disappears entirely; dubbing becomes a native, enableable audio filter with a generated output track.

Still need the location/branch of the framework/Fedora push you mentioned — it isn’t on `origin/main` or any `origin` branch I fetched.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a634e5b3001r25KkZmtT318ai", "time": "2026-12-24T04:00:14.304Z" }
```

write a plan for these refinements

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a636b75d001FDsuw02mWGyqAN", "time": "2026-12-24T04:02:13.475Z" }
```

Wrote and pushed the plan:

- [`.plans/1798084856735-isocast-native-speech-and-rune.md`](.plans/1798084856735-isocast-native-speech-and-rune.md)
- [`.plans/1798084856735-isocast-native-speech-and-rune.companion.md`](.plans/1798084856735-isocast-native-speech-and-rune.companion.md)
- Commit: `72e3ab5` on `origin/main`

The plan covers:
- **Corrected Subtitles model**: `subtitles` audio filter = caption pipeline with container-embedding and recording-sidecar-file checkboxes; `subtitles` source = styled, positional textbox referencing a pipeline and language; removal of the wrong auto-attach/auto-scene-item overlay behavior.
- **Dubbing as an audio filter**: `dubbing` filter generating a native dub audio bus/track, sharing ASR/translation with Subtitles where possible, separate audio tracks in streams/recordings, optional replace-original mode, and removal of the `dub` media source/panel toggle pattern.
- **Native Rust speech subsystem**: `isocast-speech`, embedded ASR, ONNX/native translation/TTS/ECAPA/MODNet, model registry/download/licensing, engine taps, offline CLI/MCP parity, removal of Python/uv/sidecar/HTTP panel helpers.
- **Rune-only app migration**: port fork features to `isocast-rune`, delete Slint crates/vendor/profiles/scripts, preserve fork bundle ids and signing/TCC.
- **Verification, risks, and open checkpoints**, including locating the missing framework/Fedora push, deciding MOV/MP4/RTMP subtitle representations, dub-track grouping rules, and native runtime/licence checks.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a638cf780011A4wzdu9bBkyIq", "time": "2026-12-24T04:04:30.774Z" }
```

> I fetched origin and upstream. I do not see a new Fedora/framework push on origin:
>
> - origin/main is still 631fcc6 (our subtitle commit).
> - No matching branch/commit appears on origin; the earlier Fedora work (61680a1, 2055d25, etc.) is already in our history.
> - upstream/main has advanced from 52be36d to 7ba99bb (#390 and #392), which I have not merged yet.
>
> If the framework/Fedora push went to another remote/branch/repo, tell me where and I’ll pull it before changing code.

the fedora session reported this earlier:
Pushed main to origin: 9e3c976..ea99f57.

Also updated the remote URL to the canonical lowercase location GitHub reported: https://github.com/bevry-vibes/isocast-bevry.git.

---

so you didn't get those commits?

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d888ec909ffdluxuBSYbHVVRpl", "message": "msg_2a638e924001STHssE1kh0xJXM", "time": "2026-12-24T04:04:37.290Z" }
```

Yes — we have them. Those commits are in our history and on `origin/main`:

```text
ea99f57 fix(linux): label launcher as Isocast (Bevry)
2055d25 docs: record Fedora Rune desktop build
60b44ff docs: record Fedora baseline and Linux trials
91ebc41 perf(trelis): lower streaming ASR load memory
61680a1 feat(sidecar): add Linux and Fedora support
```

`git merge-base --is-ancestor ea99f57 HEAD` and `9e3c976` both succeed, and `main`/`origin/main` contain them. They were pulled into the fork earlier, before our later commits (`631fcc6`, `72e3ab5`). So the `9e3c976..ea99f57` push is not missing; my earlier check was only about whether there was a **newer** push after those commits. At that point `origin/main` pointed at our `631fcc6`, and now at `72e3ab5`.

Our `origin` is also already the canonical lowercase repository, over SSH:

```text
git@github.com:bevry-vibes/isocast-bevry.git
```

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a63f0bd2001UvzGZybYLvhqVk", "time": "2026-12-24T04:11:48.756Z" }
```

from the plan:

> Locate and pull the framework/Fedora push the owner mentioned. As of 2026-12-24, origin/main is at 631fcc6 and no Fedora/framework branch or newer commit appears on origin; upstream/main has advanced to 7ba99bb and is not merged.

this is what the fedora session reported:

> the fedora session reported this earlier:
> Pushed main to origin: 9e3c976..ea99f57.
>
> Also updated the remote URL to the canonical lowercase location GitHub reported: https://github.com/bevry-vibes/isocast-bevry.git.

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a6b2ba57001W1oZWrIMThi5UM", "time": "2026-12-24T06:17:40.701Z" }
```

Continued the plan and pushed the native speech/Rune work through the next major phase.

### Completed
- **Merged upstream/main** (`7ba99bb`) cleanly in `b7003fe`; resolved the earlier Fedora push question (`ea99f57` is already in history).
- **Embedded subtitle tracks**:
  - Added `isocast-mux::timed_text` to rewrite finished MOV/MP4/M4V files with language-tagged `tx3g` timed-text tracks, preserving media offsets and skipping duplicate-language tracks.
  - Wired `embed_container`/`embed_file` through engine recording outputs with pause mapping, multi-language SRT naming, and per-language tracks.
  - Verified on a real sample with `avmediainfo`: intact AAC/H.264 streams plus `eng` and `ind` `tx3g` tracks, 0 errors.
- **Native ECAPA diarization**:
  - Added Apache-2.0 ECAPA-VoxCeleb ONNX embeddings through ONNX Runtime, with registry checksum/size metadata.
  - Added offline `transcribe`, `translate`, `speak`, `diarize` helpers shared by CLI, daemon, and MCP.
  - Verified: ECAPA self-similarity 1.000000, cross-speaker 0.348296; shared-mic diarization found 2 speakers / 5 utterances in 43.4 s cold.
- **Protocol, daemon, CLI, MCP parity**:
  - Added `speech_transcribe`, `speech_translate`, `speech_speak`, `speech_diarize` protocol methods with daemon handlers, network-root path validation, MCP tools, and regenerated CLI/setup/MCP/OpenRPC docs.
  - Verified against an isolated daemon: translation, speech synthesis, and transcription all answered correctly.
- **Optional macOS voice adapter**: `DubbingTts::Say` now uses `/usr/bin/say` with Damayanti/Samantha defaults; Siri and Foundation Models options warn and fall back.
- **Docs, samples, notices**:
  - Rewrote sample setup validation into Rune tests; all speaker-stage TOMLs validate.
  - Added native measurements and historical-baseline notes to docs, upstream integration notes at `docs/native-speech-upstream.md`, and native model/library notices in `THIRD_PARTY_NOTICES`.
  - Regenerated and checked reference docs and notices.
- **Verification**:
  - `cargo check --workspace --offline` passed.
  - Protocol: 190 passed.
  - Engine: 335 passed, 3 ignored.
  - Mux: 7 passed.
  - Speech: 15 lib tests plus integration tests.
  - Rune: 133 passed.
  - `cargo fmt --check`, targeted clippy for `isocast-mux`/`isocast-speech`, doc checks, and notices check passed.

### Still open / unmeasured (recorded in the plan)
- Live shared-microphone speaker routing into per-speaker caption/dub buses — ECAPA and offline diarization work, but live routing is not wired.
- Stream output with separate dub audio tracks / VOD interaction — recordings carry dub tracks; streams still carry only the program mix.
- Live M1 performance measurements of the native pipeline and MODNet after helper removal.
- Full Rune release app rebuild/install/permission verification. The installed `~/Applications/Isocast (Bevry).app` is still the older Slint build; disk headroom on `<SCRATCH_VOLUME>` is ~1.8 GiB, so the release bundle rebuild was not attempted. No TCC permissions were requested or changed.
- Full clippy across engine/CLI/daemon/Rune was not run.

---

# prompt

``` json
{ "harness": "opencode", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a6e685e1001XoY7EkyHMswQa4", "time": "2026-12-24T07:14:23.559Z" }
```

removable volume perm granted

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a6f10fda001L96AGQ5U89Dohv", "time": "2026-12-24T07:25:45.828Z" }
```

Completed the next step: live shared-mic speaker routing is wired and verified, disk space was freed, the Rune app was rebuilt and installed, and M1 measurements were recorded.

### Live shared-microphone routing
- Added `diarize`, `speaker_count`, `diarizer_threshold` to `subtitles`/`dubbing` filters, `speaker` slot selection to `dubbing` filters and `subtitles` sources (Rune UI included).
- Engine speech worker now shares one in-process ECAPA embedder, runs an `OnlineDiarizer` with speaker limits, assigns speaker slots for final utterances, publishes `caption.<source>.s<N>.<lang>` plus mixed keys, and routes `dubbing` filters to their matching speaker slots as separate dub tracks.
- Updated `examples/speaker-stage/shared-mic.toml` with diarized captions, four speaker textboxes, and Nina/Omar dub tracks.
- Converted Whisper loading to runtime `dlopen` (no Homebrew dylib linked into app binaries) and enabled GPU Whisper by default on macOS.

### Rune app rebuild and verification
- Initial release build exposed Homebrew `libwhisper`/`libggml` linkage; fixed with the runtime loader, then rebuilt via `scripts/bevry-app.sh`.
- Installed `~/Applications/Isocast (Bevry).app` build `1798095895`:
  - Signed with `Bevry Self-Signing`; `codesign --verify --deep --strict` passed.
  - No Slint symbols (`i_slint_core` absent); contains `isocast_rune::`.
  - Packaged binaries have system-only library dependencies.
  - Relaunch with isolated support stayed running (`APP_RUNNING`).
  - Read-only isolated `permissions --json` reported `screen_recording`, `camera`, `microphone`, `system_audio` all **granted**; no TCC changes requested.
  - No sidecar/Python/uv/whisper-server files in the bundle.

### M1 measurements recorded
- `crates/isocast-speech/examples/m1_bench.rs` (release, cached models):
  - Whisper multilingual GPU, 6 threads: load 558 ms, first 696 ms, warm 510 ms per 2 s clip.
  - OPUS-MT: load 514 ms, warm 251 ms/sentence.
  - ArboTTS Nina: load 398 ms, warm 60–68 ms per 2.4 s clip.
  - ECAPA: load 284 ms, warm 63–66 ms/utterance.
  - All-model peak RSS: ~1.04 GiB.
- Live release isolated daemon with `shared-mic.toml`: first caption key at 4.2 s from cold engine start; both `s1.*`/`s2.*` and mixed keys observed.
- 15 s shared-mic recording: 450 frames, 0 dropped frames, 0 audio dropouts; tracks `program` + `dub:shared-mic:dub-a` + `dub:shared-mic:dub-b`; daemon CPU avg ~39% / peak 111% of one core; RSS max ~1.15 GiB including recording.
- 9 s full-scene MODNet recording: 270 frames, 0 dropped frames, 0 audio dropouts; CPU avg ~85% / peak 120% of one core; RSS max ~272 MiB.
- <SCRATCH_VOLUME> cleaned from 66 MiB to ~23 GiB free.

### Final verification
- `cargo fmt --all -- --check` passed.
- Protocol: 192 passed.
- Engine: 336 passed, 3 ignored.
- Rune: 134 passed (including 7 speech tests).
- Mux: 7 passed.
- Speech: 15 lib tests plus Whisper/Arbo/translate/ECAPA integration tests passed.
- Clippy passed for protocol/mux/speech (all targets) and engine/CLI/daemon/Rune (libs/bins).
- Generated reference-docs and third-party notices checks passed.

### Remaining open items
- Stream dub tracks and RTMP/FLV subtitle behavior (program recordings already carry separate dub tracks; streams still send only the program mix).
- Automatic active-speaker dimming (manual `dim` filters remain available).
- Long-duration (>15 s) native performance runs.
- Developer ID notarization (ad-hoc app/DMG built and verified).

Working tree is clean; final commits are `d55e328`, `d929aa8`, and `ab849fc`.

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a72706f0001QgPniKw92toBIH", "time": "2026-12-24T08:24:42.486Z" }
```

The Rune app rebuild is still running in the background. The stream dub-track implementation and active-speaker focus are complete, tested, and verified live on the M1; once the rebuild finishes I will verify the installed app and commit the final changes.

---

# response

``` json
{ "agent": "opencode-opencodego-deepseekv41flash", "session": "ses_d59c61f44ffeYnyB25bgn6Omz5", "message": "msg_2a72c71770012sqMcx1F4zf1gX", "time": "2026-12-24T08:30:37.436Z" }
```

Implemented and committed both remaining acceptance items.

### 1. Native dub audio tracks over Enhanced RTMP
- Program audio taps now carry separate dub PCM into the shared encoder, which encodes live, Twitch VOD, and dub AAC tracks together.
- Streams snapshot enabled `dubbing` filters with `separate_track = true`, advertise each extra track in `audioTrackIdInfoMap` with `language` (ISO 639-2), `name` (`dub:<source>:<filter>`), and `voice`, and repeat headers/layout on reconnect.
- Track numbering:
  - Track 0: live program mix
  - Twitch: track 1 reserved for the VOD archive; dub tracks start at ID 2
  - Other destinations: dub tracks start at ID 1
- Explicit server refusal falls back to the main track with a diagnostic warning.

**Live verification on M1 using a mock Enhanced RTMP receiver:**
- 15 s custom stream with `shared-mic.toml`: tracks 0/1/2, 693 frames each, non-silent distinct dub tracks, 0 audio dropouts, `target_audio_kbps = 384`, metadata keys 1/2 with `eng`, names/voices.
- 15 s Twitch stream with `leave_out_of_vod`: tracks 0, VOD 1, dub 2/3; 692 frames each; 0 audio dropouts; `target_audio_kbps = 512`.
- 15 s Twitch stream without exclusions: tracks 0/2/3; 692 frames each; metadata keys 2/3 only, confirming track 1 remains reserved on Twitch.

### 2. Automatic active-speaker dimming for diarized slots
- Added `focus_speaker` and `focus_source` to `color_correction` with setup validation.
- Diarized final utterances publish `speaker.<source>.active` and `speaker.active` data keys until the cue hold expires.
- Focus filters apply only while a different speaker slot is active, clear when nobody speaks, and still frames redraw when the active slot changes.
- `examples/speaker-stage/shared-mic.toml` now enables focus dimming on both speakers and rings; Rune renders the new fields.

**Live verification on M1:**
- Speaker keys observed on the release daemon: `1 -> 0 -> 1 -> 2 -> 0 -> 1`.
- Release `frame program` check with a focus dim filter on a static source: mean luma **75.15** at slots 0/1, **48.79** at slot 2, restored to **75.15** at slot 0.

### App and final checks
- Rebuilt and installed `Isocast (Bevry).app`: version `0.0.16`, build **1798100416**, signed with `Bevry Self-Signing`, `codesign --verify --deep --strict` passed, no Slint symbols, `isocast_rune::` present, bundled CLI/engine include the new focus schema.
- Isolated relaunch stayed running (`APP_RUNNING`); read-only permissions reported `screen_recording`, `camera`, `microphone`, and `system_audio` all **granted**.
- Final tests: protocol **193**, engine **343** passed / 3 ignored, Rune **135**, mux **7**, speech **15**; fmt, clippy, generated-doc and notices checks passed.
- Commits: `[GOVERNMENT_ID_1]`, `700d3b5`, `0910d09`; working tree clean.

Remaining open items are outside these two features: RTMP/FLV timed-text subtitle fallback, per-source RMS focus for non-diarized multi-camera setups, long-duration (>15 s) native measurements, and Developer ID notarization.

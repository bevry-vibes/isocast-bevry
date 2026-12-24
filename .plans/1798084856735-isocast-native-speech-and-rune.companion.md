* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Plan: [1798084856735-isocast-native-speech-and-rune.md](1798084856735-isocast-native-speech-and-rune.md)

# Companion: native speech, Rune migration, and subtitle/dubbing refinement notes

## Why the current sidecar and Slint stack should be dropped

- The Python sidecar duplicates engine responsibilities behind a separate CLI/HTTP panel: PCM tap via `isocast listen`, JSON toggle recipes, caption data keys, file-based `dub` patching, model/venv lifecycle, and external `whisper-server` processes.
- It adds packaging and platform burden: Python 3.12, `uv`, torch/transformers, SpeechBrain, Trelis harness, ONNX Runtime, network-dependent model downloads, and sidecar-specific logs/work folders.
- The engine already owns the realtime pipeline: pre-mix source audio tap, mixer/filters, data store, scene text rendering, recording/stream outputs, and native model inference patterns (YuNet/tract, MODNet). Speech belongs there.
- The fork restored the Slint app after upstream 0.0.16 moved to Rune. That slowed migration, created two UI stacks, and meant new features (Subtitles/Dubbing) were implemented against legacy UI instead of the app upstream maintains. The correct path is Rune-only parity then deletion.

## Live shared-mic routing (2026-12-24)

- Protocol fields: `Subtitles` and `Dubbing` carry `diarize`, `speaker_count` (0 = automatic), `diarizer_threshold` (0 to 1, default 0.45); `Dubbing` adds optional `speaker` (1-based slot). `SubtitlesSource` adds optional `speaker` (1-based slot). Per-speaker data keys use `caption.<source>.s<N>.<language>`; the mixed key remains for any-speaker textboxes.
- Engine: the speech worker shares one ECAPA embedder per runtime, runs one `OnlineDiarizer` per source worker with the configured speaker limit, assigns/confirms speaker slots only for final utterances with non-empty transcripts, publishes speaker-specific plus mixed subtitle cues, and routes each `dubbing` filter only to matching speaker slots. Status reports ECAPA readiness/models. Rune renders the schema fields and a subtitle-source Speaker choice (Any/Speaker N).
- Verified live on an isolated daemon with `examples/speaker-stage/shared-mic.toml` and cached models: `caption.shared-mic.s2.id`, `caption.shared-mic.s1.id`, `caption.shared-mic.s1.en` and mixed keys published recognized text during playback with no speech warnings.
- Automatic active-speaker dimming from the retired sidecar toggle remains open; explicit `dim` color-correction filters remain available.

## Corrected subtitle/dubbing object model

```text
Audio source
  ├─ Subtitles audio filter (pipeline)
  │    ASR → optional translation → timed cues + live caption keys
  │    flags: embed_container, embed_file
  └─ Dubbing audio filter (pipeline)
       shared ASR/MT when available → TTS → native dub audio bus/track
       options: separate track, replace original dialogue

Subtitles source (Add Source → Subtitles)
  └─ styled live textbox referencing (audio source + subtitles filter, language)
       TextSource-style styling + normal item Edit Transform

Recording / stream outputs
  ├─ main program audio track
  ├─ native dub audio track(s) (language/voice metadata)
  ├─ container timed-text subtitle track when enabled/supported
  ├─ stream subtitle cues/metadata where supported
  └─ sidecar subtitle file alongside recording when enabled
```

## Native speech component mapping (recommended)

| Current sidecar piece | Native home | Implementation notes |
|---|---|---|
| `isocast-sidecar` CLI / stage HTTP panel | Removed | Controls become audio filter fields, source properties, mixer/mixer-track controls, status/warnings |
| `isocast listen` child + PCM socket | Engine tap | Direct bounded channel from source pre-mix routes into speech workers; no subprocess |
| RMS VAD + utterance queue + partials | Engine speech module | Port sequencing/priority behavior; later consider Silero/SAVA ONNX |
| Whisper via `whisper-server` | `isocast-speech` | Embedded `whisper.cpp` or ONNX Whisper via `ort`; one warm model shared across sources |
| OPUS-MT via torch/transformers | `isocast-speech` | ONNX export + Rust tokenizer, or alternative native MT; `none` bypasses loading |
| Apple Foundation Models Swift service | Optional platform adapter | Native macOS FFI/framework integration only; never a required default/open-weight substitute |
| ArboTTS Python helper + ONNX | `isocast-speech` | Port MIT frontend/G2P subset; Apache-2.0 Nina/Omar ONNX; resample to 48 kHz; PCM direct to dub track |
| say/Siri Swift helpers | Optional platform adapter or dropped | Keep only as optional native macOS voices if feature remains desired |
| SpeechBrain ECAPA diarization | `isocast-speech` | Export embeddings to ONNX; Rust online cosine clustering/slot assignment |
| Trelis ASR/TTS/Tiron Python helpers | Out of product path | Keep research artifacts only; port later only with native runtime |
| Python MODNet helper in `matte.rs` | Engine native inference | `ort`/ONNX Runtime in-process with existing tract fallback if useful |

### Runtime/licence considerations

- Candidate native libraries: ONNX Runtime via Rust `ort` (MIT), `whisper.cpp` (MIT), Rust audio resampling (`rubato`), Rust tokenizers; verify each crate licence and app-bundle redistribution terms.
- Avoid GPL contamination from phonemizer/espeak-ng in the default app binary; port or use permissively licensed G2P/lexicon code, or isolate optional components.
- Model licences/attribution required for Whisper, OPUS-MT, ArboTTS, ECAPA, MODNet; keep license metadata in the native model registry and `THIRD_PARTY_NOTICES`.
- Model cache locations stay outside repository/app bundle; model download/verification must work on macOS/Linux and avoid `uv`/Python/HF CLI.

## Rune migration inventory (fork-only features to port)

- Add Source → **Subtitles** correct semantics: creates subtitle source textbox, not filter attachment; Properties selects pipeline/filter + language; styling/Edit Transform placement.
- Audio filters: `subtitles` fields including embedding checkboxes; `dubbing` filter fields; target None disables Translator backend in Rune form.
- Audio Mixer / Advanced Audio Properties: `follow_scene`, generated dub track controls/status.
- Fork filters already schema-backed (`face_crop`, `matte`, `spectrum`, `subtitles`, `dubbing`) need clear labels/conditionals and tests in Rune.
- Speaker Stage demo toggles/panel configs: replace with native filter/mixer/scene controls or plain setup presets; no HTTP panel/JSON toggle mechanism.
- Release/build paths: Rune app target, fork bundle IDs, `Isocast (Bevry)` support folder, stable signing identity, notices/release docs; delete Slint crate/vendor/profile/scripts entries.

## Existing wrong implementation to unwind

`631fcc6` added a Slint Add Source → Subtitles flow that attaches a `subtitles` filter to an audio source, adds a scene item, and opens Filters. That contradicts the corrected model and is superseded by this plan. Contents worth preserving while migrating:
- `SubtitlesTargetLanguage::None` support and skipping id-key/translation work.
- Translator backend disabled state when target is None.
- Sidecar port/fallback code is obsolete once the sidecar is removed.
- Legacy feature tests/screenshots are baseline references, not a reason to keep Slint.

## Open checkpoints before implementation

1. Where is the framework/Fedora push? `origin/main` = `631fcc6`, no matching branch on `origin`; `upstream/main` = `7ba99bb` (unmerged).
2. Confirm desired MOV/MP4 subtitle track codec/metadata and sidecar file naming, plus fallback for RTMP/FLV subtitle delivery.
3. Confirm dub track grouping for multi-speaker setups (per filter/language vs combined bus) and behavior of track 0 replacement.
4. Confirm whether `Edit Transform` or source Properties hosts text styling fields; plan assumes text-box styling in the subtitle source's styling/transform UI and pipeline/language selection in Properties, matching user wording.

## Verification log (2026-12-24)

- Fedora push resolution: `ea99f57` is already an ancestor of `main`; no missing Fedora work. Merged upstream `7ba99bb` into `main` as merge commit `b7003fe` with no conflicts.
- Native speech tests: `cargo test -p isocast-speech --lib --offline` 15 passed (includes WAV round trip and macOS `say` adapter); integration tests pass for Whisper transcription when `ISOCAST_WHISPER_MODEL` is set, ArboTTS synthesis with ONNX Runtime, OPUS-MT translation, and ECAPA embedding (`tests/ecapa.rs`: 192-dim normalized embeddings, self-similarity 1.000000, cross-speaker 0.348296).
- Native CLI/daemon: isolated daemon (`ISOCAST_SOCKET` temp socket) answered `speech_translate` (`Hello everyone` -> `Halo semuanya`), `speech_speak` (1.985 s, 95,295 samples, 73 ms), `speech_transcribe` (`id` output) and reverse `speech_translate` (`Halo semua` -> `Hello, everyone.`). `isocast speech diarize samples/shared-mic-conversation.wav --language id` found 2 speakers / 5 utterances in 43.4 s cold (includes 190 MB Whisper model load).
- Subtitles outputs: `cargo test -p isocast-engine --lib --offline subtitles::` 6 passed covering SRT formatting, pause mapping, multi-language `.en.srt`/`.id.srt` naming, target-none source-only sidecar, and tx3g container embedding with a synthetic MP4. `isocast-mux::timed_text` tests 3 passed. Real `samples/genesis-reading-720p.m4v` copy rewritten with two tracks; `avmediainfo` reported 4 tracks (AAC, H.264, two `3GPP Text 'tx3g'` text tracks with language codes `eng` and `ind`, 4.5 s and 2.0 s durations, 0 errors).
- Rune/UI and setup: `cargo test -p isocast-rune --offline` 132 passed, plus `speaker_stage_sample_setups_validate` passed after adding it; `isocast setup check examples/speaker-stage/*.toml` validated all five sample setups.
- Protocol/mux: `cargo test -p isocast-protocol --offline` 190 passed; `cargo test -p isocast-mux --lib --offline` 7 passed; `cargo check --workspace --offline` passed after upstream merge; `cargo fmt --all -- --check` passed; generated-doc `--check` and `scripts/third-party-notices.sh --check` passed.
- Added after the pass: `cargo test -p isocast-engine --lib --offline` 335 passed, 3 ignored; `cargo clippy -p isocast-mux -p isocast-speech --all-targets --offline -- -D warnings` passed after fixing clippy findings; `include_str!` sample setup validation passes in Rune.
- Live shared-mic routing (2026-12-24): implemented in `engine/speech.rs` (`DiarizationConfig`, shared `EcapaEmbedder`, `OnlineDiarizer::with_limit`, per-worker slot assignment, per-speaker cue keys and dub routing). Isolated daemon run with `examples/speaker-stage/shared-mic.toml` and cached models published live keys ``caption.shared-mic.s2.id``, ``caption.shared-mic.s1.id``, ``caption.shared-mic.s1.en`` and mixed keys with recognized text; no speech warnings. Protocol/Rune validation and picker tests cover `diarize`, `speaker_count`, `diarizer_threshold` and `speaker`. <SCRATCH_VOLUME> cleanup: deleted stale Cargo incremental artifacts and isocast debug build-script caches, taking free space from 66 MiB to 31 GiB.
- Not run/blocked: live native pipeline latency/RSS/CPU/drop measurements on M1 (in progress), full clippy for engine/cli/daemon/rune, automatic active-speaker dimming, and RTMP/FLV timed-text stream output.

## Final verification (2026-12-24)

- Rune app rebuild/install: first `scripts/bevry-app.sh` attempt exposed Homebrew `libwhisper`/`libggml` linkage in the system-only dependency check. `whisper_shim.c` now resolves whisper.cpp/ggml via `dlopen` (`ISOCAST_WHISPER_LIB`, `ISOCAST_WHISPER_LIB_DIR`, app-relative paths, then standard Homebrew/system paths), and `build.rs` no longer links Homebrew dylibs; both the release app and the speech integration tests pass. Final `scripts/bevry-app.sh` built output `0.0.16-bevry-20261224-150455`, installed `~/Applications/Isocast (Bevry).app` (build 1798095895), signed with `Bevry Self-Signing`; `codesign --verify --deep --strict` passed; no Slint symbols; `isocast_rune::` present; bundled `isocast 0.0.16`; no sidecar/Python/uv files; isolated-support relaunch stayed running; read-only `permissions --json` reported all four TCC permissions granted.
- M1 native measurements: `crates/isocast-speech/examples/m1_bench.rs` (release, cached models): Whisper multilingual GPU 6 threads load 558 ms, first 696 ms, warm 510 ms/2 s clip; OPUS-MT load 514 ms, warm 251 ms/sentence; ArboTTS Nina load 398 ms, warm 60–68 ms/2.4 s clip; ECAPA load 284 ms, warm 63–66 ms/utterance; resample 0.4 ms; all-model peak RSS 1,113,194,496 B (~1.04 GiB). Live release isolated daemon with `shared-mic.toml`: first caption key at 4.2 s from engine start; observed `caption.shared-mic.s1.*`, `s2.*`, and mixed keys; 15 s program recording 450 frames, 0 dropped, 0 audio dropouts, audio tracks program + `dub:shared-mic:dub-a` + `dub:shared-mic:dub-b`, daemon CPU avg 39.1% / peak 111.0% one core (18 one-second samples), RSS max 1146 MiB including recording. Full-scene MODNet 9 s release recording: 270 frames, 0 drops, 0 audio dropouts, daemon CPU avg 84.7% / peak 120.4% one core (13 samples), RSS max 272 MiB.
- Final tests: format check passed; protocol 192 passed; mux 7 passed; speech 15 lib passed plus whisper/arbo/translate/ecapa integration tests passed; engine speech tests 6 passed and full engine 336 passed / 3 ignored; Rune speech tests 7 passed and full Rune 134 passed; clippy passed for protocol/mux/speech (all targets) and engine/cli/daemon/rune (libs/bins); generated-doc and notices checks passed.
- Remaining open items at that pass (stream dub tracks and active-speaker focus were completed in the follow-up section below): stream dub tracks/RTMP/FLV subtitle behavior, automatic active-speaker dimming, long-duration (>15 s) native performance, and Developer ID notarization.

## Stream dub tracks and active-speaker focus (2026-12-24)

- Engine: program taps now attach separate dub PCM from the mixer; the shared AAC encoder maintains one encoder per selected dub track and pairs frames with live/VOD frames. Streams snapshot enabled `dubbing` filters with `separate_track = true` (stable order), encode with Enhanced RTMP ExAudioTagHeader/OneTrack AAC, and advertise `audioTrackIdInfoMap` entries with ISO 639-2 `language` (`eng`/`ind`), stable `name` (`dub:<source>:<filter>`) and `voice`. Live program is implicit track 0; Twitch reserves track 1 for its VOD archive and assigns dub tracks IDs 2, 3, ... (other destinations start at 1). Reconnects repeat metadata/headers/track layout; explicit refusal logs a diagnostic warning and sends only the program track; missing/failed dub encoders are skipped without substituting live AAC.
- Active-speaker focus: `ColorCorrection` gained optional `focus_speaker` (1-based) and `focus_source` (defaults to the setup's only diarizing source). `CueStore` publishes `speaker.<source>.active` and `speaker.active` data keys from final diarized utterances for their cue-hold window and clears them to 0 on silence; `filter::focus_applies` skips focus color correction unless a different slot is active, and focus filters are treated as moving so still frames re-render when the slot changes. `shared-mic.toml` enables focus dimming on speaker and ring sources; Rune renders Focus speaker/Focus source. Manual multi-camera `dim` filters remain explicit.
- Verification: protocol 193 passed; engine 343 passed / 3 ignored (including `focus_color_correction_applies_only_while_another_speaker_is_active`, `active_speaker_slots_write_scoped_and_global_keys_and_expire`, `live_taps_receive_separate_dub_pcm_but_recording_routes_do_not` and 37 stream tests); Rune 135 passed (including `active_speaker_focus_fields_are_shown_in_rune` and sample validation); clippy passed for protocol/engine/rune/cli/daemon libs/bins. Live M1 mock Enhanced RTMP checks with the rebuilt release binaries: custom 15 s stream with `shared-mic.toml` sent tracks 0/1/2 (693 frames each, track 1/2 non-silent and distinct, 0 audio dropouts, target 384 kb/s, metadata keys 1/2 with language `eng`, names/voices); Twitch 15 s stream with `leave_out_of_vod` sent tracks 0, VOD 1, dub 2 and 3 (692 frames each, 0 audio dropouts, target 512 kb/s, metadata keys 1/2/3); Twitch 15 s stream without exclusions sent tracks 0/2/3 (692 frames each, 0 audio dropouts, target 384 kb/s, metadata keys 2/3, proving track 1 stays reserved on Twitch). Active-speaker focus live checks with the release daemon: `shared-mic.toml` published `speaker.shared-mic.active`/`speaker.active` transitions 1 -> 0 -> 1 -> 2 -> 0 -> 1; a temporary focus dim filter on a static image rendered through `frame program` had mean luma 75.15 at slots 0 and 1, 48.79 at slot 2, and 75.15 after returning to 0. Installed Rune app rebuild: `scripts/bevry-app.sh` output `0.0.16-bevry-20261224-162016` installed `~/Applications/Isocast (Bevry).app` (version 0.0.16, build 1798100416), signed with `Bevry Self-Signing`; `codesign --verify --deep --strict` passed, no Slint symbols and `isocast_rune::` present, bundled CLI 0.0.16 and engine contain `focus_speaker` schema, isolated-support relaunch stayed running (APP_RUNNING), and read-only `permissions --json` from the bundle reported screen_recording/camera/microphone/system_audio all granted with no TCC changes requested. Full ad-hoc DMG built and verified; Developer ID notarization not run.
- Remaining open items: Enhanced RTMP/FLV timed-text subtitle behavior (live caption keys/rendered text fallback), per-source RMS active focus for non-diarized multi-camera setups, long-duration (>15 s) native runs, and Developer ID notarization.

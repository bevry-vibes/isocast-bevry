* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Plan: [1798084856735-isocast-native-speech-and-rune.md](1798084856735-isocast-native-speech-and-rune.md)

# Companion: native speech, Rune migration, and subtitle/dubbing refinement notes

## Why the current sidecar and Slint stack should be dropped

- The Python sidecar duplicates engine responsibilities behind a separate CLI/HTTP panel: PCM tap via `isocast listen`, JSON toggle recipes, caption data keys, file-based `dub` patching, model/venv lifecycle, and external `whisper-server` processes.
- It adds packaging and platform burden: Python 3.12, `uv`, torch/transformers, SpeechBrain, Trelis harness, ONNX Runtime, network-dependent model downloads, and sidecar-specific logs/work folders.
- The engine already owns the realtime pipeline: pre-mix source audio tap, mixer/filters, data store, scene text rendering, recording/stream outputs, and native model inference patterns (YuNet/tract, MODNet). Speech belongs there.
- The fork restored the Slint app after upstream 0.0.16 moved to Rune. That slowed migration, created two UI stacks, and meant new features (Subtitles/Dubbing) were implemented against legacy UI instead of the app upstream maintains. The correct path is Rune-only parity then deletion.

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
- Not run/blocked: full release app bundle build/install/relaunch and TCC check (would require rebuilding the installed fork app; no TCC grants were requested), live native pipeline latency/RSS/CPU/drop measurements on M1, full clippy for engine/cli/daemon/rune, live shared-mic speaker routing into caption/dub buses, RTMP/FLV timed-text stream output, and full app release build. Inspection of `~/Applications/Isocast (Bevry).app` (build 1798083463) confirmed it is still the older Slint binary (contains `i_slint_core` symbols), though it has no Python/sidecar files in its bundle; Free disk on `<SCRATCH_VOLUME>` is ~1.8 GiB, so a release Rune rebuild was not attempted.


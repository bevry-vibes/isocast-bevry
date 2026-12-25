* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Companion: [1798211543046-isocast-speech-latency-and-stream-delay.companion.md](1798211543046-isocast-speech-latency-and-stream-delay.companion.md)

# Isocast speech latency and stream delay (2026-12-25)

## Objective

Make in-video subtitles (and dubbing) useful in real time, targeting less than 3 seconds end-to-end delay, and establish the truth about timing alignment if that target cannot be met:

1. **Measure and explain current latency:** break down the observed ~6–9 s subtitle delay and ~6–15 s dubbing delay across audio capture/queueing, VAD utterance/partial cadence, Whisper ASR, OPUS-MT translation, ArboTTS synthesis, scheduling and rendering. Use the existing live verification setup and logs/metrics.
2. **Speed up realtime captions/dubbing to <3 s where feasible:** identify and implement low-latency improvements (for example earlier partial cue cadence, faster/streaming ASR models or decoder settings, pipelined/parallel partial processing, avoiding redundant translation/re-encoding work, warm model reuse, scheduling/dubbing start delay, and any configuration/model choices that preserve open-weight/offline requirements). Keep streaming and realtime paths practical.
3. **Evaluate and document live-stream alignment fallback:** answer whether livestreams can be delayed (e.g. 20 s) so embedded live subtitles and synthesized dub align when source subtitle/dub delays are ~8 s and ~15 s. If viable, plan/implement a configurable stream delay (video/audio offset and cue/dub timestamp alignment), with tests and docs; if not, document the constraint and alternatives.
4. **Determine recording alignment:** answer and verify whether subtitle cues and dubbed audio are already correctly time-aligned in recordings, including embedded subtitles (tx3g/SRT) and dub tracks/program mix; fix any offset bug found.
5. Follow project rules: Rune-only UI, open-source/open-weight models only, M1 measurements marked honestly, build/install/verify signed app, update plan/companion and reference docs, and commit logically.

## Decisions

- Measurement first: profile the isolated installed-app engine with the Genesis reading sample, `speech.dock.*` snapshots and engine logs before choosing optimizations.
- Keep the default open-weight models and existing schema/Rune UI; make the live path fast rather than adding a new user-facing latency control.
- **Live VAD:** add `VadConfig::live()` (300 ms silence, 2 s maximum chunk, 550 ms partial cadence from 450 ms) and use it in the speech worker; offline transcription keeps the longer defaults.
- **Live ASR:** add `WhisperAsr::transcribe_live` that sizes whisper.cpp's encoder `audio_ctx` to the clip (256-token minimum, 64-token steps, capped at 1500) and disables timestamp decoding, single-segments, and uses greedy best-of-1. Offline `transcribe` keeps the full context and timestamps.
- **Warm start:** warm Whisper, OPUS-MT directions and ArboTTS voices when a speech worker starts, so cold model loads are not paid after ASR finishes; the 10 s first-launch ggml Metal shader compile happens once per binary and is cached thereafter.
- **Partials:** fix `CueStore` so a final's extended live display window only marks partials from the same utterance (same start) stale, and a late final never removes a newer utterance's partial. This restores interim captions, which were all being discarded.
- **Dub scheduling:** schedule synthesized clips on the current playback timeline (`now + 40 ms`), not the utterance capture end, and report the actual queued start returned by `DubBus::schedule` in dock/recording stats. Previously late inference scheduled dub in the past, clipping/losing the start of the clip in live, streams and recordings, and queued clips under-reported their real delay. Long ArboTTS clips re-synthesize at up to 1.5x speech speed when they would run more than 150 ms past their source utterance, keeping back-to-back dub playback under the 3 s target.
- **Timed-text alignment:** add optional `SubtitleCue.speech_end_ms` and use it for SRT/tx3g cue ends, so embedded text matches speech rather than the longer live display hold. Keep the live display window in `end_ms`.
- **Recording path:** fix the `on_take` callback wrapper to pass the manifest path's parent directory to `subtitles::write_outputs` while still passing the manifest path to user callbacks; previously the manifest file path was treated as a folder, so recordings wrote no SRT/tx3g outputs.
- **Stream-delay fallback:** a delay of the finished RTMP output cannot align rendered captions or mixed dub because it shifts speech, captions and dubbed audio together; true alignment needs source A/V delayed before composition/mix or separate timed tracks. Since the live path now meets <3 s, no stream-delay setting or schema/UI change is added; document the constraint.

## Workstreams

- [x] A. Measure current subtitle/dub latency breakdown on the target M1 with installed build and isolate bottleneck stages.
- [x] B. Implement and test realtime latency improvements toward <3 s subtitles/dubbing where feasible.
- [x] C. Evaluate/design/implement livestream delay alignment fallback (or document why it cannot work reliably).
- [x] D. Verify and fix subtitle/dub alignment in recordings (container/SRT cues, dub audio timing).
- [x] E. Docs/reference, tests/clippy/fmt, build/install/live verification, plan/companion update, commits.

## References

- Prompt message: `msg_2adc27377001ZbiiYReEGEtLRX`.
- Baseline and follow-up evidence: `<SCRATCH_VOLUME>/Cache/isocast-bevry/measure-latency/`, `measure-record/`, `measure-latency-release-3.log`, `measure-record-release-1.log`; prior setup `<SCRATCH_VOLUME>/Cache/isocast-bevry/verify-followups/` and `.plans/1798205309940-isocast-dock-subtitles-dub-and-preview-followups.md`.
- Relevant code: `crates/isocast-engine/src/speech.rs`, `crates/isocast-engine/src/subtitles.rs`, `crates/isocast-engine/src/record/engine.rs`, `crates/isocast-protocol/src/speech.rs`, `crates/isocast-speech/src/asr.rs`, `crates/isocast-speech/src/whisper_shim.c`, `crates/isocast-speech/src/vad.rs`, `crates/isocast-engine/src/dub.rs`, `crates/isocast-engine/src/stream/`, `docs/options-and-hardware.md`, `docs/streaming.md`, `docs/recording.md`, `README.md`.
- Owner recording/stream expectations: subtitles <3 s realtime; example fallback delays 8 s subtitles and 15 s dub, livestream delayed ~20 s; confirm recording alignment.

## Evidence / state

- **Baseline (before changes):** live subtitle average 5.2–5.5 s and dub average 4.1 s (first utterance 7.5–8.5 s), with no partial captions published. Main causes: 6 s VAD max chunks, 900 ms/900 ms partial cadence, cold models, full Whisper context with timestamps, partial cues suppressed by previous finals' display holds, and dub scheduled at capture time. Recording test produced no SRT/tx3g because `subtitles: output failed: Not a directory`.
- **Optimized live measurement (2026-12-26, installed build `0.0.16-bevry-20261226-001217` / build `1798215137`, M1, warm cache, Genesis reading sample en->id, ArboTTS Nina):**
  - Original partials: n=21, average 1157 ms, range 723–1789 ms; translated partials: n=21, average 1207 ms, range 753–1861 ms.
  - Original finals: n=15, average 1883 ms, range 1018–2204 ms; translated finals: n=15, average 1951 ms, range 1050–2328 ms.
  - Dub (actual queued starts): n=15, average 2189 ms, range 1594–2742 ms; average synthesis 73 ms. Every measured subtitle and dub delay in both the warm and the preceding cold-cache installed run stayed under 3 s (cold run: subtitle max 2380 ms, dub max 2982 ms).
  - A freshly compiled ggml binary can pay ~10 s of one-time Metal shader compilation in the warm thread; later launches are warm.
- **Stream fallback analysis:** `embed_stream_container` is still unimplemented for RTMP, rendered subtitles are part of program frames, and dub is mixed into program audio through the speech source. Delaying final output preserves relative lag, so a 20 s stream delay alone would not align them; delayed source composition/mix or separate timed tracks would be required. Because live latency met the target, this fallback was evaluated and documented instead of implemented.
- **Recording verification (2026-12-26, installed build, 22 s):** recording wrote 660 frames with 0 dropped frames and 0 audio dropouts; output MOV has video + audio + two `tx3g` timed-text tracks (`en`, `id`), plus `.en.srt` and `.id.srt` sidecars (13 cues). SRT cue starts/ends follow source speech start and `speech_end_ms` (pauses mapped, clipped to take); cues entirely before the take start are omitted. Dub audio onsets in the recorded program match `speech.dock.dub.playback_ms` relative to take start (first dub expected 0.96 s, first audio burst 1.00 s at 50 ms resolution) and lag source speech by ~2.2 s (average 2168 ms, max 2601 ms over the recorded lines; live playback timing, not retroactively placed at the original speech timestamp).
- **Tests/quality:** `cargo test --offline -p isocast-protocol -p isocast-speech -p isocast-engine -p isocast-rune` passed (protocol 201, engine 370 + 3 ignored, Rune 158, speech 17 + 4 integration; engine re-run after the 1.5x speed cap); `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --offline`, and `scripts/reference-docs.py --check` are clean.
- **Build/install/verify:** `scripts/bevry-app.sh` built `0.0.16-bevry-20261226-001217` and installed `~/Applications/Isocast (Bevry).app`; `codesign --verify --deep --strict` passes (Bevry Self-Signing), and `isocast permissions --json` reports screen_recording, camera, microphone and system_audio granted. Installed isolated runs verified `measure-latency-installed-1/2`, `measure-record-installed`, `analyze-record-installed`, and `verify_installed_followups.py` (`VERIFY SPEECH INSTALLED OK`; owner setup loads with no error).
- **Commits:** `833cd4a` (speech latency/dub/timed-text), `0fd4f28` (recording subtitle output folder), plus this docs/plan verification commit.

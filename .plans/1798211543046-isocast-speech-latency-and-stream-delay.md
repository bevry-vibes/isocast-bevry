* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-opencodego-deepseekv41flash@local>
* Assisted-by: OpenCode · DeepSeek V4.1 Flash <opencode-qwencloud-deepseekv41flash@local>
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
- Baseline and follow-up evidence: `$ISOCAST_CACHE_DIR/measure-latency/`, `measure-record/`, `measure-latency-release-3.log`, `measure-record-release-1.log`; prior setup `$ISOCAST_CACHE_DIR/verify-followups/` and `.plans/1798205309940-isocast-dock-subtitles-dub-and-preview-followups.md`.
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


## Revision 2026-12-31: audience alignment, burned subtitles, and VOD classes

Status: revised plan, not yet implemented. This revision keeps the prior plan's measurements and its <3 s local-pipeline latency target for preview/monitor use, but withdraws the conclusion that meeting <3 s is sufficient for audience-facing subtitle or dubbing alignment. It also answers the owner's 2026-12-31 questions about dropping burned-in subtitles and about streaming versus VOD alignment.

### What the prior plans established, and what they left unresolved

Prior plans `1798084856735` (native speech), `1798157875182` (continuous subtitle coverage), `1798205309940` (dock and dubbing follow-ups), `1798188414562` (dock and mixer), and `1798211543046` (speech latency and stream delay) established the current architecture and measured warm M1 latencies: partial captions average ~1.2 s, final captions average ~1.9 s (max 2.33 s), dub average ~2.19 s (max 2.74 s), recordings write aligned SRT and tx3g tracks using `speech_end_ms`, and delaying the finished RTMP output alone cannot align anything because it shifts speech, burned captions, and mixed dub together. The earlier plan therefore documented the constraint and added no delay setting. That left five gaps:

1. **One cue has two incompatible presentations.** The same `SubtitleCue` has a speech-aligned window (`start_ms`/`speech_end_ms`, used by SRT/tx3g) and a late live display window (`end_ms = now + hold`, used by the burned subtitle source and dock). `CueStore.refresh` uses `platform.now() - cue_epoch` while program video/audio use capture/timeline PTS with `MIX_DELAY`, audio-follow clock adjustments, and take pause mapping. There is no single canonical timeline contract asserting that the rendered frame, mixed audio block, cue, and sidecar refer to the same speech instant.
2. **Burned subtitles are inherently late unless the source is delayed.** Rendered subtitle sources become visible when the cue is published (after VAD + ASR + optional translation), not retroactively at `start_ms`. On a normal live stream or a recording of the live program, the viewer reads the caption ~1-2 s after the words were spoken. The sidecar/tx3g copy is aligned to speech, so the burned video and the timed-text track disagree.
3. **Dubbing is queued at publication time, not at the speech instant.** `DubBus::schedule` starts at `now_ms() + 40` and clamps to the previous clip's end (`start.max(queue.end)`); the ≤1.5x speed-up shortens long clips but does not place a dub at the original speech time. The recording contains that late dub in program audio. Without the original track muted or ducked, the audience hears original speech and then the dub over/after it; the plan never defined the intended audience mix.
4. **The live stream and platform VOD inherit the live timeline.** RTMP/FLV has no standard timed-text track; `embed_stream_container` remains unimplemented and is not a reliable output. A platform-generated VOD of the stream is a copy of what was encoded, so late burned captions/dub remain late there. Only a separately produced upload from a local recording can be repaired offline.
5. **There are no audience alignment diagnostics.** `speech.dock.*` exposes per-cue delay and dub synthesis/playback delays, but not capture→VAD→ASR→MT→TTS→publish→render→encode stage timestamps, nor drift measurements between speech start, rendered caption frame, dub onset, and output PTS. Pauses, split takes, cover cuts, scene switches, extra canvases, language autodetect passes, and model load times are not covered by a single alignment test.

### Revised decisions and resolution plan

1. **Drop burned-in live subtitles as a realtime goal.** Keep subtitle text rendering for the Rune preview/dock and for explicitly prepared offline/VOD renders, but stop claiming or relying on `SourceKind::Subtitles` burned into a live program as a realtime audience caption. For recordings, prefer aligned `.srt` sidecars and MOV/MP4 tx3g tracks; a burned-in subtitle is only produced later by the offline VOD renderer (optional, off by default for live/record). Remove or hide `embed_stream_container` in the UI until a real timed-text transport exists.
2. **Define one canonical timing contract.** Every cue and dub segment carries: source capture PTS, speech start/end on the engine epoch, ASR/MT/TTS stage timestamps, publication time, intended presentation PTS per output, and take/canvas mapping. `CueStore`, the compositor, `DubBus`, recording manifest, and stream taps must all refer to that contract; display holds remain UI-only and never enter SRT/tx3g or VOD timing.
3. **Make recordings/direct VOD uploads fully alignable offline.** Record or retain clean program video/audio plus the cue list and synthesized dub clips with their source speech timestamps (not only the live-late mix). Add an offline VOD render/export (post-record): place subtitles at `speech_start_ms..speech_end_ms` (burned or timed-text tracks), synthesize or place dub clips at the original speech slots (or export them as an alternate audio track), respect pauses/splits/cuts, and verify audio/video/subtitle sync. This works for any VOD upload regardless of live latency because rendering happens after the speech is known.
4. **For live streams, support alignment only through pre-composition delay, or drop live captions/dub.** Add an explicit, configurable pre-mix/pre-composition delay budget D (for example 4-20 s; measured worst-case speech/dub latency plus margin). Delay source video/audio (or the program timeline) before composition and dubbing scheduling so captions and dub start at `speech_time + D`, then encode the already-aligned program. Do not implement this by delaying the finished RTMP output after mixing. If D is 0 or disabled, stream clean program video/audio without burned captions or mixed dub; expose captions only in preview/recordings/VOD. Separate platform timed-text/alternate-audio tracks remain future work and require an actual supported platform transport, not RTMP assumptions.
5. **Classify VOD alignment explicitly.**
   - **Direct upload from a local recording:** fully alignable by the offline render/export in step 3.
   - **VOD generated by the streaming platform:** inherits the live stream. It is aligned only if the live stream used pre-composition delay D and aligned captions/dub; it cannot be repaired retroactively by Isocast. Platform-side caption/audio replacement APIs are out of scope until a concrete destination supports them.
   - **VOD prepared separately from local recordings after a stream:** fully alignable through step 3, even if the live stream was clean.
6. **Keep translation, language detection, and model choice inside the latency budget.** Autodetect must not create an unbudgeted second ASR pass; each ASR/TTS engine declares supported languages (English-only engines such as Peel/Kirinki/Echo-Air versus English+Indonesian TinyASR/ArboTTS) and the pipeline either routes by detected language or falls back with a visible warning. Slow native helpers such as ZONOS3-Mini must be prewarmed or marked offline-only; they cannot silently miss a live alignment budget.
7. **Add alignment debugging and acceptance tests.** Publish per-pipeline/per-cue alignment records (speech timestamp, rendered caption timestamp, dub onset, drift ms, output kind, model stage timings) in `speech.dock.*`, doctor/MCP diagnostics, and an optional trace file. Add automated tests for: delayed/queued ASR results, translation delay, long TTS queue overrun, pause/split/cut mapping, scene switches/cover, extra canvases, language autodetect, and offline VOD render alignment. Report drift explicitly for preview, recording, VOD, live stream, and platform-VOD cases instead of a single latency number.

### Workstreams

- [ ] A. Write the canonical timeline/alignment types and invariants; separate UI display hold from speech/VOD time; audit clock, PTS, pause, split, cover, and canvas mapping.
- [ ] B. Make burned-in subtitle sources preview/offline-only by default; hide/remove `embed_stream_container` until supported; update Rune labels and screenshots.
- [ ] C. Record clean program + cues + dub clips with source timestamps; add offline VOD render/export with subtitle tracks/burn-in option and aligned dub mix or alternate track.
- [ ] D. Implement optional pre-composition stream delay D (if owner accepts live latency), with a latency-budget warning, direct-source A/V and cue/dub scheduling, and tests; otherwise enforce clean live stream with captions/dub excluded from the stream.
- [ ] E. Document and test the VOD matrix (local upload, platform stream VOD, post-stream local VOD); do not claim retroactive repair of platform VODs.
- [ ] F. Add alignment telemetry, doctor/MCP output, trace capture, automated drift tests, and updated measurements on the M1 target.

### Acceptance criteria

- Preview/dock latency may remain <3 s, but no output promises audience alignment unless its drift is measured and within budget.
- A 15-30 s recording with English and Indonesian speech and dubbing produces: aligned SRT/tx3g tracks, an optional offline VOD with captions/dub placed at the original speech times (drift within one frame/one audio block), and no burned-in live-late duplication by default.
- A live stream with alignment enabled delays source/composition by D, placing burned captions (if enabled) and dub at the delayed speech time; with alignment disabled, the stream carries no burned captions/dub and the docs say so.
- A platform VOD is documented as a copy of the live stream; a separately uploaded VOD from local recording renders aligned independent of live latency.
- Doctor/MCP/dock show per-stage latency and per-output drift for every speech pipeline; tests cover pause, split, cover, canvas, and model-latency cases.

# Options, models, and hardware baseline

This page lists every visual effect, captioning engine, translation engine, dubbing voice, and diarization option implemented in the Isocast Speaker Stage fork, what the user can select, what was actually measured, and what hardware is known to sustain realtime.

**Tested hardware baselines:** the original M1 Mac mini (16 GB) and a Framework 13 Fedora 45 machine (AMD Ryzen 5 7640U, Radeon 760M integrated graphics, 14.9 GiB reported RAM). Every number below is an M1 measurement unless marked `Framework 13 Fedora` or `unmeasured`, or listed in the [Framework 13 Fedora measured results](#framework-13-running-fedora-measured-2026-12-24). Do not read "tested floor" as "minimum possible hardware": on the M1 the tested floor is the M1 Mac mini with 16 GB unified memory, 8 CPU cores, and the M1 GPU; the Fedora floor is the single configuration measured in that section. Lower hardware has not been tested. Most captions/translation/TTS/diarization numbers below were collected on the retired Python sidecar stack; see the native speech stack section for what has been re-measured in-process.

Evidence sources: native measurements in this page, [live-pipeline.md](../samples/expected/live-pipeline.md) (historical sidecar era), [model-trials.md](model-trials.md), [examples/speaker-stage/README.md](../examples/speaker-stage/README.md), and [DESIGN.md](../DESIGN.md).

## Native speech stack (2026-12-24)

The Python sidecar, `uv` environment, HTTP stage panel, JSON toggle configs and `isocast-sidecar` CLI were removed. Speech, translation, dubbing voices, speaker embeddings and MODNet matte run in-process in `isocast-speech` / `isocast-engine` through open-weight models. The sidecar-era measurements below are kept as historical baselines; live latency, RSS, CPU and frame-drop measurements of the native runtime on M1 are still unmeasured unless stated here.

- **Models and registry:** `isocast speech models` lists cached models with licence, SHA-256, size and cache path. Models live outside the repo/app in `ISOCAST_CACHE_DIR`, `XDG_CACHE_HOME` or `~/Library/Caches/dev.isocast.bevry/models`.
- **Captions:** enabled `subtitles` audio filters run engine-side VAD -> whisper.cpp `small.en` (English) or multilingual `small` (Indonesian/translate) -> optional OPUS-MT -> timed cues and `caption.<source>.<language>` keys. `embed_file = true` writes `.srt` (or `.en.srt`/`.id.srt`) sidecars; `embed_container = true` embeds language-tagged tx3g timed-text tracks in finished MOV/MP4/M4V recordings. Subtitle textboxes are explicit `subtitles` sources.
- **Dubbing:** enabled `dubbing` audio filters share ASR/translation, synthesize ArboTTS Nina/Omar directly into the native dub bus, can write a separate dub audio track, and can replace the original dialogue. Optional macOS `say` works through `DubbingTts::Say` (Damayanti/Samantha defaults); Siri and Apple Foundation Models translation are not implemented and warn/fall back.
- **Diarized shared mic:** `diarize = true`, `speaker_count` and `diarizer_threshold` on `subtitles`/`dubbing` filters run ECAPA online clustering in the live engine worker. Captions publish `caption.<source>.s<N>.<lang>` keys (plus mixed key) selected by a `subtitles` source `speaker = N`; dubbing filters with `speaker = N` synthesize only that speaker into their own dub tracks. Verified live with `examples/speaker-stage/shared-mic.toml`: speaker 1 and speaker 2 caption keys appeared on the two-voice sample. Automatic active-speaker dimming remains open.
- **Offline operations:** `isocast speech transcribe|translate|speak|diarize|models` and the `speech_transcribe`, `speech_translate`, `speech_speak`, `speech_diarize` engine/MCP methods use the same crate.
- **Measured natively on M1 (2026-12-24):** `crates/isocast-speech/examples/m1_bench.rs` with cached models: Whisper multilingual (GPU, 6 threads) load 558 ms, first 696 ms, warm 510 ms per 2 s clip; OPUS-MT load 514 ms, warm 251 ms per sentence; ArboTTS Nina load 398 ms, warm 60–68 ms per 2.4 s clip; ECAPA load 284 ms, warm 63–66 ms per utterance; resample 0.4 ms; peak RSS 1,113,194,496 B (~1.04 GiB) with all models loaded at once. Live release shared-mic run: first caption key at 4.2 s from engine start, both `caption.shared-mic.s1.*`/`s2.*` and mixed keys observed; 15 s program recording 450 frames, 0 dropped frames, 0 audio dropouts, audio tracks program + `dub:shared-mic:dub-a` + `dub:shared-mic:dub-b`, daemon CPU avg ~39% / peak 111% of one core, RSS max ~1.15 GiB including recording. Full-scene MODNet 9 s recording: 270 frames, 0 dropped frames, 0 audio dropouts, daemon CPU avg ~85% / peak 120% of one core, RSS max ~272 MiB. Long-duration runs (>15 s) remain unmeasured; historical sidecar baselines below are kept for comparison.

## How realtime is judged

| Feature | Realtime criterion used in the fork's tests |
| --- | --- |
| Video effects / compositing | 30 fps release recording with 0 dropped frames and 0 audio dropouts in a 9–12 s sample run; frame-aligned MODNet matte keeps its mask paired with the delayed frame. |
| Live captions | Warm ASR + translation keeps captions updating during speech; the default single-speaker run shows 1.2–1.8 s caption latency after an utterance ends, with interim updates every 0.9 s. |
| Live dubbing | Translation is synthesized after ASR/MT and patched into the `dub` source before the previous clip finishes (`clip + 50 ms` pacing), with the TTS engine pre-warmed. |
| Shared-mic diarization | One ECAPA embedding + online cluster assignment per VAD utterance, inside the live caption/dub loop. |
| Batch/offline models | Not realtime; used for offline transcription, translation, dubbing, or diarization. |

## Historical sidecar baselines (M1 Mac mini, 16 GB)

### Live pipeline

| Pipeline | ASR | Translation | TTS | Result on M1 |
| --- | --- | --- | --- | --- |
| Default: Whisper `small.en-q5_1` + OPUS-MT + ArboTTS | Warm server 0.42–1.26 s (later runs 0.6–1.5 s); 414–601 ms/final utterance; partials 426–466 ms | Warm load 4.2–9.1 s (one isolated app run 10.1–14.5 s); 101–455 ms/utterance; partials 99–184 ms | ArboTTS warm load 255–831 ms; 29–405 ms/clip (occasional 405–453 ms) | **Realtime**: 15 s run = 450 frames/file, 0 drops, 0 dropouts; all five full dub clips matched at 0.829–1.000 correlation. Captions about 1.2–1.8 s after speech ends. |
| Whisper + OPUS-MT + macOS `say` Damayanti | same | same | 0.9–1.8 s/clip | Works live on M1, but dubbing arrives about 2.5–3.5 s after the utterance and transcript match was 2/5 vs ArboTTS Nina 4/5. |
| Whisper + Apple Foundation Models + ArboTTS | same | Warm-up 3.1–3.7 s; 0.67–0.87 s/utterance; cleaner output | same | Works live on M1, slower MT than OPUS-MT; requires macOS 26+ with Apple Intelligence and is not open-weight. |
| Whisper + OPUS-MT + Siri voice (English test) | same | same | 5.0 s cold, 1.6 s warm (English `catherine`) | Works live for English on M1; no Indonesian Siri voice installed; macOS-only. |
| Trelis streaming-transcription-1 + OPUS-MT + ArboTTS | Model/helper load 85.1 s live (122.9 s cold/first); 1.21–2.04 s/utterance | 194–377 ms/utterance in that run | not changed | Correct caption pairs in a 7 s live run (210 frames/file, 0 drops) but **not realtime latency**; 20 languages including Indonesian. |
| Voxtral Mini 4B Realtime 4-bit (trial only) | MLX load 14.0 s; 4.36–4.66 tok/s; 20 s English took 62.4 s | not run in this stack | not run | **Not realtime on M1**: 3–4× slower than realtime; no Indonesian (empty decode). |
| Voxtral Mini 3B bf16 (trial only) | MLX load 58.6 s; 2.38 tok/s; 20 s English took 16.9 s | not run | not run | **Not realtime on M1**; 10.55 GB peak; no Indonesian (unrelated Indonesian output). |
| Shared-mic ECAPA + Whisper + OPUS-MT + ArboTTS | 784–965 ms/utterance | 226–364 ms | 80–139 ms | **Realtime utterance loop**: 15 s run, 8 utterances assigned consistently, 450 frames/file, 0 drops; 17 s replace-mode run: 510 frames, 0 drops, dub correlation 0.816–0.980. |
| Trelis Tiron batch diarization | Apache-2.0, 3.09 GB, Whisper-large-v3 + ECAPA; historical sidecar harness, removed | Not in native product; use native `speech diarize` | Historical only: MPS fp16 load 36.0 s, 36.5 s for 15.79 s audio, 2 speakers / 7 segments. | **No** | Not included in the native build. |

### Offline comparisons

| Run | M1 measurement |
| --- | --- |
| Full 73.5 s Genesis clip, Whisper small.en + OPUS-MT | 28.16 s total: ASR 5.14 s, MT 8.04 s (including model load); 13 segments |
| Same 13 segments, Apple Foundation Models | 19.48 s; cleaner verse text; first request 3.5–3.8 s |
| Trelis ASR on 2.5 s clip | 122.9 s helper/model load + 1.31 s transcribe (Whisper same clip: 1.25 s load + 0.49 s) |
| Trelis TTS 1 `speak` | 6.54 s load + 10.29 s synthesis for 2.40 s of 48 kHz audio; MPS fp32 13.2 s, CPU fp32 30.0 s for 2.7–5.4 s clips |
| Trelis streaming-text-to-speech-2 (trial only) | MPS bf16 + regional dialect token: load 20.6–20.9 s; 5.10–6.29 s for 1.76–2.40 s clips (2.5–2.9× realtime), 10.42 s for 3.36 s (3.1×), 53.58 s for 14.88 s (3.6×); peak 956–984 MB. MPS fp32: load 34–37 s, 11.6–14.2 s for 2.64–2.80 s (4.2–5.2×), 1.7–2.1 GB. CPU fp32: load 21.8 s, 30.43 s for 2.32 s (13.1×), 6.1 GB. Whisper transcripts matched; sample [trelis-tts2-sample.wav](../samples/expected/trelis-tts2-sample.wav). |
| Voxtral Realtime 4-bit (MLX) | 8 s English: 26.19 s (4.66 tok/s, peak 5.08 GB); 20 s English: 62.42 s (4.36 tok/s, peak 5.72 GB); load 13.97–14.17 s |
| Voxtral Mini 3B bf16 (MLX) | 58.56 s load; 8 s English 38.03 s first run; 20 s English 16.85 s (2.38 tok/s); peak 10.55 GB |
| Chatterbox-TTS-Indonesian (CPU, offline) | 48.2 s model load; five verses 26.5–43.7 s each for 4.08–7.04 s of audio; 219.9 s for 63.4 s track |
| dodo MicroMatte-v3 (CPU reference + RGB FGF, not integrated) | 1.57–1.73 s/frame in Deno/JS on 320×192 frames; WebGPU runtime unmeasured |

## Video, effects, and compositing

| Effect / option | Model / licence / runtime | Where selectable | Quality / notes | M1 performance | Realtime on M1 16 GB? | Minimum realtime hardware known |
| --- | --- | --- | --- | --- | --- | --- |
| Face follow crop | YuNet (MIT), bundled ONNX 224 KB through Rust `tract`; WGSL crop | Filters → Effect Filters → Face crop: Mode `Sitting (chill)` / `Standing (responsive)` / `Locked (still)`; deadband, face fraction, threshold, detect rate, smoothing, hold | 8 fps default; centers on eye landmarks so sideways/angled faces stay centered; ignores moves below deadband; Sitting corrects small moves over seconds and faster for larger shifts; locked holds first crop | Sample face: 0 missed frames over 9 s; multi setup (two face crops without matte): 12 s release, 360 frames/file, 0 drops, 39–43% of one CPU core, 208–218 MB RSS total engine. Isolated YuNet ms unmeasured. | **Yes** (tested with sample media; not tested on a noisy live camera for frame budget) | Tested floor: M1 Mac mini 16 GB. Requires wgpu GPU. Lower CPU/GPU unmeasured. |
| Audio spectrum ring | Mixer FFT + WGSL radial bars, 64 bands | Filters → Effect Filters → Spectrum `audio_source` (default `"program"`), bars, radii, colors, glow, opacity | No model; overlays bars on the source picture; a transparent colour input shows bars only; 64 log bands | Included in the 12 s multi release run above; isolated cost unmeasured | **Yes** (included in tested scenes) | Tested floor: M1 Mac mini 16 GB with wgpu GPU. Other hardware unmeasured. |
| Shape mask / circle, color correction / dim, other built-in WGSL filters | Bundled Rust/WGSL (no external model) | Filters → Effect Filters | Shape mask circle on a square item with uniform `fit = "cover"` gives a true circle without distortion; color correction supports brightness/saturation/opacity for active-speaker dim | Included in release scene runs; isolated timings unmeasured | **Yes** on M1 tested scenes | Tested floor: M1 Mac mini 16 GB with wgpu GPU. |
| Subtitles audio filter | Native engine speech pipeline (whisper.cpp + OPUS-MT via ONNX Runtime) | Filters -> Audio Filters -> Subtitles on a source: ASR engine, translation backend, source/target language, `embed_container`, `embed_file` | Writes timed cues and `caption.<source>.<lang>` keys; explicit `subtitles` sources draw the textbox; `embed_file` writes SRT sidecars; `embed_container` embeds tx3g tracks in MOV/MP4/M4V | Native 15 s shared-mic recording 450 frames, 0 drops/audio dropouts; first caption 4.2 s from cold engine start; warm ASR 510 ms, warm MT 251 ms. | **Yes** on M1 16 GB under 15 s runs (long runs unmeasured) | Tested M1 16 GB; models cached outside the app bundle. |
| Background removal — MODNet (default) | MODNet photographic (Apache-2.0), bundled 25 MB ONNX, in-process tract (no Python helper) | Filters -> Effect Filters -> Matte -> Backend: `MODNet (realtime)` | Frame-aligned matte pairs each mask with its source frame; post-crop framing keeps aspect ratio; native unit test segments the avatar | Native M1 9 s full-scene release recording: 270 frames, 0 dropped frames, 0 audio dropouts; daemon CPU avg ~85% / peak 120% of one core, RSS max ~272 MiB. Direct per-frame inference latency not separately isolated. | **Yes** at 30 fps on M1 16 GB under 9 s run (longer runs unmeasured) | M1 16 GB with wgpu GPU; lower hardware unmeasured. |
| Background removal — PP-HumanSeg (legacy) | PP-HumanSeg (Apache-2.0), bundled ONNX 5.9 MB through Rust `tract` (no uv/Python needed) | Filters → Effect Filters → Matte → Backend: `PP-HumanSeg (legacy)` | Earlier prototype; poster/hair halo prompted moving to MODNet; kept as legacy fallback | Fedora 45 measured: 9 s full scene 270 frames/file, 0 drops, 0 audio dropouts, engine ~75% of one core / 364 MB RSS. Earlier live prototype showed the person over blue with halo | **Yes** on Fedora 45 (270 frames/file, 0 drops); legacy quality | With tract, needs only CPU/wgpu; Fedora 45 CPU measured.
| Apple Vision matte | Apple Vision person segmentation (proprietary) | Removed; not selectable | Rejected: large poster/wall halo around hair and frames at 8 fps; fork rule excludes it | Vision warm 9.92 ms face / 72.27 ms person, cold process ~4 s; mask IoU 0.965 vs PP-HumanSeg, but visually failed | No (rejected) | Excluded by project policy and quality. |
| dodo MicroMatte-v3 | MobileNetV3 + GRU, 2.6 MB FP16; Deno CPU reference + RGB FGF; not integrated | Not selectable | Halo weaker than MODNet at threshold 0.60; runtime is CPU-only reference | 1.57–1.73 s/frame CPU reference on M1. Fedora 45 WebGPU (Deno 2.9.8, Radeon 760M RADV): 18.0 ms/frame pipelined (55.6 fps), 40.7 ms/frame synchronous wait | **No** in the Rust engine; WebGPU realtime on Fedora iGPU | Would need a native wgpu port or WebGPU host; visual quality against MODNet unmeasured. |
| Haru-4B full-duplex | Apache-2.0, 10.54 GB; MLX; not integrated | Not selectable | Full-duplex spoken dialogue, 9 languages (no Indonesian); not dubbing/ASR task | MLX tiny-config tests only: 39 passed / 3 skipped in 25.99 s; real 4B inference unmeasured | **No** (not run; no Indonesian) | Unmeasured; 10.54 GB weights alone exceeds comfortable 16 GB headroom. |

## Captions: speech-to-text (ASR)

| Engine / model | Licence / runtime | Where selectable | Indonesian? | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- | --- |
| Whisper `small.en-q5_1` / multilingual `small` (default) | whisper.cpp MIT, loaded at runtime with dlopen (ISOCAST_WHISPER_LIB or common system/Homebrew paths); GGML q5_1 models ~181–190 MB cached with SHA-256 | `isocast speech transcribe`, `speech_transcribe` method, `subtitles`/`dubbing` filters | English uses small.en; Indonesian or translate uses multilingual small | Native M1 release: load 558 ms; GPU 6-thread warm 510 ms per 2 s clip (first 696 ms); CPU 4-thread baseline was 2.5 s; first live caption 4.2 s after engine start. | **Yes** with GPU backend; long-run latency unmeasured | M1 16 GB; whisper.cpp and ONNX Runtime shared libraries required at runtime; app binary has no Homebrew dylib dependency. |
| Trelis streaming-transcription-1 | Apache-2.0, 2.04B, 4.4 GB; helper via `uv` (`transformers==5.27.1`), MPS fp16 by default | Sidecar panel → Captions ASR: `Trelis streaming-transcription-1 (slow model load, 20 languages)`; CLI `--asr-engine trelis` / `transcribe --backend trelis` | **Yes** (20 languages including Indonesian) | Cold helper/model load 122.9 s; live load 85.1 s; 1.21–2.04 s/utterance (5 utterances in 7 s run); MT 194–377 ms; 210 frames/file, 0 drops | **No** (too slow latency/load) | Realtime minimum unmeasured; on M1 fails latency. Fedora 45 measured CPU bf16: load 4.6 s, transcribe 2.85 s on a 2.5 s clip, 5.4 GB peak RSS; Linux uses CPU via auto/cpu (or `--device cuda` with NVIDIA); no MPS. |
| Voxtral Mini 4B Realtime 2602 | Apache-2.0, 3.4B LM + 970M audio encoder; MLX 4-bit community conversion 3.15 GB; trial only, not in pickers | Not selectable | **No** (13 languages; Indonesian 10 s clip decoded empty) | Load 13.97–14.17 s; 8 s English 26.19 s (4.66 tok/s, peak 5.08 GB); 20 s English 62.42 s (4.36 tok/s, peak 5.72 GB) | **No** on M1 (~3–4× slower than realtime; needs ~12.5 tok/s at 80 ms/token) | M1 fails. MLX is Apple-Silicon-only. Fedora 45 measured via voxtral.cpp Q4_K_M CPU (8 s clip): 12.15 s total, 1.5× slower than realtime, 4.4 GB peak RSS; Vulkan decoder segfaulted on RADV; still no Indonesian. |
| Voxtral Mini 3B 2507 | Apache-2.0, 3B; MLX bf16 conversion 9.37 GB; trial only, not in pickers | Not selectable | **No** (8 languages; 10 s Indonesian produced unrelated Indonesian sentence) | Load 58.56 s; 8 s English 38.03 s first run; 20 s English 16.85 s (2.38 tok/s); peak 10.55 GB | **No** | Fails realtime and memory headroom on 16 GB M1. Linux/Fedora unmeasured; no Indonesian. |
| Voxtral Small 24B 2507 | Apache-2.0, 24B; ~48 GB bf16; not run | Not selectable | **No** (same 8 languages) | Not downloaded/run (exceeds 16 GB M1 at bf16) | **Not run** | Realtime minimum unmeasured; requires much more RAM/VRAM than 16 GB at bf16. |
| Voxtral Mini 4B Realtime Arabic | Apache-2.0; Arabic only | Not selectable | No (Arabic only) | Not tested | Not tested | Not relevant to English/Indonesian stage. |

## Translation

| Engine / model | Licence / runtime | Where selectable | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- |
| OPUS-MT `Helsinki-NLP/opus-mt-en-id` / `id-en` (default) | Apache-2.0 quantized ONNX encoder/decoder + Rust Unigram tokenizer, ONNX Runtime in-process | `isocast speech translate`, `speech_translate` method, `subtitles`/`dubbing` filters | Both directions supported; `target_language = none` skips translation | Native M1 release: load 514 ms, warm 251 ms per sentence; live shared-mic keys translated during the 15 s run. | **Yes** | M1 16 GB; model files ~102 MB per direction cached externally. |
| Apple Foundation Models translator | Apple proprietary; optional adapter, not implemented in native engine | Protocol option warns and falls back to OPUS-MT | Not open-weight; not a default | Historical sidecar test only (below) | **No** native adapter | Requires macOS 26+ Apple Intelligence; excluded from open-weight defaults. |
| Voxtral audio translation / Q&A | Same Voxtral Apache-2.0 models; MLX runtime only supports transcription path here | Not selectable | Not measured; mlx-audio transcription path used; no Indonesian support | **Unmeasured / not supported** | Unmeasured; no Indonesian. |

## Dubbing: text-to-speech (TTS)

| Engine / voice | Licence / runtime | Where selectable | Indonesian? | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- | --- |
| ArboTTS Nina v3.0.0 / Omar v3.1.0 (default) | Apache-2.0 ONNX weights (~60.5 MiB each, SHA-256 cached); MIT frontend rules ported to Rust; ONNX Runtime in-process | `isocast speech speak`, `speech_speak` method, `dubbing` filter TTS voice `nina`/`omar` | **Yes** (native Indonesian; Nina female, Omar male) | Native M1 release: load 398 ms, warm 60–68 ms for 2.4 s audio (CLI measured 1.87 s in 60 ms); live recording produced separate `dub:shared-mic:dub-a` and `dub-b` tracks with 0 audio dropouts. | **Yes** | M1 16 GB; ONNX Runtime + cached weights; no Python/uv. |
| macOS `say` (optional) | Apple system voice through `/usr/bin/say` adapter | Dubbing filter `tts_engine = say`; defaults Damayanti (Indonesian) / Samantha (English) | **Yes** (Damayanti) | Functional adapter test passes; latency unmeasured natively | Optional adapter; ArboTTS remains default | macOS only; not available on Linux/Windows. |
| Siri voices | Apple system voices, optional adapter not implemented | Protocol option `tts_engine = siri` warns and is unavailable | No Siri Indonesian voice installed | Historical sidecar test only (below) | **No** native adapter | macOS only; not open-weight. |
| Trelis streaming-text-to-speech-1 | Apache-2.0, Qwen3-TTS 12 Hz 0.6B fine-tune (1.83 GB) + 682 MB tokenizer; `qwen-tts` via `uv`; MPS fp32 or CPU | Sidecar panel → Dubbing voice: `Trelis streaming TTS (slow, six languages, no Indonesian)`; `speak` / `--dub-engine trelis` | **No** (en/fr/de/es/pt/it only) | Load 6.54 s; synthesis 10.29 s for 2.40 s 48 kHz audio; direct runs 13.2 s MPS fp32 / 30.0 s CPU fp32 for 2.7–5.4 s clips; MPS fp16 non-finite | **No** on M1 | Realtime minimum unmeasured; needs much faster GPU/runtime. Fedora 45 measured CPU bf16: load 1.5 s, synthesis 5.4 s for 2.0 s (2.7× realtime), 3.1 GB peak; fp32 load 4.5 s + 15.7 s for 2.8 s; still not realtime; no Indonesian. |
| Trelis streaming-text-to-speech-2 (trial only) | Apache-2.0, Qwen3-TTS 12 Hz 1.7B CustomVoice base (3.86 GB safetensors + 682 MB tokenizer); `qwen-tts` 0.1.1 / `transformers` 4.57.3; MPS fp32/bf16 or CPU fp32 | Not selectable (reviewed, not integrated; see [model-trials.md](model-trials.md)) | **No** (en/fr/de/es/pt/it only; Indonesian rejected by model validator) | MPS bf16 with dialect token (best): load 20.6–20.9 s; 5.10–6.29 s for 1.76–2.40 s clips (2.5–2.9× realtime), 10.42 s for 3.36 s (3.1×), 53.58 s for 14.88 s (3.6×); peak 956–984 MB. MPS fp32: load 34–37 s, 11.6–14.2 s for 2.64–2.80 s (4.2–5.2×), 1.7–2.1 GB. CPU fp32: load 21.8 s, 30.43 s for 2.32 s (13.1×), 6.1 GB | **No** on M1 | Realtime minimum unmeasured; local `qwen-tts` path is buffered whole-utterance (no streaming runtime), and the card's 80 ms clock / 240 ms lookahead is hosted-API only. Fedora 45 measured CPU bf16: load 1.44 s, synthesis 11.58 s for 3.6 s (3.2× realtime), 5.1 GB peak; still buffered; no Indonesian. |
| Chatterbox-TTS-Indonesian | Historical offline script, removed with sidecar | Not selectable | **Yes** | Historical only: load 48.2 s, 219.9 s for 63.4 s track | **No** | Not included in native build. |
| Voxtral 4B TTS 2603 | **CC-BY-NC-4.0** (non-commercial); 4B; 9 languages | Excluded; not selectable | **No** | Not run | Excluded by licence and no Indonesian | Not applicable under fork policy. |
| NeuTTS (neuphonic) | Gated HF weights; NeuTTS Open License v1.1 (non-OSI) | Excluded; not selectable | **No** | Not downloaded; package imports only | Excluded | Not applicable under policy. |

## Shared-mic diarization and active speaker

| Option | Licence / runtime | Where selectable | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- |
| ECAPA embeddings + online clustering | SpeechBrain ECAPA-VoxCeleb Apache-2.0 ONNX conversion via ONNX Runtime in-process | Shared-mic `diarize` on subtitles/dubbing filters, `subtitles` source `speaker`; offline `isocast speech diarize`, `speech_diarize` method | Native M1 release: load 284 ms, warm 63–66 ms per utterance; self-similarity 1.000, cross-speaker 0.348; offline shared-mic sample 2 speakers/5 utterances in 43.4 s cold; live run published s1 and s2 keys. | **Yes** for caption/dub routing; active-speaker auto-dim not migrated | M1 16 GB; 84 MB model cached with SHA-256. |
| Trelis Tiron batch diarization | Apache-2.0, 3.09 GB, Whisper-large-v3 + ECAPA; historical sidecar harness, removed | Not in native product; use native `speech diarize` | Historical only: MPS fp16 load 36.0 s, 36.5 s for 15.79 s audio, 2 speakers / 7 segments. | **No** | Not included in the native build. |
| Active-speaker emphasis | Per-source RMS/energy analysis and `color_correction` dim filter; sidecar toggle removed | Manual `dim` filter state; automatic live rule not migrated | Historical sidecar release checks only; native automatic rule unmeasured/not wired | **No** automatic rule in native engine | Per-source dim filters remain available. |

## Tested but not selectable / excluded

| Candidate | Why it is not in the pickers |
| --- | --- |
| Apple Vision matte | Rejected for halo and excluded by open-weight policy; removed from code. |
| dodo MicroMatte-v3 | CPU reference 1.57–1.73 s/frame and visibly worse halo than MODNet; no native wgpu runtime; not integrated. |
| Voxtral Mini 4B Realtime / Voxtral Mini 3B / Voxtral Small 24B | Apache-2.0, but no Indonesian support and no realtime result on M1 (Realtime 4-bit 3–4× slower than realtime; Mini 3B 10.55 GB peak); Small 24B exceeds 16 GB bf16. Trial details in [model-trials.md](model-trials.md). |
| Voxtral 4B TTS | CC-BY-NC-4.0 and no Indonesian. |
| Mixtral 8x7B / 8x22B | Older Apache-2.0 text-only MoE models, not speech/audio models; superseded in the Mistral lineup for this task and not trialled. |
| NeuTTS | Gated weights, non-OSI licence, no Indonesian. |
| Haru-4B | 10.54 GB full-duplex dialogue, no Indonesian; only MLX unit tests run. |
| Trelis streaming-multispeaker / speaker-separation | No published local inference runtime; no Indonesian. |
| Trelis voice-isolator | Tested on Framework 13 Fedora x86-64: load 0.118 s, RTF 0.034 (~29× realtime), 79 MB RSS; the ELF cannot run on arm64 macOS. Suppresses background speech/noise rather than identifying speakers; not integrated. |
| Chatterbox-TTS-Indonesian | Historical offline script, removed with sidecar | Not selectable | **Yes** | Historical only: load 48.2 s, 219.9 s for 63.4 s track | **No** | Not included in native build. |
| Trelis streaming-text-to-speech-2 | Apache-2.0 and transcripts match, but reviewed, not integrated: the local `qwen-tts` path is buffered (no local streaming implementation) and 2.5–3.6× slower than realtime on M1 even with MPS bf16 plus matching regional dialect token (20.6–20.9 s load); no Indonesian; the card's realtime clock is for the hosted WebSocket API, which was not tested. See [model-trials.md](model-trials.md). |
| macOS `say`, Siri, Apple Foundation Models | Work on M1 as optional comparisons; Apple-only and not usable on Fedora/Linux. |

## Minimum hardware for realtime: what is actually known

Both the **M1 Mac mini (8-core CPU/GPU, 16 GB unified memory, macOS 27.3.1)** and the **Framework 13 Fedora 45 machine (AMD Ryzen 5 7640U, Radeon 760M, 14.9 GiB reported RAM)** have now been measured; see the next section for the Fedora results. The M1 remains the original tested realtime floor for the default stack, and Fedora measurements cover only the exact configuration recorded there.

| Use case | Realtime on M1 16 GB? | Known hardware requirement / gap |
| --- | --- | --- |
| 1080p30 compositor + face crop + spectrum + masks (no matte) | Yes (12 s release: 0 dropped frames) | Tested floor M1 16 GB; needs wgpu GPU. Minimum CPU/GPU class unmeasured. |
| 1080p30 full-frame background removal | Yes with MODNet (9 s release: 0 dropped frames); PP-HumanSeg final timing unmeasured | M1 16 GB + ~4 CPU threads for ONNX Runtime helper (plus wgpu GPU). Fedora 45: 9 s full scene 270 frames/file, 0 drops, helper 22.6 ms warm / 354.5% CPU / 159 MB. |
| Default live captions + translation: Whisper + OPUS-MT | Yes (captions 1.2–1.8 s after speech; no dropped frames) | M1 16 GB CPU tested; needs whisper.cpp and Python/PyTorch. Fedora 45: live ASR 2.0–2.3 s, MT 74–368 ms, captions ~2.4–2.8 s, 0 drops in 15 s. |
| Default live dubbing: ArboTTS | Yes after pre-warm (29–405 ms/clip; full clips matched) | M1 16 GB CPU tested; needs ~2–4 CPU threads and `uv` ONNX Runtime. Fedora 45: warm load 364 ms, 37–152 ms/clip, 0 drops in 15 s. |
| Shared-mic live diarization: ECAPA | Yes, per utterance (27–146 ms embed) | M1 16 GB CPU tested. Fedora 45: embed 52–158 ms, 8 utterances attributed, 2 frames dropped in 16 s. |
| Trelis ASR | No on M1 (85 s load, 1.21–2.04 s/utterance; 20 languages incl. Indonesian) | Realtime minimum unmeasured; needs much faster model load and per-utterance compute than M1 provides. Fedora 45 CPU bf16: load 4.6 s, 2.85 s transcribe on 2.5 s clip. |
| Trelis TTS 1 | No on M1 (10.29 s for 2.4 s audio) | Realtime minimum unmeasured; no Indonesian. Fedora 45 CPU bf16: 1.5 s load, 2.7× slower than realtime. |
| Trelis TTS 2 (trial only) | No on M1 (best MPS bf16 + dialect: 20.6 s load, 2.5–3.6× slower than realtime; fp32 4.2–5.2×; CPU 13.1×; no Indonesian) | Realtime minimum unmeasured; local path is buffered whole-utterance and the card's streaming clock is hosted-API only. Fedora 45 CPU bf16: load 1.44 s, 3.2× slower than realtime. |
| Voxtral Realtime 4-bit | No on M1 (~4.4–4.7 tok/s vs ~12.5 tok/s needed; 3–4× slower than realtime; no Indonesian) | M1 fails. Official model card targets vLLM on a GPU with ≥16 GB memory in BF16; not measured here. Fedora 45 CPU Q4_K_M via voxtral.cpp: 1.5× slower than realtime, 4.4 GB peak. |
| Voxtral Mini 3B bf16 | No on M1 (2.38 tok/s; 10.55 GB peak; no Indonesian) | More memory/compute than a 16 GB M1; minimum unmeasured. |
| Apple Foundation Models / Siri / say | Works live on M1 with caveats (slower, macOS-only); no Indonesian Siri voice installed | Requires Apple Silicon Mac + macOS 26+ Apple Intelligence (Foundation) or installed voices; not Fedora. |
| dodo matte / Haru / Chatterbox / Tiron | No realtime result | Unmeasured or batch/offline only; see rows above. |

## Framework 13 running Fedora (measured 2026-12-24)

**Status: measured on one Framework 13 Fedora 45 machine.** Only the configuration and runs below are measured; all other Framework 13 / Fedora cells stay `unmeasured`.

Hardware and software: AMD Ryzen 5 7640U (6 cores, 12 threads, AVX-512 and AVX512-BF16), AMD Radeon 760M integrated graphics (RADV PHOENIX Vulkan), 14.9 GiB reported RAM (16 GB class, 8 GB swap), Fedora Linux 45, kernel 7.3.8-300.fc45.x86_64, Rust 1.98.0, uv 0.12.18, whisper.cpp v1.9.6 (git c331e9c, built with `-march=native`), GStreamer 1.28.10, OpenH264 2.6.0, PipeWire 1.6.12. No CUDA or NVIDIA GPU.

### Build and platform fixes measured

- Built the fork release binaries with `cargo build --locked --release -p isocast-cli -p isocast-daemon -p isocast-media` and the Linux Rune desktop app with `cargo build --locked --release -p isocast-rune`, after exposing Fedora development headers for PipeWire, GStreamer, libdrm, ORC, and xkbcommon-x11 to `PKG_CONFIG_PATH`. The upstream RPM `BuildRequires` list names the packages; the local test used extracted user-space headers and the installed runtime libraries. The Rune app built and reports `Isocast 0.0.12 (Rune)`; it is symlinked as `~/.local/bin/isocast-ui` for the desktop launcher. `isocast-browser` was not built and stays unmeasured on Fedora.
- `isocast doctor --json`: OpenH264 (`/lib64/libopenh264.so.8`) ok; GStreamer 1.28.10 decoders (H.264 `avdec_h264`/`openh264dec`, HEVC, VP8, VP9 hardware) ok; ScreenCast portal + PipeWire ok; PipeWire realtime loop confirmed. Warnings only: browser helper missing, no hardware video encoder (OpenH264 software fallback), no active audio capture loop measured, optional virtual camera unavailable.
- Sidecar portability changes: `ffmpeg` replaces macOS `avconvert`/`afconvert` for audio extraction and 48 kHz → 16 kHz utterance conversion; Linux hosts default model paths to `~/.cache/isocast/models/` (override with `ISOCAST_CACHE_DIR` or per-model env vars) and `isocast` resolves from `ISOCAST_BIN`, the repo/target build, or `PATH`; Trelis device defaults to `auto` (CUDA, then MPS, then CPU); `say`, Siri, and Apple Foundation Models are hidden from the panel and CLI and rejected in code on non-macOS systems; and Trelis streaming ASR loads on the meta device before assigning weights, cutting peak RSS to 5.4 GB on this 16 GB machine.

### Measured results

| Check | Fedora 45 result | Notes |
| --- | --- | --- |
| Effects scene without matte (`floating.toml`, 9 s, 1080p30) | 270 frames/file (reading, background, program), 0 dropped frames, 0 audio dropouts; daemon ~7% of one core / ~380 MB RSS, each media video helper ~30% / ~146 MB RSS, audio ~2% (one `ps` sample) | Face crop, circle mask, spectrum, and captions rendered. |
| MODNet matte (`full` scene, 9 s, 1080p30) | 270 frames/file, 0 dropped frames, 0 audio dropouts; MODNet helper 354.5% average CPU / 159 MB max RSS; daemon 83.8% average CPU / 392 MB max RSS; media video 87.4% average CPU / 147 MB max RSS | Helper warm inference 22.6 ms average (22.2–24.7 ms) at 320×192; cold helper start 0.63–1.74 s. Faster per frame than the M1's ~33 ms; helper CPU is similar to the M1's 366%. |
| PP-HumanSeg legacy matte (`full` scene, 9 s, 1080p30) | 270 frames/file, 0 dropped frames, 0 audio dropouts; engine about 75% of one core / 364 MB RSS | Runs in-process through tract; no helper process. |
| Offline captions (73.5 s Genesis, warm cache) | 17.53 s total: ASR 8.69 s, OPUS-MT 8.61 s (includes model load), 13 segments | M1 was 28.16 s total. Whisper is slower on this CPU; MT is similar. |
| Live captions, OPUS-MT, ArboTTS (`floating.toml`, 15 s) | Ready: `whisper=235ms translator=5874ms`, Arbo warm load `364ms`; ASR 1977–2325 ms/final and 2064–2234 ms/partial; MT 74–368 ms; Arbo synthesis 37–152 ms; 450 frames/file, 0 dropped frames, 0 audio dropouts | Captions updated during speech. Caption latency is about 2.4–2.8 s after an utterance ends, slower than the M1's 1.2–1.8 s. |
| Live dubbing replace mode (same 15 s run) | 5 Arbo clips generated; first 3 full clips match the recorded program at 0.908–0.961 normalized correlation, clip 4 at 0.559, clip 5 generated 0.5 s before stop and truncated; original reading max correlation 0.005; `reading` muted during the run | Slower CPU ASR (~2.3 s) delays the last clip; a longer take or faster ASR covers late clips fully. |
| Shared-mic ECAPA live (`shared-mic.toml`, 16 s) | Ready: `whisper=222ms translator=5651ms speakers=2 diarizer=ecapa load=7648ms threshold=0.45` (warm ECAPA load 1821 ms; cold start included model download); embed 52–158 ms (separate warm 31.8–91.8 ms), ASR 1992–2302 ms, MT 172–341 ms, TTS 101–189 ms; 8 utterances assigned correctly; 478 frames, 2 dropped frames, 0 audio dropouts | Speaker attribution alternated correctly between A and B, including looped audio. 2 of 480 frames dropped in this run; not a clean 0-drop run. |
| Trelis streaming-transcription-1 CPU bf16 (2.5 s English clip) | Model load 4.6 s, transcribe 2.85 s, 5.4 GB peak RSS; exact text | Meta-device load avoided the earlier >9 GB load OOM. Transcribe is slower than M1 MPS (1.31 s) but load is much faster than M1 (85–123 s). |
| Trelis streaming TTS 1 CPU (2.0–2.8 s clips) | `bf16`: load 1.5 s, synthesis 5.4 s for 2.0 s audio (2.7× realtime), 3.1 GB peak; `fp32`: load 4.5 s, synthesis 15.7 s for 2.8 s audio (5.6× realtime), 5.6 GB peak; Whisper transcript matched the text | Not realtime; `bf16` is the better CPU setting and works despite M1 MPS fp16 instability. |
| Trelis streaming-text-to-speech-2 CPU bf16 (3.6 s clip) | Load 1.44 s, synthesis 11.58 s (3.2× realtime), 5.1 GB peak RSS; Whisper transcript matched the text | Load is much faster than M1 MPS (20.6–20.9 s); synthesis is similar (2.5–3.6× realtime on M1). No Indonesian. |
| Trelis Tiron batch diarization CPU bf16 (14.46 s fixture) | Load 6.5 s, transcribe 9.5 s (1.52× realtime), 4.3 GB peak RSS; 2 speakers, 5 segments with correct alternating attribution | Much faster than M1 MPS fp16 (36.0 s load + 36.5 s, 0.43× realtime); still a batch tool, not the live path. |
| Trelis voice-isolator (x86-64 Linux only) | Load 0.118 s, 0.510 s for 15.0 s audio (RTF 0.034, ~29× realtime), 0.036 on 14.46 s shared-mic audio, 79 MB RSS; enhanced reading transcript remains accurate | Previously impossible on arm64 macOS. Trial only, not integrated: it removes background speech/noise but does not identify speakers, and output delay is not compensated. |
| Voxtral Mini 4B Realtime 2602 Q4_K_M (`voxtral.cpp`, CPU 8 threads) | Load 2.18 s; 8 s clip 12.15 s total (encoder 3.43 s, prefill 0.60 s, decode 4.61 s at 41.9 ms/step, 110 steps), 4.4 GB peak; text matches the M1 MLX output; 1.5× slower than realtime | Faster than M1 MLX 4-bit (26.19 s for 8 s); still not realtime and no Indonesian. Vulkan (`RADV`, Radeon 760M) ran the encoder in 0.64–0.79 s but segfaulted in decoder prefill; not usable. |
| dodo MicroMatte-v3 WebGPU (Deno 2.9.8, RADV Radeon 760M, 320×192) | Init 15.5 ms; 18.0 ms/frame pipelined (55.6 fps), 40.7 ms/frame synchronous wait (24.6 fps); alpha mean 0.268, 26.5% foreground | Previously unmeasured WebGPU runtime. Not compared visually with MODNet and not integrated into the Rust engine. |

### Remaining Fedora gaps and follow-ups

- `isocast-browser` still needs a Fedora build (WebKitGTK 6 development headers); use the upstream RPM `BuildRequires` list for system packages. The Slint `isocast-ui` target was not built; the Rune app (`isocast-rune`, installed as `isocast-ui`) is the Fedora desktop build.
- Whisper ASR is about 3–4× slower on the Ryzen CPU than on the M1 (2.0–2.3 s vs 0.4–0.8 s per utterance), which delays live captions and the final dub clip. A smaller Whisper model, Vulkan whisper.cpp, or more threads are unmeasured options.
- One 16 s shared-mic run dropped 2 of 480 frames while ECAPA and Whisper ran on CPU; CPU headroom is tighter than on the M1.
- `Haru-4B` remains blocked on this machine: its Linux paths need an NVIDIA GPU (~12 GB per the repository) or MLX (Apple-only); CPU loading of the 10.54 GB weights is unsafe with 14.9 GiB RAM and other desktop apps. It also lacks Indonesian.
- Trelis `streaming-multispeaker-transcription-1` and `speaker-separation-1` still publish hosted APIs and weights without local inference code. Trelis `voice-isolator` is tested above but not integrated into the sidecar.

### Historical checklist status

1. Hardware, Fedora/kernel, uv/Python, whisper.cpp, and model paths: recorded above. Done.
2. Build and `isocast doctor`: done for CLI, daemon, and media helper; UI not built. Done with gap.
3. MODNet and PP-HumanSeg 9 s runs: done; both 270 frames/file, 0 drops. Done.
4. Audio conversion and live Whisper + OPUS-MT: done; ffmpeg replaces macOS tools; live run and offline run recorded above. Done.
5. ArboTTS pre-warm + live dubbing: done; 5 clips, 0 drops; last clip truncated by slower ASR. Done.
6. Shared-mic ECAPA live: done; 8 utterances assigned correctly; 2 frames dropped. Done.
7. Trelis CPU trials: ASR, TTS 1, TTS 2, and Tiron done; Voxtral GGUF CPU done; Vulkan decoder not usable. Done.
8. Add the Fedora column: this section records the measured results and leaves untested combinations unmeasured. Done.

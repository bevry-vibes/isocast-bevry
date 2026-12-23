# Options, models, and hardware baseline

This page lists every visual effect, captioning engine, translation engine, dubbing voice, and diarization option implemented in the Isocast Speaker Stage fork, what the user can select, what was actually measured, and what hardware is known to sustain realtime.

**The only tested hardware baseline so far is the M1 Mac mini (16 GB).** No other Mac, PC, Linux, or Framework 13 measurement exists yet. Every number below is an M1 measurement unless marked `unmeasured`. Do not read "tested floor" as "minimum possible hardware": on the M1 the tested floor is the M1 Mac mini with 16 GB unified memory, 8 CPU cores, and the M1 GPU; lower hardware has not been tested.

Evidence sources: [live-pipeline.md](../samples/expected/live-pipeline.md), [model-trials.md](model-trials.md), [sidecar/README.md](../sidecar/README.md), [sidecar/trelis/README.md](../sidecar/trelis/README.md), [sidecar/tts/README.md](../sidecar/tts/README.md), and [DESIGN.md](../DESIGN.md).

## How realtime is judged

| Feature | Realtime criterion used in the fork's tests |
| --- | --- |
| Video effects / compositing | 30 fps release recording with 0 dropped frames and 0 audio dropouts in a 9–12 s sample run; frame-aligned MODNet matte keeps its mask paired with the delayed frame. |
| Live captions | Warm ASR + translation keeps captions updating during speech; the default single-speaker run shows 1.2–1.8 s caption latency after an utterance ends, with interim updates every 0.9 s. |
| Live dubbing | Translation is synthesized after ASR/MT and patched into the `dub` source before the previous clip finishes (`clip + 50 ms` pacing), with the TTS engine pre-warmed. |
| Shared-mic diarization | One ECAPA embedding + online cluster assignment per VAD utterance, inside the live caption/dub loop. |
| Batch/offline models | Not realtime; used for offline transcription, translation, dubbing, or diarization. |

## Baseline comparisons (M1 Mac mini, 16 GB)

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
| Trelis Tiron batch diarization | Whisper-large-v3 based; load 36.0 s, 36.5 s for 15.79 s audio | n/a | n/a | **Batch only**: 0.43× realtime on M1 MPS fp16; 2 speakers, 7 segments. Not live. |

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
| Face follow crop | YuNet (MIT), bundled ONNX 224 KB through Rust `tract`; WGSL crop | Edit Transform → Effects → Face crop: Mode `Follow (stable)` / `Locked (still)`; deadband, face fraction, threshold, detect rate, smoothing, hold | 8 fps default; stable target only moves beyond 3% frame deadband; locked holds first crop | Sample face: 0 missed frames over 9 s; multi setup (two face crops without matte): 12 s release, 360 frames/file, 0 drops, 39–43% of one CPU core, 208–218 MB RSS total engine. Isolated YuNet ms unmeasured. | **Yes** (tested with sample media; not tested on a noisy live camera for frame budget) | Tested floor: M1 Mac mini 16 GB. Requires wgpu GPU. Lower CPU/GPU unmeasured. |
| Audio spectrum ring | Mixer FFT + WGSL radial bars, 64 bands | Edit Transform → Effects → Audio spectrum `audio_source` (default `"program"`), bars, radii, colors, glow, opacity | No model; transparent canvas/filter; 64 log bands | Included in the 12 s multi release run above; isolated cost unmeasured | **Yes** (included in tested scenes) | Tested floor: M1 Mac mini 16 GB with wgpu GPU. Other hardware unmeasured. |
| Shape mask / circle, color correction / dim, other built-in WGSL filters | Bundled Rust/WGSL (no external model) | Edit Transform → Effects (All filters added from Add effect) | Shape mask circle on a square item with uniform `fit = "cover"` gives a true circle without distortion; color correction supports brightness/saturation/opacity for active-speaker dim | Included in release scene runs; isolated timings unmeasured | **Yes** on M1 tested scenes | Tested floor: M1 Mac mini 16 GB with wgpu GPU. |
| Subtitles / inline text | Engine text renderer (no model) | Edit Transform → Subtitles (adds/edits `caption.en` / `caption.id` items) | Empty or whitespace-only text draws nothing, including background/border/shadow; text content draws normally | Text rasterization negligible; capture/encoding dominated | **Yes** | Any wgpu-capable engine; tested floor M1 16 GB. |
| Background removal — MODNet (default) | MODNet photographic (Apache-2.0), bundled ONNX 25 MB; helper `sidecar/apple/modnet_onnx_service.py` via `uv run --with onnxruntime --with numpy` on CPU (4 threads), tract fallback | Edit Transform → Effects → Matte → Backend: `MODNet (realtime)` | Frame-aligned matte: mask is paired with the copied frame it came from, eliminating fast-motion halo; post-crop framing keeps aspect ratio | Helper ~33 ms warm at 320×192 letterboxed capture. Release 9 s full scene: 270 frames/file, 0 drops, 0 dropouts; daemon 26% CPU / 203 MB RSS, helper 366% CPU / 142 MB RSS. Multi-full 9 s (two helpers): 270 frames/file, 0 drops; daemon 63% / 258 MB, helpers 210–228% CPU / 139–142 MB each. | **Yes** (M1 16 GB, 30 fps tested) | Tested floor: M1 Mac mini 16 GB with ~4 CPU threads for the helper and wgpu GPU. Lower hardware unmeasured. On Linux x86-64, ONNX Runtime CPU wheel via `uv` is expected to work; Fedora unmeasured. |
| Background removal — PP-HumanSeg (legacy) | PP-HumanSeg (Apache-2.0), bundled ONNX 5.9 MB through Rust `tract` (no uv/Python needed) | Edit Transform → Effects → Matte → Backend: `PP-HumanSeg (legacy)` | Earlier prototype; poster/hair halo prompted moving to MODNet; kept as legacy fallback | Current per-frame release timing and dropped-frame rate unmeasured; early live prototype showed the person over blue with halo | **Not verified in final 30 fps runs**; legacy | With tract, needs only CPU/wgpu; no minimum realtime hardware measured. |
| Apple Vision matte | Apple Vision person segmentation (proprietary) | Removed; not selectable | Rejected: large poster/wall halo around hair and frames at 8 fps; fork rule excludes it | Vision warm 9.92 ms face / 72.27 ms person, cold process ~4 s; mask IoU 0.965 vs PP-HumanSeg, but visually failed | No (rejected) | Excluded by project policy and quality. |
| dodo MicroMatte-v3 | MobileNetV3 + GRU, 2.6 MB FP16; Deno CPU reference + RGB FGF; not integrated | Not selectable | Halo weaker than MODNet at threshold 0.60; runtime is CPU-only reference | 1.57–1.73 s/frame CPU reference; WebGPU port unmeasured | **No** in measured implementation | Realtime minimum unmeasured; would need a native wgpu/WebGPU port. |
| Haru-4B full-duplex | Apache-2.0, 10.54 GB; MLX; not integrated | Not selectable | Full-duplex spoken dialogue, 9 languages (no Indonesian); not dubbing/ASR task | MLX tiny-config tests only: 39 passed / 3 skipped in 25.99 s; real 4B inference unmeasured | **No** (not run; no Indonesian) | Unmeasured; 10.54 GB weights alone exceeds comfortable 16 GB headroom. |

## Captions: speech-to-text (ASR)

| Engine / model | Licence / runtime | Where selectable | Indonesian? | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- | --- |
| Whisper `small.en-q5_1` (default) | whisper.cpp MIT; model 181 MB; `whisper-cli` / `whisper-server` on PATH or `--whisper-url` | Sidecar panel → Models and engines → Captions ASR: `Whisper small.en (default, fast)`; CLI default | English source only (translates to Indonesian via OPUS-MT) | Warm server 0.42–1.26 s; ASR 414–601 ms/final, partials 426–466 ms; shared-mic 784–965 ms; 450 frames/file, 0 drops | **Yes** | Tested floor M1 16 GB. Linux: build whisper.cpp for `whisper-cli`/`whisper-server`; Fedora unmeasured. Needs CPU threads (6 in live server); Metal optional on macOS. |
| Trelis streaming-transcription-1 | Apache-2.0, 2.04B, 4.4 GB; helper via `uv` (`transformers==5.27.1`), MPS fp16 by default | Sidecar panel → Captions ASR: `Trelis streaming-transcription-1 (slow model load, 20 languages)`; CLI `--asr-engine trelis` / `transcribe --backend trelis` | **Yes** (20 languages including Indonesian) | Cold helper/model load 122.9 s; live load 85.1 s; 1.21–2.04 s/utterance (5 utterances in 7 s run); MT 194–377 ms; 210 frames/file, 0 drops | **No** (too slow latency/load) | Realtime minimum unmeasured; on M1 fails latency. Linux/Fedora: CPU via `auto`/`cpu` (or `--device cuda` with NVIDIA); no MPS; unmeasured. |
| Voxtral Mini 4B Realtime 2602 | Apache-2.0, 3.4B LM + 970M audio encoder; MLX 4-bit community conversion 3.15 GB; trial only, not in pickers | Not selectable | **No** (13 languages; Indonesian 10 s clip decoded empty) | Load 13.97–14.17 s; 8 s English 26.19 s (4.66 tok/s, peak 5.08 GB); 20 s English 62.42 s (4.36 tok/s, peak 5.72 GB) | **No** on M1 (~3–4× slower than realtime; needs ~12.5 tok/s at 80 ms/token) | M1 fails. MLX is Apple-Silicon-only. Official model card says vLLM BF16 runs on a GPU with ≥16 GB memory; not measured here. Fedora would need Transformers/vLLM (CPU/CUDA) and remains unmeasured; no Indonesian. |
| Voxtral Mini 3B 2507 | Apache-2.0, 3B; MLX bf16 conversion 9.37 GB; trial only, not in pickers | Not selectable | **No** (8 languages; 10 s Indonesian produced unrelated Indonesian sentence) | Load 58.56 s; 8 s English 38.03 s first run; 20 s English 16.85 s (2.38 tok/s); peak 10.55 GB | **No** | Fails realtime and memory headroom on 16 GB M1. Linux/Fedora unmeasured; no Indonesian. |
| Voxtral Small 24B 2507 | Apache-2.0, 24B; ~48 GB bf16; not run | Not selectable | **No** (same 8 languages) | Not downloaded/run (exceeds 16 GB M1 at bf16) | **Not run** | Realtime minimum unmeasured; requires much more RAM/VRAM than 16 GB at bf16. |
| Voxtral Mini 4B Realtime Arabic | Apache-2.0; Arabic only | Not selectable | No (Arabic only) | Not tested | Not tested | Not relevant to English/Indonesian stage. |

## Translation

| Engine / model | Licence / runtime | Where selectable | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- |
| OPUS-MT `Helsinki-NLP/opus-mt-en-id` (and `id-en`) | Apache-2.0 (~300 MB); PyTorch Transformers CPU in sidecar | Sidecar panel → Caption translation: `OPUS-MT English to Indonesian (default, fast)`; CLI default | Load 4.2–9.1 s typical (two isolated app runs 10.1 s and 14.5 s); live MT 101–455 ms/utterance (partials 99–184 ms, finals 108–173 ms); offline 8.04 s for 13 segments (28.16 s with ASR/extraction) | **Yes** | Tested floor M1 16 GB. Linux x86-64 CPU PyTorch expected to work; Fedora unmeasured. Needs `torch`/`transformers`/`uv` sidecar env and HF model cache or network for first download. |
| Apple Foundation Models translator | Apple proprietary; macOS 26+ with Apple Intelligence; Swift helper | Sidecar panel → Caption translation: `Apple Foundation Models (optional, slower, cleaner)`; CLI `--live-translator foundation` | Offline 19.48 s for 13 segments (first request 3.5–3.8 s, later 0.6–1.8 s); live warm-up 3.1–3.7 s, 0.67–0.87 s/utterance | **Works live on M1** (slower than OPUS-MT; cleaner output) | Requires Apple Silicon Mac with macOS 26+ Apple Intelligence; M1 tested. Not available on Fedora/Linux. |
| Voxtral audio translation / Q&A | Same Voxtral Apache-2.0 models; MLX runtime only supports transcription path here | Not selectable | Not measured; mlx-audio transcription path used; no Indonesian support | **Unmeasured / not supported** | Unmeasured; no Indonesian. |

## Dubbing: text-to-speech (TTS)

| Engine / voice | Licence / runtime | Where selectable | Indonesian? | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- | --- |
| ArboTTS Nina v3.0.0 / Omar v3.1.0 (default) | Apache-2.0 ONNX weights (60.5 MiB each; cache `~/.cache/isocast/arbotts`); MIT frontend; helper via `uv run` with `onnxruntime`, `scipy`, `phonemizer`, `espeakng-loader` | Sidecar panel → Dubbing voice: `ArboTTS Nina/Omar (default, open-weight Indonesian)`; voices `nina`/`omar` | **Yes** (Indonesian native; Nina female, Omar male) | Cached env load 255–831 ms; warm synthesis 29–405 ms/clip (occasional 405–453 ms); pre-warm required for first clip; 15 s release run 450 frames/file, 0 drops, full-clip correlation 0.829–1.000; multi 16 s 480 frames, 0 drops, 28–428 ms/clip | **Yes** after pre-warm | Tested floor M1 16 GB. On Linux x86-64 ONNX Runtime CPU + `espeakng-loader` expected via `uv`; Fedora unmeasured. Needs `uv` and network on first weight download (or prepopulated `ISOCAST_ARBOTTS_DIR`). |
| macOS `say` — Damayanti | Apple system voice (macOS only) | Sidecar panel → Dubbing voice: `macOS say Damayanti (Indonesian)`; `--dub-engine say` | **Yes** (voice `Damayanti`) | 0.9–1.8 s/clip; dubbing arrives ~2.5–3.5 s after utterance; Whisper transcript match 2/5 | Works live on M1, slower than realtime clip-friendly pacing; lateness larger | macOS Apple Silicon tested floor; no Fedora/Linux equivalent. |
| Siri voices via AVSpeechSynthesizer | Apple system voices, Swift + `say-voice` (macOS only) | Sidecar panel → Dubbing voice: `Siri voice (English only)`; `--dub-engine siri` | **No Indonesian Siri voice installed** on this Mac; English works | English `catherine`: 5.0 s cold (incl. Swift startup), 1.6 s warm per clip; both patched live | Works for English on M1, slower than ArboTTS; not live-friendly for Indonesian here | macOS-only; requires `say-voice` for aliases and an installed Siri voice. Not Fedora. |
| Trelis streaming-text-to-speech-1 | Apache-2.0, Qwen3-TTS 12 Hz 0.6B fine-tune (1.83 GB) + 682 MB tokenizer; `qwen-tts` via `uv`; MPS fp32 or CPU | Sidecar panel → Dubbing voice: `Trelis streaming TTS (slow, six languages, no Indonesian)`; `speak` / `--dub-engine trelis` | **No** (en/fr/de/es/pt/it only) | Load 6.54 s; synthesis 10.29 s for 2.40 s 48 kHz audio; direct runs 13.2 s MPS fp32 / 30.0 s CPU fp32 for 2.7–5.4 s clips; MPS fp16 non-finite | **No** on M1 | Realtime minimum unmeasured; needs much faster GPU/runtime. Linux/Fedora CPU or CUDA unmeasured; no Indonesian. |
| Trelis streaming-text-to-speech-2 (trial only) | Apache-2.0, Qwen3-TTS 12 Hz 1.7B CustomVoice base (3.86 GB safetensors + 682 MB tokenizer); `qwen-tts` 0.1.1 / `transformers` 4.57.3; MPS fp32/bf16 or CPU fp32 | Not selectable (reviewed, not integrated; see [model-trials.md](model-trials.md)) | **No** (en/fr/de/es/pt/it only; Indonesian rejected by model validator) | MPS bf16 with dialect token (best): load 20.6–20.9 s; 5.10–6.29 s for 1.76–2.40 s clips (2.5–2.9× realtime), 10.42 s for 3.36 s (3.1×), 53.58 s for 14.88 s (3.6×); peak 956–984 MB. MPS fp32: load 34–37 s, 11.6–14.2 s for 2.64–2.80 s (4.2–5.2×), 1.7–2.1 GB. CPU fp32: load 21.8 s, 30.43 s for 2.32 s (13.1×), 6.1 GB | **No** on M1 | Realtime minimum unmeasured; local `qwen-tts` path is buffered whole-utterance (no streaming runtime), and the card's 80 ms clock / 240 ms lookahead is hosted-API only. Linux/Fedora CPU/CUDA unmeasured; no Indonesian. |
| Chatterbox-TTS-Indonesian | Apache-2.0 offline script (`sidecar/scripts/render_chatterbox.py`), CPU | Offline only (not panel) | **Yes** | Load 48.2 s; five verses 26.5–43.7 s each for 4.08–7.04 s audio; 219.9 s for 63.4 s track | **No** (offline pre-render only) | Realtime minimum unmeasured; CPU path too slow on M1. Linux unmeasured. |
| Voxtral 4B TTS 2603 | **CC-BY-NC-4.0** (non-commercial); 4B; 9 languages | Excluded; not selectable | **No** | Not run | Excluded by licence and no Indonesian | Not applicable under fork policy. |
| NeuTTS (neuphonic) | Gated HF weights; NeuTTS Open License v1.1 (non-OSI) | Excluded; not selectable | **No** | Not downloaded; package imports only | Excluded | Not applicable under policy. |

## Shared-mic diarization and active speaker

| Option | Licence / runtime | Where selectable | M1 measurement | Realtime on M1 16 GB? | Minimum realtime hardware known / portability |
| --- | --- | --- | --- | --- | --- |
| ECAPA online clustering (live shared mic) | SpeechBrain ECAPA-VoxCeleb Apache-2.0; PyTorch CPU; `sidecar` main env | Automatic with `shared_mic` config; panel toggles caption/dubbing/active focus | Load 637 ms; embeddings 27–146 ms/utterance (27–181 ms across tests); 15 s run: 8 utterances assigned consistently to two slots, 450 frames/file, 0 drops, 0 dropouts; 17 s replace run 510 frames, 0 drops, correlation 0.816–0.980 | **Yes** (utterance-level; no partial captions in shared-mic mode) | Tested floor M1 16 GB CPU. Linux x86-64 PyTorch CPU expected to work; Fedora unmeasured. Needs 16 kHz mono clips (sidecar currently uses macOS `afconvert` for conversion). |
| Trelis Tiron batch diarization | Apache-2.0, 3.09 GB, Whisper-large-v3 + ECAPA; pinned harness | CLI `isocast-sidecar diarize` (batch only) | MPS fp16: load 36.0 s; 36.5 s for 15.79 s audio (0.43× realtime); 2 speakers, 7 segments | **No** (batch) | Realtime minimum unmeasured; not a live component. Linux/Fedora CPU or CUDA unmeasured; MPS unavailable there. |
| Active-speaker emphasis | Energy (RMS) from per-source audio taps + `color_correction` dim filter; no model | Sidecar `active_speaker_focus` toggle / `active_speakers` rules | Verified in release runs (A→B switching; screenshots `multi-active-a.jpg`/`multi-active-b.jpg`); negligible cost over existing audio tap | **Yes** | Tested floor M1 16 GB. Linux expected via engine wgpu; Fedora unmeasured. |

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
| Trelis voice-isolator | Binary is x86-64 Linux ELF; cannot run on arm64 macOS; suppresses competitors rather than separating speakers. |
| Chatterbox-TTS-Indonesian | Works offline on M1 CPU but 219.9 s for 63.4 s audio; not realtime. |
| Trelis streaming-text-to-speech-2 | Apache-2.0 and transcripts match, but reviewed, not integrated: the local `qwen-tts` path is buffered (no local streaming implementation) and 2.5–3.6× slower than realtime on M1 even with MPS bf16 plus matching regional dialect token (20.6–20.9 s load); no Indonesian; the card's realtime clock is for the hosted WebSocket API, which was not tested. See [model-trials.md](model-trials.md). |
| macOS `say`, Siri, Apple Foundation Models | Work on M1 as optional comparisons; Apple-only and not usable on Fedora/Linux. |

## Minimum hardware for realtime: what is actually known

Only the **M1 Mac mini (8-core CPU/GPU, 16 GB unified memory, macOS 27.3.1)** has been measured. It is the current tested realtime floor for the default stack, not a proven universal minimum.

| Use case | Realtime on M1 16 GB? | Known hardware requirement / gap |
| --- | --- | --- |
| 1080p30 compositor + face crop + spectrum + masks (no matte) | Yes (12 s release: 0 dropped frames) | Tested floor M1 16 GB; needs wgpu GPU. Minimum CPU/GPU class unmeasured. |
| 1080p30 full-frame background removal | Yes with MODNet (9 s release: 0 dropped frames); PP-HumanSeg final timing unmeasured | M1 16 GB + ~4 CPU threads for ONNX Runtime helper (plus wgpu GPU); lower hardware and Fedora unmeasured. |
| Default live captions + translation: Whisper + OPUS-MT | Yes (captions 1.2–1.8 s after speech; no dropped frames) | M1 16 GB CPU tested; needs whisper.cpp and Python/PyTorch; x86-64/Fedora unmeasured. |
| Default live dubbing: ArboTTS | Yes after pre-warm (29–405 ms/clip; full clips matched) | M1 16 GB CPU tested; needs ~2–4 CPU threads and `uv` ONNX Runtime; Fedora unmeasured. |
| Shared-mic live diarization: ECAPA | Yes, per utterance (27–146 ms embed) | M1 16 GB CPU tested; Fedora unmeasured. |
| Trelis ASR | No on M1 (85 s load, 1.21–2.04 s/utterance; 20 languages incl. Indonesian) | Realtime minimum unmeasured; needs much faster model load and per-utterance compute than M1 provides. |
| Trelis TTS 1 | No on M1 (10.29 s for 2.4 s audio) | Realtime minimum unmeasured; no Indonesian. |
| Trelis TTS 2 (trial only) | No on M1 (best MPS bf16 + dialect: 20.6 s load, 2.5–3.6× slower than realtime; fp32 4.2–5.2×; CPU 13.1×; no Indonesian) | Realtime minimum unmeasured; local path is buffered whole-utterance and the card's streaming clock is hosted-API only. |
| Voxtral Realtime 4-bit | No on M1 (~4.4–4.7 tok/s vs ~12.5 tok/s needed; 3–4× slower than realtime; no Indonesian) | M1 fails. Official model card targets vLLM on a GPU with ≥16 GB memory in BF16; not measured here. |
| Voxtral Mini 3B bf16 | No on M1 (2.38 tok/s; 10.55 GB peak; no Indonesian) | More memory/compute than a 16 GB M1; minimum unmeasured. |
| Apple Foundation Models / Siri / say | Works live on M1 with caveats (slower, macOS-only); no Indonesian Siri voice installed | Requires Apple Silicon Mac + macOS 26+ Apple Intelligence (Foundation) or installed voices; not Fedora. |
| dodo matte / Haru / Chatterbox / Tiron | No realtime result | Unmeasured or batch/offline only; see rows above. |

## Framework 13 running Fedora: what to expect and what to check

**Status: not tested yet; all Framework 13 Fedora cells are `unmeasured`.** Framework 13 CPU/GPU/RAM vary by model, so record the exact configuration with the first measurements. The notes below are portability facts from the current code, not benchmark claims.

### What should carry over (unmeasured on Fedora)

- **Isocast engine and CLI**: upstream Isocast supports Linux x86-64 (Ubuntu 24.04/Debian 12 builds; Fedora is not listed upstream). Build the fork on Fedora with `cargo build --locked --release -p isocast-cli -p isocast-daemon -p isocast-ui`; install the usual Linux runtime dependencies (Vulkan/wgpu driver, PipeWire, desktop portal). The Linux engine uses wgpu; check `isocast doctor`. The macOS `.app` packaging script `scripts/bevry-app.sh` and its TCC setup are macOS-only.
- **Visual effects** (`face_crop`, `spectrum`, `shape_mask`, `color_correction`): pure Rust/WGSL in the engine; no Python or models except the optional `uv` MODNet helper. They should work on any wgpu/Vulkan-capable Linux GPU; cost on Framework 13 integrated graphics is unmeasured.
- **MODNet matte**: the helper is plain Python + `numpy` + `onnxruntime` CPU via `uv`; on Linux x86-64 it should resolve an ONNX Runtime wheel and run on CPU. Needs `uv` on PATH and a writable cache; unmeasured on Fedora. `PP-HumanSeg` is bundled tract and needs no Python.
- **Whisper**: build/install whisper.cpp (`whisper-cli`, `whisper-server`) for Linux x86-64 and pass `--whisper-model`; download `ggml-small.en-q5_1.bin` or set the path. CPU threads are configurable; no Metal on Fedora. Realtime viability on the Framework 13 CPU is the key test.
- **OPUS-MT / ECAPA**: PyTorch + Transformers CPU from `sidecar`'s `uv` environment should work on Linux x86-64; set `HF_HOME` to a writable cache and pre-download models. Unmeasured latency.
- **ArboTTS**: ONNX Runtime CPU + `scipy` + `phonemizer` + `espeakng-loader` via `uv`; should work on Linux if the espeak-ng shared library is available through the loader. Pre-download both voices or set `ISOCAST_ARBOTTS_DIR`; unmeasured on Fedora.

### Known Fedora/Linux blockers in the current sidecar

- **macOS audio tools are hard-coded**: `extract_audio` uses `avconvert` and `afconvert`; live caption/dub clip conversion and Siri use `afconvert`; Siri/Foundation use `swift`; `say` and Siri voices are macOS-only. Before a Fedora live run, replace the WAV conversion calls with a Linux equivalent (ffmpeg/sox or Python `wave` + resampling) or feed WAV input; `say`, Siri, and Apple Foundation Models are simply unavailable (choose `ArboTTS` / `OPUS-MT` / `Whisper`).
- **Default paths are macOS/this-Mac paths**: `DEFAULT_ISOCAST` points to `Isocast (Bevry).app` / `/Applications/Isocast.app`; `DEFAULT_WHISPER_MODEL`, model dirs, `DEFAULT_LIVE_WORK` live under `<SCRATCH_VOLUME>/...`. Use `--isocast <linux isocast> --whisper-model <path> --work <dir>` (or `ISOCAST_BIN`, model env vars) and ensure `ISOCAST_SOCKET` points at the daemon if not using the default support socket. The Linux CLI binary must be running/available, and `ISOCAST_SOCKET` must point at its daemon if it is not using the Linux build's default socket; the fork's baked macOS support folder does not apply on Linux.
- **Trelis ASR/TTS / Tiron**: `uv` helpers support `cpu` and `cuda` devices, but this fork's MPS defaults/measurements are Apple Silicon; on Fedora use `--device cpu` where the CLI offers it (or `cuda` only with an NVIDIA GPU/driver; Framework 13 integrated AMD/Intel graphics have no CUDA). The Trelis ASR stage flag `--trelis-asr-device` accepts `mps`, `cpu`, `auto`; `auto` falls back to CPU on Linux. The Trelis TTS helper's `auto` device picks CUDA, then MPS, then CPU; the live stage does not expose a separate device flag. Tiron's CLI accepts `--device auto|cpu|mps|cuda`. Expect slow CPU results; unmeasured. `Trelis/streaming-text-to-speech-2` is trial-only and not wired into `speak` or `--dub-engine`; running it directly via `qwen-tts` on Fedora CPU/CUDA is unmeasured and it has no Indonesian.
- **MLX / Voxtral trials**: MLX is Apple Silicon only. Voxtral on Fedora would require Transformers or vLLM with CUDA/CPU and is unmeasured; no Indonesian support remains a blocker.
- **No sidecar in the app bundle**: the sidecar runs from the repo with `uv` and is not bundled into the Linux app; the fork's live panel and engine still work as separate processes.

### First Framework 13 Fedora test checklist

1. Record exact hardware: CPU model, RAM, GPU (Vulkan/OpenGL driver), Fedora/kernel, `uv`/Python, whisper.cpp build/version, and model paths.
2. Build the fork on Fedora and run `isocast doctor`; record a 9–15 s 1080p30 sample scene with `face_crop` + `spectrum` (no matte) and check dropped frames/audio dropouts, CPU, RSS.
3. Switch `matte` to `MODNet` and `PP-HumanSeg` in Edit Transform → Effects → Matte → Backend; record 9 s frame counts/drops, `uv` helper startup/cold/warm inference, CPU/RSS.
4. Port or bypass `afconvert`/`avconvert` for a WAV clip; run Whisper + OPUS-MT live captions with the panel; record warm-up, ASR/MT per utterance, caption latency, frame drops.
5. Run ArboTTS pre-warm + live dubbing; record per-clip synthesis, load time, correlations or audible check, CPU/RSS.
6. Try shared-mic ECAPA + captions + dubbing; record embedding time, speaker assignments, frame drops.
7. If desired, run Trelis ASR/OPUS-MT, Trelis TTS 1, and Tiron with `--device cpu` (or CUDA if available); record load/transcribe/synthesis times; mark anything CPU-only as unmeasured until run. Trelis TTS 2 is trial-only (not in the helper/panel); if tested directly via `qwen-tts`, record CPU vs CUDA load and synthesis separately.
8. Add a `Framework 13 (Fedora)` column here with the measured results; keep `unmeasured` for untested combinations rather than guessing minimum hardware.

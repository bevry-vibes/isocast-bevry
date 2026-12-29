# Alternate model trials (2026-12-23)

> **Historical sidecar-era trial notes.** Trials ran against the retired Python sidecar or standalone scripts. The sidecar, toggle JSON files and its model pickers were removed on 2026-12-24; current choices live in the schema-backed Rune filters and `isocast speech`.

This page records the models and repositories trialled alongside the implemented defaults. Measurements are on the target M1 Mac mini (16 GB) unless marked Fedora. The Framework 13 Fedora 45 machine is AMD Ryzen 5 7640U (6 cores, 12 threads, AVX-512 and AVX512-BF16), Radeon 760M integrated graphics (RADV PHOENIX Vulkan), 14.9 GiB reported RAM, no CUDA. For the full option matrix, realtime hardware floor, and Fedora measurements, see [options-and-hardware.md](options-and-hardware.md).

## BreadGenie/dodo (MicroMatte-v3)

- Repository: https://github.com/BreadGenie/dodo (code MIT; encoder initialized from torchvision MobileNetV3-Large BSD-3-Clause).
- Core model: 2,602,368-byte FP16 bundle (`micromatte-v3.fp16.bin`, 1,301,156 params, manifest with fused conv2d ops and recurrent GRU states). Architecture: MobileNetV3 features + LRASPP context + dual DSConvGRU temporal recurrence + full-res alpha/foreground residual head, then browser compositor RGB Fast Guided Filter, island suppression and temporal alpha stabilizer. Tier `high` runs 320×192 inference with 640×360 FGF guide.
- Trial: cloned to `<SCRATCH_VOLUME>/Projects/isocast/tools/dodo`, verified manifest and SHA-256, and ran the upstream CPU reference implementation (`src/inference/referenceCpu.ts`) under Deno on 320×192 frames from the Genesis reading fixture (times 1.5 s, 5.0 s and 7.0 s). CPU reference speed: 1.57–1.73 s/frame in JS (not realtime; browser WebGPU is the intended runtime and was not benchmarked here). Applied sigmoid alpha, then the upstream differentiable RGB Fast Guided Filter (radius 2, eps 2e-3, linear-light sqrt guide) in PyTorch/NumPy and composited over the stage background.
- Result: `samples/expected/dodo-matte-comparison.jpg` shows soft wall/hair halo around the curls and shoulders on all three frames; the residue is visibly weaker than MODNet at 320×192 with threshold 0.60 (see `floating-full-matte.jpg` / `floating-full-matte-wide.jpg`). The 2.6 MB model and temporal GRU idea are attractive, but the current Python/CPU path cannot replace the realtime 30 fps MODNet helper and the quality did not win. Not integrated; revisit only if a native wgpu/WebGPU port plus island/temporal tests materially improves edges.

## NeuTTS (neuphonic/neutts)

- Repository: https://github.com/neuphonic/neutts. Python package `neutts` installs and imports (NeuTTSMini, NeuTTS-2E, etc.). NeuTTS Mini 1 is ~37M params / 80 MB, nine languages (English, French, German, Spanish, Portuguese, Italian, Korean, Chinese, Japanese), voice cloning and word timings.
- Blocker: the Hugging Face repositories are gated (`gated=auto` for `neuphonic/neutts-mini-1`, `neutts-2e`, `neutts-air`, `neutts-nano`, `neucodec`) and require accepting terms with an account token; there is no token/cache on this machine (offline instantiate fails with `LocalEntryNotFoundError`). The weights use the NeuTTS Open License v1.1 with commercial restrictions (not an OSI open-source licence), and there is no Indonesian language. Per the fork rule to exclude gated models and non-open licences, it was not integrated or downloaded. If those constraints change, NeuTTS Mini 1 would be a fast small TTS candidate for its nine languages.

## higurashi-ai/Haru

- Repository: https://github.com/higurashi-ai/Haru (Apache-2.0). Haru-4B is a 4B-parameter full-duplex spoken-dialogue model (10.54 GB `model.safetensors`): every 133 ms it consumes audio and emits audio + text, with nine languages (English, Spanish, Portuguese, German, French, Chinese, Japanese, Russian, Korean; no Indonesian) and voice reference conditioning.
- Trial: cloned to `<SCRATCH_VOLUME>/Projects/isocast/tools/Haru`, inspected PyTorch and MLX packages, and ran the MLX test suite on the M1 with tiny random-weight configs (no 4B checkpoint download): `uv run --project . --with pytest pytest -q tests/test_imports.py tests/test_prompt.py tests/test_audio.py tests/test_sampling.py tests/test_model.py` passed 39 tests, 3 skipped in 25.99 s. Real 4B checkpoint inference was not run (10.5 GB download on a 16 GB machine, disk budget ~20 GB, and no Indonesian/full-duplex dialogue is not the stage dubbing task). Not integrated; remains a future optional full-duplex character/voice-agent comparison if hardware and an Indonesian-capable Haru variant are available.

## Mistral / Voxtral speech models (2026-12-23)

Survey of Mistral AI's open-weight models relevant to the Speaker Stage (the older Mixtral 8x7B/8x22B models are Apache-2.0 text-only MoE models, not speech models):

- `mistralai/Voxtral-Mini-4B-Realtime-2602` (Apache-2.0): about 3.4B language model plus 970M causal audio encoder, 13 languages (English, French, Spanish, German, Russian, Chinese, Japanese, Italian, Portuguese, Dutch, Arabic, Hindi, Korean; **no Indonesian**), configurable transcription delay from 80 ms to 2.4 s. Transformers supports it from 5.2; the MLX community 4-bit conversion (`mlx-community/Voxtral-Mini-4B-Realtime-2602-4bit`) is 3.15 GB on disk.
- `mistralai/Voxtral-Mini-3B-2507` (Apache-2.0): Ministral-3B plus audio encoder, eight languages (English, French, German, Spanish, Italian, Portuguese, Dutch, Hindi; **no Indonesian**), transcription and audio understanding. MLX bf16 conversion `mlx-community/Voxtral-Mini-3B-2507-bf16` is 9.37 GB.
- `mistralai/Voxtral-Small-24B-2507` (Apache-2.0): 24B audio LLM, same eight languages; not run because its bf16 weights (~48 GB) exceed the 16 GB M1 and it lacks Indonesian.
- `mistralai/Voxtral-4B-TTS-2603`: CC-BY-NC-4.0, nine languages without Indonesian; excluded by the fork's non-commercial-weights rule.
- `mistralai/Voxtral-Mini-4B-Realtime-Arabic` (Apache-2.0): Arabic only; not relevant.

Trial setup: cloned `Blaizzy/mlx-audio` (MIT) to `<SCRATCH_VOLUME>/Projects/isocast/tools/mlx-audio` and ran it with `uv --python 3.12` (mlx-audio 0.6.13, MLX 0.33.0, torch 2.16.0, mistral-common 1.13.1); models downloaded under `<SCRATCH_VOLUME>/Projects/isocast/hf`; audio clips cut from `<SCRATCH_VOLUME>/Projects/isocast/genesis-run/audio-16k.wav` (first 8 s and 20 s English) and `samples/expected/genesis-id-dub-48k.wav` (first 10 s Indonesian). All measurements on the M1 Mac mini (16 GB):

- **Voxtral Mini 4B Realtime 4-bit**: load 13.97–14.17 s. English 8 s: 26.19 s generate (4.66 tok/s, 111 tokens, peak 5.08 GB), text `Alright, and this is me moving around while I read the first chapter.` English 20 s: 62.42 s generate (4.36 tok/s, 261 tokens, peak 5.72 GB), text `Alright, and this is me moving around while I read the first chapter of Genesis as a test of the audio functionality. So, let me just close the door. In the background so testing me` (clip ends mid-speech). Indonesian 10 s: 41.26 s wall (31.27 s internal total, 136 tokens), decoded text empty: it does not transcribe Indonesian. At 4.4–4.7 tokens/s it is about 3–4× slower than realtime on this M1 (one text token is 80 ms of audio), despite the 3-way 4-bit quantisation; the mlx-audio runtime is not yet a realtime live-caption path here.
- **Voxtral Mini 3B bf16**: load 58.56 s. English 8 s: 38.03 s on the first generate (15 tokens; cold/warmup), text `Alright, and this is me moving around while I read the first chapter`. English 20 s: 16.85 s (40 tokens, 2.38 tok/s), text `Alright, and this is me moving around while I read the first chapter of Genesis as a test of the audio functionality. So let me just close the door in the background. So testing me.` Indonesian 10 s with `language="id"`: 13.99 s (33 tokens), text `Saat ini, para peneliti telah menemukan bahwa ada sekitar 100.000 planet yang dapat dilihat di luar angkasa.` — an unrelated Indonesian sentence, confirming Indonesian is unsupported. Peak MLX memory 10.55 GB, leaving little headroom on the 16 GB machine.

Result: neither Voxtral ASR model is integrated or listed in the model pickers. Both are Apache-2.0 open weights and show useful English accuracy, but neither supports Indonesian, both are slower than the existing Whisper small.en + OPUS-MT path on this M1 (and Voxtral Mini 3B is memory-heavy), and Voxtral TTS is excluded by its CC-BY-NC-4.0 licence. Revisit if Mistral adds Indonesian, or if a native/optimised runtime (voxmlx/voxtral.c or a faster MLX path) reaches realtime on the M1. For preview use, the choices that did work are exposed instead: the app's source Filters dialog has Effect Filters → Matte → Backend (MODNet / PP-HumanSeg), Face crop → Mode (Sitting / Standing / Locked), and an Audio Filters → Subtitles microphone filter with ASR engine (Whisper / Trelis) and Translation backend (OPUS-MT / Apple Foundation Models) dropdowns; the retired sidecar web panel kept those dropdowns; current choices live in the Rune Audio Filters and `isocast speech`.

## Trelis/streaming-text-to-speech-2 (2026-12-24)

- Model: https://huggingface.co/Trelis/streaming-text-to-speech-2 (Apache-2.0, revision `66df859456e10e4a648222485090067ad0d92774`), a fine-tune of `Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice`. The repo is 3.86 GB total (3.86 GB `model.safetensors` plus config/tokenizer files; it uses the shared 682 MB `Qwen/Qwen3-TTS-Tokenizer-12Hz`, symlinked as `speech_tokenizer`). The card claims real-time clocked streaming (24 kHz mono, 80 ms / 12.5 Hz frames, 240 ms lookahead), 24 built-in non-ICL voices and 17 regional dialect tokens across English, French, German, Spanish, Portuguese, and Italian (**no Indonesian**). The config's `spk_id` table exposes 33 speaker tokens: the 24 Trelis voices plus 9 base Qwen3 Chinese voice tokens; the card's dialect table covers the six languages.
- Local runtime caveat: the model card documents streaming only through Trelis's hosted WebSocket API. The local path (`qwen-tts` 0.1.1, `transformers` 4.57.3, `torch` 2.16.0, Python 3.12 via `uv`) exposes only buffered `generate_custom_voice` / `generate_voice_clone`; there is no streamer, and `non_streaming_mode=False` only simulates streaming text input rather than streaming audio. All timings below are full-utterance buffered generation, not the hosted 80 ms stream. The hosted API was not tested (requires an API key and sending text to a third-party service).
- Trial: downloaded to `<SCRATCH_VOLUME>/Projects/isocast/models/trelis-tts-2`, loaded with `Qwen3TTSModel.from_pretrained`, and synthesized with the recommended sampling settings (`do_sample=True`, `temperature=0.88`, `top_k=50`, `repetition_penalty=1.05`, `subtalker_dosample=True`, `subtalker_temperature=0.75`, `subtalker_top_k=50`), resampled 24→48 kHz with `resample_poly` for the WAV. Outputs were checked with `whisper-cli` and `ggml-small.en-q5_1.bin`; transcripts matched the input text in every run. A 2.40 s 48 kHz sample is committed at `samples/expected/trelis-tts2-sample.wav`.
- Indonesian: rejected by the model validator (`language="Indonesian"` or `"id"` raises `ValueError: Unsupported languages`); the card lists only en/fr/de/es/pt/it.
- M1 Mac mini (16 GB) measurements:
  - **MPS fp32**: load 34.0–37.3 s (three loads). Generic `English` token: 11.82–14.14 s for 1.76–2.32 s audio (5.1–8.0× realtime), 13.91 s for 2.64 s. Regional `en-us` token: 14.22 s for 2.72 s (5.2×), 11.64 s for 2.80 s (4.2×). Peak RSS 1.7–2.1 GB.
  - **MPS bf16** (best): load 20.6–20.9 s (four loads). Generic `English`: 11.80 s for 2.16 s (5.5×), peak RSS 984 MB. With a matching regional dialect token (`language="en-us"` with speaker `en-us-female` or `en-us-male`, or `en-gb` with `en-gb-male`): 5.10–6.29 s for 1.76–2.40 s short clips (2.5–2.9× realtime), 10.42 s for 3.36 s (3.1×), 53.58 s for a 14.88 s three-verse clip (3.6×); peak RSS 956–984 MB.
  - **CPU fp32**: load 21.8 s; generic English 30.43 s for 2.32 s (13.1×); peak RSS 6.1 GB. CPU bf16 and dialect tokens were not tested.
  - The dialect token and bf16 matter: generic `English` with fp32 was roughly 2–3× slower than dialect-token bf16. Even the best configuration is 2.5–3.6× slower than realtime on this M1.
- Comparison: Trelis TTS 1 (`streaming-text-to-speech-1`) loads in 6.54 s and synthesizes 2.40 s in 10.29 s (4.3× realtime). TTS 2 loads ~3× longer (20.6–20.9 s), synthesizes the short clip in 5.79 s for 2.32 s (2.5×), and uses ~1 GB RSS. Synthesis is faster, load is slower, and both are non-realtime and lack Indonesian. ArboTTS remains the live default (255–831 ms load, 29–405 ms per clip, Indonesian).
- Decision: trialed, not integrated into `speak`, dubbing, or the pickers. It is Apache-2.0 and usable offline directly via `qwen-tts` (prefer MPS bf16 plus a matching regional dialect token), but the local path has no streaming runtime and is slower than realtime, has no Indonesian, and adds 3.86 GB of weights plus a 20+ s load. Revisit if Trelis publishes a local streaming runtime or adds Indonesian.

## Fedora x86-64 Linux trials (2026-12-24)

These trials ran on the Framework 13 Fedora 45 machine (AMD Ryzen 5 7640U, 6 cores / 12 threads, AVX-512 and AVX512-BF16, Radeon 760M RADV Vulkan, 14.9 GiB reported RAM, no CUDA). Models and tools stay outside the repository under `~/.cache/isocast/`. Runs used `systemd-run --user --scope -p MemoryMax=...` to bound memory on the 16 GB machine.

### Trelis/voice-isolator (x86-64 Linux native)

- Model: https://huggingface.co/Trelis/voice-isolator (Apache-2.0, 14.99 MB `libweya_nc.so` and 8.55 MB `voice-isolator.tar.gz`, `manifest.json` hashes verified). Requires x86-64 Linux glibc; it cannot run on the arm64 macOS M1.
- Trial: downloaded the model repository and ran `enhance.py` plus the `runtime.HushModel` streaming API with 20 ms chunks (`numpy==2.4.4`, `soundfile==0.13.1`). The 15.0 s Genesis reading clip loaded in 0.118 s and processed in 0.510 s (RTF 0.034, about 29× realtime, 79 MB RSS). The 14.46 s shared-mic conversation processed in 0.518 s (RTF 0.036). The enhanced reading transcript still read: "Alright and this is me moving around while I read the first chapter of Genesis as a test of the audio functionality. So let me just".
- Result: works well on this CPU (the card lists about 17× realtime on a single 2.6 GHz Xeon thread). It is not integrated into the native engine: it suppresses background speech/noise but does not identify speakers, and the offline example does not compensate model delay. A future optional pre-ASR filter or shared-mic enhancer is possible. No Indonesian-specific limitation applies because it is language-agnostic enhancement.

### Trelis streaming ASR, TTS, and Tiron on CPU bf16

- `Trelis/streaming-transcription-1` (2.04B, Apache-2.0): the original `load()` built a float32 model before casting and loaded a second state-dict copy, which OOM-killed the process at >9 GB on this 16 GB machine (the systemd scope protected the host). Loading now builds the model on the PyTorch meta device and assigns the bf16 safetensors weights directly (`assign=True`), then rebuilds the two non-persistent positional/RoPE buffers. Peak RSS dropped to 5.4 GB. On a 2.5 s English clip: model load 4.6 s, transcribe 2.85 s, exact text "Hello everyone, welcome to the show." M1 was 122.9 s load including first env + 1.31 s transcribe (or 85.1 s live load + 1.21–2.04 s/utterance). Load is much faster here; per-clip transcribe is about 2.2× slower than M1 MPS fp16.
- `Trelis/streaming-text-to-speech-1` (Qwen3-TTS 0.6B, Apache-2.0): CPU `bf16` works where M1 MPS fp16 produced non-finite probabilities. On "Hello everyone, welcome to the show.": bf16 load 1.5 s, synthesis 5.4 s for 2.0 s of 48 kHz audio (2.7× realtime), 3.1 GB peak RSS; fp32 load 4.5 s, synthesis 15.7 s for 2.8 s (5.6× realtime), 5.6 GB peak RSS. Multilingual Whisper transcripts matched the text for both. Still not realtime; bf16 is the better CPU setting.
- `Trelis/streaming-text-to-speech-2` (1.7B CustomVoice, Apache-2.0, trial only): loaded directly with `qwen-tts` on CPU `bf16`, speaker `en-us-female`, language `en-us`, recommended sampling settings. Load 1.44 s; synthesis 11.58 s for 3.6 s of 48 kHz audio (3.2× realtime); 5.1 GB peak RSS; Whisper transcript matched the text. M1 MPS bf16 was 20.6–20.9 s load and 2.5–3.6× realtime. Still buffered, no Indonesian, not integrated.
- `Trelis/tiron` (Apache-2.0, Whisper-large-v3 based batch diarization): CPU `bf16` on the 14.46 s two-voice fixture gave load 6.5 s, transcribe 9.5 s (1.52× realtime, `realtime_factor=1.52`), 4.3 GB peak RSS, 2 speakers and 5 segments with correct alternating attribution. M1 MPS fp16 was 36.0 s load + 36.5 s for 15.79 s (0.43× realtime). CPU bf16 is about 3.5× faster than M1 MPS at this task, but the batch command still processes the whole recording rather than one live utterance.
- `Trelis/streaming-multispeaker-transcription-1` and `Trelis/speaker-separation-1`: re-checked model cards on 2026-12-24; both publish hosted APIs and weights, with no local inference runtime code (speaker-separation also names external Nemotron-3-Diarization for voice references). Not runnable locally here and no Indonesian.

### Voxtral Mini 4B Realtime 2602 via GGUF on CPU

- Implementation: cloned https://github.com/andrijdavid/voxtral.cpp (ggml C++ runtime, MIT) and built the CPU backend with `-march=native`; downloaded `andrijdavid/Voxtral-Mini-4B-Realtime-2602-GGUF` Q4_K_M (2.90 GB). This is a new x86-64 Linux path; MLX was Apple-only and previously the M1 used the 4-bit MLX conversion.
- CPU result (8 threads, `--gpu none`): model load 2.18 s; 8.0 s English clip total 12.15 s processing (encoder 3.43 s, prefill 0.60 s, decode 4.61 s at 41.9 ms/step for 110 steps), 4.4 GB peak RSS. Text: "Alright, and this is me moving around while I read the first chapter." That matches the M1 MLX 4-bit output. It is about 1.5× slower than realtime, versus 3.3× slower on M1 MLX (26.19 s for 8 s), so it is closer but still not realtime. No Indonesian support remains.
- Vulkan result: rebuilt voxtral.cpp with `-DGGML_VULKAN=ON` (local `glslc`) and ran on the Radeon 760M RADV device. The encoder dropped to 0.64–0.79 s (versus 3.43 s CPU), but the decoder prefill segfaulted with default settings, with cooperative matrix disabled, and with graph fusion/optimization disabled. Not usable on this driver yet.
- Memory note: a 20 s clip exceeded a 5 GB systemd scope during loading/encoding; peak memory grows with the encoder graph and KV cache. The 8 s run above stayed within 5 GB.

### BreadGenie/dodo MicroMatte-v3 WebGPU

- Previously the M1 trial measured only the Deno/Python CPU reference (1.57–1.73 s/frame) and left the intended WebGPU runtime unmeasured. On this machine, Deno 2.9.8 exposes WebGPU through the Radeon 760M RADV Vulkan adapter (`AMD Radeon 760M Graphics (RADV PHOENIX)`).
- Trial: imported the dodo TypeScript source directly in Deno, initialized `MicroMatteProvider` on WebGPU with the bundled 2.6 MB FP16 manifest/weights (manifest SHA-256 verified), fed one 320×192 RGBA frame from the Genesis reading fixture, and ran 30 frames. `init` took 15.5 ms; synchronous submit + `onSubmittedWorkDone` per frame averaged 40.7 ms (p50 40.7 ms, p95 42.0 ms, 24.6 fps); queuing 30 frames in one command buffer took 18.0 ms/frame (55.6 fps). Alpha read back from the `rgba16float` output texture had mean 0.268 and 26.5% of pixels above 0.5, so the matte is non-empty. The dodo clone was patched only to allow `COPY_SRC` on the alpha texture for readback; no repository changes.
- Result: the WebGPU path is realtime on this integrated GPU (pipelined), unlike the 1.57–1.73 s/frame CPU reference. It is still not integrated into the Rust engine (would need a wgpu compute port or an external WebGPU host), and visual quality against MODNet was not compared in this run.

### Haru-4B on Linux

- Cloned https://github.com/higurashi-ai/Haru to inspect the Linux path. The repository now lists PyTorch, vLLM-Omni, llama.cpp, and MLX backends; MLX is Apple-only, while the PyTorch quick start asks for an NVIDIA GPU with about 12 GB VRAM. Haru-4B is 10.54 GB of weights and has no Indonesian. With 14.9 GiB total RAM and desktop apps running, a CPU load would exceed safe memory headroom; no NVIDIA GPU is present. Not run; remains unmeasured and excluded from the stage defaults.

### Other platform notes

- `Trelis/barge-in-detector` and duplex models target voice-agent turn-taking, not speaker-attributed transcription or Indonesian dubbing; not trialled for this stage.
- `NeuTTS` weights remain gated under a non-OSI licence with no Indonesian; `Voxtral-4B-TTS` remains CC-BY-NC-4.0 with no Indonesian. Both stay excluded.
- `Chatterbox-TTS-Indonesian` and `dodo` CPU reference were not re-measured on Fedora; they were already possible on M1 and are not part of the Fedora-only implementation list.

## Democratic AI update trials (2026-12-30)

Checked the 29 December 2026 democratic-ai updates (main `d4d30828`; 424 records; 310 before that day's pulls, 120 records added and 6 folded or removed) plus [PHALP++](https://phalp-plus-plus.github.io) ([`VaclavKnapp/PHALP-pp`](https://github.com/VaclavKnapp/PHALP-pp), arXiv 2612.04681). Trials ran on the M1 Mac mini (16 GB), macOS 27.3.1, with models, repositories, and virtual environments under `/Volumes/Scratchpad/Projects/isocast-trials-2026-12-30` outside the repository. Fixtures: the Genesis reading audio (`genesis-en-8s.wav`, `genesis-en-20s.wav`, and `genesis-en-16k.wav` at 73.51 s), `samples/shared-mic-conversation.wav` (14.46 s), and `samples/expected/genesis-1-1-id.wav` (4.08 s Indonesian synthetic speech). None of the models is integrated; the defaults stay unchanged.

### Speech recognition (English and Indonesian)

#### Peel Listen 1 (BananaPeelLabs/peel-listen-1)

- Licence and format: Apache-2.0, English only, 46 MB 4-bit and 71 MB 8-bit sherpa-onnx Zipformer transducer. The trial used the 71 MB version with `sherpa-onnx`, `soundfile`, `numpy`, and `huggingface_hub`.
- Measured: warm load 1.34 s; 8 s clip 0.21 s (38× realtime), first 8 s call in a fresh process 0.54 s, 20 s 1.35 s (14.8×), 73.51 s 6.67 s (11.0×), shared-mic 14.46 s 0.55 s (26.4×); RSS 382–619 MB. The first download took 14.4 s (cold load 8.55 s).
- Text: matches the Genesis reading on the 8 s, 20 s, and full clips, including punctuation. Shared-mic text reads "Hello everyone, welcome to the show. Thanks for having me today. Today we are testing shirt microphone captains. Each caption should match its speaker. Let us check that every voice is recognized." (small errors on "shared microphone captions").
- Decision: strong English-only live ASR candidate with no Indonesian support; sherpa-onnx is not linked by Isocast, so it is not integrated.

#### TinyASR (TelegramMessenger/TinyASR; github.com/dkaraush/tinyasr)

- Licence and format: Apache-2.0 in the repository `LICENSE`, `Cargo.toml`, and HF card; the democratic-ai record dated 2026-12-29 has `license: gpl-3.0`, which is a catalogue error to correct. No dependencies; Rust library with INT4 language packs (about 37 MB per pack, 75 languages). Trial used `en-es-it-pt.tzf` and `id-ms.tzf` with the 2.2 MB Silero VAD model; an example binary was built in the scratch clone.
- Measured: load 0.13–0.49 s. English 8 s: 0.145 s at 4 threads / beam 4 (55× realtime), 0.362 s at 1 thread (22×), 0.135 s at beam 1 (59×); 20 s 0.426 s (47×); 73.51 s 1.382 s (53×); shared-mic 14.46 s 0.195 s (74×), RSS not recorded separately (low). Indonesian 4.08 s: 0.088 s at beam 4 (46×), 0.151 s at beam 1 (27×).
- Text: full Genesis transcript is complete and accurate with punctuation. Shared-mic has errors: "Thanks for having me today. The Dewey Arta sting shirt microphone jump the ones. Each catch-on should match its picker. Let us check that every voice is recognized." Indonesian 4.08 s output at beam 4 is "Ketika Allah menciptakan langit dan bumi," (it drops the opening "Pada mulanya,"); beam 1 gives "Pada melangah, ketika Allah menciptakan langit dan bumi."
- Decision: very fast and tiny, and the only new open-weight ASR here with both English and Indonesian. It is a candidate for an experimental live ASR option, but it needs a new Rust runtime and better Indonesian/shared-mic accuracy checks; not integrated.

#### Kirinki-Global and Kirinki-110M (FeanorLabs)

- Licence and format: Kirinki-Global is Apache-2.0, 135 MB Core ML, 12 languages (no Indonesian). Kirinki-110M is CC-BY-4.0 (ASR) plus Apache-2.0 (Edit-14M, ITN), 77.5 MB Core ML, English only. Both ran through the Python Core ML SDK (`kirinki[coreml]`) on Python 3.12.
- Measured: constructors 1.31 s (Global) and 0.21 s (110M); transcribe times exclude model load. Kirinki-Global: 8 s 0.875 s (first call, 9.6× realtime), 20 s 0.902 s (22.4×), 73.51 s 2.37 s (31.7×), shared-mic 14.46 s 0.352 s (41.8×); RSS 242 MB. Kirinki-110M: 8 s 0.09 s (95×), 20 s 0.111 s (190×), 73.51 s 0.521 s (146×), shared-mic 14.46 s 0.226 s (73×); RSS 323 MB.
- Text: both match the Genesis reading with minor errors. Global's full clip has "So, testing means." and "we'll see what it comes up with." with a comma pause; shared-mic text matches nearly exactly. 110M has "sepparated" and "f face", and shared-mic has "Today we are at the sting sharp microphone captions. Each caption should match its speaker."
- Decision: very fast on Apple silicon; Global is the strongest English result here and has 11 more languages, but no Indonesian; the Core ML SDK is Apple-only. Not integrated.

#### Whistle (Cactus-Compute/whistle)

- Licence and format: Apache-2.0, 16.9 MB, 7 languages (English, German, French, Spanish, Italian, Dutch, Polish; no Indonesian), Cactus runtime with a macOS ARM64 build and Python package.
- Measured: import 0.19 s; warm first call 0.68 s for 8 s (including model initialisation); 20 s 0.256 s (78× realtime), 73.51 s 2.309 s (31.8×), shared-mic 14.46 s 0.310 s (46.6×); RSS 168 MB. The first-ever call took 10.39 s including engine and weight download.
- Text: mostly accurate on Genesis ("Sir, in the beginning when God created..." is wrong); shared-mic text is poor: "Thanks for having me to day. The day we are the sting shaped microphone chaplains. Each catch and should match it, Speaker."
- Decision: tiny and fast, no Indonesian; not integrated.

#### Odesa-1 Mini (SperoAI/odesa-1-mini)

- Licence and format: Apache-2.0, 2.04B parameters, 3.8 GiB BF16, English only. Trial used `transformers` 5.27.1 on MPS with `Qwen3ASRForConditionalGeneration`. Odesa-1 Fast (53 GB, Apache-2.0) was not downloaded; Odesa-1 Pro is CC-BY-NC-4.0 and excluded.
- Measured: load 23.6–26.1 s; 8 s 14.06 s first call (0.57× realtime, MPS warm-up), 20 s 10.17 s (1.97×), 73.51 s 48.03 s (1.53×), shared-mic 14.46 s 9.05 s (1.6×). Reported host RSS 541 MB (MPS weights are not counted in `ru_maxrss`).
- Text: accurate on all Genesis clips and shared-mic ("Thanks for having me today. Today we are testing shark microphone captains." has one error). The generic processor decode included the prompt tokens; the spoken transcript itself matches the reference.
- Decision: good English accuracy, but a 24 s load and only about 1.5–2× realtime on M1 make it unsuitable for live captions; no Indonesian; not integrated.

#### Blocked ASR records

- `d-s-b/cohere-nano-redux-1.58bit` (Apache-2.0, 167 MiB ternary weights, 14 languages, no Indonesian): the HF repository contains only `README.md`, `cohere-nano-redux.bin`, and `overnight_summary.json`. The README's engine source links point to local `file:///Users/...` paths; no runtime source or binary was published in the repo or found in a GitHub repository search. Not run.
- `ampixa/sanoasr` (Apache-2.0, 2.6 MB and 6.7 MB, English only): no published `ratna-rt` package or source was found; the repository ships `.rtw` runtime weights for the browser demo and a PyTorch icefall checkpoint pinned to icefall commit `f3353b77`. Not trialled; the card also states audiobook English only, no punctuation or capitals.
- `dots-studio/dots.scribe-mini` (Apache-2.0, 2.35B, 4.70 GB BF16): installed `dots.scribe[mini]` from the pinned commit with `numba>=0.62` and `llvmlite>=0.45` to override an old llvmlite pin. The CPU FP32 path was stopped after 4 min at about 8.5% CPU and 83 MB RSS without completing a 5 s clip. A patched MPS BF16 run (same prompts, time markers, and grammar processors) loaded in 27.6–29.7 s: 5 s shared-mic slice 32.35 s (0.15× realtime) with 2 speakers and correct labels ("Hello everyone, welcome to the show." -> speaker_0, "Thanks for having me today." -> speaker_1); shared-mic 14.46 s 62.9 s (0.23×) with correctly alternating speaker_0/speaker_1 labels but "shared microphone captions" became "microphone jections"/"jecton"; Indonesian 4.08 s 19.92 s (0.20×) produced "Pada malangnya, ketika alaf menciptakan langit dan bumi." Host RSS 753 MB (BF16 weights partly in unified memory). Speaker-attributed ASR works, but it is 4–6× slower than realtime on M1, the card targets Mandarin and English meetings, and Indonesian is not usable. Not integrated.

### Text-to-speech

#### Inflect v3 Mini, Micro, and Atom (owensong)

- Licence and format: Apache-2.0, English only, six voices, native 24 kHz; CPU PyTorch runtime uses 2 threads. Downloaded all three model packages (Mini 250 MB, Micro 60 MB, Atom 16 MB) and verified their manifests. Measured on the sentence "Hello everyone, welcome to the show. Thank you for joining us today."
- Inflect Mini (34.31M parameters): load 25.83 s; synthesis 9.22 s first call and 4.18 s warm for 4.75 s of PCM16 audio (about 0.88× realtime, slightly slower than realtime); RSS 936 MB.
- Inflect Micro (11.79M): load 9.06 s; synthesis 0.33 s first call and 0.30 s warm for 4.28 s of PCM16 audio (14× realtime); RSS 667 MB.
- Inflect Atom (157K): CLI end-to-end 6.56–7.17 s (process start, manifest verification, frontend, and synthesis) for 5.04 s of 24 kHz float audio (120,900 frames); frontend work dominates the small synthesis core.
- Text: Whisper `small.en` transcripts of all three outputs matched the input sentence exactly. Output quality was not listening-tested. No Indonesian; not integrated. Micro is the interesting result for English-only dubbing or preview use if an embedded CPU runtime is wanted later.

### Speech enhancement

#### Inworld Voice Isolator v1.5 (inworld/voice-isolator-v1.5)

- Licence and format: Apache-2.0, offline 131M-parameter model (64M speech network) and 58M realtime model, 48 kHz mono, `inworld-voice-isolation` 1.5.0 with PyTorch 2.16.0. The package selects MPS on this Mac.
- Measured on MPS: load 16.2 s; 8 s clip 13.07 s (0.61× realtime), 20 s 31.57 s (0.63×), 73.51 s 135.53 s (0.54×), shared-mic 14.46 s 33.91 s (0.43×); streaming mode with 20 ms look-ahead 8 s 14.16 s (0.57×); RSS 1.61 GB. CPU override: load 3.27 s, 8 s 46.21 s (0.17× realtime), RSS 3.12 GB.
- Quality check: Whisper `small.en` transcripts of the isolated 20 s and shared-mic clips match the original transcripts; output duration is preserved. Listening quality was not evaluated.
- Decision: removes noise and music, but on M1 it is 1.6–2.3× slower than realtime on MPS and about 6× slower on CPU. It is an offline cleanup candidate only, not a live pre-ASR filter; not integrated. No Indonesian-specific limitation applies because the model is language-agnostic.

### Talking-head avatar

#### ampixa/talkinghead

- Licence and format: Apache-2.0, about 169 MB per platform, built for Nepali and English, Core ML on Apple silicon; Python package installed on Python 3.11 (the package README says M1 install had not been tested). Trial rendered `samples/avatar.jpeg` with the 2 s and 4 s English Genesis clips.
- Measured on M1: cold init 24.47 s (downloads and bundle setup), warm init 5.81 s; 2 s clip (50 frames) 108.44 s on the first render and 40.77 s warm; 4 s clip (100 frames) 24.26 s warm (about 4.1 fps, 6.1× slower than realtime); host RSS 571 MB. Output is 570×570, 25 fps MP4 (2.0 s and 4.0 s).
- Decision: works on M1 with Core ML, but it is far below realtime (the card's 25–27 fps is for M3 Pro/M4 Pro), has no Indonesian, and animating a fallback avatar is not a current Isocast feature. Not integrated.

### Tracking

#### PHALP++ (Remembering Faces for Long-Range Human Tracking)

- Code: MIT for PHALP++ and the modified PHALP copy, CLIP-ReID and OpenAI CLIP code MIT; `phalppp/phalp/external/deep_sort_` is derived from GPL-3.0 deep_sort. Repo: https://github.com/VaclavKnapp/PHALP-pp; paper: https://arxiv.org/abs/2612.04681; project page: https://phalp-plus-plus.github.io.
- Released configuration components and terms: YOLO11x-seg detector (AGPL-3.0; alternative `detector.name=vitdet_h` uses Apache-2.0 detectron2); InsightFace antelopev2 face detection and landmarks (pretrained models are non-commercial research only); AdaFace IR-101 WebFace12M face recogniser (non-commercial research); CLIP-ReID ViT-B/16 SIE+OLP MSMT17 body features (non-commercial research); SMPL neutral body model (licence-gated registration at https://smpl.is.tue.mpg.de, non-commercial research only, never downloaded automatically); PHALP/HMAR checkpoints and 3D assets from the PHALP authors (trained on third-party datasets); PHALP++ memory reader `bank_attn.pt` (373 KB) and `appe_pca_clipreid.npz` (project weights trained on research-restricted benchmark clips); OpenAI CLIP ViT-B/16 (MIT); TransNetV2 shot detector (MIT, bundled in `transnetv2-pytorch`).
- Not downloaded or run: AGENTS.md excludes non-commercial weights and gated models, and the released configuration needs both (InsightFace, AdaFace, CLIP-ReID, SMPL) in addition to AGPL YOLO. The repository is tested on Linux with CUDA and `torch==2.8.0`; there is no MPS path, and the configuration runs an offline first pass over all frames for shot boundaries plus SMPL 3D pose tracking. That is a poor fit for Isocast's live 2D Face Video/Face Crop path even before licensing, and full downloads would be several GB.
- Usable ideas only: TransNetV2 shot detection is MIT and could be trialled separately for edited-video clips; the quality-aware face/body memory and shot-aware re-identification ideas could be prototyped with permissive components already available or independently licensed (YuNet for faces, CLIP ViT-B/16 for appearance, a permissive detector and a permissive body model or face-only memory). No PHALP++ model or code is integrated.

### Reviewed and not trialled (licence, language, size, or task)

- `software-mansion/Reverb-TTS`: CC-BY-NC-4.0 non-commercial weights and no Indonesian; excluded by the fork's open-weight policy.
- `software-mansion/versorMT-EU10`: 45M translation model for 10 European languages (no Indonesian), Software Mansion AI Licence classified use-restricted; outside the Indonesian id↔en scope (already noted as out of scope in democratic-lingual).
- `meituan-longcat/LongCat-AudioDiT2-AR-2.5B` and `NAR-3.5B`: MIT, Chinese and English only, 23.8 GB and 30.7 GB repositories (two variants each); the examples use CUDA and the single checkpoint is far beyond comfortable 16 GB M1 headroom; no Indonesian. Not downloaded.
- `ZONOS3-Small` (Zyphra): Apache-2.0 but the catalogue records a 500 GB weight footprint (61B parameter audio-language model); not feasible on the 16 GB M1.
- `AmphionLive-1.0-0.6B` / `1.7B` / `4B` / `9B`, `AmphionLive-1.0-Talker`, `AmphionLive-VoiceControl-9B`: Apache-2.0 full-duplex spoken dialogue agents and harness (Qwen3 backbone, 80 ms audio frames, tool use); the 0.6B card says GPU only and larger sizes need an NVIDIA server or Mac MLX setup. They target live conversational agents, not Isocast's caption/translation/dubbing stages, and no Indonesian is stated. Not trialled.
- `clxudfast/open-cuddle-4b`: Apache-2.0 English-only full-duplex research preview fine-tuned from Haru-4B; same category as Haru-4B (already trialled and rejected: no Indonesian, full-duplex dialogue). Not trialled.
- Ampixa Nepali/Nepal-language speech models (`tiny-swar`, `voxcpm2-nepali`, `dua`, `audio8-nepali`, `khatratts`, `khatraasr`, `news-tts`, `bantawa-tts`, `dhimal-tts`, `gurung-tts`, `limbu-tts`, `rani-asr`, `ratna-asr`, `jyoti` speech codec): wrong language for the Indonesian/English stage, and some are non-commercial, use-restricted, or gated.
- Kyutai AURA, CADRE, MIRAGE, DSWM, SCWM, VWM, and REKI families: audio-driven avatars, video autoencoders, video understanding, world models, and robot control; AURA 5B and MIRAGE LFM variants are use-restricted, most others are CC-BY-NC or CC-BY-NC-SA non-commercial, and they do not fit live capture or the effects pipeline. Not trialled.
- `dots-studio/dots.scribe` (30B, 63 GB), `SperoAI/odesa-1-fast` (53 GB), and `SperoAI/odesa-1-pro` (CC-BY-NC-4.0): too large, non-commercial, or both; only dots.scribe-mini and Odesa-1 Mini were trialled.
- The 2026-12-29 Trelis records (`streaming-transcription-1`, `streaming-text-to-speech-1`/`-1-en`/`-2`, `streaming-multispeaker-transcription-1`, `speaker-separation-1`, `tiron`): already trialled in the 2026-12-23/24 sections above; not re-run.
- Non-speech records added in the same update (VLMs, OCR, document/image/3D generation, decision, tabular, reward, and tool-guard models such as Ant Ling, `Muse Glimmer 1.5`, `DeepSeek V4.1 Flash 1214`, `GLM-5.4`, `NemoChonk`, `Clef 2`, `Granite Docling V2`, `Dust`, `FLiTo`, `WEMM-Ecom`, `Ling-3.3-flash`, `Agent-Venus`, `FineRich`, `Uni-Merge`, `Alderson`, and `Thinkcat`): not applicable to Isocast's capture, speech, or effects paths; not trialled.

### Result

No new catalogue model is integrated. The defaults stay unchanged: native Whisper + OPUS-MT + ArboTTS + ECAPA + MODNet/PP-HumanSeg. The useful new findings are TinyASR (Apache-2.0, 37 MB per language pack, English and Indonesian, 47–55× realtime on M1; catalogue licence field needs correction to Apache-2.0), Peel Listen 1 and Kirinki (fast English-only ASR), Inflect Micro (English-only TTS at 14× realtime), and Inworld Voice Isolator (works on Mac but not realtime). dots.scribe-mini shows correct speaker-attributed English transcription, at 4–6× slower than realtime. PHALP++ cannot be used under the fork's open-weight and no-gated-model rules without replacing its non-commercial face/body weights and the gated SMPL model.

# Trelis models and shared-microphone diarization

This folder documents the evaluation of Trelis open-weight models on the target M1 Mac mini and the integration chosen for live shared-microphone diarization. All chosen pieces are open-weight/open-source: Trelis Tiron and the Trelis harness are Apache-2.0, SpeechBrain ECAPA-VoxCeleb is Apache-2.0, and ArboTTS (Nina/Omar) remains the Indonesian dubbing engine.

## Implemented

### Live shared-mic diarization (ECAPA online clustering)

`LiveSharedMicCaptioner` taps one shared audio source and processes each VAD utterance through:

1. `SpeechSpeakerEmbedder`: SpeechBrain `speechbrain/spkrec-ecapa-voxceleb` (the same ECAPA embedder the Trelis Tiron harness uses for cross-window speaker linking), on 16 kHz mono clips. Measured on the fixture: warm embedding 27–181 ms per utterance; same-voice cosine similarity 0.65–0.94 and cross-voice 0.07–0.21.
2. `OnlineSpeakerDiarizer`: normalized online cosine clustering with threshold 0.45 (config `shared_mic.threshold`); the first distinct voice creates Speaker A, the next Speaker B (or more configured slots), and centroids update with each matching utterance. Slots stay consistent across turns.
3. Shared warm Whisper server + OPUS-MT translator + per-speaker ArboTTS dubbing voices (`dub-a` Nina, `dub-b` Omar) and `StageController.set_active_speaker` for active-speaker dimming.

Config lives in `examples/speaker-stage/shared-mic-toggles.json` (`shared_mic` object, no per-source `live` list). Speaker identities are assigned in order first heard; reference-voice enrollment is not implemented yet. Partial interim captions are disabled for shared-mic mode.

Measured release run (15 s, `shared-mic.toml`, synthetic two-voice Nina/Omar conversation; `samples/shared-mic-conversation.wav`): ready `whisper=1247ms translator=6785ms speakers=2 diarizer=ecapa load=637ms threshold=0.45`; 8 utterances across both voices consistently assigned to two speaker slots (embed 27–146 ms, ASR 784–965 ms, MT 226–364 ms, ArboTTS 80–139 ms warm); active speaker toggled between slots; `[active] speaker=none` and captions cleared on stop; 450 frames/file, 0 dropped frames, 0 audio dropouts. A 17 s run with `dubbing` and `dub_replaces_original` on recorded 510 frames with 0 drops/0 dropouts; recorded program audio matched the generated dub clips at normalized correlations 0.886, 0.903, 0.980, 0.978, 0.816 (full-length clips at 2.47/5.13/8.17/11.00/13.93 s) while the original shared-mic track was muted. See `samples/expected/live-pipeline.md` and `samples/expected/shared-mic-a.jpg` / `shared-mic-b.jpg`.

### Trelis Tiron batch diarization

`Trelis/tiron` (Apache-2.0, 3.09 GB `model.safetensors`) is a Whisper-large-v3 checkpoint with inline `<|speaker1|>`…`<|speaker8|>` and timestamp tokens. The reference harness is pinned in `sidecar/pyproject.toml` / `uv.lock` at commit `d249c5a81fc6e0f1ecd34fd30cf2519f06fe671c` (`TrelisResearch/tiron`), including ECAPA cross-window speaker linking and grammar-constrained decoding.

```sh
isocast-sidecar diarize <SCRATCH_VOLUME>/Projects/isocast/tiron-test/shared-mic.wav \
  --model <SCRATCH_VOLUME>/Projects/isocast/models/tiron \
  --device mps --language en --out diarized.json
```

Measured on the M1 Mac mini (16 GB), MPS fp16, default grammar-constrained decoding, 15.79 s two-voice mix: model load 36.0 s, transcription 36.5 s (0.43× realtime), 2 speakers (`SPEAKER_00`, `SPEAKER_01`), 7 segments with alternating speaker attribution correct (for example `[2.85-4.13] SPEAKER_01: Thanks for having me.`, `[6.33-9.13] SPEAKER_00: Today we are testing ... microphone ...`). It is too slow on this M1 for per-utterance live captions, so live diarization uses the ECAPA online path above; Tiron is available as a batch/whole-meeting diarization command and comparison backend.

## Streaming transcription (Trelis/streaming-transcription-1)

- Model: Apache-2.0, 20 languages **including Indonesian**, 480 ms block-causal Qwen3-ASR (2.04B params; ~4.4 GiB safetensors downloaded to `<SCRATCH_VOLUME>/Projects/isocast/models/trelis-asr`).
- Implementation: vendored `trelis_streaming.py` from `huggingface/open_asr_leaderboard` (Apache-2.0, see `LICENSE-open_asr_leaderboard`) and persistent `trelis_asr_service.py` via uv with `transformers==5.27.1`. Sidecar commands:
  - `isocast-sidecar transcribe <file> --backend trelis [--language en|id] [--device mps] [--dtype fp16]` (also `--backend whisper`).
  - `isocast-sidecar stage ... --live --asr-engine trelis` opts the live captioners into this backend.
- Measured on M1: `transcribe a1.wav --backend trelis` (2.5 s clip, English) gave exact text "Hello everyone, welcome to the show." with helper/model load 122.9 s (first uv env plus model load), transcribe 1.31 s; Whisper backend on the same clip load 1.25 s + transcribe 0.49 s. A 7 s live `floating.toml` run with `--live --asr-engine trelis` loaded in 85.1 s, then transcribed 5 utterances in 1.21–2.04 s (MT 194–377 ms), published the correct English/Indonesian pairs, and recorded 210 frames/file with 0 drops and 0 audio dropouts. Too slow to replace Whisper as the default live path, but implemented and verified as an optional 20-language ASR (including Indonesian) backend. On Fedora CPU bf16 (2026-12-24): load 4.6 s, transcribe 2.85 s on the same 2.5 s clip, 5.4 GB peak RSS, exact text. Load is much faster; per-clip transcribe is slower than M1 MPS.

## Streaming TTS (Trelis/streaming-text-to-speech-1)

- Model: Apache-2.0, Qwen3-TTS 12 Hz 0.6B fine-tune (1.83 GB safetensors) plus 17 bundled reference voices in 6 languages (en, fr, de, es, pt, it; **no Indonesian**) and paired `Qwen/Qwen3-TTS-Tokenizer-12Hz` (682 MB, symlinked as `speech_tokenizer`).
- Implementation: `trelis_tts_service.py` runs via uv with `qwen-tts` and loads the Trelis weights through `Qwen3TTSModel.from_pretrained` (MPS fp32 or CPU), using `generate_voice_clone` with a bundled catalog voice. Sidecar command `isocast-sidecar speak TEXT --voice en-us-female --language en --out file.wav` (optional `--dub-engine trelis` for supported target languages; Indonesian target is rejected).
- Measured on M1 with `speak`: model load 6.54 s, synthesis 10.29 s for 2.40 s of 48 kHz audio (`samples/expected/trelis-tts-sample.wav`); direct generation tests ranged 13.2 s MPS fp32 / 30.0 s CPU fp32 for 2.7–5.4 s clips. MPS fp16 produced non-finite probabilities. Useful only as an optional offline/English-or-European TTS path on this M1; ArboTTS remains the Indonesian live dubbing engine.

## Fedora x86-64 Linux measurements (2026-12-24)

Framework 13 Fedora 45 (AMD Ryzen 5 7640U, 6 cores / 12 threads, AVX-512 and AVX512-BF16, Radeon 760M RADV Vulkan, 14.9 GiB reported RAM, no CUDA):

- `streaming-transcription-1`: CPU bf16 load 4.6 s, transcribe 2.85 s on a 2.5 s English clip, 5.4 GB peak RSS, exact text. `load()` now builds the model on the meta device and assigns bf16 weights directly, then rebuilds the non-persistent positional/RoPE buffers, avoiding the previous >9 GB load OOM on 16 GB machines. CPU `auto` dtype selects bf16; MPS stays fp16.
- `streaming-text-to-speech-1`: CPU bf16 load 1.5 s, synthesis 5.4 s for 2.0 s of 48 kHz audio (2.7× realtime), 3.1 GB peak RSS; CPU fp32 load 4.5 s, 15.7 s for 2.8 s (5.6× realtime), 5.6 GB peak. Whisper transcripts matched the text. Still not realtime; bf16 works on CPU where M1 MPS fp16 was unstable.
- `streaming-text-to-speech-2` (trial only): CPU bf16 load 1.44 s, synthesis 11.58 s for 3.6 s (3.2× realtime), 5.1 GB peak; transcript matched. Still buffered and no Indonesian.
- `Trelis/tiron`: CPU bf16 load 6.5 s, transcribe 9.5 s for the 14.46 s shared-mic fixture (1.52× realtime), 4.3 GB peak, 2 speakers and 5 segments with correct alternating attribution. This is about 3.5× faster than M1 MPS fp16 (36.0 s load + 36.5 s, 0.43× realtime); it remains a batch command.
- `Trelis/voice-isolator`: the x86-64 Linux ELF runs here. Load 0.118 s, 15.0 s reading processed in 0.510 s (RTF 0.034, ~29× realtime, 79 MB RSS); 14.46 s shared-mic clip RTF 0.036; Whisper transcript of the enhanced reading remained accurate. Not integrated into the sidecar; it is language-agnostic enhancement and does not identify speakers. See `../../docs/model-trials.md` for the trial.
- `streaming-multispeaker-transcription-1` and `speaker-separation-1`: model cards still publish hosted APIs and weights without local inference code on 2026-12-24.

## Reviewed, not integrated

| Model | License / size | Why not integrated now |
| --- | --- | --- |
| `Trelis/streaming-multispeaker-transcription-1` | Apache-2.0, 4.08 GB `model.safetensors` + 47.8 MB FDDT modules | Strong 480 ms streaming diarization, but only hosted-API docs/weights are published; local FDDT inference modules/config are not shipped as runnable code, and the card lists en/es/pt/fr/de/ar/hi/ja/zh (no Indonesian). |
| `Trelis/speaker-separation-1` | Apache-2.0, 48 kHz separation, 9 languages | Custom `FastDialogueSidonV3` architecture with no published local inference runtime; languages exclude Indonesian. |
| `Trelis/voice-isolator` | Apache-2.0, 23.6 MB | Tested on Framework 13 Fedora x86-64: load 0.118 s, RTF 0.034 (~29× realtime), 79 MB RSS; the ELF cannot run on arm64 macOS. Not integrated yet: it suppresses background speech/noise rather than separating speakers, and the offline example does not compensate model delay. |
| `Trelis/barge-in-detector`, `duplex-*` | Apache-2.0 or research | Voice-agent barge-in / duplex dialogue models; not speaker-attributed transcription or Indonesian dubbing for the stage. |
| `Trelis/streaming-text-to-speech-2` | Apache-2.0, 1.7B Qwen3-TTS CustomVoice fine-tune; 3.86 GB + 682 MB tokenizer; 6 languages, no Indonesian | Trialled; the local `qwen-tts` path is buffered (no local streaming runtime; the card's 80 ms streaming is hosted API only) and on M1 the best MPS bf16 + matching dialect token run loaded in 20.6–20.9 s and took 5.10–6.29 s for 1.76–2.40 s clips (2.5–2.9× realtime; 53.58 s for 14.88 s). Full measurements in `docs/model-trials.md`. |

Other trials (dodo, NeuTTS, Haru, and Trelis streaming TTS 2 measurements) are recorded in `docs/model-trials.md`.

Model files and caches live outside the repo under `<SCRATCH_VOLUME>/Projects/isocast/models/` (`tiron` 2.9 GiB, `ecapa`, `arbotts`); `ISOCAST_TIRON_MODEL` and `ISOCAST_ECAPA_MODEL` override their locations.

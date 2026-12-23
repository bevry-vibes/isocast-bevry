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

## Reviewed, not integrated

| Model | License / size | Why not integrated now |
| --- | --- | --- |
| `Trelis/streaming-multispeaker-transcription-1` | Apache-2.0, 4.08 GB `model.safetensors` + 47.8 MB FDDT modules | Strong 480 ms streaming diarization, but only hosted-API docs/weights are published; local FDDT inference modules/config are not shipped as runnable code, and the card lists en/es/pt/fr/de/ar/hi/ja/zh (no Indonesian). |
| `Trelis/speaker-separation-1` | Apache-2.0, 48 kHz separation, 9 languages | Custom `FastDialogueSidonV3` architecture with no published local inference runtime; languages exclude Indonesian. |
| `Trelis/streaming-transcription-1` | Apache-2.0, Qwen3-ASR, includes Indonesian | Viable future streaming ASR comparison; current Whisper small.en + OPUS-MT already meets live latency and is the default. |
| `Trelis/streaming-text-to-speech-1` | Apache-2.0, Qwen3-TTS 0.6B, voice catalog six languages | Voice catalog does not include Indonesian; ArboTTS Nina/Omar remains the Indonesian live dubbing engine. |
| `Trelis/voice-isolator`, `barge-in-detector`, `duplex-*` | Apache-2.0 or research | Voice isolation/barge-in/duplex voice-agent models, not speaker-attributed transcription for this stage. |

Model files and caches live outside the repo under `<SCRATCH_VOLUME>/Projects/isocast/models/` (`tiron` 2.9 GiB, `ecapa`, `arbotts`); `ISOCAST_TIRON_MODEL` and `ISOCAST_ECAPA_MODEL` override their locations.

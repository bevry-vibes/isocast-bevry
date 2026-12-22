# Isocast sidecar

Local open-weight captions, translation, and caption playback for the Isocast Speaker Stage. The sidecar does not send audio or text to a network service. It keeps model files and extracted audio outside the repository.

## Requirements

- `whisper-cli` from whisper.cpp (MIT) on `PATH`.
- The Whisper model `ggml-small.en-q5_1.bin` from https://huggingface.co/ggerganov/whisper.cpp. This machine keeps it at `<SCRATCH_VOLUME>/Projects/isocast/models/whisper/ggml-small.en-q5_1.bin`.
- `avconvert` and `afconvert` from macOS for video audio extraction.
- Python 3.12 through `uv`. The local translation model is `Helsinki-NLP/opus-mt-en-id` or `Helsinki-NLP/opus-mt-id-en` (Apache-2.0, about 300 MB). Set `HF_HOME=<SCRATCH_VOLUME>/Projects/isocast/hf` to keep the Hugging Face cache on <SCRATCH_VOLUME>.

## Commands

```sh
export HF_HOME=<SCRATCH_VOLUME>/Projects/isocast/hf
uv run isocast-sidecar captions samples/genesis-reading-720p.m4v \
  --work <SCRATCH_VOLUME>/Projects/isocast/genesis-run \
  --out samples/expected/genesis-captions.json --target-lang id --print
```

The command extracts 16 kHz mono audio, transcribes it with Whisper, translates each segment with OPUS-MT, and writes a JSON document with `start`, `end`, `text`, and `translation` fields.

Pass `--translator foundation` to use on-device Apple Foundation Models instead of OPUS-MT (macOS 26+ with Apple Intelligence; see [apple/README.md](apple/README.md)). To translate an existing captions file without rerunning Whisper:

```sh
uv run isocast-sidecar translate samples/expected/genesis-captions.json \
  --out /tmp/genesis-foundation.json --backend foundation \
  --work <SCRATCH_VOLUME>/Projects/isocast/experiments/apple/work
```

To show the captions in Isocast, use a scene with text items bound to `caption.en` and `caption.id`, then run the playback against the engine socket:

```sh
export ISOCAST_SOCKET=/path/to/engine.sock
uv run isocast-sidecar play samples/expected/genesis-captions.json --offset 0
```

Pass `--isocast /Users/balupton/.cargo/target/debug/isocast` when testing a development engine. Playback starts at the captions file's first timestamp relative to the command start. Align it with the Isocast media scene switch for a live run.

To run the floating Speaker Stage panel with all live toggles, use `stage`:

```sh
uv run isocast-sidecar stage ../examples/speaker-stage/floating-toggles.json --isocast /Users/balupton/.cargo/target/debug/isocast --port 8787
```

The panel is served at `http://127.0.0.1:8787/` and keeps face fallback, filter toggles, subtitle visibility, and dubbing routing in sync. For the two-speaker setup, pass `../examples/speaker-stage/multi-toggles.json` instead; it exposes separate floating-circle and avatar-fallback toggles for speakers A and B plus shared filter, caption, and dubbing toggles. To show the avatar when a face is lost without the panel, start the fallback watcher with the sample rules:

```sh
uv run isocast-sidecar fallback ../examples/speaker-stage/fallback.json --isocast /Users/balupton/.cargo/target/debug/isocast
```

The watcher reads `stage.face.<source>.found` and applies a live setup patch to swap the source with its centered avatar item.

## Dubbing

`scripts/render_chatterbox.py` renders the Indonesian verse translations with the cached Apache-2.0 `grandhigh/Chatterbox-TTS-Indonesian` model. Use a Python environment that has `chatterbox-tts` 0.1.x and `safetensors`; this machine uses `<SCRATCH_VOLUME>/Cache/sumba-tts/chatterbox-venv/bin/python`. Output WAV files go under `<SCRATCH_VOLUME>/Projects/isocast/dub/`; the first verse clip is copied to `samples/expected/genesis-1-1-id.wav` and the full assembled track to `samples/expected/genesis-id-dub.wav`.

Measured on the M1 Mac mini on 2026-12-23 with CPU inference: model load 48.2 s; five verses rendered 4.08, 6.80, 4.28, 5.08, and 7.04 s of audio in 31.1, 43.7, 26.5, 29.4, and 41.1 s; full run 219.9 s for a 63.4 s 24 kHz mono track (`genesis-id-dub.wav`). This is too slow for live dubbing and is useful for offline or post-production dubbing only until benchmarked otherwise.

## Measured on the M1 Mac mini (2026-12-23)

The first full run on `samples/genesis-reading-720p.m4v` (73.5 s) produced 13 segments in 28.16 s total: 5.14 s for Whisper `small.en-q5_1` with Metal and 8.04 s for OPUS-MT `en->id` including model load. The transcript contains the spoken Genesis 1:1-5 text plus the intro and outro speech. This is an offline measurement, not a live streaming latency measurement.

The optional Apple Foundation Models translator took 19.48 s for the same 13 segments through `translate --backend foundation`, including about 3.5 s of first-request model load. Its translations were cleaner on the Genesis verses, but it is slower and not open-weight; see [apple/README.md](apple/README.md).

The capture, translation, and caption pipeline is still offline/file-based. A native live PCM tap and live microphone captioning are not built yet.

## Licence

The sidecar source is part of this fork and uses RPL-1.5. Whisper and whisper.cpp are MIT. The OPUS-MT models are Apache-2.0.

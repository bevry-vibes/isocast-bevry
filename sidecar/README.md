# Isocast sidecar

Local open-weight captions, translation, and caption playback for the Isocast Speaker Stage. The sidecar does not send audio or text to a network service. It keeps model files and extracted audio outside the repository.

## Requirements

- `whisper-cli` and `whisper-server` from whisper.cpp (MIT) on `PATH`.
- The Whisper model `ggml-small.en-q5_1.bin` from https://huggingface.co/ggerganov/whisper.cpp. This machine keeps it at `<SCRATCH_VOLUME>/Projects/isocast/models/whisper/ggml-small.en-q5_1.bin`.
- `avconvert` and `afconvert` from macOS for video audio extraction and 48 kHz to 16 kHz utterance conversion.
- For live dubbing, default open-weight path: `uv` (which fetches `onnxruntime`, `scipy`, `phonemizer`, and `espeakng-loader` for the ArboTTS helper) and network access on first use to download the Apache-2.0 ArboTTS Nina/Omar weights into `~/.cache/isocast/arbotts` (or `ISOCAST_ARBOTTS_DIR`). Optional comparisons: macOS `say` with Indonesian voice `Damayanti` (`id_ID`), or `bevry-vibes/say-voice` with an installed Siri voice.
- Optional: `bevry-vibes/say-voice` and an installed Siri voice for `--dub-engine siri`.
- Shared-microphone diarization: SpeechBrain ECAPA-VoxCeleb and the Trelis Tiron harness (pinned in `uv.lock`; `trelis/README.md`). This machine has English Siri voices only; no Indonesian Siri voice is installed.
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

The watcher reads `stage.face.<source>.found` and runs the avatar overlay; the source circle stays visible so the face tracker can recover.

## Live captions, translation, and dubbing

`isocast listen [target] [--seconds N] [--output FILE]` is the native read-only PCM tap. It streams raw interleaved 48 kHz stereo f32 little-endian samples (no WAV header) from the program mix (`program`, the default) or from one source id before the mix. Each chunk is carried by the daemon's `audio_stream` method (see `isocast-protocol/src/api.rs`). Tapping a source before the mix is important for dubbing: a program-mix tap would hear the generated dub track and feed it back into captions when dubbing replaces the original dialogue.

Start the panel and live pipeline together after applying `floating.toml`:

```sh
export ISOCAST_SOCKET=/path/to/engine.sock
export ISOCAST_SETUP=/path/to/setup.toml
cd sidecar
uv run isocast-sidecar stage ../examples/speaker-stage/floating-toggles.json \
  --isocast /Users/balupton/.cargo/target/release/isocast --port 8787 --live \
  --audio-target reading --work <SCRATCH_VOLUME>/Projects/isocast/live
```

`--live` starts a warm `whisper-server` (about 0.4–1.3 s on this M1) and one OPUS-MT translator (about 4–7 s incl. load). The live worker then:

1. Reads PCM from `isocast listen <audio-target>`.
2. Runs an RMS voice-activity detector on 20 ms 48 kHz frames: 0.25 s pre-roll, ends an utterance after 0.45 s of silence or 6 s of speech, and converts the utterance to 16 kHz mono with `afconvert`.
3. Sends it to the warm Whisper server, cleans non-speech markers such as `[BLANK_AUDIO]` and `[INAUDIBLE]`, translates with OPUS-MT (or `--live-translator foundation`), and writes the configured caption data keys.
4. While someone is still speaking, the audio tap emits an interim 48 kHz clip every `--partial-interval` seconds (default 0.9 s, minimum 0.9 s of speech; pass 0 to disable). The caption loop prioritizes finished utterances, otherwise transcribes and translates the newest interim clip and publishes it so captions update during speech; a finalized utterance increments a sequence counter so any late interim result is discarded and the next interim clip is dropped. It holds each caption until the next segment or for `max(2 s, min(6 s, duration + 1.2 s))`, then clears it.
5. When the panel's `dubbing` toggle is on, queues the translation to one live dubbing worker. The default `--dub-engine arbo` renders with open-weight ArboTTS (Nina v3.0.0 female default; `--dub-voice omar` for the male voice) through a warm helper (`tts/arbotts_tts_service.py`) into a 48 kHz WAV under `WORK/dub/`; `--dub-engine say` and `--dub-engine siri` remain available Apple comparisons. The worker waits for the previous clip on the same dub source to finish (`clip + 50 ms`) before applying the live setup patch that replaces the source's file list, so later utterances do not cut off an earlier translation. Each clip plays to its end (`loop = false` in the sample setups). The `dub_replaces_original` toggle still mutes or unmutes the original source through the config's `audio_rules`.

Measured on the M1 Mac mini on 2026-12-23 with the release engine and `--audio-target reading` (15 s run, ArboTTS default): startup pre-warmed Whisper (0.6–0.8 s), OPUS-MT (about 4.5–4.6 s) and ArboTTS Nina (load 260–370 ms plus one test phrase) before `[live] ready`. Live utterances took 416–470 ms for ASR, 101–291 ms for MT, and 29–405 ms for warm ArboTTS synthesis; all five generated clips matched full-length windows in the recorded program audio (normalized correlation 0.980, 0.829, 0.935, 0.986, 1.000 at 0.73/5.43/8.03/10.47/11.70 s) while the original reading prefix correlated at 0.068/0.065. The run produced 450 frames per file with 0 drops and 0 audio dropouts. Earlier `say` measurements (0.9–1.8 s per clip, 2.5–3.5 s dubbing lateness) and the pre-warm cold-start test (first ArboTTS clip 1951 ms, later clip cut off) are recorded in `samples/expected/live-pipeline.md`; pre-warm plus per-source pacing resolved the cut-off. Captions continued from the pre-mix source tap while the original was muted. See `samples/expected/live-pipeline.md` and `tts/README.md` for the detailed evidence.

Cautions and alternatives from these tests:

- The 720p `samples/speaker-sample-720p.m4v` fixture has near-silent audio (RMS about 0.005), so the stock `multi.toml` speaker A produces no speech captions. Replacing speaker A's files with the reading sample in a test setup made both live tracks caption and dub correctly.
- `recording.iso.source_audio` locks a source's files while a recording runs. Live dubbing patches the `dub` source's files, so the live sample setups do not map `dub` into an ISO audio track while recording; `dub.toml` remains the offline ISO routing example.
- OPUS-MT is the default live translator and loads once (0.1–0.5 s per utterance after warm-up). `--live-translator foundation` keeps one Apple Foundation Models session warm through `foundation_translate_service.swift`: warm-up including one test translation was 3.7 s on the M1, and live utterances translated in 0.67–0.87 s with cleaner phrasing ("Bab pertama Kejadian.", "Sebagai pengujian fungsi audio."). It is optional, slower than warm OPUS-MT, and requires macOS 26+ with Apple Intelligence.

### Multi-speaker live tracks

`multi-toggles.json` contains a `live` list with one entry per speaker: `audio_target`, `en_key`, `id_key`, `dub_source`, and optional `dub_voice` (the sample uses `nina` for Speaker A and `omar` for Speaker B). With `--live`, `stage` creates one audio tap and queue per entry, shares one warm Whisper server and one OPUS-MT translator across them, pre-warms one ArboTTS voice per speaker, and updates `caption.a.en`/`caption.a.id` and `dub-a` separately from `caption.b.en`/`caption.b.id` and `dub-b`. A 16 s release run with both sources playing the reading sample produced captions and generated WAV clips for both speakers (`speaker-a-*.wav` in Nina, `speaker-b-*.wav` in Omar; warm synthesis 28–428 ms), both dub sources were patched live, pacing waits of 235–3093 ms kept clips uncut, and the recording produced 480 frames per file with 0 drops and 0 audio dropouts. The live worker also tracks per-tap RMS and updates active speaker emphasis: the loudest speaking source stays at full color while other speakers' `dim` color-correction filters are enabled (console logs `[active] speaker=...`; 1.5× lead hysteresis plus 0.15 s confirmation avoids flicker). Two release runs with `multi.toml` and `multi-toggles.json` verified Speaker B active while A is silent and Speaker A active while B is silent (240–330 frames per file, 0 drops, 0 audio dropouts; `samples/expected/multi-active-a.jpg` and `multi-active-b.jpg`), and a two-source WAV test with speech moving from A to B logged `Speaker A` then `Speaker B` in one run. For one shared microphone, use an object `"shared_mic"` in the toggle config instead of the per-source `"live"` list (see `examples/speaker-stage/shared-mic-toggles.json`): `audio_target` names the mixed source, each speaker entry has `name`, `target` (for active-speaker emphasis), `en_key`, `id_key`, `dub_source`, and optional `dub_voice`, and optional `threshold` sets the cosine cutoff (default 0.45). `LiveSharedMicCaptioner` embeds each VAD utterance with SpeechBrain ECAPA-VoxCeleb (Apache-2.0), clusters speakers online with normalized cosine similarity, then routes the warm Whisper transcript, OPUS-MT translation, ArboTTS dub, and active-speaker `dim` state to the assigned speaker slot. Speaker slots are numbered in first-heard order; reference-voice enrollment is not implemented. A 15 s release run on the Nina/Omar conversation fixture produced consistent two-speaker attribution for 8 utterances (embed 27–146 ms, ASR 784–965 ms, MT 226–364 ms, warm ArboTTS 80–139 ms), switched active speaker between slots, recorded 450 frames with 0 drops and 0 audio dropouts, and cleared captions/active speaker on stop; a 17 s run with dubbing replacing the original matched the generated dub clips in the recorded program audio at 0.816–0.980 correlation with 510 frames, 0 drops, 0 dropouts. See `trelis/README.md` for the Trelis model evaluation: Tiron batch diarization is available as `isocast-sidecar diarize` (MPS fp16: 36.0 s load, 36.5 s for 15.79 s audio, 2 speakers, 7 segments), while Trelis streaming-multispeaker/speaker-separation weights lack published local inference code.

## Dubbing

The default live path is open-weight ArboTTS (`--dub-engine arbo`): Apache-2.0 Nina v3.0.0 (female, default) and Omar v3.1.0 (male, `--dub-voice omar`) ONNX weights via `tts/arbotts_tts_service.py`, MIT-licensed upstream frontend vendored under `tts/arbotts/`, model SHA-256 verified on first download into `~/.cache/isocast/arbotts`. See `tts/README.md` for measurements and licensing. `--dub-engine say` selects macOS `say` (e.g. `--dub-voice Damayanti`, 0.9–1.8 s per clip). `--dub-engine siri --dub-voice <alias-or-com.apple.siri.natural.*>` runs `apple/siri_tts_service.swift` through the Swift interpreter and resolves aliases with `bevry-vibes/say-voice`; verified with the installed English voice `catherine` (first clip 5.0 s including startup, second 1.6 s; both WAVs patched live), but no Indonesian Siri voice is installed on this machine. `genesis-id-dub.wav` and `genesis-1-1-id.wav` are the 24 kHz Chatterbox outputs; `genesis-id-dub-48k.wav` and `genesis-1-1-id-48k.wav` are 48 kHz playback copies used by `floating.toml` and `multi.toml`. The full 24 kHz track has about 27 s of leading silence before the first spoken verse, so a short clip should use a generated per-utterance WAV or the first-verse copy.

`scripts/render_chatterbox.py` renders the Indonesian verse translations with the cached Apache-2.0 `grandhigh/Chatterbox-TTS-Indonesian` model. Use a Python environment that has `chatterbox-tts` 0.1.x and `safetensors`; this machine uses `<SCRATCH_VOLUME>/Cache/sumba-tts/chatterbox-venv/bin/python`. Output WAV files go under `<SCRATCH_VOLUME>/Projects/isocast/dub/`; the first verse clip is copied to `samples/expected/genesis-1-1-id.wav` and the full assembled track to `samples/expected/genesis-id-dub.wav`.

Measured on the M1 Mac mini on 2026-12-23 with CPU inference: model load 48.2 s; five verses rendered 4.08, 6.80, 4.28, 5.08, and 7.04 s of audio in 31.1, 43.7, 26.5, 29.4, and 41.1 s; full run 219.9 s for a 63.4 s 24 kHz mono track (`genesis-id-dub.wav`). This is too slow for live dubbing and is useful for offline or post-production dubbing only until benchmarked otherwise.

## Measured on the M1 Mac mini (2026-12-23)

The first full run on `samples/genesis-reading-720p.m4v` (73.5 s) produced 13 segments in 28.16 s total: 5.14 s for Whisper `small.en-q5_1` with Metal and 8.04 s for OPUS-MT `en->id` including model load. The transcript contains the spoken Genesis 1:1-5 text plus the intro and outro speech. This is an offline measurement; the live pipeline timings are above.

The optional Apple Foundation Models translator took 19.48 s for the same 13 segments through `translate --backend foundation`, including about 3.5 s of first-request model load. Its translations were cleaner on the Genesis verses, but it is slower and not open-weight; see [apple/README.md](apple/README.md).

## Licence

The sidecar source is part of this fork and uses RPL-1.5. Whisper and whisper.cpp are MIT. The OPUS-MT models are Apache-2.0. The vendored ArboTTS frontend under `tts/arbotts/` is MIT (ARBO-TEAM/arboTTS); the Nina v3.0.0 and Omar v3.1.0 ONNX weights it downloads are Apache-2.0. MODNet is Apache-2.0.

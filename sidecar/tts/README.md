# ArboTTS live dubbing helper

`arbotts_tts_service.py` is Isocast's open-weight Indonesian live dubbing worker. It runs a
persistent helper process over stdin/stdout JSON lines so the dubbing model loads once and
each utterance synthesizes in tens of milliseconds.

## Contents

- `arbotts_tts_service.py`: persistent ONNX Runtime worker. Reads
  `{"text", "output", "speed"}` requests, writes 48 kHz mono PCM16 WAV files, and replies
  with `{"ok": true, "ms", "duration"}`.
- `arbotts/`: vendored MIT-licensed frontend subset of
  [ARBO-TEAM/arboTTS](https://github.com/ARBO-TEAM/arboTTS) v3.1.0 (`frontend/normalizer.py`,
  `g2p.py`, `phonemizer.py`, `lexicon.py`, `en_lexicon.py` and `LICENSE`). Only the text
  normalizer and bilingual grapheme-to-phoneme code is included; `arbotts/__init__.py` is a
  minimal package shim so the upstream import path inside `phonemizer.py` keeps working. The upstream import-time `config/phonemes.json` auto-export was removed from `g2p.py` so loading the helper does not write into the caller's working directory.
- Weights are **not** committed. `arbotts_tts_service.py` downloads them on first use into
  `ISOCAST_ARBOTTS_DIR` or `~/.cache/isocast/arbotts` and verifies SHA-256 before loading.

| Voice | Release | Weights licence | Size | SHA-256 (model) |
| --- | --- | --- | --- | --- |
| `nina` (default, female) | arboTTS v3.0.0 | Apache-2.0 | 60.5 MiB | `27c8d32d25c6ac85aad9e924533ba3d2fde307f9ac380ec43b47f2027b312e68` |
| `omar` (male) | arboTTS v3.1.0 | Apache-2.0 | 60.5 MiB | `1eedc8adf9c65f6847a76e73b27c96d8c5c4377bd1e174df97fe920513427837` |

Aliases accepted by the sidecar: `nina`, `nina-v3`, `female`, `damayanti` → `nina`;
`omar`, `omar-v3`, `male` → `omar`.

## How it runs

The sidecar (`isocast-sidecar stage --live`) starts the helper through:

```sh
uv run --quiet --no-project --with onnxruntime --with scipy --with phonemizer --with espeakng-loader \
  python sidecar/tts/arbotts_tts_service.py --voice nina
```

The helper mirrors the upstream native 22.05 kHz VITS path: 18-word sentence/clause chunks,
trimmed near-silence with 8 ms cosine fades, studio cleanup (DC removal, 65 Hz high-pass,
3.5 kHz presence shelf), peak normalization to 0.85, and a 320/147 polyphase resample to
48 kHz so the engine plays the WAV directly.

At live startup the sidecar warms the selected voice(s) before printing `[live] ready`, so
the first live utterance does not pay model load. Dubbing is queued through one worker:
each rendered clip waits until the previous clip on the same dub source has finished
(`clip + 50 ms`) before patching the source, so later utterances do not cut earlier
translations off mid-sentence. Different speakers use separate dub sources and voices and
can overlap.

## Measured on the M1 Mac mini (2026-12-23)

- Helper only (debug env already cached): load 255–831 ms; first synth 430–668 ms (includes
  espeak warm-up); then 31–137 ms for short sentences with occasional 405–453 ms outliers.
  A fresh cache downloaded + verified + loaded + synthesized in about 2.3 s.
- Sidecar live paragraph (`floating.toml`, 15 s, release engine): warm ArboTTS synthesis
  `time=29–405 ms` per clip; ASR 416–470 ms, MT 101–291 ms; captions 5/5 correct; 450
  frames per file, 0 drops, 0 audio dropouts. All five generated clips matched full-length
  windows in the recorded program audio: normalized correlation 0.980 at 0.73 s (4.62 s
  clip), 0.829 at 5.43 s (1.68 s), 0.935 at 8.03 s (2.32 s), 0.986 at 10.47 s (0.75 s),
  and 1.000 at 11.70 s (1.47 s); the original reading prefix correlated at 0.068/0.065.
  Without startup pre-warm, the first dub paid 1951 ms cold startup and a later clip cut it off; with pre-warm and source pacing none of the five clips were cut.
  In the multi-speaker run, pacing waits of 235–3093 ms were logged while clips queued behind the previous clip on the same dub source, and every clip stayed uncut.
- Multi-speaker live (`multi.toml`, 16 s, both sources on the reading fixture): Speaker A
  used `nina`, Speaker B used `omar`; both produced captions and dub clips
  (`speaker-a-*.wav`, `speaker-b-*.wav`), warm ArboTTS time 28–428 ms, 480 frames per
  file, 0 drops, 0 audio dropouts. With both speakers reading identical audio simultaneously
  the program mix peaked at 1.0; real alternating speakers do not overlap like this.
- Intelligibility check with multilingual Whisper `ggml-small-q5_1` on the five Indonesian
  test sentences: normalized transcripts matched 4/5 for `nina`, 2/5 for `omar`, and 2/5
  for macOS `say -v Damayanti` (which misheard "baca" as "Baka" and "kututup" as
  "kututuk"); `nina` also synthesized faster (warm 25–136 ms vs `say` 0.9–1.8 s) and with
  shorter, closer-to-source durations (4.60 s vs 5.40 s on the long sentence).

`--dub-engine say` (macOS `say -v Damayanti`) and `--dub-engine siri` remain available as
Apple comparisons; the live pipeline defaults to the open-weight `arbo` engine.

## Measured on the Framework 13 Fedora 45 machine (2026-12-24)

On the Framework 13 Fedora 45 machine (AMD Ryzen 5 7640U, 14.9 GiB reported RAM, no CUDA): helper load 364–619 ms warm (first weight download excluded), synthesis 37–152 ms per 0.7–3.1 s clip in the live pipeline, 96–207 ms for 2.0–2.9 s clips in the warm helper benchmark, 283 MB RSS. Live startup warmed `nina` in 364 ms and `omar` in 3865 ms (including first Omar weight download); a 15 s floating-stage run recorded 450 frames/file with 0 drops and 0 audio dropouts, and a 16 s shared-mic run recorded 478 frames with 2 dropped frames and 0 audio dropouts. Both voices speak Indonesian on Linux through `espeakng-loader` with no extra system packages.

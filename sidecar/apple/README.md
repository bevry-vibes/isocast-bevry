# Apple model experiments

These later-phase prototypes compare Apple's on-device frameworks with the fork's open-weight defaults. They are experiments only: the engine's defaults are open-weight (YuNet face crop, MODNet matte, Whisper, OPUS-MT, ArboTTS). Apple frameworks are not open-weight, so keep them optional.

## Foundation Models translation

`foundation_translate_json.swift` translates the `text` field of every caption segment with on-device Apple Foundation Models. It preserves other segment fields and records per-segment latency. The sidecar wraps it through `isocast-sidecar translate --backend foundation`:

```sh
cd sidecar
uv run isocast-sidecar translate ../samples/expected/genesis-captions.json \
  --out ../samples/expected/genesis-foundation-captions.json --backend foundation \
  --work <SCRATCH_VOLUME>/Projects/isocast/experiments/apple/work
```

Measured on the M1 Mac mini on 2026-12-23: 19.48 s for 13 segments through the sidecar (18.59 s in a standalone run). The first request took about 3.5–3.8 s including model load; the later segments took about 0.6–1.8 s each. This run required macOS 26+ with Apple Intelligence available. The output is in `samples/expected/genesis-foundation-captions.json`.

Compared with OPUS-MT, Foundation gave cleaner verse translations in this run: for example, OPUS-MT added commentary-like text about "menciptakan keduanya tanpa ada contoh yang mendahuluinya" for Genesis 1:1-2, while Foundation stayed with the spoken text. Foundation was slower (19.48 s vs 8.04 s for OPUS-MT on the same segments) and is not open-weight. Keep it as an optional translator for machines where Apple Intelligence is available.

## Live Foundation translation service

`foundation_translate_service.swift` keeps one `LanguageModelSession` alive and translates newline-delimited JSON requests from `LiveCaptioner` / `LiveMultiCaptioner` when `--live-translator foundation` is selected. It prints one `ready` line, then one response line per request with `translation` (or `error`).

Measured on the M1 Mac mini on 2026-12-23 with the debug engine and `--audio-target reading`: `[live] ready whisper=1478ms translator=3707ms` (translator time includes one warm-up translation). Live Foundation translation took 874 ms, 668 ms, and 782 ms on three utterances, producing "Baiklah, dan ini saya bergerak sambil membaca.", "Bab pertama Kejadian.", and "Sebagai pengujian fungsi audio.". This is slower than warm OPUS-MT (0.1–0.5 s) but cleaner, and much faster than waking a new Swift process per utterance. A final release-engine run reported `ready whisper=1245ms translator=3107ms` and translated two utterances in 726 ms and 750 ms.

## Apple Vision matte experiment (removed)

An optional Apple Vision person-segmentation matte helper was prototyped and rejected. At 8 fps it produced a large poster/wall halo around hair and picture frames, which the owner judged unacceptable; the fork rule is that background removal must be realtime and clean, or it is a failure. The Vision matte backend, helper, benchmark, and comparison frame were removed. Open-weight MODNet is now the matte default (realtime 30 fps through the ONNX Runtime helper; see `sidecar/README.md` and `sidecar/apple/modnet_onnx_service.py`), with PP-HumanSeg as a legacy fallback.

## Optional Siri voices for live dubbing

`--dub-engine siri` selects the optional Siri voice path. `siri_tts_service.swift` runs through the system Swift interpreter and renders requests with `AVSpeechSynthesizer` to CAF, which the sidecar converts to 48 kHz WAV and patches into the live `dub` source. Voice aliases are resolved with `bevry-vibes/say-voice` (`say-voice --dry-run --json --voice QUERY`); a full `com.apple.siri.natural.*` identifier is also accepted. This follows say-voice's approach because `/usr/bin/say` and independently compiled binaries cannot select Siri natural voices.

On this M1 on 2026-12-23, `say-voice --list` showed installed English Siri voices (Catherine, Riya, Akash and others) and `say-voice --list --locale id` was empty; no Indonesian Siri voice is installed. The live dubbing default is now open-weight ArboTTS (`--dub-engine arbo`, see `sidecar/tts/README.md`); `--dub-engine say --dub-voice Damayanti` and `--dub-engine siri` remain optional Apple comparisons. The Siri path was verified end-to-end with English `catherine` in a test run (target language English): first clip 5.0 s including Swift startup and model load, second clip 1.6 s, and both 48 kHz WAVs were patched into the running `dub` source. After installing an Indonesian Siri voice in System Settings > Accessibility > Spoken Content > System Voice > Manage Voices, pass its alias with `--dub-engine siri --dub-voice "indonesia 1"` (or its identifier).

Note: upstream say-voice currently plays its rendered file through `afplay` and does not write an output file; this helper adapts its `AVSpeechSynthesizer.write` technique for file output. Both projects are RPL-1.5.

## Limits

- The Foundation prompt asks for literal translation. It is not a substitute for a reviewed Bible translation or a safety/quality audit.
- Cold-start latency for both frameworks is much higher than warm per-frame or per-segment latency.
- Apple frameworks follow Apple's terms and are not open-weight. Do not make them the default for this fork.

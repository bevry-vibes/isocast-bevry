# Apple model experiments

These later-phase prototypes compare Apple's on-device frameworks with the fork's open-weight defaults. They are experiments only: the engine's default `face_crop` and `matte` filters still use YuNet and PP-HumanSeg, and the default translator is still OPUS-MT. Apple frameworks are not open-weight, so keep them optional.

## Vision face detection and person segmentation

`vision_probe.swift` runs `VNDetectFaceRectanglesRequest` and `VNGeneratePersonSegmentationRequest` on an image. It writes a full-size grayscale person mask and optional timing JSON.

```sh
swift sidecar/apple/vision_probe.swift samples/avatar.jpeg /tmp/avatar-mask.png \
  --quality accurate --warm 1 --runs 6 --metrics /tmp/vision.json
```

Measured on the M1 Mac mini on 2026-12-23 on a 1280×720 frame from `samples/genesis-reading-720p.m4v` after one warm run (6 measured runs):

| Request | Mean | Min | Max |
| --- | --- | --- | --- |
| Face rectangles | 9.92 ms | 9.48 ms | 10.50 ms |
| Person segmentation, accurate | 72.27 ms | 69.94 ms | 75.70 ms |

The same frame's Vision mask and PP-HumanSeg mask had 0.965 IoU at threshold 0.5 (area 0.277 vs 0.279) and 0.0156 soft-mask mean absolute error. Both masks showed a small poster sliver near the person's hair. A first invocation in a new process takes about 4 s longer because Vision loads its models; a live engine integration needs a persistent helper process, not a new process per frame. The raw metrics are in `samples/expected/apple-vision-bench.json`.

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

## Live Vision matte backend

`vision_matte_service.swift` is now the persistent helper behind `matte.backend = "vision"` (see `docs/setup-reference.md`). The engine embeds the Swift source, writes it to the temp folder, spawns `swift` once per matte tracker, and exchanges fixed-size frames over stdin/stdout: 320×180 BGRA in, 192×192 8-bit alpha out. The request runs inside the worker; latest frame wins and the existing temporal blend still applies. If the helper cannot start, the engine logs a warning and falls back to PP-HumanSeg at 192×192.

Measured on the M1 Mac mini on 2026-12-23:

- Swift helper cold first frame: 1610 ms (includes Swift interpreter startup and Vision model load); warm frame: 59 ms. Avatar mask unit test: center 255, corner 0.
- Mask correlation with the earlier full-resolution accurate Vision mask on the same frame: 0.998.
- Release 9 s recording of the floating setup in the `full` scene with matte + face_crop: 270 frames per file for `READING-track.mov`, `BACKGROUND-track.mov`, and the program, 0 dropped frames, 0 audio dropouts. Daemon used 47–51% of one core and 197–199 MB RSS; the Swift helper used 18% of one core and 277 MB RSS.
- The same 9 s release run with PP-HumanSeg used 45–51% of one core and 214–216 MB RSS, 270 frames per file, 0 drops.

Quality comparison: both masks still keep a halo of poster/wall near the hair; Vision preserves somewhat more curl/detail and background edges (it also keeps the picture-frame outline), while PP-HumanSeg is smoother and uses less memory with no extra process. PP-HumanSeg stays the default open-weight backend. The frame `samples/expected/floating-full-matte-vision.jpg` and metrics `samples/expected/apple-vision-matte-bench.json` record this run.

## MODNet ONNX Runtime helper

`modnet_onnx_service.py` is the fast worker for `matte.backend = "modnet"`. The engine letterboxes the source without distortion into a 224×128 frame (16:9 content is 224×126 centered at y=1). The worker reads those BGRA frames on stdin, runs ONNX Runtime with 4 intra-op threads, resamples MODNet's 224×126 content alpha to 192×192, and writes raw alpha on stdout. It starts through `uv run --quiet --no-project --with onnxruntime --with numpy python`; if `uv` cannot start it, the engine falls back to tract. Measured on the M1: cold helper start plus first mask 257 ms in the debug test, warm masks 22 ms. In the release full-scene run at matte fps 30, the helper used 171–196% CPU and 115–117 MB RSS while the daemon used 12–24% CPU and 213–215 MB RSS, with 270 frames per file and 0 drops. The final sample frames are `floating-full-matte.jpg` (matte + face crop zoom) and `floating-full-matte-wide.jpg` (matte only); both preserve the person's aspect ratio.

## Optional Siri voices for live dubbing

`--dub-engine siri` selects the optional Siri voice path. `siri_tts_service.swift` runs through the system Swift interpreter and renders requests with `AVSpeechSynthesizer` to CAF, which the sidecar converts to 48 kHz WAV and patches into the live `dub` source. Voice aliases are resolved with `bevry-vibes/say-voice` (`say-voice --dry-run --json --voice QUERY`); a full `com.apple.siri.natural.*` identifier is also accepted. This follows say-voice's approach because `/usr/bin/say` and independently compiled binaries cannot select Siri natural voices.

On this M1 on 2026-12-23, `say-voice --list` showed installed English Siri voices (Catherine, Riya, Akash and others) and `say-voice --list --locale id` was empty; no Indonesian Siri voice is installed. Therefore the default Indonesian live voice remains `say -v Damayanti`. The Siri path was verified end-to-end with English `catherine` in a test run (target language English): first clip 5.0 s including Swift startup and model load, second clip 1.6 s, and both 48 kHz WAVs were patched into the running `dub` source. After installing an Indonesian Siri voice in System Settings > Accessibility > Spoken Content > System Voice > Manage Voices, pass its alias with `--dub-engine siri --dub-voice "indonesia 1"` (or its identifier).

Note: upstream say-voice currently plays its rendered file through `afplay` and does not write an output file; this helper adapts its `AVSpeechSynthesizer.write` technique for file output. Both projects are RPL-1.5.

## Limits

- Vision matte remains comparable in quality to PP-HumanSeg on this fixture; neither removes the poster/wall halo completely. Vision costs an extra helper process (~277 MB RSS and ~18% of a core at 8 fps).
- The Foundation prompt asks for literal translation. It is not a substitute for a reviewed Bible translation or a safety/quality audit.
- Cold-start latency for both frameworks is much higher than warm per-frame or per-segment latency.
- Apple frameworks follow Apple's terms and are not open-weight. Do not make them the default for this fork.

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

## Limits

- The Vision helper is not wired into the live compositor yet. A native integration needs a persistent helper, coordinated frame submission, and a fallback when Apple frameworks are unavailable.
- The Foundation prompt asks for literal translation. It is not a substitute for a reviewed Bible translation or a safety/quality audit.
- Cold-start latency for both frameworks is much higher than warm per-frame or per-segment latency.
- Apple frameworks follow Apple's terms and are not open-weight. Do not make them the default for this fork.

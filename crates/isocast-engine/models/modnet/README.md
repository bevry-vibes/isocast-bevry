# MODNet photographic portrait matting

- Model: `modnet_photographic.onnx` (25 MB)
- Source: [ZHKKKe/MODNet](https://github.com/ZHKKKe/MODNet) (Apache-2.0); ONNX export from [yakhyo/modnet release weights](https://github.com/yakhyo/modnet/releases/tag/weights)
- SHA-256: `5069a5e306b9f5e9f4f2b0360264c9f8ea13b257c7c39943c7cf6a2ec3a102ae`
- Input: `1 x 3 x 192 x 320` (16:9 content is 180 rows letterboxed at y=6) RGB float32 normalized to `[-1, 1]`
- Output: `1 x 1 x 192 x 320` alpha in `[0, 1]`

The bundled copy is used when a `background_processing` filter sets `backend = "modnet"`. The engine resamples the 16:9 content rows to its 192×192 mask texture. Input dimensions stay multiples of 32; letterboxing preserves the 16:9 source aspect ratio. MODNet is the default matte backend (realtime, fps 30, temporal 1.0); PP-HumanSeg remains available as the alternative `backend = "pphumanseg"`.

Runtime: in-process through tract (no Python helper); capture is 320×192 with 16:9 content letterboxed, so the person's aspect ratio is preserved.

See `LICENSE` in this folder for the Apache-2.0 terms from the original repository.

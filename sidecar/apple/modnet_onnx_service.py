"""Persistent MODNet person-matte worker for Isocast.

Reads 320x192 letterboxed BGRA frames from stdin and writes 192x192 8-bit alpha masks
to stdout. Uses ONNX Runtime on CPU for low latency (22.6 ms warm at 320x192 on
x86-64 Fedora / about 33 ms warm on an M1), with the open-weight MODNet
photographic model (Apache-2.0).
"""

from __future__ import annotations

import sys

import numpy as np
import onnxruntime as ort

WIDTH = 320
HEIGHT = 192
CONTENT_Y = 6
CONTENT_H = 180
OUT = 192


def read_exact(stream, count: int) -> bytes | None:
    buffer = bytearray()
    while len(buffer) < count:
        chunk = stream.read(count - len(buffer))
        if not chunk:
            return None
        buffer.extend(chunk)
    return bytes(buffer)


def resample(alpha: np.ndarray) -> np.ndarray:
    scale_x = WIDTH / OUT
    scale_y = CONTENT_H / OUT
    xs = np.clip((np.arange(OUT, dtype=np.float32) + 0.5) * scale_x - 0.5, 0, WIDTH - 1)
    ys = np.clip((np.arange(OUT, dtype=np.float32) + 0.5) * scale_y - 0.5, 0, CONTENT_H - 1)
    x0 = np.floor(xs).astype(np.int32)
    y0 = np.floor(ys).astype(np.int32)
    x1 = np.minimum(x0 + 1, WIDTH - 1)
    y1 = np.minimum(y0 + 1, CONTENT_H - 1)
    fx = (xs - x0)[None, :]
    fy = (ys - y0)[:, None]
    top = alpha[y0[:, None], x0[None, :]] * (1 - fx) + alpha[y0[:, None], x1[None, :]] * fx
    bottom = alpha[y1[:, None], x0[None, :]] * (1 - fx) + alpha[y1[:, None], x1[None, :]] * fx
    return (np.clip(top * (1 - fy) + bottom * fy, 0, 1) * 255.0).round().astype(np.uint8)


def main() -> int:
    if len(sys.argv) < 2:
        sys.stderr.write("usage: modnet_onnx_service.py MODEL.onnx\n")
        return 2
    options = ort.SessionOptions()
    options.log_severity_level = 3
    options.intra_op_num_threads = 4
    options.inter_op_num_threads = 1
    session = ort.InferenceSession(sys.argv[1], sess_options=options, providers=["CPUExecutionProvider"])
    input_name = session.get_inputs()[0].name
    stdin = sys.stdin.buffer
    stdout = sys.stdout.buffer
    frame_bytes = WIDTH * HEIGHT * 4
    while True:
        data = read_exact(stdin, frame_bytes)
        if data is None:
            break
        bgra = np.frombuffer(data, dtype=np.uint8).reshape(HEIGHT, WIDTH, 4)
        rgb = bgra[:, :, [2, 1, 0]].astype(np.float32) / 127.5 - 1.0
        tensor = np.ascontiguousarray(rgb.transpose(2, 0, 1)[None, ...])
        alpha = session.run(None, {input_name: tensor})[0][0, 0, CONTENT_Y : CONTENT_Y + CONTENT_H, :]
        stdout.write(resample(alpha).tobytes())
        stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

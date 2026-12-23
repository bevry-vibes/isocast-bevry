#!/usr/bin/env python3
"""Persistent helper for Trelis/streaming-transcription-1 (Apache-2.0).

Run through uv with transformers 5.x, torch, soundfile, numpy, safetensors,
huggingface_hub and scipy. Reads newline-delimited JSON requests on stdin:
  {"audio": "/path/16k.wav", "language": "en", "max_new_tokens": 256}
and writes one JSON reply per request:
  {"ok": true, "text": "...", "ms": 123.4}
Prints {"ready": true, "device": ..., "load_seconds": ...} after loading.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

import numpy as np
import soundfile as sf
import torch
from scipy.signal import resample_poly

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from trelis_streaming import load  # noqa: E402

def default_model() -> str:
    override = os.environ.get("ISOCAST_TRELIS_ASR_MODEL")
    if override:
        return override
    if sys.platform == "darwin":
        scratch = Path("<SCRATCH_VOLUME>/Projects/isocast/models/trelis-asr")
        if scratch.exists():
            return str(scratch)
    base = os.environ.get("XDG_CACHE_HOME")
    root = Path(base).expanduser() if base else Path.home() / ".cache"
    return str(root / "isocast" / "models" / "trelis-asr")


DEFAULT_MODEL = default_model()


def read_audio(path: str) -> np.ndarray:
    audio, rate = sf.read(path, dtype="float32")
    if audio.ndim > 1:
        audio = audio.mean(axis=1)
    if rate != 16000:
        audio = resample_poly(audio, 16000, rate).astype("float32")
    return audio


def main() -> int:
    parser = argparse.ArgumentParser(prog="trelis_asr_service")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    parser.add_argument("--dtype", choices=("auto", "fp16", "bf16", "fp32"), default="auto")
    parser.add_argument("--clean-mode", action="store_true")
    args = parser.parse_args()
    device = args.device
    if device == "auto":
        if torch.cuda.is_available():
            device = "cuda"
        elif torch.backends.mps.is_available():
            device = "mps"
        else:
            device = "cpu"
    dtype = {
        "auto": torch.float16
        if device == "mps"
        else (torch.bfloat16 if device in ("cpu", "cuda") else torch.float32),
        "fp16": torch.float16,
        "bf16": torch.bfloat16,
        "fp32": torch.float32,
    }[args.dtype]
    try:
        started = time.perf_counter()
        transcriber = load(
            args.model,
            device=device,
            dtype=dtype,
            clean_mode=args.clean_mode,
            torch_compile=False,
        )
        load_ms = (time.perf_counter() - started) * 1000.0
        print(
            json.dumps(
                {
                    "ready": True,
                    "device": device,
                    "load_ms": round(load_ms, 1),
                    "params_millions": round(transcriber.num_parameters / 1e6, 1),
                }
            ),
            flush=True,
        )
    except Exception as error:
        print(json.dumps({"error": str(error)}), flush=True)
        return 1
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
            audio = read_audio(str(request["audio"]))
            language = str(request.get("language", "en"))
            max_new_tokens = int(request.get("max_new_tokens", 256))
            started = time.perf_counter()
            texts = transcriber.transcribe(
                [audio],
                language=language,
                batch_size=1,
                max_new_tokens=max_new_tokens,
            )
            elapsed_ms = (time.perf_counter() - started) * 1000.0
            print(
                json.dumps(
                    {
                        "ok": True,
                        "text": texts[0] if texts else "",
                        "ms": round(elapsed_ms, 1),
                        "duration": round(len(audio) / 16000.0, 3),
                        "language": language,
                    },
                    ensure_ascii=False,
                ),
                flush=True,
            )
        except Exception as error:
            print(json.dumps({"ok": False, "error": str(error)}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

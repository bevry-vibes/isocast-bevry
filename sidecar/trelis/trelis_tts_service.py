#!/usr/bin/env python3
"""Persistent helper for Trelis/streaming-text-to-speech-1 (Apache-2.0, Qwen3-TTS 0.6B).

The Trelis checkpoint ships the Qwen3-TTS Base weights (6 languages: en, fr,
de, es, pt, it) plus 17 reference voices. Local inference uses the qwen-tts
package's Qwen3TTSModel voice-clone path and the Qwen3-TTS-12Hz tokenizer,
which must be present at <model>/speech_tokenizer (or `Qwen/Qwen3-TTS-Tokenizer-12Hz`).

Reads JSON requests on stdin:
  {"text": "...", "language": "en" or "English", "voice": "en-us-female", "output": "/path.wav"}
and replies {"ok": true, "ms": ..., "duration": ..., "sample_rate": ...}.
Prints {"ready": true, "device": ..., "load_ms": ...} after loading.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import sys
import time
import wave
from pathlib import Path

import numpy as np
import torch


def default_model() -> str:
    override = os.environ.get("ISOCAST_TRELIS_TTS_MODEL")
    if override:
        return override
    if sys.platform == "darwin":
        scratch = Path("<SCRATCH_VOLUME>/Projects/isocast/models/trelis-tts")
        if scratch.exists():
            return str(scratch)
    base = os.environ.get("XDG_CACHE_HOME")
    root = Path(base).expanduser() if base else Path.home() / ".cache"
    return str(root / "isocast" / "models" / "trelis-tts")


DEFAULT_MODEL = default_model()
LANGUAGES = {
    "en": "English",
    "english": "English",
    "fr": "French",
    "french": "French",
    "de": "German",
    "german": "German",
    "es": "Spanish",
    "spanish": "Spanish",
    "pt": "Portuguese",
    "portuguese": "Portuguese",
    "it": "Italian",
    "italian": "Italian",
}


def ensure_tokenizer(model: Path) -> None:
    tokenizer = model / "speech_tokenizer"
    if (tokenizer / "config.json").exists():
        return
    from huggingface_hub import snapshot_download

    if tokenizer.is_symlink() or tokenizer.exists():
        raise RuntimeError(f"speech_tokenizer path exists but has no config.json: {tokenizer}")
    snapshot_download("Qwen/Qwen3-TTS-Tokenizer-12Hz", local_dir=str(tokenizer))


def pick_voice(catalog: dict, query: str) -> dict:
    voices = catalog.get("voices", [])
    key = query.strip().lower()
    for voice in voices:
        if key in (str(voice.get("id", "")).lower(), str(voice.get("dialect", "")).lower()):
            return voice
    for voice in voices:
        if key == str(voice.get("language", "")).lower():
            return voice
    raise RuntimeError(
        f"unknown Trelis TTS voice {query!r}; available: "
        + ", ".join(str(v.get("id")) for v in voices)
    )


def write_wav(path: Path, audio: np.ndarray, rate: int) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_suffix(path.suffix + ".part")
    pcm = (np.clip(audio, -1.0, 1.0) * 32767.0).astype("<i2")
    with wave.open(str(partial), "wb") as sink:
        sink.setnchannels(1)
        sink.setsampwidth(2)
        sink.setframerate(rate)
        sink.writeframes(pcm.tobytes())
    partial.replace(path)


def main() -> int:
    parser = argparse.ArgumentParser(prog="trelis_tts_service")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    parser.add_argument("--dtype", choices=("fp32", "bf16", "fp16"), default="fp32")
    parser.add_argument("--rate", type=int, default=48000)
    args = parser.parse_args()
    device = args.device
    if device == "auto":
        if torch.cuda.is_available():
            device = "cuda"
        elif torch.backends.mps.is_available():
            device = "mps"
        else:
            device = "cpu"
    dtype = {"fp32": torch.float32, "bf16": torch.bfloat16, "fp16": torch.float16}[args.dtype]
    try:
        with contextlib.redirect_stdout(sys.stderr):
            from qwen_tts import Qwen3TTSModel
            from scipy.signal import resample_poly

            model_dir = Path(args.model)
            ensure_tokenizer(model_dir)
            catalog = json.loads((model_dir / "voices" / "catalog.json").read_text(encoding="utf-8"))
            started = time.perf_counter()
            model = Qwen3TTSModel.from_pretrained(str(model_dir), device_map=device, dtype=dtype)
            load_ms = (time.perf_counter() - started) * 1000.0
        print(
            json.dumps(
                {
                    "ready": True,
                    "device": device,
                    "dtype": args.dtype,
                    "load_ms": round(load_ms, 1),
                    "voices": len(catalog.get("voices", [])),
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
            text = str(request.get("text", "")).strip()
            if not text:
                raise ValueError("empty text")
            language = LANGUAGES.get(str(request.get("language", "en")).lower())
            if not language:
                raise ValueError(
                    f"Trelis streaming TTS supports en, fr, de, es, pt, it; got {request.get('language')!r}"
                )
            voice = pick_voice(catalog, str(request.get("voice") or "en-us-female"))
            output = Path(str(request["output"]))
            started = time.perf_counter()
            with contextlib.redirect_stdout(sys.stderr):
                wavs, sample_rate = model.generate_voice_clone(
                    text=text,
                    language=language,
                    ref_audio=str(model_dir / voice["file"]),
                    ref_text=str(voice.get("ref_text", "")),
                )
            audio = np.asarray(wavs[0], dtype=np.float32).reshape(-1)
            if int(sample_rate) != args.rate:
                audio = resample_poly(audio, args.rate, int(sample_rate)).astype("float32")
            write_wav(output, audio, args.rate)
            elapsed_ms = (time.perf_counter() - started) * 1000.0
            print(
                json.dumps(
                    {
                        "ok": True,
                        "ms": round(elapsed_ms, 1),
                        "duration": round(len(audio) / args.rate, 3),
                        "sample_rate": args.rate,
                        "voice": voice.get("id"),
                        "language": language,
                    }
                ),
                flush=True,
            )
        except Exception as error:
            print(json.dumps({"ok": False, "error": str(error)}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

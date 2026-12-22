"""Render an Indonesian dub with the cached Chatterbox-TTS-Indonesian model.

Run this with a Python environment that has chatterbox-tts 0.1.x and safetensors
(the existing <SCRATCH_VOLUME>/Cache/sumba-tts/chatterbox-venv is one such
environment). Model weights come from the local Hugging Face cache.
"""

from __future__ import annotations

import argparse
import json
import time
import wave
from pathlib import Path

import numpy as np
import torch
from chatterbox.tts import ChatterboxTTS
from safetensors.torch import load_file

INDONESIAN_REPO = "grandhigh/Chatterbox-TTS-Indonesian"
INDONESIAN_SNAPSHOT = Path(
    "/Users/balupton/.cache/huggingface/hub/models--grandhigh--Chatterbox-TTS-Indonesian/"
    "snapshots/15027c10d34ac7bbb2796ec5cd727a17a3bf862b"
)


def write_wav(path: Path, samples: np.ndarray, rate: int) -> None:
    pcm = (np.clip(samples, -1.0, 1.0) * 32767).astype(np.int16)
    with wave.open(str(path), "wb") as handle:
        handle.setnchannels(1)
        handle.setsampwidth(2)
        handle.setframerate(rate)
        handle.writeframes(pcm.tobytes())


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--lines", default="samples/expected/genesis-verses.json")
    parser.add_argument("--out-dir", default="<SCRATCH_VOLUME>/Projects/isocast/dub")
    args = parser.parse_args()
    document = json.loads(Path(args.lines).read_text(encoding="utf-8"))
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)
    started = time.perf_counter()
    model = ChatterboxTTS.from_pretrained(device="cpu")
    t3_state = load_file(str(INDONESIAN_SNAPSHOT / "t3_cfg.safetensors"), device="cpu")
    missing, unexpected = model.t3.load_state_dict(t3_state, strict=False)
    print(f"loaded model in {time.perf_counter() - started:.1f}s; missing={len(missing)} unexpected={len(unexpected)}", flush=True)
    rate = int(model.sr)
    rendered: list[tuple[float, np.ndarray]] = []
    for index, line in enumerate(document["lines"]):
        text = line["translation"]
        t = time.perf_counter()
        wav = model.generate(text)
        samples = wav.squeeze(0).detach().cpu().numpy().astype(np.float32)
        elapsed = time.perf_counter() - t
        path = out_dir / f"verse-{index + 1}.wav"
        write_wav(path, samples, rate)
        print(f"verse {index + 1}: {len(samples) / rate:.2f}s audio in {elapsed:.1f}s -> {path}", flush=True)
        rendered.append((float(line["start"]), samples))
        if index == 0:
            single = Path("samples/expected/genesis-1-1-id.wav")
            if single.parent.exists():
                write_wav(single, samples, rate)
    # Build a timeline that starts each verse at its source timestamp, moving
    # later lines forward if a synthesized verse runs longer than its slot.
    cursor = 0.0
    pieces: list[tuple[float, np.ndarray]] = []
    for start, samples in rendered:
        at = max(start, cursor)
        pieces.append((at, samples))
        cursor = at + len(samples) / rate
    total = int(round(cursor * rate)) + rate // 2
    mix = np.zeros(total, dtype=np.float32)
    for at, samples in pieces:
        offset = int(round(at * rate))
        end = min(len(mix), offset + len(samples))
        mix[offset:end] += samples[: end - offset]
    output = out_dir / "genesis-id-dub.wav"
    write_wav(output, mix, rate)
    print(f"wrote {output}: {len(mix) / rate:.2f}s, rate {rate}, total {time.perf_counter() - started:.1f}s", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

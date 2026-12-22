#!/usr/bin/env python3
"""Persistent ArboTTS (Nina/Omar v3) worker for Isocast live dubbing.

Uses the MIT-licensed ARBO-TEAM/arboTTS frontend vendored in ./arbotts and the
Apache-2.0 Nina v3.0.0 / Omar v3.1.0 ONNX weights. Reads JSON requests on stdin:
  {"text": "...", "output": "/path.wav", "speed": 1.0}
Writes 48 kHz mono PCM16 WAV files and replies with one JSON line per request:
  {"ok": true, "ms": 42.1, "duration": 1.84}
The model is loaded once; missing weights are downloaded to --models-dir (or
ISOCAST_ARBOTTS_DIR / ~/.cache/isocast/arbotts) and checked against SHA-256.

Synthesis math follows arbotts 3.1.0 synthesizer.py (MIT):
sentence/clause chunks up to 18 words, 22.05 kHz VITS, near-silence trim with
8 ms cosine fades, studio cleanup (DC removal, 65 Hz highpass, 3.5 kHz presence
shelf), peak normalization to 0.85, then a 320/147 polyphase resample to 48 kHz.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import sys
import time
import urllib.request
import wave
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

from arbotts.frontend import phonemizer  # noqa: E402
from arbotts.frontend.normalizer import normalize_id_text  # noqa: E402

SAMPLE_RATE = 22050
OUT_RATE = 48000
CLAUSE_PAUSE_SEC = 0.140
SENTENCE_PAUSE_SEC = 0.300
PEAK_TARGET = 0.85
RELEASE_BASE = "https://github.com/ARBO-TEAM/arboTTS/releases/download"

VOICES = {
    "nina": {
        "tag": "v3.0.0",
        "model": "arbotts_v3_nina_fp32.onnx",
        "config": "arbotts_v3_nina_fp32.onnx.json",
        "model_sha256": "27c8d32d25c6ac85aad9e924533ba3d2fde307f9ac380ec43b47f2027b312e68",
        "config_sha256": "47c6130b488d67a73d9e3fe07c46f6909f8eb49973b1eb462b46d3a70474e456",
        "noise_scale": 0.45,
        "noise_w": 0.65,
        "aliases": ("nina", "nina-v3", "female", "damayanti"),
    },
    "omar": {
        "tag": "v3.1.0",
        "model": "arbotts_v3_omar_fp32.onnx",
        "config": "arbotts_v3_omar_fp32.onnx.json",
        "model_sha256": "1eedc8adf9c65f6847a76e73b27c96d8c5c4377bd1e174df97fe920513427837",
        "config_sha256": "5769b555c62bb40f27e24fffbda7f2ef87755c5cf4791ed2c343b9ca8fd2959d",
        "noise_scale": 0.50,
        "noise_w": 0.70,
        "aliases": ("omar", "omar-v3", "male"),
    },
}


def log(message: str) -> None:
    print(f"[arbotts] {message}", file=sys.stderr, flush=True)


def resolve_voice(name: str) -> str:
    key = name.strip().lower()
    for voice, spec in VOICES.items():
        if key in spec["aliases"]:
            return voice
    supported = ", ".join(sorted(VOICES))
    raise SystemExit(f"unsupported ArboTTS voice {name!r}; choose one of: {supported}")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for block in iter(lambda: source.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def ensure_file(models_dir: Path, filename: str, tag: str, expected: str) -> Path:
    target = models_dir / filename
    if target.exists() and sha256(target) == expected:
        return target
    models_dir.mkdir(parents=True, exist_ok=True)
    url = f"{RELEASE_BASE}/{tag}/{filename}"
    partial = target.with_suffix(target.suffix + ".part")
    log(f"downloading {url}")
    with urllib.request.urlopen(url, timeout=120) as response, open(partial, "wb") as sink:
        while True:
            block = response.read(1 << 20)
            if not block:
                break
            sink.write(block)
    actual = sha256(partial)
    if actual != expected:
        partial.unlink(missing_ok=True)
        raise SystemExit(f"sha256 mismatch for {filename}: got {actual}, expected {expected}")
    partial.replace(target)
    return target


def split_chunks(text: str, max_words: int = 18) -> list[tuple[str, float]]:
    cleaned = text.strip()
    if not cleaned:
        return []
    sentences = [part.strip() for part in re.split(r"(?<=[.!?])\s+|\n+", cleaned) if part.strip()]
    chunks: list[tuple[str, float]] = []
    for sentence in sentences:
        if len(sentence.split()) <= max_words:
            chunks.append((sentence, SENTENCE_PAUSE_SEC))
            continue
        clauses = [part.strip() for part in re.split(r"(?<=[,;:])\s+", sentence) if part.strip()]
        for index, clause in enumerate(clauses):
            pause = SENTENCE_PAUSE_SEC if index == len(clauses) - 1 else CLAUSE_PAUSE_SEC
            words = clause.split()
            if len(words) <= max_words:
                chunks.append((clause, pause))
                continue
            slices = [words[i : i + max_words] for i in range(0, len(words), max_words)]
            for slice_index, piece in enumerate(slices):
                piece_pause = pause if slice_index == len(slices) - 1 else CLAUSE_PAUSE_SEC
                chunks.append((" ".join(piece), piece_pause))
    return chunks


def trim_silence(audio: np.ndarray, threshold_db: float = -55.0, margin_ms: float = 45.0) -> np.ndarray:
    if audio.size == 0:
        return audio
    threshold = 10.0 ** (threshold_db / 20.0)
    active = np.flatnonzero(np.abs(audio) >= threshold)
    if active.size == 0:
        return audio
    margin = int(round(SAMPLE_RATE * margin_ms / 1000.0))
    start = max(0, int(active[0]) - margin)
    end = min(len(audio), int(active[-1]) + 1 + margin)
    return audio[start:end]


def cosine_fade(audio: np.ndarray, fade_ms: float = 8.0) -> np.ndarray:
    count = min(int(round(SAMPLE_RATE * fade_ms / 1000.0)), len(audio) // 2)
    if count <= 0:
        return audio
    out = audio.astype(np.float32, copy=True)
    ramp = 0.5 * (1.0 - np.cos(np.pi * np.arange(1, count + 1, dtype=np.float32) / count))
    out[:count] *= ramp
    out[-count:] *= ramp[::-1]
    return out


def studio_cleanup(audio: np.ndarray) -> np.ndarray:
    if audio.size == 0:
        return audio
    cleaned = audio.astype(np.float32, copy=True)
    cleaned -= float(np.mean(cleaned))
    if len(cleaned) > 32:
        from scipy.signal import butter, sosfiltfilt

        nyquist = 0.5 * SAMPLE_RATE
        if 65.0 < nyquist:
            sos = butter(2, 65.0 / nyquist, btype="highpass", output="sos")
            cleaned = sosfiltfilt(sos, cleaned)
        if 3500.0 < nyquist:
            sos = butter(1, 3500.0 / nyquist, btype="highpass", output="sos")
            cleaned = cleaned + 0.10 * sosfiltfilt(sos, cleaned)
    return cleaned.astype(np.float32, copy=False)


class ArboSynth:
    def __init__(self, voice: str, models_dir: Path, threads: int) -> None:
        import onnxruntime as ort

        spec = VOICES[voice]
        self.spec = spec
        model_path = ensure_file(models_dir, spec["model"], spec["tag"], spec["model_sha256"])
        config_path = ensure_file(models_dir, spec["config"], spec["tag"], spec["config_sha256"])
        self.table = phonemizer.load_phoneme_table(config_path)
        options = ort.SessionOptions()
        options.log_severity_level = 3
        options.intra_op_num_threads = threads
        options.inter_op_num_threads = 1
        options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
        self.session = ort.InferenceSession(str(model_path), sess_options=options, providers=["CPUExecutionProvider"])
        self.input_names = [item.name for item in self.session.get_inputs()]

    def synthesize(self, text: str, speed: float = 1.0) -> tuple[np.ndarray, float]:
        from scipy.signal import resample_poly

        started = time.perf_counter()
        normalized = normalize_id_text(text)
        chunks = split_chunks(normalized) or [(normalized, SENTENCE_PAUSE_SEC)]
        scales = np.asarray(
            [self.spec["noise_scale"], 1.0 / max(speed, 0.1), self.spec["noise_w"]],
            dtype=np.float32,
        )
        processed: list[np.ndarray] = []
        for chunk, _ in chunks:
            ids = phonemizer.text_to_phoneme_ids(chunk, self.table, lang="id")
            inputs: dict[str, np.ndarray] = {
                "input": np.asarray([ids], dtype=np.int64),
                "input_lengths": np.asarray([len(ids)], dtype=np.int64),
                "scales": scales,
            }
            if "sid" in self.input_names:
                inputs["sid"] = np.asarray([0], dtype=np.int64)
            raw = np.asarray(self.session.run(["output"], inputs)[0], dtype=np.float32).squeeze()
            processed.append(cosine_fade(trim_silence(raw)))
        if len(processed) == 1:
            audio = processed[0]
        else:
            stitched: list[np.ndarray] = []
            for index, piece in enumerate(processed):
                stitched.append(piece)
                if index < len(processed) - 1:
                    stitched.append(np.zeros(int(round(SAMPLE_RATE * chunks[index][1])), dtype=np.float32))
            audio = np.concatenate(stitched)
        audio = studio_cleanup(audio)
        peak = float(np.abs(audio).max()) if audio.size else 0.0
        if peak > 1e-6:
            audio = (audio / peak) * PEAK_TARGET
        audio48 = resample_poly(audio.astype(np.float64), 320, 147)
        elapsed_ms = (time.perf_counter() - started) * 1000.0
        return audio48.astype(np.float32), elapsed_ms


def write_wav(path: Path, audio: np.ndarray) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_suffix(path.suffix + ".part")
    pcm = (np.clip(audio, -1.0, 1.0) * 32767.0).astype("<i2")
    with wave.open(str(partial), "wb") as sink:
        sink.setnchannels(1)
        sink.setsampwidth(2)
        sink.setframerate(OUT_RATE)
        sink.writeframes(pcm.tobytes())
    partial.replace(path)


def main() -> int:
    parser = argparse.ArgumentParser(prog="arbotts_tts_service")
    parser.add_argument("--voice", default="nina")
    parser.add_argument("--models-dir", default="")
    parser.add_argument("--threads", type=int, default=4)
    args = parser.parse_args()
    voice = resolve_voice(args.voice)
    models_dir = Path(
        args.models_dir
        or os.environ.get("ISOCAST_ARBOTTS_DIR", "")
        or Path.home() / ".cache" / "isocast" / "arbotts"
    ).expanduser()
    started = time.perf_counter()
    try:
        synth = ArboSynth(voice, models_dir, args.threads)
    except Exception as error:
        print(json.dumps({"error": str(error)}), flush=True)
        return 1
    load_ms = (time.perf_counter() - started) * 1000.0
    print(json.dumps({"ready": True, "voice": voice, "load_ms": round(load_ms, 1)}), flush=True)
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
            text = str(request.get("text", "")).strip()
            output = Path(str(request["output"]))
            speed = float(request.get("speed", 1.0))
            if not text:
                raise ValueError("empty text")
            audio, elapsed_ms = synth.synthesize(text, speed=speed)
            write_wav(output, audio)
            duration = len(audio) / OUT_RATE
            print(
                json.dumps({"ok": True, "ms": round(elapsed_ms, 1), "duration": round(duration, 3)}),
                flush=True,
            )
        except Exception as error:
            print(json.dumps({"ok": False, "error": str(error)}), flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

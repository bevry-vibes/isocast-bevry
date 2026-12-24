"""Local caption, translation, and caption playback helpers for Isocast."""

from __future__ import annotations

import argparse
import copy
import json
import os
import queue
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable
from urllib.parse import parse_qs, urlparse

IS_MACOS = sys.platform == "darwin"


def cache_root() -> Path:
    """Root for generated Isocast models, work files, and helper caches."""
    override = os.environ.get("ISOCAST_CACHE_DIR")
    if override:
        return Path(override).expanduser()
    if IS_MACOS:
        return Path("<SCRATCH_VOLUME>/Projects/isocast")
    base = os.environ.get("XDG_CACHE_HOME")
    root = Path(base).expanduser() if base else Path.home() / ".cache"
    return root / "isocast"


def default_model_path(env_name: str, *parts: str) -> Path:
    override = os.environ.get(env_name)
    if override:
        return Path(override).expanduser()
    if IS_MACOS:
        scratch = Path("<SCRATCH_VOLUME>/Projects/isocast/models").joinpath(*parts)
        if scratch.exists():
            return scratch
    return cache_root() / "models" / Path(*parts)


def default_whisper_model() -> Path:
    return default_model_path(
        "ISOCAST_WHISPER_MODEL", "whisper", "ggml-small.en-q5_1.bin"
    )


def default_isocast() -> str:
    """The Isocast CLI to drive: an explicit binary, repo build, app, or PATH."""
    override = os.environ.get("ISOCAST_BIN")
    if override and Path(override).expanduser().exists():
        return str(Path(override).expanduser())
    if IS_MACOS:
        for candidate in (
            Path.home() / "Applications/Isocast (Bevry).app/Contents/MacOS/isocast",
            Path("/Applications/Isocast (Bevry).app/Contents/MacOS/isocast"),
            Path("/Applications/Isocast.app/Contents/MacOS/isocast"),
        ):
            if candidate.exists():
                return str(candidate)
    repo = Path(__file__).resolve().parents[2]
    target_dirs = []
    cargo_target = os.environ.get("CARGO_TARGET_DIR")
    if cargo_target:
        target_dirs.append(Path(cargo_target).expanduser())
    target_dirs.append(repo / "target")
    for target_dir in target_dirs:
        for profile in ("release", "debug"):
            candidate = target_dir / profile / "isocast"
            if candidate.is_file():
                return str(candidate)
    found = shutil.which("isocast")
    if found:
        return found
    for candidate in (
        Path.home() / "Applications/Isocast (Bevry).app/Contents/MacOS/isocast",
        Path("/Applications/Isocast (Bevry).app/Contents/MacOS/isocast"),
        Path("/Applications/Isocast.app/Contents/MacOS/isocast"),
    ):
        if candidate.exists():
            return str(candidate)
    return "isocast"


DEFAULT_WHISPER_MODEL = str(default_whisper_model())
DEFAULT_ISOCAST = default_isocast()
DEFAULT_LIVE_WORK = str(
    Path("<SCRATCH_VOLUME>/Projects/isocast/live")
    if IS_MACOS
    else cache_root() / "live"
)
DEFAULT_ECAPA_MODEL = str(default_model_path("ISOCAST_ECAPA_MODEL", "ecapa"))
DEFAULT_TIRON_MODEL = str(default_model_path("ISOCAST_TIRON_MODEL", "tiron"))
DEFAULT_TRELIS_ASR_MODEL = str(
    default_model_path("ISOCAST_TRELIS_ASR_MODEL", "trelis-asr")
)
DEFAULT_TRELIS_TTS_MODEL = str(
    default_model_path("ISOCAST_TRELIS_TTS_MODEL", "trelis-tts")
)
TRELIS_TTS_LANGUAGES = {
    "en": "English",
    "fr": "French",
    "de": "German",
    "es": "Spanish",
    "pt": "Portuguese",
    "it": "Italian",
}
TRANSLATION_MODELS = {
    ("en", "id"): "Helsinki-NLP/opus-mt-en-id",
    ("id", "en"): "Helsinki-NLP/opus-mt-id-en",
}


def run(command: list[str], *, quiet: bool = False) -> subprocess.CompletedProcess[str]:
    if not quiet:
        print("+", " ".join(command), flush=True)
    return subprocess.run(command, check=True, text=True, capture_output=True)


def convert_wav(
    source: Path,
    output: Path,
    *,
    rate: int = 16000,
    channels: int = 1,
) -> Path:
    """Convert audio to a 16-bit PCM WAV with ffmpeg, or macOS afconvert."""
    output.parent.mkdir(parents=True, exist_ok=True)
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg:
        result = subprocess.run(
            [
                ffmpeg,
                "-nostdin",
                "-v", "error",
                "-y",
                "-i", str(source),
                "-ar", str(rate),
                "-ac", str(channels),
                "-sample_fmt", "s16",
                str(output),
            ],
            text=True,
            capture_output=True,
        )
        if result.returncode != 0:
            detail = result.stderr.strip() or result.stdout.strip() or "ffmpeg failed"
            raise RuntimeError(f"audio conversion failed for {source}: {detail}")
        return output
    if IS_MACOS and shutil.which("afconvert"):
        run([
            "afconvert",
            "-f", "WAVE",
            "-d", f"LEI16@{rate}",
            str(source),
            str(output),
        ])
        return output
    raise RuntimeError(
        "audio conversion needs ffmpeg (or macOS afconvert); install ffmpeg on Linux"
    )


def extract_audio(source: Path, work: Path) -> Path:
    """Return a 16 kHz mono WAV for whisper-cli and the Trelis/Tiron helpers."""
    work.mkdir(parents=True, exist_ok=True)
    wav = work / "audio-16k.wav"
    return convert_wav(source, wav, rate=16000, channels=1)


def transcribe(
    wav: Path,
    work: Path,
    *,
    whisper_cli: str,
    model: Path,
    language: str,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    work.mkdir(parents=True, exist_ok=True)
    prefix = work / "whisper"
    json_path = work / "whisper.json"
    if json_path.exists():
        json_path.unlink()
    command = [
        whisper_cli,
        "-m", str(model),
        "-f", str(wav),
        "-l", language,
        "-t", "6",
        "-ojf",
        "-of", str(prefix),
    ]
    started = time.perf_counter()
    run(command)
    elapsed = time.perf_counter() - started
    raw = json.loads(json_path.read_text(encoding="utf-8"))
    segments: list[dict[str, Any]] = []
    for item in raw.get("transcription", []):
        text = str(item.get("text", "")).strip()
        if not text:
            continue
        offsets = item.get("offsets", {})
        segments.append({
            "start": round(float(offsets.get("from", 0)) / 1000.0, 2),
            "end": round(float(offsets.get("to", 0)) / 1000.0, 2),
            "text": text,
        })
    return segments, {"seconds": round(elapsed, 2), "model": str(model)}


class OpusTranslator:
    """Load an OPUS-MT model once and translate caption lines."""

    def __init__(self, source_language: str, target_language: str) -> None:
        model_name = TRANSLATION_MODELS.get((source_language, target_language))
        if model_name is None:
            raise SystemExit(
                f"no local translation model for {source_language} -> {target_language}; "
                f"available: {', '.join(f'{a}->{b}' for a, b in TRANSLATION_MODELS)}"
            )
        import torch
        from transformers import AutoModelForSeq2SeqLM, AutoTokenizer

        self.torch = torch
        self.model_name = model_name
        self.tokenizer = AutoTokenizer.from_pretrained(model_name)
        # OPUS-MT checkpoints use a legacy pickle format; the Hugging Face repo is trusted.
        self.model = AutoModelForSeq2SeqLM.from_pretrained(model_name, weights_only=False)
        self.model.eval()

    def translate_text(self, text: str) -> str:
        inputs = self.tokenizer([text], return_tensors="pt", padding=True, truncation=True)
        with self.torch.no_grad():
            output = self.model.generate(**inputs, max_new_tokens=256)
        return self.tokenizer.batch_decode(output, skip_special_tokens=True)[0].strip()


class FoundationLiveTranslator:
    """Keep one Apple Foundation Models session warm for live caption lines."""

    def __init__(self, work: Path) -> None:
        if not IS_MACOS:
            raise RuntimeError(
                "Apple Foundation Models translation requires macOS 26+ with Apple Intelligence; use OPUS-MT on Linux"
            )
        self.script = Path(__file__).resolve().parents[2] / "apple" / "foundation_translate_service.swift"
        if not self.script.exists():
            raise RuntimeError(f"Foundation translation service not found: {self.script}")
        work.mkdir(parents=True, exist_ok=True)
        self.log = open(work / "foundation-service.log", "wb")
        self.process = subprocess.Popen(
            ["swift", str(self.script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )
        ready = self.process.stdout.readline() if self.process.stdout else ""
        if not ready:
            self.close()
            raise RuntimeError("Apple Foundation Models service did not start (requires macOS 26+ with Apple Intelligence)")
        try:
            document = json.loads(ready)
        except json.JSONDecodeError as error:
            self.close()
            raise RuntimeError(f"bad Foundation service greeting: {ready!r}") from error
        if "ready" not in document:
            self.close()
            raise RuntimeError(str(document.get("error", "Foundation service failed")))

    def translate_text(self, text: str) -> str:
        if self.process is None or self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("Foundation translation service is closed")
        self.process.stdin.write(json.dumps({"text": text}, ensure_ascii=False) + "\n")
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("Foundation translation service stopped")
        document = json.loads(line)
        if "error" in document:
            raise RuntimeError(str(document["error"]))
        return str(document.get("translation", "")).strip()

    def close(self) -> None:
        if self.process is not None:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception:
                pass
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


def translate(
    segments: list[dict[str, Any]],
    *,
    source_language: str,
    target_language: str,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if source_language == target_language:
        return segments, {"seconds": 0.0, "model": None}
    started = time.perf_counter()
    translator = OpusTranslator(source_language, target_language)
    translated: list[dict[str, Any]] = []
    for segment in segments:
        text = translator.translate_text(str(segment["text"]))
        translated.append({**segment, "translation": text})
    elapsed = time.perf_counter() - started
    return translated, {"seconds": round(elapsed, 2), "model": translator.model_name}


def translate_foundation(
    segments: list[dict[str, Any]],
    *,
    source_language: str,
    target_language: str,
    work: Path,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if not IS_MACOS:
        raise SystemExit(
            "Apple Foundation Models translation requires macOS 26+ with Apple Intelligence; use the opus backend on Linux"
        )
    if (source_language, target_language) != ("en", "id"):
        raise SystemExit("Apple Foundation translation prototype supports en -> id only")
    script = Path(__file__).resolve().parents[2] / "apple" / "foundation_translate_json.swift"
    if not script.exists():
        raise SystemExit(f"Foundation translation script not found: {script}")
    work.mkdir(parents=True, exist_ok=True)
    source_path = work / "foundation-source.json"
    output_path = work / "foundation-output.json"
    source_path.write_text(json.dumps({"segments": segments}, ensure_ascii=False), encoding="utf-8")
    started = time.perf_counter()
    result = subprocess.run(
        ["swift", str(script), str(source_path), str(output_path)],
        text=True,
        capture_output=True,
    )
    if result.returncode != 0:
        raise SystemExit(
            "Apple Foundation translation failed (requires macOS 26+ with Apple Intelligence): "
            + (result.stderr.strip() or result.stdout.strip())
        )
    elapsed = time.perf_counter() - started
    document = json.loads(output_path.read_text(encoding="utf-8"))
    return list(document.get("segments", [])), {
        "seconds": round(elapsed, 2),
        "model": "Apple Foundation Models (on-device)",
        "backend": "foundation",
    }


def translate_segments(
    segments: list[dict[str, Any]],
    *,
    source_language: str,
    target_language: str,
    backend: str,
    work: Path,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if source_language == target_language:
        return segments, {"seconds": 0.0, "model": None}
    if backend == "foundation":
        return translate_foundation(
            segments,
            source_language=source_language,
            target_language=target_language,
            work=work,
        )
    return translate(
        segments,
        source_language=source_language,
        target_language=target_language,
    )


def command_captions(args: argparse.Namespace) -> int:
    source = Path(args.input).expanduser().resolve()
    work = Path(args.work).expanduser().resolve()
    model = Path(args.whisper_model).expanduser()
    if not model.exists():
        raise SystemExit(
            f"whisper model not found: {model}\n"
            "Download ggml-small.en-q5_1.bin from https://huggingface.co/ggerganov/whisper.cpp "
            "or pass --whisper-model."
        )
    whisper_cli = args.whisper_cli or shutil.which("whisper-cli")
    if not whisper_cli:
        raise SystemExit("whisper-cli is not on PATH; install whisper.cpp or pass --whisper-cli.")
    started = time.perf_counter()
    wav = extract_audio(source, work)
    segments, asr = transcribe(
        wav,
        work,
        whisper_cli=whisper_cli,
        model=model,
        language=args.source_lang,
    )
    segments, mt = translate_segments(
        segments,
        source_language=args.source_lang,
        target_language=args.target_lang,
        backend=args.translator,
        work=work,
    )
    document = {
        "source": str(source),
        "source_language": args.source_lang,
        "target_language": args.target_lang,
        "total_seconds": round(time.perf_counter() - started, 2),
        "asr": asr,
        "translation": mt,
        "segments": segments,
    }
    output = Path(args.out).expanduser() if args.out else work / "captions.json"
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "out": str(output),
        "segments": len(segments),
        "total_seconds": document["total_seconds"],
        "asr_seconds": asr["seconds"],
        "translation_seconds": mt["seconds"],
    }, ensure_ascii=False), flush=True)
    if args.print:
        for segment in segments:
            print(f"[{segment['start']:>6.2f} - {segment['end']:>6.2f}] {segment['text']}")
            if "translation" in segment:
                print(f"  id: {segment['translation']}")
    return 0


def command_translate(args: argparse.Namespace) -> int:
    source = Path(args.captions).expanduser().resolve()
    work = Path(args.work).expanduser().resolve()
    document = json.loads(source.read_text(encoding="utf-8"))
    source_language = args.source_lang or str(document.get("source_language", "en"))
    target_language = args.target_lang or str(document.get("target_language", "id"))
    segments, mt = translate_segments(
        list(document.get("segments", [])),
        source_language=source_language,
        target_language=target_language,
        backend=args.backend,
        work=work,
    )
    document["segments"] = segments
    document["source_language"] = source_language
    document["target_language"] = target_language
    document["translation"] = mt
    output = Path(args.out).expanduser() if args.out else source
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({
        "out": str(output),
        "segments": len(segments),
        "translation_seconds": mt.get("seconds"),
        "model": mt.get("model"),
    }, ensure_ascii=False), flush=True)
    return 0


def isocast_data_set(isocast: str, key: str, value: str) -> None:
    result = subprocess.run(
        [isocast, "data", "set", key, value],
        text=True,
        capture_output=True,
    )
    if result.returncode != 0:
        raise SystemExit(
            f"isocast data set {key} failed: {result.stderr.strip() or result.stdout.strip()}"
        )


def command_play(args: argparse.Namespace) -> int:
    document = json.loads(Path(args.captions).expanduser().read_text(encoding="utf-8"))
    segments = document.get("segments", [])
    isocast = args.isocast or os.environ.get("ISOCAST_BIN") or DEFAULT_ISOCAST
    delay = max(0.0, args.offset)
    if delay:
        time.sleep(delay)
    started = time.perf_counter()
    for segment in segments:
        start = float(segment.get("start", 0.0))
        end = float(segment.get("end", start))
        remaining = started + start - time.perf_counter()
        if remaining > 0:
            time.sleep(remaining)
        isocast_data_set(isocast, args.en_key, str(segment.get("text", "")))
        translation = segment.get("translation")
        if translation:
            isocast_data_set(isocast, args.id_key, str(translation))
        print(f"[{time.perf_counter() - started:>6.2f}] {segment.get('text', '')}", flush=True)
        hold = started + end - time.perf_counter()
        if hold > 0:
            time.sleep(hold)
    if args.clear:
        isocast_data_set(isocast, args.en_key, "")
        isocast_data_set(isocast, args.id_key, "")
    return 0


def command_fallback(args: argparse.Namespace) -> int:
    config = json.loads(Path(args.config).expanduser().read_text(encoding="utf-8"))
    rules = config.get("rules", [])
    if not rules:
        raise SystemExit("fallback config has no rules")
    isocast = args.isocast or os.environ.get("ISOCAST_BIN") or DEFAULT_ISOCAST
    states: dict[str, bool | None] = {rule["key"]: None for rule in rules}
    print(f"watching {len(rules)} face keys with {isocast}", flush=True)
    try:
        while True:
            changed = False
            for rule in rules:
                key = rule["key"]
                result = subprocess.run([isocast, "data", "get", key], text=True, capture_output=True)
                if result.returncode != 0:
                    print(f"data get {key} failed: {result.stderr.strip()}", flush=True)
                    continue
                output = result.stdout.strip()
                found = output.endswith("= true")
                if states[key] is found:
                    continue
                states[key] = found
                changed = True
                live = subprocess.run([isocast, "get", "--json"], text=True, capture_output=True, check=True)
                revision = json.loads(live.stdout)["revision"]
                if rule.get("overlay"):
                    # Keep the tracked source visible and show or hide only
                    # the covering avatar, so face detection can recover.
                    items = [
                        {"id": item, "visible": not found} for item in rule.get("show", [])
                    ]
                else:
                    visible = {
                        "hide": rule.get("show", []) if found else rule.get("hide", []),
                        "show": rule.get("hide", []) if found else rule.get("show", []),
                    }
                    items = [
                        {"id": item, "visible": False} for item in visible["hide"]
                    ] + [
                        {"id": item, "visible": True} for item in visible["show"]
                    ]
                patch = {"scenes": [{"id": rule["scene"], "items": items}]}
                applied = subprocess.run(
                    [isocast, "apply", "--live", "--revision", str(revision), "--patch", json.dumps(patch)],
                    text=True, capture_output=True,
                )
                if applied.returncode != 0:
                    print(f"apply failed: {applied.stderr.strip() or applied.stdout.strip()}", flush=True)
                else:
                    print(f"{key}={'found' if found else 'lost'} -> {rule['scene']}", flush=True)
            if not changed:
                time.sleep(max(0.05, args.interval))
    except KeyboardInterrupt:
        return 0


_NON_SPEECH = re.compile(
    r"\[(?:BLANK[ _]?AUDIO|INAUDIBLE|AUDIO[ _]?OUT|SILENCE|MUSIC|NO[ _]?SPEECH|UNINTELLIGIBLE)\]",
    re.IGNORECASE,
)


def clean_transcript(text: str) -> str:
    """Drop whisper.cpp non-speech markers before captions, translation, or dubs."""
    return " ".join(_NON_SPEECH.sub(" ", text).split())


class WhisperServer:
    """A local whisper.cpp HTTP server kept warm for live caption segments."""

    def __init__(
        self,
        model: Path,
        work: Path,
        *,
        language: str = "en",
        threads: int = 6,
        url: str = "",
    ) -> None:
        self.model = model
        self.work = work
        self.language = language
        self.url = url.rstrip("/")
        self.process: subprocess.Popen[bytes] | None = None
        self.log: Any = None
        if self.url:
            return
        binary = shutil.which("whisper-server")
        if not binary:
            raise RuntimeError("whisper-server is not on PATH; install whisper.cpp or pass --whisper-url.")
        if not model.exists():
            raise RuntimeError(f"whisper model not found: {model}")
        self.work.mkdir(parents=True, exist_ok=True)
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        self.url = f"http://127.0.0.1:{port}"
        self.log = open(self.work / "whisper-server.log", "wb")
        self.process = subprocess.Popen(
            [
                binary,
                "-m", str(model),
                "-l", language,
                "-t", str(threads),
                "--host", "127.0.0.1",
                "--port", str(port),
            ],
            stdin=subprocess.DEVNULL,
            stdout=self.log,
            stderr=subprocess.STDOUT,
        )
        deadline = time.monotonic() + 45.0
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                raise RuntimeError(f"whisper-server exited with code {self.process.returncode}")
            try:
                with urllib.request.urlopen(self.url + "/health", timeout=1.0) as response:
                    if response.status == 200:
                        return
            except Exception:
                time.sleep(0.2)
        raise RuntimeError("whisper-server did not become healthy within 45 s")

    def transcribe(self, wav: Path) -> str:
        boundary = f"----isocast-sidecar-{time.time_ns()}"
        chunks: list[bytes] = []
        fields = {
            "response_format": "json",
            "language": self.language,
            "temperature": "0.0",
        }
        for name, value in fields.items():
            chunks.append(
                f"--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n".encode()
            )
        chunks.append(
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{wav.name}\"\r\nContent-Type: audio/wav\r\n\r\n".encode()
        )
        chunks.append(wav.read_bytes())
        chunks.append(f"\r\n--{boundary}--\r\n".encode())
        request = urllib.request.Request(
            self.url + "/inference",
            data=b"".join(chunks),
            headers={"Content-Type": f"multipart/form-data; boundary={boundary}"},
            method="POST",
        )
        with urllib.request.urlopen(request, timeout=60.0) as response:
            document = json.loads(response.read().decode("utf-8"))
        return clean_transcript(str(document.get("text", "")))

    def close(self) -> None:
        if self.process is not None:
            self.process.terminate()
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait(timeout=5)
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


class TrelisAsrServer:
    """Warm helper client for Trelis/streaming-transcription-1 (Apache-2.0)."""

    def __init__(
        self,
        model: str = DEFAULT_TRELIS_ASR_MODEL,
        work: Path | None = None,
        *,
        language: str = "en",
        device: str = "auto",
        dtype: str = "auto",
        max_new_tokens: int = 256,
    ) -> None:
        self.model = str(model)
        self.language = language
        self.max_new_tokens = max_new_tokens
        self.work = work or Path(DEFAULT_LIVE_WORK) / "trelis-asr"
        self.work.mkdir(parents=True, exist_ok=True)
        uv = find_uv()
        if not uv:
            raise RuntimeError("uv is needed to run the Trelis ASR helper")
        script = Path(__file__).resolve().parents[2] / "trelis" / "trelis_asr_service.py"
        if not script.exists():
            raise RuntimeError(f"Trelis ASR helper not found: {script}")
        self.log = open(self.work / "trelis-asr.log", "wb")
        self.process = subprocess.Popen(
            [
                uv, "run", "--quiet", "--no-project",
                "--with", "transformers==5.27.1",
                "--with", "torch",
                "--with", "soundfile",
                "--with", "numpy",
                "--with", "safetensors",
                "--with", "huggingface_hub",
                "--with", "scipy",
                "python", str(script),
                "--model", self.model,
                "--device", device,
                "--dtype", dtype,
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )
        ready = self.process.stdout.readline() if self.process.stdout else ""
        if not ready:
            tail = ""
            try:
                tail = (self.work / "trelis-asr.log").read_text(errors="replace")[-400:]
            except Exception:
                pass
            self.close()
            raise RuntimeError(f"Trelis ASR helper did not start: {tail.strip()}")
        document = json.loads(ready)
        if "error" in document:
            self.close()
            raise RuntimeError(str(document["error"]))
        self.load_ms = float(document.get("load_ms", 0.0))
        self.last_ms = 0.0

    def transcribe(self, wav: Path) -> str:
        if self.process is None or self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("Trelis ASR server is closed")
        self.process.stdin.write(
            json.dumps(
                {
                    "audio": str(wav),
                    "language": self.language,
                    "max_new_tokens": self.max_new_tokens,
                }
            )
            + "\n"
        )
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("Trelis ASR helper stopped")
        document = json.loads(line)
        if not document.get("ok"):
            raise RuntimeError(str(document.get("error", "Trelis ASR failed")))
        self.last_ms = float(document.get("ms", 0.0))
        return str(document.get("text", "")).strip()

    def close(self) -> None:
        if self.process is not None:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception:
                pass
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


def make_asr_server(
    engine: str,
    *,
    whisper_model: Path,
    work: Path,
    language: str,
    whisper_url: str = "",
    trelis_model: str = DEFAULT_TRELIS_ASR_MODEL,
    trelis_device: str = "auto",
    trelis_dtype: str = "auto",
) -> Any:
    if engine == "trelis":
        return TrelisAsrServer(
            trelis_model,
            work / "trelis-asr",
            language=language,
            device=trelis_device,
            dtype=trelis_dtype,
        )
    return WhisperServer(whisper_model, work / "whisper-live", language=language, url=whisper_url)


class LiveAudioTap:
    """Read `isocast listen` PCM and cut speech utterances with an RMS VAD."""

    def __init__(
        self,
        isocast: str,
        work: Path,
        on_utterance: Any,
        *,
        target: str = "program",
        threshold: float = 0.02,
        silence_seconds: float = 0.45,
        min_speech_seconds: float = 0.25,
        max_speech_seconds: float = 6.0,
        preroll_seconds: float = 0.25,
        on_frame: Any = None,
        on_partial: Any = None,
        partial_interval: float = 0.9,
        partial_min_seconds: float = 0.9,
    ) -> None:
        self.isocast = isocast
        self.work = work
        self.on_utterance = on_utterance
        self.on_frame = on_frame
        self.on_partial = on_partial
        self.partial_interval_frames = max(1, int(partial_interval * 50))
        self.partial_min_frames = max(1, int(partial_min_seconds * 50))
        self.partials = 0
        self.speaking = False
        self.target = target
        self.threshold = threshold
        self.silence_frames = max(1, int(silence_seconds * 50))
        self.min_frames = max(1, int(min_speech_seconds * 50))
        self.max_frames = max(self.min_frames, int(max_speech_seconds * 50))
        self.preroll_frames = max(1, int(preroll_seconds * 50))
        self.stopping = threading.Event()
        self.process: subprocess.Popen[bytes] | None = None
        self.thread: threading.Thread | None = None
        self.utterances = 0
        self.max_queued = False

    def start(self) -> None:
        self.thread = threading.Thread(target=self._run, name="live-audio", daemon=True)
        self.thread.start()

    def _run(self) -> None:
        import numpy as np
        from collections import deque

        self.work.mkdir(parents=True, exist_ok=True)
        utterance_dir = self.work / "utterances"
        utterance_dir.mkdir(parents=True, exist_ok=True)
        self.process = subprocess.Popen(
            [self.isocast, "listen", self.target, "--seconds", "0"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
        )
        assert self.process.stdout is not None
        byte_carry = b""
        sample_carry = np.zeros(0, dtype=np.float32)
        preroll: deque[Any] = deque(maxlen=self.preroll_frames)
        in_speech = False
        speech_frames: list[Any] = []
        silence_run = 0
        next_partial_at = 0

        def write_raw(path: Path, frames: list[Any]) -> None:
            audio = np.concatenate(frames)
            pcm16 = (np.clip(audio, -1.0, 1.0) * 32767.0).astype("<i2")
            with wave.open(str(path), "wb") as sink:
                sink.setnchannels(1)
                sink.setsampwidth(2)
                sink.setframerate(48000)
                sink.writeframes(pcm16.tobytes())

        def emit_partial(frames: list[Any]) -> None:
            if self.on_partial is None or self.stopping.is_set():
                return
            self.partials += 1
            path = utterance_dir / f"partial-{id(self)}-{self.partials:05d}.wav"
            write_raw(path, frames)
            total = sum(len(frame) for frame in frames)
            try:
                self.on_partial(path, float(total) / 48000.0)
            except Exception:
                path.unlink(missing_ok=True)

        def emit(frames: list[Any]) -> None:
            if len(frames) < self.min_frames:
                return
            self.utterances += 1
            path = utterance_dir / f"utt-{self.utterances:05d}.wav"
            raw_path = utterance_dir / f"utt-{self.utterances:05d}.48k.wav"
            audio = np.concatenate(frames)
            pcm16 = (np.clip(audio, -1.0, 1.0) * 32767.0).astype("<i2")
            with wave.open(str(raw_path), "wb") as sink:
                sink.setnchannels(1)
                sink.setsampwidth(2)
                sink.setframerate(48000)
                sink.writeframes(pcm16.tobytes())
            try:
                convert_wav(raw_path, path, rate=16000, channels=1)
            except Exception:
                raw_path.replace(path)
            raw_path.unlink(missing_ok=True)
            self.on_utterance(path, float(len(audio)) / 48000.0)

        def feed(frame: Any) -> None:
            nonlocal in_speech, speech_frames, silence_run, next_partial_at
            rms = float(np.sqrt(np.mean(frame * frame)))
            if self.on_frame is not None:
                self.on_frame(rms)
            speech = rms >= self.threshold
            if not in_speech:
                preroll.append(frame)
                if speech:
                    in_speech = True
                    self.speaking = True
                    speech_frames = list(preroll)
                    preroll.clear()
                    silence_run = 0
                    next_partial_at = len(speech_frames) + self.partial_min_frames
                return
            speech_frames.append(frame)
            if speech:
                silence_run = 0
            else:
                silence_run += 1
            if (
                self.on_partial is not None
                and silence_run < int(0.2 * 50)
                and len(speech_frames) >= next_partial_at
            ):
                next_partial_at = len(speech_frames) + self.partial_interval_frames
                emit_partial(speech_frames)
            if silence_run >= self.silence_frames or len(speech_frames) >= self.max_frames:
                if silence_run > 0 and silence_run < len(speech_frames):
                    keep = min(silence_run, int(0.15 * 50))
                    end = len(speech_frames) - (silence_run - keep)
                    utterance = speech_frames[:end]
                else:
                    utterance = speech_frames
                if not self.stopping.is_set():
                    emit(utterance)
                in_speech = False
                self.speaking = False
                speech_frames = []
                silence_run = 0
                next_partial_at = 0

        try:
            while not self.stopping.is_set():
                data = self.process.stdout.read(32768)
                if not data:
                    break
                raw = byte_carry + data
                usable = len(raw) - len(raw) % 8
                byte_carry = raw[usable:]
                if usable == 0:
                    continue
                stereo = np.frombuffer(raw[:usable], dtype="<f4").reshape(-1, 2)
                mono = stereo.mean(axis=1)
                merged = np.concatenate((sample_carry, mono)) if len(sample_carry) else mono
                frames_count = len(merged) // 960
                if frames_count:
                    for frame in merged[: frames_count * 960].reshape(-1, 960):
                        feed(frame)
                        if self.stopping.is_set():
                            break
                sample_carry = merged[frames_count * 960 :]
        except Exception as error:
            if not self.stopping.is_set():
                print(f"[live] audio tap ended: {error}", flush=True)
        finally:
            if self.process is not None:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
                self.process = None

    def stop(self) -> None:
        self.stopping.set()
        if self.process is not None and self.process.poll() is None:
            self.process.terminate()
        if self.thread is not None:
            self.thread.join(timeout=4)


def resolve_siri_voice(query: str) -> str:
    """Resolve a Siri voice alias (via bevry-vibes/say-voice) to its identifier."""
    if query.startswith("com.apple."):
        return query
    binary = shutil.which("say-voice")
    if not binary and Path("/usr/local/bin/say-voice").exists():
        binary = "/usr/local/bin/say-voice"
    if not binary:
        raise RuntimeError(
            "say-voice is needed to resolve Siri voice aliases; pass a full com.apple.siri.natural.* identifier or install say-voice"
        )
    result = subprocess.run(
        [binary, "--dry-run", "--json", "--voice", query],
        text=True,
        capture_output=True,
        timeout=15,
    )
    if result.returncode != 0:
        detail = (result.stderr.strip() or result.stdout.strip() or "voice lookup failed")
        raise RuntimeError(
            f"no Siri voice matches {query!r}: {detail}. Install voices in System Settings > Accessibility > Spoken Content > System Voice > Manage Voices."
        )
    document = json.loads(result.stdout)
    identifier = document.get("voice", {}).get("identifier")
    if not identifier:
        raise RuntimeError(f"say-voice returned no identifier for {query!r}")
    return str(identifier)


class SiriLiveRenderer:
    """Render Indonesian or other text with an installed Siri voice via a warm Swift helper."""

    def __init__(self, work: Path, voice: str) -> None:
        if not IS_MACOS:
            raise RuntimeError("Siri voices via AVSpeechSynthesizer require macOS; use arbo on Linux")
        self.voice = resolve_siri_voice(voice)
        self.script = Path(__file__).resolve().parents[2] / "apple" / "siri_tts_service.swift"
        if not self.script.exists():
            raise RuntimeError(f"Siri TTS helper not found: {self.script}")
        work.mkdir(parents=True, exist_ok=True)
        self.log = open(work / "siri-tts.log", "wb")
        self.process = subprocess.Popen(
            ["swift", str(self.script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )

    def render(self, text: str, output_wav: Path) -> float:
        if self.process is None or self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("Siri renderer is closed")
        caf = output_wav.with_suffix(".caf")
        self.process.stdin.write(
            json.dumps(
                {"text": text, "voice": self.voice, "rate": 0.5, "output": str(caf)},
                ensure_ascii=False,
            ) + "\n"
        )
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("Siri renderer stopped")
        document = json.loads(line)
        if "error" in document:
            raise RuntimeError(str(document["error"]))
        try:
            convert_wav(caf, output_wav, rate=48000, channels=1)
        finally:
            caf.unlink(missing_ok=True)
        return float(document.get("ms", 0.0))

    def close(self) -> None:
        if self.process is not None:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception:
                pass
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


def wav_duration(path: Path) -> float:
    try:
        with wave.open(str(path), "rb") as source:
            rate = source.getframerate()
            return source.getnframes() / rate if rate else 0.0
    except Exception:
        return 0.0


ARBO_VOICE_ALIASES = {
    "nina": "nina",
    "nina-v3": "nina",
    "female": "nina",
    "damayanti": "nina",
    "omar": "omar",
    "omar-v3": "omar",
    "male": "omar",
}


def validate_platform_engines(
    *, translator_backend: str = "opus", dub_engine: str = "arbo"
) -> None:
    if not IS_MACOS and translator_backend == "foundation":
        raise RuntimeError(
            "Apple Foundation Models translation requires macOS 26+ with Apple Intelligence; use opus on Linux"
        )
    if not IS_MACOS and dub_engine in ("say", "siri"):
        raise RuntimeError(
            f"dubbing engine {dub_engine!r} requires macOS; use arbo or trelis on Linux"
        )


def default_dub_voice(engine: str, index: int = 0) -> str:
    """Default voice per engine; ArboTTS alternates Nina/Omar for multi-speaker stages."""
    if engine == "arbo":
        return "nina" if index % 2 == 0 else "omar"
    if engine == "trelis":
        return "en-us-female"
    return "Damayanti"


def resolve_arbo_voice(query: str) -> str:
    voice = ARBO_VOICE_ALIASES.get(query.strip().lower())
    if voice is None:
        raise RuntimeError(f"unsupported ArboTTS voice {query!r}; choose nina or omar")
    return voice


def find_uv() -> str | None:
    found = shutil.which("uv")
    if found:
        return found
    for candidate in (
        "/opt/homebrew/bin/uv",
        "/usr/local/bin/uv",
        str(Path.home() / ".local/bin/uv"),
        str(Path.home() / ".cargo/bin/uv"),
    ):
        if Path(candidate).exists():
            return candidate
    return None


class ArboLiveRenderer:
    """Render Indonesian text with open-weight ArboTTS (Nina/Omar v3) through a warm helper."""

    def __init__(self, work: Path, voice: str) -> None:
        self.voice = resolve_arbo_voice(voice)
        self.script = Path(__file__).resolve().parents[2] / "tts" / "arbotts_tts_service.py"
        if not self.script.exists():
            raise RuntimeError(f"ArboTTS TTS helper not found: {self.script}")
        uv = find_uv()
        if not uv:
            raise RuntimeError("uv is needed to run the ArboTTS helper")
        work.mkdir(parents=True, exist_ok=True)
        self.log = open(work / f"arbo-tts-{self.voice}.log", "wb")
        self.process = subprocess.Popen(
            [
                uv,
                "run",
                "--quiet",
                "--no-project",
                "--with", "onnxruntime",
                "--with", "scipy",
                "--with", "phonemizer",
                "--with", "espeakng-loader",
                "python",
                str(self.script),
                "--voice", self.voice,
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )
        ready = self.process.stdout.readline() if self.process.stdout else ""
        if not ready:
            tail = ""
            try:
                tail = (work / f"arbo-tts-{self.voice}.log").read_text(errors="replace")[-400:]
            except Exception:
                pass
            self.close()
            raise RuntimeError(f"ArboTTS helper did not start: {tail.strip()}")
        try:
            document = json.loads(ready)
        except json.JSONDecodeError as error:
            self.close()
            raise RuntimeError(f"bad ArboTTS helper greeting: {ready!r}") from error
        if "error" in document:
            self.close()
            raise RuntimeError(str(document["error"]))
        self.load_ms = float(document.get("load_ms", 0.0))

    def render(self, text: str, output_wav: Path) -> float:
        if self.process is None or self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("ArboTTS renderer is closed")
        self.process.stdin.write(
            json.dumps({"text": text, "output": str(output_wav)}, ensure_ascii=False) + "\n"
        )
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("ArboTTS helper stopped")
        document = json.loads(line)
        if not document.get("ok"):
            raise RuntimeError(str(document.get("error", "ArboTTS synthesis failed")))
        return float(document.get("ms", 0.0))

    def close(self) -> None:
        if self.process is not None:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception:
                pass
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


class TrelisTtsRenderer:
    """Render speech with Trelis/streaming-text-to-speech-1 (Qwen3-TTS 0.6B, 6 languages)."""

    def __init__(
        self,
        work: Path,
        *,
        model: str = DEFAULT_TRELIS_TTS_MODEL,
        device: str = "auto",
        dtype: str = "fp32",
        rate: int = 48000,
    ) -> None:
        self.model = str(model)
        self.work = work
        self.work.mkdir(parents=True, exist_ok=True)
        uv = find_uv()
        if not uv:
            raise RuntimeError("uv is needed to run the Trelis TTS helper")
        script = Path(__file__).resolve().parents[2] / "trelis" / "trelis_tts_service.py"
        if not script.exists():
            raise RuntimeError(f"Trelis TTS helper not found: {script}")
        self.log = open(self.work / "trelis-tts.log", "wb")
        self.process = subprocess.Popen(
            [
                uv, "run", "--quiet", "--no-project",
                "--with", "qwen-tts",
                "--with", "torch",
                "--with", "soundfile",
                "--with", "scipy",
                "python", str(script),
                "--model", self.model,
                "--device", device,
                "--dtype", dtype,
                "--rate", str(rate),
            ],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )
        ready = self.process.stdout.readline() if self.process.stdout else ""
        if not ready:
            tail = ""
            try:
                tail = (self.work / "trelis-tts.log").read_text(errors="replace")[-500:]
            except Exception:
                pass
            self.close()
            raise RuntimeError(f"Trelis TTS helper did not start: {tail.strip()}")
        document = json.loads(ready)
        if "error" in document:
            self.close()
            raise RuntimeError(str(document["error"]))
        self.load_ms = float(document.get("load_ms", 0.0))

    def render(
        self,
        text: str,
        output_wav: Path,
        *,
        language: str = "en",
        voice: str = "en-us-female",
    ) -> dict[str, Any]:
        if self.process is None or self.process.stdin is None or self.process.stdout is None:
            raise RuntimeError("Trelis TTS renderer is closed")
        output_wav.parent.mkdir(parents=True, exist_ok=True)
        self.process.stdin.write(
            json.dumps(
                {"text": text, "language": language, "voice": voice, "output": str(output_wav)},
                ensure_ascii=False,
            )
            + "\n"
        )
        self.process.stdin.flush()
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("Trelis TTS helper stopped")
        document = json.loads(line)
        if not document.get("ok"):
            raise RuntimeError(str(document.get("error", "Trelis TTS synthesis failed")))
        return document

    def close(self) -> None:
        if self.process is not None:
            try:
                if self.process.stdin is not None:
                    self.process.stdin.close()
            except Exception:
                pass
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                try:
                    self.process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    self.process.kill()
            self.process = None
        if self.log is not None:
            self.log.close()
            self.log = None


class LiveCaptioner:
    """Turn the live program mix into captions, translations, and live dub clips."""

    def __init__(
        self,
        isocast: str,
        controller: StageController,
        work: Path,
        *,
        whisper_model: Path,
        whisper_url: str = "",
        audio_target: str = "program",
        source_language: str = "en",
        target_language: str = "id",
        translator_backend: str = "opus",
        asr_engine: str = "whisper",
        trelis_asr_model: str = DEFAULT_TRELIS_ASR_MODEL,
        trelis_asr_device: str = "auto",
        en_key: str = "caption.en",
        id_key: str = "caption.id",
        dub_source: str = "dub",
        tts_voice: str = "",
        dub_engine: str = "arbo",
        vad_threshold: float = 0.02,
        vad_silence: float = 0.45,
        vad_max_speech: float = 6.0,
        partial_interval: float = 0.9,
    ) -> None:
        self.isocast = isocast
        self.controller = controller
        self.work = work
        validate_platform_engines(
            translator_backend=translator_backend, dub_engine=dub_engine
        )
        self.partial_interval = partial_interval
        self.partials: queue.Queue[tuple[Path, float, int]] = queue.Queue()
        self.publish_seq = 0
        self.whisper_model = whisper_model
        self.whisper_url = whisper_url
        self.audio_target = audio_target
        self.source_language = source_language
        self.target_language = target_language
        self.translator_backend = translator_backend
        self.asr_engine = asr_engine
        self.trelis_asr_model = trelis_asr_model
        self.trelis_asr_device = trelis_asr_device
        self.en_key = en_key
        self.id_key = id_key
        self.dub_source = dub_source
        self.dub_engine = dub_engine
        self.tts_voice = tts_voice or default_dub_voice(dub_engine)
        self.siri: SiriLiveRenderer | None = None
        self.arbo: ArboLiveRenderer | None = None
        self.trelis: TrelisTtsRenderer | None = None
        self.stopping = threading.Event()
        self.utterances: queue.Queue[tuple[Path, float]] = queue.Queue(maxsize=12)
        self.audio = LiveAudioTap(
            isocast,
            work,
            self.enqueue,
            target=audio_target,
            threshold=vad_threshold,
            silence_seconds=vad_silence,
            max_speech_seconds=vad_max_speech,
            on_partial=self.enqueue_partial if partial_interval > 0 else None,
            partial_interval=partial_interval if partial_interval > 0 else 0.9,
        )
        self.server: WhisperServer | None = None
        self.translator: OpusTranslator | None = None
        self.foundation: FoundationLiveTranslator | None = None
        self.thread: threading.Thread | None = None
        self.dub_thread: threading.Thread | None = None
        self.dub_queue: queue.Queue[str] = queue.Queue()
        self.dub_next_at: dict[str, float] = {}
        self.dub_dir = work / "dub"
        self.dub_counter = 0
        self.tts_lock = threading.Lock()
        self.clear_at: float | None = None
        self.shown = False
        self.ready = threading.Event()

    def enqueue(self, path: Path, duration: float) -> None:
        try:
            self.utterances.put_nowait((path, duration))
        except queue.Full:
            try:
                self.utterances.get_nowait()
            except queue.Empty:
                pass
            try:
                self.utterances.put_nowait((path, duration))
            except queue.Full:
                pass
            print("[live] utterance queue full; dropped oldest", flush=True)

    def enqueue_partial(self, path: Path, duration: float) -> None:
        try:
            self.partials.put_nowait((path, duration, self.publish_seq))
        except queue.Full:
            try:
                stale = self.partials.get_nowait()
                stale[0].unlink(missing_ok=True)
            except queue.Empty:
                pass
            try:
                self.partials.put_nowait((path, duration, self.publish_seq))
            except queue.Full:
                path.unlink(missing_ok=True)

    def latest_partial(self) -> tuple[Path, float, int] | None:
        latest: tuple[Path, float, int] | None = None
        while True:
            try:
                candidate = self.partials.get_nowait()
            except queue.Empty:
                break
            if latest is not None:
                latest[0].unlink(missing_ok=True)
            latest = candidate
        if latest is None:
            return None
        if latest[2] != self.publish_seq or self.stopping.is_set():
            latest[0].unlink(missing_ok=True)
            return None
        return latest

    def drain_partials(self) -> None:
        while True:
            try:
                item = self.partials.get_nowait()
            except queue.Empty:
                return
            item[0].unlink(missing_ok=True)

    def _process_partial(self, path: Path, duration: float, seq: int) -> None:
        wav16 = path.with_name(path.stem + "-16k.wav")
        try:
            convert_wav(path, wav16, rate=16000, channels=1)
            started = time.perf_counter()
            text = self.server.transcribe(wav16) if self.server else ""
            asr_ms = (time.perf_counter() - started) * 1000.0
            if not text or self.seq_changed(seq):
                return
            translation, mt_ms = self._translate(text)
            if self.seq_changed(seq):
                return
            isocast_data_set(self.isocast, self.en_key, text)
            if translation and self.id_key:
                isocast_data_set(self.isocast, self.id_key, translation)
            self.shown = True
            self.clear_at = time.monotonic() + max(2.0, min(6.0, duration + 2.0))
            print(
                f"[live] partial dur={duration:.2f}s asr={asr_ms:.0f}ms mt={mt_ms:.0f}ms "
                f"en={text!r} id={translation!r}",
                flush=True,
            )
        except Exception as error:
            print(f"[live] partial failed: {error}", flush=True)
        finally:
            path.unlink(missing_ok=True)
            wav16.unlink(missing_ok=True)

    def seq_changed(self, seq: int) -> bool:
        return self.publish_seq != seq or self.stopping.is_set()

    def start(self) -> None:
        self.audio.start()
        self.thread = threading.Thread(target=self._run, name="live-captions", daemon=True)
        self.thread.start()
        self.dub_thread = threading.Thread(target=self._dub_run, name="live-dub", daemon=True)
        self.dub_thread.start()

    def _dub_run(self) -> None:
        while not self.stopping.is_set():
            try:
                text = self.dub_queue.get(timeout=0.1)
            except queue.Empty:
                continue
            try:
                self._synthesize_dub(text)
            except Exception as error:
                print(f"[dub] failed: {error}", flush=True)

    def _translate(self, text: str) -> tuple[str, float]:
        if not translation_wanted(self.target_language):
            return "", 0.0
        if self.source_language == self.target_language:
            return text, 0.0
        started = time.perf_counter()
        if self.translator_backend == "foundation":
            if self.foundation is None:
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
            return self.foundation.translate_text(text), (time.perf_counter() - started) * 1000.0
        if self.translator is None:
            self.translator = OpusTranslator(self.source_language, self.target_language)
        return self.translator.translate_text(text), (time.perf_counter() - started) * 1000.0

    def _clear_captions(self) -> None:
        if not self.shown:
            return
        try:
            isocast_data_set(self.isocast, self.en_key, "")
            if self.id_key:
                isocast_data_set(self.isocast, self.id_key, "")
        except Exception as error:
            print(f"[live] clear failed: {error}", flush=True)
        self.shown = False
        self.clear_at = None
        print("[live] captions cleared", flush=True)

    def _synthesize_dub(self, text: str) -> None:
        if not text or not self.dub_engine or not self.controller.is_on("dubbing"):
            return
        self.dub_dir.mkdir(parents=True, exist_ok=True)
        with self.tts_lock:
            self.dub_counter += 1
            path = self.dub_dir / f"dub-{self.dub_counter:05d}.wav"
            started = time.perf_counter()
            try:
                if self.dub_engine == "trelis":
                    if self.trelis is None:
                        self.trelis = TrelisTtsRenderer(self.work)
                    self.trelis.render(text, path, language=self.target_language, voice=self.tts_voice)
                elif self.dub_engine == "arbo":
                    if self.arbo is None:
                        self.arbo = ArboLiveRenderer(self.work, self.tts_voice)
                    self.arbo.render(text, path)
                elif self.dub_engine == "siri":
                    if self.siri is None:
                        self.siri = SiriLiveRenderer(self.work, self.tts_voice)
                    self.siri.render(text, path)
                else:
                    if not IS_MACOS:
                        raise RuntimeError("say dubbing requires macOS; use arbo or trelis on Linux")
                    result = subprocess.run(
                        [
                            "say",
                            "-v", self.tts_voice,
                            "--file-format=WAVE",
                            "--data-format=LEI16@48000",
                            "-o", str(path),
                            text,
                        ],
                        text=True,
                        capture_output=True,
                        timeout=30,
                    )
                    if result.returncode != 0:
                        raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "say failed")
                elapsed = (time.perf_counter() - started) * 1000.0
                clip_seconds = wav_duration(path)
                ready_at = self.dub_next_at.get(self.dub_source, 0.0)
                waited = 0.0
                while True:
                    remaining = ready_at - time.monotonic()
                    if remaining <= 0:
                        break
                    if self.stopping.is_set() or not self.controller.is_on("dubbing"):
                        self.dub_next_at[self.dub_source] = 0.0
                        print(f"[dub] skipped patch for {path.name}: dubbing toggled off", flush=True)
                        return
                    time.sleep(min(0.05, remaining))
                    waited += min(0.05, remaining)
                with self.controller.lock:
                    if not self.controller.state.get("dubbing", False):
                        print(f"[dub] skipped patch for {path.name}: dubbing toggled off", flush=True)
                        return
                    self.controller.apply_patch({"sources": [{"id": self.dub_source, "files": [str(path)]}]})
                    now = time.monotonic()
                    self.dub_next_at[self.dub_source] = now + clip_seconds + 0.05
                print(
                    f"[dub] {path.name} engine={self.dub_engine} voice={self.tts_voice} "
                    f"time={elapsed:.0f}ms wait={waited * 1000.0:.0f}ms clip={clip_seconds:.2f}s text={text}",
                    flush=True,
                )
            except Exception as error:
                print(f"[dub] failed: {error}", flush=True)

    def _warm_tts(self) -> None:
        if self.dub_engine in ("say", ""):
            return
        warm = self.work / "dub" / "warmup.wav"
        warm.parent.mkdir(parents=True, exist_ok=True)
        with self.tts_lock:
            try:
                if self.dub_engine == "arbo":
                    if self.arbo is None:
                        self.arbo = ArboLiveRenderer(self.work, self.tts_voice)
                    self.arbo.render("Halo.", warm)
                    print(f"[dub] warm arbo voice={self.tts_voice} load={self.arbo.load_ms:.0f}ms", flush=True)
                elif self.dub_engine == "siri":
                    if self.siri is None:
                        self.siri = SiriLiveRenderer(self.work, self.tts_voice)
                    self.siri.render("Halo.", warm)
                    print(f"[dub] warm siri voice={self.tts_voice}", flush=True)
            except Exception as error:
                if IS_MACOS:
                    print(f"[dub] warm {self.dub_engine} failed ({error}); falling back to say Damayanti", flush=True)
                    if self.arbo is not None:
                        self.arbo.close()
                        self.arbo = None
                    if self.siri is not None:
                        self.siri.close()
                        self.siri = None
                    self.dub_engine = "say"
                    self.tts_voice = "Damayanti"
                else:
                    print(f"[dub] warm {self.dub_engine} failed ({error}); dubbing disabled", flush=True)
                    if self.arbo is not None:
                        self.arbo.close()
                        self.arbo = None
                    if self.siri is not None:
                        self.siri.close()
                        self.siri = None
                    self.dub_engine = ""
                    self.tts_voice = ""
            finally:
                warm.unlink(missing_ok=True)

    def _run(self) -> None:
        try:
            started = time.perf_counter()
            self.server = make_asr_server(
                self.asr_engine,
                whisper_model=self.whisper_model,
                work=self.work,
                language=self.source_language,
                whisper_url=self.whisper_url,
                trelis_model=self.trelis_asr_model,
                trelis_device=self.trelis_asr_device,
            )
            server_ms = (time.perf_counter() - started) * 1000.0
            mt_ms = 0.0
            translate = translation_wanted(self.target_language) and self.source_language != self.target_language
            if self.translator_backend == "opus" and translate:
                mt_started = time.perf_counter()
                self.translator = OpusTranslator(self.source_language, self.target_language)
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            elif self.translator_backend == "foundation" and translate:
                mt_started = time.perf_counter()
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
                self.foundation.translate_text("Hello.")
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            self._warm_tts()
            print(f"[live] ready whisper={server_ms:.0f}ms translator={mt_ms:.0f}ms dub={self.dub_engine}:{self.tts_voice}", flush=True)
            self.ready.set()
            if self.stopping.is_set():
                self.server.close()
                self.server = None
                return
        except Exception as error:
            print(f"[live] startup failed: {error}", flush=True)
            self.stopping.set()
            self.ready.set()
            return
        while not self.stopping.is_set():
            try:
                wav, duration = self.utterances.get_nowait()
            except queue.Empty:
                partial = self.latest_partial()
                if partial is not None:
                    self._process_partial(*partial)
                    continue
                if self.clear_at is not None and time.monotonic() >= self.clear_at:
                    self._clear_captions()
                time.sleep(0.04)
                continue
            self.drain_partials()
            try:
                asr_started = time.perf_counter()
                text = self.server.transcribe(wav) if self.server else ""
                asr_ms = (time.perf_counter() - asr_started) * 1000.0
                if not text:
                    print(f"[live] empty transcript for {wav.name}", flush=True)
                    continue
                translation, mt_ms = self._translate(text)
                try:
                    self.publish_seq += 1
                    isocast_data_set(self.isocast, self.en_key, text)
                    if translation and self.id_key:
                        isocast_data_set(self.isocast, self.id_key, translation)
                    self.shown = True
                    self.clear_at = time.monotonic() + max(2.0, min(6.0, duration + 1.2))
                    print(
                        f"[live] {wav.name} dur={duration:.2f}s asr={asr_ms:.0f}ms mt={mt_ms:.0f}ms "
                        f"en={text!r} id={translation!r}",
                        flush=True,
                    )
                except Exception as error:
                    print(f"[live] caption publish failed: {error}", flush=True)
                    continue
                if self.controller.is_on("dubbing"):
                    self.dub_queue.put(translation or text)
            except Exception as error:
                print(f"[live] segment failed: {error}", flush=True)
        self._clear_captions()

    def stop(self) -> None:
        self.stopping.set()
        self.audio.stop()
        if self.thread is not None:
            self.thread.join(timeout=5)
        self.drain_partials()
        for stale in (self.work / "utterances").glob("partial-*-16k.wav"):
            stale.unlink(missing_ok=True)
        if self.dub_thread is not None:
            self.dub_thread.join(timeout=5)
        if self.server is not None:
            self.server.close()
            self.server = None
        if self.foundation is not None:
            self.foundation.close()
            self.foundation = None
        if self.siri is not None:
            self.siri.close()
            self.siri = None
        if self.arbo is not None:
            self.arbo.close()
            self.arbo = None
        if self.trelis is not None:
            self.trelis.close()
            self.trelis = None


class LiveMultiCaptioner:
    """Shared ASR/translation backend feeding one live caption and dub track per speaker."""

    def __init__(
        self,
        isocast: str,
        controller: StageController,
        work: Path,
        speakers: list[dict[str, Any]],
        *,
        whisper_model: Path,
        whisper_url: str = "",
        source_language: str = "en",
        target_language: str = "id",
        translator_backend: str = "opus",
        asr_engine: str = "whisper",
        trelis_asr_model: str = DEFAULT_TRELIS_ASR_MODEL,
        trelis_asr_device: str = "auto",
        dub_engine: str = "arbo",
        vad_threshold: float = 0.02,
        vad_silence: float = 0.45,
        vad_max_speech: float = 6.0,
        partial_interval: float = 0.9,
    ) -> None:
        self.isocast = isocast
        self.controller = controller
        self.work = work
        validate_platform_engines(
            translator_backend=translator_backend, dub_engine=dub_engine
        )
        self.partial_interval = partial_interval
        self.whisper_model = whisper_model
        self.whisper_url = whisper_url
        self.source_language = source_language
        self.target_language = target_language
        self.translator_backend = translator_backend
        self.asr_engine = asr_engine
        self.trelis_asr_model = trelis_asr_model
        self.trelis_asr_device = trelis_asr_device
        self.dub_engine = dub_engine
        self.vad_threshold = vad_threshold
        self.stopping = threading.Event()
        self.ready = threading.Event()
        self.server: WhisperServer | None = None
        self.translator: OpusTranslator | None = None
        self.foundation: FoundationLiveTranslator | None = None
        self.siri_by_voice: dict[str, SiriLiveRenderer] = {}
        self.arbo_by_voice: dict[str, ArboLiveRenderer] = {}
        self.trelis_by_voice: dict[str, TrelisTtsRenderer] = {}
        self.thread: threading.Thread | None = None
        self.dub_thread: threading.Thread | None = None
        self.active_thread: threading.Thread | None = None
        self.pending_active: dict[str, Any] | None = None
        self.pending_active_since = 0.0
        self.dub_queue: queue.Queue[tuple[dict[str, Any], str]] = queue.Queue()
        self.dub_next_at: dict[str, float] = {}
        self.tts_lock = threading.Lock()
        self.dub_counter = 0
        self.speakers: list[dict[str, Any]] = []
        for index, spec in enumerate(speakers):
            speaker_engine = str(spec.get("dub_engine", self.dub_engine))
            if not IS_MACOS and speaker_engine in ("say", "siri"):
                raise RuntimeError(
                    f"dubbing engine {speaker_engine!r} requires macOS; use arbo or trelis on Linux"
                )
            speaker: dict[str, Any] = {
                "name": str(spec.get("name") or spec.get("audio_target") or f"speaker-{index + 1}"),
                "audio_target": str(spec.get("audio_target", "program")),
                "en_key": str(spec.get("en_key", "caption.en")),
                "id_key": str(spec.get("id_key", "caption.id")),
                "dub_source": str(spec.get("dub_source", "dub")),
                "dub_engine": speaker_engine,
                "dub_voice": str(spec.get("dub_voice") or default_dub_voice(speaker_engine, index)),
                "queue": queue.Queue(maxsize=12),
                "shown": False,
                "clear_at": None,
                "level": 0.0,
                "last_loud": 0.0,
                "partials": queue.Queue(maxsize=4),
                "seq": 0,
            }
            speaker["tap"] = LiveAudioTap(
                isocast,
                work / f"speaker-{index + 1}",
                lambda path, duration, sp=speaker: self.enqueue(sp, path, duration),
                target=speaker["audio_target"],
                threshold=vad_threshold,
                silence_seconds=vad_silence,
                max_speech_seconds=vad_max_speech,
                on_frame=lambda rms, sp=speaker: self.observe(sp, rms),
                on_partial=(
                    (lambda path, duration, sp=speaker: self.enqueue_partial(sp, path, duration))
                    if partial_interval > 0
                    else None
                ),
                partial_interval=partial_interval if partial_interval > 0 else 0.9,
            )
            self.speakers.append(speaker)

    def enqueue(self, speaker: dict[str, Any], path: Path, duration: float) -> None:
        target: queue.Queue[tuple[Path, float]] = speaker["queue"]
        try:
            target.put_nowait((path, duration))
        except queue.Full:
            try:
                target.get_nowait()
            except queue.Empty:
                pass
            try:
                target.put_nowait((path, duration))
            except queue.Full:
                pass
            print(f"[live:{speaker['name']}] utterance queue full; dropped oldest", flush=True)

    def enqueue_partial(self, speaker: dict[str, Any], path: Path, duration: float) -> None:
        target: queue.Queue[tuple[Path, float, int]] = speaker["partials"]
        item = (path, duration, int(speaker["seq"]))
        try:
            target.put_nowait(item)
        except queue.Full:
            try:
                stale = target.get_nowait()
                stale[0].unlink(missing_ok=True)
            except queue.Empty:
                pass
            try:
                target.put_nowait(item)
            except queue.Full:
                path.unlink(missing_ok=True)

    def latest_partial_for(self, speaker: dict[str, Any]) -> tuple[Path, float, int] | None:
        latest: tuple[Path, float, int] | None = None
        while True:
            try:
                candidate = speaker["partials"].get_nowait()
            except queue.Empty:
                break
            if latest is not None:
                latest[0].unlink(missing_ok=True)
            latest = candidate
        if latest is None:
            return None
        if latest[2] != speaker["seq"] or self.stopping.is_set():
            latest[0].unlink(missing_ok=True)
            return None
        return latest

    def drain_partials_for(self, speaker: dict[str, Any]) -> None:
        while True:
            try:
                item = speaker["partials"].get_nowait()
            except queue.Empty:
                return
            item[0].unlink(missing_ok=True)

    def _process_partial(self, speaker: dict[str, Any], path: Path, duration: float, seq: int) -> None:
        wav16 = path.with_name(path.stem + "-16k.wav")
        try:
            convert_wav(path, wav16, rate=16000, channels=1)
            started = time.perf_counter()
            text = self.server.transcribe(wav16) if self.server else ""
            asr_ms = (time.perf_counter() - started) * 1000.0
            if not text or speaker["seq"] != seq or self.stopping.is_set():
                return
            mt_started = time.perf_counter()
            translation = self._translate(text)
            mt_ms = (time.perf_counter() - mt_started) * 1000.0
            if speaker["seq"] != seq or self.stopping.is_set():
                return
            isocast_data_set(self.isocast, speaker["en_key"], text)
            if translation and speaker["id_key"]:
                isocast_data_set(self.isocast, speaker["id_key"], translation)
            speaker["shown"] = True
            speaker["clear_at"] = time.monotonic() + max(2.0, min(6.0, duration + 2.0))
            print(
                f"[live:{speaker['name']}] partial dur={duration:.2f}s asr={asr_ms:.0f}ms mt={mt_ms:.0f}ms "
                f"en={text!r} id={translation!r}",
                flush=True,
            )
        except Exception as error:
            print(f"[live:{speaker['name']}] partial failed: {error}", flush=True)
        finally:
            path.unlink(missing_ok=True)
            wav16.unlink(missing_ok=True)

    def start(self) -> None:
        for speaker in self.speakers:
            speaker["tap"].start()
        self.thread = threading.Thread(target=self._run, name="live-captions", daemon=True)
        self.thread.start()
        self.dub_thread = threading.Thread(target=self._dub_run, name="live-dub", daemon=True)
        self.dub_thread.start()
        self.active_thread = threading.Thread(target=self._active_run, name="live-active", daemon=True)
        self.active_thread.start()

    def observe(self, speaker: dict[str, Any], rms: float) -> None:
        speaker["level"] = rms
        if rms >= self.vad_threshold:
            speaker["last_loud"] = time.monotonic()

    def _active_run(self) -> None:
        while not self.stopping.is_set():
            time.sleep(0.05)
            try:
                now = time.monotonic()
                speaking = [
                    (speaker, float(speaker["level"]))
                    for speaker in self.speakers
                    if now - float(speaker["last_loud"]) <= 0.30 and float(speaker["level"]) >= self.vad_threshold
                ]
                if not speaking:
                    self.pending_active = None
                    continue
                current_target = self.controller.active_target
                current_entry = next(
                    ((speaker, level) for speaker, level in speaking if speaker["audio_target"] == current_target),
                    None,
                )
                loudest, loudest_level = max(speaking, key=lambda pair: pair[1])
                if current_entry is None:
                    candidate = loudest
                elif loudest["audio_target"] != current_target and loudest_level > max(self.vad_threshold, current_entry[1] * 1.5):
                    candidate = loudest
                else:
                    candidate = current_entry[0]
                if candidate["audio_target"] == current_target:
                    self.pending_active = None
                    continue
                if candidate is not self.pending_active:
                    self.pending_active = candidate
                    self.pending_active_since = now
                elif now - self.pending_active_since >= 0.15:
                    self.controller.set_active_speaker(candidate["audio_target"])
                    self.pending_active = None
            except Exception as error:
                print(f"[live] active speaker failed: {error}", flush=True)
                time.sleep(0.5)

    def _dub_run(self) -> None:
        while not self.stopping.is_set():
            try:
                speaker, text = self.dub_queue.get(timeout=0.1)
            except queue.Empty:
                continue
            try:
                self._synthesize_dub(speaker, text)
            except Exception as error:
                print(f"[dub:{speaker['name']}] failed: {error}", flush=True)

    def _translate(self, text: str) -> str:
        if not translation_wanted(self.target_language):
            return ""
        if self.source_language == self.target_language:
            return text
        if self.translator_backend == "foundation":
            if self.foundation is None:
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
            return self.foundation.translate_text(text)
        assert self.translator is not None
        return self.translator.translate_text(text)

    def _clear(self, speaker: dict[str, Any]) -> None:
        if not speaker["shown"]:
            speaker["clear_at"] = None
            return
        try:
            isocast_data_set(self.isocast, speaker["en_key"], "")
            if speaker["id_key"]:
                isocast_data_set(self.isocast, speaker["id_key"], "")
        except Exception as error:
            print(f"[live:{speaker['name']}] clear failed: {error}", flush=True)
        speaker["shown"] = False
        speaker["clear_at"] = None
        print(f"[live:{speaker['name']}] captions cleared", flush=True)

    def _synthesize_dub(self, speaker: dict[str, Any], text: str) -> None:
        if not text or not self.controller.is_on("dubbing"):
            return
        dub_dir = self.work / "dub"
        dub_dir.mkdir(parents=True, exist_ok=True)
        safe = "".join(ch.lower() if ch.isalnum() else "-" for ch in speaker["name"]).strip("-") or "speaker"
        with self.tts_lock:
            self.dub_counter += 1
            path = dub_dir / f"{safe}-{self.dub_counter:05d}.wav"
            started = time.perf_counter()
            try:
                engine = str(speaker.get("dub_engine", self.dub_engine))
                if not engine:
                    return
                voice = speaker["dub_voice"]
                if engine == "trelis":
                    trelis = self.trelis_by_voice.get(voice)
                    if trelis is None:
                        trelis = TrelisTtsRenderer(self.work)
                        self.trelis_by_voice[voice] = trelis
                    trelis.render(text, path, language=self.target_language, voice=voice)
                elif engine == "arbo":
                    arbo = self.arbo_by_voice.get(voice)
                    if arbo is None:
                        arbo = ArboLiveRenderer(self.work, voice)
                        self.arbo_by_voice[voice] = arbo
                    arbo.render(text, path)
                    voice = arbo.voice
                elif engine == "siri":
                    renderer = self.siri_by_voice.get(voice)
                    if renderer is None:
                        renderer = SiriLiveRenderer(self.work, voice)
                        self.siri_by_voice[voice] = renderer
                    renderer.render(text, path)
                else:
                    if not IS_MACOS:
                        raise RuntimeError("say dubbing requires macOS; use arbo or trelis on Linux")
                    result = subprocess.run(
                        [
                            "say",
                            "-v", voice,
                            "--file-format=WAVE",
                            "--data-format=LEI16@48000",
                            "-o", str(path),
                            text,
                        ],
                        text=True,
                        capture_output=True,
                        timeout=30,
                    )
                    if result.returncode != 0:
                        raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "say failed")
                elapsed = (time.perf_counter() - started) * 1000.0
                clip_seconds = wav_duration(path)
                source_id = speaker["dub_source"]
                ready_at = self.dub_next_at.get(source_id, 0.0)
                waited = 0.0
                while True:
                    remaining = ready_at - time.monotonic()
                    if remaining <= 0:
                        break
                    if self.stopping.is_set() or not self.controller.is_on("dubbing"):
                        self.dub_next_at[source_id] = 0.0
                        print(f"[dub:{speaker['name']}] skipped {path.name}: dubbing toggled off", flush=True)
                        return
                    time.sleep(min(0.05, remaining))
                    waited += min(0.05, remaining)
                with self.controller.lock:
                    if not self.controller.state.get("dubbing", False):
                        print(f"[dub:{speaker['name']}] skipped {path.name}: dubbing toggled off", flush=True)
                        return
                    self.controller.apply_patch(
                        {"sources": [{"id": source_id, "files": [str(path)]}]}
                    )
                    self.dub_next_at[source_id] = time.monotonic() + clip_seconds + 0.05
                print(
                    f"[dub:{speaker['name']}] {path.name} engine={engine} voice={voice} "
                    f"time={elapsed:.0f}ms wait={waited * 1000.0:.0f}ms clip={clip_seconds:.2f}s text={text}",
                    flush=True,
                )
            except Exception as error:
                print(f"[dub:{speaker['name']}] failed: {error}", flush=True)

    def _warm_tts(self) -> None:
        warm = self.work / "dub" / "warmup.wav"
        warm.parent.mkdir(parents=True, exist_ok=True)
        with self.tts_lock:
            for speaker in self.speakers:
                engine = speaker["dub_engine"]
                voice = speaker["dub_voice"]
                if engine not in ("arbo", "siri"):
                    continue
                try:
                    if engine == "arbo":
                        arbo = self.arbo_by_voice.get(voice)
                        if arbo is None:
                            arbo = ArboLiveRenderer(self.work, voice)
                            self.arbo_by_voice[voice] = arbo
                        arbo.render("Halo.", warm)
                        print(f"[dub:{speaker['name']}] warm arbo voice={arbo.voice} load={arbo.load_ms:.0f}ms", flush=True)
                    else:
                        renderer = self.siri_by_voice.get(voice)
                        if renderer is None:
                            renderer = SiriLiveRenderer(self.work, voice)
                            self.siri_by_voice[voice] = renderer
                        renderer.render("Halo.", warm)
                        print(f"[dub:{speaker['name']}] warm siri voice={voice}", flush=True)
                except Exception as error:
                    if IS_MACOS:
                        print(
                            f"[dub:{speaker['name']}] warm {engine} failed ({error}); falling back to say Damayanti",
                            flush=True,
                        )
                        speaker["dub_engine"] = "say"
                        speaker["dub_voice"] = "Damayanti"
                    else:
                        print(
                            f"[dub:{speaker['name']}] warm {engine} failed ({error}); dubbing disabled",
                            flush=True,
                        )
                        speaker["dub_engine"] = ""
                        speaker["dub_voice"] = ""
                finally:
                    warm.unlink(missing_ok=True)

    def _run(self) -> None:
        try:
            started = time.perf_counter()
            self.server = make_asr_server(
                self.asr_engine,
                whisper_model=self.whisper_model,
                work=self.work,
                language=self.source_language,
                whisper_url=self.whisper_url,
                trelis_model=self.trelis_asr_model,
                trelis_device=self.trelis_asr_device,
            )
            server_ms = (time.perf_counter() - started) * 1000.0
            mt_ms = 0.0
            translate = translation_wanted(self.target_language) and self.source_language != self.target_language
            if self.translator_backend == "opus" and translate:
                mt_started = time.perf_counter()
                self.translator = OpusTranslator(self.source_language, self.target_language)
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            elif self.translator_backend == "foundation" and translate:
                mt_started = time.perf_counter()
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
                self.foundation.translate_text("Hello.")
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            self._warm_tts()
            print(f"[live] ready whisper={server_ms:.0f}ms translator={mt_ms:.0f}ms speakers={len(self.speakers)}", flush=True)
            self.ready.set()
            if self.stopping.is_set():
                self.server.close()
                self.server = None
                return
        except Exception as error:
            print(f"[live] startup failed: {error}", flush=True)
            self.stopping.set()
            self.ready.set()
            return
        while not self.stopping.is_set():
            worked = False
            for speaker in self.speakers:
                try:
                    wav, duration = speaker["queue"].get_nowait()
                except queue.Empty:
                    if speaker["clear_at"] is not None and time.monotonic() >= speaker["clear_at"]:
                        self._clear(speaker)
                    continue
                worked = True
                self.drain_partials_for(speaker)
                try:
                    asr_started = time.perf_counter()
                    text = self.server.transcribe(wav) if self.server else ""
                    asr_ms = (time.perf_counter() - asr_started) * 1000.0
                    if not text:
                        print(f"[live:{speaker['name']}] empty transcript for {wav.name}", flush=True)
                        continue
                    mt_started = time.perf_counter()
                    translation = self._translate(text)
                    mt_ms = (time.perf_counter() - mt_started) * 1000.0
                    try:
                        speaker["seq"] = int(speaker["seq"]) + 1
                        isocast_data_set(self.isocast, speaker["en_key"], text)
                        if translation and speaker["id_key"]:
                            isocast_data_set(self.isocast, speaker["id_key"], translation)
                        speaker["shown"] = True
                        speaker["clear_at"] = time.monotonic() + max(2.0, min(6.0, duration + 1.2))
                        print(
                            f"[live:{speaker['name']}] {wav.name} dur={duration:.2f}s asr={asr_ms:.0f}ms mt={mt_ms:.0f}ms "
                            f"en={text!r} id={translation!r}",
                            flush=True,
                        )
                    except Exception as error:
                        print(f"[live:{speaker['name']}] caption publish failed: {error}", flush=True)
                        continue
                    if self.controller.is_on("dubbing"):
                        self.dub_queue.put((speaker, translation or text))
                except Exception as error:
                    print(f"[live:{speaker['name']}] segment failed: {error}", flush=True)
            if not worked:
                for speaker in self.speakers:
                    partial = self.latest_partial_for(speaker)
                    if partial is not None:
                        self._process_partial(speaker, *partial)
                        worked = True
                        break
            if not worked:
                time.sleep(0.04)
        for speaker in self.speakers:
            self._clear(speaker)
            self.drain_partials_for(speaker)

    def stop(self) -> None:
        self.stopping.set()
        for speaker in self.speakers:
            speaker["tap"].stop()
        if self.thread is not None:
            self.thread.join(timeout=5)
        if self.dub_thread is not None:
            self.dub_thread.join(timeout=5)
        if self.active_thread is not None:
            self.active_thread.join(timeout=2)
        try:
            self.controller.set_active_speaker(None)
        except Exception:
            pass
        if self.server is not None:
            self.server.close()
            self.server = None
        if self.foundation is not None:
            self.foundation.close()
            self.foundation = None
        for renderer in self.siri_by_voice.values():
            renderer.close()
        self.siri_by_voice.clear()
        for arbo in self.arbo_by_voice.values():
            arbo.close()
        self.arbo_by_voice.clear()
        for trelis in self.trelis_by_voice.values():
            trelis.close()
        self.trelis_by_voice.clear()


class SpeechSpeakerEmbedder:
    """Speaker embeddings for realtime shared-microphone diarization.

    Uses SpeechBrain ECAPA-VoxCeleb (Apache-2.0), the same ECAPA embedder the
    Trelis Tiron harness uses for cross-window speaker linking, on 16 kHz mono
    speech clips. It is lightweight enough to run once per live utterance.
    """

    def __init__(self, savedir: str = DEFAULT_ECAPA_MODEL) -> None:
        from speechbrain.inference.speaker import EncoderClassifier

        self.model = EncoderClassifier.from_hparams(
            source="speechbrain/spkrec-ecapa-voxceleb",
            savedir=str(savedir),
            run_opts={"device": "cpu"},
        )

    def embed(self, wav: Path) -> Any:
        import numpy as np
        import soundfile as sf
        import torch
        from scipy.signal import resample_poly

        audio, rate = sf.read(str(wav), dtype="float32")
        if audio.ndim > 1:
            audio = audio.mean(axis=1)
        if rate != 16000:
            audio = resample_poly(audio, 16000, rate).astype("float32")
        if len(audio) == 0:
            raise RuntimeError(f"empty audio clip: {wav}")
        with torch.no_grad():
            embedding = self.model.encode_batch(
                torch.from_numpy(audio).float().unsqueeze(0)
            )
        vector = embedding.detach().cpu().numpy().reshape(-1).astype("float32")
        norm = float(np.linalg.norm(vector))
        return vector / (norm + 1e-9)


class OnlineSpeakerDiarizer:
    """Assign live shared-mic utterances to speakers with online cosine clustering."""

    def __init__(self, count: int, threshold: float = 0.45) -> None:
        self.max_speakers = max(1, int(count))
        self.threshold = float(threshold)
        self.centroids: list[Any] = []
        self.counts: list[int] = []

    def assign(self, embedding: Any) -> tuple[int, float, bool]:
        import numpy as np

        if not self.centroids:
            self.centroids.append(embedding)
            self.counts.append(1)
            return 0, 1.0, True
        sims = [float(np.dot(centroid, embedding)) for centroid in self.centroids]
        best = int(np.argmax(sims))
        best_sim = sims[best]
        if best_sim < self.threshold and len(self.centroids) < self.max_speakers:
            self.centroids.append(embedding)
            self.counts.append(1)
            return len(self.centroids) - 1, best_sim, True
        count = self.counts[best]
        merged = (self.centroids[best] * count + embedding) / (count + 1)
        norm = float(np.linalg.norm(merged))
        self.centroids[best] = merged / (norm + 1e-9)
        self.counts[best] = count + 1
        return best, best_sim, False


class LiveSharedMicCaptioner:
    """Diarize one shared microphone source into per-speaker captions and dubs."""

    def __init__(
        self,
        isocast: str,
        controller: StageController,
        work: Path,
        shared: dict[str, Any],
        *,
        whisper_model: Path,
        whisper_url: str = "",
        source_language: str = "en",
        target_language: str = "id",
        translator_backend: str = "opus",
        asr_engine: str = "whisper",
        trelis_asr_model: str = DEFAULT_TRELIS_ASR_MODEL,
        trelis_asr_device: str = "auto",
        dub_engine: str = "arbo",
        vad_threshold: float = 0.02,
        vad_silence: float = 0.45,
        vad_max_speech: float = 6.0,
        partial_interval: float = 0.9,
        ecapa_model: str = DEFAULT_ECAPA_MODEL,
        diarizer_threshold: float = 0.45,
    ) -> None:
        self.isocast = isocast
        self.controller = controller
        self.work = work
        self.shared = shared
        validate_platform_engines(
            translator_backend=translator_backend, dub_engine=dub_engine
        )
        self.whisper_model = whisper_model
        self.whisper_url = whisper_url
        self.source_language = source_language
        self.target_language = target_language
        self.translator_backend = translator_backend
        self.asr_engine = asr_engine
        self.trelis_asr_model = trelis_asr_model
        self.trelis_asr_device = trelis_asr_device
        self.dub_engine = dub_engine
        self.ecapa_model = ecapa_model
        self.diarizer_threshold = float(shared.get("threshold", diarizer_threshold))
        self.stopping = threading.Event()
        self.ready = threading.Event()
        self.utterances: queue.Queue[tuple[Path, float]] = queue.Queue(maxsize=12)
        self.dub_queue: queue.Queue[tuple[dict[str, Any], str]] = queue.Queue()
        self.dub_next_at: dict[str, float] = {}
        self.dub_dir = work / "dub"
        self.dub_counter = 0
        self.thread: threading.Thread | None = None
        self.dub_thread: threading.Thread | None = None
        self.tts_lock = threading.Lock()
        self.server: WhisperServer | None = None
        self.translator: OpusTranslator | None = None
        self.foundation: FoundationLiveTranslator | None = None
        self.embedder: SpeechSpeakerEmbedder | None = None
        self.diarizer: OnlineSpeakerDiarizer
        self.siri_by_voice: dict[str, SiriLiveRenderer] = {}
        self.arbo_by_voice: dict[str, ArboLiveRenderer] = {}
        self.trelis_by_voice: dict[str, TrelisTtsRenderer] = {}
        self.speakers: list[dict[str, Any]] = []
        specs = shared.get("speakers")
        if not isinstance(specs, list) or not specs:
            raise RuntimeError("shared_mic needs a non-empty speakers list")
        for index, spec in enumerate(specs):
            engine = str(spec.get("dub_engine", self.dub_engine))
            if not IS_MACOS and engine in ("say", "siri"):
                raise RuntimeError(
                    f"dubbing engine {engine!r} requires macOS; use arbo or trelis on Linux"
                )
            speaker: dict[str, Any] = {
                "name": str(spec.get("name") or f"Speaker {index + 1}"),
                "target": str(spec.get("target") or spec.get("audio_target") or f"speaker-{index + 1}"),
                "en_key": str(spec.get("en_key", f"caption.{index + 1}.en")),
                "id_key": str(spec.get("id_key", f"caption.{index + 1}.id")),
                "dub_source": str(spec.get("dub_source", "dub")),
                "dub_engine": engine,
                "dub_voice": str(spec.get("dub_voice") or default_dub_voice(engine, index)),
                "shown": False,
                "clear_at": None,
            }
            self.speakers.append(speaker)
        self.audio = LiveAudioTap(
            isocast,
            work / "shared-mic",
            self.enqueue,
            target=str(shared.get("audio_target", "program")),
            threshold=vad_threshold,
            silence_seconds=vad_silence,
            max_speech_seconds=vad_max_speech,
        )

    def enqueue(self, path: Path, duration: float) -> None:
        try:
            self.utterances.put_nowait((path, duration))
        except queue.Full:
            try:
                self.utterances.get_nowait()
            except queue.Empty:
                pass
            try:
                self.utterances.put_nowait((path, duration))
            except queue.Full:
                pass
            print("[live:shared-mic] utterance queue full; dropped oldest", flush=True)

    def start(self) -> None:
        self.audio.start()
        self.thread = threading.Thread(target=self._run, name="live-shared-captions", daemon=True)
        self.thread.start()
        self.dub_thread = threading.Thread(target=self._dub_run, name="live-shared-dub", daemon=True)
        self.dub_thread.start()

    def _translate(self, text: str) -> tuple[str, float]:
        if not translation_wanted(self.target_language):
            return "", 0.0
        if self.source_language == self.target_language:
            return text, 0.0
        started = time.perf_counter()
        if self.translator_backend == "foundation":
            if self.foundation is None:
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
            return self.foundation.translate_text(text), (time.perf_counter() - started) * 1000.0
        if self.translator is None:
            self.translator = OpusTranslator(self.source_language, self.target_language)
        return self.translator.translate_text(text), (time.perf_counter() - started) * 1000.0

    def _clear(self, speaker: dict[str, Any]) -> None:
        if not speaker["shown"]:
            speaker["clear_at"] = None
            return
        try:
            isocast_data_set(self.isocast, speaker["en_key"], "")
            if speaker["id_key"]:
                isocast_data_set(self.isocast, speaker["id_key"], "")
        except Exception as error:
            print(f"[live:{speaker['name']}] clear failed: {error}", flush=True)
        speaker["shown"] = False
        speaker["clear_at"] = None
        print(f"[live:{speaker['name']}] captions cleared", flush=True)

    def _warm_tts(self) -> None:
        warm = self.work / "dub" / "warmup.wav"
        warm.parent.mkdir(parents=True, exist_ok=True)
        with self.tts_lock:
            for speaker in self.speakers:
                engine = speaker["dub_engine"]
                voice = speaker["dub_voice"]
                if engine not in ("arbo", "siri"):
                    continue
                try:
                    if engine == "arbo":
                        arbo = self.arbo_by_voice.get(voice)
                        if arbo is None:
                            arbo = ArboLiveRenderer(self.work, voice)
                            self.arbo_by_voice[voice] = arbo
                        arbo.render("Halo.", warm)
                        print(
                            f"[dub:{speaker['name']}] warm arbo voice={arbo.voice} load={arbo.load_ms:.0f}ms",
                            flush=True,
                        )
                    else:
                        renderer = self.siri_by_voice.get(voice)
                        if renderer is None:
                            renderer = SiriLiveRenderer(self.work, voice)
                            self.siri_by_voice[voice] = renderer
                        renderer.render("Halo.", warm)
                        print(f"[dub:{speaker['name']}] warm siri voice={voice}", flush=True)
                except Exception as error:
                    if IS_MACOS:
                        print(
                            f"[dub:{speaker['name']}] warm {engine} failed ({error}); falling back to say Damayanti",
                            flush=True,
                        )
                        speaker["dub_engine"] = "say"
                        speaker["dub_voice"] = "Damayanti"
                    else:
                        print(
                            f"[dub:{speaker['name']}] warm {engine} failed ({error}); dubbing disabled",
                            flush=True,
                        )
                        speaker["dub_engine"] = ""
                        speaker["dub_voice"] = ""
                finally:
                    warm.unlink(missing_ok=True)

    def _synthesize_dub(self, speaker: dict[str, Any], text: str) -> None:
        if not text or not self.controller.is_on("dubbing"):
            return
        self.dub_dir.mkdir(parents=True, exist_ok=True)
        safe = "".join(ch.lower() if ch.isalnum() else "-" for ch in speaker["name"]).strip("-") or "speaker"
        with self.tts_lock:
            self.dub_counter += 1
            path = self.dub_dir / f"{safe}-{self.dub_counter:05d}.wav"
            started = time.perf_counter()
            try:
                engine = str(speaker.get("dub_engine", self.dub_engine))
                if not engine:
                    return
                voice = speaker["dub_voice"]
                if engine == "trelis":
                    trelis = self.trelis_by_voice.get(voice)
                    if trelis is None:
                        trelis = TrelisTtsRenderer(self.work)
                        self.trelis_by_voice[voice] = trelis
                    trelis.render(text, path, language=self.target_language, voice=voice)
                elif engine == "arbo":
                    arbo = self.arbo_by_voice.get(voice)
                    if arbo is None:
                        arbo = ArboLiveRenderer(self.work, voice)
                        self.arbo_by_voice[voice] = arbo
                    arbo.render(text, path)
                    voice = arbo.voice
                elif engine == "siri":
                    renderer = self.siri_by_voice.get(voice)
                    if renderer is None:
                        renderer = SiriLiveRenderer(self.work, voice)
                        self.siri_by_voice[voice] = renderer
                    renderer.render(text, path)
                else:
                    if not IS_MACOS:
                        raise RuntimeError("say dubbing requires macOS; use arbo or trelis on Linux")
                    result = subprocess.run(
                        [
                            "say", "-v", voice,
                            "--file-format=WAVE",
                            "--data-format=LEI16@48000",
                            "-o", str(path), text,
                        ],
                        text=True, capture_output=True, timeout=30,
                    )
                    if result.returncode != 0:
                        raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "say failed")
                elapsed = (time.perf_counter() - started) * 1000.0
                clip_seconds = wav_duration(path)
                source_id = speaker["dub_source"]
                ready_at = self.dub_next_at.get(source_id, 0.0)
                waited = 0.0
                while True:
                    remaining = ready_at - time.monotonic()
                    if remaining <= 0:
                        break
                    if self.stopping.is_set() or not self.controller.is_on("dubbing"):
                        self.dub_next_at[source_id] = 0.0
                        print(f"[dub:{speaker['name']}] skipped {path.name}: dubbing toggled off", flush=True)
                        return
                    time.sleep(min(0.05, remaining))
                    waited += min(0.05, remaining)
                with self.controller.lock:
                    if not self.controller.state.get("dubbing", False):
                        print(f"[dub:{speaker['name']}] skipped {path.name}: dubbing toggled off", flush=True)
                        return
                    self.controller.apply_patch(
                        {"sources": [{"id": source_id, "files": [str(path)]}]}
                    )
                    self.dub_next_at[source_id] = time.monotonic() + clip_seconds + 0.05
                print(
                    f"[dub:{speaker['name']}] {path.name} engine={engine} voice={voice} "
                    f"time={elapsed:.0f}ms wait={waited * 1000.0:.0f}ms clip={clip_seconds:.2f}s text={text}",
                    flush=True,
                )
            except Exception as error:
                print(f"[dub:{speaker['name']}] failed: {error}", flush=True)

    def _dub_run(self) -> None:
        while not self.stopping.is_set():
            try:
                speaker, text = self.dub_queue.get(timeout=0.1)
            except queue.Empty:
                continue
            try:
                self._synthesize_dub(speaker, text)
            except Exception as error:
                print(f"[dub:{speaker['name']}] failed: {error}", flush=True)

    def _run(self) -> None:
        try:
            started = time.perf_counter()
            self.server = make_asr_server(
                self.asr_engine,
                whisper_model=self.whisper_model,
                work=self.work,
                language=self.source_language,
                whisper_url=self.whisper_url,
                trelis_model=self.trelis_asr_model,
                trelis_device=self.trelis_asr_device,
            )
            server_ms = (time.perf_counter() - started) * 1000.0
            mt_ms = 0.0
            translate = translation_wanted(self.target_language) and self.source_language != self.target_language
            if self.translator_backend == "opus" and translate:
                mt_started = time.perf_counter()
                self.translator = OpusTranslator(self.source_language, self.target_language)
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            elif self.translator_backend == "foundation" and translate:
                mt_started = time.perf_counter()
                self.foundation = FoundationLiveTranslator(self.work / "foundation-live")
                self.foundation.translate_text("Hello.")
                mt_ms = (time.perf_counter() - mt_started) * 1000.0
            embed_started = time.perf_counter()
            self.embedder = SpeechSpeakerEmbedder(self.ecapa_model)
            embed_load_ms = (time.perf_counter() - embed_started) * 1000.0
            self.diarizer = OnlineSpeakerDiarizer(len(self.speakers), self.diarizer_threshold)
            self._warm_tts()
            print(
                f"[live] ready whisper={server_ms:.0f}ms translator={mt_ms:.0f}ms "
                f"speakers={len(self.speakers)} diarizer=ecapa load={embed_load_ms:.0f}ms threshold={self.diarizer_threshold}",
                flush=True,
            )
            self.ready.set()
        except Exception as error:
            print(f"[live] startup failed: {error}", flush=True)
            self.stopping.set()
            self.ready.set()
            return
        while not self.stopping.is_set():
            try:
                wav, duration = self.utterances.get(timeout=0.05)
            except queue.Empty:
                now = time.monotonic()
                for speaker in self.speakers:
                    if speaker["clear_at"] is not None and now >= speaker["clear_at"]:
                        self._clear(speaker)
                continue
            try:
                embed_started = time.perf_counter()
                embedding = self.embedder.embed(wav)
                embed_ms = (time.perf_counter() - embed_started) * 1000.0
                slot, similarity, created = self.diarizer.assign(embedding)
                if slot >= len(self.speakers):
                    slot = len(self.speakers) - 1
                speaker = self.speakers[slot]
                asr_started = time.perf_counter()
                text = self.server.transcribe(wav) if self.server else ""
                asr_ms = (time.perf_counter() - asr_started) * 1000.0
                if not text:
                    print(f"[live:{speaker['name']}] empty transcript for {wav.name}", flush=True)
                    continue
                translation, mt_ms = self._translate(text)
                try:
                    isocast_data_set(self.isocast, speaker["en_key"], text)
                    if translation and speaker["id_key"]:
                        isocast_data_set(self.isocast, speaker["id_key"], translation)
                    speaker["shown"] = True
                    speaker["clear_at"] = time.monotonic() + max(2.0, min(6.0, duration + 1.2))
                    if speaker.get("target"):
                        self.controller.set_active_speaker(speaker["target"])
                    print(
                        f"[live:{speaker['name']}] {wav.name} dur={duration:.2f}s "
                        f"speaker={slot + 1} {'new' if created else 'match'} sim={similarity:.2f} "
                        f"embed={embed_ms:.0f}ms asr={asr_ms:.0f}ms mt={mt_ms:.0f}ms en={text!r} id={translation!r}",
                        flush=True,
                    )
                    if self.controller.is_on("dubbing"):
                        self.dub_queue.put((speaker, translation or text))
                except Exception as error:
                    print(f"[live:{speaker['name']}] caption publish failed: {error}", flush=True)
            except Exception as error:
                print(f"[live:shared-mic] segment failed: {error}", flush=True)
        for speaker in self.speakers:
            self._clear(speaker)

    def stop(self) -> None:
        self.stopping.set()
        self.audio.stop()
        if self.thread is not None:
            self.thread.join(timeout=5)
        if self.dub_thread is not None:
            self.dub_thread.join(timeout=5)
        try:
            self.controller.set_active_speaker(None)
        except Exception:
            pass
        if self.server is not None:
            self.server.close()
            self.server = None
        if self.foundation is not None:
            self.foundation.close()
            self.foundation = None
        for renderer in self.siri_by_voice.values():
            renderer.close()
        self.siri_by_voice.clear()
        for arbo in self.arbo_by_voice.values():
            arbo.close()
        self.arbo_by_voice.clear()
        for trelis in self.trelis_by_voice.values():
            trelis.close()
        self.trelis_by_voice.clear()


def translation_wanted(target_language: str) -> bool:
    """Whether translated captions should be produced (not None/Do not translate)."""
    return str(target_language or "").lower() not in ("", "none")


class StageController:
    """Keep Isocast toggles, face fallback, and audio routing in sync."""

    def __init__(
        self,
        config: dict[str, Any],
        isocast: str,
        caption_keys: dict[str, set[str]] | None = None,
    ) -> None:
        self.config = config
        self.isocast = isocast
        self.caption_keys = {
            key: {str(k) for k in values if str(k)}
            for key, values in (caption_keys or {}).items()
            if any(str(k) for k in values)
        }
        self.toggles = config.get("toggles", [])
        self.by_id = {toggle["id"]: toggle for toggle in self.toggles}
        self.state = {toggle["id"]: bool(toggle.get("default", True)) for toggle in self.toggles}
        self.face_rules = config.get("face_rules", [])
        self.audio_rules = config.get("audio_rules", [])
        self.active_rules = config.get("active_speakers", [])
        self.face_states: dict[str, bool] = {rule["key"]: False for rule in self.face_rules}
        self.active_target: str | None = None
        self.active_applied: tuple[bool, ...] | None = None
        self.lock = threading.RLock()

    def say(self, message: str) -> None:
        print(message, flush=True)

    def get_setup(self) -> dict[str, Any]:
        result = subprocess.run(
            [self.isocast, "get", "--json"],
            text=True,
            capture_output=True,
        )
        if result.returncode != 0:
            raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "isocast get failed")
        data = json.loads(result.stdout)
        setup = data.get("setup")
        return setup if isinstance(setup, dict) else {}

    def get_revision(self) -> int:
        result = subprocess.run(
            [self.isocast, "get", "--json"],
            text=True,
            capture_output=True,
        )
        if result.returncode != 0:
            raise RuntimeError(result.stderr.strip() or result.stdout.strip() or "isocast get failed")
        return int(json.loads(result.stdout)["revision"])

    def apply_patch(self, patch: dict[str, Any]) -> None:
        last = ""
        for _ in range(3):
            revision = self.get_revision()
            result = subprocess.run(
                [
                    self.isocast,
                    "apply",
                    "--live",
                    "--revision",
                    str(revision),
                    "--patch",
                    json.dumps(patch),
                ],
                text=True,
                capture_output=True,
            )
            if result.returncode == 0:
                return
            last = result.stderr.strip() or result.stdout.strip() or "isocast apply failed"
            if "revision" not in last.lower():
                break
        raise RuntimeError(last)

    def data_bool(self, key: str) -> bool:
        result = subprocess.run(
            [self.isocast, "data", "get", key],
            text=True,
            capture_output=True,
        )
        if result.returncode != 0:
            return False
        return result.stdout.strip().endswith("= true")

    def caption_keys_for_patch(self, patch: Any) -> set[str]:
        """The caption data keys a visibility patch toggles, found from the
        scene items it names (so every scene bound to those keys follows)."""
        if not isinstance(patch, dict):
            return set()
        scenes = patch.get("scenes")
        if not isinstance(scenes, list):
            return set()
        keys: set[str] = set()
        setup: dict[str, Any] | None = None
        for scene_patch in scenes:
            if not isinstance(scene_patch, dict):
                continue
            scene_id = scene_patch.get("id")
            items = scene_patch.get("items")
            if not isinstance(scene_id, str) or not isinstance(items, list):
                continue
            if setup is None:
                setup = self.get_setup()
            scene = next(
                (s for s in setup.get("scenes", []) if isinstance(s, dict) and s.get("id") == scene_id),
                None,
            )
            if not isinstance(scene, dict):
                continue
            for item_patch in items:
                if not isinstance(item_patch, dict) or "visible" not in item_patch:
                    continue
                ident = item_patch.get("id", item_patch.get("source"))
                item = next(
                    (
                        i
                        for i in scene.get("items", [])
                        if isinstance(i, dict) and (i.get("id") == ident or i.get("source") == ident)
                    ),
                    None,
                )
                if not isinstance(item, dict):
                    continue
                content = item.get("content")
                if isinstance(content, dict) and content.get("kind") == "text":
                    data = content.get("data")
                    if isinstance(data, str) and data:
                        keys.add(data)
        return keys

    def apply_caption_visibility(self, keys: set[str], on: bool) -> None:
        """Show or hide every text item bound to the caption keys in every
        scene, so new scenes with subtitle items follow the panel too."""
        if not keys:
            return
        setup = self.get_setup()
        scenes = []
        for scene in setup.get("scenes", []):
            if not isinstance(scene, dict) or not isinstance(scene.get("id"), str):
                continue
            items = []
            for item in scene.get("items", []):
                if not isinstance(item, dict):
                    continue
                content = item.get("content")
                if not isinstance(content, dict) or content.get("kind") != "text":
                    continue
                if content.get("data") not in keys:
                    continue
                ident = item.get("id")
                if not isinstance(ident, str):
                    continue
                if bool(item.get("visible", True)) == bool(on):
                    continue
                items.append({"id": ident, "visible": bool(on)})
            if items:
                scenes.append({"id": scene["id"], "items": items})
        if scenes:
            self.apply_patch({"scenes": scenes})

    def apply_toggle_patch(self, toggle_id: str, on: bool) -> None:
        toggle = self.by_id.get(toggle_id, {})
        patch = toggle.get("on" if on else "off")
        if patch:
            self.apply_patch(patch)
        keys = set(self.caption_keys.get(toggle_id, set()))
        explicit = toggle.get("caption_keys") or toggle.get("data_keys")
        if isinstance(explicit, list):
            keys.update(str(k) for k in explicit)
        try:
            keys.update(self.caption_keys_for_patch(patch))
        except Exception as error:
            self.say(f"caption key lookup warning: {error}")
        if keys:
            try:
                self.apply_caption_visibility(keys, bool(on))
            except Exception as error:
                self.say(f"caption visibility warning: {error}")

    def apply_audio_rules(self) -> None:
        items = []
        for rule in self.audio_rules:
            deps = rule.get("muted_when", [])
            muted = bool(deps) and all(self.state.get(dep, False) for dep in deps)
            items.append({"id": rule["source"], "audio": {"muted": muted}})
        if items:
            self.apply_patch({"sources": items})

    def apply_face_rule(self, rule: dict[str, Any], found: bool) -> None:
        gate = rule.get("gate")
        fallback = rule.get("fallback_toggle")
        enabled = True if not gate else bool(self.state.get(gate, False))
        fallback_enabled = True if not fallback else bool(self.state.get(fallback, True))
        # Keep the source visible whenever its gate is on, even while a face
        # is missing. The avatar sits above it and covers the circle; the
        # source keeps drawing so face detection can recover without a stall.
        items = [
            {"id": rule["source_item"], "visible": bool(enabled)},
        ]
        if rule.get("avatar_item"):
            items.append({
                "id": rule["avatar_item"],
                "visible": bool(enabled and (not found) and fallback_enabled),
            })
        self.apply_patch({"scenes": [{"id": rule["scene"], "items": items}]})

    def apply_active_patch(self, force: bool = False) -> None:
        if not self.active_rules:
            return
        focus_on = bool(self.state.get("active_speaker_focus", True))
        active = self.active_target if any(rule["target"] == self.active_target for rule in self.active_rules) else None
        flags = tuple(bool(focus_on and active is not None and rule["target"] != active) for rule in self.active_rules)
        if not force and flags == self.active_applied:
            return
        self.active_applied = flags
        items = []
        for rule, inactive in zip(self.active_rules, flags):
            for source_id in rule.get("sources", []):
                items.append({"id": source_id, "filters": [{"id": "dim", "enabled": inactive}]})
        if items:
            self.apply_patch({"sources": items})

    def set_active_speaker(self, target: str | None) -> None:
        with self.lock:
            if target == self.active_target:
                return
            self.active_target = target
            self.apply_active_patch()
            label = target
            if target is not None:
                for rule in self.active_rules:
                    if rule["target"] == target:
                        label = rule.get("label", target)
                        break
            self.say(f"[active] speaker={label or 'none'}")

    def refresh_faces(self, apply: bool = True) -> bool:
        changed = False
        for rule in self.face_rules:
            found = self.data_bool(rule["key"])
            previous = self.face_states.get(rule["key"])
            if previous is not found:
                changed = True
                self.face_states[rule["key"]] = found
                if apply:
                    self.apply_face_rule(rule, found)
                    self.say(f"{rule['key']}={'found' if found else 'lost'}")
        return changed

    def initialize(self) -> None:
        with self.lock:
            for toggle in self.toggles:
                self.apply_toggle_patch(toggle["id"], self.state[toggle["id"]])
            self.apply_audio_rules()
            self.apply_active_patch(force=True)
            self.refresh_faces(apply=True)

    def set_toggle(self, toggle_id: str, on: bool) -> dict[str, Any]:
        with self.lock:
            if toggle_id not in self.state:
                raise KeyError(toggle_id)
            self.state[toggle_id] = bool(on)
            self.apply_toggle_patch(toggle_id, bool(on))
            self.apply_audio_rules()
            for rule in self.face_rules:
                if toggle_id in (rule.get("gate"), rule.get("fallback_toggle")):
                    self.apply_face_rule(rule, bool(self.face_states.get(rule["key"], False)))
            if toggle_id == "active_speaker_focus":
                self.apply_active_patch()
            self.say(f"toggle {toggle_id}={'on' if on else 'off'}")
            return self.snapshot()

    def is_on(self, toggle_id: str) -> bool:
        return bool(self.state.get(toggle_id, False))

    def snapshot(self) -> dict[str, Any]:
        return {
            "toggles": [
                {
                    "id": toggle["id"],
                    "label": toggle.get("label", toggle["id"]),
                    "on": self.state[toggle["id"]],
                }
                for toggle in self.toggles
            ],
            "faces": [
                {"key": rule["key"], "found": bool(self.face_states.get(rule["key"], False))}
                for rule in self.face_rules
            ],
            "active": self.active_target,
        }

    def poll_faces(self) -> None:
        while True:
            try:
                with self.lock:
                    self.refresh_faces(apply=True)
            except Exception as error:  # keep the panel available while the engine restarts
                self.say(f"face poll: {error}")
            time.sleep(0.25)


STAGE_ENGINE_OPTIONS: tuple[tuple[str, str, tuple[tuple[str, str], ...]], ...] = (
    (
        "asr_engine",
        "Captions ASR",
        (
            ("whisper", "Whisper small.en (default, fast)"),
            ("trelis", "Trelis streaming-transcription-1 (slow model load, 20 languages)"),
        ),
    ),
    (
        "translator_backend",
        "Caption translation",
        (
            ("opus", "OPUS-MT English to Indonesian (default, fast)"),
            ("foundation", "Apple Foundation Models (optional, slower, cleaner)"),
        ),
    ),
    (
        "dub_engine",
        "Dubbing voice",
        (
            ("arbo", "ArboTTS Nina/Omar (default, open-weight Indonesian)"),
            ("say", "macOS say Damayanti (Indonesian)"),
            ("siri", "Siri voice (English only)"),
            ("trelis", "Trelis streaming TTS (slow, six languages, no Indonesian)"),
        ),
    ),
)
MACOS_ONLY_ENGINES = frozenset(("foundation", "say", "siri"))
TRANSLATOR_CHOICES = ("opus", "foundation") if IS_MACOS else ("opus",)
DUB_ENGINE_CHOICES = (
    ("arbo", "say", "siri", "trelis") if IS_MACOS else ("arbo", "trelis")
)


def stage_engine_options() -> tuple[tuple[str, str, tuple[tuple[str, str], ...]], ...]:
    """Engine options for the current platform: Apple-only engines stay on macOS."""
    options = []
    for key, label, choices in STAGE_ENGINE_OPTIONS:
        if not IS_MACOS:
            choices = tuple(item for item in choices if item[0] not in MACOS_ONLY_ENGINES)
        options.append((key, label, choices))
    return tuple(options)


class LiveStageManager:
    """Own the live caption/dub pipeline and switch its optional engines."""

    def __init__(self, factory: Callable[[dict[str, str]], Any], settings: dict[str, str]) -> None:
        self.factory = factory
        self.settings = dict(settings)
        self.lock = threading.RLock()
        self.live: Any = None

    def describe(self) -> dict[str, Any]:
        with self.lock:
            return {
                "live": self.live is not None,
                "engines": [
                    {
                        "id": key,
                        "label": label,
                        "value": self.settings.get(key, options[0][0]),
                        "options": [{"value": value, "label": text} for value, text in options],
                    }
                    for key, label, options in stage_engine_options()
                ],
            }

    def start(self) -> None:
        with self.lock:
            if self.live is not None:
                return
            self.live = self.factory(self.settings)
            if self.live is not None:
                self.live.start()

    def stop(self) -> None:
        with self.lock:
            live, self.live = self.live, None
        if live is not None:
            try:
                live.stop()
            except Exception as error:
                print(f"[live] stop failed: {error}", flush=True)

    def set_engine(self, key: str, value: str) -> dict[str, Any]:
        options = {k: {v for v, _ in opts} for k, _, opts in stage_engine_options()}
        if key not in options:
            raise KeyError(f"unknown engine setting {key!r}")
        if value not in options[key]:
            raise ValueError(f"{key} must be one of: {', '.join(sorted(options[key]))}")
        with self.lock:
            if self.settings.get(key) == value:
                return self.describe()
            self.settings[key] = value
            if self.live is not None:
                old, self.live = self.live, None
                try:
                    old.stop()
                except Exception as error:
                    print(f"[live] stop failed while switching engines: {error}", flush=True)
                self.live = self.factory(self.settings)
                if self.live is not None:
                    self.live.start()
            print(
                f"[live] engines asr={self.settings.get('asr_engine')} "
                f"translator={self.settings.get('translator_backend')} "
                f"dub={self.settings.get('dub_engine')}",
                flush=True,
            )
            return self.describe()


STAGE_HTML = """<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Speaker Stage</title>
<style>
body { background: #121a2a; color: #eef3ff; font: 16px system-ui, sans-serif; margin: 0; padding: 32px; }
main { max-width: 640px; margin: 0 auto; }
h1 { font-size: 24px; margin: 0 0 8px; }
p { color: #a9b7d0; margin: 0 0 24px; }
label { display: flex; align-items: center; gap: 14px; padding: 14px 16px; margin: 8px 0; background: #1b2740; border-radius: 10px; cursor: pointer; }
label.engine { justify-content: space-between; cursor: default; }
select { background: #121a2a; color: #eef3ff; border: 1px solid #344a6b; border-radius: 8px; padding: 8px 10px; font: inherit; max-width: 340px; }
input[type=checkbox] { width: 20px; height: 20px; accent-color: #6cc5ff; }
#status { min-height: 24px; color: #8fd3a8; }
h2 { font-size: 16px; margin: 24px 0 4px; }
.hint { font-size: 13px; margin: 0 0 12px; }
</style>
<main>
  <h1>Speaker Stage</h1>
  <p>Live toggles for the Isocast Speaker Stage.</p>
  <div id="status">Loading...</div>
  <h2>Models and engines</h2>
  <p class="hint">Changes restart the live caption and dubbing pipeline and reload its models.</p>
  <div id="engines"></div>
  <h2>Live toggles</h2>
  <div id="toggles"></div>
</main>
<script>
async function postToggle(id, on) {
  const status = document.getElementById('status');
  status.textContent = 'Applying...';
  try {
    const response = await fetch('/api/toggle?on=' + (on ? '1' : '0') + '&id=' + encodeURIComponent(id), { method: 'POST' });
    if (!response.ok) throw new Error(await response.text());
    status.textContent = 'Applied ' + id;
    render(await response.json());
  } catch (error) {
    status.textContent = 'Error: ' + error.message;
  }
}
async function postEngine(id, value) {
  const status = document.getElementById('status');
  status.textContent = 'Applying engine change...';
  try {
    const response = await fetch('/api/engine?id=' + encodeURIComponent(id) + '&value=' + encodeURIComponent(value), { method: 'POST' });
    if (!response.ok) throw new Error(await response.text());
    status.textContent = 'Applied ' + id + ' = ' + value;
    render(await response.json());
  } catch (error) {
    status.textContent = 'Error: ' + error.message;
  }
}
function renderEngines(state) {
  const root = document.getElementById('engines');
  if (!root) return;
  root.textContent = '';
  for (const engine of state.engines || []) {
    const label = document.createElement('label');
    label.className = 'engine';
    const text = document.createElement('span');
    text.textContent = engine.label;
    const select = document.createElement('select');
    select.setAttribute('aria-label', engine.label);
    for (const option of engine.options) {
      const item = document.createElement('option');
      item.value = option.value;
      item.textContent = option.label;
      if (option.value === engine.value) item.selected = true;
      select.append(item);
    }
    select.addEventListener('change', () => postEngine(engine.id, select.value));
    label.append(text, select);
    root.append(label);
  }
}
function render(state) {
  renderEngines(state);
  const root = document.getElementById('toggles');
  root.textContent = '';
  for (const toggle of state.toggles) {
    const label = document.createElement('label');
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.checked = toggle.on;
    input.addEventListener('change', () => postToggle(toggle.id, input.checked));
    const text = document.createElement('span');
    text.textContent = toggle.label;
    label.append(input, text);
    root.append(label);
  }
  const faces = state.faces.map(face => face.key + ': ' + (face.found ? 'face found' : 'avatar fallback')).join(' | ');
  if (faces) document.querySelector('p').textContent = faces;
}
async function refresh() {
  try {
    const response = await fetch('/api/state');
    if (response.ok) render(await response.json());
  } catch (error) {}
}
refresh();
setInterval(refresh, 2000);
</script>
</html>
"""


def make_stage_handler(controller: StageController, live_manager: LiveStageManager | None = None):
    def snapshot() -> dict[str, Any]:
        state = controller.snapshot()
        if live_manager is not None:
            state.update(live_manager.describe())
        return state

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:
            return

        def send_body(self, status: int, content_type: str, body: bytes) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def handle_toggle(self, query: dict[str, list[str]]) -> None:
            try:
                toggle_id = query["id"][0]
                on = query.get("on", ["1"])[0].lower() not in ("0", "false", "off", "no")
                with controller.lock:
                    controller.set_toggle(toggle_id, on)
                body = json.dumps(snapshot()).encode("utf-8")
                self.send_body(200, "application/json", body)
            except Exception as error:
                self.send_body(400, "text/plain", str(error).encode("utf-8"))

        def handle_engine(self, query: dict[str, list[str]]) -> None:
            if live_manager is None:
                self.send_body(
                    400,
                    "text/plain",
                    b"live pipeline is not enabled; start the sidecar with --live",
                )
                return
            try:
                key = query["id"][0]
                value = query["value"][0]
                live_manager.set_engine(key, value)
                body = json.dumps(snapshot()).encode("utf-8")
                self.send_body(200, "application/json", body)
            except Exception as error:
                self.send_body(400, "text/plain", str(error).encode("utf-8"))

        def do_GET(self) -> None:
            parsed = urlparse(self.path)
            if parsed.path == "/":
                self.send_body(200, "text/html; charset=utf-8", STAGE_HTML.encode("utf-8"))
            elif parsed.path == "/api/state":
                with controller.lock:
                    body = json.dumps(snapshot()).encode("utf-8")
                self.send_body(200, "application/json", body)
            elif parsed.path == "/api/toggle":
                self.handle_toggle(parse_qs(parsed.query))
            elif parsed.path == "/api/engine":
                self.handle_engine(parse_qs(parsed.query))
            else:
                self.send_body(404, "text/plain", b"not found")

        def do_POST(self) -> None:
            parsed = urlparse(self.path)
            if parsed.path == "/api/toggle":
                self.handle_toggle(parse_qs(parsed.query))
            elif parsed.path == "/api/engine":
                self.handle_engine(parse_qs(parsed.query))
            else:
                self.send_body(404, "text/plain", b"not found")

    return Handler


def command_stage(args: argparse.Namespace) -> int:
    config = json.loads(Path(args.config).expanduser().read_text(encoding="utf-8"))
    isocast = args.isocast or os.environ.get("ISOCAST_BIN") or DEFAULT_ISOCAST
    controller = StageController(
        config,
        isocast,
        caption_keys={
            "original_subtitles": {args.en_key},
            "translated_subtitles": {args.id_key},
        },
    )
    try:
        controller.initialize()
    except Exception as error:
        print(f"initial sync warning: {error}", flush=True)
    thread = threading.Thread(target=controller.poll_faces, daemon=True)
    thread.start()
    live_manager: LiveStageManager | None = None
    if getattr(args, "live", False):
        work = Path(args.work).expanduser() if args.work else Path(
            os.environ.get("ISOCAST_LIVE_WORK", DEFAULT_LIVE_WORK)
        )
        configured = config.get("live")
        shared = config.get("shared_mic")
        initial_dub_engine = args.dub_engine

        def make_live(settings: dict[str, str]) -> Any:
            common = {
                "whisper_model": Path(args.whisper_model).expanduser(),
                "whisper_url": args.whisper_url,
                "source_language": args.source_lang,
                "target_language": args.target_lang,
                "translator_backend": settings.get("translator_backend", args.live_translator),
                "asr_engine": settings.get("asr_engine", args.asr_engine),
                "trelis_asr_model": args.trelis_asr_model,
                "trelis_asr_device": args.trelis_asr_device,
                "dub_engine": settings.get("dub_engine", args.dub_engine),
                "vad_threshold": args.vad_threshold,
                "vad_silence": args.vad_silence,
                "vad_max_speech": args.vad_max_speech,
                "partial_interval": args.partial_interval,
            }
            # A panel engine switch should use that engine's own default voices
            # instead of carrying another engine's per-speaker voice names.
            changed_dub = common["dub_engine"] != initial_dub_engine
            if isinstance(shared, dict) and shared.get("speakers"):
                spec = copy.deepcopy(shared)
                if changed_dub:
                    for speaker in spec.get("speakers", []):
                        speaker.pop("dub_voice", None)
                        speaker.pop("dub_engine", None)
                return LiveSharedMicCaptioner(isocast, controller, work, spec, **common)
            if isinstance(configured, list) and configured:
                specs = copy.deepcopy(configured)
                if changed_dub:
                    for speaker in specs:
                        speaker.pop("dub_voice", None)
                        speaker.pop("dub_engine", None)
                return LiveMultiCaptioner(isocast, controller, work, specs, **common)
            return LiveCaptioner(
                isocast,
                controller,
                work,
                audio_target=args.audio_target,
                en_key=args.en_key,
                id_key=args.id_key,
                dub_source=args.dub_source,
                tts_voice=args.dub_voice if not changed_dub else "",
                **common,
            )

        live_manager = LiveStageManager(
            make_live,
            {
                "asr_engine": args.asr_engine,
                "translator_backend": args.live_translator,
                "dub_engine": args.dub_engine,
            },
        )
        live_manager.start()
        print(f"Speaker Stage live pipeline started (work {work})", flush=True)
    try:
        server = ThreadingHTTPServer(
            (args.host, args.port), make_stage_handler(controller, live_manager)
        )
    except OSError:
        if args.port == 0:
            raise
        print(
            f"Speaker Stage port {args.port} unavailable; using an ephemeral port",
            flush=True,
        )
        server = ThreadingHTTPServer(
            (args.host, 0), make_stage_handler(controller, live_manager)
        )
    port = server.server_address[1]
    print(f"Speaker Stage toggles: http://{args.host}:{port}/", flush=True)

    def stop_from_signal(signum: int, frame: Any) -> None:
        threading.Thread(target=server.shutdown, daemon=True).start()

    signal.signal(signal.SIGTERM, stop_from_signal)
    signal.signal(signal.SIGINT, stop_from_signal)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
        if live_manager is not None:
            live_manager.stop()
    return 0


def command_diarize(args: argparse.Namespace) -> int:
    """Batch multi-speaker transcription and diarization with Trelis Tiron."""
    from tiron.engine import TironEngine

    input_path = Path(args.input).expanduser()
    if not input_path.exists():
        raise SystemExit(f"input not found: {input_path}")
    work = Path(args.work).expanduser() if args.work else input_path.parent / f"{input_path.stem}-diarize"
    work.mkdir(parents=True, exist_ok=True)
    wav16 = extract_audio(input_path, work)
    started = time.perf_counter()
    engine = TironEngine(
        args.model,
        device=None if args.device == "auto" else args.device,
        dtype=None if args.dtype == "auto" else args.dtype,
        ecapa_device=args.ecapa_device,
        batch_size=None if args.batch_size <= 0 else args.batch_size,
        constrained_decoding=not args.no_constrained,
    )
    load_seconds = time.perf_counter() - started
    started = time.perf_counter()
    result = engine.transcribe(
        str(wav16),
        language=args.language,
        max_speakers=args.max_speakers,
        two_pass=args.two_pass,
    )
    elapsed = time.perf_counter() - started
    duration = float(result.get("duration") or 0.0)
    output = {
        "backend": "Trelis/tiron",
        "model": args.model,
        "load_seconds": round(load_seconds, 3),
        "elapsed_seconds": round(elapsed, 3),
        "realtime_factor": round(duration / elapsed, 3) if elapsed > 0 else None,
        **result,
    }
    out_path = Path(args.out).expanduser() if args.out else work / "diarized.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(output, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(
        f"[diarize] model={args.model} device={args.device} dtype={args.dtype} "
        f"load={load_seconds:.1f}s transcribe={elapsed:.1f}s duration={duration:.2f}s "
        f"speakers={len(result.get('speakers', []))} segments={len(result.get('segments', []))}",
        flush=True,
    )
    for segment in result.get("segments", []):
        print(
            f"[{segment.get('start', 0):.2f}-{segment.get('end', 0):.2f}] "
            f"{segment.get('speaker', 'SPEAKER')}: {segment.get('text', '')}",
            flush=True,
        )
    print(f"[diarize] wrote {out_path}", flush=True)
    return 0


def command_transcribe(args: argparse.Namespace) -> int:
    """Transcribe one audio/video file with Whisper or Trelis streaming-transcription-1."""
    input_path = Path(args.input).expanduser()
    if not input_path.exists():
        raise SystemExit(f"input not found: {input_path}")
    work = Path(args.work).expanduser() if args.work else input_path.parent / f"{input_path.stem}-transcribe"
    work.mkdir(parents=True, exist_ok=True)
    wav16 = extract_audio(input_path, work)
    started = time.perf_counter()
    if args.backend == "trelis":
        server: Any = TrelisAsrServer(
            args.model,
            work / "asr",
            language=args.language,
            device=args.device,
            dtype=args.dtype,
            max_new_tokens=args.max_new_tokens,
        )
    else:
        server = WhisperServer(Path(args.whisper_model).expanduser(), work / "whisper", language=args.language)
    load_ms = (time.perf_counter() - started) * 1000.0
    try:
        started = time.perf_counter()
        text = server.transcribe(wav16)
        transcribe_ms = (time.perf_counter() - started) * 1000.0
    finally:
        server.close()
    output = {
        "backend": "Trelis/streaming-transcription-1" if args.backend == "trelis" else "whisper.cpp",
        "model": args.model if args.backend == "trelis" else args.whisper_model,
        "language": args.language,
        "text": text,
        "load_ms": round(load_ms, 1),
        "transcribe_ms": round(transcribe_ms, 1),
        "audio": str(wav16),
    }
    out_path = Path(args.out).expanduser() if args.out else work / "transcript.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(output, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(
        f"[transcribe] backend={args.backend} language={args.language} load={load_ms:.0f}ms "
        f"transcribe={transcribe_ms:.0f}ms text={text!r}",
        flush=True,
    )
    print(f"[transcribe] wrote {out_path}", flush=True)
    return 0


def command_speak(args: argparse.Namespace) -> int:
    """Synthesize speech with Trelis streaming-text-to-speech-1 (6 languages)."""
    out_path = Path(args.out).expanduser() if args.out else Path(args.work or ".").expanduser() / "trelis-tts.wav"
    work = Path(args.work).expanduser() if args.work else out_path.parent / f"{out_path.stem}-trelis-tts"
    renderer = TrelisTtsRenderer(
        work,
        model=args.model,
        device=args.device,
        dtype=args.dtype,
        rate=args.rate,
    )
    try:
        document = renderer.render(args.text, out_path, language=args.language, voice=args.voice)
    finally:
        renderer.close()
    print(
        f"[speak] backend=trelis voice={document.get('voice')} language={document.get('language')} "
        f"load={renderer.load_ms:.0f}ms synth={float(document.get('ms', 0.0)):.0f}ms "
        f"duration={document.get('duration')}s rate={document.get('sample_rate')} out={out_path}",
        flush=True,
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="isocast-sidecar")
    sub = parser.add_subparsers(dest="command", required=True)
    captions = sub.add_parser("captions", help="Transcribe and translate a media file.")
    captions.add_argument("input", help="Video or audio file.")
    captions.add_argument("--work", default="", help="Work folder for extracted audio and output.")
    captions.add_argument("--out", default="", help="Output JSON path. Defaults to WORK/captions.json.")
    captions.add_argument("--whisper-model", default=DEFAULT_WHISPER_MODEL)
    captions.add_argument("--whisper-cli", default="")
    captions.add_argument("--source-lang", default="en")
    captions.add_argument("--target-lang", default="id")
    captions.add_argument("--translator", choices=TRANSLATOR_CHOICES, default="opus", help="Translation backend. foundation uses on-device Apple Foundation Models.")
    captions.add_argument("--print", action="store_true", help="Print the caption lines.")
    captions.set_defaults(func=command_captions)
    translate_cmd = sub.add_parser("translate", help="Translate an existing captions JSON file.")
    translate_cmd.add_argument("captions", help="Captions JSON file.")
    translate_cmd.add_argument("--out", default="", help="Output JSON path. Defaults to updating the input.")
    translate_cmd.add_argument("--work", default="", help="Work folder for backend scratch files.")
    translate_cmd.add_argument("--backend", choices=TRANSLATOR_CHOICES, default="opus")
    translate_cmd.add_argument("--source-lang", default="")
    translate_cmd.add_argument("--target-lang", default="")
    translate_cmd.set_defaults(func=command_translate)
    play = sub.add_parser("play", help="Drive Isocast caption data keys from a captions JSON file.")
    play.add_argument("captions")
    play.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    play.add_argument("--offset", type=float, default=0.0, help="Seconds to wait before playback.")
    play.add_argument("--en-key", default="caption.en", help="Data key for original-language captions.")
    play.add_argument("--id-key", default="caption.id", help="Data key for translated captions.")
    play.add_argument("--clear", action="store_true", help="Clear caption keys after the last segment.")
    play.set_defaults(func=command_play)
    fallback = sub.add_parser("fallback", help="Toggle avatar fallback scene items from face data keys.")
    fallback.add_argument("config", help="JSON rules with key, scene, hide, and show lists.")
    fallback.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    fallback.add_argument("--interval", type=float, default=0.25)
    fallback.set_defaults(func=command_fallback)
    transcribe = sub.add_parser("transcribe", help="Transcribe one audio/video file with Trelis streaming-transcription-1 or Whisper.")
    transcribe.add_argument("input", help="Audio or video file.")
    transcribe.add_argument("--out", default="", help="Output JSON path. Defaults to WORK/transcript.json.")
    transcribe.add_argument("--work", default="", help="Work folder.")
    transcribe.add_argument("--backend", choices=("trelis", "whisper"), default="trelis")
    transcribe.add_argument("--model", default=DEFAULT_TRELIS_ASR_MODEL, help="Trelis streaming-transcription-1 model folder/id.")
    transcribe.add_argument("--device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    transcribe.add_argument("--dtype", choices=("auto", "fp16", "bf16", "fp32"), default="auto")
    transcribe.add_argument("--language", default="en", help="Language code such as en or id.")
    transcribe.add_argument("--max-new-tokens", type=int, default=256)
    transcribe.add_argument("--whisper-model", default=DEFAULT_WHISPER_MODEL)
    transcribe.set_defaults(func=command_transcribe)
    speak = sub.add_parser("speak", help="Synthesize speech with Trelis streaming-text-to-speech-1 (en, fr, de, es, pt, it).")
    speak.add_argument("text", help="Text to speak.")
    speak.add_argument("--out", default="", help="Output WAV path.")
    speak.add_argument("--work", default="", help="Work folder.")
    speak.add_argument("--model", default=DEFAULT_TRELIS_TTS_MODEL, help="Trelis streaming-text-to-speech-1 model folder.")
    speak.add_argument("--voice", default="en-us-female", help="Voice id or dialect from voices/catalog.json.")
    speak.add_argument("--language", default="en", help="en, fr, de, es, pt, or it.")
    speak.add_argument("--device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    speak.add_argument("--dtype", choices=("fp32", "bf16", "fp16"), default="fp32")
    speak.add_argument("--rate", type=int, default=48000)
    speak.set_defaults(func=command_speak)
    diarize = sub.add_parser("diarize", help="Batch multi-speaker transcription and diarization with Trelis Tiron (open weights, Apple Silicon/CPU/GPU).")
    diarize.add_argument("input", help="Multi-speaker audio or video file.")
    diarize.add_argument("--out", default="", help="Output JSON path. Defaults to WORK/diarized.json.")
    diarize.add_argument("--work", default="", help="Work folder for extracted audio and output.")
    diarize.add_argument("--model", default=DEFAULT_TIRON_MODEL, help="Trelis Tiron model id or local folder.")
    diarize.add_argument("--device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    diarize.add_argument("--dtype", choices=("auto", "fp16", "bf16", "fp32"), default="auto")
    diarize.add_argument("--ecapa-device", choices=("cpu", "mps"), default="cpu")
    diarize.add_argument("--language", default="en", help="Whisper language code, e.g. en, id, auto.")
    diarize.add_argument("--max-speakers", type=int, default=8, help="Maximum speaker identities (1 to 8).")
    diarize.add_argument("--two-pass", action="store_true", help="Run Tiron's staggered second decode pass (whole meetings; slower).")
    diarize.add_argument("--no-constrained", action="store_true", help="Disable Tiron's grammar-constrained decoding (faster, lower accuracy).")
    diarize.add_argument("--batch-size", type=int, default=0, help="Override Tiron chunk batch size (0 picks the device default).")
    diarize.set_defaults(func=command_diarize)
    stage = sub.add_parser("stage", help="Serve live toggles for the Speaker Stage setup.")
    stage.add_argument("config", help="JSON toggle and fallback configuration.")
    stage.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    stage.add_argument("--host", default="127.0.0.1")
    stage.add_argument("--port", type=int, default=8787)
    stage.add_argument("--live", action="store_true", help="Run live PCM captions, translation, and toggle-gated dubbing alongside the panel.")
    stage.add_argument("--work", default="", help="Work folder for live WAV clips and logs.")
    stage.add_argument("--whisper-model", default=DEFAULT_WHISPER_MODEL)
    stage.add_argument("--whisper-url", default="", help="Use an already-running whisper-server instead of starting one.")
    stage.add_argument("--audio-target", default="program", help="Audio tap target: program mix or a source id before the mix (e.g. reading).")
    stage.add_argument("--source-lang", default="en")
    stage.add_argument("--target-lang", default="id")
    stage.add_argument("--live-translator", choices=TRANSLATOR_CHOICES, default="opus")
    stage.add_argument("--asr-engine", choices=("whisper", "trelis"), default="whisper", help="Live ASR backend: whisper (default) or Trelis streaming-transcription-1 (slow model load, 20 languages).")
    stage.add_argument("--trelis-asr-model", default=DEFAULT_TRELIS_ASR_MODEL)
    stage.add_argument("--trelis-asr-device", choices=("auto", "mps", "cpu", "cuda"), default="auto")
    stage.add_argument("--en-key", default="caption.en")
    stage.add_argument("--id-key", default="caption.id")
    stage.add_argument("--dub-source", default="dub", help="Live setup source whose files are replaced with each new dub clip.")
    stage.add_argument("--dub-voice", default="", help="Voice for live dubbing. Defaults per engine: nina (arbo, open-weight; omar is the male voice), Damayanti (say/siri). Siri also accepts a say-voice alias/identifier.")
    stage.add_argument("--dub-engine", choices=DUB_ENGINE_CHOICES, default="arbo", help="Live dubbing voice engine: arbo (open-weight ArboTTS Nina/Omar ONNX via a warm helper, default), say (macOS say, e.g. Damayanti), siri (AVSpeechSynthesizer via say-voice resolution), or trelis (Trelis streaming TTS, 6 languages, slow on M1).")
    stage.add_argument("--vad-threshold", type=float, default=0.02)
    stage.add_argument("--vad-silence", type=float, default=0.45)
    stage.add_argument("--vad-max-speech", type=float, default=6.0)
    stage.add_argument("--partial-interval", type=float, default=0.9, help="Seconds between interim (partial) caption updates while someone is speaking; 0 disables partials.")
    stage.set_defaults(func=command_stage)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args) or 0)


if __name__ == "__main__":
    raise SystemExit(main())

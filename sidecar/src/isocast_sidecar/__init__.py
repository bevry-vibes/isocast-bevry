"""Local caption, translation, and caption playback helpers for Isocast."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

DEFAULT_WHISPER_MODEL = (
    "<SCRATCH_VOLUME>/Projects/isocast/models/whisper/ggml-small.en-q5_1.bin"
)
DEFAULT_ISOCAST = "/Applications/Isocast.app/Contents/MacOS/isocast"
TRANSLATION_MODELS = {
    ("en", "id"): "Helsinki-NLP/opus-mt-en-id",
    ("id", "en"): "Helsinki-NLP/opus-mt-id-en",
}


def run(command: list[str], *, quiet: bool = False) -> subprocess.CompletedProcess[str]:
    if not quiet:
        print("+", " ".join(command), flush=True)
    return subprocess.run(command, check=True, text=True, capture_output=True)


def extract_audio(source: Path, work: Path) -> Path:
    """Return a 16 kHz mono WAV for whisper-cli."""
    if source.suffix.lower() == ".wav":
        return source
    work.mkdir(parents=True, exist_ok=True)
    m4a = work / "audio.m4a"
    wav = work / "audio-16k.wav"
    run([
        "avconvert",
        "--source", str(source),
        "--preset", "PresetAppleM4A",
        "--output", str(m4a),
        "--replace",
    ])
    run([
        "afconvert",
        "-f", "WAVE",
        "-d", "LEI16@16000",
        str(m4a),
        str(wav),
    ])
    return wav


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


def translate(
    segments: list[dict[str, Any]],
    *,
    source_language: str,
    target_language: str,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if source_language == target_language:
        return segments, {"seconds": 0.0, "model": None}
    model_name = TRANSLATION_MODELS.get((source_language, target_language))
    if model_name is None:
        raise SystemExit(
            f"no local translation model for {source_language} -> {target_language}; "
            f"available: {', '.join(f'{a}->{b}' for a, b in TRANSLATION_MODELS)}"
        )
    import torch
    from transformers import AutoModelForSeq2SeqLM, AutoTokenizer

    started = time.perf_counter()
    tokenizer = AutoTokenizer.from_pretrained(model_name)
    # OPUS-MT checkpoints use a legacy pickle format; the Hugging Face repo is trusted.
    model = AutoModelForSeq2SeqLM.from_pretrained(model_name, weights_only=False)
    model.eval()
    translated: list[dict[str, Any]] = []
    for segment in segments:
        inputs = tokenizer([segment["text"]], return_tensors="pt", padding=True, truncation=True)
        with torch.no_grad():
            output = model.generate(**inputs, max_new_tokens=256)
        text = tokenizer.batch_decode(output, skip_special_tokens=True)[0].strip()
        translated.append({**segment, "translation": text})
    elapsed = time.perf_counter() - started
    return translated, {"seconds": round(elapsed, 2), "model": model_name}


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
    segments, mt = translate(
        segments,
        source_language=args.source_lang,
        target_language=args.target_lang,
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
        isocast_data_set(isocast, "caption.en", str(segment.get("text", "")))
        translation = segment.get("translation")
        if translation:
            isocast_data_set(isocast, "caption.id", str(translation))
        print(f"[{time.perf_counter() - started:>6.2f}] {segment.get('text', '')}", flush=True)
        hold = started + end - time.perf_counter()
        if hold > 0:
            time.sleep(hold)
    if args.clear:
        isocast_data_set(isocast, "caption.en", "")
        isocast_data_set(isocast, "caption.id", "")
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
                visible = {
                    "hide": rule.get("show", []) if found else rule.get("hide", []),
                    "show": rule.get("hide", []) if found else rule.get("show", []),
                }
                live = subprocess.run([isocast, "get", "--json"], text=True, capture_output=True, check=True)
                revision = json.loads(live.stdout)["revision"]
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
    captions.add_argument("--print", action="store_true", help="Print the caption lines.")
    captions.set_defaults(func=command_captions)
    play = sub.add_parser("play", help="Drive Isocast caption data keys from a captions JSON file.")
    play.add_argument("captions")
    play.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    play.add_argument("--offset", type=float, default=0.0, help="Seconds to wait before playback.")
    play.add_argument("--clear", action="store_true", help="Clear caption keys after the last segment.")
    play.set_defaults(func=command_play)
    fallback = sub.add_parser("fallback", help="Toggle avatar fallback scene items from face data keys.")
    fallback.add_argument("config", help="JSON rules with key, scene, hide, and show lists.")
    fallback.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    fallback.add_argument("--interval", type=float, default=0.25)
    fallback.set_defaults(func=command_fallback)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args) or 0)


if __name__ == "__main__":
    raise SystemExit(main())

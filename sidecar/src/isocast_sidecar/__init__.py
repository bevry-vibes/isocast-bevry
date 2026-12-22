"""Local caption, translation, and caption playback helpers for Isocast."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any
from urllib.parse import parse_qs, urlparse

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


def translate_foundation(
    segments: list[dict[str, Any]],
    *,
    source_language: str,
    target_language: str,
    work: Path,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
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


class StageController:
    """Keep Isocast toggles, face fallback, and audio routing in sync."""

    def __init__(self, config: dict[str, Any], isocast: str) -> None:
        self.config = config
        self.isocast = isocast
        self.toggles = config.get("toggles", [])
        self.by_id = {toggle["id"]: toggle for toggle in self.toggles}
        self.state = {toggle["id"]: bool(toggle.get("default", True)) for toggle in self.toggles}
        self.face_rules = config.get("face_rules", [])
        self.audio_rules = config.get("audio_rules", [])
        self.face_states: dict[str, bool] = {rule["key"]: False for rule in self.face_rules}
        self.lock = threading.RLock()

    def say(self, message: str) -> None:
        print(message, flush=True)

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

    def apply_toggle_patch(self, toggle_id: str, on: bool) -> None:
        toggle = self.by_id.get(toggle_id, {})
        patch = toggle.get("on" if on else "off")
        if patch:
            self.apply_patch(patch)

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
            self.say(f"toggle {toggle_id}={'on' if on else 'off'}")
            return self.snapshot()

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
        }

    def poll_faces(self) -> None:
        while True:
            try:
                with self.lock:
                    self.refresh_faces(apply=True)
            except Exception as error:  # keep the panel available while the engine restarts
                self.say(f"face poll: {error}")
            time.sleep(0.25)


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
input[type=checkbox] { width: 20px; height: 20px; accent-color: #6cc5ff; }
#status { min-height: 24px; color: #8fd3a8; }
</style>
<main>
  <h1>Speaker Stage</h1>
  <p>Live toggles for the Isocast Speaker Stage.</p>
  <div id="status">Loading...</div>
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
function render(state) {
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


def make_stage_handler(controller: StageController):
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
                    snapshot = controller.set_toggle(toggle_id, on)
                body = json.dumps(snapshot).encode("utf-8")
                self.send_body(200, "application/json", body)
            except Exception as error:
                self.send_body(400, "text/plain", str(error).encode("utf-8"))

        def do_GET(self) -> None:
            parsed = urlparse(self.path)
            if parsed.path == "/":
                self.send_body(200, "text/html; charset=utf-8", STAGE_HTML.encode("utf-8"))
            elif parsed.path == "/api/state":
                with controller.lock:
                    body = json.dumps(controller.snapshot()).encode("utf-8")
                self.send_body(200, "application/json", body)
            elif parsed.path == "/api/toggle":
                self.handle_toggle(parse_qs(parsed.query))
            else:
                self.send_body(404, "text/plain", b"not found")

        def do_POST(self) -> None:
            parsed = urlparse(self.path)
            if parsed.path == "/api/toggle":
                self.handle_toggle(parse_qs(parsed.query))
            else:
                self.send_body(404, "text/plain", b"not found")

    return Handler


def command_stage(args: argparse.Namespace) -> int:
    config = json.loads(Path(args.config).expanduser().read_text(encoding="utf-8"))
    isocast = args.isocast or os.environ.get("ISOCAST_BIN") or DEFAULT_ISOCAST
    controller = StageController(config, isocast)
    try:
        controller.initialize()
    except Exception as error:
        print(f"initial sync warning: {error}", flush=True)
    thread = threading.Thread(target=controller.poll_faces, daemon=True)
    thread.start()
    server = ThreadingHTTPServer((args.host, args.port), make_stage_handler(controller))
    print(f"Speaker Stage toggles: http://{args.host}:{args.port}/", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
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
    captions.add_argument("--translator", choices=("opus", "foundation"), default="opus", help="Translation backend. foundation uses on-device Apple Foundation Models.")
    captions.add_argument("--print", action="store_true", help="Print the caption lines.")
    captions.set_defaults(func=command_captions)
    translate_cmd = sub.add_parser("translate", help="Translate an existing captions JSON file.")
    translate_cmd.add_argument("captions", help="Captions JSON file.")
    translate_cmd.add_argument("--out", default="", help="Output JSON path. Defaults to updating the input.")
    translate_cmd.add_argument("--work", default="", help="Work folder for backend scratch files.")
    translate_cmd.add_argument("--backend", choices=("opus", "foundation"), default="opus")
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
    stage = sub.add_parser("stage", help="Serve live toggles for the Speaker Stage setup.")
    stage.add_argument("config", help="JSON toggle and fallback configuration.")
    stage.add_argument("--isocast", default="", help="Path to the isocast CLI.")
    stage.add_argument("--host", default="127.0.0.1")
    stage.add_argument("--port", type=int, default=8787)
    stage.set_defaults(func=command_stage)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args) or 0)


if __name__ == "__main__":
    raise SystemExit(main())

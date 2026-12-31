//! Short open-weight model notes shown on model dropdown options and under
//! the selected field: maker, licence, where it runs and a performance note.

/// A concise summary for one option of a model-like dropdown, or `None` for
/// ordinary choices (modes, languages, alignments, and so on).
pub fn summary(field: &str, value: &str) -> Option<String> {
    let text = match (field, value) {
        ("asr_engine", "whisper") => {
            "Maker: OpenAI Whisper via whisper.cpp (ggml-org) · License: MIT · Runs locally and offline in-process · Fast small.en / multilingual small weights; performance unmeasured."
        }
        ("asr_engine", "trelis") => {
            "Maker: Trelis · License: proprietary streaming service · Cloud model, not bundled or open-weight · Slower model load and needs connectivity; not included in this build."
        }
        ("vad", "silero") => {
            "Silero VAD v5 · License: MIT (upstream model; tinyasr Apache-2.0 runtime) · Native pure-Rust ONNX runtime through the tinyasr crate, no ONNX Runtime library needed · ~2.2 MB cached model; measured 0.12 ms per 512-sample frame on M1 CPU, more robust than energy VAD in noise."
        }
        ("asr_engine", "tiny_asr") => {
            "Maker: TinyASR · License: Apache-2.0 (Silero VAD MIT) · Runs locally and offline in-process via the native Rust tinyasr crate · English and Indonesian packs (about 35 MB each); measured 46-74x realtime on M1, accuracy below Whisper on Indonesian/shared-mic fixtures."
        }
        ("asr_engine", "peel") => {
            "Maker: BananaPeelLabs Peel Listen 1 · License: Apache-2.0 · Runs locally and offline in-process via ONNX Runtime · English only, 71 MB weights; measured 11-38x realtime on M1."
        }
        ("asr_engine", "kirinki") => {
            "Maker: Feanor Labs Kirinki-110M · License: CC-BY-4.0 (ASR weights) and Apache-2.0 (bundled tools) · Runs locally and offline in-process via ONNX Runtime · English only, 73-190x realtime measured on M1; raw ASR without the Edit-14M cleanup pass."
        }
        ("asr_engine", "cohere") => {
            "Maker: Cohere Transcribe 2.0 Nano (450M, 4-bit ONNX conversion by Earshot) · License: Apache-2.0 · Runs locally and offline in-process via ONNX Runtime · 14 languages including English, no Indonesian; measured on M1 at 14.46 s shared-mic audio in 1.36 s debug (about 10x realtime)."
        }
        ("asr_engine", "parakeet") => {
            "Maker: NVIDIA Parakeet Ultra via Discourse's 4-bit ONNX conversion · License: CC-BY-4.0 · Runs locally and offline in-process via ONNX Runtime · 25 European languages including English, no Indonesian; measured on M1 at 14.46 s shared-mic audio in 1.24 s Python CPU trial (about 11x realtime)."
        }
        ("asr_engine", "parakeet_redux") => {
            "Maker: NVIDIA Parakeet Redux via Discourse's 2-bit ONNX conversion · License: CC-BY-4.0 · Runs locally and offline in-process via ONNX Runtime · smaller/faster 25 European languages including English, no Indonesian; measured on M1 at 14.46 s shared-mic audio in 0.94 s Python CPU trial."
        }
        ("asr_engine", "desert_ant") => {
            "Maker: Desert Ant · License: open-weight via the installed desertant model · Runs locally and offline through the desertant CLI after a model pull · 25 languages with auto-detect; slower CLI calls, performance unmeasured."
        }
        ("translator_backend", "opus") => {
            "Maker: Helsinki-NLP OPUS-MT (Xenova ONNX ports) · License: Apache-2.0 · Runs locally and offline in-process · Lightweight CPU-friendly translation; performance unmeasured."
        }
        ("translator_backend", "foundation") => {
            "Maker: Apple Foundation Models · License: Apple platform terms · On-device macOS 26+ Apple Intelligence, not bundled · Slower but cleaner translation when available; not included in this build."
        }
        ("tts_engine", "arbo") => {
            "Maker: ARBO-TEAM ArboTTS · License: Apache-2.0 · Runs locally and offline in-process via ONNX · Nina/Omar fp32 voices (~64 MB); CPU load depends on synthesis length, performance unmeasured."
        }
        ("tts_engine", "echo_air") => {
            "Maker: webAI (Echo-Air, a 4-bit build of Gradium Phonon 31m) · Model license: webAI Non-Commercial License 1.0 · Runtime: ptts CLI (native backend, no PyTorch; MIT OR Apache-2.0) · Runs locally and offline on CPU; English only (about 55 MB). Measured about 5.5 s for 4.1 s audio including load on M1."
        }
        ("tts_engine", "atlas") => {
            "Maker: devpatel19 atlas-tts (945,296 parameters, 8 MB) · License: Apache-2.0 · Runs locally and offline through the native atlas-macos-arm64 / atlas-linux-x86_64 helper (set ISOCAST_ATLAS_TTS_BIN or put it on PATH) · English only, one fixed 24 kHz voice; measured 1,173x realtime on one M1 core for a 10.8 s clip in the trial."
        }
        ("tts_engine", "zonos3") => {
            "Maker: Zyphra ZONOS3-Mini · License: Apache-2.0 · Native C++ zonos3-server helper (MIT runtime) with GGUF weights (~1.16 GB), runs locally and offline on Apple silicon Metal · 43 languages including English and Indonesian, zero-shot voice cloning; 16-30 s server startup on M1, conditioned 1.56-2.39x realtime."
        }
        ("tts_engine", "say") => {
            "Maker: Apple macOS say voices · License: bundled macOS system voices · Runs locally and offline through the system voice engine · Quality and availability vary by installed voice; performance unmeasured."
        }
        ("tts_engine", "siri") => {
            "Maker: Apple Siri voices · License: macOS system service · Optional adapter is not available in this build · Cannot be used until an adapter is added."
        }
        ("voice", "nina") => {
            "ArboTTS Nina v3.0.0 · Maker: ARBO-TEAM · License: Apache-2.0 · Local/offline ONNX voice, about 64 MB · Performance unmeasured."
        }
        ("voice", "omar") => {
            "ArboTTS Omar v3.1.0 · Maker: ARBO-TEAM · License: Apache-2.0 · Local/offline ONNX voice, about 64 MB · Performance unmeasured."
        }
        ("voice", "default") => {
            "Default voice · For Echo-Air: webAI/Gradium, webAI Non-Commercial License 1.0, local GGUF, English only. For atlas-tts: devpatel19, Apache-2.0, one fixed English voice through the native helper. For ZONOS3-Mini: Zyphra, Apache-2.0, unconditional/default speaker via local zonos3-server."
        }
        ("voice", "Samantha") => {
            "macOS Samantha system voice · Maker: Apple · License: bundled macOS voice · Local/offline system TTS; performance unmeasured."
        }
        ("voice", "Damayanti") => {
            "macOS Damayanti Indonesian system voice · Maker: Apple · License: bundled macOS voice · Local/offline system TTS; performance unmeasured."
        }
        ("face_model", "builtin") => {
            "Maker: OpenCV Zoo YuNet · License: MIT · Bundled and runs locally and offline in-process via tract · Small, fast face detector; no model download; performance unmeasured."
        }
        ("face_model", "desert_ant") => {
            "Maker: Desert Ant Face · License: open-weight via the installed desertant model · Runs locally and offline through the desertant CLI after a model pull · Stronger Face Lookup descriptors, slower CLI inference, performance unmeasured."
        }
        ("backend", "modnet") => {
            "Maker: MODNet (Zhang et al.) · License: Apache-2.0 · Runs locally and offline through the ONNX Runtime helper with tract fallback · Realtime portrait matting; GPU load and performance unmeasured."
        }
        ("backend", "pphumanseg") => {
            "Maker: PaddleSeg PP-HumanSeg · License: Apache-2.0 · Runs locally and offline in-process via tract · Bundled alternative matte backend; performance unmeasured."
        }
        _ => return None,
    };
    Some(text.to_owned())
}

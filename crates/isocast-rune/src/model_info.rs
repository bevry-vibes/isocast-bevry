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

//! ZONOS3-Mini TTS through the native C++ zonos3-server helper.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::offline::read_wav_mono;
use crate::registry::ModelRegistry;
use crate::tts::TtsAudio;
use crate::vad::resample;

/// Locate the native zonos3-server helper: explicit override, PATH, then
/// common install locations.
pub fn binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ISOCAST_ZONOS3_SERVER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) {
        "zonos3-server.exe"
    } else {
        "zonos3-server"
    };
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let mut candidates = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        candidates.push(PathBuf::from(home).join(".local").join("bin").join(name));
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        candidates.push(PathBuf::from(dir).join(name));
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn available() -> bool {
    binary().is_some()
}

/// Ensure the ZONOS3-Mini GGUF files are cached and return the model directory.
pub fn ensure_model(registry: &ModelRegistry) -> Result<PathBuf> {
    let spec = ModelRegistry::spec("zonos3-mini")?;
    registry.ensure(spec, &mut |_, _| {})?;
    Ok(registry.dir(spec))
}

pub fn model_ready(registry: &ModelRegistry) -> bool {
    ModelRegistry::spec("zonos3-mini")
        .map(|spec| registry.status(spec).installed)
        .unwrap_or(false)
}

/// A running native zonos3-server child process.
pub struct Zonos3 {
    child: Child,
    port: u16,
}

impl Zonos3 {
    pub fn start(registry: &ModelRegistry) -> Result<Self> {
        let dir = ensure_model(registry)?;
        let bin = binary().context(
            "ZONOS3-Mini needs the native zonos3-server helper (build Zyphra/ZONOS3 servers/ggml or set ISOCAST_ZONOS3_SERVER)",
        )?;
        let backbone = dir.join("backbone-ptq.gguf");
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .context("finding a local port for zonos3-server")?;
        let port = listener.local_addr()?.port();
        drop(listener);
        let child = Command::new(&bin)
            .arg(&backbone)
            .arg("--port")
            .arg(port.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("could not run {}", bin.display()))?;
        let mut server = Self { child, port };
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(status) = server.child.try_wait().context("checking zonos3-server")? {
                bail!("zonos3-server exited during startup: {status}");
            }
            let url = format!("http://127.0.0.1:{}/v2/capabilities", server.port);
            if ureq::get(&url).call().is_ok() {
                return Ok(server);
            }
            if Instant::now() >= deadline {
                let _ = server.child.kill();
                let _ = server.child.wait();
                bail!("timed out waiting for zonos3-server to become ready");
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub fn synthesize(&self, text: &str) -> Result<TtsAudio> {
        let began = Instant::now();
        let url = format!("http://127.0.0.1:{}/v2/generate", self.port);
        let body = serde_json::to_vec(&serde_json::json!({
            "text": text,
            "stream": false,
            "format": "wav",
            "seed": 1,
        }))?;
        let mut response = ureq::post(&url)
            .header("Content-Type", "application/json")
            .send(&body)
            .map_err(|err| anyhow::anyhow!("zonos3-server generate failed: {err}"))?;
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .read_to_end(&mut bytes)
            .context("reading zonos3-server response")?;
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "isocast-zonos3-{}-{unique}.wav",
            std::process::id()
        ));
        std::fs::write(&path, &bytes).with_context(|| format!("writing {}", path.display()))?;
        let read = read_wav_mono(&path);
        let _ = std::fs::remove_file(&path);
        let (rate, samples) = read?;
        let samples = if rate == 48_000 {
            samples
        } else {
            resample(&samples, rate, 48_000)
        };
        if samples.is_empty() {
            bail!("ZONOS3-Mini returned no audio");
        }
        Ok(TtsAudio {
            samples,
            elapsed_ms: began.elapsed().as_secs_f64() * 1000.0,
        })
    }
}

impl Drop for Zonos3 {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

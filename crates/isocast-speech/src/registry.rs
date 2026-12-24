//! Model registry, cache paths, checksum verification and downloads.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail};
use isocast_protocol::SpeechModelStatus;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// What a model does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Asr,
    Translate,
    Tts,
    Speaker,
    Matte,
}

impl ModelKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Asr => "asr",
            Self::Translate => "translate",
            Self::Tts => "tts",
            Self::Speaker => "speaker",
            Self::Matte => "matte",
        }
    }
}

/// One downloadable open-weight model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: ModelKind,
    pub license: &'static str,
    pub subdir: &'static str,
    pub filename: &'static str,
    pub url: Option<&'static str>,
    pub sha256: Option<&'static str>,
    pub size: Option<u64>,
}

impl ModelSpec {
    /// The environment variable that overrides this model's cache directory
    /// or file, kept compatible with the retired sidecar.
    fn env_dir(&self) -> Option<(&'static str, bool)> {
        match self.id {
            "whisper-small-en" | "whisper-small" => Some(("ISOCAST_WHISPER_MODEL", false)),
            "arbotts-nina" | "arbotts-omar" => Some(("ISOCAST_ARBOTTS_DIR", true)),
            "modnet-photographic" => Some(("ISOCAST_MODNET_MODEL", false)),
            "ecapa-voxceleb" => Some(("ISOCAST_ECAPA_MODEL", false)),
            _ => None,
        }
    }
}

/// The models the native speech subsystem knows about.
pub const MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "whisper-small-en",
        name: "Whisper small.en q5_1",
        kind: ModelKind::Asr,
        license: "MIT",
        subdir: "whisper",
        filename: "ggml-small.en-q5_1.bin",
        url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
        ),
        sha256: Some("bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30"),
        size: Some(190_098_681),
    },
    ModelSpec {
        id: "whisper-small",
        name: "Whisper small multilingual q5_1",
        kind: ModelKind::Asr,
        license: "MIT",
        subdir: "whisper",
        filename: "ggml-small-q5_1.bin",
        url: Some("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin"),
        sha256: Some("ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb"),
        size: Some(190_085_487),
    },
    ModelSpec {
        id: "arbotts-nina",
        name: "ArboTTS Nina v3.0.0",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "arbotts",
        filename: "arbotts_v3_nina_fp32.onnx",
        url: Some(
            "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.0.0/arbotts_v3_nina_fp32.onnx",
        ),
        sha256: Some("27c8d32d25c6ac85aad9e924533ba3d2fde307f9ac380ec43b47f2027b312e68"),
        size: Some(63_516_051),
    },
    ModelSpec {
        id: "arbotts-omar",
        name: "ArboTTS Omar v3.1.0",
        kind: ModelKind::Tts,
        license: "Apache-2.0",
        subdir: "arbotts",
        filename: "arbotts_v3_omar_fp32.onnx",
        url: Some(
            "https://github.com/ARBO-TEAM/arboTTS/releases/download/v3.1.0/arbotts_v3_omar_fp32.onnx",
        ),
        sha256: Some("1eedc8adf9c65f6847a76e73b27c96d8c5c4377bd1e174df97fe920513427837"),
        size: Some(63_516_051),
    },
    ModelSpec {
        id: "opus-mt-en-id-encoder",
        name: "OPUS-MT English to Indonesian encoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "encoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/onnx/encoder_model_quantized.onnx",
        ),
        sha256: Some("9bfc9cf0f400f86ec11da24b2f56380fcfabab17fb2dbcf7bb4c1754b7076e24"),
        size: Some(47_674_781),
    },
    ModelSpec {
        id: "opus-mt-en-id-decoder",
        name: "OPUS-MT English to Indonesian decoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "decoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/onnx/decoder_model_quantized.onnx",
        ),
        sha256: Some("d46dea5d13bec5ed7552baa5c0917e0d3dfa32e14fb7f09eae534c50d0cfb42f"),
        size: Some(54_576_321),
    },
    ModelSpec {
        id: "opus-mt-en-id-tokenizer",
        name: "OPUS-MT English to Indonesian tokenizer",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-en-id",
        filename: "tokenizer.json",
        url: Some("https://huggingface.co/Xenova/opus-mt-en-id/resolve/main/tokenizer.json"),
        sha256: Some("a14ba2391d9a1a4be8d6515590d1dcdf548a7701caf2eb431070784f23e06861"),
        size: Some(5_291_338),
    },
    ModelSpec {
        id: "opus-mt-id-en-encoder",
        name: "OPUS-MT Indonesian to English encoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "encoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/onnx/encoder_model_quantized.onnx",
        ),
        sha256: Some("c5ab889ecf81e120e53f0f39800c0609d8d77b6c4a32212d73a85e3cfeb66293"),
        size: Some(47_674_782),
    },
    ModelSpec {
        id: "opus-mt-id-en-decoder",
        name: "OPUS-MT Indonesian to English decoder",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "decoder_model_quantized.onnx",
        url: Some(
            "https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/onnx/decoder_model_quantized.onnx",
        ),
        sha256: Some("e72a8b1062477950b6464b1fcfb37a99c196618e5bb67222451472ea52e98090"),
        size: Some(54_576_322),
    },
    ModelSpec {
        id: "opus-mt-id-en-tokenizer",
        name: "OPUS-MT Indonesian to English tokenizer",
        kind: ModelKind::Translate,
        license: "Apache-2.0",
        subdir: "opus-mt-id-en",
        filename: "tokenizer.json",
        url: Some("https://huggingface.co/Xenova/opus-mt-id-en/resolve/main/tokenizer.json"),
        sha256: Some("a14ba2391d9a1a4be8d6515590d1dcdf548a7701caf2eb431070784f23e06861"),
        size: Some(5_291_338),
    },
    ModelSpec {
        id: "ecapa-voxceleb",
        name: "ECAPA-TDNN VoxCeleb speaker embedding",
        kind: ModelKind::Speaker,
        license: "Apache-2.0",
        subdir: "ecapa",
        filename: "ecapa-any-length.onnx",
        url: Some(
            "https://huggingface.co/kenrunio/transcriber-speaker-onnx/resolve/4467ef1f92829ca0ff4bbdaa70d31f7d7d25c12c/ecapa-any-length.onnx",
        ),
        sha256: Some("700b63064ee98981186f59f247d28e56f7f6ab265d8b50ebb450db5a8ce21dc7"),
        size: Some(84_251_116),
    },
    ModelSpec {
        id: "modnet-photographic",
        name: "MODNet photographic",
        kind: ModelKind::Matte,
        license: "Apache-2.0",
        subdir: "modnet",
        filename: "modnet_photographic.onnx",
        url: None,
        sha256: Some("5069a5e306b9f5e9f4f2b0360264c9f8ea13b257c7c39943c7cf6a2ec3a102ae"),
        size: Some(25_969_398),
    },
];

/// Locate a model in the cache.
#[derive(Debug, Clone)]
pub struct ModelRegistry {
    root: PathBuf,
}

impl Default for ModelRegistry {
    fn default() -> Self {
        Self::new(default_cache_root())
    }
}

impl ModelRegistry {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn spec(id: &str) -> Result<&'static ModelSpec> {
        MODELS
            .iter()
            .find(|spec| spec.id == id)
            .ok_or_else(|| anyhow!("unknown model {id:?}"))
    }

    pub fn specs(&self) -> &'static [ModelSpec] {
        MODELS
    }

    /// The expected path of a model, honouring legacy override variables.
    pub fn path(&self, spec: &ModelSpec) -> PathBuf {
        if let Some((env, dir)) = spec.env_dir()
            && let Ok(value) = std::env::var(env)
            && !value.is_empty()
        {
            let path = PathBuf::from(value);
            return if dir { path.join(spec.filename) } else { path };
        }
        self.root.join(spec.subdir).join(spec.filename)
    }

    /// Whether the model file exists and matches its recorded size.
    pub fn status(&self, spec: &ModelSpec) -> SpeechModelStatus {
        // The matte model is compiled into isocast-engine rather than
        // downloaded into the cache; it is ready without a cache file.
        if spec.id == "modnet-photographic" {
            return SpeechModelStatus {
                id: spec.id.into(),
                name: spec.name.into(),
                kind: spec.kind.label().into(),
                license: spec.license.into(),
                installed: true,
                path: Some("bundled in isocast-engine (tract)".into()),
                progress: None,
                error: None,
            };
        }
        let path = self.path(spec);
        let meta = fs::metadata(&path).ok();
        let installed = meta
            .as_ref()
            .is_some_and(|meta| spec.size.is_none_or(|size| meta.len() == size));
        let error = match (&meta, installed) {
            (None, _) => Some(format!("model not cached: {}", path.display())),
            (Some(meta), false) if spec.size.is_some() => Some(format!(
                "model size is {} bytes, expected {}",
                meta.len(),
                spec.size.unwrap_or_default()
            )),
            _ => None,
        };
        SpeechModelStatus {
            id: spec.id.into(),
            name: spec.name.into(),
            kind: spec.kind.label().into(),
            license: spec.license.into(),
            installed,
            path: installed.then(|| path.to_string_lossy().into_owned()),
            progress: None,
            error,
        }
    }

    pub fn statuses(&self) -> Vec<SpeechModelStatus> {
        MODELS.iter().map(|spec| self.status(spec)).collect()
    }

    /// Verify a file's SHA-256 against the registry record.
    pub fn verify(&self, spec: &ModelSpec) -> Result<bool> {
        let path = self.path(spec);
        let Some(expected) = spec.sha256 else {
            return Ok(path.is_file());
        };
        if !path.is_file() {
            return Ok(false);
        }
        Ok(sha256_file(&path)?.eq_ignore_ascii_case(expected))
    }

    /// Ensure the model is cached and verified; download it when missing or
    /// invalid. Calls on_progress(downloaded_bytes, total_bytes).
    pub fn ensure(
        &self,
        spec: &ModelSpec,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf> {
        let path = self.path(spec);
        if path.is_file() && self.verify(spec).unwrap_or(false) {
            on_progress(
                fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                spec.size.unwrap_or(0),
            );
            return Ok(path);
        }
        let Some(url) = spec.url else {
            bail!(
                "{} is not cached at {} and has no download URL",
                spec.name,
                path.display()
            );
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        let partial = path.with_extension(format!(
            "{}.part",
            path.extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
        ));
        let mut response = ureq::get(url)
            .call()
            .map_err(|err| anyhow!("downloading {}: {err}", spec.name))?;
        let mut reader = response.body_mut().as_reader();
        let mut file =
            File::create(&partial).with_context(|| format!("creating {}", partial.display()))?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        let mut read = 0u64;
        let total = spec.size.unwrap_or(0);
        loop {
            let n = reader
                .read(&mut buffer)
                .map_err(|err| anyhow!("downloading {}: {err}", spec.name))?;
            if n == 0 {
                break;
            }
            hasher.update(&buffer[..n]);
            file.write_all(&buffer[..n])
                .with_context(|| format!("writing {}", partial.display()))?;
            read += n as u64;
            on_progress(read, total);
        }
        file.sync_all()
            .with_context(|| format!("syncing {}", partial.display()))?;
        drop(file);
        let actual = hex(&hasher.finalize());
        if let Some(expected) = spec.sha256
            && !actual.eq_ignore_ascii_case(expected)
        {
            let _ = fs::remove_file(&partial);
            bail!(
                "{} checksum mismatch: got {actual}, expected {expected}",
                spec.name
            );
        }
        fs::rename(&partial, &path).with_context(|| format!("installing {}", path.display()))?;
        Ok(path)
    }
}

/// The platform cache root, overridden by ISOCAST_CACHE_DIR or XDG_CACHE_HOME.
pub fn default_cache_root() -> PathBuf {
    if let Ok(root) = std::env::var("ISOCAST_CACHE_DIR")
        && !root.is_empty()
    {
        return PathBuf::from(root).join("models");
    }
    if let Ok(root) = std::env::var("XDG_CACHE_HOME")
        && !root.is_empty()
    {
        return PathBuf::from(root).join("isocast").join("models");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos")
        && let Some(home) = &home
    {
        return home
            .join("Library")
            .join("Caches")
            .join("dev.isocast.bevry")
            .join("models");
    }
    home.unwrap_or_else(|| PathBuf::from("."))
        .join(".cache")
        .join("isocast")
        .join("models")
}

/// Hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A small helper for cache timestamps in status/reporting.
pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "isocast-speech-{name}-{}-{}",
            std::process::id(),
            modified(&std::env::temp_dir())
                .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn registry_resolves_platform_paths_and_reports_missing_models() {
        let root = temp_dir("paths");
        let registry = ModelRegistry::new(&root);
        let spec = ModelRegistry::spec("whisper-small-en").unwrap();
        let path = registry.path(spec);
        assert!(path.ends_with("whisper/ggml-small.en-q5_1.bin"));
        let status = registry.status(spec);
        assert!(!status.installed);
        assert!(status.error.unwrap().contains("not cached"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn verify_and_ensure_accept_files_with_the_recorded_checksum() {
        let root = temp_dir("verify");
        let registry = ModelRegistry::new(&root);
        let spec = ModelSpec {
            id: "test-model",
            name: "Test model",
            kind: ModelKind::Asr,
            license: "MIT",
            subdir: "test",
            filename: "tiny.bin",
            url: None,
            sha256: Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"),
            size: Some(5),
        };
        let path = registry.path(&spec);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"hello").unwrap();
        assert!(registry.verify(&spec).unwrap());
        assert!(registry.status(&spec).installed);
        let mut progress = Vec::new();
        let found = registry
            .ensure(&spec, &mut |done, total| progress.push((done, total)))
            .unwrap();
        assert_eq!(found, path);
        assert_eq!(progress, vec![(5, 5)]);
        fs::write(&path, b"world").unwrap();
        assert!(!registry.verify(&spec).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn ensure_downloads_verifies_and_installs_over_http() {
        let root = temp_dir("download");
        let registry = ModelRegistry::new(&root);
        let content = b"tiny model bytes";
        let digest = {
            let mut h = Sha256::new();
            h.update(content);
            hex(&h.finalize())
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = content.to_vec();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
            let _ = stream.flush();
        });
        let url: &'static str = Box::leak(format!("http://{addr}/tiny.bin").into_boxed_str());
        let sha: &'static str = Box::leak(digest.into_boxed_str());
        let spec = ModelSpec {
            id: "test-download",
            name: "Test download",
            kind: ModelKind::Asr,
            license: "MIT",
            subdir: "test",
            filename: "tiny.bin",
            url: Some(url),
            sha256: Some(sha),
            size: Some(content.len() as u64),
        };
        let mut progress = Vec::new();
        let path = registry
            .ensure(&spec, &mut |done, total| progress.push((done, total)))
            .unwrap();
        server.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), content);
        assert!(registry.status(&spec).installed);
        assert!(!progress.is_empty());
        let _ = fs::remove_dir_all(root);
    }
}

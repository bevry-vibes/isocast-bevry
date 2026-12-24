//! Runs the local Speaker Stage caption sidecar for an enabled `subtitles`
//! audio filter (usually on a microphone). The filter is the source of truth:
//! adding it starts live transcription and optional translation, changing its
//! model/language choices restarts the sidecar, and removing or disabling it
//! stops the sidecar. Captions are written by the sidecar to per-source
//! `caption.<source>.en` / `.id` data keys and overlaid by the engine.

use std::cell::RefCell;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use isocast_protocol::{
    AudioFilterKind, Setup, SubtitlesAsr, SubtitlesLanguage, SubtitlesTargetLanguage,
    SubtitlesTranslator,
};

use crate::app::App;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Config {
    source: String,
    asr: &'static str,
    translator: &'static str,
    source_lang: &'static str,
    /// None means do not translate (only original-language captions).
    target_lang: Option<&'static str>,
    /// A dub audio-only media source exists for the sidecar to patch.
    dub: bool,
}

impl Config {
    fn from_setup(setup: &Setup) -> Option<Self> {
        for source in &setup.sources {
            for filter in &source.audio_filters {
                if !filter.enabled {
                    continue;
                }
                if let AudioFilterKind::Subtitles(subtitles) = &filter.kind {
                    return Some(Self {
                        source: source.id.clone(),
                        asr: match subtitles.asr_engine {
                            SubtitlesAsr::Whisper => "whisper",
                            SubtitlesAsr::Trelis => "trelis",
                        },
                        translator: match subtitles.translator_backend {
                            SubtitlesTranslator::Opus => "opus",
                            SubtitlesTranslator::Foundation => "foundation",
                        },
                        source_lang: match subtitles.source_language {
                            SubtitlesLanguage::English => "en",
                            SubtitlesLanguage::Indonesian => "id",
                        },
                        target_lang: match subtitles.target_language {
                            SubtitlesTargetLanguage::None => None,
                            SubtitlesTargetLanguage::English => Some("en"),
                            SubtitlesTargetLanguage::Indonesian => Some("id"),
                        },
                        dub: setup.sources.iter().any(|s| s.id == "dub"),
                    });
                }
            }
        }
        None
    }

    fn source_key(&self) -> String {
        format!("caption.{}.{}", self.source, self.source_lang)
    }

    fn target_key(&self) -> Option<String> {
        self.target_lang
            .map(|lang| format!("caption.{}.{}", self.source, lang))
    }
}

#[derive(Default)]
pub struct Subtitles {
    running: RefCell<Option<Running>>,
}

struct Running {
    signature: String,
    child: Child,
}

impl Subtitles {
    /// Start, restart or stop the caption sidecar to match the current setup.
    pub fn sync(&self, app: &Rc<App>) {
        if app.mode.offscreen {
            return;
        }
        let config = app
            .session
            .borrow()
            .setup
            .as_ref()
            .and_then(|setup| Config::from_setup(setup));
        let Some(config) = config else {
            self.stop();
            return;
        };
        let Some(sidecar) = Sidecar::find() else {
            return;
        };
        let Some(work) = work_dir() else {
            return;
        };
        let signature = format!("{config:?}|{}|{}", sidecar.label(), work.display());
        if self
            .running
            .borrow()
            .as_ref()
            .is_some_and(|running| running.signature == signature)
        {
            return;
        }
        self.stop();
        match spawn(&config, &sidecar, &work) {
            Ok(child) => {
                *self.running.borrow_mut() = Some(Running { signature, child });
            }
            Err(error) => {
                isocast_diagnostics::diagnostic!(
                    "warn";
                    "subtitles filter: could not start sidecar: {error}"
                );
            }
        }
    }

    pub fn stop(&self) {
        let Some(mut running) = self.running.borrow_mut().take() else {
            return;
        };
        terminate(&mut running.child);
    }
}

impl Drop for Subtitles {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Sidecar {
    program: PathBuf,
    prefix: Vec<String>,
}

impl Sidecar {
    fn find() -> Option<Self> {
        if let Some(bin) = std::env::var_os("ISOCAST_SIDECAR_BIN") {
            let bin = PathBuf::from(bin);
            if bin.is_file() {
                return Some(Self {
                    program: bin,
                    prefix: Vec::new(),
                });
            }
        }
        let mut candidates = Vec::new();
        if let Some(dir) = std::env::var_os("ISOCAST_SIDECAR_DIR") {
            candidates.push(PathBuf::from(dir));
        }
        candidates.push(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join("sidecar"),
        );
        for dir in candidates {
            let venv = dir.join(".venv/bin/isocast-sidecar");
            if venv.is_file() {
                return Some(Self {
                    program: venv,
                    prefix: Vec::new(),
                });
            }
            if dir.join("pyproject.toml").is_file()
                && let Some(uv) = find_uv()
            {
                return Some(Self {
                    program: uv,
                    prefix: vec![
                        "run".into(),
                        "--quiet".into(),
                        "--project".into(),
                        dir.display().to_string(),
                        "isocast-sidecar".into(),
                    ],
                });
            }
        }
        None
    }

    fn label(&self) -> String {
        format!("{} {}", self.program.display(), self.prefix.join(" "))
    }
}

fn find_uv() -> Option<PathBuf> {
    if let Some(found) = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("uv"))
            .find(|path| path.is_file())
    }) {
        return Some(found);
    }
    ["/opt/homebrew/bin/uv", "/usr/local/bin/uv", "/usr/bin/uv"]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

fn cli_path() -> Option<PathBuf> {
    if let Some(bin) = std::env::var_os("ISOCAST_BIN") {
        let path = PathBuf::from(bin);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let sibling = exe.parent()?.join("isocast");
    sibling.is_file().then_some(sibling)
}

fn work_dir() -> Option<PathBuf> {
    let root = if let Some(dir) = std::env::var_os("ISOCAST_LIVE_WORK") {
        PathBuf::from(dir)
    } else if Path::new("<SCRATCH_VOLUME>/Projects/isocast").is_dir() {
        PathBuf::from("<SCRATCH_VOLUME>/Projects/isocast/live")
    } else {
        std::env::temp_dir().join("isocast-live")
    };
    let dir = root.join("filter-subtitles");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The default Speaker Stage panel address the app's sidecar serves.
/// The sidecar falls back to an ephemeral port if 8787 is already taken.
const DEFAULT_PANEL_PORT: u16 = 8787;

fn panel_config(config: &Config) -> serde_json::Value {
    if !config.dub {
        return serde_json::json!({});
    }
    serde_json::json!({
        "audio_rules": [
            {
                "source": config.source,
                "muted_when": ["dubbing", "dub_replaces_original"]
            }
        ],
        "toggles": [
            {
                "id": "dubbing",
                "label": "Dubbing audio",
                "default": false,
                "on": {"sources": [{"id": "dub", "audio": {"muted": false}}]},
                "off": {"sources": [{"id": "dub", "audio": {"muted": true}}]}
            },
            {
                "id": "dub_replaces_original",
                "label": "Dubbing replaces original dialogue",
                "default": false
            }
        ]
    })
}

fn spawn(config: &Config, sidecar: &Sidecar, work: &Path) -> std::io::Result<Child> {
    let config_path = work.join("subtitles-filter.json");
    std::fs::write(
        &config_path,
        serde_json::to_vec_pretty(&panel_config(config)).unwrap_or_else(|_| b"{}".to_vec()),
    )?;
    let port = std::env::var("ISOCAST_STAGE_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PANEL_PORT);
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(work.join("subtitles-filter.log"))?;
    let log_err = log.try_clone()?;
    let mut command = Command::new(&sidecar.program);
    command
        .args(&sidecar.prefix)
        .arg("stage")
        .arg(&config_path)
        .arg("--live")
        .arg("--audio-target")
        .arg(&config.source)
        .arg("--source-lang")
        .arg(config.source_lang)
        .arg("--target-lang")
        .arg(config.target_lang.unwrap_or("none"))
        .arg("--asr-engine")
        .arg(config.asr)
        .arg("--live-translator")
        .arg(config.translator)
        .arg("--dub-engine")
        .arg("say")
        .arg("--en-key")
        .arg(config.source_key())
        .arg("--id-key")
        .arg(config.target_key().unwrap_or_default())
        .arg("--port")
        .arg(port.to_string())
        .arg("--work")
        .arg(work);
    if let Some(cli) = cli_path() {
        command.arg("--isocast").arg(cli);
    }
    // GUI apps get a minimal PATH; add the usual Homebrew and system tools so
    // whisper-server, afconvert, uv and swift are found as from a terminal.
    let path = std::env::var("PATH").unwrap_or_default();
    command.env(
        "PATH",
        format!("/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:{path}"),
    );
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .spawn()
}

fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        let _ = unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(1);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(filters: &str) -> Setup {
        Setup::from_toml(&format!(
            r#"
version = 1
name = "t"
[canvas]
width = 1920
height = 1080
fps = 30
[[sources]]
id = "mic"
kind = "microphone"
device = "default"
[[sources.audio_filters]]
{filters}
[[scenes]]
id = "main"
items = [{{ source = "mic", visible = true }}]
[recording]
folder = "/tmp"
[recording.program]
encoder = {{ codec = "hevc", quality = 70 }}
"#
        ))
        .expect("setup")
    }

    #[test]
    fn reads_the_first_enabled_subtitles_filter() {
        let setup = setup(
            "kind = \"subtitles\"\nasr_engine = \"trelis\"\ntranslator_backend = \"foundation\"\nsource_language = \"en\"\ntarget_language = \"id\"",
        );
        let config = Config::from_setup(&setup).expect("subtitles filter");
        assert_eq!(config.source, "mic");
        assert_eq!(config.asr, "trelis");
        assert_eq!(config.translator, "foundation");
        assert_eq!(config.source_key(), "caption.mic.en");
        assert_eq!(config.target_key().as_deref(), Some("caption.mic.id"));
    }

    #[test]
    fn disabled_subtitles_filter_does_not_start() {
        let setup = setup("kind = \"subtitles\"\nenabled = false");
        assert!(Config::from_setup(&setup).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn spawn_passes_the_filter_engine_and_keys_to_the_sidecar() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("isocast-subtitles-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let args_file = dir.join("args.txt");
        let script = dir.join("fake-sidecar");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nsleep 30\n",
                args_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let config = Config {
            source: "mic".into(),
            asr: "trelis",
            translator: "foundation",
            source_lang: "en",
            target_lang: Some("id"),
            dub: true,
        };
        let sidecar = Sidecar {
            program: script,
            prefix: Vec::new(),
        };
        let mut child = spawn(&config, &sidecar, &dir).expect("fake sidecar starts");
        for _ in 0..40 {
            if args_file.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let args = std::fs::read_to_string(&args_file).expect("fake sidecar wrote its args");
        for expected in [
            "stage",
            "--live",
            "--audio-target",
            "mic",
            "--asr-engine",
            "trelis",
            "--live-translator",
            "foundation",
            "--dub-engine",
            "say",
            "--en-key",
            "caption.mic.en",
            "--id-key",
            "caption.mic.id",
            "--port",
            "8787",
        ] {
            assert!(
                args.lines().any(|line| line == expected),
                "missing {expected:?} in {args:?}"
            );
        }
        terminate(&mut child);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn target_none_skips_translation_key_and_keeps_dubbing_panel_config() {
        let setup = setup(
            r#"kind = "subtitles"
target_language = "none""#,
        );
        let config = Config::from_setup(&setup).expect("subtitles filter");
        assert_eq!(config.target_lang, None);
        assert_eq!(config.target_key(), None);
        assert_eq!(panel_config(&config), serde_json::json!({}));
    }

    #[test]
    fn panel_config_has_dubbing_and_replace_toggles_for_a_dub_source() {
        let config = Config {
            source: "mic".into(),
            asr: "whisper",
            translator: "opus",
            source_lang: "en",
            target_lang: None,
            dub: true,
        };
        let panel = panel_config(&config);
        let toggles = panel["toggles"].as_array().expect("toggles");
        assert!(toggles.iter().any(|t| t["id"] == "dubbing"));
        assert!(toggles.iter().any(|t| t["id"] == "dub_replaces_original"));
        assert_eq!(panel["audio_rules"][0]["source"], "mic");
    }
}

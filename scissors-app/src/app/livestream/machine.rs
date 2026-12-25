//! What this computer can run, and whether the models for it are here. Nothing is downloaded
//! unless the user asks for it.
use super::ollama;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Mutex, Weak},
    time::Duration,
};

/// A model file for speech, as Faster Whisper names and stores it.
#[derive(Clone, Debug, Eq, PartialEq)]
struct SpeechModel {
    name: String,
    /// Its repository on Hugging Face, where the worker looks first.
    repository: String,
    bytes: u64,
}

/// The settings a scan uses, picked from the hardware for the best result it can hold.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Machine {
    /// NVIDIA graphics memory in MiB.
    graphics: Option<u64>,
    /// Main memory in MiB.
    memory: u64,
}

const GIB: u64 = 1024;

impl Machine {
    /// Reads the hardware. Runs a command, so keep it off the UI thread.
    pub(super) fn detect() -> Self {
        let graphics = Command::new("nvidia-smi")
            .args(["--query-gpu=memory.total", "--format=csv,noheader,nounits"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| graphics_memory(&String::from_utf8_lossy(&output.stdout)));
        let memory = sysinfo::System::new().map_or(0, |mut system| {
            system.refresh_memory();
            system.total_memory() / (1024 * 1024)
        });
        Self { graphics, memory }
    }

    /// A computer that holds the larger models, for fixtures.
    pub(super) const fn sample() -> Self {
        Self {
            graphics: Some(8 * GIB),
            memory: 32 * GIB,
        }
    }

    /// Whether speech runs on the graphics card. The large model needs about 3 GB.
    pub(super) fn uses_graphics(&self) -> bool {
        self.graphics.is_some_and(|memory| memory >= 3 * GIB)
    }

    fn speech_model(&self) -> SpeechModel {
        SpeechModel::for_device(self.uses_graphics())
    }

    /// The Ollama model that reads the transcript. The larger one needs about 8 GB, which can be
    /// shared between graphics and main memory.
    pub(super) fn language_model(&self) -> String {
        std::env::var("SCISSORS_LANGUAGE_MODEL").unwrap_or_else(|_| {
            if self.graphics.is_some_and(|memory| memory >= 7 * GIB) || self.memory >= 24 * GIB {
                "gemma4:12b-it-qat"
            } else {
                "gemma4:e4b-it-qat"
            }
            .into()
        })
    }

    pub(super) const fn runs_on(&self) -> &'static str {
        if matches!(self.graphics, Some(memory) if memory >= 3 * GIB) {
            "Graphics card, chosen for this computer"
        } else {
            "Processor, chosen for this computer"
        }
    }
}

/// The first card's memory from `nvidia-smi`.
fn graphics_memory(text: &str) -> Option<u64> {
    text.lines().next()?.trim().parse().ok()
}

/// The folder Hugging Face keeps downloads in, resolved like its own library does.
fn model_cache() -> Option<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    variable("HF_HUB_CACHE")
        .or_else(|| variable("HF_HOME").map(|home| home.join("hub")))
        .or_else(|| variable("XDG_CACHE_HOME").map(|cache| cache.join("huggingface/hub")))
        .or_else(|| variable("HOME").map(|home| home.join(".cache/huggingface/hub")))
        .or_else(|| variable("USERPROFILE").map(|home| home.join(".cache/huggingface/hub")))
}

impl SpeechModel {
    /// The model speech is written down with on the graphics card or the processor.
    fn for_device(graphics: bool) -> Self {
        let (name, bytes) = if graphics {
            ("turbo", 1_620_000_000)
        } else {
            ("small", 485_000_000)
        };
        let name = std::env::var("SCISSORS_WHISPER_MODEL").unwrap_or_else(|_| name.into());
        Self {
            repository: Self::repository(&name),
            name,
            bytes,
        }
    }

    // Mirrors the aliases in the pinned faster-whisper package.
    fn repository(name: &str) -> String {
        let id = match name {
            "turbo" | "large-v3-turbo" => "mobiuslabsgmbh/faster-whisper-large-v3-turbo".into(),
            "large" => "Systran/faster-whisper-large-v3".into(),
            "distil-large-v3.5" => "distil-whisper/distil-large-v3.5-ct2".into(),
            _ if name.contains('/') => name.to_owned(),
            _ if name.starts_with("distil-") => {
                format!("Systran/faster-distil-whisper-{}", &name[7..])
            }
            _ => format!("Systran/faster-whisper-{name}"),
        };
        format!("models--{}", id.replace('/', "--"))
    }

    fn installed(&self) -> bool {
        let local = PathBuf::from(&self.name);
        if local.is_dir() {
            return Self::complete(&local);
        }
        model_cache().is_some_and(|cache| self.cached(&cache))
    }

    fn complete(path: &std::path::Path) -> bool {
        ["model.bin", "config.json", "tokenizer.json"]
            .iter()
            .all(|file| path.join(file).is_file())
    }

    fn cached(&self, cache: &std::path::Path) -> bool {
        let repo = cache.join(&self.repository);
        std::fs::read_to_string(repo.join("refs/main"))
            .is_ok_and(|revision| Self::complete(&repo.join("snapshots").join(revision.trim())))
    }

    /// Bytes on disk so far, finished or not.
    fn downloaded(&self) -> u64 {
        model_cache()
            .and_then(|cache| std::fs::read_dir(cache.join(&self.repository).join("blobs")).ok())
            .map_or(0, |blobs| {
                blobs
                    .flatten()
                    .filter_map(|blob| blob.metadata().ok())
                    .map(|metadata| metadata.len())
                    .sum()
            })
    }
}

/// Which model a scan still lacks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lacks {
    Speech,
    Language,
    /// Ollama, which runs the language model, does not answer.
    Service,
}

impl Lacks {
    pub(super) const fn title(self) -> &'static str {
        match self {
            Self::Speech => "The speech model is not on this computer",
            Self::Language => "The language model is not on this computer",
            Self::Service => "Ollama is not running on this computer",
        }
    }

    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::Speech => {
                "Scissors needs it to write down what you say. It downloads once, only when you start it."
            }
            Self::Language => {
                "Scissors needs it to find sections and suggest cuts. It downloads once, only when you start it."
            }
            Self::Service => {
                "Scissors uses it to find sections and suggest cuts. Start Ollama, then check again."
            }
        }
    }

    /// Why a scan can't start, beside its button.
    pub(super) const fn blocks(self) -> &'static str {
        match self {
            Self::Speech => "The speech model is missing",
            Self::Language => "The language model is missing",
            Self::Service => "Ollama is not running",
        }
    }

    pub(super) const fn still(self) -> &'static str {
        match self {
            Self::Speech | Self::Language => {
                "Still missing. Download it, or put it back in the models folder"
            }
            Self::Service => "Ollama still does not answer",
        }
    }
}

/// What a check found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Report {
    pub machine: Machine,
    pub lacks: Option<Lacks>,
}

/// Looks for the models this computer would use. Blocks on a local connection.
pub(super) fn check() -> Report {
    let machine = Machine::detect();
    let lacks = if machine.speech_model().installed() {
        match ollama::models() {
            Ok(models) if ollama::holds(&models, &machine.language_model()) => None,
            Ok(_) => Some(Lacks::Language),
            Err(_) => Some(Lacks::Service),
        }
    } else {
        Some(Lacks::Speech)
    };
    Report { machine, lacks }
}

/// Whether this computer has an NVIDIA graphics card. Runs a command, so keep it off the UI
/// thread.
pub(in crate::app) fn has_graphics() -> bool {
    Machine::detect().graphics.is_some()
}

/// Whether the speech model a scan uses is on this computer.
pub(in crate::app) fn has_speech_model(graphics: bool) -> bool {
    SpeechModel::for_device(graphics).installed()
}

/// Downloads the speech model alone. Only ever called from the user's click on Download.
pub(in crate::app) fn download_speech_model(
    graphics: bool,
    active: &Weak<Download>,
) -> Result<(), String> {
    download_speech(&SpeechModel::for_device(graphics), active, |fraction| {
        report(active, fraction);
    })
}

fn report(active: &Weak<Download>, fraction: f32) {
    if let Some(progress) = active.upgrade() {
        *progress.lock().unwrap() = fraction.clamp(0.0, 0.99);
    }
}

/// The completed fraction of a download. Dropping it cancels.
pub(in crate::app) type Download = Mutex<f32>;

/// Downloads one model. Only ever called from the user's click on Download.
pub(super) fn download(
    machine: &Machine,
    lacks: Lacks,
    active: &Weak<Download>,
) -> Result<(), String> {
    let report = |fraction: f32| report(active, fraction);
    match lacks {
        Lacks::Service => Err("Start Ollama first".into()),
        Lacks::Language => ollama::pull(&machine.language_model(), active, report)
            .map_err(|_| "The download stopped. Check the connection and try again".into()),
        Lacks::Speech => download_speech(&machine.speech_model(), active, report),
    }
}

fn download_speech(
    model: &SpeechModel,
    active: &Weak<Download>,
    report: impl Fn(f32),
) -> Result<(), String> {
    const FAILED: &str = "The download stopped. Check the connection and try again";
    let mut command = super::super::cleanup::scan::whisper_python(false);
    let mut child = command
        .args(["-I", "-c", include_str!("download.py"), &model.name])
        // The script exits when this pipe closes, also when uv wraps Python.
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "Install uv to download it, or set SCISSORS_WHISPER_PYTHON".to_owned()
            } else {
                FAILED.to_owned()
            }
        })?;
    loop {
        if active.strong_count() == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Canceled".into());
        }
        if let Some(status) = child.try_wait().map_err(|_| FAILED.to_owned())? {
            return if status.success() {
                Ok(())
            } else {
                Err(FAILED.into())
            };
        }
        let done = crate::numeric::u64_to_f64(model.downloaded())
            / crate::numeric::u64_to_f64(model.bytes);
        report(crate::numeric::f64_to_f32(done));
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_override_requires_its_own_complete_snapshot() {
        let cache = tempfile::tempdir().unwrap();
        let model = SpeechModel {
            name: "medium".into(),
            repository: SpeechModel::repository("medium"),
            bytes: 1,
        };
        let base = cache.path().join("models--Systran--faster-whisper-medium");
        let files = base.join("snapshots/abc");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::create_dir_all(base.join("refs")).unwrap();
        std::fs::write(base.join("refs/main"), "abc").unwrap();
        for file in ["model.bin", "config.json", "tokenizer.json"] {
            assert!(!model.cached(cache.path()));
            std::fs::write(files.join(file), b"data").unwrap();
        }
        assert!(model.cached(cache.path()));
    }

    #[test]
    fn models_follow_the_memory_they_need() {
        let laptop = Machine {
            graphics: Some(8 * GIB - 4),
            memory: 31 * GIB,
        };
        assert!(laptop.uses_graphics());
        assert_eq!(laptop.speech_model().name, "turbo");
        assert_eq!(laptop.language_model(), "gemma4:12b-it-qat");
        let small = Machine {
            graphics: None,
            memory: 16 * GIB,
        };
        assert!(!small.uses_graphics());
        assert_eq!(small.speech_model().name, "small");
        assert_eq!(small.language_model(), "gemma4:e4b-it-qat");
        assert_eq!(graphics_memory("8188\n"), Some(8188));
        assert_eq!(graphics_memory("[N/A]\n"), None);
    }
}

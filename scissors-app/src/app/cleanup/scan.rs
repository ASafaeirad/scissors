//! Blocking work off the UI thread. Dropping the active scan cancels its child.
use super::model::{Audio, MainClip};
use std::{
    fs,
    io::{self, Read, Seek},
    path::Path,
    process::{Command, Stdio},
    sync::{Mutex, Weak},
    time::{Duration, Instant},
};

// Keep the recognizer and the transcript layout on the same spoken language.
// A pause-only scan has no spoken language and follows the editor's LTR layout.
const SPEECH_LANGUAGE: &str = "fa";

pub(super) fn transcript_rtl(transcribes: bool) -> bool {
    transcribes && matches!(SPEECH_LANGUAGE, "fa" | "ar" | "he" | "ur")
}

/// Where a scan is: 0 prepares the audio, 1 transcribes speech, 2 marks suggestions.
#[derive(Clone, Debug)]
pub(in crate::app) struct Status {
    pub step: usize,
    /// Completed fraction of the current step.
    pub fraction: f32,
    /// Whether this scan transcribes speech.
    pub transcribes: bool,
    pub started: Instant,
}

impl Status {
    pub(super) fn new(transcribes: bool) -> Self {
        Self {
            step: 0,
            fraction: 0.0,
            transcribes,
            started: Instant::now(),
        }
    }

    /// Completed fraction of the whole scan. Transcription takes most of it.
    pub(super) fn overall(&self) -> f32 {
        let weights: [f32; 3] = if self.transcribes {
            [0.08, 0.88, 0.04]
        } else {
            [0.96, 0.0, 0.04]
        };
        let done: f32 = weights[..self.step.min(3)].iter().sum();
        weights
            .get(self.step)
            .copied()
            .unwrap_or(0.0)
            .mul_add(self.fraction.clamp(0.0, 1.0), done)
            .clamp(0.0, 1.0)
    }

    /// Seconds left, once enough has happened to estimate.
    pub(super) fn remaining(&self) -> Option<f64> {
        let done = f64::from(self.overall());
        let elapsed = self.started.elapsed().as_secs_f64();
        (done >= 0.03 && elapsed >= 3.0).then(|| elapsed * (1.0 - done) / done)
    }
}

pub(super) type Progress = Mutex<Status>;

fn status(active: &Weak<Progress>, step: usize, fraction: f32) {
    if let Some(progress) = active.upgrade()
        && let Ok(mut value) = progress.lock()
    {
        value.step = step;
        value.fraction = fraction;
    }
}

pub(super) struct Report {
    /// Pauses and words per V1 clip, relative to each clip's extracted audio.
    pub audio: Vec<Audio>,
    pub transcribed: bool,
    pub notice: Option<&'static str>,
}

pub(super) fn scan(
    track: &[MainClip],
    phrases: &[String],
    gpu: bool,
    active: &Weak<Progress>,
) -> io::Result<Report> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.prefix("scissors-speech-").tempdir()?;
    let mut audio = Vec::new();
    let mut notice = None;
    let mut decoded = Vec::new();
    for (index, clip) in track.iter().enumerate() {
        let mut data = Audio::default();
        if let Some(stream) = clip.stream
            && let (Some(&(from, _)), Some(&(_, to))) = (clip.ranges.first(), clip.ranges.last())
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "Clip counts are tiny; this only drives a progress bar."
            )]
            status(active, 0, index as f32 / track.len() as f32);
            let pcm = dir.path().join(format!("{index}.pcm"));
            // The shorter boundaries isolate brief hesitations. Reviewable
            // pauses are still filtered at half a second of project time.
            let minimum = if phrases.is_empty() {
                0.5 * clip.speed
            } else {
                (0.5 * clip.speed).min(0.14)
            };
            let mut command = Command::new(crate::runtime_binaries::ffmpeg_executable());
            command
                .args([
                    "-hide_banner",
                    "-nostdin",
                    "-nostats",
                    "-ss",
                    &format!("{from:.6}"),
                    "-t",
                    &format!("{:.6}", to - from),
                    "-i",
                ])
                .arg(&clip.path)
                .args([
                    "-map",
                    &format!("0:{stream}"),
                    "-vn",
                    "-af",
                    &format!("asetpts=PTS-STARTPTS,silencedetect=noise=-35dB:d={minimum:.6}"),
                ]);
            if phrases.is_empty() {
                command.args(["-f", "null", "-"]);
            } else {
                command
                    .args(["-ar", "16000", "-ac", "1", "-f", "s16le"])
                    .arg(&pcm);
            }
            match run(&mut command, active) {
                Ok(log) => {
                    data.pauses = pauses(&log);
                    decoded.push(index);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
                Err(_) => {
                    let _ = fs::remove_file(pcm);
                    notice = Some("FFmpeg could not read some V1 audio.");
                }
            }
        }
        audio.push(data);
    }
    let mut transcribed = false;
    if decoded.is_empty() && notice.is_none() {
        notice = Some("No unmuted V1 audio selected. Checked empty space only.");
    } else if !phrases.is_empty() && !decoded.is_empty() {
        match transcribe(dir.path(), &decoded, &mut audio, phrases, gpu, active) {
            Ok(()) => transcribed = true,
            Err(Some(message)) => notice = Some(message),
            Err(None) => return Err(io::ErrorKind::Interrupted.into()),
        }
    }
    status(active, 2, 0.0);
    Ok(Report {
        audio,
        transcribed,
        notice,
    })
}

fn transcribe(
    dir: &Path,
    decoded: &[usize],
    audio: &mut [Audio],
    phrases: &[String],
    gpu: bool,
    active: &Weak<Progress>,
) -> Result<(), Option<&'static str>> {
    status(active, 1, 0.0);
    let mut command = std::env::var_os("SCISSORS_WHISPER_PYTHON").map_or_else(
        || {
            let mut setup = Command::new("uv");
            setup.args([
                "run",
                "--no-project",
                "--python",
                "3.13",
                "--with",
                "faster-whisper==1.2.1",
            ]);
            if gpu {
                setup.args(["--with", "nvidia-cublas-cu12==12.9.3.13"]);
            }
            setup.arg("python");
            setup
        },
        Command::new,
    );
    fs::write(dir.join("prompt.txt"), phrases.join("، "))
        .map_err(|_| Some("Cannot prepare Whisper vocabulary."))?;
    command
        .current_dir(dir)
        .env("SCISSORS_WHISPER_LANGUAGE", SPEECH_LANGUAGE)
        .env("SCISSORS_WHISPER_DEVICE", if gpu { "cuda" } else { "cpu" })
        .args(["-I", "-c", include_str!("transcribe.py")]);
    run(&mut command, active).map_err(|error| {
        Some(if error.kind() == io::ErrorKind::Interrupted {
            return None;
        } else if error.kind() == io::ErrorKind::NotFound {
            "Persian scan unavailable. Install uv or set SCISSORS_WHISPER_PYTHON."
        } else if gpu {
            "GPU transcription failed. Turn off NVIDIA GPU and scan again."
        } else {
            "Persian scan failed. Check the Whisper model and first-run download."
        })
    })?;
    for &index in decoded {
        let words = fs::read(dir.join(format!("{index}.json")))
            .map_err(|_| Some("Missing Whisper timestamps."))?;
        audio[index].words =
            serde_json::from_slice(&words).map_err(|_| Some("Invalid Whisper timestamps."))?;
    }
    Ok(())
}

fn run(command: &mut Command, active: &Weak<Progress>) -> io::Result<String> {
    let progress = command.get_current_dir().map(|dir| dir.join("progress"));
    let mut log = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()?;
    loop {
        if active.strong_count() == 0 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                return Err(io::Error::other(status.to_string()));
            }
            log.rewind()?;
            let mut data = Vec::new();
            log.read_to_end(&mut data)?;
            return Ok(String::from_utf8_lossy(&data).into_owned());
        }
        if let Some(path) = &progress
            && let Ok(value) = fs::read_to_string(path)
            && let Ok(percent) = value.parse::<u8>()
        {
            status(active, 1, f32::from(percent.min(100)) / 100.0);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn pauses(log: &str) -> Vec<(f64, f64)> {
    let mut start = None;
    let mut results = Vec::new();
    for line in log.lines().filter(|line| line.contains("silencedetect")) {
        let value = |tag| {
            line.split_once(tag)?
                .1
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        };
        if let Some(time) = value("silence_start:") {
            start = Some(time);
        } else if let Some(end) = value("silence_end:")
            && let Some(from) = start.take()
            && end > from
            && end.is_finite()
        {
            results.push((from, end));
        }
    }
    results
}

//! Blocking work off the UI thread. Dropping the active scan cancels its child.
use super::model::{Audio, MainClip, Word, phrases};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Seek},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex, Weak},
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
    /// Completed fraction of the whole scan when this run of it began.
    pub(super) from: f32,
    pub(in crate::app) checkpoint: Option<Arc<Checkpoint>>,
}

impl Status {
    pub(in crate::app) fn new(transcribes: bool) -> Self {
        Self {
            step: 0,
            fraction: 0.0,
            transcribes,
            started: Instant::now(),
            from: 0.0,
            checkpoint: None,
        }
    }

    /// Completed fraction of the whole scan. Transcription takes most of it.
    pub(in crate::app) fn overall(&self) -> f32 {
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
            // A resumed scan reads the clips again before it goes on where it stopped.
            .max(self.checkpoint.as_ref().map_or(0.0, |scan| scan.overall()))
            .clamp(0.0, 1.0)
    }

    /// Seconds left, once enough has happened to estimate.
    pub(super) fn remaining(&self) -> Option<f64> {
        let done = f64::from(self.overall());
        let elapsed = self.started.elapsed().as_secs_f64();
        let new = done - f64::from(self.from);
        (new >= 0.03 && elapsed >= 3.0).then(|| elapsed * (1.0 - done) / new)
    }
}

pub(in crate::app) type Progress = Mutex<Status>;

fn status(active: &Weak<Progress>, step: usize, fraction: f32) {
    if let Some(progress) = active.upgrade()
        && let Ok(mut value) = progress.lock()
    {
        value.step = step;
        value.fraction = fraction;
    }
}

/// A completed pause scan or the last whole Whisper chunk of one V1 clip.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct ClipScan {
    pub audio: Audio,
    /// Position in the 16 kHz PCM, independent of temporary files.
    pub samples: u64,
    pub complete: bool,
}

#[derive(Clone, Debug)]
pub(in crate::app) struct Checkpoint {
    pub(in crate::app) track: Arc<[MainClip]>,
    pub(in crate::app) vocabulary: String,
    pub(in crate::app) transcribes: bool,
    pub(in crate::app) clips: Vec<Arc<ClipScan>>,
}

impl Checkpoint {
    pub(in crate::app) fn new(track: Vec<MainClip>, vocabulary: String, transcribes: bool) -> Self {
        Self {
            clips: vec![Arc::default(); track.len()],
            track: track.into(),
            vocabulary,
            transcribes,
        }
    }

    /// How much of the clips' sound is done, by length.
    pub(super) fn done(&self) -> f32 {
        const RATE: f64 = 16_000.0;
        let (mut done, mut all) = (0.0, 0.0);
        for (clip, scan) in self.track.iter().zip(&self.clips) {
            let (Some(first), Some(last)) = (clip.ranges.first(), clip.ranges.last()) else {
                continue;
            };
            let length = last.1 - first.0;
            all += length;
            done += if scan.complete {
                length
            } else {
                (crate::numeric::u64_to_f64(scan.samples) / RATE).min(length)
            };
        }
        crate::numeric::f64_to_f32(done / f64::max(all, 0.001))
    }

    /// Completed fraction of the whole scan.
    pub(super) fn overall(&self) -> f32 {
        let done = self.done();
        if done <= 0.0 {
            0.0
        } else if self.transcribes {
            done.mul_add(0.88, 0.08)
        } else {
            done * 0.96
        }
    }

    fn publish(&self, active: &Weak<Progress>) {
        if let Some(progress) = active.upgrade() {
            progress.lock().unwrap().checkpoint = Some(Arc::new(self.clone()));
        }
    }

    /// The worker renames each finished chunk into place, in sequence order.
    pub(super) fn read_chunks(
        &mut self,
        dir: &Path,
        next: &mut usize,
        active: &Weak<Progress>,
    ) -> io::Result<()> {
        #[derive(Deserialize)]
        struct Chunk {
            clip: usize,
            samples: u64,
            complete: bool,
            words: Vec<Word>,
        }
        loop {
            let path = dir.join(format!("chunk-{next}.json"));
            let bytes = match fs::read(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                result => result?,
            };
            let chunk: Chunk = serde_json::from_slice(&bytes)?;
            let clip = self
                .clips
                .get_mut(chunk.clip)
                .ok_or(io::ErrorKind::InvalidData)?;
            let clip = Arc::make_mut(clip);
            if clip.complete || chunk.samples <= clip.samples {
                return Err(io::ErrorKind::InvalidData.into());
            }
            clip.audio.words.extend(chunk.words);
            clip.samples = chunk.samples;
            clip.complete = chunk.complete;
            *next += 1;
            self.publish(active);
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum Notice {
    Decode,
    Muted,
    Vocabulary,
    Timestamps,
    Interpreter,
    Gpu,
    Whisper,
    Incomplete,
}

impl Notice {
    pub(super) const fn message(self) -> &'static str {
        match self {
            Self::Decode => "FFmpeg could not read some V1 audio.",
            Self::Muted => "No unmuted V1 audio selected. Checked empty space only.",
            Self::Vocabulary => "Cannot prepare Whisper vocabulary.",
            Self::Timestamps => "Cannot prepare Whisper timestamps.",
            Self::Interpreter => {
                "Persian scan unavailable. Install uv or set SCISSORS_WHISPER_PYTHON."
            }
            Self::Gpu => "GPU transcription failed. Choose Processor under Details and scan again.",
            Self::Whisper => {
                "Speech could not be written down. Check the speech model and scan again."
            }
            Self::Incomplete => "Missing Whisper timestamps.",
        }
    }
}

pub(in crate::app) struct Report {
    /// Pauses and words per V1 clip, relative to each clip's extracted audio.
    pub audio: Vec<Audio>,
    pub transcribed: bool,
    pub notice: Option<Notice>,
}

/// Reads and transcribes every clip that isn't finished. It never downloads a model: both setup
/// screens do that when the user asks.
pub(in crate::app) fn scan(
    checkpoint: &mut Checkpoint,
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
    let track = checkpoint.track.clone();
    let transcribes = checkpoint.transcribes;
    let phrases = if transcribes {
        phrases(&checkpoint.vocabulary)
    } else {
        Vec::new()
    };
    let mut finished = false;
    let mut notice = None;
    let mut decoded = Vec::new();
    for (index, clip) in track.iter().enumerate() {
        if checkpoint.clips[index].complete {
            finished = true;
            continue;
        }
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
            let minimum = if transcribes {
                (0.5 * clip.speed).min(0.14)
            } else {
                0.5 * clip.speed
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
            if transcribes {
                command
                    .args(["-ar", "16000", "-ac", "1", "-f", "s16le"])
                    .arg(&pcm);
            } else {
                command.args(["-f", "null", "-"]);
            }
            match run(&mut command, active, || Ok(())) {
                Ok(log) => {
                    let data = Arc::make_mut(&mut checkpoint.clips[index]);
                    data.audio.pauses = pauses(&log);
                    data.complete = !transcribes;
                    // Pauses already show while the speech is still being written down.
                    checkpoint.publish(active);
                    decoded.push(index);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => return Err(error),
                Err(_) => {
                    let _ = fs::remove_file(pcm);
                    notice = Some(Notice::Decode);
                }
            }
        }
    }
    let mut spoken = finished && checkpoint.transcribes;
    if !finished && decoded.is_empty() && notice.is_none() {
        notice = Some(Notice::Muted);
    } else if transcribes && !decoded.is_empty() {
        match transcribe(dir.path(), &decoded, checkpoint, &phrases, gpu, active) {
            Ok(()) => spoken = true,
            Err(Some(message)) => notice = Some(message),
            Err(None) => return Err(io::ErrorKind::Interrupted.into()),
        }
    }
    status(active, 2, 0.0);
    Ok(Report {
        audio: checkpoint
            .clips
            .iter()
            .map(|clip| clip.audio.clone())
            .collect(),
        transcribed: spoken,
        notice,
    })
}

/// The interpreter that has Faster Whisper: the user's own, or one `uv` sets up.
pub(in crate::app) fn whisper_python(gpu: bool) -> Command {
    std::env::var_os("SCISSORS_WHISPER_PYTHON").map_or_else(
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
    )
}

fn transcribe(
    dir: &Path,
    decoded: &[usize],
    checkpoint: &mut Checkpoint,
    phrases: &[String],
    gpu: bool,
    active: &Weak<Progress>,
) -> Result<(), Option<Notice>> {
    status(active, 1, 0.0);
    let mut command = whisper_python(gpu);
    command
        .env("HF_HUB_OFFLINE", "1")
        .env("SCISSORS_WHISPER_LOCAL_ONLY", "1");
    // The worker runs in a temporary folder, where a relative path leads nowhere.
    if let Some(path) = std::env::var_os("SCISSORS_WHISPER_MODEL")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_dir())
        && let Ok(path) = path.canonicalize()
    {
        command.env("SCISSORS_WHISPER_MODEL", path);
    }
    fs::write(dir.join("prompt.txt"), phrases.join("، ")).map_err(|_| Some(Notice::Vocabulary))?;
    command
        .current_dir(dir)
        .env("SCISSORS_WHISPER_LANGUAGE", SPEECH_LANGUAGE)
        .env("SCISSORS_WHISPER_DEVICE", if gpu { "cuda" } else { "cpu" })
        .args(["-I", "-c", include_str!("transcribe.py")]);
    let offsets: Vec<_> = checkpoint.clips.iter().map(|clip| clip.samples).collect();
    fs::write(
        dir.join("offsets.json"),
        serde_json::to_vec(&offsets).unwrap(),
    )
    .map_err(|_| Some(Notice::Timestamps))?;
    let mut next = 0;
    run(&mut command, active, || {
        checkpoint.read_chunks(dir, &mut next, active)
    })
    .map_err(|error| {
        Some(if error.kind() == io::ErrorKind::Interrupted {
            return None;
        } else if error.kind() == io::ErrorKind::NotFound {
            Notice::Interpreter
        } else if gpu {
            Notice::Gpu
        } else {
            Notice::Whisper
        })
    })?;
    if decoded
        .iter()
        .any(|&index| !checkpoint.clips[index].complete)
    {
        return Err(Some(Notice::Incomplete));
    }
    Ok(())
}

fn run(
    command: &mut Command,
    active: &Weak<Progress>,
    mut collect: impl FnMut() -> io::Result<()>,
) -> io::Result<String> {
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
        let exit_status = child.try_wait()?;
        if let Err(error) = collect() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        if let Some(status) = exit_status {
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

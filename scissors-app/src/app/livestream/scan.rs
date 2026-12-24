//! The scan, one step after another off the UI thread: speech, wording, unclear words, sections,
//! cuts. It publishes after every finished part, so a pause or a crash loses little, and the
//! editor can open a section while later ones are still being read.
use super::super::cleanup::{
    model::{MainClip, Word},
    scan as speech,
};
use super::{
    analysis::{self, Doubt, Point, Proposal, Question, Topic},
    layout::Layout,
    machine::Machine,
    model::{Answer, Cut, Decision, Edit, Id, Kind, Line, Need, Section, covered, same_word},
    ollama::{self, Failure},
};
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    sync::{Arc, Mutex, Weak, mpsc},
    time::{Duration, Instant},
};

pub(super) const STEPS: [&str; 5] = [
    "Write down the speech",
    "Refine the wording",
    "Check unclear sound again",
    "Find sections",
    "Check suggested cuts",
];

/// How much of the whole scan each step usually takes.
const WEIGHTS: [f32; 5] = [0.46, 0.14, 0.12, 0.10, 0.18];

/// What the scan remembers between runs, besides what it found.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Notes {
    /// Speech recognized so far. Dropped once the transcript is complete.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub speech: Vec<Arc<speech::ClipScan>>,
    pub transcribed: bool,
    /// Transcript lines whose wording was read.
    pub refined: usize,
    pub doubts: Vec<Doubt>,
    pub rechecked: bool,
    /// Transcript lines read for topics.
    pub outlined: usize,
    pub topics: Vec<Topic>,
    pub points: Vec<Point>,
}

impl Notes {
    /// The notes for footage without `removed`.
    pub(super) fn without(&self, removed: &[(f64, f64)]) -> Self {
        let map = |time: f64| time - covered(removed, 0.0, time);
        Self {
            points: self
                .points
                .iter()
                .filter(|point| covered(removed, point.start, point.end) < 0.05)
                .map(|point| Point {
                    start: map(point.start),
                    end: map(point.end),
                    text: point.text.clone(),
                })
                .collect(),
            ..self.clone()
        }
    }
}

/// A scan with everything it needs to run or resume.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Job {
    pub layout: Arc<Layout>,
    /// Technical terms and how to spell them.
    pub vocabulary: Vec<String>,
    pub notes: Notes,
    pub edit: Edit,
}

impl Job {
    pub(super) fn new(layout: Layout, vocabulary: Vec<String>) -> Self {
        let duration = layout.duration;
        Self {
            layout: Arc::new(layout),
            vocabulary,
            notes: Notes::default(),
            edit: Edit {
                pending: vec![(0.0, duration)],
                duration,
                ..Edit::default()
            },
        }
    }

    pub(super) fn preserve_kept(&mut self, old: &Self) {
        let timeline = super::layout::Timeline {
            scanned: &old.layout,
            track: &self.layout.clips,
        };
        for cut in old
            .edit
            .cuts
            .iter()
            .filter(|cut| cut.decision == Some(Decision::Keep))
        {
            let (start, end) = cut.range();
            for (start, end) in timeline.remap(start, end, &self.layout) {
                self.edit.cuts.push(Cut {
                    id: Id::try_from(self.edit.cuts.len() + 1).unwrap_or(Id::MAX),
                    start,
                    end,
                    term: None,
                    need: None,
                    edges: None,
                    checking: false,
                    reason: "You kept this passage during an earlier review.".into(),
                    ..cut.clone()
                });
            }
        }
        self.edit.cuts.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    /// Discard stale outline notes and queue only the cuts touched by these corrections.
    pub(super) fn reconsider(&mut self, changed: &[Id], removed: &[(f64, f64)]) -> bool {
        let edit = &mut self.edit;
        let affected: Vec<_> = edit
            .cuts
            .iter()
            .filter(|cut| {
                let (a, b) = cut.range();
                cut.decision != Some(Decision::Keep)
                    && b - a - covered(removed, a, b) > 0.1
                    && changed.iter().any(|id| {
                        edit.term(*id)
                            .is_some_and(|term| edit.depends_on(cut, term))
                    })
            })
            .map(|cut| cut.id)
            .collect();
        for cut in edit
            .cuts
            .iter_mut()
            .filter(|cut| affected.contains(&cut.id))
        {
            cut.checking = true;
            if cut.decision == Some(Decision::Remove) {
                cut.decision = None;
            }
        }
        if edit.sections.is_empty() {
            self.notes.topics.clear();
            self.notes.outlined = 0;
        }
        self.notes.points.retain(|point| {
            !changed.iter().any(|id| {
                edit.term(*id).is_some_and(|term| {
                    let (a, b) = term.spans[0];
                    edit.words[a].start < point.end && edit.words[b - 1].end > point.start
                })
            })
        });

        !affected.is_empty()
    }

    pub(super) fn finished(&self) -> bool {
        self.edit.pending.is_empty() && !self.edit.cuts.iter().any(|cut| cut.checking)
    }

    /// The step a run starts with, and how much of it is done.
    pub(super) fn position(&self) -> (usize, f32) {
        let lines = self.edit.lines.len().max(1);
        let part = |count: usize| {
            crate::numeric::usize_to_f32(count) / crate::numeric::usize_to_f32(lines)
        };
        if self.finished() {
            (STEPS.len(), 0.0)
        } else if !self.notes.transcribed {
            (0, self.heard())
        } else if self.notes.refined < self.edit.lines.len() {
            (1, part(self.notes.refined))
        } else if !self.notes.rechecked {
            (2, 0.0)
        } else if self.edit.sections.is_empty() {
            (3, part(self.notes.outlined))
        } else {
            let left = covered(&self.edit.pending, 0.0, self.edit.duration);
            let done = if self.edit.cuts.iter().any(|cut| cut.checking) {
                0.0
            } else {
                1.0 - left / self.edit.duration.max(1.0)
            };
            (4, crate::numeric::f64_to_f32(done))
        }
    }

    /// The fraction of speech recognized so far, from the audio positions.
    fn heard(&self) -> f32 {
        const RATE: f64 = 16_000.0;
        let length = |clip: &MainClip| clip.ranges.iter().map(|(a, b)| b - a).sum::<f64>();
        let whole: f64 = self.layout.clips.iter().map(length).sum();
        let done: f64 = self
            .notes
            .speech
            .iter()
            .zip(&self.layout.clips)
            .map(|(scan, clip)| {
                let length = length(clip);
                if scan.complete {
                    length
                } else {
                    (crate::numeric::u64_to_f64(scan.samples) / RATE).min(length)
                }
            })
            .sum();
        crate::numeric::f64_to_f32(done / whole.max(1.0))
    }
}

/// The completed fraction of a whole scan.
pub(super) fn overall((step, fraction): (usize, f32)) -> f32 {
    let done: f32 = WEIGHTS[..step.min(WEIGHTS.len())].iter().sum();
    WEIGHTS
        .get(step)
        .copied()
        .unwrap_or(0.0)
        .mul_add(fraction.clamp(0.0, 1.0), done)
        .clamp(0.0, 1.0)
}

#[derive(Clone, Debug)]
pub(super) struct Status {
    pub step: usize,
    pub fraction: f32,
    started: Instant,
    /// What was already done when this run started.
    before: f32,
    /// The latest finished parts, until the editor takes them.
    pub found: Option<Arc<Job>>,
}

impl Status {
    pub(super) fn new(job: &Job) -> Self {
        let position = job.position();
        Self {
            step: position.0,
            fraction: position.1,
            started: Instant::now(),
            before: overall(position),
            found: None,
        }
    }

    pub(super) fn overall(&self) -> f32 {
        overall((self.step, self.fraction))
    }

    /// Seconds left, once enough has happened to estimate.
    pub(super) fn remaining(&self) -> Option<f64> {
        let done = f64::from(self.overall());
        let gained = done - f64::from(self.before);
        let elapsed = self.started.elapsed().as_secs_f64();
        (gained >= 0.02 && elapsed >= 5.0).then(|| elapsed * (1.0 - done) / gained)
    }

    #[cfg(test)]
    fn at(before: f32, step: usize, fraction: f32, elapsed: Duration) -> Self {
        Self {
            step,
            fraction,
            started: Instant::now().checked_sub(elapsed).unwrap(),
            before,
            found: None,
        }
    }

    /// Makes a fixture look like it has been running for a while.
    pub(super) fn backdate(&mut self, elapsed: Duration, gained: f32) {
        self.started = Instant::now()
            .checked_sub(elapsed)
            .unwrap_or_else(Instant::now);
        self.before = (self.overall() - gained).max(0.0);
    }
}

pub(super) type Progress = Mutex<Status>;

/// Why a scan ended early.
#[derive(Debug)]
pub(super) enum Stop {
    Interrupted,
    Failed(String),
}

impl From<serde_json::Error> for Stop {
    fn from(_: serde_json::Error) -> Self {
        Self::Failed(
            "The language model returned an incomplete answer. Resume to retry this part.".into(),
        )
    }
}

impl From<Failure> for Stop {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Interrupted => Self::Interrupted,
            Failure::OutputLimit => Self::Failed(
                "The language model reached its output limit. This part is still unchecked.".into(),
            ),
            Failure::Offline => {
                Self::Failed("Ollama stopped answering. Start it, then resume the scan.".into())
            }
            Failure::Failed(text) if text.contains("not found") => Self::Failed(
                "The language model is missing. Download it in Ollama, then resume the scan."
                    .into(),
            ),
            Failure::Failed(text) => Self::Failed(format!("The language model stopped. {text}")),
        }
    }
}

/// Where the scan's questions go. Tests answer them without a model.
trait Reader {
    fn ask(&mut self, question: &Question) -> Result<String, Failure>;

    /// Discard truncated output and retry a shorter prefix. The caller checkpoints only the
    /// accepted lines, so the next request still sees everything left out by a retry.
    fn ask_chunk(
        &mut self,
        lines: &[Line],
        remaining: Range<usize>,
        question: impl Fn(Range<usize>) -> Question,
    ) -> Result<(Range<usize>, String), Failure> {
        let mut range = analysis::first_chunk(lines, remaining);
        loop {
            match self.ask(&question(range.clone())) {
                Err(Failure::OutputLimit) if range.len() > 1 => {
                    range.end = range.start + range.len() / 2;
                }
                Ok(answer) => return Ok((range, answer)),
                Err(error) => return Err(error),
            }
        }
    }
}

struct Local<'a> {
    model: String,
    active: &'a Weak<Progress>,
}

impl Reader for Local<'_> {
    fn ask(&mut self, question: &Question) -> Result<String, Failure> {
        ollama::ask(
            &self.model,
            question.system,
            &question.prompt,
            &question.schema,
            self.active,
        )
    }
}

struct Run<'a> {
    job: Job,
    active: &'a Weak<Progress>,
}

/// Runs whatever the job still lacks. Dropping the progress pauses it.
pub(super) fn run(job: Job, machine: &Machine, active: &Weak<Progress>) -> Result<(), Stop> {
    let model = machine.language_model();
    let mut run = Run { job, active };
    if !run.job.notes.transcribed {
        // Speech needs the graphics memory that a loaded language model holds.
        ollama::unload(&model);
        run.transcribe(machine)?;
    }
    let mut reader = Local {
        model: model.clone(),
        active,
    };
    let result = run.read(&mut reader, |run| {
        ollama::unload(&model);
        run.hear_again(machine)
    });
    if !matches!(result, Err(Stop::Interrupted)) {
        ollama::unload(&model);
    }
    result
}

/// Terms longer than this list would push the transcript out of the recognizer's prompt.
const SPOKEN_TERMS: usize = 40;

impl Run<'_> {
    fn status(&self, step: usize, fraction: f32) -> Result<(), Stop> {
        let progress = self.active.upgrade().ok_or(Stop::Interrupted)?;
        let mut status = progress.lock().unwrap();
        status.step = step;
        status.fraction = fraction;
        drop(status);
        Ok(())
    }

    /// Hands finished parts to the editor.
    fn publish(&self) -> Result<(), Stop> {
        let progress = self.active.upgrade().ok_or(Stop::Interrupted)?;
        let position = self.job.position();
        let mut status = progress.lock().unwrap();
        status.step = position.0;
        status.fraction = position.1;
        status.found = Some(Arc::new(self.job.clone()));
        drop(status);
        Ok(())
    }

    fn prompt(&self) -> String {
        let first = self.job.vocabulary.len().min(SPOKEN_TERMS);
        self.job.vocabulary[..first].join("، ")
    }

    /// Recognizes speech, passing progress on and stopping when this scan does.
    fn recognize(
        &self,
        checkpoint: &mut speech::Checkpoint,
        gpu: bool,
        mut report: impl FnMut(f32, Option<&speech::Checkpoint>) + Send,
    ) -> Result<speech::Report, Stop> {
        let token = Arc::new(speech::Progress::new(speech::Status::new(true)));
        let inner = Arc::downgrade(&token);
        let (done, waiting) = mpsc::channel::<()>();
        let result = std::thread::scope(|scope| {
            scope.spawn(move || {
                // Owns the token, so leaving this loop also cancels the recognizer.
                while self.active.strong_count() > 0
                    && matches!(
                        waiting.recv_timeout(Duration::from_millis(250)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    )
                {
                    let status = token.lock().unwrap().clone();
                    report(status.overall(), status.checkpoint.as_deref());
                }
            });
            let result = speech::scan_local(checkpoint, gpu, &inner);
            drop(done);
            result
        });
        if self.active.strong_count() == 0 {
            return Err(Stop::Interrupted);
        }
        let report = result
            .map_err(|_| Stop::Failed("Could not create temporary files for this scan.".into()))?;
        Self::completed_audio(checkpoint, report)
    }

    fn completed_audio(
        checkpoint: &speech::Checkpoint,
        report: speech::Report,
    ) -> Result<speech::Report, Stop> {
        if report.transcribed
            && report.audio.len() == checkpoint.track.len()
            && report.notice.is_none()
            && checkpoint.clips.iter().all(|clip| clip.complete)
        {
            return Ok(report);
        }
        Err(Stop::Failed(
            match report.notice {
                Some(speech::Notice::Gpu) => {
                    "Speech recognition stopped. Close other apps that use the graphics card, then resume the scan."
                }
                Some(speech::Notice::Interpreter) => {
                    "Speech recognition needs uv. Install it, or set SCISSORS_WHISPER_PYTHON, then resume the scan."
                }
                Some(speech::Notice::Muted) => {
                    "These recordings have no sound to write down. Check that they are not muted."
                }
                Some(speech::Notice::Decode) => {
                    "The sound of a recording could not be read. Check that its file is still there."
                }
                _ => "Speech recognition stopped before the end. Resume the scan to try again.",
            }
            .into(),
        ))
    }

    fn transcribe(&mut self, machine: &Machine) -> Result<(), Stop> {
        self.status(0, self.job.heard())?;
        let clips = &self.job.layout.clips;
        let mut checkpoint = speech::Checkpoint::new(clips.clone(), self.prompt(), true);
        if self.job.notes.speech.len() == clips.len() {
            checkpoint.clips.clone_from(&self.job.notes.speech);
        }
        let mut latest = self.job.clone();
        let mut heard = usize::MAX;
        let active = self.active;
        let result = self.recognize(&mut checkpoint, machine.uses_graphics(), |_, checkpoint| {
            let Some(checkpoint) = checkpoint else {
                return;
            };
            // Chunks only ever add words, so their count tells whether there is news.
            let count = checkpoint
                .clips
                .iter()
                .map(|clip| clip.audio.words.len() + usize::from(clip.complete))
                .sum();
            if count != heard
                && let Some(progress) = active.upgrade()
            {
                heard = count;
                latest.notes.speech.clone_from(&checkpoint.clips);
                let mut status = progress.lock().unwrap();
                status.fraction = latest.heard();
                status.found = Some(Arc::new(latest.clone()));
            }
        });
        if result.is_err() {
            self.job.notes.speech = checkpoint.clips;
            self.publish()?;
        }
        let report = result?;
        let words = words(&self.job.layout, &report);
        if words.is_empty() {
            return Err(Stop::Failed(
                "No speech was found in these recordings. Check that they have the right sound."
                    .into(),
            ));
        }
        self.job.edit.words = Arc::new(words);
        self.job.edit.rebuild_lines();
        self.job.notes.speech = Vec::new();
        self.job.notes.transcribed = true;
        self.publish()
    }

    /// Everything the language model does. `listen` recognizes the unclear parts once more.
    fn read(
        &mut self,
        reader: &mut impl Reader,
        listen: impl FnOnce(&mut Self) -> Result<(), Stop>,
    ) -> Result<(), Stop> {
        self.refine(reader)?;
        if !self.job.notes.rechecked {
            self.status(2, 0.0)?;
            if !self.job.edit.terms.is_empty() {
                listen(self)?;
            }
            self.job.notes.rechecked = true;
            self.job.edit.rebuild_lines();
            self.publish()?;
        }
        self.outline(reader)?;
        while let Some(index) = self.job.edit.cuts.iter().position(|cut| cut.checking) {
            self.check_changed(reader, index)?;
            self.publish()?;
        }
        while let Some(&(start, end)) = self.job.edit.pending.first() {
            self.look_for_cuts(reader, start, end)?;
            self.publish()?;
        }
        Ok(())
    }

    /// A correction may change either the proposed cut or its earlier explanation.
    fn check_changed(&mut self, reader: &mut impl Reader, index: usize) -> Result<(), Stop> {
        let edit = &self.job.edit;
        let cut = &edit.cuts[index];
        let (start, end) = cut.range();
        let overlap = |start, end| {
            let first = edit.lines.partition_point(|line| line.end <= start);
            let last = edit.lines.partition_point(|line| line.start < end);
            first..last.max(first)
        };
        let earlier = cut
            .need
            .as_ref()
            .map_or(0..0, |need| overlap(need.start, need.end));
        let proposal = Proposal {
            lines: overlap(start, end),
            kind: cut.kind,
            title: cut.title.clone(),
            reason: cut.reason.clone(),
            covered_by: None,
        };
        let safe = !proposal.lines.is_empty()
            && (cut.need.is_none() || !earlier.is_empty())
            && analysis::read_check(&reader.ask(&analysis::ask_check(
                &edit.lines,
                &proposal,
                &edit.lines[earlier],
            ))?)?;
        let cut = &mut self.job.edit.cuts[index];
        cut.checking = false;
        if !safe {
            cut.decision = Some(Decision::Keep);
            cut.reason="After the wording changed, this passage could contain useful information. Keep it unless you are sure.".into();
        }
        Ok(())
    }

    fn refine(&mut self, reader: &mut impl Reader) -> Result<(), Stop> {
        let count = self.job.edit.lines.len();
        while self.job.notes.refined < count {
            let job = &mut self.job;
            let (range, answer) =
                reader.ask_chunk(&job.edit.lines, job.notes.refined..count, |range| {
                    analysis::ask_wording(&job.edit.lines, range, &job.vocabulary)
                })?;
            job.notes.doubts.extend(analysis::read_wording(
                &answer,
                &job.edit.words,
                &job.edit.lines,
                range.clone(),
                &job.vocabulary,
            )?);
            job.notes.refined = range.end;
            if range.end == count {
                let doubts = std::mem::take(&mut job.notes.doubts);
                let (fixes, terms) = analysis::sort_doubts(doubts, &job.vocabulary);
                job.edit.fixes = Arc::new(fixes);
                job.edit.terms = terms;
                job.edit.expose_corrections();
                job.edit.rebuild_lines();
            }
            self.publish()?;
        }
        Ok(())
    }

    /// Listens to unclear words alone, with sound around them. A word that is heard as the
    /// suggested term the second time needs no question.
    fn hear_again(&mut self, machine: &Machine) -> Result<(), Stop> {
        const AROUND: f64 = 4.0;
        const MOST: usize = 40;
        let edit = &self.job.edit;
        let layout = &self.job.layout;
        let (targets, clips): (Vec<_>, Vec<MainClip>) = edit
            .terms
            .iter()
            .filter(|term| term.answer.is_none())
            .take(MOST)
            .filter_map(|term| {
                let (from, to) = term.spans[0];
                let sources = layout.sources(edit.words[from].start, edit.words[to - 1].end);
                // Never use audio from another placement or across a removed interval.
                let &[(index, start, end)] = sources.as_slice() else {
                    return None;
                };
                let original = &layout.clips[index];
                let &(low, high) = original
                    .ranges
                    .iter()
                    .find(|&&(a, b)| a <= start && end <= b)?;
                let begin = (start - AROUND).max(low);
                let clip = MainClip {
                    ranges: vec![(begin, (end + AROUND).min(high))],
                    ..original.clone()
                };
                clip.stream
                    .is_some()
                    .then_some(((term.id, start - begin, end - begin), clip))
            })
            .unzip();
        if clips.is_empty() {
            return Ok(());
        }
        let mut checkpoint = speech::Checkpoint::new(clips, self.prompt(), true);
        let active = self.active;
        let report = self.recognize(&mut checkpoint, machine.uses_graphics(), |fraction, _| {
            if let Some(progress) = active.upgrade() {
                progress.lock().unwrap().fraction = fraction;
            }
        })?;
        let (ids, heard): (Vec<_>, Vec<_>) = targets
            .iter()
            .zip(&report.audio)
            .map(|(&(id, start, end), audio)| (id, heard_at(&audio.words, start, end)))
            .unzip();
        self.settle_heard(&ids, &heard);
        Ok(())
    }

    /// Keep confirmed spellings visible and reversible in the word list.
    fn settle_heard(&mut self, terms: &[Id], heard: &[String]) {
        for term in &mut self.job.edit.terms {
            if term.answer.is_none()
                && terms
                    .iter()
                    .zip(heard)
                    .any(|(id, text)| *id == term.id && same_word(text, &term.suggestion))
            {
                term.answer = Some(Answer::Use);
                term.reason="Corrected automatically after a second listen. You can keep the original wording.".into();
            }
        }
    }

    fn outline(&mut self, reader: &mut impl Reader) -> Result<(), Stop> {
        if !self.job.edit.sections.is_empty() {
            return Ok(());
        }
        let lines = self.job.edit.lines.clone();
        while self.job.notes.outlined < lines.len() {
            let notes = &mut self.job.notes;
            let current = notes.topics.last().map(|topic| topic.title.as_str());
            let (range, answer) =
                reader.ask_chunk(&lines, notes.outlined..lines.len(), |range| {
                    analysis::ask_topics(&lines, range, current)
                })?;
            let found = analysis::read_topics(&answer, &lines, range.clone())?;
            notes.topics.extend(found);
            notes.outlined = range.end;
            self.publish()?;
        }
        let duration = self.job.edit.duration;
        let topics = self.job.notes.topics.clone();
        let topics = if topics.len() > 1 {
            let answer = reader.ask(&analysis::ask_grouping(&topics, duration))?;
            analysis::read_grouping(&answer, &topics, duration)?
        } else {
            analysis::tidy_sections(topics, duration)
        };
        self.job.edit.sections = topics
            .into_iter()
            .zip(1..)
            .map(|(topic, id)| Section {
                id,
                start: topic.start,
                title: topic.title,
                seen: false,
                reviewed: false,
            })
            .collect();
        self.job.notes.topics.clear();
        self.publish()
    }

    /// Reads one request's worth of the transcript for cuts, and marks it as read.
    fn look_for_cuts(
        &mut self,
        reader: &mut impl Reader,
        start: f64,
        end: f64,
    ) -> Result<(), Stop> {
        let lines = self.job.edit.lines.clone();
        let section = self
            .job
            .edit
            .views()
            .into_iter()
            .find(|view| view.contains(start));
        let (title, mut until) = section.map_or_else(
            || (String::new(), end),
            |view| (view.title.clone(), view.end.min(end)),
        );
        let whole = self.job.edit.lines_in(start, until);
        let mut found = Vec::new();
        if !whole.is_empty() {
            let earlier: Vec<_> = self
                .job
                .notes
                .points
                .iter()
                .filter(|point| point.end <= start)
                .cloned()
                .collect();
            let (range, answer) = reader.ask_chunk(&lines, whole.clone(), |range| {
                analysis::ask_cuts(&lines, range, &title, &earlier)
            })?;
            if range.end < whole.end {
                until = lines[range.end].start;
            }
            let (points, proposals) = analysis::read_cuts(&answer, &lines, range, &earlier)?;
            for proposal in proposals {
                let covered = proposal
                    .covered_by
                    .as_ref()
                    .map_or(0..0, |point| self.job.edit.lines_in(point.start, point.end));
                let check = analysis::ask_check(&lines, &proposal, &lines[covered]);
                if analysis::read_check(&reader.ask(&check)?)? {
                    found.push(self.cut(&proposal, start, until));
                }
            }
            self.job
                .notes
                .points
                .retain(|point| point.start < start || point.start >= until);
            self.job.notes.points.extend(points);
            self.job
                .notes
                .points
                .sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        self.add_silences(&mut found, start, until);
        let edit = &mut self.job.edit;
        found.retain(|new| !edit.conflicts_with_decisions(new));
        let next = edit.cuts.iter().map(|cut| cut.id).max().unwrap_or_default() + 1;
        for (cut, id) in found.into_iter().zip(next..) {
            edit.cuts.push(Cut { id, ..cut });
        }
        edit.cuts.sort_by(|a, b| a.start.total_cmp(&b.start));
        if until < end - 0.05 {
            edit.pending[0].0 = until.max(start + 0.05);
        } else {
            edit.pending.remove(0);
        }
        Ok(())
    }

    fn add_silences(&self, found: &mut Vec<Cut>, start: f64, until: f64) {
        for (from, to) in analysis::quiet(&self.job.edit.words, start, until) {
            if found.iter().any(|cut| cut.start < to && cut.end > from) {
                continue;
            }
            found.push(Cut {
                id: 0,
                kind: Kind::NoSpeech,
                title: "Nobody speaks".into(),
                reason: format!(
                    "Nobody speaks for {}. Watch it before you decide.",
                    super::length(to - from)
                ),
                start: from,
                end: to,
                need: None,
                term: None,
                checking: false,
                decision: None,
                edges: None,
            });
        }
    }

    fn cut(&self, proposal: &Proposal, low: f64, high: f64) -> Cut {
        /// Silence to leave beside a word, when there is any.
        const MARGIN: f64 = 0.15;
        let edit = &self.job.edit;
        let first = &edit.lines[proposal.lines.start];
        let last = &edit.lines[proposal.lines.end - 1];
        let before = (first.words.0.checked_sub(1)).map_or(low, |index| edit.words[index].end);
        let after = edit.words.get(last.words.1).map_or(high, |word| word.start);
        let start = first.start - ((first.start - before) / 2.0).clamp(0.0, MARGIN);
        let end = last.end + ((after - last.end) / 2.0).clamp(0.0, MARGIN);
        let need = proposal.covered_by.as_ref().map(|point| Need {
            start: point.start,
            end: point.end,
        });
        let touches = |&(from, to): &(usize, usize)| {
            let (from, to) = (edit.words[from].start, edit.words[to - 1].end);
            let inside = |start: f64, end: f64| from < end && to > start;
            inside(start, end)
                || need
                    .as_ref()
                    .is_some_and(|need| inside(need.start, need.end))
        };
        let term = edit
            .terms
            .iter()
            .find(|term| !term.settled() && term.spans.iter().any(touches))
            .map(|term| term.id);
        Cut {
            id: 0,
            kind: proposal.kind,
            title: proposal.title.clone(),
            reason: proposal.reason.clone(),
            start: start.max(low),
            end: end.min(high),
            need,
            term,
            checking: false,
            decision: None,
            edges: None,
        }
    }
}

/// Only words centered in the disputed span count as confirmation.
fn heard_at(words: &[Word], start: f64, end: f64) -> String {
    let mut heard = String::new();
    for word in words
        .iter()
        .filter(|w| (start..end).contains(&f64::midpoint(w.start, w.end)))
    {
        if !analysis::confident(word) {
            return String::new();
        }
        heard.push_str(&word.text);
    }
    heard
}

/// The recognizer's words in recording time. It hears each clip from its first range to its
/// last, so words inside footage that was already cut are dropped.
fn words(layout: &Layout, report: &speech::Report) -> Vec<Word> {
    let mut words = Vec::new();
    for (index, (clip, audio)) in layout.clips.iter().zip(&report.audio).enumerate() {
        let Some(&(from, _)) = clip.ranges.first() else {
            continue;
        };
        for word in &audio.words {
            let Some(start) = layout.time(index, from + word.start) else {
                continue;
            };
            let end = start + (word.end - word.start).max(0.02) / clip.speed;
            words.push(Word {
                start,
                end: end.min(layout.duration),
                ..word.clone()
            });
        }
    }
    words
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::model::tests::word;
    use super::*;
    use serde_json::json;

    /// Answers each kind of question the way a model would.
    struct Script;

    impl Reader for Script {
        fn ask(&mut self, question: &Question) -> Result<String, Failure> {
            let has = |name: &str| question.schema["properties"].get(name).is_some();
            let number = |text: &str| {
                question
                    .prompt
                    .lines()
                    .filter(|line| line.contains(text))
                    .find_map(|line| line.split_once(':')?.0.parse::<usize>().ok())
            };
            Ok(if has("words") {
                json!({"words": [
                    {"line": 1, "heard": "ابورت کنترلر", "term": "AbortController",
                     "sure": false, "reason": "It cancels a request"},
                    {"line": 5, "heard": "ابورت کنترلر", "term": "AbortController",
                     "sure": false, "reason": "It cancels a request"},
                    {"line": 0, "heard": "ریکت", "term": "React", "sure": true, "reason": ""},
                ]})
            } else if has("topics") {
                json!({"topics": [{"line": 0, "title": "Build the form"},
                                  {"line": 3, "title": "Fix the request"}]})
            } else if has("sections") {
                json!({"sections": [{"first": 0, "title": "Build the form"},
                                    {"first": 1, "title": "Fix the request"}]})
            } else if has("cuts") {
                let again = number("دوباره");
                let known = number("The form");
                json!({
                    "points": number("فرم").map(|line| json!({
                        "from": line, "to": line, "text": "The form"})).into_iter().collect::<Vec<_>>(),
                    "cuts": again.map(|line| json!({
                        "from": line, "to": line + 1, "kind": "repeat", "covered_by": known,
                        "title": "Same form", "reason": "It is the same form"}))
                        .into_iter().collect::<Vec<_>>(),
                })
            } else {
                json!({"safe": true})
            }
            .to_string())
        }
    }

    /// Complete a UI fixture's queued rechecks without using the local models.
    pub(in crate::app::livestream) fn finish_checks(live: &mut super::super::Livestream) {
        let job = live.job.clone().unwrap();
        assert!(!job.finished() && job.edit.pending.is_empty());
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job,
            active: &active,
        };
        run.read(&mut Script, |_| Ok(())).unwrap();
        live.scanning = Some(token);
        live.absorb();
        live.scanning = None;
        assert!(live.job.as_ref().unwrap().finished());
    }

    fn job() -> Job {
        let clip = MainClip {
            id: "a".into(),
            path: "live.mkv".into(),
            stream: Some(1),
            offset: 0,
            skip_gap: false,
            length: 600_000,
            speed: 1.0,
            ranges: vec![(0.0, 600.0)],
        };
        let mut job = Job::new(Layout::new(vec![clip]), vec!["React".into()]);
        let mut words = Vec::new();
        for (start, line) in [
            (10.0, "این فرم با ریکت"),
            (40.0, "بعد ابورت کنترلر میاد"),
            (70.0, "تموم شد دیگه"),
            (300.0, "حالا بریم سراغ درخواست"),
            (330.0, "دوباره همون رو می‌سازیم"),
            (350.0, "باز هم ابورت کنترلر"),
            (400.0, "خداحافظ"),
        ] {
            let mut time = start;
            for text in line.split(' ') {
                words.push(word(time, text));
                time += 0.5;
            }
        }
        job.edit.words = Arc::new(words);
        job.edit.rebuild_lines();
        job.notes.transcribed = true;
        job
    }

    #[test]
    fn a_scan_finds_words_sections_and_cuts_and_publishes_each_part() {
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job,
            active: &active,
        };
        run.read(&mut Script, |_| Ok(())).unwrap();
        let edit = &run.job.edit;
        assert!(edit.fixes.is_empty());
        assert_eq!(edit.terms[0].answer, Some(Answer::Use));
        assert!(edit.lines[0].text.ends_with("React"));
        assert_eq!(edit.terms.len(), 3);
        assert_eq!(edit.sections.len(), 2);
        assert!((edit.sections[1].start - 300.0).abs() < 1e-9);
        let kinds: Vec<_> = edit.cuts.iter().map(|cut| cut.kind).collect();
        assert_eq!(
            kinds.iter().filter(|&&kind| kind == Kind::Repeat).count(),
            1
        );
        assert!(kinds.contains(&Kind::NoSpeech));
        let repeat = edit.cuts.iter().find(|it| it.kind == Kind::Repeat).unwrap();
        assert_eq!(repeat.need.as_ref().map(|need| need.start), Some(10.0));
        assert_eq!(repeat.term, Some(edit.terms[2].id));
        assert!(run.job.finished());
        let mut ids: Vec<_> = edit.cuts.iter().map(|cut| cut.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), edit.cuts.len());
        let found = token.lock().unwrap().found.clone().unwrap();
        assert_eq!(*found, run.job);
    }

    #[test]
    fn a_limited_cut_answer_only_advances_past_the_lines_read_on_retry() {
        #[derive(Default)]
        struct LimitThenPause(Vec<Vec<usize>>);
        impl Reader for LimitThenPause {
            fn ask(&mut self, question: &Question) -> Result<String, Failure> {
                if question.schema["properties"].get("cuts").is_none() {
                    return Script.ask(question);
                }
                let (_, lines) = question.prompt.split_once("Transcript lines:\n").unwrap();
                self.0.push(
                    lines
                        .lines()
                        .map(|line| line.split_once(':').unwrap().0.parse().unwrap())
                        .collect(),
                );
                match self.0.len() {
                    1 => Err(Failure::OutputLimit),
                    2 => Script.ask(question),
                    _ => Err(Failure::Interrupted),
                }
            }
        }
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job,
            active: &active,
        };
        let mut reader = LimitThenPause::default();
        assert!(matches!(
            run.read(&mut reader, |_| Ok(())),
            Err(Stop::Interrupted)
        ));
        assert_eq!(reader.0, [vec![0, 1, 2], vec![0], vec![1, 2]]);
        let saved = token.lock().unwrap().found.clone().unwrap();
        assert_eq!(saved.edit.pending, [(40.0, 600.0)]);
        assert_eq!(saved.notes.points.len(), 1);
        run.job = (*saved).clone();
        run.read(&mut Script, |_| Ok(())).unwrap();
        assert!(run.job.finished());
        assert_eq!(run.job.notes.points.len(), 1);
        assert!(run.job.edit.cuts.iter().any(|cut| cut.kind == Kind::Repeat));
    }

    #[test]
    fn a_limit_on_one_line_stops_without_advancing_the_checkpoint() {
        struct AlwaysLimited(usize);
        impl Reader for AlwaysLimited {
            fn ask(&mut self, _: &Question) -> Result<String, Failure> {
                self.0 += 1;
                assert!(self.0 <= 3);
                Err(Failure::OutputLimit)
            }
        }
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job: job.clone(),
            active: &active,
        };
        let mut reader = AlwaysLimited(0);
        assert!(matches!(
            run.read(&mut reader, |_| Ok(())),
            Err(Stop::Failed(_))
        ));
        assert_eq!(reader.0, 3); // Seven lines, then three, then one.
        assert_eq!(run.job, job);
        assert!(token.lock().unwrap().found.is_none());
    }

    #[test]
    fn a_paused_scan_stops_and_resumes_where_it_was() {
        struct Limited(Script, usize);
        impl Reader for Limited {
            fn ask(&mut self, question: &Question) -> Result<String, Failure> {
                self.1 = self.1.checked_sub(1).ok_or(Failure::Interrupted)?;
                self.0.ask(question)
            }
        }
        let whole = {
            let job = job();
            let token = Arc::new(Progress::new(Status::new(&job)));
            let active = Arc::downgrade(&token);
            let mut run = Run {
                job,
                active: &active,
            };
            run.read(&mut Script, |_| Ok(())).unwrap();
            run.job.edit
        };
        let mut job = job();
        for _ in 0..20 {
            let token = Arc::new(Progress::new(Status::new(&job)));
            let active = Arc::downgrade(&token);
            let mut run = Run {
                job: job.clone(),
                active: &active,
            };
            let result = run.read(&mut Limited(Script, 2), |_| Ok(()));
            let found = token.lock().unwrap().found.clone();
            if let Some(found) = found {
                job = (*found).clone();
            }
            if result.is_ok() {
                break;
            }
        }
        assert!(job.finished());
        assert_eq!(job.edit, whole);
    }

    #[test]
    fn a_word_heard_right_the_second_time_is_corrected() {
        let job = job();
        let active = Weak::new();
        let mut run = Run {
            job,
            active: &active,
        };
        run.job.edit.terms = vec![super::super::model::Term {
            id: 4,
            spans: vec![(5, 7)],
            suggestion: "AbortController".into(),
            reason: String::new(),
            answer: None,
        }];
        run.settle_heard(&[4], &["و".into()]);
        assert_eq!(run.job.edit.terms.len(), 1);
        run.settle_heard(&[4], &["بعدabortcontrollerمیاد".into()]);
        assert_eq!(run.job.edit.terms[0].answer, None);
        run.settle_heard(&[4], &["AbortController".into()]);
        assert_eq!(run.job.edit.terms[0].answer, Some(Answer::Use));
    }

    #[test]
    fn time_left_counts_only_this_run() {
        let status = Status::at(0.5, 3, 0.0, Duration::from_secs(100));
        assert!((status.overall() - 0.72).abs() < 1e-4);
        let left = status.remaining().unwrap();
        assert!((left - 100.0 * 0.28 / 0.22).abs() < 1.0);
        assert!(
            Status::at(0.72, 3, 0.0, Duration::from_secs(100))
                .remaining()
                .is_none()
        );
    }

    #[test]
    fn recognized_words_move_to_recording_time_without_cut_footage() {
        let clip = |id: &str, ranges: Vec<(f64, f64)>| MainClip {
            id: id.into(),
            path: "live.mkv".into(),
            stream: Some(1),
            offset: 0,
            skip_gap: false,
            length: 0,
            speed: 1.0,
            ranges,
        };
        let layout = Layout::new(vec![
            clip("a", vec![(5.0, 15.0), (25.0, 35.0)]),
            clip("b", vec![(100.0, 110.0)]),
        ]);
        let audio = |times: &[f64]| super::super::super::cleanup::model::Audio {
            words: times.iter().map(|&time| word(time, "a")).collect(),
            ..Default::default()
        };
        let report = speech::Report {
            audio: vec![audio(&[1.0, 12.0, 21.0]), audio(&[2.0])],
            transcribed: true,
            notice: None,
        };
        let starts: Vec<_> = words(&layout, &report)
            .iter()
            .map(|word| word.start)
            .collect();
        assert_eq!(starts, [1.0, 11.0, 22.0]);
    }

    #[test]
    fn one_successful_recording_does_not_mask_a_decode_failure() {
        let mut clips = job().layout.clips.clone();
        clips.push(clips[0].clone());
        let mut checkpoint = speech::Checkpoint::new(clips, String::new(), true);
        Arc::make_mut(&mut checkpoint.clips[0]).complete = true;
        let report = |notice| speech::Report {
            audio: vec![crate::app::cleanup::model::Audio::default(); 2],
            transcribed: true,
            notice,
        };
        assert!(Run::completed_audio(&checkpoint, report(Some(speech::Notice::Decode))).is_err());
        assert!(Run::completed_audio(&checkpoint, report(None)).is_err());
        Arc::make_mut(&mut checkpoint.clips[1]).complete = true;
        assert!(Run::completed_audio(&checkpoint, report(None)).is_ok());
    }

    #[test]
    fn rechecks_use_the_corrected_words_and_retry_a_failed_check() {
        struct Recheck(&'static str);
        impl Reader for Recheck {
            fn ask(&mut self, question: &Question) -> Result<String, Failure> {
                assert!(question.prompt.contains("CustomController"));
                Ok(self.0.into())
            }
        }
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let weak = Arc::downgrade(&token);
        let mut run = Run { job, active: &weak };
        run.read(&mut Script, |_| Ok(())).unwrap();
        let edit = &mut run.job.edit;
        edit.terms[2].answer = Some(Answer::Edit("CustomController".into()));
        edit.rebuild_lines();
        let repeat = edit
            .cuts
            .iter_mut()
            .find(|cut| cut.kind == Kind::Repeat)
            .unwrap();
        let id = repeat.id;
        repeat.checking = true;
        assert!(run.read(&mut Recheck("{}"), |_| Ok(())).is_err());
        assert!(!run.job.finished());
        run.read(&mut Recheck(r#"{"safe":false}"#), |_| Ok(()))
            .unwrap();
        assert!(run.job.finished());
        assert_eq!(run.job.edit.cut(id).unwrap().decision, Some(Decision::Keep));
    }

    #[test]
    fn review_probe_recheck_kept() {
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job,
            active: &active,
        };
        run.read(&mut Script, |_| Ok(())).unwrap();
        let first = run
            .job
            .edit
            .cuts
            .iter_mut()
            .find(|c| c.kind == Kind::NoSpeech)
            .unwrap();
        let wanted = first.range();
        first.decision = Some(super::super::model::Decision::Keep);
        let gone = [(280., 281.)];
        run.job.edit = run.job.edit.without(&gone, &gone);
        run.job.notes = run.job.notes.without(&gone);
        run.read(&mut Script, |_| Ok(())).unwrap();
        let copies: Vec<_> = run
            .job
            .edit
            .cuts
            .iter()
            .filter(|c| c.range() == wanted)
            .collect();
        assert_eq!(copies.len(), 1, "{copies:?}");
    }

    #[test]
    fn review_probe_hearing_wrong_codec() {
        let job = job();
        let mut run = Run {
            job,
            active: &Weak::new(),
        };
        run.job.edit.terms = vec![super::super::model::Term {
            id: 4,
            spans: vec![(5, 7)],
            suggestion: "h265".into(),
            reason: String::new(),
            answer: None,
        }];
        run.settle_heard(
            &[4],
            &[heard_at(&[word(0.0, "h265"), word(1.0, "h264")], 1.0, 1.4)],
        );
        assert_eq!(run.job.edit.terms.len(), 1, "{:?}", run.job.edit.fixes);
    }

    #[test]
    fn review_probe_truncated_response() {
        struct Truncated;
        impl Reader for Truncated {
            fn ask(&mut self, _: &Question) -> Result<String, Failure> {
                Ok(r#"{"cuts":[{"#.to_string())
            }
        }
        let job = job();
        let token = Arc::new(Progress::new(Status::new(&job)));
        let active = Arc::downgrade(&token);
        let mut run = Run {
            job,
            active: &active,
        };
        let result = run.read(&mut Truncated, |_| Ok(()));
        assert!(
            result.is_err() || !run.job.finished(),
            "scan marked complete with malformed responses"
        );
    }
}

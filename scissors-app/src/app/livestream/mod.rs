//! Edit livestream: turns hours of recording into a video, one section at a time. A local scan
//! writes down the speech and suggests what could go; the user decides about every cut. All of
//! it stays off the timeline until Apply writes the draft as one undoable edit.
mod analysis;
mod fixture;
pub(super) mod layout;
pub(super) mod machine;
mod menu;
pub(super) mod model;
mod ollama;
mod saved;
mod scan;
mod screen;

use super::{
    cleanup::model::{MainClip, Suggestion, main_track},
    project_playhead::PlayheadChange,
    *,
};
use input::LivestreamField;
use layout::{Layout, Timeline};
use model::{Answer, Cut, Decision, Edit, Id, Section, SectionView};
use scan::Job;
use std::collections::HashSet;

pub(super) use menu::{Assistant, Choice, Saved, assistant_button};
pub(super) use saved::SavedLivestream;

/// `4:18` or `2:28:40`.
pub(super) fn length(seconds: f64) -> String {
    let total = crate::numeric::rounded_f64_to_u64(seconds.max(0.0));
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// `01:08:30`, for a place in the recording.
fn clock(seconds: f64) -> String {
    let total = crate::numeric::f64_to_u64(seconds.max(0.0) + 0.001);
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        total / 60 % 60,
        total % 60
    )
}

fn many(count: usize, one: &str, more: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { more })
}

/// Whole percentage points completed. An empty sum can report negative zero.
pub(super) fn progress_percent(fraction: f32) -> u32 {
    crate::numeric::f64_to_u32(f64::from(fraction.clamp(0.0, 1.0) * 100.0))
}

/// The lengths a finished video can aim for, in seconds.
const GOALS: [(&str, Option<(f64, f64)>); 4] = [
    ("No goal", None),
    ("15 to 30 min", Some((900.0, 1800.0))),
    ("30 to 60 min", Some((1800.0, 3600.0))),
    ("60 to 90 min", Some((3600.0, 5400.0))),
];
const DEFAULT_GOAL: usize = 2;

/// Output speeds run from 1.00× to 1.25× in steps of 0.05.
const FASTEST: f64 = 1.25;
const SPEED_STEP: f64 = 0.05;
/// How long the report of a change stays up.
const TOAST: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Screen {
    Setup,
    #[default]
    Scan,
    Words,
    Sections,
    Review,
    Draft,
}

/// Which rows a list shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
enum Filter {
    #[default]
    All,
    Open,
    Later,
}

impl Filter {
    const ALL: [Self; 3] = [Self::All, Self::Open, Self::Later];
}

/// How much of the recording the review timeline shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
enum Zoom {
    #[default]
    Cut,
    Section,
    Recording,
}

/// What is playing, so its button can offer to stop it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Play {
    Word,
    Section,
    EditedSection,
    FromPlayhead,
    /// A cut as the draft would play it.
    Joined,
    Original,
    /// The passage a cut relies on.
    Need,
    Draft,
    Joins,
}

/// Playback that ends, or jumps, by itself. Times are project seconds.
#[derive(Clone, Debug, PartialEq)]
struct Playing {
    play: Play,
    stop: f64,
    remaining: std::collections::VecDeque<(f64, f64)>,
}

/// How to take back the last change.
#[derive(Clone, Debug)]
enum Undo {
    Cut {
        id: Id,
        decision: Option<Decision>,
        join: usize,
    },
    Sections {
        sections: Vec<Section>,
        selected: Id,
    },
}

#[derive(Clone, Debug)]
struct Said {
    scheduled: std::cell::Cell<bool>,
    text: String,
    undo: Option<Undo>,
    since: Instant,
}

/// Where the user is, kept with the project.
#[derive(Clone, Debug, Default, PartialEq)]
struct Place {
    screen: Screen,
    section: Id,
    cut: Option<Id>,
    term: Option<Id>,
    /// Index of the join the draft shows.
    join: usize,
}

/// Whether the models a scan needs are here.
#[derive(Default)]
enum Models {
    #[default]
    Unknown,
    Checking(Option<machine::Report>),
    Known(machine::Report),
    Downloading(Arc<machine::Download>, machine::Report),
}

impl Models {
    const fn report(&self) -> Option<&machine::Report> {
        match self {
            Self::Unknown => None,
            Self::Checking(report) => report.as_ref(),
            Self::Known(report) | Self::Downloading(_, report) => Some(report),
        }
    }
}

/// How the last run of an unfinished scan ended.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
enum Ended {
    /// Scissors closed while it ran.
    #[default]
    Closed,
    Paused,
    Failed(String),
}

/// The draft just applied, while its Undo is on offer.
struct Applied {
    text: String,
    revision: u64,
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each flag is a part of the screen that opens and closes on its own."
)]
pub(super) struct Livestream {
    /// Shown full screen instead of the editor. A scan continues while it's hidden.
    pub(super) open: bool,
    /// Choosing recordings for a new scan. The saved review stays until that scan starts.
    setup: bool,
    place: Place,
    // Setup
    /// Main-track clips left out of the next scan.
    skipped_clips: HashSet<String>,
    /// Terms of this project, in the order they were added.
    terms: Vec<String>,
    /// Terms of either list to ignore this time.
    skipped_terms: HashSet<String>,
    goal: Option<usize>,
    details: bool,
    models: Models,
    // Text being typed
    term_draft: String,
    spelling: Option<String>,
    naming: Option<String>,
    // The scan and its results
    job: Option<Job>,
    scanning: Option<Arc<scan::Progress>>,
    ended: Ended,
    /// The scan before this one, checked for the same decisions.
    rechecking: bool,
    // The timeline since the scan
    /// Recording ranges that no longer play.
    removed: Vec<(f64, f64)>,
    needs_rescan: bool,
    synced: Option<u64>,
    // Review
    filter: Filter,
    list: Filter,
    zoom: Zoom,
    comparing: bool,
    /// The section whose summary is shown instead of a cut.
    finished: bool,
    welcome: bool,
    skip_remember: bool,
    /// Index into the word check's text sizes.
    text_size: usize,
    playing: Option<Playing>,
    said: Option<Said>,
    // Draft
    speed: Option<f64>,
    /// Last output factor written to the timeline, independent of manual placement speeds.
    pub(super) applied_speed: Option<f64>,
    pub(super) generation: u64,
    resume_at: Option<f64>,
    fade: bool,
    confirming: bool,
    applied: Option<Applied>,
    lanes: screen::Lanes,
}

impl Livestream {
    fn previews_edited_section(&self, view: &model::SectionView) -> bool {
        match self.screen() {
            Screen::Review => self.finished,
            Screen::Sections => view.progress == model::Progress::Done,
            _ => false,
        }
    }

    pub(super) fn record_split(&mut self, left: &str, right: &str) {
        let Some(job) = self.job.as_mut() else { return };
        let layout = &job.layout;
        let origin = layout.descendants.get(left).cloned().or_else(|| {
            layout
                .clips
                .iter()
                .any(|clip| clip.id == left)
                .then(|| left.to_owned())
        });
        if let Some(origin) = origin {
            Arc::make_mut(&mut job.layout)
                .descendants
                .insert(right.to_owned(), origin);
        }
    }

    fn multiplier(&self) -> f64 {
        self.speed() / self.applied_speed.unwrap_or(1.0)
    }

    const fn screen(&self) -> Screen {
        if self.setup || self.job.is_none() {
            Screen::Setup
        } else {
            self.place.screen
        }
    }

    fn goal(&self) -> (&'static str, Option<(f64, f64)>) {
        GOALS[self.goal.unwrap_or(DEFAULT_GOAL)]
    }

    fn speed(&self) -> f64 {
        self.speed.unwrap_or(1.0)
    }

    fn edit(&self) -> Option<&Edit> {
        self.job.as_ref().map(|job| &job.edit)
    }

    fn edit_mut(&mut self) -> Option<&mut Edit> {
        self.job.as_mut().map(|job| &mut job.edit)
    }

    /// Ranges cut by hand since the scan. The draft's own applied cuts don't count.
    fn changed(&self) -> Vec<(f64, f64)> {
        let Some(edit) = self.edit() else {
            return Vec::new();
        };
        let marked = edit.removed();
        let mut out = Vec::new();
        for &(start, end) in &self.removed {
            let mut cursor = start;
            for &(from, to) in &marked {
                if to <= cursor || from >= end {
                    continue;
                }
                if from - cursor > 0.05 {
                    out.push((cursor, from));
                }
                cursor = cursor.max(to);
            }
            if end - cursor > 0.05 {
                out.push((cursor, end));
            }
        }
        out
    }

    /// The completed fraction of a scan, running or not.
    fn fraction(&self) -> f32 {
        self.scanning.as_ref().map_or_else(
            || {
                self.job
                    .as_ref()
                    .map_or(0.0, |job| scan::overall(job.position()))
            },
            |progress| progress.lock().unwrap().overall(),
        )
    }

    /// Whether a scan still has something to do, running or not.
    fn unfinished(&self) -> bool {
        self.job.as_ref().is_some_and(|job| !job.finished())
    }

    /// The selected section, or the first one.
    fn section<'a>(&self, views: &'a [SectionView]) -> Option<&'a SectionView> {
        views
            .iter()
            .find(|view| view.id == self.place.section)
            .or_else(|| views.first())
    }

    fn cut(&self) -> Option<&Cut> {
        self.edit()?.cut(self.place.cut?)
    }

    fn say(&mut self, text: impl Into<String>, undo: Option<Undo>) {
        self.said = Some(Said {
            scheduled: std::cell::Cell::new(false),
            text: text.into(),
            undo,
            since: Instant::now(),
        });
    }

    pub(super) fn clear_playing(&mut self) {
        self.playing = None;
    }

    fn is_playing(&self, play: Play) -> bool {
        self.playing.as_ref().is_some_and(|it| it.play == play)
    }

    fn already_applied(&self, id: Id) -> bool {
        self.edit()
            .and_then(|edit| edit.cut(id))
            .is_some_and(|cut| {
                let (start, end) = cut.range();
                end - start - model::covered(&self.removed, start, end) <= 0.1
            })
    }

    fn locked_passage(&mut self, id: Id) -> bool {
        if !self.already_applied(id) {
            return false;
        }
        self.say(
            "Already cut. Undo on the timeline to restore this passage.",
            None,
        );
        true
    }

    /// Takes what the running scan found since the last look. Everything the user decided
    /// meanwhile stays.
    fn absorb(&mut self) {
        let Some(found) = self
            .scanning
            .as_ref()
            .and_then(|progress| progress.lock().unwrap().found.take())
        else {
            return;
        };
        let Some(job) = &mut self.job else {
            return;
        };
        let found = Arc::unwrap_or_clone(found);
        let edit = &mut job.edit;
        let mut reworded =
            !Arc::ptr_eq(&edit.words, &found.edit.words) || edit.fixes != found.edit.fixes;
        let answered = std::mem::take(&mut edit.terms);
        edit.terms = found
            .edit
            .terms
            .into_iter()
            .map(|mut term| {
                if let Some(mine) = answered
                    .iter()
                    .find(|mine| mine.id == term.id && mine.answer.is_some())
                {
                    term.answer.clone_from(&mine.answer);
                }
                term
            })
            .collect();
        reworded |= edit.terms != answered;
        edit.words = found.edit.words;
        edit.fixes = found.edit.fixes;
        if edit.sections.is_empty() {
            edit.sections = found.edit.sections;
        }
        for mine in edit.cuts.iter_mut().filter(|cut| cut.checking) {
            if let Some(checked) = found
                .edit
                .cuts
                .iter()
                .find(|cut| cut.id == mine.id && !cut.checking)
            {
                mine.checking = false;
                if checked.decision == Some(Decision::Keep) && mine.decision.is_none() {
                    mine.decision = checked.decision;
                    mine.reason.clone_from(&checked.reason);
                }
            }
        }
        let known: HashSet<Id> = edit.cuts.iter().map(|cut| cut.id).collect();
        let new: Vec<_> = found
            .edit
            .cuts
            .into_iter()
            .filter(|cut| !known.contains(&cut.id) && !edit.conflicts_with_decisions(cut))
            .collect();
        edit.cuts.extend(new);
        edit.cuts.sort_by(|a, b| a.start.total_cmp(&b.start));
        edit.pending = found.edit.pending;
        job.notes = found.notes;
        if reworded {
            edit.rebuild_lines();
        }
    }
}

impl ScissorsRoot {
    // ---- The main track

    fn livestream_track(&self) -> Vec<MainClip> {
        main_track(
            &self.project_timeline_clips(),
            self.project.tracks.primary(),
        )
    }

    /// Notices edits made on the timeline since the scan. Cheap unless something changed.
    fn sync_livestream(&mut self) {
        let revision = self.project.history.revision;
        if self.project.livestream.job.is_none()
            || self.project.livestream.synced == Some(revision)
            || self.cleanup_loading()
        {
            return;
        }
        self.flush_clip_settings();
        let track = self.livestream_track();
        let livestream = &mut self.project.livestream;
        let Some(job) = &livestream.job else {
            return;
        };
        let timeline = Timeline {
            scanned: &job.layout,
            track: &track,
        };
        livestream.needs_rescan = timeline.needs_rescan();
        livestream.removed = timeline.removed();
        livestream.synced = Some(revision);
    }

    /// The project second that plays a recording time.
    fn livestream_project_time(&self, time: f64) -> Option<f64> {
        let layout = self.project.livestream.job.as_ref()?.layout.clone();
        let track = self.livestream_track();
        Timeline {
            scanned: &layout,
            track: &track,
        }
        .project(time)
    }

    /// The recording time at the playhead.
    pub(super) fn livestream_time(&self) -> f64 {
        let Some(job) = &self.project.livestream.job else {
            return 0.0;
        };
        let track = self.livestream_track();
        Timeline {
            scanned: &job.layout,
            track: &track,
        }
        .recording(self.preview_ui.playback.current_time())
        .unwrap_or(0.0)
    }

    // ---- Opening and closing

    /// Opens the setup for a new scan.
    pub(super) fn open_livestream_setup(&mut self, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        livestream.open = true;
        livestream.setup = true;
        livestream.said = None;
        self.check_livestream_models(false, cx);
        self.show_livestream(cx);
    }

    /// Goes back to where the user stopped.
    pub(super) fn resume_livestream(&mut self, cx: &Context<Self>) {
        self.sync_livestream();
        let livestream = &mut self.project.livestream;
        livestream.open = true;
        livestream.setup = false;
        livestream.said = None;
        if livestream.unfinished() {
            livestream.place.screen = Screen::Scan;
            if livestream.scanning.is_none() {
                self.start_livestream_scan(cx);
            }
            return;
        }
        if livestream.place.screen == Screen::Review {
            livestream.welcome = !livestream.finished && livestream.place.cut.is_some();
        }
        if let Some(time) = livestream
            .resume_at
            .take()
            .filter(|_| livestream.place.screen == Screen::Review)
        {
            self.seek_livestream(time, cx);
        } else {
            self.show_livestream(cx);
        }
    }

    /// Opens the list of sections, or the scan when there are none yet.
    pub(super) fn open_livestream_sections(&mut self, cx: &Context<Self>) {
        self.sync_livestream();
        self.project.livestream.open = true;
        let ready = self.project.livestream.edit();
        if ready.is_some_and(|edit| !edit.sections.is_empty()) {
            self.livestream_go(Screen::Sections, cx);
        } else {
            self.livestream_go(Screen::Scan, cx);
        }
    }

    pub(super) fn close_livestream(&mut self, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        self.commit_livestream_drafts(cx);
        if self.project.livestream.screen() == Screen::Review {
            self.project.livestream.resume_at = Some(self.livestream_time());
        }
        let livestream = &mut self.project.livestream;
        livestream.open = false;
        livestream.said = None;
        livestream.confirming = false;
        livestream.welcome = false;
        self.reveal_project_playhead();
    }

    fn livestream_go(&mut self, screen: Screen, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        self.commit_livestream_drafts(cx);
        let livestream = &mut self.project.livestream;
        livestream.setup = false;
        livestream.resume_at = None;
        livestream.place.screen = screen;
        livestream.said = None;
        livestream.finished = false;
        livestream.comparing = false;
        livestream.welcome = false;
        self.show_livestream(cx);
    }

    /// Selects something that exists for the current screen, and shows its first picture.
    fn show_livestream(&mut self, cx: &Context<Self>) {
        let playhead = self.livestream_time();
        let livestream = &mut self.project.livestream;
        let Some(job) = &livestream.job else {
            return;
        };
        let edit = &job.edit;
        let views = edit.views();
        let place = &mut livestream.place;
        if let Some(view) = views
            .iter()
            .find(|view| view.id == place.section)
            .or_else(|| views.first())
        {
            place.section = view.id;
        }
        if livestream.setup {
            return;
        }
        let time = match place.screen {
            Screen::Setup | Screen::Scan => return,
            Screen::Words => {
                let term = place
                    .term
                    .and_then(|id| edit.term(id))
                    .or_else(|| edit.terms.iter().find(|term| !term.settled()))
                    .or_else(|| edit.terms.first());
                let id = term.map(|term| term.id);
                if place.term != id {
                    livestream.skip_remember = false;
                }
                place.term = id;
                term.map(|term| screen::term_time(edit, term))
            }
            Screen::Sections => livestream
                .section(&views)
                .filter(|view| !view.contains(playhead))
                .map(|view| view.start),
            Screen::Review => livestream
                .cut()
                .map(|cut| screen::lead_in(edit, cut))
                .or_else(|| livestream.section(&views).map(|view| view.start)),
            Screen::Draft => {
                let joins = edit.joins();
                place.join = place.join.min(joins.len().saturating_sub(1));
                joins
                    .get(place.join)
                    .map(|join| (join.start - JOIN_CONTEXT).max(0.0))
            }
        };
        if let Some(time) = time {
            self.seek_livestream(time, cx);
        }
    }

    // ---- Playback

    fn stop_livestream_playback(&mut self, cx: &Context<Self>) {
        if self.preview_ui.playback.is_playing() {
            self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
        }
        self.project.livestream.playing = None;
    }

    fn command_livestream(&mut self, project: f64, play: bool, cx: &Context<Self>) {
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: project,
            duration: self.project_duration(),
            paused: !play,
        });
        let command = if play {
            PlaybackMediaCommand::seek_and_play(project)
        } else {
            PlaybackMediaCommand::pause_and_seek(project)
        };
        self.apply_preview_media_command(command, true, Some(cx));
        self.reveal_project_playhead();
    }

    /// Stops and moves the playhead to a recording time.
    fn seek_livestream(&mut self, time: f64, cx: &Context<Self>) {
        self.project.livestream.playing = None;
        if let Some(project) = self.livestream_project_time(time) {
            self.command_livestream(project, false, cx);
        }
    }

    /// Plays a stretch of the recording without `skips`. Pressing the same button again stops.
    fn play_livestream(
        &mut self,
        play: Play,
        (start, end): (f64, f64),
        skips: &[(f64, f64)],
        cx: &Context<Self>,
    ) {
        let was = self.project.livestream.is_playing(play);
        self.stop_livestream_playback(cx);
        if was && play != Play::Joins {
            return;
        }
        self.start_livestream_playback(play, (start, end), skips, cx);
    }

    fn start_livestream_playback(
        &mut self,
        play: Play,
        (start, end): (f64, f64),
        skips: &[(f64, f64)],
        cx: &Context<Self>,
    ) {
        let Some(job) = &self.project.livestream.job else {
            return;
        };
        let track = self.livestream_track();
        let timeline = Timeline {
            scanned: &job.layout,
            track: &track,
        };
        if timeline.needs_rescan() {
            self.project.livestream.say(
                "The timeline contains new or overlapping footage. Start a new scan.",
                None,
            );
            return;
        }
        let mut remaining: std::collections::VecDeque<_> =
            timeline.playback(start, end, skips).into();
        let Some((from, stop)) = remaining.pop_front() else {
            return;
        };
        self.command_livestream(from, true, cx);
        self.project.livestream.playing = Some(Playing {
            play,
            stop,
            remaining,
        });
    }

    pub(super) fn check_livestream_preview(&mut self, cx: &Context<Self>) {
        let Some(playing) = self.project.livestream.playing.as_ref() else {
            return;
        };
        let time = self.preview_ui.playback.current_time();
        if time >= playing.stop - 0.01 {
            let mut playing = playing.clone();
            if let Some((from, to)) = playing.remaining.pop_front() {
                playing.stop = to;
                self.command_livestream(from, true, cx);
                self.project.livestream.playing = Some(playing);
            } else {
                self.stop_livestream_playback(cx);
                if playing.play == Play::Joins {
                    self.play_livestream_join(self.project.livestream.place.join + 1, cx);
                }
            }
        } else if !self.preview_ui.playback.is_playing() {
            self.project.livestream.playing = None;
        }
    }

    // ---- Models

    /// Looks for the models without downloading anything. `again` answers the user's own check.
    fn check_livestream_models(&mut self, again: bool, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        if matches!(
            livestream.models,
            Models::Checking(_) | Models::Downloading(..)
        ) {
            return;
        }
        let before = livestream.models.report().cloned();
        livestream.models = Models::Checking(before);
        cx.spawn(async move |this, cx| {
            let report = cx.background_spawn(async { machine::check() }).await;
            this.update(cx, |root, cx| {
                let livestream = &mut root.project.livestream;
                if matches!(livestream.models, Models::Checking(_)) {
                    if again && let Some(lacks) = report.lacks {
                        livestream.say(lacks.still(), None);
                    }
                    livestream.models = Models::Known(report);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Downloads the missing model. Only the Download button calls this.
    fn download_livestream_model(&mut self, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        let Models::Known(report) = &livestream.models else {
            return;
        };
        let Some(lacks) = report.lacks else {
            return;
        };
        let report = report.clone();
        let token = Arc::new(machine::Download::new(0.0));
        let active = Arc::downgrade(&token);
        livestream.said = None;
        livestream.models = Models::Downloading(token, report.clone());
        let machine = report.machine.clone();
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let task = cx.background_spawn(async move {
                machine::download(&machine, lacks, &worker)?;
                Ok::<_, String>(machine::check())
            });
            let tick = active.clone();
            cx.spawn({
                let this = this.clone();
                async move |cx| {
                    while tick.strong_count() > 0 {
                        cx.background_executor()
                            .timer(Duration::from_millis(500))
                            .await;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                }
            })
            .detach();
            let result = task.await;
            this.update(cx, |root, cx| {
                let livestream = &mut root.project.livestream;
                let current = matches!(&livestream.models, Models::Downloading(token, _)
                    if active.ptr_eq(&Arc::downgrade(token)));
                if current {
                    livestream.models = Models::Known(match result {
                        Ok(report) => report,
                        Err(message) => {
                            livestream.said = Some(Said {
                                scheduled: std::cell::Cell::new(false),
                                text: message,
                                undo: None,
                                since: Instant::now(),
                            });
                            report
                        }
                    });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn cancel_livestream_download(&mut self) {
        let livestream = &mut self.project.livestream;
        if let Models::Downloading(_, report) = &livestream.models {
            livestream.models = Models::Known(report.clone());
        }
    }

    // ---- Setup

    fn livestream_recordings(&self) -> Vec<MainClip> {
        let skipped = &self.project.livestream.skipped_clips;
        let mut track = self.livestream_track();
        track.retain(|clip| clip.stream.is_some() && !skipped.contains(&clip.id));
        track
    }

    /// Why a scan can't start, in the words beside its button.
    fn livestream_blocked(&self) -> Option<&'static str> {
        let livestream = &self.project.livestream;
        if self.livestream_recordings().is_empty() {
            return Some("Choose at least one recording");
        }
        if self.cleanup_loading() {
            return Some("The recordings are still loading");
        }
        match &livestream.models {
            Models::Known(report) => report.lacks.map(machine::Lacks::blocks),
            Models::Downloading(..) => Some("Wait for the download"),
            Models::Unknown | Models::Checking(_) => Some("Checking this computer"),
        }
    }

    fn save_livestream_terms(&mut self) {
        if let Err(error) = self.persist_app_settings() {
            self.project.error = Some(format!("Could not save technical terms. {error}"));
        }
    }

    fn toggle_livestream_term(&mut self, term: &str) {
        let skipped = &mut self.project.livestream.skipped_terms;
        if !skipped.remove(term) {
            skipped.insert(term.to_owned());
        }
    }

    fn remove_livestream_term(&mut self, term: &str, saved: bool) {
        self.project.livestream.skipped_terms.remove(term);
        if saved {
            self.technical_terms.retain(|known| known != term);
            self.save_livestream_terms();
        } else {
            self.project.livestream.terms.retain(|known| known != term);
        }
    }

    /// The terms the next scan listens for.
    fn livestream_vocabulary(&self) -> Vec<String> {
        let livestream = &self.project.livestream;
        livestream
            .terms
            .iter()
            .chain(&self.technical_terms)
            .filter(|term| !livestream.skipped_terms.contains(*term))
            .cloned()
            .collect()
    }

    // ---- Scan

    fn new_livestream_scan(&mut self, cx: &Context<Self>) {
        self.commit_livestream_draft(LivestreamField::Term, cx);
        if self.livestream_blocked().is_some() {
            return;
        }
        self.flush_clip_settings();
        let mut clips = self.livestream_recordings();
        for clip in &mut clips {
            clip.skip_gap = false;
        }
        let mut job = Job::new(Layout::new(clips), self.livestream_vocabulary());
        if let Some(previous) = &self.project.livestream.job {
            job.preserve_kept(previous);
        }
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        livestream.setup = false;
        livestream.place = Place::default();
        livestream.job = Some(job);
        livestream.needs_rescan = false;
        livestream.scanning = None;
        livestream.synced = None;
        livestream.removed = Vec::new();
        livestream.speed = None;
        livestream.applied_speed = None;
        livestream.generation = livestream.generation.wrapping_add(1);
        livestream.resume_at = None;
        livestream.fade = false;
        livestream.filter = Filter::All;
        livestream.list = Filter::All;
        self.start_livestream_scan(cx);
    }

    /// Runs what the scan still lacks. Models are checked first, so nothing is ever downloaded
    /// behind the user's back.
    fn start_livestream_scan(&mut self, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        let Some(job) = livestream.job.clone().filter(|job| !job.finished()) else {
            return;
        };
        if livestream.scanning.is_some() {
            return;
        }
        let token = Arc::new(scan::Progress::new(scan::Status::new(&job)));
        let active = Arc::downgrade(&token);
        livestream.scanning = Some(token);
        livestream.ended = Ended::Closed;
        let tick = active.clone();
        cx.spawn(async move |this, cx| {
            while tick.strong_count() > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let update = this.update(cx, |root, cx| {
                    root.project.livestream.absorb();
                    cx.notify();
                });
                if update.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let result = cx
                .background_spawn(async move {
                    let report = machine::check();
                    if let Some(lacks) = report.lacks {
                        return Err(scan::Stop::Failed(format!(
                            "{}. {}",
                            lacks.title(),
                            "Add it, then resume the scan."
                        )));
                    }
                    scan::run(job, &report.machine, &worker)
                })
                .await;
            this.update(cx, |root, cx| {
                let livestream = &mut root.project.livestream;
                let current = livestream
                    .scanning
                    .as_ref()
                    .is_some_and(|token| active.ptr_eq(&Arc::downgrade(token)));
                if !current {
                    return;
                }
                livestream.absorb();
                livestream.scanning = None;
                match result {
                    Ok(()) => {
                        if std::mem::take(&mut livestream.rechecking) {
                            livestream.say("Checked again. Review any reopened suggestions", None);
                        }
                    }
                    Err(scan::Stop::Interrupted) => livestream.ended = Ended::Paused,
                    Err(scan::Stop::Failed(message)) => {
                        if livestream.place.screen != Screen::Scan {
                            livestream.say(message.clone(), None);
                        }
                        livestream.ended = Ended::Failed(message);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pause_livestream_scan(&mut self) {
        let livestream = &mut self.project.livestream;
        livestream.absorb();
        livestream.scanning = None;
        livestream.ended = Ended::Paused;
    }

    /// Looks for cuts again where the timeline was edited since the scan.
    fn recheck_livestream(&mut self, cx: &Context<Self>) {
        self.sync_livestream();
        self.stop_livestream_playback(cx);
        let changed = self.project.livestream.changed();
        let track = self.livestream_track();
        let livestream = &mut self.project.livestream;
        let removed = model::union(livestream.removed.clone());
        if livestream.needs_rescan || livestream.scanning.is_some() || changed.is_empty() {
            return;
        }
        let Some(job) = &mut livestream.job else {
            return;
        };
        let layout = Timeline {
            scanned: &job.layout,
            track: &track,
        }
        .current();
        job.edit = job.edit.without(&removed, &changed);
        job.edit.duration = layout.duration;
        job.layout = Arc::new(layout);
        job.notes = job.notes.without(&removed);
        // Lines were split again, but their wording and topics are settled.
        job.notes.refined = job.edit.lines.len();
        job.notes.outlined = job.edit.lines.len();
        livestream.removed = Vec::new();
        livestream.synced = None;
        livestream.rechecking = true;
        self.start_livestream_scan(cx);
        self.show_livestream(cx);
    }

    // ---- Words

    fn select_livestream_term(&mut self, id: Id, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        livestream.place.term = Some(id);
        livestream.spelling = None;
        livestream.skip_remember = false;
        self.show_livestream(cx);
    }

    fn settle_livestream_term(&mut self, answer: &Answer, cx: &Context<Self>) {
        self.answer_livestream_terms(answer, false, cx);
    }

    fn answer_livestream_terms(&mut self, answer: &Answer, all: bool, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        livestream.absorb();
        let Some((job, id)) = livestream.job.as_mut().zip(livestream.place.term) else {
            return;
        };
        let edit = &mut job.edit;
        let Some(term) = edit.term(id) else { return };
        let had = term.answer.is_some();
        let ids = if all {
            edit.matching_terms(id)
        } else {
            vec![id]
        };
        let mut changed = Vec::new();
        for term in edit.terms.iter_mut().filter(|term| ids.contains(&term.id)) {
            let before = term.spelling().map(str::to_owned);
            let settled = term.settled();
            term.answer = Some(answer.clone());
            if !job.notes.rechecked
                || before.as_deref() != term.spelling()
                || settled && !term.settled()
            {
                changed.push(term.id);
            }
        }
        let spelling = edit
            .term(id)
            .and_then(model::Term::spelling)
            .map(str::to_owned);
        edit.rebuild_lines();
        let next = edit
            .terms
            .iter()
            .find(|term| term.answer.is_none())
            .map(|term| term.id);
        livestream.spelling = None;
        let mut restart = false;
        if !changed.is_empty() {
            // The old worker owns a transcript snapshot. Detach it before publishing this one.
            livestream.scanning = None;
            let affected = job.reconsider(&changed, &livestream.removed);
            restart = !job.finished() && livestream.ended != Ended::Paused;
            if affected {
                livestream.finished = false;
                livestream.say(
                    "The wording changed. Affected cuts need a new check before removal.",
                    None,
                );
            }
        }
        if !livestream.skip_remember
            && let Some(spelling) = spelling
            && !self.technical_terms.contains(&spelling)
        {
            self.technical_terms.push(spelling);
            self.save_livestream_terms();
        }
        if restart {
            self.start_livestream_scan(cx);
        }
        if let Some(next) = next
            && !had
        {
            self.select_livestream_term(next, cx);
        }
    }

    // ---- Sections

    fn select_livestream_section(&mut self, id: Id, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        livestream.place.section = id;
        livestream.naming = None;
        let start = livestream.edit().and_then(|edit| {
            let mut sections = edit.sections.iter();
            sections
                .find(|section| section.id == id)
                .map(|section| section.start)
        });
        if let Some(start) = start {
            self.seek_livestream(start, cx);
        }
    }

    /// Opens a section at its first suggestion that still needs the user.
    fn review_livestream_section(&mut self, id: Id, cx: &Context<Self>) {
        self.commit_livestream_drafts(cx);
        let livestream = &mut self.project.livestream;
        let Some(edit) = livestream.edit_mut() else {
            return;
        };
        let views = edit.views();
        let Some(view) = views.iter().find(|view| view.id == id) else {
            return;
        };
        let decided = |decision| {
            let mut cuts = view.cuts.iter().map(|&index| &edit.cuts[index]);
            cuts.find(|cut| cut.decision == decision).map(|cut| cut.id)
        };
        let cut = decided(None)
            .or_else(|| decided(Some(Decision::Later)))
            .or_else(|| view.cuts.first().map(|&index| edit.cuts[index].id));
        edit.sections[view.index].seen = true;
        livestream.filter = Filter::All;
        livestream.place.section = id;
        livestream.place.cut = cut;
        livestream.place.screen = Screen::Review;
        livestream.finished = false;
        livestream.comparing = false;
        livestream.welcome = false;
        livestream.said = None;
        self.stop_livestream_playback(cx);
        self.show_livestream(cx);
    }

    /// Opens one suggestion, wherever it is.
    fn open_livestream_cut(&mut self, id: Id, comparing: bool, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        self.commit_livestream_drafts(cx);
        let livestream = &mut self.project.livestream;
        let Some(edit) = livestream.edit_mut() else {
            return;
        };
        let Some(index) = edit.cuts.iter().position(|cut| cut.id == id) else {
            return;
        };
        let start = edit.cuts[index].range().0;
        if let Some(view) = edit.views().iter().find(|view| view.cuts.contains(&index)) {
            edit.sections[view.index].seen = true;
            livestream.place.section = view.id;
        }
        livestream.place.cut = Some(id);
        livestream.place.screen = Screen::Review;
        livestream.finished = false;
        livestream.comparing = comparing;
        livestream.said = None;
        if comparing {
            self.seek_livestream(start, cx);
        } else {
            self.show_livestream(cx);
        }
    }

    /// Moves to the next or previous suggestion of the section.
    fn step_livestream_cut(&mut self, forward: bool, cx: &Context<Self>) {
        let livestream = &self.project.livestream;
        let Some(edit) = livestream.edit() else {
            return;
        };
        let views = edit.views();
        let Some(view) = livestream.section(&views) else {
            return;
        };
        let ids: Vec<_> = view.cuts.iter().map(|&index| edit.cuts[index].id).collect();
        let next = ids
            .iter()
            .position(|id| Some(*id) == livestream.place.cut)
            .and_then(|index| {
                if forward {
                    Some(index + 1)
                } else {
                    index.checked_sub(1)
                }
            })
            .and_then(|index| ids.get(index));
        if let Some(&id) = next {
            self.open_livestream_cut(id, false, cx);
        }
    }

    /// Decides about the current suggestion and goes to the next one. The same decision again
    /// opens it.
    fn decide_livestream_cut(&mut self, decision: Decision, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        if livestream
            .place
            .cut
            .is_some_and(|id| livestream.locked_passage(id))
        {
            return;
        }
        let Some((job, id)) = livestream.job.as_mut().zip(livestream.place.cut) else {
            return;
        };
        let edit = &mut job.edit;
        let Some(cut) = edit.cut(id) else {
            return;
        };
        if decision == Decision::Remove && (cut.checking || edit.waits_for(cut).is_some()) {
            return;
        }
        let before = cut.decision;
        let title = cut.title.clone();
        let reopened = before == Some(decision);
        if let Some(cut) = edit.cut_mut(id) {
            cut.decision = (!reopened).then_some(decision);
        }
        let views = edit.views();
        let view = views
            .iter()
            .find(|view| view.cuts.iter().any(|&index| edit.cuts[index].id == id));
        let text = if reopened {
            format!("{title} is open again")
        } else {
            match decision {
                Decision::Remove => format!(
                    "Marked for removal. Section is now {}",
                    length(view.map_or(0.0, |view| view.draft))
                ),
                Decision::Keep => "Kept, also if you scan again".into(),
                Decision::Later => "Saved for later. It stays in for now".into(),
            }
        };
        let next = view.and_then(|view| {
            let at = view
                .cuts
                .iter()
                .position(|&index| edit.cuts[index].id == id)?;
            view.cuts[at + 1..]
                .iter()
                .chain(&view.cuts[..at])
                .map(|&index| &edit.cuts[index])
                .find(|cut| cut.decision.is_none())
                .map(|cut| cut.id)
        });
        livestream.comparing = false;
        livestream.welcome = false;
        if !reopened {
            match next {
                Some(next) => livestream.place.cut = Some(next),
                None => livestream.finished = true,
            }
        }
        let join = livestream.place.join;
        let undo = Undo::Cut {
            id,
            decision: before,
            join,
        };
        livestream.say(text, Some(undo));
        if !reopened && next.is_some() {
            self.show_livestream(cx);
        }
    }

    fn undo_livestream(&mut self, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        let Some(undo) = livestream.said.take().and_then(|said| said.undo) else {
            return;
        };
        let Some(job) = &mut livestream.job else {
            return;
        };
        match undo {
            Undo::Cut { id, decision, join } => {
                if let Some(cut) = job.edit.cut_mut(id) {
                    cut.decision = decision;
                }
                livestream.place.join = join;
                if livestream.place.screen == Screen::Review {
                    livestream.place.cut = Some(id);
                    livestream.finished = false;
                }
            }
            Undo::Sections { sections, selected } => {
                job.edit.sections = sections;
                livestream.place.section = selected;
            }
        }
        self.show_livestream(cx);
    }

    /// Marks a section without suggestions as reviewed.
    fn finish_livestream_section(&mut self) {
        let livestream = &mut self.project.livestream;
        let id = livestream.place.section;
        if let Some(section) = livestream
            .edit_mut()
            .and_then(|edit| edit.sections.iter_mut().find(|section| section.id == id))
        {
            section.reviewed = true;
            livestream.finished = true;
        }
    }

    fn split_livestream_section(&mut self) {
        let time = self.livestream_time().round();
        let livestream = &mut self.project.livestream;
        let selected = livestream.place.section;
        let Some(edit) = livestream.edit_mut() else {
            return;
        };
        let views = edit.views();
        let Some(view) = views
            .iter()
            .find(|view| view.id == selected && screen::splits(view, time))
        else {
            return;
        };
        let sections = edit.sections.clone();
        let id = edit.next_id();
        let section = Section {
            id,
            start: time,
            title: format!("{}, part 2", view.title),
            ..sections[view.index].clone()
        };
        edit.sections.insert(view.index + 1, section);
        livestream.place.section = id;
        livestream.say(
            format!("Section split at {}", clock(time)),
            Some(Undo::Sections { sections, selected }),
        );
    }

    fn merge_livestream_section(&mut self) {
        let livestream = &mut self.project.livestream;
        let selected = livestream.place.section;
        let Some(edit) = livestream.edit_mut() else {
            return;
        };
        let index = edit.sections.iter().position(|it| it.id == selected);
        let Some(index) = index.filter(|index| index + 1 < edit.sections.len()) else {
            return;
        };
        let sections = edit.sections.clone();
        let gone = edit.sections.remove(index + 1);
        // Reviewed means all of it was.
        edit.sections[index].reviewed &= gone.reviewed;
        edit.sections[index].seen |= gone.seen;
        livestream.say(
            format!("Merged with {}", gone.title),
            Some(Undo::Sections { sections, selected }),
        );
    }

    // ---- Edges

    fn move_livestream_edge(&mut self, start: bool, time: f64, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        let Some(cut) = livestream.cut() else {
            return;
        };
        let (id, (from, to)) = (cut.id, cut.range());
        if livestream.locked_passage(id) {
            return;
        }
        let time = time.round();
        if let Some(edit) = livestream.edit_mut() {
            if start {
                edit.set_edges(id, time.min(to - 1.0), to);
            } else {
                edit.set_edges(id, from, time.max(from + 1.0));
            }
        }
        if let Some((from, to)) = self.project.livestream.cut().map(Cut::range) {
            self.seek_livestream(if start { from } else { to }, cx);
        }
    }

    fn reset_livestream_edges(&mut self, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        let livestream = &mut self.project.livestream;
        if livestream
            .place
            .cut
            .is_some_and(|id| livestream.locked_passage(id))
        {
            return;
        }
        if let Some((edit, id)) = livestream
            .job
            .as_mut()
            .map(|job| &mut job.edit)
            .zip(livestream.place.cut)
            && let Some(cut) = edit.cut(id)
        {
            edit.set_edges(id, cut.start, cut.end);
        }
    }

    // ---- Draft

    fn select_livestream_join(&mut self, index: usize, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        self.project.livestream.place.join = index;
        self.show_livestream(cx);
    }

    /// Plays the seconds around a join, then the next one.
    fn play_livestream_join(&mut self, index: usize, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        let Some(edit) = livestream.edit() else {
            return;
        };
        let joins = edit.joins();
        let Some(join) = joins.get(index) else {
            return;
        };
        let range = (
            (join.start - JOIN_CONTEXT).max(0.0),
            (join.end + JOIN_CONTEXT).min(edit.duration),
        );
        let skips = edit.removed();
        livestream.place.join = index;
        self.start_livestream_playback(Play::Joins, range, &skips, cx);
    }

    /// Keeps the passage of a join that relies on something else that is cut.
    fn keep_livestream_passage(&mut self, id: Id, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        if livestream.locked_passage(id) {
            return;
        }
        let join = livestream.place.join;
        let Some(cut) = livestream.edit_mut().and_then(|edit| edit.cut_mut(id)) else {
            return;
        };
        let decision = cut.decision.replace(Decision::Keep);
        livestream.say(
            "Kept. The draft has it once again",
            Some(Undo::Cut { id, decision, join }),
        );
        self.stop_livestream_playback(cx);
        self.show_livestream(cx);
    }

    /// Marked cuts that still have footage on the timeline.
    fn livestream_cuts_left(&self) -> Vec<Id> {
        let livestream = &self.project.livestream;
        let Some(edit) = livestream.edit() else {
            return Vec::new();
        };
        edit.cuts
            .iter()
            .filter(|cut| edit.approved(cut))
            .filter(|cut| {
                let (start, end) = cut.range();
                end - start - model::covered(&livestream.removed, start, end) > 0.1
            })
            .map(|cut| cut.id)
            .collect()
    }

    /// Writes the draft to the timeline as one undoable edit and returns to the editor.
    fn apply_livestream(&mut self, cx: &Context<Self>) {
        self.stop_livestream_playback(cx);
        self.sync_livestream();
        self.project.livestream.confirming = false;
        let cuts = self.livestream_cuts_left().len();
        let track = self.livestream_track();
        let Some(job) = &self.project.livestream.job else {
            return;
        };
        let livestream = &self.project.livestream;
        let timeline = Timeline {
            scanned: &job.layout,
            track: &track,
        };
        let items: Vec<Suggestion> = job
            .edit
            .removed()
            .into_iter()
            .flat_map(|(start, end)| timeline.cuts(start, end))
            .collect();
        let reviewed: HashSet<String> = timeline.clips();
        // A draft applied before can already play faster. Only the difference is added.
        let speed = livestream.multiplier();
        let starts = if livestream.fade {
            job.edit
                .views()
                .iter()
                .skip(1)
                .filter_map(|view| timeline.place(view.start))
                .collect()
        } else {
            Vec::new()
        };
        let before = job.layout.duration;
        if timeline.needs_rescan()
            || items.is_empty()
            || !livestream.changed().is_empty()
            || cuts == 0
        {
            return;
        }
        let after = timeline
            .playback(0.0, before, &job.edit.removed())
            .iter()
            .map(|(a, b)| b - a)
            .sum::<f64>()
            / speed;
        let applied = self
            .timeline_editor()
            .apply_draft(&items, speed, &reviewed, &starts);
        if applied != items.len() {
            self.project.error=Some("The draft could not be applied. Check the clips, speed and V1 lock. Nothing changed.".into());
            return;
        }
        self.project.livestream.applied_speed = Some(self.project.livestream.speed());
        self.report_applied_draft(
            format!(
                "{} applied. {} is now {}",
                many(cuts, "cut", "cuts"),
                clock(before),
                clock(after)
            ),
            cx,
        );
        self.close_livestream(cx);
        self.sync_livestream();
        // What was in view is mostly gone, so the shorter video shows from its start.
        self.preview_ui.project_timeline_view = None;
        self.preview_ui.timeline_zoom_set = false;
        self.seek_project_percent(0.0, PlayheadChange::PositionOnly, Some(cx));
    }

    fn report_applied_draft(&mut self, text: String, cx: &Context<Self>) {
        let revision = self.project.history.revision;
        self.project.livestream.applied = Some(Applied { text, revision });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST).await;
            this.update(cx, |root, cx| {
                let applied = &mut root.project.livestream.applied;
                if applied.as_ref().is_some_and(|it| it.revision == revision) {
                    *applied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What applying the draft did, over the editor, with a way back.
    pub(super) fn applied_draft_toast(
        &self,
        scheme: &crate::material::ColorScheme,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let applied = self.project.livestream.applied.as_ref()?;
        if applied.revision != self.project.history.revision || self.project.livestream.open {
            return None;
        }
        Some(
            m3::Toast::new("livestream-applied", applied.text.clone())
                .action(
                    "Undo",
                    cx.listener(|root, _: &ClickEvent, _, cx| {
                        root.project.livestream.applied = None;
                        root.undo_timeline_edit();
                        cx.notify();
                    }),
                )
                .build(scheme),
        )
    }

    // ---- Text fields

    pub(super) fn livestream_draft(&self, kind: LivestreamField) -> &str {
        let livestream = &self.project.livestream;
        match kind {
            LivestreamField::Spelling => livestream.spelling.as_deref(),
            LivestreamField::Section => livestream.naming.as_deref(),
            LivestreamField::Term => Some(livestream.term_draft.as_str()),
        }
        .unwrap_or_default()
    }

    pub(super) fn edit_livestream_draft(&mut self, kind: LivestreamField, value: &str) -> String {
        const LONGEST: usize = 80;
        let value: String = value
            .chars()
            .filter(|c| !c.is_control())
            .take(LONGEST)
            .collect();
        let livestream = &mut self.project.livestream;
        match kind {
            LivestreamField::Spelling => livestream.spelling = Some(value.clone()),
            LivestreamField::Section => livestream.naming = Some(value.clone()),
            LivestreamField::Term => livestream.term_draft.clone_from(&value),
        }
        value
    }

    fn start_livestream_text(
        &mut self,
        kind: LivestreamField,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = value.len();
        self.edit_livestream_draft(kind, value);
        let kind = ScissorsTextInputKind::Livestream(kind);
        let runtime = self.text_input_runtime_mut(kind);
        runtime.selected_range = 0..end;
        runtime.selection_reversed = false;
        runtime.marked_range = None;
        self.ensure_text_input_focus(kind, cx).focus(window, cx);
        self.text_input_ui.active = Some(kind);
        self.start_text_input_cursor(cx);
    }

    fn reset_livestream_text(&mut self, field: LivestreamField) {
        let kind = ScissorsTextInputKind::Livestream(field);
        let runtime = self.text_input_runtime_mut(kind);
        runtime.selected_range = 0..0;
        runtime.selection_reversed = false;
        runtime.marked_range = None;
        if field != LivestreamField::Term && self.text_input_ui.active == Some(kind) {
            self.stop_text_input_cursor();
        }
    }

    /// Takes what a field holds, as Enter and its button do.
    pub(super) fn commit_livestream_draft(&mut self, kind: LivestreamField, cx: &Context<Self>) {
        let livestream = &mut self.project.livestream;
        match kind {
            LivestreamField::Spelling => {
                let text = livestream.spelling.take().unwrap_or_default();
                let text = text.trim();
                if !text.is_empty() {
                    self.settle_livestream_term(&Answer::Edit(text.to_owned()), cx);
                }
            }
            LivestreamField::Section => {
                let name = livestream.naming.take().unwrap_or_default();
                let id = livestream.place.section;
                if !name.trim().is_empty()
                    && let Some(section) = livestream
                        .edit_mut()
                        .and_then(|edit| edit.sections.iter_mut().find(|it| it.id == id))
                {
                    name.trim().clone_into(&mut section.title);
                }
            }
            LivestreamField::Term => {
                let draft = std::mem::take(&mut livestream.term_draft);
                let term = draft.trim();
                let known = livestream
                    .terms
                    .iter()
                    .chain(&self.technical_terms)
                    .any(|known| known == term);
                if !term.is_empty() && !known {
                    livestream.terms.push(term.to_owned());
                }
                livestream.skipped_terms.remove(term);
            }
        }
        self.reset_livestream_text(kind);
    }

    pub(super) fn cancel_livestream_draft(&mut self, kind: LivestreamField) {
        let livestream = &mut self.project.livestream;
        match kind {
            LivestreamField::Spelling => livestream.spelling = None,
            LivestreamField::Section => livestream.naming = None,
            LivestreamField::Term => livestream.term_draft.clear(),
        }
        self.reset_livestream_text(kind);
    }

    /// Leaving a screen keeps a typed name or term, but never settles a word by accident.
    fn commit_livestream_drafts(&mut self, cx: &Context<Self>) {
        if self.project.livestream.naming.is_some() {
            self.commit_livestream_draft(LivestreamField::Section, cx);
        }
        if !self.project.livestream.term_draft.is_empty() {
            self.commit_livestream_draft(LivestreamField::Term, cx);
        }
        if self.project.livestream.spelling.is_some() {
            self.cancel_livestream_draft(LivestreamField::Spelling);
        }
    }

    // ---- Keys

    /// Review shortcuts: K keeps, R marks for removal, L saves for later, P previews the cut,
    /// O plays the original and the up and down arrows step.
    pub(super) fn handle_livestream_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let livestream = &self.project.livestream;
        if livestream.confirming {
            if key == "escape" {
                self.project.livestream.confirming = false;
                return true;
            }
            return false;
        }
        if modifiers.secondary() && !modifiers.alt && !modifiers.shift && key == "z" {
            let can = livestream.said.as_ref().is_some_and(|it| it.undo.is_some());
            if can {
                self.undo_livestream(cx);
            }
            return can;
        }
        if modifiers.modified() {
            return false;
        }
        if key == "space" && !event.is_held && livestream.screen() != Screen::Setup {
            if self.preview_ui.playback.is_playing() {
                self.stop_livestream_playback(cx);
            } else {
                self.play_livestream_here(cx);
            }
            self.space_toggled_playback = true;
            return true;
        }
        let livestream = &self.project.livestream;
        if livestream.screen() != Screen::Review
            || livestream.finished
            || livestream.cut().is_none()
        {
            return false;
        }
        match key {
            "up" => self.step_livestream_cut(false, cx),
            "down" => self.step_livestream_cut(true, cx),
            _ if event.is_held => return false,
            "k" => self.decide_livestream_cut(Decision::Keep, cx),
            "r" => self.decide_livestream_cut(Decision::Remove, cx),
            "l" => self.decide_livestream_cut(Decision::Later, cx),
            "p" => self.play_livestream_cut(true, cx),
            "o" => self.play_livestream_cut(false, cx),
            _ => return false,
        }
        true
    }

    /// Starts playback for the active screen when Space is pressed.
    fn play_livestream_here(&mut self, cx: &Context<Self>) {
        let livestream = &self.project.livestream;
        match livestream.screen() {
            Screen::Setup | Screen::Scan => {}
            Screen::Words => self.play_livestream_word(cx),
            Screen::Review if !livestream.finished && livestream.cut().is_some() => {
                self.play_livestream_from_playhead(cx);
            }
            Screen::Sections | Screen::Review => self.play_livestream_section(cx),
            Screen::Draft => self.play_livestream_draft(cx),
        }
    }

    fn play_livestream_from_playhead(&mut self, cx: &Context<Self>) {
        let from = self.livestream_time();
        let livestream = &mut self.project.livestream;
        let Some(end) = livestream.edit().map(|edit| edit.duration) else {
            return;
        };
        livestream.comparing = false;
        self.play_livestream(Play::FromPlayhead, (from, end), &[], cx);
    }

    fn play_livestream_word(&mut self, cx: &Context<Self>) {
        let livestream = &self.project.livestream;
        let range = livestream.edit().and_then(|edit| {
            let term = edit.term(livestream.place.term?)?;
            Some(screen::term_line(edit, term))
        });
        if let Some(range) = range {
            self.play_livestream(Play::Word, range, &[], cx);
        }
    }

    fn play_livestream_section(&mut self, cx: &Context<Self>) {
        let time = self.livestream_time();
        let livestream = &self.project.livestream;
        let Some(edit) = livestream.edit() else {
            return;
        };
        let views = edit.views();
        if let Some(view) = livestream.section(&views) {
            if livestream.previews_edited_section(view) {
                let skips = edit.removed();
                self.play_livestream(Play::EditedSection, (view.start, view.end), &skips, cx);
                return;
            }
            let from = if view.contains(time) && time < view.end - 1.0 {
                time
            } else {
                view.start
            };
            self.play_livestream(Play::Section, (from, view.end), &[], cx);
        }
    }

    fn play_livestream_cut(&mut self, joined: bool, cx: &Context<Self>) {
        let livestream = &self.project.livestream;
        let Some((cut, edit)) = livestream.cut().zip(livestream.edit()) else {
            return;
        };
        let (start, end) = cut.range();
        let duration = edit.duration;
        let around = |context: f64| ((start - context).max(0.0), (end + context).min(duration));
        if joined {
            self.project.livestream.comparing = false;
            self.play_livestream(Play::Joined, around(JOIN_CONTEXT), &[(start, end)], cx);
        } else {
            self.play_livestream(Play::Original, around(2.0), &[], cx);
        }
    }

    fn play_livestream_draft(&mut self, cx: &Context<Self>) {
        let time = self.livestream_time();
        let Some(edit) = self.project.livestream.edit() else {
            return;
        };
        let (removed, duration) = (edit.removed(), edit.duration);
        let from = if time < duration - 1.0 { time } else { 0.0 };
        self.play_livestream(Play::Draft, (from, duration), &removed, cx);
    }

    fn play_livestream_need(&mut self, cx: &Context<Self>) {
        let need = self
            .project
            .livestream
            .cut()
            .and_then(|cut| cut.need.clone());
        if let Some(need) = need {
            self.play_livestream(Play::Need, (need.start, need.end), &[], cx);
        }
    }
}

/// Seconds played on each side of a join.
const JOIN_CONTEXT: f64 = 3.0;

#[cfg(test)]
mod tests;

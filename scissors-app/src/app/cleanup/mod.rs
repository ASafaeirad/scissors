//! Clean up speech: a full-screen setup, scan and review of pauses and filler words on V1.
//! Suggestions stay in until the user marks them. Apply writes the marked cuts to the timeline
//! as one undoable edit. On the editor's timeline, Remove cuts one suggestion right away; the
//! review then refits onto the edited V1.
mod actions;
mod fixture;
mod groups;
pub(super) mod model;
mod playback;
mod resume;
mod review;
mod run;
mod saved;
pub(super) mod scan;
mod screen;
mod view;

use super::{project::ClipPlacement, *};
use groups::{Group, Step};
use model::{MainClip, main_track};
use review::{DecisionKey, Fate, Session, Show};
use scissors_core::types::TimelineSource;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, collections::HashSet, rc::Rc};

pub(super) use saved::SavedCleanup;
pub(super) use view::{EdgeDrag, bands, suggestions_toggle, toolbar};

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each flag is a separate part of the screen that changes by itself."
)]
pub(super) struct Cleanup {
    pub(super) stage: Stage,
    /// None covers all of V1. An explicit selection follows clip instances through splits.
    pub(super) selection: Option<HashSet<String>>,
    /// Shown full screen instead of the editor. A scan or review continues while it's hidden.
    pub(super) open: bool,
    pub(super) rules: review::Rules,
    /// The one phrase being typed in the new-word field, before it becomes a word of its own.
    pub(super) word_draft: String,
    pub(super) notice: Option<&'static str>,
    /// The review's bands and bar are hidden from the editor's timeline.
    pub(super) timeline_hidden: bool,
    /// What a new scan replaces. Leaving its setup brings it back.
    previous: Option<Box<Previous>>,
    /// What the user kept in the review before this scan.
    kept: Vec<Kept>,
    /// The filler list changed after the running scan started.
    words_changed: bool,
    /// Scissors closed while the scan ran, so it stopped by itself.
    interrupted: bool,
    models: run::Models,
    /// How the scan runs is shown below the clips.
    details: bool,
    /// What the running scan found so far, with the checkpoint it was worked out from.
    found: Option<(Arc<scan::Checkpoint>, Session)>,
    said: Option<Said>,
    /// Changes that can be taken back, latest last.
    undo: Vec<Undo>,
    lanes: screen::Lanes,
    /// The cuts just applied, while their Undo is on offer.
    applied: Option<Applied>,
}

/// A review or stopped scan set aside while the next one is set up.
struct Previous {
    stage: Stage,
    selection: Option<HashSet<String>>,
    rules: review::Rules,
}

/// A suggestion the user kept, to keep again when a new scan finds it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct Kept<Id = String> {
    clip: Id,
    path: String,
    /// Source seconds. None is the empty space before the clip.
    range: Option<(f64, f64)>,
}

/// Cuts written to V1, for the report over the editor.
struct Applied {
    cuts: usize,
    saved: f64,
    /// The timeline right after the cuts. Undo would revert something else once this moves on.
    revision: u64,
    /// The review the cuts came from, which Undo brings back.
    review: Option<Box<Previous>>,
}

/// How long the report of applied cuts stays up.
const APPLIED_WINDOW: Duration = Duration::from_secs(8);
/// How long the report of a change stays up.
const TOAST: Duration = Duration::from_secs(8);

/// What just happened, in the bar.
struct Said {
    text: String,
    undo: bool,
    since: Instant,
    scheduled: Cell<bool>,
}

/// How to take back a change.
enum Undo {
    Decisions {
        before: Vec<(DecisionKey, Option<Fate>)>,
        place: Place,
    },
    /// The filler list before a word was dropped.
    Words { list: String, group: Option<Group> },
    /// V1 was unlocked.
    Lock,
}

/// Where the user was.
struct Place {
    screen: Screen,
    current: Option<DecisionKey>,
    group: Option<Group>,
    queue: Option<Group>,
    show: Show,
    finished: bool,
    join: usize,
}

#[derive(Default)]
pub(super) enum Stage {
    #[default]
    Setup,
    Scanning(Arc<scan::Progress>),
    Paused(Arc<scan::Checkpoint>),
    Reviewing(Box<Review>),
}

/// The screens of a finished scan.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Screen {
    /// What the scan found.
    Found,
    #[default]
    Groups,
    Transcript,
    Review,
    Draft,
}

/// How much the review's timeline shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Zoom {
    #[default]
    Cut,
    Clip,
    Track,
}

pub(super) struct Review {
    session: Session,
    notice: Option<String>,
    screen: Screen,
    current: Option<usize>,
    /// The group that is selected on the screen of groups.
    group: Option<Group>,
    /// The group the one by one review was opened from.
    queue: Option<Group>,
    show: Show,
    zoom: Zoom,
    /// Everything in the queue is decided, so its summary shows instead of a suggestion.
    finished: bool,
    /// The user came back to this review.
    welcome: bool,
    /// Index of the join the draft shows.
    join: usize,
    /// The last question before the cuts go to V1.
    confirming: bool,
    playing: Option<playback::Playing>,
    /// A scan of clips that changed after the first one.
    checking: Option<Arc<scan::Progress>>,
    list: gpui::ListState,
    /// The transcript list's width from the last paint, for breaking paragraphs into lines.
    width: Rc<Cell<gpui::Pixels>>,
}

impl Review {
    fn new(session: Session, notice: Option<String>, current: Option<usize>, show: Show) -> Self {
        let list = gpui::ListState::new(
            session.paragraphs.len(),
            gpui::ListAlignment::Top,
            px(600.0),
        );
        let review = Self {
            group: current.map(|index| session.entries[index].group()),
            session,
            notice,
            screen: Screen::default(),
            current,
            queue: None,
            show,
            zoom: Zoom::default(),
            finished: false,
            welcome: false,
            join: 0,
            confirming: false,
            playing: None,
            checking: None,
            list,
            width: Rc::default(),
        };
        review.scroll_to_current();
        review
    }

    /// Puts the current suggestion's paragraph at the top of the transcript.
    fn scroll_to_current(&self) {
        if let Some(item_ix) = self
            .current
            .and_then(|index| self.session.entry_paragraph[index])
        {
            self.list.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.0),
            });
        }
    }

    /// Replaces the session, or its entries, and finds the current suggestion again.
    fn refresh(&mut self, current: Option<DecisionKey>) {
        self.current =
            current.and_then(|key| self.session.entries.iter().position(|e| e.key == key));
        self.list.reset(self.session.paragraphs.len());
        self.scroll_to_current();
    }

    fn current_key(&self) -> Option<DecisionKey> {
        Some(self.session.entries.get(self.current?)?.key)
    }

    /// The type of suggestion that is being reviewed: that of the current suggestion.
    fn step(&self) -> Step {
        self.current
            .and_then(|index| self.session.entries.get(index))
            .map(review::Entry::step)
            .or_else(|| self.group.as_ref().map(Group::step))
            .unwrap_or(Step::Pauses)
    }

    /// How the list of a type with one group is filtered when it shows all of it.
    fn show_all(&self) -> Show {
        if self.show == Show::Group {
            Show::Group
        } else {
            Show::All
        }
    }

    /// Whether a suggestion is marked on V1 and in the text. The other steps only show what goes.
    fn marks(&self, index: usize, rules: &review::Rules) -> bool {
        match self.session.fate(index, rules) {
            Fate::Off => false,
            Fate::Remove => true,
            _ => self.session.entries[index].step() == self.step(),
        }
    }

    /// The suggestions the one by one review goes through.
    fn queued(&self, rules: &review::Rules) -> Vec<usize> {
        if self.show == Show::Group {
            return self.session.shown(self.show, self.queue.as_ref(), rules);
        }
        self.session.in_step(self.step(), self.show, rules)
    }
}

/// `54.4 s`, or `12:31.4` from a minute on.
fn length(seconds: f64) -> String {
    let tenths = crate::numeric::rounded_f64_to_u64(seconds.max(0.0) * 10.0);
    if tenths < 600 {
        return labels::format_length(seconds);
    }
    let (minutes, rest) = (tenths / 600, tenths % 600);
    let rest = format!("{:02}.{}", rest / 10, rest % 10);
    if minutes < 60 {
        format!("{minutes}:{rest}")
    } else {
        format!("{}:{:02}:{rest}", minutes / 60, minutes % 60)
    }
}

/// `1 cut` or `1,204 cuts`.
fn many(count: usize, one: &str, more: &str) -> String {
    format!(
        "{} {}",
        review::count(count),
        if count == 1 { one } else { more }
    )
}

/// What the editor's timeline toolbar shows while the full screen is hidden.
pub(super) enum View {
    Closed,
    Scanning(f32),
    Loading,
    Paused,
    Ready(Box<view::Suggestions>),
    Changed,
}

impl View {
    /// The completed fraction of a scan that runs behind the editor.
    pub(super) const fn scanning(&self) -> Option<f32> {
        match self {
            Self::Scanning(fraction) => Some(*fraction),
            _ => None,
        }
    }
}

/// Whether there is anything to listen to. A muted clip still has its sound.
fn has_sound(source: &TimelineSource) -> bool {
    source.kind == "video" && !source.config.selected_audio_tracks.is_empty()
}

const CHANGED: &str = "V1 changed since the scan. Scan again to update the suggestions.";

impl ScissorsRoot {
    fn timeline_cleanup_selection(&self) -> HashSet<String> {
        let primary = self.project.tracks.primary();
        let selected = self.selected_project_clip_ids();
        self.project
            .clips
            .iter()
            .filter(|clip| clip.track == primary && selected.contains(&clip.id))
            .map(|clip| clip.id.clone())
            .collect()
    }

    fn toggle_cleanup_clip(&mut self, id: &str) {
        let clips = self.project_timeline_clips();
        let primary = self.project.tracks.primary();
        let selection = self.project.cleanup.selection.get_or_insert_with(|| {
            clips
                .iter()
                .filter(|(clip, source)| clip.track == primary && has_sound(source))
                .map(|(clip, _)| clip.id.clone())
                .collect()
        });
        if !selection.remove(id) {
            selection.insert(id.to_owned());
        }
    }

    fn cleanup_track(&self, clips: &[(ClipPlacement, TimelineSource)]) -> Option<Vec<MainClip>> {
        let primary = self.project.tracks.primary();
        let mut track = main_track(clips, primary);
        if track.len()
            != self
                .project
                .clips
                .iter()
                .filter(|clip| clip.track == primary)
                .count()
        {
            return None;
        }
        // Keep absolute project times. A skipped clip must never look like empty space
        // between two selected clips, even after a cut, move or undo.
        let selected = self.project.cleanup.selection.as_ref();
        let silent: HashSet<_> = clips
            .iter()
            .filter(|(_, source)| !has_sound(source))
            .map(|(clip, _)| clip.id.as_str())
            .collect();
        let mut skipped = false;
        track.retain_mut(|clip| {
            clip.skip_gap = skipped;
            skipped = silent.contains(clip.id.as_str())
                || selected.is_some_and(|selected| !selected.contains(&clip.id));
            !skipped
        });
        (!track.is_empty()).then_some(track)
    }

    // A project opens before its clip probes finish. Missing metadata during that
    // window is not a timeline edit and must never discard the saved review.
    pub(super) fn cleanup_loading(&self) -> bool {
        let primary = self.project.tracks.primary();
        self.project.clips.iter().any(|clip| {
            clip.track == primary
                && self.source_metadata.metadata_for(&clip.id).is_none()
                && matches!(
                    self.source_metadata.entry_for(&clip.id).status,
                    MetadataStatus::Idle | MetadataStatus::Loading
                )
        })
    }

    fn cleanup_layout_changed(&self, clips: &[(ClipPlacement, TimelineSource)]) -> bool {
        let scanned: &[MainClip] = match &self.project.cleanup.stage {
            Stage::Reviewing(review) => &review.session.layout,
            Stage::Paused(scan) => &scan.track,
            _ => return false,
        };
        self.cleanup_track(clips).as_deref() != Some(scanned)
    }

    /// Refits a review onto V1 after an edit, a cut or an undo. A layout with material the
    /// scan never saw leaves the review stale until V1 changes back.
    pub(super) fn sync_cleanup_layout(&mut self) {
        if !matches!(self.project.cleanup.stage, Stage::Reviewing(_)) || self.cleanup_loading() {
            return;
        }
        let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
            return;
        };
        let Some(review) = self.review_mut() else {
            return;
        };
        if review.session.layout == track {
            return;
        }
        let current = review.current_key();
        if review.session.rebase(track) {
            review.refresh(current);
        }
    }

    fn cleanup_stale(&self) -> bool {
        self.cleanup_layout_changed(&self.project_timeline_clips())
    }

    pub(super) fn cleanup_view(&self, clips: &[(ClipPlacement, TimelineSource)]) -> View {
        let cleanup = &self.project.cleanup;
        if cleanup.open {
            return View::Closed;
        }
        match &cleanup.stage {
            Stage::Setup => View::Closed,
            Stage::Scanning(progress) => View::Scanning(progress.lock().unwrap().overall()),
            _ if self.cleanup_loading() => View::Loading,
            _ if self.cleanup_layout_changed(clips) => View::Changed,
            Stage::Paused(_) => View::Paused,
            Stage::Reviewing(review) => View::Ready(Box::new(self.timeline_suggestions(review))),
        }
    }

    /// Opens Clean up speech where it was left: its setup, scan or review.
    pub(super) fn open_cleanup(&mut self, cx: &Context<Self>) {
        self.sync_cleanup_layout();
        if matches!(
            self.project.cleanup.stage,
            Stage::Reviewing(_) | Stage::Paused(_)
        ) && self.cleanup_loading()
        {
            return;
        }
        self.stop_cleanup_preview(cx);
        if matches!(self.project.cleanup.stage, Stage::Setup) {
            self.choose_cleanup_clips();
        }
        self.project.cleanup.open = true;
        self.project.cleanup.notice = None;
        self.project.cleanup.said = None;
        if self.cleanup_stale() {
            self.set_up_cleanup();
            self.choose_cleanup_clips();
            self.project.cleanup.notice = Some(CHANGED);
        } else if self.review().is_some_and(|review| review.current.is_some()) {
            self.show_entry(cx);
        }
        self.check_cleanup_models(false, cx);
    }

    /// Preselects clips. Playback can select a single clip by itself, so only a group counts.
    fn choose_cleanup_clips(&mut self) {
        let selected = self.timeline_cleanup_selection();
        self.project.cleanup.selection = (selected.len() > 1).then_some(selected);
    }

    /// Sets the review aside and starts choosing for a new scan.
    pub(super) fn new_cleanup(&mut self, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.project.cleanup.open = true;
        self.project.cleanup.notice = None;
        self.project.cleanup.said = None;
        self.set_up_cleanup();
        self.choose_cleanup_clips();
        self.check_cleanup_models(false, cx);
    }

    /// Shows the setup. An unfinished review or scan is kept until the next scan starts.
    fn set_up_cleanup(&mut self) {
        self.pause_cleanup_scan();
        let cleanup = &mut self.project.cleanup;
        cleanup.undo.clear();
        // A recheck cannot deliver results to a review while it is set aside.
        if let Stage::Reviewing(review) = &mut cleanup.stage {
            review.checking = None;
        }
        let stage = std::mem::take(&mut cleanup.stage);
        if !matches!(stage, Stage::Setup) {
            cleanup.previous = Some(Box::new(Previous {
                stage,
                selection: cleanup.selection.clone(),
                rules: cleanup.rules.clone(),
            }));
        }
    }

    /// Back to the editor. `discard` also cancels a scan or drops a review.
    pub(super) fn close_cleanup(&mut self, discard: bool, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.close_filler_editor();
        let cleanup = &mut self.project.cleanup;
        cleanup.open = false;
        cleanup.said = None;
        if let Stage::Reviewing(review) = &mut cleanup.stage {
            review.confirming = false;
        }
        if discard {
            cleanup.stage = Stage::Setup;
            cleanup.previous = None;
            cleanup.kept.clear();
            cleanup.undo.clear();
        }
        if matches!(cleanup.stage, Stage::Setup) {
            cleanup.selection = None;
            cleanup.notice = None;
            if let Some(previous) = cleanup.previous.take() {
                cleanup.bring_back(*previous);
            }
        }
    }

    fn save_fillers(&mut self) {
        if let Err(error) = self.persist_app_settings() {
            self.project.error = Some(format!("Could not save filler words. {error}"));
        }
    }

    /// Leaves the new-word field, keeping whatever was typed in it as a word.
    fn close_filler_editor(&mut self) {
        if !self.project.cleanup.word_draft.is_empty() {
            self.commit_filler_draft();
        }
        if self.text_input_ui.active == Some(ScissorsTextInputKind::PersianFillers) {
            self.stop_text_input_cursor();
        }
    }

    /// Takes a new value for the new-word field. A separator ends a word, so the field itself
    /// only ever holds one phrase: pasting a list adds every word but the last. Returns what
    /// stays in the field.
    pub(in crate::app) fn edit_filler_draft(&mut self, value: &str) -> String {
        let mut words: Vec<&str> = value.split(model::SEPARATORS).collect();
        let draft = words.pop().unwrap_or_default().trim_start().to_owned();
        let mut added = false;
        for word in words {
            added |= self.insert_filler_word(word);
        }
        if added {
            self.save_fillers();
            self.sync_cleanup_vocabulary();
        }
        self.project.cleanup.word_draft.clone_from(&draft);
        draft
    }

    /// Adds what the new-word field holds as a word of its own, so Enter, Add and Start scan never
    /// lose a typed phrase. Returns whether the list changed.
    pub(in crate::app) fn commit_filler_draft(&mut self) -> bool {
        let draft = std::mem::take(&mut self.project.cleanup.word_draft);
        self.reset_filler_draft_cursor();
        if !self.insert_filler_word(&draft) {
            return false;
        }
        self.save_fillers();
        self.sync_cleanup_vocabulary();
        true
    }

    /// Drops what the new-word field holds without adding it.
    pub(in crate::app) fn clear_filler_draft(&mut self) -> bool {
        let typed = !self.project.cleanup.word_draft.is_empty();
        self.project.cleanup.word_draft.clear();
        self.reset_filler_draft_cursor();
        typed
    }

    const fn reset_filler_draft_cursor(&mut self) {
        let runtime = self.text_input_runtime_mut(ScissorsTextInputKind::PersianFillers);
        runtime.selected_range = 0..0;
        runtime.selection_reversed = false;
        runtime.marked_range = None;
    }

    /// Appends one phrase to the saved list. Blank words, and words the list already holds,
    /// change nothing.
    fn insert_filler_word(&mut self, word: &str) -> bool {
        let word = word.trim();
        if !model::is_phrase(word) || model::holds_phrase(&self.persian_fillers, word) {
            return false;
        }
        let mut words = model::phrases(&self.persian_fillers);
        words.push(word.to_owned());
        self.persian_fillers = words.join(model::SEPARATOR);
        true
    }

    /// Drops one phrase from the saved list.
    fn remove_filler_word(&mut self, word: &str) {
        let words = model::phrases(&self.persian_fillers);
        let kept: Vec<String> = words
            .into_iter()
            .filter(|existing| existing != word)
            .collect();
        self.persian_fillers = kept.join(model::SEPARATOR);
        self.save_fillers();
        self.sync_cleanup_vocabulary();
    }

    /// Matches a changed filler list against the existing transcript, without a new scan.
    pub(super) fn sync_cleanup_vocabulary(&mut self) {
        if matches!(self.project.cleanup.stage, Stage::Scanning(_)) {
            // The finished transcript is matched against the new list.
            self.project.cleanup.words_changed = true;
        }
        if let Stage::Reviewing(review) = &mut self.project.cleanup.stage
            && review.session.vocabulary != self.persian_fillers
        {
            let current = review.current_key();
            review.session.rematch(&self.persian_fillers);
            review.refresh(current);
        }
    }

    fn review(&self) -> Option<&Review> {
        match &self.project.cleanup.stage {
            Stage::Reviewing(review) => Some(review),
            _ => None,
        }
    }

    fn review_mut(&mut self) -> Option<&mut Review> {
        match &mut self.project.cleanup.stage {
            Stage::Reviewing(review) => Some(review),
            _ => None,
        }
    }

    /// Cuts everything marked for removal from V1.
    fn apply_cleanup(&mut self, cx: &Context<Self>) {
        self.cut_suggestions(|state| state == review::State::Remove, cx);
    }

    /// Cuts every suggestion from V1 that isn't kept, saved for later or unheard.
    /// Cuts everything of the current step that wasn't kept or saved for later. The review goes
    /// on with the next step, or ends if nothing is left.
    fn remove_all_suggestions(&mut self, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.sync_cleanup_layout();
        if self.cleanup_stale() {
            return;
        }
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return;
        };
        let (step, session) = (review.step(), &review.session);
        let chosen = review.swept(&rules);
        if chosen.is_empty() {
            return;
        }
        let left = (0..session.entries.len()).any(|index| {
            !chosen.contains(&index)
                && !matches!(session.fate(index, &rules), Fate::Keep | Fate::Off)
        });
        if !left {
            self.cut_suggestions(actions::sweeps, cx);
            return;
        }
        let cuts: Vec<_> = chosen
            .iter()
            .map(|&index| session.cut(index, &rules))
            .collect();
        let keys: Vec<_> = chosen
            .iter()
            .map(|&index| session.entries[index].key)
            .collect();
        let applied = self.timeline_editor().remove_suggestions(&cuts);
        if applied == cuts.len()
            && let Some(review) = self.review_mut()
        {
            // Undoing the cuts brings the suggestions back, still marked for removal.
            for key in keys {
                review.session.decide(key, Some(Fate::Remove));
            }
        } else {
            self.project.error = Some(format!(
                "Applied {} of {} cuts. Unlock V1 or check the clips.",
                applied,
                cuts.len()
            ));
        }
        self.sync_cleanup_layout();
        let next = self
            .review()
            .and_then(|review| review.first_open(step, &rules));
        if let Some(next) = next {
            self.select_entry(next, cx);
        }
    }

    /// Cuts suggestions from V1 as one undoable edit, then returns to the editor.
    fn cut_suggestions(&mut self, wanted: fn(review::State) -> bool, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.sync_cleanup_layout();
        if self.cleanup_stale() {
            return;
        }
        let rules = &self.project.cleanup.rules;
        let Some(session) = self.review().map(|review| &review.session) else {
            return;
        };
        let chosen: Vec<_> = (0..session.entries.len())
            .filter(|&index| session.state(index, rules).is_some_and(wanted))
            .collect();
        if chosen.is_empty() {
            return;
        }
        let ranges = chosen.iter().map(|&index| session.cut_range(index, rules));
        let ranges = crate::app::livestream::model::union(ranges.collect());
        let saved = review::length(&ranges);
        let cuts: Vec<_> = chosen
            .iter()
            .map(|&index| session.cut(index, rules))
            .collect();
        let applied = self.timeline_editor().remove_suggestions(&cuts);
        if applied == cuts.len() {
            self.set_up_cleanup();
            let review = self.project.cleanup.previous.take();
            self.report_applied_cuts(ranges.len(), saved, review, cx);
        } else {
            self.project.error = Some(format!(
                "Applied {} of {} cuts. Unlock V1 or check the clips and scan again for the rest.",
                applied,
                cuts.len()
            ));
        }
        self.close_cleanup(true, cx);
        self.reveal_project_playhead();
    }

    fn report_applied_cuts(
        &mut self,
        cuts: usize,
        saved: f64,
        review: Option<Box<Previous>>,
        cx: &Context<Self>,
    ) {
        let revision = self.project.history.revision;
        self.project.cleanup.applied = Some(Applied {
            cuts,
            saved,
            revision,
            review,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APPLIED_WINDOW).await;
            this.update(cx, |root, cx| {
                let applied = &mut root.project.cleanup.applied;
                if applied.as_ref().is_some_and(|it| it.revision == revision) {
                    *applied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// What applying the review did, over the editor, with a way back.
    pub(super) fn applied_cuts_toast(
        &self,
        scheme: &crate::material::ColorScheme,
        cx: &Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let applied = self.project.cleanup.applied.as_ref()?;
        if applied.revision != self.project.history.revision || self.project.cleanup.open {
            return None;
        }
        let message = format!(
            "{} applied, {} shorter",
            many(applied.cuts, "cut", "cuts"),
            length(applied.saved)
        );
        Some(
            m3::Toast::new("cleanup-applied", message)
                .action(
                    "Undo",
                    cx.listener(|root, _: &ClickEvent, _, cx| {
                        let applied = root.project.cleanup.applied.take();
                        root.undo_timeline_edit();
                        // The decisions come back with the footage.
                        let cleanup = &mut root.project.cleanup;
                        if let Some(review) = applied.and_then(|applied| applied.review)
                            && matches!(cleanup.stage, Stage::Setup)
                        {
                            cleanup.bring_back(*review);
                        }
                        cx.notify();
                    }),
                )
                .build(scheme),
        )
    }

    /// Review shortcuts: K keeps, R marks for removal, L saves for later, P previews the cut, O
    /// plays the original, the up and down arrows step and Ctrl+Z takes back the last change.
    pub(super) fn handle_cleanup_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &Context<Self>,
    ) -> bool {
        if self.cleanup_stale() {
            return false;
        }
        let Some(review) = self.review() else {
            return false;
        };
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if review.confirming {
            if key == "escape"
                && let Some(review) = self.review_mut()
            {
                review.confirming = false;
                return true;
            }
            return false;
        }
        if modifiers.secondary() && !modifiers.alt && !modifiers.shift && key == "z" {
            return self.undo_cleanup(cx);
        }
        if modifiers.modified() {
            return false;
        }
        if key == "space" && !event.is_held {
            self.play_cleanup_here(cx);
            self.space_toggled_playback = true;
            return true;
        }
        if review.screen != Screen::Review || review.finished || review.current.is_none() {
            return false;
        }
        match key {
            "up" => self.step_entry(false, cx),
            "down" => self.step_entry(true, cx),
            _ if event.is_held => return false,
            "k" => self.decide_entry(Fate::Keep, cx),
            "r" => self.decide_entry(Fate::Remove, cx),
            "l" => self.decide_entry(Fate::Later, cx),
            "p" => self.play_entry(true, cx),
            "o" => self.play_entry(false, cx),
            _ => return false,
        }
        true
    }
}

impl Cleanup {
    /// Puts a review that was set aside back in place.
    fn bring_back(&mut self, previous: Previous) {
        self.stage = previous.stage;
        self.selection = previous.selection;
        self.rules = previous.rules;
    }

    fn say(&mut self, text: impl Into<String>, undo: Option<Undo>) {
        self.said = Some(Said {
            text: text.into(),
            undo: undo.is_some(),
            since: Instant::now(),
            scheduled: Cell::new(false),
        });
        self.undo.extend(undo);
    }
}

#[cfg(test)]
mod tests;

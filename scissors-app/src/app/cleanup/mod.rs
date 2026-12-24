//! Clean up speech: a full-screen setup, scan and review of pauses and filler words on V1.
//! The full screen stages decisions, and Apply writes them to the timeline as one undoable
//! edit. On the editor's timeline, Remove cuts one suggestion right away; the review then
//! refits onto the edited V1.
mod fixture;
pub(super) mod model;
mod review;
mod saved;
pub(super) mod scan;
pub(super) mod screen;
mod view;

use super::{project::ClipPlacement, *};
use model::{MainClip, main_track};
use review::{Fate, Session, Show};
use scissors_core::types::TimelineSource;
use std::collections::HashSet;

pub(super) use saved::SavedCleanup;
pub(super) use view::{EdgeDrag, bands, dots, suggestions_toggle, toolbar};

#[derive(Default)]
pub(super) struct Cleanup {
    pub(super) stage: Stage,
    /// None covers all of V1. An explicit selection follows clip instances through splits.
    pub(super) selection: Option<HashSet<String>>,
    clip_scroll: gpui::UniformListScrollHandle,
    /// Shown full screen instead of the editor. A scan or review continues while it's hidden.
    pub(super) open: bool,
    pub(super) rules: review::Rules,
    /// The one phrase being typed in the new-word field, before it becomes a word of its own.
    pub(super) word_draft: String,
    pub(super) notice: Option<&'static str>,
    /// The review's bands and bar are hidden from the editor's timeline.
    pub(super) timeline_hidden: bool,
    /// The filler list changed after the running scan started.
    words_changed: bool,
    /// The cuts just applied, while their Undo is on offer.
    applied: Option<Applied>,
}

/// Cuts written to V1, for the report over the editor.
struct Applied {
    cuts: usize,
    saved: f64,
    /// The timeline right after the cuts. Undo would revert something else once this moves on.
    revision: u64,
}

/// How long the report of applied cuts stays up.
const APPLIED_WINDOW: Duration = Duration::from_secs(8);

#[derive(Default)]
pub(super) enum Stage {
    #[default]
    Setup,
    Scanning(Arc<scan::Progress>),
    Paused(Arc<scan::Checkpoint>),
    Reviewing(Box<Review>),
}

pub(super) struct Review {
    session: Session,
    notice: Option<String>,
    current: Option<usize>,
    show: Show,
    /// Jump to the next suggestion after a decision.
    auto: bool,
    preview: Option<Preview>,
    list: gpui::ListState,
    /// The overview lane's bounds from the last paint, to map clicks to times.
    lane: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The transcript list's width from the last paint, for breaking paragraphs into lines.
    width: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
}

impl Review {
    fn new(
        session: Session,
        notice: Option<String>,
        current: Option<usize>,
        show: Show,
        auto: bool,
    ) -> Self {
        let list = gpui::ListState::new(
            session.paragraphs.len(),
            gpui::ListAlignment::Top,
            px(600.0),
        );
        if let Some(item_ix) = current.and_then(|index| session.entry_paragraph[index]) {
            list.scroll_to(gpui::ListOffset {
                item_ix,
                offset_in_item: px(0.0),
            });
        }
        Self {
            session,
            notice,
            current,
            show,
            auto,
            preview: None,
            list,
            lane: std::rc::Rc::default(),
            width: std::rc::Rc::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Preview {
    stop_at: f64,
    /// Jump over this project range, to hear a suggestion as if it were cut.
    skip: Option<(f64, f64)>,
    cut: bool,
}

/// Seconds of context Listen plays on either side.
const CONTEXT: f64 = 2.0;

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
        let primary = self.project.tracks.primary();
        let selection = self.project.cleanup.selection.get_or_insert_with(|| {
            self.project
                .clips
                .iter()
                .filter(|clip| clip.track == primary)
                .map(|clip| clip.id.clone())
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
        if let Some(selected) = &self.project.cleanup.selection {
            let mut skipped = false;
            track.retain_mut(|clip| {
                clip.skip_gap = skipped;
                skipped = !selected.contains(&clip.id);
                !skipped
            });
        }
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
            Stage::Reviewing(review) => &review.session.track,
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
        if review.session.track == track {
            return;
        }
        let current = review
            .current
            .map(|index| review.session.entries[index].key);
        if review.session.rebase(track) {
            review.current =
                current.and_then(|key| review.session.entries.iter().position(|e| e.key == key));
            review.list.reset(review.session.paragraphs.len());
            if let Some(item_ix) = review
                .current
                .and_then(|index| review.session.entry_paragraph[index])
            {
                review.list.scroll_to(gpui::ListOffset {
                    item_ix,
                    offset_in_item: px(0.0),
                });
            }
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
            // Playback can select a single clip automatically. Only prefill explicit groups.
            let selected = self.timeline_cleanup_selection();
            self.project.cleanup.selection = (selected.len() > 1).then_some(selected);
        }
        self.project.cleanup.open = true;
        self.project.cleanup.notice = None;
        if self.cleanup_stale() {
            self.project.cleanup.stage = Stage::Setup;
            self.project.cleanup.notice = Some(CHANGED);
        } else if let Stage::Paused(scan) = &self.project.cleanup.stage {
            self.run_cleanup_scan(scan.clone(), cx);
        } else if self.review().is_some_and(|review| review.current.is_some()) {
            self.show_entry(None, cx);
        }
    }

    /// Back to the editor. `discard` also cancels a scan or drops a review.
    pub(super) fn close_cleanup(&mut self, discard: bool, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.close_filler_editor();
        let cleanup = &mut self.project.cleanup;
        cleanup.open = false;
        if discard || matches!(cleanup.stage, Stage::Setup) {
            cleanup.stage = Stage::Setup;
            cleanup.selection = None;
            cleanup.notice = None;
        } else if let Stage::Paused(scan) = &cleanup.stage {
            // Clips picked for another scan and never scanned don't replace the stopped one.
            cleanup.selection = Some(scan.track.iter().map(|clip| clip.id.clone()).collect());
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

    /// Drops one phrase from the saved list, and with it any decision to ignore that word.
    fn remove_filler_word(&mut self, word: &str) {
        let words = model::phrases(&self.persian_fillers);
        let kept: Vec<String> = words
            .into_iter()
            .filter(|existing| existing != word)
            .collect();
        self.persian_fillers = kept.join(model::SEPARATOR);
        self.project.cleanup.rules.off_words.remove(word);
        self.save_fillers();
        self.sync_cleanup_vocabulary();
    }

    fn start_cleanup(&mut self, cx: &Context<Self>) {
        self.close_filler_editor();
        let rules = &self.project.cleanup.rules;
        let transcribes = rules.fillers && !model::phrases(&self.persian_fillers).is_empty();
        if !rules.pauses && !transcribes {
            return;
        }
        if self
            .project
            .cleanup
            .selection
            .as_ref()
            .is_some_and(HashSet::is_empty)
        {
            return;
        }
        self.flush_clip_settings();
        let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
            self.project.cleanup.notice = Some("Wait for all V1 clips to load before scanning.");
            return;
        };
        let scan = self.resumable_scan().unwrap_or_else(|| {
            Arc::new(scan::Checkpoint::new(
                track,
                self.persian_fillers.clone(),
                transcribes,
            ))
        });
        self.run_cleanup_scan(scan, cx);
    }

    /// The stopped scan, if it still covers what a new one would.
    fn resumable_scan(&self) -> Option<Arc<scan::Checkpoint>> {
        let Stage::Paused(scan) = &self.project.cleanup.stage else {
            return None;
        };
        let transcribes =
            self.project.cleanup.rules.fillers && !model::phrases(&self.persian_fillers).is_empty();
        (scan.transcribes == transcribes
            && (!transcribes || scan.vocabulary == self.persian_fillers)
            && self
                .cleanup_track(&self.project_timeline_clips())
                .as_deref()
                == Some(&*scan.track))
        .then(|| scan.clone())
    }

    fn run_cleanup_scan(&mut self, checkpoint: Arc<scan::Checkpoint>, cx: &Context<Self>) {
        let mut status = scan::Status::new(checkpoint.transcribes);
        status.checkpoint = Some(checkpoint.clone());
        let token = Arc::new(scan::Progress::new(status));
        let active = Arc::downgrade(&token);
        self.project.cleanup.stage = Stage::Scanning(token);
        self.project.cleanup.notice = None;
        self.project.cleanup.words_changed = false;
        let progress = active.clone();
        let gpu = self.project.cleanup_gpu;
        cx.spawn(async move |this, cx| {
            while progress.strong_count() > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let (checkpoint, result) = cx
                .background_spawn(async move {
                    let mut checkpoint = Arc::unwrap_or_clone(checkpoint);
                    let report = scan::scan(&mut checkpoint, gpu, &worker);
                    (checkpoint, report)
                })
                .await;
            this.update(cx, |root, cx| {
                let Stage::Scanning(token) = &root.project.cleanup.stage else {
                    return;
                };
                if !active.ptr_eq(&Arc::downgrade(token)) {
                    return;
                }
                if let Ok(report) = result {
                    let session = Session::new(
                        checkpoint.track.to_vec(),
                        report.audio,
                        report.transcribed,
                        &checkpoint.vocabulary,
                    );
                    let shown = session.shown(Show::All, &root.project.cleanup.rules);
                    let review = Review::new(
                        session,
                        report.notice.map(|notice| notice.message().to_owned()),
                        shown.first().copied(),
                        Show::All,
                        true,
                    );
                    root.project.cleanup.stage = Stage::Reviewing(Box::new(review));
                    if std::mem::take(&mut root.project.cleanup.words_changed) {
                        root.sync_cleanup_vocabulary();
                    }
                    if root.project.cleanup.open {
                        root.show_entry(None, cx);
                    }
                } else {
                    root.project.cleanup.stage = Stage::Setup;
                    root.project.cleanup.notice =
                        Some("Could not create temporary files for this scan.");
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Back to setup. Finished parts stay with the project, so the same scan can resume.
    fn stop_scan(&mut self) {
        let Stage::Scanning(progress) = &self.project.cleanup.stage else {
            return;
        };
        let checkpoint = progress.lock().unwrap().checkpoint.clone();
        self.project.cleanup.stage = checkpoint
            .filter(|scan| {
                scan.clips
                    .iter()
                    .any(|clip| clip.complete || clip.samples > 0)
            })
            .map_or(Stage::Setup, Stage::Paused);
    }

    pub(super) fn cleanup_vocabulary(&self) -> &str {
        self.review()
            .map_or(&self.persian_fillers, |review| &review.session.vocabulary)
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
            let current = review
                .current
                .map(|index| review.session.entries[index].range.0);
            review.session.rematch(&self.persian_fillers);
            review.list.reset(review.session.paragraphs.len());
            review.current = current.and_then(|time| {
                review
                    .session
                    .entries
                    .iter()
                    .position(|entry| entry.range.0 >= time - 1e-6)
            });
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

    fn select_entry(&mut self, index: usize, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        if let Some(review) = self.review_mut() {
            review.current = Some(index);
            if let Some(paragraph) = review.session.entry_paragraph[index] {
                review.list.scroll_to_reveal_item(paragraph);
            }
        }
        self.show_entry(None, cx);
    }

    fn set_show(&mut self, show: Show, cx: &Context<Self>) {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        review.show = show;
        let shown = review.session.shown(show, &rules);
        if review.current.is_none_or(|index| !shown.contains(&index))
            && let Some(next) = review.session.step(&shown, review.current, true)
        {
            self.select_entry(next, cx);
        }
    }

    fn step_entry(&mut self, forward: bool, cx: &Context<Self>) {
        let rules = &self.project.cleanup.rules;
        let Some(review) = self.review() else {
            return;
        };
        let shown = review.session.shown(review.show, rules);
        if let Some(next) = review.session.step(&shown, review.current, forward) {
            self.select_entry(next, cx);
        }
    }

    fn decide_entry(&mut self, fate: Fate, cx: &Context<Self>) {
        let Some(review) = self.review_mut() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        review.session.decide(index, fate);
        if review.auto {
            // Step from the decided entry, even when it just left the current view.
            let rules = &self.project.cleanup.rules;
            let Some(review) = self.review() else {
                return;
            };
            let shown = review.session.shown(review.show, rules);
            let next = shown
                .iter()
                .copied()
                .find(|&other| {
                    review.session.entries[other].range.0 > review.session.entries[index].range.0
                })
                .or_else(|| shown.contains(&index).then_some(index));
            if let Some(next) = next {
                self.select_entry(next, cx);
                return;
            }
        }
        self.stop_cleanup_preview(cx);
    }

    fn undo_decision(&mut self, cx: &Context<Self>) {
        if let Some(index) = self.review_mut().and_then(|review| review.session.undo()) {
            self.select_entry(index, cx);
        }
    }

    /// Stops treating the current filler word as filler anywhere in this video.
    fn keep_every_word(&mut self) {
        let word = self.review().and_then(|review| {
            review
                .current
                .and_then(|index| review.session.entries[index].word.clone())
        });
        if let Some(word) = word {
            self.project.cleanup.rules.off_words.insert(word);
        }
    }

    fn toggle_word(&mut self, word: &str) {
        let off = &mut self.project.cleanup.rules.off_words;
        if !off.remove(word) {
            off.insert(word.to_owned());
        }
    }

    /// Selects the current suggestion's clip, seeks to it and optionally plays it.
    /// `play` is `Some(true)` to hear it as if it were cut.
    fn show_entry(&mut self, play: Option<bool>, cx: &Context<Self>) {
        self.sync_cleanup_layout();
        if self.is_processing || self.export_ui.open || self.cleanup_stale() {
            return;
        }
        let rules = &self.project.cleanup.rules;
        let Some(review) = self.review() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        let entry = &review.session.entries[index];
        let cut = review.session.cut_range(index, rules);
        // Dragged edges can reach past the suggestion. Listen covers both.
        let (start, end) = (entry.range.0.min(cut.0), entry.range.1.max(cut.1));
        let id = entry.item.clip.clone();
        let duration = self.project_duration();
        let (time, preview) = match play {
            None => (start, None),
            Some(false) => (
                (start - CONTEXT).max(0.0),
                Some(Preview {
                    stop_at: (end + CONTEXT).min(duration),
                    skip: None,
                    cut: false,
                }),
            ),
            Some(true) => (
                (cut.0 - CONTEXT).max(0.0),
                Some(Preview {
                    stop_at: (cut.1 + CONTEXT).min(duration),
                    skip: Some(cut),
                    cut: true,
                }),
            ),
        };
        self.select_project_clip(&id);
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: time,
            duration,
            paused: preview.is_none(),
        });
        let command = if preview.is_some() {
            PlaybackMediaCommand::seek_and_play(time)
        } else {
            PlaybackMediaCommand::pause_and_seek(time)
        };
        self.apply_preview_media_command(command, true, Some(cx));
        self.reveal_project_playhead();
        if let Some(review) = self.review_mut() {
            review.preview = preview;
        }
    }

    pub(super) fn clear_cleanup_preview(&mut self) {
        if let Some(review) = self.review_mut() {
            review.preview = None;
        }
    }

    pub(super) fn check_cleanup_preview(&mut self, cx: &Context<Self>) {
        let Some(preview) = self.review().and_then(|review| review.preview) else {
            return;
        };
        let time = self.preview_ui.playback.current_time();
        if !self.preview_ui.playback.is_playing() || time >= preview.stop_at {
            self.stop_cleanup_preview(cx);
        } else if let Some((from, to)) = preview.skip
            && time >= from
        {
            self.apply_preview_media_command(
                PlaybackMediaCommand::seek_and_play(to),
                true,
                Some(cx),
            );
            if let Some(review) = self.review_mut() {
                review.preview = Some(Preview {
                    skip: None,
                    ..preview
                });
            }
        }
    }

    fn stop_cleanup_preview(&mut self, cx: &Context<Self>) {
        if self.review().is_some_and(|review| review.preview.is_some()) {
            self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
        }
    }

    fn toggle_listen(&mut self, cut: bool, cx: &Context<Self>) {
        let playing = self.review().and_then(|review| review.preview);
        self.stop_cleanup_preview(cx);
        if playing.is_none_or(|preview| preview.cut != cut) {
            self.show_entry(Some(cut), cx);
        }
    }

    /// Cuts every staged removal from V1 as one undoable edit, then returns to the editor.
    fn apply_cleanup(&mut self, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.sync_cleanup_layout();
        if self.cleanup_stale() {
            return;
        }
        let Some(review) = self.review() else {
            return;
        };
        let cuts = review.session.cuts(&self.project.cleanup.rules);
        if cuts.is_empty() {
            return;
        }
        let saved = review.session.saved(&self.project.cleanup.rules);
        let applied = self.timeline_editor().remove_suggestions(&cuts);
        if applied == cuts.len() {
            self.report_applied_cuts(applied, saved, cx);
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

    fn report_applied_cuts(&mut self, cuts: usize, saved: f64, cx: &Context<Self>) {
        let revision = self.project.history.revision;
        self.project.cleanup.applied = Some(Applied {
            cuts,
            saved,
            revision,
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
            "{} {} applied, {} shorter",
            review::count(applied.cuts),
            if applied.cuts == 1 { "cut" } else { "cuts" },
            screen::length(applied.saved)
        );
        Some(
            m3::Toast::new("cleanup-applied", message)
                .action(
                    "Undo",
                    cx.listener(|root, _: &ClickEvent, _, cx| {
                        root.project.cleanup.applied = None;
                        root.undo_timeline_edit();
                        cx.notify();
                    }),
                )
                .build(scheme),
        )
    }

    /// Review shortcuts: Space listens, arrows step, K keeps, X removes and Ctrl+Z undoes.
    pub(super) fn handle_cleanup_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &Context<Self>,
    ) -> bool {
        if self.review().is_none() || self.cleanup_stale() {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.secondary() && !modifiers.alt && !modifiers.shift && key == "z" {
            self.undo_decision(cx);
            return true;
        }
        if modifiers.modified() {
            return false;
        }
        match key {
            "space" if !event.is_held => {
                self.toggle_listen(false, cx);
                self.space_toggled_playback = true;
            }
            "left" => self.step_entry(false, cx),
            "right" => self.step_entry(true, cx),
            "k" if !event.is_held => self.decide_entry(Fate::Keep, cx),
            "x" if !event.is_held => self.decide_entry(Fate::Remove, cx),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests;

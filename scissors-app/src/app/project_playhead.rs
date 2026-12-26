//! The project playhead, source edits and clip selection. A seek or scrub
//! follows the clip under the playhead. A paused snapshot keeps an empty selection.
use super::project_tracks::TrackKind;
use super::*;

#[derive(Clone, Copy)]
pub(super) enum PlayheadChange {
    Seek(Option<usize>),
    Scrub,
    Snapshot,
    Play,
    Handle,
    PositionOnly,
}

/// A source has two positions: the decoder's current source second and the
/// project second to restore on leaving the editor. A file named "project"
/// is an ordinary source.
enum Mode {
    Project,
    Source { id: String, resume: f64 },
}

pub(super) struct Playhead {
    mode: Mode,
    clock: PreviewPlaybackState,
    /// Initial decoder position while the preview session opens.
    source_start: Option<f64>,
    /// Pointer preview is in project seconds and never moves the edit clock.
    pub(super) hover: Option<f64>,
}

impl Default for Playhead {
    fn default() -> Self {
        Self {
            mode: Mode::Project,
            clock: PreviewPlaybackState::new(false),
            source_start: None,
            hover: None,
        }
    }
}

impl Playhead {
    pub(super) const fn is_project(&self) -> bool {
        matches!(self.mode, Mode::Project)
    }

    pub(super) fn source_id(&self) -> Option<&str> {
        match &self.mode {
            Mode::Project => None,
            Mode::Source { id, .. } => Some(id),
        }
    }

    pub(super) const fn source_start(&self) -> Option<f64> {
        self.source_start
    }

    const fn resume_time(&self) -> f64 {
        match self.mode {
            Mode::Project => self.clock.current_time(),
            Mode::Source { resume, .. } => resume,
        }
    }

    fn open_source(&mut self, id: &str, mut clock: PreviewPlaybackState) {
        self.mode = Mode::Source {
            id: id.to_owned(),
            resume: self.resume_time(),
        };
        if let Some(time) = self.source_start {
            let _ = clock.seek_once_to_time(time);
        }
        self.clock = clock;
    }

    pub(super) const fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    pub(super) const fn dragging(&self) -> Option<TimelineDragTarget> {
        self.clock.dragging()
    }

    pub(super) const fn duration(&self) -> f64 {
        self.clock.duration()
    }

    pub(super) const fn trim_start(&self) -> f64 {
        self.clock.start_value()
    }

    pub(super) const fn trim_end(&self) -> f64 {
        self.clock.end_value()
    }

    pub(super) fn set_trim(
        &mut self,
        kind: ScissorsTextInputKind,
        seconds: f64,
    ) -> Option<(PlaybackMediaCommand, crate::preview::TrimSelection)> {
        let duration = self.duration();
        if !seconds.is_finite() || !duration.is_finite() || duration <= 0.0 {
            return None;
        }

        let command = match kind {
            ScissorsTextInputKind::PreviewStartTime => {
                let maximum = (self.trim_end() - TIMECODE_PRECISION_SECONDS)
                    .max(0.0)
                    .min(duration);
                self.clock.set_start_from_input(seconds.clamp(0.0, maximum))
            }
            ScissorsTextInputKind::PreviewEndTime => {
                let minimum = (self.trim_start() + TIMECODE_PRECISION_SECONDS).min(duration);
                self.clock
                    .set_end_from_input(seconds.clamp(minimum, duration))
            }
            _ => unreachable!("matched preview timecode text input variants"),
        }?;
        Some((command, self.clock.commit_trim_values()?))
    }

    pub(super) fn begin_handle_drag(&mut self, target: TimelineDragTarget) -> Option<f64> {
        self.clock
            .begin_handle_drag(target)
            .then(|| self.clock.current_time())
    }

    pub(super) fn keyboard_percent(&self, target: TimelineDragTarget, key: &str) -> Option<f64> {
        let duration = self.duration();
        let time = match target {
            TimelineDragTarget::Start => self.trim_start(),
            TimelineDragTarget::End => self.trim_end(),
            TimelineDragTarget::Scrub => self.clock.current_time(),
            TimelineDragTarget::CutStart(index) => self.clock.cuts().get(index)?.start,
            TimelineDragTarget::CutEnd(index) => self.clock.cuts().get(index)?.end,
            TimelineDragTarget::CutMove(_) => return None,
        };
        timeline_keyboard_time_for_key(time, duration, key).map(|time| time / duration)
    }

    #[cfg(test)]
    pub(super) const fn test_clock_mut(&mut self) -> &mut PreviewPlaybackState {
        &mut self.clock
    }

    #[cfg(test)]
    pub(super) const fn source_seconds(&self) -> f64 {
        self.clock.current_time()
    }

    pub(super) fn toggle_play(&mut self) -> PlaybackMediaCommand {
        self.clock.toggle_play()
    }

    pub(super) const fn handle_pause(&mut self) {
        self.clock.handle_pause();
    }

    pub(super) fn end_drag(&mut self) -> crate::preview::TimelineDragEnd {
        self.clock.end_drag()
    }

    #[cfg(test)]
    pub(super) fn install_source(&mut self, id: &str, clock: PreviewPlaybackState) {
        self.open_source(id, clock);
    }
}

impl ScissorsRoot {
    /// Where project playback will resume. During a source edit this stays fixed.
    pub(super) const fn project_playhead_seconds(&self) -> f64 {
        self.preview_ui.playback.resume_time()
    }

    /// The timeline position being shown, including seeks in crop and overlay mode.
    pub(super) fn displayed_project_time(&self) -> f64 {
        let playhead = &self.preview_ui.playback;
        match playhead.mode {
            Mode::Project => playhead.clock.current_time(),
            Mode::Source { resume, .. } => {
                self.selected_project_source().map_or(resume, |source| {
                    scissors_core::clip_time::project_time(&source, playhead.clock.current_time())
                })
            }
        }
    }

    pub(super) fn edit_project_time(&self) -> f64 {
        self.preview_ui
            .playback
            .hover
            .unwrap_or_else(|| self.displayed_project_time())
    }

    fn decoder_time(&self, project: f64) -> f64 {
        if self.preview_ui.playback.is_project() {
            return project;
        }
        self.selected_project_source().map_or_else(
            || self.preview_ui.playback.clock.current_time(),
            |source| scissors_core::clip_time::source_time(&source, project),
        )
    }

    pub(super) fn hover_project_time(&mut self, time: f64) -> f64 {
        self.preview_ui.playback.hover = Some(time);
        self.preview_ui
            .transport
            .scrub
            .begin_hover(self.preview_ui.playback.clock.current_time());
        self.decoder_time(time)
    }

    /// Reconciliation can shift the clip start. Avoid interrupting playback
    /// when the same frame is already on show.
    pub(super) fn follow_leading_cut(&mut self, start: f64) {
        if (self.decoder_time(start) - self.preview_ui.playback.clock.current_time()).abs() > 0.001
        {
            self.seek_project_time(start, PlayheadChange::PositionOnly, None);
        } else {
            self.reveal_project_playhead();
        }
    }

    pub(super) fn seek_project_time(
        &mut self,
        time: f64,
        trigger: PlayheadChange,
        cx: Option<&Context<Self>>,
    ) -> bool {
        let target = self.decoder_time(time);
        let (command, _) =
            self.update_project_playhead(trigger, |clock| clock.seek_once_to_time(target));
        self.apply_preview_media_command(command, true, cx)
    }

    /// Reviews give absolute project times, including before a session exists.
    pub(super) fn review_playhead_command(
        &mut self,
        time: f64,
        play: bool,
    ) -> PlaybackMediaCommand {
        let target = self.decoder_time(time);
        let duration = if self.preview_ui.playback.is_project() {
            self.project_duration()
        } else {
            self.preview_ui.playback.duration()
        };
        self.preview_ui.playback.clock.sync_media(MediaSnapshot {
            current_time: target,
            duration,
            paused: !play,
        });
        if play {
            PlaybackMediaCommand::seek_and_play(target)
        } else {
            PlaybackMediaCommand::pause_and_seek(target)
        }
    }

    pub(super) fn init_project_playback(&mut self, time: f64) {
        self.preview_ui.transport.scrub.reset();
        self.preview_ui.review.clear();
        self.preview_ui.playback = Playhead::default();
        self.preview_ui.playback.clock.sync_media(MediaSnapshot {
            current_time: time,
            duration: self.project_duration(),
            paused: true,
        });
        if self.preview_ui.timeline_zoom_set && time > 0.0 {
            self.reveal_project_playhead();
        }
    }

    /// The selected clip as the project plays it.
    fn selected_project_source(&self) -> Option<scissors_core::types::TimelineSource> {
        if !self.project.enabled {
            return None;
        }
        let id = self.file_queue.selected_file_id()?;
        self.project_timeline_clips()
            .into_iter()
            .find(|(placement, _)| placement.id == id)
            .map(|(_, source)| source)
    }

    /// Moves the playhead into the selected clip when it is elsewhere, so an edit of the
    /// picture can be seen.
    pub(super) fn hold_playhead_in_selected_clip(&mut self) {
        let Some(source) = self.selected_project_source() else {
            return;
        };
        let (start, length) = super::timeline_edit::clip_extent(&source);
        let current = self.project_playhead_seconds();
        if (start..start + length).contains(&current) {
            return;
        }
        // Its first frame, unless the playhead is past the clip.
        let time = if current < start {
            start
        } else {
            (start + length - 0.1).max(start)
        };
        self.seek_project_time(time, PlayheadChange::PositionOnly, None);
    }

    /// Crop and overlay edits show the clip's own file. Opens it on the frame the project
    /// shows at the playhead.
    pub(super) fn begin_source_edit(&mut self) {
        self.hold_playhead_in_selected_clip();
        self.preview_ui.playback.source_start = self.selected_project_source().map(|source| {
            scissors_core::clip_time::source_time(&source, self.project_playhead_seconds())
        });
    }

    fn sync_project_playback(&mut self, cx: &mut Context<Self>) {
        self.preview_ui.playback.source_start = None;
        if !self.preview_ui.playback.is_project() {
            self.init_project_playback(self.project_playhead_seconds());
        }
        let clock = &mut self.preview_ui.playback.clock;
        clock.set_is_image(false);
        clock.sync_initial_values(None, None);
        clock.sync_cut_segments(&[]);
        let duration = self.project_duration();
        if let Some(session) = &self.preview_ui.session {
            let snapshot = session.snapshot();
            if !self.preview_media_snapshot_sync_blocked()
                && self.sync_project_playback_media(MediaSnapshot {
                    current_time: snapshot.playback.position_seconds,
                    duration,
                    paused: !snapshot.playback.playing,
                })
            {
                cx.notify();
            }
            if !self.preview_media_snapshot_sync_blocked() {
                self.check_review_preview(cx);
            }
        } else if (self.preview_ui.playback.clock.duration() - duration).abs() > f64::EPSILON {
            let previous_duration = self.preview_ui.playback.clock.duration();
            let time = self.preview_ui.playback.clock.current_time();
            self.preview_ui.playback.clock.sync_media(MediaSnapshot {
                current_time: time,
                duration,
                paused: true,
            });
            if previous_duration < time && time <= duration {
                self.reveal_project_playhead();
            }
        }
    }

    pub(super) fn sync_preview_playback_for_selection(
        &mut self,
        selected_file_id: Option<&str>,
        metadata: Option<&SourceMetadata>,
        config: &ConversionConfig,
        cx: &mut Context<Self>,
    ) {
        if self.project.enabled
            && !self.preview_ui.crop_mode
            && !self.preview_ui.overlay.overlay_mode()
        {
            self.sync_project_playback(cx);
            return;
        }
        let media_kind = preview_control_availability(PreviewControlInput {
            metadata_status: if metadata.is_some() {
                PreviewMetadataStatus::Ready
            } else {
                PreviewMetadataStatus::Idle
            },
            source_media_kind: metadata.map(preview_source_media_kind),
            controls_disabled: self.file_queue.selected_file_locked(),
            processing_mode: config.processing_mode,
            container: Some(config.container.as_str()),
        })
        .media_kind;
        let duration_seconds = preview_duration_seconds(metadata);

        let Some(id) = selected_file_id else {
            self.preview_ui.playback = Playhead::default();
            return;
        };
        if self.preview_ui.playback.source_id() != Some(id) {
            self.preview_ui.transport.scrub.reset();
            let mut clock = preview_playback_state(
                media_kind,
                duration_seconds,
                config.start_time.as_deref(),
                config.end_time.as_deref(),
            );
            clock.sync_cut_segments(&config.cut_segments);
            self.preview_ui.playback.open_source(id, clock);
            return;
        }

        let clock = &mut self.preview_ui.playback.clock;
        clock.set_is_image(media_kind == PreviewMediaKind::Image);
        clock.sync_initial_values(config.start_time.as_deref(), config.end_time.as_deref());
        clock.sync_cut_segments(&config.cut_segments);

        if let Some(session) = &self.preview_ui.session {
            let snapshot = session.snapshot();
            if !self.preview_media_snapshot_sync_blocked() {
                self.preview_ui.playback.clock.sync_media(MediaSnapshot {
                    current_time: snapshot.playback.position_seconds,
                    duration: snapshot.playback.duration_seconds,
                    paused: !snapshot.playback.playing,
                });
            }
        } else if media_kind == PreviewMediaKind::Unknown {
            self.preview_ui.playback.clock.clear_media();
        }

        let clock = &mut self.preview_ui.playback.clock;
        let command = clock.handle_time_update(clock.current_time());
        self.apply_preview_media_command(command, true, Some(cx));
    }

    /// Only the standalone source timeline needs trim handles and cut ranges.
    pub(super) fn source_timeline_snapshot(&self) -> Option<PreviewPlaybackState> {
        let playhead = &self.preview_ui.playback;
        playhead.source_id().map(|_| playhead.clock.clone())
    }

    pub(super) fn sync_project_playback_media(&mut self, snapshot: MediaSnapshot) -> bool {
        self.update_project_playhead(PlayheadChange::Snapshot, |playback| {
            playback.sync_media(snapshot);
        })
        .1
    }

    pub(super) fn begin_playhead_scrub(&mut self, percent: f64) -> PlaybackMediaCommand {
        self.preview_ui.review.clear();
        self.preview_ui.transport.scrub.reset();
        self.update_project_playhead(PlayheadChange::Scrub, |clock| {
            clock.seek_to_percent(percent)
        })
        .0
    }

    pub(super) fn drag_playhead(
        &mut self,
        target: TimelineDragTarget,
        percent: f64,
    ) -> crate::preview::TimelineDragUpdate {
        let trigger = if target == TimelineDragTarget::Scrub {
            PlayheadChange::Scrub
        } else {
            PlayheadChange::Handle
        };
        self.update_project_playhead(trigger, |clock| clock.drag_to_percent(percent))
            .0
    }

    pub(super) fn seek_project_percent(
        &mut self,
        percent: f64,
        trigger: PlayheadChange,
        cx: Option<&Context<Self>>,
    ) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }
        let (command, _) = self
            .update_project_playhead(trigger, |playback| playback.seek_once_to_percent(percent));
        self.apply_preview_media_command(command, true, cx)
    }

    /// Removes the segment under the playhead, or starts a new one there.
    pub(super) fn toggle_preview_cut_at_playhead(&mut self) -> bool {
        let playback = &self.preview_ui.playback.clock;
        let removing = playback.cut_index_at(playback.current_time()).is_some();
        let allowed = if removing {
            self.preview_timeline_enabled()
        } else {
            self.preview_cut_enabled()
        };
        if !allowed {
            return false;
        }

        let Some(cuts) = self.preview_ui.playback.clock.toggle_cut_at_playhead() else {
            return false;
        };
        self.update_selected_config(|config| apply_cut_segments(config, cuts))
    }

    pub(super) fn skip_preview_seconds(&mut self, seconds: f64, cx: &Context<Self>) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }
        let duration = self.preview_ui.playback.duration();
        if duration <= 0.0 {
            return false;
        }
        let time = (self.preview_ui.playback.clock.current_time() + seconds).clamp(0.0, duration);
        self.seek_project_percent(time / duration, PlayheadChange::Seek(None), Some(cx))
    }

    pub(super) fn apply_preview_command_to_local_state(
        &mut self,
        command: PlaybackMediaCommand,
    ) -> bool {
        if command.pause {
            self.preview_ui.playback.handle_pause();
        }
        if command.play {
            self.update_project_playhead(PlayheadChange::Play, PreviewPlaybackState::handle_play);
        }
        command.pause || command.play || command.seek_to.is_some()
    }

    fn update_project_playhead<T>(
        &mut self,
        trigger: PlayheadChange,
        update: impl FnOnce(&mut PreviewPlaybackState) -> T,
    ) -> (T, bool) {
        let previous = self.preview_ui.playback.clock.current_time();
        let was_playing = self.preview_ui.playback.is_playing();
        let result = update(&mut self.preview_ui.playback.clock);
        let empty = self.file_queue.selected_file_id().is_none();
        let playing = self.preview_ui.playback.is_playing();
        let follow = match trigger {
            PlayheadChange::Seek(_) | PlayheadChange::Scrub => true,
            PlayheadChange::Play => empty,
            PlayheadChange::Snapshot => {
                (!empty || playing)
                    && !self.has_multi_clip_selection()
                    && ((self.preview_ui.playback.clock.current_time() - previous).abs()
                        > f64::EPSILON
                        || (empty && playing && !was_playing))
            }
            PlayheadChange::Handle | PlayheadChange::PositionOnly => false,
        };
        let lane = if let PlayheadChange::Seek(track) = trigger {
            track
        } else {
            None
        };
        let selected = follow
            && self
                .clip_at_playhead(lane, empty && playing)
                .is_some_and(|id| {
                    self.file_queue.selected_file_id() != Some(id.as_str())
                        && self.select_project_clip(&id)
                });
        (result, selected)
    }

    pub(super) fn select_clip_after_empty_timeline_click(&mut self) -> bool {
        if let Some(id) = self.clip_at_playhead(None, true) {
            self.select_project_clip(&id)
        } else {
            self.clear_project_clip_selection()
        }
    }

    /// Prefers the requested lane, then the highest video clip at the playhead.
    fn clip_at_playhead(
        &self,
        track: Option<usize>,
        include_visible_audio: bool,
    ) -> Option<String> {
        if !self.project.enabled
            || self.preview_ui.crop_mode
            || self.preview_ui.overlay.overlay_mode()
        {
            return None;
        }
        let time = self.displayed_project_time();
        self.project_timeline_clips()
            .into_iter()
            .filter(|(placement, source)| {
                let start = Duration::from_millis(source.offset_millis).as_secs_f64();
                let length = Duration::from_millis(
                    scissors_core::project_timeline::clip_duration_millis(source),
                )
                .as_secs_f64();
                let eligible = track == Some(placement.track)
                    || if include_visible_audio {
                        !source.hidden
                    } else {
                        self.project.tracks[placement.track].kind == TrackKind::Video
                    };
                eligible && time >= start && time < start + length
            })
            .max_by_key(|(placement, _)| {
                (
                    track == Some(placement.track),
                    self.project.tracks[placement.track].kind == TrackKind::Video,
                    placement.track,
                )
            })
            .map(|(placement, _)| placement.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{PreviewMediaKind, preview_playback_state};

    #[test]
    fn source_edit_seeks_and_hover_use_kept_frames_then_resume_the_project() {
        for overlay in [false, true] {
            let mut app = gpui::TestAppContext::single();
            let root = app.new(|_| super::super::project::tests::project());
            root.update(&mut app, |root, cx| {
                assert!(root.add_library_clip_at("source", 3_000));
                let id = root.project.clips[0].id.clone();
                assert!(root.set_project_clip_speed(&id, 2.0));
                root.update_selected_config(|config| {
                    config.start_time = Some(format_time(2.0));
                    config.cut_segments = vec![crate::settings::CutSegment {
                        start_time: format_time(4.0),
                        end_time: format_time(6.0),
                    }];
                    true
                });
                root.flush_clip_settings();
                root.init_project_playback(4.5);
                let sync = |root: &mut ScissorsRoot, cx: &mut Context<ScissorsRoot>| {
                    root.sync_preview_playback_for_selection(
                        Some(&id),
                        root.selected_source_metadata().as_ref(),
                        &root.selected_config().unwrap().clone(),
                        cx,
                    );
                };
                if overlay {
                    root.preview_ui
                        .overlay
                        .set_overlay_from_path("/tmp/logo.png", false);
                    root.preview_ui.overlay.apply_overlay_edit();
                    assert!(root.trigger_selected_overlay());
                } else {
                    assert!(root.toggle_selected_crop_mode());
                }
                sync(root, cx);
                assert!((root.preview_ui.playback.source_seconds() - 7.0).abs() < 1e-6);
                assert!((root.hover_project_time(4.0) - 6.0).abs() < 1e-6);
                assert!((root.edit_project_time() - 4.0).abs() < 1e-6);
                assert!((root.displayed_project_time() - 4.5).abs() < 1e-6);

                root.preview_ui.project_timeline_view =
                    project_timeline::TimelineView::from_saved_span(1.0);
                assert!(root.seek_project_time(5.5, PlayheadChange::Seek(None), None));
                assert!((root.preview_ui.playback.source_seconds() - 9.0).abs() < 1e-6);
                assert!((root.edit_project_time() - 5.5).abs() < 1e-6);
                assert!((0.0..1.0).contains(&root.project_timeline_view().fraction(5.5)));
                assert!((root.project_playhead_seconds() - 4.5).abs() < 1e-6);
                if overlay {
                    assert!(root.finish_overlay_editor());
                } else {
                    assert!(root.toggle_selected_crop_mode());
                }
                sync(root, cx);
                assert!(root.preview_ui.playback.is_project());
                assert!((root.displayed_project_time() - 4.5).abs() < 1e-6);
            });
        }
    }

    #[test]
    fn a_source_named_project_is_still_a_source() {
        let mut playhead = Playhead::default();
        playhead.open_source("project", PreviewPlaybackState::new(false));
        assert_eq!(playhead.source_id(), Some("project"));
        assert!(!playhead.is_project());
    }

    #[test]
    fn playback_fills_empty_selection_at_start_and_after_a_gap() {
        let mut root = super::super::project::tests::project();
        assert!(root.add_library_clip_at("source", 5_000));
        let clip = root.project.clips[0].id.clone();
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 15.0, None, None);
        assert!(root.clear_project_clip_selection());

        assert!(
            !root
                .update_project_playhead(PlayheadChange::Play, PreviewPlaybackState::handle_play)
                .1
        );
        assert!(root.file_queue.selected_file_id().is_none());
        assert!(
            root.update_project_playhead(PlayheadChange::Snapshot, |playback| {
                let _ = playback.seek_once_to_percent(0.5);
                playback.handle_play();
            })
            .1
        );
        assert_eq!(root.file_queue.selected_file_id(), Some(clip.as_str()));

        root.preview_ui.playback.handle_pause();
        assert!(root.clear_project_clip_selection());
        assert!(
            root.update_project_playhead(PlayheadChange::Play, PreviewPlaybackState::handle_play)
                .1
        );
        assert_eq!(root.file_queue.selected_file_id(), Some(clip.as_str()));
    }

    #[test]
    fn every_playhead_trigger_obeys_lane_gaps_snapshot_and_mode_policy() {
        let mut root = super::super::project::tests::project();
        assert!(root.add_library_clip_at("source", 0));
        let low = root.project.clips[0].id.clone();
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 0, 2));
        let high = root.project.clips[1].id.clone();
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
        for trigger in [
            PlayheadChange::Seek(None),
            PlayheadChange::Scrub,
            PlayheadChange::Snapshot,
        ] {
            root.select_project_clip(&low);
            root.update_project_playhead(PlayheadChange::Handle, |playback| {
                playback.seek_once_to_percent(0.0)
            });
            assert!(
                root.update_project_playhead(trigger, |playback| playback
                    .seek_once_to_percent(0.25))
                    .1
            );
            assert_eq!(root.file_queue.selected_file_id(), Some(high.as_str()));
            assert_eq!(root.workspace_ui.tool, 1);
            assert_eq!(root.workspace_ui.tool, 1);
        }
        assert!(
            root.update_project_playhead(PlayheadChange::Seek(Some(0)), |playback| playback
                .seek_once_to_percent(0.25))
                .1
        );
        assert_eq!(root.file_queue.selected_file_id(), Some(low.as_str()));
        assert!(
            !root
                .update_project_playhead(PlayheadChange::Snapshot, |playback| playback
                    .seek_once_to_percent(0.25))
                .1
        );
        for percent in [0.75, 1.0] {
            assert!(
                !root
                    .update_project_playhead(PlayheadChange::Seek(None), |playback| playback
                        .seek_once_to_percent(percent))
                    .1
            );
            assert_eq!(root.file_queue.selected_file_id(), Some(low.as_str()));
        }
        root.preview_ui.crop_mode = true;
        assert!(
            !root
                .update_project_playhead(PlayheadChange::Scrub, |playback| playback
                    .seek_once_to_percent(0.25))
                .1
        );
        root.preview_ui.crop_mode = false;
        root.preview_ui
            .overlay
            .set_overlay_from_path("/tmp/logo.png", false);
        assert!(
            !root
                .update_project_playhead(PlayheadChange::Seek(None), |playback| playback
                    .seek_once_to_percent(0.3))
                .1
        );
        assert_eq!(root.file_queue.selected_file_id(), Some(low.as_str()));
        root.preview_ui.overlay.set_overlay_mode(false, false);
        assert!(root.clear_project_clip_selection());
        assert!(
            !root
                .update_project_playhead(PlayheadChange::Snapshot, |playback| playback
                    .seek_once_to_percent(0.35))
                .1
        );
        assert!(root.file_queue.selected_file_id().is_none());
    }
}

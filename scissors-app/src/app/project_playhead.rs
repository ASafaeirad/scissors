//! One policy for project playhead selection. Time updates cross this seam;
//!
//! callers retain transport and pointer geometry. Playback fills an empty selection
//! when media covers the playhead. Paused snapshots preserve an empty selection.
use super::project_tracks::TrackKind;
use super::{Duration, PreviewPlaybackState, ScissorsRoot};

#[derive(Clone, Copy)]
pub(super) enum PlayheadChange {
    Seek(Option<usize>),
    Scrub,
    Snapshot,
    Play,
    Handle,
    PositionOnly,
}

impl ScissorsRoot {
    pub(super) fn update_project_playhead<T>(
        &mut self,
        trigger: PlayheadChange,
        update: impl FnOnce(&mut PreviewPlaybackState) -> T,
    ) -> (T, bool) {
        let previous = self.preview_ui.playback.current_time();
        let was_playing = self.preview_ui.playback.is_playing();
        let result = update(&mut self.preview_ui.playback);
        let empty = self.file_queue.selected_file_id().is_none();
        let playing = self.preview_ui.playback.is_playing();
        let follow = match trigger {
            PlayheadChange::Seek(_) | PlayheadChange::Scrub => true,
            PlayheadChange::Play => empty,
            PlayheadChange::Snapshot => {
                (!empty || playing)
                    && !self.has_multi_clip_selection()
                    && ((self.preview_ui.playback.current_time() - previous).abs() > f64::EPSILON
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
        let time = self.preview_ui.playback.current_time();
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
    use crate::app::{PreviewMediaKind, SettingsTab, preview_playback_state};

    #[test]
    fn playback_fills_empty_selection_at_start_and_after_a_gap() {
        let mut root = super::super::project::tests::project();
        assert!(root.add_library_clip_at("source", 5_000));
        let clip = root.project.clips[0].id.clone();
        root.preview_ui.playback =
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
        root.preview_ui.playback =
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
            assert_eq!(root.settings_ui.active_tab, SettingsTab::VideoFilters);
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

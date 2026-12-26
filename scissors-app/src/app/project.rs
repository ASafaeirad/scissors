//! One project contains reusable media sources and independently edited timeline clips.
use super::{
    ConversionConfig, FileItem, FileQueue, PathBuf, ScissorsRoot, SourceKind, SourceMetadata,
    SourceMetadataStore, initialize_output_config,
};
use crate::conversion_runner::core_config_from_gpui;

#[derive(Default)]
pub(super) struct Project {
    /// Normal startup always enables the project. Standalone source fixtures disable it.
    pub(super) enabled: bool,
    pub(super) library: FileQueue,
    pub(super) clips: ProjectClips,
    pub(super) tracks: super::project_tracks::Tracks,
    pub(super) clip_selection: super::clip_selection::ClipSelection,
    pub(super) clip_settings: super::clip_selection::ClipSettingsQueue,
    pub(super) review_layout: Option<super::footage::refresh::V1>,
    pub(super) cleanup: super::cleanup::Cleanup,
    pub(super) cleanup_gpu: bool,
    pub(super) livestream: super::livestream::Livestream,
    pub(super) history: super::project_history::TimelineHistory,
    pub(super) output: ConversionConfig,
    pub(super) output_name: String,
    /// The file this project was last saved to or opened from.
    pub(super) path: Option<PathBuf>,
    /// The project as last saved or opened, to detect unsaved changes.
    pub(super) saved: Option<std::sync::Arc<super::project_file::ProjectFile>>,
    pub(super) autosave: super::project_file::ProjectAutosave,
    /// The last save or open failure, shown in the project header.
    pub(super) error: Option<String>,
    /// Paths of media in the project that no longer exist.
    pub(super) missing: std::collections::HashSet<String>,
    /// The dialog that lists the missing media is open.
    pub(super) missing_dialog: bool,
    /// Asking whether to discard unsaved changes before replacing the project.
    pub(super) confirm_discard: Option<super::project_file::ProjectReplacement>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ClipPlacement {
    pub(super) id: String,
    pub(super) source_id: String,
    pub(super) offset_millis: u64,
    pub(super) kind: SourceKind,
    /// Index into `Project::tracks`.
    pub(super) track: usize,
    pub(super) muted: bool,
    /// Set while a video clip's sound is a separate clip.
    pub(super) unlinked: Option<super::timeline_edit::UnlinkedAudio>,
    pub(super) speed: f64,
    /// Milliseconds of fade from black at the start and to black at the end.
    pub(super) fades: (u64, u64),
}

/// A complete clip as captured for undo or reconstructed from a project file.
#[derive(Clone, PartialEq)]
pub(super) struct ClipState {
    pub(super) placement: ClipPlacement,
    pub(super) instance: FileItem,
    pub(super) metadata: Option<Box<SourceMetadata>>,
}

/// Queue order can differ from placement order after a split, and the workspace also
/// keeps export jobs in the queue.
#[derive(Clone, PartialEq)]
pub(super) enum WorkspaceEntry {
    Clip { index: usize, state: ClipState },
    Other(FileItem),
}

/// Owns clip membership. The workspace queue supplies instance settings and selection
/// to the shared Source controls. Structural edits keep both views in sync here.
#[derive(Default)]
pub(super) struct ProjectClips(Vec<ClipPlacement>);

impl std::ops::Deref for ProjectClips {
    type Target = [ClipPlacement];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl ProjectClips {
    pub(super) fn iter_mut(&mut self) -> std::slice::IterMut<'_, ClipPlacement> {
        self.0.iter_mut()
    }

    pub(super) fn placement_mut(&mut self, index: usize) -> &mut ClipPlacement {
        &mut self.0[index]
    }

    pub(super) fn with_instances<'a>(
        &'a self,
        instances: &'a FileQueue,
    ) -> impl Iterator<Item = (&'a ClipPlacement, &'a FileItem)> {
        self.iter()
            .filter_map(|placement| Some((placement, instances.file_by_id(&placement.id)?)))
    }

    pub(super) fn insert(
        &mut self,
        index: usize,
        clip: ClipState,
        instances: &mut FileQueue,
        metadata: &mut SourceMetadataStore,
    ) {
        self.0
            .insert(index, Self::install(clip, instances, metadata));
    }

    fn install(
        mut clip: ClipState,
        instances: &mut FileQueue,
        metadata: &mut SourceMetadataStore,
    ) -> ClipPlacement {
        clip.placement.id.clone_from(&clip.instance.id);
        if let Some(value) = clip.metadata {
            metadata.mark_ready(clip.instance.id.clone(), *value);
        }
        instances.add_file(clip.instance);
        clip.placement
    }

    pub(super) fn remove(
        &mut self,
        id: &str,
        instances: &mut FileQueue,
        metadata: &mut SourceMetadataStore,
    ) -> bool {
        let Some(index) = self.iter().position(|clip| clip.id == id) else {
            return false;
        };
        self.0.remove(index);
        instances.remove_file(id);
        metadata.remove(id);
        true
    }

    pub(super) fn capture(
        &self,
        instances: &FileQueue,
        metadata: &SourceMetadataStore,
    ) -> Vec<WorkspaceEntry> {
        let placements: std::collections::HashMap<_, _> = self
            .iter()
            .enumerate()
            .map(|(index, placement)| (placement.id.as_str(), (index, placement)))
            .collect();
        instances
            .files()
            .iter()
            .map(|instance| {
                let Some(&(index, placement)) = placements.get(instance.id.as_str()) else {
                    return WorkspaceEntry::Other(instance.clone());
                };
                WorkspaceEntry::Clip {
                    index,
                    state: ClipState {
                        placement: placement.clone(),
                        instance: instance.clone(),
                        metadata: metadata.metadata_for(&placement.id).cloned().map(Box::new),
                    },
                }
            })
            .collect()
    }

    pub(super) fn replace(
        &mut self,
        clips: Vec<ClipState>,
        instances: &mut FileQueue,
        metadata: &mut SourceMetadataStore,
    ) {
        self.restore(
            clips
                .into_iter()
                .enumerate()
                .map(|(index, state)| WorkspaceEntry::Clip { index, state }),
            instances,
            metadata,
        );
    }

    pub(super) fn restore(
        &mut self,
        entries: impl IntoIterator<Item = WorkspaceEntry>,
        instances: &mut FileQueue,
        metadata: &mut SourceMetadataStore,
    ) {
        for placement in self.0.drain(..) {
            metadata.remove(&placement.id);
        }
        *instances = FileQueue::new();
        let mut placements = Vec::new();
        for entry in entries {
            match entry {
                WorkspaceEntry::Clip { index, state } => {
                    placements.push((index, Self::install(state, instances, metadata)));
                }
                WorkspaceEntry::Other(file) => instances.add_file(file),
            }
        }
        placements.sort_unstable_by_key(|(index, _)| *index);
        self.0
            .extend(placements.into_iter().map(|(_, placement)| placement));
    }
}

pub(super) struct ProjectRenderState {
    pub(super) library: FileQueue,
    pub(super) ready_sources: std::collections::HashSet<String>,
    pub(super) timeline: super::project_timeline::ProjectTimelineState,
}

impl ScissorsRoot {
    pub(super) fn project_render_state(&self, cx: &gpui::App) -> Option<ProjectRenderState> {
        if !self.project.enabled {
            return None;
        }
        let clips = self.project_timeline_clips();
        Some(ProjectRenderState {
            library: self.project.library.clone(),
            ready_sources: self
                .project
                .library
                .files()
                .iter()
                .filter(|file| self.source_metadata.metadata_for(&file.id).is_some())
                .map(|file| file.id.clone())
                .collect(),
            timeline: super::project_timeline::ProjectTimelineState {
                scheme: super::m3::scheme(self.appearance.color_theme, cx),
                cleanup: self.cleanup_view(),
                assistant: self.assistant(),
                clips,
                tracks: self.project.tracks.clone(),
                files: self.file_queue.files().to_vec(),
                selected: self.file_queue.selected_file_id().map(str::to_string),
                selection: self.selected_project_clip_ids(),
                marquee: self.preview_ui.timeline_marquee,
                duration: self.project_duration(),
                view: self.project_timeline_view(),
                current: self.displayed_project_time(),
                enabled: !self.is_processing,
                snap: self.preview_ui.timeline_snap,
                smart_guides: self.preview_ui.timeline_smart_guides,
                // A drag can end outside the timeline, so only an active one shows guides.
                guides: if cx.has_active_drag() {
                    self.preview_ui.timeline_guides.clone()
                } else {
                    Vec::new()
                },
                preview_axis_enabled: self.preview_ui.preview_axis_enabled,
                preview_axis_time: self.preview_ui.playback.hover,
                menu: self.popup_menu.open.clone(),
                tooltip_visible_id: self.tooltip_ui.visible_id.clone(),
                frame_rate: self.project_frame_rate(),
                missing: self.project.missing.clone(),
                ruler_width: self
                    .preview_ui
                    .timeline_track_bounds
                    .map(|bounds| bounds.size.width.as_f32()),
            },
        })
    }

    /// The rate timecodes count frames in: that of the first picture on the timeline.
    pub(super) fn project_frame_rate(&self) -> f64 {
        self.project
            .clips
            .iter()
            .filter(|clip| clip.kind == SourceKind::Video)
            .find_map(|clip| self.source_metadata.metadata_for(&clip.id)?.frame_rate)
            .filter(|rate| rate.is_finite() && *rate >= 1.0)
            .unwrap_or(super::labels::DEFAULT_FRAME_RATE)
    }

    pub(super) fn select_project_clip(&mut self, id: &str) -> bool {
        if !self.focus_project_clip(id) {
            return false;
        }
        self.project.clip_selection.clear();
        true
    }

    pub(super) fn focus_project_clip(&mut self, id: &str) -> bool {
        if self.is_processing || !self.file_queue.select_existing_file(id) {
            return false;
        }
        self.apply_pending_settings_for_clip(id);
        let audio = self
            .project
            .clips
            .iter()
            .any(|clip| clip.id == id && clip.kind == SourceKind::Audio);
        self.workspace_ui.tool = if audio { 2 } else { 1 };
        true
    }

    pub(super) fn project_output_metadata(&self) -> Option<SourceMetadata> {
        let placement = self
            .project
            .clips
            .iter()
            .find(|clip| clip.kind != SourceKind::Audio)
            .or_else(|| self.project.clips.first())?;
        let mut metadata = self.source_metadata.metadata_for(&placement.id)?.clone();
        metadata.duration = Some(format!("{:.3}", self.project_duration()));
        if placement.kind == SourceKind::Image {
            metadata.media_kind = Some(SourceKind::Video);
        }
        Some(metadata)
    }

    pub(super) fn select_library_source(&mut self, id: &str) -> bool {
        if self.project.enabled {
            self.project.library.select_existing_file(id)
        } else {
            self.select_workspace_file(id)
        }
    }

    pub(super) fn project_config(&self) -> Option<scissors_core::types::ConversionConfig> {
        self.file_queue.selected_file()?;
        let mut config = core_config_from_gpui(&self.project.output);
        config.timeline_sources = self.project_sources();
        config.start_time = None;
        config.end_time = Some(format!("{:.3}", self.project_duration()));
        config.cut_segments.clear();
        config.crop = None;
        config.overlay = None;
        config.rotation = "0".to_string();
        config.flip_horizontal = false;
        config.flip_vertical = false;
        config.selected_audio_tracks.clear();
        config.external_audio_tracks.clear();
        config.video_filters = scissors_core::types::VideoFiltersConfig::default();
        config.audio_filters = scissors_core::types::AudioFiltersConfig::default();
        config.processing_mode = "reencode".to_string();
        Some(config)
    }

    pub(super) fn add_library_clip(&mut self, source_id: &str) -> bool {
        self.insert_library_clip(source_id, None, None)
    }

    pub(super) fn add_library_clip_at(&mut self, source_id: &str, offset_millis: u64) -> bool {
        self.insert_library_clip(source_id, Some(offset_millis), None)
    }

    /// Adds a clip on `track`, or on the default track when `track` holds the other kind.
    pub(super) fn add_library_clip_on_track(
        &mut self,
        source_id: &str,
        offset_millis: u64,
        track: usize,
    ) -> bool {
        self.insert_library_clip(source_id, Some(offset_millis), Some(track))
    }

    fn insert_library_clip(
        &mut self,
        source_id: &str,
        offset_millis: Option<u64>,
        track: Option<usize>,
    ) -> bool {
        let initialize = self.project.clips.is_empty()
            || (self
                .source_metadata
                .metadata_for(source_id)
                .is_some_and(|metadata| metadata.source_kind() != SourceKind::Audio)
                && self
                    .project
                    .clips
                    .iter()
                    .all(|clip| clip.kind == SourceKind::Audio));
        if !self
            .timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Insert {
                source: source_id,
                offset: offset_millis,
                track,
            })
        {
            return false;
        }
        if initialize
            && let Some(mut metadata) = self.source_metadata.metadata_for(source_id).cloned()
        {
            if metadata.source_kind() == SourceKind::Image {
                metadata.media_kind = Some(SourceKind::Video);
            }
            initialize_output_config(&mut self.project.output, Some(&metadata));
            if self.project.output_name.is_empty() {
                self.project.output_name = "Untitled project".to_string();
            }
        }
        self.zoom_to_first_project_clip();
        true
    }

    pub(super) fn remove_library_source(&mut self, id: &str) -> bool {
        if self.is_processing {
            return false;
        }
        // Instances keep their own path and metadata when a library entry is removed.
        let removed = self.project.library.remove_file(id).is_some();
        if removed {
            self.media_assets.thumbnails.remove(id);
        }
        removed
    }

    #[cfg(test)]
    pub(super) fn remove_project_clip(&mut self, id: &str) -> bool {
        self.remove_project_clips(&[id])
    }

    pub(super) fn remove_project_clips(&mut self, ids: &[&str]) -> bool {
        if ids.is_empty()
            || !self
                .timeline_editor()
                .apply(super::timeline_edit::TimelineEdit::Remove(ids))
        {
            return false;
        }
        self.project.clip_selection.clear();
        for &id in ids {
            if self.file_queue.file_by_id(id).is_none() {
                self.media_assets.thumbnails.remove(id);
                self.conversion_events.remove_logs(id);
            }
        }
        true
    }

    pub(super) fn split_project_clip_at_playhead(&mut self) -> bool {
        self.timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Split)
    }

    /// Cuts the clip under the playhead on the selected clip's track, removing the part
    /// before the playhead (`leading`) or after it. The rest of the clip stays in place.
    pub(super) fn cut_project_track_at_playhead(&mut self, leading: bool) -> bool {
        if !self
            .timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Cut { leading })
        {
            return false;
        }
        // Reconciliation can move the remaining clip when primary-track snapping is on.
        if leading
            && let Some(clip) = self
                .project
                .clips
                .iter()
                .find(|clip| Some(clip.id.as_str()) == self.file_queue.selected_file_id())
        {
            let start = std::time::Duration::from_millis(clip.offset_millis).as_secs_f64();
            self.follow_leading_cut(start);
        } else {
            self.reveal_project_playhead();
        }
        true
    }

    /// Sources in composition order: audio and lower video tracks first, so higher video
    /// tracks draw over them.
    pub(super) fn project_sources(&self) -> Vec<scissors_core::types::TimelineSource> {
        let mut clips = self.project_timeline_clips();
        clips.sort_by_key(|(placement, _)| {
            (placement.kind != SourceKind::Audio).then_some(placement.track)
        });
        clips.into_iter().map(|(_, source)| source).collect()
    }

    /// Each clip with enough metadata to render, in clip order.
    pub(super) fn project_timeline_clips(
        &self,
    ) -> Vec<(ClipPlacement, scissors_core::types::TimelineSource)> {
        super::timeline_edit::sources(
            &self.project.clips,
            &self.project.tracks,
            &self.file_queue,
            &self.source_metadata,
        )
    }

    pub(super) fn project_duration(&self) -> f64 {
        scissors_core::project_timeline::duration_seconds(&self.project_sources())
    }

    #[cfg(test)]
    pub(super) fn trim_project_clip(
        &mut self,
        id: &str,
        leading: bool,
        project_time: f64,
        initial_start: f64,
        initial_offset: u64,
    ) -> bool {
        self.timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Trim {
                id,
                leading,
                time: project_time,
                initial_start,
                initial_offset,
            })
    }

    pub(super) fn set_project_clip_speed(&mut self, id: &str, speed: f64) -> bool {
        self.timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Speed { id, speed })
    }

    /// A discrete move; pointer gestures use `TimelineEditor::gesture`.
    #[cfg(test)]
    pub(super) fn move_project_clip(&mut self, id: &str, offset_millis: u64) -> bool {
        self.timeline_editor()
            .apply(super::timeline_edit::TimelineEdit::Move {
                id,
                offset: offset_millis,
            })
    }
}

#[cfg(test)]
pub(in crate::app) mod tests {
    use super::*;
    use crate::app::*;

    pub(in crate::app) fn project() -> ScissorsRoot {
        let mut root = ScissorsRoot::new();
        root.project.enabled = true;
        // Most edit tests exercise free placement; gap closing and smart guide tests opt in.
        root.preview_ui.timeline_snap = false;
        root.preview_ui.timeline_smart_guides = false;
        root.project
            .library
            .add_file(FileItem::from_path("source", "/tmp/example.mp4", 1));
        root.source_metadata.mark_ready(
            "source",
            SourceMetadata {
                media_kind: Some(SourceKind::Video),
                duration: Some("10".to_string()),
                width: Some(320),
                height: Some(180),
                audio_tracks: vec![crate::settings::AudioTrack {
                    index: 1,
                    codec: "aac".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        root
    }

    #[test]
    fn hover_axis_split_preserves_edit_playhead() {
        let mut root = project();
        root.add_library_clip("source");
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 10.0, None, None);
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.2);
        root.preview_ui.playback.hover = Some(6.0);
        assert!(root.split_project_clip_at_playhead());
        assert_eq!(root.project.clips.len(), 2);
        assert_eq!(root.project_sources()[1].offset_millis, 6_000);
        assert!((root.displayed_project_time() - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn splitting_preserves_trim_speed_settings_and_project_duration() {
        let mut root = project();
        root.add_library_clip("source");
        let id = root.project.clips[0].id.clone();
        root.move_project_clip(&id, 3_000);
        root.set_project_clip_speed(&id, 2.0);
        root.update_selected_config(|config| {
            config.start_time = Some(format_time(2.0));
            config.audio_volume = 25;
            config.cut_segments = vec![crate::settings::CutSegment {
                start_time: format_time(4.0),
                end_time: format_time(6.0),
            }];
            true
        });
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 6.0, None, None);
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.75);
        let duration = root.project_duration();
        assert!(root.split_project_clip_at_playhead());
        assert_eq!(root.project.clips.len(), 2);
        let sources = root.project_sources();
        assert_eq!(sources[0].config.end_time.as_deref(), Some("00:00:07.000"));
        assert_eq!(
            sources[1].config.start_time.as_deref(),
            Some("00:00:07.000")
        );
        assert_eq!(sources[1].offset_millis, 4_500);
        assert!((sources[1].config.audio_volume - 25.0).abs() < f64::EPSILON);
        assert!((sources[1].speed - 2.0).abs() < f64::EPSILON);
        assert_eq!(root.project.clips[1].source_id, "source");
        assert!((root.project_duration() - duration).abs() < 0.001);
        assert!(!root.split_project_clip_at_playhead());
    }

    #[test]
    fn splitting_ignores_boundaries_gaps_and_processing() {
        let mut root = project();
        root.add_library_clip_at("source", 2_000);
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 12.0, None, None);
        for time in [0.0, 1.0, 2.0, 12.0] {
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(time / 12.0);
            assert!(!root.split_project_clip_at_playhead());
        }
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.5);
        root.is_processing = true;
        assert!(!root.split_project_clip_at_playhead());
        assert_eq!(root.project.clips.len(), 1);
    }

    #[test]
    fn cutting_to_beginning_and_end_trims_the_clip_under_the_playhead_on_the_track() {
        let mut root = project();
        root.add_library_clip("source");
        root.add_library_clip("source");
        let first = root.project.clips[0].id.clone();
        let second = root.project.clips[1].id.clone();
        root.set_project_clip_speed(&second, 2.0);
        // Select the first clip: the cut still applies to whichever clip on its track is
        // under the playhead.
        root.select_project_clip(&first);
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.6);
        assert!(root.cut_project_track_at_playhead(true));
        assert_eq!(root.file_queue.selected_file_id(), Some(second.as_str()));
        assert_eq!(root.project.clips[1].offset_millis, 12_000);
        let config = &root.file_queue.file_by_id(&second).unwrap().config;
        assert_eq!(config.start_time.as_deref(), Some("00:00:04.000"));

        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.25);
        assert!(root.cut_project_track_at_playhead(false));
        assert_eq!(root.file_queue.selected_file_id(), Some(first.as_str()));
        assert_eq!(root.project.clips[0].offset_millis, 0);
        let config = &root.file_queue.file_by_id(&first).unwrap().config;
        assert_eq!(config.end_time.as_deref(), Some("00:00:05.000"));
        assert_eq!(config.start_time, None);
        assert!(root.undo_timeline_edit());
        assert!(root.undo_timeline_edit());
        assert!((root.project_duration() - 15.0).abs() < f64::EPSILON);
    }

    #[test]
    fn cutting_to_beginning_keeps_playhead_at_remaining_clip_start() {
        for snap in [false, true] {
            let mut root = project();
            root.preview_ui.timeline_snap = snap;
            root.add_library_clip("source");
            root.add_library_clip("source");
            *root.preview_ui.playback.test_clock_mut() =
                preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(0.6);

            assert!(root.cut_project_track_at_playhead(true));

            let expected = if snap { 10.0 } else { 12.0 };
            assert_eq!(
                root.project.clips[1].offset_millis,
                if snap { 10_000 } else { 12_000 }
            );
            assert!((root.displayed_project_time() - expected).abs() < 0.001);
        }
    }

    #[test]
    fn cutting_a_track_ignores_boundaries_locked_tracks_and_processing() {
        let mut root = project();
        root.add_library_clip_at("source", 2_000);
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 12.0, None, None);
        for time in [0.0, 1.0, 2.0, 12.0] {
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(time / 12.0);
            assert!(!root.cut_project_track_at_playhead(true));
            assert!(!root.cut_project_track_at_playhead(false));
        }
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_once_to_percent(0.5);
        root.project.tracks[0].locked = true;
        assert!(!root.cut_project_track_at_playhead(true));
        root.project.tracks[0].locked = false;
        root.is_processing = true;
        assert!(!root.cut_project_track_at_playhead(false));
        root.is_processing = false;
        assert!(root.cut_project_track_at_playhead(false));
    }

    #[test]
    fn library_selection_does_not_switch_or_create_timeline_instances() {
        let mut root = project();
        assert!(root.select_library_source("source"));
        assert!(root.file_queue.files().is_empty());
        assert!(root.add_library_clip("source"));
        let selected = root.file_queue.selected_file_id().unwrap().to_string();
        assert!(root.select_library_source("source"));
        assert_eq!(root.file_queue.selected_file_id(), Some(selected.as_str()));
    }

    #[test]
    fn repeated_sources_append_and_own_independent_properties() {
        let mut root = project();
        assert!(root.add_library_clip("source"));
        assert!(root.add_library_clip("source"));
        let first = root.project.clips[0].id.clone();
        let second = root.project.clips[1].id.clone();
        assert_ne!(first, second);
        assert_eq!(root.project.clips[1].offset_millis, 10_000);
        root.update_selected_config(|config| {
            config.audio_volume = 25;
            true
        });
        assert_eq!(
            root.file_queue
                .file_by_id(&first)
                .unwrap()
                .config
                .audio_volume,
            100
        );
        assert_eq!(
            root.file_queue
                .file_by_id(&second)
                .unwrap()
                .config
                .audio_volume,
            25
        );
        assert_eq!(
            root.project
                .library
                .file_by_id("source")
                .unwrap()
                .config
                .audio_volume,
            100
        );
        assert!(root.move_project_clip(&second, 15_000));
        assert!((root.project_duration() - 25.0).abs() < f64::EPSILON);
        assert_eq!(root.project.clips[0].offset_millis, 0);
    }

    #[test]
    fn speed_is_independent_and_changes_project_preview_and_export() {
        let mut root = project();
        root.add_library_clip("source");
        root.add_library_clip("source");
        let first = root.project.clips[0].id.clone();
        let second = root.project.clips[1].id.clone();
        assert!(root.set_project_clip_speed(&second, 0.5));
        assert!((root.project_sources()[0].speed - 1.0).abs() < f64::EPSILON);
        assert!((root.project_sources()[1].speed - 0.5).abs() < f64::EPSILON);
        assert!((root.project_duration() - 30.0).abs() < f64::EPSILON);
        assert!(
            (root.project_config().unwrap().timeline_sources[1].speed - 0.5).abs() < f64::EPSILON
        );
        assert!(root.set_project_clip_speed(&second, 20.0));
        assert!((root.project_duration() - 10.5).abs() < f64::EPSILON);
        assert!(!root.set_project_clip_speed(&first, 20.1));
        assert!(!root.set_project_clip_speed(&first, f64::NAN));
        root.is_processing = true;
        assert!(!root.set_project_clip_speed(&first, 2.0));
    }

    #[test]
    fn trimming_a_fast_track_uses_source_time_and_keeps_its_trailing_edge() {
        let mut root = project();
        root.add_library_clip("source");
        let id = root.project.clips[0].id.clone();
        root.set_project_clip_speed(&id, 2.0);
        assert!(root.trim_project_clip(&id, true, 1.0, 0.0, 0));
        assert_eq!(root.project.clips[0].offset_millis, 1_000);
        assert_eq!(
            root.file_queue
                .file_by_id(&id)
                .unwrap()
                .config
                .start_time
                .as_deref(),
            Some("00:00:02.000")
        );
        assert!((root.project_duration() - 5.0).abs() < f64::EPSILON);
        assert!(root.trim_project_clip(&id, false, 4.0, 2.0, 1_000));
        assert!((root.project_duration() - 4.0).abs() < f64::EPSILON);
    }

    #[test]
    fn removing_library_source_preserves_instances() {
        let mut root = project();
        root.add_library_clip("source");
        assert!(root.remove_library_source("source"));
        assert_eq!(root.project_sources().len(), 1);
        assert!(root.remove_project_clip(&root.project.clips[0].id.clone()));
        assert!(root.project_sources().is_empty());
    }

    #[test]
    fn project_export_is_one_job_and_keeps_clip_settings() {
        let mut root = project();
        root.default_output_directory = Some(PathBuf::from("/tmp"));
        root.add_library_clip("source");
        root.add_library_clip("source");
        let before = root.file_queue.files().to_vec();
        root.update_config(&EditTarget::Project, |config| {
            config.container = "mkv".to_string();
            true
        });
        assert_eq!(&root.file_queue.files()[..2], &before);
        let tasks = root.prepare_project_export();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].config.timeline_sources.len(), 2);
        assert_eq!(tasks[0].config.container, "mkv");
        assert_eq!(&root.file_queue.files()[..2], &before);
        assert_eq!(
            root.file_queue.selected_file_id(),
            Some(before[1].id.as_str())
        );
    }

    #[test]
    fn app_starts_with_one_empty_project() {
        let root = ScissorsRoot::new();
        assert!(root.project.enabled);
        assert!(root.project.clips.is_empty());
        assert!(root.project.library.files().is_empty());
    }

    #[test]
    fn pending_files_cannot_be_exported_as_a_batch() {
        let mut root = ScissorsRoot::new();
        root.default_output_directory = Some(PathBuf::from("/tmp"));
        root.file_queue
            .add_file(FileItem::from_path("one", "/tmp/one.mp4", 0));
        root.file_queue
            .add_file(FileItem::from_path("two", "/tmp/two.mp4", 0));
        assert!(root.prepare_project_export().is_empty());
        assert!(
            root.file_queue
                .files()
                .iter()
                .all(|file| file.status == FileStatus::Idle)
        );
    }

    #[test]
    fn exporting_blocks_another_export_and_project_replacement() {
        let mut root = project();
        root.default_output_directory = Some(PathBuf::from("/tmp"));
        root.add_library_clip("source");
        let tasks = root.prepare_project_export();
        assert_eq!(tasks.len(), 1);
        root.is_processing = true;
        assert!(root.prepare_project_export().is_empty());
        assert!(
            root.replace_project(
                PathBuf::from("/tmp/other.scissors"),
                super::super::project_file::ProjectFile::default(),
            )
            .is_none()
        );
        assert_eq!(root.project.clips.len(), 1);
        root.apply_conversion_event(ConversionEvent::completed(
            "project-export",
            "/tmp/result.mp4",
        ));
        assert!(!root.is_processing);
        assert_eq!(root.prepare_project_export().len(), 1);
        assert_eq!(
            root.file_queue
                .files()
                .iter()
                .filter(|file| file.id == "project-export")
                .count(),
            1
        );
    }

    #[test]
    fn fixture_has_reusable_sources_and_consecutive_video() {
        let mut root = ScissorsRoot::new();
        root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
        assert_eq!(root.project.library.files().len(), 2);
        assert_eq!(root.project.clips.len(), 4);
        assert_eq!(root.project.tracks.len(), 4);
        assert!(!root.project.history.can_undo());
        assert!(root.project.clips[1].offset_millis > 0);
        assert_eq!(
            root.project.clips[0].source_id,
            root.project.clips[1].source_id
        );
    }
    #[test]
    fn project_workspace_renders_while_root_is_being_updated() {
        let mut app = gpui::TestAppContext::single();
        let (_, cx) = app.add_window_view(|_, _| {
            let mut root = project();
            root.active_view = ActiveView::Workspace;
            root
        });
        cx.update(|window, cx| window.draw(cx).clear());
    }
    #[test]
    fn leading_trim_moves_only_its_clip_and_keeps_the_trailing_edge() {
        let mut root = project();
        root.add_library_clip("source");
        root.add_library_clip("source");
        let id = root.project.clips[1].id.clone();
        assert!(root.trim_project_clip(&id, true, 12.0, 0.0, 10_000));
        assert_eq!(root.project.clips[1].offset_millis, 12_000);
        assert_eq!(
            root.file_queue
                .file_by_id(&id)
                .unwrap()
                .config
                .start_time
                .as_deref(),
            Some("00:00:02.000")
        );
        assert!((root.project_duration() - 20.0).abs() < f64::EPSILON);
        assert_eq!(root.project.clips[0].offset_millis, 0);
    }
}

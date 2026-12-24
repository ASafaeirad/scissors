//! Saving and opening projects.
//!
//! A project file stores the library, every timeline clip with its own settings, and the
//! project output and playhead as versioned JSON. Media are referenced by path, not copied.
//! Metadata and thumbnails are probed again on open, so a moved or deleted source shows up as
//! an error clip.
use super::cleanup::{Cleanup, SavedCleanup};
use super::livestream::{Livestream, SavedLivestream};
use super::project::{ClipPlacement, ClipState, Project};
use super::project_tracks::{Track, TrackKind, Tracks};
use super::workspace::LIBRARY_TOOL;
use super::*;
use crate::app_persistence::write_bytes_atomically;
use futures_util::future::{FutureExt, Shared};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

pub(super) const PROJECT_FILE_EXTENSION: &str = "scissors";
const PROJECT_FILE_VERSION: u32 = 1;
const MAX_PROJECT_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PROJECT_ITEMS: usize = 10_000;
const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(2);
const AUTOSAVE_RETRY_INTERVAL: Duration = Duration::from_secs(10);
const RECOVERY_FILE: &str = "untitled-project.scissors";
const LAST_PROJECT_FILE: &str = "last-project";
const LEGACY_LAST_PROJECT_FILE: &str = "last-project.json";
const UNTITLED_PROJECT: &str = "Untitled project";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ProjectFile {
    version: u32,
    output_name: String,
    output: ConversionConfig,
    sources: Vec<SavedSource>,
    clips: Vec<SavedClip>,
    /// Absent in files saved before tracks existed.
    tracks: Vec<SavedTrack>,
    selected_clip: Option<usize>,
    playhead_millis: u64,
    timeline_controls: SavedTimelineControls,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleanup: Option<SavedCleanup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    livestream: Option<SavedLivestream>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedTimelineControls {
    snap: bool,
    smart_guides: bool,
    preview_axis: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    zoom_span_seconds: Option<f64>,
}

impl Default for SavedTimelineControls {
    fn default() -> Self {
        Self {
            snap: true,
            smart_guides: true,
            preview_axis: false,
            zoom_span_seconds: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedTrack {
    kind: SavedTrackKind,
    hidden: bool,
    muted: bool,
    locked: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedTrackKind {
    #[default]
    Video,
    Audio,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedSource {
    path: PathBuf,
    config: ConversionConfig,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedClip {
    /// Index into `sources`. `None` when the library entry was removed after placing the clip.
    source: Option<usize>,
    path: PathBuf,
    kind: SavedKind,
    /// Index into `tracks`. Clips without a valid track go on the first track of their kind.
    track: Option<usize>,
    offset_millis: u64,
    muted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    unlinked: Option<SavedUnlinkedAudio>,
    speed: f64,
    #[serde(skip_serializing_if = "is_zero")]
    fade_in_millis: u64,
    #[serde(skip_serializing_if = "is_zero")]
    fade_out_millis: u64,
    output_name: String,
    config: ConversionConfig,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "Serde passes skipped fields by reference."
)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct SavedUnlinkedAudio {
    /// Index into `clips`. `None` when the sound clip was deleted.
    clip: Option<usize>,
    added_track: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum SavedKind {
    #[default]
    Video,
    Audio,
    Image,
}

impl From<SourceKind> for SavedKind {
    fn from(kind: SourceKind) -> Self {
        match kind {
            SourceKind::Video => Self::Video,
            SourceKind::Audio => Self::Audio,
            SourceKind::Image => Self::Image,
        }
    }
}

impl From<SavedKind> for SourceKind {
    fn from(kind: SavedKind) -> Self {
        match kind {
            SavedKind::Video => Self::Video,
            SavedKind::Audio => Self::Audio,
            SavedKind::Image => Self::Image,
        }
    }
}

#[derive(Debug, Error)]
pub(super) enum ProjectFileError {
    #[error("Couldn't read or write the project file: {0}")]
    Io(#[from] std::io::Error),
    #[error("This isn't a valid Scissors project file.")]
    Parse(#[from] serde_json::Error),
    #[error("This project was saved by a newer version of Scissors.")]
    UnsupportedVersion,
    #[error("This project file is too large to open.")]
    TooLarge,
    #[error("This project file is damaged: {0}")]
    Invalid(&'static str),
}

/// A project file turned back into runtime state, with fresh ids.
pub(super) struct RestoredProject {
    pub(super) library: FileQueue,
    pub(super) clips: Vec<ClipState>,
    pub(super) tracks: Tracks,
    pub(super) output: ConversionConfig,
    pub(super) output_name: String,
    pub(super) selected: Option<String>,
    cleanup: Cleanup,
    livestream: Livestream,
}

impl ProjectFile {
    pub(super) fn capture(project: &Project, instances: &FileQueue) -> Self {
        let library = project.library.files();
        let source_indices: HashMap<_, _> = library
            .iter()
            .enumerate()
            .map(|(index, source)| (source.id.as_str(), index))
            .collect();
        let clip_indices: HashMap<_, _> = project
            .clips
            .with_instances(instances)
            .enumerate()
            .map(|(index, (clip, _))| (clip.id.as_str(), index))
            .collect();
        let clips = project
            .clips
            .with_instances(instances)
            .map(|(clip, file)| SavedClip {
                source: source_indices.get(clip.source_id.as_str()).copied(),
                path: PathBuf::from(&file.path),
                kind: clip.kind.into(),
                track: Some(clip.track),
                offset_millis: clip.offset_millis,
                muted: clip.muted,
                unlinked: clip.unlinked.as_ref().map(|link| SavedUnlinkedAudio {
                    clip: clip_indices.get(link.clip.as_str()).copied(),
                    added_track: link.added_track,
                }),
                speed: clip.speed,
                fade_in_millis: clip.fades.0,
                fade_out_millis: clip.fades.1,
                output_name: file.output_name.clone(),
                config: file.config.clone(),
            })
            .collect();
        let selected_clip = instances.selected_file_id().and_then(|selected| {
            project
                .clips
                .with_instances(instances)
                .position(|(clip, _)| clip.id == selected)
        });
        Self {
            version: PROJECT_FILE_VERSION,
            output_name: project.output_name.clone(),
            output: project.output.clone(),
            sources: library
                .iter()
                .map(|source| SavedSource {
                    path: PathBuf::from(&source.path),
                    config: source.config.clone(),
                })
                .collect(),
            clips,
            tracks: project
                .tracks
                .iter()
                .map(|track| SavedTrack {
                    kind: match track.kind {
                        TrackKind::Video => SavedTrackKind::Video,
                        TrackKind::Audio => SavedTrackKind::Audio,
                    },
                    hidden: track.hidden,
                    muted: track.muted,
                    locked: track.locked,
                })
                .collect(),
            selected_clip,
            playhead_millis: 0,
            timeline_controls: SavedTimelineControls::default(),
            cleanup: project.cleanup.saved_cleanup(
                project
                    .clips
                    .with_instances(instances)
                    .map(|(clip, _)| clip),
            ),
            livestream: project.livestream.saved(
                project
                    .clips
                    .with_instances(instances)
                    .map(|(clip, _)| clip),
            ),
        }
    }

    pub(super) const fn is_empty(&self) -> bool {
        self.sources.is_empty() && self.clips.is_empty()
    }

    pub(super) fn restore(self, mut next_id: impl FnMut() -> String) -> RestoredProject {
        let mut library = FileQueue::new();
        let mut source_ids = Vec::with_capacity(self.sources.len());
        for source in self.sources {
            let mut file = FileItem::from_os_path(next_id(), &source.path);
            file.config = source.config;
            source_ids.push(file.id.clone());
            library.add_file(file);
        }

        let tracks = Tracks::from_saved(
            self.tracks
                .iter()
                .map(|track| Track {
                    kind: match track.kind {
                        SavedTrackKind::Video => TrackKind::Video,
                        SavedTrackKind::Audio => TrackKind::Audio,
                    },
                    hidden: track.hidden,
                    muted: track.muted,
                    locked: track.locked,
                })
                .collect(),
        );
        let mut clips: Vec<ClipState> = Vec::with_capacity(self.clips.len());
        let unlinked: Vec<_> = self.clips.iter().map(|clip| clip.unlinked).collect();
        for clip in self.clips {
            let kind = SourceKind::from(clip.kind);
            let track_kind = TrackKind::of(kind);
            let track = clip
                .track
                .filter(|&index| {
                    tracks
                        .get(index)
                        .is_some_and(|track| track.kind == track_kind)
                })
                .or_else(|| tracks.iter().position(|track| track.kind == track_kind))
                .unwrap_or_default();
            let mut file = FileItem::from_os_path(next_id(), &clip.path);
            file.output_name = clip.output_name;
            file.config = clip.config;
            let placement = ClipPlacement {
                id: file.id.clone(),
                // A removed library entry leaves no source to point at; an empty id never matches.
                source_id: clip
                    .source
                    .and_then(|index| source_ids.get(index).cloned())
                    .unwrap_or_default(),
                offset_millis: clip.offset_millis,
                kind,
                track,
                muted: clip.muted,
                unlinked: None,
                speed: clip.speed,
                fades: (clip.fade_in_millis, clip.fade_out_millis),
            };
            clips.push(ClipState {
                placement,
                instance: file,
                metadata: None,
            });
        }

        // Sound clips can come after their video clip, so link once every clip has its id.
        for (index, link) in unlinked.into_iter().enumerate() {
            clips[index].placement.unlinked =
                link.map(|link| super::timeline_edit::UnlinkedAudio {
                    // An empty id never matches, like a deleted sound clip.
                    clip: link
                        .clip
                        .and_then(|clip| clips.get(clip))
                        .map(|clip| clip.placement.id.clone())
                        .unwrap_or_default(),
                    added_track: link.added_track,
                });
        }

        let selected = self
            .selected_clip
            .and_then(|index| clips.get(index))
            .or_else(|| clips.last())
            .map(|clip| clip.placement.id.clone());
        RestoredProject {
            cleanup: self
                .cleanup
                .and_then(|cleanup| cleanup.restore(&clips))
                .unwrap_or_default(),
            livestream: self
                .livestream
                .and_then(|livestream| livestream.restore(&clips))
                .unwrap_or_default(),
            library,
            clips,
            tracks,
            output: self.output,
            output_name: self.output_name,
            selected,
        }
    }

    fn validate(&self) -> Result<(), ProjectFileError> {
        if self.version == 0 {
            return Err(ProjectFileError::Invalid("missing version"));
        }
        if self.version > PROJECT_FILE_VERSION {
            return Err(ProjectFileError::UnsupportedVersion);
        }
        if self.sources.len() > MAX_PROJECT_ITEMS
            || self.clips.len() > MAX_PROJECT_ITEMS
            || self.tracks.len() > MAX_PROJECT_ITEMS
        {
            return Err(ProjectFileError::TooLarge);
        }
        let paths = self
            .sources
            .iter()
            .map(|source| &source.path)
            .chain(self.clips.iter().map(|clip| &clip.path));
        if paths.into_iter().any(|path| path.as_os_str().is_empty()) {
            return Err(ProjectFileError::Invalid("a media path is missing"));
        }
        if self
            .clips
            .iter()
            .any(|clip| !clip.speed.is_finite() || !(0.5..=20.0).contains(&clip.speed))
        {
            return Err(ProjectFileError::Invalid("a clip speed is out of range"));
        }
        Ok(())
    }

    pub(super) fn write(&self, path: &Path) -> Result<(), ProjectFileError> {
        self.validate()?;
        // Avoid spending most of the file size budget on whitespace around word timestamps.
        let json = if self.cleanup.is_some() || self.livestream.is_some() {
            serde_json::to_vec(self)?
        } else {
            serde_json::to_vec_pretty(self)?
        };
        if json.len() as u64 > MAX_PROJECT_FILE_BYTES {
            return Err(ProjectFileError::TooLarge);
        }
        write_bytes_atomically(path, &json)?;
        Ok(())
    }

    pub(super) fn read(path: &Path) -> Result<Self, ProjectFileError> {
        if std::fs::metadata(path)?.len() > MAX_PROJECT_FILE_BYTES {
            return Err(ProjectFileError::TooLarge);
        }
        let file: Self = serde_json::from_slice(&std::fs::read(path)?)?;
        file.validate()?;
        Ok(file)
    }
}

/// Adds the project extension unless the user already typed it.
pub(super) fn with_project_extension(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(PROJECT_FILE_EXTENSION))
    {
        path
    } else {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(PROJECT_FILE_EXTENSION);
        path.with_file_name(name)
    }
}

type ProjectWriteTask = Shared<gpui::Task<Result<Option<String>, String>>>;

#[derive(Clone)]
struct ProjectWrite {
    snapshot: Arc<ProjectFile>,
    task: ProjectWriteTask,
    named_path: Option<PathBuf>,
}

/// What replaces the current project once the user agrees to discard its changes.
pub(super) enum ProjectReplacement {
    Open(PathBuf, Box<ProjectFile>),
    New,
}

#[derive(Default, PartialEq, Eq)]
enum ProjectTransition {
    #[default]
    Idle,
    Prompting,
    Flushing,
}

#[derive(Default)]
pub(super) struct ProjectAutosave {
    enabled: bool,
    scheduled: bool,
    transition: ProjectTransition,
    write: Option<ProjectWrite>,
    failed: bool,
}

fn project_note(media: usize, unsaved: bool) -> String {
    if media == 0 {
        return "No media yet".to_string();
    }
    format!(
        "{media} media {}, {}",
        if media == 1 { "file" } else { "files" },
        if unsaved { "not saved" } else { "saved" }
    )
}

/// What the project header shows.
pub(super) struct ProjectHeaderProps {
    pub(super) title: SharedString,
    pub(super) error: Option<SharedString>,
    /// `7 media files, saved`.
    pub(super) note: String,
}

impl ScissorsRoot {
    pub(super) fn project_header_props(&self) -> ProjectHeaderProps {
        ProjectHeaderProps {
            title: self
                .project
                .path
                .as_deref()
                .and_then(Path::file_stem)
                .map_or_else(
                    || UNTITLED_PROJECT.into(),
                    |stem| stem.to_string_lossy().into_owned().into(),
                ),
            error: self.project.error.clone().map(Into::into),
            note: project_note(
                self.project.library.files().len(),
                self.project_has_unsaved_changes(),
            ),
        }
    }

    pub(super) fn project_snapshot(&self) -> ProjectFile {
        let mut file = ProjectFile::capture(&self.project, &self.file_queue);
        if self.project.livestream.open
            && let Some(live) = file.livestream.as_mut()
        {
            live.set_review_time(self.livestream_time());
        }
        file.playhead_millis =
            crate::numeric::rounded_f64_to_u64(self.project_playhead_seconds() * 1000.0);
        file.timeline_controls = SavedTimelineControls {
            snap: self.preview_ui.timeline_snap,
            smart_guides: self.preview_ui.timeline_smart_guides,
            preview_axis: self.preview_ui.preview_axis_enabled,
            zoom_span_seconds: self
                .preview_ui
                .project_timeline_view
                .filter(|_| self.preview_ui.timeline_zoom_set)
                .map(super::project_timeline::TimelineView::span)
                .filter(|span| span.is_finite() && *span > 0.0),
        };
        file
    }

    #[cfg(test)]
    fn save_project_to(&mut self, path: PathBuf) -> bool {
        let snapshot = self.project_snapshot();
        if snapshot.write(&path).is_err() {
            return false;
        }
        self.project.path = Some(path);
        self.project.saved = Some(Arc::new(snapshot));
        true
    }

    /// True when closing the current project would lose work.
    pub(super) fn project_has_unsaved_changes(&self) -> bool {
        if !self.project.clip_settings.is_empty() {
            return true;
        }
        let current = self.project_snapshot();
        self.project
            .saved
            .as_ref()
            .map_or_else(|| !current.is_empty(), |saved| **saved != current)
    }

    fn project_state_paths(&self, name: &str) -> Option<(PathBuf, Option<PathBuf>)> {
        self.persistence
            .as_ref()
            .map(|persistence| persistence.state_file_paths(name))
    }

    fn remember_project(&mut self) {
        let (Some((record, _)), Some(path)) = (
            self.project_state_paths(LAST_PROJECT_FILE),
            &self.project.path,
        ) else {
            return;
        };
        let result = path
            .to_str()
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "project path is not UTF-8")
            })
            .and_then(|path| write_bytes_atomically(&record, path.as_bytes()));
        if let Err(error) = result {
            self.project
                .error
                .get_or_insert_with(|| format!("Couldn't remember the active project: {error}"));
        }
    }

    fn restore_last_project(&mut self, cx: &mut Context<Self>) -> Result<bool, String> {
        for (name, is_json) in [(LAST_PROJECT_FILE, false), (LEGACY_LAST_PROJECT_FILE, true)] {
            let Some((record, fallback)) = self.project_state_paths(name) else {
                return Ok(false);
            };
            for record in std::iter::once(record).chain(fallback) {
                let contents = match std::fs::read_to_string(record) {
                    Ok(contents) => contents,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        return Err(format!("Couldn't read the last project location: {error}"));
                    }
                };
                let path = if is_json {
                    serde_json::from_str(&contents).map_err(|error| {
                        format!("Couldn't read the last project location: {error}")
                    })?
                } else {
                    PathBuf::from(contents)
                };
                let file = ProjectFile::read(&path).map_err(|error| {
                    format!(
                        "Couldn't reopen the last project ({}): {error}",
                        path.display()
                    )
                })?;
                let opened = self.open_project_file(path, file, cx);
                if opened && is_json {
                    self.remember_project();
                }
                return Ok(opened);
            }
        }
        Ok(false)
    }

    pub(super) const fn project_autosave_enabled(&self) -> bool {
        self.project.autosave.enabled
    }

    pub(super) fn init_project_autosave(&mut self, cx: &mut Context<Self>) {
        self.project.autosave.enabled = true;
        let restored = self.restore_last_project(cx);
        if !matches!(restored, Ok(true))
            && let Some((path, legacy)) = self.project_state_paths(RECOVERY_FILE)
        {
            for path in std::iter::once(path).chain(legacy) {
                match ProjectFile::read(&path) {
                    Ok(file) => {
                        self.open_project_file(path, file, cx);
                        self.project.path = None;
                        break;
                    }
                    Err(ProjectFileError::Io(error))
                        if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        self.project.error =
                            Some(format!("Couldn't recover the untitled project: {error}"));
                        break;
                    }
                }
            }
        }
        if let Err(error) = restored {
            self.project.error.get_or_insert(error);
        }
        if self.project.saved.is_none() {
            self.project.saved = Some(Arc::new(self.project_snapshot()));
        }
        cx.observe_self(Self::schedule_project_autosave).detach();
    }

    fn schedule_project_autosave(&mut self, cx: &mut Context<Self>) {
        let autosave = &self.project.autosave;
        if !self.project.enabled
            || !self.project.clip_settings.is_empty()
            || autosave.scheduled
            || autosave.transition == ProjectTransition::Flushing
            || autosave.write.is_some()
            || self.project.confirm_discard.is_some()
        {
            return;
        }
        if self.project.path.is_none() && self.persistence.is_none() {
            return;
        }

        // Treat notifications as hints. Inspect the persisted state once per batch, so
        // playback, metadata, and other UI updates cannot cause unchanged files to be written.
        let delay = if autosave.failed {
            AUTOSAVE_RETRY_INTERVAL
        } else {
            AUTOSAVE_INTERVAL
        };
        self.project.autosave.scheduled = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let write = this
                .update(cx, |root, cx| {
                    root.project.autosave.scheduled = false;
                    if root.project.autosave.transition == ProjectTransition::Flushing
                        || root.project.confirm_discard.is_some()
                        || !root.project.clip_settings.is_empty()
                    {
                        return None;
                    }
                    root.start_project_write(root.project_snapshot(), None, cx)
                        .ok()
                        .flatten()
                })
                .ok()
                .flatten();
            if let Some(write) = write {
                Self::finish_project_write(&this, cx, write).await;
                this.update(cx, Self::schedule_project_autosave).ok();
            }
        })
        .detach();
    }

    fn start_project_write(
        &mut self,
        snapshot: ProjectFile,
        named_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Result<Option<ProjectWrite>, ()> {
        if let Some(write) = &self.project.autosave.write {
            return Ok(Some(write.clone()));
        }

        let snapshot = Arc::new(snapshot);
        if named_path.is_none()
            && self
                .project
                .saved
                .as_ref()
                .map_or_else(|| snapshot.is_empty(), |saved| saved == &snapshot)
        {
            return Ok(None);
        }

        let (recovery, legacy_recovery) = self
            .project_state_paths(RECOVERY_FILE)
            .map_or((None, None), |(path, legacy)| (Some(path), legacy));
        let Some(path) = named_path
            .clone()
            .or_else(|| self.project.path.clone())
            .or_else(|| recovery.clone())
        else {
            self.project.error = Some("Choose a project file to save your changes.".into());
            cx.notify();
            return Err(());
        };
        let remove_recovery = named_path.is_some() && self.project.path.is_none();
        let written = snapshot.clone();
        let task = cx
            .background_spawn(async move {
                written.write(&path).map_err(|error| error.to_string())?;
                if remove_recovery {
                    let mut warning = None;
                    for recovery in recovery.into_iter().chain(legacy_recovery) {
                        if recovery != path
                            && let Err(error) = std::fs::remove_file(recovery)
                            && error.kind() != std::io::ErrorKind::NotFound
                        {
                            warning = Some(format!(
                                "Project saved, but its recovery draft couldn't be removed: {error}"
                            ));
                        }
                    }
                    return Ok(warning);
                }
                Ok(None)
            })
            .shared();
        let write = ProjectWrite {
            snapshot,
            task,
            named_path,
        };
        self.project.autosave.write = Some(write.clone());
        Ok(Some(write))
    }

    #[expect(
        clippy::future_not_send,
        reason = "GPUI entities are updated on the foreground thread"
    )]
    async fn finish_project_write(
        this: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncApp,
        write: ProjectWrite,
    ) -> bool {
        let result = write.task.await;
        this.update(cx, |root, cx| {
            if root
                .project
                .autosave
                .write
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(&write.snapshot, &active.snapshot))
            {
                root.project.autosave.write = None;
                root.project.autosave.failed = result.is_err();
                match &result {
                    Ok(warning) => {
                        root.project.saved = Some(write.snapshot);
                        root.project.error.clone_from(warning);
                        if let Some(path) = write.named_path {
                            root.project.path = Some(path);
                            root.remember_project();
                        }
                    }
                    Err(error) => root.project.error = Some(error.clone()),
                }
                cx.notify();
            }
        })
        .ok();
        result.is_ok()
    }

    /// Drain an in-flight write before switching paths, then save any newer edits.
    #[expect(
        clippy::future_not_send,
        reason = "GPUI entities are updated on the foreground thread"
    )]
    async fn flush_project(
        this: &gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncApp,
        mut named_path: Option<PathBuf>,
    ) -> bool {
        let mut playhead_millis = None;
        loop {
            let Ok(write) = this.update(cx, |root, cx| {
                if let Some(write) = &root.project.autosave.write {
                    return Ok(Some(write.clone()));
                }
                root.flush_clip_settings();
                let mut snapshot = root.project_snapshot();
                // Playback can advance during the write. Flush edits against one timestamp.
                snapshot.playhead_millis = *playhead_millis.get_or_insert(snapshot.playhead_millis);
                root.start_project_write(snapshot, named_path.take(), cx)
            }) else {
                return false;
            };
            let Ok(Some(write)) = write else {
                return write.is_ok();
            };
            if !Self::finish_project_write(this, cx, write).await && named_path.is_none() {
                return false;
            }
        }
    }

    fn end_project_transition(&mut self, cx: &mut Context<Self>) {
        self.project.autosave.transition = ProjectTransition::Idle;
        cx.notify();
    }

    /// Saves to the current file, or asks where to save a named copy.
    pub(super) fn save_project(&mut self, save_as: bool, window: &Window, cx: &Context<Self>) {
        if self.project.autosave.transition != ProjectTransition::Idle {
            return;
        }
        let dialog = (save_as || self.project.path.is_none()).then(|| {
            project_save_dialog(
                window,
                format!(
                    "{}.{PROJECT_FILE_EXTENSION}",
                    self.project_header_props().title
                ),
            )
        });
        self.project.autosave.transition = if dialog.is_some() {
            ProjectTransition::Prompting
        } else {
            ProjectTransition::Flushing
        };
        cx.spawn(async move |this, cx| {
            let path = if let Some(dialog) = dialog {
                let path = pick_project_save_path(dialog).await;
                if this
                    .update(cx, |root, _| {
                        root.project.autosave.transition = if path.is_some() {
                            ProjectTransition::Flushing
                        } else {
                            ProjectTransition::Idle
                        };
                    })
                    .is_err()
                {
                    return;
                }
                let Some(path) = path else { return };
                Some(with_project_extension(path))
            } else {
                let Ok(path) = this.update(cx, |root, _| root.project.path.clone()) else {
                    return;
                };
                path
            };
            Self::flush_project(&this, cx, path).await;
            this.update(cx, Self::end_project_transition).ok();
        })
        .detach();
    }

    pub(super) fn request_close_project(&mut self, window: &Window, cx: &Context<Self>) -> bool {
        if self.project.autosave.transition != ProjectTransition::Idle {
            return false;
        }
        self.flush_clip_settings();
        if self.project.autosave.write.is_none() && !self.project_has_unsaved_changes() {
            return true;
        }
        self.project.autosave.transition = ProjectTransition::Flushing;
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            if Self::flush_project(&this, cx, None).await {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            } else {
                this.update(cx, Self::end_project_transition).ok();
            }
        })
        .detach();
        false
    }

    pub(super) fn request_open_project(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.project.autosave.transition != ProjectTransition::Idle {
            return;
        }
        if !self.can_replace_project() {
            self.project.error =
                Some("Finish or cancel the export before opening another project.".to_string());
            cx.notify();
            return;
        }
        self.project.autosave.transition = ProjectTransition::Prompting;
        let dialog = project_open_dialog(window);
        cx.spawn(async move |this, cx| {
            let Some(path) = pick_project_file(dialog).await else {
                this.update(cx, |root, _| {
                    root.project.autosave.transition = ProjectTransition::Idle;
                })
                .ok();
                return;
            };

            // Selecting the current project still flushes any edits. Reloading it
            // from disk could otherwise replace edits made during the background read.
            let Ok(same_file) =
                this.update(cx, |root, _| root.project.path.as_ref() == Some(&path))
            else {
                return;
            };
            let file = if same_file {
                None
            } else {
                let read_path = path.clone();
                Some(
                    cx.background_spawn(async move { ProjectFile::read(&read_path) })
                        .await,
                )
            };
            if this
                .update(cx, |root, cx| {
                    root.project.autosave.transition = ProjectTransition::Idle;
                    if let Some(Err(error)) = &file {
                        root.project.error = Some(error.to_string());
                        cx.notify();
                        return false;
                    }
                    root.project.autosave.transition = ProjectTransition::Flushing;
                    true
                })
                .ok()
                != Some(true)
            {
                return;
            }
            let flushed = Self::flush_project(&this, cx, None).await;
            this.update(cx, |root, cx| {
                if let Some(Ok(file)) = file {
                    if flushed {
                        root.open_named_project(path, file, cx);
                    } else {
                        root.project.confirm_discard =
                            Some(ProjectReplacement::Open(path, Box::new(file)));
                    }
                }
                root.end_project_transition(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Starts an empty, untitled project after saving the current one.
    ///
    /// A named project is flushed to its file first. An untitled project only lives in the
    /// recovery draft, which the new project reuses, so it asks before discarding that work.
    pub(super) fn request_new_project(&mut self, cx: &mut Context<Self>) {
        if self.project.autosave.transition != ProjectTransition::Idle {
            return;
        }
        if !self.can_replace_project() {
            self.project.error =
                Some("Finish or cancel the export before starting a new project.".to_string());
            cx.notify();
            return;
        }
        self.flush_clip_settings();
        if self.project.path.is_none() && !self.project_snapshot().is_empty() {
            self.project.confirm_discard = Some(ProjectReplacement::New);
            cx.notify();
            return;
        }
        let flush = self.project.path.is_some();
        self.replace_with_new_project(flush, cx);
    }

    /// Settles pending writes, then swaps in an empty project. When `flush` is set and the
    /// current project can't be saved, asks before discarding it instead.
    fn replace_with_new_project(&mut self, flush: bool, cx: &Context<Self>) {
        self.project.autosave.transition = ProjectTransition::Flushing;
        cx.spawn(async move |this, cx| {
            let ready = if flush {
                Self::flush_project(&this, cx, None).await
            } else {
                Self::drain_project_write(&this, cx).await;
                true
            };
            this.update(cx, |root, cx| {
                if ready {
                    root.start_new_project(cx);
                } else {
                    root.project.confirm_discard = Some(ProjectReplacement::New);
                }
                root.end_project_transition(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Waits for an in-flight write so it can't land after the project is replaced.
    #[expect(
        clippy::future_not_send,
        reason = "GPUI entities are updated on the foreground thread"
    )]
    async fn drain_project_write(this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp) {
        while let Ok(Some(write)) = this.update(cx, |root, _| root.project.autosave.write.clone()) {
            Self::finish_project_write(this, cx, write).await;
        }
    }

    fn start_new_project(&mut self, cx: &mut Context<Self>) {
        if self.load_project(None, ProjectFile::default()).is_none() {
            self.project.error =
                Some("Finish or cancel the export before starting a new project.".to_string());
            return;
        }
        self.workspace_ui.tool = LIBRARY_TOOL;
        if let Err(error) = self.clear_preview_runtime(cx) {
            eprintln!("Failed to stop the FFmpeg preview runtime: {error}");
        }
        self.forget_project();
    }

    /// Clears the startup records so the next launch opens the new project, not the old one.
    fn forget_project(&mut self) {
        for name in [LAST_PROJECT_FILE, LEGACY_LAST_PROJECT_FILE, RECOVERY_FILE] {
            let Some((path, legacy)) = self.project_state_paths(name) else {
                return;
            };
            for path in std::iter::once(path).chain(legacy) {
                if let Err(error) = std::fs::remove_file(path)
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    self.project.error.get_or_insert_with(|| {
                        format!("Couldn't clear the previous project's startup record: {error}")
                    });
                }
            }
        }
    }

    fn confirm_discard_and_replace(&mut self, cx: &mut Context<Self>) {
        match self.project.confirm_discard.take() {
            Some(ProjectReplacement::Open(path, file)) => {
                self.open_named_project(path, *file, cx);
                cx.notify();
            }
            Some(ProjectReplacement::New) => self.replace_with_new_project(false, cx),
            None => {}
        }
    }

    const fn can_replace_project(&self) -> bool {
        !self.is_processing
    }

    fn open_named_project(&mut self, path: PathBuf, file: ProjectFile, cx: &mut Context<Self>) {
        if self.open_project_file(path, file, cx) {
            self.remember_project();
        }
    }

    fn open_project_file(
        &mut self,
        path: PathBuf,
        file: ProjectFile,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(probe_targets) = self.replace_project(path, file) else {
            self.project.error =
                Some("Finish or cancel the export before opening another project.".to_string());
            return false;
        };
        if let Err(error) = self.clear_preview_runtime(cx) {
            eprintln!("Failed to stop the FFmpeg preview runtime: {error}");
        }
        for (id, path) in probe_targets {
            self.queue_restored_source_metadata_probe(id, path, cx);
        }
        self.look_for_missing_media(cx);
        true
    }

    /// Swaps in a loaded project. Returns the media to probe, or `None` while an export runs.
    pub(super) fn replace_project(
        &mut self,
        path: PathBuf,
        file: ProjectFile,
    ) -> Option<Vec<(String, String)>> {
        self.load_project(Some(path), file)
    }

    /// Swaps in a project, untitled when `path` is `None`.
    fn load_project(
        &mut self,
        path: Option<PathBuf>,
        file: ProjectFile,
    ) -> Option<Vec<(String, String)>> {
        if !self.can_replace_project() {
            return None;
        }
        let controls = file.timeline_controls;
        let playhead = Duration::from_millis(file.playhead_millis).as_secs_f64();
        let restored = file.restore(|| self.next_file_id());
        self.preview_ui.timeline_snap = controls.snap;
        self.preview_ui.timeline_smart_guides = controls.smart_guides;
        self.preview_ui.preview_axis_enabled = controls.preview_axis;
        self.preview_ui.preview_axis_time = None;
        self.preview_ui.project_timeline_view = controls
            .zoom_span_seconds
            .and_then(super::project_timeline::TimelineView::from_saved_span);
        self.preview_ui.timeline_zoom_set = self.preview_ui.project_timeline_view.is_some();
        self.preview_ui.first_clip_zoomed =
            self.preview_ui.timeline_zoom_set || !restored.clips.is_empty();
        let probe_targets = restored
            .library
            .files()
            .iter()
            .chain(restored.clips.iter().map(|clip| &clip.instance))
            .map(|file| (file.id.clone(), file.path.clone()))
            .collect();

        self.project.clip_selection.clear();
        self.preview_ui.timeline_marquee = None;
        self.project.clip_settings = super::clip_selection::ClipSettingsQueue::default();
        self.source_metadata = SourceMetadataStore::default();
        self.project.clips.replace(
            restored.clips,
            &mut self.file_queue,
            &mut self.source_metadata,
        );
        self.project.library = restored.library;
        self.project.tracks = restored.tracks;
        self.project.history.clear();
        self.project.cleanup = restored.cleanup;
        self.project.livestream = restored.livestream;
        self.project.output = restored.output;
        self.project.output_name = restored.output_name;
        self.project.enabled = true;
        self.project.path = path;
        self.project.error = None;
        self.project.confirm_discard = None;
        self.project.missing.clear();
        self.project.missing_dialog = false;
        self.export_ui.open = false;
        self.export_ui.task_ids.clear();
        self.media_assets.thumbnails.clear();
        self.media_assets.removed = None;
        self.conversion_events = ConversionEventState::new();
        self.active_conversion_task_ids.clear();
        self.active_view = ActiveView::Workspace;
        if let Some(selected) = restored.selected {
            self.select_project_clip(&selected);
        }
        self.preview_ui.project_playhead_seconds = playhead;
        self.init_project_playback(playhead);
        if self.preview_ui.timeline_zoom_set && playhead > 0.0 {
            self.reveal_project_playhead();
        }
        // Compare later edits against what was loaded, not against the file's exact bytes.
        self.project.saved = Some(Arc::new(self.project_snapshot()));
        Some(probe_targets)
    }

    /// Headline, supporting text, and confirm label for the discard dialog.
    fn discard_project_copy(&self) -> (&'static str, String, &'static str) {
        let changes = self
            .project
            .path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(
                || "Your latest changes are in autosave but not in a project file.".to_string(),
                |name| {
                    format!(
                        "Your latest changes to {} couldn't be saved to its project file.",
                        name.to_string_lossy()
                    )
                },
            );
        match self.project.confirm_discard {
            Some(ProjectReplacement::New) => (
                "Start a new project?",
                format!("{changes} Starting over discards them."),
                "Discard and start new",
            ),
            _ => (
                "Open another project?",
                format!("{changes} Opening another project discards them."),
                "Discard and open",
            ),
        }
    }

    /// Saves the current project, asking where if it has no file yet, then replaces it. The
    /// question stays open when that is cancelled or fails.
    fn save_and_replace(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(replacement) = self.project.confirm_discard.take() else {
            return;
        };
        let dialog = self.project.path.is_none().then(|| {
            project_save_dialog(
                window,
                format!("{UNTITLED_PROJECT}.{PROJECT_FILE_EXTENSION}"),
            )
        });
        self.project.autosave.transition = ProjectTransition::Prompting;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let named_path = match dialog {
                Some(dialog) => pick_project_save_path(dialog)
                    .await
                    .map(with_project_extension),
                None => None,
            };
            let ready = this
                .update(cx, |root, _| {
                    root.project.autosave.transition = ProjectTransition::Flushing;
                    root.project.path.is_some() || named_path.is_some()
                })
                .unwrap_or(false);
            let saved = ready && Self::flush_project(&this, cx, named_path).await;
            this.update(cx, |root, cx| {
                root.project.confirm_discard = Some(replacement);
                root.end_project_transition(cx);
                if saved {
                    root.confirm_discard_and_replace(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn render_discard_project_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &m3::scheme(self.appearance.color_theme, cx);
        let [cancel_focus, confirm_focus, save_focus] =
            ["cancel", "confirm", "save"].map(|control| {
                self.ensure_focus(
                    ScissorsFocusKey::Control(format!("discard-project-{control}")),
                    true,
                    cx,
                )
            });
        if ![&cancel_focus, &confirm_focus, &save_focus]
            .iter()
            .any(|focus| focus.contains_focused(window, cx))
        {
            cancel_focus.focus(window, cx);
        }
        let (headline, body, confirm) = self.discard_project_copy();
        let dialog = m3::message_dialog("discard-project-dialog", headline, body, scheme).child(
            m3::dialog_actions()
                .child(
                    m3::Button::new("discard-project-cancel", "Cancel", m3::ButtonVariant::Tonal)
                        .focus(&cancel_focus)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                            root.project.confirm_discard = None;
                            cx.notify();
                        })),
                )
                .child(
                    m3::Button::new(
                        "discard-project-confirm",
                        confirm,
                        m3::ButtonVariant::Danger,
                    )
                    .focus(&confirm_focus)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(
                        |root, _: &ClickEvent, _window, cx| {
                            root.confirm_discard_and_replace(cx);
                        },
                    )),
                )
                .child(
                    m3::Button::new(
                        "discard-project-save",
                        "Save first",
                        m3::ButtonVariant::Filled,
                    )
                    .focus(&save_focus)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(
                        |root, _: &ClickEvent, window, cx| {
                            root.save_and_replace(window, cx);
                        },
                    )),
                ),
        );

        m3::scrim("discard-project-scrim", 1.0, scheme)
            .on_key_down(
                cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        root.project.confirm_discard = None;
                        cx.notify();
                        return;
                    }
                    accessibility::handle_modal_tab_navigation(
                        event,
                        &cancel_focus,
                        &save_focus,
                        window,
                        cx,
                    );
                }),
            )
            .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                cx.stop_propagation();
                root.project.confirm_discard = None;
                cx.notify();
            }))
            .child(dialog)
    }

    pub(super) fn save_project_action(
        &mut self,
        _: &SaveProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_project(false, window, cx);
    }

    pub(super) fn save_project_as_action(
        &mut self,
        _: &SaveProjectAs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_project(true, window, cx);
    }

    pub(super) fn new_project_action(
        &mut self,
        _: &NewProject,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_new_project(cx);
    }

    pub(super) fn open_project_action(
        &mut self,
        _: &OpenProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_open_project(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    fn temp_project_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "scissors-project-test-{}-{}.scissors",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ))
    }

    /// Two clips of one source, edited independently, plus a library-only source.
    fn edited_project() -> ScissorsRoot {
        let mut root = super::super::project::tests::project();
        root.project
            .library
            .add_file(FileItem::from_path("unused", "/tmp/unused.wav", 1));
        root.add_library_clip("source");
        root.add_library_clip("source");
        let second = root.project.clips[1].id.clone();
        root.move_project_clip(&second, 12_000);
        root.set_project_clip_speed(&second, 2.0);
        root.project.clips.placement_mut(1).muted = true;
        root.file_queue
            .file_by_id_mut(&second)
            .unwrap()
            .config
            .audio_volume = 40;
        root.project.output.container = "mkv".to_string();
        root.project.output_name = "Holiday".to_string();
        root.file_queue.select_existing_file(&second);
        root
    }

    #[test]
    fn autosave_batches_changes_and_skips_unchanged_notifications() {
        let mut app = gpui::TestAppContext::single();
        let path = temp_project_path();
        let root = app.update(|cx| {
            cx.new(|cx| {
                let mut root = edited_project();
                assert!(root.save_project_to(path.clone()));
                root.init_project_autosave(cx);
                root
            })
        });
        root.update(&mut app, |root, cx| {
            root.project.output_name = "First edit".into();
            cx.notify();
        });
        app.run_until_parked();
        app.executor().advance_clock(AUTOSAVE_INTERVAL / 2);
        root.update(&mut app, |root, cx| {
            root.project.output_name = "Latest edit".into();
            cx.notify();
        });
        assert_eq!(ProjectFile::read(&path).unwrap().output_name, "Holiday");

        app.executor().advance_clock(AUTOSAVE_INTERVAL / 2);
        app.run_until_parked();
        assert_eq!(ProjectFile::read(&path).unwrap().output_name, "Latest edit");
        assert!(!app.read(|cx| root.read(cx).project_has_unsaved_changes()));

        // A notification with no project changes must leave the file alone.
        std::fs::remove_file(&path).unwrap();
        root.update(&mut app, |_, cx| cx.notify());
        app.run_until_parked();
        app.executor().advance_clock(AUTOSAVE_INTERVAL);
        app.run_until_parked();
        assert!(!path.exists());
    }

    #[test]
    fn autosave_persists_playhead_only_changes() {
        let mut app = gpui::TestAppContext::single();
        let path = temp_project_path();
        let root = app.update(|cx| {
            cx.new(|cx| {
                let mut root = edited_project();
                root.init_project_playback(0.0);
                assert!(root.save_project_to(path.clone()));
                root.init_project_autosave(cx);
                root
            })
        });
        root.update(&mut app, |root, cx| {
            let position_in_gap = 11.25 / root.project_duration();
            assert!(root.seek_project_percent(
                position_in_gap,
                super::super::project_playhead::PlayheadChange::Seek(None),
                Some(cx)
            ));
            cx.notify();
        });
        app.run_until_parked();
        app.executor().advance_clock(AUTOSAVE_INTERVAL);
        app.run_until_parked();
        let file = ProjectFile::read(&path).unwrap();
        assert_eq!(file.playhead_millis, 11_250);
        assert_eq!(file.selected_clip, Some(1));
        assert_eq!(file, app.read(|cx| root.read(cx).project_snapshot()));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn closing_flushes_an_untitled_project_before_the_timer_and_restores_it() {
        let mut app = gpui::TestAppContext::single();
        let dir = temp_project_path();
        let state_dir = dir.join("state");
        let persistence =
            crate::app_persistence::AppPersistence::from_settings_path(dir.join("settings.json"))
                .with_state_dir(&state_dir);
        let window = app.add_window(|_, cx| {
            let mut root = ScissorsRoot::new_with_persistence(persistence.clone());
            root.init_project_autosave(cx);
            root
        });
        window
            .update(&mut app, |root, window, cx| {
                root.project.output_name = "Untitled edit".into();
                cx.notify();
                assert!(!root.request_close_project(window, cx));
            })
            .unwrap();
        assert!(!state_dir.join(RECOVERY_FILE).exists());
        app.run_until_parked();
        assert!(app.read(|cx| window.read(cx).is_err()));
        assert_eq!(
            ProjectFile::read(&state_dir.join(RECOVERY_FILE))
                .unwrap()
                .output_name,
            "Untitled edit"
        );
        app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence);
                root.init_project_autosave(cx);
                assert!(root.project.path.is_none());
                assert_eq!(root.project.output_name, "Untitled edit");
                assert!(!root.project_has_unsaved_changes());
                root
            })
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn startup_restores_the_last_opened_or_saved_project() {
        let mut app = gpui::TestAppContext::single();
        let dir = temp_project_path();
        let state_dir = dir.join("state");
        let persistence =
            crate::app_persistence::AppPersistence::from_settings_path(dir.join("settings.json"));
        let original = dir.join("original.scissors");
        let copy = dir.join("copy with spaces.scissors");
        let mut draft = ScissorsRoot::new().project_snapshot();
        draft.output_name = "Untitled draft".into();
        draft.write(&dir.join(RECOVERY_FILE)).unwrap();
        let mut named = draft;
        named.output_name = "Named project".into();
        named.write(&original).unwrap();

        app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence.clone());
                root.init_project_autosave(cx);
                root.open_named_project(
                    original.clone(),
                    ProjectFile::read(&original).unwrap(),
                    cx,
                );
                root
            })
        });
        let legacy_record = dir.join(LAST_PROJECT_FILE);
        assert_eq!(
            std::fs::read_to_string(&legacy_record).unwrap(),
            original.to_str().unwrap()
        );
        std::fs::remove_file(legacy_record).unwrap();
        std::fs::write(
            dir.join(LEGACY_LAST_PROJECT_FILE),
            serde_json::to_vec(&original).unwrap(),
        )
        .unwrap();
        let persistence = persistence.with_state_dir(&state_dir);
        let reopened = app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence.clone());
                root.init_project_autosave(cx);
                assert_eq!(root.project.path.as_ref(), Some(&original));
                assert_eq!(root.project.output_name, "Named project");
                assert!(!root.project_has_unsaved_changes());
                root
            })
        });
        assert_eq!(
            std::fs::read_to_string(state_dir.join(LAST_PROJECT_FILE)).unwrap(),
            original.to_str().unwrap()
        );
        reopened.update(&mut app, |root, cx| {
            root.project.output_name = "Edited copy".into();
            let copy = copy.clone();
            cx.spawn(async move |this, cx| {
                assert!(ScissorsRoot::flush_project(&this, cx, Some(copy)).await);
            })
            .detach();
        });
        app.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(state_dir.join("last-project")).unwrap(),
            copy.to_str().unwrap()
        );

        app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence.clone());
                root.init_project_autosave(cx);
                assert_eq!(root.project.path.as_ref(), Some(&copy));
                assert_eq!(root.project.output_name, "Edited copy");
                root
            })
        });
        std::fs::remove_file(copy).unwrap();
        app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence);
                root.init_project_autosave(cx);
                assert!(root.project.path.is_none());
                assert_eq!(root.project.output_name, "Untitled draft");
                assert!(root.project.error.is_some());
                root
            })
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_drains_an_in_flight_write_and_saves_newer_edits() {
        let mut app = gpui::TestAppContext::single();
        let path = temp_project_path();
        let window = app.add_window(|_, cx| {
            let mut root = edited_project();
            assert!(root.save_project_to(path.clone()));
            root.init_project_autosave(cx);
            root
        });
        window
            .update(&mut app, |root, window, cx| {
                root.project.output_name = "In-flight edit".into();
                assert!(
                    root.start_project_write(root.project_snapshot(), None, cx)
                        .unwrap()
                        .is_some()
                );
                root.project.output_name = "Final edit".into();
                assert!(!root.request_close_project(window, cx));
            })
            .unwrap();
        app.run_until_parked();
        assert!(app.read(|cx| window.read(cx).is_err()));
        assert_eq!(ProjectFile::read(&path).unwrap().output_name, "Final edit");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn failed_autosave_keeps_edits_and_retries_after_the_error_clears() {
        let mut app = gpui::TestAppContext::single();
        let dir = temp_project_path();
        let path = dir.join("retry.scissors");
        let root = app.update(|cx| {
            cx.new(|cx| {
                let mut root = edited_project();
                assert!(root.save_project_to(path.clone()));
                root.init_project_autosave(cx);
                root
            })
        });
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, "blocks the project directory").unwrap();
        root.update(&mut app, |root, cx| {
            root.project.output_name = "Recoverable edit".into();
            cx.notify();
        });
        app.run_until_parked();
        app.executor().advance_clock(AUTOSAVE_INTERVAL);
        app.run_until_parked();
        assert!(app.read(|cx| {
            let root = root.read(cx);
            root.project.error.is_some() && root.project_has_unsaved_changes()
        }));

        std::fs::remove_file(&dir).unwrap();
        app.executor().advance_clock(AUTOSAVE_RETRY_INTERVAL);
        app.run_until_parked();
        assert_eq!(
            ProjectFile::read(&path).unwrap().output_name,
            "Recoverable edit"
        );
        assert!(app.read(|cx| root.read(cx).project.error.is_none()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_project_reopens_with_the_same_timeline_and_settings() {
        let path = temp_project_path();
        let mut saver = edited_project();
        saver.init_project_playback(11.25);
        saver.preview_ui.preview_axis_time = Some(3.0);
        assert!(saver.save_project_to(path.clone()));
        assert!(!saver.project_has_unsaved_changes());

        let mut root = ScissorsRoot::new();
        let probes = root
            .replace_project(path.clone(), ProjectFile::read(&path).unwrap())
            .unwrap();
        std::fs::remove_file(&path).ok();

        assert_eq!(
            probes.len(),
            4,
            "two sources and two clips are probed again"
        );
        assert_eq!(root.project_snapshot(), saver.project_snapshot());
        assert!((root.preview_ui.playback.current_time() - 11.25).abs() < f64::EPSILON);
        assert!(!root.preview_ui.playback.is_playing());
        assert_eq!(root.project.library.files().len(), 2);
        let clip = &root.project.clips[1];
        assert_eq!(clip.offset_millis, 12_000);
        assert!(clip.muted);
        assert!((clip.speed - 2.0).abs() < f64::EPSILON);
        assert_eq!(clip.source_id, root.project.library.files()[0].id);
        let file = root.file_queue.file_by_id(&clip.id).unwrap();
        assert_eq!(file.config.audio_volume, 40);
        assert_eq!(root.file_queue.selected_file_id(), Some(clip.id.as_str()));
        assert_eq!(root.project.output.container, "mkv");
        assert_eq!(root.project.output_name, "Holiday");
        assert_eq!(
            root.project_header_props().title.as_ref(),
            path.file_stem().unwrap().to_str().unwrap()
        );
        assert!(!root.project_has_unsaved_changes());
    }

    #[test]
    fn edits_after_saving_are_unsaved_changes() {
        let mut root = edited_project();
        assert!(root.project_has_unsaved_changes(), "never saved");
        let path = temp_project_path();
        assert!(root.save_project_to(path.clone()));
        std::fs::remove_file(&path).ok();
        let id = root.project.clips[0].id.clone();
        root.move_project_clip(&id, 3_000);
        assert!(root.project_has_unsaved_changes());
    }

    #[test]
    fn new_project_saves_a_named_project_and_starts_empty() {
        let mut app = gpui::TestAppContext::single();
        let dir = temp_project_path();
        let state_dir = dir.join("state");
        let persistence =
            crate::app_persistence::AppPersistence::from_settings_path(dir.join("settings.json"))
                .with_state_dir(&state_dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("named.scissors");
        let root = app.update(|cx| {
            cx.new(|cx| {
                let mut root = edited_project();
                root.persistence = Some(persistence.clone());
                root.init_project_autosave(cx);
                assert!(root.save_project_to(path.clone()));
                root.remember_project();
                root
            })
        });
        root.update(&mut app, |root, cx| {
            root.project.output_name = "Edited before new".into();
            let clip_id = root.project.clips[0].id.clone();
            assert!(root.select_project_clip(&clip_id));
            assert_ne!(root.workspace_ui.tool, LIBRARY_TOOL);
            root.request_new_project(cx);
        });
        app.run_until_parked();

        assert_eq!(
            ProjectFile::read(&path).unwrap().output_name,
            "Edited before new"
        );
        app.read(|cx| {
            let root = root.read(cx);
            assert!(root.project.path.is_none());
            assert!(root.project.confirm_discard.is_none());
            assert!(root.project_snapshot().is_empty());
            assert_eq!(root.workspace_ui.tool, LIBRARY_TOOL);
            assert!(root.project.output_name.is_empty());
            assert!(!root.project_has_unsaved_changes());
            assert!(root.project.error.is_none());
        });
        assert!(!state_dir.join(LAST_PROJECT_FILE).exists());

        app.update(|cx| {
            cx.new(|cx| {
                let mut root = ScissorsRoot::new_with_persistence(persistence);
                root.init_project_autosave(cx);
                assert!(root.project.path.is_none());
                assert!(root.project_snapshot().is_empty());
                root
            })
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_project_asks_before_discarding_an_untitled_project() {
        let mut app = gpui::TestAppContext::single();
        let dir = temp_project_path();
        let state_dir = dir.join("state");
        let persistence =
            crate::app_persistence::AppPersistence::from_settings_path(dir.join("settings.json"))
                .with_state_dir(&state_dir);
        let root = app.update(|cx| {
            cx.new(|cx| {
                let mut root = edited_project();
                root.persistence = Some(persistence.clone());
                root.init_project_autosave(cx);
                root
            })
        });
        root.update(&mut app, |root, cx| {
            root.project.output_name = "Untitled edit".into();
            let clip_id = root.project.clips[0].id.clone();
            assert!(root.select_project_clip(&clip_id));
            cx.notify();
        });
        app.run_until_parked();
        app.executor().advance_clock(AUTOSAVE_INTERVAL);
        app.run_until_parked();
        assert!(state_dir.join(RECOVERY_FILE).exists());

        root.update(&mut app, ScissorsRoot::request_new_project);
        app.run_until_parked();
        assert!(app.read(|cx| {
            let root = root.read(cx);
            matches!(root.project.confirm_discard, Some(ProjectReplacement::New))
                && !root.project_snapshot().is_empty()
                && root.workspace_ui.tool != LIBRARY_TOOL
        }));

        root.update(&mut app, ScissorsRoot::confirm_discard_and_replace);
        app.run_until_parked();
        app.read(|cx| {
            let root = root.read(cx);
            assert!(root.project.confirm_discard.is_none());
            assert!(root.project.path.is_none());
            assert!(root.project_snapshot().is_empty());
            assert_eq!(root.workspace_ui.tool, LIBRARY_TOOL);
        });
        assert!(!state_dir.join(RECOVERY_FILE).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_project_is_blocked_while_exporting() {
        let mut app = gpui::TestAppContext::single();
        let root = app.update(|cx| {
            cx.new(|_| {
                let mut root = edited_project();
                root.is_processing = true;
                root
            })
        });
        root.update(&mut app, ScissorsRoot::request_new_project);
        app.run_until_parked();
        app.read(|cx| {
            let root = root.read(cx);
            assert!(!root.project_snapshot().is_empty());
            assert!(root.project.confirm_discard.is_none());
            assert!(root.project.error.is_some());
        });
    }

    #[test]
    fn an_empty_new_project_has_nothing_to_lose() {
        assert!(!ScissorsRoot::new().project_has_unsaved_changes());
    }

    #[test]
    fn clips_keep_their_settings_after_their_library_source_is_removed() {
        let mut root = edited_project();
        assert!(root.remove_library_source("source"));
        let selected = root.project.clips[1].id.clone();
        let before = root.project_snapshot();

        assert!(root.remove_project_clip(&selected));
        assert!(root.undo_timeline_edit());
        assert_eq!(root.project_snapshot(), before);
        assert!(root.source_metadata.metadata_for(&selected).is_some());

        let path = temp_project_path();
        assert!(root.save_project_to(path.clone()));
        let mut reopened = ScissorsRoot::new();
        let probes = reopened
            .replace_project(path.clone(), ProjectFile::read(&path).unwrap())
            .unwrap();
        std::fs::remove_file(&path).ok();

        assert_eq!(probes.len(), 3);
        assert_eq!(reopened.project_snapshot(), before);
        assert_eq!(reopened.project.library.files().len(), 1);
        assert!(
            reopened
                .project
                .clips
                .iter()
                .all(|clip| clip.source_id.is_empty())
        );
    }

    #[test]
    fn unlinked_audio_still_links_back_after_a_round_trip() {
        let mut root = edited_project();
        let video = root.project.clips[0].id.clone();
        root.file_queue
            .file_by_id_mut(&video)
            .unwrap()
            .config
            .selected_audio_tracks = vec![1];
        assert!(root.toggle_audio_link(&video));
        let link = root.project.clips[0].unlinked.clone().unwrap();
        let sound = root
            .project
            .clips
            .iter()
            .position(|clip| clip.id == link.clip)
            .unwrap();
        let restored = root.project_snapshot().restore({
            let mut next = 0;
            move || {
                next += 1;
                format!("restored-{next}")
            }
        });
        let saved = restored.clips[0].placement.unlinked.as_ref().unwrap();
        assert_eq!(saved.clip, restored.clips[sound].placement.id);
        assert_eq!(saved.added_track, link.added_track);
    }

    #[test]
    fn the_header_counts_media_and_says_if_it_is_saved() {
        assert_eq!(project_note(0, true), "No media yet");
        assert_eq!(project_note(1, true), "1 media file, not saved");
        assert_eq!(project_note(7, false), "7 media files, saved");
    }

    #[test]
    fn tracks_and_clip_tracks_survive_a_round_trip() {
        let mut root = edited_project();
        assert!(root.add_project_track(TrackKind::Video));
        let second = root.project.clips[1].id.clone();
        assert!(root.move_project_clip_to_track(&second, 2));
        root.project.tracks[2].hidden = true;
        root.project.tracks[1].locked = true;
        let restored = root.project_snapshot().restore({
            let mut next = 0;
            move || {
                next += 1;
                format!("restored-{next}")
            }
        });
        assert_eq!(restored.tracks, root.project.tracks);
        assert_eq!(restored.clips[0].placement.track, 0);
        assert_eq!(restored.clips[1].placement.track, 2);
    }

    #[test]
    fn timeline_controls_round_trip_and_old_files_use_defaults() {
        let mut root = ScissorsRoot::new();
        root.preview_ui.timeline_snap = false;
        root.preview_ui.timeline_smart_guides = false;
        root.preview_ui.preview_axis_enabled = true;
        root.zoom_project_timeline(2.0, None);
        let zoomed_view = root.project_timeline_view();
        let json = serde_json::to_string(&root.project_snapshot()).unwrap();
        let file = serde_json::from_str(&json).unwrap();
        let mut loaded = ScissorsRoot::new();
        loaded
            .replace_project(PathBuf::from("/tmp/controls.scissors"), file)
            .unwrap();
        assert!(!loaded.preview_ui.timeline_snap);
        assert!(!loaded.preview_ui.timeline_smart_guides);
        assert!(loaded.preview_ui.preview_axis_enabled);
        assert_eq!(loaded.project_timeline_view(), zoomed_view);
        assert!(!loaded.project_has_unsaved_changes());
        loaded.preview_ui.timeline_snap = true;
        assert!(loaded.project_has_unsaved_changes());
        loaded.preview_ui.timeline_snap = false;
        loaded.preview_ui.timeline_smart_guides = true;
        assert!(loaded.project_has_unsaved_changes());
        loaded.preview_ui.timeline_smart_guides = false;
        loaded.zoom_project_timeline(2.0, None);
        assert!(loaded.project_has_unsaved_changes());

        loaded.init_project_playback(4.0);
        let old = serde_json::from_str(r#"{"version":1}"#).unwrap();
        loaded
            .replace_project(PathBuf::from("/tmp/old.scissors"), old)
            .unwrap();
        assert!(loaded.preview_ui.timeline_snap);
        assert!(loaded.preview_ui.timeline_smart_guides);
        assert!(!loaded.preview_ui.preview_axis_enabled);
        assert!(loaded.preview_ui.playback.current_time().abs() < f64::EPSILON);
        assert_eq!(
            loaded.project_timeline_view(),
            super::super::project_timeline::TimelineView::fit(0.0)
        );
        assert!(!loaded.project_has_unsaved_changes());
    }

    #[test]
    fn files_without_tracks_put_clips_on_the_first_track_of_their_kind() {
        let file: ProjectFile = serde_json::from_str(
            r#"{"version": 1, "clips": [
                {"path": "/a.mp4", "kind": "video", "speed": 1},
                {"path": "/b.wav", "kind": "audio", "speed": 1}
            ]}"#,
        )
        .unwrap();
        let restored = file.restore({
            let mut next = 0;
            move || {
                next += 1;
                format!("restored-{next}")
            }
        });
        assert_eq!(restored.tracks, Tracks::default());
        assert_eq!(restored.clips[0].placement.track, 0);
        assert_eq!(restored.clips[1].placement.track, 1);
    }

    #[test]
    fn opening_is_refused_while_exporting() {
        let mut root = ScissorsRoot::new();
        root.is_processing = true;
        assert!(
            root.replace_project(PathBuf::from("/tmp/x.scissors"), ProjectFile::default())
                .is_none()
        );
    }

    #[test]
    fn unreadable_files_are_rejected() {
        let path = temp_project_path();
        let check = |contents: &str| {
            std::fs::write(&path, contents).unwrap();
            ProjectFile::read(&path)
        };
        assert!(matches!(check("not json"), Err(ProjectFileError::Parse(_))));
        assert!(matches!(check("{}"), Err(ProjectFileError::Invalid(_))));
        assert!(matches!(
            check(r#"{"version": 99}"#),
            Err(ProjectFileError::UnsupportedVersion)
        ));
        assert!(matches!(
            check(r#"{"version": 1, "clips": [{"path": "/a.mp4", "speed": 0}]}"#),
            Err(ProjectFileError::Invalid(_))
        ));
        assert!(matches!(
            check(r#"{"version": 1, "sources": [{"path": ""}]}"#),
            Err(ProjectFileError::Invalid(_))
        ));
        assert!(check(r#"{"version": 1}"#).unwrap().is_empty());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn save_dialog_paths_get_the_project_extension() {
        assert_eq!(
            with_project_extension(PathBuf::from("/x/My cut")),
            PathBuf::from("/x/My cut.scissors")
        );
        assert_eq!(
            with_project_extension(PathBuf::from("/x/a.SCISSORS")),
            PathBuf::from("/x/a.SCISSORS")
        );
        assert_eq!(
            with_project_extension(PathBuf::from("/x/a.v2")),
            PathBuf::from("/x/a.v2.scissors")
        );
    }
}

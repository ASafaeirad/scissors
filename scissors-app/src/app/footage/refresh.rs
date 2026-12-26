//! Refit at the write boundary, never on a read or a frame. A drag can change
//! V1 several times in one history revision. A probe doesn't enter history at all.
use super::{Lineage, MainClip, main_track};
use crate::app::{
    FileQueue, MetadataStatus, ScissorsRoot, SourceMetadataStore, cleanup,
    project::{ClipPlacement, ProjectClips},
    project_tracks::Tracks,
    timeline_edit,
};
use scissors_core::types::TimelineSource;
use std::collections::HashSet;

/// The review-relevant part of V1. Ignore other tracks, selection in the
/// editor, fades, filters, and other settings that do not alter the scan.
#[derive(PartialEq)]
pub(in crate::app) struct V1 {
    pub(in crate::app) track: Vec<MainClip>,
    silent: HashSet<String>,
    complete: bool,
}

impl V1 {
    pub(in crate::app) fn new(
        clips: &[ClipPlacement],
        primary: usize,
        sources: &[(ClipPlacement, TimelineSource)],
    ) -> Self {
        let track = main_track(sources, primary);
        let complete = track.len() == clips.iter().filter(|clip| clip.track == primary).count();
        let silent = sources
            .iter()
            .filter(|(clip, source)| clip.track == primary && !cleanup::has_sound(source))
            .map(|(clip, _)| clip.id.clone())
            .collect();
        Self {
            track,
            silent,
            complete,
        }
    }

    pub(in crate::app) fn speech(
        &self,
        selected: Option<&HashSet<String>>,
    ) -> Option<Vec<MainClip>> {
        if !self.complete {
            return None;
        }
        // A skipped clip must never look like an empty gap.
        let mut track = self.track.clone();
        let mut skipped = false;
        track.retain_mut(|clip| {
            clip.skip_gap = skipped;
            skipped = self.silent.contains(&clip.id)
                || selected.is_some_and(|ids| !ids.contains(&clip.id));
            !skipped
        });
        (!track.is_empty()).then_some(track)
    }
}

fn loading(clips: &[ClipPlacement], primary: usize, metadata: &SourceMetadataStore) -> bool {
    clips.iter().any(|clip| {
        clip.track == primary
            && metadata.metadata_for(&clip.id).is_none()
            && matches!(
                metadata.entry_for(&clip.id).status,
                MetadataStatus::Idle | MetadataStatus::Loading
            )
    })
}

impl Lineage<'_> {
    pub(in crate::app) fn refit(
        &mut self,
        previous: &mut Option<V1>,
        clips: &ProjectClips,
        tracks: &Tracks,
        files: &FileQueue,
        metadata: &SourceMetadataStore,
    ) {
        let primary = tracks.primary();
        if !self.cleanup.follows_v1() && !self.livestream.follows_v1() {
            *previous = None;
            return;
        }
        // A project opens before its media probes finish. Never interpret
        // partially loaded footage as a removal.
        if loading(clips, primary, metadata) {
            return;
        }
        let sources = timeline_edit::sources(clips, tracks, files, metadata);
        let next = V1::new(clips, primary, &sources);
        if previous.as_ref() == Some(&next) {
            return;
        }
        self.cleanup.refit(&next);
        self.livestream.refit(&next.track);
        *previous = Some(next);
    }
}

impl ScissorsRoot {
    pub(in crate::app) fn cleanup_loading(&self) -> bool {
        loading(
            &self.project.clips,
            self.project.tracks.primary(),
            &self.source_metadata,
        )
    }

    pub(in crate::app) fn refit_reviews(&mut self) {
        let project = &mut self.project;
        Lineage {
            cleanup: &mut project.cleanup,
            livestream: &mut project.livestream,
        }
        .refit(
            &mut project.review_layout,
            &project.clips,
            &project.tracks,
            &self.file_queue,
            &self.source_metadata,
        );
    }

    /// The new review may have been scanned against a different timeline.
    pub(in crate::app) fn review_installed(&mut self) {
        self.project.review_layout = None;
        self.refit_reviews();
    }
}

//! Timeline editing applies edit policy, spacing and history to the project clips.
//!
//! GPUI supplies project times and gesture tokens; it never coordinates snapshots.
use super::project::{ClipPlacement, ClipState, ProjectClips};
use super::project_history::{TimelineHistory, TimelineSnapshot};
use super::project_tracks::{Track, TrackKind, TrackToggle, Tracks};
use super::*;
use crate::conversion_runner::core_config_from_gpui;
use scissors_core::types::TimelineSource;
use std::{cell::Cell, rc::Rc};

mod audio_link;

pub(super) use audio_link::{AudioLink, UnlinkedAudio, audio_link};

/// A gesture commits its first successful update immediately.
///
/// Dropping/cancelling a drag keeps those updates, as the original pointer paths did. Interleaving
/// another edit or undo ends its history group.
#[derive(Clone, Default)]
pub(super) struct EditGesture(Rc<Cell<Option<u64>>>);

/// Pointer position and snap tolerance, both in project seconds.
#[derive(Clone, Copy)]
pub(super) struct GestureTime {
    pub(super) seconds: f64,
    pub(super) snap_tolerance: f64,
}

/// The source media available on either side of an adjoining pair.
#[derive(Clone)]
pub(super) struct RollBoundary {
    left: RollSource,
    right: RollSource,
    pub(super) seam: f64,
}

#[derive(Clone)]
struct RollSource {
    source: TimelineSource,
    trim_start: f64,
    trim_end: f64,
    available: f64,
    full: TimelineSource,
}

impl RollSource {
    fn new(source: &TimelineSource) -> Self {
        let duration = Duration::from_millis(source.duration_millis).as_secs_f64();
        let mut full = source.clone();
        full.offset_millis = 0;
        full.config.start_time = None;
        full.config.end_time = Some(format_time(duration));
        let ranges = scissors_core::cuts::output_cut_ranges(&full.config);
        let retained = |time: f64| {
            let removed: f64 = ranges
                .iter()
                .map(|cut| (time - cut.start).clamp(0.0, cut.duration()))
                .sum();
            (time - removed) / source.speed
        };
        let trim =
            |bound: Option<&str>, fallback| retained(bound.map_or(fallback, parse_time_to_seconds));
        Self {
            source: source.clone(),
            trim_start: trim(source.config.start_time.as_deref(), 0.0),
            trim_end: trim(source.config.end_time.as_deref(), duration),
            available: retained(duration),
            full,
        }
    }

    fn source_bound(&self, retained_time: f64) -> String {
        format_time(
            scissors_core::clip_time::source_time(&self.full, retained_time)
                .min(Duration::from_millis(self.full.duration_millis).as_secs_f64()),
        )
    }
}

impl RollBoundary {
    pub(super) fn new(left: &TimelineSource, right: &TimelineSource) -> Option<Self> {
        let left_length = scissors_core::clip_time::duration_millis(left);
        if left_length == 0 || left.offset_millis.saturating_add(left_length) != right.offset_millis
        {
            return None;
        }
        let boundary = Self {
            left: RollSource::new(left),
            right: RollSource::new(right),
            seam: Duration::from_millis(right.offset_millis).as_secs_f64(),
        };
        let (min, max) = boundary.delta_range();
        (min <= -0.001 || max >= 0.001).then_some(boundary)
    }

    fn delta_range(&self) -> (f64, f64) {
        let left_length = self.left.trim_end - self.left.trim_start;
        let right_length = self.right.trim_end - self.right.trim_start;
        let min = -(left_length - 0.05).max(0.0).min(self.right.trim_start);
        let max = (right_length - 0.05)
            .max(0.0)
            .min((self.left.available - self.left.trim_end).max(0.0));
        (min, max)
    }
}

#[derive(Clone, Copy)]
pub(super) enum TimelineEdit<'a> {
    Insert {
        source: &'a str,
        offset: Option<u64>,
        track: Option<usize>,
    },
    Remove(&'a [&'a str]),
    Split,
    Cut {
        leading: bool,
    },
    Move {
        id: &'a str,
        offset: u64,
    },
    Trim {
        id: &'a str,
        leading: bool,
        time: f64,
        initial_start: f64,
        initial_offset: u64,
    },
    Roll {
        left: &'a str,
        right: &'a str,
        boundary: &'a RollBoundary,
        time: f64,
    },
    Speed {
        id: &'a str,
        speed: f64,
    },
    MoveToTrack {
        id: &'a str,
        track: usize,
    },
    /// Gives a video clip's sound its own clip.
    UnlinkAudio(&'a str),
    /// Makes an unlinked picture and sound one clip again.
    LinkAudio(&'a str),
    AddTrack(TrackKind),
    RemoveTrack(usize),
    ToggleTrack(usize, TrackToggle),
    Reconcile,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "Edits read independent processing, gap closing, smart guide, and export flags."
)]
pub(super) struct TimelineEditor<'a> {
    clips: &'a mut ProjectClips,
    livestream: &'a mut super::livestream::Livestream,
    cleanup_selection: &'a mut Option<std::collections::HashSet<String>>,
    tracks: &'a mut Tracks,
    history: &'a mut TimelineHistory,
    file_queue: &'a mut FileQueue,
    source_metadata: &'a mut SourceMetadataStore,
    sequence: &'a mut u64,
    library: &'a FileQueue,
    is_processing: bool,
    /// The main track closes its gaps.
    snap: bool,
    /// A clip whose preceding gap stays open while its leading trim is dragged.
    open_gap: Option<&'a str>,
    smart_guides: bool,
    playhead: f64,
    export_open: bool,
}

impl ScissorsRoot {
    pub(super) fn timeline_editor(&mut self) -> TimelineEditor<'_> {
        self.flush_clip_settings();
        self.timeline_editor_for_settings()
    }

    pub(super) fn timeline_editor_for_settings(&mut self) -> TimelineEditor<'_> {
        let playhead = self.edit_project_time();
        TimelineEditor {
            clips: &mut self.project.clips,
            livestream: &mut self.project.livestream,
            cleanup_selection: &mut self.project.cleanup.selection,
            tracks: &mut self.project.tracks,
            history: &mut self.project.history,
            file_queue: &mut self.file_queue,
            source_metadata: &mut self.source_metadata,
            sequence: &mut self.next_file_sequence,
            library: &self.project.library,
            is_processing: self.is_processing,
            snap: self.preview_ui.timeline_snap,
            open_gap: self
                .preview_ui
                .timeline_open_gap
                .as_ref()
                .map(|(id, _)| id.as_str()),
            smart_guides: self.preview_ui.timeline_smart_guides,
            playhead,
            export_open: self.export_ui.open,
        }
    }
}

impl TimelineEditor<'_> {
    pub(super) fn apply(&mut self, edit: TimelineEdit<'_>) -> bool {
        self.apply_grouped(edit, None)
    }

    pub(super) fn gesture(&mut self, gesture: &EditGesture, edit: TimelineEdit<'_>) -> bool {
        self.apply_grouped(edit, Some(gesture))
    }

    pub(super) fn move_gesture(
        &mut self,
        gesture: &EditGesture,
        id: &str,
        time: GestureTime,
        initial_length: f64,
    ) -> bool {
        let start = time.seconds;
        let shift =
            self.gesture_snap_shift(&[id], &[start, start + initial_length], time.snap_tolerance);
        let offset = crate::numeric::rounded_f64_to_u64((start + shift).max(0.0) * 1000.0);
        self.gesture(gesture, TimelineEdit::Move { id, offset })
    }

    pub(super) fn trim_gesture(
        &mut self,
        gesture: &EditGesture,
        id: &str,
        leading: bool,
        time: GestureTime,
        initial_start: f64,
        initial_offset: u64,
    ) -> bool {
        let shift = self.gesture_snap_shift(&[id], &[time.seconds], time.snap_tolerance);
        self.gesture(
            gesture,
            TimelineEdit::Trim {
                id,
                leading,
                time: time.seconds + shift,
                initial_start,
                initial_offset,
            },
        )
    }

    pub(super) fn roll_gesture(
        &mut self,
        gesture: &EditGesture,
        left: &str,
        right: &str,
        boundary: &RollBoundary,
        time: GestureTime,
    ) -> bool {
        let shift = self.gesture_snap_shift(&[left, right], &[time.seconds], time.snap_tolerance);
        self.gesture(
            gesture,
            TimelineEdit::Roll {
                left,
                right,
                boundary,
                time: time.seconds + shift,
            },
        )
    }

    /// With smart guides on, edges snap to the project start, the playhead, and the edges of
    /// every other clip, on any track.
    fn gesture_snap_shift(&self, ids: &[&str], edges: &[f64], tolerance: f64) -> f64 {
        if !self.smart_guides {
            return 0.0;
        }
        let mut targets = vec![0.0, self.playhead];
        for (clip, source) in self.project_timeline_clips() {
            if !ids.contains(&clip.id.as_str()) {
                let (start, length) = clip_extent(&source);
                targets.extend([start, start + length]);
            }
        }
        snap_shift(edges, &targets, tolerance)
    }

    fn apply_grouped(&mut self, edit: TimelineEdit<'_>, gesture: Option<&EditGesture>) -> bool {
        if self.is_processing {
            return false;
        }
        let before = self.snapshot();
        let locking = matches!(edit, TimelineEdit::ToggleTrack(_, TrackToggle::Locked));
        let accepted = match edit {
            TimelineEdit::Insert {
                source,
                offset,
                track,
            } => self.insert_library_clip(source, offset, track),
            TimelineEdit::Remove(ids) => self.remove_project_clips(ids),
            TimelineEdit::Split => self.split_project_clip_at_playhead(),
            TimelineEdit::Cut { leading } => self.cut_project_track_at_playhead(leading),
            TimelineEdit::Move { id, offset } => self.move_project_clip(id, offset),
            TimelineEdit::Trim {
                id,
                leading,
                time,
                initial_start,
                initial_offset,
            } => self.trim_project_clip(id, leading, time, initial_start, initial_offset),
            TimelineEdit::Roll {
                left,
                right,
                boundary,
                time,
            } => self.roll_project_boundary(left, right, boundary, time),
            TimelineEdit::Speed { id, speed } => self.set_project_clip_speed(id, speed),
            TimelineEdit::MoveToTrack { id, track } => self.move_project_clip_to_track(id, track),
            TimelineEdit::UnlinkAudio(id) => self.unlink_audio(id),
            TimelineEdit::LinkAudio(id) => self.link_audio(id),
            TimelineEdit::AddTrack(kind) => self.add_project_track(kind),
            TimelineEdit::RemoveTrack(index) => self.remove_project_track(index),
            TimelineEdit::ToggleTrack(index, toggle) => self.toggle_project_track(index, toggle),
            TimelineEdit::Reconcile => true,
        };
        if !accepted {
            return false;
        }
        if !locking {
            self.reconcile();
        }
        if self.snapshot() == before {
            return false;
        }
        if !locking {
            if gesture.is_none_or(|gesture| gesture.0.get() != Some(self.history.revision)) {
                self.history.push(before);
            }
            if let Some(gesture) = gesture {
                gesture.0.set(Some(self.history.revision));
            }
        }
        true
    }

    /// Apply reviewed cuts as one edit. Use the scanned layout for gap lengths and
    /// source ids, even after a split gives the remaining footage a new id.
    pub(super) fn remove_suggestions(&mut self, items: &[cleanup::model::Suggestion]) -> usize {
        if items.is_empty() || !self.main_track_ready() {
            return 0;
        }
        let before = self.snapshot();
        let applied = self.cut_main_track(items, false);
        if applied > 0 {
            self.history.push(before);
        }
        applied
    }

    /// Whether every clip on the main track is loaded and may change.
    fn main_track_ready(&self) -> bool {
        let primary = self.tracks.primary();
        !self.is_processing
            && !self.export_open
            && !self.tracks[primary].locked
            && self
                .clips
                .iter()
                .filter(|clip| clip.track == primary)
                .all(|clip| self.source_metadata.metadata_for(&clip.id).is_some())
    }

    /// Applies a livestream draft to the main track as one undoable edit: retimes the reviewed
    /// clips, cuts `items`, and fades where sections meet. `starts` holds each section's clip and
    /// source second, before any cut. Returns how many of `items` were cut.
    pub(super) fn apply_draft(
        &mut self,
        items: &[cleanup::model::Suggestion],
        speed: f64,
        reviewed: &std::collections::HashSet<String>,
        starts: &[(String, f64)],
    ) -> usize {
        use cleanup::model::main_track;

        if items.is_empty() || !self.main_track_ready() {
            return 0;
        }
        let before = self.snapshot();
        if self.clips.iter().any(|clip| {
            reviewed.contains(&clip.id) && !(0.5..=20.0).contains(&(clip.speed * speed))
        }) {
            return 0;
        }
        let selection = self.cleanup_selection.clone();
        if (speed - 1.0).abs() > f64::EPSILON {
            self.retime_main_track(speed, reviewed);
        }
        let primary = self.tracks.primary();
        let sources = self.project_timeline_clips();
        let track = main_track(&sources, primary);
        let cuts: Vec<_> = items
            .iter()
            .filter_map(|item| item.position(&track))
            .collect();
        let joins: Vec<f64> = starts
            .iter()
            .filter_map(|(id, time)| {
                let (_, source) = sources.iter().find(|(clip, _)| clip.id == *id)?;
                let at = scissors_core::clip_time::project_time(source, *time);
                let removed: f64 = cuts
                    .iter()
                    .map(|&(from, to)| (at.min(to) - from).max(0.0))
                    .sum();
                Some(at - removed)
            })
            .collect();
        let applied = self.cut_main_track(items, true);
        if applied != items.len() {
            *self.cleanup_selection = selection;
            self.restore_snapshot(before);
            return 0;
        }
        for time in joins {
            self.fade_main_track(time);
        }
        self.history.push(before);
        applied
    }

    /// Plays the reviewed clips faster and closes up what that frees, keeping existing gaps.
    fn retime_main_track(&mut self, speed: f64, reviewed: &std::collections::HashSet<String>) {
        use cleanup::model::{gap_start, main_track};

        let primary = self.tracks.primary();
        let track = main_track(&self.project_timeline_clips(), primary);
        let mut end = 0;
        for (index, clip) in track.iter().enumerate() {
            let gap = clip.offset.saturating_sub(gap_start(&track, index));
            let position = self.clips.iter().position(|p| p.id == clip.id).unwrap();
            let placement = self.clips.placement_mut(position);
            if reviewed.contains(&clip.id) {
                placement.speed *= speed;
            }
            placement.offset_millis = end + gap;
            let sources = self.project_timeline_clips();
            let (_, source) = sources.iter().find(|(p, _)| p.id == clip.id).unwrap();
            end += gap + scissors_core::clip_time::duration_millis(source);
        }
    }

    /// Fades the main track down to `time` and up from it, splitting the clip there if needed.
    fn fade_main_track(&mut self, time: f64) {
        /// How close a cut has to be to a section's start to carry its fade.
        const SEAM: f64 = 0.1;
        /// Milliseconds on either side of the seam.
        const FADE: u64 = 250;

        let primary = self.tracks.primary();
        let seconds = |millis| std::time::Duration::from_millis(millis).as_secs_f64();
        let mut clips: Vec<_> = self
            .project_timeline_clips()
            .into_iter()
            .filter(|(clip, _)| clip.track == primary)
            .collect();
        clips.sort_by_key(|(clip, _)| clip.offset_millis);
        let Some(at) = clips.iter().rposition(|(clip, source)| {
            let start = seconds(clip.offset_millis);
            let end = start + scissors_core::clip_time::duration_seconds(source);
            start <= time + SEAM && time + SEAM < end
        }) else {
            return;
        };
        let (clip, source) = &clips[at];
        let index = self.clips.iter().position(|p| p.id == clip.id).unwrap();
        if (seconds(clip.offset_millis) - time).abs() <= SEAM {
            if at > 0 {
                let previous = &clips[at - 1].0.id;
                let left = self.clips.iter().position(|p| p.id == *previous).unwrap();
                self.clips.placement_mut(left).fades.1 = FADE;
                self.clips.placement_mut(index).fades.0 = FADE;
            }
            return;
        }
        let split = format_time(scissors_core::clip_time::source_time(source, time));
        let offset = crate::numeric::rounded_f64_to_u64(time * 1000.0);
        let ending = clip.fades.1;
        if self.split_clip(index, offset, split.clone(), split) {
            self.clips.placement_mut(index).fades.1 = FADE;
            self.clips.placement_mut(index + 1).fades = (FADE, ending);
        }
    }

    /// Cuts `items` from the main track without recording an undo step.
    fn cut_main_track(&mut self, items: &[cleanup::model::Suggestion], draft: bool) -> usize {
        use cleanup::model::{Finding, gap_start, main_track};

        let primary = self.tracks.primary();
        let sources = self.project_timeline_clips();
        let track = main_track(&sources, primary);
        let mut applied = 0;
        let mut shift = 0;
        for (i, clip) in track.iter().enumerate() {
            let index = self.clips.iter().position(|p| p.id == clip.id).unwrap();
            let suggestions = items.iter().filter(|item| item.clip == clip.id);
            let gap = clip.offset.saturating_sub(gap_start(&track, i));
            if gap > 0 && suggestions.clone().any(|item| item.finding == Finding::Gap) {
                shift += gap;
                applied += 1;
            }
            // Reconcile would also close gaps the reviewer explicitly kept.
            self.clips.placement_mut(index).offset_millis = clip.offset.saturating_sub(shift);
            if !draft && clip.stream.is_none() {
                continue;
            }
            let ranges = suggestions.filter_map(|item| match item.finding {
                Finding::Audio { start, end, .. } if item.position(&track).is_some() => {
                    Some((start, end))
                }
                _ => None,
            });
            let (_, source) = sources.iter().find(|(p, _)| p.id == clip.id).unwrap();
            let ranges: Vec<_> = ranges.collect();
            if draft
                && !ranges.is_empty()
                && clip.ranges.iter().all(|&(left, right)| {
                    let mut cursor = left;
                    for &(start, end) in &ranges {
                        if start <= cursor + 1e-6 {
                            cursor = cursor.max(end);
                        }
                    }
                    cursor >= right - 1e-6
                })
                && self.remove_instance(&clip.id)
            {
                applied += ranges.len();
                shift += clip.length;
                if let Some(selection) = self.cleanup_selection.as_mut() {
                    selection.remove(&clip.id);
                }
                continue;
            }
            let (count, removed) = self.cut_speech_ranges(index, source, ranges.into_iter());
            applied += count;
            shift += removed;
        }
        applied
    }

    /// Keep the two sides of each interior cut as adjoining, independently trimmable
    /// clips. Measure the actual trimmed pieces so speed and existing cuts are honored.
    fn cut_speech_ranges(
        &mut self,
        mut index: usize,
        source: &TimelineSource,
        ranges: impl Iterator<Item = (f64, f64)>,
    ) -> (usize, u64) {
        use scissors_core::clip_time::duration_millis;

        let mut ranges = ranges.peekable();
        if ranges.peek().is_none()
            || scissors_core::cuts::validate_cut_segments(&source.config).is_err()
        {
            return (0, 0);
        }
        let mut tail = source.clone();
        let original = duration_millis(source);
        let mut remaining = original;
        let mut kept = 0;
        let mut applied = 0;
        let mut cursor = 0.0;
        while let Some((start, mut end)) = ranges.next() {
            if start < cursor {
                continue;
            }
            // Adjacent removals share a single seam, including at the end of a clip.
            let mut count = 1;
            while let Some((_, next_end)) = ranges.next_if(|&(next, _)| (next - end).abs() < 1e-9) {
                end = next_end;
                count += 1;
            }
            let left_end = format_time(start);
            let right_start = format_time(end);
            tail.config.end_time = Some(left_end.clone());
            let left = duration_millis(&tail);
            tail.config.end_time.clone_from(&source.config.end_time);
            let old_start = tail.config.start_time.replace(right_start.clone());
            let right = duration_millis(&tail);
            if left + right >= remaining || kept + left + right < 50 || left + right == 0 {
                tail.config.start_time = old_start;
                continue;
            }

            let clip = &self.clips[index];
            if left == 0 {
                self.file_queue
                    .file_by_id_mut(&clip.id)
                    .unwrap()
                    .config
                    .start_time = Some(right_start);
            } else if right == 0 {
                self.file_queue
                    .file_by_id_mut(&clip.id)
                    .unwrap()
                    .config
                    .end_time = Some(left_end);
            } else {
                let offset = clip.offset_millis.saturating_add(left);
                if !self.split_clip(index, offset, left_end, right_start) {
                    break;
                }
                index += 1;
            }
            applied += count;
            kept += left;
            remaining = right;
            cursor = end;
        }
        (applied, original - (kept + remaining))
    }

    fn next_file_id(&mut self) -> String {
        *self.sequence += 1;
        format!("file-{}", self.sequence)
    }

    fn remove_instance(&mut self, id: &str) -> bool {
        self.clips.remove(id, self.file_queue, self.source_metadata)
    }

    /// Reconcile only tracks whose complete edited durations are known.
    fn reconcile(&mut self) -> bool {
        let sources = self.project_timeline_clips();
        let mut changed = false;
        for track in 0..self.tracks.len() {
            if self.tracks[track].locked {
                continue;
            }
            let mut clips: Vec<_> = sources
                .iter()
                .filter(|(clip, _)| clip.track == track)
                .cloned()
                .collect();
            if clips.len() != self.clips.iter().filter(|clip| clip.track == track).count() {
                continue;
            }
            clips.sort_by_key(|(clip, _)| clip.offset_millis);
            changed |= self.place_track_clips(track, clips, None);
        }
        changed
    }

    /// Preserves free-placement gaps and pushes colliding clips after their predecessor.
    fn place_track_clips(
        &mut self,
        track: usize,
        clips: Vec<(ClipPlacement, TimelineSource)>,
        moved: Option<(&str, u64)>,
    ) -> bool {
        let close_gaps = self.snap && track == self.tracks.primary();
        let mut end = 0_u64;
        let mut changed = false;
        for (clip, source) in clips {
            let requested = moved
                .filter(|(id, _)| *id == clip.id)
                .map_or(clip.offset_millis, |(_, offset)| offset);
            let offset = if close_gaps && self.open_gap != Some(clip.id.as_str()) {
                end
            } else {
                requested.max(end)
            };
            let placement = self
                .clips
                .iter_mut()
                .find(|item| item.id == clip.id)
                .unwrap();
            changed |= placement.offset_millis != offset;
            placement.offset_millis = offset;
            end = offset.saturating_add(scissors_core::project_timeline::clip_duration_millis(
                &source,
            ));
        }
        changed
    }

    /// Inserts a moved clip between its neighbors without overlapping them.
    fn place_moved_project_clip(&mut self, id: &str, offset_millis: u64) -> bool {
        let Some(track) = self
            .clips
            .iter()
            .find(|clip| clip.id == id)
            .map(|clip| clip.track)
        else {
            return false;
        };
        let mut clips: Vec<_> = self
            .project_timeline_clips()
            .into_iter()
            .filter(|(clip, _)| clip.track == track)
            .collect();
        // Do not rearrange a track until every clip has a known duration.
        if clips.len() != self.clips.iter().filter(|clip| clip.track == track).count() {
            return false;
        }
        clips.sort_by_key(|(clip, _)| clip.offset_millis);
        let Some(index) = clips.iter().position(|(clip, _)| clip.id == id) else {
            return false;
        };
        let moved = clips.remove(index);
        let insertion = clips
            .iter()
            .position(|(clip, source)| {
                let midpoint = clip.offset_millis.saturating_add(
                    scissors_core::project_timeline::clip_duration_millis(source) / 2,
                );
                midpoint > offset_millis
            })
            .unwrap_or(clips.len());
        clips.insert(insertion, moved);
        self.place_track_clips(track, clips, Some((id, offset_millis)))
    }

    /// Settings alone historically do not enter history. Only changes that move
    /// placements record the configuration and all neighbor moves together.
    pub(super) fn settings(
        &mut self,
        id: &str,
        update: impl FnOnce(&mut ConversionConfig) -> bool,
    ) -> bool {
        self.settings_batch([(
            id,
            |config: &mut ConversionConfig, _: Option<&SourceMetadata>| update(config),
        )])
    }

    pub(super) fn settings_batch(
        &mut self,
        updates: impl IntoIterator<
            Item = (
                impl AsRef<str>,
                impl FnOnce(&mut ConversionConfig, Option<&SourceMetadata>) -> bool,
            ),
        >,
    ) -> bool {
        if self.is_processing {
            return false;
        }
        let before = self.snapshot();
        let mut changed = false;
        for (id, update) in updates {
            let id = id.as_ref();
            if self.project_clip_locked(id) {
                continue;
            }
            let metadata = self.source_metadata.metadata_for(id);
            if let Some(file) = self.file_queue.file_by_id_mut(id) {
                let mut config = file.config.clone();
                if update(&mut config, metadata) && config != file.config {
                    file.config = config;
                    changed = true;
                }
            }
        }
        if !changed {
            return false;
        }
        if self.reconcile() {
            self.history.push(before);
        } else {
            self.history.revision = self.history.revision.wrapping_add(1);
        }
        true
    }

    fn insert_library_clip(
        &mut self,
        source_id: &str,
        offset_millis: Option<u64>,
        track: Option<usize>,
    ) -> bool {
        if self.is_processing {
            return false;
        }
        let Some(mut file) = self.library.file_by_id(source_id).cloned() else {
            return false;
        };
        let Some(metadata) = self.source_metadata.metadata_for(source_id).cloned() else {
            return false;
        };
        let kind = metadata.source_kind();
        let track_kind = super::project_tracks::TrackKind::of(kind);
        let Some(track) = track
            .filter(|&index| {
                self.tracks
                    .get(index)
                    .is_some_and(|track| track.kind == track_kind && !track.locked)
            })
            .or_else(|| self.tracks.first_unlocked(track_kind))
        else {
            return false;
        };
        let duration = if kind == SourceKind::Image {
            5.0
        } else {
            preview_duration_seconds(Some(&metadata))
        };
        if duration <= 0.0 {
            return false;
        }
        let offset_millis = offset_millis.unwrap_or_else(|| {
            if kind == SourceKind::Audio {
                crate::numeric::rounded_f64_to_u64(self.playhead * 1000.0)
            } else {
                self.project_timeline_clips()
                    .iter()
                    .filter(|(placement, _)| placement.track == track)
                    .map(|(_, clip)| {
                        clip.offset_millis.saturating_add(
                            scissors_core::project_timeline::clip_duration_millis(clip),
                        )
                    })
                    .max()
                    .unwrap_or(0)
            }
        });
        file.id = self.next_file_id();
        file.output_name = "Untitled project".to_string();
        initialize_output_config(&mut file.config, Some(&metadata));
        file.config.end_time = Some(format_time(duration));
        let id = file.id.clone();
        self.clips.insert(
            self.clips.len(),
            ClipState {
                placement: ClipPlacement {
                    id: id.clone(),
                    source_id: source_id.to_string(),
                    offset_millis,
                    kind,
                    track,
                    muted: false,
                    unlinked: None,
                    speed: 1.0,
                    fades: (0, 0),
                },
                instance: file,
                metadata: Some(Box::new(metadata)),
            },
            self.file_queue,
            self.source_metadata,
        );
        self.file_queue.select_existing_file(&id);
        true
    }

    fn remove_project_clips(&mut self, ids: &[&str]) -> bool {
        let mut removed = false;
        for &id in ids {
            if !self.project_clip_locked(id) && self.file_queue.file_by_id(id).is_some() {
                removed |= self.remove_instance(id);
            }
        }
        if removed {
            self.file_queue
                .select_file(self.clips.last().map(|clip| clip.id.clone()));
        }
        removed
    }

    fn split_project_clip_at_playhead(&mut self) -> bool {
        if self.is_processing || self.export_open {
            return false;
        }
        let Some(id) = self.file_queue.selected_file_id() else {
            return false;
        };
        if self.project_clip_locked(id) {
            return false;
        }
        let Some(index) = self.clips.iter().position(|clip| clip.id == id) else {
            return false;
        };
        let Some((playhead, split_time)) = self.project_clip_playhead_time(index) else {
            return false;
        };
        let split_time = format_time(split_time);
        self.split_clip(
            index,
            crate::numeric::rounded_f64_to_u64(playhead * 1000.0),
            split_time.clone(),
            split_time,
        )
    }

    fn split_clip(
        &mut self,
        index: usize,
        offset: u64,
        left_end: String,
        right_start: String,
    ) -> bool {
        let mut right = self.clips[index].clone();
        let Some(mut file) = self.file_queue.file_by_id(&right.id).cloned() else {
            return false;
        };
        let Some(metadata) = self.source_metadata.metadata_for(&right.id).cloned() else {
            return false;
        };
        let left_id = right.id.clone();
        file.id = self.next_file_id();
        if let Some(selection) = &mut self.cleanup_selection
            && selection.contains(&left_id)
        {
            selection.insert(file.id.clone());
        }
        self.livestream.record_split(&left_id, &file.id);
        file.config.start_time = Some(right_start);
        right.offset_millis = offset;
        // The fades stay at the outer edges.
        right.fades.0 = 0;
        self.clips.placement_mut(index).fades.1 = 0;
        self.file_queue
            .file_by_id_mut(&left_id)
            .unwrap()
            .config
            .end_time = Some(left_end);
        self.clips.insert(
            index + 1,
            ClipState {
                placement: right,
                instance: file,
                metadata: Some(Box::new(metadata)),
            },
            self.file_queue,
            self.source_metadata,
        );
        true
    }

    fn cut_project_track_at_playhead(&mut self, leading: bool) -> bool {
        if self.is_processing || self.export_open {
            return false;
        }
        let Some(track) = self.file_queue.selected_file_id().and_then(|id| {
            self.clips
                .iter()
                .find(|clip| clip.id == id)
                .map(|clip| clip.track)
        }) else {
            return false;
        };
        if self.tracks.get(track).is_none_or(|track| track.locked) {
            return false;
        }
        let Some((index, (playhead, source_time))) = self
            .clips
            .iter()
            .enumerate()
            .filter(|(_, clip)| clip.track == track)
            .find_map(|(index, _)| Some((index, self.project_clip_playhead_time(index)?)))
        else {
            return false;
        };
        let id = self.clips[index].id.clone();
        if self.file_queue.file_by_id(&id).is_none() {
            return false;
        }
        let config = &mut self.file_queue.file_by_id_mut(&id).unwrap().config;
        if leading {
            config.start_time = Some(format_time(source_time));
            self.clips.placement_mut(index).offset_millis =
                crate::numeric::rounded_f64_to_u64(playhead * 1000.0);
        } else {
            config.end_time = Some(format_time(source_time));
        }
        self.file_queue.select_existing_file(&id);
        true
    }

    fn project_clip_playhead_time(&self, index: usize) -> Option<(f64, f64)> {
        let clip = self.clips.get(index)?;
        let source = self
            .project_timeline_clips()
            .into_iter()
            .find(|(placement, _)| placement.id == clip.id)?
            .1;
        let playhead = self.playhead;
        let offset = Duration::from_millis(clip.offset_millis).as_secs_f64();
        let length = scissors_core::clip_time::duration_seconds(&source);
        if !playhead.is_finite() || playhead - offset < 0.05 || offset + length - playhead < 0.05 {
            return None;
        }
        Some((
            playhead,
            scissors_core::clip_time::source_time(&source, playhead),
        ))
    }

    fn project_timeline_clips(&self) -> Vec<(ClipPlacement, scissors_core::types::TimelineSource)> {
        sources(
            self.clips,
            self.tracks,
            self.file_queue,
            self.source_metadata,
        )
    }

    fn trim_project_clip(
        &mut self,
        id: &str,
        leading: bool,
        project_time: f64,
        initial_start: f64,
        initial_offset: u64,
    ) -> bool {
        if self.is_processing || !project_time.is_finite() || self.project_clip_locked(id) {
            return false;
        }
        let Some(index) = self.clips.iter().position(|clip| clip.id == id) else {
            return false;
        };
        let placement = &self.clips[index];
        let Some(metadata) = self.source_metadata.metadata_for(id) else {
            return false;
        };
        let duration = if placement.kind == SourceKind::Image {
            5.0
        } else {
            preview_duration_seconds(Some(metadata))
        };
        let offset = std::time::Duration::from_millis(initial_offset).as_secs_f64();
        let speed = placement.speed;
        let Some(file) = self.file_queue.file_by_id_mut(id) else {
            return false;
        };
        let trim_start = file
            .config
            .start_time
            .as_deref()
            .map_or(0.0, parse_time_to_seconds);
        let trim_end = file
            .config
            .end_time
            .as_deref()
            .map_or(duration, parse_time_to_seconds);
        if leading {
            let lower = offset.mul_add(-speed, initial_start).max(0.0);
            let next = (project_time - offset)
                .mul_add(speed, initial_start)
                .clamp(lower, (trim_end - 0.05).max(lower));
            let start = format_time(next);
            let next_offset = crate::numeric::rounded_f64_to_u64(
                (offset + (next - initial_start) / speed).max(0.0) * 1000.0,
            );
            if (parse_time_to_seconds(&start) - trim_start).abs() < f64::EPSILON
                && self.clips[index].offset_millis == next_offset
            {
                return false;
            }
            file.config.start_time = Some(start);
            self.clips.placement_mut(index).offset_millis = next_offset;
        } else {
            let next = (project_time - offset)
                .mul_add(speed, trim_start)
                .clamp(trim_start + 0.05, duration.max(trim_start + 0.05));
            let end = format_time(next);
            if (parse_time_to_seconds(&end) - trim_end).abs() < f64::EPSILON {
                return false;
            }
            file.config.end_time = Some(end);
        }
        true
    }

    fn roll_project_boundary(
        &mut self,
        left: &str,
        right: &str,
        boundary: &RollBoundary,
        time: f64,
    ) -> bool {
        if !time.is_finite() || self.project_clip_locked(left) || self.project_clip_locked(right) {
            return false;
        }
        let Some(right_index) = self.clips.iter().position(|clip| clip.id == right) else {
            return false;
        };
        if !self
            .clips
            .iter()
            .any(|clip| clip.id == left && clip.track == self.clips[right_index].track)
        {
            return false;
        }
        let (Some(left_file), Some(right_file)) = (
            self.file_queue.file_by_id(left),
            self.file_queue.file_by_id(right),
        ) else {
            return false;
        };
        let (min, max) = boundary.delta_range();
        let delta = (time - boundary.seam).clamp(min, max);
        let mut left_source = boundary.left.source.clone();
        let moved = delta.abs() >= 0.0005;
        if moved {
            left_source.config.end_time =
                Some(boundary.left.source_bound(boundary.left.trim_end + delta));
        }
        let offset = left_source
            .offset_millis
            .saturating_add(scissors_core::clip_time::duration_millis(&left_source));
        let right_start = if moved {
            let actual_delta = Duration::from_millis(offset).as_secs_f64() - boundary.seam;
            Some(
                boundary
                    .right
                    .source_bound(boundary.right.trim_start + actual_delta.clamp(min, max)),
            )
        } else {
            // Recover the original trim, including unset bounds, at the original seam.
            boundary.right.source.config.start_time.clone()
        };
        let left_end = left_source.config.end_time;
        if left_file.config.end_time == left_end
            && right_file.config.start_time == right_start
            && self.clips[right_index].offset_millis == offset
        {
            return false;
        }
        self.file_queue
            .file_by_id_mut(left)
            .unwrap()
            .config
            .end_time = left_end;
        self.file_queue
            .file_by_id_mut(right)
            .unwrap()
            .config
            .start_time = right_start;
        self.clips.placement_mut(right_index).offset_millis = offset;
        true
    }

    fn set_project_clip_speed(&mut self, id: &str, speed: f64) -> bool {
        if self.is_processing
            || self.project_clip_locked(id)
            || !speed.is_finite()
            || !(0.5..=20.0).contains(&speed)
        {
            return false;
        }
        let Some(clip) = self.clips.iter_mut().find(|clip| clip.id == id) else {
            return false;
        };
        if (clip.speed - speed).abs() < f64::EPSILON {
            return false;
        }
        if let Some(clip) = self.clips.iter_mut().find(|clip| clip.id == id) {
            clip.speed = speed;
        }
        true
    }

    fn move_project_clip(&mut self, id: &str, offset_millis: u64) -> bool {
        if self.is_processing || self.project_clip_locked(id) {
            return false;
        }
        self.place_moved_project_clip(id, offset_millis)
    }

    fn add_project_track(&mut self, kind: TrackKind) -> bool {
        if self.is_processing {
            return false;
        }
        self.tracks.push(Track::new(kind));
        true
    }

    fn remove_project_track(&mut self, index: usize) -> bool {
        let Some(track) = self.tracks.get(index).copied() else {
            return false;
        };
        if self.is_processing || track.locked || self.tracks.count(track.kind) < 2 {
            return false;
        }
        let ids: Vec<_> = self
            .clips
            .iter()
            .filter(|clip| clip.track == index)
            .map(|clip| clip.id.clone())
            .collect();
        for id in ids {
            self.remove_instance(&id);
        }
        self.tracks.remove(index);
        for clip in self.clips.iter_mut() {
            if clip.track > index {
                clip.track -= 1;
            }
        }
        if self.file_queue.selected_file().is_none() {
            self.file_queue
                .select_file(self.clips.last().map(|clip| clip.id.clone()));
        }
        true
    }

    fn toggle_project_track(&mut self, index: usize, toggle: TrackToggle) -> bool {
        if self.is_processing || index >= self.tracks.len() {
            return false;
        }
        let track = &mut self.tracks[index];
        let flag = match toggle {
            TrackToggle::Hidden => &mut track.hidden,
            TrackToggle::Muted => &mut track.muted,
            TrackToggle::Locked => &mut track.locked,
        };
        *flag = !*flag;
        true
    }

    fn project_clip_locked(&self, id: &str) -> bool {
        clip_locked(self.clips, self.tracks, id)
    }

    fn move_project_clip_to_track(&mut self, id: &str, track: usize) -> bool {
        if self.is_processing || self.project_clip_locked(id) {
            return false;
        }
        let Some(target) = self.tracks.get(track).copied() else {
            return false;
        };
        let Some(clip) = self.clips.iter_mut().find(|clip| clip.id == id) else {
            return false;
        };
        if clip.track == track || target.locked || target.kind != TrackKind::of(clip.kind) {
            return false;
        }
        clip.track = track;
        true
    }

    fn snapshot(&self) -> TimelineSnapshot {
        TimelineSnapshot {
            draft_speed: (self.livestream.generation, self.livestream.applied_speed),
            workspace: self.clips.capture(self.file_queue, self.source_metadata),
            tracks: self.tracks.clone(),
            selected: self.file_queue.selected_file_id().map(str::to_string),
        }
    }

    pub(super) fn undo_timeline_edit(&mut self) -> bool {
        if self.is_processing {
            return false;
        }
        let Some(snapshot) = self.history.undo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.history.redo.push(current);
        self.history.revision = self.history.revision.wrapping_add(1);
        self.restore_snapshot(snapshot);
        true
    }

    pub(super) fn redo_timeline_edit(&mut self) -> bool {
        if self.is_processing {
            return false;
        }
        let Some(snapshot) = self.history.redo.pop() else {
            return false;
        };
        let current = self.snapshot();
        self.history.undo.push(current);
        self.history.revision = self.history.revision.wrapping_add(1);
        self.restore_snapshot(snapshot);
        true
    }

    fn restore_snapshot(&mut self, snapshot: TimelineSnapshot) {
        if snapshot.draft_speed.0 == self.livestream.generation {
            self.livestream.applied_speed = snapshot.draft_speed.1;
        }
        self.clips
            .restore(snapshot.workspace, self.file_queue, self.source_metadata);
        self.file_queue.select_file(snapshot.selected);
        *self.tracks = snapshot.tracks;
    }
}

pub(super) fn clip_locked(clips: &[ClipPlacement], tracks: &Tracks, id: &str) -> bool {
    clips
        .iter()
        .find(|clip| clip.id == id)
        .and_then(|clip| tracks.get(clip.track))
        .is_some_and(|track| track.locked)
}

pub(super) fn sources(
    clips: &ProjectClips,
    tracks: &Tracks,
    files: &FileQueue,
    metadata: &SourceMetadataStore,
) -> Vec<(ClipPlacement, scissors_core::types::TimelineSource)> {
    clips
        .with_instances(files)
        .filter_map(|(placement, file)| {
            let metadata = metadata.metadata_for(&placement.id)?;
            let track = tracks.get(placement.track);
            let source = scissors_core::types::TimelineSource {
                path: file.path.clone(),
                kind: match placement.kind {
                    SourceKind::Video => "video",
                    SourceKind::Audio => "audio",
                    SourceKind::Image => "image",
                }
                .to_string(),
                offset_millis: placement.offset_millis,
                duration_millis: crate::numeric::rounded_f64_to_u64(
                    if placement.kind == SourceKind::Image {
                        5.0
                    } else {
                        preview_duration_seconds(Some(metadata))
                    } * 1000.0,
                ),
                muted: placement.muted || track.is_some_and(|track| track.muted),
                speed: placement.speed,
                hidden: track.is_some_and(|track| track.hidden),
                fade_in_millis: placement.fades.0,
                fade_out_millis: placement.fades.1,
                config: Box::new(core_config_from_gpui(&file.config)),
            };
            Some((placement.clone(), source))
        })
        .collect()
}

/// The shift that moves the closest of `edges` onto a target within `threshold`, or zero.
fn snap_shift(edges: &[f64], targets: &[f64], threshold: f64) -> f64 {
    let mut best: Option<f64> = None;
    for edge in edges {
        for target in targets {
            let shift = target - edge;
            if shift.abs() <= threshold && best.is_none_or(|best| shift.abs() < best.abs()) {
                best = Some(shift);
            }
        }
    }
    best.unwrap_or(0.0)
}

/// Edges this close, in milliseconds, count as aligned. Trims round through source time, so
/// a snapped retimed edge can land a millisecond off its target.
const GUIDE_TOLERANCE_MILLIS: u64 = 1;

/// Smart guides: the project times, in seconds and ascending, where a start or end edge of a
/// clip in `ids` lines up with a start or end edge of a clip on another track.
pub(super) fn smart_guides(clips: &[(ClipPlacement, TimelineSource)], ids: &[&str]) -> Vec<f64> {
    let edges = |source: &TimelineSource| {
        let start = source.offset_millis;
        [
            start,
            start.saturating_add(scissors_core::project_timeline::clip_duration_millis(
                source,
            )),
        ]
    };
    let mut guides: Vec<u64> = Vec::new();
    for (edited, edited_source) in clips
        .iter()
        .filter(|(clip, _)| ids.contains(&clip.id.as_str()))
    {
        for (_, other_source) in clips
            .iter()
            .filter(|(clip, _)| clip.track != edited.track && !ids.contains(&clip.id.as_str()))
        {
            for edge in edges(edited_source) {
                guides.extend(
                    edges(other_source)
                        .into_iter()
                        .filter(|target| target.abs_diff(edge) <= GUIDE_TOLERANCE_MILLIS),
                );
            }
        }
    }
    guides.sort_unstable();
    guides.dedup_by(|next, kept| next.abs_diff(*kept) <= GUIDE_TOLERANCE_MILLIS);
    guides
        .into_iter()
        .map(|millis| Duration::from_millis(millis).as_secs_f64())
        .collect()
}

/// A clip's start and length in project seconds.
pub(super) fn clip_extent(source: &TimelineSource) -> (f64, f64) {
    (
        std::time::Duration::from_millis(source.offset_millis).as_secs_f64(),
        std::time::Duration::from_millis(scissors_core::project_timeline::clip_duration_millis(
            source,
        ))
        .as_secs_f64(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected_settings(
        root: &mut ScissorsRoot,
        update: impl FnOnce(&mut ConversionConfig) -> bool,
    ) -> bool {
        let id = root.file_queue.selected_file_id().unwrap().to_string();
        root.timeline_editor().settings(&id, update)
    }

    fn insert(root: &mut ScissorsRoot, offset: u64) -> String {
        assert!(root.timeline_editor().apply(TimelineEdit::Insert {
            source: "source",
            offset: Some(offset),
            track: None
        }));
        root.project.clips.last().unwrap().id.clone()
    }

    #[test]
    fn snapping_picks_the_closest_target_within_the_threshold() {
        // The trailing edge (9.8) is closer to 10 than the leading edge (2.3) is to 2.
        assert!((snap_shift(&[2.3, 9.8], &[2.0, 10.0], 0.5) - 0.2).abs() < 1e-9);
        assert!((snap_shift(&[2.3], &[3.0], 0.5)).abs() < f64::EPSILON);
        assert!((snap_shift(&[5.0], &[], 0.5)).abs() < f64::EPSILON);
    }

    #[test]
    fn gesture_snapping_uses_other_clip_edges_on_every_track() {
        let mut root = super::super::project::tests::project();
        // Primary clips span 3–13 s and 20–30 s; the overlay clip spans 50–60 s.
        let primary = insert(&mut root, 3_000);
        insert(&mut root, 20_000);
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 50_000, 2));
        let secondary = root.project.clips.last().unwrap().id.clone();
        root.preview_ui.timeline_smart_guides = true;
        let shift = |root: &mut ScissorsRoot, id: &str, edges: &[f64]| {
            root.timeline_editor().gesture_snap_shift(&[id], edges, 0.5)
        };
        let close = |actual: f64, expected: f64| (actual - expected).abs() < 1e-9;

        assert!(close(shift(&mut root, &primary, &[0.25]), -0.25));
        assert!(close(shift(&mut root, &primary, &[19.75]), 0.25));
        assert!(close(shift(&mut root, &primary, &[30.25]), -0.25));
        // A clip never snaps to its own edges, but does snap to other tracks.
        assert!(close(shift(&mut root, &primary, &[3.25, 50.25]), -0.25));
        assert!(close(shift(&mut root, &secondary, &[20.25]), -0.25));
        assert!(close(shift(&mut root, &secondary, &[13.4]), -0.4));
        assert!(close(shift(&mut root, &secondary, &[16.5]), 0.0));

        root.preview_ui.timeline_smart_guides = false;
        assert!(close(shift(&mut root, &secondary, &[20.25]), 0.0));
    }

    #[test]
    fn overlay_moves_and_trims_snap_both_edges_to_other_tracks() {
        let mut root = super::super::project::tests::project();
        // Primary clips span 0–10 s and 10–20 s; overlays span 5–15 s and 15–25 s.
        insert(&mut root, 0);
        insert(&mut root, 10_000);
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 5_000, 2));
        let early = root.project.clips.last().unwrap().id.clone();
        assert!(root.add_library_clip_on_track("source", 15_000, 2));
        let late = root.project.clips.last().unwrap().id.clone();
        root.preview_ui.timeline_smart_guides = true;
        let time = |seconds| GestureTime {
            seconds,
            snap_tolerance: 0.3,
        };
        let offset = |root: &ScissorsRoot, id: &str| {
            root.project
                .clips
                .iter()
                .find(|clip| clip.id == id)
                .unwrap()
                .offset_millis
        };
        let guides =
            |root: &ScissorsRoot, id: &str| smart_guides(&root.project_timeline_clips(), &[id]);

        // Resizing an end edge snaps it to the primary seam at 10 s.
        assert!(root.timeline_editor().trim_gesture(
            &EditGesture::default(),
            &early,
            false,
            time(10.2),
            0.0,
            5_000
        ));
        let config = &root.file_queue.file_by_id(&early).unwrap().config;
        assert_eq!(config.end_time.as_deref(), Some(format_time(5.0).as_str()));
        assert_eq!(guides(&root, &early), [10.0]);

        // Resizing a start edge snaps it to the primary end at 20 s.
        assert!(root.timeline_editor().trim_gesture(
            &EditGesture::default(),
            &late,
            true,
            time(19.8),
            0.0,
            15_000
        ));
        assert_eq!(offset(&root, &late), 20_000);
        assert_eq!(guides(&root, &late), [20.0]);

        // Moving the 5 s clip snaps whichever edge is closest.
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::Remove(&[&early]))
        );
        let gesture = EditGesture::default();
        assert!(
            root.timeline_editor()
                .move_gesture(&gesture, &late, time(4.8), 5.0)
        );
        assert_eq!(offset(&root, &late), 5_000, "the end edge snaps to 10 s");
        assert_eq!(guides(&root, &late), [10.0]);
        assert!(
            root.timeline_editor()
                .move_gesture(&gesture, &late, time(10.1), 5.0)
        );
        assert_eq!(offset(&root, &late), 10_000, "the start edge snaps to 10 s");
        assert_eq!(guides(&root, &late), [10.0]);
        assert!(
            root.timeline_editor()
                .move_gesture(&gesture, &late, time(30.0), 5.0)
        );
        assert_eq!(offset(&root, &late), 30_000);
        assert!(guides(&root, &late).is_empty());
    }

    #[test]
    fn main_track_clips_snap_to_overlays_unless_snap_closes_their_gaps() {
        let mut root = super::super::project::tests::project();
        // The primary clip spans 0–10 s and the overlay 13–23 s.
        let primary = insert(&mut root, 0);
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 13_000, 2));
        root.preview_ui.timeline_smart_guides = true;
        let time = |seconds| GestureTime {
            seconds,
            snap_tolerance: 0.3,
        };
        let gesture = EditGesture::default();

        // With gaps kept, the main clip's start edge lands on the overlay's start.
        assert!(
            root.timeline_editor()
                .move_gesture(&gesture, &primary, time(12.8), 10.0)
        );
        assert_eq!(root.project.clips[0].offset_millis, 13_000);
        assert_eq!(
            smart_guides(&root.project_timeline_clips(), &[&primary]),
            [13.0, 23.0]
        );
        // Its start trim snaps to the overlay's start as well.
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &primary,
                offset: 10_000
            }
        ));
        assert!(root.timeline_editor().trim_gesture(
            &EditGesture::default(),
            &primary,
            true,
            time(12.9),
            0.0,
            10_000
        ));
        assert_eq!(root.project.clips[0].offset_millis, 13_000);

        // Snap closes the main track's gaps, so its only clip returns to the start.
        root.toggle_timeline_snap();
        assert_eq!(root.project.clips[0].offset_millis, 0);
        assert!(
            !root
                .timeline_editor()
                .move_gesture(&gesture, &primary, time(12.8), 7.0)
        );
        assert_eq!(root.project.clips[0].offset_millis, 0);
    }

    #[test]
    fn smart_guides_only_mark_edges_shared_with_other_tracks() {
        let mut root = super::super::project::tests::project();
        // Primary clips span 0–10 s and 10–20 s; overlays span 10–20 s and 30–40 s.
        let first = insert(&mut root, 0);
        let second = insert(&mut root, 10_000);
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 10_000, 2));
        let overlay = root.project.clips.last().unwrap().id.clone();
        assert!(root.add_library_clip_on_track("source", 30_000, 2));
        let clips = root.project_timeline_clips();

        // The shared 10 s seam on the primary track is not a guide by itself.
        assert_eq!(smart_guides(&clips, &[&first]), [10.0]);
        assert_eq!(smart_guides(&clips, &[&second]), [10.0, 20.0]);
        assert_eq!(smart_guides(&clips, &[&overlay]), [10.0, 20.0]);
        // Clips edited together are not each other's targets.
        assert_eq!(smart_guides(&clips, &[&second, &overlay]), [10.0]);
        assert!(smart_guides(&clips, &["missing"]).is_empty());
    }

    #[test]
    fn primary_trim_snaps_to_playhead_and_undo_restores_neighbor_placement() {
        let mut root = super::super::project::tests::project();
        let first = insert(&mut root, 0);
        insert(&mut root, 10_000);
        root.preview_ui.timeline_snap = true;
        root.preview_ui.timeline_smart_guides = true;
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
        let before = root.timeline_editor().snapshot();
        let gesture = EditGesture::default();

        for (playhead_percent, seconds, expected_offset) in [(0.2, 4.2, 4_000), (0.3, 5.8, 6_000)] {
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(playhead_percent);
            assert!(root.timeline_editor().trim_gesture(
                &gesture,
                &first,
                false,
                GestureTime {
                    seconds,
                    snap_tolerance: 0.3
                },
                0.0,
                0,
            ));
            assert_eq!(root.project.clips[1].offset_millis, expected_offset);
        }

        let mut editor = root.timeline_editor();
        assert!(editor.undo_timeline_edit());
        assert!(editor.snapshot() == before);
        assert!(editor.redo_timeline_edit());
        assert_eq!(editor.clips[1].offset_millis, 6_000);
    }

    #[test]
    fn discrete_edits_restore_all_linked_state_and_ignore_rejections() {
        let mut root = super::super::project::tests::project();
        let first = insert(&mut root, 3_000);
        let second = insert(&mut root, 30_000);
        assert!(selected_settings(&mut root, |config| {
            config.audio_volume = 37;
            true
        }));
        let before = root.timeline_editor().snapshot();
        assert!(root.timeline_editor().apply(TimelineEdit::Speed {
            id: &first,
            speed: 0.5
        }));
        let after = root.timeline_editor().snapshot();
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == before);
        assert!(!root.timeline_editor().apply(TimelineEdit::Speed {
            id: &first,
            speed: 1.0
        }));
        assert!(
            !root
                .timeline_editor()
                .apply(TimelineEdit::Remove(&["missing"]))
        );
        assert!(root.project.history.can_redo());
        assert!(root.timeline_editor().redo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == after);
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::Remove(&[&second]))
        );
        assert!(root.source_metadata.metadata_for(&second).is_none());
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == after);
        assert!(root.remove_library_source("source"));
        assert!(root.file_queue.file_by_id(&first).is_some());
    }

    #[test]
    fn gesture_groups_move_trim_cross_track_and_neighbor_placement() {
        let mut root = super::super::project::tests::project();
        let first = insert(&mut root, 0);
        let second = insert(&mut root, 10_000);
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::AddTrack(TrackKind::Video))
        );
        root.project.history.clear();
        let before = root.timeline_editor().snapshot();
        let gesture = EditGesture::default();
        for offset in [2_000, 4_000, 6_000] {
            assert!(
                root.timeline_editor()
                    .gesture(&gesture, TimelineEdit::Move { id: &first, offset })
            );
        }
        assert_eq!(root.project.clips[1].offset_millis, 16_000);
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::MoveToTrack {
                id: &first,
                track: 2
            }
        ));
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Trim {
                id: &first,
                leading: true,
                time: 7.0,
                initial_start: 0.0,
                initial_offset: 6_000
            }
        ));
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Trim {
                id: &first,
                leading: false,
                time: 10.0,
                initial_start: 1.0,
                initial_offset: 7_000
            }
        ));
        let after = root.timeline_editor().snapshot();
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == before);
        assert!(!root.project.history.can_undo());
        assert!(root.timeline_editor().redo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == after);
        // Reusing a gesture after undo/redo starts a fresh group.
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &second,
                offset: 40_000
            }
        ));
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == after);
    }

    #[test]
    fn rejected_and_noop_gestures_preserve_redo_and_locks() {
        let mut root = super::super::project::tests::project();
        let id = insert(&mut root, 0);
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::AddTrack(TrackKind::Video))
        );
        assert!(root.timeline_editor().undo_timeline_edit());
        let gesture = EditGesture::default();
        assert!(
            !root
                .timeline_editor()
                .gesture(&gesture, TimelineEdit::Move { id: &id, offset: 0 })
        );
        assert!(!root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Trim {
                id: &id,
                leading: false,
                time: 10.0,
                initial_start: 0.0,
                initial_offset: 0
            }
        ));
        assert!(
            !root
                .timeline_editor()
                .gesture(&gesture, TimelineEdit::MoveToTrack { id: &id, track: 1 })
        );
        root.project.tracks[0].locked = true;
        assert!(!root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &id,
                offset: 2_000
            }
        ));
        assert!(!root.timeline_editor().apply(TimelineEdit::Speed {
            id: &id,
            speed: 2.0
        }));
        assert!(!selected_settings(&mut root, |config| {
            config.start_time = Some(format_time(1.0));
            true
        }));
        assert!(root.project.history.can_redo());
        root.project.tracks[0].locked = false;
        let before = root.timeline_editor().snapshot();
        assert!(!selected_settings(&mut root, |config| {
            config.end_time = Some(format_time(3.0));
            false
        }));
        assert!(root.timeline_editor().snapshot() == before);
        assert!(root.project.history.can_redo());
    }

    #[test]
    fn settings_record_only_placement_changes_and_undo_configuration_with_neighbors() {
        let mut root = super::super::project::tests::project();
        let first = insert(&mut root, 0);
        insert(&mut root, 10_000);
        root.file_queue.select_existing_file(&first);
        root.project.history.clear();
        assert!(selected_settings(&mut root, |config| {
            config.audio_volume = 37;
            true
        }));
        assert!(!root.project.history.can_undo());
        // Free placement keeps gaps, but expanding a clip must push its neighbor.
        assert!(root.timeline_editor().apply(TimelineEdit::Speed {
            id: &first,
            speed: 0.5
        }));
        root.project.history.clear();
        root.preview_ui.timeline_snap = true;
        let before = root.timeline_editor().snapshot();
        assert!(selected_settings(&mut root, |config| {
            config.end_time = Some(format_time(6.0));
            true
        }));
        assert_eq!(root.project.clips[1].offset_millis, 12_000);
        let after = root.timeline_editor().snapshot();
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == before);
        assert!(!selected_settings(&mut root, |_| true));
        root.normalize_selected_config();
        assert!(root.project.history.can_redo());
        assert!(root.timeline_editor().redo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == after);
    }

    #[test]
    fn split_source_instants_agree_with_renderer_including_millisecond_serialization() {
        for speed in [0.5, 1.0, 2.0, 20.0] {
            for elapsed in [0.8746, 0.875, 2.875, 3.3334] {
                let mut root = super::super::project::tests::project();
                let id = insert(&mut root, 3_125);
                selected_settings(&mut root, |config| {
                    config.start_time = Some("00:00:01.125".to_string());
                    config.end_time = Some("00:00:09.875".to_string());
                    config.cut_segments = [("2", "3"), ("5", "6.25")]
                        .into_iter()
                        .map(|(start, end)| crate::settings::CutSegment {
                            start_time: start.to_string(),
                            end_time: end.to_string(),
                        })
                        .collect();
                    true
                });
                root.timeline_editor()
                    .apply(TimelineEdit::Speed { id: &id, speed });
                let time = 3.125 + elapsed / speed;
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 30.0, None, None);
                let _ = root
                    .preview_ui
                    .playback
                    .test_clock_mut()
                    .seek_once_to_percent(time / 30.0);
                let actual_time = root.displayed_project_time();
                let source = root.project_sources().remove(0);
                let expected = scissors_core::clip_time::source_time(&source, actual_time);
                let mut args = Vec::new();
                scissors_core::project_timeline::add_graph(
                    &mut args,
                    &[source],
                    &scissors_core::project_timeline::RenderWindow {
                        width: 64,
                        height: 36,
                        fps: 30,
                        start: actual_time,
                        end: actual_time + 0.01,
                        video: true,
                        audio: true,
                        realtime: false,
                    },
                );
                assert_eq!(&args[..2], &["-ss".to_string(), format!("{expected:.6}")]);
                if elapsed / speed < 0.05 {
                    // Rendering has no editing minimum; these fast seeks remain ineligible.
                    assert!(!root.timeline_editor().apply(TimelineEdit::Split));
                    continue;
                }
                assert!(
                    root.timeline_editor().apply(TimelineEdit::Split),
                    "speed={speed} elapsed={elapsed}"
                );
                let left = &root.file_queue.file_by_id(&id).unwrap().config;
                let right = &root
                    .file_queue
                    .file_by_id(&root.project.clips[1].id)
                    .unwrap()
                    .config;
                assert_eq!(
                    left.end_time.as_deref(),
                    Some(format_time(expected).as_str())
                );
                assert_eq!(left.end_time, right.start_time);
                assert!(
                    (parse_time_to_seconds(right.start_time.as_deref().unwrap()) - expected).abs()
                        <= 0.000_501
                );
            }
        }
    }

    #[test]
    fn cuts_and_removed_segments_restore_configuration_and_spacing_together() {
        for leading in [false, true] {
            let mut root = super::super::project::tests::project();
            let first = insert(&mut root, 0);
            insert(&mut root, 10_000);
            root.file_queue.select_existing_file(&first);
            root.preview_ui.timeline_snap = true;
            *root.preview_ui.playback.test_clock_mut() =
                preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(0.2);
            let before = root.timeline_editor().snapshot();
            assert!(root.timeline_editor().apply(TimelineEdit::Cut { leading }));
            assert_eq!(
                root.project.clips[1].offset_millis,
                if leading { 6_000 } else { 4_000 }
            );
            let after = root.timeline_editor().snapshot();
            assert!(root.timeline_editor().undo_timeline_edit());
            assert!(root.timeline_editor().snapshot() == before);
            assert!(root.timeline_editor().redo_timeline_edit());
            assert!(root.timeline_editor().snapshot() == after);
        }
        let mut root = super::super::project::tests::project();
        let first = insert(&mut root, 0);
        insert(&mut root, 10_000);
        root.file_queue.select_existing_file(&first);
        root.timeline_editor().apply(TimelineEdit::Speed {
            id: &first,
            speed: 2.0,
        });
        root.preview_ui.timeline_snap = true;
        let before = root.timeline_editor().snapshot();
        assert!(selected_settings(&mut root, |config| {
            config.cut_segments = vec![crate::settings::CutSegment {
                start_time: "2".to_string(),
                end_time: "4".to_string(),
            }];
            true
        }));
        assert_eq!(root.project.clips[1].offset_millis, 4_000);
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == before);
        assert!(root.project.history.can_redo());
        let output_before = root.file_queue.selected_file().unwrap().config.clone();
        root.export_ui.open = true;
        root.update_config(&EditTarget::Project, |config| {
            config.audio_volume = 22;
            true
        });
        assert_eq!(
            root.file_queue.selected_file().unwrap().config,
            output_before
        );
        assert!(root.project.history.can_redo());
        root.export_ui.open = false;
        assert!(root.timeline_editor().redo_timeline_edit());
        let gesture = EditGesture::default();
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Trim {
                id: &first,
                leading: false,
                time: 4.5,
                initial_start: 0.0,
                initial_offset: 0
            }
        ));
        assert!(root.timeline_editor().undo_timeline_edit());
        assert_eq!(root.project.clips[1].offset_millis, 4_000);
    }

    #[test]
    fn removing_track_restores_membership_properties_metadata_and_selection() {
        let mut root = super::super::project::tests::project();
        let id = insert(&mut root, 0);
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::AddTrack(TrackKind::Video))
        );
        assert!(
            root.timeline_editor()
                .apply(TimelineEdit::MoveToTrack { id: &id, track: 2 })
        );
        let before = root.timeline_editor().snapshot();
        assert!(root.timeline_editor().apply(TimelineEdit::RemoveTrack(2)));
        assert!(root.project.clips.is_empty());
        assert!(root.timeline_editor().undo_timeline_edit());
        assert!(root.timeline_editor().snapshot() == before);
        assert!(root.timeline_editor().redo_timeline_edit());
        assert!(root.project.clips.is_empty());
    }
}

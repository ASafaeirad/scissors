//! Plan the entire review against a copy of V1 before changing anything. In particular,
//! a failed cut must never allocate a split id, record lineage or touch selection.
use super::{ClipPlacement, TimelineEditor, TimelineSource, format_time};
use crate::app::footage::{Finding, Suggestion, drafted, gap_start, main_track, seconds, union};
use scissors_core::clip_time::{duration_millis, project_time};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub(in crate::app) enum Review<'a> {
    Speech,
    Livestream {
        speed: f64,
        reviewed: &'a HashSet<String>,
        /// Clip and source second of each section to fade in.
        starts: &'a [(String, f64)],
    },
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(in crate::app) enum CutRefusal {
    #[error("V1 is locked. Unlock V1 to apply cuts.")]
    Locked,
    #[error("Media on V1 is still loading.")]
    Loading,
    #[error("Close the export dialog to apply cuts.")]
    ExportOpen,
    #[error("Wait for processing to finish before applying cuts.")]
    Processing,
    #[error("The clip at {0} would play outside the 0.5× to 20× speed range.")]
    Speed(String),
    #[error("The cut at {0} would leave less than 50 ms of footage.")]
    TooShort(String),
    #[error("The cut at {0} is too short to apply.")]
    EmptyCut(String),
    #[error("The clip at {0} has no sound to cut.")]
    Silent(String),
    #[error("V1 has changed. Check the clips and scan again.")]
    Changed,
    #[error("There are no cuts left to apply.")]
    Empty,
    #[error("Check the existing cuts in the clip at {0}.")]
    InvalidClip(String),
}

struct ClipEdit {
    id: String,
    offset: u64,
    speed: f64,
    trims: Vec<Trim>,
}

enum Trim {
    Start(String),
    End(String),
    Split {
        left: u64,
        end: String,
        start: String,
    },
    Remove,
}

impl Review<'_> {
    /// Retiming changes the space between section starts, but keeps existing gaps.
    /// Return the section starts on the retimed timeline, before cutting.
    fn retime(
        self,
        sources: &mut [(ClipPlacement, TimelineSource)],
    ) -> Result<Vec<f64>, CutRefusal> {
        let Self::Livestream {
            speed,
            reviewed,
            starts,
        } = self
        else {
            return Ok(Vec::new());
        };
        let mut old_end = 0;
        let mut end = 0;
        for (clip, source) in sources.iter_mut() {
            let gap = clip.offset_millis.saturating_sub(old_end);
            old_end = clip.offset_millis.saturating_add(duration_millis(source));
            if reviewed.contains(&clip.id) {
                source.speed *= speed;
                if !(0.5..=20.0).contains(&source.speed) {
                    return Err(CutRefusal::Speed(format_time(seconds(clip.offset_millis))));
                }
            }
            source.offset_millis = end + gap;
            end = source.offset_millis + duration_millis(source);
        }
        starts
            .iter()
            .map(|(id, time)| {
                let (_, source) = sources
                    .iter()
                    .find(|(clip, _)| clip.id == *id)
                    .ok_or(CutRefusal::Changed)?;
                Ok(project_time(source, *time))
            })
            .collect()
    }
}

impl TimelineEditor<'_> {
    pub(in crate::app) fn apply_reviewed_cuts(
        &mut self,
        items: &[Suggestion],
        review: Review<'_>,
    ) -> Result<(), CutRefusal> {
        let primary = self.tracks.primary();
        if self.is_processing {
            return Err(CutRefusal::Processing);
        }
        if self.export_open {
            return Err(CutRefusal::ExportOpen);
        }
        if self.tracks[primary].locked {
            return Err(CutRefusal::Locked);
        }
        let mut sources = self.project_timeline_clips();
        sources.retain(|(clip, _)| clip.track == primary);
        if sources.len()
            != self
                .clips
                .iter()
                .filter(|clip| clip.track == primary)
                .count()
        {
            return Err(CutRefusal::Loading);
        }
        if items.is_empty() {
            return Err(CutRefusal::Empty);
        }
        sources.sort_by_key(|(clip, _)| clip.offset_millis);
        let joins = review.retime(&mut sources)?;
        let track = main_track(&sources, primary);
        let positions = items
            .iter()
            .map(|item| item.position(&track).ok_or(CutRefusal::Changed))
            .collect::<Result<Vec<_>, _>>()?;
        let removed = union(positions);
        let mut edits = Vec::new();
        let mut shift = 0;
        for (i, (clip, (_, source))) in track.iter().zip(&sources).enumerate() {
            let mut ranges = Vec::new();
            let mut close_gap = false;
            for item in items.iter().filter(|item| item.clip == clip.id) {
                match item.finding {
                    Finding::Gap => close_gap = true,
                    Finding::Audio { start, end, .. } => {
                        if matches!(review, Review::Speech) && clip.stream.is_none() {
                            return Err(CutRefusal::Silent(format_time(seconds(clip.offset))));
                        }
                        ranges.push((start, end));
                    }
                }
            }
            if close_gap {
                shift += clip.offset.saturating_sub(gap_start(&track, i));
            }
            let (trims, shortened) = plan_trims(source, union(ranges), review)?;
            edits.push(ClipEdit {
                id: clip.id.clone(),
                offset: clip.offset.saturating_sub(shift),
                speed: clip.speed,
                trims,
            });
            shift += shortened;
        }

        let before = self.snapshot();
        for edit in edits {
            self.commit_clip(edit);
        }
        for join in joins {
            self.fade_main_track(drafted(&removed, join));
        }
        self.history.push(before);
        self.refit_reviews();
        Ok(())
    }

    fn commit_clip(&mut self, edit: ClipEdit) {
        let mut index = self.clips.iter().position(|p| p.id == edit.id).unwrap();
        let clip = self.clips.placement_mut(index);
        clip.speed = edit.speed;
        clip.offset_millis = edit.offset;
        for trim in edit.trims {
            let clip = &self.clips[index];
            match trim {
                Trim::Start(start) => {
                    self.file_queue
                        .file_by_id_mut(&clip.id)
                        .unwrap()
                        .config
                        .start_time = Some(start);
                }
                Trim::End(end) => {
                    self.file_queue
                        .file_by_id_mut(&clip.id)
                        .unwrap()
                        .config
                        .end_time = Some(end);
                }
                Trim::Split { left, end, start } => {
                    let offset = clip.offset_millis.saturating_add(left);
                    // Every source was loaded when planned. Each split also copies its metadata.
                    assert!(self.split_clip(index, offset, end, start));
                    index += 1;
                }
                Trim::Remove => {
                    self.remove_instance(&edit.id);
                }
            }
        }
    }

    /// Fades the main track down to `time` and up from it, splitting the clip there if needed.
    fn fade_main_track(&mut self, time: f64) {
        /// How close a cut has to be to a section's start to carry its fade.
        const SEAM: f64 = 0.1;
        /// Milliseconds on either side of the seam.
        const FADE: u64 = 250;

        let primary = self.tracks.primary();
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
}

/// Measure the actual trimmed pieces so speed, existing cuts and millisecond rounding
/// are accounted for. A pair of touching or overlapping cuts has only one seam.
fn plan_trims(
    source: &TimelineSource,
    ranges: Vec<(f64, f64)>,
    review: Review<'_>,
) -> Result<(Vec<Trim>, u64), CutRefusal> {
    if ranges.is_empty() {
        return Ok((Vec::new(), 0));
    }
    if scissors_core::cuts::validate_cut_segments(&source.config).is_err() {
        return Err(CutRefusal::InvalidClip(format_time(seconds(
            source.offset_millis,
        ))));
    }

    let mut tail = source.clone();
    let original = duration_millis(source);
    let mut remaining = original;
    let mut kept = 0;
    let mut trims = Vec::new();
    let mut ranges = ranges.into_iter().peekable();
    while let Some((start, mut end)) = ranges.next() {
        // Two source ranges can also meet across an existing cut in the clip.
        while let Some((_, next_end)) = ranges
            .next_if(|&(next, _)| project_time(source, next) - project_time(source, end) < 1e-9)
        {
            end = next_end;
        }
        let at = || format_time(project_time(source, start));
        let left_end = format_time(start);
        let right_start = format_time(end);
        tail.config.end_time = Some(left_end.clone());
        let left = duration_millis(&tail);
        tail.config.end_time.clone_from(&source.config.end_time);
        tail.config.start_time = Some(right_start.clone());
        let right = duration_millis(&tail);
        if left + right >= remaining {
            return Err(CutRefusal::EmptyCut(at()));
        }
        if kept + left + right == 0 && matches!(review, Review::Livestream { .. }) {
            return Ok((vec![Trim::Remove], original));
        }
        if (1..50).contains(&left) || (1..50).contains(&right) || left + right == 0 {
            return Err(CutRefusal::TooShort(at()));
        }
        trims.push(if left == 0 {
            Trim::Start(right_start)
        } else if right == 0 {
            Trim::End(left_end)
        } else {
            Trim::Split {
                left,
                end: left_end,
                start: right_start,
            }
        });
        kept += left;
        remaining = right;
    }
    Ok((trims, original - (kept + remaining)))
}

//! Where scanned footage plays after V1 edits. A split inherits its left piece's
//! identity. A new copy (even of the same file and range) is unscanned footage.
//! Undo and redo restore clip ids, so recorded lineage outlives either operation.
pub(super) mod refresh;
mod time;
use std::collections::{HashMap, HashSet};
pub(super) use time::*;

pub(super) struct Lineage<'a> {
    pub cleanup: &'a mut super::cleanup::Cleanup,
    pub livestream: &'a mut super::livestream::Livestream,
}

impl Lineage<'_> {
    pub(super) fn record_split(&mut self, left: &str, right: &str) {
        self.cleanup.record_split(left, right);
        if let Some(scanned) = self.livestream.scanned_layout() {
            std::sync::Arc::make_mut(scanned).record_split(left, right);
        }
    }
}

/// The clips a scan covers, in the order they played on the main track.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Layout {
    pub clips: Vec<MainClip>,
    /// Recording time where each clip starts.
    starts: Vec<f64>,
    /// Current split piece to the exact placement scanned. Never infer identity from a path.
    descendants: HashMap<String, String>,
    pub duration: f64,
}

impl Layout {
    pub(super) fn record_split(&mut self, left: &str, right: &str) {
        let parent = self.descendants.get(left).map_or(left, String::as_str);
        if self.clips.iter().any(|clip| clip.id == parent) {
            self.descendants.insert(right.to_owned(), parent.to_owned());
        }
    }

    /// A legacy project has no ids. Bind each source interval only once, even
    /// if the project contains more copies than the review originally scanned.
    pub(super) fn recover_piece(&mut self, clip: &MainClip, origin: usize, earlier: &[MainClip]) {
        if earlier.iter().any(|other| {
            self.belongs(other, origin)
                && clip
                    .ranges
                    .iter()
                    .any(|&(a, b)| covered(&other.ranges, a, b) > EDGE)
        }) {
            return;
        }
        self.descendants
            .insert(clip.id.clone(), self.clips[origin].id.clone());
    }

    /// Every saved descendant refers to the project file's current clip number and the
    /// scan-time index. Deleted pieces are absent, even if undo can bring them back.
    pub(super) fn saved_descendants(&self, indices: &HashMap<&str, usize>) -> Vec<(usize, usize)> {
        let mut saved: Vec<_> = self
            .descendants
            .iter()
            .filter_map(|(child, parent)| {
                Some((
                    *indices.get(child.as_str())?,
                    self.clips.iter().position(|clip| &clip.id == parent)?,
                ))
            })
            .collect();
        saved.sort_unstable();
        saved
    }

    /// Speech cleanup numbers the scanned placements separately from the project
    /// clips. Save their original placements and subsequent splits in one map.
    pub(super) fn saved_origins(&self, indices: &HashMap<&str, usize>) -> Vec<(usize, usize)> {
        let mut origins = self.saved_descendants(indices);
        origins.extend(
            self.clips
                .iter()
                .enumerate()
                .filter_map(|(index, clip)| Some((*indices.get(clip.id.as_str())?, index))),
        );
        origins.sort_unstable();
        origins
    }

    pub(super) fn restore_descendants(
        &mut self,
        saved: Vec<(usize, usize)>,
        clips: &[super::project::ClipState],
    ) -> Option<()> {
        for (child, source) in saved {
            let child = &clips.get(child)?.placement.id;
            let source = &self.clips.get(source)?.id;
            self.descendants.insert(child.clone(), source.clone());
        }
        Some(())
    }

    fn origin(&self, clip: &MainClip) -> Option<usize> {
        (0..self.clips.len()).find(|&index| self.belongs(clip, index))
    }

    fn belongs(&self, clip: &MainClip, index: usize) -> bool {
        let scanned = &self.clips[index];
        clip.path == scanned.path
            && (clip.id == scanned.id || self.descendants.get(&clip.id) == Some(&scanned.id))
    }

    pub(in crate::app) fn new(clips: Vec<MainClip>) -> Self {
        let mut duration = 0.0;
        let starts = clips
            .iter()
            .map(|clip| {
                let start = duration;
                duration += clip.duration();
                start
            })
            .collect();
        Self {
            clips,
            starts,
            descendants: HashMap::new(),
            duration,
        }
    }

    /// Clips where they lie on the timeline, with the empty space between them, so times are
    /// project seconds.
    pub(in crate::app) fn placed(clips: Vec<MainClip>) -> Self {
        let starts: Vec<_> = clips.iter().map(|clip| seconds(clip.offset)).collect();
        Self {
            duration: clips
                .iter()
                .map(|clip| seconds(clip.offset.saturating_add(clip.length)))
                .fold(0.0, f64::max),
            clips,
            starts,
            descendants: HashMap::new(),
        }
    }

    /// The clip and source second heard at a recording time.
    pub(in crate::app) fn source(&self, time: f64) -> Option<(usize, f64)> {
        let time = time.clamp(0.0, self.duration);
        let index = self
            .starts
            .partition_point(|&start| start <= time)
            .checked_sub(1)?;
        Some((
            index,
            self.clips[index].source_at(time - self.starts[index])?,
        ))
    }

    pub(in crate::app) fn time(&self, index: usize, source: f64) -> Option<f64> {
        Some(self.starts[index] + self.clips[index].elapsed_at(source)?)
    }

    /// The source ranges heard between two recording times, with the clip each belongs to.
    pub(in crate::app) fn sources(&self, start: f64, end: f64) -> Vec<(usize, f64, f64)> {
        let mut out = Vec::new();
        for (index, clip) in self.clips.iter().enumerate() {
            for span in clip.spans(self.starts[index]) {
                let left = start.max(span.project(span.from));
                let right = end.min(span.project(span.to));
                if right - left > EDGE {
                    out.push((index, span.unrounded(left), span.unrounded(right)));
                }
            }
        }
        out
    }
}

/// Where scanned footage plays on the main track now. A scanned clip can have been split,
/// trimmed, moved, or retimed since.
pub(super) struct Timeline<'a> {
    pub scanned: &'a Layout,
    pub track: &'a [MainClip],
}

/// Splits round to milliseconds, so less than this is not an edit.
const ROUNDING: f64 = 0.02;

fn overlaps(ranges: &mut [(f64, f64)]) -> bool {
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranges
        .windows(2)
        .any(|pair| pair[0].1 - pair[1].0 > ROUNDING)
}

impl Timeline<'_> {
    fn matching(&self, index: usize) -> impl Iterator<Item = &MainClip> {
        self.track
            .iter()
            .filter(move |clip| self.scanned.belongs(clip, index))
    }

    /// A decision identifies a source interval in one scanned placement. If a
    /// trim exposed the same interval on both pieces, neither can claim it.
    pub(super) fn origins(&self) -> Vec<Option<usize>> {
        let mut origins: Vec<_> = self
            .track
            .iter()
            .map(|clip| self.scanned.origin(clip))
            .collect();
        let mut ranges = vec![Vec::new(); self.scanned.clips.len()];
        for (clip, &origin) in self.track.iter().zip(&origins) {
            if let Some(index) = origin {
                ranges[index].extend_from_slice(&clip.ranges);
            }
        }
        let ambiguous: Vec<_> = ranges.iter_mut().map(|ranges| overlaps(ranges)).collect();
        for origin in &mut origins {
            if origin.is_some_and(|index| ambiguous[index]) {
                *origin = None;
            }
        }
        origins
    }

    /// A trim can extend the two sides of a split into one another. The scan cannot tell
    /// which occurrence the editor means, or assign new footage to an old decision.
    pub(super) fn needs_rescan(&self) -> bool {
        self.scanned
            .clips
            .iter()
            .enumerate()
            .any(|(index, scanned)| {
                let mut ranges: Vec<_> = self
                    .matching(index)
                    .flat_map(|clip| clip.ranges.iter().copied())
                    .collect();
                overlaps(&mut ranges)
                    || ranges
                        .into_iter()
                        .any(|(a, b)| b - a - covered(&scanned.ranges, a, b) > ROUNDING)
            })
    }

    /// The parts of a source range that still play, each with its clip.
    fn surviving(&self, index: usize, start: f64, end: f64) -> Vec<(&MainClip, f64, f64)> {
        let mut found: Vec<(&MainClip, f64, f64)> = Vec::new();
        for clip in self.matching(index) {
            for &(from, to) in &clip.ranges {
                let (left, right) = (start.max(from), end.min(to));
                if right - left > EDGE
                    && !found
                        .iter()
                        .any(|&(_, a, b)| right.min(b) - left.max(a) > EDGE)
                {
                    found.push((clip, left, right));
                }
            }
        }
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found
    }

    /// The project second that plays a recording time, or the next one that still plays.
    pub(super) fn project(&self, time: f64) -> Option<f64> {
        let (index, source) = self.scanned.source(time)?;
        let place =
            |clip: &MainClip, source: f64| Some(seconds(clip.offset) + clip.elapsed_at(source)?);
        self.matching(index)
            .find_map(|clip| place(clip, source))
            .or_else(|| {
                let (clip, from, _) = self
                    .surviving(index, source, f64::INFINITY)
                    .into_iter()
                    .next()?;
                place(clip, from)
            })
    }

    /// The recording time playing at a project second, if the scan covered it.
    pub(super) fn recording(&self, project: f64) -> Option<f64> {
        let clip = self.track.iter().rev().find(|clip| {
            let start = seconds(clip.offset);
            (start - EDGE..start + seconds(clip.length) + 0.001).contains(&project)
        })?;
        let source = clip.source_at(project - seconds(clip.offset))?;
        self.scanned.time(self.scanned.origin(clip)?, source)
    }

    /// The selected footage, without intervening gaps or unselected placements.
    pub(super) fn playback(&self, start: f64, end: f64, skips: &[(f64, f64)]) -> Vec<(f64, f64)> {
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for (a, b) in kept(skips, start, end) {
            for (index, from, to) in self.scanned.sources(a, b) {
                for (clip, left, right) in self.surviving(index, from, to) {
                    let offset = seconds(clip.offset);
                    let Some(begin) = clip.elapsed_at(left) else {
                        continue;
                    };
                    let Some(finish) = clip.elapsed_at(right) else {
                        continue;
                    };
                    let (begin, finish) = (offset + begin, offset + finish);
                    if let Some(last) = spans.last_mut()
                        && (last.1 - begin).abs() < 0.002
                    {
                        last.1 = finish;
                    } else {
                        spans.push((begin, finish));
                    }
                }
            }
        }
        spans
    }

    /// Carry a kept passage across a new scan, even if its placement was split or trimmed.
    pub(super) fn remap(&self, start: f64, end: f64, to: &Layout) -> Vec<(f64, f64)> {
        let mut spans = Vec::new();
        for (index, a, b) in self.scanned.sources(start, end) {
            for (clip, from, until) in self.surviving(index, a, b) {
                if let Some(i) = to.clips.iter().position(|c| c.id == clip.id)
                    && let Some(span) = to.time(i, from).zip(to.time(i, until))
                {
                    spans.push(span);
                }
            }
        }
        union(spans)
    }

    /// Cuts on the current clips that remove a recording range.
    pub(super) fn cuts(&self, start: f64, end: f64) -> Vec<Suggestion> {
        self.scanned
            .sources(start, end)
            .into_iter()
            .flat_map(|(index, from, to)| self.surviving(index, from, to))
            .map(|(clip, start, end)| Suggestion {
                clip: clip.id.clone(),
                finding: Finding::Audio {
                    start,
                    end,
                    kind: AudioKind::Pause,
                },
            })
            .collect()
    }

    /// Recording ranges that no longer play, in order.
    pub(super) fn removed(&self) -> Vec<(f64, f64)> {
        let mut removed = Vec::new();
        for (index, clip) in self.scanned.clips.iter().enumerate() {
            for span in clip.spans(self.scanned.starts[index]) {
                let (from, to) = (span.from, span.to);
                let mut cursor = from;
                for (_, left, right) in self.surviving(index, from, to) {
                    if left - cursor > ROUNDING {
                        removed.push((span.project(cursor), span.project(left)));
                    }
                    cursor = cursor.max(right);
                }
                if to - cursor > ROUNDING {
                    removed.push((span.project(cursor), span.project(to)));
                }
            }
        }
        removed
    }

    /// The clips that play scanned footage now.
    pub(super) fn clips(&self) -> HashSet<String> {
        self.scanned
            .sources(0.0, self.scanned.duration)
            .into_iter()
            .flat_map(|(index, from, to)| self.surviving(index, from, to))
            .map(|(clip, ..)| clip.id.clone())
            .collect()
    }

    /// The clip and source second that play a recording time, or the next one that still plays.
    pub(super) fn place(&self, time: f64) -> Option<(String, f64)> {
        let (index, source) = self.scanned.source(time)?;
        let (clip, from, _) = *self.surviving(index, source, f64::INFINITY).first()?;
        Some((clip.id.clone(), from))
    }

    /// The scanned footage that still plays, as the layout for a new check.
    pub(super) fn current(&self) -> Layout {
        let mut clips = Vec::new();
        for (index, clip) in self.scanned.clips.iter().enumerate() {
            let ranges: Vec<_> = clip
                .ranges
                .iter()
                .flat_map(|&(from, to)| self.surviving(index, from, to))
                .map(|(_, from, to)| (from, to))
                .collect();
            if !ranges.is_empty() {
                clips.push(MainClip {
                    ranges: join(ranges),
                    ..clip.clone()
                });
            }
        }
        let mut layout = Layout::new(clips);
        layout.descendants.clone_from(&self.scanned.descendants);
        layout
    }
}

/// Joins ranges that touch, such as the two sides of a split.
fn join(ranges: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (from, to) in ranges {
        match out.last_mut() {
            Some(last) if from - last.1 < 0.002 => last.1 = last.1.max(to),
            _ => out.push((from, to)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: &str, path: &str, offset: u64, ranges: &[(f64, f64)]) -> MainClip {
        let length: f64 = ranges.iter().map(|(a, b)| b - a).sum();
        MainClip {
            id: id.into(),
            path: path.into(),
            stream: Some(1),
            offset,
            skip_gap: false,
            length: crate::numeric::rounded_f64_to_u64(length * 1000.0),
            speed: 1.0,
            ranges: ranges.to_vec(),
        }
    }

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-3)
    }

    #[test]
    fn exact_edges_skip_cuts_but_whole_ranges_never_straddle_them() {
        let mut edited = clip("a", "one", 4_000, &[(2.0, 6.0), (8.0, 10.0), (11.0, 17.0)]);
        edited.speed = 2.0;
        edited.length = 6_000;
        let layout = Layout::new(vec![edited.clone()]);
        assert_eq!(layout.source(2.0), Some((0, 8.0)));
        assert_eq!(layout.source(3.0), Some((0, 11.0)));
        assert_eq!(layout.source(6.0), Some((0, 17.0)));
        assert_eq!(layout.time(0, 7.0), None);
        assert_eq!(layout.time(0, 6.0 + 0.5e-6), Some(2.0));
        assert_eq!(edited.project_range(2.0, 6.0), Some((4.0, 6.0)));
        assert_eq!(edited.project_range(8.0, 10.0), Some((6.0, 7.0)));
        assert_eq!(edited.project_range(5.0, 6.0 + 0.5e-6), None);
        assert_eq!(edited.project_range(5.0, 9.0), None);
        assert_eq!(
            layout.sources(1.0, 4.0),
            [(0, 4.0, 6.0), (0, 8.0, 10.0), (0, 11.0, 13.0)]
        );
    }

    #[test]
    fn split_identity_survives_moving_reordering_retiming_undo_and_redo() {
        let original = clip("a", "one", 0, &[(0.0, 10.0)]);
        let mut layout = Layout::new(vec![original.clone()]);
        layout.record_split("a", "b");
        layout.record_split("b", "c");
        let left = clip("a", "one", 0, &[(0.0, 3.0)]);
        let right = clip("b", "one", 3_000, &[(3.0, 10.0)]);
        let trimmed = clip("b", "one", 4_000, &[(5.0, 9.0)]);
        let mut fast = clip("c", "one", 2_000, &[(6.0, 10.0)]);
        fast.speed = 2.0;
        fast.length = 2_000;
        let copy = clip("copy", "one", 0, &[(0.0, 10.0)]);
        for (edit, track, project) in [
            ("split", vec![left.clone(), right.clone()], Some(8.0)),
            ("trim and move", vec![left.clone(), trimmed], Some(7.0)),
            ("copy", vec![copy], None),
            (
                "reorder and retime",
                vec![fast, clip("a", "one", 4_000, &[(0.0, 3.0)])],
                Some(3.0),
            ),
            ("undo", vec![original], Some(8.0)),
            ("redo", vec![left, right], Some(8.0)),
        ] {
            let timeline = Timeline {
                scanned: &layout,
                track: &track,
            };
            assert_eq!(timeline.project(8.0), project, "{edit}");
            if let Some(time) = project {
                assert_eq!(timeline.recording(time), Some(8.0), "{edit}");
            }
        }
    }

    #[test]
    fn recording_time_joins_clips_across_gaps() {
        let layout = Layout::new(vec![
            clip("a", "one", 0, &[(0.0, 100.0)]),
            clip("b", "two", 150_000, &[(10.0, 60.0)]),
        ]);
        assert!((layout.duration - 150.0).abs() < 1e-9);
        assert_eq!(layout.source(120.0), Some((1, 30.0)));
        assert_eq!(
            layout.sources(90.0, 110.0),
            [(0, 90.0, 100.0), (1, 10.0, 20.0)]
        );
        let timeline = Timeline {
            scanned: &layout,
            track: &layout.clips,
        };
        assert!(close(timeline.project(120.0), 170.0));
        assert!(close(timeline.recording(170.0), 120.0));
        assert_eq!(timeline.recording(120.0), None);
    }

    #[test]
    fn a_split_keeps_its_place_and_a_trim_marks_only_what_it_touched() {
        let mut layout = Layout::new(vec![clip("a", "one", 0, &[(0.0, 100.0)])]);
        layout.record_split("a", "new");
        let split = [
            clip("a", "one", 0, &[(0.0, 40.0)]),
            clip("new", "one", 40_000, &[(40.0, 100.0)]),
        ];
        let timeline = Timeline {
            scanned: &layout,
            track: &split,
        };
        assert!(close(timeline.project(50.0), 50.0));
        assert!(timeline.removed().is_empty());
        assert_eq!(timeline.current(), layout);
        assert_eq!(timeline.cuts(30.0, 50.0).len(), 2);

        let trimmed = [
            clip("a", "one", 0, &[(0.0, 40.0)]),
            clip("new", "one", 40_000, &[(60.0, 100.0)]),
        ];
        let timeline = Timeline {
            scanned: &layout,
            track: &trimmed,
        };
        assert_eq!(timeline.removed(), [(40.0, 60.0)]);
        assert!(close(timeline.project(50.0), 40.0));
        assert!((timeline.current().duration - 80.0).abs() < 1e-9);
    }

    #[test]
    fn overlapping_descendants_require_a_new_scan() {
        let mut layout = Layout::new(vec![clip("a", "one", 0, &[(0.0, 100.0)])]);
        let track = [
            clip("a", "one", 0, &[(0.0, 60.0)]),
            clip("b", "one", 60_000, &[(40.0, 100.0)]),
        ];
        assert!(
            !Timeline {
                scanned: &layout,
                track: &track
            }
            .needs_rescan()
        );
        layout.record_split("a", "b");
        assert_eq!(
            Timeline {
                scanned: &layout,
                track: &track
            }
            .origins(),
            [None, None]
        );
        assert!(
            Timeline {
                scanned: &layout,
                track: &track
            }
            .needs_rescan()
        );
    }

    #[test]
    fn retimed_clips_convert_both_ways() {
        let layout = Layout::new(vec![clip("a", "one", 0, &[(0.0, 100.0)])]);
        let mut fast = clip("a", "one", 5_000, &[(0.0, 100.0)]);
        fast.speed = 2.0;
        fast.length = 50_000;
        let timeline = Timeline {
            scanned: &layout,
            track: std::slice::from_ref(&fast),
        };
        assert!(close(timeline.project(40.0), 25.0));
        assert!(close(timeline.recording(25.0), 40.0));
        assert_eq!(timeline.recording(1.0), None);
    }
}

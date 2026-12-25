//! Recording time: seconds along the scanned clips, laid end to end. Everything the editor
//! stores uses it, so a decision survives any later move, split or undo on the timeline.
use super::super::cleanup::model::{AudioKind, Finding, MainClip, Suggestion};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

/// The clips a scan covers, in the order they played on the main track.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Layout {
    pub clips: Vec<MainClip>,
    /// Recording time where each clip starts.
    starts: Vec<f64>,
    /// Current split piece to the exact placement scanned. Never infer identity from a path.
    pub descendants: HashMap<String, String>,
    pub duration: f64,
}

/// A clip's length in recording seconds. Ranges are in source seconds, before retiming.
fn length(clip: &MainClip) -> f64 {
    clip.ranges.iter().map(|(from, to)| to - from).sum::<f64>() / clip.speed
}

const EDGE: f64 = 1e-6;

/// At an internal boundary the next retained range owns the instant.
fn source_at(clip: &MainClip, elapsed: f64) -> Option<f64> {
    let mut left = elapsed.max(0.0) * clip.speed;
    for &(from, to) in &clip.ranges {
        if left < to - from - EDGE {
            return Some(from + left.max(0.0));
        }
        left -= to - from;
    }
    clip.ranges.last().map(|&(_, to)| to)
}

fn elapsed_at(clip: &MainClip, source: f64) -> Option<f64> {
    let mut elapsed = 0.0;
    for &(from, to) in &clip.ranges {
        if (from - EDGE..=to + EDGE).contains(&source) {
            return Some((elapsed + source.clamp(from, to) - from) / clip.speed);
        }
        elapsed += to - from;
    }
    None
}

impl Layout {
    pub(in crate::app) fn new(clips: Vec<MainClip>) -> Self {
        let mut duration = 0.0;
        let starts = clips
            .iter()
            .map(|clip| {
                let start = duration;
                duration += length(clip);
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
            source_at(&self.clips[index], time - self.starts[index])?,
        ))
    }

    pub(in crate::app) fn time(&self, index: usize, source: f64) -> Option<f64> {
        Some(self.starts[index] + elapsed_at(&self.clips[index], source)?)
    }

    /// The source ranges heard between two recording times, with the clip each belongs to.
    pub(in crate::app) fn sources(&self, start: f64, end: f64) -> Vec<(usize, f64, f64)> {
        let mut out = Vec::new();
        for (index, clip) in self.clips.iter().enumerate() {
            let mut time = self.starts[index];
            for &(from, to) in &clip.ranges {
                let next = time + (to - from) / clip.speed;
                let left = start.max(time);
                let right = end.min(next);
                if right - left > EDGE {
                    out.push((
                        index,
                        (left - time).mul_add(clip.speed, from),
                        (right - time).mul_add(clip.speed, from),
                    ));
                }
                time = next;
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

const fn seconds(millis: u64) -> f64 {
    Duration::from_millis(millis).as_secs_f64()
}

impl Timeline<'_> {
    fn belongs(&self, clip: &MainClip, index: usize) -> bool {
        let scanned = &self.scanned.clips[index];
        clip.path == scanned.path
            && (clip.id == scanned.id
                || self.scanned.descendants.get(&clip.id) == Some(&scanned.id))
    }

    fn matching(&self, index: usize) -> impl Iterator<Item = &MainClip> {
        self.track
            .iter()
            .filter(move |clip| self.belongs(clip, index))
    }

    /// A trim can extend the two sides of a split into one another. The scan cannot tell
    /// which occurrence the editor means, or assign new footage to an old decision.
    pub(super) fn needs_rescan(&self) -> bool {
        const ROUNDING: f64 = 0.02;
        self.scanned
            .clips
            .iter()
            .enumerate()
            .any(|(index, scanned)| {
                let mut ranges: Vec<_> = self
                    .matching(index)
                    .flat_map(|clip| clip.ranges.iter().copied())
                    .collect();
                ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
                ranges
                    .windows(2)
                    .any(|pair| pair[0].1 - pair[1].0 > ROUNDING)
                    || ranges.into_iter().any(|(a, b)| {
                        b - a - super::model::covered(&scanned.ranges, a, b) > ROUNDING
                    })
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
            |clip: &MainClip, source: f64| Some(seconds(clip.offset) + elapsed_at(clip, source)?);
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
        let source = source_at(clip, project - seconds(clip.offset))?;
        (0..self.scanned.clips.len())
            .filter(|&index| self.belongs(clip, index))
            .find_map(|index| self.scanned.time(index, source))
    }

    /// The selected footage, without intervening gaps or unselected placements.
    pub(super) fn playback(&self, start: f64, end: f64, skips: &[(f64, f64)]) -> Vec<(f64, f64)> {
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for (a, b) in super::model::kept(skips, start, end) {
            for (index, from, to) in self.scanned.sources(a, b) {
                for (clip, left, right) in self.surviving(index, from, to) {
                    let offset = seconds(clip.offset);
                    let Some(begin) = elapsed_at(clip, left) else {
                        continue;
                    };
                    let Some(finish) = elapsed_at(clip, right) else {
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
        super::model::union(spans)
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
        /// Splits round to milliseconds, so less than this is not an edit.
        const ROUNDING: f64 = 0.02;
        let mut removed = Vec::new();
        for (index, clip) in self.scanned.clips.iter().enumerate() {
            let mut elapsed = self.scanned.starts[index];
            for &(from, to) in &clip.ranges {
                let time = |source: f64| elapsed + (source - from) / clip.speed;
                let mut cursor = from;
                for (_, left, right) in self.surviving(index, from, to) {
                    if left - cursor > ROUNDING {
                        removed.push((time(cursor), time(left)));
                    }
                    cursor = cursor.max(right);
                }
                if to - cursor > ROUNDING {
                    removed.push((time(cursor), time(to)));
                }
                elapsed += (to - from) / clip.speed;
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
        layout.descendants.insert("new".into(), "a".into());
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
        layout.descendants.insert("b".into(), "a".into());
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

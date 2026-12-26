//! Source intervals, retained spans and the draft clock for both reviews.
use super::super::project::ClipPlacement;
use scissors_core::{clip_time, types::TimelineSource};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct MainClip<Id = String> {
    pub id: Id,
    pub path: String,
    pub stream: Option<u32>,
    pub offset: u64,
    /// The preceding V1 clip is outside this scan. Preserve the entire interval.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub skip_gap: bool,
    pub length: u64,
    pub speed: f64,
    pub ranges: Vec<(f64, f64)>,
}

impl<Id> MainClip<Id> {
    /// Project files refer to clip positions. The editor assigns fresh ids on every load.
    pub(in crate::app) fn with_id<T>(&self, id: T) -> MainClip<T> {
        MainClip {
            id,
            path: self.path.clone(),
            stream: self.stream,
            offset: self.offset,
            skip_gap: self.skip_gap,
            length: self.length,
            speed: self.speed,
            ranges: self.ranges.clone(),
        }
    }
}

pub(in crate::app) fn main_track(
    clips: &[(ClipPlacement, TimelineSource)],
    primary: usize,
) -> Vec<MainClip> {
    let mut track: Vec<_> = clips
        .iter()
        .filter(|(clip, _)| clip.track == primary)
        .map(|(clip, source)| MainClip {
            id: clip.id.clone(),
            path: source.path.clone(),
            stream: source
                .config
                .selected_audio_tracks
                .first()
                .copied()
                .filter(|_| !source.muted && source.kind == "video"),
            offset: source.offset_millis,
            skip_gap: false,
            length: clip_time::duration_millis(source),
            speed: source.speed,
            ranges: clip_time::retained_ranges(source),
        })
        .collect();
    track.sort_by_key(|clip| clip.offset);
    track
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// How sure the recognizer was, `0.0..=1.0`. Absent in transcripts from before it was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probability: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(in crate::app) struct Audio {
    pub pauses: Vec<(f64, f64)>,
    pub words: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum AudioKind {
    Pause,
    Filler(String),
    Hesitation,
    Restart(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Finding {
    /// Empty timeline space immediately before this clip.
    Gap,
    /// Source seconds, before retiming.
    Audio {
        start: f64,
        end: f64,
        kind: AudioKind,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Suggestion {
    pub clip: String,
    pub finding: Finding,
}

impl Suggestion {
    pub(in crate::app) fn position(&self, track: &[MainClip]) -> Option<(f64, f64)> {
        let index = track.iter().position(|clip| clip.id == self.clip)?;
        let clip = &track[index];
        let offset = seconds(clip.offset);
        match self.finding {
            Finding::Gap => {
                let start = gap_start(track, index);
                (start < clip.offset).then(|| (seconds(start), offset))
            }
            Finding::Audio { start, end, .. } if start < end => clip.project_range(start, end),
            Finding::Audio { .. } => None,
        }
    }
}

pub(in crate::app) fn gap_start(track: &[MainClip], index: usize) -> u64 {
    if track[index].skip_gap {
        return track[index].offset;
    }
    index
        .checked_sub(1)
        .map_or(0, |i| track[i].offset.saturating_add(track[i].length))
}

pub(in crate::app) const fn seconds(millis: u64) -> f64 {
    Duration::from_millis(millis).as_secs_f64()
}

/// The retained source range an audio suggestion sits in, and where that range starts in the
/// project. Converts between the two times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct Span {
    pub from: f64,
    pub to: f64,
    project: f64,
    speed: f64,
}

impl Span {
    pub(in crate::app) fn project(self, source: f64) -> f64 {
        self.project + (source - self.from) / self.speed
    }

    pub(super) fn unrounded(self, project: f64) -> f64 {
        (project - self.project).mul_add(self.speed, self.from)
    }

    pub(in crate::app) fn source(self, project: f64) -> f64 {
        (self.unrounded(project) * 1000.0).round() / 1000.0
    }
}

pub(super) const EDGE: f64 = 1e-6;

impl MainClip {
    pub(super) fn duration(&self) -> f64 {
        self.ranges.iter().map(|(from, to)| to - from).sum::<f64>() / self.speed
    }

    /// The same retained footage can start at zero, at its V1 offset, or in a recording.
    pub(super) fn spans(&self, origin: f64) -> impl Iterator<Item = Span> {
        self.ranges.iter().scan(0.0, move |elapsed, &(from, to)| {
            let span = Span {
                from,
                to,
                project: origin + *elapsed / self.speed,
                speed: self.speed,
            };
            *elapsed += to - from;
            Some(span)
        })
    }

    /// Audio suggestions and words have to fit in one range, with no tolerance.
    pub(in crate::app) fn span(&self, start: f64, end: f64) -> Option<Span> {
        self.spans(seconds(self.offset))
            .find(|span| span.from <= start && end <= span.to)
    }

    pub(in crate::app) fn project_range(&self, start: f64, end: f64) -> Option<(f64, f64)> {
        let span = self.span(start, end)?;
        Some((span.project(start), span.project(end)))
    }

    /// At an internal boundary the next retained range owns the instant.
    pub(super) fn source_at(&self, elapsed: f64) -> Option<f64> {
        self.spans(0.0)
            .find_map(|span| {
                let source = span.unrounded(elapsed);
                (source < span.to - EDGE).then_some(source.max(span.from))
            })
            .or_else(|| self.ranges.last().map(|&(_, to)| to))
    }

    pub(super) fn elapsed_at(&self, source: f64) -> Option<f64> {
        self.spans(0.0).find_map(|span| {
            (span.from - EDGE..=span.to + EDGE)
                .contains(&source)
                .then(|| span.project(source.clamp(span.from, span.to)))
        })
    }
}

pub(in crate::app) fn union(mut ranges: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    ranges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (start, end) in ranges {
        match out.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// How much of `start..end` the ranges cover.
pub(in crate::app) fn covered(ranges: &[(f64, f64)], start: f64, end: f64) -> f64 {
    ranges
        .iter()
        .map(|&(from, to)| (end.min(to) - start.max(from)).max(0.0))
        .sum()
}

/// What stays of `start..end`.
pub(in crate::app) fn kept(removed: &[(f64, f64)], start: f64, end: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut from = start;
    for &(a, b) in removed {
        if b <= from || a >= end {
            continue;
        }
        if a > from {
            out.push((from, a));
        }
        from = b;
    }
    if end > from {
        out.push((from, end));
    }
    out
}

/// Where an original time falls once `removed` is gone.
pub(in crate::app) fn drafted(removed: &[(f64, f64)], time: f64) -> f64 {
    time - covered(removed, 0.0, time)
}

/// The original time at a place in the draft.
pub(in crate::app) fn undrafted(removed: &[(f64, f64)], place: f64) -> f64 {
    let mut time = place;
    for &(start, end) in removed {
        if start > time {
            break;
        }
        time += end - start;
    }
    time
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_the_draft_and_on_v1_convert_both_ways() {
        let removed = [(10.0, 20.0), (50.0, 70.0)];
        for (time, place) in [(5.0, 5.0), (30.0, 20.0), (80.0, 50.0)] {
            assert!((drafted(&removed, time) - place).abs() < 1e-9);
            assert!((undrafted(&removed, place) - time).abs() < 1e-9);
        }
        // Inside a cut the draft waits at its join.
        assert!((drafted(&removed, 15.0) - 10.0).abs() < 1e-9);
    }
}

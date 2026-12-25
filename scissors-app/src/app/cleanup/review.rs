//! Rules, staged decisions and the transcript for the review.
//!
//! Nothing here touches the timeline. Suggestions keep their source times; `Entry::range` is
//! their project position on the current V1 layout. The scan's layout and audio stay as the
//! anchor: when V1 changes, a session refits onto any layout cut from the scanned clips.
use super::{
    Kept,
    groups::{Group, Step},
    model::{Audio, AudioKind, Finding, MainClip, Suggestion, Word, suggestions},
};
pub(super) use crate::app::livestream::model::State;
use crate::app::{livestream::model::union, review_ui::is_rtl};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Pause lengths a user can require, in project seconds.
pub(super) const THRESHOLDS: [f64; 3] = [0.5, 1.0, 2.0];
pub(super) const THRESHOLD_LABELS: [&str; 3] = ["0.5 s", "1 s", "2 s"];
/// Silence left in place of a shortened pause, and of a removed one.
const SHORTENED: f64 = 0.2;
const REMOVED: f64 = 0.08;
/// Scans pad each pause by this much on either side.
const PAUSE_PADDING: f64 = 0.08;
/// The shortest cut a dragged edge may leave, in project seconds.
const MIN_EDGE_CUT: f64 = 0.05;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::app) struct Rules {
    pub pauses: bool,
    pub threshold: usize,
    pub shorten: bool,
    pub fillers: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            pauses: true,
            threshold: 0,
            shorten: true,
            fillers: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Fate {
    /// Waits for a decision, so it stays in.
    Open,
    Remove,
    Keep,
    /// Saved for later. It stays in until then.
    Later,
    /// Not selected by the rules and never decided.
    Off,
}

impl Fate {
    /// Whether the user decided it.
    pub(super) const fn decided(self) -> bool {
        matches!(self, Self::Remove | Self::Keep | Self::Later)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    /// A pause or an empty gap between clips.
    Pause,
    Filler,
    /// A heuristic that may be a real word: an isolated sound or a restart.
    Unsure,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Show {
    /// Projects from before groups could also save a list of unsure or kept suggestions.
    #[default]
    #[serde(alias = "unsure", alias = "kept")]
    All,
    /// The group the review was opened from.
    Group,
    Open,
    Later,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub item: Suggestion,
    /// Project seconds.
    pub range: (f64, f64),
    pub kind: Kind,
    speed: f64,
    pub key: DecisionKey,
}

impl Entry {
    /// Length of the silence a pause stands for, in project seconds.
    fn silence(&self) -> f64 {
        let length = self.range.1 - self.range.0;
        match self.item.finding {
            Finding::Audio {
                kind: AudioKind::Pause,
                ..
            } => 2.0f64.mul_add(PAUSE_PADDING, length),
            _ => length,
        }
    }

    /// Project seconds a removal leaves on either side of a pause, beyond the scan's padding.
    fn inset(&self, shorten: bool) -> Option<f64> {
        matches!(
            self.item.finding,
            Finding::Audio {
                kind: AudioKind::Pause,
                ..
            }
        )
        .then(|| (if shorten { SHORTENED } else { REMOVED }) / 2.0 - PAUSE_PADDING)
    }

    pub(super) fn title(&self) -> String {
        match &self.item.finding {
            Finding::Gap => "Empty gap".into(),
            Finding::Audio { kind, .. } => match kind {
                AudioKind::Pause => "Pause".into(),
                AudioKind::Filler(word) => quoted(word),
                AudioKind::Hesitation => "Short sound".into(),
                AudioKind::Restart(_) => "False start".into(),
            },
        }
    }

    /// The group the suggestion is decided with.
    pub(super) fn group(&self) -> Group {
        match &self.item.finding {
            Finding::Gap => Group::Pauses,
            Finding::Audio { kind, .. } => match kind {
                AudioKind::Pause => Group::Pauses,
                AudioKind::Filler(word) => Group::Word(word.clone()),
                AudioKind::Hesitation => Group::Sounds,
                AudioKind::Restart(_) => Group::Starts,
            },
        }
    }

    /// The step of the review it is decided in.
    pub(super) fn step(&self) -> Step {
        self.group().step()
    }

    /// The text shown on the transcript mark before any words are attached to it.
    pub(super) fn label(&self) -> String {
        match &self.item.finding {
            Finding::Gap
            | Finding::Audio {
                kind: AudioKind::Pause,
                ..
            } => format!("{:.1} s", self.silence()),
            Finding::Audio { kind, .. } => match kind {
                AudioKind::Filler(word) | AudioKind::Restart(word) => word.clone(),
                _ => "…".into(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Token {
    Word { text: String, time: f64 },
    Mark { entry: usize, text: String },
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Paragraph {
    /// Index of its clip in the session's track.
    pub clip: usize,
    /// Project seconds of the first token.
    pub time: f64,
    pub rtl: bool,
    pub tokens: Vec<Token>,
}

/// A word where it is said now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spoken {
    /// Index of its clip in the session's track.
    pub clip: usize,
    /// Project seconds.
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// One scan's results with the user's staged decisions.
pub(super) struct Session {
    /// The current V1 layout, with the editor's clip ids. Clips the scan never heard are left
    /// out, and `changed` names them.
    pub track: Vec<MainClip>,
    /// The layout the session was last fitted to, with every clip.
    pub layout: Vec<MainClip>,
    /// Clips that were edited or added since the scan.
    pub changed: Vec<MainClip>,
    /// Each current clip's audio, from its first retained source time.
    pub audio: Arc<[Audio]>,
    /// The V1 layout the scan saw and its audio. Decision keys index these clips.
    pub scanned: Arc<[MainClip]>,
    pub scanned_audio: Arc<[Audio]>,
    /// The scanned clip each current clip was cut from.
    origins: Vec<usize>,
    /// Whether the speech was transcribed.
    pub transcribed: bool,
    /// The filler list the entries were matched against.
    pub vocabulary: String,
    pub entries: Vec<Entry>,
    pub paragraphs: Vec<Paragraph>,
    /// The paragraph holding each entry's mark.
    pub entry_paragraph: Vec<Option<usize>>,
    /// Every word that still plays, in timeline order.
    pub words: Vec<Spoken>,
    decisions: HashMap<DecisionKey, Fate>,
    /// Unsure suggestions the user has listened to. The others can't be marked yet.
    heard: HashSet<DecisionKey>,
    /// Source ranges the user dragged a suggestion's edges to. They replace the rules' cut.
    edges: HashMap<DecisionKey, (f64, f64)>,
}

/// The retained source range an audio suggestion sits in, and where that range starts in the
/// project. Converts between the two times.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    from: f64,
    to: f64,
    project: f64,
    speed: f64,
}

impl Span {
    fn project(self, source: f64) -> f64 {
        self.project + (source - self.from) / self.speed
    }

    fn source(self, project: f64) -> f64 {
        ((project - self.project).mul_add(self.speed, self.from) * 1000.0).round() / 1000.0
    }
}

/// A scanned clip and a millisecond-aligned source range survive vocabulary changes, project
/// reloads and cuts. A missing range identifies the gap before the clip; an empty range the gap
/// before a later piece of it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub(super) struct DecisionKey {
    pub clip: usize,
    range: Option<(u64, u64)>,
}

impl Session {
    pub(super) fn new(
        track: Vec<MainClip>,
        audio: impl Into<Arc<[Audio]>>,
        transcribed: bool,
        vocabulary: &str,
    ) -> Self {
        let audio: Arc<[Audio]> = audio.into();
        let mut session = Self {
            origins: (0..track.len()).collect(),
            scanned: track.clone().into(),
            scanned_audio: audio.clone(),
            layout: track.clone(),
            changed: Vec::new(),
            track,
            audio,
            transcribed,
            vocabulary: String::new(),
            entries: Vec::new(),
            paragraphs: Vec::new(),
            entry_paragraph: Vec::new(),
            words: Vec::new(),
            decisions: HashMap::new(),
            heard: HashSet::new(),
            edges: HashMap::new(),
        };
        session.rematch(vocabulary);
        session
    }

    /// Matches the transcript against a new filler list. Decisions stay with their ranges.
    pub(super) fn rematch(&mut self, vocabulary: &str) {
        vocabulary.clone_into(&mut self.vocabulary);
        let phrases = if self.transcribed {
            super::model::phrases(vocabulary)
        } else {
            Vec::new()
        };
        self.entries = suggestions(&self.track, &self.audio, &phrases)
            .into_iter()
            .filter_map(|item| entry(item, &self.track, &self.origins))
            .collect();
        (self.paragraphs, self.entry_paragraph) = paragraphs(
            &self.track,
            &self.audio,
            &self.entries,
            super::scan::transcript_rtl(self.transcribed),
        );
        self.words = spoken(&self.track, &self.audio);
    }

    /// What the user kept, to keep again after a new scan.
    pub(super) fn kept(&self) -> Vec<Kept> {
        self.entries
            .iter()
            .filter(|entry| self.decision(entry.key) == Some(Fate::Keep))
            .filter_map(|entry| {
                let clip = self.track.iter().find(|clip| clip.id == entry.item.clip)?;
                Some(Kept {
                    clip: clip.id.clone(),
                    path: clip.path.clone(),
                    range: match entry.item.finding {
                        Finding::Gap => None,
                        Finding::Audio { start, end, .. } => Some((start, end)),
                    },
                })
            })
            .collect()
    }

    /// Keeps suggestions that mostly cover what the user kept before. A clip that is gone from
    /// V1 passes its decisions on to clips of the same recording.
    pub(super) fn keep_again(&mut self, kept: &[Kept]) {
        let mut keep = Vec::new();
        for entry in &self.entries {
            let Some(clip) = self.track.iter().find(|clip| clip.id == entry.item.clip) else {
                continue;
            };
            let matches = kept.iter().any(|old| {
                let same = old.clip == clip.id
                    || old.path == clip.path && self.track.iter().all(|it| it.id != old.clip);
                same && match (&entry.item.finding, old.range) {
                    (Finding::Gap, None) => true,
                    (Finding::Audio { start, end, .. }, Some((from, to))) => {
                        let both = end.min(to) - start.max(from);
                        both >= 0.5 * (end - start).max(to - from)
                    }
                    _ => false,
                }
            });
            if matches {
                keep.push(entry.key);
            }
        }
        for key in keep {
            self.decide(key, Some(Fate::Keep));
        }
    }

    /// Hands every decision, dragged edge and heard sound on to a new scan of the layout this
    /// session is fitted to.
    pub(super) fn carry_into(&self, next: &mut Self) {
        for (index, clip) in self.track.iter().enumerate() {
            let Some(to) = next.scanned.iter().position(|it| it.id == clip.id) else {
                continue;
            };
            let origin = self.origins[index];
            let first = !self.origins[..index].contains(&origin);
            let starts = clip.ranges.first().map_or(0.0, |range| range.0);
            let starts = crate::numeric::rounded_f64_to_u64(starts * 1000.0);
            let moved = |key: &DecisionKey| {
                let gap = |range| DecisionKey { clip: to, range };
                match key.range {
                    _ if key.clip != origin => None,
                    None => first.then_some(gap(None)),
                    Some((start, end)) if start == end => {
                        (!first && start == starts).then_some(gap(None))
                    }
                    range => Some(gap(range)),
                }
            };
            next.decisions.extend(
                self.decisions
                    .iter()
                    .filter_map(|(key, fate)| Some((moved(key)?, *fate))),
            );
            next.heard.extend(self.heard.iter().filter_map(moved));
            for (key, range) in &self.edges {
                if let Some(key) = moved(key) {
                    next.restore_edges(key, *range);
                }
            }
        }
    }

    /// The suggestion for the same thing in the same clip.
    pub(super) fn entry_like(&self, other: &Entry) -> Option<DecisionKey> {
        self.entries
            .iter()
            .find(|entry| entry.item == other.item)
            .map(|entry| entry.key)
    }

    /// Undecided suggestions the scan is certain about.
    pub(super) fn clear(&self, rules: &Rules) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&index| {
                self.entries[index].kind != Kind::Unsure && self.fate(index, rules) == Fate::Open
            })
            .collect()
    }

    /// Fits the scan onto a new V1 layout. A clip fits if it was cut from a scanned clip: the
    /// same source, stream and speed, keeping only scanned source times. Suggestions of the
    /// others wait until they are checked again. Returns whether anything fit; otherwise the
    /// session stays on its previous layout.
    pub(super) fn rebase(&mut self, layout: Vec<MainClip>) -> bool {
        let within = |inner: &[(f64, f64)], outer: &[(f64, f64)]| {
            inner.iter().all(|&(from, to)| {
                outer
                    .iter()
                    .any(|&(start, end)| start - 1e-6 <= from && to <= end + 1e-6)
            })
        };
        // A split gives the right piece a new id. Keep adjoining, forward-moving pieces
        // together before assigning an unused copy of the same recording.
        let mut found: Vec<Option<usize>> = Vec::with_capacity(layout.len());
        for (position, clip) in layout.iter().enumerate() {
            let continuation = position.checked_sub(1).and_then(|previous| {
                let left = &layout[previous];
                (left.offset.saturating_add(left.length) == clip.offset
                    && left.ranges.last()?.1 <= clip.ranges.first()?.0)
                    .then_some(found[previous])
                    .flatten()
            });
            let origin = (0..self.scanned.len())
                .filter(|&index| {
                    let scanned = &self.scanned[index];
                    scanned.path == clip.path
                        && scanned.stream == clip.stream
                        && (scanned.speed - clip.speed).abs() < 1e-9
                        && within(&clip.ranges, &scanned.ranges)
                })
                .min_by_key(|&index| {
                    let scanned = &self.scanned[index];
                    (
                        scanned.id != clip.id,
                        scanned.ranges != clip.ranges,
                        continuation != Some(index),
                        found.contains(&Some(index)),
                        scanned.offset.abs_diff(clip.offset),
                    )
                });
            found.push(origin);
        }
        if found.iter().all(Option::is_none) {
            return false;
        }
        let mut track: Vec<MainClip> = Vec::with_capacity(layout.len());
        let mut origins = Vec::with_capacity(layout.len());
        let mut changed = Vec::new();
        let mut skipped = false;
        for (clip, origin) in layout.iter().zip(found) {
            if let Some(origin) = origin {
                let mut clip = clip.clone();
                clip.skip_gap |= skipped;
                track.push(clip);
                origins.push(origin);
            } else {
                changed.push(clip.clone());
            }
            skipped = origin.is_none();
        }
        self.layout = layout;
        self.changed = changed;
        self.audio = track
            .iter()
            .zip(&origins)
            .map(|(clip, &origin)| {
                let base = |clip: &MainClip| clip.ranges.first().map_or(0.0, |range| range.0);
                let shift = base(&self.scanned[origin]) - base(clip);
                let audio = &self.scanned_audio[origin];
                Audio {
                    pauses: audio
                        .pauses
                        .iter()
                        .map(|&(start, end)| (start + shift, end + shift))
                        .collect(),
                    words: audio
                        .words
                        .iter()
                        .map(|word| Word {
                            start: word.start + shift,
                            end: word.end + shift,
                            text: word.text.clone(),
                            probability: word.probability,
                        })
                        .collect(),
                }
            })
            .collect();
        self.track = track;
        self.origins = origins;
        let vocabulary = std::mem::take(&mut self.vocabulary);
        self.rematch(&vocabulary);
        true
    }

    fn ruled(&self, index: usize, rules: &Rules) -> bool {
        let entry = &self.entries[index];
        match entry.kind {
            Kind::Pause => rules.pauses && entry.silence() >= THRESHOLDS[rules.threshold] - 1e-6,
            Kind::Filler | Kind::Unsure => rules.fillers,
        }
    }

    pub(super) fn fate(&self, index: usize, rules: &Rules) -> Fate {
        if let Some(fate) = self.decisions.get(&self.entries[index].key) {
            return *fate;
        }
        if self.ruled(index, rules) {
            Fate::Open
        } else {
            Fate::Off
        }
    }

    /// The decision about a suggestion, if there is one.
    pub(super) fn decision(&self, key: DecisionKey) -> Option<Fate> {
        self.decisions.get(&key).copied()
    }

    /// Decides about a suggestion, or opens it again. Returns the decision it had.
    pub(super) fn decide(&mut self, key: DecisionKey, fate: Option<Fate>) -> Option<Fate> {
        match fate.filter(|fate| fate.decided()) {
            Some(fate) => self.decisions.insert(key, fate),
            None => self.decisions.remove(&key),
        }
    }

    /// Every decision, for saving.
    pub(super) fn decisions(&self) -> Vec<(DecisionKey, Fate)> {
        let mut decisions: Vec<_> = self
            .decisions
            .iter()
            .map(|(key, fate)| (*key, *fate))
            .collect();
        decisions.sort_by_key(|(key, _)| *key);
        decisions
    }

    pub(super) fn hear(&mut self, key: DecisionKey) {
        self.heard.insert(key);
    }

    /// Unsure suggestions the user has listened to, for saving.
    pub(super) fn heard(&self) -> Vec<DecisionKey> {
        let mut heard: Vec<_> = self.heard.iter().copied().collect();
        heard.sort_unstable();
        heard
    }

    /// Whether a suggestion must be listened to before it can be marked for removal.
    pub(super) fn held(&self, index: usize) -> bool {
        let entry = &self.entries[index];
        entry.kind == Kind::Unsure
            && !self.heard.contains(&entry.key)
            && !self.decisions.contains_key(&entry.key)
    }

    /// How a suggestion is drawn, unless the rules leave it out.
    pub(super) fn state(&self, index: usize, rules: &Rules) -> Option<State> {
        Some(match self.fate(index, rules) {
            Fate::Open if self.held(index) => State::Held,
            Fate::Open => State::Open,
            Fate::Remove => State::Remove,
            Fate::Keep => State::Keep,
            Fate::Later => State::Later,
            Fate::Off => return None,
        })
    }

    /// The suggestions of every step, or of one group, in timeline order.
    pub(super) fn shown(&self, show: Show, group: Option<&Group>, rules: &Rules) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&index| match (self.fate(index, rules), show) {
                (Fate::Off, _) => false,
                (_, Show::All) => true,
                (_, Show::Group) => group.is_none_or(|group| self.entries[index].group() == *group),
                (fate, Show::Open) => fate == Fate::Open,
                (fate, Show::Later) => fate == Fate::Later,
            })
            .collect()
    }

    /// The neighbour of `current` in `shown`, or the nearest shown entry past it.
    pub(super) fn step(
        &self,
        shown: &[usize],
        current: Option<usize>,
        forward: bool,
    ) -> Option<usize> {
        let Some(current) = current else {
            return shown.first().copied();
        };
        let start = |index: usize| self.entries[index].range.0;
        let here = self
            .entries
            .get(current)
            .map_or(f64::NEG_INFINITY, |e| e.range.0);
        if forward {
            shown
                .iter()
                .copied()
                .find(|&index| {
                    start(index)
                        .total_cmp(&here)
                        .then(index.cmp(&current))
                        .is_gt()
                })
                .or_else(|| shown.last().copied())
        } else {
            shown
                .iter()
                .rev()
                .copied()
                .find(|&index| {
                    start(index)
                        .total_cmp(&here)
                        .then(index.cmp(&current))
                        .is_lt()
                })
                .or_else(|| shown.first().copied())
        }
    }

    /// The source range to cut, with a pause narrowed to the rules' silence.
    pub(super) fn cut(&self, index: usize, rules: &Rules) -> Suggestion {
        let entry = &self.entries[index];
        let mut item = entry.item.clone();
        if let (Some(&(from, to)), Finding::Audio { start, end, .. }) =
            (self.edges.get(&entry.key), &mut item.finding)
        {
            (*start, *end) = (from, to);
            return item;
        }
        if let (Some(inset), Finding::Audio { start, end, .. }) =
            (entry.inset(rules.shorten), &mut item.finding)
        {
            let inset = (inset * entry.speed * 1000.0).round() / 1000.0;
            if 2.0f64.mul_add(-inset, *end - *start) > 0.05 {
                *start += inset;
                *end -= inset;
            }
        }
        item
    }

    /// Project range a removal would cut.
    pub(super) fn cut_range(&self, index: usize, rules: &Rules) -> (f64, f64) {
        let entry = &self.entries[index];
        if let (Some(&(from, to)), Some(span)) = (self.edges.get(&entry.key), self.span(index)) {
            return (span.project(from), span.project(to));
        }
        let (start, end) = entry.range;
        match entry.inset(rules.shorten) {
            Some(inset) if 2.0f64.mul_add(-inset, end - start) > 0.05 / entry.speed => {
                (start + inset, end - inset)
            }
            _ => (start, end),
        }
    }

    fn span(&self, index: usize) -> Option<Span> {
        let entry = &self.entries[index];
        let Finding::Audio { start, end, .. } = entry.item.finding else {
            return None;
        };
        let clip = self.track.iter().find(|clip| clip.id == entry.item.clip)?;
        let offset = Duration::from_millis(clip.offset).as_secs_f64();
        let mut elapsed = 0.0;
        for &(from, to) in &clip.ranges {
            if start >= from && end <= to {
                return Some(Span {
                    from,
                    to,
                    project: offset + elapsed / clip.speed,
                    speed: clip.speed,
                });
            }
            elapsed += to - from;
        }
        None
    }

    /// Whether the user can drag this suggestion's edges. Gaps between clips have none.
    pub(super) fn refinable(&self, index: usize) -> bool {
        self.span(index).is_some()
    }

    /// Whether the user dragged this suggestion's edges.
    pub(super) fn refined(&self, index: usize) -> bool {
        self.edges.contains_key(&self.entries[index].key)
    }

    /// Project seconds an edge can move within: the retained range the suggestion is in,
    /// up to its shown neighbours' cuts in the same clip.
    pub(super) fn edge_limits(&self, index: usize, rules: &Rules) -> Option<(f64, f64)> {
        let span = self.span(index)?;
        let clip = &self.entries[index].item.clip;
        let (start, end) = self.cut_range(index, rules);
        let mut limits = (span.project(span.from), span.project(span.to));
        for other in 0..self.entries.len() {
            if other == index
                || self.entries[other].item.clip != *clip
                || self.fate(other, rules) == Fate::Off
                || self.span(other) != Some(span)
            {
                continue;
            }
            let (from, to) = self.cut_range(other, rules);
            if to <= start + 1e-9 {
                limits.0 = limits.0.max(to);
            } else if from >= end - 1e-9 {
                limits.1 = limits.1.min(from);
            }
        }
        Some(limits)
    }

    /// Moves one edge of a suggestion's cut to a project time, within its limits.
    /// Returns whether the cut changed.
    pub(super) fn move_edge(
        &mut self,
        index: usize,
        leading: bool,
        time: f64,
        rules: &Rules,
    ) -> bool {
        let (Some(span), Some((low, high))) = (self.span(index), self.edge_limits(index, rules))
        else {
            return false;
        };
        let (mut start, mut end) = self.cut_range(index, rules);
        if leading {
            start = time.min(end - MIN_EDGE_CUT).max(low);
        } else {
            end = time.max(start + MIN_EDGE_CUT).min(high);
        }
        if end - start < MIN_EDGE_CUT - 1e-9 {
            return false;
        }
        let range = (
            span.source(start).max(span.from),
            span.source(end).min(span.to),
        );
        let key = self.entries[index].key;
        self.edges.insert(key, range) != Some(range)
    }

    /// Puts a suggestion's cut back where the rules place it.
    pub(super) fn reset_edges(&mut self, index: usize) -> bool {
        self.edges.remove(&self.entries[index].key).is_some()
    }

    /// Dragged edges, for saving.
    pub(super) fn edges(&self) -> Vec<(DecisionKey, (f64, f64))> {
        let mut edges: Vec<_> = self
            .edges
            .iter()
            .map(|(key, range)| (*key, *range))
            .collect();
        edges.sort_by(|a, b| a.1.0.total_cmp(&b.1.0).then(a.0.clip.cmp(&b.0.clip)));
        edges
    }

    /// Restores a saved edge, if it still fits the suggestion it belongs to.
    pub(super) fn restore_edges(&mut self, key: DecisionKey, (from, to): (f64, f64)) {
        let Some(index) = self.entries.iter().position(|entry| entry.key == key) else {
            return;
        };
        if let Some(span) = self.span(index)
            && span.from <= from
            && from < to
            && to <= span.to
        {
            self.edges.insert(key, (from, to));
        }
    }

    /// The stretches of the project the marked cuts take out.
    pub(super) fn removed(&self, rules: &Rules) -> Vec<(f64, f64)> {
        self.ranges(rules, |fate| fate == Fate::Remove)
    }

    /// Project seconds the marked cuts save.
    pub(super) fn saved(&self, rules: &Rules) -> f64 {
        length(&self.removed(rules))
    }

    /// Project seconds saved if everything that isn't kept went.
    pub(super) fn could_save(&self, rules: &Rules) -> f64 {
        length(&self.ranges(rules, |fate| {
            matches!(fate, Fate::Open | Fate::Remove | Fate::Later)
        }))
    }

    fn ranges(&self, rules: &Rules, wanted: impl Fn(Fate) -> bool) -> Vec<(f64, f64)> {
        union(
            (0..self.entries.len())
                .filter(|&index| wanted(self.fate(index, rules)))
                .map(|index| self.cut_range(index, rules))
                .collect(),
        )
    }

    pub(super) fn count(&self, rules: &Rules, fate: Fate) -> usize {
        (0..self.entries.len())
            .filter(|&index| self.fate(index, rules) == fate)
            .count()
    }
}

pub(super) fn length(ranges: &[(f64, f64)]) -> f64 {
    ranges.iter().map(|(start, end)| end - start).sum()
}

pub(super) fn capitalized(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letters)
        .collect()
}

/// A word of the user's list as a name, its own direction kept inside the quotes.
pub(super) fn quoted(word: &str) -> String {
    format!("“\u{2068}{}\u{2069}”", capitalized(word))
}

/// What is decided about a suggestion, after its name.
pub(super) const fn status(state: State) -> &'static str {
    match state {
        State::Open => "to decide",
        State::Remove => "marked",
        State::Keep => "kept",
        State::Later => "saved for later",
        State::Held => "listen first",
    }
}

fn spoken(track: &[MainClip], audio: &[Audio]) -> Vec<Spoken> {
    track
        .iter()
        .zip(audio)
        .enumerate()
        .flat_map(|(index, (clip, audio))| {
            let base = clip.ranges.first().map_or(0.0, |range| range.0);
            audio.words.iter().filter_map(move |word| {
                let text = word.text.trim();
                let (start, end) = project_range(clip, base + word.start, base + word.end)?;
                (!text.is_empty()).then(|| Spoken {
                    clip: index,
                    start,
                    end,
                    text: text.to_owned(),
                })
            })
        })
        .collect()
}

fn entry(item: Suggestion, track: &[MainClip], origins: &[usize]) -> Option<Entry> {
    let range = item.position(track)?;
    let clip = track.iter().position(|clip| clip.id == item.clip)?;
    let speed = track[clip].speed;
    let origin = origins[clip];
    let key = DecisionKey {
        clip: origin,
        range: match item.finding {
            Finding::Gap if origins[..clip].contains(&origin) => {
                let start = track[clip].ranges.first().map_or(0.0, |range| range.0);
                let start = crate::numeric::rounded_f64_to_u64(start * 1000.0);
                Some((start, start))
            }
            Finding::Gap => None,
            Finding::Audio { start, end, .. } => Some((
                crate::numeric::rounded_f64_to_u64(start * 1000.0),
                crate::numeric::rounded_f64_to_u64(end * 1000.0),
            )),
        },
    };
    let kind = match &item.finding {
        Finding::Gap
        | Finding::Audio {
            kind: AudioKind::Pause,
            ..
        } => Kind::Pause,
        Finding::Audio {
            kind: AudioKind::Filler(_),
            ..
        } => Kind::Filler,
        Finding::Audio { .. } => Kind::Unsure,
    };
    Some(Entry {
        item,
        range,
        kind,
        speed,
        key,
    })
}

/// Project seconds for a source range wholly inside one retained range of a clip.
pub(super) fn project_range(clip: &MainClip, start: f64, end: f64) -> Option<(f64, f64)> {
    let offset = Duration::from_millis(clip.offset).as_secs_f64();
    let mut elapsed = 0.0;
    for &(from, to) in &clip.ranges {
        if start >= from && end <= to {
            return Some((
                offset + (elapsed + start - from) / clip.speed,
                offset + (elapsed + end - from) / clip.speed,
            ));
        }
        elapsed += to - from;
    }
    None
}

use std::time::Duration;

fn ends_sentence(text: &str) -> bool {
    text.ends_with(['.', '?', '!', '؟', '…'])
}

/// Whether a paragraph has right-to-left text, or no words to tell from.
fn reads_right_to_left(tokens: &[Token]) -> bool {
    let mut words = tokens.iter().filter_map(|token| match token {
        Token::Word { text, .. } => Some(text.as_str()),
        Token::Mark { .. } => None,
    });
    let Some(first) = words.next() else {
        return true;
    };
    is_rtl(first) || words.any(is_rtl)
}

/// Groups each clip's visible words into paragraphs and places every entry's mark among them.
/// Words in removed material, or straddling a cut, are left out.
#[expect(
    clippy::too_many_lines,
    reason = "One pass interleaves words, marks and paragraph breaks per clip."
)]
fn paragraphs(
    track: &[MainClip],
    audio: &[Audio],
    entries: &[Entry],
    rtl: bool,
) -> (Vec<Paragraph>, Vec<Option<usize>>) {
    struct Builder {
        rtl: bool,
        clip: usize,
        paragraphs: Vec<Paragraph>,
        placed: Vec<Option<usize>>,
        tokens: Vec<Token>,
        time: Option<f64>,
        words: usize,
    }
    impl Builder {
        fn push(&mut self, token: Token, time: f64) {
            self.time.get_or_insert(time);
            if let Token::Mark { entry, .. } = token {
                self.placed[entry] = Some(self.paragraphs.len());
            } else {
                self.words += 1;
            }
            self.tokens.push(token);
        }
        fn finish(&mut self) {
            if let Some(time) = self.time.take() {
                let tokens = std::mem::take(&mut self.tokens);
                self.paragraphs.push(Paragraph {
                    clip: self.clip,
                    time,
                    rtl: self.rtl && reads_right_to_left(&tokens),
                    tokens,
                });
            }
            self.words = 0;
        }
    }
    let mut out = Builder {
        rtl,
        clip: 0,
        paragraphs: Vec::new(),
        placed: vec![None; entries.len()],
        tokens: Vec::new(),
        time: None,
        words: 0,
    };
    for (position, (clip, audio)) in track.iter().zip(audio).enumerate() {
        out.clip = position;
        let base = clip.ranges.first().map_or(0.0, |range| range.0);
        let mut marks: Vec<usize> = (0..entries.len())
            .filter(|&index| entries[index].item.clip == clip.id)
            .collect();
        marks.sort_by(|&a, &b| entries[a].range.0.total_cmp(&entries[b].range.0));
        let mut next = 0;
        // Marks that can absorb the words spoken inside them, with their word count so far.
        let mut absorbing: Option<(usize, usize)> = None;
        let mut last_end: Option<f64> = None;
        let words = audio.words.iter().filter_map(|word: &Word| {
            let text = word.text.trim();
            let (start, end) = project_range(clip, base + word.start, base + word.end)?;
            (!text.is_empty()).then(|| (text.to_owned(), start, end))
        });
        for (text, start, end) in words {
            let middle = f64::midpoint(start, end);
            if let Some(previous) = last_end {
                let gap = start - previous;
                if out.words >= 80
                    || (out.words >= 12 && gap >= 1.5)
                    || (out.words >= 30
                        && out.tokens.last().is_some_and(|token| match token {
                            Token::Word { text, .. } | Token::Mark { text, .. } => {
                                ends_sentence(text)
                            }
                        }))
                {
                    // Keep a pause that starts the break with the text it follows.
                    while next < marks.len() && entries[marks[next]].range.1 <= start {
                        let entry = &entries[marks[next]];
                        out.push(
                            Token::Mark {
                                entry: marks[next],
                                text: entry.label(),
                            },
                            entry.range.0,
                        );
                        next += 1;
                    }
                    out.finish();
                    absorbing = None;
                }
            }
            last_end = Some(end);
            while next < marks.len() && entries[marks[next]].range.0 <= middle {
                let index = marks[next];
                let entry = &entries[index];
                out.push(
                    Token::Mark {
                        entry: index,
                        text: entry.label(),
                    },
                    entry.range.0,
                );
                absorbing = matches!(entry.kind, Kind::Filler | Kind::Unsure)
                    .then_some((out.tokens.len() - 1, 0));
                next += 1;
            }
            if let Some((at, count)) = absorbing
                && let Token::Mark { entry, text: label } = &mut out.tokens[at]
                && entries[*entry].range.0 <= middle
                && middle <= entries[*entry].range.1
                // The words around an isolated sound can stretch over it.
                && (!matches!(
                    entries[*entry].item.finding,
                    Finding::Audio {
                        kind: AudioKind::Hesitation,
                        ..
                    }
                ) || (entries[*entry].range.0 - start).max(end - entries[*entry].range.1) < 0.05)
            {
                if count == 0 {
                    label.clone_from(&text);
                } else {
                    label.push(' ');
                    label.push_str(&text);
                }
                absorbing = Some((at, count + 1));
                continue;
            }
            absorbing = None;
            out.push(Token::Word { text, time: start }, start);
        }
        for &index in &marks[next..] {
            let entry = &entries[index];
            out.push(
                Token::Mark {
                    entry: index,
                    text: entry.label(),
                },
                entry.range.0,
            );
        }
        out.finish();
    }
    (out.paragraphs, out.placed)
}

/// `1:02:05` or, with tenths, `1:02:05.3`.
pub(super) fn clock(seconds: f64, tenths: bool) -> String {
    let seconds = seconds.max(0.0);
    let total = if tenths {
        (seconds * 10.0).floor() / 10.0
    } else {
        seconds.floor()
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Clamped to zero and far below u64::MAX for any recording."
    )]
    let whole = total.floor() as u64;
    let base = format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60);
    if tenths {
        format!(
            "{base}.{:.0}",
            ((total - total.floor()) * 10.0).round().min(9.0)
        )
    } else {
        base
    }
}

/// Thousands separators for counts.
pub(super) fn count(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

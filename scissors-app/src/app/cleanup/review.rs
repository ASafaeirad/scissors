//! Rules, staged decisions and the transcript for the full-screen review.
//!
//! Nothing here touches the timeline. Suggestions keep their source times; `Entry::range` is
//! their project position on the current V1 layout. The scan's layout and audio stay as the
//! anchor: when V1 changes, a session refits onto any layout cut from the scanned clips.
use super::model::{Audio, AudioKind, Finding, MainClip, Suggestion, Word, suggestions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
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
    /// Phrases from the user's list that should not count as filler.
    pub off_words: BTreeSet<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            pauses: true,
            threshold: 0,
            shorten: true,
            fillers: true,
            off_words: BTreeSet::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Fate {
    Remove,
    Keep,
    /// Not selected by the rules and never decided.
    Off,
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
    #[default]
    All,
    Unsure,
    Kept,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub item: Suggestion,
    /// Project seconds.
    pub range: (f64, f64),
    pub kind: Kind,
    /// The phrase from the user's list, for filler words.
    pub word: Option<String>,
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
                AudioKind::Filler(word) => format!("Filler word «{word}»"),
                AudioKind::Hesitation => "Short sound".into(),
                AudioKind::Restart(first) => format!("Restart «{first}»"),
            },
        }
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
    /// Project seconds of the first token.
    pub time: f64,
    pub rtl: bool,
    pub tokens: Vec<Token>,
}

/// One scan's results with the user's staged decisions.
pub(super) struct Session {
    /// The current V1 layout, with the editor's clip ids.
    pub track: Vec<MainClip>,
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
    decisions: HashMap<DecisionKey, Fate>,
    pub history: Vec<(DecisionKey, Fate)>,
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
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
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
            track,
            audio,
            transcribed,
            vocabulary: String::new(),
            entries: Vec::new(),
            paragraphs: Vec::new(),
            entry_paragraph: Vec::new(),
            decisions: HashMap::new(),
            history: Vec::new(),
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
    }

    /// Fits the scan onto a new V1 layout, if every clip in it was cut from a scanned clip:
    /// the same source, stream and speed, keeping only scanned source times. Returns whether
    /// it fit; otherwise the session stays on its previous layout.
    pub(super) fn rebase(&mut self, track: Vec<MainClip>) -> bool {
        let within = |inner: &[(f64, f64)], outer: &[(f64, f64)]| {
            inner.iter().all(|&(from, to)| {
                outer
                    .iter()
                    .any(|&(start, end)| start - 1e-6 <= from && to <= end + 1e-6)
            })
        };
        // A split gives the right piece a new id. Keep adjoining, forward-moving pieces
        // together before assigning an unused copy of the same recording.
        let mut origins: Vec<usize> = Vec::with_capacity(track.len());
        for (position, clip) in track.iter().enumerate() {
            let continuation = position.checked_sub(1).and_then(|previous| {
                let left = &track[previous];
                (left.offset.saturating_add(left.length) == clip.offset
                    && left.ranges.last()?.1 <= clip.ranges.first()?.0)
                    .then_some(origins[previous])
            });
            let Some(origin) = (0..self.scanned.len())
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
                        origins.contains(&index),
                        scanned.offset.abs_diff(clip.offset),
                    )
                })
            else {
                return false;
            };
            origins.push(origin);
        }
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
            Kind::Filler => {
                rules.fillers
                    && entry
                        .word
                        .as_ref()
                        .is_none_or(|word| !rules.off_words.contains(word))
            }
            Kind::Unsure => rules.fillers,
        }
    }

    pub(super) fn fate(&self, index: usize, rules: &Rules) -> Fate {
        if let Some(fate) = self.decisions.get(&self.entries[index].key) {
            return *fate;
        }
        if self.ruled(index, rules) {
            Fate::Remove
        } else {
            Fate::Off
        }
    }

    pub(super) fn decide(&mut self, index: usize, fate: Fate) {
        self.record(self.entries[index].key, fate);
    }

    pub(super) fn record(&mut self, key: DecisionKey, fate: Fate) {
        self.decisions.insert(key, fate);
        self.history.push((key, fate));
    }

    pub(super) const fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    /// Reverts the last decision and returns the entry it was about.
    pub(super) fn undo(&mut self) -> Option<usize> {
        let (key, _) = self.history.pop()?;
        if let Some(&(_, previous)) = self.history.iter().rev().find(|(k, _)| *k == key) {
            self.decisions.insert(key, previous);
        } else {
            self.decisions.remove(&key);
        }
        self.entries.iter().position(|entry| entry.key == key)
    }

    /// Entries the current view steps through, in timeline order.
    pub(super) fn shown(&self, show: Show, rules: &Rules) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&index| {
                let fate = self.fate(index, rules);
                fate != Fate::Off
                    && match show {
                        Show::All => true,
                        Show::Unsure => self.entries[index].kind == Kind::Unsure,
                        Show::Kept => fate == Fate::Keep,
                    }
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

    /// Source ranges to cut, in timeline order, with pauses narrowed to the rules' silence.
    pub(super) fn cuts(&self, rules: &Rules) -> Vec<Suggestion> {
        (0..self.entries.len())
            .filter(|&index| self.fate(index, rules) == Fate::Remove)
            .map(|index| self.cut(index, rules))
            .collect()
    }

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

    /// Project seconds the staged removals save.
    pub(super) fn saved(&self, rules: &Rules) -> f64 {
        (0..self.entries.len())
            .filter(|&index| self.fate(index, rules) == Fate::Remove)
            .map(|index| {
                let (start, end) = self.cut_range(index, rules);
                end - start
            })
            .sum()
    }

    pub(super) fn count(&self, rules: &Rules, fate: Fate) -> usize {
        (0..self.entries.len())
            .filter(|&index| self.fate(index, rules) == fate)
            .count()
    }

    /// Pauses at least as long as the threshold, whether or not pauses are on.
    pub(super) fn pause_count(&self, rules: &Rules) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                entry.kind == Kind::Pause && entry.silence() >= THRESHOLDS[rules.threshold] - 1e-6
            })
            .count()
    }

    /// Filler words from enabled phrases, plus unsure sounds.
    pub(super) fn filler_count(&self, rules: &Rules) -> usize {
        self.entries
            .iter()
            .filter(|entry| match entry.kind {
                Kind::Pause => false,
                Kind::Unsure => true,
                Kind::Filler => entry
                    .word
                    .as_ref()
                    .is_none_or(|word| !rules.off_words.contains(word)),
            })
            .count()
    }

    pub(super) fn word_count(&self, word: &str) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.word.as_deref() == Some(word))
            .count()
    }

    /// Unsure entries the rules or the user selected.
    pub(super) fn unsure_count(&self, rules: &Rules) -> usize {
        (0..self.entries.len())
            .filter(|&index| {
                self.entries[index].kind == Kind::Unsure && self.fate(index, rules) != Fate::Off
            })
            .count()
    }

    /// A few words around an entry, for the frame caption.
    pub(super) fn context(&self, index: usize) -> Option<(bool, Vec<Token>)> {
        let paragraph = &self.paragraphs[self.entry_paragraph[index]?];
        let at = paragraph
            .tokens
            .iter()
            .position(|token| matches!(token, Token::Mark { entry, .. } if *entry == index))?;
        let from = at.saturating_sub(5);
        let to = (at + 6).min(paragraph.tokens.len());
        Some((paragraph.rtl, paragraph.tokens[from..to].to_vec()))
    }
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
    let (kind, word) = match &item.finding {
        Finding::Gap
        | Finding::Audio {
            kind: AudioKind::Pause,
            ..
        } => (Kind::Pause, None),
        Finding::Audio {
            kind: AudioKind::Filler(word),
            ..
        } => (Kind::Filler, Some(word.clone())),
        Finding::Audio { .. } => (Kind::Unsure, None),
    };
    Some(Entry {
        item,
        range,
        kind,
        word,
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
                    time,
                    rtl: self.rtl,
                    tokens,
                });
            }
            self.words = 0;
        }
    }
    let mut out = Builder {
        rtl,
        paragraphs: Vec::new(),
        placed: vec![None; entries.len()],
        tokens: Vec::new(),
        time: None,
        words: 0,
    };
    for (clip, audio) in track.iter().zip(audio) {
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
                && !matches!(
                    entries[*entry].item.finding,
                    Finding::Audio {
                        kind: AudioKind::Hesitation,
                        ..
                    }
                )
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

/// `25:12` for minutes and seconds saved.
pub(super) fn minutes(seconds: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "Clamped to zero and far below u64::MAX for any recording."
    )]
    let whole = seconds.max(0.0).round() as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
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

/// Evenly spaced ruler times for `duration`, at most six.
pub(super) fn ruler(duration: f64) -> Vec<f64> {
    const STEPS: [f64; 10] = [
        5.0, 10.0, 30.0, 60.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0,
    ];
    let step = STEPS
        .into_iter()
        .find(|step| duration / step <= 5.0)
        .unwrap_or_else(|| duration.max(1.0));
    let mut times = Vec::new();
    let mut time = 0.0;
    while time < duration - step * 0.25 || times.is_empty() {
        times.push(time);
        time += step;
    }
    times
}

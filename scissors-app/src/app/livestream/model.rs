//! What the scan found in a livestream and what the user decided about it. Lengths, joins and
//! progress are always worked out from the decisions, so one change updates every number.
use super::super::cleanup::model::Word;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub(super) type Id = u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Repeat,
    OffTopic,
    Waiting,
    /// Debugging that teaches nothing. Failed attempts that explain something stay.
    Detour,
    LongExplanation,
    NoSpeech,
}

impl Kind {
    pub(super) const ALL: [Self; 6] = [
        Self::Repeat,
        Self::OffTopic,
        Self::Waiting,
        Self::Detour,
        Self::LongExplanation,
        Self::NoSpeech,
    ];

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Repeat => "Repeat",
            Self::OffTopic => "Off topic",
            Self::Waiting => "Waiting",
            Self::Detour => "Debugging detour",
            Self::LongExplanation => "Long explanation",
            Self::NoSpeech => "No speech",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Decision {
    Keep,
    Remove,
    Later,
}

/// An earlier passage a cut relies on: the same thing explained where it stays.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Need {
    pub start: f64,
    pub end: f64,
}

/// A passage the scan suggests removing. Times are in recording seconds.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Cut {
    pub id: Id,
    pub kind: Kind,
    pub title: String,
    pub reason: String,
    pub start: f64,
    pub end: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub need: Option<Need>,
    /// A word the passage depends on. The cut waits until it is settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub term: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// A change to the transcript requires a fresh safety check before removal.
    #[serde(default)]
    pub checking: bool,
    /// Where the user moved the cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edges: Option<(f64, f64)>,
}

impl Cut {
    fn remap(&self, map: impl Fn(f64) -> f64, gone: impl Fn(f64, f64) -> bool) -> Self {
        let lost = self
            .need
            .as_ref()
            .is_some_and(|need| gone(need.start, need.end));
        Self {
            decision: if lost && self.decision == Some(Decision::Remove) {
                None
            } else {
                self.decision
            },
            checking: self.checking && !lost,
            reason: if lost {
                "The earlier explanation was self. Review this passage again before removing it."
                    .into()
            } else {
                self.reason.clone()
            },
            start: map(self.start),
            end: map(self.end),
            edges: self.edges.map(|(start, end)| (map(start), map(end))),
            need: self
                .need
                .as_ref()
                .filter(|need| !gone(need.start, need.end))
                .map(|need| Need {
                    start: map(need.start),
                    end: map(need.end),
                }),
            ..self.clone()
        }
    }

    pub(super) fn range(&self) -> (f64, f64) {
        self.edges.unwrap_or((self.start, self.end))
    }

    pub(super) fn length(&self) -> f64 {
        let (start, end) = self.range();
        end - start
    }

    /// How far the edges can move, which is also what the timeline shows around the cut.
    pub(super) fn room(&self, duration: f64) -> (f64, f64) {
        let around = (0.4 * (self.end - self.start)).max(20.0);
        (
            (self.start - around).max(0.0),
            (self.end + around).min(duration),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Answer {
    Use,
    Edit(String),
    Keep,
    Later,
}

/// A word the scan was not sure of. `spans` are the word ranges it was heard in.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Term {
    pub id: Id,
    pub spans: Vec<(usize, usize)>,
    pub suggestion: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Answer>,
}

impl Term {
    pub(super) const fn settled(&self) -> bool {
        matches!(
            self.answer,
            Some(Answer::Use | Answer::Edit(_) | Answer::Keep)
        )
    }

    /// The spelling the transcript shows, if it differs from what was heard.
    pub(super) fn spelling(&self) -> Option<&str> {
        match &self.answer {
            Some(Answer::Use) => Some(&self.suggestion),
            Some(Answer::Edit(text)) => Some(text),
            _ => None,
        }
    }

    /// The spelling to name the word by, settled or not.
    pub(super) fn name(&self) -> &str {
        self.spelling().unwrap_or(&self.suggestion)
    }
}

/// A spelling the scan corrected by itself.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Fix {
    pub span: (usize, usize),
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Section {
    pub id: Id,
    pub start: f64,
    pub title: String,
    /// The user opened its review.
    #[serde(default)]
    pub seen: bool,
    /// Marked as reviewed without any suggestion to decide.
    #[serde(default)]
    pub reviewed: bool,
}

/// A line of the transcript.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub start: f64,
    pub end: f64,
    /// The words it covers.
    pub words: (usize, usize),
    pub text: String,
}

/// Splits a transcript where the speaker pauses or a sentence ends.
pub(super) fn line_ranges(words: &[Word]) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for index in 0..words.len() {
        let length = index + 1 - start;
        let word = &words[index];
        let gap = words
            .get(index + 1)
            .map_or(f64::INFINITY, |next| next.start - word.end);
        let sentence = word.text.trim_end().ends_with(['.', '?', '!', '؟', '؛']);
        if gap > 0.8
            || (sentence && length >= 4)
            || length >= 16
            || word.end - words[start].start > 12.0
        {
            lines.push((start, index + 1));
            start = index + 1;
        }
    }
    lines
}

/// Words `from..to` with their corrected spellings. `fixes` holds word spans.
pub(super) fn spoken(
    words: &[Word],
    (from, to): (usize, usize),
    fixes: &[((usize, usize), &str)],
) -> String {
    let mut out = String::new();
    let mut index = from;
    while index < to {
        let fix = fixes.iter().find(|((start, _), _)| *start == index);
        let (text, next) = fix.map_or_else(
            || (words[index].text.trim(), index + 1),
            |&((_, end), text)| (text, end.max(index + 1)),
        );
        if !text.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(text);
        }
        index = next;
    }
    out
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

/// A place in the draft where footage was taken out.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Join {
    pub start: f64,
    pub end: f64,
    /// Indices of the cuts that meet here, in order.
    pub cuts: Vec<usize>,
}

/// How far a section is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum Progress {
    None,
    Begun,
    Done,
}

/// A section with everything its rows show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SectionView {
    pub index: usize,
    pub id: Id,
    pub title: String,
    pub start: f64,
    pub end: f64,
    /// Indices of its cuts, in order.
    pub cuts: Vec<usize>,
    pub open: usize,
    pub later: usize,
    /// Its length in the draft.
    pub draft: f64,
    pub progress: Progress,
    /// The scan has looked for cuts here.
    pub ready: bool,
}

impl SectionView {
    pub(super) fn length(&self) -> f64 {
        self.end - self.start
    }

    pub(super) fn contains(&self, time: f64) -> bool {
        time >= self.start && time < self.end
    }
}

/// Which decision a mark shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum State {
    Open,
    Remove,
    Keep,
    Later,
    /// Waits for a word.
    Held,
}

impl State {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Open => "to decide",
            Self::Remove => "marked",
            Self::Keep => "kept",
            Self::Later => "saved for later",
            Self::Held => "waits for a word",
        }
    }
}

/// The scanned livestream: its transcript, sections, words to check and suggested cuts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Edit {
    pub words: Arc<Vec<Word>>,
    pub fixes: Arc<Vec<Fix>>,
    pub lines: Arc<Vec<Line>>,
    pub terms: Vec<Term>,
    pub sections: Vec<Section>,
    /// Sorted by start.
    pub cuts: Vec<Cut>,
    /// Ranges the scan has not looked at yet.
    pub pending: Vec<(f64, f64)>,
    pub duration: f64,
}

impl Edit {
    /// Migrate grouped answers and automatic fixes into independently editable occurrences.
    pub(super) fn expose_corrections(&mut self) {
        let mut next = self
            .terms
            .iter()
            .map(|term| term.id)
            .max()
            .unwrap_or_default();
        let mut extra = Vec::new();
        for term in &mut self.terms {
            for span in term.spans.split_off(1) {
                next += 1;
                extra.push(Term {
                    id: next,
                    spans: vec![span],
                    ..term.clone()
                });
            }
        }
        self.terms.extend(extra);
        for fix in std::mem::take(&mut self.fixes).iter() {
            next += 1;
            self.terms.push(Term{id:next,spans:vec![fix.span],suggestion:fix.text.clone(),answer:Some(Answer::Use), reason:"Corrected automatically. Listen and choose Keep original to revert this occurrence.".into()});
        }
        self.terms.sort_by_key(|term| term.spans[0].0);
    }

    pub(super) fn matching_terms(&self, id: Id) -> Vec<Id> {
        let Some(term) = self.term(id) else {
            return Vec::new();
        };
        let heard = |term: &Term| spoken(&self.words, term.spans[0], &[]);
        let original = heard(term);
        self.terms
            .iter()
            .filter(|other| {
                other.id == id
                    || (!other.settled()
                        && other.suggestion == term.suggestion
                        && same_word(&heard(other), &original))
            })
            .map(|term| term.id)
            .collect()
    }

    /// Rebuilds the transcript's lines with every correction in place.
    pub(super) fn rebuild_lines(&mut self) {
        let mut fixes: Vec<_> = self
            .fixes
            .iter()
            .map(|fix| (fix.span, fix.text.as_str()))
            .collect();
        for term in &self.terms {
            if let Some(text) = term.spelling() {
                fixes.extend(term.spans.iter().map(|&span| (span, text)));
            }
        }
        fixes.sort_by_key(|(span, _)| span.0);
        let words = &self.words;
        let lines = line_ranges(words)
            .into_iter()
            .map(|(from, to)| {
                let first = fixes.partition_point(|((_, end), _)| *end <= from);
                let last = fixes.partition_point(|((start, _), _)| *start < to);
                Line {
                    start: words[from].start,
                    end: words[to - 1].end,
                    words: (from, to),
                    text: spoken(words, (from, to), &fixes[first..last.max(first)]),
                }
            })
            .collect();
        self.lines = Arc::new(lines);
    }

    pub(super) fn cut(&self, id: Id) -> Option<&Cut> {
        self.cuts.iter().find(|cut| cut.id == id)
    }

    pub(super) fn cut_mut(&mut self, id: Id) -> Option<&mut Cut> {
        self.cuts.iter_mut().find(|cut| cut.id == id)
    }

    pub(super) fn term(&self, id: Id) -> Option<&Term> {
        self.terms.iter().find(|term| term.id == id)
    }

    pub(super) fn next_id(&self) -> Id {
        let sections = self.sections.iter().map(|section| section.id);
        sections.max().unwrap_or_default() + 1
    }

    pub(super) fn words_left(&self) -> usize {
        self.terms.iter().filter(|term| !term.settled()).count()
    }

    pub(super) fn depends_on(&self, cut: &Cut, term: &Term) -> bool {
        if cut.term == Some(term.id) {
            return true;
        }
        let (start, end) = cut.range();
        term.spans.iter().any(|&(from, to)| {
            let Some((first, last)) = self.words.get(from).zip(self.words.get(to - 1)) else {
                return false;
            };
            let overlaps = |a, b| first.start < b && last.end > a;
            overlaps(start, end)
                || cut
                    .need
                    .as_ref()
                    .is_some_and(|need| overlaps(need.start, need.end))
        })
    }

    pub(super) fn waits_for(&self, cut: &Cut) -> Option<&Term> {
        self.terms
            .iter()
            .find(|term| !term.settled() && self.depends_on(cut, term))
    }

    pub(super) fn conflicts_with_decisions(&self, new: &Cut) -> bool {
        self.cuts.iter().any(|old| {
            let (a, b) = old.range();
            old.decision.is_some()
                && ((new.start < b && new.end > a) || (new.start < old.end && new.end > old.start))
        })
    }

    pub(super) fn approved(&self, cut: &Cut) -> bool {
        cut.decision == Some(Decision::Remove) && !cut.checking && self.waits_for(cut).is_none()
    }

    pub(super) fn state(&self, cut: &Cut) -> State {
        match cut.decision {
            Some(Decision::Keep) => State::Keep,
            Some(Decision::Remove) if !self.approved(cut) => State::Held,
            Some(Decision::Remove) => State::Remove,
            Some(Decision::Later) => State::Later,
            None if cut.checking || self.waits_for(cut).is_some() => State::Held,
            None => State::Open,
        }
    }

    fn removed_except(&self, skip: Option<Id>) -> Vec<(f64, f64)> {
        union(
            self.cuts
                .iter()
                .filter(|cut| self.approved(cut) && Some(cut.id) != skip)
                .map(Cut::range)
                .collect(),
        )
    }

    /// Old projects could save a removal even while a word was still disputed.
    pub(super) fn reopen_disputed(&mut self) {
        for index in 0..self.cuts.len() {
            let cut = &self.cuts[index];
            if cut.decision == Some(Decision::Remove) && !self.approved(cut) {
                self.cuts[index].decision = None;
            }
        }
    }

    /// The recording ranges the draft leaves out.
    pub(super) fn removed(&self) -> Vec<(f64, f64)> {
        self.removed_except(None)
    }

    /// Whether a cut relies on a passage that is now cut too, so viewers would never see it.
    pub(super) fn loose(&self, cut: &Cut) -> bool {
        let Some(need) = &cut.need else {
            return false;
        };
        if cut.decision != Some(Decision::Remove) {
            return false;
        }
        let mut removed = self.removed_except(Some(cut.id));
        // The cut itself can be dragged over what it relies on.
        removed.extend(cut.edges);
        covered(&union(removed), need.start, need.end) > 1.0
    }

    pub(super) fn saved_for_later(&self) -> usize {
        let later = Some(Decision::Later);
        self.cuts.iter().filter(|cut| cut.decision == later).count()
    }

    /// Suggestions without a final decision. Their footage stays in.
    pub(super) fn undecided(&self) -> usize {
        self.cuts
            .iter()
            .filter(|cut| matches!(cut.decision, None | Some(Decision::Later)))
            .count()
    }

    pub(super) fn draft_length(&self) -> f64 {
        self.duration - covered(&self.removed(), 0.0, self.duration)
    }

    pub(super) fn views(&self) -> Vec<SectionView> {
        let removed = self.removed();
        self.sections
            .iter()
            .enumerate()
            .map(|(index, section)| {
                let start = section.start;
                let end = self
                    .sections
                    .get(index + 1)
                    .map_or(self.duration, |next| next.start);
                let cuts: Vec<usize> = (0..self.cuts.len())
                    .filter(|&cut| {
                        let middle = f64::midpoint(self.cuts[cut].start, self.cuts[cut].end);
                        middle >= start && middle < end
                    })
                    .collect();
                let decided = |decision| {
                    let cuts = cuts.iter();
                    cuts.filter(|&&cut| self.cuts[cut].decision == decision)
                        .count()
                };
                let open = decided(None);
                let ready = covered(&self.pending, start, end) <= 1.0;
                let done = ready && (section.reviewed || (!cuts.is_empty() && open == 0));
                let begun = section.seen || open < cuts.len();
                SectionView {
                    index,
                    id: section.id,
                    title: section.title.clone(),
                    start,
                    end,
                    open,
                    later: decided(Some(Decision::Later)),
                    draft: end - start - covered(&removed, start, end),
                    progress: if done {
                        Progress::Done
                    } else if begun && !cuts.is_empty() {
                        Progress::Begun
                    } else {
                        Progress::None
                    },
                    ready,
                    cuts,
                }
            })
            .collect()
    }

    pub(super) fn joins(&self) -> Vec<Join> {
        let marked = |cut: &Cut| self.approved(cut);
        self.removed()
            .into_iter()
            .map(|(start, end)| Join {
                start,
                end,
                cuts: (0..self.cuts.len())
                    .filter(|&index| {
                        let cut = &self.cuts[index];
                        let (from, to) = cut.range();
                        marked(cut) && from < end && to > start
                    })
                    .collect(),
            })
            .collect()
    }

    /// Moves a cut's edges, keeping it at least a second long and inside its surroundings.
    pub(super) fn set_edges(&mut self, id: Id, start: f64, end: f64) {
        let duration = self.duration;
        let Some(cut) = self.cut_mut(id) else {
            return;
        };
        let (low, high) = cut.room(duration);
        let start = start.clamp(low, (high - 1.0).max(low));
        let end = end.clamp(start + 1.0, high.max(start + 1.0));
        let moved = (start - cut.start).abs() > 0.05 || (end - cut.end).abs() > 0.05;
        cut.edges = moved.then_some((start, end));
        if self
            .cut(id)
            .is_some_and(|cut| cut.decision == Some(Decision::Remove) && !self.approved(cut))
            && let Some(cut) = self.cut_mut(id)
        {
            cut.decision = None;
        }
    }

    /// Moves the line between two sections, leaving each at least half a minute.
    pub(super) fn move_section(&mut self, index: usize, time: f64) {
        const SHORTEST: f64 = 30.0;
        if index == 0 || index >= self.sections.len() {
            return;
        }
        let low = self.sections[index - 1].start + SHORTEST;
        let next = self.sections.get(index + 1);
        let high = next.map_or(self.duration, |next| next.start) - SHORTEST;
        if low <= high {
            self.sections[index].start = time.round().clamp(low, high);
        }
    }

    /// The line being said at `time`, unless the speaker has been quiet for a while.
    pub(super) fn line_at(&self, time: f64) -> Option<usize> {
        self.line_within(time, 4.0)
    }

    /// The caption under the picture. It stays through a pause, but not into a silent stretch.
    pub(super) fn caption_at(&self, time: f64) -> Option<usize> {
        let silent = self.cuts.iter().any(|cut| {
            let (start, end) = cut.range();
            cut.kind == Kind::NoSpeech && (start..end).contains(&time)
        });
        if silent {
            return None;
        }
        self.line_within(time, 60.0)
    }

    fn line_within(&self, time: f64, quiet: f64) -> Option<usize> {
        let index = self
            .lines
            .partition_point(|line| line.start <= time + 0.05)
            .checked_sub(1)?;
        (time - self.lines[index].end < quiet).then_some(index)
    }

    /// The lines that start inside a recording range.
    pub(super) fn lines_in(&self, start: f64, end: f64) -> std::ops::Range<usize> {
        let first = self.lines.partition_point(|line| line.start < start - 0.05);
        let last = self.lines.partition_point(|line| line.start < end - 0.05);
        first..last.max(first)
    }

    /// Carries the edit over to footage without `removed`. Sections touched by a range in
    /// `changed` become `pending` again and lose the suggestions nobody decided about.
    pub(super) fn without(&self, removed: &[(f64, f64)], changed: &[(f64, f64)]) -> Self {
        let map = |time: f64| time - covered(removed, 0.0, time);
        let gone = |start: f64, end: f64| covered(removed, start, end) > 0.05;
        let views = self.views();
        let mut kept = vec![None; self.words.len() + 1];
        let mut words = Vec::with_capacity(self.words.len());
        for (index, word) in self.words.iter().enumerate() {
            if !gone(word.start, word.end) {
                kept[index] = Some(words.len());
                words.push(Word {
                    start: map(word.start),
                    end: map(word.end),
                    ..word.clone()
                });
            }
        }
        let span = |(from, to): (usize, usize)| {
            let start = kept[from]?;
            let end = kept[to - 1]? + 1;
            (end - start == to - from).then_some((start, end))
        };
        let changed: Vec<_> = views
            .iter()
            .filter(|view| covered(changed, view.start, view.end) > 0.05)
            .collect();
        let sections: Vec<_> = views
            .iter()
            .filter(|view| map(view.end) - map(view.start) > 1.0)
            .map(|view| Section {
                start: map(view.start),
                ..self.sections[view.index].clone()
            })
            .collect();
        let cuts = self.cuts.iter().enumerate().filter_map(|(index, cut)| {
            let recheck = changed.iter().any(|view| view.cuts.contains(&index));
            let (start, end) = cut.range();
            let left = map(end) - map(start);
            // A cut that was applied, or cut by hand, has nothing left to decide.
            if left < 1.0 || (recheck && cut.decision.is_none()) {
                return None;
            }
            Some(cut.remap(map, gone))
        });
        let mut edit = Self {
            fixes: Arc::new(
                self.fixes
                    .iter()
                    .filter_map(|fix| {
                        Some(Fix {
                            span: span(fix.span)?,
                            text: fix.text.clone(),
                        })
                    })
                    .collect(),
            ),
            terms: self
                .terms
                .iter()
                .filter_map(|term| {
                    let spans: Vec<_> = term.spans.iter().copied().filter_map(span).collect();
                    (!spans.is_empty()).then(|| Term {
                        spans,
                        ..term.clone()
                    })
                })
                .collect(),
            cuts: cuts.collect(),
            pending: changed
                .iter()
                .map(|view| (map(view.start), map(view.end)))
                .chain(
                    self.pending
                        .iter()
                        .map(|&(start, end)| (map(start), map(end))),
                )
                .filter(|(start, end)| end - start > 1.0)
                .collect(),
            sections,
            duration: map(self.duration),
            words: Arc::new(words),
            lines: Arc::default(),
        };
        edit.pending = union(edit.pending);
        edit.rebuild_lines();
        edit
    }
}

/// Preserve identifier punctuation and the position of digits, including for mixed Persian text.
pub(super) fn technical_key(text: &str) -> String {
    text.trim()
        .trim_end_matches(['.', ',', '،', '؟', '?', '!', '؛', ':', '。'])
        .chars()
        .filter_map(|c| match c {
            'ي' | 'ى' => Some('ی'),
            'ك' => Some('ک'),
            'آ' | 'أ' | 'إ' => Some('ا'),
            '\u{064b}'..='\u{065f}' | '\u{0670}' | 'ـ' | '\u{200c}' => None,
            _ if c.is_whitespace() => None,
            _ => Some(c),
        })
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn same_word(a: &str, b: &str) -> bool {
    let key = technical_key(a);
    !key.is_empty() && key == technical_key(b)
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

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in crate::app::livestream) fn word(start: f64, text: &str) -> Word {
        Word {
            start,
            end: start + 0.4,
            text: format!(" {text}"),
            probability: Some(0.9),
        }
    }

    pub(in crate::app::livestream) fn cut(id: Id, start: f64, end: f64) -> Cut {
        Cut {
            id,
            kind: Kind::Repeat,
            title: format!("Cut {id}"),
            reason: String::new(),
            start,
            end,
            need: None,
            term: None,
            checking: false,
            decision: None,
            edges: None,
        }
    }

    fn section(id: Id, start: f64) -> Section {
        Section {
            id,
            start,
            title: format!("Section {id}"),
            seen: false,
            reviewed: false,
        }
    }

    fn edit() -> Edit {
        Edit {
            sections: vec![section(1, 0.0), section(2, 100.0), section(3, 200.0)],
            cuts: vec![
                cut(1, 10.0, 30.0),
                cut(2, 110.0, 130.0),
                cut(3, 120.0, 150.0),
            ],
            duration: 300.0,
            ..Edit::default()
        }
    }

    #[test]
    fn overlapping_cuts_make_one_join_and_are_never_counted_twice() {
        let mut edit = edit();
        edit.cuts[1].decision = Some(Decision::Remove);
        edit.cuts[2].decision = Some(Decision::Remove);
        assert!((edit.draft_length() - 260.0).abs() < 1e-9);
        let joins = edit.joins();
        assert_eq!(joins.len(), 1);
        assert_eq!(joins[0].cuts, [1, 2]);
        let views = edit.views();
        assert_eq!(views[1].progress, Progress::Done);
        assert!((views[1].draft - 60.0).abs() < 1e-9);
        assert_eq!(views[0].progress, Progress::None);
        assert_eq!(views[2].progress, Progress::None);
    }

    #[test]
    fn a_cut_is_loose_only_while_what_it_relies_on_is_cut_too() {
        let mut edit = edit();
        edit.cuts[2].need = Some(Need {
            start: 12.0,
            end: 20.0,
        });
        edit.cuts[2].decision = Some(Decision::Remove);
        assert!(!edit.loose(&edit.cuts[2]));
        edit.cuts[0].decision = Some(Decision::Remove);
        assert!(edit.loose(&edit.cuts[2]));
        edit.cuts[2].decision = Some(Decision::Keep);
        assert!(!edit.loose(&edit.cuts[2]));
    }

    #[test]
    fn a_cut_waits_for_its_word_until_the_word_or_the_cut_is_settled() {
        let mut edit = edit();
        edit.terms.push(Term {
            id: 7,
            spans: vec![(0, 1)],
            suggestion: "useEffect".into(),
            reason: String::new(),
            answer: Some(Answer::Later),
        });
        edit.cuts[0].term = Some(7);
        assert_eq!(edit.state(&edit.cuts[0]), State::Held);
        assert_eq!(edit.words_left(), 1);
        edit.terms[0].answer = Some(Answer::Keep);
        assert_eq!(edit.state(&edit.cuts[0]), State::Open);
        edit.terms[0].answer = None;
        edit.cuts[0].decision = Some(Decision::Keep);
        assert_eq!(edit.state(&edit.cuts[0]), State::Keep);
    }

    #[test]
    fn all_unresolved_dependencies_guard_approval_including_moved_edges() {
        let mut edit = edit();
        let start = edit.cuts[0].start;
        edit.words = Arc::new(vec![word(start - 2.0, "one"), word(start + 1.0, "two")]);
        for (index, id) in [1, 2].into_iter().enumerate() {
            edit.terms.push(Term {
                id,
                spans: vec![(index, index + 1)],
                suggestion: "React".into(),
                reason: String::new(),
                answer: None,
            });
        }
        let cut = edit.cuts[0].clone();
        assert_eq!(edit.waits_for(&cut).unwrap().id, 2);
        edit.terms[1].answer = Some(Answer::Use);
        edit.cuts[0].decision = Some(Decision::Remove);
        assert!(edit.approved(&edit.cuts[0]));
        edit.set_edges(cut.id, start - 3.0, cut.end);
        assert_eq!(edit.cuts[0].decision, None);
        assert_eq!(edit.waits_for(&edit.cuts[0]).unwrap().id, 1);
        assert!(edit.removed().is_empty());
    }

    #[test]
    fn old_grouped_answers_and_automatic_fixes_can_be_reverted_one_at_a_time() {
        let mut edit = Edit {
            words: Arc::new(vec![word(0.0, "ریکت"), word(1.0, "ریکت"), word(2.0, "نود")]),
            fixes: Arc::new(vec![Fix {
                span: (2, 3),
                text: "Node".into(),
            }]),
            terms: vec![Term {
                id: 7,
                spans: vec![(0, 1), (1, 2)],
                suggestion: "React".into(),
                reason: String::new(),
                answer: None,
            }],
            ..Edit::default()
        };
        edit.expose_corrections();
        assert_eq!(edit.matching_terms(7), [7, 8]);
        edit.terms[0].answer = Some(Answer::Use);
        assert_eq!(edit.terms[1].answer, None);
        assert_eq!(edit.terms[2].spelling(), Some("Node"));
        edit.terms[2].answer = Some(Answer::Keep);
        edit.rebuild_lines();
        assert_eq!(edit.lines[0].text, "React ریکت نود");
    }

    #[test]
    fn corrections_replace_every_word_they_cover() {
        let words = ["اینجا", "از", "یوز", "افکت", "استفاده", "می‌کنیم."];
        let mut time = 0.0;
        let mut edit = Edit {
            words: Arc::new(
                words
                    .into_iter()
                    .map(|text| {
                        time += 0.5;
                        word(time, text)
                    })
                    .collect(),
            ),
            terms: vec![Term {
                id: 1,
                spans: vec![(2, 4)],
                suggestion: "useEffect".into(),
                reason: String::new(),
                answer: None,
            }],
            ..Edit::default()
        };
        edit.rebuild_lines();
        assert_eq!(edit.lines[0].text, words.join(" "));
        edit.terms[0].answer = Some(Answer::Use);
        edit.rebuild_lines();
        assert_eq!(edit.lines[0].text, "اینجا از useEffect استفاده می‌کنیم.");
    }

    #[test]
    fn edges_and_boundaries_stay_inside_their_limits() {
        let mut edit = edit();
        edit.set_edges(1, -50.0, 500.0);
        assert_eq!(edit.cuts[0].range(), (0.0, 50.0));
        edit.set_edges(1, 10.0, 30.0);
        assert_eq!(edit.cuts[0].edges, None);
        edit.move_section(1, 5.0);
        assert!((edit.sections[1].start - 30.0).abs() < 1e-9);
        edit.move_section(0, 50.0);
        assert!(edit.sections[0].start.abs() < 1e-9);
    }

    #[test]
    fn rechecking_keeps_decisions_and_only_reopens_edited_sections() {
        let mut edit = edit();
        edit.cuts[0].decision = Some(Decision::Remove);
        edit.cuts[2].decision = Some(Decision::Keep);
        edit.words = Arc::new(vec![
            word(5.0, "one"),
            word(105.0, "two"),
            word(250.0, "three"),
        ]);
        edit.rebuild_lines();
        let next = edit.without(&[(100.0, 110.0)], &[(100.0, 110.0)]);
        assert!((next.duration - 290.0).abs() < 1e-9);
        assert_eq!(next.pending, [(100.0, 190.0)]);
        assert_eq!(
            next.cuts.iter().map(|cut| cut.id).collect::<Vec<_>>(),
            [1, 3]
        );
        assert!((next.cuts[1].start - 110.0).abs() < 1e-9);
        assert_eq!(next.words.len(), 2);
        assert!((next.words[1].start - 240.0).abs() < 1e-9);
        assert!(!next.views()[1].ready);
    }
}

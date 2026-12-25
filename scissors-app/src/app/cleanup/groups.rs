//! Suggestions that are decided together, the joins they leave and what is said around them.
use super::{
    model::{Finding, phrases},
    review::{Fate, Rules, Session, Show, State, Token, capitalized, quoted},
};
use crate::app::livestream::model::Progress;
use serde::{Deserialize, Serialize};

/// Suggestions of one kind.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Group {
    Pauses,
    /// A phrase from the user's list.
    Word(String),
    /// Short isolated sounds that may be a filler word.
    Sounds,
    /// Words that were begun, dropped and said again.
    Starts,
}

/// The review takes one type of suggestion at a time, in this order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Step {
    Pauses,
    Sounds,
    /// The words of the list and words that were begun and dropped.
    Words,
}

impl Step {
    pub(super) const ALL: [Self; 3] = [Self::Pauses, Self::Sounds, Self::Words];

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Pauses => "Pauses",
            Self::Sounds => "Short sounds",
            Self::Words => "Filler words",
        }
    }

    /// The name on a tab, where there is little room.
    pub(super) const fn short_name(self) -> &'static str {
        match self {
            Self::Pauses => "Pauses",
            Self::Sounds => "Sounds",
            Self::Words => "Words",
        }
    }

    /// What one of its suggestions is called.
    pub(super) const fn one(self) -> &'static str {
        match self {
            Self::Pauses => "Pause",
            Self::Sounds => "Short sound",
            Self::Words => "Filler word",
        }
    }
}

impl Group {
    pub(super) const fn step(&self) -> Step {
        match self {
            Self::Pauses => Step::Pauses,
            Self::Sounds => Step::Sounds,
            Self::Word(_) | Self::Starts => Step::Words,
        }
    }

    pub(super) fn name(&self) -> String {
        match self {
            Self::Pauses => "Pauses".into(),
            Self::Word(word) => quoted(word),
            Self::Sounds => "Short sounds".into(),
            Self::Starts => "False starts".into(),
        }
    }

    /// The name on a tab, where there is little room.
    pub(super) fn short_name(&self) -> String {
        match self {
            Self::Word(word) => capitalized(word),
            Self::Sounds => "Sounds".into(),
            _ => self.name(),
        }
    }

    /// Whether the scan is not certain about these.
    pub(super) const fn unsure(&self) -> bool {
        matches!(self, Self::Sounds | Self::Starts)
    }
}

/// A group with everything its row shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GroupView {
    pub group: Group,
    pub name: String,
    /// Indices of its suggestions, in timeline order.
    pub entries: Vec<usize>,
    pub open: usize,
    pub remove: usize,
    pub keep: usize,
    pub later: usize,
    /// Some of them must be listened to first.
    pub held: bool,
    /// Project seconds saved if all of them went.
    pub saves: f64,
}

impl GroupView {
    pub(super) const fn progress(&self) -> Progress {
        if self.open == 0 {
            Progress::Done
        } else if self.open < self.entries.len() {
            Progress::Begun
        } else {
            Progress::None
        }
    }

    pub(super) fn status(&self) -> String {
        let all = self.entries.len();
        if self.open == all {
            "Not decided".into()
        } else if self.open > 0 {
            format!("{} to decide", self.open)
        } else if self.remove == all {
            "Marked".into()
        } else if self.keep == all {
            "Kept".into()
        } else if self.later == all {
            "For later".into()
        } else {
            "Mixed".into()
        }
    }

    /// Whether every suggestion has this decision.
    pub(super) const fn all(&self, fate: Fate) -> bool {
        let count = match fate {
            Fate::Remove => self.remove,
            Fate::Keep => self.keep,
            Fate::Later => self.later,
            Fate::Open | Fate::Off => return false,
        };
        count == self.entries.len()
    }
}

/// A place in the draft where footage was taken out.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Join {
    /// Project seconds the cut covers.
    pub start: f64,
    pub end: f64,
    /// Indices of the suggestions that meet here, in order.
    pub entries: Vec<usize>,
}

/// What is said before, inside and after a suggestion.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Around {
    pub before: Vec<String>,
    pub inside: String,
    pub after: Vec<String>,
}

/// Overlap that still counts as beside, since words and cuts are rounded to milliseconds.
const TOUCH: f64 = 0.05;

impl Session {
    /// The groups the rules find, in the order of the steps.
    pub(super) fn groups(&self, rules: &Rules) -> Vec<GroupView> {
        let words = phrases(&self.vocabulary).into_iter().map(Group::Word);
        [Group::Pauses, Group::Sounds]
            .into_iter()
            .chain(words)
            .chain([Group::Starts])
            .filter_map(|group| self.group(group, rules))
            .collect()
    }

    /// The suggestions of one step, in timeline order.
    pub(super) fn in_step(&self, step: Step, show: Show, rules: &Rules) -> Vec<usize> {
        let mut shown = self.shown(show, None, rules);
        shown.retain(|&index| self.entries[index].step() == step);
        shown
    }

    /// The first suggestion of the first step that has any.
    pub(super) fn first(&self, show: Show, rules: &Rules) -> Option<usize> {
        Step::ALL
            .into_iter()
            .find_map(|step| self.in_step(step, show, rules).first().copied())
    }

    fn group(&self, group: Group, rules: &Rules) -> Option<GroupView> {
        let mut view = GroupView {
            name: group.name(),
            group,
            entries: Vec::new(),
            open: 0,
            remove: 0,
            keep: 0,
            later: 0,
            held: false,
            saves: 0.0,
        };
        for index in 0..self.entries.len() {
            if self.entries[index].group() != view.group {
                continue;
            }
            let Some(state) = self.state(index, rules) else {
                continue;
            };
            match state {
                State::Open => view.open += 1,
                State::Held => {
                    view.open += 1;
                    view.held = true;
                }
                State::Remove => view.remove += 1,
                State::Keep => view.keep += 1,
                State::Later => view.later += 1,
            }
            let (start, end) = self.cut_range(index, rules);
            view.saves += end - start;
            view.entries.push(index);
        }
        (!view.entries.is_empty()).then_some(view)
    }

    /// The joins the marked cuts leave, in order. Cuts that touch share one.
    pub(super) fn joins(&self, rules: &Rules) -> Vec<Join> {
        let mut joins: Vec<_> = self
            .removed(rules)
            .into_iter()
            .map(|(start, end)| Join {
                start,
                end,
                entries: Vec::new(),
            })
            .collect();
        for index in 0..self.entries.len() {
            if self.fate(index, rules) != Fate::Remove {
                continue;
            }
            let (start, end) = self.cut_range(index, rules);
            let after = joins.partition_point(|join| join.start <= start + 1e-9);
            if let Some(join) = after.checked_sub(1).and_then(|at| joins.get_mut(at))
                && end <= join.end + 1e-9
            {
                join.entries.push(index);
            }
        }
        joins
    }

    /// Up to `count` words on either side of a suggestion, in its own clip. A gap between two
    /// clips lies between the words of both.
    pub(super) fn around(&self, index: usize, count: usize) -> Around {
        let entry = &self.entries[index];
        let (start, end) = entry.range;
        let Some(clip) = self.track.iter().position(|it| it.id == entry.item.clip) else {
            return Around::default();
        };
        let left = match entry.item.finding {
            Finding::Gap => clip.checked_sub(1),
            Finding::Audio { .. } => Some(clip),
        };
        let text = |word: &super::review::Spoken| word.text.clone();
        let mut before: Vec<_> = self
            .words
            .iter()
            .rev()
            .filter(|word| Some(word.clip) == left && word.end <= start + TOUCH)
            .take(count)
            .map(text)
            .collect();
        before.reverse();
        let after = self
            .words
            .iter()
            .filter(|word| word.clip == clip && word.start >= end - TOUCH)
            .take(count)
            .map(text)
            .collect();
        let inside: Vec<_> = self
            .words
            .iter()
            .filter(|word| {
                let middle = f64::midpoint(word.start, word.end);
                word.clip == clip && start <= middle && middle <= end
            })
            .map(text)
            .collect();
        Around {
            before,
            inside: if inside.is_empty() || entry.group() == Group::Pauses {
                entry.label()
            } else {
                inside.join(" ")
            },
            after,
        }
    }

    /// The part of the transcript around a suggestion, with the marks in it.
    pub(super) fn near(&self, index: usize) -> Vec<Token> {
        const BEFORE: usize = 9;
        const AFTER: usize = 11;
        let Some(home) = self.entry_paragraph[index] else {
            return Vec::new();
        };
        let clip = self.paragraphs[home].clip;
        let tokens: Vec<_> = self.paragraphs[home.saturating_sub(1)..]
            .iter()
            .take(3)
            .filter(|paragraph| paragraph.clip == clip)
            .flat_map(|paragraph| &paragraph.tokens)
            .collect();
        let Some(at) = tokens
            .iter()
            .position(|token| matches!(token, Token::Mark { entry, .. } if *entry == index))
        else {
            return Vec::new();
        };
        let within = |tokens: &mut dyn Iterator<Item = &&Token>, most: usize| {
            let mut words = 0;
            tokens
                .take_while(|token| {
                    words += usize::from(matches!(token, Token::Word { .. }));
                    words <= most
                })
                .count()
        };
        let from = at - within(&mut tokens[..at].iter().rev(), BEFORE);
        let to = at + 1 + within(&mut tokens[at + 1..].iter(), AFTER);
        tokens[from..to]
            .iter()
            .map(|token| (*token).clone())
            .collect()
    }

    /// The line to show under the picture at a project time, without the words in `skips`, and
    /// the place of the word being said.
    pub(super) fn line_at(
        &self,
        time: f64,
        skips: &[(f64, f64)],
    ) -> Option<(Vec<String>, Option<usize>)> {
        const WORDS: usize = 9;
        /// Speech further away has nothing to do with the picture.
        const FAR: f64 = 10.0;
        let clip = self.track.iter().rposition(|clip| {
            std::time::Duration::from_millis(clip.offset).as_secs_f64() <= time + 1e-6
        })?;
        let words: Vec<_> = self
            .words
            .iter()
            .filter(|word| {
                word.clip == clip
                    && !skips
                        .iter()
                        .any(|(start, end)| word.start >= start - TOUCH && word.end <= end + TOUCH)
            })
            .collect();
        let at = words
            .iter()
            .position(|word| time < word.end)
            .or_else(|| words.len().checked_sub(1))?;
        let near = words[at].start - FAR < time && time < words[at].end + FAR
            || at > 0 && time < words[at - 1].end + FAR;
        if !near {
            return None;
        }
        let from = at.saturating_sub(4).min(words.len().saturating_sub(WORDS));
        let line = &words[from..(from + WORDS).min(words.len())];
        let now = line
            .iter()
            .position(|word| word.start <= time && time < word.end);
        Some((line.iter().map(|word| word.text.clone()).collect(), now))
    }
}

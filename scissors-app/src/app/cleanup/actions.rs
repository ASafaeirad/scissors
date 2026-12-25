//! Moving through the review, deciding, and taking decisions back.
use super::*;
use groups::{GroupView, Step};
use project_tracks::TrackToggle;
use review::State;

/// How far the review's buttons move an edge.
pub(super) const EDGE_STEP: f64 = 0.1;

impl Review {
    /// Makes sure the current suggestion is one the rules still find.
    pub(super) fn settle(&mut self, rules: &review::Rules) {
        let found = |index: usize| {
            index < self.session.entries.len() && self.session.fate(index, rules) != Fate::Off
        };
        if !self.current.is_some_and(found) {
            let shown = self.session.in_step(self.step(), Show::All, rules);
            let current = self
                .current
                .filter(|&index| index < self.session.entries.len());
            self.current = self
                .session
                .step(&shown, current, true)
                .or_else(|| self.session.first(Show::All, rules));
            if let Some(index) = self.current {
                self.group = Some(self.session.entries[index].group());
            }
        }
    }

    /// The first suggestion to decide in a step, or else in the first step that has one.
    pub(super) fn first_open(&self, step: Step, rules: &review::Rules) -> Option<usize> {
        self.session
            .in_step(step, Show::Open, rules)
            .first()
            .copied()
            .or_else(|| self.session.first(Show::Open, rules))
    }

    /// What Remove all on the editor's timeline cuts.
    pub(super) fn swept(&self, rules: &review::Rules) -> Vec<usize> {
        let mut all = self.session.in_step(self.step(), Show::All, rules);
        all.retain(|&index| self.session.state(index, rules).is_some_and(sweeps));
        all
    }

    fn place(&self) -> Place {
        Place {
            screen: self.screen,
            current: self.current_key(),
            group: self.group.clone(),
            queue: self.queue.clone(),
            show: self.show,
            finished: self.finished,
            join: self.join,
        }
    }

    /// Selects a suggestion and the group it belongs to.
    pub(super) fn choose(&mut self, index: usize) {
        self.current = Some(index);
        self.group = Some(self.session.entries[index].group());
        if let Some(paragraph) = self.session.entry_paragraph[index] {
            self.list.scroll_to_reveal_item(paragraph);
        }
    }

    /// Goes on with the next group of the same type, so one filler word follows another. The
    /// full screen stops after each type.
    fn next_group(&mut self, rules: &review::Rules) -> Option<usize> {
        if self.show != Show::Group {
            return None;
        }
        let step = self.step();
        let group = self
            .session
            .groups(rules)
            .into_iter()
            .find(|view| view.group.step() == step && view.open > 0)?;
        let next = self.next(&group.entries, None, Fate::Open, rules);
        self.queue = Some(group.group);
        next
    }

    /// The next suggestion in `queue` with this fate, starting after `index` and going around.
    fn next(
        &self,
        queue: &[usize],
        index: Option<usize>,
        wanted: Fate,
        rules: &review::Rules,
    ) -> Option<usize> {
        let after = index.map_or(0, |index| queue.partition_point(|&other| other <= index));
        queue[after..]
            .iter()
            .chain(&queue[..after])
            .copied()
            .find(|&other| Some(other) != index && self.session.fate(other, rules) == wanted)
    }
}

/// `1`, `Both` or `All 4`, before what happened to them.
fn how_many(count: usize) -> String {
    match count {
        1 => "1".into(),
        2 => "Both".into(),
        count => format!("All {}", review::count(count)),
    }
}

impl ScissorsRoot {
    // ---- Lengths

    /// Where the last clip on V1 ends, in project seconds.
    pub(super) fn cleanup_length(&self) -> f64 {
        main_track(
            &self.project_timeline_clips(),
            self.project.tracks.primary(),
        )
        .last()
        .map_or(0.0, |clip| {
            Duration::from_millis(clip.offset.saturating_add(clip.length)).as_secs_f64()
        })
    }

    /// How long V1 is with everything that is marked gone.
    pub(super) fn cleanup_draft_length(&self) -> f64 {
        let rules = &self.project.cleanup.rules;
        let saved = self
            .review()
            .map_or(0.0, |review| review.session.saved(rules));
        self.cleanup_length() - saved
    }

    fn v1_is_now(&self) -> String {
        format!("V1 is now {}", length(self.cleanup_draft_length()))
    }

    // ---- Moving through the review

    /// The group selected on the screen of groups, or else the first one.
    pub(super) fn selected_group(&self) -> Option<GroupView> {
        let review = self.review()?;
        let mut groups = review.session.groups(&self.project.cleanup.rules);
        let at = groups
            .iter()
            .position(|group| Some(&group.group) == review.group.as_ref())
            .unwrap_or(0);
        (at < groups.len()).then(|| groups.swap_remove(at))
    }

    /// Opens one of the review's screens.
    pub(super) fn cleanup_go(&mut self, screen: Screen, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.project.cleanup.said = None;
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        review.screen = screen;
        review.finished = false;
        review.confirming = false;
        match screen {
            Screen::Draft => {
                let last = review.session.joins(&rules).len().saturating_sub(1);
                let join = review.join.min(last);
                self.select_join(join, cx);
            }
            Screen::Transcript => review.scroll_to_current(),
            _ => {}
        }
    }

    /// Shows the draft from its first join.
    pub(super) fn preview_draft(&mut self, cx: &Context<Self>) {
        if let Some(review) = self.review_mut() {
            review.join = 0;
        }
        self.cleanup_go(Screen::Draft, cx);
    }

    /// Selects a group on the screen of groups.
    pub(super) fn select_group(&mut self, group: Group, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        if let Some(review) = self.review_mut() {
            review.screen = Screen::Groups;
            review.group = Some(group);
        }
        let first = self
            .selected_group()
            .and_then(|group| group.entries.first().copied());
        if let Some(index) = first
            && let Some(review) = self.review_mut()
        {
            review.choose(index);
            let start = review.session.entries[index].range.0;
            self.seek_cleanup(start, cx);
        }
    }

    /// Goes to one type of suggestion, at the first that needs a decision.
    pub(super) fn go_to_step(&mut self, step: Step, cx: &Context<Self>) {
        self.project.cleanup.said = None;
        let rules = &self.project.cleanup.rules;
        let index = self.review().and_then(|review| {
            let first = |show| review.session.in_step(step, show, rules).first().copied();
            first(Show::Open).or_else(|| first(Show::All))
        });
        if let Some(index) = index {
            self.select_entry(index, cx);
        }
    }

    /// Goes through one group's suggestions, from the first that needs a decision.
    pub(super) fn review_group(&mut self, group: Group, cx: &Context<Self>) {
        let rules = self.project.cleanup.rules.clone();
        self.project.cleanup.said = None;
        let Some(review) = self.review_mut() else {
            return;
        };
        let queue = review.session.shown(Show::Group, Some(&group), &rules);
        let with = |fate| {
            queue
                .iter()
                .copied()
                .find(|&index| review.session.fate(index, &rules) == fate)
        };
        let Some(index) = with(Fate::Open)
            .or_else(|| with(Fate::Later))
            .or_else(|| queue.first().copied())
        else {
            return;
        };
        review.queue = Some(group);
        self.open_entry(index, Some(Show::Group), cx);
    }

    /// Opens a suggestion in the one by one review.
    pub(super) fn open_entry(&mut self, index: usize, show: Option<Show>, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        if let Some(review) = self.review_mut() {
            review.screen = Screen::Review;
            review.finished = false;
            if let Some(show) = show {
                review.show = show;
            }
            review.choose(index);
        }
        self.show_entry(cx);
    }

    /// Selects a suggestion where it is shown, without opening another screen.
    pub(super) fn select_entry(&mut self, index: usize, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        if let Some(review) = self.review_mut() {
            review.choose(index);
        }
        self.show_entry(cx);
    }

    /// Picks which suggestions the one by one review goes through.
    pub(super) fn set_cleanup_show(&mut self, show: Show, cx: &Context<Self>) {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        review.show = show;
        review.finished = false;
        let shown = review.queued(&rules);
        if review.current.is_none_or(|index| !shown.contains(&index))
            && let Some(next) = review.session.step(&shown, review.current, true)
        {
            self.select_entry(next, cx);
        }
    }

    /// The suggestions the arrow keys and buttons step through. On the editor's timeline that
    /// is all of the current type.
    fn stepped(&self) -> Vec<usize> {
        let rules = &self.project.cleanup.rules;
        self.review().map_or_else(Vec::new, |review| {
            if self.project.cleanup.open {
                review.queued(rules)
            } else {
                review.session.in_step(review.step(), Show::All, rules)
            }
        })
    }

    pub(super) fn step_entry(&mut self, forward: bool, cx: &Context<Self>) {
        let shown = self.stepped();
        let next = self
            .review()
            .and_then(|review| review.session.step(&shown, review.current, forward));
        if let Some(next) = next {
            self.select_entry(next, cx);
        }
    }

    // ---- Deciding

    /// Decides about the current suggestion, or opens it again if it already has that decision.
    /// The one by one review then goes on to the next.
    pub(super) fn decide_entry(&mut self, fate: Fate, cx: &Context<Self>) {
        let Some(review) = self.review() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        if fate == Fate::Remove && review.session.held(index) {
            return;
        }
        let key = review.session.entries[index].key;
        let same = review.session.decision(key) == Some(fate);
        let title = review.session.entries[index].title();
        self.decide(&[index], (!same).then_some(fate), cx);
        let text = match fate {
            _ if same => format!("{title} is open again"),
            Fate::Remove => format!("Marked for removal. {}", self.v1_is_now()),
            Fate::Keep => "Kept, also if you scan again".into(),
            _ => "Saved for later. It stays in for now".into(),
        };
        self.report_decision(text);
    }

    /// Decides about a whole group, or opens it again if all of it already has that decision.
    pub(super) fn decide_group(&mut self, group: &GroupView, fate: Fate, cx: &Context<Self>) {
        if fate == Fate::Remove && group.held {
            return;
        }
        let same = group.all(fate);
        self.decide(&group.entries, (!same).then_some(fate), cx);
        let all = how_many(group.entries.len());
        let text = match fate {
            _ if same => format!("{} open again", group.name),
            Fate::Remove => format!("{all} marked. {}", self.v1_is_now()),
            Fate::Keep => format!("{all} kept, also if you scan again"),
            _ => format!("{all} saved for later"),
        };
        self.report_decision(text);
    }

    /// Marks everything the scan is certain about, then shows the draft.
    pub(super) fn mark_clear(&mut self, cx: &Context<Self>) {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return;
        };
        let clear = review.session.clear(&rules);
        if clear.is_empty() {
            return;
        }
        self.decide(&clear, Some(Fate::Remove), cx);
        let cuts = self
            .review()
            .map_or(0, |review| review.session.joins(&rules).len());
        self.preview_draft(cx);
        let text = format!("{} marked. {}", many(cuts, "cut", "cuts"), self.v1_is_now());
        self.report_decision(text);
    }

    /// Puts the footage of a join back, by keeping its suggestions.
    pub(super) fn put_back(&mut self, entries: &[usize], cx: &Context<Self>) {
        self.decide(entries, Some(Fate::Keep), cx);
        let rules = self.project.cleanup.rules.clone();
        if let Some(review) = self.review_mut() {
            let last = review.session.joins(&rules).len().saturating_sub(1);
            review.join = review.join.min(last);
        }
        let text = format!("Back in. {}", self.v1_is_now());
        self.report_decision(text);
    }

    fn decide(&mut self, entries: &[usize], fate: Option<Fate>, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        let rules = self.project.cleanup.rules.clone();
        let open = self.project.cleanup.open;
        let queue = self.stepped();
        let Some(review) = self.review_mut() else {
            return;
        };
        let place = review.place();
        let before = entries
            .iter()
            .map(|&index| {
                let key = review.session.entries[index].key;
                (key, review.session.decide(key, fate))
            })
            .collect();
        review.welcome = false;
        let advances = fate.is_some() && (!open || review.screen == Screen::Review);
        let next = advances.then(|| {
            let wanted = if open && review.show == Show::Later {
                Fate::Later
            } else {
                Fate::Open
            };
            let next = review.next(&queue, review.current, wanted, &rules);
            if next.is_some() {
                next
            } else if open {
                review.next_group(&rules)
            } else {
                review.first_open(review.step(), &rules)
            }
        });
        if next == Some(None) && open {
            review.finished = true;
        }
        self.project
            .cleanup
            .undo
            .push(Undo::Decisions { before, place });
        if let Some(Some(next)) = next {
            self.select_entry(next, cx);
        }
    }

    /// Says what was decided. Its Undo is already on the list.
    fn report_decision(&mut self, text: String) {
        self.project.cleanup.say(text, None);
        if let Some(said) = &mut self.project.cleanup.said {
            said.undo = true;
        }
    }

    /// Takes back the last change. Returns whether there was one.
    pub(super) fn undo_cleanup(&mut self, cx: &Context<Self>) -> bool {
        let Some(undo) = self.project.cleanup.undo.pop() else {
            return false;
        };
        self.stop_cleanup_preview(cx);
        self.project.cleanup.said = None;
        match undo {
            Undo::Decisions { before, place } => {
                let Some(review) = self.review_mut() else {
                    return true;
                };
                for (key, fate) in before {
                    review.session.decide(key, fate);
                }
                review.screen = place.screen;
                review.group = place.group;
                review.queue = place.queue;
                review.show = place.show;
                review.finished = place.finished;
                review.join = place.join;
                review.refresh(place.current);
                if place.screen == Screen::Draft {
                    self.select_join(place.join, cx);
                } else {
                    self.show_entry(cx);
                }
            }
            Undo::Words { list, group } => {
                self.persian_fillers = list;
                self.save_fillers();
                self.sync_cleanup_vocabulary();
                if let Some(review) = self.review_mut() {
                    review.group = group;
                }
            }
            Undo::Lock => {
                let primary = self.project.tracks.primary();
                if !self.project.tracks[primary].locked {
                    self.toggle_project_track(primary, TrackToggle::Locked);
                }
            }
        }
        true
    }

    // ---- Words

    /// Adds the typed word to the list and says how often it was found.
    pub(in crate::app) fn add_filler_word(&mut self, cx: &Context<Self>) -> bool {
        let draft = self.project.cleanup.word_draft.trim().to_owned();
        let changed = self.commit_filler_draft();
        if self.review().is_none() || !model::is_phrase(&draft) {
            return changed;
        }
        let rules = &self.project.cleanup.rules;
        let found = self.review().and_then(|review| {
            review.session.groups(rules).into_iter().find(|view| {
                matches!(&view.group, Group::Word(word)
                    if model::normalize(word) == model::normalize(&draft))
            })
        });
        let text = match found {
            Some(view) => {
                let count = view.entries.len();
                self.select_group(view.group, cx);
                format!("Found {}", many(count, "time", "times"))
            }
            None => format!("{} is not in these clips", review::quoted(&draft)),
        };
        self.project.cleanup.say(text, None);
        true
    }

    /// Takes a word off the list, with a way back.
    pub(super) fn stop_looking(&mut self, word: &str, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        let list = self.persian_fillers.clone();
        let group = self.review().and_then(|review| review.group.clone());
        self.remove_filler_word(word);
        self.project.cleanup.say(
            format!("Scissors no longer looks for {}", review::quoted(word)),
            Some(Undo::Words { list, group }),
        );
    }

    // ---- Edges

    /// Moves an edge of the current suggestion's cut and shows the frame at it.
    pub(super) fn move_cleanup_edge(&mut self, start: bool, time: f64, cx: &Context<Self>) {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        if review.session.move_edge(index, start, time, &rules) {
            let (from, to) = review.session.cut_range(index, &rules);
            self.stop_cleanup_preview(cx);
            self.seek_cleanup(if start { from } else { to }, cx);
        }
    }

    pub(super) fn reset_cleanup_edges(&mut self, cx: &Context<Self>) {
        let Some(review) = self.review_mut() else {
            return;
        };
        if let Some(index) = review.current
            && review.session.reset_edges(index)
        {
            self.show_entry(cx);
        }
    }

    // ---- Draft

    /// Selects a join of the draft and moves the playhead right before it.
    pub(super) fn select_join(&mut self, index: usize, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        review.join = index;
        if let Some(join) = review.session.joins(&rules).get(index) {
            self.seek_cleanup((join.start - 1.0).max(0.0), cx);
        }
    }

    pub(super) fn cleanup_locked(&self) -> bool {
        self.project.tracks[self.project.tracks.primary()].locked
    }

    pub(super) fn unlock_main_track(&mut self) {
        let primary = self.project.tracks.primary();
        if self.project.tracks[primary].locked
            && self.toggle_project_track(primary, TrackToggle::Locked)
        {
            self.project.cleanup.say("V1 is unlocked", Some(Undo::Lock));
        }
    }
}

/// Whether Remove all on the editor's timeline cuts a suggestion in this state.
pub(super) const fn sweeps(state: State) -> bool {
    matches!(state, State::Open | State::Remove)
}

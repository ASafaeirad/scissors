//! Playing suggestions, groups and the draft. Everything here is in project seconds.
use super::*;
use crate::app::livestream::model::{covered, kept, union};
use std::collections::VecDeque;

/// How much plays before and after a cut.
const CONTEXT: f64 = 1.2;
/// How far before a cut the playhead waits, and how much plays around each cut of a group.
const LEAD: f64 = 1.0;

/// What is playing, so its button can offer to stop it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Play {
    /// The current suggestion as if it were cut.
    Cut,
    Original,
    /// Every suggestion of a group, one after another.
    Group,
    Here,
    Draft,
    Joins,
}

/// Playback that jumps over cuts and ends by itself.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Playing {
    pub play: Play,
    stop: f64,
    remaining: VecDeque<(f64, f64)>,
}

impl Review {
    pub(super) fn is_playing(&self, play: Play) -> bool {
        self.playing.as_ref().is_some_and(|it| it.play == play)
    }
}

/// Where a project time falls once `removed` is gone.
pub(super) fn drafted(removed: &[(f64, f64)], time: f64) -> f64 {
    time - covered(removed, 0.0, time)
}

/// The project time at a place in the draft.
pub(super) fn undrafted(removed: &[(f64, f64)], place: f64) -> f64 {
    let mut time = place;
    for &(start, end) in removed {
        if start > time {
            break;
        }
        time += end - start;
    }
    time
}

impl ScissorsRoot {
    fn command_cleanup(&mut self, time: f64, play: bool, cx: &Context<Self>) {
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: time,
            duration: self.project_duration(),
            paused: !play,
        });
        let command = if play {
            PlaybackMediaCommand::seek_and_play(time)
        } else {
            PlaybackMediaCommand::pause_and_seek(time)
        };
        self.apply_preview_media_command(command, true, Some(cx));
        self.reveal_project_playhead();
    }

    /// Stops and moves the playhead.
    pub(super) fn seek_cleanup(&mut self, time: f64, cx: &Context<Self>) {
        self.clear_cleanup_preview();
        self.command_cleanup(time.clamp(0.0, self.project_duration()), false, cx);
    }

    /// Plays stretches of the project one after another. Pressing the same button again stops.
    fn play_cleanup(&mut self, play: Play, spans: Vec<(f64, f64)>, cx: &Context<Self>) {
        let was = self.review().is_some_and(|review| review.is_playing(play));
        self.stop_cleanup_preview(cx);
        if was || self.is_processing || self.export_ui.open || self.cleanup_stale() {
            return;
        }
        self.start_cleanup_playback(play, spans, cx);
    }

    fn start_cleanup_playback(&mut self, play: Play, spans: Vec<(f64, f64)>, cx: &Context<Self>) {
        let mut remaining = VecDeque::from(spans);
        let Some((from, stop)) = remaining.pop_front() else {
            return;
        };
        self.command_cleanup(from, true, cx);
        if let Some(review) = self.review_mut() {
            review.playing = Some(Playing {
                play,
                stop,
                remaining,
            });
        }
    }

    pub(in crate::app) fn clear_cleanup_preview(&mut self) {
        if let Some(review) = self.review_mut() {
            review.playing = None;
        }
    }

    /// Moves on at the end of a stretch. Runs with every frame of the preview.
    pub(in crate::app) fn check_cleanup_preview(&mut self, cx: &Context<Self>) {
        let Some(playing) = self.review().and_then(|review| review.playing.as_ref()) else {
            return;
        };
        let time = self.preview_ui.playback.current_time();
        if time >= playing.stop - 0.01 {
            let mut playing = playing.clone();
            if let Some((from, to)) = playing.remaining.pop_front() {
                playing.stop = to;
                self.command_cleanup(from, true, cx);
                if let Some(review) = self.review_mut() {
                    review.playing = Some(playing);
                }
            } else {
                self.stop_cleanup_preview(cx);
                if playing.play == Play::Joins {
                    let next = self.review().map_or(0, |review| review.join + 1);
                    self.play_join(next, cx);
                }
            }
        } else if !self.preview_ui.playback.is_playing() {
            self.clear_cleanup_preview();
        }
    }

    pub(super) fn stop_cleanup_preview(&mut self, cx: &Context<Self>) {
        if self.review().is_some_and(|review| review.playing.is_some()) {
            self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
        }
        self.clear_cleanup_preview();
    }

    /// Selects the current suggestion's clip and moves the playhead to it: right before it in
    /// the full screen, at its start on the editor's timeline.
    pub(super) fn show_entry(&mut self, cx: &Context<Self>) {
        self.sync_cleanup_layout();
        if self.is_processing || self.export_ui.open || self.cleanup_stale() {
            return;
        }
        let cleanup = &self.project.cleanup;
        let Some(review) = self.review() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        let start = review.session.cut_range(index, &cleanup.rules).0;
        let time = match review.screen {
            _ if !cleanup.open => start,
            Screen::Review => (start - LEAD).max(0.0),
            _ => start,
        };
        let id = review.session.entries[index].item.clip.clone();
        self.select_project_clip(&id);
        self.seek_cleanup(time, cx);
    }

    /// Plays the current suggestion with a moment around it, as if it were cut or as it is.
    pub(super) fn play_entry(&mut self, cut: bool, cx: &Context<Self>) {
        self.sync_cleanup_layout();
        let end = self.project_duration();
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        let entry = &review.session.entries[index];
        let (key, id, range) = (entry.key, entry.item.clip.clone(), entry.range);
        let going = review.session.cut_range(index, &rules);
        review.session.hear(key);
        let (play, spans) = if cut {
            let around = ((going.0 - CONTEXT).max(0.0), (going.1 + CONTEXT).min(end));
            (Play::Cut, kept(&[going], around.0, around.1))
        } else {
            // Dragged edges can reach past the suggestion. This covers both.
            let from = range.0.min(going.0) - CONTEXT;
            let to = range.1.max(going.1) + CONTEXT;
            (Play::Original, vec![(from.max(0.0), to.min(end))])
        };
        self.select_project_clip(&id);
        self.play_cleanup(play, spans, cx);
    }

    /// Plays every suggestion of the selected group, each with a moment around it.
    pub(super) fn play_group(&mut self, cx: &Context<Self>) {
        let end = self.project_duration();
        let rules = self.project.cleanup.rules.clone();
        let Some(entries) = self.selected_group().map(|group| group.entries) else {
            return;
        };
        let Some(review) = self.review_mut() else {
            return;
        };
        let mut spans = Vec::new();
        for index in entries {
            let (start, stop) = review.session.cut_range(index, &rules);
            spans.push(((start - LEAD).max(0.0), (stop + LEAD).min(end)));
            let key = review.session.entries[index].key;
            review.session.hear(key);
        }
        self.play_cleanup(Play::Group, union(spans), cx);
    }

    /// Plays from the playhead, or pauses whatever plays. The draft plays without its cuts.
    pub(super) fn play_cleanup_here(&mut self, cx: &Context<Self>) {
        if self.preview_ui.playback.is_playing() {
            self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
            self.clear_cleanup_preview();
            return;
        }
        if self
            .review()
            .is_some_and(|review| review.screen == Screen::Draft)
        {
            self.play_draft(cx);
            return;
        }
        let end = self.project_duration();
        let from = self.playhead_or_start();
        self.play_cleanup(Play::Here, vec![(from, end)], cx);
    }

    /// The playhead, or the start once it reached the end.
    fn playhead_or_start(&self) -> f64 {
        let time = self.preview_ui.playback.current_time();
        if time >= self.project_duration() - 0.1 {
            0.0
        } else {
            time
        }
    }

    pub(super) fn play_draft(&mut self, cx: &Context<Self>) {
        let rules = &self.project.cleanup.rules;
        let Some(removed) = self.review().map(|review| review.session.removed(rules)) else {
            return;
        };
        let end = self.cleanup_length();
        let time = self.preview_ui.playback.current_time();
        let mut spans = kept(&removed, time.min(end), end);
        if spans.iter().map(|(from, to)| to - from).sum::<f64>() < 0.1 {
            spans = kept(&removed, 0.0, end);
        }
        self.play_cleanup(Play::Draft, spans, cx);
    }

    /// Plays the joins one after another from the selected one.
    pub(super) fn play_joins(&mut self, cx: &Context<Self>) {
        let playing = self
            .review()
            .is_some_and(|review| review.is_playing(Play::Joins));
        self.stop_cleanup_preview(cx);
        if !playing && !self.cleanup_stale() {
            let join = self.review().map_or(0, |review| review.join);
            self.play_join(join, cx);
        }
    }

    fn play_join(&mut self, index: usize, cx: &Context<Self>) {
        let end = self.cleanup_length();
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        let joins = review.session.joins(&rules);
        let Some(join) = joins.get(index) else {
            return;
        };
        review.join = index;
        let removed: Vec<_> = joins.iter().map(|join| (join.start, join.end)).collect();
        let from = (join.start - CONTEXT).max(0.0);
        let to = (join.end + CONTEXT).min(end);
        self.start_cleanup_playback(Play::Joins, kept(&removed, from, to), cx);
    }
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

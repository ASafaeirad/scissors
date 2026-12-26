//! One queue for both reviews. Spans are in project seconds. The reviews
//! choose the spans, and decide what follows a completed Join.
use super::{Context, PlaybackMediaCommand, ScissorsRoot, cleanup, livestream};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Play {
    Cleanup(cleanup::Play),
    Livestream(livestream::Play),
}

#[derive(Debug)]
pub(super) struct Playing {
    play: Play,
    pub(super) stop: f64,
    pub(super) remaining: VecDeque<(f64, f64)>,
}

#[derive(Default)]
pub(super) struct Queue(Option<Playing>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Play(f64),
    Finished(Play),
    Pause,
}

impl Queue {
    pub(super) fn cleanup(&self) -> Option<cleanup::Play> {
        match self.0.as_ref()?.play {
            Play::Cleanup(play) => Some(play),
            Play::Livestream(_) => None,
        }
    }

    pub(super) fn livestream(&self) -> Option<livestream::Play> {
        match self.0.as_ref()?.play {
            Play::Livestream(play) => Some(play),
            Play::Cleanup(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) const fn active(&self) -> Option<&Playing> {
        self.0.as_ref()
    }

    pub(super) fn clear(&mut self) {
        self.0 = None;
    }

    fn press(&mut self, play: Play, spans: Vec<(f64, f64)>) -> Action {
        let same = self.0.take().is_some_and(|it| it.play == play);
        let mut remaining = VecDeque::from(spans);
        let Some((from, stop)) = remaining.pop_front().filter(|_| !same) else {
            return Action::Pause;
        };
        self.0 = Some(Playing {
            play,
            stop,
            remaining,
        });
        Action::Play(from)
    }

    fn advance(&mut self, time: f64, playing: bool) -> Option<Action> {
        let active = self.0.as_mut()?;
        if time >= active.stop - 0.01 {
            if let Some((from, stop)) = active.remaining.pop_front() {
                active.stop = stop;
                return Some(Action::Play(from));
            }
            let play = active.play;
            self.clear();
            return Some(Action::Finished(play));
        }
        if !playing {
            self.clear();
        }
        None
    }
}

impl ScissorsRoot {
    pub(super) fn play_review(&mut self, play: Play, spans: Vec<(f64, f64)>, cx: &Context<Self>) {
        let action = self.preview_ui.review.press(play, spans);
        self.run_review_action(action, cx);
    }

    pub(super) fn check_review_preview(&mut self, cx: &Context<Self>) {
        let time = self.displayed_project_time();
        if let Some(action) = self
            .preview_ui
            .review
            .advance(time, self.preview_ui.playback.is_playing())
        {
            self.run_review_action(action, cx);
        }
    }

    fn run_review_action(&mut self, action: Action, cx: &Context<Self>) {
        match action {
            Action::Play(from) => {
                self.command_review(from, true, cx);
            }
            Action::Pause | Action::Finished(_) => {
                self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
                match action {
                    Action::Finished(Play::Cleanup(cleanup::Play::Joins)) => {
                        self.next_cleanup_join(cx);
                    }
                    Action::Finished(Play::Livestream(livestream::Play::Joins)) => {
                        self.next_livestream_join(cx);
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn seek_review(&mut self, time: f64, cx: &Context<Self>) {
        self.preview_ui.review.clear();
        self.command_review(time, false, cx);
    }

    fn command_review(&mut self, time: f64, play: bool, cx: &Context<Self>) {
        let command = self.review_playhead_command(time, play);
        if !self.send_preview_media_command(command, true, Some(cx)) {
            self.preview_ui.review.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const DRAFT: Play = Play::Livestream(livestream::Play::Draft);
    const JOINS: Play = Play::Cleanup(cleanup::Play::Joins);

    #[test]
    fn jumps_at_each_boundary_and_finishes_the_last_stretch_even_if_media_stopped() {
        let mut queue = Queue::default();
        assert_eq!(
            queue.press(DRAFT, vec![(1., 3.), (6., 8.)]),
            Action::Play(1.)
        );
        assert_eq!(queue.advance(2.98, true), None);
        assert_eq!(queue.advance(2.99, true), Some(Action::Play(6.)));
        assert_eq!(queue.advance(8., false), Some(Action::Finished(DRAFT)));
        assert_eq!(queue.advance(8., false), None);
    }

    #[test]
    fn pressing_again_pausing_by_hand_and_an_empty_list_stop_the_queue() {
        let mut queue = Queue::default();
        let spans = || vec![(1., 3.)];
        assert_eq!(queue.press(DRAFT, spans()), Action::Play(1.));
        assert_eq!(queue.press(DRAFT, spans()), Action::Pause);
        assert_eq!(queue.advance(3., true), None);
        queue.press(DRAFT, spans());
        assert_eq!(queue.advance(2., false), None);
        assert_eq!(queue.advance(3., true), None);
        queue.press(DRAFT, spans());
        assert_eq!(queue.press(JOINS, vec![]), Action::Pause);
        assert!(queue.active().is_none());
    }

    #[test]
    fn switching_reviews_replaces_the_queue_and_finishes_one_join() {
        let mut queue = Queue::default();
        queue.press(DRAFT, vec![(1., 3.), (6., 8.)]);
        queue.press(JOINS, vec![(5., 7.)]);
        assert!(queue.livestream().is_none());
        assert_eq!(queue.advance(7., true), Some(Action::Finished(JOINS)));
        assert_eq!(queue.advance(7., true), None);
    }
}

//! Orders app-level transport requests while `PreviewSession` owns seek tickets.

use std::collections::VecDeque;

use crate::{
    preview::PlaybackMediaCommand,
    preview_engine::{PreviewCommand, PreviewEngineError, PreviewSession, QueuedPreviewCommand},
};

const TRIM_PREVIEW_SEEK_EPSILON_SECONDS: f64 = 1.0 / 240.0;

#[derive(Default)]
pub(super) struct PreviewTransport {
    pub(super) scrub: TrimPreviewSeekState,
    discrete: VecDeque<TransportRequest>,
    epoch: u64,
    latest: u64,
    pending_discrete: Option<u64>,
    worker_active: bool,
}

#[derive(Clone, Copy)]
pub(super) struct TransportStamp {
    epoch: u64,
    sequence: u64,
    scrub: Option<(u64, f64)>,
}

pub(super) struct TransportRequest {
    pub(super) stamp: TransportStamp,
    commands: Vec<QueuedPreviewCommand>,
}

#[derive(Default)]
pub(super) struct TransportCompletion {
    pub(super) publish: bool,
    pub(super) scrub_cooldown: Option<u64>,
}

impl PreviewTransport {
    /// Keep optimistic play/pause state until the decoder has applied the
    /// latest explicit command. Its nonblocking snapshot may still be cached.
    pub(super) const fn discrete_pending(&self) -> bool {
        self.pending_discrete.is_some()
    }

    pub(super) fn invalidate_session(&mut self) {
        *self = Self {
            epoch: self.epoch + 1,
            ..Self::default()
        };
    }

    pub(super) fn issue_discrete(
        &mut self,
        session: &PreviewSession,
        command: PlaybackMediaCommand,
        precise_seek: bool,
    ) -> Option<TransportRequest> {
        let commands = preview_commands_from_playback(command, precise_seek);
        if commands.is_empty() {
            return None;
        }
        if command.seek_to.is_some() || command.play {
            self.scrub.reset();
        }
        let request = self.issue(session, commands, None);
        self.pending_discrete = Some(request.stamp.sequence);
        Some(request)
    }

    /// Orders a preview speed change after any play, pause, or seek issued before it.
    pub(super) fn issue_playback_rate(
        &mut self,
        session: &PreviewSession,
        rate: f64,
    ) -> TransportRequest {
        let request = self.issue(session, vec![PreviewCommand::SetPlaybackRate(rate)], None);
        self.pending_discrete = Some(request.stamp.sequence);
        request
    }

    /// Context-free callers can run inline only while no worker owns the session.
    pub(super) fn dispatch_discrete(
        &mut self,
        request: TransportRequest,
        background: bool,
    ) -> Option<TransportRequest> {
        if background || self.worker_active {
            self.discrete.push_back(request);
            None
        } else {
            Some(request)
        }
    }

    pub(super) fn start_worker(&mut self) -> Option<u64> {
        if self.worker_active
            || (self.discrete.is_empty()
                && (self.scrub.cooling_down || self.scrub.pending_seconds.is_none()))
        {
            return None;
        }
        self.worker_active = true;
        Some(self.epoch)
    }

    pub(super) fn take_next(
        &mut self,
        epoch: u64,
        session: &PreviewSession,
    ) -> Option<TransportRequest> {
        if epoch != self.epoch {
            return None;
        }
        if let Some(request) = self.discrete.pop_front() {
            return Some(request);
        }
        if !self.scrub.cooling_down
            && let Some(request) = self.scrub.take_next()
        {
            self.scrub.cooling_down = true;
            return Some(self.issue(
                session,
                preview_commands_from_playback(
                    PlaybackMediaCommand {
                        pause: request.pause_first,
                        play: false,
                        seek_to: Some(request.seconds),
                    },
                    request.precise,
                ),
                Some((self.scrub.generation, request.seconds)),
            ));
        }
        self.worker_active = false;
        None
    }

    fn issue(
        &mut self,
        session: &PreviewSession,
        commands: Vec<PreviewCommand>,
        scrub: Option<(u64, f64)>,
    ) -> TransportRequest {
        self.latest += 1;
        TransportRequest {
            stamp: TransportStamp {
                epoch: self.epoch,
                sequence: self.latest,
                scrub,
            },
            // Queue at issue time so a precise release supersedes an in-flight fast seek.
            commands: commands
                .into_iter()
                .map(|command| session.queue(command))
                .collect(),
        }
    }

    pub(super) fn complete(&mut self, stamp: TransportStamp) -> TransportCompletion {
        if stamp.epoch != self.epoch {
            return TransportCompletion::default();
        }
        if self.pending_discrete == Some(stamp.sequence) {
            self.pending_discrete = None;
        }
        let mut completion = TransportCompletion {
            publish: stamp.sequence == self.latest,
            ..TransportCompletion::default()
        };
        if let Some((generation, seconds)) = stamp.scrub {
            if generation != self.scrub.generation {
                completion.publish = false;
            } else if !self.scrub.complete_restore(seconds) {
                completion.scrub_cooldown = Some(generation);
            }
        }
        completion
    }

    pub(super) const fn end_scrub_cooldown(&mut self, epoch: u64, generation: u64) -> bool {
        if epoch != self.epoch || generation != self.scrub.generation {
            return false;
        }
        self.scrub.cooling_down = false;
        true
    }
}

impl TransportRequest {
    pub(super) fn run(self, session: &PreviewSession) -> Result<(), PreviewEngineError> {
        for command in self.commands {
            session.run(command)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum SeekMode {
    #[default]
    Trim,
    Hover,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct TrimPreviewSeekState {
    restore_seconds: Option<f64>,
    mode: SeekMode,
    pending_seconds: Option<f64>,
    last_sent_seconds: Option<f64>,
    cooling_down: bool,
    pause_before_next_seek: bool,
    finish_after_restore: bool,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TrimPreviewSeekRequest {
    seconds: f64,
    precise: bool,
    pause_first: bool,
}

impl TrimPreviewSeekState {
    #[cfg(test)]
    pub(super) const fn pending_seconds(&self) -> Option<f64> {
        self.pending_seconds
    }

    #[cfg(test)]
    pub(super) const fn restore_seconds(&self) -> Option<f64> {
        self.restore_seconds
    }

    #[cfg(test)]
    pub(super) const fn paused_before_next_seek(&self) -> bool {
        self.pause_before_next_seek
    }

    #[cfg(test)]
    pub(super) const fn finishing(&self) -> bool {
        self.finish_after_restore
    }

    pub(super) const fn is_active(&self) -> bool {
        self.restore_seconds.is_some()
            || self.pending_seconds.is_some()
            || self.cooling_down
            || self.finish_after_restore
    }

    pub(super) fn reset(&mut self) {
        let next_generation = self.generation.saturating_add(1);
        *self = Self {
            generation: next_generation,
            ..Self::default()
        };
    }

    pub(super) fn begin_drag(&mut self, restore_seconds: f64) {
        self.mode = SeekMode::Trim;
        if self.finish_after_restore {
            self.reset();
        }
        self.restore_seconds.get_or_insert(restore_seconds);
        self.finish_after_restore = false;
    }

    pub(super) fn begin_hover(&mut self, restore_seconds: f64) {
        self.begin_drag(restore_seconds);
        self.mode = SeekMode::Hover;
    }

    pub(super) const fn pause_before_next_seek(&mut self) {
        self.pause_before_next_seek = true;
    }

    pub(super) const fn queue(&mut self, seconds: f64) {
        self.pending_seconds = Some(seconds);
    }

    fn take_next(&mut self) -> Option<TrimPreviewSeekRequest> {
        loop {
            let seconds = self.pending_seconds.take()?;
            let is_restore = self.finish_after_restore
                && self
                    .restore_seconds
                    .is_some_and(|restore| Self::seconds_match(restore, seconds));
            if !is_restore
                && self
                    .last_sent_seconds
                    .is_some_and(|last| Self::seconds_match(last, seconds))
            {
                continue;
            }

            self.last_sent_seconds = Some(seconds);
            let request = TrimPreviewSeekRequest {
                seconds,
                precise: is_restore
                    || (self.restore_seconds.is_some() && self.mode == SeekMode::Trim),
                pause_first: self.pause_before_next_seek,
            };
            self.pause_before_next_seek = false;
            return Some(request);
        }
    }

    pub(super) fn finish(&mut self) -> bool {
        let Some(restore_seconds) = self.restore_seconds else {
            self.reset();
            return false;
        };
        self.pending_seconds = Some(restore_seconds);
        self.finish_after_restore = true;
        true
    }

    fn complete_restore(&mut self, seconds: f64) -> bool {
        if self.finish_after_restore
            && self
                .restore_seconds
                .is_some_and(|restore| Self::seconds_match(restore, seconds))
        {
            self.reset();
            return true;
        }
        false
    }

    fn seconds_match(first: f64, second: f64) -> bool {
        (first - second).abs() < TRIM_PREVIEW_SEEK_EPSILON_SECONDS
    }
}

fn preview_commands_from_playback(
    command: PlaybackMediaCommand,
    precise_seek: bool,
) -> Vec<PreviewCommand> {
    let mut commands = Vec::with_capacity(3);
    if command.pause {
        commands.push(PreviewCommand::Pause);
    }
    if let Some(seconds) = command.seek_to {
        commands.push(if precise_seek {
            PreviewCommand::SeekPrecise(seconds)
        } else {
            PreviewCommand::SeekFast(seconds)
        });
    }
    if command.play {
        commands.push(PreviewCommand::Play);
    }
    commands
}

#[cfg(test)]
mod tests {
    #![expect(clippy::float_cmp, reason = "The tests use exact timeline positions.")]

    use super::*;

    #[test]
    fn trim_after_hover_uses_precise_seeks() {
        let mut state = TrimPreviewSeekState::default();
        state.begin_hover(3.0);
        state.begin_drag(3.0);
        state.queue(6.0);
        assert!(state.take_next().unwrap().precise);
    }

    #[test]
    fn hover_coalesces_fast_seeks_and_restores_precisely() {
        let mut state = TrimPreviewSeekState::default();
        state.begin_hover(3.0);
        state.queue(10.0);
        state.queue(20.0);
        let request = state.take_next().unwrap();
        assert_eq!(request.seconds, 20.0);
        assert!(!request.precise);
        assert!(state.finish());
        let restore = state.take_next().unwrap();
        assert_eq!(restore.seconds, 3.0);
        assert!(restore.precise);
        assert!(state.complete_restore(3.0));
        assert!(!state.is_active());
    }

    #[test]
    fn trim_preview_seek_state_overwrites_pending_without_starting_worker() {
        let mut state = TrimPreviewSeekState::default();

        state.queue(10.0);
        state.queue(20.0);

        assert_eq!(state.pending_seconds, Some(20.0));
        assert!(!state.cooling_down);
    }

    #[test]
    fn trim_preview_seek_state_skips_duplicate_pending_within_epsilon() {
        let mut state = TrimPreviewSeekState {
            last_sent_seconds: Some(10.0),
            ..Default::default()
        };
        state.queue(10.0 + (TRIM_PREVIEW_SEEK_EPSILON_SECONDS / 2.0));

        assert_eq!(state.take_next(), None);
        assert_eq!(state.pending_seconds, None);
    }

    #[test]
    fn trim_preview_seek_state_finishes_with_restore_and_clears_after_completion() {
        let mut state = TrimPreviewSeekState::default();
        state.begin_drag(30.0);
        state.queue(60.0);

        assert!(state.finish());
        assert_eq!(
            state.take_next(),
            Some(TrimPreviewSeekRequest {
                seconds: 30.0,
                precise: true,
                pause_first: false,
            })
        );
        assert!(state.complete_restore(30.0));

        assert_eq!(
            state,
            TrimPreviewSeekState {
                generation: 1,
                ..Default::default()
            }
        );
    }

    #[test]
    fn trim_preview_seek_state_marks_only_next_request_for_pause() {
        let mut state = TrimPreviewSeekState::default();
        state.pause_before_next_seek();
        state.queue(10.0);

        assert_eq!(
            state.take_next(),
            Some(TrimPreviewSeekRequest {
                seconds: 10.0,
                precise: false,
                pause_first: true,
            })
        );

        state.queue(20.0);
        assert_eq!(
            state.take_next(),
            Some(TrimPreviewSeekRequest {
                seconds: 20.0,
                precise: false,
                pause_first: false,
            })
        );
    }

    #[test]
    fn trim_preview_seek_state_keeps_trim_previews_precise() {
        let mut state = TrimPreviewSeekState::default();
        state.begin_drag(30.0);
        state.queue(60.0);

        let request = state.take_next().expect("trim preview");
        assert!(request.precise);
        assert_eq!(request.seconds, 60.0);
    }
}

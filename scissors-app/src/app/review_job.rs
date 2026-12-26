//! Background scans, rechecks and model downloads. The review owns the only
//! long-lived strong reference to progress. Replacing it cancels the worker.
//! Check the actual slot too: a worker can briefly hold progress while publishing.
use super::{Context, ScissorsRoot};
use futures_util::future::{Either, select};
use gpui::AppContext;
use std::sync::{Arc, Weak};
use std::time::Duration;

struct Job<P>(Weak<P>);

impl<P> Job<P> {
    /// Both timer and worker messages go through this gate. Only a live tick
    /// schedules another repaint. A result always ends the loop.
    fn deliver<R>(
        &self,
        current: Option<&Weak<P>>,
        result: Option<R>,
        update: impl FnOnce(Option<R>),
    ) -> bool {
        if !current.is_some_and(|p| self.0.ptr_eq(p)) {
            return false;
        }
        let repeat = result.is_none();
        update(result);
        repeat
    }
}

pub(super) fn start<P: Send + Sync + 'static, R: Send + Unpin + 'static>(
    cx: &Context<ScissorsRoot>,
    progress: &Arc<P>,
    current: fn(&ScissorsRoot) -> Option<&Arc<P>>,
    work: impl FnOnce(Weak<P>) -> R + Send + 'static,
    tick: fn(&mut ScissorsRoot),
    finish: impl FnOnce(&mut ScissorsRoot, R, &Context<ScissorsRoot>) + 'static,
) {
    let job = Job(Arc::downgrade(progress));
    cx.spawn(async move |this, cx| {
        let worker = job.0.clone();
        let mut task = cx.background_spawn(async move { work(worker) });
        let mut finish = Some(finish);
        loop {
            let timer = cx.background_executor().timer(Duration::from_millis(500));
            let result = match select(&mut task, timer).await {
                Either::Left((result, _)) => Some(result),
                Either::Right(_) => None,
            };
            let again = this.update(cx, |root, cx| {
                let slot = current(root).map(Arc::downgrade);
                job.deliver(slot.as_ref(), result, |message| {
                    if let Some(value) = message {
                        finish.take().unwrap()(root, value, cx);
                    } else {
                        tick(root);
                    }
                    cx.notify();
                })
            });
            if !matches!(again, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_current_tick_repaints_and_repeats() {
        let token = Arc::new(());
        let job = Job(Arc::downgrade(&token));
        let current = Arc::downgrade(&token);
        let mut updates = Vec::new();
        assert!(job.deliver(Some(&current), None, |value| updates.push(value)));
        assert!(!job.deliver(Some(&current), Some(42), |value| updates.push(value)));
        assert_eq!(updates, [None, Some(42)]);
    }

    #[test]
    fn cancellation_and_replacement_discard_late_ticks_and_results() {
        // Even a worker still holding a strong reference cannot revive its job.
        let token = Arc::new(());
        let job = Job(Arc::downgrade(&token));
        let replacement = Arc::new(());
        for slot in [None, Some(Arc::downgrade(&replacement))] {
            for result in [None, Some(42)] {
                assert!(!job.deliver(slot.as_ref(), result, |_| panic!("late update")));
            }
        }
    }
}

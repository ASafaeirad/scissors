//! Going on with a scan or review from the AI Assistant menu.
use super::*;
use livestream::{Choice, Saved, progress_percent};

impl ScissorsRoot {
    /// The unfinished scan or review, for the menu's card.
    pub(in crate::app) fn saved_cleanup(&self) -> Option<Saved> {
        let cleanup = &self.project.cleanup;
        let (heading, title, text, actions, time);
        match &cleanup.stage {
            Stage::Setup => return None,
            Stage::Scanning(progress) => {
                heading = "Clean up speech";
                title = format!(
                    "Scanning, {}%",
                    progress_percent(progress.lock().unwrap().overall())
                );
                text = "You can keep editing. Finished parts are saved.".to_owned();
                actions = vec![(Choice::CleanupScan, "Show scan")];
                time = 0.0;
            }
            _ if self.cleanup_loading() || self.cleanup_stale() => return None,
            Stage::Paused(scan) => {
                heading = "Clean up speech";
                title = format!("Scan paused at {}%", progress_percent(scan.overall()));
                text = "Finished parts are saved. It picks up where it stopped.".to_owned();
                actions = vec![
                    (Choice::Cleanup, "Resume scan"),
                    (Choice::CleanupScan, "Show scan"),
                ];
                time = 0.0;
            }
            Stage::Reviewing(review) => {
                let session = &review.session;
                let rules = &cleanup.rules;
                let all = session.shown(Show::All, None, rules);
                let open = session.count(rules, Fate::Open);
                let later = session.count(rules, Fate::Later);
                let untouched = open == all.len();
                let step = review.step();
                let same = session.in_step(step, Show::All, rules);
                let at = review
                    .current
                    .and_then(|index| same.iter().position(|&it| it == index));
                time = at.map_or(0.0, |at| session.cut_range(same[at], rules).0);
                if untouched {
                    heading = "Scan finished";
                    title = many(all.len(), "suggestion", "suggestions");
                    text = format!(
                        "Could save {}. Nothing has been cut yet.",
                        length(session.could_save(rules))
                    );
                    actions = vec![
                        (Choice::CleanupGroups, "Choose what to cut"),
                        (Choice::CleanupTranscript, "Transcript"),
                    ];
                } else {
                    heading = "Resume review";
                    title = "Clean up speech".to_owned();
                    let mut parts = Vec::new();
                    if let Some(at) = at {
                        parts.push(format!(
                            "{} {} of {}",
                            step.one(),
                            review::count(at + 1),
                            review::count(same.len())
                        ));
                    }
                    parts.push(if open > 0 {
                        format!("{} to decide", review::count(open))
                    } else {
                        "all decided".to_owned()
                    });
                    if later > 0 {
                        parts.push(format!("{} for later", review::count(later)));
                    }
                    text = parts.join(", ");
                    actions = vec![
                        (Choice::Cleanup, "Continue review"),
                        (Choice::CleanupGroups, "All cuts"),
                    ];
                }
            }
        }
        Some(Saved {
            heading,
            title,
            text,
            picture: self.cleanup_picture(time),
            actions,
        })
    }

    /// The file and the second in it that play on V1 at a project time.
    fn cleanup_picture(&self, time: f64) -> Option<(String, f64)> {
        let primary = self.project.tracks.primary();
        let track = main_track(&self.project_timeline_clips(), primary);
        let layout = livestream::layout::Layout::placed(track);
        let (index, source) = layout.source(time)?;
        Some((layout.clips[index].path.clone(), source))
    }

    /// Goes on exactly where the user stopped: with the scan, the next suggestion or the draft.
    pub(in crate::app) fn resume_cleanup(&mut self, cx: &Context<Self>) {
        self.open_cleanup(cx);
        if matches!(self.project.cleanup.stage, Stage::Paused(_)) {
            self.resume_cleanup_scan(cx);
            return;
        }
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return;
        };
        let session = &review.session;
        let all = session.shown(Show::All, None, &rules);
        let open = |index: &usize| session.fate(*index, &rules) == Fate::Open;
        if all.iter().all(open) {
            return;
        }
        let next = review
            .current
            .filter(open)
            .or_else(|| review.first_open(review.step(), &rules));
        match next {
            Some(index) => {
                self.open_entry(index, Some(Show::All), cx);
                if let Some(review) = self.review_mut() {
                    review.welcome = true;
                }
            }
            None => self.cleanup_go(Screen::Draft, cx),
        }
    }

    pub(in crate::app) fn open_cleanup_groups(&mut self, cx: &Context<Self>) {
        self.open_cleanup(cx);
        self.cleanup_go(Screen::Groups, cx);
    }

    pub(in crate::app) fn open_cleanup_transcript(&mut self, cx: &Context<Self>) {
        self.open_cleanup(cx);
        self.cleanup_go(Screen::Transcript, cx);
    }
}

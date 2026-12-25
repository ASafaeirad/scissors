//! Running a scan, checking edited clips again and getting the speech model a scan needs.
use super::*;
use crate::app::livestream::machine::{self, Download};

/// Whether the speech model is on this computer.
#[derive(Default)]
pub(super) enum Models {
    #[default]
    Unknown,
    /// Looking for it, with what the last look found.
    Checking(Option<bool>),
    Known(bool),
    Downloading(Arc<Download>),
}

impl Models {
    pub(super) const fn here(&self) -> Option<bool> {
        match self {
            Self::Unknown => None,
            Self::Checking(before) => *before,
            Self::Known(here) => Some(*here),
            Self::Downloading(_) => Some(false),
        }
    }
}

/// What a scan of `track` finds, once it is done or so far.
fn found(checkpoint: &scan::Checkpoint, vocabulary: &str) -> Session {
    let audio: Vec<_> = checkpoint
        .clips
        .iter()
        .map(|clip| clip.audio.clone())
        .collect();
    Session::new(
        checkpoint.track.to_vec(),
        audio,
        checkpoint.transcribes,
        vocabulary,
    )
}

impl ScissorsRoot {
    // ---- Models

    /// Looks for the speech model without downloading anything. `again` answers the user's own
    /// check.
    pub(super) fn check_cleanup_models(&mut self, again: bool, cx: &Context<Self>) {
        let cleanup = &mut self.project.cleanup;
        if matches!(cleanup.models, Models::Checking(_) | Models::Downloading(_)) {
            return;
        }
        cleanup.models = Models::Checking(cleanup.models.here());
        let wanted = self.project.cleanup_gpu;
        cx.spawn(async move |this, cx| {
            let (graphics, here) = cx
                .background_spawn(async move {
                    let graphics = wanted && machine::has_graphics();
                    (graphics, machine::has_speech_model(graphics))
                })
                .await;
            this.update(cx, |root, cx| {
                // Another device was picked meanwhile, and its own check runs.
                if root.project.cleanup_gpu != wanted
                    || !matches!(root.project.cleanup.models, Models::Checking(_))
                {
                    return;
                }
                root.project.cleanup.models = Models::Known(here);
                root.project.cleanup_gpu = graphics;
                if again && wanted && !graphics {
                    root.project
                        .cleanup
                        .say("There is no NVIDIA graphics card on this computer", None);
                } else if again && !here {
                    root.project.cleanup.say(
                        "Still missing. Download it, or put it back in the models folder",
                        None,
                    );
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Picks what the speech model runs on. Each has a model of its own size.
    pub(super) fn set_cleanup_device(&mut self, graphics: bool, cx: &Context<Self>) {
        if self.project.cleanup_gpu == graphics {
            return;
        }
        self.project.cleanup_gpu = graphics;
        self.project.cleanup.models = Models::Unknown;
        self.check_cleanup_models(graphics, cx);
    }

    /// Downloads the speech model. Only the Download button calls this.
    pub(super) fn download_cleanup_model(&mut self, cx: &Context<Self>) {
        let cleanup = &mut self.project.cleanup;
        if matches!(cleanup.models, Models::Downloading(_)) {
            return;
        }
        let token = Arc::new(Download::new(0.0));
        let active = Arc::downgrade(&token);
        cleanup.said = None;
        cleanup.models = Models::Downloading(token);
        let graphics = self.project.cleanup_gpu;
        tick(active.clone(), cx);
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let result = cx
                .background_spawn(async move {
                    machine::download_speech_model(graphics, &worker)?;
                    Ok::<_, String>(machine::has_speech_model(graphics))
                })
                .await;
            this.update(cx, |root, cx| {
                let cleanup = &mut root.project.cleanup;
                let current = matches!(&cleanup.models, Models::Downloading(token)
                    if active.ptr_eq(&Arc::downgrade(token)));
                if !current {
                    return;
                }
                cleanup.models = Models::Known(matches!(result, Ok(true)));
                if let Err(message) = result {
                    cleanup.say(message, None);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn cancel_cleanup_download(&mut self) {
        let models = &mut self.project.cleanup.models;
        if matches!(models, Models::Downloading(_)) {
            *models = Models::Known(false);
        }
    }

    // ---- Setup

    /// Whether the next scan writes the speech down.
    pub(super) fn cleanup_transcribes(&self) -> bool {
        let cleanup = &self.project.cleanup;
        cleanup.rules.fillers
            && (!model::phrases(&self.persian_fillers).is_empty()
                || model::is_phrase(&cleanup.word_draft))
    }

    /// Clips on V1 with sound, with whether each is part of the next scan.
    pub(super) fn cleanup_choices(&self) -> Vec<(String, bool)> {
        let primary = self.project.tracks.primary();
        let selection = self.project.cleanup.selection.as_ref();
        self.project_timeline_clips()
            .iter()
            .filter(|(clip, source)| clip.track == primary && has_sound(source))
            .map(|(clip, _)| {
                let chosen = selection.is_none_or(|ids| ids.contains(&clip.id));
                (clip.id.clone(), chosen)
            })
            .collect()
    }

    /// Why a scan can't start, in the words beside its button.
    pub(super) fn cleanup_blocked(&self) -> Option<&'static str> {
        let cleanup = &self.project.cleanup;
        let rules = &cleanup.rules;
        if self.cleanup_loading() {
            return Some("The clips are still loading");
        }
        if !self.cleanup_choices().iter().any(|(_, chosen)| *chosen) {
            return Some("Choose at least one clip");
        }
        if !rules.pauses && !rules.fillers {
            return Some("Choose pauses, filler words or both");
        }
        if !self.cleanup_transcribes() {
            return (!rules.pauses).then_some("Add a word to look for");
        }
        match cleanup.models {
            Models::Downloading(_) => Some("Wait for the download"),
            _ if cleanup.models.here() == Some(false) => Some("Filler words need the speech model"),
            _ => None,
        }
    }

    // ---- Scan

    pub(super) fn start_cleanup(&mut self, cx: &Context<Self>) {
        self.close_filler_editor();
        if self.cleanup_blocked().is_some() {
            return;
        }
        self.flush_clip_settings();
        let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
            self.project.cleanup.notice = Some("Wait for all V1 clips to load before scanning.");
            return;
        };
        let checkpoint = Arc::new(scan::Checkpoint::new(
            track,
            self.persian_fillers.clone(),
            self.cleanup_transcribes(),
        ));
        let cleanup = &mut self.project.cleanup;
        if let Some(previous) = cleanup.previous.take()
            && let Stage::Reviewing(review) = &previous.stage
        {
            cleanup.kept = review.session.kept();
        }
        cleanup.undo.clear();
        cleanup.said = None;
        self.run_cleanup_scan(checkpoint, cx);
    }

    /// Goes on with a scan that was paused or stopped.
    pub(super) fn resume_cleanup_scan(&mut self, cx: &Context<Self>) {
        if let Stage::Paused(scan) = &self.project.cleanup.stage
            && !self.cleanup_stale()
        {
            self.run_cleanup_scan(scan.clone(), cx);
        }
    }

    /// Stops the scan for now. Finished parts stay with the project, so it can resume.
    pub(super) fn pause_cleanup_scan(&mut self) {
        let cleanup = &mut self.project.cleanup;
        let Stage::Scanning(progress) = &cleanup.stage else {
            return;
        };
        let checkpoint = progress.lock().unwrap().checkpoint.clone();
        cleanup.interrupted = false;
        cleanup.stage = checkpoint.map_or(Stage::Setup, Stage::Paused);
    }

    pub(super) fn run_cleanup_scan(
        &mut self,
        checkpoint: Arc<scan::Checkpoint>,
        cx: &Context<Self>,
    ) {
        let mut status = scan::Status::new(checkpoint.transcribes);
        status.from = checkpoint.overall();
        status.checkpoint = Some(checkpoint.clone());
        let token = Arc::new(scan::Progress::new(status));
        let active = Arc::downgrade(&token);
        let cleanup = &mut self.project.cleanup;
        cleanup.stage = Stage::Scanning(token);
        cleanup.notice = None;
        cleanup.words_changed = false;
        let gpu = self.project.cleanup_gpu;
        tick(active.clone(), cx);
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let (checkpoint, result) = cx
                .background_spawn(async move {
                    let mut checkpoint = Arc::unwrap_or_clone(checkpoint);
                    let report = scan::scan(&mut checkpoint, gpu, &worker);
                    (checkpoint, report)
                })
                .await;
            this.update(cx, |root, cx| {
                let current = matches!(&root.project.cleanup.stage, Stage::Scanning(token)
                    if active.ptr_eq(&Arc::downgrade(token)));
                if !current {
                    return;
                }
                if let Ok(report) = result {
                    root.finish_cleanup_scan(&checkpoint, report, cx);
                } else {
                    root.project.cleanup.stage = Stage::Setup;
                    root.project.cleanup.notice =
                        Some("Could not create temporary files for this scan.");
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn finish_cleanup_scan(
        &mut self,
        checkpoint: &scan::Checkpoint,
        report: scan::Report,
        cx: &Context<Self>,
    ) {
        let mut session = Session::new(
            checkpoint.track.to_vec(),
            report.audio,
            report.transcribed,
            &checkpoint.vocabulary,
        );
        let cleanup = &mut self.project.cleanup;
        session.keep_again(&std::mem::take(&mut cleanup.kept));
        let first = session.first(Show::All, &cleanup.rules);
        let notice = report.notice.map(|notice| notice.message().to_owned());
        let mut review = Review::new(session, notice, first, Show::All);
        review.screen = Screen::Found;
        cleanup.found = None;
        cleanup.stage = Stage::Reviewing(Box::new(review));
        if std::mem::take(&mut cleanup.words_changed) {
            self.sync_cleanup_vocabulary();
        }
        if self.project.cleanup.open {
            self.show_entry(cx);
        }
    }

    /// Works out what the unfinished scan found, for its screen.
    pub(super) fn refresh_found(&mut self) {
        let cleanup = &mut self.project.cleanup;
        let checkpoint = match &cleanup.stage {
            Stage::Scanning(progress) => progress.lock().unwrap().checkpoint.clone(),
            Stage::Paused(scan) => Some(scan.clone()),
            _ => None,
        };
        let Some(checkpoint) = checkpoint else {
            cleanup.found = None;
            return;
        };
        let fresh = cleanup.found.as_ref().is_some_and(|(seen, session)| {
            Arc::ptr_eq(seen, &checkpoint) && session.vocabulary == self.persian_fillers
        });
        if !fresh {
            let session = found(&checkpoint, &self.persian_fillers);
            cleanup.found = Some((checkpoint, session));
        }
    }

    // ---- Edited clips

    /// Scans the clips that were edited or added since the scan. Everything the user decided
    /// about the others stays.
    pub(super) fn recheck_cleanup(&mut self, cx: &Context<Self>) {
        let gpu = self.project.cleanup_gpu;
        let vocabulary = self.persian_fillers.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        if review.checking.is_some() || review.session.changed.is_empty() {
            return;
        }
        let mut checkpoint = scan::Checkpoint::new(
            review.session.layout.clone(),
            vocabulary,
            review.session.transcribed,
        );
        for (clip, audio) in review.session.track.iter().zip(&*review.session.audio) {
            if let Some(index) = checkpoint.track.iter().position(|it| it.id == clip.id) {
                checkpoint.clips[index] = Arc::new(scan::ClipScan {
                    audio: audio.clone(),
                    samples: 0,
                    complete: true,
                });
            }
        }
        let token = Arc::new(scan::Progress::new(scan::Status::new(
            checkpoint.transcribes,
        )));
        let active = Arc::downgrade(&token);
        review.checking = Some(token);
        cx.spawn(async move |this, cx| {
            let worker = active.clone();
            let (checkpoint, result) = cx
                .background_spawn(async move {
                    let mut checkpoint = checkpoint;
                    let report = scan::scan(&mut checkpoint, gpu, &worker);
                    (checkpoint, report)
                })
                .await;
            this.update(cx, |root, cx| {
                root.finish_recheck(&active, &checkpoint, result, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn finish_recheck(
        &mut self,
        active: &std::sync::Weak<scan::Progress>,
        checkpoint: &scan::Checkpoint,
        result: std::io::Result<scan::Report>,
        cx: &Context<Self>,
    ) {
        let vocabulary = self.persian_fillers.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        let current = review
            .checking
            .as_ref()
            .is_some_and(|token| active.ptr_eq(&Arc::downgrade(token)));
        if !current {
            return;
        }
        review.checking = None;
        // Edited once more while it ran. The new edit has to be checked instead.
        if review.session.layout[..] != checkpoint.track[..] {
            return;
        }
        let text = match result {
            Ok(report) if report.notice.is_none() => {
                let mut session = Session::new(
                    checkpoint.track.to_vec(),
                    report.audio,
                    report.transcribed,
                    &vocabulary,
                );
                review.session.carry_into(&mut session);
                let current = review.current.and_then(|index| {
                    let entry = &review.session.entries[index];
                    session.entry_like(entry)
                });
                review.session = session;
                review.refresh(current);
                // Decisions can no longer be taken back by their old places.
                self.project.cleanup.undo.clear();
                "Checked again. Your decisions are unchanged".to_owned()
            }
            Ok(report) => report
                .notice
                .map_or_else(String::new, |notice| notice.message().to_owned()),
            Err(_) => "Could not create temporary files for this scan.".to_owned(),
        };
        self.project.cleanup.say(text, None);
        self.sync_cleanup_layout();
        if self.project.cleanup.open {
            self.show_entry(cx);
        }
    }
}

/// Redraws while work runs in the background, until its token is dropped.
fn tick<T: Send + Sync + 'static>(active: std::sync::Weak<T>, cx: &Context<ScissorsRoot>) {
    cx.spawn(async move |this, cx| {
        while active.strong_count() > 0 {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}

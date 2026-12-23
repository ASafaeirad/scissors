//! Deterministic Clean up speech screens for visual review, with a synthetic Persian talk.
use super::model::{Audio, Word};
use super::*;

/// Sentences with fillers, a restart, English terms and Persian digits. Each word takes
/// `word` seconds and the pause after the sentence lasts `pause` seconds.
const SCRIPT: [(&str, f64, f64); 8] = [
    (
        "سلام به همه، امروز می‌خوام درباره‌ی Docker صحبت کنم.",
        0.34,
        1.4,
    ),
    (
        "مثلا وقتی یه container می‌سازیم، باید image رو دانلود کنیم.",
        0.32,
        0.7,
    ),
    ("درواقع این کار حدود ۳۰ ثانیه طول می‌کشه.", 0.36, 2.6),
    ("اوکی، بریم سراغ مرحله‌ی بعدی.", 0.33, 0.9),
    ("از دِو، از دِولاپر بخواید port رو درست تنظیم کنه.", 0.2, 1.2),
    ("عه این نکته خیلی مهمه چون مثلا سرور بالا نمیاد.", 0.33, 3.1),
    ("در واقع فایل config رو باید دوباره build کنیم.", 0.35, 0.6),
    ("و بعدش همه چیز آماده‌ست، ممنون که دیدید.", 0.34, 1.8),
];

fn talk(length: f64) -> Audio {
    let mut audio = Audio::default();
    let mut time = 0.6;
    audio.pauses.push((0.0, time));
    'talk: loop {
        for (sentence, word, pause) in SCRIPT {
            for text in sentence.split(' ') {
                if time + word > length - 1.0 {
                    break 'talk;
                }
                audio.words.push(Word {
                    start: time,
                    end: time + word,
                    text: format!(" {text}"),
                    probability: None,
                });
                time += word + 0.05;
            }
            audio.pauses.push((time, time + pause));
            time += pause;
        }
    }
    audio
}

impl ScissorsRoot {
    /// `stage` 0 shows setup, 1 a scan in progress, 2 the review and 3 the review on the
    /// editor's timeline, zoomed in on a refined pause.
    pub(in crate::app) fn apply_cleanup_fixture(&mut self, stage: usize) {
        self.apply_preview_ready_fixture();
        let mut video = self.file_queue.selected_file().unwrap().clone();
        let mut metadata = self.selected_source_metadata().unwrap();
        metadata.duration = Some("754.0".to_string());
        metadata.width = Some(1920);
        metadata.height = Some(1080);
        metadata.resolution = Some("1920x1080".to_string());
        video.path = "/tmp/scissors_project_fixture/lesson.mp4".to_string();
        video.name = "Docker lesson 3.mp4".to_string();
        video.id = "library-video".to_string();
        video.config.start_time = None;
        video.config.end_time = None;
        video.config.cut_segments.clear();
        video.config.selected_audio_tracks = vec![1];
        self.file_queue = FileQueue::new();
        self.project.enabled = true;
        self.project.library.add_file(video);
        self.source_metadata.mark_ready("library-video", metadata);
        self.add_library_clip("library-video");
        if stage == 0 {
            self.add_library_clip("library-video");
            self.add_library_clip("library-video");
            let middle = self.project.clips[1].id.clone();
            self.toggle_cleanup_clip(&middle);
        }
        self.project.history.clear();
        self.preview_ui.project_timeline_view = None;
        let cleanup = &mut self.project.cleanup;
        cleanup.open = true;
        match stage {
            0 => {}
            1 => {
                let mut status = scan::Status::new(true);
                status.step = 1;
                status.fraction = 0.42;
                status.started = std::time::Instant::now()
                    .checked_sub(Duration::from_secs(95))
                    .unwrap_or(status.started);
                cleanup.stage = Stage::Scanning(Arc::new(scan::Progress::new(status)));
            }
            _ => {
                let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
                    return;
                };
                let length = track[0].ranges.iter().map(|(from, to)| to - from).sum();
                let session = Session::new(track, vec![talk(length)], true, &self.persian_fillers);
                let mut review = Review::new(session, None, Some(4), Show::All, true);
                review.session.decide(3, Fate::Keep);
                self.project.cleanup.stage = Stage::Reviewing(Box::new(review));
                if stage == 3 {
                    self.project.cleanup.open = false;
                    self.timeline_fixture_review();
                }
            }
        }
    }

    fn timeline_fixture_review(&mut self) {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return;
        };
        let index = 6;
        review.current = Some(index);
        let (start, end) = review.session.cut_range(index, &rules);
        review.session.move_edge(index, true, start - 0.15, &rules);
        review.session.move_edge(index, false, end + 0.1, &rules);
        self.preview_ui.project_timeline_view =
            project_timeline::TimelineView::from_saved_span(40.0);
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: start,
            duration: self.project_duration(),
            paused: true,
        });
    }
}

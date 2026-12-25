//! Every state of Clean up speech for visual review: a short film of five clips, and a synthetic
//! Persian talk.
use super::model::{Audio, Word};
use super::{review::Kind, *};
use crate::CleanupFixture;

/// The clips of the film with their lengths in seconds. The boat has no sound.
const FILM: [(&str, f64); 5] = [
    ("Ridge at dawn", 12.0),
    ("Boat", 9.0),
    ("Lighthouse", 14.0),
    ("Open water", 15.0),
    ("Ridge at dawn", 10.0),
];
const SILENT: usize = 1;
/// What is said on V1. Words spread evenly between the two times, and a run without words is a
/// silence.
const SAID: [(f64, f64, &str); 25] = [
    (0.4, 2.1, "This is the Low Tide strait,"),
    (2.1, 3.9, ""),
    (3.9, 5.2, "where the film begins."),
    (5.2, 5.7, "So,"),
    (
        5.7,
        9.0,
        "we had been waiting for the light since 5 a.m. and",
    ),
    (9.0, 9.5, "um…"),
    (9.5, 11.6, "the mist was just starting to lift."),
    (21.3, 22.4, "This lighthouse is"),
    (22.4, 23.0, "basically"),
    (23.0, 26.1, "the heart of this story."),
    (26.1, 27.5, ""),
    (27.5, 30.4, "Its keeper lived here alone for 30 years"),
    (30.4, 31.0, ""),
    (31.0, 31.4, "hm"),
    (31.4, 31.65, ""),
    (31.65, 34.6, "and lit the lamp by hand every night."),
    (35.3, 37.2, "For the sound of the sea"),
    (37.2, 37.9, "like,"),
    (37.9, 41.0, "we used a shotgun microphone."),
    (41.0, 41.5, "So,"),
    (
        41.5,
        45.2,
        "the wind was strong and we recorded it several times.",
    ),
    (45.2, 47.6, ""),
    (47.6, 49.7, "In the end we got it."),
    (50.3, 53.2, "And this is the last shot of the film."),
    (
        53.9,
        59.0,
        "The camera slowly pulls away and only the sound of the waves remains.",
    ),
];
/// The last word turns on the search for short sounds by themselves.
const WORDS: &str = "so, um, basically, like, you know, عه";

/// What the scan hears in the clip that plays from `start` to `end`.
fn heard(start: f64, end: f64) -> Audio {
    let mut audio = Audio::default();
    for (from, to, text) in SAID {
        if from < start || to > end {
            continue;
        }
        let (from, to) = (from - start, to - start);
        if text.is_empty() {
            audio.pauses.push((from, to));
            continue;
        }
        let words: Vec<_> = text.split(' ').collect();
        let each = (to - from) / f64::from(crate::numeric::usize_to_f32(words.len()));
        for (index, word) in words.into_iter().enumerate() {
            let at = f64::from(crate::numeric::usize_to_f32(index)).mul_add(each, from);
            audio.words.push(Word {
                start: at,
                end: at + each,
                text: format!(" {word}"),
                probability: Some(0.9),
            });
        }
    }
    audio
}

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

/// Suggestions by group, for the decisions of a fixture. The number is the place in its group.
type Pick = (Group, usize);

impl ScissorsRoot {
    /// An empty project, and a file to make its media from.
    fn start_sample_project(&mut self) -> (FileItem, SourceMetadata) {
        self.apply_preview_ready_fixture();
        let video = self.file_queue.selected_file().unwrap().clone();
        let metadata = self.selected_source_metadata().unwrap();
        self.file_queue = FileQueue::new();
        self.project.enabled = true;
        (video, metadata)
    }

    /// Adds a file to the library, with its length in seconds.
    fn add_cleanup_media(
        &mut self,
        sample: &(FileItem, SourceMetadata),
        id: &str,
        name: &str,
        length: f64,
        sound: bool,
    ) {
        let (mut video, mut metadata) = sample.clone();
        metadata.duration = Some(length.to_string());
        metadata.width = Some(1920);
        metadata.height = Some(1080);
        metadata.resolution = Some("1920x1080".to_string());
        metadata.frame_rate = Some(24.0);
        // Tests never decode the samples, even where they exist.
        let folder = if cfg!(test) { "missing" } else { "fixture" };
        video.path = format!("/tmp/scissors_project_{folder}/{name}.mp4");
        video.name = format!("{name}.mp4");
        video.id = id.to_string();
        video.config.start_time = None;
        video.config.end_time = None;
        video.config.cut_segments.clear();
        video.config.selected_audio_tracks = if sound { vec![1] } else { Vec::new() };
        if !sound {
            metadata.audio_tracks.clear();
        }
        self.project.library.add_file(video);
        self.source_metadata.mark_ready(id, metadata);
    }

    /// The short film on V1, with a cutaway on V2 and music below.
    pub(super) fn add_film(&mut self) {
        let sample = self.start_sample_project();
        for (index, (name, length)) in FILM.into_iter().enumerate() {
            let id = format!("film-{index}");
            self.add_cleanup_media(&sample, &id, name, length, index != SILENT);
            self.add_library_clip(&id);
        }
        self.add_cleanup_media(&sample, "night", "Night sky", 5.0, false);
        self.add_project_track(project_tracks::TrackKind::Video);
        let above = (0..self.project.tracks.len())
            .find(|&track| {
                track != self.project.tracks.primary()
                    && self.project.tracks[track].kind == project_tracks::TrackKind::Video
            })
            .unwrap_or_default();
        self.add_library_clip_on_track("night", 42_000, above);
        WORDS.clone_into(&mut self.persian_fillers);
        self.project.history.clear();
        self.preview_ui.project_timeline_view = None;
        let cleanup = &mut self.project.cleanup;
        cleanup.open = true;
        cleanup.rules.threshold = 1;
        cleanup.rules.shorten = false;
        cleanup.models = run::Models::Known(true);
    }

    /// The film with its finished scan.
    pub(super) fn add_scanned_film(&mut self) {
        self.add_film();
        let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
            return;
        };
        let audio: Vec<_> = track
            .iter()
            .map(|clip| {
                let start = Duration::from_millis(clip.offset).as_secs_f64();
                heard(
                    start,
                    start + Duration::from_millis(clip.length).as_secs_f64(),
                )
            })
            .collect();
        let session = Session::new(track, audio, true, WORDS);
        let mut review = Review::new(session, None, Some(0), Show::All);
        review.screen = Screen::Found;
        self.project.cleanup.stage = Stage::Reviewing(Box::new(review));
    }

    /// The suggestion at a place in its group.
    fn picked(&self, (group, place): &Pick) -> Option<usize> {
        let rules = &self.project.cleanup.rules;
        self.review()?
            .session
            .shown(Show::Group, Some(group), rules)
            .get(*place)
            .copied()
    }

    fn settle_film(&mut self, picks: &[Pick], fate: Fate) {
        for pick in picks {
            let index = self.picked(pick);
            if let Some(review) = self.review_mut()
                && let Some(index) = index
            {
                let key = review.session.entries[index].key;
                review.session.decide(key, Some(fate));
            }
        }
    }

    /// A scan that has listened to the film up to the lighthouse.
    fn scanning_film(&self) -> scan::Checkpoint {
        let track = self
            .cleanup_track(&self.project_timeline_clips())
            .unwrap_or_default();
        let mut checkpoint = scan::Checkpoint::new(track, WORDS.to_owned(), true);
        for (index, clip) in checkpoint.track.iter().enumerate() {
            let start = Duration::from_millis(clip.offset).as_secs_f64();
            let mut audio = heard(
                start,
                start + Duration::from_millis(clip.length).as_secs_f64(),
            );
            if index > 1 {
                audio.words.clear();
            }
            checkpoint.clips[index] = Arc::new(scan::ClipScan {
                audio,
                samples: if index > 1 {
                    0
                } else {
                    Duration::from_millis(clip.length)
                        .as_secs()
                        .saturating_mul(16_000)
                },
                complete: index < 2,
            });
        }
        checkpoint
    }

    #[expect(
        clippy::too_many_lines,
        reason = "One place sets up every state of the design, side by side."
    )]
    pub(in crate::app) fn apply_cleanup_fixture(&mut self, stage: CleanupFixture) {
        use CleanupFixture as Fixture;
        if stage == Fixture::Persian || stage == Fixture::Timeline {
            self.add_talk(stage == Fixture::Timeline);
            return;
        }
        self.add_scanned_film();
        let word = |word: &str, place| (Group::Word(word.to_owned()), place);
        let pauses = [(Group::Pauses, 0), (Group::Pauses, 1), (Group::Pauses, 2)];
        let most = [word("so", 0), word("um", 0)];
        let rest = [word("so", 1), word("basically", 0), word("like", 0)];
        let screen = match stage {
            Fixture::Menu | Fixture::Setup | Fixture::Missing => {
                let cleanup = &mut self.project.cleanup;
                cleanup.stage = Stage::Setup;
                cleanup.open = stage != Fixture::Menu;
                cleanup.models = run::Models::Known(stage != Fixture::Missing);
                return;
            }
            Fixture::Scanning | Fixture::Stopped => {
                let checkpoint = Arc::new(self.scanning_film());
                let cleanup = &mut self.project.cleanup;
                if stage == Fixture::Stopped {
                    cleanup.interrupted = true;
                    cleanup.stage = Stage::Paused(checkpoint);
                    return;
                }
                let mut status = scan::Status::new(true);
                status.step = 1;
                status.fraction = 0.55;
                status.checkpoint = Some(checkpoint);
                status.started = Instant::now()
                    .checked_sub(Duration::from_secs(24))
                    .unwrap_or(status.started);
                cleanup.stage = Stage::Scanning(Arc::new(scan::Progress::new(status)));
                return;
            }
            Fixture::Scanned => return,
            Fixture::Transcript => Screen::Transcript,
            Fixture::Review
            | Fixture::Unsure
            | Fixture::Decided
            | Fixture::Return
            | Fixture::Resumed => Screen::Review,
            Fixture::Draft | Fixture::Confirm | Fixture::Locked => Screen::Draft,
            _ => Screen::Groups,
        };
        if stage != Fixture::Nothing {
            self.settle_film(&pauses, Fate::Remove);
        }
        let (current, time) = match stage {
            Fixture::Transcript => {
                self.settle_film(&most[..1], Fate::Remove);
                self.settle_film(&rest[..1], Fate::Keep);
                (word("basically", 0), 22.4)
            }
            Fixture::Unsure => {
                self.settle_film(&most, Fate::Remove);
                self.settle_film(&rest, Fate::Remove);
                ((Group::Sounds, 0), 30.0)
            }
            Fixture::Decided => {
                self.settle_film(&pauses[2..], Fate::Keep);
                ((Group::Pauses, 2), 0.0)
            }
            Fixture::Return | Fixture::Resumed => {
                self.settle_film(&most, Fate::Remove);
                self.settle_film(&rest[..1], Fate::Keep);
                (word("basically", 0), 21.4)
            }
            Fixture::Draft | Fixture::Confirm | Fixture::Locked => {
                self.settle_film(&most, Fate::Remove);
                self.settle_film(&rest, Fate::Remove);
                self.settle_film(&[(Group::Sounds, 0)], Fate::Keep);
                (word("basically", 0), 21.4)
            }
            Fixture::Changed => (word("like", 0), 37.2),
            Fixture::Nothing => (word("so", 0), 50.0),
            Fixture::Review => (word("so", 0), 4.2),
            _ => (word("so", 0), 5.2),
        };
        let index = self.picked(&current);
        if let Some(review) = self.review_mut() {
            review.screen = screen;
            if let Some(index) = index {
                review.choose(index);
            }
            if matches!(stage, Fixture::Review | Fixture::Decided) {
                review.queue.clone_from(&review.group);
                review.show = Show::Group;
            }
            review.finished = stage == Fixture::Decided;
            review.welcome = stage == Fixture::Resumed;
            review.confirming = stage == Fixture::Confirm;
            if screen == Screen::Draft {
                review.join = 3;
            }
        }
        match stage {
            Fixture::Return => self.project.cleanup.open = false,
            Fixture::Nothing => {
                let last = self.project.clips.iter().rfind(|clip| clip.track == 0);
                let last = last.map(|clip| clip.id.clone());
                self.project.cleanup.selection = Some(last.into_iter().collect());
                self.sync_cleanup_layout();
            }
            Fixture::Locked => {
                let primary = self.project.tracks.primary();
                self.toggle_project_track(primary, project_tracks::TrackToggle::Locked);
            }
            Fixture::Changed => {
                // Another file took the place of the one that was scanned.
                let id = self.project.clips[3].id.clone();
                self.set_project_clip_speed(&id, 0.5);
                self.sync_cleanup_layout();
            }
            _ => {}
        }
        self.preview_ui.project_playhead_seconds = time;
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: time,
            duration: self.project_duration(),
            paused: true,
        });
    }

    /// The Persian talk: its transcript, or back on the editor's timeline, zoomed in on a filler
    /// word whose edges were dragged.
    fn add_talk(&mut self, timeline: bool) {
        let sample = self.start_sample_project();
        self.add_cleanup_media(&sample, "library-video", "Docker lesson 3", 754.0, true);
        self.add_library_clip("library-video");
        self.project.history.clear();
        self.preview_ui.project_timeline_view = None;
        self.project.cleanup.open = !timeline;
        self.project.cleanup.models = run::Models::Known(true);
        let Some(track) = self.cleanup_track(&self.project_timeline_clips()) else {
            return;
        };
        let length = track[0].ranges.iter().map(|(from, to)| to - from).sum();
        let session = Session::new(track, vec![talk(length)], true, &self.persian_fillers);
        let mut review = Review::new(session, None, None, Show::All);
        let rules = self.project.cleanup.rules.clone();
        let filler = review
            .session
            .entries
            .iter()
            .position(|entry| entry.kind == Kind::Filler);
        // One of each decision in the first paragraphs.
        for (index, fate) in [(3, Fate::Keep), (5, Fate::Remove), (8, Fate::Later)] {
            let key = review.session.entries[index].key;
            review.session.decide(key, Some(fate));
        }
        if let Some(index) = filler {
            review.choose(index);
        }
        review.screen = Screen::Transcript;
        if timeline {
            let index = 6;
            review.choose(index);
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
        self.project.cleanup.stage = Stage::Reviewing(Box::new(review));
    }
}

#[cfg(test)]
mod tests {
    use super::super::review::State;
    use super::*;

    #[test]
    fn the_sample_film_matches_the_design() {
        let mut root = ScissorsRoot::new();
        root.apply_cleanup_fixture(CleanupFixture::Groups);
        let rules = root.project.cleanup.rules.clone();
        let session = &root.review().unwrap().session;
        let groups: Vec<_> = session
            .groups(&rules)
            .iter()
            .map(|view| (view.group.short_name(), view.entries.len(), view.open))
            .collect();
        assert_eq!(
            groups,
            [
                ("Pauses".to_owned(), 3, 0),
                ("Sounds".to_owned(), 1, 1),
                ("So".to_owned(), 2, 2),
                ("Um".to_owned(), 1, 1),
                ("Basically".to_owned(), 1, 1),
                ("Like".to_owned(), 1, 1),
            ]
        );
        assert_eq!(length(root.cleanup_length()), "1:00.0");
        root.apply_cleanup_fixture(CleanupFixture::Unsure);
        let review = root.review().unwrap();
        let rules = &root.project.cleanup.rules;
        assert_eq!(
            review.session.state(review.current.unwrap(), rules),
            Some(State::Held)
        );
    }

    #[test]
    fn every_state_of_the_design_can_be_shown() {
        for (name, stage) in CleanupFixture::ALL {
            let mut root = ScissorsRoot::new();
            root.apply_cleanup_fixture(stage);
            assert!(root.project_duration() > 0.0, "{name}");
        }
    }
}

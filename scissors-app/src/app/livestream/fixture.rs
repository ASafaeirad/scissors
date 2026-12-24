//! Every state of Edit livestream for visual review, with a synthetic three-hour stream.
use super::super::cleanup::model::Word;
use super::{
    machine::{Lacks, Machine, Report},
    model::{Kind, Need, Term},
    *,
};
use crate::LivestreamFixture;

/// Sections, suggestions, lines and unclear words, one per row. Times are recording seconds.
const STREAM: &str = include_str!("fixture.tsv");
/// The stream was recorded in two files. Lengths are in seconds.
const RECORDINGS: [(&str, u32); 2] = [("Live coding, part 1", 5530), ("Live coding, part 2", 5270)];
const LAST_CUT: Id = 25;

fn kind(name: &str) -> Kind {
    match name {
        "repeat" => Kind::Repeat,
        "waiting" => Kind::Waiting,
        "no-speech" => Kind::NoSpeech,
        _ => Kind::OffTopic,
    }
}

/// The finished scan, before anybody decided anything.
fn scanned(layout: Layout) -> Job {
    let mut job = Job::new(layout, vec!["useEffect".into(), "AbortController".into()]);
    let edit = &mut job.edit;
    let mut words = Vec::new();
    let mut heard = Vec::new();
    let mut id = 0;
    for row in STREAM.lines() {
        let cells: Vec<_> = row.split('\t').collect();
        let number = |index: usize| cells.get(index).and_then(|cell| cell.parse::<f64>().ok());
        match cells[0] {
            "section" => {
                id += 1;
                edit.sections.push(Section {
                    id,
                    start: number(1).unwrap_or(0.0),
                    title: cells[2].into(),
                    seen: false,
                    reviewed: false,
                });
            }
            "cut" => {
                let index = Id::try_from(edit.cuts.len()).unwrap_or(0);
                edit.cuts.push(Cut {
                    id: index + 1,
                    kind: kind(cells[1]),
                    title: cells[2].into(),
                    start: number(3).unwrap_or(0.0),
                    end: number(4).unwrap_or(0.0),
                    reason: cells[5].into(),
                    need: number(6)
                        .zip(number(7))
                        .map(|(start, end)| Need { start, end }),
                    term: cells[8].parse().ok(),
                    checking: false,
                    decision: None,
                    edges: None,
                });
            }
            "line" => {
                let mut start = number(1).unwrap_or(0.0);
                for text in cells[2].split(' ') {
                    words.push(Word {
                        start,
                        end: start + 0.45,
                        text: format!(" {text}"),
                        probability: Some(0.9),
                    });
                    start += 0.5;
                }
            }
            _ => heard.push((
                cells[1].parse().unwrap_or(0),
                number(2).unwrap_or(0.0),
                cells[3].split(' ').collect::<Vec<_>>(),
                cells[4],
                cells[5],
            )),
        }
    }
    for (id, time, said, suggestion, reason) in heard {
        let line = words.partition_point(|word: &Word| word.start < time);
        let matches = |at: &usize| {
            said.iter()
                .zip(&words[*at..])
                .all(|(said, word)| word.text.trim() == *said)
        };
        let Some(start) = (line..words.len()).find(matches) else {
            continue;
        };
        edit.terms.push(Term {
            id,
            spans: vec![(start, start + said.len())],
            suggestion: suggestion.into(),
            reason: reason.into(),
            answer: None,
        });
    }
    edit.words = Arc::new(words);
    edit.pending.clear();
    edit.rebuild_lines();
    job.notes.transcribed = true;
    job.notes.refined = edit.lines.len();
    job.notes.rechecked = true;
    job
}

impl Edit {
    fn decide(&mut self, ids: std::ops::RangeInclusive<Id>, decision: Decision) {
        for cut in &mut self.cuts {
            if ids.contains(&cut.id) {
                cut.decision = Some(decision);
            }
        }
    }

    fn settle(&mut self) {
        for term in &mut self.terms {
            term.answer = Some(Answer::Use);
        }
    }
}

impl ScissorsRoot {
    /// Two recordings on the main track, as they come from a streaming app.
    pub(super) fn add_livestream_recordings(&mut self) {
        self.apply_preview_ready_fixture();
        self.project.livestream = Livestream::default();
        let file = self.file_queue.selected_file().unwrap().clone();
        let metadata = self.selected_source_metadata().unwrap();
        self.file_queue = FileQueue::new();
        self.project.enabled = true;
        for (index, (name, length)) in RECORDINGS.into_iter().enumerate() {
            let mut video = file.clone();
            let mut metadata = metadata.clone();
            metadata.duration = Some(format!("{length}.0"));
            metadata.width = Some(1920);
            metadata.height = Some(1080);
            metadata.resolution = Some("1920x1080".to_string());
            video.id = format!("library-live-{index}");
            // Tests never decode the sample recordings, even where they exist.
            let folder = if cfg!(test) { "missing" } else { "fixture" };
            video.path = format!("/tmp/scissors_project_{folder}/{name}.mkv");
            video.name = format!("{name}.mkv");
            video.config.start_time = None;
            video.config.end_time = None;
            video.config.cut_segments.clear();
            video.config.selected_audio_tracks = vec![1];
            let id = video.id.clone();
            self.project.library.add_file(video);
            self.source_metadata.mark_ready(&id, metadata);
            self.add_library_clip(&id);
        }
        self.project.history.clear();
        self.preview_ui.project_timeline_view = None;
        self.technical_terms = ["React", "TypeScript", "PostgreSQL"]
            .map(String::from)
            .to_vec();
        self.project.livestream.terms = vec!["useEffect".into(), "AbortController".into()];
    }

    /// The stream with its finished scan, shown at its first suggestion.
    pub(super) fn add_scanned_livestream(&mut self) {
        self.add_livestream_recordings();
        let job = scanned(Layout::new(self.livestream_recordings()));
        let livestream = &mut self.project.livestream;
        livestream.open = true;
        livestream.place = Place {
            screen: Screen::Scan,
            section: 1,
            cut: Some(1),
            term: Some(1),
            join: 0,
        };
        livestream.job = Some(job);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "One place sets up every state of the design, side by side."
    )]
    pub(in crate::app) fn apply_livestream_fixture(&mut self, stage: LivestreamFixture) {
        use LivestreamFixture as Stage;
        self.add_scanned_livestream();
        let report = Report {
            machine: Machine::sample(),
            lacks: (stage == Stage::Missing).then_some(Lacks::Language),
        };
        let mut time = 0.0;
        let livestream = &mut self.project.livestream;
        livestream.models = Models::Known(report);
        let Some(job) = &mut livestream.job else {
            return;
        };
        let edit = &mut job.edit;
        // The first three sections are done and the fourth is open.
        let half = |edit: &mut Edit, place: &mut Place| {
            edit.decide(1..=7, Decision::Remove);
            edit.settle();
            edit.terms[2].answer = Some(Answer::Later);
            for section in &mut edit.sections[..4] {
                section.seen = true;
            }
            place.section = 4;
            place.cut = Some(9);
        };
        // Everything is decided.
        let all = |edit: &mut Edit, place: &mut Place| {
            edit.decide(1..=LAST_CUT, Decision::Remove);
            edit.decide(12..=12, Decision::Keep);
            edit.settle();
            for section in &mut edit.sections {
                section.seen = true;
            }
            place.screen = Screen::Draft;
            place.section = 4;
            place.cut = Some(9);
        };
        match stage {
            Stage::Menu | Stage::Setup | Stage::Missing => {
                livestream.job = None;
                livestream.open = stage != Stage::Menu;
                livestream.setup = true;
            }
            Stage::Scan | Stage::Stopped => {
                edit.pending = vec![(4760.0, edit.duration)];
                edit.cuts.retain(|cut| cut.end < 4760.0);
                if stage == Stage::Scan {
                    let mut status = scan::Status::new(job);
                    status.backdate(Duration::from_secs(700), 0.8);
                    livestream.scanning = Some(Arc::new(scan::Progress::new(status)));
                }
            }
            Stage::Scanned => {}
            Stage::Words => {
                livestream.place.screen = Screen::Words;
                time = 728.0;
            }
            Stage::Sections => {
                half(edit, &mut livestream.place);
                livestream.place.screen = Screen::Sections;
                time = 2840.0;
            }
            Stage::Changed => {
                half(edit, &mut livestream.place);
                livestream.place.screen = Screen::Sections;
                livestream.place.section = 5;
                time = 4760.0;
            }
            Stage::Review | Stage::Compare => {
                half(edit, &mut livestream.place);
                edit.decide(8..=8, Decision::Later);
                livestream.place.screen = Screen::Review;
                time = 3110.0;
                if stage == Stage::Compare {
                    livestream.comparing = true;
                    time = 3131.0;
                }
            }
            Stage::Finished => {
                half(edit, &mut livestream.place);
                edit.decide(9..=13, Decision::Remove);
                edit.decide(8..=8, Decision::Later);
                edit.decide(12..=12, Decision::Keep);
                livestream.place.screen = Screen::Review;
                livestream.finished = true;
                time = 4720.0;
            }
            Stage::Return | Stage::Resumed => {
                half(edit, &mut livestream.place);
                edit.decide(8..=8, Decision::Later);
                edit.decide(9..=9, Decision::Remove);
                livestream.place.screen = Screen::Review;
                livestream.place.cut = Some(10);
                livestream.open = stage == Stage::Resumed;
                livestream.welcome = true;
                time = 3442.0;
            }
            Stage::Empty => {
                half(edit, &mut livestream.place);
                edit.cuts.retain(|cut| cut.id < 24);
                livestream.place.screen = Screen::Review;
                livestream.place.section = 7;
                livestream.place.cut = None;
                time = 9660.0;
            }
            Stage::Draft | Stage::Confirm => {
                all(edit, &mut livestream.place);
                livestream.place.join = 8;
                if stage == Stage::Confirm {
                    livestream.speed = Some(1.1);
                    livestream.confirming = true;
                }
                time = 3128.0;
            }
            Stage::Evidence => {
                all(edit, &mut livestream.place);
                edit.decide(12..=12, Decision::Remove);
                livestream.place.join = 15;
                time = 5892.0;
            }
        }
        if stage == Stage::Changed {
            // Cut by hand in the fifth and sixth sections.
            for (start, end) in [(5000.0, 5060.0), (7700.0, 7760.0)] {
                self.project.livestream.removed.push((start, end));
            }
            self.project.livestream.synced = Some(self.project.history.revision);
        }
        if let Some(current_time) = self.livestream_project_time(time) {
            self.preview_ui.project_playhead_seconds = current_time;
            self.preview_ui.playback.sync_media(MediaSnapshot {
                current_time,
                duration: self.project_duration(),
                paused: true,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_stream_matches_the_design() {
        let shown = |stage| {
            let mut root = ScissorsRoot::new();
            root.apply_livestream_fixture(stage);
            root
        };
        for (_, stage) in LivestreamFixture::ALL {
            shown(stage);
        }
        let root = shown(LivestreamFixture::Draft);
        let edit = root.project.livestream.edit().unwrap();
        assert_eq!(edit.sections.len(), 7);
        assert_eq!(edit.terms.len(), 3);
        assert_eq!(edit.joins().len(), 24);
        assert_eq!(length(edit.duration), "3:00:00");
        assert_eq!(length(edit.draft_length()), "53:54");
        let root = shown(LivestreamFixture::Sections);
        let edit = root.project.livestream.edit().unwrap();
        assert_eq!(length(edit.draft_length()), "2:28:40");
        assert_eq!(edit.words_left(), 1);
    }
}

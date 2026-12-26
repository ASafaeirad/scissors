use super::*;
use crate::app::project::tests::project;
use model::{Audio, AudioKind, Finding, Word, phrases, suggestions};
use review::{Kind, Rules, State, Token};

fn word(start: f64, end: f64, text: &str) -> Word {
    Word {
        start,
        end,
        text: text.into(),
        probability: None,
    }
}

fn main(root: &ScissorsRoot) -> Vec<MainClip> {
    root.cleanup_track(&root.project_timeline_clips()).unwrap()
}

#[test]
fn personal_list_replaces_defaults_and_prefers_whole_phrases() {
    let mut root = project();
    root.add_library_clip("source");
    let track = main(&root);
    let list = phrases("یعنی، یعنی که, مثلاً\nامم؛ در واقع");
    let audio = Audio {
        pauses: vec![(1.0, 2.0)],
        words: vec![
            word(0.0, 0.3, "خب"),
            word(0.4, 0.8, "مثال"),
            word(1.5, 2.4, " يَعني،"),
            word(2.4, 2.6, "كه"),
            word(3.0, 3.2, "مثلا"),
            word(3.4, 3.8, "اِمممم"),
            word(4.0, 4.5, "در‌واقع"),
            word(5.0, 5.2, "یعنی"),
            word(6.0, 6.5, "که"),
        ],
    };
    let items = suggestions(&track, &[audio], &list);
    assert_eq!(items.len(), 6);
    let labels: Vec<_> = items
        .iter()
        .filter_map(|item| match &item.finding {
            Finding::Audio {
                kind: AudioKind::Filler(word),
                ..
            } => Some(word.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["یعنی که", "مثلاً", "امم", "در واقع", "یعنی"]);
    assert_eq!(items[0].position(&track), Some((1.08, 1.92)));
    assert_eq!(items[1].position(&track), Some((2.0, 2.6)));
}

#[test]
fn cuts_respect_trims_retiming_existing_cuts_and_other_tracks() {
    let mut root = project();
    root.add_library_clip_at("source", 1_000);
    let id = root.project.clips[0].id.clone();
    root.set_project_clip_speed(&id, 2.0);
    root.update_selected_config(|config| {
        config.start_time = Some(format_time(2.0));
        config.cut_segments.push(crate::settings::CutSegment {
            start_time: format_time(4.0),
            end_time: format_time(6.0),
        });
        true
    });
    root.add_library_clip_at("source", 6_000);
    root.add_project_track(project_tracks::TrackKind::Video);
    root.add_library_clip_on_track("source", 8_000, 2);
    let track = main(&root);
    assert_eq!(track.len(), 2);
    assert_eq!(track[0].stream, Some(1));
    let items = suggestions(
        &track,
        &[
            Audio {
                pauses: vec![(0.0, 0.9), (2.0, 4.0)],
                words: vec![
                    word(1.0, 1.5, "خب"),
                    word(1.8, 2.2, "خب"),
                    word(3.0, 3.3, "خب"),
                    word(5.0, 5.5, "خب"),
                ],
            },
            Audio::default(),
        ],
        &phrases("خب"),
    );
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].position(&track), Some((0.0, 1.0)));
    assert_eq!(items[1].position(&track), Some((1.5, 1.75)));
    assert_eq!(items[2].position(&track), Some((2.5, 2.75)));
    assert_eq!(items[3].position(&track), Some((4.0, 6.0)));
    let before = root.project_snapshot();
    assert_eq!(
        root.timeline_editor()
            .apply_reviewed_cuts(&items[1..3], timeline_edit::Review::Speech),
        Ok(())
    );
    let after = main(&root);
    assert_eq!(after.len(), 4);
    assert_eq!(after[0].ranges, [(2.0, 3.0)]);
    assert_eq!(after[1].ranges, [(3.5, 4.0), (6.0, 7.0)]);
    assert_eq!(after[2].ranges, [(7.5, 10.0)]);
    assert_eq!(after[1].offset, 1_500);
    assert_eq!(after[2].offset, 2_250);
    assert_eq!(items[3].position(&after), Some((3.5, 5.5)));
    assert_eq!(root.project.clips[4].offset_millis, 8_000);
    let sources = root.project_sources();
    assert!(sources[..3].iter().all(|source| {
        source.config.cut_segments.len() == 1 && (source.speed - 2.0).abs() < f64::EPSILON
    }));
    assert_eq!(
        root.timeline_editor().apply_reviewed_cuts(
            std::slice::from_ref(&items[1]),
            timeline_edit::Review::Speech
        ),
        Err(timeline_edit::CutRefusal::Changed)
    );
    assert!(root.undo_timeline_edit());
    assert_eq!(root.project_snapshot(), before);
    assert!(root.redo_timeline_edit());
    assert_eq!(main(&root), after);
}

fn session(root: &ScissorsRoot, audio: Vec<Audio>, words: &str) -> review::Session {
    review::Session::new(main(root), audio, true, words)
}

/// Opens the one by one review of everything the scan found.
fn reviewing(root: &mut ScissorsRoot, session: review::Session) {
    let shown = session.shown(Show::All, None, &root.project.cleanup.rules);
    let mut review = Review::new(session, None, shown.first().copied(), Show::All);
    review.screen = Screen::Review;
    root.project.cleanup.open = true;
    root.project.cleanup.stage = Stage::Reviewing(Box::new(review));
}

fn mark(session: &mut review::Session, index: usize, fate: Fate) {
    let key = session.entries[index].key;
    session.decide(key, Some(fate));
}

/// Marks everything that is certain and still open.
fn mark_clear(session: &mut review::Session, rules: &Rules) {
    for index in session.clear(rules) {
        mark(session, index, Fate::Remove);
    }
}

#[test]
fn decisions_stay_staged_until_apply_and_locked_or_stale_tracks_are_safe() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 2_000);
        root.add_library_clip_at("source", 13_000);
        let session = session(root, vec![Audio::default(), Audio::default()], "");
        assert_eq!(session.entries.len(), 2);
        reviewing(root, session);
        let before = root.project.history.revision;
        root.decide_entry(Fate::Keep, cx);
        root.decide_entry(Fate::Remove, cx);
        assert_eq!(before, root.project.history.revision);
        assert!(matches!(root.cleanup_view(), View::Closed));
        root.project.tracks[0].locked = true;
        let decisions = root.review().unwrap().session.decisions();
        root.apply_cleanup(cx);
        assert_eq!(before, root.project.history.revision);
        assert_eq!(
            root.project.cleanup.cut_error.as_deref(),
            Some("V1 is locked. Unlock V1 to apply cuts.")
        );
        assert!(root.project.cleanup.open);
        assert_eq!(root.review().unwrap().session.decisions(), decisions);

        root.project.tracks[0].locked = false;
        root.project.cleanup.cut_error = None;
        let session = self::session(root, vec![Audio::default(), Audio::default()], "");
        reviewing(root, session);
        root.project.cleanup.open = false;
        // Moving a clip only moves its suggestions.
        let id = root.project.clips[1].id.clone();
        assert!(root.move_project_clip(&id, 15_000));
        let gap = root.review().unwrap().session.entries[1].range;
        assert_eq!(gap, (12.0, 15.0));
        // Material the scan never heard makes it stale.
        root.set_project_clip_speed(&id, 2.0);
        assert_eq!(root.review().unwrap().session.changed.len(), 1);
        let first = root.project.clips[0].id.clone();
        root.set_project_clip_speed(&first, 2.0);
        assert!(matches!(root.cleanup_view(), View::Changed));
        root.open_cleanup(cx);
        assert!(matches!(root.project.cleanup.stage, Stage::Setup));
        assert_eq!(root.project.cleanup.notice, Some(CHANGED));
    });
}

#[test]
fn apply_cuts_every_staged_removal_as_one_undo_step() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: vec![word(3.0, 3.4, "مثلا")],
        };
        let session = session(root, vec![audio], "مثلا");
        assert_eq!(session.entries.len(), 4);
        reviewing(root, session);
        // Keep the leading gap and mark the rest, the filler word after the pauses.
        root.decide_entry(Fate::Keep, cx);
        root.decide_entry(Fate::Remove, cx);
        root.decide_entry(Fate::Remove, cx);
        root.go_to_step(Step::Words, cx);
        root.decide_entry(Fate::Remove, cx);
        assert!(root.review().unwrap().finished);
        let library = root.project.library.clone();
        let before = main(root);
        root.apply_cleanup(cx);
        assert_eq!(root.project.error, None);
        assert_eq!(root.project.library, library);
        let after = main(root);
        assert_eq!(after.len(), 4);
        assert_eq!(after[0].ranges, [(0.0, 1.1)]);
        assert_eq!(after[1].ranges, [(1.9, 3.0)]);
        assert_eq!(after[2].ranges, [(3.4, 5.1)]);
        assert_eq!(after[3].ranges, [(5.9, 10.0)]);
        assert_eq!(
            after.iter().map(|clip| clip.offset).collect::<Vec<_>>(),
            [1_000, 2_100, 3_200, 4_900]
        );
        assert!(
            root.project_sources()
                .iter()
                .all(|source| source.config.cut_segments.is_empty())
        );
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root), before);
        assert!(root.redo_timeline_edit());
        assert_eq!(main(root), after);

        // Reopen the project and extend a clip back into the removed filler.
        let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
        let saved = serde_json::to_vec(&root.project_snapshot()).unwrap();
        root.replace_project(
            "speech.scissors".into(),
            serde_json::from_slice(&saved).unwrap(),
        )
        .unwrap();
        root.complete_clip_probes(&metadata);
        let reopened = main(root);
        assert_eq!(reopened.len(), 4);
        assert!(root.trim_project_clip(&reopened[2].id, true, 3.0, 3.4, 3_200));
        let refined = main(root);
        assert_eq!(refined[2].ranges, [(3.2, 5.1)]);
        assert_eq!(refined[1], reopened[1]);
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root), reopened);
    });
}

fn assert_range(actual: (f64, f64), expected: (f64, f64)) {
    assert!(
        (actual.0 - expected.0).abs() < 1e-6 && (actual.1 - expected.1).abs() < 1e-6,
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn dragged_edges_stay_between_neighbours_survive_saving_and_cut_exactly() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: vec![word(3.0, 3.4, "مثلا")],
        };
        let mut session = session(root, vec![audio.clone()], "مثلا");
        let rules = Rules::default();
        // The gap before the clip, a pause, the filler word and another pause.
        assert_eq!(session.entries.len(), 4);
        assert!(!session.refinable(0));
        assert_eq!(session.edge_limits(0, &rules), None);
        assert!(!session.move_edge(0, true, 0.5, &rules));

        // A pause's edges reach from the clip start to the filler word after it.
        assert_range(session.cut_range(1, &rules), (2.1, 2.9));
        assert_range(session.edge_limits(1, &rules).unwrap(), (1.0, 4.0));
        assert!(session.move_edge(1, true, 1.5, &rules));
        assert!(session.move_edge(1, false, 5.0, &rules));
        assert!(session.refined(1));
        assert_range(session.cut_range(1, &rules), (1.5, 4.0));
        assert!(matches!(
            session.cut(1, &rules).finding,
            Finding::Audio { start, end, .. } if (start, end) == (0.5, 3.0)
        ));
        // Neighbours now stop at the refined cut, and an edge never passes the other.
        assert_range(session.edge_limits(2, &rules).unwrap(), (4.0, 6.1));
        assert!(session.move_edge(1, true, 9.0, &rules));
        assert_range(session.cut_range(1, &rules), (3.95, 4.0));
        assert!(session.move_edge(1, true, 1.5, &rules));
        assert!(!session.move_edge(1, true, 1.5, &rules));

        // Saved edges come back only where they still fit their suggestion.
        let mut reopened = self::session(root, vec![audio], "مثلا");
        for (key, range) in session.edges() {
            reopened.restore_edges(key, range);
        }
        assert_range(reopened.cut_range(1, &rules), (1.5, 4.0));
        reopened.restore_edges(reopened.entries[2].key, (2.0, 12.0));
        assert!(!reopened.refined(2));
        assert!(reopened.reset_edges(1));
        assert!(!reopened.reset_edges(1));
        assert_range(reopened.cut_range(1, &rules), (2.1, 2.9));

        // Apply cuts the dragged range, merging with the filler word it now touches.
        mark(&mut session, 0, Fate::Keep);
        mark_clear(&mut session, &rules);
        reviewing(root, session);
        root.apply_cleanup(cx);
        assert_eq!(root.project.error, None);
        let after = main(root);
        assert_eq!(after.len(), 3);
        assert_eq!(after[0].ranges, [(0.0, 0.5)]);
        assert_eq!(after[1].ranges, [(3.4, 5.1)]);
        assert_eq!(after[2].ranges, [(5.9, 10.0)]);
    });
}

#[test]
fn removing_on_the_timeline_cuts_now_and_the_review_refits_through_undo() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: vec![word(3.0, 3.4, "مثلا")],
        };
        let session = session(root, vec![audio], "مثلا");
        reviewing(root, session);
        root.close_cleanup(false, cx);
        let entries = |root: &ScissorsRoot| {
            let review = root.review().unwrap();
            let rules = &root.project.cleanup.rules;
            (0..review.session.entries.len())
                .map(|index| {
                    (
                        review.session.entries[index].kind,
                        review.session.cut_range(index, rules),
                    )
                })
                .collect::<Vec<_>>()
        };
        let before = main(root);
        let revision = root.project.history.revision;

        // The filler word goes at once, as one undo step, and the next pause is selected.
        root.select_entry(2, cx);
        root.remove_suggestion_now(cx);
        assert_eq!(root.project.error, None);
        assert_eq!(root.project.history.revision, revision + 1);
        let after = main(root);
        assert_eq!(after.len(), 2);
        assert_eq!(after[0].ranges, [(0.0, 3.0)]);
        assert_eq!(after[1].ranges, [(3.4, 10.0)]);
        let refit = entries(root);
        assert_eq!(refit.len(), 3);
        assert_eq!(refit[2].0, Kind::Pause);
        assert_range(refit[2].1, (5.7, 6.5));
        // No filler word is left, so the review goes on with the first pause.
        assert_eq!(root.review().unwrap().current, Some(0));
        assert!(root.displayed_project_time().abs() < 1e-6);
        assert!(!root.project.cleanup.open);

        // The leading gap closes too, moving everything after it.
        root.select_entry(0, cx);
        root.remove_suggestion_now(cx);
        assert_eq!(main(root)[0].offset, 0);
        assert_range(entries(root)[1].1, (4.7, 5.5));

        // Undo brings each suggestion back where it was; redo cuts it again.
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root), after);
        assert_eq!(entries(root), refit);
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root), before);
        let restored = entries(root);
        assert_eq!(restored.len(), 4);
        assert_eq!(restored[2].0, Kind::Filler);
        assert_range(restored[2].1, (4.0, 4.4));
        assert!(root.redo_timeline_edit());
        assert_eq!(entries(root), refit);

        // A locked V1 refuses the cut and says why.
        root.project.tracks[0].locked = true;
        root.select_entry(1, cx);
        root.remove_suggestion_now(cx);
        assert_eq!(main(root), after);
        assert!(root.project.error.as_deref().unwrap().contains("Unlock V1"));
    });
}

#[test]
fn the_timeline_shows_bands_for_shown_suggestions_and_hides_them_on_request() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: vec![word(3.0, 3.4, "مثلا")],
        };
        let session = session(root, vec![audio], "مثلا");
        reviewing(root, session);
        root.close_cleanup(false, cx);
        let suggestions = |root: &ScissorsRoot| match root.cleanup_view() {
            View::Ready(suggestions) => suggestions,
            _ => panic!("The review should be ready"),
        };
        let ready = suggestions(root);
        assert!(ready.visible);
        assert_eq!((ready.bands.len(), ready.shown, ready.cuts), (3, 3, 3));
        assert_eq!(ready.steps, [Step::Pauses, Step::Words]);
        let current = ready.current.unwrap();
        assert_eq!(current.position, Some(1));
        assert_eq!(current.limits, None);

        root.step_entry(true, cx);
        root.decide_entry(Fate::Keep, cx);
        let ready = suggestions(root);
        assert_eq!(ready.cuts, 2);
        assert_eq!(ready.bands[1].state, State::Keep);
        // The next pause comes before the filler word between them.
        let current = ready.current.unwrap();
        assert_eq!((current.position, current.kind), (Some(3), Kind::Pause));
        root.decide_entry(Fate::Remove, cx);
        root.decide_entry(Fate::Remove, cx);
        let ready = suggestions(root);
        assert_eq!((ready.step, ready.shown), (Step::Words, 1));
        // What goes from the other steps still shows.
        assert_eq!(ready.bands.len(), 3);
        assert_eq!(ready.current.unwrap().kind, Kind::Filler);
        assert!((root.displayed_project_time() - 4.0).abs() < 1e-6);

        root.toggle_timeline_suggestions(cx);
        assert!(!suggestions(root).visible);
        root.toggle_timeline_suggestions(cx);
        assert!(suggestions(root).visible);
    });
}

#[test]
fn touching_removals_and_clip_edges_leave_no_empty_clips() {
    let mut root = project();
    root.add_library_clip_at("source", 1_000);
    root.add_library_clip_at("source", 13_000);
    root.preview_ui.timeline_snap = true;
    let audio = Audio {
        words: vec![
            word(0.0, 0.5, "خب"),
            word(2.0, 2.5, "خب"),
            word(2.5, 3.0, "خب"),
            word(9.0, 9.5, "خب"),
            word(9.5, 10.0, "خب"),
        ],
        ..Audio::default()
    };
    let items = suggestions(&main(&root), &[audio, Audio::default()], &phrases("خب"));
    // Close the leading gap and keep the two seconds between the original clips.
    assert_eq!(items.len(), 7);
    assert_eq!(
        root.timeline_editor()
            .apply_reviewed_cuts(&items[..6], timeline_edit::Review::Speech),
        Ok(())
    );
    let clips = main(&root);
    assert_eq!(clips.len(), 3);
    assert_eq!(clips[0].offset, 0);
    assert_eq!(clips[0].ranges, [(0.5, 2.0)]);
    assert_eq!(clips[1].offset, 1_500);
    assert_eq!(clips[1].ranges, [(3.0, 9.0)]);
    assert_eq!(clips[2].offset, 9_500);
}

#[test]
fn rules_select_suggestions_and_decisions_override_them() {
    let mut root = project();
    root.add_library_clip("source");
    let audio = Audio {
        pauses: vec![(1.0, 1.8), (4.0, 6.0), (7.5, 8.3), (8.53, 9.5)],
        words: vec![word(2.0, 2.4, "مثلا"), word(3.0, 3.3, "اوکی")],
    };
    let mut session = session(&root, vec![audio], "مثلا، اوکی، عه");
    let kinds: Vec<_> = session.entries.iter().map(|entry| entry.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::Pause,
            Kind::Filler,
            Kind::Filler,
            Kind::Pause,
            Kind::Pause,
            Kind::Unsure,
            Kind::Pause
        ]
    );
    let found = |session: &review::Session, rules: &Rules, pauses: bool| {
        (0..session.entries.len())
            .filter(|&index| session.fate(index, rules) != Fate::Off)
            .filter(|&index| (session.entries[index].kind == Kind::Pause) == pauses)
            .count()
    };
    let mut rules = Rules::default();
    // Nothing goes until it is marked.
    assert_eq!(session.count(&rules, Fate::Open), 7);
    assert!(session.removed(&rules).is_empty());
    assert_eq!(found(&session, &rules, true), 4);
    rules.threshold = 1;
    assert_eq!(found(&session, &rules, true), 1);
    assert_eq!(session.fate(0, &rules), Fate::Off);
    rules.fillers = false;
    assert_eq!(session.shown(Show::All, None, &rules), [3]);
    // A decision stands even where the rules no longer look.
    mark(&mut session, 5, Fate::Remove);
    mark(&mut session, 3, Fate::Keep);
    mark(&mut session, 1, Fate::Later);
    assert_eq!(session.shown(Show::All, None, &rules), [1, 3, 5]);
    assert_eq!(session.shown(Show::Later, None, &rules), [1]);
    assert!(session.shown(Show::Open, None, &rules).is_empty());
    assert_eq!(session.removed(&rules).len(), 1);
    let key = session.entries[5].key;
    assert_eq!(session.decide(key, None), Some(Fate::Remove));
    assert_eq!(session.fate(5, &rules), Fate::Off);
    assert!(session.removed(&rules).is_empty());
    let shown = session.shown(Show::All, None, &Rules::default());
    assert_eq!(session.step(&shown, Some(2), true), Some(3));
    assert_eq!(session.step(&shown, Some(2), false), Some(1));
    assert_eq!(session.step(&[0, 6], Some(2), true), Some(6));
    assert_eq!(session.step(&[0, 6], None, true), Some(0));
}

#[test]
fn shortened_pauses_leave_a_fifth_of_a_second_at_any_speed() {
    let mut root = project();
    root.add_library_clip_at("source", 1_000);
    let id = root.project.clips[0].id.clone();
    root.set_project_clip_speed(&id, 2.0);
    let audio = Audio {
        pauses: vec![(2.0, 4.0)],
        words: Vec::new(),
    };
    let mut session = session(&root, vec![audio], "");
    let index = session
        .entries
        .iter()
        .position(|entry| matches!(entry.item.finding, Finding::Audio { .. }))
        .unwrap();
    let silence = (2.0, 3.0);
    let mut rules = Rules::default();
    let (start, end) = session.cut_range(index, &rules);
    assert!((start - silence.0 - 0.1).abs() < 1e-9 && (silence.1 - end - 0.1).abs() < 1e-9);
    let Finding::Audio { start, end, .. } = session.cut(index, &rules).finding else {
        unreachable!()
    };
    assert!((start - 2.2).abs() < 1e-9 && (end - 3.8).abs() < 1e-9);
    rules.shorten = false;
    let (start, end) = session.cut_range(index, &rules);
    assert!((start - silence.0 - 0.04).abs() < 1e-9 && (silence.1 - end - 0.04).abs() < 1e-9);
    assert!((session.could_save(&rules) - 0.92 - 1.0).abs() < 1e-9);
    assert!(session.saved(&rules).abs() < 1e-9);
    mark_clear(&mut session, &rules);
    assert!((session.saved(&rules) - 0.92 - 1.0).abs() < 1e-9);
}

#[test]
fn transcript_keeps_persian_text_marks_fillers_and_skips_cut_words() {
    let mut root = project();
    root.add_library_clip("source");
    root.update_selected_config(|config| {
        config.cut_segments.push(crate::settings::CutSegment {
            start_time: format_time(6.0),
            end_time: format_time(7.0),
        });
        true
    });
    let audio = Audio {
        pauses: vec![(1.2, 2.0)],
        words: vec![
            word(0.2, 0.5, " سلام،"),
            word(0.6, 1.1, " Docker"),
            word(2.0, 2.4, " مثلاً"),
            word(2.5, 2.9, " ۱۲۳"),
            word(5.8, 6.3, " بریده"),
            word(6.4, 6.8, " حذف"),
            word(7.2, 7.6, " بعد."),
        ],
    };
    let session = session(&root, vec![audio], "مثلا");
    assert_eq!(session.paragraphs.len(), 1);
    let paragraph = &session.paragraphs[0];
    assert!(paragraph.rtl);
    let texts: Vec<_> = paragraph
        .tokens
        .iter()
        .map(|token| match token {
            Token::Word { text, .. } => text.clone(),
            Token::Mark { text, .. } => format!("[{text}]"),
        })
        .collect();
    assert_eq!(texts, ["سلام،", "Docker", "[0.8 s]", "[مثلاً]", "۱۲۳", "بعد."]);
    let Token::Word { time, .. } = paragraph.tokens[5] else {
        unreachable!()
    };
    assert!((time - 6.2).abs() < 1e-9);
    assert!(session.entry_paragraph.iter().all(Option::is_some));
}

#[test]
fn a_changed_word_list_rematches_without_losing_decisions() {
    let mut root = project();
    root.add_library_clip("source");
    let audio = Audio {
        pauses: Vec::new(),
        words: vec![word(1.0, 1.3, "خب"), word(2.0, 2.4, "مثلا")],
    };
    let mut session = session(&root, vec![audio], "مثلا");
    assert_eq!(session.entries.len(), 1);
    mark(&mut session, 0, Fate::Keep);
    session.rematch("خب، مثلا");
    assert_eq!(session.entries.len(), 2);
    let rules = Rules::default();
    assert_eq!(session.fate(0, &rules), Fate::Open);
    assert_eq!(session.fate(1, &rules), Fate::Keep);
    assert!(matches!(
        &session.entries[0].item.finding,
        Finding::Audio { kind: AudioKind::Filler(word), .. } if word == "خب"
    ));
}

#[test]
fn review_keys_step_decide_and_undo() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: Vec::new(),
        };
        let session = session(root, vec![audio], "");
        reviewing(root, session);
        let key = |key: &str| gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        let current = |root: &ScissorsRoot| root.review().unwrap().current;
        assert_eq!(current(root), Some(0));
        assert!(root.handle_cleanup_key(&key("down"), cx));
        assert_eq!(current(root), Some(1));
        assert!(root.handle_cleanup_key(&key("up"), cx));
        assert!(root.handle_cleanup_key(&key("down"), cx));
        assert!(root.handle_cleanup_key(&key("k"), cx));
        assert_eq!(current(root), Some(2));
        assert!(root.handle_cleanup_key(&key("r"), cx));
        // Only the gap at the start is left to decide.
        assert_eq!(current(root), Some(0));
        assert!(root.handle_cleanup_key(&key("ctrl-z"), cx));
        assert_eq!(current(root), Some(2));
        assert!(root.handle_cleanup_key(&key("ctrl-z"), cx));
        assert_eq!(current(root), Some(1));
        assert!(!root.handle_cleanup_key(&key("ctrl-z"), cx));
        assert!(root.handle_cleanup_key(&key("l"), cx));
        let rules = root.project.cleanup.rules.clone();
        assert_eq!(root.review().unwrap().session.fate(1, &rules), Fate::Later);
        assert!(!root.handle_cleanup_key(&key("q"), cx));
    });
}

#[test]
#[ignore = "requires FFmpeg"]
fn ffmpeg_finds_silence_relative_to_a_trimmed_audio_stream() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("speech.wav");
    let status = std::process::Command::new(crate::runtime_binaries::ffmpeg_executable())
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=if(between(t\\,2\\,3)\\,0\\,0.75*sin(2*PI*440*t)):s=16000:d=4",
        ])
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    let mut root = project();
    root.add_library_clip("source");
    let mut track = main(&root);
    track[0].path = path.to_string_lossy().into_owned();
    track[0].ranges = vec![(1.0, 4.0)];
    track[0].length = 3000;
    track[0].stream = Some(0);
    let active = Arc::new(scan::Progress::new(scan::Status::new(false)));
    let mut checkpoint = scan::Checkpoint::new(track.clone(), String::new(), false);
    let report = scan::scan(&mut checkpoint, false, &Arc::downgrade(&active)).unwrap();
    assert_eq!(report.notice, None);
    let items = suggestions(&track, &report.audio, &[]);
    assert_eq!(items.len(), 1);
    let (from, to) = items[0].position(&track).unwrap();
    assert!((from - 1.08).abs() < 0.002 && (to - 1.92).abs() < 0.002);
}

#[test]
#[ignore = "requires local Whisper and SCISSORS_PERSIAN_SAMPLE with Farsi speech and pauses"]
fn persian_sample_detects_words_and_pauses() {
    let mut root = project();
    root.add_library_clip("source");
    let mut track = main(&root);
    track[0].path = std::env::var("SCISSORS_PERSIAN_SAMPLE").unwrap();
    track[0].ranges = vec![(0.0, 60.0)];
    track[0].length = 60_000;
    track[0].stream = Some(0);
    let active = Arc::new(scan::Progress::new(scan::Status::new(false)));
    let list = phrases(&root.persian_fillers);
    let mut checkpoint = scan::Checkpoint::new(track.clone(), root.persian_fillers.clone(), true);
    let report = scan::scan(
        &mut checkpoint,
        std::env::var_os("SCISSORS_TEST_GPU").is_some(),
        &Arc::downgrade(&active),
    )
    .unwrap();
    assert_eq!(report.notice, None);
    assert!(report.transcribed);
    let items = suggestions(&track, &report.audio, &list);
    for item in &items {
        println!("{:?}", item.finding);
    }
    assert!(items.iter().any(|item| matches!(
        item.finding,
        Finding::Audio {
            kind: AudioKind::Filler(_),
            ..
        }
    )));
    assert!(items.iter().any(|item| matches!(
        item.finding,
        Finding::Audio {
            kind: AudioKind::Pause,
            ..
        }
    )));
}

#[test]
fn persian_variants_and_restarts_keep_the_completed_word() {
    let mut root = project();
    root.add_library_clip("source");
    let track = main(&root);
    let list = phrases(&root.persian_fillers);
    let audio = Audio {
        pauses: vec![(3.0, 3.42)],
        words: vec![
            word(0.1, 0.3, "عههه"),
            word(0.4, 0.7, "OK"),
            word(1.0, 1.3, "اِ"),
            word(1.5, 1.8, "مثلاً"),
            word(3.0, 3.6, "در"),
            word(3.6, 3.9, "واقع،"),
            word(4.0, 4.2, "ای"),
            word(4.25, 4.5, "این"),
            word(5.0, 5.2, "از"),
            word(5.2, 5.4, "دِو،"),
            word(5.4, 5.6, "از"),
            word(5.6, 6.0, "دِولاپر"),
            word(6.5, 6.6, "و"),
            word(6.6, 6.8, "ولی"),
            word(7.0, 7.3, "ای"),
            word(8.0, 8.3, "این"),
            word(8.6, 8.8, "من"),
            word(8.8, 9.0, "منطقی"),
        ],
    };
    let items = suggestions(&track, &[audio], &list);
    assert_eq!(items.len(), 7);
    assert_eq!(items[4].position(&track), Some((3.42, 3.9)));
    assert_eq!(items[5].position(&track), Some((4.0, 4.2)));
    assert_eq!(items[6].position(&track), Some((5.0, 5.4)));
    assert!(matches!(
        items[6].finding,
        Finding::Audio {
            kind: AudioKind::Restart(_),
            ..
        }
    ));
}

#[test]
fn isolated_sounds_need_a_hesitation_entry_and_yield_to_word_matches() {
    let mut root = project();
    root.add_library_clip("source");
    let track = main(&root);
    let audio = [Audio {
        pauses: vec![(0.0, 0.7), (0.87, 1.5), (1.8, 2.1), (2.4, 3.0), (3.8, 4.2)],
        words: vec![word(1.6, 1.8, "اوكي")],
    }];
    assert_eq!(suggestions(&track, &audio, &[]).len(), 3);
    assert_eq!(suggestions(&track, &audio, &phrases("اوکی")).len(), 4);
    let items = suggestions(&track, &audio, &phrases("عهه، اوکی"));
    assert_eq!(items.len(), 5);
    assert_eq!(items[1].position(&track), Some((0.7, 0.87)));
    assert!(matches!(
        items[1].finding,
        Finding::Audio {
            kind: AudioKind::Hesitation,
            ..
        }
    ));
    assert!(matches!(
        items[3].finding,
        Finding::Audio {
            kind: AudioKind::Filler(_),
            ..
        }
    ));
}

#[test]
fn paired_hesitations_are_independently_reviewable() {
    let mut root = project();
    root.add_library_clip("source");
    let track = main(&root);
    let audio = Audio {
        pauses: vec![(0.0, 1.5), (1.9, 2.2), (2.4, 2.56), (2.7, 2.9)],
        words: vec![word(1.5, 1.9, "و")],
    };
    let items = suggestions(&track, &[audio], &phrases("اِ"));
    assert_eq!(items.len(), 3);
    assert_eq!(items[1].position(&track), Some((1.5, 1.9)));
    assert_eq!(items[2].position(&track), Some((2.2, 2.4)));
}

struct CleanupScreen(Entity<ScissorsRoot>);

impl Render for CleanupScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |root, cx| root.render_cleanup(window, cx))
    }
}

#[test]
fn clip_picker_uses_timeline_order_and_scans_only_checked_instances() {
    let mut app = gpui::TestAppContext::single();
    let (screen, cx) = app.add_window_view(|_, cx| {
        CleanupScreen(cx.new(|cx| {
            let mut root = project();
            for offset in [25_000, 12_000, 0] {
                root.add_library_clip_at("source", offset);
            }
            root.project.tracks[0].muted = true;
            root.project.cleanup.rules.fillers = false;
            root.open_cleanup(cx);
            root
        }))
    });
    let root = screen.read_with(cx, |screen, _| screen.0.clone());
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("Missing {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    cx.simulate_resize(gpui::size(px(1200.0), px(900.0)));
    root.read_with(cx, |root, _| assert_eq!(main(root).len(), 3));
    click(cx, "cleanup-timeline-selection");
    root.read_with(cx, |root, _| {
        assert_eq!(main(root).len(), 1);
        assert_eq!(main(root)[0].offset, 0);
    });
    click(cx, "cleanup-all");
    root.read_with(cx, |root, _| assert_eq!(main(root).len(), 3));
    click(cx, "cleanup-none");
    click(cx, "cleanup-start");
    root.read_with(cx, |root, _| {
        assert!(matches!(root.project.cleanup.stage, Stage::Setup));
        assert!(root.cleanup_track(&root.project_timeline_clips()).is_none());
    });
    click(cx, "cleanup-clip-1");
    root.read_with(cx, |root, _| assert_eq!(main(root).len(), 1));
    click(cx, "cleanup-clip-1");
    root.read_with(cx, |root, _| {
        assert!(root.cleanup_track(&root.project_timeline_clips()).is_none());
    });
    click(cx, "cleanup-clip-1");
    click(cx, "cleanup-clip-2");
    root.read_with(cx, |root, _| assert_eq!(main(root).len(), 2));
    click(cx, "cleanup-start");
    cx.update(|window, cx| window.draw(cx).clear());
    assert!(cx.debug_bounds("cleanup-clip-1").is_none());
    root.update(cx, |root, cx| {
        let session = &root.review().unwrap().session;
        assert_eq!(session.scanned.clips.len(), 2);
        assert_eq!(session.scanned.clips[0].offset, 12_000);
        assert_eq!(session.entries.len(), 1);
        assert_eq!(session.entries[0].range, (22.0, 25.0));
        assert_eq!(root.review().unwrap().screen, Screen::Found);
        root.mark_clear(cx);
        assert_eq!(root.review().unwrap().screen, Screen::Draft);
        root.apply_cleanup(cx);
        let clips = main(root);
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[0].offset, 0);
        assert_eq!(clips[1].offset, 12_000);
        assert_eq!(clips[2].offset, 22_000);
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root)[2].offset, 25_000);
    });
}

#[test]
fn partial_cleanup_keeps_splits_and_skips_repeated_sources_after_reload() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        for offset in [0, 12_000, 24_000] {
            root.add_library_clip_at("source", offset);
        }
        let selected = [
            root.project.clips[0].id.clone(),
            root.project.clips[2].id.clone(),
        ];
        root.select_project_clip_area(selected.iter(), false);
        root.open_cleanup(cx);
        assert_eq!(main(root).len(), 2);
        let audio = Audio {
            pauses: vec![(1.0, 2.0), (5.0, 6.0)],
            words: vec![],
        };
        let session = session(root, vec![audio, Audio::default()], "");
        assert_eq!(session.entries.len(), 2);
        assert_range(session.entries[0].range, (1.08, 1.92));
        reviewing(root, session);
        root.close_cleanup(false, cx);
        root.remove_suggestion_now(cx);
        assert_eq!(main(root).len(), 3);
        assert_eq!(root.review().unwrap().session.entries.len(), 1);
        assert!(root.undo_timeline_edit());
        assert_eq!(root.review().unwrap().session.entries.len(), 2);
        assert!(root.redo_timeline_edit());

        let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
        let snapshot = root.project_snapshot();
        let saved = serde_json::from_slice(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
        root.replace_project("speech.scissors".into(), saved)
            .unwrap();
        root.complete_clip_probes(&metadata);
        assert_eq!(root.project_snapshot(), snapshot);
        let session = &root.review().unwrap().session;
        assert_eq!(session.entries.len(), 1);
        assert_range(session.entries[0].range, (4.28, 5.12));
        root.mark_clear(cx);
        root.apply_cleanup(cx);
        let clips = main(root);
        assert_eq!(clips.len(), 5);
        assert_eq!(clips[2].ranges, [(5.9, 10.0)]);
        assert_eq!(clips[3].offset, 10_400);
        assert_eq!(clips[3].ranges, [(0.0, 10.0)]);
        assert_eq!(clips[4].offset, 22_400);
        assert_eq!(clips[4].ranges, [(0.0, 10.0)]);
    });
}

#[test]
fn the_word_field_fills_the_side_panel_beside_its_button() {
    let mut app = gpui::TestAppContext::single();
    let (_, cx) = app.add_window_view(|_, cx| {
        CleanupScreen(cx.new(|_| {
            let mut root = ScissorsRoot::new();
            root.apply_cleanup_fixture(crate::CleanupFixture::Setup);
            root.persian_fillers.clear();
            root.project.cleanup.rules.fillers = true;
            root
        }))
    });
    for width in [1200.0, 1800.0] {
        cx.simulate_resize(gpui::size(px(width), px(900.0)));
        cx.update(|window, cx| window.draw(cx).clear());
        let add = cx.debug_bounds("cleanup-add-word").unwrap();
        let switch = cx.debug_bounds("cleanup-fillers").unwrap();
        let input = cx.debug_bounds("cleanup-words-input").unwrap();
        assert_eq!(add.right(), switch.right());
        assert!(input.right() < add.left());
        assert!(input.size.width > px(200.0), "{input:?}");
    }
}

#[test]
fn transcript_paragraphs_start_at_the_reading_edge() {
    let mut app = gpui::TestAppContext::single();
    let (_, cx) = app.add_window_view(|_, cx| {
        CleanupScreen(cx.new(|_| {
            let mut root = ScissorsRoot::new();
            root.apply_cleanup_fixture(crate::CleanupFixture::Persian);
            root
        }))
    });
    cx.simulate_resize(gpui::size(px(2100.0), px(1000.0)));
    cx.update(|window, cx| window.draw(cx).clear());
    cx.update(|window, cx| window.draw(cx).clear());
    let first = cx.debug_bounds("cleanup-timestamp-0").unwrap();
    let second = cx.debug_bounds("cleanup-timestamp-1").unwrap();
    assert_eq!(second.right(), first.right());
    assert!(second.top() > first.bottom());
}

#[test]
fn a_paused_scan_waits_until_v1_or_the_next_scan_replaces_it() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 0);
        root.add_library_clip_at("source", 12_000);
        root.persian_fillers = "مثلا".to_owned();
        root.project.cleanup.open = true;
        let mut scan = scan::Checkpoint::new(main(root), root.persian_fillers.clone(), true);
        Arc::make_mut(&mut scan.clips[0]).complete = true;
        let mut status = scan::Status::new(true);
        status.checkpoint = Some(Arc::new(scan));
        root.project.cleanup.stage = Stage::Scanning(Arc::new(scan::Progress::new(status)));
        root.pause_cleanup_scan();
        assert!(!root.project.cleanup.interrupted);
        root.close_cleanup(false, cx);
        let paused = |root: &ScissorsRoot| matches!(root.cleanup_view(), View::Paused);
        assert!(paused(root));
        assert_eq!(root.saved_cleanup().unwrap().actions[0].1, "Resume scan");

        // Setting up another scan and leaving it brings the paused one back.
        root.new_cleanup(cx);
        assert!(matches!(root.project.cleanup.stage, Stage::Setup));
        let second = root.project.clips[1].id.clone();
        root.toggle_cleanup_clip(&second);
        root.close_cleanup(false, cx);
        assert!(paused(root));

        // Finished parts no longer fit once a clip plays something else.
        root.set_project_clip_speed(&second, 2.0);
        assert!(!paused(root));
        assert!(root.saved_cleanup().is_none());
    });
}

#[test]
fn applied_cuts_offer_undo_until_the_timeline_changes_again() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip("source");
        let audio = Audio {
            pauses: vec![(1.0, 2.0)],
            words: vec![],
        };
        let mut session = session(root, vec![audio], "");
        mark_clear(&mut session, &Rules::default());
        reviewing(root, session);
        root.apply_cleanup(cx);
        let scheme = *crate::material::scheme(crate::appearance::ColorTheme::Dark);
        assert_eq!(root.project.cleanup.applied.as_ref().unwrap().cuts, 1);
        assert!(root.applied_cuts_toast(&scheme, cx).is_some());
        assert!(root.undo_timeline_edit());
        assert!(root.applied_cuts_toast(&scheme, cx).is_none());
        assert!(root.redo_timeline_edit());
    });
    app.executor().advance_clock(APPLIED_WINDOW);
    app.run_until_parked();
    root.read_with(&app, |root, _| {
        assert!(root.project.cleanup.applied.is_none());
    });
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One save, reload, probe and refit of a review with every kind of decision."
)]
fn saved_review_rebinds_repeated_clips_and_resumes_after_probing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lesson.scissors");
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        // Two instances of the same source, inserted in reverse timeline order.
        root.add_library_clip_at("source", 12_000);
        root.add_library_clip_at("source", 0);
        let audio = || Audio {
            pauses: vec![(1.0, 2.0)],
            words: vec![word(3.0, 3.4, "مثلا")],
        };
        let mut session = session(root, vec![audio(), audio()], "مثلا");
        assert_eq!(session.entries.len(), 5);
        for (index, fate) in [
            (0, Fate::Remove),
            (1, Fate::Keep),
            (2, Fate::Remove),
            (3, Fate::Remove),
            (4, Fate::Later),
        ] {
            mark(&mut session, index, fate);
        }
        let paragraphs = session.paragraphs.clone();
        let rules = Rules {
            threshold: 1,
            shorten: false,
            ..Rules::default()
        };
        root.project.cleanup.rules = rules.clone();
        reviewing(root, session);
        let review = root.review_mut().unwrap();
        review.current = Some(4);
        review.show = Show::Later;
        review.zoom = Zoom::Clip;
        let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
        let before = root.project_snapshot();
        before.write(&path).unwrap();
        let loaded = project_file::ProjectFile::read(&path).unwrap();
        assert_eq!(loaded, before);
        let old_id = root.project.clips[0].id.clone();
        root.replace_project(path, loaded).unwrap();
        assert_ne!(root.project.clips[0].id, old_id);
        assert_eq!(root.project_snapshot(), before);
        assert!(!root.project_has_unsaved_changes());
        assert!(matches!(root.cleanup_view(), View::Loading));
        root.open_cleanup(cx);
        assert!(!root.project.cleanup.open);
        root.complete_clip_probes(&metadata);
        assert!(matches!(
            root.cleanup_view(),
            View::Ready(suggestions) if (suggestions.step, suggestions.cuts) == (Step::Words, 0)
        ));
        root.open_cleanup(cx);
        let review = root.review().unwrap();
        assert_eq!(root.project.cleanup.rules, rules);
        assert_eq!(review.session.vocabulary, "مثلا");
        assert_eq!(review.session.paragraphs, paragraphs);
        assert_eq!(review.current, Some(4));
        assert_eq!(review.screen, Screen::Review);
        assert_eq!((review.show, review.zoom), (Show::Later, Zoom::Clip));
        assert_eq!(root.preview_ui.review.cleanup(), None);
        assert_eq!(review.list.logical_scroll_top().item_ix, 1);
        let fates: Vec<_> = (0..5)
            .map(|index| review.session.fate(index, &rules))
            .collect();
        assert_eq!(
            fates,
            [
                Fate::Remove,
                Fate::Keep,
                Fate::Remove,
                Fate::Remove,
                Fate::Later
            ]
        );
        root.decide_entry(Fate::Remove, cx);
        assert!(root.undo_cleanup(cx));
        assert_eq!(root.review().unwrap().session.fate(4, &rules), Fate::Later);
        root.apply_cleanup(cx);
        assert!(root.review().is_none());
        assert!(root.project.error.is_none());
        assert!(
            serde_json::to_value(root.project_snapshot())
                .unwrap()
                .get("cleanup")
                .is_none()
        );
        let clips = main(root);
        assert_eq!(clips.len(), 4);
        assert_eq!(clips[0].ranges, [(0.0, 1.04)]);
        assert_eq!(clips[1].ranges, [(1.96, 10.0)]);
        assert_eq!(clips[2].offset, 9_080);
        assert_eq!(clips[2].ranges, [(0.0, 1.04)]);
        assert_eq!(clips[3].ranges, [(1.96, 10.0)]);
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root).len(), 2);
        assert!(
            root.project_sources()
                .iter()
                .all(|source| source.config.cut_segments.is_empty())
        );
    });
}

#[test]
fn autosave_tracks_review_only_changes_and_discard() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lesson.scissors");
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|cx| {
        let mut root = project();
        root.add_library_clip_at("source", 1_000);
        root.project.path = Some(path.clone());
        root.init_project_autosave(cx);
        root
    });
    let save = |app: &mut gpui::TestAppContext| {
        app.run_until_parked();
        app.executor().advance_clock(Duration::from_secs(3));
        app.run_until_parked();
        project_file::ProjectFile::read(&path).unwrap()
    };
    root.update(&mut app, |root, cx| {
        let session = Session::new(main(root), vec![Audio::default()], false, "");
        reviewing(root, session);
        root.close_cleanup(false, cx);
        cx.notify();
    });
    let scanned = save(&mut app);
    root.update(&mut app, |root, cx| {
        assert!(!root.project_has_unsaved_changes());
        mark(&mut root.review_mut().unwrap().session, 0, Fate::Keep);
        assert!(root.project_has_unsaved_changes());
        cx.notify();
    });
    let decided = save(&mut app);
    assert_ne!(scanned, decided);
    root.update(&mut app, |root, cx| {
        assert_eq!(root.project_snapshot(), decided);
        root.close_cleanup(true, cx);
        cx.notify();
    });
    let discarded = save(&mut app);
    assert!(
        serde_json::to_value(discarded)
            .unwrap()
            .get("cleanup")
            .is_none()
    );
}

#[test]
fn changed_layout_cannot_apply_a_saved_review() {
    let mut root = project();
    root.add_library_clip_at("source", 1_000);
    let session = session(&root, vec![Audio::default()], "");
    reviewing(&mut root, session);
    let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
    let mut file = serde_json::to_value(root.project_snapshot()).unwrap();
    file["clips"][0]["offsetMillis"] = 2_000.into();
    // Moving is safe. Retiming the only clip requires a fresh scan.
    file["clips"][0]["speed"] = 2.0.into();
    root.replace_project(
        "lesson.scissors".into(),
        serde_json::from_value(file.clone()).unwrap(),
    )
    .unwrap();
    root.complete_clip_probes(&metadata);
    assert!(matches!(root.cleanup_view(), View::Changed));

    // An invalid optional review must not prevent opening the timeline or panic on render.
    file["cleanup"]["rules"]["threshold"] = 100.into();
    root.replace_project(
        "lesson.scissors".into(),
        serde_json::from_value(file).unwrap(),
    )
    .unwrap();
    assert!(root.review().is_none());
    assert_eq!(root.project.clips[0].offset_millis, 2_000);
}

#[test]
fn interrupted_scan_restores_whole_chunks_and_skips_finished_clips() {
    let dir = tempfile::tempdir().unwrap();
    let mut root = project();
    root.add_library_clip("source");
    root.add_library_clip("source");
    root.add_library_clip("source");
    let skipped = root.project.clips[1].id.clone();
    root.toggle_cleanup_clip(&skipped);
    let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
    let mut scan = scan::Checkpoint::new(main(&root), "مثلا".into(), true);
    let active = Arc::new(scan::Progress::new(scan::Status::new(true)));
    root.project.cleanup.stage = Stage::Scanning(active.clone());
    let chunk = |clip, samples, complete, text: &str| {
        serde_json::json!({
            "clip": clip, "samples": samples, "complete": complete,
            "words": [{"start": 2.0, "end": 2.5, "text": text}]
        })
        .to_string()
    };
    std::fs::write(
        dir.path().join("chunk-0.json"),
        chunk(0, 160_000, true, "مثلا"),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("chunk-1.json"),
        chunk(1, 80_000, false, "اول"),
    )
    .unwrap();
    scan.read_chunks(dir.path(), &mut 0, &Arc::downgrade(&active))
        .unwrap();
    let snapshot = root.project_snapshot();
    let file = serde_json::from_slice(&serde_json::to_vec(&snapshot).unwrap()).unwrap();
    root.replace_project("speech.scissors".into(), file)
        .unwrap();
    assert_eq!(root.project_snapshot(), snapshot);
    root.complete_clip_probes(&metadata);
    assert!(matches!(root.cleanup_view(), View::Paused));
    let Stage::Paused(scan) = &root.project.cleanup.stage else {
        panic!("expected a paused scan")
    };
    let mut resumed = scan.as_ref().clone();
    assert!(resumed.clips[0].complete);
    assert_eq!(resumed.clips[1].samples, 80_000);
    assert!(!resumed.clips[1].complete);
    assert_eq!(resumed.track.len(), 2);
    assert_eq!(resumed.track[1].id, root.project.clips[2].id);
    assert!(resumed.track[1].skip_gap);

    // A new worker starts numbering files at zero. Append only its new words.
    std::fs::write(
        dir.path().join("chunk-0.json"),
        chunk(1, 160_000, true, "دوم"),
    )
    .unwrap();
    resumed
        .read_chunks(dir.path(), &mut 0, &Arc::downgrade(&active))
        .unwrap();
    let report = scan::scan(&mut resumed, false, &Arc::downgrade(&active)).unwrap();
    assert!(report.transcribed);
    assert_eq!(report.notice, None);
    assert_eq!(report.audio[0].words[0].text, "مثلا");
    assert_eq!(report.audio[1].words.len(), 2);
    assert_eq!(report.audio[1].words[0].text, "اول");
    assert_eq!(report.audio[1].words[1].text, "دوم");
}

#[test]
#[ignore = "requires FFmpeg and local Whisper"]
fn whisper_resumes_at_the_next_chunk_without_repeating_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("speech.wav");
    assert!(
        std::process::Command::new(crate::runtime_binaries::ffmpeg_executable())
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=16000:cl=mono:d=183"
            ])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut root = project();
    root.add_library_clip("source");
    let mut track = main(&root);
    track[0].path = path.to_string_lossy().into_owned();
    track[0].ranges = vec![(0.0, 183.0)];
    track[0].length = 183_000;
    track[0].stream = Some(0);
    let mut scan = scan::Checkpoint::new(track, "مثلا".into(), true);
    let clip = Arc::make_mut(&mut scan.clips[0]);
    clip.samples = 180 * 16_000;
    clip.audio.words.push(word(1.0, 1.5, "مثلا"));
    let active = Arc::new(scan::Progress::new(scan::Status::new(true)));
    let report = scan::scan(&mut scan, false, &Arc::downgrade(&active)).unwrap();
    assert_eq!(report.notice, None);
    assert!(report.transcribed);
    assert_eq!(report.audio[0].words, [word(1.0, 1.5, "مثلا")]);
    assert!(scan.clips[0].complete);
    assert_eq!(scan.clips[0].samples, 183 * 16_000);
}

#[test]
fn the_word_field_holds_one_phrase_and_each_word_is_added_on_its_own() {
    let mut root = project();
    root.persian_fillers = "مثلا، درواقع".to_owned();

    // Typing stays in the field until a separator or Enter ends the word.
    assert_eq!(root.edit_filler_draft("اوکی"), "اوکی");
    assert_eq!(root.persian_fillers, "مثلا، درواقع");
    assert!(root.commit_filler_draft());
    assert_eq!(root.persian_fillers, "مثلا، درواقع، اوکی");
    assert_eq!(root.project.cleanup.word_draft, "");

    // A pasted list adds every word before its last separator and keeps the rest in the field.
    assert_eq!(root.edit_filler_draft("عه، اِ، به قول"), "به قول");
    assert_eq!(root.persian_fillers, "مثلا، درواقع، اوکی، عه، اِ");
    assert_eq!(root.project.cleanup.word_draft, "به قول");

    // Escape drops the field without adding it.
    assert!(root.clear_filler_draft());
    assert_eq!(root.project.cleanup.word_draft, "");
    assert!(!root.commit_filler_draft());

    // Blank words, and words the list already holds in any spelling, change nothing.
    for draft in ["  ", "،", "درواقع", "در واقع"] {
        root.project.cleanup.word_draft = draft.to_owned();
        assert!(!root.commit_filler_draft(), "added «{draft}»");
        assert_eq!(root.persian_fillers, "مثلا، درواقع، اوکی، عه، اِ");
    }
}

#[test]
fn removing_a_word_drops_its_suggestions_and_undo_brings_them_back() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.persian_fillers = "مثلا، اوکی".to_owned();
        root.add_library_clip("source");
        let audio = Audio {
            pauses: vec![(1.0, 2.0)],
            words: vec![word(3.0, 3.4, "مثلا"), word(4.0, 4.4, "اوکی")],
        };
        let session = session(root, vec![audio], &root.persian_fillers);
        reviewing(root, session);
        let groups = |root: &ScissorsRoot| {
            let rules = &root.project.cleanup.rules;
            let groups = root.review().unwrap().session.groups(rules);
            groups
                .iter()
                .map(|view| view.group.short_name())
                .collect::<Vec<_>>()
        };
        assert_eq!(groups(root), ["Pauses", "مثلا", "اوکی"]);
        root.stop_looking("مثلا", cx);
        assert_eq!(root.persian_fillers, "اوکی");
        assert_eq!(groups(root), ["Pauses", "اوکی"]);
        assert!(root.undo_cleanup(cx));
        assert_eq!(root.persian_fillers, "مثلا، اوکی");
        assert_eq!(groups(root), ["Pauses", "مثلا", "اوکی"]);

        // A new word is looked for in what was already heard.
        root.project.cleanup.word_draft = "خب".to_owned();
        assert!(root.add_filler_word(cx));
        assert!(
            root.project
                .cleanup
                .said
                .as_ref()
                .unwrap()
                .text
                .ends_with("is not in these clips")
        );
    });
}

#[test]
fn english_words_match_in_any_case() {
    let mut root = project();
    root.add_library_clip("source");
    let audio = Audio {
        pauses: Vec::new(),
        words: vec![
            word(1.0, 1.4, " So,"),
            word(2.0, 2.5, " YOU"),
            word(2.5, 2.9, " know"),
        ],
    };
    let items = suggestions(&main(&root), &[audio], &phrases("so, You know"));
    assert_eq!(items.len(), 2);
}

/// The film of the design: three pauses, five filler words and one short sound.
fn film() -> ScissorsRoot {
    let mut root = ScissorsRoot::new();
    root.add_scanned_film();
    root
}

fn group(root: &ScissorsRoot, name: &str) -> groups::GroupView {
    let rules = &root.project.cleanup.rules;
    let groups = root.review().unwrap().session.groups(rules);
    groups
        .into_iter()
        .find(|view| view.group.short_name() == name)
        .unwrap()
}

#[test]
fn a_group_is_decided_at_once_and_taken_back_at_once() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        let so = group(root, "So");
        assert_eq!((so.entries.len(), so.open), (2, 2));
        assert_eq!(so.status(), "Not decided");
        root.decide_group(&so, Fate::Remove, cx);
        let marked = group(root, "So");
        assert_eq!((marked.remove, marked.open), (2, 0));
        assert_eq!(marked.status(), "Marked");
        assert!((root.cleanup_length() - root.cleanup_draft_length() - marked.saves).abs() < 1e-6);

        // The same button again opens the group.
        root.decide_group(&marked, Fate::Remove, cx);
        assert_eq!(group(root, "So"), so);
        assert!(root.undo_cleanup(cx));
        assert_eq!(group(root, "So"), marked);
        assert!(root.undo_cleanup(cx));
        assert_eq!(group(root, "So"), so);
        assert!(!root.undo_cleanup(cx));
    });
}

#[test]
fn short_sounds_can_only_be_marked_after_listening() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        let sounds = group(root, "Sounds");
        assert!(sounds.held);
        root.decide_group(&sounds, Fate::Remove, cx);
        assert_eq!(group(root, "Sounds").open, 1);
        root.open_entry(sounds.entries[0], Some(Show::All), cx);
        root.decide_entry(Fate::Remove, cx);
        assert_eq!(group(root, "Sounds").open, 1);

        // Marking the clear ones leaves it out.
        root.mark_clear(cx);
        let review = root.review().unwrap();
        assert_eq!(review.screen, Screen::Draft);
        assert_eq!(review.session.joins(&root.project.cleanup.rules).len(), 8);
        assert_eq!(group(root, "Sounds").open, 1);

        root.open_entry(sounds.entries[0], Some(Show::All), cx);
        root.play_entry(false, cx);
        assert!(!group(root, "Sounds").held);
        root.decide_entry(Fate::Remove, cx);
        assert_eq!(group(root, "Sounds").remove, 1);
        assert!(root.review().unwrap().finished);
    });
}

#[test]
fn the_review_takes_pauses_then_short_sounds_then_filler_words() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        let rules = root.project.cleanup.rules.clone();
        let step = |root: &ScissorsRoot| root.review().unwrap().step();
        let queue = |root: &ScissorsRoot| {
            let review = root.review().unwrap();
            let queue = review.queued(&rules);
            assert!(
                queue
                    .iter()
                    .all(|&index| review.session.entries[index].step() == review.step())
            );
            queue.len()
        };
        root.review_group(Group::Pauses, cx);
        assert_eq!((step(root), queue(root)), (Step::Pauses, 3));
        root.set_cleanup_show(Show::Open, cx);
        assert_eq!(queue(root), 3);
        for _ in 0..3 {
            assert!(!root.review().unwrap().finished);
            root.decide_entry(Fate::Keep, cx);
        }
        assert!(root.review().unwrap().finished);

        // Undecided marks of the other types stay out of the way until their turn.
        let marks = |root: &ScissorsRoot| {
            let review = root.review().unwrap();
            (0..review.session.entries.len())
                .filter(|&index| review.marks(index, &rules))
                .count()
        };
        assert_eq!(marks(root), 3);
        root.go_to_step(Step::Sounds, cx);
        assert_eq!((step(root), marks(root)), (Step::Sounds, 1));

        // One word follows another, and the summary waits until all of them are decided.
        root.review_group(Group::Word("so".to_owned()), cx);
        assert_eq!((step(root), queue(root)), (Step::Words, 2));
        for left in (0..5).rev() {
            root.decide_entry(Fate::Remove, cx);
            assert_eq!(step(root), Step::Words);
            assert_eq!(root.review().unwrap().finished, left == 0);
        }
        // Taking the last decision back returns to its word.
        assert!(root.undo_cleanup(cx));
        assert_eq!(queue(root), 1);
        assert!(!root.review().unwrap().finished);
    });
}

#[test]
fn removing_all_on_the_timeline_takes_one_type_and_goes_on() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        root.close_cleanup(false, cx);
        let before = main(root);
        let current = root.review().unwrap().current;
        root.project.tracks[0].locked = true;
        root.remove_all_suggestions(cx);
        assert!(
            root.project
                .error
                .as_deref()
                .unwrap()
                .contains("V1 is locked")
        );
        assert_eq!(main(root), before);
        assert_eq!(root.review().unwrap().current, current);
        assert_eq!(root.review().unwrap().step(), Step::Pauses);
        root.project.tracks[0].locked = false;
        root.remove_all_suggestions(cx);
        assert_eq!(root.project.error, None);
        let cut = main(root);
        assert_ne!(cut, before);
        // The review stays, with the short sound next and every filler word still open.
        assert_eq!(root.review().unwrap().step(), Step::Sounds);
        assert_eq!(group(root, "So").open, 2);
        assert!(root.undo_timeline_edit());
        assert_eq!(main(root), before);
        assert_eq!(group(root, "Pauses").remove, 3);
        assert!(root.redo_timeline_edit());

        // Once nothing else is left, the review ends with the cuts.
        root.decide_entry(Fate::Keep, cx);
        assert_eq!(root.review().unwrap().step(), Step::Words);
        root.remove_all_suggestions(cx);
        assert_eq!(root.project.error, None);
        assert!(root.review().is_none());
    });
}

#[test]
fn putting_a_join_back_keeps_its_suggestions() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        root.mark_clear(cx);
        let rules = root.project.cleanup.rules.clone();
        let joins = |root: &ScissorsRoot| root.review().unwrap().session.joins(&rules);
        root.select_join(7, cx);
        let last = joins(root)[7].clone();
        root.put_back(&last.entries, cx);
        assert_eq!(joins(root).len(), 7);
        let review = root.review().unwrap();
        assert_eq!(review.join, 6);
        assert_eq!(review.session.fate(last.entries[0], &rules), Fate::Keep);
        assert!(root.undo_cleanup(cx));
        assert_eq!(joins(root).len(), 8);
        assert_eq!(root.review().unwrap().join, 7);
    });
}

#[test]
fn touching_cuts_share_a_join_and_the_draft_reads_across_it() {
    let mut root = project();
    root.add_library_clip("source");
    let audio = Audio {
        pauses: vec![(1.0, 2.0)],
        words: vec![
            word(0.5, 1.0, "پس"),
            word(2.0, 2.4, "خب"),
            word(2.4, 2.8, "مثلا"),
            word(2.8, 3.2, "این"),
        ],
    };
    let mut session = session(&root, vec![audio], "خب، مثلا");
    let rules = Rules::default();
    mark(&mut session, 1, Fate::Remove);
    mark(&mut session, 2, Fate::Remove);
    let joins = session.joins(&rules);
    assert_eq!(joins.len(), 1);
    assert_eq!(joins[0].entries, [1, 2]);
    assert_range((joins[0].start, joins[0].end), (2.0, 2.8));
    let around = session.around(1, 2);
    assert_eq!(around.before, ["پس"]);
    assert_eq!(around.inside, "خب");
    assert_eq!(around.after, ["مثلا", "این"]);
    let skips = session.removed(&rules);
    let (line, now) = session.line_at(3.0, &skips).unwrap();
    assert_eq!(line, ["پس", "این"]);
    assert_eq!(now, Some(1));
}

#[test]
fn a_new_scan_keeps_what_was_kept_and_an_edited_clip_waits_to_be_checked() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        let rules = root.project.cleanup.rules.clone();
        let so = group(root, "So");
        root.decide_group(&so, Fate::Keep, cx);
        let review = root.review().unwrap();
        let kept = review.session.kept();
        assert_eq!(kept.len(), 2);
        let mut again = Session::new(
            review.session.scanned.clips.clone(),
            review.session.scanned_audio.clone(),
            true,
            &review.session.vocabulary,
        );
        again.keep_again(&kept);
        assert_eq!(again.count(&rules, Fate::Keep), 2);

        // Playing Open water slower hides what was found in it, and nothing else.
        let id = root.project.clips[3].id.clone();
        root.set_project_clip_speed(&id, 0.5);
        let session = &root.review().unwrap().session;
        assert_eq!(session.changed.len(), 1);
        assert_eq!(session.changed[0].id, id);
        assert_eq!(session.shown(Show::All, None, &rules).len(), 6);
        assert_eq!(session.count(&rules, Fate::Keep), 1);

        // Checked again, the clip's own suggestions return beside the old decisions.
        let mut checked = Session::new(
            session.layout.clone(),
            session
                .layout
                .iter()
                .map(|clip| {
                    let at = session.track.iter().position(|it| it.id == clip.id);
                    at.map_or_else(Audio::default, |at| session.audio[at].clone())
                })
                .collect::<Vec<_>>(),
            true,
            &session.vocabulary,
        );
        session.carry_into(&mut checked);
        assert_eq!(checked.count(&rules, Fate::Keep), 1);
        assert!(checked.changed.is_empty());

        root.set_project_clip_speed(&id, 1.0);
        let session = &root.review().unwrap().session;
        assert!(session.changed.is_empty());
        assert_eq!(session.count(&rules, Fate::Keep), 2);
    });
}

#[test]
fn setup_says_what_a_scan_still_needs() {
    let mut root = project();
    root.add_library_clip("source");
    root.persian_fillers = "مثلا".to_owned();
    root.project.cleanup.models = run::Models::Known(false);
    assert_eq!(
        root.cleanup_blocked(),
        Some("Filler words need the speech model")
    );
    // Pauses alone work without it, and so do filler words with an empty list.
    root.project.cleanup.rules.fillers = false;
    assert_eq!(root.cleanup_blocked(), None);
    root.project.cleanup.rules.pauses = false;
    assert_eq!(
        root.cleanup_blocked(),
        Some("Choose pauses, filler words or both")
    );
    root.project.cleanup.rules.fillers = true;
    root.project.cleanup.models = run::Models::Known(true);
    assert_eq!(root.cleanup_blocked(), None);
    root.persian_fillers.clear();
    assert_eq!(root.cleanup_blocked(), Some("Add a word to look for"));
    root.project.cleanup.word_draft = "خب".to_owned();
    assert_eq!(root.cleanup_blocked(), None);
    root.project.cleanup.selection = Some(HashSet::new());
    assert_eq!(root.cleanup_blocked(), Some("Choose at least one clip"));
}

#[test]
fn the_menu_card_goes_on_where_the_review_stopped() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| film());
    root.update(&mut app, |root, cx| {
        root.close_cleanup(false, cx);
        let card = root.saved_cleanup().unwrap();
        assert_eq!(card.heading, "Scan finished");
        assert_eq!(card.title, "9 suggestions");
        let so = group(root, "So");
        root.decide_group(&so, Fate::Remove, cx);
        assert_eq!(root.saved_cleanup().unwrap().heading, "Resume review");
        root.resume_cleanup(cx);
        let review = root.review().unwrap();
        assert!(root.project.cleanup.open && review.welcome);
        assert_eq!(review.screen, Screen::Review);
        let rules = &root.project.cleanup.rules;
        assert_eq!(
            review.session.fate(review.current.unwrap(), rules),
            Fate::Open
        );
        for name in ["Pauses", "Um", "Basically", "Like", "Sounds"] {
            let view = group(root, name);
            root.decide_group(&view, Fate::Keep, cx);
        }
        root.close_cleanup(false, cx);
        root.resume_cleanup(cx);
        assert_eq!(root.review().unwrap().screen, Screen::Draft);
    });
}

#[test]
fn projects_from_before_groups_open_with_their_decisions() {
    let mut root = project();
    root.add_library_clip_at("source", 1_000);
    let audio = Audio {
        pauses: vec![(1.0, 2.0)],
        words: vec![word(3.0, 3.4, "مثلا")],
    };
    let mut session = session(&root, vec![audio], "مثلا");
    mark(&mut session, 1, Fate::Keep);
    reviewing(&mut root, session);
    let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
    let mut file = serde_json::to_value(root.project_snapshot()).unwrap();
    assert!(
        file["cleanup"]
            .as_object_mut()
            .unwrap()
            .remove("origins")
            .is_some()
    );
    let rules = file["cleanup"]["rules"].as_object_mut().unwrap();
    rules.insert("offWords".into(), serde_json::json!(["مثلا"]));
    let review = file["cleanup"]["stage"]["review"].as_object_mut().unwrap();
    assert!(review.remove("place").is_some());
    review.insert("show".into(), "kept".into());
    review.insert("auto".into(), true.into());
    root.replace_project(
        "lesson.scissors".into(),
        serde_json::from_value(file).unwrap(),
    )
    .unwrap();
    root.complete_clip_probes(&metadata);
    let review = root.review().unwrap();
    let rules = &root.project.cleanup.rules;
    assert_eq!((review.screen, review.show), (Screen::Groups, Show::All));
    assert_eq!(review.session.fate(1, rules), Fate::Keep);
    let migrated = serde_json::to_value(root.project_snapshot()).unwrap();
    assert_eq!(migrated["cleanup"]["origins"], serde_json::json!([[0, 0]]));
    // What the old version removed by default now waits for a decision.
    assert_eq!(review.session.fate(2, rules), Fate::Open);
}

#[test]
fn the_screens_lead_from_the_scan_to_the_cuts_and_back() {
    let mut app = gpui::TestAppContext::single();
    let (screen, cx) = app.add_window_view(|_, cx| CleanupScreen(cx.new(|_| film())));
    let root = screen.read_with(cx, |screen, _| screen.0.clone());
    cx.simulate_resize(gpui::size(px(1440.0), px(900.0)));
    let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("Missing {selector}"));
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    let at = |cx: &gpui::VisualTestContext, wanted: Screen| {
        root.read_with(cx, |root, _| {
            assert_eq!(root.review().unwrap().screen, wanted);
        });
    };
    click(cx, "cleanup-choose");
    at(cx, Screen::Groups);
    click(cx, "cleanup-next-group");
    at(cx, Screen::Review);
    click(cx, "cleanup-remove");
    click(cx, "cleanup-keep");
    click(cx, "cleanup-keep");
    root.read_with(cx, |root, _| {
        let pauses = group(root, "Pauses");
        assert_eq!((pauses.remove, pauses.keep), (1, 2));
        assert!(root.review().unwrap().finished);
    });
    click(cx, "cleanup-next-group");
    root.read_with(cx, |root, _| {
        let review = root.review().unwrap();
        assert_eq!(review.queue, Some(Group::Sounds));
        assert!(!review.finished);
    });
    click(cx, "cleanup-tabs-segment-1");
    at(cx, Screen::Transcript);
    click(cx, "cleanup-to-draft");
    at(cx, Screen::Draft);
    let clips = root.read_with(cx, |root, _| root.project.clips.len());
    click(cx, "cleanup-apply");
    root.read_with(cx, |root, _| {
        assert!(root.review().unwrap().confirming);
        assert_eq!(root.project.clips.len(), clips);
    });
    click(cx, "cleanup-go-back");
    root.read_with(cx, |root, _| assert!(!root.review().unwrap().confirming));
    click(cx, "cleanup-apply");
    click(cx, "cleanup-apply-now");
    root.read_with(cx, |root, _| {
        assert!(root.review().is_none() && !root.project.cleanup.open);
        assert_eq!(root.project.clips.len(), clips + 1);
        assert_eq!(root.project.cleanup.applied.as_ref().unwrap().cuts, 1);
    });
}

#[test]
fn a_new_copy_of_a_recording_does_not_inherit_the_original_decision() {
    let mut root = project();
    root.add_library_clip("source");
    let audio = Audio {
        pauses: vec![(1.0, 2.0)],
        words: vec![],
    };
    let scan = session(&root, vec![audio.clone()], "");
    reviewing(&mut root, scan);
    root.add_library_clip("source");
    mark(&mut root.review_mut().unwrap().session, 0, Fate::Keep);
    let review = &root.review().unwrap().session;
    assert_eq!(review.count(&Rules::default(), Fate::Keep), 1);
    assert_eq!(review.changed, [main(&root)[1].clone()]);
    let mut checked = session(&root, vec![audio.clone(), audio], "");
    review.carry_into(&mut checked);
    assert_eq!(checked.fate(0, &Rules::default()), Fate::Keep);
    assert_eq!(checked.fate(1, &Rules::default()), Fate::Open);

    let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
    let snapshot = root.project_snapshot();
    root.replace_project("copies.scissors".into(), snapshot.clone())
        .unwrap();
    root.complete_clip_probes(&metadata);
    assert_eq!(root.project_snapshot(), snapshot);
    let review = &root.review().unwrap().session;
    let track = main(&root);
    assert_eq!(review.changed, [track[1].clone()]);
    assert_eq!(review.count(&Rules::default(), Fate::Keep), 1);

    // Replacing the scanned clip with its identical copy cannot transfer the decision.
    let kept = review.kept();
    assert!(root.remove_project_clip(&track[0].id));
    assert!(root.cleanup_stale());
    let mut replacement = session(
        &root,
        vec![Audio {
            pauses: vec![(1.0, 2.0)],
            words: vec![],
        }],
        "",
    );
    replacement.keep_again(&kept);
    assert_eq!(replacement.count(&Rules::default(), Fate::Keep), 0);
    assert!(root.undo_timeline_edit());
    assert_eq!(root.review().unwrap().session.changed, [track[1].clone()]);
}

#[test]
fn overlapping_and_adjoining_cuts_remove_the_union_once_in_any_order() {
    let mut root = project();
    root.add_library_clip("source");
    let before = root.project_snapshot();
    let cuts =
        [(3.0, 5.0), (1.0, 4.0), (2.0, 3.0), (5.0, 6.0)].map(|(start, end)| model::Suggestion {
            clip: root.project.clips[0].id.clone(),
            finding: Finding::Audio {
                start,
                end,
                kind: AudioKind::Pause,
            },
        });
    root.timeline_editor()
        .apply_reviewed_cuts(&cuts, timeline_edit::Review::Speech)
        .unwrap();
    let clips = main(&root);
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[0].ranges, [(0.0, 1.0)]);
    assert_eq!(clips[1].ranges, [(6.0, 10.0)]);
    assert_eq!(clips[1].offset, 1_000);
    assert!(root.undo_timeline_edit());
    assert_eq!(root.project_snapshot(), before);
}

#[test]
fn a_refused_second_suggestion_leaves_the_review_and_timeline_intact() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip("source");
        root.project.cleanup.selection = Some([root.project.clips[0].id.clone()].into());
        let audio = Audio {
            words: vec![word(1.0, 2.0, "خب"), word(9.0, 9.99, "خب")],
            ..Audio::default()
        };
        let mut session = session(root, vec![audio], "خب");
        mark(&mut session, 0, Fate::Remove);
        mark(&mut session, 1, Fate::Remove);
        let decisions = session.decisions();
        reviewing(root, session);
        root.review_mut().unwrap().confirming = true;
        let current = root.review().unwrap().current;
        let before = root.project_snapshot();
        let selection = root.project.cleanup.selection.clone();
        let selected = root.file_queue.selected_file_id().map(str::to_owned);
        let history = root.project.history.clone();
        let sequence = root.next_file_sequence;
        root.apply_cleanup(cx);
        assert_eq!(
            root.project.cleanup.cut_error.as_deref(),
            Some("The cut at 00:00:09.000 would leave less than 50 ms of footage.")
        );
        assert!(root.project.cleanup.open);
        assert!(!root.review().unwrap().confirming);
        assert_eq!(root.review().unwrap().current, current);
        assert_eq!(root.review().unwrap().session.decisions(), decisions);
        assert_eq!(root.project_snapshot(), before);
        assert_eq!(root.project.cleanup.selection, selection);
        assert_eq!(root.file_queue.selected_file_id(), selected.as_deref());
        assert_eq!(root.next_file_sequence, sequence);
        assert_eq!(root.project.history.revision, history.revision);
        assert!(root.project.history.undo == history.undo);
        assert!(root.project.history.redo == history.redo);
    });
}

#[test]
fn applying_speech_cuts_explains_why_the_editor_is_busy() {
    let mut app = gpui::TestAppContext::single();
    let root = app.new(|_| project());
    root.update(&mut app, |root, cx| {
        root.add_library_clip_at("source", 1_000);
        let mut session = session(root, vec![Audio::default()], "");
        mark(&mut session, 0, Fate::Remove);
        reviewing(root, session);
        let revision = root.project.history.revision;
        root.is_processing = true;
        root.apply_cleanup(cx);
        assert_eq!(
            root.project.cleanup.cut_error.as_deref(),
            Some("Wait for processing to finish before applying cuts.")
        );
        root.is_processing = false;
        root.export_ui.open = true;
        root.apply_cleanup(cx);
        assert_eq!(
            root.project.cleanup.cut_error.as_deref(),
            Some("Close the export dialog to apply cuts.")
        );
        root.export_ui.open = false;
        root.source_metadata.remove(&root.project.clips[0].id);
        root.apply_cleanup(cx);
        assert_eq!(
            root.project.cleanup.cut_error.as_deref(),
            Some("Media on V1 is still loading.")
        );
        assert!(root.project.cleanup.open);
        assert_eq!(root.project.history.revision, revision);
        assert_eq!(root.project.clips[0].offset_millis, 1_000);
    });
}

#[test]
fn the_selected_suggestion_follows_every_update_of_one_drag() {
    use crate::app::timeline_edit::{EditGesture, TimelineEdit};
    let mut root = project();
    root.add_library_clip_at("source", 0);
    let id = root.project.clips[0].id.clone();
    let audio = Audio {
        pauses: vec![(2.0, 3.0)],
        ..Audio::default()
    };
    let mut scan = session(&root, vec![audio], "");
    mark(&mut scan, 0, Fate::Keep);
    reviewing(&mut root, scan);
    let key = root.review().unwrap().current_key();
    let (from, to) = root.review().unwrap().session.entries[0].range;
    let check = |root: &ScissorsRoot, offset: f64| {
        let review = root.review().unwrap();
        assert_eq!(review.current_key(), key);
        let index = review.current.unwrap();
        assert_range(
            review.session.entries[index].range,
            (from + offset, to + offset),
        );
        assert_eq!(
            review.session.fate(index, &root.project.cleanup.rules),
            Fate::Keep
        );
    };
    let drag = EditGesture::default();
    let move_to = |root: &mut ScissorsRoot, offset| {
        assert!(
            root.timeline_editor()
                .gesture(&drag, TimelineEdit::Move { id: &id, offset })
        );
    };
    move_to(&mut root, 1_000);
    check(&root, 1.0);
    let revision = root.project.history.revision;
    move_to(&mut root, 2_000);
    assert_eq!(root.project.history.revision, revision);
    check(&root, 2.0);
    assert!(root.undo_timeline_edit());
    check(&root, 0.0);
    assert!(root.redo_timeline_edit());
    check(&root, 2.0);
}

#[test]
fn a_review_includes_queued_settings_and_ignores_unrelated_edits() {
    let mut root = project();
    root.add_library_clip_at("source", 0);
    root.add_library_clip_at("source", 12_000);
    let scan = session(&root, vec![Audio::default(), Audio::default()], "");
    reviewing(&mut root, scan);
    root.project.cleanup.open = false;
    assert!(root.select_all_project_clips());
    assert!(root.update_clip_selection_settings(|config| {
        config.end_time = Some(format_time(8.0));
        true
    }));
    // A shortcut can run before the next frame processes secondary clips.
    let layout = &root.review().unwrap().session.layout;
    assert_eq!(layout.len(), 2);
    assert!(layout.iter().all(|clip| clip.length == 8_000));
    let before = root.review().unwrap().session.audio.clone();
    assert!(root.add_project_track(project_tracks::TrackKind::Video));
    assert!(root.add_library_clip_on_track("source", 4_000, 2));
    assert!(matches!(root.cleanup_view(), View::Ready(_)));
    assert!(Arc::ptr_eq(&before, &root.review().unwrap().session.audio));
}

#[test]
fn removals_touching_across_an_existing_cut_share_one_seam() {
    let mut root = project();
    root.add_library_clip("source");
    root.update_selected_config(|config| {
        config.cut_segments.push(crate::settings::CutSegment {
            start_time: format_time(4.0),
            end_time: format_time(6.0),
        });
        true
    });
    let items = [(1.0, 4.0), (6.0, 10.0)].map(|(start, end)| model::Suggestion {
        clip: root.project.clips[0].id.clone(),
        finding: Finding::Audio {
            start,
            end,
            kind: AudioKind::Pause,
        },
    });
    root.timeline_editor()
        .apply_reviewed_cuts(&items, timeline_edit::Review::Speech)
        .unwrap();
    let clips = main(&root);
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].ranges, [(0.0, 1.0)]);
}

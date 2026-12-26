use super::*;
use crate::LivestreamFixture;
use gpui::{Modifiers, TestAppContext, VisualTestContext};

/// Shows a livestream like the window does: full screen, or the timeline with its menu.
struct Shown {
    root: Entity<ScissorsRoot>,
    focus: FocusHandle,
}

impl Render for Shown {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        self.root.update(cx, |root, cx| {
            let content = if root.project.livestream.open {
                root.render_livestream(window, cx).into_any_element()
            } else {
                let state = root.project_render_state(cx).unwrap();
                let seek = root.ensure_focus(
                    ScissorsFocusKey::Control(hotkeys::PREVIEW_SEEK_FOCUS_ID.to_string()),
                    true,
                    cx,
                );
                project_timeline::project_timeline(&state.timeline, &seek, window, cx)
                    .into_any_element()
            };
            div()
                .size_full()
                .track_focus(&focus)
                .child(content)
                .on_key_down(cx.listener(move |root, event, window, cx| {
                    root.handle_preview_shortcut(event, &focus, window, cx);
                }))
        })
    }
}

fn show(
    app: &mut TestAppContext,
    stage: LivestreamFixture,
) -> (Entity<ScissorsRoot>, &mut VisualTestContext) {
    app.update(|cx| init_app(cx, "Scissors"));
    let (view, cx) = app.add_window_view(|window, cx| {
        window.activate_window();
        let root = cx.new(|_| {
            let mut root = ScissorsRoot::new();
            root.apply_visual_fixture(Some(VisualFixture::Livestream(stage)));
            // UI tests feed rechecks scripted local answers.
            if !root.project.livestream.unfinished() {
                root.project.livestream.ended = Ended::Paused;
            }
            root
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.on_focus_lost(window, |view: &mut Shown, window, cx| {
            view.focus.focus(window, cx);
        })
        .detach();
        Shown { root, focus }
    });
    cx.simulate_resize(size(px(1440.0), px(900.0)));
    let root = view.read_with(cx, |view, _| view.root.clone());
    (root, cx)
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    cx.update(|window, cx| window.draw(cx).clear());
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("Missing {selector}"));
    cx.simulate_click(bounds.center(), Modifiers::default());
    cx.run_until_parked();
}

fn read<T>(
    root: &Entity<ScissorsRoot>,
    cx: &VisualTestContext,
    read: impl FnOnce(&Livestream) -> T,
) -> T {
    root.read_with(cx, |root, _| read(&root.project.livestream))
}

#[test]
fn progress_labels_show_whole_unsigned_percentages() {
    assert_eq!(format!("{}%", progress_percent(-0.0)), "0%");
    assert_eq!(progress_percent(0.009), 0);
    assert_eq!(progress_percent(0.529), 52);
    assert_eq!(progress_percent(1.0), 100);
}

#[test]
fn every_screen_draws() {
    for (name, stage) in LivestreamFixture::ALL {
        let mut app = TestAppContext::single();
        let (_, cx) = show(&mut app, stage);
        cx.update(|window, cx| window.draw(cx).clear());
        let open = !matches!(stage, LivestreamFixture::Menu | LivestreamFixture::Return);
        let selector = if open {
            "livestream-back"
        } else {
            "timeline-cleanup"
        };
        assert!(cx.debug_bounds(selector).is_some(), "{name}");
    }
}

#[test]
fn the_assistant_menu_starts_resumes_and_lists() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Return);
    click(cx, "timeline-cleanup");
    click(cx, "timeline-assistant-resume");
    read(&root, cx, |livestream| {
        assert!(livestream.open && livestream.welcome);
        assert_eq!(livestream.screen(), Screen::Review);
        assert_eq!(livestream.place.cut, Some(10));
    });
    click(cx, "livestream-got-it");
    assert!(!read(&root, cx, |livestream| livestream.welcome));
    click(cx, "livestream-back");
    click(cx, "timeline-cleanup");
    click(cx, "timeline-assistant-sections");
    assert_eq!(read(&root, cx, Livestream::screen), Screen::Sections);
    click(cx, "livestream-back");
    click(cx, "timeline-cleanup");
    click(cx, "timeline-assistant-livestream");
    // The saved review stays until a new scan starts.
    read(&root, cx, |livestream| {
        assert_eq!(livestream.screen(), Screen::Setup);
        assert!(livestream.job.is_some());
    });
}

#[test]
fn a_section_is_reviewed_with_the_keyboard_and_undone() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Review);
    let draft = |root: &Entity<ScissorsRoot>, cx: &mut VisualTestContext| {
        length(read(root, cx, |it| it.edit().unwrap().draft_length()))
    };
    assert_eq!(draft(&root, cx), "2:28:40");
    cx.simulate_keystrokes("r");
    assert_eq!(draft(&root, cx), "2:26:24");
    assert_eq!(read(&root, cx, |it| it.place.cut), Some(10));
    click(cx, "livestream-said-action");
    assert_eq!(draft(&root, cx), "2:28:40");
    assert_eq!(read(&root, cx, |it| it.place.cut), Some(9));
    // The fourth suggestion waits for a word, so it can't be removed yet.
    click(cx, "livestream-cut-10");
    cx.simulate_keystrokes("r");
    let decision = |it: &Livestream| it.cut().unwrap().decision;
    assert_eq!(read(&root, cx, decision), None);
    click(cx, "livestream-check-word");
    click(cx, "livestream-use");
    assert_eq!(read(&root, cx, |it| it.edit().unwrap().words_left()), 0);
    root.update(cx, |root, _| {
        let live = &mut root.project.livestream;
        assert!(live.edit().unwrap().cut(11).unwrap().checking);
        scan::tests::finish_checks(live);
    });
    click(cx, "livestream-tabs-segment-1");
    click(cx, "livestream-review");
    for key in ["k", "k", "r", "r", "r"] {
        cx.simulate_keystrokes(key);
    }
    read(&root, cx, |livestream| {
        assert!(livestream.finished);
        let views = livestream.edit().unwrap().views();
        assert_eq!(views[3].progress, model::Progress::Done);
    });
    click(cx, "livestream-next-section");
    assert_eq!(read(&root, cx, |it| it.place.section), 5);
}

#[test]
fn the_edges_of_a_cut_move_by_seconds_and_reset() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Review);
    click(cx, "livestream-start-later");
    click(cx, "livestream-end-earlier");
    let range = |it: &Livestream| it.cut().unwrap().range();
    assert_eq!(read(&root, cx, range), (3132.0, 3266.0));
    click(cx, "livestream-reset-edges");
    assert_eq!(read(&root, cx, range), (3131.0, 3267.0));
}

#[test]
fn review_plays_from_the_scrubbed_time_inside_a_cut() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Review);
    click(cx, "livestream-ruler");
    let time = root.read_with(cx, |root, _| root.livestream_time());
    assert!((3131.0..3267.0).contains(&time));
    click(cx, "livestream-play-from-here");
    root.read_with(cx, |root, _| {
        assert_eq!(
            root.preview_ui.review.livestream(),
            Some(Play::FromPlayhead)
        );
        assert!((root.livestream_time() - time).abs() < 0.001);
    });
    click(cx, "livestream-play-from-here");
    assert!(
        !root.read_with(cx, |root, _| root.preview_ui.review.livestream()
            == Some(Play::FromPlayhead))
    );
    click(cx, "livestream-ruler");
    cx.simulate_keystrokes("space");
    assert!(
        root.read_with(cx, |root, _| root.preview_ui.review.livestream()
            == Some(Play::FromPlayhead))
    );
}

#[test]
fn a_reviewed_section_plays_from_its_start_with_removals_skipped() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Finished);
    click(cx, "livestream-play-all");
    root.update(cx, |root, cx| {
        assert!((root.livestream_time() - 2840.0).abs() < 0.001);
        let advance = |root: &mut ScissorsRoot, cx: &Context<ScissorsRoot>| {
            let playing = root.preview_ui.review.active().unwrap();
            root.sync_project_playback_media(MediaSnapshot {
                current_time: playing.stop,
                duration: root.project_duration(),
                paused: false,
            });
            root.check_review_preview(cx);
        };
        // The suggestion saved for later stays in the opening span.
        let playing = root.preview_ui.review.active().unwrap();
        assert_eq!(
            root.preview_ui.review.livestream(),
            Some(Play::EditedSection)
        );
        assert!((playing.stop - 3131.0).abs() < 0.001);
        advance(root, cx);
        assert!((root.livestream_time() - 3267.0).abs() < 0.001);
        let last_spans = root.preview_ui.review.active().unwrap().remaining.len() + 1;
        for _ in 0..last_spans {
            let playing = root.preview_ui.review.active().unwrap();
            assert!(playing.stop <= 4760.001);
            advance(root, cx);
        }
        assert!(root.preview_ui.review.livestream().is_none());
        assert!((root.livestream_time() - 4760.0).abs() < 0.001);
        assert!(!root.preview_ui.playback.is_playing());
    });
    click(cx, "livestream-all-sections");
    click(cx, "livestream-play-section");
    assert!(
        root.read_with(cx, |root, _| root.preview_ui.review.livestream()
            == Some(Play::EditedSection))
    );
}

#[test]
fn a_spelling_and_a_section_name_are_typed() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Words);
    click(cx, "livestream-edit");
    cx.simulate_keystrokes("end backspace enter");
    root.read_with(cx, |root, _| {
        let edit = root.project.livestream.edit().unwrap();
        assert_eq!(edit.terms[0].answer, Some(Answer::Edit("useEffec".into())));
        assert!(root.technical_terms.contains(&"useEffec".to_owned()));
        assert_eq!(root.project.livestream.place.term, Some(2));
        assert!(!root.project.livestream.skip_remember);
    });
    click(cx, "livestream-to-sections");
    click(cx, "livestream-section-1");
    click(cx, "livestream-rename");
    cx.simulate_keystrokes("p l a n enter");
    let title = |it: &Livestream| it.edit().unwrap().sections[1].title.clone();
    assert_eq!(read(&root, cx, title), "plan");
    click(cx, "livestream-merge");
    assert_eq!(read(&root, cx, |it| it.edit().unwrap().sections.len()), 6);
    click(cx, "livestream-said-action");
    assert_eq!(read(&root, cx, |it| it.edit().unwrap().sections.len()), 7);
}

#[test]
fn applying_the_draft_is_one_undoable_edit() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    click(cx, "livestream-fade");
    click(cx, "livestream-apply-now");
    root.update(cx, |root, _| {
        assert!(!root.project.livestream.open);
        assert_eq!(length(root.project_duration()), "49:00");
        let faded = root
            .project
            .clips
            .iter()
            .filter(|clip| clip.fades != (0, 0))
            .count();
        assert!(faded >= 6, "{faded}");
        // The applied cuts don't count as changes, and nothing is left to apply.
        assert!(root.project.livestream.changed().is_empty());
        assert!(root.livestream_cuts_left().is_empty());
        assert!(root.undo_timeline_edit());
        assert_eq!(length(root.project_duration()), "3:00:00");
        assert!(!root.undo_timeline_edit());
        assert_eq!(root.livestream_cuts_left().len(), 24);
    });
}

#[test]
fn a_livestream_survives_saving() {
    let mut root = ScissorsRoot::new();
    root.apply_livestream_fixture(LivestreamFixture::Resumed);
    let livestream = &root.project.livestream;
    let saved = livestream.saved(root.project.clips.iter()).unwrap();
    let text = serde_json::to_string(&saved).unwrap();
    let read: SavedLivestream = serde_json::from_str(&text).unwrap();
    assert_eq!(read, saved);
}

#[test]
fn review_probe_deferred_term() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Review);
    click(cx, "livestream-cut-10");
    read(&root, cx, |it| {
        assert_eq!(
            it.edit().unwrap().state(it.cut().unwrap()),
            model::State::Held
        );
    });
    cx.simulate_keystrokes("l");
    click(cx, "livestream-cut-10");
    cx.simulate_keystrokes("r");
    read(&root, cx, |it| {
        let edit = it.edit().unwrap();
        assert_eq!(edit.words_left(), 1);
        assert_ne!(edit.cut(11).unwrap().decision, Some(Decision::Remove));
    });
}

fn example_clip(id: &str, from: f64, to: f64, offset: u64) -> MainClip {
    MainClip {
        id: id.into(),
        path: "x.mkv".into(),
        stream: Some(1),
        offset,
        skip_gap: false,
        length: crate::numeric::rounded_f64_to_u64((to - from) * 1000.0),
        speed: 1.0,
        ranges: vec![(from, to)],
    }
}
#[test]
fn review_probe_scope() {
    let scanned = Layout::new(vec![example_clip("a", 0., 60., 0)]);
    let track = [
        example_clip("a", 0., 60., 0),
        example_clip("b", 60., 120., 60000),
    ];
    let timeline = Timeline {
        scanned: &scanned,
        track: &track,
    };
    assert_eq!(timeline.clips(), HashSet::from(["a".to_owned()]));
}
#[test]
fn review_probe_wrong_copy() {
    let scanned = Layout::new(vec![example_clip("a", 0., 60., 0)]);
    let track = [example_clip("b", 0., 60., 0)];
    let timeline = Timeline {
        scanned: &scanned,
        track: &track,
    };
    assert_eq!(timeline.cuts(10., 20.), vec![]);
}
#[test]
fn review_probe_evidence_lost() {
    let mut root = ScissorsRoot::new();
    root.apply_livestream_fixture(LivestreamFixture::Draft);
    let edit = root.project.livestream.edit().unwrap();
    let cut = edit
        .cuts
        .iter()
        .find(|cut| (cut.start - 5895.0).abs() < 1e-6)
        .unwrap();
    let need = cut.need.as_ref().unwrap();
    let gone = [(need.start, need.end)];
    let remapped = edit.without(&gone, &gone);
    let cut = remapped.cut(cut.id).unwrap();
    assert!(
        remapped.loose(cut) || cut.decision != Some(Decision::Remove),
        "{cut:?}"
    );
}
#[test]
fn review_probe_whole_clip_cut() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    root.update(cx, |root, _| {
        let edit = root.project.livestream.edit_mut().unwrap();
        edit.cuts.truncate(1);
        edit.cuts[0].start = 0.0;
        edit.cuts[0].end = 5530.0;
        root.project.livestream.speed = None;
    });
    click(cx, "livestream-apply-now");
    root.read_with(cx, |root, _| {
        assert!(
            (root.project_duration() - 5270.0).abs() < 1e-6,
            "{:?}",
            root.project.error
        );
    });
}
#[test]
fn review_probe_reopening_applied_footage() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    click(cx, "livestream-apply-now");
    root.update(cx, |root, cx| {
        root.open_livestream_sections(cx);
        root.open_livestream_cut(9, false, cx);
        root.decide_livestream_cut(Decision::Keep, cx);
        let live = &root.project.livestream;
        assert!(
            live.changed().is_empty(),
            "Keep triggered manual edit warning: {:?}",
            live.changed()
        );
    });
}

#[test]
fn review_probe_manual_speed() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    root.update(cx, |root, cx| {
        let first = root.project.clips[0].id.clone();
        let second = root.project.clips[1].id.clone();
        assert!(root.set_project_clip_speed(&first, 2.0));
        let edit = root.project.livestream.edit_mut().unwrap();
        edit.cuts.truncate(1);
        edit.cuts[0].start = 6000.0;
        edit.cuts[0].end = 6030.0;
        root.project.livestream.speed = None;
        assert!(root.project.livestream.changed().is_empty());
        root.apply_livestream(cx);
        let speed = |id: &str| {
            root.project
                .clips
                .iter()
                .find(|c| c.id == id)
                .unwrap()
                .speed
        };
        assert_eq!((speed(&first), speed(&second)), (2.0, 1.0));
    });
}
#[test]
fn review_probe_fallback() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Missing);
    click(cx, "livestream-only-pauses");
    root.read_with(cx, |root, _| {
        assert!(root.project.cleanup.open);
        assert!(!root.project.cleanup.rules.fillers);
    });
}
#[test]
fn review_probe_distinct_languages() {
    assert!(!model::same_word("C++", "C#"));
}

#[test]
fn review_probe_assistant_menu_keyboard() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Menu);
    click(cx, "timeline-cleanup");
    cx.simulate_keystrokes("down enter");
    root.read_with(cx, |root, _| assert!(root.project.cleanup.open));
}
#[test]
fn review_probe_dispute_after_approval() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Draft);
    root.update(cx, |root, cx| {
        let term = root
            .project
            .livestream
            .edit()
            .unwrap()
            .cut(11)
            .unwrap()
            .term
            .unwrap();
        root.select_livestream_term(term, cx);
        root.settle_livestream_term(&Answer::Later, cx);
        assert!(!root.livestream_cuts_left().contains(&11));
    });
}
#[test]
fn review_probe_no_unselected_playback() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Draft);
    root.update(cx, |root, cx| {
        assert!(root.add_library_clip("library-live-0"));
        let mut clips = root.livestream_track().into_owned();
        let skipped = clips.remove(1);
        let mut job = Job::new(Layout::new(clips), vec![]);
        job.edit.pending.clear();
        root.project.livestream.job = Some(job);
        root.play_livestream(Play::Draft, (0.0, 11060.0), &[], cx);
        let playing = root.preview_ui.review.active().unwrap();
        let start = Duration::from_millis(skipped.offset).as_secs_f64();
        let end = Duration::from_millis(skipped.offset + skipped.length).as_secs_f64();
        assert!(
            playing
                .remaining
                .iter()
                .all(|&(a, b)| b <= start || a >= end)
                && playing.stop <= start,
            "{playing:?}, unselected: {start}–{end}"
        );
    });
}
#[test]
fn review_probe_non_uniform_retime_export() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    root.update(cx, |root, cx| {
        let first = root.project.clips[0].id.clone();
        let second = root.project.clips[1].id.clone();
        assert!(root.set_project_clip_speed(&first, 3.0));
        let edit = root.project.livestream.edit_mut().unwrap();
        edit.cuts.truncate(1);
        edit.cuts[0].start = 6000.0;
        edit.cuts[0].end = 6030.0;
        root.project.livestream.speed = None;
        root.apply_livestream(cx);
        let speed = root
            .project
            .clips
            .iter()
            .find(|c| c.id == second)
            .unwrap()
            .speed;
        let dir = tempfile::tempdir().unwrap();
        assert!((speed - 1.0).abs() < 1e-6);
        let write = root
            .project_snapshot()
            .write(&dir.path().join("draft.scissors"));
        assert!(write.is_ok(), "failed to save at speed {speed}: {write:?}");
    });
}

#[test]
fn review_probe_wrong_copy_apply() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    root.update(cx, |root, cx| {
        assert!(root.add_library_clip("library-live-0"));
        let first = root.project.clips[0].id.clone();
        let live = &mut root.project.livestream;
        live.speed = None;
        let job = live.job.as_mut().unwrap();
        job.layout = Arc::new(Layout::new(vec![job.layout.clips[0].clone()]));
        job.edit.duration = job.layout.duration;
        job.edit.cuts.truncate(1);
        job.edit.sections.truncate(1);
        assert!(root.remove_project_clip(&first));
        assert!(!root.project.livestream.changed().is_empty());
        let before = root.project_duration();
        root.apply_livestream(cx);
        assert!(
            (before - root.project_duration()).abs() < 1e-6,
            "a different copy was cut"
        );
    });
}

#[test]
fn an_overlapping_join_opens_each_contributing_cut() {
    for (selector, expected) in [
        ("livestream-change-decision-1", 1),
        ("livestream-change-decision-2", 2),
    ] {
        let mut app = TestAppContext::single();
        let (root, cx) = show(&mut app, LivestreamFixture::Draft);
        root.update(cx, |root, _| {
            let live = &mut root.project.livestream;
            live.place.join = 0;
            let edit = live.edit_mut().unwrap();
            edit.cuts[0].end = edit.cuts[1].start + 1.0;
        });
        click(cx, selector);
        read(&root, cx, |live| {
            assert_eq!(live.screen(), Screen::Review);
            assert_eq!(live.place.cut, Some(expected));
        });
    }
}

#[test]
fn review_time_filters_and_zoom_survive_reopening() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Review);
    root.update(cx, |root, cx| {
        let live = &mut root.project.livestream;
        live.filter = Filter::Open;
        live.list = Filter::Later;
        live.zoom = Zoom::Recording;
        root.seek_livestream(3194.5, cx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.scissors");
        root.project_snapshot().write(&path).unwrap();
        let mut reopened = ScissorsRoot::new();
        reopened
            .replace_project(
                path.clone(),
                project_file::ProjectFile::read(&path).unwrap(),
            )
            .unwrap();
        let live = &reopened.project.livestream;
        assert_eq!(
            (live.filter, live.list, live.zoom),
            (Filter::Open, Filter::Later, Zoom::Recording)
        );
        assert_eq!(live.place.cut, Some(9));
        assert_eq!(live.resume_at, Some(3194.5));
        root.close_livestream(cx);
        root.seek_livestream(10.0, cx);
        root.resume_livestream(cx);
        assert!((root.livestream_time() - 3194.5).abs() < 0.01);
    });
}

#[test]
fn kept_source_time_survives_splits_and_a_new_scan() {
    let mut original = Job::new(Layout::new(vec![example_clip("a", 0.0, 100.0, 0)]), vec![]);
    let mut cut = model::tests::cut(1, 20.0, 80.0);
    cut.decision = Some(Decision::Keep);
    original.edit.cuts.push(cut);
    Arc::make_mut(&mut original.layout).record_split("a", "b");
    let mut next = Job::new(
        Layout::new(vec![
            example_clip("duplicate", 0.0, 100.0, 0),
            example_clip("a", 10.0, 40.0, 100_000),
            example_clip("b", 60.0, 100.0, 130_000),
        ]),
        vec![],
    );
    next.preserve_kept(&original);
    assert_eq!(next.edit.cuts.len(), 1);
    assert_eq!(next.edit.cuts[0].range(), (110.0, 150.0));
    assert_eq!(next.edit.cuts[0].decision, Some(Decision::Keep));
}

#[test]
fn an_invalid_second_cut_rolls_back_the_whole_draft() {
    let mut root = ScissorsRoot::new();
    root.apply_livestream_fixture(LivestreamFixture::Draft);
    let before = root.project_snapshot();
    let track = root.livestream_track();
    let scanned = &root.project.livestream.job.as_ref().unwrap().layout;
    let timeline = Timeline {
        scanned,
        track: &track,
    };
    let mut items = timeline.cuts(2.0, 9.0);
    let mut invalid = items[0].clone();
    invalid.clip = "missing".into();
    items.push(invalid);
    let selected = timeline.clips();
    assert_eq!(
        root.timeline_editor().apply_reviewed_cuts(
            &items,
            timeline_edit::Review::Livestream {
                speed: 1.10,
                reviewed: &selected,
                starts: &[],
            }
        ),
        Err(timeline_edit::CutRefusal::Changed)
    );
    assert_eq!(root.project_snapshot(), before);
    assert!(!root.undo_timeline_edit());
}

#[test]
fn the_saved_draft_keeps_its_split_descendants_and_speed() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    click(cx, "livestream-apply-now");
    root.update(cx, |root, _| {
        let live = &root.project.livestream;
        assert!((live.multiplier() - 1.0).abs() < 1e-6);
        let saved = live.saved(root.project.clips.iter()).unwrap();
        let clips = root
            .project
            .clips
            .with_instances(&root.file_queue)
            .map(|(clip, instance)| project::ClipState {
                placement: clip.clone(),
                instance: instance.clone(),
                metadata: None,
            })
            .collect::<Vec<_>>();
        let mut restored = saved.restore(&clips).unwrap();
        let timeline = Timeline {
            scanned: &restored.job.as_ref().unwrap().layout,
            track: &root.livestream_track(),
        };
        assert_eq!(timeline.clips().len(), clips.len());
        assert!(!timeline.needs_rescan());
        restored.removed = timeline.removed();
        assert!(restored.changed().is_empty());
        assert!((restored.multiplier() - 1.0).abs() < 1e-6);
        assert!(root.undo_timeline_edit());
        assert!((root.project.livestream.multiplier() - 1.1).abs() < 1e-6);
        assert!(root.redo_timeline_edit());
        assert!((root.project.livestream.multiplier() - 1.0).abs() < 1e-6);
    });
}

#[test]
fn the_keyboard_can_reach_saved_actions_and_the_last_menu_item() {
    for (keys, then) in [("down enter", Some(Screen::Sections)), ("end enter", None)] {
        let mut app = TestAppContext::single();
        let (root, cx) = show(&mut app, LivestreamFixture::Return);
        click(cx, "timeline-cleanup");
        cx.simulate_keystrokes(keys);
        root.read_with(cx, |root, _| {
            if let Some(screen) = then {
                assert!(root.project.livestream.open);
                assert_eq!(root.project.livestream.screen(), screen);
            } else {
                assert!(root.project.cleanup.open);
            }
        });
    }
}

#[test]
fn a_refused_speed_change_keeps_the_draft_selection_and_history() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Confirm);
    root.update(cx, |root, cx| {
        root.project.livestream.speed = Some(21.0);
        let before = root.project_snapshot();
        let selected = root.file_queue.selected_file_id().map(str::to_owned);
        let place = root.project.livestream.place.cut;
        let history = root.project.history.clone();
        root.apply_livestream(cx);
        cx.notify();
        assert_eq!(
            root.project.livestream.cut_error.as_deref(),
            Some("The clip at 00:00:00.000 would play outside the 0.5× to 20× speed range.")
        );
        assert!(root.project.livestream.open);
        assert!(!root.project.livestream.confirming);
        assert_eq!(root.project.livestream.place.cut, place);
        assert_eq!(root.file_queue.selected_file_id(), selected.as_deref());
        assert_eq!(root.project_snapshot(), before);
        assert_eq!(root.project.history.revision, history.revision);
        assert!(root.project.history.undo == history.undo);
        assert!(root.project.history.redo == history.redo);
    });
    click(cx, "review-dismiss-error");
    assert!(read(&root, cx, |live| live.cut_error.is_none() && live.open));
}

#[test]
fn the_draft_refits_when_the_last_probe_finishes_and_after_undo_and_redo() {
    let mut root = ScissorsRoot::new();
    root.add_scanned_livestream();
    let first = root.project.clips[0].id.clone();
    assert!(root.trim_project_clip(&first, true, 5.0, 0.0, 0));
    let removed = root.project.livestream.removed.clone();
    assert_eq!(removed, [(0.0, 5.0)]);
    assert!(root.undo_timeline_edit());
    assert!(root.project.livestream.removed.is_empty());
    assert!(root.redo_timeline_edit());
    assert_eq!(root.project.livestream.removed, removed);

    let media: Vec<_> = root
        .project
        .clips
        .iter()
        .map(|clip| root.source_metadata.metadata_for(&clip.id).unwrap().clone())
        .collect();
    let saved = root.project_snapshot();
    root.replace_project("review.scissors".into(), saved)
        .unwrap();
    for (index, metadata) in media.into_iter().enumerate() {
        let id = root.project.clips[index].id.clone();
        root.clip_metadata_ready(&id, metadata);
        if index == 0 {
            assert!(root.cleanup_loading());
            assert!(root.project.livestream.removed.is_empty());
        }
    }
    assert_eq!(root.project.livestream.removed, removed);
}

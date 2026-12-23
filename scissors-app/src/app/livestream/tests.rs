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
            root.sync_cleanup_layout();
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
            root.apply_livestream_fixture(stage);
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
fn a_spelling_and_a_section_name_are_typed() {
    let mut app = TestAppContext::single();
    let (root, cx) = show(&mut app, LivestreamFixture::Words);
    click(cx, "livestream-remember");
    click(cx, "livestream-edit");
    cx.simulate_keystrokes("end backspace enter");
    root.read_with(cx, |root, _| {
        let edit = root.project.livestream.edit().unwrap();
        assert_eq!(edit.terms[0].answer, Some(Answer::Edit("useEffec".into())));
        assert!(root.technical_terms.contains(&"useEffec".to_owned()));
        assert_eq!(root.project.livestream.place.term, Some(2));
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
        root.sync_livestream();
        assert!(root.project.livestream.changed().is_empty());
        assert!(root.livestream_cuts_left().is_empty());
        assert!(root.undo_timeline_edit());
        assert_eq!(length(root.project_duration()), "3:00:00");
        assert!(!root.undo_timeline_edit());
        root.sync_livestream();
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

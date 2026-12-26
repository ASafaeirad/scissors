use super::{ActiveView, Context, FocusHandle, ScissorsRoot, Window};

pub(super) const PREVIEW_SEEK_FOCUS_ID: &str = "preview-timeline-track";

impl ScissorsRoot {
    #[expect(
        clippy::too_many_lines,
        reason = "The shortcuts of each open surface are checked in order."
    )]
    pub(super) fn handle_preview_shortcut(
        &mut self,
        event: &gpui::KeyDownEvent,
        root_focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The V1 vocabulary field lives inside the timeline's focus subtree.
        if text_input_has_focus(window) {
            return;
        }
        // The full-screen livestream editor has its own keys and hides the timeline.
        if self.project.livestream.open {
            if self.active_view == ActiveView::Workspace
                && !self.settings_ui.is_present
                && !self.export_ui.present
                && self.handle_livestream_key(event, cx)
            {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        // The full-screen speech cleanup has its own keys and hides the editor.
        if self.project.cleanup.open {
            if self.active_view == ActiveView::Workspace
                && !self.settings_ui.is_present
                && !self.export_ui.present
                && self.handle_cleanup_key(event, cx)
            {
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let select_all = key == "a"
            && (modifiers.control || modifiers.secondary())
            && !modifiers.shift
            && !modifiers.alt
            && self.project.enabled;
        // Ctrl+Z undoes, and Ctrl+Shift+Z or Ctrl+Y redoes (Cmd on macOS).
        let history_shortcut = self.project.enabled
            && modifiers.secondary()
            && !modifiers.alt
            && matches!(key, "z" | "y");
        let timeline_shortcut =
            matches!(
                key,
                "space" | "x" | "q" | "e" | "z" | "y" | "d" | "delete" | "backspace"
            ) && self.registered_control_contains_focus(PREVIEW_SEEK_FOCUS_ID, window, cx);
        // Space plays and pauses from anywhere in the workspace, like other editors. Text fields
        // keep it for typing, and controls that claim Space stop propagation before it gets here.
        let playback_shortcut = key == "space";
        let clip_navigation_shortcut = matches!(key, "[" | "]") && self.project.enabled;
        // W speeds the preview up and Shift+W slows it down, from anywhere but a text field.
        let speed_shortcut = key.eq_ignore_ascii_case("w")
            && !event.is_held
            && !modifiers.control
            && !modifiers.alt
            && !modifiers.platform
            && !modifiers.function;
        let toggle_shortcut =
            matches!(key, "s" | "g" | "p") && self.project.enabled && !self.is_processing;
        if (event.is_held || modifiers.modified())
            && !history_shortcut
            && !speed_shortcut
            && !select_all
            || window.focused(cx).is_some()
                && !root_focus.is_focused(window)
                && !timeline_shortcut
                && !playback_shortcut
                && !clip_navigation_shortcut
                && !speed_shortcut
                && !toggle_shortcut
                && !select_all
            || self.active_view != ActiveView::Workspace
            || self.settings_ui.is_present
            || self.drag_drop_ui.is_open
            || self.export_ui.present
            || self.project.confirm_discard.is_some()
        {
            return;
        }

        let handled = match key {
            "a" if select_all => self.select_all_project_clips(),
            _ if speed_shortcut => self.cycle_preview_playback_rate(!modifiers.shift, Some(cx)),
            "z" | "y" if history_shortcut && (key == "y" || modifiers.shift) => {
                self.redo_timeline_edit()
            }
            "z" if history_shortcut => self.undo_timeline_edit(),
            "d" | "delete" | "backspace" if self.project.enabled => {
                self.remove_selected_project_clips(window, cx)
            }
            "space" => {
                let toggled = self.toggle_preview_playback_with_context(cx);
                self.space_toggled_playback = toggled;
                toggled
            }
            "[" | "]" if clip_navigation_shortcut => self.seek_adjacent_clip_start(key == "]", cx),
            "s" if toggle_shortcut => {
                self.toggle_timeline_snap();
                true
            }
            "g" if toggle_shortcut => {
                self.toggle_timeline_smart_guides();
                true
            }
            "p" if toggle_shortcut => {
                self.toggle_preview_axis(cx);
                true
            }
            "x" if self.project.enabled => self.split_project_clip_at_playhead(),
            "x" => self.toggle_preview_cut_at_playhead(),
            "q" if self.project.enabled => self.cut_project_track_at_playhead(true),
            "e" if self.project.enabled => self.cut_project_track_at_playhead(false),
            _ => false,
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Runs in the capture phase of key-up. A focused button clicks on Space release, so after
    /// Space toggled playback this keeps the same press from also activating that button.
    pub(super) fn suppress_space_click_after_playback(
        &mut self,
        event: &gpui::KeyUpEvent,
        window: &mut Window,
    ) {
        if event.keystroke.key == "space" && std::mem::take(&mut self.space_toggled_playback) {
            window.prevent_default();
        }
    }
}

fn text_input_has_focus(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(super::SCISSORS_TEXT_INPUT_CONTEXT))
}

#[cfg(test)]
mod tests {
    use super::{Context, FocusHandle, PREVIEW_SEEK_FOCUS_ID, ScissorsRoot, Window};
    use crate::app::{Entity, ScissorsFocusKey};
    use gpui::{
        AppContext, InteractiveElement, IntoElement, ParentElement, Render,
        StatefulInteractiveElement, Styled, Subscription, TestAppContext, VisualTestContext, div,
    };

    struct ShortcutTestView {
        root: Entity<ScissorsRoot>,
        focus: FocusHandle,
        other_clicks: std::rc::Rc<std::cell::Cell<usize>>,
        _subscription: Subscription,
    }

    impl Render for ShortcutTestView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let focus = self.focus.clone();
            let other_clicks = self.other_clicks.clone();
            self.root.update(cx, |root, cx| {
                let seek = root.ensure_focus(
                    ScissorsFocusKey::Control(PREVIEW_SEEK_FOCUS_ID.to_string()),
                    true,
                    cx,
                );
                let other = root.ensure_focus(
                    ScissorsFocusKey::Control("other-control".to_string()),
                    true,
                    cx,
                );
                let text = root.ensure_focus(
                    ScissorsFocusKey::Control("text-field".to_string()),
                    true,
                    cx,
                );
                let trim = root.ensure_focus(
                    ScissorsFocusKey::Control("trim-handle".to_string()),
                    true,
                    cx,
                );
                div()
                    .id("shortcut-test")
                    .size_full()
                    .track_focus(&focus)
                    .on_action(cx.listener(ScissorsRoot::open_settings_action))
                    .child(
                        div()
                            .id(PREVIEW_SEEK_FOCUS_ID)
                            .size_20()
                            .track_focus(&seek)
                            .child(div().id("trim-handle").size_4().track_focus(&trim))
                            .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, _, cx| {
                                if root.adjust_preview_timeline_from_keyboard_with_context(
                                    crate::preview::TimelineDragTarget::Scrub,
                                    &event.keystroke.key,
                                    cx,
                                ) {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id("other-control")
                            .size_20()
                            .track_focus(&other)
                            .on_click(move |_, _, _| other_clicks.set(other_clicks.get() + 1)),
                    )
                    .child(
                        div()
                            .id("text-field")
                            .key_context(crate::app::SCISSORS_TEXT_INPUT_CONTEXT)
                            .size_20()
                            .track_focus(&text),
                    )
                    .on_key_down(cx.listener(
                        move |root, event: &gpui::KeyDownEvent, window, cx| {
                            root.handle_preview_shortcut(event, &focus, window, cx);
                        },
                    ))
                    .capture_key_up(cx.listener(|root, event: &gpui::KeyUpEvent, window, _| {
                        root.suppress_space_click_after_playback(event, window);
                    }))
            })
        }
    }

    fn preview_window(cx: &mut TestAppContext) -> (Entity<ScissorsRoot>, &mut VisualTestContext) {
        let (view, cx) = preview_window_view(cx);
        let root = view.read_with(cx, |view, _| view.root.clone());
        (root, cx)
    }

    fn preview_window_view(
        cx: &mut TestAppContext,
    ) -> (Entity<ShortcutTestView>, &mut VisualTestContext) {
        let (view, cx) = cx.add_window_view(|window, cx| {
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_preview_ready_fixture();
                *root.preview_ui.playback.test_clock_mut() = crate::app::preview_playback_state(
                    crate::app::PreviewMediaKind::Video,
                    90.4,
                    None,
                    None,
                );
                let cuts = root.selected_config().unwrap().cut_segments.clone();
                root.preview_ui
                    .playback
                    .test_clock_mut()
                    .sync_cut_segments(&cuts);
                root
            });
            let subscription = cx.observe(&root, |_, _, cx| cx.notify());
            ShortcutTestView {
                root,
                focus,
                other_clicks: std::rc::Rc::default(),
                _subscription: subscription,
            }
        });
        cx.update(|window, _| window.activate_window());
        draw(cx);
        (view, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.update(|window, cx| window.draw(cx).clear());
        cx.run_until_parked();
    }

    fn focus(root: &Entity<ScissorsRoot>, id: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                assert!(root.focus_registered_control(id, window, cx));
            });
        });
        draw(cx);
    }

    #[test]
    fn ctrl_comma_opens_settings_from_a_focused_control() {
        let mut app = TestAppContext::single();
        app.update(|cx| crate::app::runtime::init_app(cx, "Scissors"));
        let (root, cx) = preview_window(&mut app);
        focus(&root, "other-control", cx);
        cx.simulate_keystrokes("ctrl-,");
        assert!(root.read_with(cx, |root, _| root.settings_ui.is_open));
    }

    #[test]
    fn preview_shortcuts_toggle_playback_and_cut_at_playhead() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        cx.simulate_keystrokes("space");
        assert!(root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        cx.simulate_keystrokes("space");
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));

        let cuts = root.read_with(cx, |root, _| {
            root.selected_config().unwrap().cut_segments.len()
        });
        cx.simulate_keystrokes("x");
        assert_eq!(
            root.read_with(cx, |root, _| root
                .selected_config()
                .unwrap()
                .cut_segments
                .len()),
            cuts + 1,
        );
    }

    #[test]
    fn timeline_toggle_shortcuts_respect_text_focus_and_modifiers() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        root.update(cx, |root, _| root.project.enabled = true);
        focus(&root, PREVIEW_SEEK_FOCUS_ID, cx);
        let toggles = |root: &Entity<ScissorsRoot>, cx: &mut gpui::VisualTestContext| {
            root.read_with(cx, |root, _| {
                (
                    root.preview_ui.timeline_snap,
                    root.preview_ui.timeline_smart_guides,
                    root.preview_ui.preview_axis_enabled,
                )
            })
        };
        cx.simulate_keystrokes("s g p");
        assert_eq!(toggles(&root, cx), (false, false, true));
        focus(&root, "text-field", cx);
        cx.simulate_keystrokes("s g p");
        focus(&root, "other-control", cx);
        cx.simulate_keystrokes("ctrl-s ctrl-g ctrl-p");
        assert_eq!(toggles(&root, cx), (false, false, true));
        cx.simulate_keystrokes("s g p");
        assert_eq!(toggles(&root, cx), (true, true, false));
    }

    #[test]
    #[expect(clippy::float_cmp, reason = "The rates are exact list entries.")]
    fn w_cycles_preview_speed_and_shift_w_cycles_back() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        let rate = |cx: &mut VisualTestContext| {
            root.read_with(cx, |root, _| root.preview_ui.playback_rate)
        };
        let edit = |cx: &mut VisualTestContext| {
            root.read_with(cx, |root, _| root.selected_config().cloned())
        };
        let before = edit(cx);

        let mut seen = Vec::new();
        for _ in 0..3 {
            cx.simulate_keystrokes("w");
            seen.push(rate(cx));
        }
        assert_eq!(seen, [1.5, 2.0, 1.0]);

        seen.clear();
        for _ in 0..3 {
            cx.simulate_keystrokes("shift-w");
            seen.push(rate(cx));
        }
        assert_eq!(seen, [2.0, 1.5, 1.0]);

        // Focused controls still pass W through; text fields and other modifiers keep it.
        focus(&root, "other-control", cx);
        cx.simulate_keystrokes("w");
        assert_eq!(rate(cx), 1.5);
        cx.simulate_keystrokes("ctrl-w alt-w");
        assert_eq!(rate(cx), 1.5);
        focus(&root, "text-field", cx);
        cx.simulate_keystrokes("w shift-w");
        assert_eq!(rate(cx), 1.5);
        // Only the preview speeds up; the edit is untouched.
        assert_eq!(edit(cx), before);
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "The playhead should land exactly on clip starts."
    )]
    fn bracket_shortcuts_seek_clip_starts_in_timeline_order() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        root.update(cx, |root, cx| {
            *root = crate::app::project::tests::project();
            root.active_view = crate::app::ActiveView::Workspace;
            assert!(root.add_library_clip_at("source", 31_251));
            assert!(root.add_library_clip_at("source", 0));
            assert!(root.add_library_clip_at("source", 15_137));
            assert!(root.add_project_track(crate::app::project_tracks::TrackKind::Video));
            assert!(root.add_library_clip_on_track("source", 15_137, 2));
            root.init_project_playback(12.0);
            cx.notify();
        });
        draw(cx);
        focus(&root, PREVIEW_SEEK_FOCUS_ID, cx);
        for (key, time) in [
            ("[", 0.0),
            ("[", 0.0),
            ("]", 15.137),
            ("]", 31.251),
            ("]", 31.251),
            ("[", 15.137),
        ] {
            cx.simulate_keystrokes(key);
            assert_eq!(
                root.read_with(cx, |root, _| root.project_playhead_seconds()),
                time
            );
        }

        focus(&root, "text-field", cx);
        cx.simulate_keystrokes("[ ]");
        focus(&root, "other-control", cx);
        cx.simulate_keystrokes("ctrl-[ ctrl-]");
        assert_eq!(
            root.read_with(cx, |root, _| root.project_playhead_seconds()),
            15.137
        );
        cx.simulate_keystrokes("]");
        assert_eq!(
            root.read_with(cx, |root, _| root.project_playhead_seconds()),
            31.251
        );
    }

    #[test]
    fn source_edit_shortcuts_cut_at_the_shown_project_time() {
        for (key, overlay, speed, seek) in [
            ("x", false, 1.0, None),
            ("q", false, 1.0, None),
            ("e", false, 1.0, None),
            ("x", true, 1.0, None),
            ("x", false, 2.0, Some(6.0)),
        ] {
            let mut app = TestAppContext::single();
            let (root, cx) = preview_window(&mut app);
            root.update(cx, |root, cx| {
                *root = crate::app::project::tests::project();
                root.active_view = crate::app::ActiveView::Workspace;
                assert!(root.add_library_clip_at("source", 2_000));
                let id = root.project.clips[0].id.clone();
                if seek.is_some() {
                    assert!(root.set_project_clip_speed(&id, speed));
                }
                root.init_project_playback(if seek.is_some() { 3.0 } else { 7.0 });
                if overlay {
                    root.preview_ui
                        .overlay
                        .set_overlay_from_path("/tmp/logo.png", false);
                    root.preview_ui.overlay.apply_overlay_edit();
                    assert!(root.trigger_selected_overlay());
                    assert!(root.preview_ui.overlay.overlay_mode());
                } else {
                    assert!(root.toggle_selected_crop_mode());
                }
                root.sync_preview_playback_for_selection(
                    Some(&id),
                    root.selected_source_metadata().as_ref(),
                    &root.selected_config().unwrap().clone(),
                    cx,
                );
                if let Some(time) = seek {
                    let _ = root
                        .preview_ui
                        .playback
                        .test_clock_mut()
                        .seek_once_to_time(time);
                }
                cx.notify();
            });
            draw(cx);
            focus(&root, PREVIEW_SEEK_FOCUS_ID, cx);
            let shown = root.read_with(cx, |root, _| root.displayed_project_time());
            let expected = if seek.is_some() { 5_000 } else { 7_000 };
            assert_eq!(
                std::time::Duration::from_secs_f64(shown).as_millis(),
                u128::from(expected)
            );
            cx.simulate_keystrokes(key);
            root.read_with(cx, |root, _| match key {
                "x" => assert_eq!(root.project.clips[1].offset_millis, expected),
                "q" => {
                    assert_eq!(root.project.clips[0].offset_millis, expected);
                    assert!((root.displayed_project_time() - shown).abs() < 0.001);
                    assert!((root.preview_ui.playback.source_seconds() - 5.0).abs() < 0.001);
                }
                "e" => assert!((root.project_duration() - shown).abs() < 0.001),
                _ => unreachable!(),
            });
        }
    }

    #[test]
    fn focused_timeline_arrow_keys_seek() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        let before = root.read_with(cx, |root, _| root.preview_ui.playback.source_seconds());
        focus(&root, PREVIEW_SEEK_FOCUS_ID, cx);
        cx.update(|window, cx| {
            root.update(cx, |root, cx| {
                let seek = root.ensure_focus(
                    ScissorsFocusKey::Control(PREVIEW_SEEK_FOCUS_ID.to_string()),
                    true,
                    cx,
                );
                assert!(seek.is_focused(window));
            });
        });
        draw(cx);
        cx.simulate_keystrokes("right");
        assert!(root.read_with(cx, |root, _| root.preview_ui.playback.source_seconds()) > before);
    }

    #[test]
    fn preview_shortcuts_ignore_focused_controls_modifiers_and_repeat() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        let cuts = root.read_with(cx, |root, _| {
            root.selected_config().unwrap().cut_segments.clone()
        });
        for key in ["ctrl-space", "ctrl-s", "ctrl-x", "shift-space"] {
            cx.simulate_keystrokes(key);
        }
        cx.simulate_event(gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
            is_held: true,
            prefer_character_input: false,
        });
        focus(&root, "other-control", cx);
        for key in ["s", "x"] {
            cx.simulate_keystrokes(key);
        }
        focus(&root, "text-field", cx);
        cx.simulate_keystrokes("space");
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        assert_eq!(
            root.read_with(cx, |root, _| root
                .selected_config()
                .unwrap()
                .cut_segments
                .clone()),
            cuts
        );
    }

    #[test]
    fn space_toggles_playback_from_a_focused_button_without_clicking_it() {
        let mut app = TestAppContext::single();
        let (view, cx) = preview_window_view(&mut app);
        let root = view.read_with(cx, |view, _| view.root.clone());
        focus(&root, "other-control", cx);
        press(cx, "space");
        assert!(root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        press(cx, "space");
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        assert_eq!(view.read_with(cx, |view, _| view.other_clicks.get()), 0);
        // Enter still activates the focused control.
        press(cx, "enter");
        assert_eq!(view.read_with(cx, |view, _| view.other_clicks.get()), 1);
    }

    fn press(cx: &mut VisualTestContext, key: &str) {
        cx.simulate_keystrokes(key);
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse(key).unwrap(),
        });
    }

    #[test]
    fn space_is_ignored_while_a_dialog_is_open() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        root.update(cx, |root, _| root.export_ui.present = true);
        cx.simulate_keystrokes("space");
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
    }

    #[test]
    fn timeline_focus_allows_playback_and_new_segments() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        cx.simulate_keystrokes("s");
        draw(cx);
        for id in [PREVIEW_SEEK_FOCUS_ID, "trim-handle"] {
            focus(&root, id, cx);
            cx.simulate_keystrokes("space");
            assert!(root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
            cx.simulate_keystrokes("space");
            assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
            let cuts = root.read_with(cx, |root, _| {
                root.selected_config().unwrap().cut_segments.len()
            });
            cx.simulate_keystrokes("x");
            assert_eq!(
                root.read_with(cx, |root, _| root
                    .selected_config()
                    .unwrap()
                    .cut_segments
                    .len()),
                cuts + 1
            );
            // Restore this cut so the next focus case starts at an uncut playhead.
            cx.simulate_keystrokes("x");
            assert_eq!(
                root.read_with(cx, |root, _| root
                    .selected_config()
                    .unwrap()
                    .cut_segments
                    .len()),
                cuts
            );
        }
    }

    #[test]
    fn preview_shortcuts_ignore_settings_and_unavailable_media() {
        let mut app = TestAppContext::single();
        let (root, cx) = preview_window(&mut app);
        let cuts = root.read_with(cx, |root, _| {
            root.selected_config().unwrap().cut_segments.clone()
        });
        root.update(cx, |root, _| root.settings_ui.is_present = true);
        for key in ["space", "s", "x"] {
            cx.simulate_keystrokes(key);
        }
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        assert_eq!(
            root.read_with(cx, |root, _| root
                .selected_config()
                .unwrap()
                .cut_segments
                .clone()),
            cuts
        );

        root.update(cx, |root, _| {
            root.settings_ui.is_present = false;
            *root.preview_ui.playback.test_clock_mut() = crate::app::preview_playback_state(
                crate::app::PreviewMediaKind::Video,
                0.0,
                None,
                None,
            );
        });
        for key in ["space", "s", "x"] {
            cx.simulate_keystrokes(key);
        }
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        assert_eq!(
            root.read_with(cx, |root, _| root
                .selected_config()
                .unwrap()
                .cut_segments
                .clone()),
            cuts
        );
    }
}

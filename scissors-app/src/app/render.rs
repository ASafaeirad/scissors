use super::accessibility::{APP_ROOT_FOCUS_ID, handle_tab_navigation};
use super::files::FileDropLifecycleProbe;
use super::inspector::InspectorFocuses;
use super::*;
use crate::material::{ColorScheme, typography};
use m3::M3Text;

impl Render for ScissorsRoot {
    #[expect(
        clippy::too_many_lines,
        reason = "The root GPUI render function assembles the full application shell from a single state snapshot."
    )]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Timeline edits and undo reach the speech review here, before anything reads it.
        self.sync_cleanup_layout();
        window.set_rem_size(px(
            crate::appearance::BASE_REM_PX * self.appearance.ui_scale.factor()
        ));
        if !self.settings_ui.appearance_observer_registered {
            cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                .detach();
            // A decision often removes the control that made it. The next key must still arrive.
            cx.on_focus_lost(window, |root, window, cx| {
                if root.project.livestream.open || root.project.cleanup.open {
                    root.ensure_focus(
                        ScissorsFocusKey::Control(APP_ROOT_FOCUS_ID.to_string()),
                        false,
                        cx,
                    )
                    .focus(window, cx);
                }
            })
            .detach();
            self.settings_ui.appearance_observer_registered = true;
        }
        if self.appearance.follow_system_theme {
            self.appearance.color_theme = super::settings_actions::system_color_theme(window);
        }
        m3::update_color_schemes(self.appearance.accent_color, cx);
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        self.begin_accessibility_frame();
        let app_root_focus = self.ensure_focus(
            ScissorsFocusKey::Control(APP_ROOT_FOCUS_ID.to_string()),
            false,
            cx,
        );
        if window.focused(cx).is_none() {
            app_root_focus.focus(window, cx);
        }

        self.reconcile_text_input_focus(window, cx);

        self.schedule_clip_settings(window, cx);
        let source_metadata_entry = self.selected_source_metadata_entry();
        let source_metadata = source_metadata_entry.metadata.clone();
        self.normalize_selected_config();
        let selected_file_id = self.file_queue.selected_file_id().map(str::to_string);
        let selected_config_snapshot = self.selected_config().cloned().unwrap_or_default();

        let preview_runtime_request = self.selected_preview_runtime_request(&source_metadata_entry);
        self.sync_preview_crop_for_selection(
            selected_file_id.as_deref(),
            &selected_config_snapshot,
        );
        self.sync_preview_overlay_for_selection(
            selected_file_id.as_deref(),
            &selected_config_snapshot,
            cx,
        );
        self.sync_preview_canvas_for_selection(selected_file_id.as_deref());
        self.sync_preview_runtime_for_selection(preview_runtime_request, cx);
        self.sync_preview_playback_for_selection(
            selected_file_id.as_deref(),
            source_metadata.as_ref(),
            &selected_config_snapshot,
            cx,
        );
        self.sync_preview_canvas_auto_fit();
        let preview_crop =
            self.preview_crop_render_state(source_metadata.as_ref(), &selected_config_snapshot);
        let preview_overlay = self.preview_overlay_render_state();
        let preview_canvas = self.preview_canvas_render_state();
        let preview_playback = self.source_timeline_snapshot().unwrap_or_else(|| {
            let mut playback = PreviewPlaybackState::new(false);
            playback.sync_media(MediaSnapshot {
                current_time: self.project_playhead_seconds(),
                duration: self.preview_ui.playback.duration(),
                paused: !self.preview_ui.playback.is_playing(),
            });
            playback
        });
        let preview_presentation = self.preview_ui.render_presentation;
        let preview_render_image = self.preview_render_image();
        let preview_runtime_error = self.preview_runtime_error();
        let preview_availability = preview_control_availability(PreviewControlInput {
            metadata_status: if source_metadata.is_some() {
                PreviewMetadataStatus::Ready
            } else {
                PreviewMetadataStatus::Idle
            },
            source_media_kind: source_metadata.as_ref().map(preview_source_media_kind),
            controls_disabled: self.file_queue.selected_file_locked(),
            processing_mode: selected_config_snapshot.processing_mode,
            container: Some(selected_config_snapshot.container.as_str()),
        });
        let preview_visual_controls_enabled = preview_availability.media_kind
            != PreviewMediaKind::Unknown
            && !preview_availability.hide_visual_controls
            && !self.file_queue.selected_file_locked();
        let crop_tool_enabled = preview_visual_controls_enabled && preview_crop.has_crop_dimensions;
        let overlay_tool_enabled =
            preview_visual_controls_enabled && preview_availability.overlay_available;
        let preview_viewport_pan_enabled = preview_render_image.is_some()
            && preview_visual_controls_enabled
            && !preview_crop.crop_mode
            && !preview_overlay.overlay_mode;
        let preview_viewport_focus = self.ensure_focus(
            ScissorsFocusKey::Control("preview-viewport".to_string()),
            preview_viewport_pan_enabled,
            cx,
        );
        let crop_active = preview_crop.crop_mode && preview_crop.draft_crop.is_some();
        let overlay_active = preview_overlay.picking
            || (preview_overlay.overlay_mode && preview_overlay.overlay.is_some());
        let seek_enabled = self.preview_timeline_enabled();
        let mut control = |id: &str, tab_stop: bool| {
            self.ensure_focus(ScissorsFocusKey::Control(id.to_string()), tab_stop, cx)
        };
        let crop_tool_focus = control("preview-tool-crop", crop_tool_enabled);
        let overlay_tool_focus = control("preview-tool-overlay", overlay_tool_enabled);
        let crop_panel_focus = control("preview-crop-toolbar", false);
        let crop_first_focus = control("preview-crop-action-free", crop_active);
        let overlay_panel_focus = control("preview-overlay-toolbar", false);
        let overlay_first_focus = control("preview-overlay-replace", overlay_active);
        let preview_seek_focus = control(hotkeys::PREVIEW_SEEK_FOCUS_ID, seek_enabled);
        if !preview_viewport_pan_enabled && preview_viewport_focus.is_focused(window) {
            app_root_focus.focus(window, cx);
        }
        // Opening an edit replaces the controls that opened it, and ending it brings them back,
        // so the keyboard follows. Focus elsewhere stays where it is.
        if crop_active && (app_root_focus.is_focused(window) || crop_tool_focus.is_focused(window))
        {
            crop_first_focus.focus(window, cx);
        }
        if overlay_active
            && (app_root_focus.is_focused(window) || overlay_tool_focus.is_focused(window))
        {
            overlay_first_focus.focus(window, cx);
        }
        for (active, panel, opener, enabled) in [
            (
                crop_active,
                &crop_panel_focus,
                &crop_tool_focus,
                crop_tool_enabled,
            ),
            (
                overlay_active,
                &overlay_panel_focus,
                &overlay_tool_focus,
                overlay_tool_enabled,
            ),
        ] {
            if !active && panel.contains_focused(window, cx) {
                if enabled {
                    opener.focus(window, cx);
                } else {
                    app_root_focus.focus(window, cx);
                }
            }
        }

        let frame_rate = self.project_frame_rate();
        let project = self.project_render_state(cx);
        let playhead = self.displayed_project_time();
        let duration = if project.is_some() {
            self.project_duration()
        } else {
            preview_playback.duration()
        };
        let settings = SettingsRenderState {
            scheme,
            tooltip_visible_id: self.tooltip_ui.visible_id.as_deref(),
            config: &selected_config_snapshot,
            metadata: source_metadata.as_ref(),
            metadata_status: source_metadata_entry.status,
            metadata_error: source_metadata_entry.error.as_deref(),
            settings_disabled: self.file_queue.selected_file_locked(),
            available_filters: &self.available_filters,
        };
        let header = self.project_header_props();
        let content = div().flex_1().min_h_0().child(workspace_view(
            &workspace::WorkspaceProps {
                state: workspace::WorkspaceState {
                    export_enabled: if project.is_some() {
                        !self.project.clips.is_empty()
                    } else {
                        self.file_queue.selected_file().is_some()
                    },
                    ..self.workspace_ui
                },
                file_queue: &self.file_queue,
                settings: &settings,
                assets: &self.media_assets,
                metadata: &self.source_metadata,
                drag: &self.drag_drop_ui,
                focuses: InspectorFocuses {
                    crop: &crop_tool_focus,
                    overlay: &overlay_tool_focus,
                    crop_panel: &crop_panel_focus,
                    crop_first: &crop_first_focus,
                    overlay_panel: &overlay_panel_focus,
                    overlay_first: &overlay_first_focus,
                },
                header: workspace::HeaderProps {
                    project: &header,
                    menu: self.popup_menu.open.as_ref(),
                    can_undo: self.project.history.can_undo(),
                    can_redo: self.project.history.can_redo(),
                    export_progress: self.export_progress(),
                },
            },
            PreviewPanelProps {
                project: project.as_ref(),
                canvas: preview_canvas,
                crop: preview_crop,
                overlay: preview_overlay,
                viewport_focus: &preview_viewport_focus,
                seek_focus: &preview_seek_focus,
                playback: preview_playback,
                playback_rate: self.preview_playback_rate(),
                time: (
                    labels::format_timecode(playhead, frame_rate),
                    labels::format_timecode(duration, frame_rate),
                ),
                axis_label: self
                    .preview_ui
                    .playback
                    .hover
                    .filter(|_| self.preview_ui.preview_axis_enabled)
                    .map(|time| labels::format_timecode(time, frame_rate)),
                zoom: self.preview_canvas_zoom(),
                menu: self.popup_menu.open.as_ref(),
                presentation: preview_presentation,
                render_image: preview_render_image,
                runtime_error: preview_runtime_error,
            },
            window,
            cx,
        ));
        let content = if self.project.enabled && self.project.livestream.open {
            div()
                .flex_1()
                .min_h_0()
                .child(self.render_livestream(window, cx))
        } else if self.project.enabled && self.project.cleanup.open {
            div()
                .flex_1()
                .min_h_0()
                .child(self.render_cleanup(window, cx))
        } else {
            content
        };
        let content = self.m3_gallery.clone().map_or(content, |gallery| {
            div()
                .flex_1()
                .p(theme::ui_rem(CONTENT_PADDING))
                .child(self.render_m3_gallery(&gallery, window, cx))
        });

        let shortcut_root_focus = app_root_focus.clone();
        let mut root = div()
            .id(APP_ROOT_FOCUS_ID)
            .size_full()
            .track_focus(&app_root_focus)
            .tab_stop(false)
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .group(ROOT_DROP_GROUP)
            .bg(color(scheme.surface))
            .text_color(color(scheme.on_surface))
            .font_family(assets::SCISSORS_FONT_FAMILY)
            .m3_type(typography::BODY_MEDIUM)
            .font_features(assets::scissors_font_features())
            .on_action(cx.listener(Self::increase_ui_scale))
            .on_action(cx.listener(Self::decrease_ui_scale))
            .on_action(cx.listener(Self::reset_ui_scale))
            .on_action(cx.listener(Self::toggle_fps_meter))
            .on_action(cx.listener(Self::save_project_action))
            .on_action(cx.listener(Self::save_project_as_action))
            .on_action(cx.listener(Self::new_project_action))
            .on_action(cx.listener(Self::open_project_action))
            .on_action(cx.listener(Self::open_settings_action))
            .on_key_down(
                cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                    handle_tab_navigation(event, window, cx);
                    root.handle_preview_shortcut(event, &shortcut_root_focus, window, cx);
                }),
            )
            .capture_key_up(cx.listener(|root, event: &gpui::KeyUpEvent, window, _| {
                root.suppress_space_click_after_playback(event, window);
            }))
            .on_drop(cx.listener(|root, paths: &ExternalPaths, _window, cx| {
                cx.stop_propagation();
                root.close_drag_drop_overlay();
                Self::import_source_paths(paths.paths().to_vec(), cx);
                cx.notify();
            }))
            .on_drag_move(
                cx.listener(|root, event: &DragMoveEvent<ExternalPaths>, _window, cx| {
                    let paths = event.drag(cx).paths().to_vec();
                    if root.preview_file_drop(&paths, cx) {
                        cx.notify();
                    }
                }),
            )
            .child(content)
            .child(FileDropLifecycleProbe { owner: cx.entity() });

        if self.settings_ui.is_present {
            let theme_option_focuses = ["dark", "light", "system"].map(|name| {
                self.ensure_focus(
                    ScissorsFocusKey::Control(format!("app-settings-theme-{name}")),
                    true,
                    cx,
                )
            });
            let ui_scale_option_focuses = [90, 100, 110, 125].map(|percent| {
                self.ensure_focus(
                    ScissorsFocusKey::Control(format!("app-settings-ui-scale-{percent}")),
                    true,
                    cx,
                )
            });
            let accent_preset_focuses = crate::appearance::AccentColor::PRESETS
                .iter()
                .enumerate()
                .map(|(index, _)| {
                    self.ensure_focus(
                        ScissorsFocusKey::Control(format!("app-settings-accent-{index}")),
                        true,
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            let output_directory_focus = self.ensure_focus(
                ScissorsFocusKey::Control("app-settings-output-directory".to_string()),
                true,
                cx,
            );
            let fps_meter_focus = self.ensure_focus(
                ScissorsFocusKey::Control("app-settings-fps-meter".to_string()),
                true,
                cx,
            );
            let panel_focus = self.ensure_focus(
                ScissorsFocusKey::Control("app-settings-panel".to_string()),
                false,
                cx,
            );
            let close_focus = self.ensure_focus(
                ScissorsFocusKey::Control("app-settings-close".to_string()),
                true,
                cx,
            );
            if self.settings_ui.is_open && !panel_focus.contains_focused(window, cx) {
                close_focus.focus(window, cx);
            }
            root = root.child(app_settings_sheet(
                AppSettingsSheetProps {
                    is_open: self.settings_ui.is_open,
                    default_output_directory: self
                        .default_output_directory
                        .as_deref()
                        .and_then(std::path::Path::to_str),
                    output_directory_error: self.settings_ui.output_directory_error.as_deref(),
                    appearance: self.appearance,
                    accent_preset_focuses: &accent_preset_focuses,
                    appearance_error: self.settings_ui.appearance_error.as_deref(),
                    scroll_handle: &self.settings_ui.app_settings_scroll_handle,
                    theme_focuses: &theme_option_focuses,
                    ui_scale_focuses: &ui_scale_option_focuses,
                    show_fps_meter: self.fps_meter.is_some(),
                    output_directory_focus: &output_directory_focus,
                    fps_meter_focus: &fps_meter_focus,
                    panel_focus: &panel_focus,
                    close_focus: &close_focus,
                    last_focus: &fps_meter_focus,
                },
                window,
                cx,
            ));
        }

        if self.export_ui.present {
            root = root.child(self.render_export_dialog(window, cx));
        }

        if self.project.confirm_discard.is_some() {
            root = root.child(self.render_discard_project_dialog(window, cx));
        }

        let toast = self
            .applied_cuts_toast(&scheme, cx)
            .or_else(|| self.applied_draft_toast(&scheme, cx));
        root = root.children(toast.map(|toast| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(theme::ui_rem(44.0))
                .flex()
                .justify_center()
                .child(toast.w(theme::ui_rem(420.0)).justify_between())
        }));

        if self.project.missing_dialog && self.project.confirm_discard.is_none() {
            root = root.child(self.render_missing_media_dialog(window, cx));
        }

        if let Some(meter) = self.fps_meter.as_mut() {
            if window.is_window_active() {
                meter.record_frame(Instant::now());
                window.request_animation_frame();
            } else {
                meter.reset();
            }
            root = root.child(meter.overlay(&scheme));
        }

        self.finish_accessibility_frame(window, cx, Some(&app_root_focus));

        linux_window_frame(root, window, &scheme)
    }
}

#[cfg(target_os = "linux")]
fn linux_window_frame(
    root: gpui::Stateful<gpui::Div>,
    window: &Window,
    scheme: &ColorScheme,
) -> impl IntoElement + use<> {
    let should_draw_frame = matches!(
        window.window_decorations(),
        gpui::Decorations::Client { tiling }
            if !(tiling.top || tiling.right || tiling.bottom || tiling.left)
    );

    if !should_draw_frame {
        return div().size_full().child(root);
    }

    div().size_full().p(px(LINUX_WINDOW_FRAME_INSET)).child(
        root.rounded(px(theme::RADIUS_LG))
            .border_1()
            .border_color(color(scheme.surface_container_high))
            .shadow(linux_window_frame_shadows(scheme)),
    )
}

#[cfg(not(target_os = "linux"))]
fn linux_window_frame(
    root: gpui::Stateful<gpui::Div>,
    _window: &Window,
    _scheme: &ColorScheme,
) -> impl IntoElement + use<> {
    root
}

#[cfg(target_os = "linux")]
fn linux_window_frame_shadows(scheme: &ColorScheme) -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: color(scheme.scrim.with_alpha(0.28)).into(),
            offset: point(px(0.0), px(8.0)),
            blur_radius: px(8.0),
            spread_radius: px(-7.0),
            inset: false,
        },
        BoxShadow {
            color: color(scheme.scrim.with_alpha(0.18)).into(),
            offset: point(px(0.0), px(3.0)),
            blur_radius: px(5.0),
            spread_radius: px(-3.0),
            inset: false,
        },
        BoxShadow {
            color: color(scheme.surface_container_high).into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: true,
        },
    ]
}

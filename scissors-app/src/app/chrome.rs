use super::accessibility::handle_modal_tab_navigation;
use super::m3::{self, M3Text};
use super::primitives::color;
use super::{
    AppearanceSettings, ClickEvent, ColorTheme, Context, FluentBuilder, FocusHandle,
    InteractiveElement, IntoElement, MouseButton, ParentElement, SCISSORS_APP_VERSION, ScalePreset,
    ScissorsRoot, ScrollHandle, StatefulInteractiveElement, Styled, Window, WindowControlArea, div,
    motion_is_hidden, motion_target, px, relative, set_motion_target, settings_sheet_right_inset,
    theme,
};
use crate::material::{ColorScheme, shape, typography};

pub(super) fn titlebar_drag_surface(cx: &Context<ScissorsRoot>) -> gpui::Div {
    div()
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down_out(cx.listener(|root, _event, _window, _cx| {
            root.titlebar_drag.should_move = false;
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|root, _event, _window, _cx| {
                root.titlebar_drag.should_move = false;
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|root, _event, _window, _cx| {
                root.titlebar_drag.should_move = true;
            }),
        )
        .on_mouse_move(cx.listener(|root, _event, window, _cx| {
            if root.titlebar_drag.should_move {
                root.titlebar_drag.should_move = false;
                window.start_window_move();
            }
        }))
}

#[derive(Clone, Copy)]
pub(super) struct AppSettingsSheetProps<'a> {
    pub(super) is_open: bool,
    pub(super) default_output_directory: Option<&'a str>,
    pub(super) output_directory_error: Option<&'a str>,
    pub(super) appearance: AppearanceSettings,
    pub(super) accent_preset_focuses: &'a [FocusHandle],
    pub(super) appearance_error: Option<&'a str>,
    pub(super) scroll_handle: &'a ScrollHandle,
    pub(super) theme_focuses: &'a [FocusHandle],
    pub(super) ui_scale_focuses: &'a [FocusHandle],
    pub(super) show_fps_meter: bool,
    pub(super) output_directory_focus: &'a FocusHandle,
    pub(super) fps_meter_focus: &'a FocusHandle,
    pub(super) panel_focus: &'a FocusHandle,
    pub(super) close_focus: &'a FocusHandle,
    pub(super) last_focus: &'a FocusHandle,
}

#[expect(
    clippy::too_many_lines,
    reason = "The sheet lists every app setting in order."
)]
pub(super) fn app_settings_sheet(
    props: AppSettingsSheetProps<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> impl IntoElement {
    let scheme = &m3::scheme(props.appearance.color_theme, cx);
    let transition = window
        .use_keyed_transition(
            "app-settings-sheet-motion",
            cx,
            crate::material::motion::SHORT_4,
            |_window, _cx| 0.0_f32,
        )
        .with_easing(|progress| crate::material::motion::STANDARD.ease(progress));
    set_motion_target(&transition, motion_target(props.is_open), cx);
    let progress = *transition.evaluate(window, cx);
    let first_focus = props.close_focus.clone();
    let last_focus = props.last_focus.clone();
    if !props.is_open && motion_is_hidden(progress) {
        cx.defer_in(window, |root, _window, cx| {
            if root.finish_app_settings_close() {
                cx.notify();
            }
        });
    }
    div().id("app-settings-sheet").absolute().inset_0()
        .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
            match event.keystroke.key.as_str() {
                "escape" => {
                    root.close_app_settings();
                    root.restore_focus_after_settings_close(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                "tab" => { handle_modal_tab_navigation(event, &first_focus, &last_focus, window, cx); }
                _ => {}
            }
        }))
        .child(div().id("app-settings-backdrop").absolute().inset_0()
            .bg(color(scheme.scrim.with_alpha(0.60 * progress)))
            .occlude().on_click(cx.listener(|root, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                root.close_app_settings();
                root.restore_focus_after_settings_close(window, cx);
                cx.notify();
            })))
        .child(
            div()
                .id("app-settings-panel")
                .role(gpui::Role::Dialog)
                .aria_label("Settings")
                .track_focus(props.panel_focus)
                .tab_stop(false)
                .absolute()
                .top_0()
                .right(theme::ui_rem(settings_sheet_right_inset(progress)))
                .bottom_0()
                .w(theme::ui_rem(380.0))
                .max_w(relative(0.95))
                .rounded_l(theme::ui_rem(shape::CORNER_EXTRA_LARGE))
                .overflow_hidden()
                .bg(color(scheme.surface_container_low))
                .text_color(color(scheme.on_surface))
                .m3_type(typography::BODY_MEDIUM)
                .opacity(progress)
                .occlude()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("app-settings-scroll-body")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(props.scroll_handle)
                        .flex()
                        .flex_col()
                        .gap(theme::ui_rem(24.0))
                        .p(theme::ui_rem(20.0))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .justify_between()
                                .child(div().m3_type(typography::TITLE_LARGE).child("Settings"))
                                .child(
                                    m3::Button::new(
                                        "app-settings-close",
                                        "Close",
                                        m3::ButtonVariant::Tonal,
                                    )
                                    .focus(props.close_focus)
                                    .build(scheme, window, cx)
                                    .on_click(cx.listener(|root, _, window, cx| {
                                        root.close_app_settings();
                                        root.restore_focus_after_settings_close(window, cx);
                                        cx.notify();
                                    })),
                                ),
                        )
                        .children(app_settings_appearance_groups(&props, scheme, window, cx))
                        .child(app_settings_export_folder(&props, scheme, window, cx))
                        .child(
                            settings_group("Diagnostics", scheme)
                                .child(
                                    m3::SwitchRow::new(
                                        "app-settings-fps-meter",
                                        "Interface speed meter",
                                        props.show_fps_meter,
                                    )
                                    .focus(props.fps_meter_focus)
                                    .build(scheme, window, cx)
                                    .on_click(cx.listener(|root, _, window, cx| {
                                        root.toggle_fps_meter(&super::ToggleFpsMeter, window, cx);
                                    })),
                                )
                                .child(m3::caption(
                                    "Shows how fast the app redraws, not the frame rate of your video. F12 also shows it.",
                                    scheme,
                                )),
                        )
                        .child(div().flex_1())
                        .child(m3::caption(
                            format!("Scissors {SCISSORS_APP_VERSION}"),
                            scheme,
                        )),
                ),
        )
}

fn settings_group(label: &'static str, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(theme::ui_rem(6.0))
        .child(m3::section_heading(label, scheme))
}

fn settings_error(
    id: &'static str,
    message: &str,
    scheme: &ColorScheme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .role(gpui::Role::Alert)
        .aria_label(message.to_string())
        .m3_type(typography::BODY_SMALL)
        .text_color(color(scheme.error))
        .child(message.to_string())
}

/// The folder exports go to unless one of them picks another.
fn app_settings_export_folder(
    props: &AppSettingsSheetProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    settings_group("Export folder", scheme)
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::ui_rem(12.0))
                .h(theme::ui_rem(40.0))
                .pl(theme::ui_rem(12.0))
                .rounded(theme::ui_rem(shape::CORNER_SMALL))
                .bg(color(scheme.surface_container))
                .child(
                    div().flex_1().min_w_0().truncate().child(
                        props
                            .default_output_directory
                            .unwrap_or("No folder chosen")
                            .to_string(),
                    ),
                )
                .child(
                    m3::Button::new(
                        "app-settings-output-directory",
                        "Choose",
                        m3::ButtonVariant::Tonal,
                    )
                    .focus(props.output_directory_focus)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|_, _, window, cx| {
                        ScissorsRoot::prompt_default_output_folder(window, cx);
                    })),
                ),
        )
        .child(m3::caption(
            "Every project starts with this folder. You can change it for one export.",
            scheme,
        ))
        .when_some(props.output_directory_error, |this, error| {
            this.child(settings_error(
                "app-settings-output-directory-error",
                error,
                scheme,
            ))
        })
}

fn app_settings_appearance_groups(
    props: &AppSettingsSheetProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> [gpui::Div; 3] {
    let themes = [ColorTheme::Dark, ColorTheme::Light];
    let scales = [
        ScalePreset::Percent90,
        ScalePreset::Percent100,
        ScalePreset::Percent110,
        ScalePreset::Percent125,
    ];
    let theme = settings_group("Theme", scheme).child(
        m3::SegmentedButton::new("app-settings-theme", "Theme", ["Dark", "Light", "System"])
            .selected(if props.appearance.follow_system_theme {
                Some(2)
            } else {
                themes
                    .iter()
                    .position(|theme| *theme == props.appearance.color_theme)
            })
            .focus(props.theme_focuses)
            .on_select(cx.listener(move |root, index: &usize, window, cx| {
                if *index == 2 {
                    root.set_system_theme(window);
                } else {
                    root.set_color_theme(themes[*index]);
                }
                cx.notify();
            }))
            .build(scheme, window, cx),
    );
    let accent = app_settings_accent_color(props, scheme, window, cx);
    let size = settings_group("Interface size", scheme)
        .child(
            m3::SegmentedButton::new(
                "app-settings-ui-scale",
                "Interface size",
                scales.map(ScalePreset::display),
            )
            .selected(
                scales
                    .iter()
                    .position(|scale| *scale == props.appearance.ui_scale),
            )
            .focus(props.ui_scale_focuses)
            .on_select(cx.listener(move |root, index: &usize, window, cx| {
                if root.set_ui_scale(scales[*index]) {
                    window
                        .set_rem_size(px(crate::appearance::BASE_REM_PX * scales[*index].factor()));
                }
                cx.notify();
            }))
            .build(scheme, window, cx),
        )
        .child(m3::caption(
            if cfg!(target_os = "macos") {
                "Cmd + and Cmd − go from 80% to 200%. Cmd 0 goes back to 100%."
            } else {
                "Ctrl + and Ctrl − go from 80% to 200%. Ctrl 0 goes back to 100%."
            },
            scheme,
        ))
        .when_some(props.appearance_error, |this, error| {
            this.child(settings_error(
                "app-settings-appearance-error",
                error,
                scheme,
            ))
        });
    [theme, accent, size]
}

fn app_settings_accent_color(
    props: &AppSettingsSheetProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    use crate::appearance::AccentColor;
    let previews = crate::material::accent_preset_schemes(props.appearance.color_theme);
    settings_group("Accent color", scheme).child(
        div()
            .id("app-settings-accent-options")
            .role(gpui::Role::RadioGroup)
            .aria_label("Accent color")
            .flex()
            .justify_between()
            .children(
                AccentColor::PRESETS
                    .iter()
                    .enumerate()
                    .map(|(index, &(label, accent))| {
                        m3::ColorSwatch::new(
                            format!("app-settings-accent-{index}"),
                            label,
                            &previews[index],
                        )
                        .selected(props.appearance.accent_color == accent)
                        .focus(&props.accent_preset_focuses[index])
                        .build(scheme, window, cx)
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.set_accent_color(accent);
                            cx.notify();
                        }))
                    }),
            ),
    )
}

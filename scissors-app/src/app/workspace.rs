//! The editor window: the header, the library, preview, and inspector side by side, and the
//! timeline under them.
use super::inspector::{InspectorFocuses, InspectorProps, inspector_panel};
use super::library::{LibraryProps, library_panel};
use super::popup_menu::{MenuPlacement, MenuTarget, OpenMenu, popup_menu};
use super::project_file::ProjectHeaderProps;
use super::{
    ClickEvent, Context, FileQueue, InteractiveElement, IntoElement, ParentElement,
    PreviewPanelProps, ScissorsRoot, SettingsRenderState, SourceMetadataStore,
    StatefulInteractiveElement, Styled, Window, color, div, theme,
};
use super::{
    m3::{self, M3Text},
    preview_panel::{PreviewPanelParts, preview_panel},
};
use crate::material::{ColorScheme, Symbol, shape, typography};
use gpui::{AppContext, prelude::FluentBuilder, relative};

#[derive(Clone, Copy, Default)]
pub(super) struct WorkspaceState {
    /// The inspector tab, or [`LIBRARY_TOOL`] while no clip has been chosen.
    pub(super) tool: usize,
    /// The library's media kind filter.
    pub(super) filter: usize,
    pub(super) export_enabled: bool,
    /// The inspector's line about the source file is expanded.
    pub(super) source_details: bool,
    /// The project timeline's height in unscaled pixels, set by dragging the handle above it.
    /// `None` keeps the default.
    pub(super) timeline_height: Option<f32>,
}

pub(super) const LIBRARY_TOOL: usize = 0;

/// Space around the window's content, and between the panels in the top row.
const WINDOW_PADDING_X: f32 = 16.0;
const WINDOW_PADDING_Y: f32 = 14.0;
const PANEL_GAP: f32 = 14.0;

/// Unscaled pixel sizes of the resizable project timeline. The preview row above it keeps at
/// least `MIN_PREVIEW_HEIGHT`, so dragging can't push the preview out of the window.
const DEFAULT_TIMELINE_HEIGHT: f32 = 372.0;
const MIN_TIMELINE_HEIGHT: f32 = 210.0;
const MAX_TIMELINE_HEIGHT: f32 = 560.0;
const MIN_PREVIEW_HEIGHT: f32 = 240.0;
const TIMELINE_HANDLE_HEIGHT: f32 = 14.0;
/// One press of an arrow key on the handle.
const TIMELINE_RESIZE_STEP: f32 = 12.0;

/// Dragging the handle between the preview row and the timeline. `grab_y` is where the
/// pointer caught the handle, so the handle doesn't jump under it.
#[derive(Clone)]
struct TimelineResizeDrag {
    grab_y: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
}

/// The timeline height that puts the handle's top `handle_top` below the top of a workspace
/// body `body_height` tall, kept between the timeline minimum and the preview row's minimum.
fn resized_timeline_height(body_height: f32, handle_top: f32) -> f32 {
    let max = (body_height - MIN_PREVIEW_HEIGHT - TIMELINE_HANDLE_HEIGHT)
        .clamp(MIN_TIMELINE_HEIGHT, MAX_TIMELINE_HEIGHT);
    (body_height - handle_top - TIMELINE_HANDLE_HEIGHT).clamp(MIN_TIMELINE_HEIGHT, max)
}

/// The grab bar above the project timeline: drag or use the arrow keys to resize,
/// double-click to reset.
fn timeline_resize_handle(
    height: f32,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> impl IntoElement {
    let grab = std::rc::Rc::new(std::cell::Cell::new(gpui::px(0.0)));
    let ring = color(scheme.secondary);
    div()
        .id("timeline-resize-handle")
        .group("timeline-resize-handle")
        .role(gpui::Role::Splitter)
        .aria_label("Resize timeline")
        .aria_orientation(gpui::Orientation::Horizontal)
        .tab_index(0)
        .flex_none()
        .w_full()
        .h(theme::ui_rem(TIMELINE_HANDLE_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .gap(theme::ui_rem(3.0))
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .cursor_ns_resize()
        .focus_visible(move |style| style.border_2().border_color(ring))
        .on_click(cx.listener(|root, event: &ClickEvent, _, cx| {
            if event.click_count() == 2 {
                root.workspace_ui.timeline_height = None;
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
            let step = match event.keystroke.key.as_str() {
                "up" => TIMELINE_RESIZE_STEP,
                "down" => -TIMELINE_RESIZE_STEP,
                _ => return,
            };
            cx.stop_propagation();
            root.workspace_ui.timeline_height =
                Some((height + step).clamp(MIN_TIMELINE_HEIGHT, MAX_TIMELINE_HEIGHT));
            cx.notify();
        }))
        .on_drag(
            TimelineResizeDrag { grab_y: grab },
            |drag, position, _, cx| {
                drag.grab_y.set(position.y);
                cx.new(|_| super::project_timeline::MediaDragPreview)
            },
        )
        .children((0..2).map(|_| {
            div()
                .w(theme::ui_rem(9.0))
                .h(theme::ui_rem(4.0))
                .rounded_full()
                .bg(color(scheme.surface_container_highest))
                .group_hover("timeline-resize-handle", |style| {
                    style.bg(color(scheme.on_surface_variant))
                })
        }))
}

/// What the workspace draws, read from the root before rendering.
pub(super) struct WorkspaceProps<'a> {
    pub(super) state: WorkspaceState,
    pub(super) file_queue: &'a FileQueue,
    pub(super) settings: &'a SettingsRenderState<'a>,
    pub(super) assets: &'a super::media_assets::MediaAssetsState,
    pub(super) metadata: &'a SourceMetadataStore,
    pub(super) drag: &'a super::DragDropUiState,
    pub(super) focuses: InspectorFocuses<'a>,
    pub(super) header: HeaderProps<'a>,
}

#[derive(Clone, Copy)]
pub(super) struct HeaderProps<'a> {
    pub(super) project: &'a ProjectHeaderProps,
    pub(super) menu: Option<&'a OpenMenu>,
    pub(super) can_undo: bool,
    pub(super) can_redo: bool,
    /// An export is running, `0.0..=1.0` done.
    pub(super) export_progress: Option<f32>,
}

#[expect(
    clippy::too_many_lines,
    reason = "The workspace places every panel and the handle between them."
)]
pub(super) fn workspace_view(
    props: &WorkspaceProps<'_>,
    preview_props: PreviewPanelProps<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &props.settings.scheme;
    let state = props.state;
    let project = preview_props.project;
    let library = library_panel(
        LibraryProps {
            queue: project.map_or(props.file_queue, |project| &project.library),
            filter: state.filter,
            assets: props.assets,
            metadata: props.metadata,
            project,
            delete_enabled: project.is_none_or(|project| project.timeline.enabled),
            drag: props.drag,
            tooltip_visible_id: props.settings.tooltip_visible_id,
        },
        scheme,
        window,
        cx,
    );
    let PreviewPanelParts {
        preview,
        timeline,
        state: shell,
    } = preview_panel(props.file_queue, props.settings, preview_props, window, cx);
    let inspector = inspector_panel(
        InspectorProps {
            file: props.file_queue.selected_file(),
            settings: props.settings,
            preview: &shell,
            project,
            assets: props.assets,
            library_metadata: props.metadata,
            tab: state.tool,
            details: state.source_details,
            focuses: props.focuses,
        },
        window,
        cx,
    );
    let timeline_height = state.timeline_height.unwrap_or(DEFAULT_TIMELINE_HEIGHT);
    let panels = div()
        .flex_1()
        .min_h(theme::ui_rem(if project.is_some() {
            MIN_PREVIEW_HEIGHT
        } else {
            0.0
        }))
        .flex()
        .gap(theme::ui_rem(PANEL_GAP))
        .child(side_column(0.20, 280.0, 360.0, library))
        .child(preview.flex_1().min_w_0())
        .child(side_column(0.21, 288.0, 380.0, inspector));
    let body = div()
        .id("workspace-body")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .on_drag_move(cx.listener(
            |root, event: &gpui::DragMoveEvent<TimelineResizeDrag>, window, cx| {
                let scale = window.rem_size().as_f32() / crate::appearance::BASE_REM_PX;
                let handle_top =
                    event.event.position.y - event.bounds.origin.y - event.drag(cx).grab_y.get();
                let height = resized_timeline_height(
                    event.bounds.size.height.as_f32() / scale,
                    handle_top.as_f32() / scale,
                );
                if root.workspace_ui.timeline_height != Some(height) {
                    root.workspace_ui.timeline_height = Some(height);
                    cx.notify();
                }
            },
        ))
        .child(panels)
        .map(|body| {
            if project.is_some() {
                // The timeline gives up height before the preview row drops below its minimum.
                body.child(timeline_resize_handle(timeline_height, scheme, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .h(theme::ui_rem(timeline_height))
                            .min_h(theme::ui_rem(MIN_TIMELINE_HEIGHT))
                            .flex_shrink()
                            .child(timeline),
                    )
            } else {
                body.child(
                    div()
                        .flex_none()
                        .min_w_0()
                        .mt(theme::ui_rem(PANEL_GAP))
                        .child(timeline),
                )
            }
        });
    div()
        .size_full()
        .flex()
        .flex_col()
        .min_h_0()
        .px(theme::ui_rem(WINDOW_PADDING_X))
        .py(theme::ui_rem(WINDOW_PADDING_Y))
        .bg(color(scheme.surface))
        .text_color(color(scheme.on_surface))
        .m3_type(typography::BODY_MEDIUM)
        .child(project_header(
            props.header,
            state.export_enabled,
            scheme,
            window,
            cx,
        ))
        .child(body)
}

/// A panel in a column that takes a share of the window, within limits.
fn side_column(share: f32, min: f32, max: f32, panel: impl IntoElement) -> gpui::Div {
    div()
        .relative()
        .flex_none()
        .w(relative(share))
        .min_w(theme::ui_rem(min))
        .max_w(theme::ui_rem(max))
        .h_full()
        .min_h_0()
        // Absolute, because GPUI lays contents out for the width before the limits apply.
        .child(div().absolute().inset_0().child(panel))
}

const FILE_MENU_ITEMS: usize = 5;

fn file_menu_items(busy: bool) -> Vec<m3::MenuItem> {
    let shortcut = |keys: &str| {
        if cfg!(target_os = "macos") {
            keys.replace("Ctrl", "Cmd")
        } else {
            keys.to_string()
        }
    };
    vec![
        m3::MenuItem::new("New project")
            .shortcut(shortcut("Ctrl N"))
            .enabled(!busy),
        m3::MenuItem::new("Open")
            .shortcut(shortcut("Ctrl O"))
            .enabled(!busy),
        m3::MenuItem::new("Add a folder of media").enabled(!busy),
        m3::MenuItem::new("Save").shortcut(shortcut("Ctrl S")),
        m3::MenuItem::new("Save as").shortcut(shortcut("Ctrl Shift S")),
    ]
}

#[expect(
    clippy::too_many_lines,
    reason = "The header holds the file menu, the history buttons and export."
)]
fn project_header(
    props: HeaderProps<'_>,
    export_enabled: bool,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let busy = props.export_progress.is_some();
    let file_button = m3::Button::new(
        "workspace-file-menu",
        props.project.title.clone(),
        m3::ButtonVariant::Text,
    )
    .trailing_icon(Symbol::ArrowDropDown)
    .build(scheme, window, cx)
    .m3_type(typography::PROJECT_TITLE)
    .on_click(cx.listener(|root, event: &ClickEvent, window, cx| {
        root.toggle_menu(MenuTarget::File, FILE_MENU_ITEMS, event, window, cx);
    }));
    let menu = popup_menu(
        props.menu,
        MenuTarget::File,
        "workspace-file-menu-items",
        file_menu_items(busy),
        MenuPlacement::Below(46.0),
        220.0,
        |root, index, window, cx| match index {
            0 => root.request_new_project(cx),
            1 => root.request_open_project(window, cx),
            2 => ScissorsRoot::prompt_add_source_folder(window, cx),
            3 => root.save_project(false, window, cx),
            _ => root.save_project(true, window, cx),
        },
        scheme,
        window,
        cx,
    );
    let undo = m3::Button::new("timeline-undo", "Undo", m3::ButtonVariant::Tonal)
        .icon(Symbol::Undo)
        .enabled(props.can_undo && !busy)
        .build(scheme, window, cx)
        .on_click(cx.listener(|root, _, _, cx| {
            if root.undo_timeline_edit() {
                cx.notify();
            }
        }));
    let redo = m3::Button::new("timeline-redo", "Redo", m3::ButtonVariant::Tonal)
        .icon(Symbol::Redo)
        .enabled(props.can_redo && !busy)
        .build(scheme, window, cx)
        .on_click(cx.listener(|root, _, _, cx| {
            if root.redo_timeline_edit() {
                cx.notify();
            }
        }));
    let settings = m3::Button::new("titlebar-settings", "Settings", m3::ButtonVariant::Tonal)
        .build(scheme, window, cx)
        .px(theme::ui_rem(16.0))
        .on_click(cx.listener(|root, _, _, cx| {
            root.open_app_settings();
            cx.notify();
        }));
    let export = match props.export_progress {
        None => m3::Button::new("workspace-export", "Export", m3::ButtonVariant::Filled)
            .enabled(export_enabled)
            .build(scheme, window, cx)
            .px(theme::ui_rem(20.0)),
        Some(progress) => m3::Button::new(
            "workspace-export",
            format!("Exporting {:.0}%", progress * 100.0),
            m3::ButtonVariant::Tonal,
        )
        .progress(progress)
        .build(scheme, window, cx)
        .min_w(theme::ui_rem(158.0)),
    };
    let export = export
        .ml(theme::ui_rem(8.0))
        .on_click(cx.listener(|root, _, _, cx| {
            if root.open_export_dialog() {
                cx.notify();
            }
        }));
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::ui_rem(6.0))
        .mb(theme::ui_rem(14.0))
        .when(cfg!(target_os = "macos"), |header| {
            // The window's own close, minimize, and zoom buttons sit here.
            header.pl(theme::ui_rem(
                crate::TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_PLACEHOLDER_WIDTH,
            ))
        })
        .child(
            div()
                .relative()
                .flex_none()
                .max_w(relative(0.4))
                .ml(theme::ui_rem(-12.0))
                .child(file_button.max_w_full().overflow_hidden())
                .children(menu),
        )
        .child(
            super::chrome::titlebar_drag_surface(cx)
                .flex_1()
                .min_w_0()
                .h(theme::ui_rem(40.0))
                .flex()
                .items_center()
                .m3_type(typography::BODY_SMALL)
                .child(props.project.error.clone().map_or_else(
                    || {
                        div()
                            .truncate()
                            .text_color(color(scheme.on_surface_variant))
                            .child(props.project.note.clone())
                    },
                    |error| {
                        div()
                            .truncate()
                            .text_color(color(scheme.error))
                            .child(error)
                    },
                )),
        )
        .child(undo)
        .child(redo)
        .child(settings)
        .child(export)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_resizing_follows_the_handle_within_both_minimums() {
        assert!((resized_timeline_height(800.0, 400.0) - 386.0).abs() < f32::EPSILON);
        assert!((resized_timeline_height(800.0, 780.0) - MIN_TIMELINE_HEIGHT).abs() < f32::EPSILON);
        // The preview row keeps its minimum before the timeline reaches its own limit.
        assert!((resized_timeline_height(700.0, 0.0) - 446.0).abs() < f32::EPSILON);
        assert!((resized_timeline_height(1200.0, 0.0) - MAX_TIMELINE_HEIGHT).abs() < f32::EPSILON);
        // A body too short for both keeps the timeline minimum.
        assert!((resized_timeline_height(300.0, 0.0) - MIN_TIMELINE_HEIGHT).abs() < f32::EPSILON);
    }

    #[test]
    fn replacing_the_project_waits_for_the_export() {
        assert_eq!(file_menu_items(false).len(), FILE_MENU_ITEMS);
        assert_eq!(file_menu_items(true).len(), FILE_MENU_ITEMS);
    }
}

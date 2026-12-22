use super::*;
use crate::material::ColorScheme;
use crate::numeric::unit_f64_to_f32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PreviewOverlayDrag {
    pub(super) handle: OverlayDragHandle,
    pub(super) width: f64,
    pub(super) height: f64,
}

pub(in crate::app) fn preview_overlay_layer(
    state: &PreviewShellState,
    cx: &Context<ScissorsRoot>,
) -> Option<gpui::Stateful<gpui::Div>> {
    const GRIPS: [OverlayDragHandle; 4] = [
        OverlayDragHandle::NorthWest,
        OverlayDragHandle::NorthEast,
        OverlayDragHandle::SouthEast,
        OverlayDragHandle::SouthWest,
    ];
    let scheme = &state.scheme;
    let overlay = state.overlay.overlay.as_ref()?;
    if !overlay.enabled || overlay.path.is_empty() {
        return None;
    }

    let (width, height) = preview_overlay_render_size(state, overlay);
    let left = (overlay.x - width / 2.0).clamp(0.0, 1.0);
    let top = (overlay.y - height / 2.0).clamp(0.0, 1.0);
    let drag = |handle| PreviewOverlayDrag {
        handle,
        width,
        height,
    };

    let layer = div()
        .id("preview-overlay-layer")
        .absolute()
        .left(relative(unit_f64_to_f32(left)))
        .top(relative(unit_f64_to_f32(top)))
        .w(relative(unit_f64_to_f32(width)))
        .h(relative(unit_f64_to_f32(height)))
        .child(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .opacity(unit_f64_to_f32(overlay.opacity))
                .child(
                    img(PathBuf::from(overlay.path.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
        );
    if !state.overlay.overlay_mode {
        return Some(layer);
    }

    let layer = layer
        .cursor_move()
        // GPUI paints a parent's border after its children, so the outline is a child to stay
        // below the grips.
        .child(
            div()
                .absolute()
                .inset_0()
                .border_2()
                .border_color(color(scheme.on_media_scrim)),
        )
        .child(frame_tag(
            format!("{:.0}% wide", overlay.width * 100.0),
            scheme,
        ));
    Some(
        overlay_control(
            layer,
            drag(OverlayDragHandle::Move),
            "Move overlay image",
            state.media,
            scheme,
            cx,
        )
        .children(GRIPS.map(|handle| {
            let grip = overlay_handle_cursor(
                frame_grip(overlay_grip(handle), scheme).id(format!(
                    "preview-overlay-handle-{}",
                    overlay_handle_id(handle)
                )),
                handle,
            );
            overlay_control(
                grip,
                drag(handle),
                overlay_handle_label(handle),
                state.media,
                scheme,
                cx,
            )
        })),
    )
}

pub(super) fn overlay_drag_point_from_bounds(
    position: gpui::Point<Pixels>,
    bounds: Bounds<Pixels>,
    drag: PreviewOverlayDrag,
) -> OverlayDragPoint {
    let point = normalized_point_from_bounds(position, bounds);
    OverlayDragPoint {
        x: point.x,
        y: point.y,
        width: Some(drag.width),
        height: Some(drag.height),
    }
}

fn preview_overlay_render_size(state: &PreviewShellState, overlay: &PreviewOverlay) -> (f64, f64) {
    let width = overlay.width.clamp(MIN_OVERLAY_WIDTH, MAX_OVERLAY_WIDTH);
    let height = width * preview_overlay_height_ratio(state);
    (width, height.clamp(MIN_OVERLAY_WIDTH, 1.0))
}

fn preview_overlay_height_ratio(state: &PreviewShellState) -> f64 {
    let overlay_ratio = state
        .overlay
        .image_dimensions
        .map_or(1.0, PreviewOverlayImageDimensions::height_over_width);
    let media_ratio = state.media.map_or(1.0, |media| {
        if media.height == 0 {
            1.0
        } else {
            f64::from(media.width) / f64::from(media.height)
        }
    });
    overlay_ratio * media_ratio
}

/// Dragging, keys and accessibility shared by the overlay image and its grips.
fn overlay_control(
    element: gpui::Stateful<gpui::Div>,
    drag: PreviewOverlayDrag,
    label: &'static str,
    media: Option<PreviewMediaRenderState>,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let handle = drag.handle;
    let element = element.on_drag(drag, |_drag, _position, _window, cx| {
        cx.new(|_| PreviewTimelineDragPreview)
    });
    apply_accessible_button(element, label, true, scheme)
        .aria_description(overlay_keyboard_description())
        .on_key_down(
            cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let changed = match key {
                    "enter" | "escape" => {
                        let changed = root.finish_overlay_editor();
                        root.focus_registered_control("preview-tool-overlay", window, cx);
                        changed
                    }
                    "delete" | "backspace" => {
                        let changed = root.remove_selected_overlay();
                        root.focus_registered_control("preview-tool-overlay", window, cx);
                        changed
                    }
                    "+" | "=" | "plus" => {
                        root.nudge_selected_overlay_size(OverlaySizeDirection::Increase, media)
                    }
                    "-" | "minus" => {
                        root.nudge_selected_overlay_size(OverlaySizeDirection::Decrease, media)
                    }
                    _ => root.adjust_preview_overlay_from_keyboard_with_step(
                        handle,
                        key,
                        media,
                        event.keystroke.modifiers.shift,
                    ),
                };
                if changed {
                    cx.notify();
                }
                if overlay_keyboard_key_is_handled(key) {
                    cx.stop_propagation();
                }
            }),
        )
}

const fn overlay_grip(handle: OverlayDragHandle) -> DragHandle {
    match handle {
        OverlayDragHandle::Move => DragHandle::Move,
        OverlayDragHandle::NorthWest => DragHandle::NorthWest,
        OverlayDragHandle::NorthEast => DragHandle::NorthEast,
        OverlayDragHandle::SouthEast => DragHandle::SouthEast,
        OverlayDragHandle::SouthWest => DragHandle::SouthWest,
    }
}

fn overlay_handle_cursor(
    handle: gpui::Stateful<gpui::Div>,
    drag_handle: OverlayDragHandle,
) -> gpui::Stateful<gpui::Div> {
    match drag_handle {
        OverlayDragHandle::NorthWest | OverlayDragHandle::SouthEast => handle.cursor_nwse_resize(),
        OverlayDragHandle::NorthEast | OverlayDragHandle::SouthWest => handle.cursor_nesw_resize(),
        OverlayDragHandle::Move => handle.cursor_grab(),
    }
}

const fn overlay_handle_id(handle: OverlayDragHandle) -> &'static str {
    match handle {
        OverlayDragHandle::Move => "move",
        OverlayDragHandle::NorthWest => "nw",
        OverlayDragHandle::NorthEast => "ne",
        OverlayDragHandle::SouthEast => "se",
        OverlayDragHandle::SouthWest => "sw",
    }
}

const fn overlay_handle_label(handle: OverlayDragHandle) -> &'static str {
    match handle {
        OverlayDragHandle::Move => "Move overlay image",
        OverlayDragHandle::NorthWest => "Resize overlay top left corner",
        OverlayDragHandle::NorthEast => "Resize overlay top right corner",
        OverlayDragHandle::SouthEast => "Resize overlay bottom right corner",
        OverlayDragHandle::SouthWest => "Resize overlay bottom left corner",
    }
}

fn overlay_keyboard_key_is_handled(key: &str) -> bool {
    matches!(
        key,
        "left"
            | "right"
            | "up"
            | "down"
            | "enter"
            | "escape"
            | "delete"
            | "backspace"
            | "+"
            | "="
            | "plus"
            | "-"
            | "minus"
    )
}

const fn overlay_keyboard_description() -> &'static str {
    "Use arrow keys to move or resize the overlay. Hold Shift for a larger step. Press plus or minus to resize, Enter or Escape to finish, or Delete to remove."
}

pub(in crate::app) fn overlay_opacity_for_key(value: f64, key: &str) -> Option<f64> {
    let next = match key {
        "left" | "down" => value - 0.01,
        "right" | "up" => value + 0.01,
        "pageup" => value - 0.10,
        "pagedown" => value + 0.10,
        "home" => 0.0,
        "end" => 1.0,
        _ => return None,
    };

    Some(next.clamp(0.0, 1.0))
}

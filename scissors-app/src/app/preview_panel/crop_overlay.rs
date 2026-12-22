use super::*;
use crate::app::m3;
use crate::material::ColorScheme;
use crate::numeric::unit_f64_to_f32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum FlipAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PreviewCropDrag {
    pub(super) handle: DragHandle,
}

/// The crop frame over the picture: everything outside it dimmed, thirds, and grips to resize.
pub(in crate::app) fn preview_crop_overlay(
    state: &PreviewShellState,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    const GRIPS: [DragHandle; 8] = [
        DragHandle::NorthWest,
        DragHandle::North,
        DragHandle::NorthEast,
        DragHandle::East,
        DragHandle::SouthEast,
        DragHandle::South,
        DragHandle::SouthWest,
        DragHandle::West,
    ];
    let scheme = &state.scheme;
    let rect = preview_crop_visual_rect(&state.crop);
    let x = unit_f64_to_f32(rect.x);
    let y = unit_f64_to_f32(rect.y);
    let width = unit_f64_to_f32(rect.width);
    let height = unit_f64_to_f32(rect.height);
    let right = (x + width).min(1.0);
    let bottom = (y + height).min(1.0);
    let third = |vertical: bool, at: f32| {
        let line = div()
            .absolute()
            .bg(color(scheme.on_media_scrim.with_alpha(0.4)));
        if vertical {
            line.top_0().bottom_0().left(relative(at)).w(px(1.0))
        } else {
            line.left_0().right_0().top(relative(at)).h(px(1.0))
        }
    };
    let tag = state.crop.draft_size.map(|size| {
        frame_tag(format!("{} × {}", size.width, size.height), scheme)
            .debug_selector(|| "preview-crop-size".to_string())
    });

    div()
        .absolute()
        .inset_0()
        .child(crop_mask_rect(0.0, 0.0, 1.0, y, scheme))
        .child(crop_mask_rect(0.0, y, x, height, scheme))
        .child(crop_mask_rect(right, y, 1.0 - right, height, scheme))
        .child(crop_mask_rect(0.0, bottom, 1.0, 1.0 - bottom, scheme))
        .child(
            crop_frame(x, y, width, height, scheme, cx)
                .child(third(true, 1.0 / 3.0))
                .child(third(true, 2.0 / 3.0))
                .child(third(false, 1.0 / 3.0))
                .child(third(false, 2.0 / 3.0))
                .children(tag)
                .children(GRIPS.map(|handle| preview_crop_handle(handle, scheme, cx))),
        )
}

pub(in crate::app) fn preview_crop_visual_rect(state: &PreviewCropRenderState) -> CropRect {
    let rect = state.draft_crop.unwrap_or_else(default_crop_rect);
    clamp_rect(transform_crop_rect(
        rect,
        PreviewRotation::from(state.rotation.as_str()),
        state.flip_horizontal,
        state.flip_vertical,
        false,
    ))
}

fn crop_mask_rect(left: f32, top: f32, width: f32, height: f32, scheme: &ColorScheme) -> gpui::Div {
    div()
        .absolute()
        .left(relative(left.clamp(0.0, 1.0)))
        .top(relative(top.clamp(0.0, 1.0)))
        .w(relative(width.clamp(0.0, 1.0)))
        .h(relative(height.clamp(0.0, 1.0)))
        .bg(color(scheme.media_scrim.with_alpha(0.72)))
}

/// The size of a frame on the picture, along its bottom edge.
pub(super) fn frame_tag(text: String, scheme: &ColorScheme) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(theme::ui_rem(10.0))
        .flex()
        .justify_center()
        .child(m3::media_tag(text, scheme).flex_none())
}

/// The mark and pointer target of one grip, inside the frame it resizes.
pub(super) fn frame_grip(handle: DragHandle, scheme: &ColorScheme) -> gpui::Div {
    const TARGET: f32 = 28.0;
    const CORNER: f32 = 18.0;
    const EDGE: f32 = 22.0;
    const THICKNESS: f32 = 4.0;
    let ink = color(scheme.on_media_scrim);
    let thickness = theme::ui_rem(THICKNESS);
    let target = div().absolute().size(theme::ui_rem(TARGET));
    let corner = div()
        .absolute()
        .size(theme::ui_rem(CORNER))
        .border_color(ink);
    let edge = div().absolute().bg(ink);
    let middle = theme::ui_rem(-TARGET / 2.0);
    let inset = theme::ui_rem((TARGET - EDGE) / 2.0);
    let across = |edge: gpui::Div| edge.left(inset).w(theme::ui_rem(EDGE)).h(thickness);
    let down = |edge: gpui::Div| edge.top(inset).h(theme::ui_rem(EDGE)).w(thickness);
    match handle {
        DragHandle::Move => target,
        DragHandle::NorthWest => target.left_0().top_0().child(
            corner
                .left_0()
                .top_0()
                .border_l(thickness)
                .border_t(thickness),
        ),
        DragHandle::NorthEast => target.right_0().top_0().child(
            corner
                .right_0()
                .top_0()
                .border_r(thickness)
                .border_t(thickness),
        ),
        DragHandle::SouthWest => target.left_0().bottom_0().child(
            corner
                .left_0()
                .bottom_0()
                .border_l(thickness)
                .border_b(thickness),
        ),
        DragHandle::SouthEast => target.right_0().bottom_0().child(
            corner
                .right_0()
                .bottom_0()
                .border_r(thickness)
                .border_b(thickness),
        ),
        DragHandle::North => target
            .top_0()
            .left(relative(0.5))
            .ml(middle)
            .child(across(edge.top_0())),
        DragHandle::South => target
            .bottom_0()
            .left(relative(0.5))
            .ml(middle)
            .child(across(edge.bottom_0())),
        DragHandle::West => target
            .left_0()
            .top(relative(0.5))
            .mt(middle)
            .child(down(edge.left_0())),
        DragHandle::East => target
            .right_0()
            .top(relative(0.5))
            .mt(middle)
            .child(down(edge.right_0())),
    }
}

/// The crop rectangle itself. Dragging inside it moves the crop.
fn crop_frame(
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let frame = div()
        .id("preview-crop-move-handle")
        .absolute()
        .left(relative(left.clamp(0.0, 1.0)))
        .top(relative(top.clamp(0.0, 1.0)))
        .w(relative(width.clamp(0.0, 1.0)))
        .h(relative(height.clamp(0.0, 1.0)))
        .cursor_move()
        .child(
            div()
                .absolute()
                .inset_0()
                .border_1()
                .border_color(color(scheme.on_media_scrim)),
        );
    crop_control(frame, DragHandle::Move, scheme, cx)
}

fn preview_crop_handle(
    handle: DragHandle,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let grip = crop_handle_cursor(
        frame_grip(handle, scheme).id(format!("preview-crop-handle-{}", crop_handle_id(handle))),
        handle,
    );
    crop_control(grip, handle, scheme, cx)
}

/// Dragging, keys and accessibility shared by the crop frame and its grips.
fn crop_control(
    element: gpui::Stateful<gpui::Div>,
    handle: DragHandle,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let element = element.on_drag(
        PreviewCropDrag { handle },
        |_drag, _position, _window, cx| cx.new(|_| PreviewTimelineDragPreview),
    );
    apply_accessible_button(element, crop_handle_label(handle), true, scheme)
        .aria_description(crop_keyboard_description())
        .on_key_down(
            cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let changed = match key {
                    "enter" => {
                        let changed = root.apply_selected_crop();
                        root.focus_registered_control("preview-tool-crop", window, cx);
                        changed
                    }
                    "escape" => {
                        let changed = root.toggle_selected_crop_mode();
                        root.focus_registered_control("preview-tool-crop", window, cx);
                        changed
                    }
                    "delete" | "backspace" => root.reset_preview_crop_selection(),
                    _ => root.adjust_preview_crop_from_keyboard_with_step(
                        handle,
                        key,
                        event.keystroke.modifiers.shift,
                    ),
                };
                if changed {
                    cx.notify();
                }
                if crop_keyboard_key_is_handled(handle, key)
                    || matches!(key, "enter" | "escape" | "delete" | "backspace")
                {
                    cx.stop_propagation();
                }
            }),
        )
}

pub(in crate::app) fn crop_handle_cursor(
    handle: gpui::Stateful<gpui::Div>,
    drag_handle: DragHandle,
) -> gpui::Stateful<gpui::Div> {
    match crop_handle_screen_cursor(drag_handle) {
        "ns-resize" => handle.cursor_ns_resize(),
        "ew-resize" => handle.cursor_ew_resize(),
        "nesw-resize" => handle.cursor_nesw_resize(),
        "nwse-resize" => handle.cursor_nwse_resize(),
        _ => handle.cursor_grab(),
    }
}

pub(in crate::app) const fn crop_handle_screen_cursor(drag_handle: DragHandle) -> &'static str {
    crate::preview::handle_cursor(drag_handle, false)
}

pub(in crate::app) const fn crop_handle_id(handle: DragHandle) -> &'static str {
    match handle {
        DragHandle::Move => "move",
        DragHandle::North => "n",
        DragHandle::South => "s",
        DragHandle::East => "e",
        DragHandle::West => "w",
        DragHandle::NorthEast => "ne",
        DragHandle::NorthWest => "nw",
        DragHandle::SouthEast => "se",
        DragHandle::SouthWest => "sw",
    }
}

pub(in crate::app) const fn crop_handle_label(handle: DragHandle) -> &'static str {
    match handle {
        DragHandle::Move => "Move crop selection",
        DragHandle::North => "Resize crop top edge",
        DragHandle::South => "Resize crop bottom edge",
        DragHandle::East => "Resize crop right edge",
        DragHandle::West => "Resize crop left edge",
        DragHandle::NorthEast => "Resize crop top right corner",
        DragHandle::NorthWest => "Resize crop top left corner",
        DragHandle::SouthEast => "Resize crop bottom right corner",
        DragHandle::SouthWest => "Resize crop bottom left corner",
    }
}

fn crop_keyboard_key_is_handled(handle: DragHandle, key: &str) -> bool {
    let horizontal = matches!(
        handle,
        DragHandle::Move
            | DragHandle::East
            | DragHandle::West
            | DragHandle::NorthEast
            | DragHandle::NorthWest
            | DragHandle::SouthEast
            | DragHandle::SouthWest
    );
    let vertical = matches!(
        handle,
        DragHandle::Move
            | DragHandle::North
            | DragHandle::South
            | DragHandle::NorthEast
            | DragHandle::NorthWest
            | DragHandle::SouthEast
            | DragHandle::SouthWest
    );

    matches!(key, "left" | "right") && horizontal || matches!(key, "up" | "down") && vertical
}

const fn crop_keyboard_description() -> &'static str {
    "Use arrow keys to adjust the crop. Hold Shift for a larger step. Press Enter to apply, Escape to exit, or Delete to reset."
}

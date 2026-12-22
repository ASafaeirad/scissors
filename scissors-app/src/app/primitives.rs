use super::{
    App, InteractiveElement, MouseButton, Rgba, StatefulInteractiveElement, Window, hover_motion,
    retarget_hover_motion, theme,
};

pub(super) struct ButtonMotion {
    pub(super) hover_transition: gpui::Transition<f32>,
    pressed: gpui::Entity<bool>,
}

pub(super) fn button_motion(
    id: impl Into<String>,
    window: &mut Window,
    cx: &mut App,
) -> ButtonMotion {
    let id = id.into();
    ButtonMotion {
        hover_transition: hover_motion(id.clone(), window, cx),
        // GPUI refreshes after mouse-down, so pressed state must outlive render closures.
        pressed: window.use_keyed_state(format!("{id}-pressed"), cx, |_window, _cx| false),
    }
}

pub(super) fn apply_button_motion(
    button: gpui::Stateful<gpui::Div>,
    motion: ButtonMotion,
    enabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let hover_transition = motion.hover_transition.clone();
    let pressed = motion.pressed.clone();
    let button = button.on_hover(move |hover, _window, cx| {
        let pressed = *pressed.read(cx);
        if let Some(target) = button_motion_hover_target(enabled, *hover, pressed) {
            retarget_hover_motion(&hover_transition, target, cx);
        }
    });

    let pressed = motion.pressed.clone();
    let button = button.on_mouse_down(MouseButton::Left, move |_, window, cx| {
        if enabled {
            set_button_pressed(&pressed, true, cx);
        }
        button_mouse_down(enabled, window, cx);
    });

    let pressed = motion.pressed.clone();
    let button = button.capture_any_mouse_up(move |event, _window, cx| {
        if event.button == MouseButton::Left {
            set_button_pressed(&pressed, false, cx);
            // Release before click listeners run: they may stop propagation while updating the
            // selected state, which would prevent a bubble-phase mouse-up handler from running.
        }
    });

    let hover_transition = motion.hover_transition;
    let pressed = motion.pressed;
    button.on_mouse_up_out(MouseButton::Left, move |_, _window, cx| {
        set_button_pressed(&pressed, false, cx);
        retarget_hover_motion(&hover_transition, false, cx);
    })
}

fn set_button_pressed(pressed: &gpui::Entity<bool>, is_pressed: bool, cx: &mut App) {
    if *pressed.read(cx) != is_pressed {
        pressed.update(cx, |pressed, cx| {
            *pressed = is_pressed;
            cx.notify();
        });
    }
}

const fn button_motion_hover_target(enabled: bool, hovered: bool, pressed: bool) -> Option<bool> {
    if pressed {
        None
    } else {
        Some(enabled && hovered)
    }
}

pub(super) fn button_mouse_down(enabled: bool, window: &mut Window, cx: &mut App) {
    if enabled {
        window.prevent_default();
    } else {
        cx.stop_propagation();
    }
}

pub(super) const fn color(token: theme::RgbaToken) -> Rgba {
    Rgba {
        r: token.red,
        g: token.green,
        b: token.blue,
        a: token.alpha,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_motion_hover_target_ignores_synthetic_changes_while_pressed() {
        let cases = [
            (true, true, false, Some(true)),
            (true, false, false, Some(false)),
            (false, true, false, Some(false)),
            (true, true, true, None),
            (true, false, true, None),
        ];

        for (enabled, hovered, pressed, expected) in cases {
            assert_eq!(
                button_motion_hover_target(enabled, hovered, pressed),
                expected,
                "hover target mismatch for enabled={enabled}, hovered={hovered}, pressed={pressed}"
            );
        }
    }
}

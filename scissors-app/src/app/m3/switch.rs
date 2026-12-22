use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Text, Styled, Window, apply_accessible,
    color, div, lerp_unclamped, m3_transition, mix_color, theme,
};
use crate::material::{motion, shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};

/// Track and handle geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SwitchMetrics {
    width: f32,
    height: f32,
    corner: f32,
    handle: f32,
    handle_corner: f32,
}

/// A standalone switch.
const LARGE: SwitchMetrics = SwitchMetrics {
    width: 44.0,
    height: 26.0,
    corner: 8.0,
    handle: 20.0,
    handle_corner: 5.0,
};
/// The switch at the end of a [`SwitchRow`].
const COMPACT: SwitchMetrics = SwitchMetrics {
    width: 34.0,
    height: 20.0,
    corner: 10.0,
    handle: 14.0,
    handle_corner: 7.0,
};

impl SwitchMetrics {
    /// The handle keeps the same distance from the track on every side.
    const fn inset(self) -> f32 {
        (self.height - self.handle) / 2.0
    }

    const fn travel(self) -> f32 {
        self.width - self.handle - 2.0 * self.inset()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SwitchColors {
    track: theme::RgbaToken,
    handle: theme::RgbaToken,
}

const fn switch_colors(checked: bool, enabled: bool, scheme: &ColorScheme) -> SwitchColors {
    match (checked, enabled) {
        (true, true) => SwitchColors {
            track: scheme.primary,
            handle: scheme.on_primary,
        },
        (false, true) => SwitchColors {
            track: scheme.surface_container_highest,
            handle: scheme.on_surface,
        },
        (true, false) => SwitchColors {
            track: scheme.on_surface_variant,
            handle: scheme.surface_container,
        },
        (false, false) => SwitchColors {
            track: scheme.surface_container_highest,
            handle: scheme.on_surface_variant,
        },
    }
}

fn switch_track(
    id: &SharedString,
    checked: bool,
    enabled: bool,
    metrics: SwitchMetrics,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let off = switch_colors(false, enabled, scheme);
    let on = switch_colors(true, enabled, scheme);
    let progress = m3_transition(
        format!("{id}-handle-motion"),
        checked,
        motion::SHORT_4,
        motion::STANDARD,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    div()
        .relative()
        .flex_none()
        .w(theme::ui_rem(metrics.width))
        .h(theme::ui_rem(metrics.height))
        .rounded(theme::ui_rem(metrics.corner))
        .bg(mix_color(off.track, on.track, progress))
        .child(
            div()
                .absolute()
                .top(theme::ui_rem(metrics.inset()))
                .left(theme::ui_rem(lerp_unclamped(
                    metrics.inset(),
                    metrics.inset() + metrics.travel(),
                    progress,
                )))
                .size(theme::ui_rem(metrics.handle))
                .rounded(theme::ui_rem(metrics.handle_corner))
                .bg(mix_color(off.handle, on.handle, progress)),
        )
}

/// A 44×26 switch. Render its visible label next to it, or use [`SwitchRow`].
pub(in crate::app) struct Switch {
    id: SharedString,
    label: SharedString,
    checked: bool,
    enabled: bool,
    focus: Option<FocusHandle>,
}

impl Switch {
    /// `label` is announced to assistive tech.
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        checked: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            enabled: true,
            focus: None,
        }
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            label,
            checked,
            enabled,
            focus,
        } = self;
        let interaction = Interaction::new(&id, window, cx);
        let track = switch_track(&id, checked, enabled, LARGE, scheme, window, cx);
        let switch = div()
            .id(id)
            .flex_none()
            .rounded(theme::ui_rem(LARGE.corner))
            .when(enabled, gpui::Styled::cursor_pointer)
            .child(track);
        let switch = interaction.apply(switch, enabled);
        apply_accessible(switch, Role::Switch, label, enabled, focus.as_ref(), scheme)
            .aria_toggled(Toggled::from(checked))
    }
}

/// A 40px filled row with a label and a switch. The whole row is the target.
pub(in crate::app) struct SwitchRow {
    id: SharedString,
    label: SharedString,
    checked: bool,
    enabled: bool,
    focus: Option<FocusHandle>,
}

impl SwitchRow {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        checked: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            enabled: true,
            focus: None,
        }
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            label,
            checked,
            enabled,
            focus,
        } = self;
        let interaction = Interaction::new(&id, window, cx);
        let track = switch_track(&id, checked, enabled, COMPACT, scheme, window, cx);
        let colors = if enabled {
            super::M3Colors::fill(scheme)
        } else {
            super::M3Colors::disabled(scheme)
        };
        let row = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(theme::ui_rem(12.0))
            .w_full()
            .h(theme::ui_rem(40.0))
            .px(theme::ui_rem(12.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, enabled))
            .text_color(color(colors.content))
            .m3_type(typography::LABEL_LARGE)
            .when(enabled, gpui::Styled::cursor_pointer)
            .child(div().min_w_0().truncate().child(label.clone()))
            .child(track);
        let row = interaction.apply(row, enabled);
        apply_accessible(row, Role::Switch, label, enabled, focus.as_ref(), scheme)
            .aria_toggled(Toggled::from(checked))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn a_switch_that_is_on_takes_the_accent() {
        let scheme = material::scheme(ColorTheme::Dark);
        let on = switch_colors(true, true, scheme);
        assert_eq!(on.track, scheme.primary);
        assert_eq!(on.handle, scheme.on_primary);
        let off = switch_colors(false, true, scheme);
        assert_eq!(off.track, scheme.surface_container_highest);
        assert_eq!(off.handle, scheme.on_surface);
    }

    #[test]
    fn disabled_switches_still_tell_on_from_off() {
        let scheme = material::scheme(ColorTheme::Light);
        assert_ne!(
            switch_colors(true, false, scheme),
            switch_colors(false, false, scheme)
        );
    }

    #[test]
    fn the_handle_stops_at_the_same_inset_on_both_sides() {
        for metrics in [LARGE, COMPACT] {
            let right = metrics.width - (metrics.inset() + metrics.travel() + metrics.handle);
            assert!((right - metrics.inset()).abs() < 1e-5);
        }
    }
}

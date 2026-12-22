use super::{ColorScheme, InteractiveElement, Styled, color, div, theme};
use crate::material::shape;
use gpui::{
    ParentElement, Role, SharedString, StatefulInteractiveElement, prelude::FluentBuilder as _,
    relative,
};

const TRACK_HEIGHT: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct ProgressColors {
    pub(in crate::app) active: theme::RgbaToken,
    pub(in crate::app) track: theme::RgbaToken,
}

pub(in crate::app) const fn progress_colors(scheme: &ColorScheme) -> ProgressColors {
    ProgressColors {
        active: scheme.primary,
        track: scheme.surface_container_highest,
    }
}

/// A 12px determinate progress bar: the accent over a neutral track.
pub(in crate::app) struct LinearProgress {
    id: SharedString,
    label: SharedString,
    value: f32,
}

impl LinearProgress {
    /// `value` is the completed fraction, clamped to `0..=1`. `label` is announced to assistive
    /// tech.
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        value: f32,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
        }
    }

    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
        let colors = progress_colors(scheme);
        let value = progress_fraction(self.value);
        let corner = theme::ui_rem(shape::CORNER_EXTRA_SMALL);
        div()
            .id(self.id)
            .role(Role::ProgressIndicator)
            .aria_label(self.label)
            .aria_numeric_value(f64::from(value) * 100.0)
            .aria_min_numeric_value(0.0)
            .aria_max_numeric_value(100.0)
            .flex_none()
            .w_full()
            .h(theme::ui_rem(TRACK_HEIGHT))
            .rounded(corner)
            .overflow_hidden()
            .bg(color(colors.track))
            .child(
                // GPUI clips to a rectangle, so the fill rounds its own ends.
                div()
                    .w(relative(value))
                    .h_full()
                    .rounded_l(corner)
                    .when(value >= 1.0, |fill| fill.rounded_r(corner))
                    .bg(color(colors.active)),
            )
    }
}

/// The completed fraction in `0..=1`. Non-finite input reads as no progress.
pub(in crate::app) const fn progress_fraction(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn indicator_is_the_accent_on_a_neutral_track() {
        let scheme = material::scheme(ColorTheme::Dark);
        let colors = progress_colors(scheme);
        assert_eq!(colors.active, scheme.primary);
        assert_eq!(colors.track, scheme.surface_container_highest);
    }

    #[test]
    fn fraction_is_clamped_and_ignores_nan() {
        assert!((progress_fraction(0.4) - 0.4).abs() < f32::EPSILON);
        assert!((progress_fraction(1.5) - 1.0).abs() < f32::EPSILON);
        assert!(progress_fraction(-1.0).abs() < f32::EPSILON);
        assert!(progress_fraction(f32::NAN).abs() < f32::EPSILON);
    }
}

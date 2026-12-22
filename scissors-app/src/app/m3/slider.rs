use super::{ColorScheme, M3Text, Styled, apply_focus, color, div, theme};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, InteractiveElement, Orientation, ParentElement, Role, SharedString,
    StatefulInteractiveElement, prelude::FluentBuilder, relative,
};

pub(in crate::app) const M3_SLIDER_HEIGHT: f32 = 40.0;
/// The filled part never gets narrower than this, so the handle stays inside the corner.
const FILLED_MIN_WIDTH: f32 = 8.0;
const HANDLE_WIDTH: f32 = 4.0;
/// Height of each half of the split handle, at rest and under the pointer.
const HANDLE_NOTCH: f32 = 9.0;
const HANDLE_NOTCH_HOVERED: f32 = 13.0;
const HANDLE_INSET: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct SliderColors {
    pub(in crate::app) container: theme::RgbaToken,
    /// The part up to the value. Disabled sliders have none.
    pub(in crate::app) filled: Option<theme::RgbaToken>,
    pub(in crate::app) handle: theme::RgbaToken,
    pub(in crate::app) text: theme::RgbaToken,
}

pub(in crate::app) const fn slider_colors(enabled: bool, scheme: &ColorScheme) -> SliderColors {
    SliderColors {
        container: scheme.surface_container,
        filled: if enabled {
            Some(scheme.surface_container_highest)
        } else {
            None
        },
        handle: scheme.primary,
        text: if enabled {
            scheme.on_surface
        } else {
            scheme.on_surface_variant
        },
    }
}

/// A slider block: one 40px control that carries its own name and value. The part up to the
/// value is filled, and a handle split into a top and a bottom mark sits at its edge, clear of
/// the text.
///
/// This draws state only. The caller owns pointer and keyboard input, typically by converting
/// mouse positions with the slider's bounds.
pub(in crate::app) struct Slider {
    id: SharedString,
    label: SharedString,
    value: f64,
    min: f64,
    max: f64,
    value_text: Option<String>,
    enabled: bool,
    focus: Option<FocusHandle>,
}

impl Slider {
    /// `label` is the visible name. Values outside `min..=max` are clamped.
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        value: f64,
        min: f64,
        max: f64,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
            min,
            max,
            value_text: None,
            enabled: true,
            focus: None,
        }
    }

    /// The value as shown and announced. Defaults to the rounded number.
    pub(in crate::app) fn value_text(mut self, text: impl Into<String>) -> Self {
        self.value_text = Some(text.into());
        self
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            label,
            value,
            min,
            max,
            value_text,
            enabled,
            focus,
        } = self;
        let fraction = slider_fraction(value, min, max);
        // `max`/`min` rather than `clamp`: clamp panics on NaN bounds.
        let value = value.max(min.min(max)).min(max.max(min));
        let value_text = value_text.unwrap_or_else(|| format!("{value:.0}"));
        let colors = slider_colors(enabled, scheme);
        let group = id.clone();

        let slider = div()
            .id(id)
            .group(group.clone())
            .relative()
            .flex_none()
            .w_full()
            .h(theme::ui_rem(M3_SLIDER_HEIGHT))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .overflow_hidden()
            .bg(color(colors.container))
            .text_color(color(colors.text))
            .when(enabled, gpui::Styled::cursor_pointer)
            .when_some(colors.filled, |this, filled| {
                this.child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(fraction))
                        .min_w(theme::ui_rem(FILLED_MIN_WIDTH))
                        .rounded(theme::ui_rem(shape::CORNER_SMALL))
                        .bg(color(filled))
                        .child(handle_notch(true, &group, colors.handle))
                        .child(handle_notch(false, &group, colors.handle)),
                )
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .px(theme::ui_rem(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme::ui_rem(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .m3_type(typography::LABEL_LARGE)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .m3_type(typography::TITLE_SMALL)
                            .font_features(crate::assets::scissors_tabular_number_font_features())
                            .child(value_text.clone()),
                    ),
            );

        apply_focus(
            slider
                .role(Role::Slider)
                .aria_label(label)
                .aria_orientation(Orientation::Horizontal)
                .aria_numeric_value(value)
                .aria_min_numeric_value(min)
                .aria_max_numeric_value(max)
                .aria_value(value_text),
            enabled,
            focus.as_ref(),
            scheme,
        )
    }
}

/// One half of the split handle.
fn handle_notch(top: bool, group: &SharedString, handle: theme::RgbaToken) -> gpui::Div {
    div()
        .absolute()
        .right(theme::ui_rem(HANDLE_INSET))
        .w(theme::ui_rem(HANDLE_WIDTH))
        .h(theme::ui_rem(HANDLE_NOTCH))
        .bg(color(handle))
        .group_hover(group.clone(), |style| {
            style.h(theme::ui_rem(HANDLE_NOTCH_HOVERED))
        })
        .map(|this| {
            if top {
                this.top_0().rounded_b(theme::ui_rem(shape::CORNER_HANDLE))
            } else {
                this.bottom_0()
                    .rounded_t(theme::ui_rem(shape::CORNER_HANDLE))
            }
        })
}

/// Position of `value` along the track, in `0..=1`. A zero-width range sits at the start.
#[expect(
    clippy::cast_possible_truncation,
    reason = "Slider fractions are layout ratios clamped to 0..=1 before narrowing."
)]
pub(in crate::app) fn slider_fraction(value: f64, min: f64, max: f64) -> f32 {
    let span = max - min;
    if !span.is_finite() || span.abs() <= f64::EPSILON || !value.is_finite() {
        return 0.0;
    }
    ((value - min) / span).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_maps_value_into_range() {
        assert!((slider_fraction(100.0, 0.0, 200.0) - 0.5).abs() < f32::EPSILON);
        assert!((slider_fraction(70.0, 0.0, 100.0) - 0.7).abs() < 1e-6);
    }

    #[test]
    fn fraction_clamps_out_of_range_values() {
        assert!(slider_fraction(-5.0, 0.0, 10.0).abs() < f32::EPSILON);
        assert!((slider_fraction(15.0, 0.0, 10.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn degenerate_ranges_sit_at_the_start() {
        assert!(slider_fraction(5.0, 5.0, 5.0).abs() < f32::EPSILON);
        assert!(slider_fraction(f64::NAN, 0.0, 1.0).abs() < f32::EPSILON);
        assert!(slider_fraction(1.0, 0.0, f64::INFINITY).abs() < f32::EPSILON);
    }

    #[test]
    fn only_enabled_sliders_show_how_far_they_are() {
        let scheme = crate::material::scheme(crate::appearance::ColorTheme::Dark);
        let on = slider_colors(true, scheme);
        let off = slider_colors(false, scheme);
        assert_eq!(on.filled, Some(scheme.surface_container_highest));
        assert_eq!(on.handle, scheme.primary);
        assert_eq!(off.filled, None);
        assert_eq!(off.text, scheme.on_surface_variant);
    }
}

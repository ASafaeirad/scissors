use super::{ColorScheme, M3Colors, M3Text, Styled, color, div, theme};
use crate::material::{shape, typography};
use gpui::{ParentElement, SharedString, prelude::FluentBuilder};

const SHORTCUT_OPACITY: f32 = 0.7;

pub(in crate::app) const fn tooltip_colors(scheme: &ColorScheme) -> M3Colors {
    M3Colors::new(scheme.inverse_surface, scheme.inverse_on_surface).outlined(scheme.surface)
}

/// The bubble that names a control and its shortcut. A ring in the ground color keeps it apart
/// from accent-colored neighbors. `components::ScissorsTooltip` decides when and where it shows.
pub(in crate::app) fn tooltip_bubble(
    label: impl Into<SharedString>,
    shortcut: Option<SharedString>,
    scheme: &ColorScheme,
) -> gpui::Div {
    let colors = tooltip_colors(scheme);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(theme::ui_rem(6.0))
        .px(theme::ui_rem(8.0))
        .py(theme::ui_rem(3.0))
        .rounded(theme::ui_rem(shape::CORNER_SLIM))
        .bg(color(colors.container))
        .when_some(colors.outline, |bubble, ring| {
            bubble.ring_width(gpui::px(2.0)).ring_color(color(ring))
        })
        .text_color(color(colors.content))
        .m3_type(typography::LABEL_SMALL)
        .whitespace_nowrap()
        .child(label.into())
        .when_some(shortcut, |bubble, shortcut| {
            bubble.child(div().opacity(SHORTCUT_OPACITY).child(shortcut))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn tooltips_are_ringed_with_the_ground() {
        let scheme = material::scheme(ColorTheme::Light);
        let colors = tooltip_colors(scheme);
        assert_eq!(colors.container, scheme.inverse_surface);
        assert_eq!(colors.outline, Some(scheme.surface));
    }
}

use super::{ColorScheme, M3Text, Styled, color, div, theme};
use crate::material::{shape, typography};
use gpui::{ParentElement, SharedString};

/// Opacity of the label's own color behind the key.
const HINT_FILL: f32 = 0.16;

/// The key takes a tint of the label it sits beside, on a neutral or an accent button.
pub(in crate::app) const fn key_hint_colors(accent: bool, scheme: &ColorScheme) -> super::M3Colors {
    let content = if accent {
        scheme.on_primary
    } else {
        scheme.on_surface
    };
    super::M3Colors::new(content.with_alpha(HINT_FILL), content)
}

/// The key that does the same as the button it is in.
pub(in crate::app) fn key_hint(
    key: impl Into<SharedString>,
    accent: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    let colors = key_hint_colors(accent, scheme);
    div()
        .flex_none()
        .flex()
        .justify_center()
        .min_w(theme::ui_rem(20.0))
        .px(theme::ui_rem(5.0))
        .py(theme::ui_rem(2.0))
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .bg(color(colors.container))
        .text_color(color(colors.content))
        .m3_type(typography::LABEL_SMALL)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(key.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn a_key_hint_follows_the_button_it_sits_on() {
        let scheme = material::scheme(ColorTheme::Dark);
        assert_eq!(key_hint_colors(true, scheme).content, scheme.on_primary);
        assert_eq!(key_hint_colors(false, scheme).content, scheme.on_surface);
        assert!(key_hint_colors(false, scheme).container.alpha < 0.2);
    }
}

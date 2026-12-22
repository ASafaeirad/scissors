use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled, Symbol, Window,
    apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{ParentElement, Role, SharedString, StatefulInteractiveElement};

pub(in crate::app) const fn disclosure_colors(scheme: &ColorScheme) -> M3Colors {
    M3Colors::fill(scheme)
}

/// A 40px row that opens a section below it: a label, a one-line summary of what is inside, and
/// a caret. The caller renders the section while it is expanded.
pub(in crate::app) struct Disclosure {
    id: SharedString,
    label: SharedString,
    summary: SharedString,
    expanded: bool,
}

impl Disclosure {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        summary: impl Into<SharedString>,
        expanded: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            summary: summary.into(),
            expanded,
        }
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
            summary,
            expanded,
        } = self;
        let colors = disclosure_colors(scheme);
        let interaction = Interaction::new(&id, window, cx);
        let name = SharedString::from(format!("{label}, {summary}"));
        let row = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::ui_rem(8.0))
            .w_full()
            .h(theme::ui_rem(40.0))
            .px(theme::ui_rem(12.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, true))
            .text_color(color(colors.content))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .m3_type(typography::LABEL_LARGE)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .m3_type(typography::BODY_SMALL)
                    .text_color(color(scheme.on_surface_variant))
                    .child(summary),
            )
            .child(m3_icon(
                if expanded {
                    Symbol::ArrowDropUp
                } else {
                    Symbol::ArrowDropDown
                },
                false,
                16.0,
                color(colors.content),
            ));
        let row = interaction.apply(row, true);
        apply_accessible(row, Role::Button, name, true, None, scheme).aria_expanded(expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn the_row_is_a_neutral_fill() {
        let scheme = material::scheme(ColorTheme::Dark);
        assert_eq!(
            disclosure_colors(scheme).container,
            scheme.surface_container
        );
        assert_eq!(disclosure_colors(scheme).content, scheme.on_surface);
    }
}

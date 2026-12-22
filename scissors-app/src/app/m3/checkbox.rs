use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled, Symbol, Window,
    apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{
    ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled, prelude::FluentBuilder,
};

const fn checkbox_colors(checked: bool, enabled: bool, scheme: &ColorScheme) -> M3Colors {
    match (checked, enabled) {
        (true, true) => M3Colors::accent(scheme),
        (true, false) => M3Colors::new(scheme.surface_container_highest, scheme.on_surface_variant),
        (false, _) => M3Colors::new(scheme.surface_container, scheme.on_surface)
            .outlined(scheme.surface_container_highest),
    }
}

/// The 24px box on its own, for rows that are the target themselves.
pub(in crate::app) fn checkbox_mark(
    checked: bool,
    enabled: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    let colors = checkbox_colors(checked, enabled, scheme);
    div()
        .flex_none()
        .size(theme::ui_rem(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme::ui_rem(shape::CORNER_SLIM))
        .bg(color(colors.container))
        .when_some(colors.outline, |mark, outline| {
            mark.border(theme::ui_rem(1.0)).border_color(color(outline))
        })
        .when(checked, |mark| {
            mark.child(m3_icon(Symbol::Check, false, 18.0, color(colors.content)))
        })
}

/// A labeled checkbox with a 40px target.
pub(in crate::app) struct Checkbox {
    id: SharedString,
    label: SharedString,
    checked: bool,
    enabled: bool,
}

impl Checkbox {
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
        }
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let interaction = Interaction::new(&self.id, window, cx);
        let mark = checkbox_mark(self.checked, self.enabled, scheme);
        let row = div()
            .id(self.id)
            .flex()
            .items_center()
            .min_h(theme::ui_rem(40.0))
            .gap(theme::ui_rem(10.0))
            .m3_type(typography::BODY_MEDIUM)
            .text_color(color(if self.enabled {
                scheme.on_surface
            } else {
                scheme.on_surface_variant
            }))
            .when(self.enabled, gpui::Styled::cursor_pointer)
            .child(mark)
            .child(self.label.clone());
        let row = interaction.apply(row, self.enabled);
        apply_accessible(row, Role::CheckBox, self.label, self.enabled, None, scheme)
            .aria_toggled(Toggled::from(self.checked))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;

    #[test]
    fn checkbox_states_use_paired_roles_in_both_themes() {
        for theme in [ColorTheme::Light, ColorTheme::Dark] {
            let scheme = crate::material::scheme(theme);
            let checked = checkbox_colors(true, true, scheme);
            assert_eq!(checked.container, scheme.primary);
            assert_eq!(checked.content, scheme.on_primary);
            assert_ne!(
                checkbox_colors(true, false, scheme),
                checkbox_colors(false, false, scheme)
            );
        }
    }
}

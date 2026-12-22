use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled, Symbol, Window,
    apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};

pub(in crate::app) const fn toggle_colors(
    on: bool,
    enabled: bool,
    scheme: &ColorScheme,
) -> M3Colors {
    match (on, enabled) {
        (true, true) => M3Colors::new(scheme.surface_container_highest, scheme.on_surface)
            .states(scheme.surface_container_high, scheme.surface_container),
        (true, false) => M3Colors::disabled(scheme),
        (false, true) => M3Colors::bare(scheme.on_surface_variant, scheme),
        (false, false) => M3Colors::new(scheme.transparent, scheme.on_surface_variant),
    }
}

/// A mode that stays on while you work, such as snapping: a picture of what it does and its
/// name. The filled icon shows the "on" picture.
pub(in crate::app) struct Toggle {
    id: SharedString,
    label: SharedString,
    icon: Symbol,
    on: bool,
    enabled: bool,
    focus: Option<FocusHandle>,
}

impl Toggle {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        icon: Symbol,
        on: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon,
            on,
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
            icon,
            on,
            enabled,
            focus,
        } = self;
        let colors = toggle_colors(on, enabled, scheme);
        let interaction = Interaction::new(&id, window, cx);
        let content = color(colors.content);
        let toggle = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::ui_rem(6.0))
            .h(theme::ui_rem(40.0))
            .pl(theme::ui_rem(8.0))
            .pr(theme::ui_rem(12.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, enabled))
            .text_color(content)
            .m3_type(typography::LABEL_LARGE)
            .whitespace_nowrap()
            .when(enabled, gpui::Styled::cursor_pointer)
            .child(m3_icon(icon, on, 24.0, content))
            .child(label.clone());
        let toggle = interaction.apply(toggle, enabled);
        apply_accessible(toggle, Role::Button, label, enabled, focus.as_ref(), scheme)
            .aria_toggled(Toggled::from(on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn a_toggle_that_is_on_is_filled_but_not_accented() {
        let scheme = material::scheme(ColorTheme::Dark);
        let on = toggle_colors(true, true, scheme);
        assert_eq!(on.container, scheme.surface_container_highest);
        assert_eq!(on.content, scheme.on_surface);
        let off = toggle_colors(false, true, scheme);
        assert_eq!(off.container, scheme.transparent);
        assert_eq!(off.content, scheme.on_surface_variant);
    }
}

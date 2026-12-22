use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled, Window,
    apply_accessible, color, div, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};

/// Dims the trailing note next to the name without giving it a color of its own.
const NOTE_OPACITY: f32 = 0.75;

pub(in crate::app) const fn preset_item_colors(
    selected: bool,
    enabled: bool,
    scheme: &ColorScheme,
) -> M3Colors {
    match (selected, enabled) {
        (true, true) => M3Colors::accent(scheme),
        (true, false) => M3Colors::disabled(scheme),
        (false, true) => M3Colors::bare(scheme.on_surface, scheme),
        (false, false) => M3Colors::new(scheme.transparent, scheme.on_surface_variant),
    }
}

/// One choice of a long single-select list, such as an export preset: a 40px row that takes the
/// accent while selected. Wrap a set of them in a `Role::RadioGroup`.
pub(in crate::app) struct PresetItem {
    id: SharedString,
    label: SharedString,
    selected: bool,
    enabled: bool,
    note: Option<SharedString>,
    focus: Option<FocusHandle>,
}

impl PresetItem {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        selected: bool,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected,
            enabled: true,
            note: None,
            focus: None,
        }
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// A short word at the trailing edge, such as "Edited".
    pub(in crate::app) fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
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
            selected,
            enabled,
            note,
            focus,
        } = self;
        let colors = preset_item_colors(selected, enabled, scheme);
        let interaction = Interaction::new(&id, window, cx);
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
            .bg(interaction.container(colors, enabled))
            .text_color(color(colors.content))
            .m3_type(if selected {
                typography::LABEL_LARGE
            } else {
                typography::BODY_MEDIUM
            })
            .when(enabled, gpui::Styled::cursor_pointer)
            .child(div().flex_1().min_w_0().truncate().child(label.clone()))
            .when_some(note, |row, note| {
                row.child(
                    div()
                        .flex_none()
                        .m3_type(typography::BODY_SMALL)
                        .opacity(NOTE_OPACITY)
                        .child(note),
                )
            });
        let row = interaction.apply(row, enabled);
        apply_accessible(
            row,
            Role::RadioButton,
            label,
            enabled,
            focus.as_ref(),
            scheme,
        )
        .aria_toggled(Toggled::from(selected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn only_the_selected_preset_has_a_container() {
        let scheme = material::scheme(ColorTheme::Dark);
        let on = preset_item_colors(true, true, scheme);
        assert_eq!(on.container, scheme.primary);
        assert_eq!(on.content, scheme.on_primary);
        let off = preset_item_colors(false, true, scheme);
        assert_eq!(off.container, scheme.transparent);
        assert_eq!(off.hovered(), scheme.surface_container);
    }

    #[test]
    fn a_disabled_list_keeps_showing_the_choice() {
        let scheme = material::scheme(ColorTheme::Light);
        assert_ne!(
            preset_item_colors(true, false, scheme),
            preset_item_colors(false, false, scheme)
        );
    }
}

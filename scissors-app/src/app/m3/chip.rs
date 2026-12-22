use super::{
    App, ClickHandler, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled,
    Symbol, Window, apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};
use std::rc::Rc;

const CHIP_HEIGHT: f32 = 40.0;
const CHIP_PADDING: f32 = 12.0;

/// Colors for a chip. A chip that is off mutes its label and keeps its fill.
pub(in crate::app) const fn chip_colors(on: bool, enabled: bool, scheme: &ColorScheme) -> M3Colors {
    let mut colors = M3Colors::fill(scheme);
    if !on || !enabled {
        colors.content = scheme.on_surface_variant;
    }
    colors
}

/// One word of a list the user keeps, such as a filler word. Clicking it turns the word on or
/// off; a trailing button takes it off the list.
pub(in crate::app) struct Chip {
    id: SharedString,
    label: SharedString,
    on: bool,
    enabled: bool,
    focus: Option<FocusHandle>,
    remove: Option<(SharedString, ClickHandler)>,
}

impl Chip {
    pub(in crate::app) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on: true,
            enabled: true,
            focus: None,
            remove: None,
        }
    }

    pub(in crate::app) const fn selected(mut self, on: bool) -> Self {
        self.on = on;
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

    /// A trailing remove button. `label` names it for assistive tech, such as "Remove «mesal»".
    pub(in crate::app) fn on_remove(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.remove = Some((label.into(), Rc::new(handler)));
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
            on,
            enabled,
            focus,
            remove,
        } = self;
        let colors = chip_colors(on, enabled, scheme);
        let remove = remove.filter(|_| enabled).map(|(remove_label, handler)| {
            remove_button(
                SharedString::from(format!("{id}-remove")),
                remove_label,
                handler,
                scheme,
                window,
                cx,
            )
        });
        let interaction = Interaction::new(&id, window, cx);
        let pressed = colors.pressed();
        let chip = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .h(theme::ui_rem(CHIP_HEIGHT))
            .pl(theme::ui_rem(CHIP_PADDING))
            .when(remove.is_none(), |chip| {
                chip.pr(theme::ui_rem(CHIP_PADDING))
            })
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, enabled))
            .text_color(color(colors.content))
            .m3_type(typography::BODY_MEDIUM)
            .whitespace_nowrap()
            .child(label.clone())
            .children(remove)
            .when(enabled, |this| {
                this.cursor_pointer()
                    .active(move |style| style.bg(color(pressed)))
            });
        let chip = interaction.apply(chip, enabled);
        apply_accessible(chip, Role::Button, label, enabled, focus.as_ref(), scheme)
            .aria_toggled(Toggled::from(on))
    }
}

/// The trailing remove target, with its own hover state. It stops the click from reaching the
/// chip, so removing never also toggles.
fn remove_button(
    id: SharedString,
    label: SharedString,
    handler: ClickHandler,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<gpui::Div> {
    let colors = M3Colors::bare(scheme.on_surface_variant, scheme);
    let interaction = Interaction::new(&id, window, cx);
    let selector = id.to_string();
    let button = div()
        .id(id)
        .debug_selector(move || selector)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h_full()
        .px(theme::ui_rem(10.0))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(interaction.container(colors, true))
        .cursor_pointer()
        .child(m3_icon(Symbol::Close, false, 14.0, color(colors.content)))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            handler(event, window, cx);
        });
    let button = interaction.apply(button, true);
    apply_accessible(button, Role::Button, label, true, None, scheme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn a_chip_that_is_off_keeps_its_fill_and_mutes_its_label() {
        let scheme = material::scheme(ColorTheme::Dark);
        let on = chip_colors(true, true, scheme);
        let off = chip_colors(false, true, scheme);
        assert_eq!(on.container, off.container);
        assert_eq!(on.content, scheme.on_surface);
        assert_eq!(off.content, scheme.on_surface_variant);
    }
}

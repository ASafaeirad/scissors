use super::{
    App, ClickHandler, ColorScheme, InteractiveElement, M3Colors, M3Text, Styled, Window,
    apply_accessible, color, div, theme,
};
use crate::material::typography;
use gpui::{ParentElement, Role, SharedString, StatefulInteractiveElement, prelude::FluentBuilder};
use std::rc::Rc;

const TOAST_CORNER: f32 = 10.0;

/// Toasts sit on the accent, so they read over footage and panels alike.
pub(in crate::app) const fn toast_colors(scheme: &ColorScheme) -> M3Colors {
    M3Colors::new(scheme.inverse_surface, scheme.inverse_on_surface)
}

/// A short report of what just happened, with one way to act on it. The caller positions it and
/// decides when it goes away.
pub(in crate::app) struct Toast {
    id: SharedString,
    message: SharedString,
    action: Option<(SharedString, ClickHandler)>,
}

impl Toast {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        message: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            message: message.into(),
            action: None,
        }
    }

    pub(in crate::app) fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(handler)));
        self
    }

    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            message,
            action,
        } = self;
        let colors = toast_colors(scheme);
        let hovered = colors.hovered();
        let action_id = SharedString::from(format!("{id}-action"));
        div()
            .id(id)
            .role(Role::Status)
            .aria_label(message.clone())
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme::ui_rem(8.0))
            .min_h(theme::ui_rem(48.0))
            .pl(theme::ui_rem(16.0))
            .pr(theme::ui_rem(if action.is_some() { 6.0 } else { 16.0 }))
            .rounded(theme::ui_rem(TOAST_CORNER))
            .bg(color(colors.container))
            .text_color(color(colors.content))
            .m3_type(typography::LABEL_LARGE)
            .child(message)
            .when_some(action, |toast, (label, handler)| {
                let button = div()
                    .id(action_id.clone())
                    .debug_selector(move || action_id.to_string())
                    .flex()
                    .items_center()
                    .h(theme::ui_rem(36.0))
                    .px(theme::ui_rem(10.0))
                    .rounded(theme::ui_rem(crate::material::shape::CORNER_SLIM))
                    .m3_type(typography::TITLE_SMALL)
                    .cursor_pointer()
                    .hover(move |style| style.bg(color(hovered)))
                    .child(label.clone())
                    .on_click(move |event, window, cx| handler(event, window, cx));
                toast.child(apply_accessible(
                    button,
                    Role::Button,
                    label,
                    true,
                    None,
                    scheme,
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn toasts_sit_on_the_inverse_surface() {
        for theme in [ColorTheme::Dark, ColorTheme::Light] {
            let scheme = material::scheme(theme);
            let colors = toast_colors(scheme);
            assert_eq!(colors.container, scheme.inverse_surface);
            assert_eq!(colors.content, scheme.inverse_on_surface);
        }
    }
}

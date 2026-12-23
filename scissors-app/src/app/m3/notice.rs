use super::{ColorScheme, M3Colors, M3Text, Styled, Symbol, color, div, m3_icon, theme};
use crate::material::{shape, typography};
use gpui::{InteractiveElement, StatefulInteractiveElement};
use gpui::{ParentElement, Role, SharedString, prelude::FluentBuilder};

/// A notice sits on the neutral fill. Only its icon carries the danger color.
pub(in crate::app) const fn notice_colors(scheme: &ColorScheme) -> M3Colors {
    M3Colors::new(scheme.surface_container, scheme.on_surface)
}

/// Something that needs the user, right where it matters: a problem, what it means, and the
/// ways out of it. Unlike a toast it stays until it is resolved.
pub(in crate::app) struct Notice {
    id: SharedString,
    title: Option<SharedString>,
    text: SharedString,
    mark: Option<gpui::AnyElement>,
    actions: Vec<gpui::AnyElement>,
    beside: bool,
}

impl Notice {
    pub(in crate::app) fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: None,
            text: text.into(),
            mark: None,
            actions: Vec::new(),
            beside: false,
        }
    }

    /// A headline. The text then explains it in the muted color.
    pub(in crate::app) fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Replaces the warning icon, for notices that only point something out.
    pub(in crate::app) fn mark(mut self, mark: impl gpui::IntoElement) -> Self {
        self.mark = Some(mark.into_any_element());
        self
    }

    pub(in crate::app) fn action(mut self, action: impl gpui::IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    /// Puts the actions beside the text instead of under it.
    pub(in crate::app) const fn beside(mut self) -> Self {
        self.beside = true;
        self
    }

    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
        let colors = notice_colors(scheme);
        let titled = self.title.is_some();
        let label = self.title.clone().unwrap_or_else(|| self.text.clone());
        let actions = (!self.actions.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .gap(theme::ui_rem(6.0))
                .children(self.actions)
        });
        let (under, beside) = if self.beside {
            (None, actions)
        } else {
            (actions, None)
        };
        div()
            .id(self.id)
            .role(Role::Alert)
            .aria_label(label)
            .flex()
            .flex_none()
            .items_start()
            .gap(theme::ui_rem(12.0))
            .p(theme::ui_rem(14.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(color(colors.container))
            .text_color(color(colors.content))
            .m3_type(typography::BODY_MEDIUM)
            .map(|notice| match self.mark {
                Some(mark) => notice.child(mark),
                None => notice.child(m3_icon(Symbol::Warning, false, 18.0, color(scheme.error))),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme::ui_rem(10.0))
                    .child(
                        div()
                            .children(
                                self.title.map(|title| {
                                    div().m3_type(typography::TITLE_SMALL).child(title)
                                }),
                            )
                            .child(
                                div()
                                    .when(titled, |text| {
                                        text.m3_type(typography::BODY_SMALL)
                                            .text_color(color(scheme.on_surface_variant))
                                    })
                                    .child(self.text),
                            ),
                    )
                    .children(under),
            )
            .children(beside)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn notices_use_the_neutral_fill_in_both_themes() {
        for theme in [ColorTheme::Dark, ColorTheme::Light] {
            let scheme = material::scheme(theme);
            let colors = notice_colors(scheme);
            assert_eq!(colors.container, scheme.surface_container);
            assert_eq!(colors.content, scheme.on_surface);
        }
    }
}

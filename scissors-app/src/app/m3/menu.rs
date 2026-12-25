//! M3 menu container and keyboard-accessible action rows.
use super::{
    App, ColorScheme, InteractiveElement, M3Colors, M3Text, SelectHandler, Styled, Symbol, Window,
    apply_accessible, color, div, m3_icon, menu_shadows, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement,
    prelude::FluentBuilder,
};

pub(in crate::app) const fn menu_colors(enabled: bool, scheme: &ColorScheme) -> M3Colors {
    M3Colors::new(
        scheme.surface_container_low,
        if enabled {
            scheme.on_surface
        } else {
            scheme.on_surface_variant
        },
    )
    .states(scheme.surface_container, scheme.surface_container_high)
}

pub(in crate::app) struct MenuItem {
    label: SharedString,
    selector: Option<&'static str>,
    description: Option<SharedString>,
    icon: Option<Symbol>,
    shortcut: Option<SharedString>,
    checked: bool,
    enabled: bool,
    button: bool,
    focus: Option<FocusHandle>,
}
impl MenuItem {
    pub(in crate::app) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            selector: None,
            description: None,
            icon: None,
            shortcut: None,
            checked: false,
            enabled: true,
            button: false,
            focus: None,
        }
    }
    pub(in crate::app) const fn selector(mut self, selector: &'static str) -> Self {
        self.selector = Some(selector);
        self
    }
    pub(in crate::app) fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }
    /// Draws the item as a button under the menu's header. The first one takes the accent.
    pub(in crate::app) const fn button(mut self) -> Self {
        self.button = true;
        self
    }
    pub(in crate::app) const fn icon(mut self, icon: Symbol) -> Self {
        self.icon = Some(icon);
        self
    }
    pub(in crate::app) const fn label(&self) -> &SharedString {
        &self.label
    }
    /// Marks the current choice of a menu that picks a value.
    pub(in crate::app) const fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    /// The key combination that does the same thing, shown at the trailing edge.
    pub(in crate::app) fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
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
}

/// Colors of a button under a menu's header.
const fn menu_button_colors(first: bool, scheme: &ColorScheme) -> M3Colors {
    if first {
        M3Colors::accent(scheme)
    } else {
        M3Colors::new(scheme.surface_container_high, scheme.on_surface)
    }
}

pub(in crate::app) struct Menu {
    id: SharedString,
    items: Vec<MenuItem>,
    header: Option<gpui::Div>,
    on_select: Option<SelectHandler>,
}
impl Menu {
    pub(in crate::app) fn new(id: impl Into<SharedString>, items: Vec<MenuItem>) -> Self {
        Self {
            id: id.into(),
            items,
            header: None,
            on_select: None,
        }
    }
    pub(in crate::app) fn header(mut self, header: gpui::Div) -> Self {
        self.header = Some(header);
        self
    }
    pub(in crate::app) fn on_select(
        mut self,
        handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(std::rc::Rc::new(handler));
        self
    }
    #[expect(
        clippy::too_many_lines,
        reason = "A menu item sets its colors, shortcut, checkmark and keyboard handling."
    )]
    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        _window: &mut Window,
        _cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = menu_colors(true, scheme);
        let focuses: Vec<_> = self
            .items
            .iter()
            .filter(|item| item.enabled)
            .filter_map(|item| item.focus.clone())
            .collect();
        let menu = div()
            .id(self.id.clone())
            .flex()
            .flex_col()
            .min_w(theme::ui_rem(200.0))
            .p(theme::ui_rem(6.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .shadow(menu_shadows(scheme))
            .occlude()
            .bg(color(colors.container))
            .text_color(color(colors.content))
            .role(Role::Menu);
        let mut buttons = Vec::new();
        let mut rows = Vec::new();
        for (index, item) in self.items.into_iter().enumerate() {
            let button = item.button;
            let colors = if button {
                menu_button_colors(buttons.is_empty(), scheme)
            } else {
                menu_colors(item.enabled, scheme)
            };
            let select = self.on_select.clone();
            let key_select = select.clone();
            let item_focus = item.focus.clone();
            let key_focuses = focuses.clone();
            let row_id = item
                .selector
                .map_or_else(|| format!("{}-{index}", self.id), str::to_owned);
            let described = item.description.is_some();
            let accessible = item.description.as_ref().map_or_else(
                || item.label.clone(),
                |text| SharedString::from(format!("{}, {text}", item.label)),
            );
            let row = div()
                .id(row_id.clone())
                .debug_selector(move || row_id)
                .flex()
                .items_center()
                .min_h(theme::ui_rem(40.0))
                .when(described, |row| row.py(theme::ui_rem(8.0)))
                .rounded(theme::ui_rem(shape::CORNER_SLIM))
                .when(!described, gpui::Styled::whitespace_nowrap)
                .px(theme::ui_rem(10.0))
                .gap(theme::ui_rem(10.0))
                .m3_type(typography::LABEL_LARGE)
                .text_color(color(colors.content))
                .when(button, |row| {
                    row.flex_1()
                        .rounded(theme::ui_rem(shape::CORNER_SMALL))
                        .bg(color(colors.container))
                })
                .when_some(item.icon, |row, icon| {
                    row.child(m3_icon(icon, false, 18.0, color(colors.content)))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(button, gpui::Styled::text_center)
                        .child(div().child(item.label))
                        .when_some(item.description, |col, text| {
                            col.child(super::caption(text, scheme))
                        }),
                )
                .when(item.checked, |row| {
                    row.child(m3_icon(Symbol::Check, false, 16.0, color(colors.content)))
                })
                .when_some(item.shortcut, |row, shortcut| {
                    row.child(
                        div()
                            .pl(theme::ui_rem(14.0))
                            .m3_type(typography::BODY_SMALL)
                            .text_color(color(scheme.on_surface_variant))
                            .child(shortcut),
                    )
                })
                .when(item.enabled, |row| {
                    row.cursor_pointer()
                        .hover(move |style| style.bg(color(colors.hovered())))
                        .active(move |style| style.bg(color(colors.pressed())))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(select) = &select {
                                select(&index, window, cx);
                            }
                        })
                });
            let row = apply_accessible(
                row,
                Role::MenuItem,
                accessible,
                item.enabled,
                item.focus.as_ref(),
                scheme,
            )
            .on_key_down(
                move |event, window, cx| match event.keystroke.key.as_str() {
                    "enter" | "space" if item.enabled => {
                        cx.stop_propagation();
                        if let Some(select) = &key_select {
                            select(&index, window, cx);
                        }
                    }
                    "up" | "down" | "home" | "end" if !key_focuses.is_empty() => {
                        cx.stop_propagation();
                        let current = key_focuses
                            .iter()
                            .position(|focus| Some(focus) == item_focus.as_ref())
                            .unwrap_or(0);
                        let count = key_focuses.len();
                        let target = match event.keystroke.key.as_str() {
                            "up" => (current + count - 1) % count,
                            "down" => (current + 1) % count,
                            "home" => 0,
                            _ => count - 1,
                        };
                        key_focuses[target].focus(window, cx);
                    }
                    _ => {}
                },
            );
            if button {
                buttons.push(row);
            } else {
                rows.push(row);
            }
        }
        let header = self.header.map(|header| {
            header.when(!buttons.is_empty(), |header| {
                header.child(div().flex().gap(theme::ui_rem(6.0)).children(buttons))
            })
        });
        menu.children(header).children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn menu_uses_surface_roles_and_dims_disabled_actions() {
        for theme in [
            crate::appearance::ColorTheme::Light,
            crate::appearance::ColorTheme::Dark,
        ] {
            let scheme = crate::material::scheme(theme);
            let enabled = menu_colors(true, scheme);
            let disabled = menu_colors(false, scheme);
            assert_eq!(enabled.container, scheme.surface_container_low);
            assert_eq!(enabled.content, scheme.on_surface);
            assert_eq!(disabled.container, enabled.container);
            assert_eq!(disabled.content, scheme.on_surface_variant);
            assert_eq!(menu_button_colors(true, scheme).container, scheme.primary);
            let second = menu_button_colors(false, scheme);
            assert_eq!(second.container, scheme.surface_container_high);
        }
    }
}

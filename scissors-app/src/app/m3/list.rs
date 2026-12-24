use super::{ColorScheme, M3Colors, M3Text, Styled, apply_accessible, color, div, theme};
use crate::material::{spacing, typography};
use gpui::{InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement};

const LIST_ITEM_HEIGHT: f32 = 26.0;

/// Colors for a read-only detail list: a subheader, then rows that pair a muted
/// label with the value it describes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct ListColors {
    pub(in crate::app) subheader: crate::theme::RgbaToken,
    pub(in crate::app) label: crate::theme::RgbaToken,
    pub(in crate::app) value: crate::theme::RgbaToken,
}

/// The value carries the information, so it gets the stronger `on_surface` role.
pub(in crate::app) const fn list_colors(scheme: &ColorScheme) -> ListColors {
    ListColors {
        subheader: scheme.on_surface,
        label: scheme.on_surface_variant,
        value: scheme.on_surface,
    }
}

/// Section title above a group of list items, e.g. "Video stream".
pub(in crate::app) fn list_subheader(
    text: impl Into<SharedString>,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .pt(theme::ui_rem(spacing::SPACE_2))
        .pb(theme::ui_rem(spacing::SPACE_1))
        .m3_type(typography::LABEL_MEDIUM)
        .text_color(color(list_colors(scheme).subheader))
        .child(text.into())
}

/// A one-line list item with a label and trailing value. Long values truncate rather than wrap.
pub(in crate::app) struct ListItem {
    label: SharedString,
    value: Option<SharedString>,
}

impl ListItem {
    pub(in crate::app) fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            value: None,
        }
    }

    pub(in crate::app) fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Div {
        let colors = list_colors(scheme);
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme::ui_rem(spacing::SPACE_4))
            .min_h(theme::ui_rem(LIST_ITEM_HEIGHT))
            .m3_type(typography::BODY_SMALL)
            .child(
                div()
                    .flex_none()
                    .text_color(color(colors.label))
                    .child(self.label),
            );
        match self.value {
            Some(value) => row.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(color(colors.value))
                    .child(value),
            ),
            None => row,
        }
    }
}

const fn row_colors(selected: bool, filled: bool, scheme: &ColorScheme) -> M3Colors {
    if selected {
        M3Colors::new(scheme.primary, scheme.on_primary)
    } else if filled {
        M3Colors::new(scheme.surface_container, scheme.on_surface).states(
            scheme.surface_container_high,
            scheme.surface_container_highest,
        )
    } else {
        M3Colors::new(scheme.transparent, scheme.on_surface)
            .states(scheme.surface_container, scheme.surface_container_high)
    }
}

/// A selectable list entry with caller-supplied content and a spoken label.
pub(in crate::app) struct ListRow {
    id: String,
    label: SharedString,
    selected: bool,
    filled: bool,
}

impl ListRow {
    pub(in crate::app) fn new(id: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            filled: false,
        }
    }
    pub(in crate::app) const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }
    pub(in crate::app) const fn filled(mut self) -> Self {
        self.filled = true;
        self
    }
    pub(in crate::app) fn build(self, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
        let colors = row_colors(self.selected, self.filled, scheme);
        let row = div()
            .id(SharedString::from(self.id.clone()))
            .debug_selector(move || self.id)
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .rounded(theme::ui_rem(crate::material::shape::CORNER_SMALL))
            .cursor_pointer()
            .bg(color(colors.container))
            .text_color(color(colors.content))
            .hover(move |row| row.bg(color(colors.hovered())))
            .active(move |row| row.bg(color(colors.pressed())));
        apply_accessible(row, gpui::Role::Button, self.label, true, None, scheme)
            .aria_selected(self.selected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn rows_pair_selection_and_hover_with_content() {
        for theme in [ColorTheme::Light, ColorTheme::Dark] {
            let scheme = material::scheme(theme);
            let selected = row_colors(true, false, scheme);
            assert_eq!(selected.container, scheme.primary);
            assert_eq!(selected.content, scheme.on_primary);
            assert_eq!(
                row_colors(false, true, scheme).hovered(),
                scheme.surface_container_high
            );
            assert_eq!(
                row_colors(false, false, scheme).container,
                scheme.transparent
            );
        }
    }

    #[test]
    fn values_outrank_their_labels() {
        for theme in [ColorTheme::Light, ColorTheme::Dark] {
            let scheme = material::scheme(theme);
            let colors = list_colors(scheme);
            assert_eq!(colors.subheader, scheme.on_surface);
            assert_eq!(colors.label, scheme.on_surface_variant);
            assert_eq!(colors.value, scheme.on_surface);
        }
    }
}

use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Text, Styled, Symbol, Window, color, div,
    m3_icon, mix_color, theme,
};
use crate::material::{shape, state, typography};
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, prelude::FluentBuilder, px};

const FIELD_HEIGHT: f32 = 40.0;
const FIELD_PADDING: f32 = 12.0;
const FIELD_GAP: f32 = 6.0;
/// Selected text is highlighted with the caret color at this opacity.
const SELECTION_OPACITY: f32 = 0.30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct TextFieldColors {
    pub(in crate::app) container: theme::RgbaToken,
    /// The 2px ring. A field at rest has none.
    pub(in crate::app) outline: Option<theme::RgbaToken>,
    pub(in crate::app) label: theme::RgbaToken,
    pub(in crate::app) input: theme::RgbaToken,
    pub(in crate::app) affix: theme::RgbaToken,
    pub(in crate::app) supporting: theme::RgbaToken,
    pub(in crate::app) caret: theme::RgbaToken,
    pub(in crate::app) selection: theme::RgbaToken,
}

/// Colors for a text field. Error wins over focus.
pub(in crate::app) const fn text_field_colors(
    focused: bool,
    error: bool,
    scheme: &ColorScheme,
) -> TextFieldColors {
    TextFieldColors {
        container: scheme.surface_container,
        outline: if error {
            Some(scheme.error)
        } else if focused {
            Some(scheme.secondary)
        } else {
            None
        },
        label: scheme.on_surface,
        input: scheme.on_surface,
        affix: scheme.on_surface_variant,
        supporting: if error {
            scheme.error
        } else {
            scheme.on_surface_variant
        },
        caret: scheme.on_surface,
        selection: scheme.secondary.with_alpha(SELECTION_OPACITY),
    }
}

/// A text field: a label over a 40px filled box, an optional suffix, and supporting or error
/// text below. Focus and errors draw a 2px ring inside the box.
///
/// The field only draws decoration. Pass the editable element with [`TextField::input`]; in
/// Scissors that is `input::m3_text_input`, which owns focus, the caret and IME.
pub(in crate::app) struct TextField {
    id: SharedString,
    label: SharedString,
    show_label: bool,
    input: Option<AnyElement>,
    focused: bool,
    enabled: bool,
    suffix: Option<SharedString>,
    supporting: Option<SharedString>,
    error: Option<SharedString>,
}

impl TextField {
    pub(in crate::app) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            show_label: true,
            input: None,
            focused: false,
            enabled: true,
            suffix: None,
            supporting: None,
            error: None,
        }
    }

    pub(in crate::app) fn input(mut self, input: impl IntoElement) -> Self {
        self.input = Some(input.into_any_element());
        self
    }

    /// Leaves out the visible label where a heading or a placeholder already names the field.
    pub(in crate::app) const fn hide_label(mut self) -> Self {
        self.show_label = false;
        self
    }

    pub(in crate::app) const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Text after the value, such as a unit or file extension.
    pub(in crate::app) fn suffix(mut self, suffix: impl Into<SharedString>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    pub(in crate::app) fn supporting_text(mut self, text: impl Into<SharedString>) -> Self {
        self.supporting = Some(text.into());
        self
    }

    /// Shows `text` in place of the supporting text and switches the field to the error roles.
    pub(in crate::app) fn error(mut self, text: Option<impl Into<SharedString>>) -> Self {
        self.error = text.map(Into::into);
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
            show_label,
            input,
            focused,
            enabled,
            suffix,
            supporting,
            error,
        } = self;
        let colors = text_field_colors(focused, error.is_some(), scheme);
        let interaction = Interaction::new(&id, window, cx);
        let hover = if enabled { interaction.hover } else { 0.0 };
        let failed = error.is_some();
        let content = if enabled { colors.input } else { colors.affix };

        let field_box = div()
            .h(theme::ui_rem(FIELD_HEIGHT))
            .flex()
            .items_center()
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(mix_color(
                colors.container,
                scheme.surface_container_high,
                hover,
            ))
            .when_some(colors.outline, |this, outline| {
                this.shadow(vec![super::BoxShadow {
                    spread_radius: px(state::FOCUS_INDICATOR_THICKNESS),
                    ..super::outline_shadow(outline)
                }])
            })
            .px(theme::ui_rem(FIELD_PADDING))
            .gap(theme::ui_rem(FIELD_GAP))
            .m3_type(typography::BODY_MEDIUM)
            .text_color(color(content))
            .when_some(input, |this, input| {
                this.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .child(input),
                )
            })
            .when_some(suffix, |this, suffix| {
                this.child(
                    div()
                        .flex_none()
                        .text_color(color(colors.affix))
                        .child(suffix),
                )
            });

        let field = div()
            .id(id)
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme::ui_rem(FIELD_GAP))
            .when(show_label, |this| {
                this.child(
                    div()
                        .m3_type(typography::BODY_MEDIUM)
                        .text_color(color(colors.label))
                        .child(label),
                )
            })
            .child(field_box)
            .when_some(error.or(supporting), |this, supporting| {
                this.child(
                    div()
                        .flex()
                        .gap(theme::ui_rem(FIELD_GAP))
                        .m3_type(typography::BODY_SMALL)
                        .text_color(color(colors.supporting))
                        .when(failed, |row| {
                            row.child(m3_icon(
                                Symbol::Error,
                                false,
                                16.0,
                                color(colors.supporting),
                            ))
                        })
                        .child(div().min_w_0().child(supporting)),
                )
            });
        interaction.apply(field, enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn a_field_at_rest_is_a_plain_fill() {
        let scheme = material::scheme(ColorTheme::Dark);
        let colors = text_field_colors(false, false, scheme);
        assert_eq!(colors.container, scheme.surface_container);
        assert_eq!(colors.outline, None);
        assert_eq!(colors.supporting, scheme.on_surface_variant);
    }

    #[test]
    fn focus_draws_the_focus_ring() {
        let scheme = material::scheme(ColorTheme::Light);
        assert_eq!(
            text_field_colors(true, false, scheme).outline,
            Some(scheme.secondary)
        );
    }

    #[test]
    fn error_overrides_focus() {
        let scheme = material::scheme(ColorTheme::Dark);
        let colors = text_field_colors(true, true, scheme);
        assert_eq!(colors.outline, Some(scheme.error));
        assert_eq!(colors.supporting, scheme.error);
    }
}

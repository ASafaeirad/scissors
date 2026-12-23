use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Styled, Symbol, TypeStyle,
    Window, apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement,
    prelude::FluentBuilder,
};

/// Button styles, highest to lowest emphasis.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum ButtonVariant {
    /// The one main action of a surface, on the accent.
    Filled,
    /// The default: a neutral fill.
    Tonal,
    /// A neutral fill with a danger label, for actions that throw work away.
    Danger,
    /// No fill at rest.
    Text,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) enum ButtonSize {
    /// 32px.
    ExtraSmall,
    /// 40px, the default.
    #[default]
    Small,
    /// 48px.
    Medium,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ButtonMetrics {
    height: f32,
    gap: f32,
    icon: f32,
    type_style: TypeStyle,
}

const fn button_metrics(size: ButtonSize) -> ButtonMetrics {
    match size {
        ButtonSize::ExtraSmall => ButtonMetrics {
            height: 32.0,
            gap: 6.0,
            icon: 18.0,
            type_style: typography::LABEL_LARGE,
        },
        ButtonSize::Small => ButtonMetrics {
            height: 40.0,
            gap: 8.0,
            icon: 18.0,
            type_style: typography::LABEL_LARGE,
        },
        ButtonSize::Medium => ButtonMetrics {
            height: 48.0,
            gap: 8.0,
            icon: 20.0,
            type_style: typography::LABEL_LARGE,
        },
    }
}

/// Side padding. The main action is wider so it carries more weight.
const fn button_padding(variant: ButtonVariant, size: ButtonSize) -> f32 {
    match (size, variant) {
        (ButtonSize::ExtraSmall, _) => 10.0,
        (ButtonSize::Small, ButtonVariant::Filled) => 16.0,
        (ButtonSize::Small, _) => 12.0,
        (ButtonSize::Medium, _) => 20.0,
    }
}

pub(in crate::app) const fn button_colors(
    variant: ButtonVariant,
    enabled: bool,
    scheme: &ColorScheme,
) -> M3Colors {
    match (variant, enabled) {
        (ButtonVariant::Text, false) => {
            M3Colors::new(scheme.transparent, scheme.on_surface_variant)
        }
        (_, false) => M3Colors::disabled(scheme),
        (ButtonVariant::Filled, true) => M3Colors::accent(scheme),
        (ButtonVariant::Tonal, true) => M3Colors::fill(scheme),
        (ButtonVariant::Danger, true) => {
            let mut colors = M3Colors::fill(scheme);
            colors.content = scheme.error;
            colors
        }
        (ButtonVariant::Text, true) => M3Colors::bare(scheme.on_surface, scheme),
    }
}

/// A button with a label and an optional leading or trailing icon.
///
/// ```ignore
/// m3::Button::new("export", "Export", m3::ButtonVariant::Filled)
///     .icon(Symbol::FileExport)
///     .build(scheme, window, cx)
///     .on_click(cx.listener(|this, _, window, cx| this.export(window, cx)))
/// ```
pub(in crate::app) struct Button {
    id: SharedString,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    icon: Option<Symbol>,
    leading: Option<gpui::AnyElement>,
    trailing_icon: Option<Symbol>,
    enabled: bool,
    selected: bool,
    progress: Option<f32>,
    focus: Option<FocusHandle>,
}

impl Button {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        variant: ButtonVariant,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant,
            size: ButtonSize::default(),
            icon: None,
            leading: None,
            trailing_icon: None,
            enabled: true,
            selected: false,
            progress: None,
            focus: None,
        }
    }

    pub(in crate::app) const fn icon(mut self, icon: Symbol) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Something other than an icon before the label, such as a sample of a pattern.
    pub(in crate::app) fn leading(mut self, element: impl gpui::IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    /// An icon after the label, such as the caret of a button that opens a menu.
    pub(in crate::app) const fn trailing_icon(mut self, icon: Symbol) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub(in crate::app) const fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Selected buttons take the accent.
    pub(in crate::app) const fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Fills the button from the left while the work behind it runs, `0.0..=1.0`.
    pub(in crate::app) const fn progress(mut self, progress: f32) -> Self {
        self.progress = Some(progress);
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
            variant,
            size,
            icon,
            leading,
            trailing_icon,
            enabled,
            selected,
            progress,
            focus,
        } = self;
        let colors = if progress.is_some() {
            M3Colors::new(scheme.progress_track, scheme.on_progress)
        } else if selected && enabled {
            M3Colors::accent(scheme)
        } else {
            button_colors(variant, enabled, scheme)
        };
        let metrics = button_metrics(size);
        let padding = button_padding(variant, size);
        let interaction = Interaction::new(&id, window, cx);
        let content = color(colors.content);
        let pressed = colors.pressed();

        let button = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(theme::ui_rem(metrics.gap))
            .h(theme::ui_rem(metrics.height))
            .px(theme::ui_rem(padding))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, enabled))
            .text_color(content)
            .m3_type(metrics.type_style)
            .whitespace_nowrap()
            .when_some(progress, |this, progress| {
                this.relative().overflow_hidden().child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(gpui::relative(progress.clamp(0.0, 1.0)))
                        .bg(color(scheme.progress)),
                )
            })
            .when_some(icon, |this, icon| {
                this.child(m3_icon(icon, false, metrics.icon, content))
            })
            .children(leading)
            // Positioned, so it paints over the progress fill.
            .child(div().relative().child(label.clone()))
            .when_some(trailing_icon, |this, icon| {
                this.child(m3_icon(icon, false, 16.0, content))
            })
            .when(enabled, |this| {
                this.cursor_pointer()
                    .active(move |style| style.bg(color(pressed)))
            });

        let button = interaction.apply(button, enabled);
        apply_accessible(button, Role::Button, label, enabled, focus.as_ref(), scheme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn variants_map_to_their_container_roles() {
        let scheme = material::scheme(ColorTheme::Light);
        for (variant, container, content) in [
            (ButtonVariant::Filled, scheme.primary, scheme.on_primary),
            (
                ButtonVariant::Tonal,
                scheme.surface_container,
                scheme.on_surface,
            ),
            (
                ButtonVariant::Danger,
                scheme.surface_container,
                scheme.error,
            ),
            (ButtonVariant::Text, scheme.transparent, scheme.on_surface),
        ] {
            let colors = button_colors(variant, true, scheme);
            assert_eq!(colors.container, container, "{variant:?}");
            assert_eq!(colors.content, content, "{variant:?}");
            assert_eq!(colors.outline, None, "{variant:?}");
        }
    }

    #[test]
    fn disabled_buttons_keep_their_fill_and_mute_the_label() {
        let scheme = material::scheme(ColorTheme::Dark);
        let filled = button_colors(ButtonVariant::Filled, false, scheme);
        assert_eq!(filled, M3Colors::disabled(scheme));
        let text = button_colors(ButtonVariant::Text, false, scheme);
        assert_eq!(text.container, scheme.transparent);
        assert_eq!(text.content, scheme.on_surface_variant);
    }

    #[test]
    fn the_main_action_is_wider_than_other_buttons() {
        assert!(
            button_padding(ButtonVariant::Filled, ButtonSize::Small)
                > button_padding(ButtonVariant::Tonal, ButtonSize::Small)
        );
    }
}

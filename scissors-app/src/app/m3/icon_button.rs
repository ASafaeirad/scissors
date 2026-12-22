use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, Styled, Symbol, Window,
    apply_accessible, color, div, m3_icon, theme,
};
use crate::material::shape;
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum IconButtonVariant {
    /// No fill at rest, muted icon.
    Standard,
    /// The accent.
    Filled,
    /// A neutral fill.
    Tonal,
    /// Over footage: the same dark scrim in both themes.
    Media,
    /// A stronger neutral fill, for a control that sits on a filled surface.
    Raised,
    /// On the accent.
    OnAccent,
    /// A neutral fill with a muted icon, for something that is off.
    Quiet,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::app) enum IconButtonSize {
    /// 28px target, 18px icon, for controls on a thumbnail.
    Compact,
    /// 32px target, 20px icon.
    ExtraSmall,
    /// 40px target, 20px icon. The default.
    #[default]
    Small,
    /// 56×40px target, 24px icon: the play button.
    Medium,
}

impl IconButtonSize {
    /// The target's height in unscaled pixels.
    pub(in crate::app) const fn height(self) -> f32 {
        icon_button_metrics(self).1
    }
}

/// Width, height, icon size and corner.
const fn icon_button_metrics(size: IconButtonSize) -> (f32, f32, f32, f32) {
    match size {
        IconButtonSize::Compact => (28.0, 28.0, 18.0, shape::CORNER_SLIM),
        IconButtonSize::ExtraSmall => (32.0, 32.0, 20.0, shape::CORNER_SLIM),
        IconButtonSize::Small => (40.0, 40.0, 20.0, shape::CORNER_SMALL),
        IconButtonSize::Medium => (56.0, 40.0, 24.0, shape::CORNER_SMALL),
    }
}

/// Colors for an icon button. `toggle` is `None` for plain buttons, or the selected state for
/// toggle buttons, which take the accent while on.
pub(in crate::app) const fn icon_button_colors(
    variant: IconButtonVariant,
    toggle: Option<bool>,
    enabled: bool,
    scheme: &ColorScheme,
) -> M3Colors {
    match (variant, toggle, enabled) {
        (IconButtonVariant::Standard, _, false) => {
            M3Colors::new(scheme.transparent, scheme.on_surface_variant)
        }
        (IconButtonVariant::OnAccent, _, false) => M3Colors::new(
            scheme.on_primary.with_alpha(0.08),
            scheme.on_primary.with_alpha(0.6),
        ),
        (_, _, false) => M3Colors::disabled(scheme),
        (_, Some(true), true) | (IconButtonVariant::Filled, None, true) => M3Colors::accent(scheme),
        (IconButtonVariant::Standard, _, true) => M3Colors::bare(scheme.on_surface_variant, scheme),
        (IconButtonVariant::Filled | IconButtonVariant::Tonal, _, true) => M3Colors::fill(scheme),
        (IconButtonVariant::Media, _, true) => {
            M3Colors::new(scheme.media_scrim, scheme.on_media_scrim)
        }
        (IconButtonVariant::Raised, _, true) => {
            M3Colors::new(scheme.surface_container_highest, scheme.on_surface)
        }
        (IconButtonVariant::OnAccent, _, true) => {
            M3Colors::new(scheme.on_primary.with_alpha(0.14), scheme.on_primary).states(
                scheme.on_primary.with_alpha(0.26),
                scheme.on_primary.with_alpha(0.34),
            )
        }
        (IconButtonVariant::Quiet, _, true) => {
            let mut colors = M3Colors::fill(scheme);
            colors.content = scheme.on_surface_variant;
            colors
        }
    }
}

/// An icon button. Needs an accessible label because it has no visible text.
///
/// Call [`IconButton::toggle`] to make it a toggle button: it then reports its pressed state to
/// assistive tech and takes the accent while selected.
pub(in crate::app) struct IconButton {
    id: SharedString,
    icon: Symbol,
    label: SharedString,
    variant: IconButtonVariant,
    size: IconButtonSize,
    toggle: Option<bool>,
    enabled: bool,
    focus: Option<FocusHandle>,
}

impl IconButton {
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        icon: Symbol,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            variant: IconButtonVariant::Standard,
            size: IconButtonSize::default(),
            toggle: None,
            enabled: true,
            focus: None,
        }
    }

    pub(in crate::app) const fn variant(mut self, variant: IconButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub(in crate::app) const fn size(mut self, size: IconButtonSize) -> Self {
        self.size = size;
        self
    }

    pub(in crate::app) const fn toggle(mut self, selected: bool) -> Self {
        self.toggle = Some(selected);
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

    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            icon,
            label,
            variant,
            size,
            toggle,
            enabled,
            focus,
        } = self;
        let colors = icon_button_colors(variant, toggle, enabled, scheme);
        let (width, height, icon_size, corner) = icon_button_metrics(size);
        let selected = toggle == Some(true);
        let interaction = Interaction::new(&id, window, cx);
        let content = color(colors.content);
        let pressed = colors.pressed();

        let button = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(theme::ui_rem(width))
            .h(theme::ui_rem(height))
            .rounded(theme::ui_rem(corner))
            .bg(interaction.container(colors, enabled))
            .text_color(content)
            .child(m3_icon(icon, selected, icon_size, content))
            .when(enabled, |this| {
                this.cursor_pointer()
                    .active(move |style| style.bg(color(pressed)))
            });

        let button = interaction.apply(button, enabled);
        let button = apply_accessible(button, Role::Button, label, enabled, focus.as_ref(), scheme);
        match toggle {
            Some(selected) => button.aria_toggled(Toggled::from(selected)),
            None => button,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn toggles_take_the_accent_while_on() {
        let scheme = material::scheme(ColorTheme::Dark);
        for variant in [
            IconButtonVariant::Standard,
            IconButtonVariant::Tonal,
            IconButtonVariant::Filled,
        ] {
            let on = icon_button_colors(variant, Some(true), true, scheme);
            assert_eq!(on.container, scheme.primary, "{variant:?}");
            assert_eq!(on.content, scheme.on_primary, "{variant:?}");
            let off = icon_button_colors(variant, Some(false), true, scheme);
            assert_ne!(off.container, scheme.primary, "{variant:?}");
        }
    }

    #[test]
    fn buttons_over_footage_keep_the_scrim_in_both_themes() {
        for theme in ColorTheme::ALL {
            let scheme = material::scheme(theme);
            let colors = icon_button_colors(IconButtonVariant::Media, None, true, scheme);
            assert_eq!(
                colors.container,
                material::scheme(ColorTheme::Dark).media_scrim
            );
            assert_eq!(colors.content, scheme.on_media_scrim);
        }
    }

    #[test]
    fn disabled_icon_buttons_keep_a_container_unless_standard() {
        let scheme = material::scheme(ColorTheme::Dark);
        let tonal = icon_button_colors(IconButtonVariant::Tonal, None, false, scheme);
        let standard = icon_button_colors(IconButtonVariant::Standard, None, false, scheme);
        assert_eq!(tonal.container, scheme.surface_container);
        assert_eq!(standard.container, scheme.transparent);
        assert_eq!(standard.content, scheme.on_surface_variant);
    }
}

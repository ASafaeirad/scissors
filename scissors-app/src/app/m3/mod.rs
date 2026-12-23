//! GPUI components of the Solid design system, built on the tokens in [`crate::material`].
//!
//! The module keeps its `m3` name and the Material 3 color roles, so every component takes the
//! [`ColorScheme`] for the active theme (`m3::scheme(color_theme, cx)`). The look is Solid:
//! 40px controls with an 8px corner on a neutral fill, no outlines, no shadows except under
//! menus, and one accent that marks both the main action and whatever is selected.
//!
//! Single-target controls (buttons, chips, switches) return a `Stateful<Div>` and the caller
//! attaches `.on_click(...)`, the same way as the Scissors components. Multi-target controls
//! (segmented buttons, menus) take an `on_select` handler that receives the chosen
//! index. Its signature matches `cx.listener(|this, index: &usize, window, cx| ...)`.
//!
#![expect(
    dead_code,
    reason = "The M3 component API is broader than its current callers; screens adopt variants and builder options as they migrate."
)]

use super::{
    App, BoxShadow, InteractiveElement, Rgba, StatefulInteractiveElement, Styled, Window, color,
    div, mix_color, motion_target, point, primitives, px, set_motion_target, svg, theme,
};
use crate::material::{ColorScheme, Symbol, TypeStyle, motion::CubicBezier, state, typography};
use gpui::{FocusHandle, Role, SharedString, Svg};
use std::time::Duration;

mod button;
mod checkbox;
mod chip;
mod color_swatch;
mod dialog;
mod disclosure;
mod gallery;
mod icon_button;
mod key_hint;
mod list;
mod menu;
mod notice;
mod preset_item;
mod progress;
mod scrollbar;
mod segmented_button;
mod select;
mod slider;
mod switch;
mod text_field;
mod toast;
mod toggle;
mod tooltip;

pub(in crate::app) use button::*;
pub(in crate::app) use checkbox::*;
pub(in crate::app) use chip::*;
pub(in crate::app) use color_swatch::*;
pub(in crate::app) use dialog::*;
pub(in crate::app) use disclosure::*;
pub(in crate::app) use gallery::M3GalleryState;
pub(in crate::app) use icon_button::*;
pub(in crate::app) use key_hint::*;
pub(in crate::app) use list::*;
pub(in crate::app) use menu::*;
pub(in crate::app) use notice::*;
pub(in crate::app) use preset_item::*;
pub(in crate::app) use progress::*;
pub(in crate::app) use scrollbar::*;
pub(in crate::app) use segmented_button::*;
pub(in crate::app) use select::*;
pub(in crate::app) use slider::*;
pub(in crate::app) use switch::*;
pub(in crate::app) use text_field::*;
pub(in crate::app) use toast::*;
pub(in crate::app) use toggle::*;
pub(in crate::app) use tooltip::*;

/// Handler for multi-target controls. Receives the selected item's index.
pub(in crate::app) type SelectHandler = std::rc::Rc<dyn Fn(&usize, &mut Window, &mut App)>;
/// Click handler stored by a component for one of its inner targets.
pub(in crate::app) type ClickHandler =
    std::rc::Rc<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App)>;

/// Container and content colors for one component state, plus an optional 1px outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct M3Colors {
    pub(in crate::app) container: theme::RgbaToken,
    pub(in crate::app) content: theme::RgbaToken,
    pub(in crate::app) outline: Option<theme::RgbaToken>,
    /// Designed hover and pressed containers. Without them the state layer math applies.
    states: Option<(theme::RgbaToken, theme::RgbaToken)>,
}

impl M3Colors {
    const fn new(container: theme::RgbaToken, content: theme::RgbaToken) -> Self {
        Self {
            container,
            content,
            outline: None,
            states: None,
        }
    }

    /// The everyday control: ink on a neutral fill that brightens under the pointer.
    pub(in crate::app) const fn fill(scheme: &ColorScheme) -> Self {
        Self::new(scheme.surface_container, scheme.on_surface).states(
            scheme.surface_container_high,
            scheme.surface_container_highest,
        )
    }

    /// The main action, and anything selected.
    pub(in crate::app) const fn accent(scheme: &ColorScheme) -> Self {
        Self::new(scheme.primary, scheme.on_primary)
            .states(scheme.primary_hover, scheme.primary_hover)
    }

    /// No fill until the pointer is over it.
    pub(in crate::app) const fn bare(content: theme::RgbaToken, scheme: &ColorScheme) -> Self {
        Self::new(scheme.transparent, content)
            .states(scheme.surface_container, scheme.surface_container_high)
    }

    /// Disabled controls keep their shape and mute their label.
    pub(in crate::app) const fn disabled(scheme: &ColorScheme) -> Self {
        Self::new(scheme.surface_container, scheme.on_surface_variant)
    }

    const fn outlined(mut self, outline: theme::RgbaToken) -> Self {
        self.outline = Some(outline);
        self
    }

    const fn states(mut self, hovered: theme::RgbaToken, pressed: theme::RgbaToken) -> Self {
        self.states = Some((hovered, pressed));
        self
    }

    fn hovered(self) -> theme::RgbaToken {
        self.states.map_or_else(
            || state::state_layer(self.container, self.content, state::HOVER_OPACITY),
            |(hovered, _)| hovered,
        )
    }

    fn pressed(self) -> theme::RgbaToken {
        self.states.map_or_else(
            || state::state_layer(self.container, self.content, state::PRESSED_OPACITY),
            |(_, pressed)| pressed,
        )
    }
}

/// Cached color roles shared by views in the GPUI application.
struct ActiveColorSchemes {
    accent: crate::appearance::AccentColor,
    light: ColorScheme,
    dark: ColorScheme,
}

impl gpui::Global for ActiveColorSchemes {}

pub(in crate::app) fn update_color_schemes(accent: crate::appearance::AccentColor, cx: &mut App) {
    if cx
        .try_global::<ActiveColorSchemes>()
        .is_some_and(|current| current.accent == accent)
    {
        return;
    }
    cx.set_global(ActiveColorSchemes {
        accent,
        light: crate::material::scheme_from_accent(crate::appearance::ColorTheme::Light, accent),
        dark: crate::material::scheme_from_accent(crate::appearance::ColorTheme::Dark, accent),
    });
}

pub(in crate::app) fn scheme(theme: crate::appearance::ColorTheme, cx: &App) -> ColorScheme {
    cx.try_global::<ActiveColorSchemes>().map_or_else(
        || *crate::material::scheme(theme),
        |schemes| match theme {
            crate::appearance::ColorTheme::Light => schemes.light,
            crate::appearance::ColorTheme::Dark => schemes.dark,
        },
    )
}

/// Sets the M3 typeface, size, line height and weight for a type scale role.
pub(in crate::app) trait M3Text: Styled + Sized {
    fn m3_type(self, style: TypeStyle) -> Self {
        self.font_family(typography::TYPEFACE)
            .text_size(theme::ui_rem(style.size))
            .line_height(theme::ui_rem(style.line_height))
            .font_weight(style.weight)
    }
}

impl<T: Styled> M3Text for T {}

/// A bundled icon tinted with `icon_color`. `size` is in logical pixels.
pub(in crate::app) fn m3_icon(symbol: Symbol, filled: bool, size: f32, icon_color: Rgba) -> Svg {
    svg()
        .path(symbol.path_for(filled))
        .flex_none()
        .w(theme::ui_rem(size))
        .h(theme::ui_rem(size))
        .text_color(icon_color)
}

/// The one shadow in the system: menus float above the page, everything else is flat.
pub(in crate::app) fn menu_shadows(scheme: &ColorScheme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: color(scheme.shadow).into(),
        offset: point(px(0.0), px(14.0)),
        blur_radius: px(34.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// A 1px inset outline. Drawn as a shadow so it doesn't take layout space, like the CSS
/// `box-shadow: inset 0 0 0 1px` the design system uses.
fn outline_shadow(outline: theme::RgbaToken) -> BoxShadow {
    BoxShadow {
        color: color(outline).into(),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(1.0),
        inset: true,
    }
}

/// Hover progress plus the press tracking shared with the Scissors buttons.
struct Interaction {
    hover: f32,
    motion: primitives::ButtonMotion,
}

impl Interaction {
    fn new(id: &str, window: &mut Window, cx: &mut App) -> Self {
        let motion = primitives::button_motion(id, window, cx);
        let hover = *motion.hover_transition.evaluate(window, cx);
        Self { hover, motion }
    }

    /// The container with the hover state layer faded in.
    fn container(&self, colors: M3Colors, enabled: bool) -> Rgba {
        let target = if enabled {
            colors.hovered()
        } else {
            colors.container
        };
        mix_color(colors.container, target, self.hover)
    }

    fn apply(self, element: gpui::Stateful<gpui::Div>, enabled: bool) -> gpui::Stateful<gpui::Div> {
        primitives::apply_button_motion(element, self.motion, enabled)
    }
}

/// Keyboard focus and disabled semantics with the focus indicator: a 2px `secondary` ring.
fn apply_focus(
    element: gpui::Stateful<gpui::Div>,
    enabled: bool,
    focus: Option<&FocusHandle>,
    scheme: &ColorScheme,
) -> gpui::Stateful<gpui::Div> {
    let element = match focus {
        Some(focus) => element.track_focus(focus),
        None if enabled => element.focusable(),
        None => element,
    };
    let secondary = scheme.secondary;
    if enabled {
        element.tab_stop(true).focus_visible(move |style| {
            style
                .ring_width(px(state::FOCUS_INDICATOR_THICKNESS))
                .ring_color(color(secondary))
        })
    } else {
        element.tab_stop(false).aria_disabled(true)
    }
}

pub(in crate::app) fn apply_accessible(
    element: gpui::Stateful<gpui::Div>,
    role: Role,
    label: impl Into<SharedString>,
    enabled: bool,
    focus: Option<&FocusHandle>,
    scheme: &ColorScheme,
) -> gpui::Stateful<gpui::Div> {
    apply_focus(element.role(role).aria_label(label), enabled, focus, scheme)
}

/// Animates toward `on` with an M3 duration and easing, starting settled on the first render.
/// The result may overshoot `0..=1` when `easing` is a spring.
fn m3_transition(
    key: impl Into<gpui::ElementId>,
    on: bool,
    duration: Duration,
    easing: CubicBezier,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let target = motion_target(on);
    // GPUI asserts that eased progress stays within 0..=1, which spring curves overshoot. Run
    // the transition linearly and apply the curve here, recovering where it started from.
    let transition = window.use_keyed_transition(key, cx, duration, move |_window, _cx| target);
    set_motion_target(&transition, target, cx);
    let linear = *transition.evaluate(window, cx);
    let elapsed = transition.evaluate_delta(cx);
    if elapsed >= 0.999 {
        return linear;
    }
    let start = target.mul_add(-elapsed, linear) / (1.0 - elapsed);
    lerp_unclamped(start, target, easing.ease(elapsed))
}

/// Linear interpolation that, unlike `mix_scalar`, keeps spring overshoot.
fn lerp_unclamped(from: f32, to: f32, progress: f32) -> f32 {
    (to - from).mul_add(progress, from)
}

/// A panel on the window ground: the library, the inspector and the cleanup columns.
pub(in crate::app) fn panel(scheme: &ColorScheme) -> gpui::Div {
    m3_surface(
        scheme.surface_container_low,
        crate::material::shape::CORNER_LARGE,
    )
    .text_color(color(scheme.on_surface))
}

/// A short label over footage: a length, a clip name, a size.
pub(in crate::app) fn media_tag(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    use gpui::ParentElement;
    div()
        .flex_none()
        .px(theme::ui_rem(6.0))
        .py(theme::ui_rem(2.0))
        .rounded(theme::ui_rem(crate::material::shape::CORNER_SLIM))
        .bg(color(scheme.media_scrim))
        .text_color(color(scheme.on_media_scrim))
        .m3_type(typography::LABEL_SMALL)
        .whitespace_nowrap()
        .child(text.into())
}

/// A 13px heading over a group of controls.
pub(in crate::app) fn section_heading(
    text: impl Into<SharedString>,
    scheme: &ColorScheme,
) -> gpui::Div {
    use gpui::ParentElement;
    div()
        .m3_type(typography::LABEL_MEDIUM)
        .text_color(color(scheme.on_surface))
        .child(text.into())
}

/// Muted 13px helper text.
pub(in crate::app) fn caption(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    use gpui::ParentElement;
    div()
        .m3_type(typography::BODY_SMALL)
        .text_color(color(scheme.on_surface_variant))
        .child(text.into())
}

/// An inert block of M3 surface color, for panels and cards that only need the container role.
pub(in crate::app) fn m3_surface(container: theme::RgbaToken, corner: f32) -> gpui::Div {
    div().bg(color(container)).rounded(theme::ui_rem(corner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn hover_and_pressed_use_designed_states_or_tint_toward_content() {
        let scheme = material::scheme(ColorTheme::Dark);
        let designed = M3Colors::fill(scheme);
        assert_eq!(designed.hovered(), scheme.surface_container_high);
        assert_eq!(designed.pressed(), scheme.surface_container_highest);
        let colors = M3Colors::new(scheme.primary, scheme.on_primary);
        assert_ne!(colors.hovered(), colors.container);
        assert_ne!(colors.pressed(), colors.container);
        assert!((colors.hovered().alpha - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn unclamped_lerp_keeps_overshoot() {
        assert!((lerp_unclamped(0.0, 10.0, 1.1) - 11.0).abs() < 1e-5);
    }
}

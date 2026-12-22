use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, SelectHandler, Styled,
    Window, apply_accessible, color, div, theme,
};
use crate::material::{shape, typography};
use gpui::{
    FocusHandle, ParentElement, Role, SharedString, StatefulInteractiveElement, Toggled,
    prelude::FluentBuilder,
};
use std::rc::Rc;

const SEGMENTED_HEIGHT: f32 = 40.0;
/// Space between the container and its segments.
const SEGMENTED_INSET: f32 = 3.0;
const SEGMENT_PADDING: f32 = 8.0;

pub(in crate::app) const fn segment_colors(
    selected: bool,
    enabled: bool,
    scheme: &ColorScheme,
) -> M3Colors {
    match (selected, enabled) {
        // A disabled group still shows its choice.
        (true, false) => M3Colors::new(scheme.surface_container_highest, scheme.on_surface_variant),
        (false, false) => M3Colors::new(scheme.transparent, scheme.on_surface_variant),
        (true, true) => M3Colors::accent(scheme),
        (false, true) => M3Colors::new(scheme.transparent, scheme.on_surface).states(
            scheme.surface_container_high,
            scheme.surface_container_highest,
        ),
    }
}

/// A single-select segmented button: options side by side in one filled control. The selected
/// segment takes the accent.
pub(in crate::app) struct SegmentedButton {
    id: SharedString,
    label: SharedString,
    options: Vec<SharedString>,
    selected: Option<usize>,
    enabled: bool,
    disabled: Vec<usize>,
    fit: bool,
    on_select: Option<SelectHandler>,
    focus: Vec<FocusHandle>,
}

impl SegmentedButton {
    /// `label` names the group for assistive tech.
    pub(in crate::app) fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        options: impl IntoIterator<Item = impl Into<SharedString>>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            options: options.into_iter().map(Into::into).collect(),
            selected: None,
            enabled: true,
            disabled: Vec::new(),
            fit: false,
            on_select: None,
            focus: Vec::new(),
        }
    }

    pub(in crate::app) const fn selected(mut self, index: Option<usize>) -> Self {
        self.selected = index;
        self
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn on_select(
        mut self,
        handler: impl Fn(&usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Segments that can't be picked right now, by index.
    pub(in crate::app) fn disabled_options(
        mut self,
        disabled: impl IntoIterator<Item = usize>,
    ) -> Self {
        self.disabled = disabled.into_iter().collect();
        self
    }

    /// Sizes segments to their labels instead of sharing the width equally.
    pub(in crate::app) const fn fit_labels(mut self) -> Self {
        self.fit = true;
        self
    }

    /// Focus handles for the segments, in order. Segments without one get an anonymous handle.
    pub(in crate::app) fn focus(mut self, handles: &[FocusHandle]) -> Self {
        self.focus = handles.to_vec();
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
            options,
            selected,
            enabled,
            disabled,
            fit,
            on_select,
            focus,
        } = self;
        let segments: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(index, option)| {
                let segment = Segment {
                    id: SharedString::from(format!("{id}-segment-{index}")),
                    label: option,
                    index,
                    selected: selected == Some(index),
                    enabled: enabled && !disabled.contains(&index),
                    fit,
                };
                segment.build(on_select.clone(), focus.get(index), scheme, window, cx)
            })
            .collect();

        div()
            .id(id)
            .flex()
            .w_full()
            .h(theme::ui_rem(SEGMENTED_HEIGHT))
            .p(theme::ui_rem(SEGMENTED_INSET))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(color(scheme.surface_container))
            .role(Role::RadioGroup)
            .aria_label(label)
            .children(segments)
    }
}

struct Segment {
    id: SharedString,
    label: SharedString,
    index: usize,
    selected: bool,
    enabled: bool,
    fit: bool,
}

impl Segment {
    fn build(
        self,
        on_select: Option<SelectHandler>,
        focus: Option<&FocusHandle>,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Stateful<gpui::Div> {
        let Self {
            id,
            label,
            index,
            selected,
            enabled,
            fit,
        } = self;
        let colors = segment_colors(selected, enabled, scheme);
        let interaction = Interaction::new(&id, window, cx);
        let content = color(colors.content);
        let pressed = colors.pressed();

        let selector = id.to_string();
        let segment = div()
            .id(id)
            .debug_selector(move || selector)
            .when(fit, Styled::flex_auto)
            .when(!fit, |this| this.flex_1().min_w_0())
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .px(theme::ui_rem(SEGMENT_PADDING))
            .rounded(theme::ui_rem(shape::CORNER_SLIM))
            .bg(interaction.container(colors, enabled))
            .text_color(content)
            .m3_type(typography::LABEL_LARGE)
            .whitespace_nowrap()
            .child(label.clone())
            .when(enabled, |this| {
                this.cursor_pointer()
                    .active(move |style| style.bg(color(pressed)))
            })
            .when_some(on_select.filter(|_| enabled), |this, on_select| {
                this.on_click(move |_, window, cx| on_select(&index, window, cx))
            });

        let segment = interaction.apply(segment, enabled);
        apply_accessible(segment, Role::RadioButton, label, enabled, focus, scheme)
            .aria_toggled(Toggled::from(selected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorTheme;
    use crate::material;

    #[test]
    fn selected_segment_takes_the_accent() {
        let scheme = material::scheme(ColorTheme::Dark);
        let on = segment_colors(true, true, scheme);
        let off = segment_colors(false, true, scheme);
        assert_eq!(on.container, scheme.primary);
        assert_eq!(on.content, scheme.on_primary);
        assert_eq!(off.container, scheme.transparent);
        assert_eq!(off.content, scheme.on_surface);
    }

    #[test]
    fn disabled_segments_keep_showing_the_choice() {
        let scheme = material::scheme(ColorTheme::Light);
        let on = segment_colors(true, false, scheme);
        let off = segment_colors(false, false, scheme);
        assert_ne!(on.container, off.container);
        assert_eq!(on.content, scheme.on_surface_variant);
    }
}

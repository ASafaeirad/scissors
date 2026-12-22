use super::super::m3;
use super::{
    Context, Duration, FluentBuilder, INTERACTION_MOTION_DURATION, InteractiveElement,
    ParentElement, ScissorsRoot, StatefulInteractiveElement, Styled, TooltipUiState, Window,
    deferred, div, ease_in_out, motion_target, set_motion_target, theme,
};
use crate::material::{ColorScheme, Symbol, shape, state as state_tokens};
use gpui::{Entity, FocusHandle, SharedString, Subscription};
use std::time::Instant;

const TOOLTIP_HOVER_DELAY: Duration = Duration::from_millis(500);
const TOOLTIP_HYSTERESIS_WINDOW: Duration = Duration::from_millis(300);
const TOOLTIP_OFFSET: f32 = 6.0;
const TOOLTIP_ENTER_DISTANCE: f32 = 4.0;
const TOOLTIP_DEFERRED_PRIORITY: usize = 20;

pub(in crate::app) struct ScissorsTooltip {
    pub(in crate::app) id: String,
    pub(in crate::app) label: SharedString,
    /// The key that does the same thing, shown after the label.
    pub(in crate::app) shortcut: Option<SharedString>,
    pub(in crate::app) hovered: bool,
    pub(in crate::app) anchor_size: f32,
}

struct TooltipFocusState {
    focus: FocusHandle,
    dismissed: bool,
    _subscriptions: [Subscription; 2],
}

impl TooltipFocusState {
    fn new(focus: FocusHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let on_focus = cx.on_focus(&focus, window, |state, _window, cx| {
            state.dismissed = false;
            cx.notify();
        });
        let on_blur = cx.on_blur(&focus, window, |state, _window, cx| {
            state.dismissed = false;
            cx.notify();
        });
        Self {
            focus,
            dismissed: false,
            _subscriptions: [on_focus, on_blur],
        }
    }
}

impl ScissorsTooltip {
    pub(in crate::app) fn for_control(
        self,
        button: gpui::Stateful<gpui::Div>,
        focus: Option<&FocusHandle>,
        enabled: bool,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<ScissorsRoot>,
    ) -> gpui::Stateful<gpui::Div> {
        let focus_state =
            window.use_keyed_state(format!("tooltip-{}-focus", self.id), cx, |window, cx| {
                let focus = focus.cloned().unwrap_or_else(|| cx.focus_handle());
                TooltipFocusState::new(focus, window, cx)
            });
        let state = focus_state.read(cx);
        let visible = !state.dismissed
            && if window.last_input_was_keyboard() {
                enabled && state.focus.is_focused(window)
            } else {
                self.hovered
            };
        let focus = state.focus.clone().tab_stop(enabled);
        let button = button.track_focus(&focus).tab_stop(enabled);
        self.render(button, visible, Some(focus_state), scheme, window, cx)
    }

    fn render(
        self,
        anchor: gpui::Stateful<gpui::Div>,
        visible: bool,
        focus_state: Option<Entity<TooltipFocusState>>,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<ScissorsRoot>,
    ) -> gpui::Stateful<gpui::Div> {
        let hover_id = self.id.clone();
        let dismiss_id = self.id.clone();
        let hover_focus_state = focus_state.clone();
        let motion = window
            .use_keyed_transition(
                format!("tooltip-{}-motion", self.id),
                cx,
                INTERACTION_MOTION_DURATION,
                |_window, _cx| 0.0_f32,
            )
            .with_easing(ease_in_out);
        set_motion_target(&motion, motion_target(visible), cx);
        let progress = *motion.evaluate(window, cx);
        let offset =
            (progress - 1.0).mul_add(TOOLTIP_ENTER_DISTANCE, self.anchor_size + TOOLTIP_OFFSET);

        anchor
            .debug_selector(|| self.id.clone())
            .relative()
            .on_hover(cx.listener(move |root, hovered: &bool, _window, cx| {
                if let Some(state) = &hover_focus_state {
                    state.update(cx, |state, cx| {
                        state.dismissed = false;
                        cx.notify();
                    });
                }
                if *hovered {
                    root.begin_tooltip_hover(hover_id.clone(), cx);
                } else {
                    root.end_tooltip_hover(&hover_id, cx);
                }
            }))
            .when_some(focus_state, |this, state| {
                this.on_key_down(cx.listener(
                    move |root, event: &gpui::KeyDownEvent, _window, cx| {
                        if event.keystroke.key == "escape" && visible {
                            state.update(cx, |state, cx| {
                                state.dismissed = true;
                                cx.notify();
                            });
                            root.end_tooltip_hover(&dismiss_id, cx);
                            cx.stop_propagation();
                        }
                    },
                ))
            })
            .when(visible, |this| {
                let bubble = div()
                    .id(format!("tooltip-{}", self.id))
                    .debug_selector(|| format!("tooltip-{}", self.id))
                    .absolute()
                    .flex()
                    .bottom(theme::ui_rem(offset))
                    .left_0()
                    .right_0()
                    .justify_center()
                    .child(
                        m3::tooltip_bubble(self.label, self.shortcut, scheme)
                            .debug_selector(|| "scissors-tooltip-bubble".to_string())
                            .opacity(progress),
                    );
                this.child(deferred(bubble).with_priority(TOOLTIP_DEFERRED_PRIORITY))
            })
    }
}

/// An icon button that names itself, and its shortcut, on hover and keyboard focus.
pub(in crate::app) struct TooltipButton<'a> {
    id: String,
    symbol: Symbol,
    label: SharedString,
    accessible_label: Option<SharedString>,
    shortcut: Option<SharedString>,
    variant: m3::IconButtonVariant,
    size: m3::IconButtonSize,
    toggle: Option<bool>,
    enabled: bool,
    visible_id: Option<&'a str>,
}

impl<'a> TooltipButton<'a> {
    /// `visible_id` is the root's `tooltip_ui.visible_id`.
    pub(in crate::app) fn new(
        id: impl Into<String>,
        symbol: Symbol,
        label: impl Into<SharedString>,
        visible_id: Option<&'a str>,
    ) -> Self {
        Self {
            id: id.into(),
            symbol,
            label: label.into(),
            accessible_label: None,
            shortcut: None,
            variant: m3::IconButtonVariant::Tonal,
            size: m3::IconButtonSize::Small,
            toggle: None,
            enabled: true,
            visible_id,
        }
    }

    pub(in crate::app) fn shortcut(mut self, shortcut: &'static str) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// What assistive tech announces, when the tooltip alone doesn't say what it acts on.
    pub(in crate::app) fn accessible_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessible_label = Some(label.into());
        self
    }

    pub(in crate::app) const fn variant(mut self, variant: m3::IconButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub(in crate::app) const fn size(mut self, size: m3::IconButtonSize) -> Self {
        self.size = size;
        self
    }

    /// Makes it a toggle button, which takes the accent while on.
    pub(in crate::app) const fn toggle(mut self, on: bool) -> Self {
        self.toggle = Some(on);
        self
    }

    pub(in crate::app) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(in crate::app) fn build(
        self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<ScissorsRoot>,
    ) -> gpui::Stateful<gpui::Div> {
        let visual = m3::IconButton::new(
            format!("{}-visual", self.id),
            self.symbol,
            self.label.clone(),
        )
        .variant(self.variant)
        .size(self.size)
        .enabled(self.enabled);
        let visual = match self.toggle {
            Some(on) => visual.toggle(on),
            None => visual,
        };
        let ring = scheme.secondary;
        // The wrapper owns focus and hover: the button inside already tracks hover for its fill.
        let button = div()
            .id(self.id.clone())
            .role(gpui::Role::Button)
            .aria_label(self.accessible_label.unwrap_or_else(|| self.label.clone()))
            .aria_disabled(!self.enabled)
            .when_some(self.toggle, |this, on| {
                this.aria_toggled(gpui::Toggled::from(on))
            })
            .flex_none()
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .focus_visible(move |style| {
                style
                    .ring_width(gpui::px(state_tokens::FOCUS_INDICATOR_THICKNESS))
                    .ring_color(super::color(ring))
            })
            .child(visual.build(scheme, window, cx).tab_stop(false));
        ScissorsTooltip {
            hovered: self.visible_id == Some(self.id.as_str()),
            id: self.id,
            label: self.label,
            shortcut: self.shortcut,
            anchor_size: self.size.height(),
        }
        .for_control(button, None, self.enabled, scheme, window, cx)
    }
}

impl ScissorsRoot {
    fn begin_tooltip_hover(&mut self, id: String, cx: &mut Context<Self>) {
        let now = Instant::now();
        let show_without_delay = self.tooltip_ui.is_warm(now);
        let epoch = self.tooltip_ui.begin_hover(id.clone());

        if show_without_delay {
            self.tooltip_ui.visible_id = Some(id);
            cx.notify();
            return;
        }

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOOLTIP_HOVER_DELAY).await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |root, cx| {
                    if root.tooltip_ui.hover_epoch == epoch
                        && root.tooltip_ui.hovered_id.as_deref() == Some(id.as_str())
                    {
                        root.tooltip_ui.visible_id = Some(id);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn end_tooltip_hover(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.tooltip_ui.hovered_id.as_deref() != Some(id) {
            return;
        }

        self.tooltip_ui.end_hover(Instant::now());
        cx.notify();
    }
}

impl TooltipUiState {
    fn is_warm(&self, now: Instant) -> bool {
        self.warm_until.is_some_and(|deadline| now <= deadline)
    }

    fn begin_hover(&mut self, id: String) -> u64 {
        self.hover_epoch = self.hover_epoch.wrapping_add(1);
        self.hovered_id = Some(id);
        self.hover_epoch
    }

    fn end_hover(&mut self, now: Instant) {
        let was_visible = self.hovered_id == self.visible_id;
        self.hover_epoch = self.hover_epoch.wrapping_add(1);
        self.hovered_id = None;
        self.visible_id = None;
        self.warm_until = was_visible
            .then(|| now.checked_add(TOOLTIP_HYSTERESIS_WINDOW))
            .flatten();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_hysteresis_is_warm_immediately_after_leaving() {
        let now = Instant::now();
        let mut state = TooltipUiState {
            hovered_id: Some("source".to_string()),
            visible_id: Some("source".to_string()),
            ..TooltipUiState::default()
        };

        state.end_hover(now);

        assert!(state.is_warm(now));
    }

    #[test]
    fn tooltip_hysteresis_expires_after_window() {
        let now = Instant::now();
        let mut state = TooltipUiState {
            hovered_id: Some("source".to_string()),
            visible_id: Some("source".to_string()),
            ..TooltipUiState::default()
        };
        state.end_hover(now);
        let after_window = now
            .checked_add(TOOLTIP_HYSTERESIS_WINDOW + Duration::from_millis(1))
            .unwrap_or(now);

        assert!(!state.is_warm(after_window));
    }

    #[test]
    fn leaving_before_tooltip_appears_does_not_warm_hysteresis() {
        let now = Instant::now();
        let mut state = TooltipUiState::default();
        state.begin_hover("source".to_string());

        state.end_hover(now);

        assert!(!state.is_warm(now));
    }

    #[test]
    fn beginning_new_hover_invalidates_previous_delay_epoch() {
        let mut state = TooltipUiState::default();
        let first_epoch = state.begin_hover("source".to_string());

        let second_epoch = state.begin_hover("output".to_string());

        assert_ne!(first_epoch, second_epoch);
    }
}

#[cfg(test)]
#[path = "tooltip_ui_tests.rs"]
mod ui_tests;

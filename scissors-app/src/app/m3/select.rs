use super::{
    App, ColorScheme, Interaction, InteractiveElement, M3Colors, M3Text, Menu, MenuItem,
    SelectHandler, Styled, Symbol, Window, apply_accessible, color, div, m3_icon, theme,
};
use crate::material::{shape, typography};
use gpui::{ParentElement, Role, SharedString, StatefulInteractiveElement, prelude::FluentBuilder};
use std::rc::Rc;

const MENU_PRIORITY: usize = 15;
const MENU_MAX_HEIGHT: f32 = 300.0;

/// A label over a 40px field that shows the current choice and opens a menu of the others. It
/// keeps its own open state, keyed by `id`.
pub(in crate::app) struct Select {
    id: SharedString,
    label: SharedString,
    options: Vec<MenuItem>,
    selected: Option<usize>,
    placeholder: SharedString,
    enabled: bool,
    on_choose: Option<SelectHandler>,
}

impl Select {
    pub(in crate::app) fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            options: Vec::new(),
            selected: None,
            placeholder: SharedString::default(),
            enabled: true,
            on_choose: None,
        }
    }

    pub(in crate::app) fn option(mut self, label: impl Into<SharedString>, selected: bool) -> Self {
        self.push(label, selected, true);
        self
    }

    /// Adds a choice that may be unavailable right now.
    pub(in crate::app) fn push(
        &mut self,
        label: impl Into<SharedString>,
        selected: bool,
        enabled: bool,
    ) {
        if selected {
            self.selected = Some(self.options.len());
        }
        self.options
            .push(MenuItem::new(label).enabled(enabled).checked(selected));
    }

    /// Shown while nothing is selected.
    pub(in crate::app) fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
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
        self.on_choose = Some(Rc::new(handler));
        self
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The field and its menu share their open state and focus."
    )]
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
            placeholder,
            enabled,
            on_choose,
        } = self;
        let open = window.use_keyed_state(format!("{id}-open"), cx, |_, _| false);
        let is_open = enabled && *open.read(cx);
        let value = selected
            .and_then(|index| options.get(index))
            .map_or(placeholder, |option| option.label().clone());
        let trigger_id = SharedString::from(format!("{id}-trigger"));
        let interaction = Interaction::new(&trigger_id, window, cx);
        let colors = if enabled {
            M3Colors::fill(scheme)
        } else {
            M3Colors::disabled(scheme)
        };
        let content = color(colors.content);
        let trigger_selector = trigger_id.to_string();
        let trigger = div()
            .id(trigger_id)
            .debug_selector(move || trigger_selector)
            .flex()
            .items_center()
            .gap(theme::ui_rem(8.0))
            .w_full()
            .h(theme::ui_rem(40.0))
            .pl(theme::ui_rem(12.0))
            .pr(theme::ui_rem(10.0))
            .rounded(theme::ui_rem(shape::CORNER_SMALL))
            .bg(interaction.container(colors, enabled))
            .text_color(content)
            .m3_type(typography::BODY_MEDIUM)
            .when(enabled, gpui::Styled::cursor_pointer)
            .child(div().flex_1().min_w_0().truncate().child(value.clone()))
            .child(m3_icon(Symbol::ArrowDropDown, false, 16.0, content));
        let trigger = interaction.apply(trigger, enabled);
        let trigger = apply_accessible(
            trigger,
            Role::ComboBox,
            format!("{label}, {value}"),
            enabled,
            None,
            scheme,
        )
        .aria_expanded(is_open);
        let trigger = if enabled {
            let toggled = open.clone();
            let closed = open.clone();
            trigger
                .on_click(move |_, _, cx| {
                    toggled.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                })
                .on_key_down(move |event, _, cx| {
                    if event.keystroke.key == "escape" && *closed.read(cx) {
                        closed.update(cx, |open, cx| {
                            *open = false;
                            cx.notify();
                        });
                        cx.stop_propagation();
                    }
                })
        } else {
            trigger
        };

        let menu = is_open.then(|| {
            let closed = open.clone();
            let menu = Menu::new(format!("{id}-menu"), options)
                .on_select(move |index, window, cx| {
                    closed.update(cx, |open, cx| {
                        *open = false;
                        cx.notify();
                    });
                    if let Some(handler) = &on_choose {
                        handler(index, window, cx);
                    }
                })
                .build(scheme, window, cx)
                .w_full()
                .max_h(theme::ui_rem(MENU_MAX_HEIGHT))
                .overflow_y_scroll()
                .on_mouse_down_out(move |_, _, cx| {
                    open.update(cx, |open, cx| {
                        *open = false;
                        cx.notify();
                    });
                });
            gpui::deferred(
                div()
                    .absolute()
                    .top(theme::ui_rem(44.0))
                    .left_0()
                    .right_0()
                    .child(menu),
            )
            .with_priority(MENU_PRIORITY)
        });

        div()
            .id(id)
            .flex()
            .flex_col()
            .min_w_0()
            .gap(theme::ui_rem(6.0))
            .child(
                div()
                    .m3_type(typography::BODY_MEDIUM)
                    .text_color(color(if enabled {
                        scheme.on_surface
                    } else {
                        scheme.on_surface_variant
                    }))
                    .child(label),
            )
            .child(div().relative().child(trigger).children(menu))
    }
}

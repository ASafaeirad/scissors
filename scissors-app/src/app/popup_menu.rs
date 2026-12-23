//! The popup menus of the editor window. One is open at a time.
use super::{ClickEvent, Context, FocusHandle, MouseButton, Pixels, Point, ScissorsRoot, Window};
use super::{m3, theme};
use crate::material::ColorScheme;
use gpui::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div};

/// The control a menu belongs to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MenuTarget {
    File,
    AddTrack,
    /// Opened with the secondary button on the track's header.
    Track(usize),
    PreviewZoom,
    Assistant,
}

#[derive(Clone)]
pub(super) struct OpenMenu {
    pub(super) target: MenuTarget,
    /// One per item.
    focuses: Vec<FocusHandle>,
    /// What had the keyboard before the menu opened.
    previous_focus: Option<FocusHandle>,
}

impl OpenMenu {
    /// The handle of an item, for menus that draw their own.
    pub(super) fn focus(&self, item: usize) -> Option<&FocusHandle> {
        self.focuses.get(item)
    }
}

#[derive(Default)]
pub(super) struct PopupMenuState {
    pub(super) open: Option<OpenMenu>,
    /// The press that closed a menu. When it landed on the menu's own button, that button's
    /// click must not open the menu again.
    dismissed_by: Option<(MenuTarget, Point<Pixels>)>,
}

/// Where a menu sits against the control that holds it, in unscaled pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuPlacement {
    /// Left edges aligned, the menu's top this far below the control's top.
    Below(f32),
    /// Right edges aligned, the menu's bottom this far above the control's bottom.
    Above(f32),
}

impl ScissorsRoot {
    /// Opens the menu of `target`, or closes it when it is already open.
    pub(super) fn toggle_menu(
        &mut self,
        target: MenuTarget,
        items: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dismissed = self.popup_menu.dismissed_by.take();
        if let ClickEvent::Mouse(event) = event
            && dismissed == Some((target, event.down.position))
        {
            return;
        }
        if self.menu_is_open(target) {
            self.close_menu(true, window, cx);
        } else {
            self.open_menu(target, items, window, cx);
        }
    }

    pub(super) fn open_menu(
        &mut self,
        target: MenuTarget,
        items: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous_focus = window.focused(cx);
        let focuses: Vec<_> = (0..items).map(|_| cx.focus_handle()).collect();
        if let Some(first) = focuses.first() {
            first.focus(window, cx);
        }
        self.popup_menu.open = Some(OpenMenu {
            target,
            focuses,
            previous_focus,
        });
        cx.notify();
    }

    pub(super) fn menu_is_open(&self, target: MenuTarget) -> bool {
        self.popup_menu
            .open
            .as_ref()
            .is_some_and(|menu| menu.target == target)
    }

    pub(super) fn close_menu(
        &mut self,
        restore_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.popup_menu.open.take() {
            if restore_focus && let Some(focus) = menu.previous_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }
}

/// The menu of `target` while it is open, to add as a child of the control's `relative` parent.
#[expect(
    clippy::too_many_arguments,
    reason = "A menu needs its state, items, placement, and handler beside the render context."
)]
pub(super) fn popup_menu(
    open: Option<&OpenMenu>,
    target: MenuTarget,
    id: impl Into<gpui::SharedString>,
    items: Vec<m3::MenuItem>,
    placement: MenuPlacement,
    min_width: f32,
    on_select: impl Fn(&mut ScissorsRoot, usize, &mut Window, &mut Context<ScissorsRoot>) + 'static,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let open = open.filter(|menu| menu.target == target)?;
    let items = items
        .into_iter()
        .zip(&open.focuses)
        .map(|(item, focus)| item.focus(focus))
        .collect();
    let menu = m3::Menu::new(id, items)
        .on_select(cx.listener(move |root, index: &usize, window, cx| {
            root.close_menu(true, window, cx);
            on_select(root, *index, window, cx);
            cx.notify();
        }))
        .build(scheme, window, cx)
        .min_w(theme::ui_rem(min_width));
    Some(popup(target, menu, placement, cx))
}

/// Places an open menu's content and closes it by a press elsewhere, Escape or Tab.
pub(super) fn popup(
    target: MenuTarget,
    menu: gpui::Stateful<gpui::Div>,
    placement: MenuPlacement,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    let menu = menu
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(
            cx.listener(move |root, event: &gpui::MouseDownEvent, window, cx| {
                root.popup_menu.dismissed_by = Some((target, event.position));
                root.close_menu(false, window, cx);
            }),
        )
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, window, cx| {
            if matches!(event.keystroke.key.as_str(), "escape" | "tab") {
                cx.stop_propagation();
                root.close_menu(true, window, cx);
            }
        }));
    // A zero-size anchor keeps the menu out of the control's layout.
    let anchor = div().absolute().size_0();
    let (anchor, corner) = match placement {
        MenuPlacement::Below(top) => (
            anchor.left_0().top(theme::ui_rem(top)),
            gpui::Anchor::TopLeft,
        ),
        MenuPlacement::Above(bottom) => (
            anchor.right_0().bottom(theme::ui_rem(bottom)),
            gpui::Anchor::BottomRight,
        ),
    };
    anchor.child(
        gpui::deferred(gpui::anchored().anchor(corner).snap_to_window().child(menu))
            .with_priority(20),
    )
}

use std::{cell::RefCell, rc::Rc};

use gpui::{DispatchPhase, Edges, HitboxBehavior, MouseMoveEvent, MouseUpEvent};

use super::*;

pub(super) type ClipBounds = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

#[derive(Clone, Copy)]
pub(super) struct Marquee {
    origin: Point<Pixels>,
    current: Point<Pixels>,
    additive: bool,
    dragging: bool,
}

impl Marquee {
    fn update(&mut self, position: Point<Pixels>, window: &Window) {
        self.current = position;
        let delta = position - self.origin;
        let threshold = theme::ui_rem(4.0).to_pixels(window.rem_size());
        self.dragging |= delta.x.abs().max(delta.y.abs()) >= threshold;
    }

    fn bounds(&self, viewport: Bounds<Pixels>) -> Bounds<Pixels> {
        let left = self.origin.x.min(self.current.x);
        let top = self.origin.y.min(self.current.y);
        Bounds::from_corners(
            point(left, top),
            point(
                self.origin.x.max(self.current.x).max(left + px(1.0)),
                self.origin.y.max(self.current.y).max(top + px(1.0)),
            ),
        )
        .intersect(&viewport)
    }
}

pub(super) fn element(
    owner: Entity<ScissorsRoot>,
    clips: ClipBounds,
    scheme: &crate::material::ColorScheme,
    marquee: Option<Marquee>,
) -> impl IntoElement {
    let accent = color(scheme.primary);
    let fill = color(scheme.primary.with_alpha(0.16));
    gpui::canvas(
        |bounds, window, _| {
            let viewport = bounds.intersect(&window.content_mask().bounds);
            window.insert_hitbox(viewport, HitboxBehavior::Normal)
        },
        move |_, hitbox, window, _| {
            let viewport = hitbox.bounds;
            if let Some(marquee) = marquee.filter(|marquee| marquee.dragging) {
                window.paint_quad(gpui::quad(
                    marquee.bounds(viewport),
                    px(0.0),
                    fill,
                    Edges::all(px(1.0)),
                    accent,
                    gpui::BorderStyle::Solid,
                ));
            }
            let start_owner = owner.clone();
            let start_clips = Rc::clone(&clips);
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                    || start_clips
                        .borrow()
                        .iter()
                        .any(|(_, bounds)| bounds.contains(&event.position))
                {
                    return;
                }
                start_owner.update(cx, |root, _| root.begin_marquee(event));
            });
            let move_owner = owner.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                move_owner.update(cx, |root, cx| {
                    if root.move_marquee(event, window) {
                        cx.notify();
                    }
                });
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                owner.update(cx, |root, cx| {
                    let Some(mut marquee) = root.preview_ui.timeline_marquee.take() else {
                        return;
                    };
                    marquee.update(event.position, window);
                    if marquee.dragging {
                        let area = marquee.bounds(viewport);
                        let clips = clips.borrow();
                        root.select_project_clip_area(
                            clips
                                .iter()
                                .filter(|(_, bounds)| bounds.intersects(&area))
                                .map(|(id, _)| id),
                            marquee.additive,
                        );
                        // A marquee release over a lane must not seek or select the clip under it.
                        cx.stop_propagation();
                        cx.notify();
                    } else if viewport.contains(&event.position)
                        && !clips
                            .borrow()
                            .iter()
                            .any(|(_, bounds)| bounds.contains(&event.position))
                    {
                        // Lane clicks seek during the bubble phase. Resolve selection afterward.
                        let owner = cx.weak_entity();
                        cx.defer(move |cx| {
                            owner
                                .update(cx, |root, cx| {
                                    if root.select_clip_after_empty_timeline_click() {
                                        cx.notify();
                                    }
                                })
                                .ok();
                        });
                    }
                });
            });
        },
    )
    .absolute()
    .inset_0()
}

impl ScissorsRoot {
    fn begin_marquee(&mut self, event: &MouseDownEvent) {
        if self.is_processing
            || self.preview_ui.timeline_menu.is_some()
            || self.settings_ui.is_present
            || self.export_ui.present
            || self.drag_drop_ui.is_present
            || self.project.confirm_discard.is_some()
        {
            return;
        }
        let modifiers = event.modifiers;
        self.preview_ui.timeline_marquee = Some(Marquee {
            origin: event.position,
            current: event.position,
            additive: modifiers.shift || modifiers.control || modifiers.secondary(),
            dragging: false,
        });
    }

    fn move_marquee(&mut self, event: &MouseMoveEvent, window: &Window) -> bool {
        if event.pressed_button != Some(MouseButton::Left) {
            return self
                .preview_ui
                .timeline_marquee
                .take()
                .is_some_and(|marquee| marquee.dragging);
        }
        self.preview_ui
            .timeline_marquee
            .as_mut()
            .is_some_and(|marquee| {
                marquee.update(event.position, window);
                marquee.dragging
            })
    }
}

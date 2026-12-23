//! Clean up speech in the editor: the scan's status, and a review right on the timeline.
//!
//! While the full screen is hidden, suggestions show as bands on V1. Clicking one selects it in
//! a review bar above the ruler, which listens to it, keeps it, or removes it from V1 right
//! away as its own undoable edit. The selected band has grips that drag its edges to refine
//! the cut first.
use super::{
    project_timeline::{
        MediaDragPreview, ProjectTimelineState, TRIM_HANDLE_WIDTH, TrimPointer, trim_handle,
    },
    review::{DecisionKey, Kind},
    *,
};
use crate::material::{ColorScheme, Symbol, shape, typography};
use m3::{Button, ButtonVariant, M3Text};

/// A review on V1, as the editor's timeline draws it.
pub(in crate::app) struct Suggestions {
    /// The bands and the review bar are showing. The toolbar toggles them.
    pub(super) visible: bool,
    pub(super) bands: Vec<Band>,
    pub(super) current: Option<Current>,
    /// Suggestions the review steps through.
    pub(super) shown: usize,
    /// Suggestions not kept, which Remove all cuts.
    pub(super) cuts: usize,
}

pub(super) struct Band {
    pub key: DecisionKey,
    pub index: usize,
    /// Project seconds the cut covers.
    pub range: (f64, f64),
    pub kind: Kind,
    pub fate: Fate,
    pub title: String,
}

pub(super) struct Current {
    pub key: DecisionKey,
    pub title: String,
    pub kind: Kind,
    /// One-based place among the shown suggestions.
    pub position: Option<usize>,
    pub range: (f64, f64),
    pub fate: Fate,
    pub refined: bool,
    /// Project seconds the edges can move within. Gaps between clips have no edges.
    pub limits: Option<(f64, f64)>,
    /// Whether Listen (`false`) or Hear it cut (`true`) is playing.
    pub playing: Option<bool>,
    /// A removed pause keeps 0.2 s of silence.
    pub shortened: bool,
}

impl Current {
    /// `4 of 9, filler word, 0.6 s`, and anything unusual about the cut.
    fn summary(&self, shown: usize) -> String {
        let mut parts = Vec::new();
        if let Some(position) = self.position {
            parts.push(format!(
                "{} of {}",
                review::count(position),
                review::count(shown)
            ));
        }
        match self.kind {
            Kind::Filler => parts.push("filler word".to_owned()),
            Kind::Unsure => parts.push("short sound, unsure".to_owned()),
            Kind::Pause => {}
        }
        parts.push(labels::format_length(self.range.1 - self.range.0));
        if self.refined {
            parts.push("edges adjusted".to_owned());
        } else if self.shortened && self.fate == Fate::Remove {
            parts.push("0.2 s stays".to_owned());
        }
        if self.fate == Fate::Off {
            parts.push("not selected by your settings".to_owned());
        }
        parts.join(", ")
    }
}

/// Dragging one edge of the selected suggestion's cut.
#[derive(Clone)]
pub(in crate::app) struct EdgeDrag {
    key: DecisionKey,
    leading: bool,
    pointer: TrimPointer,
}

impl ScissorsRoot {
    pub(super) fn timeline_suggestions(&self, review: &Review) -> Suggestions {
        let rules = &self.project.cleanup.rules;
        let session = &review.session;
        let shown = session.shown(review.show, rules);
        let bands = (0..session.entries.len())
            .filter(|&index| session.fate(index, rules) != Fate::Off)
            .map(|index| {
                let entry = &session.entries[index];
                Band {
                    key: entry.key,
                    index,
                    range: session.cut_range(index, rules),
                    kind: entry.kind,
                    fate: session.fate(index, rules),
                    title: entry.title(),
                }
            })
            .collect();
        let current = review
            .current
            .filter(|&index| index < session.entries.len())
            .map(|index| {
                let entry = &session.entries[index];
                Current {
                    key: entry.key,
                    title: entry.title(),
                    kind: entry.kind,
                    position: shown
                        .iter()
                        .position(|&other| other == index)
                        .map(|at| at + 1),
                    range: session.cut_range(index, rules),
                    fate: session.fate(index, rules),
                    refined: session.refined(index),
                    limits: session.edge_limits(index, rules),
                    playing: review.preview.map(|preview| preview.cut),
                    shortened: entry.kind == Kind::Pause
                        && rules.shorten
                        && session.refinable(index),
                }
            });
        Suggestions {
            visible: !self.project.cleanup.timeline_hidden,
            bands,
            current,
            shown: shown.len(),
            cuts: session.count(rules, Fate::Remove),
        }
    }

    fn cleanup_entry(&self, key: DecisionKey) -> Option<usize> {
        self.review()?
            .session
            .entries
            .iter()
            .position(|entry| entry.key == key)
    }

    /// Shows or hides the suggestions on V1.
    pub(super) fn toggle_timeline_suggestions(&mut self, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        let cleanup = &mut self.project.cleanup;
        cleanup.timeline_hidden = !cleanup.timeline_hidden;
    }

    /// Moves an edge of the selected suggestion's cut and shows the frame at it.
    pub(in crate::app) fn drag_cleanup_edge(
        &mut self,
        drag: &EdgeDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &Context<Self>,
    ) -> bool {
        let Some(time) = drag.pointer.time(position, bounds) else {
            return false;
        };
        let Some(index) = self.cleanup_entry(drag.key) else {
            return false;
        };
        self.preview_ui.project_timeline_view = Some(drag.pointer.view());
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review_mut() else {
            return false;
        };
        if !review
            .session
            .move_edge(index, drag.leading, time.seconds, &rules)
        {
            return false;
        }
        let (start, end) = review.session.cut_range(index, &rules);
        let edge = if drag.leading { start } else { end };
        self.stop_cleanup_preview(cx);
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: edge,
            duration: self.project_duration(),
            paused: true,
        });
        self.apply_preview_media_command(
            PlaybackMediaCommand::pause_and_seek(edge),
            true,
            Some(cx),
        );
        true
    }

    /// Cuts the selected suggestion from V1 now, as one undoable edit, then selects the next.
    pub(super) fn remove_suggestion_now(&mut self, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        self.sync_cleanup_layout();
        if self.cleanup_stale() {
            return;
        }
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return;
        };
        let Some(index) = review.current else {
            return;
        };
        let cut = review.session.cut(index, &rules);
        let key = review.session.entries[index].key;
        let at = review.session.cut_range(index, &rules).0;
        if self
            .timeline_editor()
            .remove_suggestions(std::slice::from_ref(&cut))
            == 0
        {
            self.project.error =
                Some("Could not cut this suggestion. Unlock V1 or check its clip.".to_owned());
            return;
        }
        if let Some(review) = self.review_mut() {
            // Undoing the cut brings the suggestion back, still marked for removal.
            review.session.record(key, Fate::Remove);
        }
        self.sync_cleanup_layout();
        let next = self.review().and_then(|review| {
            let shown = review.session.shown(review.show, &rules);
            shown
                .iter()
                .copied()
                .find(|&other| review.session.entries[other].range.0 >= at - 1e-6)
                .or_else(|| shown.last().copied())
        });
        if let Some(next) = next {
            self.select_entry(next, cx);
        } else {
            if let Some(review) = self.review_mut() {
                review.current = None;
            }
            self.seek_cleanup(at, cx);
        }
    }

    pub(super) fn reset_cleanup_edges(&mut self, cx: &Context<Self>) {
        let Some(review) = self.review_mut() else {
            return;
        };
        if let Some(index) = review.current
            && review.session.reset_edges(index)
        {
            self.show_entry(None, cx);
        }
    }
}

/// Shows or hides the suggestions on V1 once a scan has found some.
pub(in crate::app) fn suggestions_toggle(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let View::Ready(suggestions) = &state.cleanup else {
        return None;
    };
    Some(
        m3::Toggle::new(
            "timeline-cleanup-suggestions",
            "Suggestions",
            Symbol::GraphicEq,
            suggestions.visible,
        )
        .enabled(state.enabled)
        .build(&state.scheme, window, cx)
        .debug_selector(|| "timeline-cleanup-suggestions".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.toggle_timeline_suggestions(cx);
            cx.notify();
        })),
    )
}

/// The row under the toolbar: a review, or a scan that needs attention.
pub(in crate::app) fn toolbar(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let scheme = &state.scheme;
    let (status, action) = match &state.cleanup {
        // A running scan shows its progress on the toolbar button.
        View::Closed | View::Scanning(_) => return None,
        View::Ready(suggestions) if !suggestions.visible => return None,
        View::Ready(suggestions) => return Some(review_bar(state, suggestions, window, cx)),
        View::Loading => ("Loading V1 clips…", "Resume scan"),
        View::Paused => ("The scan is paused.", "Resume scan"),
        View::Changed => (CHANGED, "Scan again"),
    };
    Some(
        bar(scheme)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(theme::ui_rem(10.0))
                    .child(status),
            )
            .child(
                Button::new("cleanup-discard", "Discard scan", ButtonVariant::Tonal)
                    .build(scheme, window, cx)
                    .debug_selector(|| "cleanup-discard".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.close_cleanup(true, cx);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("cleanup-show", action, ButtonVariant::Filled)
                    .enabled(state.enabled && !matches!(state.cleanup, View::Loading))
                    .build(scheme, window, cx)
                    .debug_selector(|| "cleanup-show".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.open_cleanup(cx);
                        cx.notify();
                    })),
            ),
    )
}

fn bar(scheme: &ColorScheme) -> gpui::Div {
    m3::panel(scheme)
        .w_full()
        .min_w_0()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::ui_rem(6.0))
        .p(theme::ui_rem(6.0))
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface))
}

/// The pattern a kind of suggestion is drawn with. Kinds differ by pattern, never by color.
/// The element fills its positioned parent.
fn pattern(kind: Kind, ink: gpui::Rgba, ground: gpui::Rgba) -> gpui::AnyElement {
    let fill = div()
        .absolute()
        .inset_0()
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL));
    match kind {
        Kind::Pause => fill
            .bg(ground)
            .child(
                div()
                    .size_full()
                    .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
                    .bg(gpui::pattern_slash(ink, 2.0, 5.0)),
            )
            .into_any_element(),
        Kind::Filler => fill.bg(ink).into_any_element(),
        Kind::Unsure => fill
            .bg(ground)
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| dots(bounds, ink, window),
                )
                .size_full(),
            )
            .into_any_element(),
    }
}

/// Paints a grid of small dots over the visible part of `bounds`.
pub(in crate::app) fn dots(bounds: Bounds<Pixels>, ink: gpui::Rgba, window: &mut Window) {
    let scale = window.rem_size().as_f32() / crate::appearance::BASE_REM_PX;
    let (step, dot) = (6.0 * scale, 2.4 * scale);
    let visible = bounds.intersect(&window.content_mask().bounds);
    let count = |start: Pixels, end: Pixels| {
        crate::numeric::f64_to_u32(f64::from(((end - start).as_f32() / step).floor().max(0.0)))
    };
    let first_column = crate::numeric::f64_to_u32(f64::from(
        ((visible.left() - bounds.left()).as_f32() / step)
            .floor()
            .max(0.0),
    ));
    for column in first_column..count(bounds.left(), visible.right()) {
        for row in 0..count(bounds.top(), visible.bottom()) {
            let offset = |index: u32| {
                px((crate::numeric::u32_to_f32(index) + 0.5).mul_add(step, -dot / 2.0))
            };
            window.paint_quad(
                gpui::fill(
                    Bounds::new(
                        point(bounds.left() + offset(column), bounds.top() + offset(row)),
                        gpui::size(px(dot), px(dot)),
                    ),
                    ink,
                )
                .corner_radii(px(dot / 2.0)),
            );
        }
    }
}

/// A small sample of a suggestion's pattern, beside its text.
pub(super) fn mark(kind: Kind, kept: bool, scheme: &ColorScheme) -> gpui::Div {
    let ink = color(scheme.on_surface);
    div()
        .flex_none()
        .w(theme::ui_rem(12.0))
        .h(theme::ui_rem(24.0))
        .relative()
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .overflow_hidden()
        .map(|mark| {
            if kept {
                mark.border_2().border_dashed().border_color(ink)
            } else {
                mark.child(pattern(kind, ink, color(scheme.transparent)))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
                            .border_1()
                            .border_color(ink),
                    )
            }
        })
}

#[expect(
    clippy::too_many_lines,
    reason = "The bar lays out the suggestion, stepping, listening, deciding and applying."
)]
fn review_bar(
    state: &ProjectTimelineState,
    suggestions: &Suggestions,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let enabled = state.enabled;
    let current = suggestions.current.as_ref();
    let playing = current.and_then(|current| current.playing);
    let kept = current.is_some_and(|current| current.fate == Fate::Keep);
    let cuts = suggestions.cuts;
    let step = |id: &'static str,
                text: &'static str,
                forward: bool,
                window: &mut Window,
                cx: &mut Context<ScissorsRoot>| {
        let at_end = current
            .and_then(|current| current.position)
            .is_some_and(|at| {
                if forward {
                    at == suggestions.shown
                } else {
                    at == 1
                }
            });
        Button::new(id, text, ButtonVariant::Tonal)
            .enabled(enabled && suggestions.shown > 0 && !at_end)
            .build(scheme, window, cx)
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |root, _, _, cx| {
                root.step_entry(forward, cx);
                cx.notify();
            }))
    };
    let listen = |id: &'static str,
                  text: &'static str,
                  cut: bool,
                  window: &mut Window,
                  cx: &mut Context<ScissorsRoot>| {
        let active = playing == Some(cut);
        Button::new(id, if active { "Stop" } else { text }, ButtonVariant::Tonal)
            .enabled(enabled && current.is_some())
            .build(scheme, window, cx)
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |root, _, _, cx| {
                root.toggle_listen(cut, cx);
                cx.notify();
            }))
    };
    let previous = step("timeline-cleanup-prev", "Previous", false, window, cx);
    let next = step("timeline-cleanup-next", "Next", true, window, cx);
    let hear = listen("timeline-cleanup-listen", "Listen", false, window, cx);
    let hear_cut = listen("timeline-cleanup-hear-cut", "Hear it cut", true, window, cx);
    let about = div()
        .flex_1()
        .min_w_0()
        .px(theme::ui_rem(10.0))
        .flex()
        .items_center()
        .gap(theme::ui_rem(12.0))
        .map(|about| match current {
            None => about.child(
                div()
                    .truncate()
                    .m3_type(typography::BODY_SMALL)
                    .text_color(color(scheme.on_surface_variant))
                    .child("Pick a marked spot on V1, or step through them."),
            ),
            Some(current) => about
                .child(mark(current.kind, kept, scheme))
                .child(
                    div()
                        .flex_none()
                        .max_w(gpui::relative(0.5))
                        .truncate()
                        .m3_type(typography::PROJECT_TITLE)
                        .child(current.title.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .m3_type(typography::BODY_SMALL)
                        .text_color(color(scheme.on_surface_variant))
                        .child(current.summary(suggestions.shown)),
                ),
        });
    let reset = current.filter(|current| current.refined).map(|_| {
        Button::new(
            "timeline-cleanup-reset",
            "Reset edges",
            ButtonVariant::Tonal,
        )
        .enabled(enabled)
        .build(scheme, window, cx)
        .debug_selector(|| "timeline-cleanup-reset".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.reset_cleanup_edges(cx);
            cx.notify();
        }))
    });
    bar(scheme)
        .debug_selector(|| "timeline-cleanup-bar".into())
        .child(previous)
        .child(next)
        .child(about)
        .children(reset)
        .child(hear)
        .child(hear_cut)
        .child(
            Button::new("timeline-cleanup-keep", "Keep", ButtonVariant::Tonal)
                .selected(kept)
                .enabled(enabled && current.is_some())
                .build(scheme, window, cx)
                .aria_toggled(gpui::Toggled::from(kept))
                .debug_selector(|| "timeline-cleanup-keep".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.decide_entry(Fate::Keep, cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("timeline-cleanup-remove", "Remove", ButtonVariant::Filled)
                .enabled(enabled && current.is_some())
                .build(scheme, window, cx)
                .debug_selector(|| "timeline-cleanup-remove".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.remove_suggestion_now(cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new(
                "timeline-cleanup-apply",
                if cuts == 1 {
                    "Remove the last one".to_owned()
                } else {
                    format!("Remove all {}", review::count(cuts))
                },
                ButtonVariant::Tonal,
            )
            .enabled(enabled && cuts > 0)
            .build(scheme, window, cx)
            .debug_selector(|| "timeline-cleanup-apply".into())
            .on_click(cx.listener(|root, _, _, cx| {
                root.apply_cleanup(cx);
                cx.notify();
            })),
        )
        .child(
            Button::new("cleanup-show", "Full review", ButtonVariant::Tonal)
                .enabled(enabled)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-show".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.open_cleanup(cx);
                    cx.notify();
                })),
        )
}

/// Suggestion bands over the V1 lane, and grips on the selected one's edges.
pub(in crate::app) fn bands(
    state: &ProjectTimelineState,
    track: usize,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Vec<gpui::AnyElement> {
    let View::Ready(suggestions) = &state.cleanup else {
        return Vec::new();
    };
    if !suggestions.visible || track != state.tracks.primary() {
        return Vec::new();
    }
    let selected = suggestions.current.as_ref().map(|current| current.key);
    let mut elements: Vec<gpui::AnyElement> = suggestions
        .bands
        .iter()
        // The selected band draws last, over any neighbour it touches.
        .filter(|band| Some(band.key) != selected)
        .chain(
            suggestions
                .bands
                .iter()
                .filter(|band| Some(band.key) == selected),
        )
        .map(|band| self::band(state, band, Some(band.key) == selected, cx).into_any_element())
        .collect();
    if let Some(current) = &suggestions.current
        && current.limits.is_some()
        && current.fate != Fate::Off
        && state.enabled
        && !state.tracks[track].locked
    {
        for leading in [true, false] {
            elements.push(edge_grip(state, current, leading, window, cx).into_any_element());
        }
    }
    elements
}

/// How a suggestion looks over footage. The caller places and sizes it.
pub(super) fn band_shape(kind: Kind, kept: bool, current: bool, scheme: &ColorScheme) -> gpui::Div {
    let over = scheme.on_media_scrim;
    let corner = theme::ui_rem(shape::CORNER_EXTRA_SMALL);
    let layer = || div().absolute().inset_0().rounded(corner);
    let shape = layer().overflow_hidden();
    let shape = if kept {
        shape
            .border_2()
            .border_dashed()
            .border_color(color(over.with_alpha(0.9)))
    } else {
        let ink = match kind {
            Kind::Filler => 0.62,
            Kind::Pause => 0.75,
            Kind::Unsure => 0.95,
        };
        shape
            .child(pattern(
                kind,
                color(over.with_alpha(ink)),
                color(scheme.media_scrim.with_alpha(0.6)),
            ))
            .child(layer().border_1().border_color(color(over.with_alpha(0.8))))
    };
    div().child(shape).when(current, |band| {
        band.child(layer().border_3().border_color(color(scheme.on_surface)))
    })
}

fn band(
    state: &ProjectTimelineState,
    band: &Band,
    current: bool,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let index = band.index;
    let (start, end) = band.range;
    band_shape(band.kind, band.fate == Fate::Keep, current, scheme)
        .id(format!("cleanup-band-{index}"))
        .debug_selector(move || format!("cleanup-band-{index}"))
        .absolute()
        .top_0()
        .bottom_0()
        .left(gpui::relative(view.fraction(start)))
        .w(gpui::relative(crate::numeric::f64_to_f32(
            (end - start) / view.span(),
        )))
        .min_w(theme::ui_rem(6.0))
        .role(gpui::Role::Button)
        .aria_label(format!(
            "{}, {}{}",
            band.title,
            review::clock(start, true),
            if band.fate == Fate::Keep {
                ", kept"
            } else {
                ""
            }
        ))
        .aria_selected(current)
        .cursor_pointer()
        // The clip underneath would otherwise start a move.
        .block_mouse_except_scroll()
        .on_click(cx.listener(move |root, _, _, cx| {
            cx.stop_propagation();
            root.select_entry(index, cx);
            cx.notify();
        }))
}

/// A grip on one edge of the selected suggestion's cut. It sits just outside the band, so
/// the band itself stays clickable.
fn edge_grip(
    state: &ProjectTimelineState,
    current: &Current,
    leading: bool,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let id = format!("cleanup-edge-{}", if leading { "start" } else { "end" });
    let edge = if leading {
        current.range.0
    } else {
        current.range.1
    };
    let pointer = TrimPointer::new(&id, edge, view, window, cx);
    let rail = div()
        .absolute()
        .top(theme::ui_rem(2.0))
        .bottom(theme::ui_rem(2.0))
        .w(theme::ui_rem(6.0))
        .when(leading, gpui::Styled::right_0)
        .when(!leading, gpui::Styled::left_0)
        .rounded(theme::ui_rem(shape::CORNER_FULL))
        .bg(color(scheme.primary))
        .border_1()
        .border_color(color(scheme.on_primary));
    trim_handle(
        &id,
        if leading {
            "Move where the cut starts"
        } else {
            "Move where the cut ends"
        },
        &pointer,
    )
    .debug_selector({
        let id = id.clone();
        move || id
    })
    .role(gpui::Role::Splitter)
    .top_0()
    .bottom_0()
    .left(gpui::relative(view.fraction(edge)))
    .w(theme::ui_rem(TRIM_HANDLE_WIDTH))
    // Center the rail on the edge.
    .ml(theme::ui_rem(if leading {
        -TRIM_HANDLE_WIDTH + 3.0
    } else {
        -3.0
    }))
    .child(rail)
    .on_drag(
        EdgeDrag {
            key: current.key,
            leading,
            pointer,
        },
        |_, _, _, cx| cx.new(|_| MediaDragPreview),
    )
}

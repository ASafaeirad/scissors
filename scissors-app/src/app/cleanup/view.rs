//! Clean up speech in the editor: the scan's status, and a review right on the timeline.
//!
//! While the full screen is hidden, suggestions show as bands on V1. Clicking one selects it in
//! a review bar above the ruler, which listens to it, keeps it, or removes it from V1 right
//! away as its own undoable edit. The selected band has grips that drag its edges to refine
//! the cut first.
use super::{
    project_timeline::{
        CLIP_INSET, MediaDragPreview, ProjectTimelineState, TRIM_HANDLE_WIDTH, TrimPointer,
        trim_handle,
    },
    review::{DecisionKey, Kind},
    *,
};
use crate::material::{ColorScheme, Symbol, shape, spacing, typography};
use m3::{Button, ButtonSize, ButtonVariant, IconButton, IconButtonSize, M3Text};

/// A review on V1, as the editor's timeline draws it.
pub(in crate::app) struct Suggestions {
    /// The bands and the review bar are showing. The toolbar chip toggles them.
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
    const fn status(&self) -> &'static str {
        match self.fate {
            Fate::Keep => "Kept",
            Fate::Remove if self.shortened && !self.refined => "Remove shortens it to 0.2 s",
            Fate::Remove => "Remove cuts it from V1",
            Fate::Off => "Not selected by your settings",
        }
    }

    fn summary(&self) -> String {
        format!(
            "{}, {:.1} s long{}. {}.",
            review::clock(self.range.0, true),
            self.range.1 - self.range.0,
            if self.refined { ", edges adjusted" } else { "" },
            self.status()
        )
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

/// The toolbar's way into the review: a chip that shows or hides the suggestions on V1.
pub(in crate::app) fn toolbar_chip(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let View::Ready(suggestions) = &state.cleanup else {
        return None;
    };
    Some(
        m3::Chip::new(
            "timeline-cleanup-suggestions",
            format!("Speech suggestions ({})", review::count(suggestions.shown)),
            m3::ChipKind::Filter,
        )
        .selected(suggestions.visible)
        .enabled(state.enabled)
        .build(&state.scheme, window, cx)
        .debug_selector(|| "timeline-cleanup-suggestions".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.toggle_timeline_suggestions(cx);
            cx.notify();
        })),
    )
}

/// The row under the toolbar: the scan's progress, or the review bar.
pub(in crate::app) fn toolbar(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let scheme = &state.scheme;
    let (status, progress, action) = match &state.cleanup {
        View::Closed => return None,
        View::Ready(suggestions) if !suggestions.visible => return None,
        View::Ready(suggestions) => return Some(review_bar(state, suggestions, window, cx)),
        View::Scanning(fraction) => (
            format!("Scanning speech, {:.0}%", fraction * 100.0),
            Some(*fraction),
            "Show scan",
        ),
        View::Loading => ("Loading V1 clips…".into(), None, "Resume"),
        View::Paused => ("Scan paused".into(), None, "Resume scan"),
        View::Changed => (CHANGED.to_owned(), None, "Scan again"),
    };
    Some(
        bar(scheme)
            .child(
                div()
                    .m3_type(typography::TITLE_SMALL)
                    .child("Clean up speech"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(theme::ui_rem(160.0))
                    .text_color(color(scheme.on_surface_variant))
                    .child(status),
            )
            .children(progress.map(|fraction| {
                div().w(theme::ui_rem(160.0)).child(
                    m3::LinearProgress::new("cleanup-mini-progress", "Scan progress", fraction)
                        .build(scheme),
                )
            }))
            .child(
                Button::new("cleanup-show", action, ButtonVariant::Tonal)
                    .size(ButtonSize::ExtraSmall)
                    .icon(Symbol::RateReview)
                    .enabled(state.enabled && !matches!(state.cleanup, View::Loading))
                    .build(scheme, window, cx)
                    .debug_selector(|| "cleanup-show".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.open_cleanup(cx);
                        cx.notify();
                    })),
            )
            .child(discard(scheme, window, cx)),
    )
}

fn bar(scheme: &ColorScheme) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme::ui_rem(spacing::SPACE_3))
        .px(theme::ui_rem(spacing::SPACE_3))
        .py(theme::ui_rem(spacing::SPACE_2))
        .rounded(theme::ui_rem(shape::CORNER_LARGE))
        .bg(color(scheme.surface_container))
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface))
}

fn discard(
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    IconButton::new("cleanup-discard", Symbol::Close, "Discard the scan")
        .size(IconButtonSize::ExtraSmall)
        .build(scheme, window, cx)
        .debug_selector(|| "cleanup-discard".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.close_cleanup(true, cx);
            cx.notify();
        }))
}

const fn kind_colors(
    scheme: &ColorScheme,
    kind: Kind,
) -> (theme::RgbaToken, theme::RgbaToken, Symbol) {
    match kind {
        Kind::Pause => (
            scheme.secondary_container,
            scheme.on_secondary_container,
            Symbol::Pause,
        ),
        Kind::Filler => (
            scheme.tertiary_container,
            scheme.on_tertiary_container,
            Symbol::ChatBubble,
        ),
        Kind::Unsure => (
            scheme.tertiary_container,
            scheme.on_tertiary_container,
            Symbol::Help,
        ),
    }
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
    let row = || {
        div()
            .flex()
            .items_center()
            .gap(theme::ui_rem(spacing::SPACE_1))
    };
    let (title, summary, (container, content, symbol)) = current.map_or_else(
        || {
            (
                "Speech suggestions".to_owned(),
                "Click a band on V1, or step through the suggestions.".to_owned(),
                (
                    scheme.secondary_container,
                    scheme.on_secondary_container,
                    Symbol::GraphicEq,
                ),
            )
        },
        |current| {
            (
                current.title.clone(),
                current.summary(),
                kind_colors(scheme, current.kind),
            )
        },
    );
    let step = |id: &'static str,
                symbol: Symbol,
                text: &'static str,
                forward: bool,
                window: &mut Window,
                cx: &mut Context<ScissorsRoot>| {
        IconButton::new(id, symbol, text)
            .size(IconButtonSize::ExtraSmall)
            .enabled(enabled && suggestions.shown > 0)
            .build(scheme, window, cx)
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |root, _, _, cx| {
                root.step_entry(forward, cx);
                cx.notify();
            }))
    };
    let playing = current.and_then(|current| current.playing);
    let listen = |id: &'static str,
                  text: &'static str,
                  symbol: Symbol,
                  variant: ButtonVariant,
                  cut: bool,
                  window: &mut Window,
                  cx: &mut Context<ScissorsRoot>| {
        let active = playing == Some(cut);
        Button::new(id, if active { "Stop" } else { text }, variant)
            .icon(if active { Symbol::Stop } else { symbol })
            .size(ButtonSize::ExtraSmall)
            .enabled(enabled && current.is_some())
            .build(scheme, window, cx)
            .debug_selector(move || id.into())
            .on_click(cx.listener(move |root, _, _, cx| {
                root.toggle_listen(cut, cx);
                cx.notify();
            }))
    };
    let decide = |id: &'static str,
                  text: &'static str,
                  symbol: Symbol,
                  value: Fate,
                  window: &mut Window,
                  cx: &mut Context<ScissorsRoot>| {
        // Keep is a choice that stays; Remove is an action that cuts.
        let chosen = value == Fate::Keep && current.is_some_and(|current| current.fate == value);
        Button::new(
            id,
            text,
            if chosen || value == Fate::Remove {
                ButtonVariant::Filled
            } else {
                ButtonVariant::Outlined
            },
        )
        .icon(symbol)
        .size(ButtonSize::ExtraSmall)
        .selected(chosen)
        .enabled(enabled && current.is_some())
        .build(scheme, window, cx)
        .debug_selector(move || id.into())
        .on_click(cx.listener(move |root, _, _, cx| {
            if value == Fate::Remove {
                root.remove_suggestion_now(cx);
            } else {
                root.decide_entry(value, cx);
            }
            cx.notify();
        }))
    };
    let cuts = suggestions.cuts;
    bar(scheme)
        .debug_selector(|| "timeline-cleanup-bar".into())
        .child(
            div()
                .flex_1()
                .min_w(theme::ui_rem(220.0))
                .flex()
                .items_center()
                .gap(theme::ui_rem(spacing::SPACE_3))
                .child(
                    div()
                        .flex_none()
                        .size(theme::ui_rem(32.0))
                        .rounded(theme::ui_rem(shape::CORNER_SMALL))
                        .bg(color(container))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(m3::m3_icon(symbol, false, 18.0, color(content))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .m3_type(typography::TITLE_SMALL)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .m3_type(typography::BODY_SMALL)
                                .text_color(color(scheme.on_surface_variant))
                                .truncate()
                                .child(summary),
                        ),
                ),
        )
        .child(
            row()
                .child(step(
                    "timeline-cleanup-prev",
                    Symbol::ChevronLeft,
                    "Previous suggestion",
                    false,
                    window,
                    cx,
                ))
                .child(
                    div()
                        .min_w(theme::ui_rem(48.0))
                        .text_center()
                        .m3_type(typography::LABEL_MEDIUM)
                        .text_color(color(scheme.on_surface_variant))
                        .child(current.and_then(|current| current.position).map_or_else(
                            || review::count(suggestions.shown),
                            |at| {
                                format!(
                                    "{} of {}",
                                    review::count(at),
                                    review::count(suggestions.shown)
                                )
                            },
                        )),
                )
                .child(step(
                    "timeline-cleanup-next",
                    Symbol::ChevronRight,
                    "Next suggestion",
                    true,
                    window,
                    cx,
                )),
        )
        .child(
            row()
                .gap(theme::ui_rem(spacing::SPACE_2))
                .child(listen(
                    "timeline-cleanup-listen",
                    "Listen",
                    Symbol::PlayArrow,
                    ButtonVariant::Tonal,
                    false,
                    window,
                    cx,
                ))
                .child(listen(
                    "timeline-cleanup-hear-cut",
                    "Hear it cut",
                    Symbol::ContentCut,
                    ButtonVariant::Text,
                    true,
                    window,
                    cx,
                )),
        )
        .child(
            row()
                .gap(theme::ui_rem(spacing::SPACE_2))
                .child(decide(
                    "timeline-cleanup-keep",
                    "Keep",
                    Symbol::Check,
                    Fate::Keep,
                    window,
                    cx,
                ))
                .child(decide(
                    "timeline-cleanup-remove",
                    "Remove",
                    Symbol::ContentCut,
                    Fate::Remove,
                    window,
                    cx,
                ))
                .child(
                    IconButton::new(
                        "timeline-cleanup-reset",
                        Symbol::RestartAlt,
                        "Reset the edges",
                    )
                    .size(IconButtonSize::ExtraSmall)
                    .enabled(enabled && current.is_some_and(|current| current.refined))
                    .build(scheme, window, cx)
                    .debug_selector(|| "timeline-cleanup-reset".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.reset_cleanup_edges(cx);
                        cx.notify();
                    })),
                ),
        )
        .child(
            row()
                .gap(theme::ui_rem(spacing::SPACE_2))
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
                    .icon(Symbol::ContentCut)
                    .size(ButtonSize::ExtraSmall)
                    .enabled(enabled && cuts > 0)
                    .build(scheme, window, cx)
                    .debug_selector(|| "timeline-cleanup-apply".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.apply_cleanup(cx);
                        cx.notify();
                    })),
                )
                .child(
                    Button::new("cleanup-show", "Full review", ButtonVariant::Text)
                        .icon(Symbol::RateReview)
                        .size(ButtonSize::ExtraSmall)
                        .enabled(enabled)
                        .build(scheme, window, cx)
                        .debug_selector(|| "cleanup-show".into())
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.open_cleanup(cx);
                            cx.notify();
                        })),
                )
                .child(discard(scheme, window, cx)),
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

fn band(
    state: &ProjectTimelineState,
    band: &Band,
    current: bool,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let accent = match (band.fate, band.kind) {
        (Fate::Keep, _) => scheme.outline,
        (_, Kind::Pause) => scheme.secondary,
        _ => scheme.tertiary,
    };
    let fill = match band.fate {
        Fate::Keep => 0.12,
        _ if current => 0.45,
        _ => 0.32,
    };
    let index = band.index;
    let (start, end) = band.range;
    div()
        .id(format!("cleanup-band-{index}"))
        .debug_selector(move || format!("cleanup-band-{index}"))
        .absolute()
        .top(theme::ui_rem(CLIP_INSET))
        .bottom(theme::ui_rem(CLIP_INSET))
        .left(gpui::relative(view.fraction(start)))
        .w(gpui::relative(crate::numeric::f64_to_f32(
            (end - start) / view.span(),
        )))
        .min_w(theme::ui_rem(3.0))
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .bg(color(accent.with_alpha(fill)))
        .when(current, |band| {
            band.border_2().border_color(color(scheme.primary))
        })
        .when(!current, |band| band.border_1().border_color(color(accent)))
        .when(
            band.fate == Fate::Keep || band.kind == Kind::Unsure,
            gpui::Styled::border_dashed,
        )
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
    .top(theme::ui_rem(CLIP_INSET))
    .bottom(theme::ui_rem(CLIP_INSET))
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

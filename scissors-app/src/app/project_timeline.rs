//! The project timeline selects and moves instances, never library sources.
//!
//! Layout: a toolbar, then a fixed header column beside a ruler and one lane per track. The
//! ruler and lanes share a width, so a project time maps to the same x in each. A video clip
//! holds its picture and, joined underneath, the sound it plays.
use super::components::TooltipButton;
use super::hotkeys::PREVIEW_SEEK_FOCUS_ID;
use super::labels::{display_name, format_clock, format_length, format_timecode};
use super::m3::{self, M3Text};
use super::popup_menu::{MenuPlacement, MenuTarget, OpenMenu, popup_menu};
use super::project::ClipPlacement;
use super::project_playhead::PlayheadChange;
use super::project_tracks::{TrackKind, TrackToggle, Tracks};
use super::timeline_edit::{
    AudioLink, EditGesture, GestureTime, RollBoundary, TimelineEdit, audio_link, clip_extent,
    smart_guides,
};
use super::*;
use crate::material::{self, Symbol, shape, typography};
use scissors_core::types::TimelineSource;
use std::{cell::Cell, rc::Rc};

/// The visible time range is UI state, independent of the exported project duration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TimelineView {
    start: f64,
    span: f64,
}

impl TimelineView {
    pub(super) fn from_saved_span(span: f64) -> Option<Self> {
        (span.is_finite() && span > 0.0).then_some(Self { start: 0.0, span })
    }

    pub(super) const fn span(self) -> f64 {
        self.span
    }

    /// Shows all of `duration`. An empty timeline shows its first minute.
    pub(super) const fn fit(duration: f64) -> Self {
        Self {
            start: 0.0,
            span: if duration > 0.0 {
                duration.max(1.0)
            } else {
                60.0
            },
        }
    }

    pub(super) fn fraction(self, time: f64) -> f32 {
        crate::numeric::f64_to_f32((time - self.start) / self.span)
    }

    const fn time(self, fraction: f64) -> f64 {
        fraction.mul_add(self.span, self.start).max(0.0)
    }

    fn zoom(&mut self, factor: f64, anchor: Option<f64>) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let span = (self.span / factor).clamp(MIN_SPAN, MAX_SPAN);
        if let Some(time) = anchor {
            let fraction = (time - self.start) / self.span;
            if (0.0..=1.0).contains(&fraction) {
                self.start = fraction.mul_add(self.span - span, self.start).max(0.0);
            }
        }
        self.span = span;
    }
}

/// The narrowest and widest visible spans, in seconds.
const MIN_SPAN: f64 = 0.1;
const MAX_SPAN: f64 = 86400.0 * 7.0;
/// The zoom slider runs from the fitted span down to this many seconds.
const SLIDER_MIN_SPAN: f64 = 1.0;

impl ScissorsRoot {
    /// Hover requests share the bounded, latest-only scrub worker. Playback state
    /// stays at the edit playhead while the decoder temporarily shows another frame.
    fn update_preview_axis(
        &mut self,
        position: Point<Pixels>,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.preview_ui.preview_axis_enabled
            || self.is_processing
            || self.preview_ui.playback.is_playing()
            || pressed
            || self.preview_ui.playback.dragging().is_some()
        {
            self.clear_preview_axis(cx);
            return;
        }
        let Some(bounds) = self.preview_ui.timeline_track_bounds else {
            return;
        };
        if position.x < bounds.left() || position.x > bounds.right() || position.y < bounds.top() {
            self.clear_preview_axis(cx);
            return;
        }
        let view = self.project_timeline_view();
        let fraction = f64::from((position.x - bounds.left()).as_f32())
            / f64::from(bounds.size.width.as_f32()).max(1.0);
        // Sub-frame pointer moves do no work; use source cadence when known.
        let fps = self
            .selected_source_metadata()
            .and_then(|metadata| metadata.frame_rate)
            .filter(|fps| fps.is_finite() && *fps > 0.0)
            .unwrap_or(30.0);
        let time = ((view.start + fraction * view.span) * fps).floor() / fps;
        let time = time.clamp(0.0, self.project_duration());
        if self.preview_ui.playback.hover == Some(time) {
            return;
        }
        let target = self.hover_project_time(time);
        self.queue_trim_preview_seek(target, Some(cx));
        cx.notify();
    }

    fn clear_preview_axis(&mut self, cx: &mut Context<Self>) {
        if self.preview_ui.playback.hover.take().is_some() {
            self.finish_trim_preview_seek(Some(cx));
            cx.notify();
        }
    }

    pub(super) fn project_timeline_view(&self) -> TimelineView {
        self.preview_ui
            .project_timeline_view
            .unwrap_or_else(|| TimelineView::fit(self.project_duration()))
    }

    const fn set_project_timeline_zoom(&mut self, view: TimelineView) {
        self.preview_ui.project_timeline_view = Some(view);
        self.preview_ui.timeline_zoom_set = true;
    }

    pub(super) fn zoom_project_timeline(&mut self, factor: f64, anchor: Option<f64>) {
        let mut view = self.project_timeline_view();
        let previous_span = view.span;
        view.zoom(factor, anchor);
        if (view.span - previous_span).abs() > f64::EPSILON {
            self.set_project_timeline_zoom(view);
        }
    }

    fn zoom_project_timeline_from_gesture(&mut self, factor: f64) {
        let anchor = self.edit_project_time();
        self.zoom_project_timeline(factor, Some(anchor));
    }

    /// Keep the current zoom and pan only when the playhead is outside the view.
    pub(super) fn reveal_project_playhead(&mut self) {
        let time = self.displayed_project_time();
        let mut view = self.project_timeline_view();
        if time < view.start || time >= view.start + view.span {
            view.start = view.span.mul_add(-0.1, time).max(0.0);
            self.preview_ui.project_timeline_view = Some(view);
        }
    }

    fn pan_project_timeline(&mut self, start: f64) {
        let mut view = self.project_timeline_view();
        view.start = start.max(0.0);
        self.preview_ui.project_timeline_view = Some(view);
    }

    fn scroll_project_timeline(&mut self, event: &ScrollWheelEvent) -> bool {
        let delta = event.delta.pixel_delta(px(20.0));
        if event.modifiers.control {
            self.zoom_project_timeline_from_gesture((f64::from(delta.y.as_f32()) * 0.01).exp());
        } else {
            // Linux and Windows already convert Shift+wheel to an X delta.
            // Use Y only when the platform leaves the wheel on its original axis.
            let horizontal = if delta.x == px(0.0) && event.modifiers.shift {
                delta.y
            } else {
                delta.x
            };
            if horizontal == px(0.0) {
                return false;
            }
            let Some(bounds) = self.preview_ui.timeline_track_bounds else {
                return false;
            };
            let view = self.project_timeline_view();
            let fraction =
                f64::from(horizontal.as_f32()) / f64::from(bounds.size.width.as_f32().max(1.0));
            self.pan_project_timeline(fraction.mul_add(-view.span, view.start));
        }
        true
    }

    fn seek_project_timeline_gap(
        &mut self,
        position: Point<Pixels>,
        gap: Pixels,
        cx: &Context<Self>,
    ) -> bool {
        let Some(bounds) = self.preview_ui.timeline_track_bounds else {
            return false;
        };
        if position.x < bounds.left()
            || position.x > bounds.right()
            || position.y < bounds.bottom()
            || position.y >= bounds.bottom() + gap
        {
            return false;
        }
        let sought = self.seek_project_timeline(position, PlayheadChange::PositionOnly, cx);
        self.select_clip_after_empty_timeline_click() || sought
    }

    fn seek_project_timeline(
        &mut self,
        position: Point<Pixels>,
        trigger: PlayheadChange,
        cx: &Context<Self>,
    ) -> bool {
        let Some(bounds) = self.preview_ui.timeline_track_bounds else {
            return false;
        };
        let fraction = timeline_slider_percent_from_bounds(position, bounds);
        let time = self.project_timeline_view().time(fraction);
        self.preview_timeline_enabled() && self.seek_project_time(time, trigger, Some(cx))
    }

    fn drop_library_source(&mut self, source_id: &str, position: Point<Pixels>) -> bool {
        self.drop_library_source_on(source_id, position, None)
    }

    /// Adds a library source where it was dropped: at the pointer's time, on `track` when it
    /// holds the source's kind, otherwise on the default track.
    fn drop_library_source_on(
        &mut self,
        source_id: &str,
        position: Point<Pixels>,
        track: Option<usize>,
    ) -> bool {
        let Some(bounds) = self.preview_ui.timeline_track_bounds else {
            return false;
        };
        if bounds.size.width <= px(0.0) {
            return false;
        }
        let view = self.project_timeline_view();
        let time = view.time(timeline_slider_percent_from_bounds(position, bounds));
        let offset = crate::numeric::rounded_f64_to_u64(time * 1000.0);
        let first_clip = !self.preview_ui.first_clip_zoomed;
        let added = match track {
            Some(track) => self.add_library_clip_on_track(source_id, offset, track),
            None => self.add_library_clip_at(source_id, offset),
        };
        if !added {
            return false;
        }
        // Keep the drop position stable when the new clip extends the project duration.
        // The first clip keeps the zoom it set in `zoom_to_first_project_clip`.
        if !first_clip {
            self.preview_ui.project_timeline_view = Some(view);
        }
        true
    }

    /// Zooms out once, when the first clip ever lands on the timeline, so the track
    /// spans 110% of the project length. Later clips keep whatever scale is in use.
    pub(super) fn zoom_to_first_project_clip(&mut self) {
        if std::mem::replace(&mut self.preview_ui.first_clip_zoomed, true) {
            return;
        }
        self.set_project_timeline_zoom(TimelineView {
            start: 0.0,
            span: self.project_duration() * FIRST_CLIP_TRACK_SPAN,
        });
    }

    pub(super) fn remove_selected_project_clips(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.selected_project_clip_ids();
        let ids: Vec<_> = selection.iter().map(String::as_str).collect();
        if !self.remove_project_clips(&ids) {
            return false;
        }
        // Keep timeline shortcuts available when the focused clip is removed.
        self.focus_registered_control(PREVIEW_SEEK_FOCUS_ID, window, cx);
        true
    }

    pub(super) fn toggle_preview_axis(&mut self, cx: &mut Context<Self>) {
        if self.is_processing {
            return;
        }
        self.clear_preview_axis(cx);
        self.preview_ui.preview_axis_enabled = !self.preview_ui.preview_axis_enabled;
    }

    pub(super) fn toggle_timeline_snap(&mut self) {
        if self.is_processing {
            return;
        }
        self.preview_ui.timeline_snap = !self.preview_ui.timeline_snap;
        if self.preview_ui.timeline_snap {
            self.timeline_editor()
                .apply(super::timeline_edit::TimelineEdit::Reconcile);
        }
    }

    pub(super) fn toggle_timeline_smart_guides(&mut self) {
        if self.is_processing {
            return;
        }
        self.preview_ui.timeline_smart_guides = !self.preview_ui.timeline_smart_guides;
        self.clear_timeline_guides();
    }

    fn drag_project_clip(
        &mut self,
        drag: &ClipDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> bool {
        let width = f64::from(bounds.size.width.as_f32());
        if width <= 0.0 {
            return false;
        }
        let x = position.x - bounds.origin.x - drag.grab_x.get();
        let seconds = drag.view.time(f64::from(x.as_f32()) / width);
        self.preview_ui.project_timeline_view = Some(drag.view);
        let moved = self.timeline_editor().move_gesture(
            &drag.gesture,
            &drag.id,
            GestureTime {
                seconds,
                snap_tolerance: f64::from(SNAP_DISTANCE) * drag.view.span / width,
            },
            drag.length,
        );
        self.update_timeline_guides(&[&drag.id]) | moved
    }

    fn drag_project_trim(
        &mut self,
        drag: &ClipTrimDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> bool {
        let Some(time) = drag.pointer.time(position, bounds) else {
            return false;
        };
        self.preview_ui.project_timeline_view = Some(drag.pointer.view);
        if drag.start {
            self.preview_ui.timeline_open_gap = Some((drag.id.clone(), drag.gesture.clone()));
        }
        let trimmed = self.timeline_editor().trim_gesture(
            &drag.gesture,
            &drag.id,
            drag.start,
            time,
            drag.initial_start,
            drag.initial_offset,
        );
        self.update_timeline_guides(&[&drag.id]) | trimmed
    }

    fn drag_project_roll(
        &mut self,
        drag: &ClipRollDrag,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> bool {
        let Some(time) = drag.pointer.time(position, bounds) else {
            return false;
        };
        self.preview_ui.project_timeline_view = Some(drag.pointer.view);
        let rolled = self.timeline_editor().roll_gesture(
            &drag.gesture,
            &drag.left,
            &drag.right,
            &drag.boundary,
            time,
        );
        self.update_timeline_guides(&[&drag.left, &drag.right]) | rolled
    }

    /// Shows smart guides where the dragged clips' edges meet clip edges on other tracks.
    /// Returns whether they changed.
    fn update_timeline_guides(&mut self, ids: &[&str]) -> bool {
        let guides = if self.preview_ui.timeline_smart_guides {
            smart_guides(&self.project_timeline_clips(), ids)
        } else {
            Vec::new()
        };
        if guides == self.preview_ui.timeline_guides {
            return false;
        }
        self.preview_ui.timeline_guides = guides;
        true
    }

    fn clear_timeline_guides(&mut self) -> bool {
        !std::mem::take(&mut self.preview_ui.timeline_guides).is_empty()
    }

    /// Ends a leading trim: snap closes the gap it left open, in the trim's undo step.
    fn close_open_timeline_gap(&mut self) -> bool {
        let Some((_, gesture)) = self.preview_ui.timeline_open_gap.take() else {
            return false;
        };
        self.timeline_editor()
            .gesture(&gesture, super::timeline_edit::TimelineEdit::Reconcile)
    }
}

/// The visible span after the first clip is added, as a multiple of the project length.
const FIRST_CLIP_TRACK_SPAN: f64 = 1.1;
/// Pixels within which a dragged edge snaps to a target.
const SNAP_DISTANCE: f32 = 8.0;

/// Ruler steps in seconds, from a tenth of a second to half a day.
const TICK_STEPS: [f64; 19] = [
    0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0,
    3600.0, 7200.0, 18000.0, 43200.0,
];
/// Labeled ticks are at least this many pixels apart.
const MIN_MAJOR_TICK_DISTANCE: f32 = 96.0;

/// The smallest step whose labeled ticks are far enough apart to read.
fn major_tick_step(span: f64, width: f32) -> f64 {
    let min_step = span * f64::from(MIN_MAJOR_TICK_DISTANCE) / f64::from(width.max(1.0));
    TICK_STEPS
        .into_iter()
        .find(|step| *step >= min_step)
        .unwrap_or(TICK_STEPS[TICK_STEPS.len() - 1])
}

/// Times of the ticks inside `view`.
fn ruler_ticks(view: TimelineView, step: f64) -> Vec<f64> {
    let end = view.start + view.span;
    let first = (view.start / step).ceil();
    // Far more than fit on screen, so a tiny step can't run away.
    (0_u32..10_000)
        .map(|index| (first + f64::from(index)) * step)
        .take_while(|time| *time <= step.mul_add(1e-6, end))
        .collect()
}

/// Ruler labels show tenths only while ticks are closer than a second.
fn ruler_label(seconds: f64, step: f64) -> String {
    if step < 1.0 {
        let tenths = crate::numeric::rounded_f64_to_u64(seconds.max(0.0) * 10.0);
        let clock = format_clock(std::time::Duration::from_secs(tenths / 10).as_secs_f64());
        format!("{clock}.{}", tenths % 10)
    } else {
        format_clock(seconds)
    }
}

/// Maps a visible span to the zoom slider, where 0 is the fitted view and 1 is zoomed in.
fn zoom_fraction(span: f64, fit_span: f64) -> f64 {
    let range = (fit_span / SLIDER_MIN_SPAN).ln();
    if range <= 0.0 {
        return 0.0;
    }
    ((fit_span / span).ln() / range).clamp(0.0, 1.0)
}

fn span_from_zoom_fraction(fraction: f64, fit_span: f64) -> f64 {
    let fit_span = fit_span.max(SLIDER_MIN_SPAN);
    (fit_span * (SLIDER_MIN_SPAN / fit_span).powf(fraction.clamp(0.0, 1.0)))
        .clamp(MIN_SPAN, MAX_SPAN)
}

#[derive(Clone)]
pub(super) struct LibrarySourceDrag(pub(super) String);

pub(super) struct LibraryDragPreview {
    pub(super) name: String,
    pub(super) scheme: material::ColorScheme,
}

impl Render for LibraryDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        m3::m3_surface(self.scheme.secondary_container, shape::CORNER_SMALL)
            .px(theme::ui_rem(12.0))
            .py(theme::ui_rem(8.0))
            .max_w(theme::ui_rem(240.0))
            .text_color(color(self.scheme.on_secondary_container))
            .m3_type(typography::LABEL_MEDIUM)
            .truncate()
            .child(self.name.clone())
    }
}

#[derive(Clone)]
struct ClipDrag {
    id: String,
    grab_x: Rc<Cell<Pixels>>,
    /// Project seconds, for snapping the trailing edge.
    length: f64,
    view: TimelineView,
    gesture: EditGesture,
}

/// Keep the initial pointer-to-edge distance throughout the resize.
#[derive(Clone)]
pub(super) struct TrimPointer {
    down_x: Rc<Cell<Pixels>>,
    edge: f64,
    view: TimelineView,
}

impl TrimPointer {
    pub(super) fn new(
        id: &str,
        edge: f64,
        view: TimelineView,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let down_x = window.use_keyed_state(format!("{id}-down-x"), cx, |_, _| {
            Rc::new(Cell::new(px(0.0)))
        });
        Self {
            down_x: Rc::clone(down_x.read(cx)),
            edge,
            view,
        }
    }

    pub(super) const fn view(&self) -> TimelineView {
        self.view
    }

    pub(super) fn time(
        &self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
    ) -> Option<GestureTime> {
        let width = f64::from(bounds.size.width.as_f32());
        let delta = f64::from((position.x - self.down_x.get()).as_f32());
        (width > 0.0).then(|| GestureTime {
            seconds: (delta / width).mul_add(self.view.span, self.edge),
            snap_tolerance: f64::from(SNAP_DISTANCE) * self.view.span / width,
        })
    }
}

#[derive(Clone)]
struct ClipTrimDrag {
    id: String,
    start: bool,
    initial_start: f64,
    initial_offset: u64,
    pointer: TrimPointer,
    gesture: EditGesture,
}

#[derive(Clone)]
struct ClipRollDrag {
    left: String,
    right: String,
    boundary: Rc<RollBoundary>,
    pointer: TrimPointer,
    gesture: EditGesture,
}

#[derive(Clone, Copy)]
struct PlayheadDrag;

#[derive(Clone)]
struct ScrollbarDrag {
    grab_x: Rc<Cell<Pixels>>,
    /// Seconds the whole scrollbar track stands for.
    total: f64,
    span: f64,
}

#[derive(Clone)]
struct ZoomDrag {
    fit_span: f64,
}

pub(super) struct MediaDragPreview;
impl Render for MediaDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(theme::ui_rem(1.0))
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "The timeline renders from independent editing, history, and playback flags."
)]
pub(super) struct ProjectTimelineState {
    pub(super) scheme: material::ColorScheme,
    pub(super) cleanup: cleanup::View,
    pub(super) assistant: livestream::Assistant,
    /// Every placed clip with its rendered source, in clip order.
    pub(super) clips: Vec<(ClipPlacement, TimelineSource)>,
    pub(super) tracks: Tracks,
    pub(super) files: Vec<FileItem>,
    pub(super) selected: Option<String>,
    pub(super) selection: std::collections::HashSet<String>,
    pub(super) marquee: Option<super::timeline_marquee::Marquee>,
    pub(super) duration: f64,
    pub(super) current: f64,
    pub(super) view: TimelineView,
    pub(super) enabled: bool,
    pub(super) snap: bool,
    pub(super) smart_guides: bool,
    /// Smart guide times while a clip edge is dragged.
    pub(super) guides: Vec<f64>,
    pub(super) preview_axis_enabled: bool,
    pub(super) preview_axis_time: Option<f64>,
    pub(super) menu: Option<OpenMenu>,
    pub(super) tooltip_visible_id: Option<String>,
    /// Frames per second that timecodes count in.
    pub(super) frame_rate: f64,
    /// Paths of project media that no longer exist.
    pub(super) missing: std::collections::HashSet<String>,
    /// The ruler's width from the last layout, to space its ticks.
    pub(super) ruler_width: Option<f32>,
}

impl ProjectTimelineState {
    fn selected_clip(&self) -> Option<&(ClipPlacement, TimelineSource)> {
        let selected = self.selected.as_deref()?;
        self.clips
            .iter()
            .find(|(placement, _)| placement.id == selected)
    }

    fn selected_editable(&self) -> bool {
        self.enabled
            && self
                .selected_clip()
                .is_some_and(|(placement, _)| !self.tracks[placement.track].locked)
    }

    /// Whether clip `id` can change: editing is on and its track isn't locked.
    fn editable(&self, id: &str) -> bool {
        self.enabled
            && self
                .clips
                .iter()
                .find(|(placement, _)| placement.id == id)
                .is_none_or(|(placement, _)| !self.tracks[placement.track].locked)
    }

    fn can_delete(&self) -> bool {
        self.enabled
            && self.clips.iter().any(|(placement, _)| {
                self.selection.contains(&placement.id) && !self.tracks[placement.track].locked
            })
    }

    /// Whether the playhead is far enough inside the selected clip to split it.
    fn can_split(&self) -> bool {
        self.selected_editable()
            && self.selected_clip().is_some_and(|(_, source)| {
                let (start, length) = clip_extent(source);
                self.preview_axis_time.unwrap_or(self.current) - start >= 0.05
                    && start + length - self.preview_axis_time.unwrap_or(self.current) >= 0.05
            })
    }

    /// Whether the playhead is far enough inside a clip on the selected clip's track to cut
    /// that clip to its beginning or end.
    fn can_cut_track(&self) -> bool {
        self.selected_editable()
            && self.selected_clip().is_some_and(|(selected, _)| {
                self.clips.iter().any(|(placement, source)| {
                    let (start, length) = clip_extent(source);
                    placement.track == selected.track
                        && self.preview_axis_time.unwrap_or(self.current) - start >= 0.05
                        && start + length - self.preview_axis_time.unwrap_or(self.current) >= 0.05
                })
            })
    }
}

/// The track header column, beside the ruler and every lane.
const HEADER_WIDTH: f32 = 168.0;
const HEADER_GAP: f32 = 10.0;
const RULER_HEIGHT: f32 = 24.0;
const TIMELINE_ROW_GAP: f32 = 10.0;
/// Between the ruler and the lanes, and between lanes.
const LANE_GAP: f32 = 6.0;
/// The primary video track shows its pictures at twice the size of the others.
const PRIMARY_PICTURE_HEIGHT: f32 = 80.0;
const PICTURE_HEIGHT: f32 = 40.0;
/// Sound clips, and the row under a picture that shows the sound it plays.
const SOUND_HEIGHT: f32 = 40.0;
/// Clips leave this much of their right end empty, so neighbors stay apart.
const CLIP_GAP: f32 = 4.0;
const CLIP_CORNER_RADIUS: f32 = shape::CORNER_SMALL;
/// A selected clip's picture sits this far inside its accent frame.
const SELECTED_INSET: f32 = 3.0;
pub(super) const TRIM_HANDLE_WIDTH: f32 = 10.0;
const TRIM_MARK_WIDTH: f32 = 4.0;
const ROLL_HANDLE_WIDTH: f32 = 6.0;
/// The button that links a clip's sound to its picture.
const LINK_BUTTON_SIZE: f32 = 32.0;
const LINK_BUTTON_INSET: f32 = 10.0;
/// Clips narrower than this show their picture and waveform without names or buttons.
const SLIM_CLIP_WIDTH: f32 = 60.0;
const WAVEFORM_BAR: f32 = 3.5;
const WAVEFORM_INSET: f32 = 5.0;
/// Opacity of what a hidden or muted track doesn't export, and of locked clips.
const HIDDEN_CLIP_OPACITY: f32 = 0.35;
const LOCKED_CLIP_OPACITY: f32 = 0.6;

/// Whether the clip's own sound plays under its picture, or can be put back there.
fn has_sound_row(state: &ProjectTimelineState, id: &str) -> bool {
    audio_link(&state.clips, id).is_some_and(|link| link == AudioLink::Linked || link.can_link())
}

fn picture_height(state: &ProjectTimelineState, track: usize) -> f32 {
    if track == state.tracks.primary() {
        PRIMARY_PICTURE_HEIGHT
    } else {
        PICTURE_HEIGHT
    }
}

/// Whether the lane has a row under its pictures for the sound that belongs to them.
fn lane_shows_sound(state: &ProjectTimelineState, track: usize) -> bool {
    let shown = state.tracks[track];
    shown.kind == TrackKind::Video
        && !shown.muted
        && state
            .clips
            .iter()
            .any(|(clip, _)| clip.track == track && has_sound_row(state, &clip.id))
}

fn lane_height(state: &ProjectTimelineState, track: usize) -> f32 {
    if state.tracks[track].kind == TrackKind::Audio {
        return SOUND_HEIGHT;
    }
    picture_height(state, track)
        + if lane_shows_sound(state, track) {
            SOUND_HEIGHT
        } else {
            0.0
        }
}

#[expect(
    clippy::too_many_lines,
    reason = "The timeline stacks its toolbar, ruler, tracks and status line."
)]
pub(super) fn project_timeline(
    state: &ProjectTimelineState,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let order = state.tracks.display_order();
    div()
        .id("project-timeline")
        .track_focus(focus)
        .tab_stop(false)
        .role(gpui::Role::Group)
        .aria_label("Project timeline")
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, window, cx| {
            if root.focused_text_input_kind(window).is_some() {
                return;
            }
            if root.adjust_preview_timeline_from_keyboard_with_context(
                TimelineDragTarget::Scrub,
                &event.keystroke.key,
                cx,
            ) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .size_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(TIMELINE_ROW_GAP))
        .text_color(color(scheme.on_surface))
        .relative()
        .child(preview_axis_pointer_listener(cx.entity()))
        .on_pinch(cx.listener(|root, event: &PinchEvent, _, cx| {
            root.zoom_project_timeline_from_gesture(1.0 + f64::from(event.delta));
            cx.stop_propagation();
            cx.notify();
        }))
        .on_scroll_wheel(cx.listener(|root, event: &ScrollWheelEvent, _, cx| {
            if root.scroll_project_timeline(event) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        // Flex spacing has no child hit target. Handle the strip directly below
        // the ruler here, using its bounds to exclude the headers and controls.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|root, event: &MouseDownEvent, window, cx| {
                let gap = theme::ui_rem(LANE_GAP).to_pixels(window.rem_size());
                if root.seek_project_timeline_gap(event.position, gap, cx) {
                    cx.notify();
                }
            }),
        )
        .child(guide_release_listener(cx.entity()))
        // Drops outside a lane land on the default track.
        .on_drop(cx.listener(|root, source: &LibrarySourceDrag, window, cx| {
            cx.stop_propagation();
            if root.drop_library_source(&source.0, window.mouse_position()) {
                cx.notify();
            }
        }))
        .child(toolbar(state, window, cx))
        .children(cleanup::toolbar(state, window, cx))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(theme::ui_rem(LANE_GAP))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(theme::ui_rem(HEADER_GAP))
                        .child(
                            div()
                                .w(theme::ui_rem(HEADER_WIDTH))
                                .flex_none()
                                .child(add_track_button(state, window, cx)),
                        )
                        .child(ruler(state, cx)),
                )
                .child(
                    div()
                        .id("project-timeline-lanes")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .flex()
                        .items_start()
                        .gap(theme::ui_rem(HEADER_GAP))
                        .child(
                            div()
                                .w(theme::ui_rem(HEADER_WIDTH))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(theme::ui_rem(LANE_GAP))
                                .children(
                                    order
                                        .iter()
                                        .map(|&index| track_header(state, index, window, cx)),
                                ),
                        )
                        .child(lanes(state, &order, window, cx)),
                )
                .children(scrollbar(state, cx)),
        )
        .child(status_line(state))
}

/// The selected clip's half of the toolbar's link button: its icon, name, and whether it can
/// act.
fn selected_link(state: &ProjectTimelineState) -> (Symbol, &'static str, bool) {
    let link = state
        .selected
        .as_deref()
        .and_then(|id| audio_link(&state.clips, id));
    match link {
        Some(AudioLink::Unlinked {
            ref video,
            ref sound,
            ..
        }) => (
            Symbol::Link,
            "Link audio",
            link.as_ref().is_some_and(AudioLink::can_link)
                && state.editable(video)
                && sound.as_deref().is_none_or(|sound| state.editable(sound)),
        ),
        Some(AudioLink::Linked) => (Symbol::LinkOff, "Unlink audio", state.selected_editable()),
        None => (Symbol::LinkOff, "Unlink audio", false),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "The toolbar lays out the edit, snap, speech, and zoom controls."
)]
fn toolbar(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let visible = state.tooltip_visible_id.as_deref();
    let has_clips = !state.clips.is_empty();
    let (link_symbol, link_label, can_link) = selected_link(state);
    div()
        .w_full()
        .min_w_0()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::ui_rem(6.0))
        .child(
            TooltipButton::new("timeline-split", Symbol::Split, "Split", visible)
                .accessible_label("Split at playhead")
                .shortcut("X")
                .enabled(state.can_split())
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    if root.split_project_clip_at_playhead() {
                        cx.notify();
                    }
                })),
        )
        .child(
            TooltipButton::new(
                "timeline-cut-to-beginning",
                Symbol::TrimStart,
                "Cut to beginning",
                visible,
            )
            .shortcut("Q")
            .enabled(state.can_cut_track())
            .build(scheme, window, cx)
            .on_click(cx.listener(|root, _, _, cx| {
                if root.cut_project_track_at_playhead(true) {
                    cx.notify();
                }
            })),
        )
        .child(
            TooltipButton::new(
                "timeline-cut-to-end",
                Symbol::TrimEnd,
                "Cut to end",
                visible,
            )
            .shortcut("E")
            .enabled(state.can_cut_track())
            .build(scheme, window, cx)
            .on_click(cx.listener(|root, _, _, cx| {
                if root.cut_project_track_at_playhead(false) {
                    cx.notify();
                }
            })),
        )
        .child(
            TooltipButton::new("timeline-delete", Symbol::Delete, "Delete", visible)
                .accessible_label("Delete selected clips")
                .shortcut("Del")
                .enabled(state.can_delete())
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, window, cx| {
                    if root.remove_selected_project_clips(window, cx) {
                        cx.notify();
                    }
                })),
        )
        .child(
            TooltipButton::new("timeline-link", link_symbol, link_label, visible)
                .enabled(can_link)
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    let selected = root.file_queue.selected_file_id().map(str::to_string);
                    if selected.is_some_and(|id| root.toggle_audio_link(&id)) {
                        cx.notify();
                    }
                })),
        )
        .child(
            div()
                .id("timeline-aids")
                .role(gpui::Role::Group)
                .aria_label("Timeline aids")
                .flex()
                .flex_none()
                .gap(theme::ui_rem(3.0))
                .ml(theme::ui_rem(14.0))
                .child(
                    m3::Toggle::new("timeline-snap", "Snap", Symbol::Snap, state.snap)
                        .enabled(state.enabled)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.toggle_timeline_snap();
                            cx.notify();
                        })),
                )
                .child(
                    m3::Toggle::new(
                        "timeline-smart-guides",
                        "Smart guides",
                        Symbol::SmartGuides,
                        state.smart_guides,
                    )
                    .enabled(state.enabled)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.toggle_timeline_smart_guides();
                        cx.notify();
                    })),
                )
                .child(
                    m3::Toggle::new(
                        "preview-axis-toggle",
                        "Preview axis",
                        Symbol::PreviewAxis,
                        state.preview_axis_enabled,
                    )
                    .enabled(state.enabled && has_clips)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.toggle_preview_axis(cx);
                        cx.notify();
                    })),
                )
                .children(cleanup::suggestions_toggle(state, window, cx)),
        )
        .child(div().flex_1())
        .child(livestream::assistant_button(
            &state.assistant,
            state.cleanup.scanning(),
            state.enabled
                && state
                    .clips
                    .iter()
                    .any(|(clip, _)| clip.track == state.tracks.primary()),
            state.menu.as_ref(),
            scheme,
            window,
            cx,
        ))
        .child(zoom_slider(state, cx))
}

/// `Fit`, or how much closer than that the timeline is zoomed.
fn zoom_label(span: f64, fit_span: f64) -> String {
    let zoom = fit_span / span;
    if zoom < 1.05 {
        "Fit".to_string()
    } else if zoom < 10.0 {
        super::track_speed::format_speed((zoom * 10.0).round() / 10.0)
    } else {
        format!("{zoom:.0}×")
    }
}

fn zoom_slider(
    state: &ProjectTimelineState,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let fit_span = state.duration.max(1.0);
    let fraction = zoom_fraction(state.view.span, fit_span);
    let enabled = !state.clips.is_empty();
    let zoom_to = |root: &mut ScissorsRoot, fraction: f64, fit_span: f64| {
        let mut view = root.project_timeline_view();
        view.span = span_from_zoom_fraction(fraction, fit_span);
        if fraction <= 0.0 {
            view.start = 0.0;
        }
        root.set_project_timeline_zoom(view);
    };
    m3::Slider::new("timeline-zoom", "Zoom", fraction, 0.0, 1.0)
        .value_text(zoom_label(state.view.span, fit_span))
        .enabled(enabled)
        .build(&state.scheme)
        .aria_label("Timeline zoom")
        .flex_none()
        .w(theme::ui_rem(150.0))
        .when(enabled, |slider| {
            slider
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|root, event: &MouseDownEvent, _, cx| {
                        if event.click_count == 2 {
                            root.set_project_timeline_zoom(TimelineView::fit(
                                root.project_duration(),
                            ));
                            cx.notify();
                        }
                    }),
                )
                .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    let fraction = match event.keystroke.key.as_str() {
                        "left" | "down" => (fraction - 0.1).max(0.0),
                        "right" | "up" => (fraction + 0.1).min(1.0),
                        "home" => 0.0,
                        "end" => 1.0,
                        _ => return,
                    };
                    zoom_to(root, fraction, fit_span);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_drag(ZoomDrag { fit_span }, |_, _, _, cx| {
                    cx.new(|_| MediaDragPreview)
                })
                .on_drag_move(
                    cx.listener(move |root, event: &DragMoveEvent<ZoomDrag>, _, cx| {
                        let fit_span = event.drag(cx).fit_span;
                        let fraction =
                            timeline_slider_percent_from_bounds(event.event.position, event.bounds);
                        zoom_to(root, fraction, fit_span);
                        cx.notify();
                    }),
                )
        })
}

fn add_track_button(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    div()
        .relative()
        .flex()
        .ml(theme::ui_rem(4.0))
        .child(
            m3::Button::new("timeline-add-track", "Add track", m3::ButtonVariant::Text)
                .size(m3::ButtonSize::ExtraSmall)
                .enabled(state.enabled)
                .build(&state.scheme, window, cx)
                .h(theme::ui_rem(RULER_HEIGHT))
                .px(theme::ui_rem(6.0))
                .m3_type(typography::BODY_SMALL)
                .text_color(color(state.scheme.on_surface_variant))
                .on_click(cx.listener(|root, event: &ClickEvent, window, cx| {
                    root.toggle_menu(MenuTarget::AddTrack, 2, event, window, cx);
                })),
        )
        .children(popup_menu(
            state.menu.as_ref(),
            MenuTarget::AddTrack,
            "timeline-add-track-menu",
            vec![
                m3::MenuItem::new("Video track").enabled(state.enabled),
                m3::MenuItem::new("Audio track").enabled(state.enabled),
            ],
            MenuPlacement::Below(28.0),
            HEADER_WIDTH,
            |root, index, _, _| {
                root.add_project_track(if index == 0 {
                    TrackKind::Video
                } else {
                    TrackKind::Audio
                });
            },
            &state.scheme,
            window,
            cx,
        ))
}

/// GPUI suppresses hitbox hover after keyboard input until a click or scroll.
/// The timeline needs actual pointer motion even in that modality (Space pauses
/// playback), so register a bounds-checked mouse listener without hover styling.
fn preview_axis_pointer_listener(owner: Entity<ScissorsRoot>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase != gpui::DispatchPhase::Bubble {
                    return;
                }
                owner.update(cx, |root, cx| {
                    if bounds.contains(&event.position) {
                        root.update_preview_axis(
                            event.position,
                            event.pressed_button.is_some(),
                            cx,
                        );
                    } else {
                        root.clear_preview_axis(cx);
                    }
                });
            });
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Clip drags can end anywhere in the window, so any release clears the smart guides and
/// closes the gap a leading trim held open.
fn guide_release_listener(owner: Entity<ScissorsRoot>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    owner.update(cx, |root, cx| {
                        if root.clear_timeline_guides() | root.close_open_timeline_gap() {
                            cx.notify();
                        }
                    });
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn preview_axis_line(state: &ProjectTimelineState) -> Option<gpui::Div> {
    state.preview_axis_time.map(|time| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(state.view.fraction(time)))
            .w(px(1.0))
            .bg(color(state.scheme.preview_axis))
    })
}

/// Smart guides span every lane, so an edge lines up visibly with the clip it snapped to.
fn guide_lines(state: &ProjectTimelineState) -> impl Iterator<Item = gpui::Div> + '_ {
    state.guides.iter().map(|&time| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(relative(state.view.fraction(time)))
            .w(theme::ui_rem(2.0))
            .ml(theme::ui_rem(-1.0))
            .bg(color(state.scheme.tertiary))
    })
}

/// The playhead's line, outlined with the window's background so it reads over any picture.
fn playhead_line(state: &ProjectTimelineState) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(state.view.fraction(state.current)))
        .w(theme::ui_rem(4.0))
        .ml(theme::ui_rem(-2.0))
        .px(theme::ui_rem(1.0))
        .bg(color(state.scheme.surface))
        .child(div().size_full().bg(color(state.scheme.on_surface)))
}

#[expect(
    clippy::too_many_lines,
    reason = "The ruler draws its ticks, the playhead and the preview axis."
)]
fn ruler(state: &ProjectTimelineState, cx: &Context<ScissorsRoot>) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let step = major_tick_step(view.span, state.ruler_width.unwrap_or(800.0));
    let now = format_timecode(state.current, state.frame_rate);
    let playhead = view.fraction(state.current);
    let ring = color(scheme.secondary);
    div()
        .id("project-ruler")
        .focusable()
        .tab_stop(true)
        .role(gpui::Role::Slider)
        .aria_label("Playhead")
        .aria_numeric_value(state.current)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(state.duration.max(1.0))
        .aria_value(now.clone())
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, _, cx| {
            if root.adjust_preview_timeline_from_keyboard_with_context(
                TimelineDragTarget::Scrub,
                &event.keystroke.key,
                cx,
            ) {
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .flex_1()
        .min_w_0()
        .h(theme::ui_rem(RULER_HEIGHT))
        .relative()
        .cursor_ew_resize()
        .rounded(theme::ui_rem(shape::CORNER_SLIM))
        .focus_visible(move |style| {
            style
                .ring_width(px(material::state::FOCUS_INDICATOR_THICKNESS))
                .ring_color(ring)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|root, event: &MouseDownEvent, _, cx| {
                if root.seek_project_timeline(event.position, PlayheadChange::Seek(None), cx) {
                    cx.notify();
                }
            }),
        )
        .on_drag(PlayheadDrag, |_, _, _, cx| cx.new(|_| MediaDragPreview))
        .on_drag_move(
            cx.listener(|root, event: &DragMoveEvent<PlayheadDrag>, _, cx| {
                if root.seek_project_timeline(event.event.position, PlayheadChange::Seek(None), cx)
                {
                    cx.notify();
                }
            }),
        )
        .child(
            super::preview_panel::timeline::PreviewTimelineTrackBoundsProbe { owner: cx.entity() },
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .m3_type(typography::LABEL_SMALL)
                .font_features(assets::scissors_tabular_number_font_features())
                .text_color(color(scheme.on_surface_variant))
                .children(ruler_ticks(view, step).into_iter().map(|time| {
                    div()
                        .absolute()
                        .left(relative(view.fraction(time)))
                        .top_0()
                        .bottom_0()
                        .pt(theme::ui_rem(3.0))
                        .pl(theme::ui_rem(5.0))
                        .whitespace_nowrap()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .bottom_0()
                                .w(px(1.0))
                                .h(theme::ui_rem(9.0))
                                .bg(color(scheme.on_surface_variant)),
                        )
                        .child(ruler_label(time, step))
                })),
        )
        .when(
            !state.clips.is_empty() && (0.0..=1.0).contains(&playhead),
            |ruler| {
                ruler
                    // The line runs on through the space above the lanes.
                    .child(playhead_line(state).bottom(theme::ui_rem(-LANE_GAP)))
                    .child(
                        // A zero-width anchor centers the label on the line.
                        div()
                            .absolute()
                            .top_0()
                            .left(relative(playhead))
                            .w_0()
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .flex_none()
                                    .h(theme::ui_rem(20.0))
                                    .px(theme::ui_rem(6.0))
                                    .flex()
                                    .items_center()
                                    .rounded(theme::ui_rem(shape::CORNER_SLIM))
                                    .bg(color(scheme.primary))
                                    .text_color(color(scheme.on_primary))
                                    .m3_type(typography::LABEL_SMALL)
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .font_features(assets::scissors_tabular_number_font_features())
                                    .whitespace_nowrap()
                                    .child(now),
                            ),
                    )
            },
        )
        .children(preview_axis_line(state))
}

#[expect(
    clippy::too_many_lines,
    reason = "The header lays out a track's name, its switches and its menu."
)]
fn track_header(
    state: &ProjectTimelineState,
    index: usize,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let track = state.tracks[index];
    let name = state.tracks.name(index);
    let mut toggle = |id: &str, on: bool, symbols: (Symbol, Symbol), verbs: (&str, &str), value| {
        let verb = if on { verbs.0 } else { verbs.1 };
        TooltipButton::new(
            format!("track-{id}-{index}"),
            if on { symbols.0 } else { symbols.1 },
            verb.to_string(),
            state.tooltip_visible_id.as_deref(),
        )
        .accessible_label(format!("{verb} {name}"))
        .variant(m3::IconButtonVariant::Standard)
        .size(m3::IconButtonSize::ExtraSmall)
        .toggle(on)
        .enabled(state.enabled)
        .build(scheme, window, cx)
        .on_click(cx.listener(move |root, _, _, cx| {
            if root.toggle_project_track(index, value) {
                cx.notify();
            }
        }))
    };
    let hide = (track.kind == TrackKind::Video).then(|| {
        toggle(
            "visibility",
            track.hidden,
            (Symbol::VisibilityOff, Symbol::Visibility),
            ("Show", "Hide"),
            TrackToggle::Hidden,
        )
    });
    let mute = toggle(
        "mute",
        track.muted,
        (Symbol::VolumeOff, Symbol::VolumeUp),
        ("Unmute", "Mute"),
        TrackToggle::Muted,
    );
    let lock = toggle(
        "lock",
        track.locked,
        (Symbol::Lock, Symbol::LockOpen),
        ("Unlock", "Lock"),
        TrackToggle::Locked,
    );
    let ring = color(scheme.secondary);
    let target = MenuTarget::Track(index);
    div()
        .id(format!("track-header-{index}"))
        .debug_selector(move || format!("track-header-{index}"))
        .role(gpui::Role::Group)
        .aria_label(name.clone())
        .focusable()
        .tab_stop(state.enabled)
        .focus_visible(move |style| {
            style
                .ring_width(px(material::state::FOCUS_INDICATOR_THICKNESS))
                .ring_color(ring)
        })
        .relative()
        .flex_none()
        .h(theme::ui_rem(lane_height(state, index)))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |root, _, window, cx| {
                if !root.is_processing {
                    root.open_menu(target, 1, window, cx);
                }
            }),
        )
        // The menu without a pointer.
        .on_key_down(
            cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if !root.is_processing
                    && (key.key == "menu" || (key.key == "f10" && key.modifiers.shift))
                {
                    cx.stop_propagation();
                    root.open_menu(target, 1, window, cx);
                }
            }),
        )
        .child(
            div()
                .h(theme::ui_rem(if track.kind == TrackKind::Audio {
                    SOUND_HEIGHT
                } else {
                    picture_height(state, index)
                }))
                .pl(theme::ui_rem(10.0))
                .pr(theme::ui_rem(5.0))
                .flex()
                .items_center()
                .gap(theme::ui_rem(2.0))
                .child(
                    div()
                        .flex_1()
                        .m3_type(typography::TITLE_SMALL)
                        .child(state.tracks.label(index)),
                )
                .children(hide)
                .child(mute)
                .child(lock),
        )
        .when(lane_shows_sound(state, index), |header| {
            header.child(
                div()
                    .h(theme::ui_rem(SOUND_HEIGHT))
                    .px(theme::ui_rem(10.0))
                    .flex()
                    .items_center()
                    .m3_type(typography::BODY_SMALL)
                    .text_color(color(scheme.on_surface_variant))
                    .child("Audio"),
            )
        })
        .children(popup_menu(
            state.menu.as_ref(),
            target,
            format!("timeline-track-menu-{index}"),
            vec![
                m3::MenuItem::new("Delete track")
                    .icon(Symbol::Delete)
                    .enabled(state.enabled && !track.locked && state.tracks.count(track.kind) > 1),
            ],
            MenuPlacement::Below(SOUND_HEIGHT),
            HEADER_WIDTH,
            move |root, _, _, _| {
                root.remove_project_track(index);
            },
            scheme,
            window,
            cx,
        ))
}

fn lanes(
    state: &ProjectTimelineState,
    order: &[usize],
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let clip_bounds = super::timeline_marquee::ClipBounds::default();
    div()
        .id("project-lanes")
        .min_h(relative(1.0))
        .flex_1()
        .min_w_0()
        .relative()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(LANE_GAP))
        .on_drag_move(cx.listener(|root, event: &DragMoveEvent<ClipDrag>, _, cx| {
            let drag = event.drag(cx).clone();
            if root.drag_project_clip(&drag, event.event.position, event.bounds) {
                cx.notify();
            }
        }))
        .on_drag_move(
            cx.listener(|root, event: &DragMoveEvent<ClipTrimDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                if root.drag_project_trim(&drag, event.event.position, event.bounds) {
                    cx.notify();
                }
            }),
        )
        .on_drag_move(
            cx.listener(|root, event: &DragMoveEvent<ClipRollDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                if root.drag_project_roll(&drag, event.event.position, event.bounds) {
                    cx.notify();
                }
            }),
        )
        .on_drag_move(
            cx.listener(|root, event: &DragMoveEvent<cleanup::EdgeDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                if root.drag_cleanup_edge(&drag, event.event.position, event.bounds, cx) {
                    cx.notify();
                }
            }),
        )
        .children(
            order
                .iter()
                .map(|&index| lane(state, index, &clip_bounds, window, cx)),
        )
        .when(!state.clips.is_empty(), |lanes| {
            lanes.child(playhead_line(state))
        })
        .children(preview_axis_line(state))
        .children(guide_lines(state))
        .child(super::timeline_marquee::element(
            cx.entity(),
            clip_bounds,
            &state.scheme,
            state.marquee,
        ))
}

#[expect(
    clippy::too_many_lines,
    reason = "The lane lays out clip hit targets, tracks their bounds, and handles drops."
)]
fn lane(
    state: &ProjectTimelineState,
    index: usize,
    clip_bounds: &super::timeline_marquee::ClipBounds,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let track = state.tracks[index];
    let label = state.tracks.label(index);
    let highlight = scheme.surface_container;
    let enabled = state.enabled && !track.locked;
    let mut clips: Vec<_> = state
        .clips
        .iter()
        .filter(|(placement, _)| placement.track == index)
        .filter_map(|(placement, source)| {
            let file = state.files.iter().find(|file| file.id == placement.id)?;
            Some((placement, source, file))
        })
        .collect();
    clips.sort_by_key(|(placement, _, _)| placement.offset_millis);
    let seams: Vec<_> = clips
        .iter()
        .zip(clips.iter().skip(1))
        .filter(|_| enabled)
        .filter_map(|((left, left_source, _), (right, right_source, _))| {
            let boundary = RollBoundary::new(left_source, right_source)?;
            Some(roll_handle(state, left, right, boundary, window, cx))
        })
        .collect();
    // GPUI tests later siblings first. An active clip's grip wins even when
    // the minimum rendered clip width overlaps its neighbor.
    clips.sort_by_key(|(placement, _, _)| {
        (
            state.selected.as_deref() == Some(placement.id.as_str()),
            state.selection.contains(&placement.id),
        )
    });
    let ids: Vec<_> = clips
        .iter()
        .map(|(placement, _, _)| placement.id.clone())
        .collect();
    let clip_bounds = Rc::clone(clip_bounds);
    let hint = state.clips.is_empty().then_some(match track.kind {
        TrackKind::Video => "Video and images go here",
        TrackKind::Audio => "Sound goes here",
    });
    div()
        .on_children_prepainted(move |bounds, window, _| {
            let mask = window.content_mask().bounds;
            clip_bounds.borrow_mut().extend(
                ids.iter()
                    .zip(bounds)
                    .filter(|(_, bounds)| bounds.intersects(&mask))
                    .map(|(id, bounds)| (id.clone(), bounds.intersect(&mask))),
            );
        })
        .id(format!("project-lane-{index}"))
        .debug_selector(move || format!("project-lane-{label}"))
        .aria_label(format!("{} lane", state.tracks.name(index)))
        .h(theme::ui_rem(lane_height(state, index)))
        .flex_none()
        .relative()
        .overflow_hidden()
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(scheme.lane))
        .cursor_pointer()
        .on_click(cx.listener(move |root, event: &gpui::ClickEvent, _, cx| {
            if let gpui::ClickEvent::Mouse(event) = event
                && root.seek_project_timeline(event.up.position, PlayheadChange::PositionOnly, cx)
            {
                cx.notify();
            }
        }))
        .when(enabled, |lane| {
            lane.drag_over::<LibrarySourceDrag>(move |style, _, _, _| style.bg(color(highlight)))
                .on_drop(
                    cx.listener(move |root, source: &LibrarySourceDrag, window, cx| {
                        cx.stop_propagation();
                        if root.drop_library_source_on(
                            &source.0,
                            window.mouse_position(),
                            Some(index),
                        ) {
                            cx.notify();
                        }
                    }),
                )
                // Dragging a clip over another lane of its kind moves it there.
                .on_drag_move(
                    cx.listener(move |root, event: &DragMoveEvent<ClipDrag>, _, cx| {
                        let y = event.event.position.y;
                        if y < event.bounds.top() || y >= event.bounds.bottom() {
                            return;
                        }
                        let drag = event.drag(cx).clone();
                        if root.timeline_editor().gesture(
                            &drag.gesture,
                            TimelineEdit::MoveToTrack {
                                id: &drag.id,
                                track: index,
                            },
                        ) {
                            root.update_timeline_guides(&[&drag.id]);
                            cx.notify();
                        }
                    }),
                )
        })
        .children(
            clips
                .into_iter()
                .map(|(placement, source, file)| clip(state, placement, source, file, window, cx)),
        )
        .children(cleanup::bands(state, index, window, cx))
        .children(seams)
        .children(hint.map(|hint| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .m3_type(typography::BODY_SMALL)
                .text_color(color(scheme.on_surface_variant))
                .child(hint)
        }))
}

/// A clip's name as written on it: its file, whether it is the separate sound of a video,
/// and its speed when that isn't normal.
fn clip_title(state: &ProjectTimelineState, placement: &ClipPlacement, file: &FileItem) -> String {
    let mut title = display_name(&file.name).to_string();
    let separate_sound = placement.kind == SourceKind::Audio
        && matches!(
            audio_link(&state.clips, &placement.id),
            Some(AudioLink::Unlinked { .. })
        );
    if separate_sound {
        title.push_str(" audio");
    }
    if (placement.speed - 1.0).abs() > 0.001 {
        title.push_str(", ");
        title.push_str(&super::track_speed::format_speed(placement.speed));
    }
    title
}

/// How a clip is drawn, resolved once for its parts.
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each flag changes a different part of the clip."
)]
struct ClipLook {
    title: String,
    selected: bool,
    /// Too narrow for a name or a button.
    slim: bool,
    picture_height: f32,
    /// The sound plays with the picture, in a row under it.
    linked: bool,
    /// The sound is a separate clip that can come back under the picture.
    apart: bool,
    picture_opacity: f32,
    sound_opacity: f32,
    missing: bool,
}

impl ClipLook {
    fn new(
        state: &ProjectTimelineState,
        placement: &ClipPlacement,
        source: &TimelineSource,
        file: &FileItem,
    ) -> Self {
        let track = state.tracks[placement.track];
        let link = audio_link(&state.clips, &placement.id)
            .filter(|_| placement.kind == SourceKind::Video && !track.muted);
        let width =
            clip_extent(source).1 / state.view.span * f64::from(state.ruler_width.unwrap_or(800.0));
        let locked = if track.locked {
            LOCKED_CLIP_OPACITY
        } else {
            1.0
        };
        let missing = state.missing.contains(&file.path);
        Self {
            title: clip_title(state, placement, file),
            selected: state.selection.contains(&placement.id),
            slim: width < f64::from(SLIM_CLIP_WIDTH),
            picture_height: if placement.kind == SourceKind::Audio {
                0.0
            } else {
                picture_height(state, placement.track)
            },
            linked: link == Some(AudioLink::Linked) && !missing,
            apart: link.is_some_and(|link| link.can_link()),
            picture_opacity: if track.hidden {
                HIDDEN_CLIP_OPACITY
            } else {
                locked
            },
            sound_opacity: if track.muted {
                HIDDEN_CLIP_OPACITY
            } else {
                locked
            },
            missing,
        }
    }

    /// The height of the clip's own shape. A clip whose sound is apart also holds the empty
    /// place under it.
    fn height(&self) -> f32 {
        if self.picture_height == 0.0 {
            SOUND_HEIGHT
        } else if self.linked {
            self.picture_height + SOUND_HEIGHT
        } else {
            self.picture_height
        }
    }

    const fn colors(&self, scheme: &material::ColorScheme) -> (theme::RgbaToken, theme::RgbaToken) {
        if self.selected {
            (scheme.primary, scheme.on_primary)
        } else {
            (scheme.surface_container, scheme.on_surface)
        }
    }
}

/// The pictures of a clip: frames of the video in time order, or the image repeated.
fn clip_picture(
    placement: &ClipPlacement,
    source: &TimelineSource,
    look: &ClipLook,
    scheme: &material::ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let (container, _) = look.colors(scheme);
    let inset = if look.selected { SELECTED_INSET } else { 0.0 };
    let divider = color(scheme.media_scrim.with_alpha(0.5));
    let frames = if placement.kind == SourceKind::Image {
        let height = 2.0f32.mul_add(-inset, look.picture_height);
        Some(super::filmstrip::still(
            std::path::Path::new(&source.path),
            height,
            divider,
        ))
    } else {
        let duration = std::time::Duration::from_millis(source.duration_millis).as_secs_f64();
        super::filmstrip::request(&source.path, duration, cx).map(|strip| {
            super::filmstrip::element(
                strip,
                scissors_core::clip_time::retained_ranges(source),
                divider,
            )
            .top_0()
            .bottom_0()
            .into_any_element()
        })
    };
    div()
        .absolute()
        .left(theme::ui_rem(inset))
        .right(theme::ui_rem(inset))
        .top(theme::ui_rem(inset))
        .h(theme::ui_rem(2.0f32.mul_add(-inset, look.picture_height)))
        .overflow_hidden()
        .when(frames.is_none(), |picture| {
            // Without a selection frame, the placeholder must stand out from the dark lane.
            let fill = scheme.media_scrim.with_alpha(1.0);
            picture.bg(if look.selected {
                color(fill)
            } else {
                mix_color(fill, scheme.on_media_scrim, 0.2)
            })
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .opacity(look.picture_opacity)
                .children(frames),
        )
        // Pictures are clipped to a rectangle, so cover their corners.
        .child(super::filmstrip::corner_mask(
            color(if look.selected {
                container
            } else {
                scheme.lane
            }),
            if look.selected {
                5.0
            } else {
                CLIP_CORNER_RADIUS
            },
            !look.linked,
        ))
}

/// The waveform of a clip's sound, `left` unscaled pixels into its row.
fn clip_waveform(
    placement: &ClipPlacement,
    source: &TimelineSource,
    look: &ClipLook,
    left: f32,
    scheme: &material::ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let duration = std::time::Duration::from_millis(source.duration_millis).as_secs_f64();
    // Audio sources fall back to their first stream. A video shows the audio it exports.
    let stream = source.config.selected_audio_tracks.first().copied();
    let waveform = super::waveform::request(&source.path, stream, duration, cx)?;
    let tint = if look.selected {
        scheme.on_primary
    } else if placement.muted {
        scheme.wave_quiet
    } else {
        scheme.wave
    };
    Some(
        div()
            .absolute()
            .left(theme::ui_rem(left))
            .right(theme::ui_rem(if look.selected {
                TRIM_HANDLE_WIDTH
            } else {
                0.0
            }))
            .top(theme::ui_rem(WAVEFORM_INSET))
            .bottom(theme::ui_rem(WAVEFORM_INSET))
            .opacity(look.sound_opacity)
            .child(
                super::waveform::element(
                    waveform,
                    scissors_core::clip_time::retained_ranges(source),
                    color(tint),
                    WAVEFORM_BAR,
                )
                .top_0()
                .bottom_0(),
            ),
    )
}

/// The chain at the start of a clip's sound: it unlinks the sound, or links it back.
fn clip_link_button(
    state: &ProjectTimelineState,
    placement: &ClipPlacement,
    look: &ClipLook,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let id = placement.id.clone();
    let sound_editable = placement
        .unlinked
        .as_ref()
        .is_none_or(|link| state.editable(&link.clip));
    let label = if look.linked {
        "Unlink audio"
    } else {
        "Link audio"
    };
    let button = TooltipButton::new(
        format!("clip-link-{id}"),
        if look.linked {
            Symbol::Link
        } else {
            Symbol::LinkOff
        },
        label,
        state.tooltip_visible_id.as_deref(),
    )
    .accessible_label(format!("{label} of {}", look.title))
    .variant(match (look.linked, look.selected) {
        (true, true) => m3::IconButtonVariant::OnAccent,
        (true, false) => m3::IconButtonVariant::Raised,
        (false, _) => m3::IconButtonVariant::Quiet,
    })
    .size(m3::IconButtonSize::ExtraSmall)
    .enabled(state.editable(&id) && sound_editable)
    .build(&state.scheme, window, cx)
    .on_click(cx.listener(move |root, _, _, cx| {
        cx.stop_propagation();
        if root.toggle_audio_link(&id) {
            cx.notify();
        }
    }));
    div()
        .absolute()
        .left(theme::ui_rem(LINK_BUTTON_INSET))
        .top(theme::ui_rem(
            look.picture_height + (SOUND_HEIGHT - LINK_BUTTON_SIZE) / 2.0,
        ))
        // The clip underneath would otherwise start a move.
        .block_mouse_except_scroll()
        .child(button)
}

/// The clip's shape and media, under its hit targets.
#[expect(
    clippy::too_many_lines,
    reason = "The body stacks a clip's picture, sound, name and trim handles."
)]
fn clip_body(
    placement: &ClipPlacement,
    source: &TimelineSource,
    look: &ClipLook,
    group: &str,
    scheme: &material::ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let (container, content) = look.colors(scheme);
    let hovered = color(scheme.surface_container_high);
    let outline = color(scheme.on_surface_variant);
    let corner = theme::ui_rem(CLIP_CORNER_RADIUS);
    let sound = placement.kind == SourceKind::Audio;
    let body = div()
        .absolute()
        .left_0()
        .right(theme::ui_rem(CLIP_GAP))
        .top_0()
        .h(theme::ui_rem(look.height()))
        .rounded(corner)
        .overflow_hidden()
        .bg(color(container))
        .text_color(color(content))
        .m3_type(typography::LABEL_MEDIUM)
        .font_weight(theme::TEXT_WEIGHT_MEDIUM);
    if look.missing {
        return body
            .border_2()
            .border_color(color(scheme.error))
            .text_color(color(scheme.error))
            .px(theme::ui_rem(8.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(theme::ui_rem(8.0))
            .child(m3::m3_icon(Symbol::Error, true, 18.0, color(scheme.error)))
            .when(!look.slim, |body| {
                body.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("{}, find file", look.title)),
                )
            });
    }
    let name = |background: theme::RgbaToken, content: theme::RgbaToken| {
        div()
            .flex()
            .items_center()
            .gap(theme::ui_rem(6.0))
            .bg(color(background))
            .text_color(color(content))
            .child(div().min_w_0().truncate().child(look.title.clone()))
    };
    let edge = if look.selected {
        TRIM_HANDLE_WIDTH
    } else {
        0.0
    };
    let body = if sound {
        body.when(!look.selected, |body| {
            body.group_hover(group.to_owned(), move |style| style.bg(hovered))
        })
        .children(clip_waveform(placement, source, look, 0.0, scheme, cx))
        .when(!look.slim, |body| {
            body.child(
                name(container, content)
                    .absolute()
                    .left(theme::ui_rem(edge))
                    .top_0()
                    .bottom_0()
                    .max_w(relative(0.8))
                    .pl(theme::ui_rem(10.0))
                    .pr(theme::ui_rem(8.0))
                    .when(!look.selected, |name| {
                        name.group_hover(group.to_owned(), move |style| style.bg(hovered))
                    }),
            )
        })
    } else {
        let (tag, on_tag) = if look.selected {
            (scheme.primary, scheme.on_primary)
        } else {
            (scheme.media_scrim, scheme.on_media_scrim)
        };
        body.when(!look.selected, |body| {
            body.group_hover(group.to_owned(), move |style| style.bg(hovered))
        })
        .child(clip_picture(placement, source, look, scheme, cx))
        .when(!look.slim, |body| {
            body.child(
                name(tag, on_tag)
                    .absolute()
                    .top(theme::ui_rem(7.0))
                    .left(theme::ui_rem(if look.selected { 16.0 } else { 8.0 }))
                    .max_w(relative(0.8))
                    .px(theme::ui_rem(7.0))
                    .py(theme::ui_rem(2.0))
                    .rounded(theme::ui_rem(shape::CORNER_SLIM))
                    .when(placement.unlinked.is_some(), |name| {
                        name.child(m3::m3_icon(Symbol::VolumeOff, false, 16.0, color(on_tag)))
                    }),
            )
        })
        .when(look.linked, |body| {
            let left = if look.slim {
                edge
            } else {
                LINK_BUTTON_INSET + LINK_BUTTON_SIZE + 8.0
            };
            body.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(theme::ui_rem(SOUND_HEIGHT))
                    .children(clip_waveform(placement, source, look, left, scheme, cx)),
            )
        })
    };
    if look.selected {
        body.child(selected_edge(true, scheme))
            .child(selected_edge(false, scheme))
    } else {
        body.child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner)
                .border_2()
                .border_color(color(scheme.transparent))
                .group_hover(group.to_owned(), move |style| style.border_color(outline)),
        )
    }
}

/// The accent edge of a selected clip, with the marks that show it can be dragged.
fn selected_edge(leading: bool, scheme: &material::ColorScheme) -> gpui::Div {
    let mark = |top: bool| {
        div()
            .absolute()
            .left(theme::ui_rem(3.0))
            .w(theme::ui_rem(TRIM_MARK_WIDTH))
            .h(theme::ui_rem(9.0))
            .bg(color(scheme.on_primary))
            .map(|mark| {
                let corner = theme::ui_rem(shape::CORNER_EXTRA_SMALL);
                if top {
                    mark.top_0().rounded_b(corner)
                } else {
                    mark.bottom_0().rounded_t(corner)
                }
            })
    };
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .w(theme::ui_rem(TRIM_HANDLE_WIDTH))
        .max_w(relative(0.5))
        .bg(color(scheme.primary))
        .map(|edge| {
            let corner = theme::ui_rem(CLIP_CORNER_RADIUS);
            if leading {
                edge.left_0().rounded_l(corner)
            } else {
                edge.right_0().rounded_r(corner)
            }
        })
        .child(mark(true))
        .child(mark(false))
}

#[expect(
    clippy::too_many_lines,
    reason = "A clip composes its media, selection and move handlers, and independent trim handles."
)]
fn clip(
    state: &ProjectTimelineState,
    placement: &ClipPlacement,
    source: &TimelineSource,
    file: &FileItem,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let look = ClipLook::new(state, placement, source, file);
    let enabled = state.editable(&placement.id);
    let id = placement.id.clone();
    let group = format!("project-clip-{id}");
    let (start, length) = clip_extent(source);
    let trim_start = source
        .config
        .start_time
        .as_deref()
        .and_then(scissors_core::utils::parse_time)
        .unwrap_or(0.0);
    let grab = Rc::new(Cell::new(px(0.0)));
    let selector = group.clone();
    let ring = color(scheme.secondary);
    let missing = look.missing;
    let height = look.height()
        + if look.apart && !look.linked {
            SOUND_HEIGHT
        } else {
            0.0
        };
    let sound_row = look.linked.then(|| {
        let id = id.clone();
        // Clicking the sound under a picture opens its sound settings.
        div()
            .id(format!("project-clip-sound-{id}"))
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(theme::ui_rem(SOUND_HEIGHT))
            .on_click(cx.listener(move |root, event: &ClickEvent, _, cx| {
                if event.click_count() == 1
                    && root.file_queue.selected_file_id() == Some(id.as_str())
                {
                    root.workspace_ui.tool = super::inspector::AUDIO_TAB;
                    cx.notify();
                }
            }))
    });
    let link_button = ((look.linked || look.apart) && !look.slim)
        .then(|| clip_link_button(state, placement, &look, window, cx));

    div()
        .id(group.clone())
        .debug_selector(move || selector)
        .group(group.clone())
        .absolute()
        .top_0()
        .h(theme::ui_rem(height))
        .left(relative(view.fraction(start)))
        .w(relative(crate::numeric::f64_to_f32(length / view.span)))
        .min_w(theme::ui_rem(8.0))
        .rounded(theme::ui_rem(CLIP_CORNER_RADIUS))
        .role(gpui::Role::Button)
        .aria_label(format!(
            "{}, starts {}, lasts {}{}",
            look.title,
            format_timecode(start, state.frame_rate),
            format_length(length),
            if missing { ", file missing" } else { "" },
        ))
        .aria_selected(look.selected)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |style| style.border_2().border_color(ring))
        // A drag consumes the click, so select before the gesture starts.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener({
                let id = id.clone();
                move |root, event: &gpui::MouseDownEvent, _, cx| {
                    if root.select_project_clip_with_modifiers(&id, event.modifiers) {
                        cx.notify();
                    }
                }
            }),
        )
        .on_click(cx.listener({
            let id = id.clone();
            move |root, event: &gpui::ClickEvent, _, cx| {
                match event {
                    gpui::ClickEvent::Mouse(event) => {
                        let modifiers = event.down.modifiers;
                        if modifiers.shift || modifiers.control || modifiers.secondary() {
                            cx.stop_propagation();
                            return;
                        }
                    }
                    gpui::ClickEvent::Keyboard(_) => {
                        if root.select_project_clip(&id) {
                            cx.notify();
                        }
                    }
                }
                if missing {
                    root.show_missing_media();
                    cx.notify();
                }
            }
        }))
        .on_key_down(cx.listener({
            let id = id.clone();
            move |root, event: &gpui::KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                // Space is left to the play/pause shortcut.
                if key == "enter" {
                    root.select_project_clip(&id);
                    cx.stop_propagation();
                    cx.notify();
                }
                if matches!(key, "left" | "right") {
                    let offset = root
                        .project
                        .clips
                        .iter()
                        .find(|clip| clip.id == id)
                        .map_or(0, |clip| clip.offset_millis);
                    let offset = if key == "left" {
                        offset.saturating_sub(100)
                    } else {
                        offset.saturating_add(100)
                    };
                    root.timeline_editor()
                        .apply(TimelineEdit::Move { id: &id, offset });
                    cx.stop_propagation();
                    cx.notify();
                }
            }
        }))
        .when(enabled, |clip| {
            clip.cursor_grab().on_drag(
                ClipDrag {
                    id: id.clone(),
                    grab_x: grab.clone(),
                    length,
                    view,
                    gesture: EditGesture::default(),
                },
                move |drag, position, _, cx| {
                    drag.grab_x.set(position.x);
                    cx.new(|_| MediaDragPreview)
                },
            )
        })
        .child(clip_body(placement, source, &look, &group, scheme, cx))
        .children(sound_row)
        .children(link_button)
        .when(enabled, |clip| {
            clip.children([true, false].into_iter().map(|leading| {
                let handle_id = format!("project-trim-{id}-{leading}");
                let edge = if leading { start } else { start + length };
                let pointer = TrimPointer::new(&handle_id, edge, view, window, cx);
                trim_handle(
                    &handle_id,
                    if leading {
                        "Trim clip start"
                    } else {
                        "Trim clip end"
                    },
                    &pointer,
                )
                .top_0()
                .h(theme::ui_rem(look.height()))
                .w(theme::ui_rem(
                    TRIM_HANDLE_WIDTH + if leading { 0.0 } else { CLIP_GAP },
                ))
                .max_w(relative(0.5))
                .when(leading, gpui::Styled::left_0)
                .when(!leading, gpui::Styled::right_0)
                .when(!look.selected, |handle| {
                    handle.child(
                        trim_rail(&handle_id, scheme)
                            .when(leading, |rail| rail.left(theme::ui_rem(3.0)))
                            .when(!leading, |rail| rail.right(theme::ui_rem(3.0 + CLIP_GAP))),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener({
                        let id = id.clone();
                        move |root, event: &MouseDownEvent, _, cx| {
                            if root.select_project_clip_with_modifiers(&id, event.modifiers) {
                                cx.notify();
                            }
                        }
                    }),
                )
                .on_drag(
                    ClipTrimDrag {
                        id: id.clone(),
                        start: leading,
                        pointer,
                        initial_offset: placement.offset_millis,
                        initial_start: trim_start,
                        gesture: EditGesture::default(),
                    },
                    |_, _, _, cx| cx.new(|_| MediaDragPreview),
                )
            }))
        })
}

pub(super) fn trim_handle(
    id: &str,
    label: &'static str,
    pointer: &TrimPointer,
) -> gpui::Stateful<gpui::Div> {
    let down_x = Rc::clone(&pointer.down_x);
    div()
        .id(id.to_owned())
        .group(id.to_owned())
        .absolute()
        .aria_label(label)
        .block_mouse_except_scroll()
        .cursor_ew_resize()
        .on_mouse_down(MouseButton::Left, move |event, _, _| {
            down_x.set(event.position.x);
        })
        .on_click(|_, _, cx| cx.stop_propagation())
}

/// A bar that appears while the pointer is over the edge it marks.
fn trim_rail(group: &str, scheme: &material::ColorScheme) -> gpui::Div {
    let highlight = color(scheme.primary);
    div()
        .absolute()
        .top(theme::ui_rem(8.0))
        .bottom(theme::ui_rem(8.0))
        .w(theme::ui_rem(TRIM_MARK_WIDTH))
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .group_hover(group.to_owned(), move |style| style.bg(highlight))
}

fn roll_handle(
    state: &ProjectTimelineState,
    left: &ClipPlacement,
    right: &ClipPlacement,
    boundary: RollBoundary,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let id = format!("project-roll-{}-{}", left.id, right.id);
    let pointer = TrimPointer::new(&id, boundary.seam, state.view, window, cx);
    let scheme = &state.scheme;
    trim_handle(&id, "Resize both adjacent clips", &pointer)
        .left(relative(state.view.fraction(boundary.seam)))
        .ml(theme::ui_rem(-ROLL_HANDLE_WIDTH / 2.0 - CLIP_GAP / 2.0))
        .top_0()
        .bottom_0()
        .w(theme::ui_rem(ROLL_HANDLE_WIDTH))
        .role(gpui::Role::Splitter)
        // The highlight sits inside the two clips, outside the seam's hit target.
        .child(trim_rail(&id, scheme).left(theme::ui_rem(-TRIM_MARK_WIDTH - 1.0)))
        .child(trim_rail(&id, scheme).right(theme::ui_rem(-TRIM_MARK_WIDTH - 1.0)))
        .on_drag(
            ClipRollDrag {
                left: left.id.clone(),
                right: right.id.clone(),
                boundary: Rc::new(boundary),
                pointer,
                gesture: EditGesture::default(),
            },
            |_, _, _, cx| cx.new(|_| MediaDragPreview),
        )
}

/// A horizontal scrollbar over the project plus some room after it, while part of that is
/// out of view. The track lines up with the ruler, so clicks reuse the ruler's bounds.
fn scrollbar(state: &ProjectTimelineState, cx: &Context<ScissorsRoot>) -> Option<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let total = (state.duration.max(1.0) * FIRST_CLIP_TRACK_SPAN).max(view.start + view.span);
    if view.start <= 0.0 && view.span >= state.duration.max(1.0) * 0.999 {
        return None;
    }
    let thumb_start = crate::numeric::f64_to_f32(view.start / total);
    let thumb_width = crate::numeric::f64_to_f32(view.span / total);
    let grab = Rc::new(Cell::new(px(0.0)));
    let hovered = color(scheme.on_surface_variant);
    let track = div()
        .id("timeline-scrollbar")
        .flex_1()
        .min_w_0()
        .h(theme::ui_rem(6.0))
        .relative()
        .on_click(cx.listener(move |root, event: &gpui::ClickEvent, _, cx| {
            if let gpui::ClickEvent::Mouse(event) = event
                && let Some(bounds) = root.preview_ui.timeline_track_bounds
            {
                let fraction = timeline_slider_percent_from_bounds(event.up.position, bounds);
                let view = root.project_timeline_view();
                root.pan_project_timeline(fraction.mul_add(total, -view.span / 2.0));
                cx.notify();
            }
        }))
        .on_drag_move(
            cx.listener(|root, event: &DragMoveEvent<ScrollbarDrag>, _, cx| {
                let drag = event.drag(cx).clone();
                let width = f64::from(event.bounds.size.width.as_f32());
                if width <= 0.0 {
                    return;
                }
                let x = event.event.position.x - event.bounds.origin.x - drag.grab_x.get();
                let start = f64::from(x.as_f32()) / width * drag.total;
                root.pan_project_timeline(start.min(drag.total - drag.span));
                cx.notify();
            }),
        )
        .child(
            div()
                .id("timeline-scrollbar-thumb")
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(thumb_start))
                .w(relative(thumb_width))
                .min_w(theme::ui_rem(24.0))
                .rounded(theme::ui_rem(shape::CORNER_FULL))
                .bg(color(scheme.surface_container_highest))
                .hover(move |style| style.bg(hovered))
                .cursor_grab()
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_drag(
                    ScrollbarDrag {
                        grab_x: grab,
                        total,
                        span: view.span,
                    },
                    |drag, position, _, cx| {
                        drag.grab_x.set(position.x);
                        cx.new(|_| MediaDragPreview)
                    },
                ),
        );
    Some(
        div()
            .flex()
            .flex_none()
            .pl(theme::ui_rem(HEADER_WIDTH + HEADER_GAP))
            .child(track),
    )
}

fn status_text(state: &ProjectTimelineState) -> String {
    if !state.enabled {
        return "Editing is locked until the export finishes".to_string();
    }
    if state.clips.is_empty() {
        return "Import media to start your timeline".to_string();
    }
    if state.selection.len() > 1 {
        return format!("{} clips selected", state.selection.len());
    }
    let Some((placement, source)) = state.selected_clip() else {
        return "No clip selected".to_string();
    };
    let (start, length) = clip_extent(source);
    let name = state
        .files
        .iter()
        .find(|file| file.id == placement.id)
        .map_or_else(String::new, |file| clip_title(state, placement, file));
    let link = match audio_link(&state.clips, &placement.id) {
        Some(AudioLink::Linked) => ", audio linked",
        Some(AudioLink::Unlinked { .. }) if placement.kind != SourceKind::Audio => {
            ", audio unlinked"
        }
        _ => "",
    };
    format!(
        "{name} on {}, start {}, end {}, duration {}{link}",
        state.tracks.label(placement.track),
        format_timecode(start, state.frame_rate),
        format_timecode(start + length, state.frame_rate),
        format_length(length),
    )
}

fn status_line(state: &ProjectTimelineState) -> gpui::Div {
    div()
        .flex_none()
        .min_w_0()
        .truncate()
        .m3_type(typography::BODY_SMALL)
        .font_features(assets::scissors_tabular_number_font_features())
        .text_color(color(state.scheme.on_surface_variant))
        .child(status_text(state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, Modifiers, TestAppContext};

    struct TimelineTestView {
        root: Entity<ScissorsRoot>,
        focus: FocusHandle,
    }

    #[test]
    fn drops_require_bounds_and_ready_editable_sources() {
        let mut root = ScissorsRoot::new();
        root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
        root.preview_ui.timeline_track_bounds = None;
        assert!(!root.drop_library_source("library-video", point(px(50.0), px(10.0))));
        root.preview_ui.timeline_track_bounds = Some(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(100.0), px(24.0)),
        ));
        let count = root.project.clips.len();
        assert!(!root.drop_library_source("missing", point(px(50.0), px(10.0))));
        root.project
            .library
            .add_file(FileItem::from_path("pending", "/tmp/pending.mp4", 1));
        assert!(!root.drop_library_source("pending", point(px(50.0), px(10.0))));
        root.is_processing = true;
        assert!(!root.drop_library_source("library-video", point(px(50.0), px(10.0))));
        assert_eq!(root.project.clips.len(), count);
        root.is_processing = false;
        for (source, x, offset) in [
            ("library-audio", -10.0, 4000),
            ("library-video", 150.0, 4000),
        ] {
            assert!(root.drop_library_source(source, point(px(x), px(10.0))));
            assert_eq!(root.project.clips.last().unwrap().offset_millis, offset);
        }
    }

    impl Render for TimelineTestView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.root.update(cx, |root, cx| {
                let state = root.project_render_state(cx).unwrap();
                let seek = root.ensure_focus(
                    super::super::ScissorsFocusKey::Control(
                        super::super::hotkeys::PREVIEW_SEEK_FOCUS_ID.to_string(),
                    ),
                    true,
                    cx,
                );
                let focus = self.focus.clone();
                let content = if root.project.cleanup.open {
                    root.render_cleanup(window, cx).into_any_element()
                } else {
                    project_timeline(&state.timeline, &seek, window, cx).into_any_element()
                };
                div()
                    .size_full()
                    .track_focus(&focus)
                    .child(content)
                    .on_key_down(cx.listener(move |root, event, window, cx| {
                        root.handle_preview_shortcut(event, &focus, window, cx);
                    }))
            })
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "One pass through Clean up speech: the word list, a scan, a review and apply."
    )]
    fn review_toolbar_edits_personal_words_and_applies_only_the_approved_gap() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|window, cx| {
            window.activate_window();
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                root.add_library_clip_at("source", 1_000);
                root.add_library_clip_at("source", 14_000);
                root.project.tracks[0].muted = true;
                root.init_project_playback(0.0);
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            cx.update(|window, cx| window.draw(cx).clear());
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("Missing {selector}"));
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "timeline-cleanup");
        root.read_with(cx, |root, _| {
            assert!(!root.project.cleanup.open);
            assert!(root.project.cleanup_gpu);
        });
        click(cx, "timeline-assistant-cleanup");
        root.read_with(cx, |root, _| assert!(root.project.cleanup.open));
        click(cx, "cleanup-words-input");
        cx.simulate_keystrokes("d space right");
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips.len(), 2);
            assert!(!root.preview_ui.playback.is_playing());
            assert!(root.displayed_project_time().abs() < 0.001);
        });
        root.update(cx, |root, _| {
            // The field holds one phrase: a separator ends a word and starts the next.
            let kind = ScissorsTextInputKind::PersianFillers;
            let draft = root.project.cleanup.word_draft.len();
            root.text_input_runtime_mut(kind).selected_range = 0..draft;
            assert!(root.replace_text_input_range(kind, None, "راستش\nبه قول معروف", None, false));
            assert_eq!(root.project.cleanup.word_draft, "به قول معروف");
            assert!(root.commit_filler_draft());
            assert!(root.persian_fillers.ends_with("، راستش، به قول معروف"));
        });
        // The cross on a word takes it off the list.
        click(cx, "cleanup-word-0-remove");
        root.read_with(cx, |root, _| {
            assert!(!root.persian_fillers.contains("مثلا"));
        });
        // Without filler words the scan only measures silence and gaps.
        click(cx, "cleanup-fillers");
        // Details is now available even without a model. Start from GPU even
        // if the hardware check selected the processor on this machine.
        root.update(cx, |root, _| root.project.cleanup_gpu = true);
        click(cx, "cleanup-details");
        click(cx, "cleanup-device-segment-0");
        root.read_with(cx, |root, _| assert!(!root.project.cleanup_gpu));
        click(cx, "cleanup-start");
        let history = root.read_with(cx, |root, _| root.project.history.revision);
        // Both gaps are pauses. The review opens on the first one left to decide.
        click(cx, "cleanup-choose");
        click(cx, "cleanup-review-group");
        click(cx, "cleanup-play-original");
        root.read_with(cx, |root, _| assert!(root.preview_ui.playback.is_playing()));
        root.update(cx, |root, cx| {
            root.preview_ui
                .playback
                .test_clock_mut()
                .sync_media(MediaSnapshot {
                    current_time: 3.01,
                    duration: 24.0,
                    paused: false,
                });
            root.check_review_preview(cx);
            assert!(!root.preview_ui.playback.is_playing());
        });
        click(cx, "cleanup-keep");
        root.read_with(cx, |root, _| {
            assert!(!root.preview_ui.playback.is_playing());
            assert!((root.displayed_project_time() - 10.0).abs() < 0.001);
            assert_eq!(root.project.history.revision, history);
        });
        click(cx, "cleanup-remove");
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("speech.scissors");
        root.read_with(cx, |root, _| root.project_snapshot().write(&path).unwrap());
        let saved = super::super::project_file::ProjectFile::read(&path).unwrap();
        root.update(cx, |root, cx| {
            let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
            root.replace_project(path, saved).unwrap();
            root.complete_clip_probes(&metadata);
            cx.notify();
        });
        // The review waits on the timeline: a band selects its suggestion, the bar steps.
        click(cx, "cleanup-band-0");
        root.read_with(cx, |root, _| {
            assert!(!root.project.cleanup.open);
            assert!(root.displayed_project_time().abs() < 0.001);
        });
        click(cx, "timeline-cleanup-next");
        root.read_with(cx, |root, _| {
            assert!((root.displayed_project_time() - 11.0).abs() < 0.001);
        });
        click(cx, "timeline-cleanup-suggestions");
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("timeline-cleanup-bar").is_none());
        assert!(cx.debug_bounds("cleanup-band-0").is_none());
        click(cx, "timeline-cleanup-suggestions");
        click(cx, "cleanup-show");
        root.read_with(cx, |root, _| {
            assert!(root.project.cleanup.open);
        });
        click(cx, "cleanup-tabs-segment-2");
        click(cx, "cleanup-apply");
        click(cx, "cleanup-apply-now");
        root.update(cx, |root, _| {
            assert!(!root.project.cleanup.open);
            assert_eq!(root.project.clips[0].offset_millis, 1_000);
            assert_eq!(root.project.clips[1].offset_millis, 11_000);
            assert!(root.undo_timeline_edit());
            assert_eq!(root.project.clips[1].offset_millis, 14_000);
        });
    }

    #[test]
    fn keyboard_pause_then_hover_previews_without_clicking_playhead() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|window, cx| {
            window.activate_window();
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                root.active_view = ActiveView::Workspace;
                root.add_library_clip("source");
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 10.0, None, None);
                root.preview_ui.preview_axis_enabled = true;
                let entry = root.selected_source_metadata_entry();
                let request = root.selected_preview_runtime_request(&entry).unwrap();
                root.preview_ui.session =
                    Some(Arc::new(PreviewSession::new_for_test(request.config)));
                root.preview_ui.playback.test_clock_mut().handle_play();
                root
            });
            TimelineTestView { root, focus }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_keystrokes("space");
        assert!(!root.read_with(cx, |root, _| root.preview_ui.playback.is_playing()));
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        cx.simulate_mouse_move(
            point(bounds.left() + bounds.size.width * 0.6, bounds.center().y),
            None,
            Modifiers::default(),
        );
        root.read_with(cx, |root, _| {
            assert!(
                root.preview_ui.playback.hover.is_some(),
                "hover axis missing"
            );
            assert!(
                root.preview_ui.transport.scrub.is_active(),
                "hover seek missing"
            );
            assert!(root.displayed_project_time().abs() < f64::EPSILON);
        });
        cx.simulate_mouse_move(
            point(
                bounds.left() + bounds.size.width * 0.7,
                bounds.bottom() + px(28.0),
            ),
            None,
            Modifiers::default(),
        );
        assert!(root.read_with(cx, |root, _| root.preview_ui.playback.hover.is_some()));
        cx.simulate_mouse_move(point(px(-10.0), px(-10.0)), None, Modifiers::default());
        assert!(root.read_with(cx, |root, _| root.preview_ui.playback.hover.is_none()));
    }

    #[test]
    fn modifier_clicks_and_ctrl_a_select_timeline_clips_for_deletion() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|window, cx| {
            window.activate_window();
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                root.active_view = ActiveView::Workspace;
                for offset in [0, 10_000, 20_000, 30_000] {
                    assert!(root.add_library_clip_on_track("source", offset, 0));
                }
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 40.0, None, None);
                root.preview_ui.project_timeline_view = Some(TimelineView::fit(40.0));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let y = lane_center(cx, "project-lane-V1");
        let at = |fraction| point(bounds.left() + bounds.size.width * fraction, y);
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        let count = |cx: &gpui::VisualTestContext| {
            root.read_with(cx, |root, _| root.selected_project_clip_ids().len())
        };
        cx.simulate_click(at(0.125), Modifiers::default());
        cx.simulate_click(at(0.625), shift);
        assert_eq!(count(cx), 3);
        cx.simulate_click(at(0.375), ctrl);
        assert_eq!(count(cx), 2);
        cx.simulate_keystrokes("ctrl-a");
        assert_eq!(count(cx), 4);
        cx.simulate_click(at(0.875), Modifiers::default());
        assert_eq!(count(cx), 1);

        cx.simulate_click(at(0.375), ctrl);
        assert_eq!(count(cx), 2);
        cx.simulate_keystrokes("delete");
        let offsets = |cx: &gpui::VisualTestContext| {
            root.read_with(cx, |root, _| {
                root.project
                    .clips
                    .iter()
                    .map(|clip| clip.offset_millis)
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(offsets(cx), [0, 20_000]);
        cx.update(|window, cx| window.draw(cx).clear());
        let history_modifier = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        cx.simulate_keystrokes(&format!("{history_modifier}-z"));
        assert_eq!(offsets(cx), [0, 10_000, 20_000, 30_000]);
        cx.simulate_keystrokes(&format!("{history_modifier}-shift-z"));
        assert_eq!(offsets(cx), [0, 20_000]);

        root.update(cx, |root, _| {
            assert!(root.add_project_track(TrackKind::Video));
            assert!(root.add_library_clip_on_track("source", 10_000, 2));
            root.project.tracks[2].locked = true;
        });
        cx.simulate_keystrokes("ctrl-a");
        assert_eq!(count(cx), 3);
        cx.update(|window, cx| window.draw(cx).clear());
        let delete = cx.debug_bounds("timeline-delete").unwrap().center();
        cx.simulate_click(delete, Modifiers::default());
        assert_eq!(offsets(cx), [10_000]);
    }

    #[test]
    fn dragging_from_empty_timeline_space_selects_clips_across_lanes() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                assert!(root.add_project_track(TrackKind::Video));
                for (offset, track) in [(0, 0), (0, 2), (20_000, 0)] {
                    assert!(root.add_library_clip_on_track("source", offset, track));
                }
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 30.0, None, None);
                root.preview_ui.project_timeline_view = Some(TimelineView::fit(30.0));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let lower = lane_center(cx, "project-lane-V1");
        let upper = lane_center(cx, "project-lane-V2");
        // Start in the gap after the first two clips and drag backwards across both lanes.
        let start = point(bounds.left() + bounds.size.width * 0.5, lower);
        let end = point(bounds.left() + bounds.size.width * 0.15, upper);
        drag(cx, start, end);
        root.read_with(cx, |root, _| {
            let ids = root.selected_project_clip_ids();
            assert_eq!(ids.len(), 2);
            assert!(ids.contains(&root.project.clips[0].id));
            assert!(ids.contains(&root.project.clips[1].id));
            assert!(root.preview_ui.timeline_marquee.is_none());
            assert!(root.displayed_project_time().abs() < f64::EPSILON);
        });

        root.update(cx, |root, _| {
            let third = root.project.clips[2].id.clone();
            assert!(root.select_project_clip(&third));
        });
        let below_tracks = lane_center(cx, "project-lane-A1") + px(36.0);
        drag(cx, point(start.x, below_tracks), end);
        root.read_with(cx, |root, _| {
            assert_eq!(root.selected_project_clip_ids().len(), 2);
            assert!(root.preview_ui.timeline_marquee.is_none());
        });

        cx.simulate_click(point(start.x, below_tracks), Modifiers::default());
        root.read_with(cx, |root, _| {
            assert_eq!(
                root.selected_project_clip_ids(),
                [root.project.clips[1].id.clone()].into()
            );
            assert!(root.displayed_project_time().abs() < f64::EPSILON);
        });

        drag(cx, start, end);
        cx.simulate_click(start, Modifiers::default());
        root.read_with(cx, |root, _| {
            assert!(root.selected_project_clip_ids().is_empty());
            assert!((root.displayed_project_time() - 15.0).abs() < 0.01);
        });
    }

    #[test]
    fn x_splits_after_clicking_a_clip_body() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|window, cx| {
            window.activate_window();
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                root.active_view = ActiveView::Workspace;
                root.add_library_clip("source");
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 10.0, None, None);
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        cx.simulate_click(
            point(
                bounds.left() + bounds.size.width * 0.25,
                bounds.bottom() + px(28.0),
            ),
            Modifiers::default(),
        );
        cx.simulate_keystrokes("x");
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips.len(), 2);
            assert_eq!(root.project.clips[1].offset_millis, 2_750);
        });
    }

    #[test]
    fn q_and_e_cut_the_clip_to_its_beginning_and_end_after_clicking_it() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|window, cx| {
            window.activate_window();
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                root.active_view = ActiveView::Workspace;
                root.add_library_clip("source");
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 10.0, None, None);
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let click = |cx: &mut gpui::VisualTestContext, fraction: f32| {
            cx.simulate_click(
                point(
                    bounds.left() + bounds.size.width * fraction,
                    bounds.bottom() + px(28.0),
                ),
                Modifiers::default(),
            );
        };
        click(cx, 0.25);
        cx.simulate_keystrokes("q");
        click(cx, 0.75);
        cx.simulate_keystrokes("e");
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips.len(), 1);
            assert_eq!(root.project.clips[0].offset_millis, 2_750);
            let config = &root.file_queue.files()[0].config;
            assert_eq!(config.start_time.as_deref(), Some("00:00:02.750"));
            assert_eq!(config.end_time.as_deref(), Some("00:00:08.250"));
        });
    }

    fn lane_center(cx: &mut gpui::VisualTestContext, selector: &'static str) -> Pixels {
        cx.debug_bounds(selector).unwrap().center().y
    }

    #[test]
    fn tracks_remain_after_their_last_clips_are_removed() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let ids: Vec<_> = root.read_with(cx, |root, _| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.id.clone())
                .collect()
        });
        root.update(cx, |root, _| {
            for id in &ids {
                assert!(root.remove_project_clip(id));
            }
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("project-lane-V1").is_some());
        assert!(cx.debug_bounds("project-lane-A1").is_some());
    }

    #[test]
    fn revealing_playhead_pans_only_when_outside_the_visible_range() {
        let mut root = crate::app::project::tests::project();
        assert!(root.add_library_clip("source"));
        *root.preview_ui.playback.test_clock_mut() =
            preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
        let _ = root
            .preview_ui
            .playback
            .test_clock_mut()
            .seek_to_percent(0.5);
        let time = root.displayed_project_time();
        assert!(time > 0.0);
        for start in [0.0, time + 2.0, time - 1.0] {
            let view = TimelineView { start, span: 1.0 };
            root.preview_ui.project_timeline_view = Some(view);
            root.reveal_project_playhead();
            let revealed = root.project_timeline_view();
            assert!((revealed.span - view.span).abs() < f64::EPSILON);
            assert!(time >= revealed.start && time < revealed.start + revealed.span);
        }
        let visible = TimelineView {
            start: time - 0.5,
            span: 1.0,
        };
        root.preview_ui.project_timeline_view = Some(visible);
        root.reveal_project_playhead();
        assert_eq!(root.project_timeline_view(), visible);
    }

    #[test]
    fn cutting_reveals_the_final_playhead_at_the_current_zoom() {
        for (leading, start, expected_time) in [(true, 11.5, 10.0), (false, 0.0, 12.0)] {
            let mut root = crate::app::project::tests::project();
            root.preview_ui.timeline_snap = true;
            assert!(root.add_library_clip("source"));
            assert!(root.add_library_clip("source"));
            *root.preview_ui.playback.test_clock_mut() =
                preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(0.6);
            let view = TimelineView { start, span: 1.0 };
            root.preview_ui.project_timeline_view = Some(view);

            assert!(root.cut_project_track_at_playhead(leading));

            let time = root.displayed_project_time();
            assert!((time - expected_time).abs() < 0.001);
            let revealed = root.project_timeline_view();
            assert!((revealed.span - view.span).abs() < f64::EPSILON);
            assert!(time >= revealed.start && time < revealed.start + revealed.span);
        }
    }

    #[test]
    fn only_the_first_ever_clip_zooms_the_timeline_to_its_track_length() {
        let mut root = crate::app::project::tests::project();
        assert!(root.add_library_clip("source"));
        let duration = root.project_duration();
        assert_eq!(
            root.project_timeline_view(),
            TimelineView {
                start: 0.0,
                span: duration * FIRST_CLIP_TRACK_SPAN,
            }
        );

        let zoomed = TimelineView {
            start: 1.0,
            span: 50.0,
        };
        root.preview_ui.project_timeline_view = Some(zoomed);
        assert!(root.add_library_clip("source"));
        assert_eq!(root.project_timeline_view(), zoomed);

        for _ in 0..2 {
            let id = root.project.clips[0].id.clone();
            assert!(root.remove_project_clip(&id));
        }
        assert!(root.add_library_clip("source"));
        root.preview_ui.project_timeline_view = Some(zoomed);
        assert!(root.add_library_clip("source"));
        assert_eq!(root.project_timeline_view(), zoomed);
    }

    #[test]
    fn dropping_the_first_clip_also_zooms_the_timeline() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_track_bounds = Some(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(100.0), px(24.0)),
        ));
        assert!(root.drop_library_source("source", point(px(50.0), px(10.0))));
        assert_eq!(
            root.project_timeline_view(),
            TimelineView {
                start: 0.0,
                span: root.project_duration() * FIRST_CLIP_TRACK_SPAN,
            }
        );
    }

    #[test]
    fn shift_scroll_pans_with_original_and_platform_converted_axes() {
        let mut root = ScissorsRoot::new();
        let view = TimelineView {
            start: 10.0,
            span: 20.0,
        };
        root.preview_ui.timeline_track_bounds = Some(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(200.0), px(24.0)),
        ));
        for delta in [
            gpui::ScrollDelta::Pixels(point(px(0.0), px(-20.0))),
            gpui::ScrollDelta::Pixels(point(px(-20.0), px(0.0))),
            gpui::ScrollDelta::Lines(point(0.0, -1.0)),
            gpui::ScrollDelta::Lines(point(-1.0, 0.0)),
        ] {
            root.preview_ui.project_timeline_view = Some(view);
            assert!(root.scroll_project_timeline(&ScrollWheelEvent {
                delta,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
                ..ScrollWheelEvent::default()
            }));
            assert_eq!(
                root.project_timeline_view(),
                TimelineView {
                    start: 12.0,
                    span: 20.0
                }
            );
        }
        root.preview_ui.project_timeline_view = Some(view);
        assert!(!root.scroll_project_timeline(&ScrollWheelEvent {
            delta: gpui::ScrollDelta::Lines(point(0.0, -1.0)),
            ..ScrollWheelEvent::default()
        }));
        assert_eq!(root.project_timeline_view(), view);
    }

    #[test]
    fn primary_snap_closes_gaps_in_time_order_and_can_be_undone() {
        let mut root = crate::app::project::tests::project();
        root.add_project_track(TrackKind::Video);
        for (offset, track) in [(30_000, 0), (2_000, 0), (5_000, 0), (40_000, 2)] {
            assert!(root.add_library_clip_on_track("source", offset, track));
        }
        root.toggle_timeline_snap();
        let offsets = |root: &ScissorsRoot| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.offset_millis)
                .collect::<Vec<_>>()
        };
        // Free placement separates overlapping successors; snapping then closes gaps.
        assert_eq!(offsets(&root), [20_000, 0, 10_000, 40_000]);
        assert!(root.undo_timeline_edit());
        assert_eq!(offsets(&root), [30_000, 2_000, 12_000, 40_000]);
        assert!(root.redo_timeline_edit());
        assert_eq!(offsets(&root), [20_000, 0, 10_000, 40_000]);
    }

    #[test]
    fn primary_snap_uses_edited_durations_and_closes_new_gaps() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_snap = true;
        root.add_library_clip_at("source", 5_000);
        root.add_library_clip_at("source", 30_000);
        root.add_library_clip("source");
        let first = root.project.clips[0].id.clone();
        assert!(root.set_project_clip_speed(&first, 2.0));
        assert_eq!(root.project.clips[1].offset_millis, 5_000);
        assert_eq!(root.project.clips[2].offset_millis, 15_000);
        assert!(root.trim_project_clip(&first, false, 3.0, 0.0, 0));
        assert_eq!(root.project.clips[1].offset_millis, 3_000);
        assert_eq!(root.project.clips[2].offset_millis, 13_000);
        let second = root.project.clips[1].id.clone();
        assert!(root.remove_project_clip(&second));
        assert_eq!(root.project.clips[1].offset_millis, 3_000);
        assert!(root.undo_timeline_edit());
        assert_eq!(root.project.clips[2].offset_millis, 13_000);
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.move_project_clip_to_track(&second, 2));
        assert_eq!(root.project.clips[2].offset_millis, 3_000);
        assert!(root.move_project_clip(&first, 50_000));
        assert_eq!(root.project.clips[2].offset_millis, 0);
        assert_eq!(root.project.clips[0].offset_millis, 10_000);
    }

    #[test]
    fn snapped_moves_insert_slices_without_overlap_and_undo_as_one_gesture() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_snap = true;
        for _ in 0..3 {
            assert!(root.add_library_clip("source"));
        }
        let ids: Vec<_> = root
            .project
            .clips
            .iter()
            .map(|clip| clip.id.clone())
            .collect();
        let offsets = |root: &ScissorsRoot| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.offset_millis)
                .collect::<Vec<_>>()
        };
        // A small move stays in its slot, even when the raw position overlaps a neighbor.
        assert!(!root.move_project_clip(&ids[1], 9_000));
        assert_eq!(offsets(&root), [0, 10_000, 20_000]);
        let gesture = EditGesture::default();
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &ids[0],
                offset: 16_000
            }
        ));
        assert_eq!(offsets(&root), [10_000, 0, 20_000]);
        assert!(!root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &ids[0],
                offset: 16_000
            }
        ));
        assert!(root.timeline_editor().gesture(
            &gesture,
            TimelineEdit::Move {
                id: &ids[0],
                offset: 26_000
            }
        ));
        assert_eq!(offsets(&root), [20_000, 0, 10_000]);
        assert!(root.undo_timeline_edit());
        assert_eq!(offsets(&root), [0, 10_000, 20_000]);
        assert!(root.redo_timeline_edit());
        assert_eq!(offsets(&root), [20_000, 0, 10_000]);
        assert!(root.move_project_clip(&ids[0], 2_000));
        assert_eq!(offsets(&root), [0, 10_000, 20_000]);
    }

    #[test]
    fn snapped_moves_use_trimmed_and_retimed_lengths_and_leave_other_tracks_alone() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_snap = true;
        root.add_project_track(TrackKind::Video);
        root.add_library_clip("source");
        root.add_library_clip("source");
        root.add_library_clip_on_track("source", 7_000, 2);
        let first = root.project.clips[0].id.clone();
        let upper = root.project.clips[2].id.clone();
        assert!(root.set_project_clip_speed(&first, 2.0));
        assert!(root.trim_project_clip(&first, false, 3.0, 0.0, 0));
        assert!(root.move_project_clip(&first, 8_000));
        assert_eq!(root.project.clips[0].offset_millis, 10_000);
        assert_eq!(root.project.clips[1].offset_millis, 0);
        assert_eq!(root.project.clips[2].offset_millis, 7_000);
        assert!((root.project_duration() - 17.0).abs() < f64::EPSILON);
        assert!(root.move_project_clip(&upper, 2_000));
        assert_eq!(root.project.clips[2].offset_millis, 2_000);
        root.project.tracks[0].locked = true;
        assert!(!root.move_project_clip(&first, 0));
        assert_eq!(root.project.clips[0].offset_millis, 10_000);
        root.project.tracks[0].locked = false;
        root.preview_ui.timeline_snap = false;
        assert!(root.move_project_clip(&first, 2_000));
        assert_eq!(root.project.clips[0].offset_millis, 2_000);
    }

    #[test]
    fn snapped_leading_trim_shows_its_gap_until_release_and_undoes_as_one_step() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_snap = true;
        root.preview_ui.timeline_smart_guides = false;
        for _ in 0..3 {
            assert!(root.add_library_clip("source"));
        }
        let second = root.project.clips[1].id.clone();
        let offsets = |root: &ScissorsRoot| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.offset_millis)
                .collect::<Vec<_>>()
        };
        let gesture = EditGesture::default();
        root.preview_ui.timeline_open_gap = Some((second.clone(), gesture.clone()));
        assert!(root.timeline_editor().trim_gesture(
            &gesture,
            &second,
            true,
            GestureTime {
                seconds: 13.0,
                snap_tolerance: 0.0,
            },
            0.0,
            10_000,
        ));
        // The gap stays open while the pointer is down; later clips keep their places.
        assert_eq!(offsets(&root), [0, 13_000, 20_000]);
        assert!(root.close_open_timeline_gap());
        assert!(root.preview_ui.timeline_open_gap.is_none());
        assert_eq!(offsets(&root), [0, 10_000, 17_000]);
        assert!(!root.close_open_timeline_gap());
        assert!(root.undo_timeline_edit());
        assert_eq!(offsets(&root), [0, 10_000, 20_000]);
        assert!(
            root.file_queue
                .file_by_id(&second)
                .unwrap()
                .config
                .start_time
                .is_none()
        );
    }

    #[test]
    fn all_tracks_prevent_overlaps_with_snap_on_or_off() {
        for snap in [false, true] {
            for track in [0, 1, 2] {
                let mut root = crate::app::project::tests::project();
                root.preview_ui.timeline_snap = snap;
                root.add_project_track(TrackKind::Video);
                if track == 1 {
                    let mut metadata = root.source_metadata.metadata_for("source").unwrap().clone();
                    metadata.media_kind = Some(SourceKind::Audio);
                    root.source_metadata.mark_ready("source", metadata);
                }
                for offset in [5_000, 25_000, 45_000] {
                    assert!(root.add_library_clip_on_track("source", offset, track));
                }
                let first = root.project.clips[0].id.clone();
                let original: Vec<_> = root
                    .project
                    .clips
                    .iter()
                    .map(|clip| clip.offset_millis)
                    .collect();
                let gesture = EditGesture::default();
                assert!(root.timeline_editor().gesture(
                    &gesture,
                    TimelineEdit::Move {
                        id: &first,
                        offset: 51_000
                    }
                ));
                assert_no_track_overlaps(&root);
                let moved: Vec<_> = root
                    .project
                    .clips
                    .iter()
                    .map(|clip| clip.offset_millis)
                    .collect();
                assert!(root.undo_timeline_edit());
                assert_eq!(
                    root.project
                        .clips
                        .iter()
                        .map(|clip| clip.offset_millis)
                        .collect::<Vec<_>>(),
                    original
                );
                assert!(root.redo_timeline_edit());
                assert_eq!(
                    root.project
                        .clips
                        .iter()
                        .map(|clip| clip.offset_millis)
                        .collect::<Vec<_>>(),
                    moved
                );
                assert!(root.move_project_clip(&first, 0));
                assert_no_track_overlaps(&root);
                if !snap || track != 0 {
                    // Collision protection leaves existing gaps in free placement.
                    assert_eq!(root.project.clips[1].offset_millis, 25_000);
                }
                root.project.tracks[track].locked = true;
                assert!(!root.move_project_clip(&first, 90_000));
                assert!(!root.set_project_clip_speed(&first, 0.5));
                root.file_queue.select_existing_file(&first);
                assert!(!root.update_selected_config(|config| {
                    config.end_time = Some(format_time(9.0));
                    true
                }));
            }
        }
    }

    fn assert_no_track_overlaps(root: &ScissorsRoot) {
        for track in 0..root.project.tracks.len() {
            let mut clips: Vec<_> = root
                .project_timeline_clips()
                .into_iter()
                .filter(|(clip, _)| clip.track == track)
                .collect();
            clips.sort_by_key(|(clip, _)| clip.offset_millis);
            for pair in clips.windows(2) {
                let end = pair[0].0.offset_millis
                    + scissors_core::project_timeline::clip_duration_millis(&pair[0].1);
                assert!(end <= pair[1].0.offset_millis, "overlap on track {track}");
            }
        }
    }

    #[test]
    fn drops_trims_speed_and_track_changes_prevent_overlaps_without_snap() {
        let mut root = crate::app::project::tests::project();
        root.add_project_track(TrackKind::Video);
        for (offset, track) in [(0, 0), (8_000, 0), (16_000, 0), (0, 2)] {
            assert!(root.add_library_clip_on_track("source", offset, track));
            assert_no_track_overlaps(&root);
        }
        let first = root.project.clips[0].id.clone();
        let upper = root.project.clips[3].id.clone();
        assert!(root.set_project_clip_speed(&first, 0.5));
        assert_eq!(root.project.clips[1].offset_millis, 20_000);
        assert_no_track_overlaps(&root);
        root.file_queue.select_existing_file(&first);
        assert!(root.update_selected_config(|config| {
            config.end_time = Some(format_time(5.0));
            true
        }));
        // Shrinking leaves a gap when snap is off.
        assert_eq!(root.project.clips[1].offset_millis, 20_000);
        assert!(root.trim_project_clip(&first, false, 20.0, 0.0, 0));
        assert_no_track_overlaps(&root);
        assert!(root.move_project_clip_to_track(&upper, 0));
        assert_no_track_overlaps(&root);
        assert_eq!(root.project.clips[3].offset_millis, 20_000);
        assert!(root.set_project_clip_speed(&first, 2.0));
        root.file_queue.select_existing_file(&first);
        assert!(root.update_selected_config(|config| {
            config.end_time = Some(format_time(5.0));
            true
        }));
        let second = root.project.clips[1].id.clone();
        assert!(root.move_project_clip(&second, 2_500));
        assert!(root.update_selected_config(|config| {
            config.end_time = Some(format_time(10.0));
            true
        }));
        assert_no_track_overlaps(&root);
        assert_eq!(root.project.clips[1].offset_millis, 5_000);
        assert!(root.undo_timeline_edit());
        assert_no_track_overlaps(&root);
        assert_eq!(root.project.clips[1].offset_millis, 2_500);
    }

    #[test]
    fn primary_snap_closes_gaps_after_settings_trims() {
        let mut root = crate::app::project::tests::project();
        root.preview_ui.timeline_snap = true;
        root.add_library_clip("source");
        root.add_library_clip("source");
        let first = root.project.clips[0].id.clone();
        root.file_queue.select_existing_file(&first);
        assert!(root.update_selected_config(|config| {
            config.end_time = Some(format_time(4.0));
            true
        }));
        assert_eq!(root.project.clips[1].offset_millis, 4_000);
        assert!(root.undo_timeline_edit());
        assert_eq!(root.project.clips[1].offset_millis, 10_000);
        assert!((root.project_duration() - 20.0).abs() < f64::EPSILON);
    }

    #[test]
    fn snapping_reconciles_only_the_unlocked_primary_track() {
        let mut root = crate::app::project::tests::project();
        root.add_project_track(TrackKind::Video);
        root.add_library_clip_at("source", 3_000);
        root.add_library_clip_on_track("source", 50_000, 2);
        let primary = root.project.clips[0].id.clone();
        root.project.tracks[0].locked = true;
        root.toggle_timeline_snap();
        assert_eq!(root.project.clips[0].offset_millis, 3_000);
        root.project.tracks[0].locked = false;
        assert!(root.timeline_editor().apply(TimelineEdit::Reconcile));
        assert_eq!(root.project.clips[0].offset_millis, 0);
        assert_eq!(root.project.clips[1].offset_millis, 50_000);
        root.toggle_timeline_snap();
        assert!(root.move_project_clip(&primary, 20_000));
        assert_eq!(root.project.clips[0].offset_millis, 20_000);
    }

    #[test]
    fn ruler_steps_keep_labels_apart_and_ticks_inside_the_view() {
        assert!((major_tick_step(6840.0, 1700.0) - 600.0).abs() < f64::EPSILON);
        assert!((major_tick_step(1e9, 100.0) - 43200.0).abs() < f64::EPSILON);
        let view = TimelineView {
            start: 3.0,
            span: 20.0,
        };
        assert_eq!(ruler_ticks(view, 10.0), [10.0, 20.0]);
        assert_eq!(ruler_label(90.0, 10.0), "1:30");
        assert_eq!(ruler_label(1.5, 0.5), "0:01.5");
    }

    #[test]
    fn timecodes_show_hours_and_frames() {
        assert_eq!(format_timecode(993.0, 25.0), "16:33:00");
        assert_eq!(format_timecode(1.5, 24.0), "00:01:12");
        assert_eq!(format_timecode(-1.0, 25.0), "00:00:00");
    }

    #[test]
    fn zoom_slider_maps_the_fitted_view_to_zero_and_round_trips() {
        assert!(zoom_fraction(100.0, 100.0).abs() < f64::EPSILON);
        assert!((zoom_fraction(SLIDER_MIN_SPAN, 100.0) - 1.0).abs() < f64::EPSILON);
        for fraction in [0.0, 0.3, 1.0] {
            let span = span_from_zoom_fraction(fraction, 100.0);
            assert!((zoom_fraction(span, 100.0) - fraction).abs() < 1e-9);
        }
        // A project shorter than the slider's range can't zoom further.
        assert!(zoom_fraction(0.5, 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn zoom_keeps_visible_start_fixed_and_limits_invalid_gestures() {
        for start in [0.0, 30.0] {
            let original = TimelineView { start, span: 100.0 };
            let mut view = original;
            view.zoom(4.0, None);
            assert_eq!(view, TimelineView { start, span: 25.0 });
            view.zoom(0.25, None);
            assert_eq!(view, original);
            for factor in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                view.zoom(factor, Some(start + 50.0));
                assert_eq!(view, original);
            }
            view.zoom(1e9, None);
            assert_eq!(view, TimelineView { start, span: 0.1 });
            view.zoom(1e-9, None);
            assert_eq!(
                view,
                TimelineView {
                    start,
                    span: 604_800.0
                }
            );
        }
    }

    #[test]
    fn zoom_keeps_visible_anchor_at_its_fraction_until_the_project_start() {
        let original = TimelineView {
            start: 5.0,
            span: 20.0,
        };
        let anchor = Some(15.0);
        let mut view = original;
        view.zoom(2.0, anchor);
        assert_eq!(
            view,
            TimelineView {
                start: 10.0,
                span: 10.0
            }
        );
        view.zoom(0.5, anchor);
        assert_eq!(view, original);
        view.zoom(0.5, anchor);
        assert_eq!(
            view,
            TimelineView {
                start: 0.0,
                span: 40.0
            }
        );
    }

    #[test]
    fn clicking_ruler_clip_and_empty_lane_seeks_without_moving_clips() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 6.0, None, None);
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let original = root.read_with(cx, |root, _| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.offset_millis)
                .collect::<Vec<_>>()
        });
        let video = lane_center(cx, "project-lane-V1");
        let audio = lane_center(cx, "project-lane-A1");
        // The ruler, the gap above the tracks, a clip, and the empty audio lane.
        for (fraction, y) in [
            (0.75, bounds.center().y),
            (0.5, bounds.bottom() + px(4.0)),
            (0.25, video),
            (0.75, audio),
        ] {
            cx.simulate_click(
                point(bounds.left() + bounds.size.width * fraction, y),
                Modifiers::default(),
            );
            let time = root.read_with(cx, |root, _| root.displayed_project_time());
            assert!(
                f64::from(fraction)
                    .mul_add(-root.read_with(cx, |root, _| root.project_duration()), time)
                    .abs()
                    < 0.01,
                "playhead was {time}"
            );
        }
        root.read_with(cx, |root, _| {
            assert_eq!(
                root.file_queue.selected_file_id(),
                Some(root.project.clips[1].id.as_str())
            );
            assert_eq!(
                root.project
                    .clips
                    .iter()
                    .map(|clip| clip.offset_millis)
                    .collect::<Vec<_>>(),
                original
            );
        });
    }

    #[test]
    fn clicks_select_the_clip_in_the_lane_or_under_the_playhead() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                assert!(root.add_library_clip_on_track("source", 0, 0));
                assert!(root.add_project_track(TrackKind::Video));
                assert!(root.add_library_clip_on_track("source", 0, 2));
                assert!(root.add_library_clip_on_track("source", 10_000, 2));
                assert!(root.add_library_clip_on_track("source", 20_000, 0));
                // An empty track above both populated tracks must also be skipped.
                assert!(root.add_project_track(TrackKind::Video));
                let lower = root.project.clips[0].id.clone();
                assert!(root.select_project_clip(&lower));
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 30.0, None, None);
                root.preview_ui.project_timeline_view = Some(TimelineView::fit(30.0));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let lower = lane_center(cx, "project-lane-V1");
        let upper = lane_center(cx, "project-lane-V2");
        let empty = lane_center(cx, "project-lane-V3");
        // A lane click chooses the clip under the pointer, falling back to the
        // highest visible clip at the new playhead position when the lane is empty.
        for (time, y, selected) in [
            (2.0, bounds.center().y, Some(1)),
            (2.0, lower, Some(0)),
            (2.0, bounds.center().y, Some(1)),
            (10.0, bounds.center().y, Some(2)),
            (3.0, lower, Some(0)),
            (3.0, upper, Some(1)),
            (12.0, lower, Some(2)),
            (20.1, upper, Some(3)),
            (12.0, empty, Some(2)),
            (20.1, bounds.center().y, Some(3)),
            (25.0, bounds.center().y, Some(3)),
            (3.0, bounds.center().y, Some(1)),
        ] {
            cx.simulate_click(
                point(bounds.left() + bounds.size.width * (time / 30.0), y),
                Modifiers::default(),
            );
            root.read_with(cx, |root, _| {
                assert_eq!(
                    root.file_queue.selected_file_id(),
                    selected.map(|index| root.project.clips[index].id.as_str()),
                    "selection at {time}s"
                );
                assert!((root.displayed_project_time() - f64::from(time)).abs() < 0.01);
            });
        }
    }

    #[test]
    fn dragging_and_trimming_use_the_panned_zoom_scale() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                root.preview_ui.timeline_snap = false;
                // Keep the second clip clear of the first after it moves.
                let second = root.project.clips[1].id.clone();
                assert!(root.move_project_clip(&second, 8_000));
                root.preview_ui.project_timeline_view = Some(TimelineView {
                    start: 2.0,
                    span: 8.0,
                });
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let id = root.read_with(cx, |root, _| root.project.clips[0].id.clone());
        let y = lane_center(cx, "project-lane-V1");
        let start = point(bounds.left() + bounds.size.width * 0.125, y);
        // GPUI starts the drag after crossing its threshold and captures that grab point.
        let end = point(start.x + px(8.0) + bounds.size.width * 0.125, start.y);
        drag(cx, start, end);
        root.read_with(cx, |root, _| {
            assert_eq!(root.file_queue.selected_file_id(), Some(id.as_str()));
            assert!(
                root.project.clips[0].offset_millis.abs_diff(1000) <= 1,
                "offset {}",
                root.project.clips[0].offset_millis
            );
            assert_eq!(
                root.project_timeline_view(),
                TimelineView {
                    start: 2.0,
                    span: 8.0
                }
            );
        });
        root.update(cx, |root, _| {
            let other = root.project.clips[1].id.clone();
            root.select_project_clip(&other);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let start = point(bounds.left() + bounds.size.width * 0.375 - px(3.0), y);
        let end = point(start.x - bounds.size.width * 0.125, y);
        drag(cx, start, end);
        root.read_with(cx, |root, _| {
            assert_eq!(root.file_queue.selected_file_id(), Some(id.as_str()));
            let trim_end = root
                .file_queue
                .file_by_id(&id)
                .unwrap()
                .config
                .end_time
                .as_deref()
                .map_or(0.0, parse_time_to_seconds);
            assert!((trim_end - 3.0).abs() < 0.01, "trim end was {trim_end}");
            assert_eq!(
                root.project_timeline_view(),
                TimelineView {
                    start: 2.0,
                    span: 8.0
                }
            );
        });

        // Each gesture is one undo step.
        root.update(cx, |root, _| {
            assert!(root.undo_timeline_edit());
            assert!(root.undo_timeline_edit());
            assert_eq!(root.project.clips[0].offset_millis, 0);
        });
    }

    #[test]
    fn active_clip_wins_when_minimum_width_trim_handles_overlap() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                assert!(root.add_library_clip_on_track("source", 0, 0));
                let left = root.project.clips[0].id.clone();
                assert!(root.timeline_editor().settings(&left, |config| {
                    config.end_time = Some(format_time(0.06));
                    true
                }));
                assert!(root.add_library_clip_on_track("source", 60, 0));
                assert!(root.select_project_clip(&left));
                root.preview_ui.project_timeline_view = Some(TimelineView::fit(60.0));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let y = lane_center(cx, "project-lane-V1");
        let start = point(bounds.left() + px(6.0), y);
        drag(cx, start, point(start.x + bounds.size.width / 60.0, y));
        root.read_with(cx, |root, _| {
            let left = &root.project.clips[0].id;
            let right = &root.project.clips[1].id;
            assert_eq!(root.file_queue.selected_file_id(), Some(left.as_str()));
            let end = root
                .file_queue
                .file_by_id(left)
                .unwrap()
                .config
                .end_time
                .as_deref();
            assert!((end.map_or(0.0, parse_time_to_seconds) - 1.06).abs() < 0.002);
            assert!(
                root.file_queue
                    .file_by_id(right)
                    .unwrap()
                    .config
                    .start_time
                    .is_none()
            );
        });
    }

    #[test]
    fn dragging_the_shared_handle_rolls_both_clips_in_one_undo_step() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = crate::app::project::tests::project();
                assert!(root.add_library_clip_on_track("source", 0, 0));
                let left = root.project.clips[0].id.clone();
                assert!(root.timeline_editor().settings(&left, |config| {
                    config.end_time = Some(format_time(5.0));
                    true
                }));
                assert!(root.add_library_clip_on_track("source", 5_000, 0));
                let right = root.project.clips[1].id.clone();
                assert!(root.timeline_editor().settings(&right, |config| {
                    config.start_time = Some(format_time(2.0));
                    true
                }));
                root.preview_ui.project_timeline_view = Some(TimelineView::fit(20.0));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let lane = cx.debug_bounds("project-lane-V1").unwrap();
        let start = point(bounds.left() + bounds.size.width * 0.25, lane.center().y);
        drag(
            cx,
            start,
            point(start.x + bounds.size.width * 0.05, start.y),
        );
        root.update(cx, |root, _| {
            let sources = root.project_sources();
            assert_eq!(sources[1].offset_millis, 6_000);
            assert_eq!(sources[0].config.end_time.as_deref(), Some("00:00:06.000"));
            assert_eq!(
                sources[1].config.start_time.as_deref(),
                Some("00:00:03.000")
            );
            assert!((root.project_duration() - 13.0).abs() < f64::EPSILON);
            assert!(root.undo_timeline_edit());
            let sources = root.project_sources();
            assert_eq!(sources[1].offset_millis, 5_000);
            assert_eq!(sources[0].config.end_time.as_deref(), Some("00:00:05.000"));
            assert_eq!(
                sources[1].config.start_time.as_deref(),
                Some("00:00:02.000")
            );
        });
    }

    fn drag(cx: &mut gpui::VisualTestContext, start: Point<Pixels>, end: Point<Pixels>) {
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            point(start.x + px(8.0), start.y),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    }

    #[test]
    fn dragging_a_clip_shows_smart_guides_at_snapped_edges_until_release() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let view = root.read_with(cx, |root, _| root.project_timeline_view());
        // The V2 clip spans 4–6 s and the A2 clip starts at 1 s.
        let (id, track) = root.read_with(cx, |root, _| {
            let clip = &root.project.clips[1];
            (clip.id.clone(), clip.track)
        });
        assert_eq!(track, 2);
        let x = |time: f64| {
            bounds.left()
                + bounds.size.width * crate::numeric::f64_to_f32((time - view.start) / view.span)
        };
        let y = lane_center(cx, "project-lane-V2");
        let start = point(x(5.0), y);
        let grabbed = point(start.x + px(8.0), y);
        // Three pixels short of moving the start edge onto 1 s, inside the snap distance.
        let end = point(grabbed.x + x(1.0) - x(4.0) + px(3.0), y);
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(grabbed, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        root.update(cx, |root, cx| {
            let clip = root
                .project
                .clips
                .iter()
                .find(|clip| clip.id == id)
                .unwrap();
            assert_eq!(clip.offset_millis, 1_000);
            assert_eq!(
                root.project_render_state(cx).unwrap().timeline.guides,
                [1.0]
            );
        });

        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        root.update(cx, |root, cx| {
            assert!(root.preview_ui.timeline_guides.is_empty());
            assert!(
                root.project_render_state(cx)
                    .unwrap()
                    .timeline
                    .guides
                    .is_empty()
            );
        });
    }

    #[test]
    fn main_track_clips_snap_to_overlay_edges_when_snap_keeps_gaps() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                root.toggle_timeline_snap();
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let view = root.read_with(cx, |root, _| root.project_timeline_view());
        // The V1 clip spans 0–4 s and the V2 clip 4–6 s.
        let id = root.read_with(cx, |root, _| {
            assert!(root.preview_ui.timeline_smart_guides && !root.preview_ui.timeline_snap);
            root.project.clips[0].id.clone()
        });
        let x = |time: f64| {
            bounds.left()
                + bounds.size.width * crate::numeric::f64_to_f32((time - view.start) / view.span)
        };
        let y = lane_center(cx, "project-lane-V1");
        let start = point(x(2.0), y);
        let grabbed = point(start.x + px(8.0), y);
        // Three pixels short of moving the start edge onto the V2 clip's end at 6 s.
        let end = point(grabbed.x + x(6.0) - x(0.0) - px(3.0), y);
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(grabbed, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        root.update(cx, |root, cx| {
            let clip = root
                .project
                .clips
                .iter()
                .find(|clip| clip.id == id)
                .unwrap();
            assert_eq!((clip.track, clip.offset_millis), (0, 6_000));
            assert_eq!(
                root.project_render_state(cx).unwrap().timeline.guides,
                [6.0]
            );
        });
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());

        // Without smart guides the same drag neither snaps nor shows guides.
        root.update(cx, |root, _| {
            assert!(root.undo_timeline_edit());
            root.toggle_timeline_smart_guides();
        });
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(grabbed, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        root.update(cx, |root, cx| {
            let clip = root
                .project
                .clips
                .iter()
                .find(|clip| clip.id == id)
                .unwrap();
            assert!(clip.offset_millis < 6_000, "offset {}", clip.offset_millis);
            assert!(
                root.project_render_state(cx)
                    .unwrap()
                    .timeline
                    .guides
                    .is_empty()
            );
        });
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    }

    #[test]
    fn dragging_a_clip_onto_another_video_lane_moves_it_there() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let x = bounds.left() + bounds.size.width * 0.1;
        let (v1, v2, a1) = (
            lane_center(cx, "project-lane-V1"),
            lane_center(cx, "project-lane-V2"),
            lane_center(cx, "project-lane-A1"),
        );
        assert!(v2 < v1 && v1 < a1, "V2 sits above V1, audio below");
        drag(cx, point(x, v1), point(x, v2));
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips[0].track, 2);
        });
        // Audio lanes don't take video clips.
        cx.update(|window, cx| window.draw(cx).clear());
        let (v2, a1) = (
            lane_center(cx, "project-lane-V2"),
            lane_center(cx, "project-lane-A1"),
        );
        drag(cx, point(x, v2), point(x, a1));
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips[0].track, 2);
        });
    }

    #[test]
    fn wheel_pinch_and_pan_preserve_output_and_seek_visible_time() {
        let mut app = TestAppContext::single();
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                *root.preview_ui.playback.test_clock_mut() =
                    preview_playback_state(PreviewMediaKind::Video, 8.0, None, None);
                root
            });
            TimelineTestView {
                root,
                focus: cx.focus_handle(),
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        let bounds = root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
        let original = root.read_with(cx, |root, _| {
            root.project
                .clips
                .iter()
                .map(|clip| clip.offset_millis)
                .collect::<Vec<_>>()
        });
        let output = root.read_with(cx, |root, _| root.project_config().unwrap().end_time);
        let duration = root.read_with(cx, |root, _| root.project_duration());
        let initial_view = TimelineView {
            start: 1.0,
            span: duration,
        };
        root.update(cx, |root, _| {
            root.preview_ui.project_timeline_view = Some(initial_view);
            let _ = root
                .preview_ui
                .playback
                .test_clock_mut()
                .seek_once_to_percent(0.5);
        });
        let position = bounds.center();
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Lines(point(0.0, 1.0)),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            ..ScrollWheelEvent::default()
        });
        let wheel_view = root.read_with(cx, |root, _| root.project_timeline_view());
        assert!(wheel_view.span < duration);
        assert!((wheel_view.time(f64::from(initial_view.fraction(4.0))) - 4.0).abs() < 1e-6);
        let axis_time = wheel_view.time(0.75);
        root.update(cx, |root, _| {
            root.preview_ui.preview_axis_enabled = true;
            root.preview_ui.playback.hover = Some(axis_time);
        });
        cx.simulate_event(PinchEvent {
            position,
            delta: 1.0,
            ..PinchEvent::default()
        });
        let pinch_view = root.read_with(cx, |root, _| root.project_timeline_view());
        assert!((pinch_view.span - wheel_view.span / 2.0).abs() < 0.001);
        assert!((pinch_view.time(0.75) - axis_time).abs() < 1e-6);
        cx.simulate_click(position, Modifiers::default());
        root.read_with(cx, |root, _| {
            assert!(
                (root.displayed_project_time() - pinch_view.time(0.5)).abs() < 0.01,
                "actual {}, expected {}, bounds {:?}",
                root.displayed_project_time(),
                pinch_view.time(0.5),
                root.preview_ui.timeline_track_bounds
            );
            assert!((root.project_duration() - (duration)).abs() < f64::EPSILON);
            assert_eq!(root.project_config().unwrap().end_time, output);
            assert_eq!(
                root.project
                    .clips
                    .iter()
                    .map(|clip| clip.offset_millis)
                    .collect::<Vec<_>>(),
                original
            );
        });
        cx.simulate_event(ScrollWheelEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(point(px(-100.0), px(0.0))),
            ..ScrollWheelEvent::default()
        });
        let panned_view = root.read_with(cx, |root, _| root.project_timeline_view());
        assert!(panned_view.start > pinch_view.start);
        assert!((panned_view.span - (pinch_view.span)).abs() < f64::EPSILON);
        root.update(cx, |root, _| {
            let id = root.project.clips[0].id.clone();
            // Packing this lone primary clip returns it to its original position.
            assert!(!root.move_project_clip(&id, 20_000));
            assert_eq!(root.project_timeline_view(), panned_view);
        });
    }
}

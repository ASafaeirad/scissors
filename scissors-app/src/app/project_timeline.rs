//! The project timeline selects and moves instances, never library sources.
//!
//! Layout: a toolbar, then a fixed header column beside a ruler and one lane per track. The
//! ruler and lanes share a width, so a project time maps to the same x in each.
use super::hotkeys::PREVIEW_SEEK_FOCUS_ID;
use super::m3::{self, M3Text};
use super::project::ClipPlacement;
use super::project_playhead::PlayheadChange;
use super::project_tracks::{TrackKind, TrackToggle, Tracks};
use super::timeline_edit::{
    EditGesture, GestureTime, RollBoundary, TimelineEdit, clip_extent, smart_guides,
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

    pub(super) const fn fit(duration: f64) -> Self {
        Self {
            start: 0.0,
            span: duration.max(1.0),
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
        if self.preview_ui.preview_axis_time == Some(time) {
            return;
        }
        self.preview_ui.preview_axis_time = Some(time);
        self.preview_ui
            .transport
            .scrub
            .begin_hover(self.preview_ui.playback.current_time());
        self.queue_trim_preview_seek(time, Some(cx));
        cx.notify();
    }

    fn clear_preview_axis(&mut self, cx: &mut Context<Self>) {
        if self.preview_ui.preview_axis_time.take().is_some() {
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
        let anchor = self
            .preview_ui
            .preview_axis_time
            .unwrap_or_else(|| self.preview_ui.playback.current_time());
        self.zoom_project_timeline(factor, Some(anchor));
    }

    /// Keep the current zoom and pan only when the playhead is outside the view.
    pub(super) fn reveal_project_playhead(&mut self) {
        let time = self.preview_ui.playback.current_time();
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
        self.seek_project_percent(
            time / self.preview_ui.playback.duration().max(f64::EPSILON),
            trigger,
            Some(cx),
        )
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

    fn toggle_timeline_menu(
        &mut self,
        target: MenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .preview_ui
            .timeline_menu
            .as_ref()
            .is_some_and(|menu| menu.target == target)
        {
            self.preview_ui.timeline_menu = None;
            return;
        }
        let count = match target {
            MenuTarget::AddTrack => 2,
            MenuTarget::Track(_) => 1,
        };
        let focuses: Vec<_> = (0..count).map(|_| cx.focus_handle()).collect();
        focuses[0].focus(window, cx);
        self.preview_ui.timeline_menu = Some(TimelineMenu { target, focuses });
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
/// Unlabeled ticks between two labeled ones, plus one.
const MINOR_TICK_DIVISIONS: u32 = 5;

/// The smallest step whose labeled ticks are far enough apart to read.
fn major_tick_step(span: f64, width: f32) -> f64 {
    let min_step = span * f64::from(MIN_MAJOR_TICK_DISTANCE) / f64::from(width.max(1.0));
    TICK_STEPS
        .into_iter()
        .find(|step| *step >= min_step)
        .unwrap_or(TICK_STEPS[TICK_STEPS.len() - 1])
}

/// Times of the ticks inside `view`, each with whether it is labeled.
fn ruler_ticks(view: TimelineView, step: f64) -> Vec<(f64, bool)> {
    let minor = step / f64::from(MINOR_TICK_DIVISIONS);
    let end = view.start + view.span;
    let mut ticks = Vec::new();
    let mut index = (view.start / minor).ceil();
    loop {
        let time = index * minor;
        if time > minor.mul_add(1e-6, end) {
            break;
        }
        let major = (index / f64::from(MINOR_TICK_DIVISIONS)).fract().abs() < 1e-6;
        ticks.push((time, major));
        index += 1.0;
    }
    ticks
}

fn tenths(seconds: f64) -> (u64, u64) {
    let tenths = crate::numeric::rounded_f64_to_u64(seconds.max(0.0) * 10.0);
    (tenths / 10, tenths % 10)
}

fn clock(whole: u64) -> String {
    format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
}

/// `H:MM:SS.d`, as in the toolbar and status line.
fn format_timecode(seconds: f64) -> String {
    let (whole, tenth) = tenths(seconds);
    format!("{}.{tenth}", clock(whole))
}

/// Ruler labels drop the tenths unless ticks are closer than a second.
fn format_ruler_time(seconds: f64, step: f64) -> String {
    if step < 1.0 {
        format_timecode(seconds)
    } else {
        clock(crate::numeric::rounded_f64_to_u64(seconds.max(0.0)))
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MenuTarget {
    AddTrack,
    Track(usize),
}

#[derive(Clone)]
pub(super) struct TimelineMenu {
    pub(super) target: MenuTarget,
    pub(super) focuses: Vec<FocusHandle>,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "The timeline renders from independent editing, history, and playback flags."
)]
pub(super) struct ProjectTimelineState {
    pub(super) scheme: material::ColorScheme,
    pub(super) cleanup: cleanup::View,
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
    pub(super) can_undo: bool,
    pub(super) can_redo: bool,
    pub(super) menu: Option<TimelineMenu>,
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
const HEADER_WIDTH: f32 = 208.0;
const RULER_HEIGHT: f32 = 28.0;
const TIMELINE_ROW_GAP: f32 = 8.0;
const VIDEO_LANE_HEIGHT: f32 = 90.0;
const AUDIO_LANE_HEIGHT: f32 = 48.0;
const LANE_GAP: f32 = 4.0;
/// Clips sit this far inside their lane.
pub(super) const CLIP_INSET: f32 = 3.0;
const CLIP_HEADER_HEIGHT: f32 = 18.0;
const CLIP_CORNER_RADIUS: f32 = shape::CORNER_MEDIUM;
// GPUI caps the radius at half the height of the painted header.
const VIDEO_CLIP_HEADER_HEIGHT: f32 = 2.0 * CLIP_CORNER_RADIUS;
/// Video clips end with a waveform band for the audio they export.
const VIDEO_WAVEFORM_HEIGHT: f32 = 32.0;
/// Audio clips fill the space under their header with the waveform.
const AUDIO_WAVEFORM_HEIGHT: f32 = AUDIO_LANE_HEIGHT - CLIP_HEADER_HEIGHT - 2.0 * CLIP_INSET;
pub(super) const TRIM_HANDLE_WIDTH: f32 = 12.0;
const TRIM_RAIL_WIDTH: f32 = 5.0;
const ROLL_HANDLE_WIDTH: f32 = 6.0;
const TRIM_RAIL_INSET: f32 = ROLL_HANDLE_WIDTH / (2.0 * TRIM_HANDLE_WIDTH);
/// Room beside the scrollbar for each scroll arrow. The ruler and lanes leave the same room
/// on their right, so all three share their left edge and width.
const SCROLL_ARROW_WIDTH: f32 = 20.0;
/// Opacity of clips on hidden tracks.
const HIDDEN_CLIP_OPACITY: f32 = 0.38;

const fn lane_height(kind: TrackKind) -> f32 {
    match kind {
        TrackKind::Video => VIDEO_LANE_HEIGHT,
        TrackKind::Audio => AUDIO_LANE_HEIGHT,
    }
}

pub(super) fn project_timeline(
    state: &ProjectTimelineState,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let order = state.tracks.display_order();
    m3::m3_surface(scheme.surface_container_low, shape::CORNER_EXTRA_LARGE)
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
        .p(theme::ui_rem(16.0))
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
                let gap = theme::ui_rem(TIMELINE_ROW_GAP).to_pixels(window.rem_size());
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
                .flex()
                .items_end()
                .pr(theme::ui_rem(SCROLL_ARROW_WIDTH))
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
                .pr(theme::ui_rem(SCROLL_ARROW_WIDTH))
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
        .child(scrollbar(state, cx))
        .child(status_line(state))
}

#[expect(
    clippy::too_many_lines,
    reason = "The toolbar lays out history, edit, snap, and zoom controls."
)]
fn toolbar(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let fit_span = state.duration.max(1.0);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme::ui_rem(8.0))
        .child(
            m3::IconButton::new("timeline-undo", Symbol::Undo, "Undo")
                .size(m3::IconButtonSize::ExtraSmall)
                .enabled(state.enabled && state.can_undo)
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    if root.undo_timeline_edit() {
                        cx.notify();
                    }
                })),
        )
        .child(
            m3::IconButton::new("timeline-redo", Symbol::Redo, "Redo")
                .size(m3::IconButtonSize::ExtraSmall)
                .enabled(state.enabled && state.can_redo)
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    if root.redo_timeline_edit() {
                        cx.notify();
                    }
                })),
        )
        .child(
            m3::IconButton::new("timeline-split", Symbol::ContentCut, "Split at playhead")
                .variant(m3::IconButtonVariant::Tonal)
                .size(m3::IconButtonSize::ExtraSmall)
                .enabled(state.can_split())
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    if root.split_project_clip_at_playhead() {
                        cx.notify();
                    }
                })),
        )
        .child(
            m3::IconButton::new(
                "timeline-cut-to-beginning",
                Symbol::FirstPage,
                "Cut to beginning",
            )
            .size(m3::IconButtonSize::ExtraSmall)
            .enabled(state.can_cut_track())
            .build(scheme, window, cx)
            .on_click(cx.listener(|root, _, _, cx| {
                if root.cut_project_track_at_playhead(true) {
                    cx.notify();
                }
            })),
        )
        .child(
            m3::IconButton::new("timeline-cut-to-end", Symbol::LastPage, "Cut to end")
                .size(m3::IconButtonSize::ExtraSmall)
                .enabled(state.can_cut_track())
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    if root.cut_project_track_at_playhead(false) {
                        cx.notify();
                    }
                })),
        )
        .child(
            m3::IconButton::new("timeline-delete", Symbol::Delete, "Delete selected clips")
                .size(m3::IconButtonSize::ExtraSmall)
                .enabled(state.can_delete())
                .build(scheme, window, cx)
                .debug_selector(|| "timeline-delete".into())
                .on_click(cx.listener(|root, _, window, cx| {
                    if root.remove_selected_project_clips(window, cx) {
                        cx.notify();
                    }
                })),
        )
        // A review on the timeline replaces the way into the full screen with its toggle.
        .child(cleanup::toolbar_chip(state, window, cx).unwrap_or_else(|| {
            m3::Button::new(
                "timeline-cleanup",
                "Clean up speech",
                m3::ButtonVariant::Tonal,
            )
            .icon(Symbol::GraphicEq)
            .size(m3::ButtonSize::ExtraSmall)
            .enabled(
                state.enabled
                    && state
                        .clips
                        .iter()
                        .any(|(clip, _)| clip.track == state.tracks.primary()),
            )
            .build(scheme, window, cx)
            .debug_selector(|| "timeline-cleanup".to_string())
            .on_click(cx.listener(|root, _, _, cx| {
                root.open_cleanup(cx);
                cx.notify();
            }))
        }))
        .child(
            m3::Chip::new("preview-axis-toggle", "Preview axis", m3::ChipKind::Filter)
                .selected(state.preview_axis_enabled)
                .enabled(state.enabled)
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    root.toggle_preview_axis(cx);
                    cx.notify();
                })),
        )
        .child(
            m3::Chip::new("timeline-snap", "Snap", m3::ChipKind::Filter)
                .selected(state.snap)
                .enabled(state.enabled)
                .build(scheme, window, cx)
                .on_click(cx.listener(|root, _, _, cx| {
                    root.toggle_timeline_snap();
                    cx.notify();
                })),
        )
        .child(
            m3::Chip::new(
                "timeline-smart-guides",
                "Smart guides",
                m3::ChipKind::Filter,
            )
            .selected(state.smart_guides)
            .enabled(state.enabled)
            .build(scheme, window, cx)
            .on_click(cx.listener(|root, _, _, cx| {
                root.toggle_timeline_smart_guides();
                cx.notify();
            })),
        )
        // Zoom controls keep to the right, and wrap below on narrow panels.
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_end()
                .gap(theme::ui_rem(4.0))
                .child(
                    m3::IconButton::new("timeline-zoom-out", Symbol::ZoomOut, "Zoom out timeline")
                        .size(m3::IconButtonSize::ExtraSmall)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.zoom_project_timeline(0.8, None);
                            cx.notify();
                        })),
                )
                .child(zoom_slider(state, fit_span, cx))
                .child(
                    m3::IconButton::new("timeline-zoom-in", Symbol::ZoomIn, "Zoom in timeline")
                        .size(m3::IconButtonSize::ExtraSmall)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.zoom_project_timeline(1.25, None);
                            cx.notify();
                        })),
                )
                .child(
                    m3::Button::new("timeline-fit", "Fit", m3::ButtonVariant::Text)
                        .icon(Symbol::FitScreen)
                        .size(m3::ButtonSize::ExtraSmall)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.set_project_timeline_zoom(TimelineView::fit(
                                root.project_duration(),
                            ));
                            cx.notify();
                        })),
                ),
        )
}

fn zoom_slider(
    state: &ProjectTimelineState,
    fit_span: f64,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let fraction = zoom_fraction(state.view.span, fit_span);
    let step = |delta: f64| {
        move |root: &mut ScissorsRoot,
              _: &gpui::KeyDownEvent,
              _: &mut Window,
              cx: &mut Context<ScissorsRoot>| {
            let span = span_from_zoom_fraction(fraction + delta, fit_span);
            let mut view = root.project_timeline_view();
            view.span = span;
            root.set_project_timeline_zoom(view);
            cx.stop_propagation();
            cx.notify();
        }
    };
    let (decrease, increase) = (step(-0.1), step(0.1));
    m3::Slider::new("timeline-zoom", "Timeline zoom", fraction, 0.0, 1.0)
        .value_text(format!("{:.0}%", fraction * 100.0))
        .build(&state.scheme)
        .flex_none()
        .w(theme::ui_rem(128.0))
        .on_key_down(
            cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "left" | "down" => decrease(root, event, window, cx),
                    "right" | "up" => increase(root, event, window, cx),
                    _ => {}
                }
            }),
        )
        .on_drag(ZoomDrag { fit_span }, |_, _, _, cx| {
            cx.new(|_| MediaDragPreview)
        })
        .on_drag_move(cx.listener(|root, event: &DragMoveEvent<ZoomDrag>, _, cx| {
            let fit_span = event.drag(cx).fit_span;
            let fraction = timeline_slider_percent_from_bounds(event.event.position, event.bounds);
            let mut view = root.project_timeline_view();
            view.span = span_from_zoom_fraction(fraction, fit_span);
            root.set_project_timeline_zoom(view);
            cx.notify();
        }))
}

fn timeline_menu(
    state: &ProjectTimelineState,
    target: MenuTarget,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let menu = state.menu.as_ref().filter(|menu| menu.target == target)?;
    let items = match target {
        MenuTarget::AddTrack => vec![
            m3::MenuItem::new("Video track", Symbol::Movie).enabled(state.enabled),
            m3::MenuItem::new("Audio track", Symbol::MusicNote).enabled(state.enabled),
        ],
        MenuTarget::Track(index) => {
            let track = state.tracks[index];
            vec![
                m3::MenuItem::new("Delete track", Symbol::Delete)
                    .enabled(state.enabled && !track.locked && state.tracks.count(track.kind) > 1),
            ]
        }
    };
    let items = items
        .into_iter()
        .zip(&menu.focuses)
        .map(|(item, focus)| item.focus(focus))
        .collect();
    let id = match target {
        MenuTarget::AddTrack => "timeline-add-track-menu".to_string(),
        MenuTarget::Track(index) => format!("timeline-track-menu-{index}"),
    };
    let menu = m3::Menu::new(id, items)
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            root.preview_ui.timeline_menu = None;
            match target {
                MenuTarget::AddTrack => {
                    root.add_project_track(if *index == 0 {
                        TrackKind::Video
                    } else {
                        TrackKind::Audio
                    });
                }
                MenuTarget::Track(track) => {
                    root.remove_project_track(track);
                }
            }
            cx.notify();
        }))
        .build(&state.scheme, window, cx)
        .shadow(m3::elevation_shadows(
            material::Elevation::Level2,
            &state.scheme,
        ))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down_out(cx.listener(|root, _, _, cx| {
            root.preview_ui.timeline_menu = None;
            cx.notify();
        }))
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, _, cx| {
            if matches!(event.keystroke.key.as_str(), "escape" | "tab") {
                cx.stop_propagation();
                root.preview_ui.timeline_menu = None;
                cx.notify();
            }
        }));
    // A zero-size anchor keeps the menu out of the trigger's layout.
    Some(
        div()
            .absolute()
            .size_0()
            .left_0()
            .top(theme::ui_rem(36.0))
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopLeft)
                        .snap_to_window()
                        .child(menu),
                )
                .with_priority(20),
            ),
    )
}

fn add_track_button(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    div()
        .relative()
        .child(
            m3::Button::new("timeline-add-track", "Add track", m3::ButtonVariant::Text)
                .icon(Symbol::Add)
                .size(m3::ButtonSize::ExtraSmall)
                .enabled(state.enabled)
                .build(&state.scheme, window, cx)
                .on_click(cx.listener(|root, _, window, cx| {
                    root.toggle_timeline_menu(MenuTarget::AddTrack, window, cx);
                    cx.notify();
                })),
        )
        .children(timeline_menu(state, MenuTarget::AddTrack, window, cx))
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
            .w(theme::ui_rem(1.0))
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

fn ruler(state: &ProjectTimelineState, cx: &Context<ScissorsRoot>) -> gpui::Stateful<gpui::Div> {
    let scheme = &state.scheme;
    let view = state.view;
    let step = major_tick_step(view.span, state.ruler_width.unwrap_or(800.0));
    div()
        .id("project-ruler")
        .focusable()
        .tab_stop(true)
        .role(gpui::Role::Slider)
        .aria_label("Project playhead")
        .aria_numeric_value(state.current)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(state.duration.max(1.0))
        .aria_value(format_timecode(state.current))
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
        .overflow_hidden()
        .cursor_pointer()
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
        .children(ruler_ticks(view, step).into_iter().map(|(time, major)| {
            div()
                .absolute()
                .left(relative(view.fraction(time)))
                .bottom_0()
                .h(theme::ui_rem(if major { 12.0 } else { 5.0 }))
                .border_l_1()
                .border_color(color(if major {
                    scheme.outline
                } else {
                    scheme.outline_variant
                }))
                .when(major, |tick| {
                    tick.child(
                        div()
                            .absolute()
                            .bottom(theme::ui_rem(2.0))
                            .left(theme::ui_rem(3.0))
                            .whitespace_nowrap()
                            .m3_type(typography::LABEL_SMALL)
                            .text_color(color(scheme.on_surface_variant))
                            .child(format_ruler_time(time, step)),
                    )
                })
        }))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(view.fraction(state.current)))
                .w(theme::ui_rem(2.0))
                .ml(theme::ui_rem(-1.0))
                .bg(color(scheme.primary))
                .child(
                    div()
                        .absolute()
                        .top(theme::ui_rem(4.0))
                        .left(theme::ui_rem(-5.0))
                        .w(theme::ui_rem(12.0))
                        .h(theme::ui_rem(16.0))
                        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
                        .bg(color(scheme.primary)),
                ),
        )
        .children(preview_axis_line(state))
}

/// What a track is for, under its label: the primary video track carries the main
/// picture and the others layer over it.
const fn track_role(kind: TrackKind, primary: bool) -> &'static str {
    match (kind, primary) {
        (TrackKind::Video, true) => "Main video",
        (TrackKind::Video, false) => "Overlay",
        (TrackKind::Audio, _) => "Audio",
    }
}

fn track_header(
    state: &ProjectTimelineState,
    index: usize,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let track = state.tracks[index];
    let name = state.tracks.name(index);
    let mut toggle = |id: &str, symbol: Symbol, label: String, value: TrackToggle| {
        m3::IconButton::new(format!("track-{id}-{index}"), symbol, label)
            .size(m3::IconButtonSize::ExtraSmall)
            .enabled(state.enabled)
            .build(scheme, window, cx)
            .on_click(cx.listener(move |root, _, _, cx| {
                if root.toggle_project_track(index, value) {
                    cx.notify();
                }
            }))
    };
    let visibility = (track.kind == TrackKind::Video).then(|| {
        toggle(
            "visibility",
            if track.hidden {
                Symbol::VisibilityOff
            } else {
                Symbol::Visibility
            },
            format!("{} {name}", if track.hidden { "Show" } else { "Hide" }),
            TrackToggle::Hidden,
        )
    });
    let mute = toggle(
        "mute",
        if track.muted {
            Symbol::VolumeOff
        } else {
            Symbol::VolumeUp
        },
        format!("{} {name}", if track.muted { "Unmute" } else { "Mute" }),
        TrackToggle::Muted,
    );
    let lock = toggle(
        "lock",
        if track.locked {
            Symbol::Lock
        } else {
            Symbol::LockOpen
        },
        format!("{} {name}", if track.locked { "Unlock" } else { "Lock" }),
        TrackToggle::Locked,
    );
    let more = m3::IconButton::new(
        format!("track-more-{index}"),
        Symbol::MoreVert,
        format!("{name} options"),
    )
    .size(m3::IconButtonSize::ExtraSmall)
    .enabled(state.enabled)
    .build(scheme, window, cx)
    .on_click(cx.listener(move |root, _, window, cx| {
        root.toggle_timeline_menu(MenuTarget::Track(index), window, cx);
        cx.notify();
    }));
    div()
        .h(theme::ui_rem(lane_height(track.kind)))
        .flex()
        .items_center()
        .pl(theme::ui_rem(12.0))
        .gap(theme::ui_rem(8.0))
        .pr(theme::ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .m3_type(typography::TITLE_SMALL)
                        .text_color(color(scheme.on_surface))
                        .child(state.tracks.label(index)),
                )
                .child(
                    div()
                        .truncate()
                        .m3_type(typography::BODY_SMALL)
                        .text_color(color(scheme.on_surface_variant))
                        .child(track_role(track.kind, index == state.tracks.primary())),
                ),
        )
        .children(visibility)
        .child(mute)
        .child(lock)
        .child(div().relative().child(more).children(timeline_menu(
            state,
            MenuTarget::Track(index),
            window,
            cx,
        )))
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
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .w(theme::ui_rem(2.0))
                .ml(theme::ui_rem(-1.0))
                .left(relative(state.view.fraction(state.current)))
                .bg(color(state.scheme.primary)),
        )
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
    let highlight = scheme.surface_container_high;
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
        .h(theme::ui_rem(lane_height(track.kind)))
        .flex_none()
        .relative()
        .overflow_hidden()
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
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
}

#[expect(
    clippy::too_many_lines,
    reason = "A clip composes its header, filmstrip, waveform, and independent trim handles."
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
    let track = state.tracks[placement.track];
    let selected = state.selection.contains(&placement.id);
    let enabled = state.enabled && !track.locked;
    let id = placement.id.clone();
    let (start, length) = clip_extent(source);
    let video = placement.kind == SourceKind::Video;
    let header_height = if video {
        VIDEO_CLIP_HEADER_HEIGHT
    } else {
        CLIP_HEADER_HEIGHT
    };
    let (container, on_container) = match placement.kind {
        SourceKind::Audio => (scheme.tertiary_container, scheme.on_tertiary_container),
        SourceKind::Video | SourceKind::Image => {
            (scheme.primary_container, scheme.on_primary_container)
        }
    };
    let rail_color = if selected {
        color(scheme.outline)
    } else {
        let lighter = if scheme.is_dark() {
            on_container
        } else {
            scheme.surface_container_lowest
        };
        mix_color(container, lighter, 0.30)
    };
    let symbol = match placement.kind {
        SourceKind::Audio => Symbol::MusicNote,
        SourceKind::Image => Symbol::Image,
        SourceKind::Video => Symbol::Movie,
    };
    let source_name = file.name.clone();
    let source_duration = std::time::Duration::from_millis(source.duration_millis).as_secs_f64();
    let filmstrip = video
        .then(|| super::filmstrip::request(&source.path, source_duration, cx))
        .flatten();
    // Audio sources fall back to their first stream. A video shows the audio it exports,
    // so one without a selected track has no waveform band.
    let waveform_stream = match placement.kind {
        SourceKind::Audio => Some(source.config.selected_audio_tracks.first().copied()),
        SourceKind::Video => source
            .config
            .selected_audio_tracks
            .first()
            .copied()
            .map(Some),
        SourceKind::Image => None,
    };
    let waveform = waveform_stream
        .and_then(|stream| super::waveform::request(&source.path, stream, source_duration, cx));
    let trim_start = source
        .config
        .start_time
        .as_deref()
        .and_then(scissors_core::utils::parse_time)
        .unwrap_or(0.0);
    let ranges = scissors_core::clip_time::retained_ranges(source);
    let waveform_height = if video {
        VIDEO_WAVEFORM_HEIGHT
    } else {
        AUDIO_WAVEFORM_HEIGHT
    };
    let grab = Rc::new(Cell::new(px(0.0)));
    let debug_id = id.clone();
    let corner = theme::ui_rem(CLIP_CORNER_RADIUS);

    div()
        .id(format!("project-clip-{id}"))
        .debug_selector(move || format!("project-clip-{debug_id}"))
        .absolute()
        .top(theme::ui_rem(CLIP_INSET))
        .bottom(theme::ui_rem(CLIP_INSET))
        .left(relative(view.fraction(start)))
        .w(relative(crate::numeric::f64_to_f32(length / view.span)))
        .min_w(theme::ui_rem(8.0))
        .rounded(corner)
        .overflow_hidden()
        .bg(color(if video {
            scheme.surface_container_highest
        } else {
            container
        }))
        .when(track.hidden, |clip| clip.opacity(HIDDEN_CLIP_OPACITY))
        .text_color(color(on_container))
        .role(gpui::Role::Button)
        .aria_label(format!("Select {source_name} clip"))
        .aria_selected(selected)
        .focusable()
        .tab_stop(true)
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
            move |root, event: &gpui::ClickEvent, _, cx| match event {
                gpui::ClickEvent::Mouse(event) => {
                    let modifiers = event.down.modifiers;
                    if modifiers.shift || modifiers.control || modifiers.secondary() {
                        cx.stop_propagation();
                    }
                }
                gpui::ClickEvent::Keyboard(_) => {
                    if root.select_project_clip(&id) {
                        cx.notify();
                    }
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
        .when_some(filmstrip, |clip, filmstrip| {
            clip.child(
                super::filmstrip::element(filmstrip, ranges.clone())
                    .top(theme::ui_rem(header_height))
                    // GPUI clips children to a rectangle. Keep thumbnails above the
                    // rounded bottom when there is no waveform band below them.
                    .bottom(if waveform_stream.is_some() {
                        theme::ui_rem(VIDEO_WAVEFORM_HEIGHT)
                    } else {
                        corner
                    }),
            )
        })
        .when(video && waveform_stream.is_some(), |clip| {
            clip.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(theme::ui_rem(VIDEO_WAVEFORM_HEIGHT))
                    .rounded_b(corner)
                    .bg(color(container)),
            )
        })
        .when_some(waveform, |clip, waveform| {
            clip.child(
                super::waveform::element(waveform, ranges, color(on_container))
                    .bottom(corner)
                    .h(theme::ui_rem(waveform_height - CLIP_CORNER_RADIUS)),
            )
        })
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(theme::ui_rem(header_height))
                .px(theme::ui_rem(6.0))
                .flex()
                .items_center()
                .gap(theme::ui_rem(4.0))
                .overflow_hidden()
                .when(video, |header| {
                    header.rounded_t(corner).bg(color(container))
                })
                .m3_type(typography::LABEL_SMALL)
                .child(m3::m3_icon(symbol, false, 12.0, color(on_container)))
                .child(div().flex_none().truncate().child(source_name))
                .child(
                    div()
                        .flex_none()
                        .opacity(0.72)
                        .child(format_timecode(length)),
                ),
        )
        // Draw the outline over the media at every clip boundary.
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(corner)
                .when(selected, |outline| {
                    outline.border_2().border_color(color(scheme.primary))
                })
                .when(!selected, |outline| {
                    outline
                        .border_1()
                        .border_color(color(scheme.outline_variant))
                }),
        )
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
                .bottom_0()
                .w(theme::ui_rem(TRIM_HANDLE_WIDTH))
                .max_w(relative(0.5))
                .when(leading, gpui::Styled::left_0)
                .when(!leading, gpui::Styled::right_0)
                .child(
                    trim_rail(&handle_id, scheme, Some(rail_color))
                        .max_w(relative(1.0 - TRIM_RAIL_INSET))
                        .when(leading, |rail| rail.left(relative(TRIM_RAIL_INSET)))
                        .when(!leading, |rail| rail.right(relative(TRIM_RAIL_INSET))),
                )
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

fn trim_rail(group: &str, scheme: &material::ColorScheme, idle_color: Option<Rgba>) -> gpui::Div {
    let highlight = color(scheme.primary);
    div()
        .absolute()
        .top(theme::ui_rem(4.0))
        .bottom(theme::ui_rem(4.0))
        .w(theme::ui_rem(TRIM_RAIL_WIDTH))
        .rounded(theme::ui_rem(shape::CORNER_FULL))
        .when_some(idle_color, gpui::Styled::bg)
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
        .ml(theme::ui_rem(-ROLL_HANDLE_WIDTH / 2.0))
        .top(theme::ui_rem(CLIP_INSET))
        .bottom(theme::ui_rem(CLIP_INSET))
        .w(theme::ui_rem(ROLL_HANDLE_WIDTH))
        .role(gpui::Role::Splitter)
        // The highlight sits on the clip rails, outside the seam's hit target.
        .child(trim_rail(&id, scheme, None).left(theme::ui_rem(-TRIM_RAIL_WIDTH)))
        .child(trim_rail(&id, scheme, None).right(theme::ui_rem(-TRIM_RAIL_WIDTH)))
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

/// A horizontal scrollbar over the project plus some room after it. The track lines up with
/// the ruler, so clicks reuse the ruler's bounds.
#[expect(
    clippy::too_many_lines,
    reason = "The scrollbar handles arrows, paging clicks, and thumb dragging."
)]
fn scrollbar(state: &ProjectTimelineState, cx: &Context<ScissorsRoot>) -> gpui::Div {
    let scheme = &state.scheme;
    let view = state.view;
    let total = (state.duration.max(1.0) * FIRST_CLIP_TRACK_SPAN).max(view.start + view.span);
    let thumb_start = crate::numeric::f64_to_f32(view.start / total);
    let thumb_width = crate::numeric::f64_to_f32(view.span / total);
    let grab = Rc::new(Cell::new(px(0.0)));
    let arrow = |id: &'static str, symbol: Symbol, label: &'static str, direction: f64| {
        div()
            .id(id)
            .flex_none()
            .w(theme::ui_rem(SCROLL_ARROW_WIDTH))
            .flex()
            .justify_center()
            .role(gpui::Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .child(m3::m3_icon(
                symbol,
                false,
                16.0,
                color(scheme.on_surface_variant),
            ))
            .on_click(cx.listener(move |root, _, _, cx| {
                let view = root.project_timeline_view();
                root.pan_project_timeline((direction * 0.1).mul_add(view.span, view.start));
                cx.notify();
            }))
    };
    div()
        .flex()
        .items_center()
        .child(
            div()
                .w(theme::ui_rem(HEADER_WIDTH))
                .flex_none()
                .flex()
                .justify_end()
                .child(arrow(
                    "timeline-scroll-left",
                    Symbol::ArrowLeft,
                    "Scroll timeline left",
                    -1.0,
                )),
        )
        .child(
            div()
                .id("timeline-scrollbar")
                .flex_1()
                .min_w_0()
                .h(theme::ui_rem(8.0))
                .relative()
                .rounded(theme::ui_rem(shape::CORNER_FULL))
                .bg(color(scheme.surface_container_highest))
                .on_click(cx.listener(move |root, event: &gpui::ClickEvent, _, cx| {
                    if let gpui::ClickEvent::Mouse(event) = event
                        && let Some(bounds) = root.preview_ui.timeline_track_bounds
                    {
                        let fraction =
                            timeline_slider_percent_from_bounds(event.up.position, bounds);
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
                        .bg(color(scheme.outline))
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
                ),
        )
        .child(arrow(
            "timeline-scroll-right",
            Symbol::ArrowRight,
            "Scroll timeline right",
            1.0,
        ))
}

fn status_line(state: &ProjectTimelineState) -> gpui::Div {
    let text = state.selected_clip().map_or_else(
        || {
            if state.clips.is_empty() {
                "Drag media from the library onto a track".to_string()
            } else {
                format!("{} clips", state.clips.len())
            }
        },
        |(placement, source)| {
            let (start, length) = clip_extent(source);
            let name = state
                .files
                .iter()
                .find(|file| file.id == placement.id)
                .map_or("", |file| file.name.as_str());
            format!(
                "{name} · {} · {} – {} · {}",
                state.tracks.name(placement.track),
                format_timecode(start),
                format_timecode(start + length),
                format_timecode(length),
            )
        },
    );
    div()
        .min_w_0()
        .truncate()
        .m3_type(typography::BODY_SMALL)
        .text_color(color(state.scheme.on_surface_variant))
        .child(if state.selection.len() > 1 {
            format!("{} clips selected", state.selection.len())
        } else {
            text
        })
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
                root.sync_cleanup_layout();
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
            assert!(root.project.cleanup.open);
            assert!(root.project.cleanup_gpu);
        });
        click(cx, "cleanup-gpu");
        root.read_with(cx, |root, _| assert!(!root.project.cleanup_gpu));
        click(cx, "cleanup-add-word");
        click(cx, "cleanup-words-input");
        cx.simulate_keystrokes("d space right");
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips.len(), 2);
            assert!(!root.preview_ui.playback.is_playing());
            assert!(root.preview_ui.playback.current_time().abs() < 0.001);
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
        // A chip turns one word off without losing it; its remove button deletes it.
        click(cx, "cleanup-word-0");
        root.read_with(cx, |root, _| {
            assert!(root.project.cleanup.rules.off_words.contains("مثلا"));
            assert!(root.persian_fillers.starts_with("مثلا، "));
        });
        click(cx, "cleanup-word-0-remove");
        root.read_with(cx, |root, _| {
            assert!(!root.persian_fillers.contains("مثلا"));
            assert!(root.project.cleanup.rules.off_words.is_empty());
        });
        // Without filler words the scan only measures silence and gaps.
        click(cx, "cleanup-fillers");
        click(cx, "cleanup-start");
        let history = root.read_with(cx, |root, _| root.project.history.revision);
        click(cx, "cleanup-listen");
        root.read_with(cx, |root, _| assert!(root.preview_ui.playback.is_playing()));
        root.update(cx, |root, cx| {
            root.preview_ui.playback.sync_media(MediaSnapshot {
                current_time: 3.01,
                duration: 24.0,
                paused: false,
            });
            root.check_cleanup_preview(cx);
            assert!(!root.preview_ui.playback.is_playing());
        });
        click(cx, "cleanup-keep");
        root.read_with(cx, |root, _| {
            assert!(!root.preview_ui.playback.is_playing());
            assert!((root.preview_ui.playback.current_time() - 11.0).abs() < 0.001);
            assert_eq!(root.project.history.revision, history);
        });
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("speech.scissors");
        root.update(cx, |root, _| root.project.path = Some(path.clone()));
        click(cx, "cleanup-save");
        let saved = super::super::project_file::ProjectFile::read(&path).unwrap();
        root.update(cx, |root, cx| {
            let metadata = root.source_metadata.metadata_for("source").unwrap().clone();
            root.replace_project(path, saved).unwrap();
            for clip in root.project.clips.iter() {
                root.source_metadata.mark_ready(&clip.id, metadata.clone());
            }
            cx.notify();
        });
        // The review waits on the timeline: a band selects its suggestion, the bar steps.
        click(cx, "cleanup-band-0");
        root.read_with(cx, |root, _| {
            assert!(!root.project.cleanup.open);
            assert!(root.preview_ui.playback.current_time().abs() < 0.001);
        });
        click(cx, "timeline-cleanup-next");
        root.read_with(cx, |root, _| {
            assert!((root.preview_ui.playback.current_time() - 11.0).abs() < 0.001);
        });
        click(cx, "timeline-cleanup-suggestions");
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("timeline-cleanup-bar").is_none());
        assert!(cx.debug_bounds("cleanup-band-0").is_none());
        click(cx, "timeline-cleanup-suggestions");
        click(cx, "cleanup-show");
        root.read_with(cx, |root, _| {
            assert!(root.project.cleanup.open);
            assert!((root.preview_ui.playback.current_time() - 11.0).abs() < 0.001);
        });
        click(cx, "cleanup-apply");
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
                root.preview_ui.playback =
                    preview_playback_state(PreviewMediaKind::Video, 10.0, None, None);
                root.preview_ui.preview_axis_enabled = true;
                let entry = root.selected_source_metadata_entry();
                let request = root.selected_preview_runtime_request(&entry).unwrap();
                root.preview_ui.session =
                    Some(Arc::new(PreviewSession::new_for_test(request.config)));
                root.preview_ui.playback.handle_play();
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
                root.preview_ui.preview_axis_time.is_some(),
                "hover axis missing"
            );
            assert!(
                root.preview_ui.transport.scrub.is_active(),
                "hover seek missing"
            );
            assert!(root.preview_ui.playback.current_time().abs() < f64::EPSILON);
        });
        cx.simulate_mouse_move(
            point(
                bounds.left() + bounds.size.width * 0.7,
                bounds.bottom() + px(28.0),
            ),
            None,
            Modifiers::default(),
        );
        assert!(root.read_with(cx, |root, _| root.preview_ui.preview_axis_time.is_some()));
        cx.simulate_mouse_move(point(px(-10.0), px(-10.0)), None, Modifiers::default());
        assert!(root.read_with(cx, |root, _| root.preview_ui.preview_axis_time.is_none()));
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
                root.preview_ui.playback =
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
                root.preview_ui.playback =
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
            assert!(root.preview_ui.playback.current_time().abs() < f64::EPSILON);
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
            assert!(root.preview_ui.playback.current_time().abs() < f64::EPSILON);
        });

        drag(cx, start, end);
        cx.simulate_click(start, Modifiers::default());
        root.read_with(cx, |root, _| {
            assert!(root.selected_project_clip_ids().is_empty());
            assert!((root.preview_ui.playback.current_time() - 15.0).abs() < 0.01);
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
                root.preview_ui.playback =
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
                root.preview_ui.playback =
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
        root.preview_ui.playback =
            preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
        let _ = root.preview_ui.playback.seek_to_percent(0.5);
        let time = root.preview_ui.playback.current_time();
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
            root.preview_ui.playback =
                preview_playback_state(PreviewMediaKind::Video, 20.0, None, None);
            let _ = root.preview_ui.playback.seek_once_to_percent(0.6);
            let view = TimelineView { start, span: 1.0 };
            root.preview_ui.project_timeline_view = Some(view);

            assert!(root.cut_project_track_at_playhead(leading));

            let time = root.preview_ui.playback.current_time();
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
        assert!((major_tick_step(1.0, 1000.0) - 0.1).abs() < f64::EPSILON);
        assert!((major_tick_step(1e9, 100.0) - 43200.0).abs() < f64::EPSILON);
        let ticks = ruler_ticks(
            TimelineView {
                start: 3.0,
                span: 20.0,
            },
            10.0,
        );
        assert_eq!(ticks.first(), Some(&(4.0, false)));
        assert!(ticks.contains(&(10.0, true)));
        assert!(ticks.contains(&(20.0, true)));
        assert_eq!(ticks.iter().filter(|(_, major)| *major).count(), 2);
        assert!(ticks.iter().all(|(time, _)| (3.0..=23.0).contains(time)));
    }

    #[test]
    fn track_headers_name_the_main_video_overlays_and_audio() {
        assert_eq!(track_role(TrackKind::Video, true), "Main video");
        assert_eq!(track_role(TrackKind::Video, false), "Overlay");
        assert_eq!(track_role(TrackKind::Audio, false), "Audio");
    }

    #[test]
    fn timecodes_show_hours_and_tenths() {
        assert_eq!(format_timecode(993.0), "0:16:33.0");
        assert_eq!(format_timecode(6837.29), "1:53:57.3");
        assert_eq!(format_timecode(-1.0), "0:00:00.0");
        assert_eq!(format_ruler_time(600.0, 600.0), "0:10:00");
        assert_eq!(format_ruler_time(1.5, 0.5), "0:00:01.5");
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
                root.preview_ui.playback =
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
            let time = root.read_with(cx, |root, _| root.preview_ui.playback.current_time());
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
                root.preview_ui.playback =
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
            (20.0, upper, Some(3)),
            (12.0, empty, Some(2)),
            (20.0, bounds.center().y, Some(3)),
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
                assert!((root.preview_ui.playback.current_time() - f64::from(time)).abs() < 0.01);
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
                root.preview_ui.playback =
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
            let _ = root.preview_ui.playback.seek_once_to_percent(0.5);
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
            root.preview_ui.preview_axis_time = Some(axis_time);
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
                (root.preview_ui.playback.current_time() - pinch_view.time(0.5)).abs() < 0.01,
                "actual {}, expected {}, bounds {:?}",
                root.preview_ui.playback.current_time(),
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

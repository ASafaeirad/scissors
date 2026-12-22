use super::{
    App, Arc, Bounds, Context, DragMoveEvent, Element, ElementId, Entity, FluentBuilder,
    FocusHandle, GlobalElementId, InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels,
    Point, Position, PreviewCanvasRenderState, PreviewCropDrag, PreviewMediaKind,
    PreviewMediaRenderState, PreviewMetadataStatus, PreviewOverlayDrag, PreviewPoint,
    PreviewRenderPresentation, PreviewShellState, PreviewTransform, RenderImage, Rgba,
    ScissorsRoot, StatefulInteractiveElement, Style, Styled, TransformationMatrix, Window, color,
    div, overlay_drag_point_from_bounds, point, preview_crop_overlay, preview_overlay_layer,
    preview_presented_frame, px, radians, relative, size, theme,
};
use crate::app::m3::{self, M3Text};
use crate::app::preview_actions::preview_canvas_layout_metrics;
use crate::material::{Symbol, shape, typography};
use crate::numeric::{f64_to_f32, u32_to_f32, usize_to_f32};

struct PreviewCanvasBoundsProbe {
    owner: Entity<ScissorsRoot>,
}

struct PreviewViewportRoundedClip {
    color: Rgba,
}

struct PreviewMediaImage {
    render_image: Arc<RenderImage>,
    presentation: PreviewRenderPresentation,
}

impl IntoElement for PreviewCanvasBoundsProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for PreviewCanvasBoundsProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            size: size(relative(1.0).into(), relative(1.0).into()),
            flex_grow: 1.0,
            flex_shrink: 1.0,
            ..Style::default()
        };

        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.owner.update(cx, |root, cx| {
            if root.set_preview_canvas_bounds(bounds, cx) {
                cx.notify();
            }
        });
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

impl IntoElement for PreviewViewportRoundedClip {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl IntoElement for PreviewMediaImage {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for PreviewMediaImage {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            flex_grow: 1.0,
            flex_shrink: 1.0,
            ..Style::default()
        };

        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(frame) = preview_presented_frame(&self.render_image, self.presentation) else {
            return;
        };
        let image_size = self.render_image.size(0);
        if image_size.width.0 == 0 || image_size.height.0 == 0 {
            return;
        }

        let visible_width = u32_to_f32(frame.visible_width);
        let visible_height = u32_to_f32(frame.visible_height);
        if visible_width <= 0.0 || visible_height <= 0.0 {
            return;
        }

        let scale_x = bounds.size.width.as_f32() / visible_width;
        let scale_y = bounds.size.height.as_f32() / visible_height;
        let full_bounds = Bounds {
            origin: point(
                bounds.origin.x - px(u32_to_f32(frame.visible_x) * scale_x),
                bounds.origin.y - px(u32_to_f32(frame.visible_y) * scale_y),
            ),
            size: size(
                px(u32_to_f32(frame.full_width) * scale_x),
                px(u32_to_f32(frame.full_height) * scale_y),
            ),
        };
        let center = full_bounds.center();
        let source_size = if self.presentation.transform.has_side_rotation() {
            size(full_bounds.size.height, full_bounds.size.width)
        } else {
            full_bounds.size
        };
        let source_bounds = Bounds {
            origin: point(
                center.x - source_size.width / 2.0,
                center.y - source_size.height / 2.0,
            ),
            size: source_size,
        };
        let transformation = preview_image_transformation(
            self.presentation.transform,
            center,
            window.scale_factor(),
        );

        let _ = window.paint_image_transformed(
            source_bounds,
            gpui::Corners::default(),
            Arc::clone(&self.render_image),
            0,
            false,
            transformation,
        );
    }
}

impl Element for PreviewViewportRoundedClip {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            position: Position::Absolute,
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Style::default()
        };

        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        // GPUI clips overflow to a rectangular content mask, so the media layer needs
        // exact rounded-corner cutouts painted above it.
        let radius = theme::ui_rem(shape::CORNER_SMALL).to_pixels(window.rem_size());
        if let Some(path) = preview_viewport_rounded_clip_path(bounds, radius) {
            window.paint_path(path, self.color);
        }
    }
}

pub(in crate::app) fn normalized_point_from_bounds(
    position: gpui::Point<Pixels>,
    bounds: Bounds<Pixels>,
) -> PreviewPoint {
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 0.0 || height <= 0.0 {
        return PreviewPoint { x: 0.0, y: 0.0 };
    }

    let x = ((position.x - bounds.origin.x).as_f32() / width).clamp(0.0, 1.0);
    let y = ((position.y - bounds.origin.y).as_f32() / height).clamp(0.0, 1.0);
    PreviewPoint {
        x: f64::from(x),
        y: f64::from(y),
    }
}

/// The width over height of the area the picture plays in.
const STAGE_ASPECT: f32 = 16.0 / 9.0;

/// Centres its child in the largest `aspect` box that fits.
struct AspectFit {
    aspect: f32,
    child: gpui::AnyElement,
}

impl IntoElement for AspectFit {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

fn aspect_fit_bounds(outer: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let width = outer
        .size
        .width
        .as_f32()
        .min(outer.size.height.as_f32() * aspect);
    let fitted = size(px(width), px(width / aspect));
    Bounds {
        origin: point(
            outer.origin.x + (outer.size.width - fitted.width) / 2.0,
            outer.origin.y + (outer.size.height - fitted.height) / 2.0,
        ),
        size: fitted,
    }
}

impl Element for AspectFit {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let fitted = aspect_fit_bounds(bounds, self.aspect);
        self.child
            .prepaint_as_root(fitted.origin, fitted.size.into(), window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// The picture on its stage, or what is missing before there is one.
pub(in crate::app) fn preview_viewport(
    state: &PreviewShellState,
    focus: &FocusHandle,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let has_picture = state.render_image.is_some() && state.media.is_some();
    let canvas = div()
        .id("preview-viewport")
        .debug_selector(|| "preview-viewport".to_string())
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(if has_picture {
            scheme.scrim
        } else {
            scheme.surface_container_low
        }))
        .track_focus(focus)
        .tab_stop(false)
        .role(gpui::Role::Pane)
        .aria_label("Preview canvas")
        .child(preview_viewport_content(state, cx))
        .when(has_picture, |canvas| {
            canvas.child(PreviewViewportRoundedClip {
                color: color(scheme.surface),
            })
        })
        .children(state.axis_label.clone().map(|time| {
            m3::media_tag(format!("Preview axis {time}"), scheme)
                .absolute()
                .left(theme::ui_rem(10.0))
                .top(theme::ui_rem(10.0))
        }));
    div().flex_1().min_h_0().w_full().child(AspectFit {
        aspect: STAGE_ASPECT,
        child: canvas.into_any_element(),
    })
}

fn preview_viewport_content(
    state: &PreviewShellState,
    cx: &Context<ScissorsRoot>,
) -> gpui::AnyElement {
    let scheme = &state.scheme;
    if let (Some(render_image), Some(media)) = (&state.render_image, state.media) {
        let content = div()
            .id("preview-canvas-layer")
            .absolute()
            .inset_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        let content = content.child(PreviewCanvasBoundsProbe { owner: cx.entity() });

        if preview_canvas_layout_ready(state.canvas) {
            return content
                .child(preview_media_stage(state, render_image.clone(), media, cx))
                .into_any_element();
        }

        return content.into_any_element();
    }

    let content = div()
        .id("preview-empty-state")
        .max_w(theme::ui_rem(360.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::ui_rem(6.0))
        .p(theme::ui_rem(20.0))
        .text_center()
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface_variant));
    let failed = |content: gpui::Stateful<gpui::Div>, message: Option<&str>| {
        content
            .role(gpui::Role::Alert)
            .aria_label("Preview unavailable")
            .child(
                div()
                    .m3_type(typography::TITLE_SMALL)
                    .text_color(color(scheme.error))
                    .child("Preview unavailable"),
            )
            .children(message.map(|message| m3::caption(message.to_string(), scheme)))
    };

    if state.selected_file_name.is_none() {
        return content.child("Your edit plays here").into_any_element();
    }
    match state.metadata_status {
        PreviewMetadataStatus::Idle | PreviewMetadataStatus::Loading => {
            content.child("Reading the file")
        }
        PreviewMetadataStatus::Error => failed(content, state.metadata_error.as_deref()),
        PreviewMetadataStatus::Ready => {
            if let Some(message) = state.runtime_error.as_deref() {
                failed(content, Some(message))
            } else if preview_waiting_for_visual_render(state) {
                return div().into_any_element();
            } else if state.availability.media_kind == PreviewMediaKind::Unknown {
                failed(content, None)
            } else {
                content.child(m3::m3_icon(
                    match state.availability.media_kind {
                        PreviewMediaKind::Audio => Symbol::MusicNote,
                        PreviewMediaKind::Image => Symbol::Image,
                        PreviewMediaKind::Video | PreviewMediaKind::Unknown => Symbol::Movie,
                    },
                    false,
                    32.0,
                    color(scheme.on_surface_variant),
                ))
            }
        }
    }
    .into_any_element()
}

pub(in crate::app) fn preview_media_stage(
    state: &PreviewShellState,
    render_image: Arc<RenderImage>,
    media: PreviewMediaRenderState,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let canvas = state.canvas;
    let mut media_stage = div()
        .id("preview-media-stage")
        .on_drag_move(cx.listener(
            |root, event: &DragMoveEvent<PreviewCropDrag>, _window, cx| {
                let drag = *event.drag(cx);
                let point = normalized_point_from_bounds(event.event.position, event.bounds);
                if root.apply_preview_crop_drag(drag.handle, point) {
                    cx.notify();
                }
            },
        ))
        .on_drag_move(cx.listener(
            |root, event: &DragMoveEvent<PreviewOverlayDrag>, _window, cx| {
                let drag = *event.drag(cx);
                let point =
                    overlay_drag_point_from_bounds(event.event.position, event.bounds, drag);
                if root.apply_preview_overlay_drag(drag.handle, point) {
                    cx.notify();
                }
            },
        ))
        .capture_any_mouse_up(cx.listener(|root, _, _window, cx| {
            let crop_changed = root.end_preview_crop_drag();
            let overlay_changed = root.end_preview_overlay_drag();
            if crop_changed || overlay_changed {
                cx.notify();
            }
        }))
        .child(preview_media_image(render_image, state.presentation));

    if let Some(metrics) = preview_canvas_layout_metrics(
        canvas.viewport_width,
        canvas.viewport_height,
        f64::from(media.width),
        f64::from(media.height),
        canvas.zoom,
        canvas.pan_x,
        canvas.pan_y,
    ) {
        media_stage = media_stage
            .absolute()
            .left(px(f64_to_f32(metrics.left)))
            .top(px(f64_to_f32(metrics.top)))
            .w(px(f64_to_f32(metrics.width)))
            .h(px(f64_to_f32(metrics.height)));
    } else {
        media_stage = media_stage
            .relative()
            .h_full()
            .max_w(relative(1.0))
            .max_h(relative(1.0))
            .aspect_ratio(media.aspect_ratio());
    }

    if let Some(overlay) = preview_overlay_layer(state, cx) {
        media_stage = media_stage.child(overlay);
    }

    if state.crop.crop_mode && state.crop.draft_crop.is_some() {
        media_stage = media_stage.child(preview_crop_overlay(state, cx));
    }

    media_stage
}

fn preview_canvas_layout_ready(canvas: PreviewCanvasRenderState) -> bool {
    canvas.viewport_width > 0.0 && canvas.viewport_height > 0.0
}

const fn preview_waiting_for_visual_render(state: &PreviewShellState) -> bool {
    state.render_image.is_none()
        && matches!(
            state.availability.media_kind,
            PreviewMediaKind::Video | PreviewMediaKind::Image
        )
}

/// The current preview frame filling its parent, with the frame's width over height.
pub(in crate::app) fn preview_still(
    render_image: Arc<RenderImage>,
    presentation: PreviewRenderPresentation,
) -> Option<(gpui::Div, f32)> {
    let frame = preview_presented_frame(&render_image, presentation)?;
    let aspect = u32_to_f32(frame.visible_width) / u32_to_f32(frame.visible_height);
    Some((preview_media_image(render_image, presentation), aspect))
}

fn preview_media_image(
    render_image: Arc<RenderImage>,
    presentation: PreviewRenderPresentation,
) -> gpui::Div {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(PreviewMediaImage {
            render_image,
            presentation,
        })
}

fn preview_image_transformation(
    transform: PreviewTransform,
    center: Point<Pixels>,
    scale_factor: f32,
) -> TransformationMatrix {
    let scale_x = if transform.flip_horizontal { -1.0 } else { 1.0 };
    let scale_y = if transform.flip_vertical { -1.0 } else { 1.0 };

    TransformationMatrix::unit()
        .translate(center.scale(scale_factor))
        .rotate(radians(f32::from(transform.rotation_degrees).to_radians()))
        .scale(size(scale_x, scale_y))
        .translate(center.scale(-scale_factor))
}

fn preview_viewport_rounded_clip_path(
    bounds: Bounds<Pixels>,
    radius: Pixels,
) -> Option<gpui::Path<Pixels>> {
    let x0 = bounds.origin.x.as_f32();
    let y0 = bounds.origin.y.as_f32();
    let x1 = x0 + bounds.size.width.as_f32();
    let y1 = y0 + bounds.size.height.as_f32();
    let radius = radius
        .as_f32()
        .min((x1 - x0).max(0.0) / 2.0)
        .min((y1 - y0).max(0.0) / 2.0);

    if radius <= 0.0 {
        return None;
    }

    let mut builder = gpui::PathBuilder::fill();
    preview_viewport_corner_cutout(
        &mut builder,
        (x0, y0),
        (x0 + radius, y0 + radius),
        -std::f32::consts::FRAC_PI_2,
        -std::f32::consts::PI,
        radius,
    );
    preview_viewport_corner_cutout(
        &mut builder,
        (x1, y0),
        (x1 - radius, y0 + radius),
        -std::f32::consts::FRAC_PI_2,
        0.0,
        radius,
    );
    preview_viewport_corner_cutout(
        &mut builder,
        (x1, y1),
        (x1 - radius, y1 - radius),
        0.0,
        std::f32::consts::FRAC_PI_2,
        radius,
    );
    preview_viewport_corner_cutout(
        &mut builder,
        (x0, y1),
        (x0 + radius, y1 - radius),
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
        radius,
    );

    builder.build().ok()
}

fn preview_viewport_corner_cutout(
    builder: &mut gpui::PathBuilder,
    outer: (f32, f32),
    center: (f32, f32),
    start_angle: f32,
    end_angle: f32,
    radius: f32,
) {
    const SEGMENTS: usize = 12;

    builder.move_to(point(px(outer.0), px(outer.1)));
    for index in 0..=SEGMENTS {
        let progress = usize_to_f32(index) / usize_to_f32(SEGMENTS);
        let angle = (end_angle - start_angle).mul_add(progress, start_angle);
        builder.line_to(point(
            px(angle.cos().mul_add(radius, center.0)),
            px(angle.sin().mul_add(radius, center.1)),
        ));
    }
    builder.close();
}

pub(in crate::app) fn preview_visual_controls_visible(state: &PreviewShellState) -> bool {
    state.availability.media_kind != PreviewMediaKind::Unknown
        && !state.availability.hide_visual_controls
}

pub(in crate::app) fn preview_visual_controls_enabled(state: &PreviewShellState) -> bool {
    preview_visual_controls_visible(state) && !state.controls_disabled
}

#[cfg(test)]
mod tests {
    use super::super::{
        PreviewControlAvailability, PreviewCropRenderState, PreviewOverlayRenderState,
        PreviewPlaybackState,
    };
    use super::*;

    #[test]
    fn preview_image_transformation_converts_degrees_to_radians() {
        let transformation = preview_image_transformation(
            PreviewTransform {
                rotation_degrees: 90,
                flip_horizontal: false,
                flip_vertical: false,
            },
            point(px(50.0), px(25.0)),
            1.0,
        );

        assert!((transformation.rotation_scale[0][0]).abs() < 0.000_001);
        assert!((transformation.rotation_scale[0][1] + 1.0).abs() < 0.000_001);
        assert!((transformation.rotation_scale[1][0] - 1.0).abs() < 0.000_001);
        assert!((transformation.rotation_scale[1][1]).abs() < 0.000_001);
    }

    #[test]
    fn the_stage_keeps_its_shape_in_wide_and_tall_areas() {
        let area = |width: f32, height: f32| Bounds {
            origin: point(px(10.0), px(20.0)),
            size: size(px(width), px(height)),
        };
        let wide = aspect_fit_bounds(area(1000.0, 360.0), STAGE_ASPECT);
        assert_eq!(wide.size, size(px(640.0), px(360.0)));
        assert_eq!(wide.origin, point(px(190.0), px(20.0)));
        let tall = aspect_fit_bounds(area(640.0, 1000.0), STAGE_ASPECT);
        assert_eq!(tall.size, size(px(640.0), px(360.0)));
        assert_eq!(tall.origin, point(px(10.0), px(340.0)));
    }

    #[test]
    fn preview_canvas_layout_ready_requires_measured_viewport() {
        assert!(!preview_canvas_layout_ready(
            PreviewCanvasRenderState::default()
        ));

        assert!(preview_canvas_layout_ready(PreviewCanvasRenderState {
            viewport_width: 640.0,
            viewport_height: 360.0,
            ..PreviewCanvasRenderState::default()
        }));
    }

    #[test]
    fn preview_waiting_for_visual_render_only_hides_visual_media_without_frame() {
        let mut state = PreviewShellState {
            tooltip_visible_id: None,
            scheme: *crate::material::scheme(crate::appearance::ColorTheme::Dark),
            axis_label: None,
            selected_file_name: Some("sample.mov".to_string()),
            waveforms: Vec::new(),
            filmstrip: None,
            source_audio: false,
            audio_tracks: Vec::new(),
            metadata_status: PreviewMetadataStatus::Ready,
            metadata_error: None,
            controls_disabled: false,
            availability: PreviewControlAvailability {
                media_kind: PreviewMediaKind::Video,
                hide_visual_controls: false,
                trim_disabled: false,
                cut_available: true,
                overlay_available: true,
            },
            playback: PreviewPlaybackState::new(false),
            duration_seconds: 1.0,
            canvas: PreviewCanvasRenderState::default(),
            crop: PreviewCropRenderState {
                crop_mode: false,
                draft_crop: None,
                applied_crop: None,
                crop_aspect: "free".to_string(),
                has_crop_dimensions: false,
                draft_size: None,
                detecting_bars: false,
                detect_notice: None,
                can_detect_bars: false,
                rotation: "0".to_string(),
                flip_horizontal: false,
                flip_vertical: false,
            },
            overlay: PreviewOverlayRenderState {
                overlay_mode: false,
                picking: false,
                has_overlay: false,
                overlay: None,
                image_dimensions: None,
            },
            presentation: PreviewRenderPresentation::default(),
            media: None,
            render_image: None,
            runtime_error: None,
        };

        assert!(preview_waiting_for_visual_render(&state));

        state.availability.media_kind = PreviewMediaKind::Audio;

        assert!(!preview_waiting_for_visual_render(&state));
    }
}

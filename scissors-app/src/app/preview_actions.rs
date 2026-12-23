use super::project_playhead::PlayheadChange;
use super::*;
use crate::app::crop_detect::{CropDetectState, crop_detect_notice};
use crate::app::preview_panel::{CropSourceDimensions, preview_presented_frame};
use crate::conversion_runner::core_config_from_gpui;
use crate::numeric::rounded_f64_to_u64;
use crate::preview_engine::{PreviewEngineError, PreviewSourceKind};
use crate::settings::{AudioFiltersConfig, FilterValue, VideoFiltersConfig};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

impl ScissorsRoot {
    pub(super) fn selected_preview_runtime_request(
        &mut self,
        metadata_entry: &SourceMetadataEntry,
    ) -> Option<PreviewRuntimeRequest> {
        let selected_file_id = self.file_queue.selected_file()?.id.clone();
        let preview_dimensions = self.selected_preview_runtime_dimensions(&selected_file_id);
        let selected_file = self.file_queue.selected_file()?;
        let mut request = preview_runtime_request(
            selected_file,
            metadata_entry,
            !self.preview_ui.crop_mode,
            !self.preview_ui.overlay.overlay_mode(),
            preview_dimensions,
        )?;
        request.config.playback_rate = self.preview_ui.playback_rate;
        if self.project.enabled
            && !self.preview_ui.crop_mode
            && !self.preview_ui.overlay.overlay_mode()
        {
            let duration = self.project_duration();
            // The saved playhead can be beyond the portion of the timeline probed so far.
            if self.project_playhead_seconds() > duration
                && self.project.clips.iter().any(|clip| {
                    self.source_metadata.entry_for(&clip.id).status == MetadataStatus::Loading
                })
            {
                return None;
            }
            let mut config = self.project_config()?;
            let visual = self
                .project
                .clips
                .iter()
                .find(|clip| clip.kind != SourceKind::Audio);
            let first = visual.or_else(|| self.project.clips.first())?;
            let file = self.file_queue.file_by_id(&first.id)?;
            let metadata = self.source_metadata.metadata_for(&first.id)?;
            let (width, height) = valid_preview_dimensions(metadata.width, metadata.height);
            config.resolution = "original".to_string();
            config.custom_width = None;
            config.custom_height = None;
            let serialized = serde_json::to_string(&config.timeline_sources).ok()?;
            let mut hash = DefaultHasher::new();
            hash.write(serialized.as_bytes());
            let hash = hash.finish();
            request.key.file_id = "project".to_string();
            request.key.path.clone_from(&file.path);
            request.key.source_kind = if visual.is_some() {
                PreviewSourceKind::Video
            } else {
                PreviewSourceKind::Audio
            };
            request.key.source_width = width;
            request.key.source_height = height;
            request.key.duration_millis = rounded_f64_to_u64(duration * 1000.0);
            request.key.visual_hash = hash;
            request.key.audio_hash = hash;
            request.config.file_id = "project".to_string();
            request.config.path = PathBuf::from(&file.path);
            request.config.source_kind = request.key.source_kind;
            request.config.source_width = width;
            request.config.source_height = height;
            request.config.selected_audio_track = Some(u32::MAX);
            request.config.duration_seconds = duration;
            request.config.conversion_config = config;
        }
        Some(request)
    }

    fn selected_preview_runtime_dimensions(
        &mut self,
        selected_file_id: &str,
    ) -> PreviewRuntimeDimensions {
        let live_dimensions = preview_runtime_dimensions(
            self.preview_ui.canvas_bounds,
            self.preview_ui.canvas.target_zoom,
        );
        // The project owns one stream across clip selections. A canvas resize
        // during startup must not restart it just as playback begins.
        let playing_selected_file = self.preview_ui.playback.is_playing()
            && self
                .preview_ui
                .playback_file_id
                .as_deref()
                .is_some_and(|id| id == selected_file_id || id == "project");
        let active_dimensions = self.preview_ui.active_preview_dimensions;
        match active_dimensions {
            Some(dimensions) if playing_selected_file => return dimensions,
            Some(dimensions)
                if dimensions != live_dimensions && self.preview_dimension_update_deferred() =>
            {
                return dimensions;
            }
            _ => {}
        }

        self.preview_ui.active_preview_dimensions = Some(live_dimensions);
        live_dimensions
    }

    fn preview_dimension_update_deferred(&mut self) -> bool {
        self.preview_canvas_transform_animating() || self.preview_dimensions_debounce_active()
    }

    fn preview_canvas_transform_animating(&self) -> bool {
        !self.preview_canvas_transform_visually_settled()
    }

    fn preview_dimensions_debounce_active(&mut self) -> bool {
        let Some(deadline) = self.preview_ui.preview_dimensions_debounce_until else {
            return false;
        };
        if Instant::now() < deadline {
            return true;
        }
        self.preview_ui.preview_dimensions_debounce_until = None;
        false
    }

    #[expect(
        clippy::too_many_lines,
        reason = "Every state the runtime can be in is compared with the selection here."
    )]
    pub(super) fn sync_preview_runtime_for_selection(
        &mut self,
        request: Option<PreviewRuntimeRequest>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = request else {
            self.clear_preview_runtime_for_selection(cx);
            self.preview_ui.render_presentation = PreviewRenderPresentation::default();
            self.preview_ui.rendered_presentation = PreviewRenderPresentation::default();
            return;
        };

        let presentation_changed = self.preview_ui.render_presentation != request.presentation;
        self.preview_ui.render_presentation = request.presentation;

        let next_key = Some(request.key.clone());
        if self.preview_ui.runtime_key == next_key
            || self.preview_ui.pending_runtime_key == next_key
        {
            if presentation_changed {
                self.preview_ui.rendered_presentation = request.presentation;
                self.apply_preview_canvas_auto_fit();
                cx.notify();
            }
            return;
        }

        if self.preview_ui.pending_runtime_key.is_some() {
            return;
        }

        if self.should_defer_filter_preview_reconfigure(&request.key) {
            return;
        }

        if let (Some(session), Some(current_key)) = (
            self.preview_ui.session.clone(),
            self.preview_ui.runtime_key.as_ref(),
        ) && current_key.can_reconfigure_to(&request.key)
        {
            let key = request.key.clone();
            self.preview_ui.pending_runtime_key = Some(key.clone());
            cx.spawn(async move |this, cx| {
                let config = request.config;
                let result = cx
                    .background_spawn({
                        let session = Arc::clone(&session);
                        async move { session.reconfigure(config) }
                    })
                    .await;

                this.update(cx, move |root, cx| {
                    if root.preview_ui.pending_runtime_key.as_ref() != Some(&key) {
                        return;
                    }

                    root.preview_ui.pending_runtime_key = None;
                    match result {
                        Ok(()) => {
                            root.preview_ui.runtime_key = Some(key);
                            root.preview_ui.session = Some(session);
                            root.preview_ui.runtime_error = None;
                            root.refresh_preview_render_image(cx);
                            root.schedule_preview_frame_tick(cx);
                        }
                        Err(error) => {
                            root.preview_ui.runtime_error = Some(error.to_string());
                        }
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }

        self.clear_preview_runtime_for_selection(cx);

        let key = request.key.clone();
        let position = (key.file_id == "project" && key.source_kind == PreviewSourceKind::Video)
            .then(|| self.project_playhead_seconds())
            .or_else(|| {
                (key.source_kind == PreviewSourceKind::Video)
                    .then_some(self.preview_ui.source_edit_position)
                    .flatten()
            });
        self.preview_ui.pending_runtime_key = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let config = request.config;
            let result = cx
                .background_spawn(async move {
                    PreviewSession::start_at(config, position).map(Arc::new)
                })
                .await;

            this.update(cx, move |root, cx| {
                if root.preview_ui.pending_runtime_key.as_ref() != Some(&key) {
                    if let Ok(session) = result {
                        session.stop().ok();
                    }
                    return;
                }

                root.preview_ui.pending_runtime_key = None;
                match result {
                    Ok(session) => {
                        root.install_preview_session(key, session, cx);
                    }
                    Err(error) => {
                        root.preview_ui.runtime_error = Some(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn install_preview_session(
        &mut self,
        key: PreviewRuntimeKey,
        session: Arc<PreviewSession>,
        cx: &mut Context<Self>,
    ) {
        let project_preview = key.file_id == "project";
        let initial_position = session.snapshot().playback.position_seconds;
        if project_preview && key.source_kind == PreviewSourceKind::Video {
            // A paused decoder can retain several full-resolution inputs.
            // Reclaim them in the background without keeping the session alive.
            let session = Arc::downgrade(&session);
            let executor = cx.background_executor().clone();
            cx.background_spawn(async move {
                loop {
                    executor.timer(Duration::from_secs(15)).await;
                    let Some(session) = session.upgrade() else {
                        break;
                    };
                    session.release_idle_project_streams(Duration::from_secs(30));
                }
            })
            .detach();
        }
        self.preview_ui.runtime_key = Some(key);
        self.preview_ui.session = Some(session);
        self.preview_ui.runtime_error = None;
        // The rate and project playhead may have changed while the session started.
        self.sync_preview_playback_rate(cx);
        if project_preview && self.preview_ui.playback_file_id.as_deref() == Some("project") {
            let time = self
                .preview_ui
                .playback
                .current_time()
                .min(self.project_duration());
            let seek = (time - initial_position).abs() > 0.001;
            let playing = self.preview_ui.playback.is_playing();
            if seek || playing {
                let command = PlaybackMediaCommand {
                    pause: !playing,
                    seek_to: seek.then_some(time),
                    play: playing,
                };
                self.apply_preview_media_command(command, true, Some(cx));
            }
        }
        self.refresh_preview_render_image(cx);
        self.schedule_preview_frame_tick(cx);
    }

    pub(super) fn preview_render_image(&self) -> Option<Arc<RenderImage>> {
        self.preview_ui.render_image.clone()
    }

    pub(super) fn preview_runtime_error(&self) -> Option<String> {
        self.preview_ui.runtime_error.clone()
    }

    pub(super) fn sync_preview_canvas_for_selection(&mut self, selected_file_id: Option<&str>) {
        if self.preview_ui.canvas_file_id.as_deref() == selected_file_id {
            return;
        }

        self.preview_ui.canvas_file_id = selected_file_id.map(str::to_string);
        self.preview_ui.canvas = PreviewCanvasState::default();
    }

    pub(super) fn sync_preview_canvas_auto_fit(&mut self) -> bool {
        self.apply_preview_canvas_auto_fit()
    }

    pub(super) fn preview_canvas_render_state(&self) -> PreviewCanvasRenderState {
        let (viewport_width, viewport_height) =
            self.preview_ui.canvas_bounds.map_or((0.0, 0.0), |bounds| {
                (
                    f64::from(bounds.size.width.as_f32()),
                    f64::from(bounds.size.height.as_f32()),
                )
            });
        PreviewCanvasRenderState {
            zoom: self.preview_ui.canvas.current_zoom,
            pan_x: self.preview_ui.canvas.current_pan_x,
            pan_y: self.preview_ui.canvas.current_pan_y,
            viewport_width,
            viewport_height,
        }
    }

    /// The picture scale relative to fitting the preview, or `None` while it fits.
    pub(super) fn preview_canvas_zoom(&self) -> Option<f64> {
        let zoom = self.preview_ui.canvas.target_zoom;
        (!self.preview_ui.canvas.auto_fit_pending
            && (zoom - PREVIEW_CANVAS_INITIAL_CONTAIN_SCALE).abs() > 0.001)
            .then_some(zoom)
    }

    /// Scales the picture around its centre. `None` fits it to the preview.
    pub(super) fn set_preview_canvas_zoom(&mut self, zoom: Option<f64>, cx: &Context<Self>) {
        self.preview_ui.canvas.target_zoom =
            clamp_preview_canvas_zoom(zoom.unwrap_or(PREVIEW_CANVAS_INITIAL_CONTAIN_SCALE));
        self.preview_ui.canvas.target_pan_x = 0.0;
        self.preview_ui.canvas.target_pan_y = 0.0;
        self.preview_ui.canvas.auto_fit_pending = false;
        self.schedule_preview_frame_tick(cx);
    }

    pub(in crate::app) fn set_preview_canvas_bounds(
        &mut self,
        bounds: Bounds<Pixels>,
        cx: &Context<Self>,
    ) -> bool {
        let previous_bounds = self.preview_ui.canvas_bounds;
        let bounds_changed = previous_bounds != Some(bounds);
        self.preview_ui.canvas_bounds = Some(bounds);
        if bounds_changed {
            self.preview_ui.preview_dimensions_debounce_until =
                Some(Instant::now() + PREVIEW_DIMENSION_DEBOUNCE_INTERVAL);
            self.schedule_preview_frame_tick(cx);
        }
        let auto_fit_changed = self.apply_preview_canvas_auto_fit();
        bounds_changed || auto_fit_changed
    }

    fn preview_canvas_media_dimensions(&self) -> Option<(f64, f64)> {
        let frame = preview_presented_frame(
            self.preview_ui.render_image.as_ref()?,
            self.preview_ui.render_presentation,
        )?;
        let width = f64::from(frame.visible_width);
        let height = f64::from(frame.visible_height);
        (width > 0.0 && height > 0.0).then_some((width, height))
    }

    fn apply_preview_canvas_auto_fit(&mut self) -> bool {
        if !self.preview_ui.canvas.auto_fit_pending {
            return false;
        }
        let Some(bounds) = self.preview_ui.canvas_bounds else {
            return false;
        };
        let Some((media_width, media_height)) = self.preview_canvas_media_dimensions() else {
            return false;
        };
        let Some(zoom) = preview_canvas_initial_zoom(
            f64::from(bounds.size.width.as_f32()),
            f64::from(bounds.size.height.as_f32()),
            media_width,
            media_height,
        ) else {
            return false;
        };

        self.preview_ui.canvas.current_zoom = zoom;
        self.preview_ui.canvas.target_zoom = zoom;
        self.preview_ui.canvas.current_pan_x = 0.0;
        self.preview_ui.canvas.current_pan_y = 0.0;
        self.preview_ui.canvas.target_pan_x = 0.0;
        self.preview_ui.canvas.target_pan_y = 0.0;
        self.preview_ui.canvas.auto_fit_pending = false;
        true
    }

    pub(super) fn tick_preview_canvas_animation(&mut self) -> bool {
        if self.preview_canvas_transform_visually_settled() {
            return self.settle_preview_canvas_animation();
        }

        let now = Instant::now();
        let elapsed = self
            .preview_ui
            .canvas
            .last_animation_tick
            .map_or(PREVIEW_FRAME_TICK_INTERVAL, |last_tick| {
                now.saturating_duration_since(last_tick)
            });
        self.preview_ui.canvas.last_animation_tick = Some(now);

        let next_zoom = lerp_preview_canvas_value_for_elapsed(
            self.preview_ui.canvas.current_zoom,
            self.preview_ui.canvas.target_zoom,
            elapsed,
        );
        let next_pan_x = lerp_preview_canvas_value_for_elapsed(
            self.preview_ui.canvas.current_pan_x,
            self.preview_ui.canvas.target_pan_x,
            elapsed,
        );
        let next_pan_y = lerp_preview_canvas_value_for_elapsed(
            self.preview_ui.canvas.current_pan_y,
            self.preview_ui.canvas.target_pan_y,
            elapsed,
        );

        self.preview_ui.canvas.current_zoom = next_zoom;
        self.preview_ui.canvas.current_pan_x = next_pan_x;
        self.preview_ui.canvas.current_pan_y = next_pan_y;

        true
    }

    fn preview_canvas_transform_visually_settled(&self) -> bool {
        let fallback = || {
            preview_canvas_transform_settled(
                self.preview_ui.canvas.current_zoom,
                self.preview_ui.canvas.target_zoom,
                self.preview_ui.canvas.current_pan_x,
                self.preview_ui.canvas.target_pan_x,
                self.preview_ui.canvas.current_pan_y,
                self.preview_ui.canvas.target_pan_y,
            )
        };

        let Some(bounds) = self.preview_ui.canvas_bounds else {
            return fallback();
        };
        let Some((media_width, media_height)) = self.preview_canvas_media_dimensions() else {
            return fallback();
        };

        preview_canvas_transform_visual_delta(
            f64::from(bounds.size.width.as_f32()),
            f64::from(bounds.size.height.as_f32()),
            media_width,
            media_height,
            self.preview_ui.canvas.current_zoom,
            self.preview_ui.canvas.target_zoom,
            self.preview_ui.canvas.current_pan_x,
            self.preview_ui.canvas.target_pan_x,
            self.preview_ui.canvas.current_pan_y,
            self.preview_ui.canvas.target_pan_y,
        )
        .is_some_and(|delta| delta <= PREVIEW_CANVAS_VISUAL_SETTLE_EPSILON)
    }

    fn settle_preview_canvas_animation(&mut self) -> bool {
        let changed = (self.preview_ui.canvas.current_zoom - self.preview_ui.canvas.target_zoom)
            .abs()
            > f64::EPSILON
            || (self.preview_ui.canvas.current_pan_x - self.preview_ui.canvas.target_pan_x).abs()
                > f64::EPSILON
            || (self.preview_ui.canvas.current_pan_y - self.preview_ui.canvas.target_pan_y).abs()
                > f64::EPSILON;

        self.preview_ui.canvas.current_zoom = self.preview_ui.canvas.target_zoom;
        self.preview_ui.canvas.current_pan_x = self.preview_ui.canvas.target_pan_x;
        self.preview_ui.canvas.current_pan_y = self.preview_ui.canvas.target_pan_y;
        self.preview_ui.canvas.last_animation_tick = None;

        changed
    }

    pub(super) fn project_playhead_seconds(&self) -> f64 {
        match self.preview_ui.playback_file_id.as_deref() {
            None | Some("project") => self.preview_ui.playback.current_time(),
            Some(_) => self.preview_ui.project_playhead_seconds,
        }
    }

    pub(super) fn init_project_playback(&mut self, time: f64) {
        self.preview_ui.playback_file_id = Some("project".to_string());
        self.preview_ui.transport.scrub.reset();
        self.preview_ui.playback = PreviewPlaybackState::new(false);
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: time,
            duration: self.project_duration(),
            paused: true,
        });
    }

    pub(super) fn sync_preview_playback_for_selection(
        &mut self,
        selected_file_id: Option<&str>,
        metadata: Option<&SourceMetadata>,
        config: &ConversionConfig,
        cx: &mut Context<Self>,
    ) {
        if self.project.enabled
            && !self.preview_ui.crop_mode
            && !self.preview_ui.overlay.overlay_mode()
        {
            self.preview_ui.source_edit_position = None;
            if self.preview_ui.playback_file_id.as_deref() != Some("project") {
                self.init_project_playback(self.preview_ui.project_playhead_seconds);
            }
            self.preview_ui.playback.set_is_image(false);
            self.preview_ui.playback.sync_initial_values(None, None);
            self.preview_ui.playback.sync_cut_segments(&[]);
            let duration = self.project_duration();
            if let Some(session) = &self.preview_ui.session {
                let snapshot = session.snapshot();
                if !self.preview_media_snapshot_sync_blocked()
                    && self.sync_project_playback_media(MediaSnapshot {
                        current_time: snapshot.playback.position_seconds,
                        duration,
                        paused: !snapshot.playback.playing,
                    })
                {
                    cx.notify();
                }
                if !self.preview_media_snapshot_sync_blocked() {
                    self.check_cleanup_preview(cx);
                    self.check_livestream_preview(cx);
                }
            } else if (self.preview_ui.playback.duration() - duration).abs() > f64::EPSILON {
                let previous_duration = self.preview_ui.playback.duration();
                let time = self.preview_ui.playback.current_time();
                self.preview_ui.playback.sync_media(MediaSnapshot {
                    current_time: time,
                    duration,
                    paused: true,
                });
                if previous_duration < time && time <= duration {
                    self.reveal_project_playhead();
                }
            }
            return;
        }
        let media_kind = preview_control_availability(PreviewControlInput {
            metadata_status: if metadata.is_some() {
                PreviewMetadataStatus::Ready
            } else {
                PreviewMetadataStatus::Idle
            },
            source_media_kind: metadata.map(preview_source_media_kind),
            controls_disabled: self.file_queue.selected_file_locked(),
            processing_mode: config.processing_mode,
            container: Some(config.container.as_str()),
        })
        .media_kind;
        let duration_seconds = preview_duration_seconds(metadata);

        if self.preview_ui.playback_file_id.as_deref() != selected_file_id {
            if self.preview_ui.playback_file_id.as_deref() == Some("project") {
                self.preview_ui.project_playhead_seconds = self.preview_ui.playback.current_time();
            }
            self.preview_ui.transport.scrub.reset();
            self.preview_ui.playback_file_id = selected_file_id.map(str::to_string);
            self.preview_ui.playback = preview_playback_state(
                media_kind,
                duration_seconds,
                config.start_time.as_deref(),
                config.end_time.as_deref(),
            );
            self.preview_ui
                .playback
                .sync_cut_segments(&config.cut_segments);
            if let Some(time) = self.preview_ui.source_edit_position {
                // The session opens here too, so this only sets the state shown until then.
                let _ = self.preview_ui.playback.seek_once_to_time(time);
            }
            return;
        }

        self.preview_ui
            .playback
            .set_is_image(media_kind == PreviewMediaKind::Image);
        self.preview_ui
            .playback
            .sync_initial_values(config.start_time.as_deref(), config.end_time.as_deref());
        self.preview_ui
            .playback
            .sync_cut_segments(&config.cut_segments);

        if let Some(session) = &self.preview_ui.session {
            let snapshot = session.snapshot();
            if !self.preview_media_snapshot_sync_blocked() {
                self.preview_ui.playback.sync_media(MediaSnapshot {
                    current_time: snapshot.playback.position_seconds,
                    duration: snapshot.playback.duration_seconds,
                    paused: !snapshot.playback.playing,
                });
            }
        } else if media_kind == PreviewMediaKind::Unknown {
            self.preview_ui.playback.clear_media();
        }

        let command = self
            .preview_ui
            .playback
            .handle_time_update(self.preview_ui.playback.current_time());
        self.apply_preview_media_command(command, true, Some(cx));
    }

    pub(super) fn preview_playback_state(&self) -> PreviewPlaybackState {
        self.preview_ui.playback.clone()
    }

    fn sync_project_playback_media(&mut self, snapshot: MediaSnapshot) -> bool {
        self.update_project_playhead(PlayheadChange::Snapshot, |playback| {
            playback.sync_media(snapshot);
        })
        .1
    }

    pub(super) const fn preview_media_snapshot_sync_blocked(&self) -> bool {
        self.preview_ui.playback.dragging().is_some()
            || self.preview_ui.transport.scrub.is_active()
            || self.preview_ui.transport.discrete_pending()
    }

    pub(super) fn clear_preview_runtime(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::preview_engine::PreviewEngineError> {
        self.preview_ui.preview_axis_time = None;
        self.preview_ui.transport.invalidate_session();
        let stop_result = self
            .preview_ui
            .session
            .take()
            .map_or(Ok(()), |session| session.stop());
        if let Some(image) = self.preview_ui.render_image.take() {
            cx.drop_image(image, None);
        }
        self.preview_ui.active_preview_dimensions = None;
        self.preview_ui.preview_dimensions_debounce_until = None;
        self.preview_ui.runtime_key = None;
        self.preview_ui.pending_runtime_key = None;
        self.preview_ui.render_generation = 0;
        self.preview_ui.runtime_error = None;
        stop_result
    }

    fn clear_preview_runtime_for_selection(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.clear_preview_runtime(cx) {
            eprintln!("Failed to stop the FFmpeg preview runtime: {error}");
        }
    }

    fn refresh_preview_render_image(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = &self.preview_ui.session else {
            return false;
        };
        let Some(latest) = session.latest_frame() else {
            return false;
        };
        if latest.generation == self.preview_ui.render_generation {
            return false;
        }

        let image = latest.frame.render_image();
        if let Some(previous) = self.preview_ui.render_image.replace(image) {
            let drop_previous = self
                .preview_ui
                .render_image
                .as_ref()
                .is_none_or(|current| current.id != previous.id);
            if drop_previous {
                cx.drop_image(previous, None);
            }
        }
        session.mark_frame_presented(latest.generation);
        self.preview_ui.render_generation = latest.generation;
        self.preview_ui.rendered_presentation = self.preview_ui.render_presentation;
        self.preview_ui.runtime_error = None;
        self.apply_preview_canvas_auto_fit();
        true
    }

    fn schedule_preview_frame_tick(&mut self, cx: &Context<Self>) {
        if self.preview_ui.frame_tick_active {
            return;
        }
        self.preview_ui.frame_tick_active = true;

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(PREVIEW_FRAME_TICK_INTERVAL)
                    .await;
                let keep_ticking = this
                    .update(cx, |root, cx| {
                        let canvas_changed = root.tick_preview_canvas_animation();
                        let preview_dimensions_ready = root.tick_preview_dimensions_debounce();
                        let filter_preview_ready = root.tick_filter_preview_debounce();
                        if root.preview_ui.session.is_none() {
                            if canvas_changed || preview_dimensions_ready || filter_preview_ready {
                                cx.notify();
                                return true;
                            }
                            if root.preview_dimensions_debounce_pending()
                                || root.filter_preview_debounce_pending()
                            {
                                return true;
                            }
                            root.preview_ui.frame_tick_active = false;
                            return false;
                        }

                        if root.refresh_preview_render_image(cx)
                            || root.preview_ui.playback.is_playing()
                            || canvas_changed
                            || preview_dimensions_ready
                            || filter_preview_ready
                        {
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);

                if !keep_ticking {
                    break;
                }
            }
        })
        .detach();
    }

    fn tick_preview_dimensions_debounce(&mut self) -> bool {
        let Some(deadline) = self.preview_ui.preview_dimensions_debounce_until else {
            return false;
        };
        if Instant::now() < deadline {
            return false;
        }
        self.preview_ui.preview_dimensions_debounce_until = None;
        true
    }

    fn preview_dimensions_debounce_pending(&self) -> bool {
        self.preview_ui
            .preview_dimensions_debounce_until
            .is_some_and(|deadline| Instant::now() < deadline)
    }

    fn should_defer_filter_preview_reconfigure(&mut self, next_key: &PreviewRuntimeKey) -> bool {
        self.preview_ui
            .runtime_key
            .clone()
            .is_some_and(|current_key| {
                current_key.can_reconfigure_to(next_key)
                    && preview_runtime_hash_changed(&current_key, next_key)
                    && self.filter_preview_debounce_active()
            })
    }

    pub(super) fn defer_filter_preview_reconfigure(&mut self, cx: &Context<Self>) {
        self.preview_ui.filter_preview_debounce_until =
            Some(Instant::now() + PREVIEW_FILTER_DEBOUNCE_INTERVAL);
        self.schedule_preview_frame_tick(cx);
    }

    fn tick_filter_preview_debounce(&mut self) -> bool {
        let Some(deadline) = self.preview_ui.filter_preview_debounce_until else {
            return false;
        };
        if Instant::now() < deadline {
            return false;
        }
        self.preview_ui.filter_preview_debounce_until = None;
        true
    }

    pub(super) fn filter_preview_debounce_active(&mut self) -> bool {
        let Some(deadline) = self.preview_ui.filter_preview_debounce_until else {
            return false;
        };
        if Instant::now() < deadline {
            return true;
        }
        self.preview_ui.filter_preview_debounce_until = None;
        false
    }

    fn filter_preview_debounce_pending(&self) -> bool {
        self.preview_ui
            .filter_preview_debounce_until
            .is_some_and(|deadline| Instant::now() < deadline)
    }

    pub(super) fn sync_preview_crop_for_selection(
        &mut self,
        selected_file_id: Option<&str>,
        selected_config: &ConversionConfig,
    ) {
        if self.preview_ui.crop_file_id.as_deref() != selected_file_id {
            self.preview_ui.crop_file_id = selected_file_id.map(str::to_string);
            self.preview_ui.crop_mode = false;
            self.preview_ui.draft_crop = None;
            self.preview_ui.crop_drag = None;
            self.preview_ui.crop_detect = CropDetectState::Idle;
        }

        if !self.preview_ui.crop_mode {
            self.preview_ui.crop_aspect = selected_config
                .crop
                .as_ref()
                .and_then(|crop| crop.aspect_ratio.clone())
                .unwrap_or_else(|| "free".to_string());
            self.preview_ui.draft_crop = None;
            self.preview_ui.crop_drag = None;
        }
    }
    pub(super) fn preview_crop_render_state(
        &self,
        metadata: Option<&SourceMetadata>,
        config: &ConversionConfig,
    ) -> PreviewCropRenderState {
        let draft_size = self
            .preview_ui
            .draft_crop
            .filter(|_| self.preview_ui.crop_mode)
            .and_then(|rect| {
                crop_settings_from_rect(
                    rect,
                    &self.preview_ui.crop_aspect,
                    &config.rotation,
                    config.flip_horizontal,
                    config.flip_vertical,
                    metadata,
                )
            })
            .map(|crop| CropSourceDimensions {
                width: crop.width,
                height: crop.height,
            });
        PreviewCropRenderState {
            crop_mode: self.preview_ui.crop_mode,
            draft_crop: self.preview_ui.draft_crop,
            applied_crop: crop_rect_from_settings(config.crop.as_ref(), config),
            crop_aspect: self.preview_ui.crop_aspect.clone(),
            has_crop_dimensions: preview_crop_source_dimensions(metadata, &config.rotation)
                .is_some(),
            draft_size,
            detecting_bars: matches!(self.preview_ui.crop_detect, CropDetectState::Running(_)),
            detect_notice: crop_detect_notice(
                &self.preview_ui.crop_detect,
                self.preview_ui.draft_crop,
            ),
            can_detect_bars: self.crop_detection_available(),
            rotation: config.rotation.clone(),
            flip_horizontal: config.flip_horizontal,
            flip_vertical: config.flip_vertical,
        }
    }

    pub(super) fn sync_preview_overlay_for_selection(
        &mut self,
        selected_file_id: Option<&str>,
        selected_config: &ConversionConfig,
        cx: &Context<Self>,
    ) {
        if self.preview_ui.overlay_file_id.as_deref() != selected_file_id {
            self.preview_ui.overlay_file_id = selected_file_id.map(str::to_string);
            self.preview_ui.overlay = PreviewOverlayState::new();
            self.preview_ui.overlay_picker = false;
            self.clear_preview_overlay_dimensions();
        }

        let initial_overlay = selected_config
            .overlay
            .as_ref()
            .map(preview_overlay_from_settings);
        self.preview_ui
            .overlay
            .sync_initial_overlay(initial_overlay.as_ref());
        self.sync_preview_overlay_dimensions(cx);
    }

    pub(super) fn preview_overlay_render_state(&self) -> PreviewOverlayRenderState {
        PreviewOverlayRenderState {
            picking: self.preview_ui.overlay_picker,
            overlay_mode: self.preview_ui.overlay.overlay_mode(),
            has_overlay: self.preview_ui.overlay.has_overlay(),
            overlay: self.preview_ui.overlay.render_overlay().cloned(),
            image_dimensions: self.preview_ui.overlay_image_dimensions,
        }
    }

    /// Opens the overlay controls, or closes them and keeps the changes.
    pub(super) fn trigger_selected_overlay(&mut self) -> bool {
        if !self.selected_preview_overlay_controls_enabled() {
            return false;
        }
        if self.overlay_editor_open() {
            return self.finish_overlay_editor();
        }
        self.preview_ui.crop_mode = false;
        self.preview_ui.draft_crop = None;
        self.preview_ui.crop_drag = None;
        if self.preview_ui.overlay.overlay().is_none() {
            self.hold_playhead_in_selected_clip();
            self.preview_ui.overlay_picker = true;
            return true;
        }
        self.begin_source_edit();
        let change = self
            .preview_ui
            .overlay
            .toggle_overlay_mode(self.file_queue.selected_file_locked());
        self.apply_preview_overlay_mode_change(change)
    }

    pub(super) const fn overlay_editor_open(&self) -> bool {
        self.preview_ui.overlay_picker || self.preview_ui.overlay.overlay_mode()
    }

    /// Closes the overlay controls. Keeps what was edited.
    pub(super) fn finish_overlay_editor(&mut self) -> bool {
        let picking = std::mem::take(&mut self.preview_ui.overlay_picker);
        self.set_selected_overlay_mode(false) || picking
    }

    /// The selected clip as the project plays it.
    fn selected_project_source(&self) -> Option<scissors_core::types::TimelineSource> {
        if !self.project.enabled {
            return None;
        }
        let id = self.file_queue.selected_file_id()?;
        self.project_timeline_clips()
            .into_iter()
            .find(|(placement, _)| placement.id == id)
            .map(|(_, source)| source)
    }

    /// Moves the playhead into the selected clip when it is elsewhere, so an edit of the
    /// picture can be seen.
    fn hold_playhead_in_selected_clip(&mut self) {
        let Some(source) = self.selected_project_source() else {
            return;
        };
        let (start, length) = super::timeline_edit::clip_extent(&source);
        let current = self.project_playhead_seconds();
        if (start..start + length).contains(&current) {
            return;
        }
        // Its first frame, unless the playhead is past the clip.
        let time = if current < start {
            start
        } else {
            (start + length - 0.1).max(start)
        };
        let command = self.preview_ui.playback.seek_once_to_time(time);
        self.apply_preview_media_command(command, true, None);
        self.reveal_project_playhead();
    }

    /// Crop and overlay edits show the clip's own file. Opens it on the frame the project
    /// shows at the playhead.
    fn begin_source_edit(&mut self) {
        self.hold_playhead_in_selected_clip();
        self.preview_ui.source_edit_position = self.selected_project_source().map(|source| {
            scissors_core::clip_time::source_time(&source, self.project_playhead_seconds())
        });
    }

    /// The project time on show, also while the preview plays a clip's own file.
    pub(super) fn displayed_project_time(&self) -> f64 {
        match self.preview_ui.playback_file_id.as_deref() {
            None | Some("project") => self.preview_ui.playback.current_time(),
            Some(_) => self.selected_project_source().map_or(
                self.preview_ui.project_playhead_seconds,
                |source| {
                    scissors_core::clip_time::project_time(
                        &source,
                        self.preview_ui.playback.current_time(),
                    )
                },
            ),
        }
    }

    pub(super) fn prompt_timeline_audio(&self, window: &Window, cx: &Context<Self>) {
        if self.file_queue.selected_file_locked() {
            return;
        }
        let Some(file_id) = self.file_queue.selected_file().map(|file| file.id.clone()) else {
            return;
        };
        let dialog = crate::native_dialogs::timeline_audio_dialog(window);
        cx.spawn(async move |this, cx| {
            let Some(paths) = crate::native_dialogs::pick_source_files(dialog).await else {
                return;
            };
            let tracks = cx
                .background_spawn(async move {
                    paths
                        .into_iter()
                        .map(|path| {
                            let path = path.to_string_lossy().to_string();
                            let metadata = crate::source_metadata::probe_source_metadata(&path)
                                .map_err(|error| error.to_string())?;
                            let duration = metadata
                                .duration
                                .as_deref()
                                .and_then(scissors_core::utils::parse_time)
                                .filter(|duration| duration.is_finite() && *duration > 0.0);
                            if metadata.audio_tracks.is_empty() || duration.is_none() {
                                return Err(
                                    "Choose an audio file with a known duration".to_string()
                                );
                            }
                            Ok(scissors_core::types::ExternalAudioTrack {
                                path,
                                duration_millis: crate::numeric::rounded_f64_to_u64(
                                    duration.unwrap_or_default() * 1000.0,
                                ),
                                ..Default::default()
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()
                })
                .await;
            this.update(cx, move |root, cx| {
                if root
                    .file_queue
                    .selected_file()
                    .is_none_or(|file| file.id != file_id)
                    || root.file_queue.selected_file_locked()
                {
                    return;
                }
                match tracks {
                    Ok(tracks) => {
                        root.update_selected_config(|config| {
                            config.processing_mode = crate::settings::ProcessingMode::Reencode;
                            if !scissors_core::media_rules::container_supports_audio(
                                &config.container,
                            ) {
                                crate::settings::apply_output_container(config, "mp4");
                            }
                            config.external_audio_tracks.extend(tracks);
                            true
                        });
                    }
                    Err(error) => root.preview_ui.runtime_error = Some(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn prompt_selected_overlay_image(&self, window: &Window, cx: &Context<Self>) {
        if !self.selected_preview_overlay_controls_enabled() {
            return;
        }

        let dialog = overlay_image_dialog(window);
        cx.spawn(async move |this, cx| {
            let Some(path) = pick_overlay_image_file(dialog).await else {
                return;
            };
            this.update(cx, |root, cx| root.use_overlay_image(path, cx))
                .ok();
        })
        .detach();
    }

    /// Puts the image at `path` over the selected clip, replacing the one it has.
    pub(super) fn use_overlay_image(&self, path: PathBuf, cx: &Context<Self>) {
        if !is_supported_overlay_image_path(&path) {
            return;
        }
        let file_id = self.file_queue.selected_file_id().map(str::to_string);
        cx.spawn(async move |this, cx| {
            let dimensions = cx
                .background_spawn({
                    let path = path.clone();
                    async move { load_preview_overlay_image_dimensions(path) }
                })
                .await;
            let path = path.to_string_lossy().to_string();

            this.update(cx, move |root, cx| {
                // The selection can change while the image is read.
                if root.file_queue.selected_file_id() != file_id.as_deref()
                    || !root.selected_preview_overlay_controls_enabled()
                {
                    return;
                }
                if !root.preview_ui.overlay.overlay_mode() {
                    root.begin_source_edit();
                }
                if root
                    .preview_ui
                    .overlay
                    .set_overlay_from_path(path.clone(), root.file_queue.selected_file_locked())
                    .is_none()
                {
                    return;
                }
                root.preview_ui.overlay_picker = false;
                root.preview_ui.crop_mode = false;
                root.preview_ui.draft_crop = None;
                root.preview_ui.crop_drag = None;
                root.preview_ui.overlay_dimensions_key = Some(path);
                root.preview_ui.pending_overlay_dimensions_key = None;
                root.preview_ui.overlay_image_dimensions = dimensions;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn set_selected_overlay_mode(&mut self, value: bool) -> bool {
        if !value {
            let was_editing = self.preview_ui.overlay.overlay_mode();
            let Some(next_overlay) = self.preview_ui.overlay.apply_overlay_edit() else {
                return false;
            };
            let committed = self.commit_preview_overlay(next_overlay);
            return was_editing || committed;
        }

        let change = self
            .preview_ui
            .overlay
            .set_overlay_mode(value, self.file_queue.selected_file_locked());
        self.apply_preview_overlay_mode_change(change)
    }

    pub(super) fn remove_selected_overlay(&mut self) -> bool {
        let Some(next_overlay) = self
            .preview_ui
            .overlay
            .remove_overlay(self.file_queue.selected_file_locked())
        else {
            return false;
        };

        self.clear_preview_overlay_dimensions();
        self.commit_preview_overlay(next_overlay)
    }

    pub(super) fn nudge_selected_overlay_size(
        &mut self,
        direction: OverlaySizeDirection,
        media: Option<PreviewMediaRenderState>,
    ) -> bool {
        let height_ratio = self.preview_overlay_height_ratio(media);
        let Some(overlay) = self.preview_ui.overlay.nudge_size(
            direction,
            Some(height_ratio),
            self.file_queue.selected_file_locked(),
        ) else {
            return false;
        };

        let _ = overlay;
        true
    }

    pub(super) fn set_selected_overlay_opacity(&mut self, value: f64) -> bool {
        let Some(overlay) = self
            .preview_ui
            .overlay
            .set_opacity(value, self.file_queue.selected_file_locked())
        else {
            return false;
        };

        let _ = overlay;
        true
    }

    /// `width` is a fraction of the picture's width.
    pub(super) fn set_selected_overlay_size(
        &mut self,
        width: f64,
        media: Option<PreviewMediaRenderState>,
    ) -> bool {
        let height_ratio = self.preview_overlay_height_ratio(media);
        self.preview_ui
            .overlay
            .set_size(width, height_ratio, self.file_queue.selected_file_locked())
            .is_some()
    }

    pub(super) fn apply_preview_overlay_drag(
        &mut self,
        handle: OverlayDragHandle,
        point: OverlayDragPoint,
    ) -> bool {
        if !self.selected_preview_overlay_controls_enabled() {
            return false;
        }

        if !self.preview_ui.overlay.is_dragging()
            && !self.preview_ui.overlay.begin_overlay_drag(
                handle,
                point,
                self.file_queue.selected_file_locked(),
            )
        {
            return false;
        }

        let Some(overlay) = self.preview_ui.overlay.update_overlay_drag(point) else {
            return false;
        };
        let _ = overlay;
        true
    }

    pub(super) fn end_preview_overlay_drag(&mut self) -> bool {
        let was_dragging = self.preview_ui.overlay.is_dragging();
        self.preview_ui.overlay.end_overlay_drag();
        was_dragging
    }

    pub(super) fn adjust_preview_overlay_from_keyboard_with_step(
        &mut self,
        handle: OverlayDragHandle,
        key: &str,
        media: Option<PreviewMediaRenderState>,
        large_step: bool,
    ) -> bool {
        if !self.selected_preview_overlay_controls_enabled() {
            return false;
        }
        let Some(delta) = preview_overlay_keyboard_delta(key, large_step) else {
            return false;
        };
        let Some(overlay) = self.preview_ui.overlay.overlay().cloned() else {
            return false;
        };

        let height = overlay.width * self.preview_overlay_height_ratio(media);
        let start_point = preview_overlay_keyboard_start_point(handle, &overlay, height);
        let current_point = OverlayDragPoint {
            x: start_point.x + delta.x,
            y: start_point.y + delta.y,
            width: start_point.width,
            height: start_point.height,
        };

        let mut changed = self.apply_preview_overlay_drag(handle, start_point);
        changed |= self.apply_preview_overlay_drag(handle, current_point);
        changed | self.end_preview_overlay_drag()
    }

    fn preview_overlay_height_ratio(&self, media: Option<PreviewMediaRenderState>) -> f64 {
        let overlay_ratio = self
            .preview_ui
            .overlay_image_dimensions
            .map_or(1.0, PreviewOverlayImageDimensions::height_over_width);
        let media_ratio = media.map_or(1.0, |media| {
            if media.height == 0 {
                1.0
            } else {
                f64::from(media.width) / f64::from(media.height)
            }
        });
        overlay_ratio * media_ratio
    }

    const fn apply_preview_overlay_mode_change(&mut self, change: OverlayModeChange) -> bool {
        if change.should_deactivate_crop {
            self.preview_ui.crop_mode = false;
            self.preview_ui.draft_crop = None;
            self.preview_ui.crop_drag = None;
        }
        change.changed || change.should_deactivate_crop
    }

    fn commit_preview_overlay(&mut self, overlay: Option<PreviewOverlay>) -> bool {
        let next_overlay = overlay.map(|overlay| overlay_settings_from_preview(&overlay));
        self.update_selected_config(|config| {
            let changed = config.overlay != next_overlay;
            config.overlay = next_overlay;
            changed
        })
    }

    fn selected_preview_overlay_controls_enabled(&self) -> bool {
        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        let availability = preview_control_availability(PreviewControlInput {
            metadata_status: if metadata.is_some() {
                PreviewMetadataStatus::Ready
            } else {
                PreviewMetadataStatus::Idle
            },
            source_media_kind: metadata.as_ref().map(preview_source_media_kind),
            controls_disabled: self.file_queue.selected_file_locked(),
            processing_mode: config.processing_mode,
            container: Some(config.container.as_str()),
        });

        availability.overlay_available && !self.file_queue.selected_file_locked()
    }

    fn sync_preview_overlay_dimensions(&mut self, cx: &Context<Self>) {
        let Some(path) = self
            .preview_ui
            .overlay
            .overlay()
            .map(|overlay| overlay.path.clone())
        else {
            self.clear_preview_overlay_dimensions();
            return;
        };

        if self.preview_ui.overlay_dimensions_key.as_deref() == Some(path.as_str())
            || self.preview_ui.pending_overlay_dimensions_key.as_deref() == Some(path.as_str())
        {
            return;
        }

        self.preview_ui.overlay_dimensions_key = None;
        self.preview_ui.overlay_image_dimensions = None;
        self.preview_ui.pending_overlay_dimensions_key = Some(path.clone());
        cx.spawn(async move |this, cx| {
            let path_for_loader = PathBuf::from(&path);
            let dimensions = cx
                .background_spawn(
                    async move { load_preview_overlay_image_dimensions(path_for_loader) },
                )
                .await;

            this.update(cx, move |root, cx| {
                if root.preview_ui.pending_overlay_dimensions_key.as_deref() != Some(path.as_str())
                {
                    return;
                }

                root.preview_ui.pending_overlay_dimensions_key = None;
                root.preview_ui.overlay_dimensions_key = Some(path);
                root.preview_ui.overlay_image_dimensions = dimensions;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn clear_preview_overlay_dimensions(&mut self) {
        self.preview_ui.overlay_dimensions_key = None;
        self.preview_ui.pending_overlay_dimensions_key = None;
        self.preview_ui.overlay_image_dimensions = None;
    }

    pub(super) fn toggle_selected_crop_mode(&mut self) -> bool {
        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        if !preview_crop_controls_enabled(
            metadata.as_ref(),
            config,
            self.file_queue.selected_file_locked(),
        ) {
            return false;
        }

        let applied_crop = crop_rect_from_settings(config.crop.as_ref(), config);
        let crop_aspect = config
            .crop
            .as_ref()
            .and_then(|crop| crop.aspect_ratio.clone())
            .unwrap_or_else(|| "free".to_string());

        self.preview_ui.crop_detect = CropDetectState::Idle;
        if self.preview_ui.crop_mode {
            self.preview_ui.crop_mode = false;
            self.preview_ui.draft_crop = None;
            self.preview_ui.crop_drag = None;
            return true;
        }

        self.finish_overlay_editor();
        self.begin_source_edit();
        self.preview_ui.crop_mode = true;
        self.preview_ui.draft_crop = Some(applied_crop.unwrap_or_else(default_crop_rect));
        self.preview_ui.crop_aspect = crop_aspect;
        true
    }
    pub(super) fn select_preview_crop_aspect(&mut self, aspect_id: &str) -> bool {
        if !self.preview_ui.crop_mode || !is_known_crop_aspect(aspect_id) {
            return false;
        }

        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        let rotation = config.rotation.clone();
        let flip_horizontal = config.flip_horizontal;
        let flip_vertical = config.flip_vertical;
        let Some(dimensions) = crop_base_dimensions(metadata.as_ref(), &rotation) else {
            return false;
        };
        let preview_rotation = PreviewRotation::from(rotation.as_str());

        let previous_aspect = self.preview_ui.crop_aspect.clone();
        let previous_rect = self.preview_ui.draft_crop;
        self.preview_ui.crop_aspect = aspect_id.to_string();
        if let Some(rect) = self.preview_ui.draft_crop {
            self.preview_ui.draft_crop = Some(aspect_value(aspect_id).map_or_else(
                || clamp_rect(rect),
                |ratio| {
                    let visual_rect = clamp_rect(transform_crop_rect(
                        rect,
                        preview_rotation,
                        flip_horizontal,
                        flip_vertical,
                        false,
                    ));
                    let adjusted_visual_rect = clamp_rect(adjust_rect_to_ratio(
                        visual_rect,
                        ratio,
                        f64::from(dimensions.width),
                        f64::from(dimensions.height),
                        false,
                    ));
                    clamp_rect(transform_crop_rect(
                        adjusted_visual_rect,
                        preview_rotation,
                        flip_horizontal,
                        flip_vertical,
                        true,
                    ))
                },
            ));
        }

        previous_aspect != self.preview_ui.crop_aspect
            || previous_rect != self.preview_ui.draft_crop
    }
    pub(super) fn reset_preview_crop_selection(&mut self) -> bool {
        if !self.preview_ui.crop_mode {
            return false;
        }

        let previous_rect = self.preview_ui.draft_crop;
        let previous_aspect = self.preview_ui.crop_aspect.clone();
        self.preview_ui.draft_crop = Some(if self.preview_ui.draft_crop.is_some() {
            full_crop_rect()
        } else {
            default_crop_rect()
        });
        self.preview_ui.crop_aspect = "free".to_string();
        previous_rect != self.preview_ui.draft_crop
            || previous_aspect != self.preview_ui.crop_aspect
    }
    pub(super) fn apply_selected_crop(&mut self) -> bool {
        if !self.preview_ui.crop_mode {
            return false;
        }
        let Some(draft_crop) = self.preview_ui.draft_crop else {
            return false;
        };

        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        if preview_crop_source_dimensions(metadata.as_ref(), &config.rotation).is_none() {
            return false;
        }

        let next_crop = if crop_rect_is_full(draft_crop) {
            None
        } else {
            crop_settings_from_rect(
                draft_crop,
                &self.preview_ui.crop_aspect,
                &config.rotation,
                config.flip_horizontal,
                config.flip_vertical,
                metadata.as_ref(),
            )
        };
        let cleared_crop = next_crop.is_none();

        let _config_changed = self.update_selected_config(|config| {
            let changed = config.crop != next_crop;
            config.crop = next_crop;
            changed
        });
        self.preview_ui.crop_mode = false;
        self.preview_ui.draft_crop = None;
        self.preview_ui.crop_drag = None;
        if cleared_crop {
            self.preview_ui.crop_aspect = "free".to_string();
        }
        true
    }
    pub(super) fn rotate_selected_preview(&mut self) -> bool {
        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        if !preview_transform_controls_enabled(
            metadata.as_ref(),
            config,
            self.file_queue.selected_file_locked(),
        ) {
            return false;
        }

        let next_rotation = next_rotation(&config.rotation);
        let applied_crop = crop_rect_from_settings(config.crop.as_ref(), config);
        let aspect_id = crop_aspect_id(config.crop.as_ref()).to_string();
        let flip_horizontal = config.flip_horizontal;
        let flip_vertical = config.flip_vertical;
        let next_crop = applied_crop.and_then(|rect| {
            crop_settings_from_rect(
                rect,
                &aspect_id,
                &next_rotation,
                flip_horizontal,
                flip_vertical,
                metadata.as_ref(),
            )
        });

        self.update_selected_config(|config| {
            let changed = config.rotation != next_rotation
                || (applied_crop.is_some() && config.crop != next_crop);
            config.rotation = next_rotation;
            if applied_crop.is_some() {
                config.crop = next_crop;
            }
            changed
        })
    }
    pub(super) fn toggle_selected_flip(&mut self, axis: FlipAxis) -> bool {
        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        if !preview_transform_controls_enabled(
            metadata.as_ref(),
            config,
            self.file_queue.selected_file_locked(),
        ) {
            return false;
        }

        let next_flip_horizontal = if axis == FlipAxis::Horizontal {
            !config.flip_horizontal
        } else {
            config.flip_horizontal
        };
        let next_flip_vertical = if axis == FlipAxis::Vertical {
            !config.flip_vertical
        } else {
            config.flip_vertical
        };
        let applied_crop = crop_rect_from_settings(config.crop.as_ref(), config);
        let aspect_id = crop_aspect_id(config.crop.as_ref()).to_string();
        let rotation = config.rotation.clone();
        let next_crop = applied_crop.and_then(|rect| {
            crop_settings_from_rect(
                rect,
                &aspect_id,
                &rotation,
                next_flip_horizontal,
                next_flip_vertical,
                metadata.as_ref(),
            )
        });

        self.update_selected_config(|config| {
            let changed = config.flip_horizontal != next_flip_horizontal
                || config.flip_vertical != next_flip_vertical
                || (applied_crop.is_some() && config.crop != next_crop);
            config.flip_horizontal = next_flip_horizontal;
            config.flip_vertical = next_flip_vertical;
            if applied_crop.is_some() {
                config.crop = next_crop;
            }
            changed
        })
    }
    pub(super) fn apply_preview_crop_drag(
        &mut self,
        handle: DragHandle,
        point: PreviewPoint,
    ) -> bool {
        if !self.preview_ui.crop_mode {
            return false;
        }
        let Some(current_rect) = self.preview_ui.draft_crop else {
            return false;
        };

        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        let rotation = config.rotation.clone();
        let flip_horizontal = config.flip_horizontal;
        let flip_vertical = config.flip_vertical;
        let Some(dimensions) = crop_base_dimensions(metadata.as_ref(), &rotation) else {
            return false;
        };
        let preview_rotation = PreviewRotation::from(rotation.as_str());

        let drag_state = match self.preview_ui.crop_drag {
            Some(state) if state.handle == handle => state,
            _ => {
                let state = PreviewCropDragState {
                    handle,
                    start_rect: current_rect,
                    start_point: point,
                };
                self.preview_ui.crop_drag = Some(state);
                state
            }
        };

        let visual_start_rect = clamp_rect(transform_crop_rect(
            drag_state.start_rect,
            preview_rotation,
            flip_horizontal,
            flip_vertical,
            false,
        ));
        let visual_next_rect =
            crate::preview::apply_visual_crop_drag(crate::preview::VisualCropDrag {
                start_rect: visual_start_rect,
                handle,
                start_point: drag_state.start_point,
                current_point: point,
                aspect_id: &self.preview_ui.crop_aspect,
                source_width: f64::from(dimensions.width),
                source_height: f64::from(dimensions.height),
                is_side_rotation: false,
            });
        let next_rect = if visual_next_rect == visual_start_rect {
            drag_state.start_rect
        } else {
            clamp_rect(transform_crop_rect(
                visual_next_rect,
                preview_rotation,
                flip_horizontal,
                flip_vertical,
                true,
            ))
        };
        let changed = self.preview_ui.draft_crop != Some(next_rect);
        self.preview_ui.draft_crop = Some(next_rect);
        changed
    }
    pub(super) const fn end_preview_crop_drag(&mut self) -> bool {
        let had_drag = self.preview_ui.crop_drag.is_some();
        self.preview_ui.crop_drag = None;
        had_drag
    }

    pub(super) fn adjust_preview_crop_from_keyboard_with_step(
        &mut self,
        handle: DragHandle,
        key: &str,
        large_step: bool,
    ) -> bool {
        if !self.preview_ui.crop_mode {
            return false;
        }
        let Some(current_rect) = self.preview_ui.draft_crop else {
            return false;
        };
        let Some(delta) = preview_crop_keyboard_delta(handle, key, large_step) else {
            return false;
        };

        let metadata = self.selected_source_metadata();
        let Some(config) = self.selected_config() else {
            return false;
        };
        let rotation = config.rotation.clone();
        let flip_horizontal = config.flip_horizontal;
        let flip_vertical = config.flip_vertical;
        let Some(dimensions) = crop_base_dimensions(metadata.as_ref(), &rotation) else {
            return false;
        };
        let preview_rotation = PreviewRotation::from(rotation.as_str());
        let visual_rect = clamp_rect(transform_crop_rect(
            current_rect,
            preview_rotation,
            flip_horizontal,
            flip_vertical,
            false,
        ));
        let visual_next_rect =
            crate::preview::apply_visual_crop_drag(crate::preview::VisualCropDrag {
                start_rect: visual_rect,
                handle,
                start_point: PreviewPoint { x: 0.0, y: 0.0 },
                current_point: delta,
                aspect_id: &self.preview_ui.crop_aspect,
                source_width: f64::from(dimensions.width),
                source_height: f64::from(dimensions.height),
                is_side_rotation: false,
            });
        let next_rect = if visual_next_rect == visual_rect {
            current_rect
        } else {
            clamp_rect(transform_crop_rect(
                visual_next_rect,
                preview_rotation,
                flip_horizontal,
                flip_vertical,
                true,
            ))
        };
        let changed = self.preview_ui.draft_crop != Some(next_rect);
        self.preview_ui.draft_crop = Some(next_rect);
        changed
    }

    pub(super) fn apply_preview_timeline_drag(
        &mut self,
        target: TimelineDragTarget,
        percent: f64,
    ) -> bool {
        self.apply_preview_timeline_drag_internal(target, percent, None)
    }

    pub(super) fn apply_preview_timeline_drag_with_context(
        &mut self,
        target: TimelineDragTarget,
        percent: f64,
        cx: &Context<Self>,
    ) -> bool {
        self.apply_preview_timeline_drag_internal(target, percent, Some(cx))
    }

    fn apply_preview_timeline_drag_internal(
        &mut self,
        target: TimelineDragTarget,
        percent: f64,
        cx: Option<&Context<Self>>,
    ) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }

        if self.preview_ui.playback.dragging().is_none() {
            if target == TimelineDragTarget::Scrub {
                self.preview_ui.transport.scrub.reset();
                let (command, _) = self
                    .update_project_playhead(PlayheadChange::Scrub, |playback| {
                        playback.seek_to_percent(percent)
                    });
                if command.pause && self.trim_preview_seek_available() {
                    self.preview_ui.transport.scrub.pause_before_next_seek();
                }
                self.apply_preview_command_to_local_state(command);
                if let Some(preview_seek_to) = command.seek_to {
                    self.queue_trim_preview_seek(preview_seek_to, cx);
                }
                return true;
            }

            if !self.preview_ui.playback.begin_handle_drag(target) {
                return false;
            }
            let was_playing = self.preview_ui.playback.is_playing();
            if self.trim_preview_seek_available() {
                self.preview_ui
                    .transport
                    .scrub
                    .begin_drag(self.preview_ui.playback.current_time());
                if was_playing {
                    self.preview_ui.transport.scrub.pause_before_next_seek();
                }
            }
            if was_playing {
                self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, cx);
            }
        }

        let trigger = if target == TimelineDragTarget::Scrub {
            PlayheadChange::Scrub
        } else {
            PlayheadChange::Handle
        };
        let (update, _) =
            self.update_project_playhead(trigger, |playback| playback.drag_to_percent(percent));
        self.apply_preview_command_to_local_state(update.command);
        if let Some(preview_seek_to) = update.preview_seek_to {
            self.queue_trim_preview_seek(preview_seek_to, cx);
        }
        true
    }

    pub(in crate::app) fn set_preview_timeline_track_bounds(&mut self, bounds: Bounds<Pixels>) {
        self.preview_ui.timeline_track_bounds = Some(bounds);
        // Fit the first project layout once, then preserve the scale while clips change.
        if !self.project.clips.is_empty() && self.preview_ui.project_timeline_view.is_none() {
            self.preview_ui.project_timeline_view = Some(self.project_timeline_view());
        }
    }

    #[cfg(test)]
    pub(super) fn commit_preview_timeline_seek_at_position(
        &mut self,
        position: Point<Pixels>,
    ) -> bool {
        self.commit_preview_timeline_seek_at_position_internal(position, None)
    }

    pub(super) fn commit_preview_timeline_seek_at_position_with_context(
        &mut self,
        position: Point<Pixels>,
        cx: &Context<Self>,
    ) -> bool {
        self.commit_preview_timeline_seek_at_position_internal(position, Some(cx))
    }

    fn commit_preview_timeline_seek_at_position_internal(
        &mut self,
        position: Point<Pixels>,
        cx: Option<&Context<Self>>,
    ) -> bool {
        let Some(bounds) = self.preview_ui.timeline_track_bounds else {
            return false;
        };
        if !self.preview_timeline_enabled() {
            return false;
        }

        let percent = timeline_slider_percent_from_bounds(position, bounds);
        self.seek_project_percent(percent, PlayheadChange::Seek(None), cx)
    }

    pub(super) fn seek_project_percent(
        &mut self,
        percent: f64,
        trigger: PlayheadChange,
        cx: Option<&Context<Self>>,
    ) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }
        let (command, _) = self
            .update_project_playhead(trigger, |playback| playback.seek_once_to_percent(percent));
        self.apply_preview_media_command(command, true, cx)
    }

    #[cfg(test)]
    pub(super) fn end_preview_timeline_drag(&mut self) -> bool {
        self.end_preview_timeline_drag_internal(None)
    }

    pub(super) fn end_preview_timeline_drag_with_context(&mut self, cx: &Context<Self>) -> bool {
        self.end_preview_timeline_drag_internal(Some(cx))
    }

    fn end_preview_timeline_drag_internal(&mut self, cx: Option<&Context<Self>>) -> bool {
        if self.preview_ui.playback.dragging().is_none() {
            return false;
        }

        let was_trim_drag = self
            .preview_ui
            .playback
            .dragging()
            .is_some_and(|target| target != TimelineDragTarget::Scrub);
        let end = self.preview_ui.playback.end_drag();
        let mut changed = self.apply_preview_media_command(end.command, true, cx);
        if let Some(trim) = end.trim {
            changed |= self.update_selected_config(|config| {
                apply_trim_times(config, trim.start_time, trim.end_time)
            });
        }
        if let Some(cuts) = end.cuts {
            changed |= self.update_selected_config(|config| apply_cut_segments(config, cuts));
        }
        if was_trim_drag {
            changed |= self.finish_trim_preview_seek(cx);
        }
        changed
    }

    pub(super) fn adjust_preview_timeline_from_keyboard_with_context(
        &mut self,
        target: TimelineDragTarget,
        key: &str,
        cx: &Context<Self>,
    ) -> bool {
        self.adjust_preview_timeline_from_keyboard_internal(target, key, Some(cx))
    }

    fn adjust_preview_timeline_from_keyboard_internal(
        &mut self,
        target: TimelineDragTarget,
        key: &str,
        cx: Option<&Context<Self>>,
    ) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }

        let duration = self.preview_ui.playback.duration();
        let current_time = match target {
            TimelineDragTarget::Start => self.preview_ui.playback.start_value(),
            TimelineDragTarget::End => self.preview_ui.playback.end_value(),
            TimelineDragTarget::Scrub => self.preview_ui.playback.current_time(),
            TimelineDragTarget::CutStart(index) => {
                let Some(cut) = self.preview_ui.playback.cuts().get(index) else {
                    return false;
                };
                cut.start
            }
            TimelineDragTarget::CutEnd(index) => {
                let Some(cut) = self.preview_ui.playback.cuts().get(index) else {
                    return false;
                };
                cut.end
            }
            // Regions are pointer-only; their edges carry the keyboard controls.
            TimelineDragTarget::CutMove(_) => return false,
        };
        let Some(next_time) = timeline_keyboard_time_for_key(current_time, duration, key) else {
            return false;
        };
        let percent = next_time / duration;

        if target == TimelineDragTarget::Scrub {
            let (command, _) = self
                .update_project_playhead(PlayheadChange::Seek(None), |playback| {
                    playback.seek_once_to_percent(percent)
                });
            let changed = self.apply_preview_media_command(command, true, cx);
            return changed;
        }

        self.apply_preview_timeline_drag(target, percent)
            | self.end_preview_timeline_drag_internal(cx)
    }

    /// Removes the segment under the playhead, or starts a new one there.
    pub(super) fn toggle_preview_cut_at_playhead(&mut self) -> bool {
        let playback = &self.preview_ui.playback;
        let removing = playback.cut_index_at(playback.current_time()).is_some();
        let allowed = if removing {
            self.preview_timeline_enabled()
        } else {
            self.preview_cut_enabled()
        };
        if !allowed {
            return false;
        }

        let Some(cuts) = self.preview_ui.playback.toggle_cut_at_playhead() else {
            return false;
        };
        self.update_selected_config(|config| apply_cut_segments(config, cuts))
    }

    pub(super) fn skip_preview_seconds(&mut self, seconds: f64, cx: &Context<Self>) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }
        let duration = self.preview_ui.playback.duration();
        if duration <= 0.0 {
            return false;
        }
        let time = (self.preview_ui.playback.current_time() + seconds).clamp(0.0, duration);
        let (command, _) = self.update_project_playhead(PlayheadChange::Seek(None), |playback| {
            playback.seek_once_to_percent(time / duration)
        });
        self.apply_preview_media_command(command, true, Some(cx))
    }

    pub(super) fn seek_adjacent_clip_start(&mut self, forward: bool, cx: &Context<Self>) -> bool {
        if self.preview_ui.crop_mode
            || self.preview_ui.overlay.overlay_mode()
            || !self.preview_timeline_enabled()
        {
            return false;
        }

        let current = self.project_playhead_seconds();
        let duration = self.preview_ui.playback.duration();
        let starts = self
            .project
            .clips
            .iter()
            .map(|clip| Duration::from_millis(clip.offset_millis).as_secs_f64())
            .filter(|&start| start <= duration);
        let target = if forward {
            starts
                .filter(|&start| start > current)
                .min_by(f64::total_cmp)
        } else {
            starts
                .filter(|&start| start < current)
                .max_by(f64::total_cmp)
        };
        let Some(time) = target else {
            return false;
        };
        let (command, _) = self.update_project_playhead(PlayheadChange::Seek(None), |playback| {
            playback.seek_once_to_time(time)
        });
        let changed = self.apply_preview_media_command(command, true, Some(cx));
        if changed {
            self.reveal_project_playhead();
        }
        changed
    }

    pub(super) fn toggle_preview_playback_with_context(&mut self, cx: &Context<Self>) -> bool {
        self.toggle_preview_playback_internal(Some(cx))
    }

    fn toggle_preview_playback_internal(&mut self, cx: Option<&Context<Self>>) -> bool {
        if !self.preview_timeline_enabled() {
            return false;
        }

        let command = self.preview_ui.playback.toggle_play();
        if command.play && self.project.enabled {
            self.reveal_project_playhead();
        }
        self.apply_preview_media_command(command, true, cx)
    }

    fn trim_preview_seek_available(&self) -> bool {
        self.preview_ui.session.is_some()
            && self.selected_source_metadata().is_some_and(|metadata| {
                preview_source_media_kind(&metadata) == SourceMediaKind::Video
            })
    }

    pub(super) fn queue_trim_preview_seek(
        &mut self,
        seconds: f64,
        cx: Option<&Context<Self>>,
    ) -> bool {
        if !seconds.is_finite() || !self.trim_preview_seek_available() {
            return false;
        }

        self.preview_ui.transport.scrub.queue(seconds);
        if let Some(cx) = cx {
            self.start_preview_transport_worker(cx);
        }
        true
    }

    pub(super) fn finish_trim_preview_seek(&mut self, cx: Option<&Context<Self>>) -> bool {
        if !self.preview_ui.transport.scrub.finish() {
            return false;
        }
        if let Some(cx) = cx {
            self.start_preview_transport_worker(cx);
        }
        true
    }

    fn start_preview_transport_worker(&mut self, cx: &Context<Self>) {
        let Some(session) = self.preview_ui.session.clone() else {
            return;
        };
        let Some(epoch) = self.preview_ui.transport.start_worker() else {
            return;
        };

        cx.spawn(async move |this, cx| {
            loop {
                let request = this
                    .update(cx, |root, _| {
                        root.preview_ui.transport.take_next(epoch, &session)
                    })
                    .ok()
                    .flatten();
                let Some(request) = request else {
                    break;
                };

                let started_at = Instant::now();
                let stamp = request.stamp;
                let result = cx
                    .background_spawn({
                        let session = Arc::clone(&session);
                        async move { request.run(&session) }
                    })
                    .await;

                this.update(cx, move |root, cx| {
                    let completion = root.preview_ui.transport.complete(stamp);
                    if let Some(scrub_generation) = completion.scrub_cooldown {
                        let delay = TRIM_PREVIEW_SEEK_INTERVAL.saturating_sub(started_at.elapsed());
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(delay).await;
                            this.update(cx, |root, cx| {
                                if root
                                    .preview_ui
                                    .transport
                                    .end_scrub_cooldown(epoch, scrub_generation)
                                {
                                    root.start_preview_transport_worker(cx);
                                }
                            })
                            .ok();
                        })
                        .detach();
                    }
                    if !completion.publish {
                        return;
                    }

                    root.apply_preview_transport_result(result, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    fn apply_preview_transport_result(
        &mut self,
        result: Result<(), PreviewEngineError>,
        cx: &mut Context<Self>,
    ) {
        self.preview_ui.runtime_error = result.err().map(|error| error.to_string());
        if self.preview_ui.runtime_error.is_none() {
            self.schedule_preview_frame_tick(cx);
        }
        cx.notify();
    }

    pub(super) fn apply_preview_media_command(
        &mut self,
        command: PlaybackMediaCommand,
        precise_seek: bool,
        cx: Option<&Context<Self>>,
    ) -> bool {
        self.clear_cleanup_preview();
        self.project.livestream.clear_playing();
        if command.seek_to.is_some() || command.play {
            self.preview_ui.preview_axis_time = None;
        }
        let Some(session) = self.preview_ui.session.clone() else {
            return self.apply_preview_command_to_local_state(command);
        };

        if let Some(request) =
            self.preview_ui
                .transport
                .issue_discrete(&session, command, precise_seek)
            && !self.dispatch_preview_request(&session, request, cx)
        {
            return false;
        }

        self.apply_preview_command_to_local_state(command)
    }

    /// Runs `request` inline without a context, or queues it for the transport
    /// worker. Returns false when an inline run failed.
    fn dispatch_preview_request(
        &mut self,
        session: &PreviewSession,
        request: preview_transport::TransportRequest,
        cx: Option<&Context<Self>>,
    ) -> bool {
        let transport = &mut self.preview_ui.transport;
        if let Some(request) = transport.dispatch_discrete(request, cx.is_some()) {
            let stamp = request.stamp;
            let result = request.run(session);
            transport.complete(stamp);
            self.preview_ui.runtime_error = result.err().map(|error| error.to_string());
            return self.preview_ui.runtime_error.is_none();
        }
        if let Some(cx) = cx {
            self.start_preview_transport_worker(cx);
        }
        true
    }

    pub(super) const fn preview_playback_rate(&self) -> f64 {
        self.preview_ui.playback_rate
    }

    /// Steps the preview speed through [`PREVIEW_PLAYBACK_RATES`], wrapping at
    /// either end. Only the preview plays faster; clip speeds are untouched.
    pub(super) fn cycle_preview_playback_rate(
        &mut self,
        forward: bool,
        cx: Option<&Context<Self>>,
    ) -> bool {
        let rate = next_preview_playback_rate(self.preview_ui.playback_rate, forward);
        self.preview_ui.playback_rate = rate;
        // Always issue: earlier rate changes may still be queued ahead of this one.
        self.issue_preview_playback_rate(cx);
        true
    }

    /// Sets the preview speed directly, for controls that show every rate.
    pub(super) fn set_preview_playback_rate(&mut self, rate: f64, cx: Option<&Context<Self>>) {
        self.preview_ui.playback_rate = rate;
        self.issue_preview_playback_rate(cx);
    }

    /// Catches a new session up with a rate chosen while it was starting.
    fn sync_preview_playback_rate(&mut self, cx: &Context<Self>) {
        if self.preview_ui.session.as_ref().is_some_and(|session| {
            (session.playback_rate() - self.preview_ui.playback_rate).abs() >= f64::EPSILON
        }) {
            self.issue_preview_playback_rate(Some(cx));
        }
    }

    fn issue_preview_playback_rate(&mut self, cx: Option<&Context<Self>>) {
        let rate = self.preview_ui.playback_rate;
        let Some(session) = self.preview_ui.session.clone() else {
            return;
        };
        let request = self
            .preview_ui
            .transport
            .issue_playback_rate(&session, rate);
        self.dispatch_preview_request(&session, request, cx);
    }

    fn apply_preview_command_to_local_state(&mut self, command: PlaybackMediaCommand) -> bool {
        if command.pause {
            self.preview_ui.playback.handle_pause();
        }
        if command.play {
            self.update_project_playhead(PlayheadChange::Play, PreviewPlaybackState::handle_play);
        }
        command.pause || command.play || command.seek_to.is_some()
    }

    pub(super) fn preview_timeline_enabled(&self) -> bool {
        if self.project.enabled {
            return !self.is_processing && self.project_duration() > 0.0;
        }
        self.selected_preview_control_availability()
            .is_some_and(|availability| !availability.trim_disabled)
            && self.preview_ui.playback.duration() > 0.0
    }

    fn preview_cut_enabled(&self) -> bool {
        if self.project.enabled {
            return false;
        }
        self.selected_preview_control_availability()
            .is_some_and(|availability| availability.cut_available)
            && self.preview_ui.playback.duration() > 0.0
    }

    fn selected_preview_control_availability(&self) -> Option<PreviewControlAvailability> {
        let metadata = self.selected_source_metadata();
        let config = self.selected_config()?;
        Some(preview_control_availability(PreviewControlInput {
            metadata_status: if metadata.is_some() {
                PreviewMetadataStatus::Ready
            } else {
                PreviewMetadataStatus::Idle
            },
            source_media_kind: metadata.as_ref().map(preview_source_media_kind),
            controls_disabled: self.file_queue.selected_file_locked(),
            processing_mode: config.processing_mode,
            container: Some(config.container.as_str()),
        }))
    }
}

fn preview_runtime_request(
    selected_file: &FileItem,
    metadata_entry: &SourceMetadataEntry,
    include_applied_crop: bool,
    include_committed_overlay: bool,
    preview_dimensions: PreviewRuntimeDimensions,
) -> Option<PreviewRuntimeRequest> {
    if metadata_entry.status != MetadataStatus::Ready {
        return None;
    }

    let metadata = metadata_entry.metadata.as_ref()?;
    let source_kind = engine_source_kind(metadata);
    let duration_seconds = preview_duration_seconds(Some(metadata));
    let (source_width, source_height) = valid_preview_dimensions(metadata.width, metadata.height);
    let mut preview_config = selected_file.config.clone();
    if !include_applied_crop {
        preview_config.crop = None;
    }
    if !include_committed_overlay {
        preview_config.overlay = None;
    }
    let core_config = core_config_from_gpui(&preview_config);
    let presentation = PreviewRenderPresentation::default();
    let selected_audio_track = preview_selected_audio_track(&preview_config, metadata);
    let key = PreviewRuntimeKey {
        file_id: selected_file.id.clone(),
        path: selected_file.path.clone(),
        source_kind,
        source_width,
        source_height,
        duration_millis: rounded_f64_to_u64(duration_seconds * 1000.0),
        preview_dimensions,
        visual_hash: preview_visual_hash(&preview_config),
        audio_hash: preview_audio_hash(&preview_config, selected_audio_track),
    };
    let config = PreviewSessionConfig {
        file_id: key.file_id.clone(),
        path: PathBuf::from(&selected_file.path),
        source_kind,
        source_width,
        source_height,
        selected_audio_track,
        duration_seconds,
        max_width: preview_dimensions.max_width,
        max_height: preview_dimensions.max_height,
        fps: DEFAULT_PREVIEW_FPS,
        playback_rate: 1.0,
        conversion_config: core_config,
    };

    Some(PreviewRuntimeRequest {
        key,
        config,
        presentation,
    })
}

pub(super) fn preview_runtime_dimensions(
    canvas_bounds: Option<Bounds<Pixels>>,
    target_zoom: f64,
) -> PreviewRuntimeDimensions {
    let Some(bounds) = canvas_bounds else {
        return default_preview_runtime_dimensions();
    };
    let canvas_width = f64::from(bounds.size.width.as_f32());
    let canvas_height = f64::from(bounds.size.height.as_f32());
    if canvas_width <= 0.0 || canvas_height <= 0.0 {
        return default_preview_runtime_dimensions();
    }

    let zoom = if target_zoom.is_finite() {
        target_zoom.max(1.0)
    } else {
        1.0
    };
    // Projects render onto the whole frame, so it needs the stage's exact shape. Any other
    // shape would show bars around the picture.
    let stage_width = canvas_width.max(canvas_height * 16.0 / 9.0);
    let max_width = quantized_preview_dimension(stage_width * zoom * PREVIEW_ADAPTIVE_SCALE)
        .clamp(PREVIEW_MIN_ADAPTIVE_WIDTH, DEFAULT_PREVIEW_MAX_WIDTH);
    PreviewRuntimeDimensions {
        max_width,
        max_height: max_width / 16 * 9,
    }
}

const fn default_preview_runtime_dimensions() -> PreviewRuntimeDimensions {
    PreviewRuntimeDimensions {
        max_width: DEFAULT_PREVIEW_MAX_WIDTH,
        max_height: DEFAULT_PREVIEW_MAX_HEIGHT,
    }
}

fn quantized_preview_dimension(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let quantum = f64::from(PREVIEW_DIMENSION_QUANTUM);
    let quantized = (value / quantum).ceil() * quantum;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "preview dimensions are finite and clamped before use"
    )]
    {
        quantized.min(f64::from(u32::MAX)) as u32
    }
}

fn preview_visual_hash(config: &ConversionConfig) -> u64 {
    let mut state = DefaultHasher::new();
    config.rotation.hash(&mut state);
    config.flip_horizontal.hash(&mut state);
    config.flip_vertical.hash(&mut state);
    config.resolution.hash(&mut state);
    config.custom_width.hash(&mut state);
    config.custom_height.hash(&mut state);
    config.scaling_algorithm.hash(&mut state);
    config.fps.hash(&mut state);
    hash_crop(config.crop.as_ref(), &mut state);
    hash_overlay(config.overlay.as_ref(), &mut state);
    hash_video_filters(&config.video_filters, &mut state);
    config.gif_colors.hash(&mut state);
    config.gif_dither.hash(&mut state);
    state.finish()
}

fn preview_audio_hash(config: &ConversionConfig, selected_audio_track: Option<u32>) -> u64 {
    let mut state = DefaultHasher::new();
    selected_audio_track.hash(&mut state);
    for track in &config.external_audio_tracks {
        track.path.hash(&mut state);
        track.duration_millis.hash(&mut state);
        track.offset_millis.hash(&mut state);
        track.muted.hash(&mut state);
    }
    config.audio_volume.hash(&mut state);
    config.audio_normalize.hash(&mut state);
    hash_audio_filters(&config.audio_filters, &mut state);
    state.finish()
}

const fn preview_runtime_hash_changed(
    current: &PreviewRuntimeKey,
    next: &PreviewRuntimeKey,
) -> bool {
    current.visual_hash != next.visual_hash || current.audio_hash != next.audio_hash
}

fn hash_video_filters(filters: &VideoFiltersConfig, state: &mut DefaultHasher) {
    hash_filter_value(&filters.color.brightness, state);
    hash_filter_value(&filters.color.contrast, state);
    hash_filter_value(&filters.color.saturation, state);
    hash_filter_value(&filters.color.gamma, state);
    hash_filter_value(&filters.hue, state);
    hash_filter_value(&filters.temperature, state);
    hash_filter_value(&filters.sharpen, state);
    hash_filter_value(&filters.gaussian_blur, state);
    filters.denoise_enabled.hash(state);
    if filters.denoise_enabled {
        filters.denoise_strength.hash(state);
    }
    hash_filter_value(&filters.deband, state);
    hash_filter_value(&filters.vignette, state);
    filters.grayscale.hash(state);
    filters.deinterlace.hash(state);
}

fn hash_audio_filters(filters: &AudioFiltersConfig, state: &mut DefaultHasher) {
    filters.compressor_enabled.hash(state);
    if filters.compressor_enabled {
        filters.compressor_strength.hash(state);
    }
    hash_filter_value(&filters.limiter, state);
    hash_filter_value(&filters.bass, state);
    hash_filter_value(&filters.treble, state);
    hash_filter_value(&filters.high_pass, state);
    hash_filter_value(&filters.low_pass, state);
    hash_filter_value(&filters.noise_reduction, state);
    hash_filter_value(&filters.de_esser, state);
    hash_filter_value(&filters.stereo_width, state);
}

fn hash_filter_value<T: Hash>(filter: &FilterValue<T>, state: &mut DefaultHasher) {
    filter.enabled.hash(state);
    if filter.enabled {
        filter.value.hash(state);
    }
}

fn hash_crop(crop: Option<&CropSettings>, state: &mut DefaultHasher) {
    let Some(crop) = crop else {
        false.hash(state);
        return;
    };

    crop.enabled.hash(state);
    crop.x.hash(state);
    crop.y.hash(state);
    crop.width.hash(state);
    crop.height.hash(state);
    crop.source_width.hash(state);
    crop.source_height.hash(state);
    crop.aspect_ratio.hash(state);
}

fn hash_overlay(overlay: Option<&OverlaySettings>, state: &mut DefaultHasher) {
    let Some(overlay) = overlay else {
        false.hash(state);
        return;
    };

    overlay.enabled.hash(state);
    overlay.path.hash(state);
    overlay.x.to_bits().hash(state);
    overlay.y.to_bits().hash(state);
    overlay.width.to_bits().hash(state);
    overlay.opacity.to_bits().hash(state);
    overlay.anchor.hash(state);
}

fn engine_source_kind(metadata: &SourceMetadata) -> EnginePreviewSourceKind {
    match metadata.source_kind() {
        SourceKind::Video => EnginePreviewSourceKind::Video,
        SourceKind::Audio => EnginePreviewSourceKind::Audio,
        SourceKind::Image => EnginePreviewSourceKind::Image,
    }
}

fn preview_selected_audio_track(
    config: &ConversionConfig,
    metadata: &SourceMetadata,
) -> Option<u32> {
    config.selected_audio_tracks.iter().copied().find(|index| {
        metadata
            .audio_tracks
            .iter()
            .any(|track| track.index == *index)
    })
}

fn preview_overlay_from_settings(settings: &OverlaySettings) -> PreviewOverlay {
    PreviewOverlay {
        enabled: settings.enabled,
        path: settings.path.clone(),
        x: settings.x,
        y: settings.y,
        width: settings.width,
        opacity: settings.opacity,
        anchor: settings.anchor.clone(),
    }
}

fn overlay_settings_from_preview(overlay: &PreviewOverlay) -> OverlaySettings {
    OverlaySettings {
        enabled: overlay.enabled,
        path: overlay.path.clone(),
        x: overlay.x,
        y: overlay.y,
        width: overlay.width,
        opacity: overlay.opacity,
        anchor: overlay.anchor.clone(),
    }
}

fn load_preview_overlay_image_dimensions(path: PathBuf) -> Option<PreviewOverlayImageDimensions> {
    let (width, height) = image::image_dimensions(path).ok()?;
    if width == 0 || height == 0 {
        return None;
    }

    Some(PreviewOverlayImageDimensions { width, height })
}

const fn valid_preview_dimensions(
    width: Option<u32>,
    height: Option<u32>,
) -> (Option<u32>, Option<u32>) {
    match (width, height) {
        (Some(width), Some(height))
            if width >= MIN_PREVIEW_DIMENSION && height >= MIN_PREVIEW_DIMENSION =>
        {
            (Some(width), Some(height))
        }
        _ => (None, None),
    }
}

pub(in crate::app) const fn clamp_preview_canvas_zoom(value: f64) -> f64 {
    value.clamp(PREVIEW_CANVAS_MIN_ZOOM, PREVIEW_CANVAS_MAX_ZOOM)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) struct PreviewCanvasLayoutMetrics {
    pub(in crate::app) width: f64,
    pub(in crate::app) height: f64,
    pub(in crate::app) left: f64,
    pub(in crate::app) top: f64,
}

pub(in crate::app) fn preview_canvas_layout_metrics(
    viewport_width: f64,
    viewport_height: f64,
    media_width: f64,
    media_height: f64,
    zoom: f64,
    pan_x: f64,
    pan_y: f64,
) -> Option<PreviewCanvasLayoutMetrics> {
    if viewport_width <= 0.0 || viewport_height <= 0.0 || media_width <= 0.0 || media_height <= 0.0
    {
        return None;
    }

    let fit_scale = (viewport_width / media_width).min(viewport_height / media_height);
    if !fit_scale.is_finite() || fit_scale <= 0.0 {
        return None;
    }

    let width = media_width * fit_scale * zoom;
    let height = media_height * fit_scale * zoom;
    Some(PreviewCanvasLayoutMetrics {
        width,
        height,
        left: (viewport_width / 2.0) + pan_x - (width / 2.0),
        top: (viewport_height / 2.0) + pan_y - (height / 2.0),
    })
}

pub(in crate::app) fn preview_canvas_initial_zoom(
    viewport_width: f64,
    viewport_height: f64,
    media_width: f64,
    media_height: f64,
) -> Option<f64> {
    if viewport_width <= 0.0 || viewport_height <= 0.0 || media_width <= 0.0 || media_height <= 0.0
    {
        return None;
    }

    let width_scale = viewport_width / media_width;
    let height_scale = viewport_height / media_height;
    let contain_scale = width_scale.min(height_scale);
    if !contain_scale.is_finite() || contain_scale <= 0.0 {
        return None;
    }

    Some(clamp_preview_canvas_zoom(
        PREVIEW_CANVAS_INITIAL_CONTAIN_SCALE,
    ))
}

/// Preview speeds `W` steps through, slowest first.
pub(in crate::app) const PREVIEW_PLAYBACK_RATES: [f64; 3] = [1.0, 1.5, 2.0];

/// The preview speed after `current`, wrapping at either end. A rate outside
/// the list moves to the nearest listed rate in that direction.
pub(in crate::app) fn next_preview_playback_rate(current: f64, forward: bool) -> f64 {
    const EPSILON: f64 = 1e-6;
    let rates = PREVIEW_PLAYBACK_RATES;
    if forward {
        rates
            .into_iter()
            .find(|rate| *rate > current + EPSILON)
            .unwrap_or(rates[0])
    } else {
        rates
            .into_iter()
            .rev()
            .find(|rate| *rate < current - EPSILON)
            .unwrap_or(rates[rates.len() - 1])
    }
}

/// Short speed label for the preview toolbar, e.g. `1×` or `1.5×`.
pub(in crate::app) fn format_preview_playback_rate(rate: f64) -> String {
    let rounded = (rate * 100.0).round() / 100.0;
    format!("{rounded}×")
}

#[cfg(test)]
mod playback_rate_tests {
    #![expect(clippy::float_cmp, reason = "The rates are exact list entries.")]

    use super::{format_preview_playback_rate, next_preview_playback_rate};

    #[test]
    fn preview_playback_rate_cycles_both_ways_and_wraps() {
        assert_eq!(next_preview_playback_rate(1.0, true), 1.5);
        assert_eq!(next_preview_playback_rate(1.5, true), 2.0);
        assert_eq!(next_preview_playback_rate(2.0, true), 1.0);
        assert_eq!(next_preview_playback_rate(1.0, false), 2.0);
        assert_eq!(next_preview_playback_rate(2.0, false), 1.5);
        assert_eq!(next_preview_playback_rate(1.5, false), 1.0);
    }

    #[test]
    fn unlisted_preview_playback_rate_moves_to_its_neighbour() {
        assert_eq!(next_preview_playback_rate(1.25, true), 1.5);
        assert_eq!(next_preview_playback_rate(1.25, false), 1.0);
        assert_eq!(next_preview_playback_rate(3.0, true), 1.0);
    }

    #[test]
    fn preview_playback_rate_labels_drop_trailing_zeros() {
        assert_eq!(format_preview_playback_rate(1.0), "1×");
        assert_eq!(format_preview_playback_rate(1.5), "1.5×");
        assert_eq!(format_preview_playback_rate(2.0), "2×");
    }
}

const PREVIEW_KEYBOARD_NUDGE: f64 = 0.01;
const PREVIEW_KEYBOARD_LARGE_NUDGE: f64 = 0.05;

pub(in crate::app) fn preview_crop_keyboard_delta(
    handle: DragHandle,
    key: &str,
    large_step: bool,
) -> Option<PreviewPoint> {
    let step = if large_step {
        PREVIEW_KEYBOARD_LARGE_NUDGE
    } else {
        PREVIEW_KEYBOARD_NUDGE
    };
    let horizontal = matches!(
        handle,
        DragHandle::Move
            | DragHandle::East
            | DragHandle::West
            | DragHandle::NorthEast
            | DragHandle::NorthWest
            | DragHandle::SouthEast
            | DragHandle::SouthWest
    );
    let vertical = matches!(
        handle,
        DragHandle::Move
            | DragHandle::North
            | DragHandle::South
            | DragHandle::NorthEast
            | DragHandle::NorthWest
            | DragHandle::SouthEast
            | DragHandle::SouthWest
    );

    match key {
        "left" if horizontal => Some(PreviewPoint { x: -step, y: 0.0 }),
        "right" if horizontal => Some(PreviewPoint { x: step, y: 0.0 }),
        "up" if vertical => Some(PreviewPoint { x: 0.0, y: -step }),
        "down" if vertical => Some(PreviewPoint { x: 0.0, y: step }),
        _ => None,
    }
}

pub(in crate::app) fn preview_overlay_keyboard_delta(
    key: &str,
    large_step: bool,
) -> Option<PreviewPoint> {
    let step = if large_step {
        PREVIEW_KEYBOARD_LARGE_NUDGE
    } else {
        PREVIEW_KEYBOARD_NUDGE
    };
    match key {
        "left" => Some(PreviewPoint { x: -step, y: 0.0 }),
        "right" => Some(PreviewPoint { x: step, y: 0.0 }),
        "up" => Some(PreviewPoint { x: 0.0, y: -step }),
        "down" => Some(PreviewPoint { x: 0.0, y: step }),
        _ => None,
    }
}

fn preview_overlay_keyboard_start_point(
    handle: OverlayDragHandle,
    overlay: &PreviewOverlay,
    height: f64,
) -> OverlayDragPoint {
    let left = overlay.x - overlay.width / 2.0;
    let right = overlay.x + overlay.width / 2.0;
    let top = overlay.y - height / 2.0;
    let bottom = overlay.y + height / 2.0;
    let (x, y) = match handle {
        OverlayDragHandle::Move => (overlay.x, overlay.y),
        OverlayDragHandle::NorthWest => (left, top),
        OverlayDragHandle::NorthEast => (right, top),
        OverlayDragHandle::SouthEast => (right, bottom),
        OverlayDragHandle::SouthWest => (left, bottom),
    };

    OverlayDragPoint {
        x,
        y,
        width: Some(overlay.width),
        height: Some(height),
    }
}

#[cfg(test)]
pub(in crate::app) fn lerp_preview_canvas_value(current: f64, target: f64) -> f64 {
    lerp_preview_canvas_value_for_elapsed(current, target, PREVIEW_FRAME_TICK_INTERVAL)
}

pub(in crate::app) fn lerp_preview_canvas_value_for_elapsed(
    current: f64,
    target: f64,
    elapsed: Duration,
) -> f64 {
    let tick_seconds = PREVIEW_FRAME_TICK_INTERVAL.as_secs_f64();
    let elapsed_ticks = if tick_seconds > 0.0 {
        elapsed.as_secs_f64() / tick_seconds
    } else {
        1.0
    };
    let factor = if elapsed_ticks.is_finite() && elapsed_ticks > 0.0 {
        1.0 - (1.0 - PREVIEW_CANVAS_LERP_FACTOR).powf(elapsed_ticks)
    } else {
        PREVIEW_CANVAS_LERP_FACTOR
    };
    let factor = factor.clamp(PREVIEW_CANVAS_LERP_FACTOR, 1.0);
    (target - current).mul_add(factor, current)
}

#[expect(
    clippy::too_many_arguments,
    reason = "Canvas transform metrics are scalar layout values kept explicit for focused tests."
)]
pub(in crate::app) fn preview_canvas_transform_visual_delta(
    viewport_width: f64,
    viewport_height: f64,
    media_width: f64,
    media_height: f64,
    current_zoom: f64,
    target_zoom: f64,
    current_pan_x: f64,
    target_pan_x: f64,
    current_pan_y: f64,
    target_pan_y: f64,
) -> Option<f64> {
    let current = preview_canvas_layout_metrics(
        viewport_width,
        viewport_height,
        media_width,
        media_height,
        current_zoom,
        current_pan_x,
        current_pan_y,
    )?;
    let target = preview_canvas_layout_metrics(
        viewport_width,
        viewport_height,
        media_width,
        media_height,
        target_zoom,
        target_pan_x,
        target_pan_y,
    )?;

    Some(
        (target.left - current.left)
            .abs()
            .max((target.top - current.top).abs())
            .max((target.width - current.width).abs())
            .max((target.height - current.height).abs()),
    )
}

pub(in crate::app) fn preview_canvas_transform_settled(
    current_zoom: f64,
    target_zoom: f64,
    current_pan_x: f64,
    target_pan_x: f64,
    current_pan_y: f64,
    target_pan_y: f64,
) -> bool {
    (target_zoom - current_zoom).abs() <= PREVIEW_CANVAS_ZOOM_SNAP_EPSILON
        && (target_pan_x - current_pan_x).abs() <= PREVIEW_CANVAS_PAN_SNAP_EPSILON
        && (target_pan_y - current_pan_y).abs() <= PREVIEW_CANVAS_PAN_SNAP_EPSILON
}

#[cfg(test)]
mod project_selection_tests {
    use super::*;
    use crate::app::project_tracks::TrackKind;
    use gpui::{AppContext, TestAppContext};

    fn project() -> ScissorsRoot {
        let mut root = crate::app::project::tests::project();
        assert!(root.add_library_clip_on_track("source", 0, 0));
        assert!(root.add_project_track(TrackKind::Video));
        assert!(root.add_library_clip_on_track("source", 0, 2));
        assert!(root.add_library_clip_on_track("source", 10_000, 2));
        assert!(root.add_library_clip_on_track("source", 20_000, 0));
        assert!(root.add_project_track(TrackKind::Video));
        root.preview_ui.playback =
            preview_playback_state(PreviewMediaKind::Video, 30.0, None, None);
        root
    }

    fn assert_selected(root: &ScissorsRoot, index: usize) {
        assert_eq!(
            root.file_queue.selected_file_id(),
            Some(root.project.clips[index].id.as_str())
        );
    }

    #[test]
    fn project_session_honors_play_toggled_while_loading() {
        let mut app = TestAppContext::single();
        let entity = app.new(|_| project());
        entity.update(&mut app, |root, cx| {
            root.init_project_playback(0.0);
            let metadata = root.selected_source_metadata_entry();
            let request = root
                .selected_preview_runtime_request(&metadata)
                .expect("project request");
            let session = Arc::new(PreviewSession::new_for_test(request.config));
            assert!(root.toggle_preview_playback_with_context(cx));
            root.install_preview_session(request.key, session, cx);
            assert!(root.preview_ui.transport.discrete_pending());
            assert!(root.preview_ui.playback.is_playing());
        });
    }

    #[test]
    fn keyboard_seeks_and_scrubbing_select_the_clip_at_the_playhead() {
        let mut app = TestAppContext::single();
        let entity = app.new(|_| project());
        entity.update(&mut app, |root, cx| {
            assert!(root.skip_preview_seconds(2.0, cx));
            assert_selected(root, 1);
            assert!(root.skip_preview_seconds(8.0, cx));
            assert_selected(root, 2);
            assert!(root.adjust_preview_timeline_from_keyboard_internal(
                TimelineDragTarget::Scrub,
                "home",
                None,
            ));
            assert_selected(root, 1);
            // Both the start of a scrub and its subsequent updates select clips.
            assert!(root.apply_preview_timeline_drag(TimelineDragTarget::Scrub, 0.4));
            assert_selected(root, 2);
            assert!(root.apply_preview_timeline_drag(TimelineDragTarget::Scrub, 0.8));
            assert_selected(root, 3);
            assert!(root.apply_preview_timeline_drag(TimelineDragTarget::Scrub, 0.1));
            assert_selected(root, 1);
            assert!(root.end_preview_timeline_drag());
        });
    }

    #[test]
    fn playback_updates_follow_clips_and_preserve_explicit_selection_until_time_changes() {
        let mut root = project();
        for (time, selected) in [(2.0, 1), (10.0, 2), (20.0, 3), (30.0, 3), (3.0, 1)] {
            root.sync_project_playback_media(MediaSnapshot {
                current_time: time,
                duration: 30.0,
                paused: false,
            });
            assert_selected(&root, selected);
        }
        let lower = root.project.clips[0].id.clone();
        assert!(root.select_project_clip(&lower));
        assert!(!root.sync_project_playback_media(MediaSnapshot {
            current_time: 3.0,
            duration: 30.0,
            paused: true,
        }));
        assert_selected(&root, 0);
        assert!(root.sync_project_playback_media(MediaSnapshot {
            current_time: 4.0,
            duration: 30.0,
            paused: false,
        }));
        assert_selected(&root, 1);
    }
}

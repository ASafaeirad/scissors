//! The export dialog, opened by the workspace header's Export button. It edits the project's
//! output settings beside a list of presets and a summary of the file, then runs the export and
//! shows how it went. The dialog can be closed while an export runs; the project stays locked
//! until it finishes.

use super::accessibility::handle_modal_tab_navigation;
use super::input::{ScissorsTextInputColors, ScissorsTextInputSpec, m3_text_input};
use super::labels::format_timecode;
use super::library::{media_kind, media_thumbnail};
use super::m3::{self, M3Text};
use super::settings_panel::{
    is_lossless_audio_codec, range_value_for_key, range_value_from_fraction,
};
use super::*;
use crate::material::{ColorScheme, Symbol, shape, typography};
use crate::numeric::{rounded_f64_to_u64, u32_to_u8, u64_to_f64};
use crate::settings::{
    AudioCodecOption, VideoCodecOption, is_audio_only_container, source_kind_for,
};

mod log;
mod model;
mod presets;
mod status;

use log::{ExportLogState, ExportLogView};
use model::{
    AUDIO_CHANNEL_OPTIONS, AudioRate, EXPORT_FORMATS, ExportPhase, GIF_COLOR_OPTIONS,
    GIF_DITHER_OPTIONS, MAX_CRF, QualityTarget, RESOLUTION_OPTIONS, SCALING_OPTIONS,
    advanced_summary, apply_export_format, audio_bitrate_error, audio_codec_label,
    audio_rate_options, audio_section_summary, custom_dimensions_error, encoder_name,
    estimate_size_bytes, export_phase, exports_audio, format_rate, format_size, fps_option_label,
    fps_options, native_speed_preset, output_dimensions, output_duration_seconds, output_fps,
    parse_dimension, pixel_format_label, quality_control, scaled_even, settings_note,
    sound_summary, source_dimensions, speed_presets,
};

const DIALOG_WIDTH: f32 = 1080.0;
const DIALOG_HEIGHT: f32 = 740.0;
const DIALOG_PADDING: f32 = 20.0;
const PRESET_WIDTH: f32 = 240.0;
const SUMMARY_WIDTH: f32 = 280.0;

#[expect(
    clippy::struct_excessive_bools,
    reason = "Each flag is an independent piece of dialog state: visibility, presence during the close animation, the audio and advanced sections, the aspect link, the preset name row, and the log."
)]
pub(super) struct ExportUiState {
    pub(super) open: bool,
    pub(super) present: bool,
    /// The Audio and Advanced sections. Opening one closes the other.
    pub(super) audio: bool,
    pub(super) advanced: bool,
    /// Typing a custom width fills in the height from the source aspect, and the reverse.
    pub(super) lock_aspect: bool,
    /// Files started from the dialog. Empty until the user exports.
    pub(super) task_ids: Vec<String>,
    /// When the current export started, for the time-left estimate.
    pub(super) started_at: Option<std::time::Instant>,
    /// Shows the encoder output under the export progress.
    pub(super) show_log: bool,
    /// The header asks for a name to save the current settings under.
    pub(super) naming_preset: bool,
    /// A folder picked for the next export only, instead of the one in Settings.
    pub(super) directory: Option<PathBuf>,
    /// What became of the last export, said under the settings.
    note: Option<&'static str>,
    result: Option<status::ExportResult>,
    log: ExportLogState,
    preset_selections: std::collections::HashMap<EditTarget, presets::PresetSelection>,
    scroll_handle: ScrollHandle,
}

impl Default for ExportUiState {
    fn default() -> Self {
        Self {
            open: false,
            present: false,
            audio: false,
            advanced: false,
            lock_aspect: true,
            task_ids: Vec::new(),
            started_at: None,
            show_log: true,
            naming_preset: false,
            directory: None,
            note: None,
            result: None,
            log: ExportLogState::default(),
            preset_selections: std::collections::HashMap::new(),
            scroll_handle: ScrollHandle::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct QualityDrag {
    target: QualityTarget,
    min: u32,
    max: u32,
}

struct QualityDragPreview;

impl Render for QualityDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Applies a position of the quality slider. See `model::QualityControl`.
fn apply_quality_position(
    config: &mut ConversionConfig,
    target: QualityTarget,
    position: u32,
) -> bool {
    match target {
        QualityTarget::Crf => apply_crf(config, u32_to_u8(MAX_CRF.saturating_sub(position))),
        QualityTarget::Quality => apply_quality(config, position),
        QualityTarget::Bitrate => apply_video_bitrate(config, &(position * 1_000).to_string()),
    }
}

impl ScissorsRoot {
    fn update_export_config(&mut self, update: impl FnOnce(&mut ConversionConfig) -> bool) -> bool {
        let Some(target) = self.export_target() else {
            return false;
        };
        self.update_config(&target, update)
    }

    pub(super) fn open_export_dialog(&mut self) -> bool {
        if self.file_queue.selected_file().is_none() {
            return false;
        }
        self.export_ui.naming_preset = false;
        // Reopening after a finished export starts over, so its settings unlock.
        if !matches!(self.export_phase(), ExportPhase::Running { .. }) {
            self.export_ui.note = None;
            self.export_ui.result = None;
            self.export_ui.directory = None;
            self.export_ui.task_ids.clear();
            if let Some(id) = self
                .file_queue
                .selected_file()
                .filter(|file| file.status == FileStatus::Completed)
                .map(|file| file.id.clone())
            {
                self.prepare_file_for_reconversion(&id);
            }
        }
        if let Some(target) = self.export_target() {
            self.normalize_config(&target);
        }
        self.export_ui.open = true;
        let view = self.export_view(crate::material::scheme(self.appearance.color_theme));
        self.initialize_export_preset(&view);
        self.export_ui.present = true;
        true
    }

    pub(super) const fn close_export_dialog(&mut self) -> bool {
        let changed = self.export_ui.open;
        self.export_ui.open = false;
        changed
    }

    const fn finish_export_dialog_close(&mut self) -> bool {
        if self.export_ui.open || !self.export_ui.present {
            return false;
        }
        self.export_ui.present = false;
        true
    }

    /// The running export's completed fraction, shown on the header's Export button.
    pub(super) fn export_progress(&self) -> Option<f32> {
        match self.export_phase() {
            ExportPhase::Running { progress } => Some(progress),
            ExportPhase::Idle | ExportPhase::Done { .. } => None,
        }
    }

    fn export_phase(&self) -> ExportPhase {
        export_phase(self.file_queue.files(), &self.export_ui.task_ids)
    }

    fn start_export(&mut self, cx: &mut Context<Self>) {
        let ready = !self.project.clips.is_empty()
            && !self.project.output_name.trim().is_empty()
            && custom_dimensions_error(&self.project.output).is_none();
        if !ready {
            return;
        }
        self.start_project_export(cx);
        self.export_ui
            .task_ids
            .clone_from(&self.active_conversion_task_ids);
        self.export_ui.started_at = Some(std::time::Instant::now());
        self.export_ui.log = ExportLogState::default();
        self.export_ui.note = None;
        self.export_ui.result = None;
    }

    fn cancel_export(&mut self) {
        for id in std::mem::take(&mut self.export_ui.task_ids) {
            self.cancel_conversion_task(&id);
        }
        self.export_ui.note = Some("Export canceled.");
    }

    /// Leaves the finished state and unlocks the exported files for another export.
    fn edit_export_settings(&mut self) {
        for id in std::mem::take(&mut self.export_ui.task_ids) {
            self.prepare_file_for_reconversion(&id);
        }
        self.export_ui.result = None;
    }

    /// Where the next export is saved: the folder picked for it, or the one in Settings.
    pub(super) fn export_directory(&self) -> Option<&PathBuf> {
        self.export_ui
            .directory
            .as_ref()
            .or(self.default_output_directory.as_ref())
    }

    fn prompt_export_folder(window: &Window, cx: &Context<Self>) {
        let dialog = output_folder_dialog(window);
        cx.spawn(async move |this, cx| {
            let Some(path) = pick_output_folder(dialog).await else {
                return;
            };
            this.update(cx, |root, cx| {
                root.export_ui.directory = Some(path);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reveal_export(&self, cx: &App) {
        match self
            .export_ui
            .result
            .as_ref()
            .and_then(status::ExportResult::saved_path)
        {
            Some(path) if path.exists() => cx.reveal_path(path),
            _ => {
                if let Some(directory) = self.export_directory() {
                    cx.open_with_system(directory);
                }
            }
        }
    }

    /// Keeps custom width and height at the source aspect while the dialog's link is on.
    pub(super) fn sync_export_linked_dimension(&mut self, edited: ScissorsTextInputKind) {
        if !self.export_ui.open || !self.export_ui.lock_aspect {
            return;
        }
        let metadata = self
            .export_target()
            .and_then(|target| self.metadata_for_target(&target));
        let Some(target) = self.export_target() else {
            return;
        };
        let Some(config) = self.config_for_mut(&target) else {
            return;
        };
        let Some((source_width, source_height)) = source_dimensions(config, metadata.as_ref())
        else {
            return;
        };
        match edited {
            ScissorsTextInputKind::ExportVideoCustomWidth => {
                if let Some(width) = parse_dimension(config.custom_width.as_deref()) {
                    config.custom_height =
                        Some(scaled_even(width, source_width, source_height).to_string());
                }
            }
            ScissorsTextInputKind::ExportVideoCustomHeight => {
                if let Some(height) = parse_dimension(config.custom_height.as_deref()) {
                    config.custom_width =
                        Some(scaled_even(height, source_height, source_width).to_string());
                }
            }
            _ => {}
        }
    }

    pub(super) fn render_export_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        let is_open = self.export_ui.open;
        let transition = window
            .use_keyed_transition(
                "export-dialog-motion",
                cx,
                SURFACE_MOTION_DURATION,
                |_window, _cx| 0.0_f32,
            )
            .with_easing(ease_in_out);
        set_motion_target(&transition, motion_target(is_open), cx);
        let visibility = *transition.evaluate(window, cx);
        if !is_open && motion_is_hidden(visibility) {
            cx.defer_in(window, |root, _window, cx| {
                if root.finish_export_dialog_close() {
                    cx.notify();
                }
            });
        }

        if let Some(target) = self.export_target() {
            self.normalize_config(&target);
        }
        let view = self.export_view(&scheme);
        let focuses = ExportDialogFocuses {
            panel: self.ensure_focus(
                ScissorsFocusKey::Control("export-dialog-panel".to_string()),
                false,
                cx,
            ),
            first: self.ensure_focus(
                ScissorsFocusKey::Control("export-dialog-first".to_string()),
                true,
                cx,
            ),
            last: self.ensure_focus(
                ScissorsFocusKey::Control("export-dialog-last".to_string()),
                true,
                cx,
            ),
        };
        if is_open && !focuses.panel.contains_focused(window, cx) {
            focuses.panel.focus(window, cx);
        }

        let phase = self.export_phase();
        let dialog = if phase == ExportPhase::Idle {
            self.configure_export(&view, &focuses, window, cx)
        } else {
            self.sync_export_log_scroll();
            let log = self.export_log_view();
            self.export_status(&view, phase, &log, &focuses, window, cx)
        };
        let dialog = dialog
            .track_focus(&focuses.panel)
            .tab_stop(false)
            .max_w(relative(1.0))
            .max_h(relative(1.0));

        let ExportDialogFocuses { first, last, .. } = focuses;
        m3::scrim("export-dialog-scrim", visibility, &scheme)
            .on_key_down(
                cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        if root.close_export_dialog() {
                            cx.notify();
                        }
                        return;
                    }
                    handle_modal_tab_navigation(event, &first, &last, window, cx);
                }),
            )
            .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                cx.stop_propagation();
                if root.close_export_dialog() {
                    cx.notify();
                }
            }))
            .child(dialog)
    }

    /// Whether any clip on an unmuted track has sound.
    fn timeline_has_sound(&self) -> bool {
        self.project_sources()
            .iter()
            .any(|source| !source.muted && !source.config.selected_audio_tracks.is_empty())
    }

    fn export_view(&self, scheme: &ColorScheme) -> ExportView {
        let target = self.export_target();
        let mut metadata = target
            .as_ref()
            .and_then(|target| self.metadata_for_target(target));
        let file = self.file_queue.selected_file();
        let mut config = target
            .as_ref()
            .and_then(|target| self.config_for(target))
            .cloned()
            .unwrap_or_default();
        if self.project.enabled {
            show_timeline_sound(&mut config, metadata.as_mut(), self.timeline_has_sound());
        }
        let kind = source_kind_for(metadata.as_ref());
        let encoders = video_codec_options(&config, &self.available_encoders, false)
            .into_iter()
            .filter(|option| !option.is_disabled)
            .collect();
        let audio_codecs = audio_codec_options(&config, &self.available_encoders, false)
            .into_iter()
            .filter(|option| option.disabled_reason.is_none())
            .collect();
        let duration = if self.project.enabled {
            self.project_duration()
        } else {
            output_duration_seconds(&config, preview_duration_seconds(metadata.as_ref()))
        };
        ExportView {
            scheme: *scheme,
            output_name: if self.project.enabled {
                self.project.output_name.clone()
            } else {
                file.map(|file| file.output_name.clone())
                    .unwrap_or_default()
            },
            disabled: target
                .as_ref()
                .is_none_or(|target| self.edit_target_locked(target)),
            kind,
            encoders,
            audio_codecs,
            duration,
            timecode_rate: self.project_frame_rate(),
            directory: self.export_directory().map(|path| folder_label(path)),
            can_start: self.app_state().can_start_conversion(),
            metadata,
            config,
        }
    }

    /// The frame the summary and the finished export show: the first picture on the timeline, or
    /// the first sound if there is none.
    fn export_still(&self, scheme: &ColorScheme, cx: &mut Context<Self>) -> gpui::Div {
        let files = self.file_queue.files();
        let file = files
            .iter()
            .find(|file| media_kind(file, &self.source_metadata) != SourceKind::Audio)
            .or_else(|| files.first());
        file.map_or_else(
            || m3::m3_surface(scheme.lane, shape::CORNER_SMALL).aspect_ratio(16.0 / 9.0),
            |file| {
                let kind = media_kind(file, &self.source_metadata);
                // Pictures are kept for library files, so a clip shows its source's.
                let source = self
                    .project
                    .clips
                    .iter()
                    .find(|clip| clip.id == file.id)
                    .and_then(|clip| self.project.library.file_by_id(&clip.source_id));
                media_thumbnail(
                    source.unwrap_or(file),
                    kind,
                    &self.media_assets,
                    &self.source_metadata,
                    scheme,
                    cx,
                )
            },
        )
    }

    fn configure_export(
        &mut self,
        view: &ExportView,
        focuses: &ExportDialogFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let inputs = ExportInputFocuses {
            width: self.ensure_text_input_focus(ScissorsTextInputKind::ExportVideoCustomWidth, cx),
            height: self
                .ensure_text_input_focus(ScissorsTextInputKind::ExportVideoCustomHeight, cx),
            name: self.ensure_text_input_focus(ScissorsTextInputKind::ExportOutputName, cx),
            gif_loop: self.ensure_text_input_focus(ScissorsTextInputKind::ExportGifLoop, cx),
        };
        let preset_name = self.ensure_text_input_focus(ScissorsTextInputKind::ExportPresetName, cx);
        let still = self.export_still(&view.scheme, cx);
        m3::Dialog::new("export-dialog", "Export")
            .build(&view.scheme)
            .w(theme::ui_rem(DIALOG_WIDTH))
            .h(theme::ui_rem(DIALOG_HEIGHT))
            .p(theme::ui_rem(DIALOG_PADDING))
            .gap(theme::ui_rem(16.0))
            .text_color(color(view.scheme.on_surface))
            .m3_type(typography::BODY_MEDIUM)
            .child(self.export_header(view, &focuses.first, &preset_name, window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(theme::ui_rem(24.0))
                    .child(
                        self.preset_column(view, window, cx)
                            .w(theme::ui_rem(PRESET_WIDTH)),
                    )
                    .child(self.export_settings(view, &inputs, window, cx))
                    .child(summary_column(view, &inputs, still, window, cx)),
            )
            .child(self.export_footer(view, &focuses.last, window, cx))
    }

    fn export_settings(
        &self,
        view: &ExportView,
        focuses: &ExportInputFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &view.scheme;
        let has_picture = view.has_picture();
        let sections = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(theme::ui_rem(8.0))
            .children(view.config_encodes_audio().then(|| {
                collapsible(
                    m3::Disclosure::new(
                        "export-audio-toggle",
                        "Audio",
                        audio_section_summary(&view.config, view.metadata()),
                        self.export_ui.audio,
                    )
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                        root.export_ui.audio = !root.export_ui.audio;
                        root.export_ui.advanced = false;
                        cx.notify();
                    })),
                    self.export_ui
                        .audio
                        .then(|| audio_options(view, window, cx)),
                )
            }))
            .children(has_picture.then(|| {
                collapsible(
                    m3::Disclosure::new(
                        "export-advanced-toggle",
                        "Advanced",
                        advanced_summary(&view.config),
                        self.export_ui.advanced,
                    )
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                        root.export_ui.advanced = !root.export_ui.advanced;
                        root.export_ui.audio = false;
                        cx.notify();
                    })),
                    self.export_ui
                        .advanced
                        .then(|| advanced_options(view, focuses, window, cx)),
                )
            }));

        div()
            .id("export-dialog-settings")
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.export_ui.scroll_handle)
            .flex()
            .flex_col()
            .gap(theme::ui_rem(20.0))
            .px(theme::ui_rem(4.0))
            .children(
                (!has_picture && view.kind == SourceKind::Video).then(|| {
                    filled_note("Sound only. The picture is left out of this file.", scheme)
                }),
            )
            .child(picture_section(view, window, cx))
            .when(has_picture, |this| {
                this.child(size_section(
                    view,
                    self.export_ui.lock_aspect,
                    focuses,
                    window,
                    cx,
                ))
                .children(quality_section(view, window, cx))
            })
            .child(sections)
    }

    fn export_footer(
        &self,
        view: &ExportView,
        last_focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let scheme = &view.scheme;
        let notice = self.settings_ui.preset_notice.as_ref();
        let failed = notice.is_some_and(|notice| notice.tone == PresetNoticeTone::Error);
        let note = notice
            .map(|notice| notice.text.clone())
            .or_else(|| self.export_ui.note.map(str::to_string))
            .or_else(|| {
                view.directory
                    .is_none()
                    .then(|| "Choose a folder to export to.".to_string())
            })
            .or_else(|| {
                view.has_picture()
                    .then(|| settings_note(&view.config, view.metadata()))
                    .flatten()
            })
            .unwrap_or_default();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(theme::ui_rem(6.0))
            .child(
                m3::caption(note, scheme)
                    .id("export-note")
                    .role(if failed {
                        gpui::Role::Alert
                    } else {
                        gpui::Role::Status
                    })
                    .flex_1()
                    .min_w_0()
                    .when(failed, |this| this.text_color(color(scheme.error))),
            )
            .child(
                m3::Button::new("export-cancel-dialog", "Cancel", m3::ButtonVariant::Tonal)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                        if root.close_export_dialog() {
                            cx.notify();
                        }
                    })),
            )
            .child(
                m3::Button::new("export-start", "Export", m3::ButtonVariant::Filled)
                    .enabled(view.export_enabled())
                    .focus(last_focus)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                        root.start_export(cx);
                        cx.notify();
                    })),
            )
    }
}

/// A project's own settings select no audio tracks, because its clips bring the sound. Selects
/// one in the dialog's copy when the timeline has sound, so the summaries and audio options
/// describe the export.
fn show_timeline_sound(
    config: &mut ConversionConfig,
    metadata: Option<&mut SourceMetadata>,
    has_sound: bool,
) {
    config.external_audio_tracks.clear();
    config.selected_audio_tracks = if has_sound { vec![0] } else { Vec::new() };
    if let Some(metadata) = metadata
        && metadata.audio_tracks.is_empty()
        && has_sound
    {
        metadata
            .audio_tracks
            .push(crate::settings::AudioTrack::default());
    }
}

struct ExportDialogFocuses {
    panel: FocusHandle,
    first: FocusHandle,
    last: FocusHandle,
}

/// A snapshot of the settings the dialog shows, taken once per render.
struct ExportView {
    scheme: ColorScheme,
    config: ConversionConfig,
    metadata: Option<SourceMetadata>,
    output_name: String,
    disabled: bool,
    kind: SourceKind,
    /// The encoders and audio codecs the container can hold.
    encoders: Vec<VideoCodecOption>,
    audio_codecs: Vec<AudioCodecOption>,
    /// Exported length in seconds, after trims and cuts.
    duration: f64,
    /// Frames per second of the timecodes in the editor.
    timecode_rate: f64,
    /// Where the file goes, or `None` until a folder is chosen.
    directory: Option<String>,
    can_start: bool,
}

impl ExportView {
    const fn metadata(&self) -> Option<&SourceMetadata> {
        self.metadata.as_ref()
    }

    /// Whether the file has video, so size, rate and quality apply.
    fn has_picture(&self) -> bool {
        self.kind == SourceKind::Video && !is_audio_only_container(&self.config.container)
    }

    fn config_encodes_audio(&self) -> bool {
        self.kind != SourceKind::Image
            && crate::settings::container_supports_audio(&self.config.container)
    }

    fn file_name(&self) -> String {
        format!("{}.{}", self.output_name.trim(), self.config.container)
    }

    fn name_error(&self) -> Option<&'static str> {
        self.output_name
            .trim()
            .is_empty()
            .then_some("Enter a file name")
    }

    fn export_enabled(&self) -> bool {
        self.can_start
            && self.name_error().is_none()
            && (!self.has_picture() || custom_dimensions_error(&self.config).is_none())
            && (!exports_audio(&self.config, self.metadata())
                || audio_bitrate_error(&self.config).is_none())
    }

    /// `About 107 MB`.
    fn size_text(&self) -> String {
        if self.has_picture() && custom_dimensions_error(&self.config).is_some() {
            return "Unknown".to_string();
        }
        estimate_size_bytes(&self.config, self.metadata(), self.duration).map_or_else(
            || "Unknown".to_string(),
            |bytes| format!("About {}", format_size(bytes)),
        )
    }
}

struct ExportInputFocuses {
    width: FocusHandle,
    height: FocusHandle,
    name: FocusHandle,
    gif_loop: FocusHandle,
}

/// The end of a folder's path, enough to recognize it: `Movies/Scissors exports`.
fn folder_label(path: &std::path::Path) -> String {
    let mut parts: Vec<_> = path
        .components()
        .rev()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .take(2)
        .collect();
    parts.reverse();
    if parts.is_empty() {
        path.to_string_lossy().into_owned()
    } else {
        parts.join("/")
    }
}

fn section(title: &'static str, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .flex_col()
        .gap(theme::ui_rem(8.0))
        .child(m3::section_heading(title, scheme))
}

/// Two or more controls side by side at equal widths.
fn control_row(controls: impl IntoIterator<Item = gpui::Stateful<gpui::Div>>) -> gpui::Div {
    div().flex().gap(theme::ui_rem(6.0)).children(
        controls
            .into_iter()
            .map(|control| div().flex_1().min_w_0().child(control)),
    )
}

fn collapsible(header: gpui::Stateful<gpui::Div>, options: Option<gpui::Div>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(6.0))
        .child(header)
        .children(options.map(|options| {
            options
                .flex()
                .flex_col()
                .gap(theme::ui_rem(10.0))
                .pt(theme::ui_rem(4.0))
                .pb(theme::ui_rem(8.0))
        }))
}

fn filled_note(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    m3::m3_surface(scheme.surface_container, shape::CORNER_SMALL)
        .flex_none()
        .p(theme::ui_rem(12.0))
        .text_color(color(scheme.on_surface))
        .m3_type(typography::BODY_MEDIUM)
        .child(text.into())
}

struct ExportTextField {
    id: &'static str,
    input_id: &'static str,
    label: &'static str,
    value: String,
    placeholder: &'static str,
    kind: ScissorsTextInputKind,
    error: Option<String>,
}

fn export_text_field(
    field: ExportTextField,
    focus: &FocusHandle,
    disabled: bool,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let focused = focus.is_focused(window);
    let colors = m3::text_field_colors(focused, field.error.is_some(), scheme);
    let input = m3_text_input(
        ScissorsTextInputSpec {
            id: field.input_id,
            value: &field.value,
            placeholder: field.placeholder,
            disabled,
            focus: Some(focus),
            kind: field.kind,
        },
        ScissorsTextInputColors {
            text: colors.input,
            placeholder: colors.affix,
            caret: colors.caret,
            selection: colors.selection,
        },
        cx,
    );
    let text_field = m3::TextField::new(field.id, field.label)
        .input(input)
        .focused(focused)
        .enabled(!disabled)
        .error(field.error);
    if field.placeholder.is_empty() {
        text_field
    } else {
        text_field.hide_label()
    }
    .build(scheme, window, cx)
}

/// Format and frame rate.
fn picture_section(
    view: &ExportView,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &view.scheme;
    let current = view.config.container.as_str();
    let containers: Vec<(String, String)> = if view.kind == SourceKind::Video {
        let mut containers: Vec<_> = EXPORT_FORMATS
            .iter()
            .map(|(container, label)| ((*container).to_string(), (*label).to_string()))
            .collect();
        // Presets reach containers that the menu doesn't offer.
        if !containers.iter().any(|(container, _)| container == current) {
            containers.push((current.to_string(), current.to_uppercase()));
        }
        containers
    } else {
        output_container_options(&view.config, view.metadata(), false)
            .into_iter()
            .filter(|option| !option.is_disabled)
            .map(|option| (option.container.clone(), option.container.to_uppercase()))
            .collect()
    };
    let mut format = m3::Select::new("export-format", "Format").enabled(!view.disabled);
    for (container, label) in &containers {
        format.push(label.clone(), container == current, true);
    }
    let video = view.kind == SourceKind::Video;
    let format = format
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            let Some((container, _)) = containers.get(*index) else {
                return;
            };
            let metadata = root
                .export_target()
                .and_then(|target| root.metadata_for_target(&target));
            if root.update_export_config(|config| {
                if video {
                    apply_export_format(config, container)
                } else {
                    apply_output_container(config, container)
                        | normalize_output_config(config, metadata.as_ref())
                }
            }) {
                cx.notify();
            }
        }))
        .build(scheme, window, cx);
    let rate = view.has_picture().then(|| {
        let source = view.metadata().and_then(|metadata| metadata.frame_rate);
        let options = fps_options(&view.config.container);
        let mut select = m3::Select::new("export-fps", "Frame rate").enabled(!view.disabled);
        for fps in options {
            select.push(fps_option_label(fps, source), *fps == view.config.fps, true);
        }
        select
            .placeholder(format!("{} fps", view.config.fps))
            .on_select(cx.listener(move |root, index: &usize, _, cx| {
                if let Some(fps) = options.get(*index)
                    && root.update_export_config(|config| apply_fps(config, fps))
                {
                    cx.notify();
                }
            }))
            .build(scheme, window, cx)
    });
    section(
        if view.has_picture() {
            "Picture"
        } else {
            "File"
        },
        scheme,
    )
    .child(control_row(std::iter::once(format).chain(rate)))
}

#[expect(
    clippy::too_many_lines,
    reason = "The section pairs the size choices with the custom size fields."
)]
fn size_section(
    view: &ExportView,
    lock_aspect: bool,
    focuses: &ExportInputFocuses,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &view.scheme;
    let config = &view.config;
    let fill = output_dimensions(config, view.metadata());
    let section = section("Size", scheme).child(
        m3::SegmentedButton::new(
            "export-resolution",
            "Size",
            RESOLUTION_OPTIONS.iter().map(|(_, label)| *label),
        )
        .selected(
            RESOLUTION_OPTIONS
                .iter()
                .position(|(value, _)| *value == config.resolution),
        )
        .enabled(!view.disabled)
        .on_select(cx.listener(move |root, index: &usize, _window, cx| {
            let Some((resolution, _)) = RESOLUTION_OPTIONS.get(*index) else {
                return;
            };
            if root.update_export_config(|config| {
                let changed = apply_resolution(config, resolution);
                // Start a custom size from the current one rather than blank fields.
                let prefill = (*resolution == "custom"
                    && config.custom_width.is_none()
                    && config.custom_height.is_none())
                .then_some(fill)
                .flatten();
                if let Some((width, height)) = prefill {
                    config.custom_width = Some(width.to_string());
                    config.custom_height = Some(height.to_string());
                }
                changed || prefill.is_some()
            }) {
                cx.notify();
            }
        }))
        .build(scheme, window, cx),
    );
    if config.resolution != "custom" {
        return section;
    }
    let mut field = |id, input_id, label, value: Option<&String>, kind, focus| {
        div().flex_1().min_w_0().child(export_text_field(
            ExportTextField {
                id,
                input_id,
                label,
                value: value.cloned().unwrap_or_default(),
                placeholder: "",
                kind,
                error: None,
            },
            focus,
            view.disabled,
            scheme,
            window,
            cx,
        ))
    };
    let width = field(
        "export-width",
        "export-width-input",
        "Width",
        config.custom_width.as_ref(),
        ScissorsTextInputKind::ExportVideoCustomWidth,
        &focuses.width,
    );
    let height = field(
        "export-height",
        "export-height-input",
        "Height",
        config.custom_height.as_ref(),
        ScissorsTextInputKind::ExportVideoCustomHeight,
        &focuses.height,
    );
    section
        .child(
            div()
                .flex()
                .items_end()
                .gap(theme::ui_rem(6.0))
                .child(width)
                .child(height)
                .child(
                    m3::Button::new("export-lock-aspect", "Keep shape", m3::ButtonVariant::Tonal)
                        .selected(lock_aspect)
                        .enabled(!view.disabled)
                        .build(scheme, window, cx)
                        .aria_toggled(gpui::Toggled::from(lock_aspect))
                        .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                            root.export_ui.lock_aspect = !root.export_ui.lock_aspect;
                            cx.notify();
                        })),
                ),
        )
        .children(custom_dimensions_error(config).map(|error| {
            div()
                .id("export-size-error")
                .role(gpui::Role::Alert)
                .flex()
                .items_center()
                .gap(theme::ui_rem(6.0))
                .m3_type(typography::BODY_SMALL)
                .text_color(color(scheme.error))
                .child(m3::m3_icon(Symbol::Error, true, 16.0, color(scheme.error)))
                .child(error)
        }))
}

fn quality_section(
    view: &ExportView,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let scheme = &view.scheme;
    let control = quality_control(&view.config)?;
    let enabled = !view.disabled;
    Some(
        section("Quality", scheme)
            .when(control.mode_selectable, |this| {
                this.child(
                    m3::SegmentedButton::new(
                        "export-quality-mode",
                        "Quality",
                        ["Constant quality", "Target bitrate"],
                    )
                    .selected(Some(usize::from(control.target == QualityTarget::Bitrate)))
                    .enabled(enabled)
                    .on_select(cx.listener(|root, index: &usize, _window, cx| {
                        let mode = if *index == 0 { "crf" } else { "bitrate" };
                        if root
                            .update_export_config(|config| apply_video_bitrate_mode(config, mode))
                        {
                            cx.notify();
                        }
                    }))
                    .build(scheme, window, cx),
                )
            })
            .child(quality_slider(&control, enabled, scheme, cx))
            .children(control.hint.map(|hint| m3::caption(hint, scheme))),
    )
}

fn quality_slider(
    control: &model::QualityControl,
    enabled: bool,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let drag = QualityDrag {
        target: control.target,
        min: control.min,
        max: control.max,
    };
    let position = control.position;
    m3::Slider::new(
        "export-quality-slider",
        control.label,
        f64::from(position),
        f64::from(drag.min),
        f64::from(drag.max),
    )
    .value_text(control.value.clone())
    .enabled(enabled)
    .build(scheme)
    .when(enabled, |this| {
        let step = move |key: &'static str| {
            cx.listener(
                move |root, _: &Option<gpui::accesskit::ActionData>, _, cx| {
                    root.set_quality_position(
                        drag.target,
                        range_value_for_key(position, drag.min, drag.max, key),
                        cx,
                    );
                },
            )
        };
        let (more, less) = (step("right"), step("left"));
        this.on_a11y_action(
            gpui::AccessibleAction::Increment,
            move |data, window, cx| {
                more(&data.cloned(), window, cx);
            },
        )
        .on_a11y_action(
            gpui::AccessibleAction::Decrement,
            move |data, window, cx| {
                less(&data.cloned(), window, cx);
            },
        )
        .on_drag(drag, |_drag, _position, _window, cx| {
            cx.new(|_| QualityDragPreview)
        })
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<QualityDrag>, _window, cx| {
                let drag = *event.drag(cx);
                let fraction =
                    timeline_slider_percent_from_bounds(event.event.position, event.bounds);
                let position = range_value_from_fraction(fraction, drag.min, drag.max);
                root.set_quality_position(drag.target, Some(position), cx);
            },
        ))
        .on_key_down(
            cx.listener(move |root, event: &gpui::KeyDownEvent, _window, cx| {
                let next =
                    range_value_for_key(position, drag.min, drag.max, event.keystroke.key.as_str());
                if next.is_some() {
                    cx.stop_propagation();
                    root.set_quality_position(drag.target, next, cx);
                }
            }),
        )
    })
}

impl ScissorsRoot {
    fn set_quality_position(
        &mut self,
        target: QualityTarget,
        position: Option<u32>,
        cx: &mut Context<Self>,
    ) {
        if let Some(position) = position
            && self.update_export_config(|config| apply_quality_position(config, target, position))
        {
            cx.notify();
        }
    }
}

/// Channels, codec and bitrate.
fn audio_options(
    view: &ExportView,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &view.scheme;
    let config = &view.config;
    let enabled = !view.disabled;
    if !exports_audio(config, view.metadata()) {
        return div().child(m3::caption("Nothing on the timeline has sound.", scheme));
    }

    let channels = div()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(6.0))
        .child(m3::section_heading("Channels", scheme))
        .child(
            m3::SegmentedButton::new(
                "export-audio-channels",
                "Channels",
                AUDIO_CHANNEL_OPTIONS.iter().map(|(_, label)| *label),
            )
            .selected(
                AUDIO_CHANNEL_OPTIONS
                    .iter()
                    .position(|(id, _)| *id == config.audio_channels),
            )
            .enabled(enabled)
            .on_select(cx.listener(|root, index: &usize, _window, cx| {
                if let Some((channels, _)) = AUDIO_CHANNEL_OPTIONS.get(*index)
                    && root.update_export_config(|config| apply_audio_channels(config, channels))
                {
                    cx.notify();
                }
            }))
            .build(scheme, window, cx),
        );

    let codecs: Vec<&'static str> = view
        .audio_codecs
        .iter()
        .map(|option| option.codec)
        .collect();
    let mut codec = m3::Select::new("export-audio-codec", "Codec").enabled(enabled);
    for option in &view.audio_codecs {
        codec.push(audio_codec_label(option.codec), option.is_selected, true);
    }
    let codec = codec
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            if let Some(codec) = codecs.get(*index)
                && root.update_export_config(|config| apply_audio_codec(config, codec))
            {
                cx.notify();
            }
        }))
        .build(scheme, window, cx);

    let lossless = is_lossless_audio_codec(&config.audio_codec);
    let rates = if lossless {
        Vec::new()
    } else {
        audio_rate_options(config)
    };
    let mut bitrate = m3::Select::new("export-audio-bitrate", "Bitrate")
        .placeholder(if lossless {
            "Lossless"
        } else {
            "Choose a bitrate"
        })
        .enabled(enabled && !lossless);
    for (_, label, selected) in &rates {
        bitrate.push(label.clone(), *selected, true);
    }
    let bitrate = bitrate
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            let Some((rate, ..)) = rates.get(*index) else {
                return;
            };
            if root.update_export_config(|config| match rate {
                AudioRate::Target(rate) => {
                    apply_audio_bitrate_mode(config, "bitrate") | apply_audio_bitrate(config, rate)
                }
                AudioRate::Variable(level) => {
                    apply_audio_bitrate_mode(config, "vbr")
                        | apply_audio_quality(config, &level.to_string())
                }
            }) {
                cx.notify();
            }
        }))
        .build(scheme, window, cx);

    div()
        .child(channels)
        .child(control_row([codec, bitrate]))
        .children(
            audio_bitrate_error(config)
                .map(|error| m3::caption(error, scheme).text_color(color(scheme.error))),
        )
}

/// A menu whose choices each apply a setting by its id.
#[expect(
    clippy::too_many_arguments,
    reason = "A select needs its text, its choices and what applying one does."
)]
fn setting_select(
    id: &'static str,
    label: &'static str,
    options: Vec<(String, String, bool)>,
    enabled: bool,
    apply: fn(&mut ConversionConfig, &str) -> bool,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let mut select = m3::Select::new(id, label).enabled(enabled);
    let ids: Vec<String> = options
        .into_iter()
        .map(|(id, label, selected)| {
            select.push(label, selected, true);
            id
        })
        .collect();
    select
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            if let Some(id) = ids.get(*index)
                && root.update_export_config(|config| apply(config, id))
            {
                cx.notify();
            }
        }))
        .build(scheme, window, cx)
}

#[expect(
    clippy::too_many_lines,
    reason = "The advanced menus and switches read top to bottom, as they are laid out."
)]
fn advanced_options(
    view: &ExportView,
    focuses: &ExportInputFocuses,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &view.scheme;
    let config = &view.config;
    let enabled = !view.disabled;
    let is_gif = is_gif_container(&config.container);

    let encoder = setting_select(
        "export-encoder",
        "Encoder",
        view.encoders
            .iter()
            .map(|option| {
                (
                    option.codec.to_string(),
                    encoder_name(option.codec),
                    option.is_selected,
                )
            })
            .collect(),
        enabled,
        apply_video_codec,
        scheme,
        window,
        cx,
    );
    let speeds = speed_presets(&config.video_codec);
    let speed = (!speeds.is_empty()).then(|| {
        setting_select(
            "export-speed",
            "Speed",
            speeds
                .into_iter()
                .map(|(preset, label)| {
                    let label = native_speed_preset(&config.video_codec, preset)
                        .map_or_else(|| label.to_string(), |native| format!("{label}, {native}"));
                    (preset.to_string(), label, preset == config.preset)
                })
                .collect(),
            enabled,
            apply_video_preset,
            scheme,
            window,
            cx,
        )
    });
    let pixel_format = (!is_gif).then(|| {
        setting_select(
            "export-pixel-format",
            "Pixel format",
            video_pixel_format_options(config)
                .into_iter()
                .filter(|option| !option.is_disabled)
                .map(|option| {
                    (
                        option.id.to_string(),
                        pixel_format_label(option.id).to_string(),
                        option.is_selected,
                    )
                })
                .collect(),
            enabled,
            apply_pixel_format,
            scheme,
            window,
            cx,
        )
    });
    let resizing =
        output_dimensions(config, view.metadata()) != source_dimensions(config, view.metadata());
    let scaling = setting_select(
        "export-scaling",
        "Scaling",
        SCALING_OPTIONS
            .iter()
            .map(|(id, label)| {
                (
                    (*id).to_string(),
                    (*label).to_string(),
                    *id == config.scaling_algorithm,
                )
            })
            .collect(),
        enabled && resizing,
        apply_scaling_algorithm,
        scheme,
        window,
        cx,
    );

    let options = div()
        .child(control_row(std::iter::once(encoder).chain(speed)))
        .child(control_row(pixel_format.into_iter().chain([scaling])));
    let options = if is_gif {
        options.child(gif_options(view, focuses, window, cx))
    } else {
        options
    };
    let codec = config.video_codec.as_str();
    let switches = [
        (
            is_nvenc_video_codec(codec),
            EncoderSwitch {
                id: "export-nvenc-spatial-aq",
                label: "Spatial adaptive quantization",
                checked: config.nvenc_spatial_aq,
                toggle: |config| apply_nvenc_spatial_aq(config, !config.nvenc_spatial_aq),
            },
        ),
        (
            is_nvenc_video_codec(codec),
            EncoderSwitch {
                id: "export-nvenc-temporal-aq",
                label: "Temporal adaptive quantization",
                checked: config.nvenc_temporal_aq,
                toggle: |config| apply_nvenc_temporal_aq(config, !config.nvenc_temporal_aq),
            },
        ),
        (
            is_videotoolbox_video_codec(codec),
            EncoderSwitch {
                id: "export-videotoolbox-allow-sw",
                label: "Use the processor if the hardware encoder fails",
                checked: config.videotoolbox_allow_sw,
                toggle: |config| apply_videotoolbox_allow_sw(config, !config.videotoolbox_allow_sw),
            },
        ),
        (
            is_hardware_video_codec(codec),
            EncoderSwitch {
                id: "export-hw-decode",
                label: "Hardware decoding",
                checked: config.hw_decode,
                toggle: |config| apply_hw_decode(config, !config.hw_decode),
            },
        ),
    ];
    let mut options = options;
    for (_, switch) in switches.into_iter().filter(|(shown, _)| *shown) {
        let toggle = switch.toggle;
        options = options.child(
            m3::SwitchRow::new(switch.id, switch.label, switch.checked)
                .enabled(enabled)
                .build(scheme, window, cx)
                .on_click(cx.listener(move |root, _: &ClickEvent, _window, cx| {
                    if root.update_export_config(toggle) {
                        cx.notify();
                    }
                })),
        );
    }
    options
}

/// A switch only some hardware encoders have.
struct EncoderSwitch {
    id: &'static str,
    label: &'static str,
    checked: bool,
    toggle: fn(&mut ConversionConfig) -> bool,
}

fn gif_options(
    view: &ExportView,
    focuses: &ExportInputFocuses,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &view.scheme;
    let config = &view.config;
    let enabled = !view.disabled;
    let colors = setting_select(
        "export-gif-colors",
        "Colors",
        GIF_COLOR_OPTIONS
            .iter()
            .map(|colors| {
                (
                    colors.to_string(),
                    colors.to_string(),
                    *colors == config.gif_colors,
                )
            })
            .collect(),
        enabled,
        |config, colors| {
            colors
                .parse()
                .is_ok_and(|colors| apply_gif_colors(config, colors))
        },
        scheme,
        window,
        cx,
    );
    let dither = setting_select(
        "export-gif-dither",
        "Dithering",
        GIF_DITHER_OPTIONS
            .iter()
            .map(|(id, label)| {
                (
                    (*id).to_string(),
                    (*label).to_string(),
                    *id == config.gif_dither,
                )
            })
            .collect(),
        enabled,
        apply_gif_dither,
        scheme,
        window,
        cx,
    );
    let repeats = export_text_field(
        ExportTextField {
            id: "export-gif-loop",
            input_id: "export-gif-loop-input",
            label: "Repeats",
            value: config.gif_loop.to_string(),
            placeholder: "",
            kind: ScissorsTextInputKind::ExportGifLoop,
            error: None,
        },
        &focuses.gif_loop,
        view.disabled,
        scheme,
        window,
        cx,
    );
    div()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(6.0))
        .child(control_row([colors, dither, repeats]))
        .child(m3::caption(
            "0 repeats keeps the GIF playing forever.",
            scheme,
        ))
}

/// What the file will be, its name and its folder.
#[expect(
    clippy::too_many_lines,
    reason = "The column shows the picture, the facts, the name and the folder."
)]
fn summary_column(
    view: &ExportView,
    focuses: &ExportInputFocuses,
    still: gpui::Div,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &view.scheme;
    let rows = summary_rows(view).into_iter().map(|(label, value)| {
        let last = label == "File size";
        div()
            .flex()
            .justify_between()
            .gap(theme::ui_rem(12.0))
            .m3_type(typography::BODY_SMALL)
            .child(
                div()
                    .flex_none()
                    .text_color(color(scheme.on_surface_variant))
                    .child(label),
            )
            .child(
                div()
                    .min_w_0()
                    .text_right()
                    .font_features(crate::assets::scissors_tabular_number_font_features())
                    .when(last, |value| value.m3_type(typography::TITLE_SMALL))
                    .child(value),
            )
    });
    div()
        .id("export-dialog-summary")
        .w(theme::ui_rem(SUMMARY_WIDTH))
        .flex_none()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(16.0))
        .child(still)
        .child(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(theme::ui_rem(6.0))
                .children(rows),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(theme::ui_rem(6.0))
                .child(export_text_field(
                    ExportTextField {
                        id: "export-name",
                        input_id: "export-name-input",
                        label: "File name",
                        value: view.output_name.clone(),
                        placeholder: "",
                        kind: ScissorsTextInputKind::ExportOutputName,
                        error: view.name_error().map(str::to_string),
                    },
                    &focuses.name,
                    view.disabled,
                    scheme,
                    window,
                    cx,
                ))
                .children(
                    view.name_error()
                        .is_none()
                        .then(|| m3::caption(format!("Saved as {}", view.file_name()), scheme)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(theme::ui_rem(6.0))
                .child(m3::section_heading("Folder", scheme))
                .child(
                    m3::m3_surface(scheme.surface_container, shape::CORNER_SMALL)
                        .flex()
                        .items_center()
                        .gap(theme::ui_rem(8.0))
                        .h(theme::ui_rem(40.0))
                        .pl(theme::ui_rem(12.0))
                        .child(
                            div().flex_1().min_w_0().truncate().child(
                                view.directory
                                    .clone()
                                    .unwrap_or_else(|| "No folder chosen".to_string()),
                            ),
                        )
                        .child(
                            m3::Button::new(
                                "export-choose-folder",
                                "Choose",
                                m3::ButtonVariant::Tonal,
                            )
                            .build(scheme, window, cx)
                            .on_click(cx.listener(
                                |_, _: &ClickEvent, window, cx| {
                                    ScissorsRoot::prompt_export_folder(window, cx);
                                },
                            )),
                        ),
                ),
        )
}

fn summary_rows(view: &ExportView) -> Vec<(&'static str, String)> {
    let config = &view.config;
    let mut rows = Vec::new();
    if view.kind != SourceKind::Image {
        rows.push(("Length", format_timecode(view.duration, view.timecode_rate)));
    }
    if view.has_picture() || view.kind == SourceKind::Image {
        rows.push((
            "Size",
            if custom_dimensions_error(config).is_some() {
                "Not set".to_string()
            } else {
                output_dimensions(config, view.metadata()).map_or_else(
                    || "Unknown".to_string(),
                    |(width, height)| format!("{width} × {height}"),
                )
            },
        ));
    }
    if view.has_picture() {
        rows.push((
            "Frame rate",
            output_fps(config, view.metadata()).map_or_else(
                || "As source".to_string(),
                |fps| {
                    let source = if config.fps == "original" {
                        ", as source"
                    } else {
                        ""
                    };
                    format!("{} fps{source}", format_rate(fps))
                },
            ),
        ));
        rows.push(("Picture", encoder_name(&config.video_codec)));
    }
    if view.kind != SourceKind::Image {
        rows.push(("Sound", sound_summary(config, view.metadata())));
        rows.push(("File size", view.size_text()));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_show_their_last_two_parts() {
        let label = |path: &str| folder_label(std::path::Path::new(path));
        assert_eq!(
            label("/home/me/Movies/Scissors exports"),
            "Movies/Scissors exports"
        );
        assert_eq!(label("/tmp"), "tmp");
        assert_eq!(label("/"), "/");
    }

    #[test]
    fn a_folder_picked_for_one_export_leaves_the_default_alone() {
        let mut root = ScissorsRoot::new();
        root.apply_project_timeline_fixture();
        root.default_output_directory = Some(PathBuf::from("/tmp/default"));
        root.open_export_dialog();
        root.export_ui.directory = Some(PathBuf::from("/tmp/once"));
        assert_eq!(root.export_directory(), Some(&PathBuf::from("/tmp/once")));

        root.close_export_dialog();
        root.open_export_dialog();
        assert_eq!(
            root.export_directory(),
            Some(&PathBuf::from("/tmp/default"))
        );
    }

    #[test]
    fn a_project_exports_sound_while_an_unmuted_clip_has_some() {
        let mut root = ScissorsRoot::new();
        root.apply_project_timeline_fixture();
        let scheme = *crate::material::scheme(crate::appearance::ColorTheme::Dark);
        let sounds = |root: &ScissorsRoot| {
            let view = root.export_view(&scheme);
            exports_audio(&view.config, view.metadata())
        };
        assert!(sounds(&root));
        for track in 0..root.project.tracks.len() {
            root.project.tracks[track].muted = true;
        }
        assert!(!sounds(&root));
    }

    #[test]
    fn the_quality_slider_runs_from_small_to_good() {
        let mut config = ConversionConfig::default();
        apply_quality_position(&mut config, QualityTarget::Crf, 33);
        assert_eq!(config.crf, 18);
        apply_quality_position(&mut config, QualityTarget::Crf, 51);
        assert_eq!(config.crf, 0);
    }
}

//! What the export dialog shows once an export has started: its progress, then the saved file or
//! the reason it stopped.
use super::log::{export_log_button, export_log_panel};
use super::model::{format_remaining, remaining_seconds};
use super::*;
use scissors_core::types::{CompletedPayload, ErrorPayload};

const RUNNING_WIDTH: f32 = 600.0;
const FAILED_WIDTH: f32 = 640.0;
const STILL_WIDTH: f32 = 200.0;

/// How an export started from the dialog ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ExportResult {
    Saved {
        path: PathBuf,
        bytes: u64,
        /// The name that was asked for, if another file already had it.
        taken: Option<String>,
    },
    Failed {
        percent: u8,
        reason: String,
        detail: Option<&'static str>,
    },
}

impl ExportResult {
    pub(super) const fn saved_path(&self) -> Option<&PathBuf> {
        match self {
            Self::Saved { path, .. } => Some(path),
            Self::Failed { .. } => None,
        }
    }
}

impl ScissorsRoot {
    /// Keeps what the dialog says about an export once it is over.
    pub(in crate::app) fn record_export_result(&mut self, event: &ConversionEvent) {
        let (ConversionEvent::Completed(CompletedPayload { id, .. })
        | ConversionEvent::Error(ErrorPayload { id, .. })) = event
        else {
            return;
        };
        if !self.export_ui.task_ids.contains(id) {
            return;
        }
        let Some(file) = self.file_queue.file_by_id(id) else {
            return;
        };
        self.export_ui.result = Some(match event {
            ConversionEvent::Error(payload) => {
                let missing = self
                    .file_queue
                    .files()
                    .iter()
                    .find(|clip| clip.id != *id && !std::path::Path::new(&clip.path).exists());
                missing.map_or_else(
                    || ExportResult::Failed {
                        percent: file.progress_percent,
                        reason: payload.error.clone(),
                        detail: None,
                    },
                    |clip| ExportResult::Failed {
                        percent: file.progress_percent,
                        reason: format!("{} could not be read", clip.name),
                        detail: Some("The file moved, or the drive it is on was disconnected."),
                    },
                )
            }
            ConversionEvent::Completed(payload) => {
                let path = PathBuf::from(&payload.output_path);
                let asked = scissors_core::args::build_output_path(
                    "",
                    &file.config.container,
                    Some(&file.output_name),
                );
                ExportResult::Saved {
                    bytes: std::fs::metadata(&path).map_or(0, |metadata| metadata.len()),
                    taken: file_name(std::path::Path::new(&asked))
                        .filter(|asked| Some(asked) != file_name(&path).as_ref()),
                    path,
                }
            }
            _ => return,
        });
    }

    pub(super) fn export_status(
        &self,
        view: &ExportView,
        phase: ExportPhase,
        log: &ExportLogView,
        focuses: &ExportDialogFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        match phase {
            ExportPhase::Done { failed: 0, .. } => self.finished_export(view, focuses, window, cx),
            ExportPhase::Done { .. } => self.failed_export(view, log, focuses, window, cx),
            ExportPhase::Running { .. } | ExportPhase::Idle => {
                let progress = match phase {
                    ExportPhase::Running { progress } => progress,
                    _ => 0.0,
                };
                self.running_export(view, progress, log, focuses, window, cx)
            }
        }
    }

    fn running_export(
        &self,
        view: &ExportView,
        progress: f32,
        log: &ExportLogView,
        focuses: &ExportDialogFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &view.scheme;
        let left = self
            .export_ui
            .started_at
            .and_then(|started| remaining_seconds(started.elapsed().as_secs_f64(), progress))
            .map_or_else(|| "Working out the time left".to_string(), format_remaining);
        let frames = view
            .has_picture()
            .then(|| output_fps(&view.config, view.metadata()))
            .flatten()
            .map(|fps| rounded_f64_to_u64(view.duration * fps))
            .filter(|frames| *frames > 0)
            .map_or_else(String::new, |frames| {
                let frame = rounded_f64_to_u64(u64_to_f64(frames) * f64::from(progress));
                format!("Frame {} of {}. ", grouped(frame), grouped(frames))
            });
        status_dialog(
            format!("Exporting {}", view.file_name()),
            RUNNING_WIDTH,
            scheme,
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(theme::ui_rem(12.0))
                .font_features(crate::assets::scissors_tabular_number_font_features())
                .child(
                    div()
                        .m3_type(typography::DISPLAY_MEDIUM)
                        .child(format!("{:.0}%", progress * 100.0)),
                )
                .child(
                    div()
                        .text_color(color(scheme.on_surface_variant))
                        .child(left),
                ),
        )
        .child(
            m3::LinearProgress::new("export-progress", "Export progress", progress).build(scheme),
        )
        .child(m3::caption(
            format!(
                "{frames}You can close this and keep looking around. Editing stays locked until \
                 it finishes."
            ),
            scheme,
        ))
        .children(log.shown.then(|| export_log_panel(log, scheme, window, cx)))
        .child(
            actions()
                .child(export_log_button(
                    log.shown,
                    &focuses.first,
                    scheme,
                    window,
                    cx,
                ))
                .child(div().flex_1())
                .child(
                    m3::Button::new("export-cancel", "Cancel export", m3::ButtonVariant::Danger)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                            root.cancel_export();
                            cx.notify();
                        })),
                )
                .child(close_button(
                    "export-close",
                    "Close",
                    true,
                    window,
                    scheme,
                    cx,
                    |b| b.focus(&focuses.last),
                )),
        )
    }

    fn finished_export(
        &self,
        view: &ExportView,
        focuses: &ExportDialogFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &view.scheme;
        let (path, bytes, taken) = match &self.export_ui.result {
            Some(ExportResult::Saved { path, bytes, taken }) => {
                (Some(path), *bytes, taken.as_deref())
            }
            _ => (None, 0, None),
        };
        let name = path
            .and_then(|path| file_name(path))
            .unwrap_or_else(|| view.file_name());
        let folder = path
            .and_then(|path| path.parent())
            .map(folder_label)
            .or_else(|| view.directory.clone());
        let mut details = Vec::new();
        if view.duration > 0.0 {
            details.push(format_timecode(view.duration, view.timecode_rate));
        }
        if view.has_picture()
            && let Some((width, height)) = output_dimensions(&view.config, view.metadata())
        {
            details.push(format!("{width} × {height}"));
        }
        if bytes > 0 {
            details.push(format_size(u64_to_f64(bytes)));
        }
        let still = self.export_still(scheme, cx);
        status_dialog("Export finished", RUNNING_WIDTH, scheme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::ui_rem(16.0))
                    .child(div().flex_none().w(theme::ui_rem(STILL_WIDTH)).child(still))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(color(scheme.on_surface_variant))
                            .child(
                                div()
                                    .truncate()
                                    .m3_type(typography::TITLE_MEDIUM)
                                    .text_color(color(scheme.on_surface))
                                    .child(name),
                            )
                            .children(folder.map(|folder| div().truncate().child(folder)))
                            .child(details.join(", ")),
                    ),
            )
            .children(taken.map(|taken| {
                filled_note(
                    format!(
                        "A file called {taken} was already there, so this one got a number. \
                         Nothing was replaced."
                    ),
                    scheme,
                )
            }))
            .child(
                actions()
                    .child(change_settings_button(
                        Some(&focuses.first),
                        scheme,
                        window,
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(
                        m3::Button::new(
                            "export-show-in-folder",
                            "Show in folder",
                            m3::ButtonVariant::Tonal,
                        )
                        .build(scheme, window, cx)
                        .on_click(cx.listener(
                            |root, _: &ClickEvent, _window, cx| {
                                root.reveal_export(cx);
                            },
                        )),
                    )
                    .child(close_button(
                        "export-done",
                        "Done",
                        true,
                        window,
                        scheme,
                        cx,
                        |b| b.focus(&focuses.last),
                    )),
            )
    }

    fn failed_export(
        &self,
        view: &ExportView,
        log: &ExportLogView,
        focuses: &ExportDialogFocuses,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &view.scheme;
        let (percent, reason, detail) = match &self.export_ui.result {
            Some(ExportResult::Failed {
                percent,
                reason,
                detail,
            }) => (*percent, reason.clone(), *detail),
            _ => (0, "The export could not be finished".to_string(), None),
        };
        status_dialog(
            format!("Export stopped at {percent}%"),
            FAILED_WIDTH,
            scheme,
        )
        .child(
            m3::m3_surface(scheme.surface_container, shape::CORNER_SMALL)
                .flex()
                .flex_none()
                .gap(theme::ui_rem(12.0))
                .p(theme::ui_rem(14.0))
                .child(m3::m3_icon(Symbol::Error, true, 20.0, color(scheme.error)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().m3_type(typography::TITLE_SMALL).child(reason))
                        .children(detail.map(|detail| {
                            div()
                                .text_color(color(scheme.on_surface_variant))
                                .child(detail)
                        })),
                ),
        )
        .children(log.shown.then(|| export_log_panel(log, scheme, window, cx)))
        .child(
            actions()
                .child(export_log_button(
                    log.shown,
                    &focuses.first,
                    scheme,
                    window,
                    cx,
                ))
                .child(div().flex_1())
                .child(close_button(
                    "export-close",
                    "Close",
                    false,
                    window,
                    scheme,
                    cx,
                    |b| b,
                ))
                .child(change_settings_button(None, scheme, window, cx))
                .child(
                    m3::Button::new("export-retry", "Try again", m3::ButtonVariant::Filled)
                        .focus(&focuses.last)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
                            root.edit_export_settings();
                            root.start_export(cx);
                            cx.notify();
                        })),
                ),
        )
    }
}

fn status_dialog(
    headline: impl Into<SharedString>,
    width: f32,
    scheme: &ColorScheme,
) -> gpui::Stateful<gpui::Div> {
    let headline = headline.into();
    m3::Dialog::new("export-dialog", headline.clone())
        .build(scheme)
        .w(theme::ui_rem(width))
        .p(theme::ui_rem(DIALOG_PADDING))
        .gap(theme::ui_rem(16.0))
        .text_color(color(scheme.on_surface))
        .m3_type(typography::BODY_MEDIUM)
        .child(
            div()
                .truncate()
                .m3_type(typography::TITLE_LARGE)
                .child(headline),
        )
}

fn actions() -> gpui::Div {
    m3::dialog_actions().justify_start()
}

fn close_button(
    id: &'static str,
    label: &'static str,
    main: bool,
    window: &mut Window,
    scheme: &ColorScheme,
    cx: &mut Context<ScissorsRoot>,
    adjust: impl FnOnce(m3::Button) -> m3::Button,
) -> gpui::Stateful<gpui::Div> {
    let variant = if main {
        m3::ButtonVariant::Filled
    } else {
        m3::ButtonVariant::Tonal
    };
    adjust(m3::Button::new(id, label, variant))
        .build(scheme, window, cx)
        .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
            if root.close_export_dialog() {
                cx.notify();
            }
        }))
}

fn change_settings_button(
    focus: Option<&FocusHandle>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let button = m3::Button::new(
        "export-change-settings",
        "Change settings",
        m3::ButtonVariant::Tonal,
    );
    match focus {
        Some(focus) => button.focus(focus),
        None => button,
    }
    .build(scheme, window, cx)
    .on_click(cx.listener(|root, _: &ClickEvent, _window, cx| {
        root.edit_export_settings();
        cx.notify();
    }))
}

fn file_name(path: &std::path::Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// `1440` as `1,440`.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exporting_root() -> ScissorsRoot {
        let mut root = ScissorsRoot::new();
        let mut file = FileItem::from_path("project-export", "/tmp/source.mp4", 1);
        file.output_name = "Low Tide".to_string();
        file.config.container = "mp4".to_string();
        file.status = FileStatus::Converting;
        file.progress_percent = 42;
        root.file_queue.add_file(file);
        root.export_ui.task_ids = vec!["project-export".to_string()];
        root
    }

    #[test]
    fn a_renamed_file_is_reported_with_the_name_it_wanted() {
        let mut root = exporting_root();
        root.record_export_result(&ConversionEvent::completed(
            "project-export",
            "/tmp/none/Low Tide_2.mp4",
        ));
        assert_eq!(
            root.export_ui.result,
            Some(ExportResult::Saved {
                path: PathBuf::from("/tmp/none/Low Tide_2.mp4"),
                bytes: 0,
                taken: Some("Low Tide.mp4".to_string()),
            })
        );

        root.record_export_result(&ConversionEvent::completed(
            "project-export",
            "/tmp/none/Low Tide.mp4",
        ));
        assert!(matches!(
            root.export_ui.result,
            Some(ExportResult::Saved { taken: None, .. })
        ));
    }

    #[test]
    fn a_missing_clip_explains_a_failed_export() {
        let mut root = exporting_root();
        let error = ConversionEvent::error("project-export", "ffmpeg exited with code 1");
        root.record_export_result(&error);
        assert_eq!(
            root.export_ui.result,
            Some(ExportResult::Failed {
                percent: 42,
                reason: "ffmpeg exited with code 1".to_string(),
                detail: None,
            })
        );

        root.file_queue
            .add_file(FileItem::from_path("clip", "/nowhere/Open water.mp4", 1));
        root.record_export_result(&error);
        assert!(matches!(
            &root.export_ui.result,
            Some(ExportResult::Failed { reason, detail: Some(_), .. })
                if reason == "Open water.mp4 could not be read"
        ));
    }

    #[test]
    fn results_of_other_tasks_are_ignored() {
        let mut root = exporting_root();
        root.record_export_result(&ConversionEvent::completed("other", "/tmp/a.mp4"));
        assert_eq!(root.export_ui.result, None);
    }

    #[test]
    fn frame_counts_are_grouped() {
        assert_eq!(grouped(605), "605");
        assert_eq!(grouped(1_440), "1,440");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }
}

//! Shared state and layout contracts for the native GPUI-CE app.

pub mod app;
pub mod app_info;
pub mod app_persistence;
pub mod appearance;
pub mod assets;
pub mod capabilities;
pub mod conversion_events;
pub mod conversion_runner;
pub mod file_filters;
pub mod file_queue;
pub mod material;
pub mod native_dialogs;
pub mod notifications;
pub(crate) mod numeric;
pub mod preview;
pub mod preview_engine;
pub mod runtime_binaries;
pub(crate) mod runtime_environment;
pub mod settings;
pub mod source_metadata;
pub mod theme;

use file_queue::FileQueue;
use numeric::u64_to_f64;

pub const WINDOW_MIN_WIDTH: f32 = 1200.0;
pub const WINDOW_MIN_HEIGHT: f32 = 800.0;
pub const LINUX_WINDOW_FRAME_INSET: f32 = 24.0;
pub const CONTENT_PADDING: f32 = 16.0;
pub const TITLEBAR_HEIGHT: f32 = 40.0;
pub const TITLEBAR_TOP_PADDING: f32 = 8.0;
pub const TITLEBAR_TRAFFIC_LIGHT_SIZE: f32 = 24.0;
pub const TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_INSET: f32 = 4.8;
pub const TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_X: f32 =
    CONTENT_PADDING + TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_INSET;
pub const TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_Y: f32 =
    TITLEBAR_HEIGHT - TITLEBAR_TRAFFIC_LIGHT_SIZE + TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_INSET;
pub const TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_PLACEHOLDER_WIDTH: f32 =
    TITLEBAR_TRAFFIC_LIGHT_SIZE * 3.0;
pub const TITLEBAR_LOGO_SIZE: f32 = 20.0;
pub const TITLEBAR_DIVIDER_HEIGHT: f32 = 24.0;
pub const TITLEBAR_SEGMENT_HEIGHT: f32 = 30.0;
pub const TITLEBAR_BUTTON_HEIGHT: f32 = 30.0;
pub const TITLEBAR_ICON_BUTTON_SIZE: f32 = 30.0;
pub const TITLEBAR_NAV_BUTTON_HEIGHT: f32 = 24.0;
pub const TITLEBAR_ICON_SIZE: f32 = 14.0;
pub const TITLEBAR_ACTION_ICON_SIZE: f32 = 16.0;
pub const TITLEBAR_PLATFORM_DIVIDER_HEIGHT: f32 = 20.0;
pub const TITLEBAR_WINDOWS_WINDOW_BUTTON_WIDTH: f32 = 46.0;
pub const TITLEBAR_WINDOWS_WINDOW_ICON_SIZE: f32 = 18.0;
pub const TITLEBAR_WINDOWS_WINDOW_MAX_ICON_SIZE: f32 = 14.0;
pub const TITLEBAR_LINUX_WINDOW_BUTTON_SIZE: f32 = 28.0;
pub const TITLEBAR_LINUX_WINDOW_CONTROLS_GAP: f32 = 2.0;
pub const TITLEBAR_LINUX_WINDOW_CONTROLS_PADDING_X: f32 = 8.0;
pub const WORKSPACE_COLUMNS: u16 = 12;
pub const WORKSPACE_GAP: f32 = 16.0;
pub const LEFT_COLUMN_SPAN: u16 = 8;
pub const RIGHT_COLUMN_SPAN: u16 = 4;
pub const LEFT_GRID_ROWS: u16 = 12;
pub const PREVIEW_ROW_SPAN: u16 = 8;
pub const FILE_LIST_ROW_SPAN: u16 = 4;
pub const FILE_ROW_HEIGHT: f32 = 40.0;
pub const SETTINGS_CONTROL_HEIGHT: f32 = 30.0;
pub const PREVIEW_PANEL_PADDING: f32 = CONTENT_PADDING;
pub const PREVIEW_TIMELINE_TOP_MARGIN: f32 = 16.0;
pub const PREVIEW_TIMELINE_CONTROL_HEIGHT: f32 = SETTINGS_CONTROL_HEIGHT;
pub const PREVIEW_TIMELINE_LABEL_WIDTH: f32 = 96.0;
pub const PREVIEW_TIMELINE_RULER_HEIGHT: f32 = 18.0;
pub const PREVIEW_TIMELINE_LANE_HEIGHT: f32 = 44.0;
pub const PREVIEW_TIMELINE_ROW_GAP: f32 = 6.0;
pub const PREVIEW_TIMELINE_CLIP_INSET: f32 = 4.0;
pub const PREVIEW_TIMELINE_CLIP_HANDLE_WIDTH: f32 = 10.0;
pub const PREVIEW_PLAYHEAD_KNOB_SIZE: f32 = 10.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActiveView {
    Workspace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VisualFixture {
    AppSettings,
    AppSettingsThemeOpen,
    AppSettingsUiOpen,
    Cleanup(CleanupFixture),
    ExportDialog,
    ExportProgress,
    Livestream(LivestreamFixture),
    M3Gallery,
    PreviewCrop,
    PreviewReady,
    PreviewMultitrack,
    ProjectImport,
    ProjectMissingMedia,
    ProjectTimeline,
    SettingsAudioFilters,
    SettingsPresets,
    SettingsVideoFilters,
    WorkspaceAudio,
    WorkspaceEmpty,
    WorkspaceImage,
}

/// The states of Clean up speech, each a `cleanup-<name>` fixture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanupFixture {
    Menu,
    Setup,
    Missing,
    Scanning,
    Stopped,
    Scanned,
    Groups,
    Transcript,
    Review,
    Unsure,
    Decided,
    Return,
    Resumed,
    Nothing,
    Changed,
    Draft,
    Confirm,
    Locked,
    Timeline,
    Persian,
}

impl CleanupFixture {
    pub const ALL: [(&'static str, Self); 20] = [
        ("menu", Self::Menu),
        ("setup", Self::Setup),
        ("missing", Self::Missing),
        ("scanning", Self::Scanning),
        ("stopped", Self::Stopped),
        ("scanned", Self::Scanned),
        ("groups", Self::Groups),
        ("transcript", Self::Transcript),
        ("review", Self::Review),
        ("unsure", Self::Unsure),
        ("decided", Self::Decided),
        ("return", Self::Return),
        ("resumed", Self::Resumed),
        ("nothing", Self::Nothing),
        ("changed", Self::Changed),
        ("draft", Self::Draft),
        ("confirm", Self::Confirm),
        ("locked", Self::Locked),
        ("timeline", Self::Timeline),
        ("persian", Self::Persian),
    ];

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, fixture)| *fixture)
    }
}

/// The states of Edit livestream, each a `livestream-<name>` fixture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LivestreamFixture {
    Menu,
    Setup,
    Missing,
    Scan,
    Stopped,
    Scanned,
    Words,
    Sections,
    Changed,
    Review,
    Compare,
    Finished,
    Return,
    Resumed,
    Empty,
    Draft,
    Confirm,
    Evidence,
}

impl LivestreamFixture {
    pub const ALL: [(&'static str, Self); 18] = [
        ("menu", Self::Menu),
        ("setup", Self::Setup),
        ("missing", Self::Missing),
        ("scan", Self::Scan),
        ("stopped", Self::Stopped),
        ("scanned", Self::Scanned),
        ("words", Self::Words),
        ("sections", Self::Sections),
        ("changed", Self::Changed),
        ("review", Self::Review),
        ("compare", Self::Compare),
        ("finished", Self::Finished),
        ("return", Self::Return),
        ("resumed", Self::Resumed),
        ("empty", Self::Empty),
        ("draft", Self::Draft),
        ("confirm", Self::Confirm),
        ("evidence", Self::Evidence),
    ];

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, fixture)| *fixture)
    }
}

#[must_use]
pub fn visual_fixture_from_env_value(value: Option<&str>) -> Option<VisualFixture> {
    let value = value.map(str::trim).map(str::to_ascii_lowercase);
    if let Some(name) = value
        .as_deref()
        .and_then(|value| value.strip_prefix("livestream-"))
    {
        return LivestreamFixture::from_name(name).map(VisualFixture::Livestream);
    }
    if let Some(name) = value
        .as_deref()
        .and_then(|value| value.strip_prefix("cleanup-"))
    {
        return CleanupFixture::from_name(name).map(VisualFixture::Cleanup);
    }
    match value.as_deref() {
        Some("app-settings") => Some(VisualFixture::AppSettings),
        Some("app-settings-theme-open") => Some(VisualFixture::AppSettingsThemeOpen),
        Some("app-settings-ui-open") => Some(VisualFixture::AppSettingsUiOpen),
        Some("export-dialog") => Some(VisualFixture::ExportDialog),
        Some("export-progress") => Some(VisualFixture::ExportProgress),
        Some("m3-gallery") => Some(VisualFixture::M3Gallery),
        Some("preview-crop") => Some(VisualFixture::PreviewCrop),
        Some("preview-ready") => Some(VisualFixture::PreviewReady),
        Some("preview-multitrack") => Some(VisualFixture::PreviewMultitrack),
        Some("project-import") => Some(VisualFixture::ProjectImport),
        Some("project-missing-media") => Some(VisualFixture::ProjectMissingMedia),
        Some("project-timeline") => Some(VisualFixture::ProjectTimeline),
        Some("settings-audio-filters") => Some(VisualFixture::SettingsAudioFilters),
        Some("settings-presets") => Some(VisualFixture::SettingsPresets),
        Some("settings-video-filters") => Some(VisualFixture::SettingsVideoFilters),
        Some("workspace-audio") => Some(VisualFixture::WorkspaceAudio),
        Some("workspace-empty") => Some(VisualFixture::WorkspaceEmpty),
        Some("workspace-image") => Some(VisualFixture::WorkspaceImage),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScissorsAppState {
    pub active_view: ActiveView,
    pub is_processing: bool,
    pub file_count: usize,
    pub selected_count: usize,
    pub has_actionable_files: bool,
    pub has_default_output_directory: bool,
    pub total_size_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartAvailability {
    Ready,
    Processing,
    NoFiles,
    NoSelectedFiles,
    NoActionableFiles,
    MissingOutputDirectory,
}

impl StartAvailability {
    #[must_use]
    pub const fn button_label(self) -> &'static str {
        match self {
            Self::Ready => "Start",
            Self::Processing => "Processing",
            Self::NoFiles => "Add a source",
            Self::NoSelectedFiles => "Select files",
            Self::NoActionableFiles => "Nothing pending",
            Self::MissingOutputDirectory => "Choose output",
        }
    }

    #[must_use]
    pub const fn accessibility_label(self) -> &'static str {
        match self {
            Self::Ready => "Start conversion",
            Self::Processing => "Conversion in progress",
            Self::NoFiles => "Add a source to start a conversion",
            Self::NoSelectedFiles => "Select at least one file to start a conversion",
            Self::NoActionableFiles => "No selected files are ready to convert",
            Self::MissingOutputDirectory => "Choose an output folder before starting",
        }
    }

    #[must_use]
    pub const fn button_enabled(self) -> bool {
        matches!(self, Self::Ready | Self::MissingOutputDirectory)
    }
}

impl Default for ScissorsAppState {
    fn default() -> Self {
        Self {
            active_view: ActiveView::Workspace,
            is_processing: false,
            file_count: 0,
            selected_count: 0,
            has_actionable_files: false,
            has_default_output_directory: false,
            total_size_bytes: 0,
        }
    }
}

impl ScissorsAppState {
    #[must_use]
    pub const fn can_start_conversion(self) -> bool {
        matches!(self.start_availability(), StartAvailability::Ready)
    }

    #[must_use]
    pub const fn start_availability(self) -> StartAvailability {
        if self.is_processing {
            StartAvailability::Processing
        } else if self.file_count == 0 {
            StartAvailability::NoFiles
        } else if self.selected_count == 0 {
            StartAvailability::NoSelectedFiles
        } else if !self.has_actionable_files {
            StartAvailability::NoActionableFiles
        } else if !self.has_default_output_directory {
            StartAvailability::MissingOutputDirectory
        } else {
            StartAvailability::Ready
        }
    }

    #[must_use]
    pub fn from_file_queue(
        active_view: ActiveView,
        is_processing: bool,
        has_default_output_directory: bool,
        file_queue: &FileQueue,
    ) -> Self {
        Self {
            active_view,
            is_processing,
            file_count: file_queue.files().len(),
            selected_count: file_queue.selected_count(),
            has_actionable_files: file_queue.has_actionable_files(),
            has_default_output_directory,
            total_size_bytes: file_queue.total_size_bytes(),
        }
    }
}

#[must_use]
pub fn format_total_size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 KB".to_string();
    }

    let mb = u64_to_f64(bytes) / (1024.0 * 1024.0);
    if mb > 1000.0 {
        format!("{:.2} GB", mb / 1024.0)
    } else {
        format!("{mb:.1} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod scissors_app_state {
        use super::*;

        #[test]
        fn can_start_conversion_returns_true_when_selection_has_pending_work() {
            let state = ScissorsAppState {
                file_count: 1,
                selected_count: 1,
                has_actionable_files: true,
                has_default_output_directory: true,
                ..ScissorsAppState::default()
            };

            assert!(state.can_start_conversion());
        }

        #[test]
        fn can_start_conversion_returns_false_when_app_is_processing() {
            let state = ScissorsAppState {
                is_processing: true,
                selected_count: 1,
                has_actionable_files: true,
                ..ScissorsAppState::default()
            };

            assert!(!state.can_start_conversion());
        }

        #[test]
        fn can_start_conversion_returns_false_without_default_output_directory() {
            let state = ScissorsAppState {
                file_count: 1,
                selected_count: 1,
                has_actionable_files: true,
                ..ScissorsAppState::default()
            };

            assert!(!state.can_start_conversion());
        }

        #[test]
        fn start_availability_reports_each_blocker_in_priority_order() {
            let ready = ScissorsAppState {
                file_count: 1,
                selected_count: 1,
                has_actionable_files: true,
                has_default_output_directory: true,
                ..ScissorsAppState::default()
            };

            assert_eq!(ready.start_availability(), StartAvailability::Ready);
            assert_eq!(
                ScissorsAppState {
                    is_processing: true,
                    ..ready
                }
                .start_availability(),
                StartAvailability::Processing
            );
            assert_eq!(
                ScissorsAppState::default().start_availability(),
                StartAvailability::NoFiles
            );
            assert_eq!(
                ScissorsAppState {
                    selected_count: 0,
                    ..ready
                }
                .start_availability(),
                StartAvailability::NoSelectedFiles
            );
            assert_eq!(
                ScissorsAppState {
                    has_actionable_files: false,
                    ..ready
                }
                .start_availability(),
                StartAvailability::NoActionableFiles
            );
            assert_eq!(
                ScissorsAppState {
                    has_default_output_directory: false,
                    ..ready
                }
                .start_availability(),
                StartAvailability::MissingOutputDirectory
            );
        }

        #[test]
        fn missing_output_directory_is_an_actionable_start_state() {
            let availability = StartAvailability::MissingOutputDirectory;

            assert!(availability.button_enabled());
            assert_eq!(availability.button_label(), "Choose output");
            assert_eq!(
                availability.accessibility_label(),
                "Choose an output folder before starting"
            );
        }

        #[test]
        fn from_file_queue_maps_the_complete_queue_snapshot() {
            let mut queue = FileQueue::new();
            queue.add_file(file_queue::FileItem::from_path("first", "/tmp/one.mp4", 10));
            queue.add_file(file_queue::FileItem::from_path(
                "second",
                "/tmp/two.mp4",
                25,
            ));
            assert_eq!(queue.toggle_batch_selection("second"), Some(false));

            let state =
                ScissorsAppState::from_file_queue(ActiveView::Workspace, true, true, &queue);

            assert_eq!(
                state,
                ScissorsAppState {
                    active_view: ActiveView::Workspace,
                    is_processing: true,
                    file_count: 2,
                    selected_count: 1,
                    has_actionable_files: true,
                    has_default_output_directory: true,
                    total_size_bytes: 35,
                }
            );
        }
    }

    mod visual_fixture_env {
        use super::*;

        #[test]
        fn every_supported_value_enables_its_visual_fixture() {
            let cases = [
                ("app-settings", VisualFixture::AppSettings),
                (
                    "app-settings-theme-open",
                    VisualFixture::AppSettingsThemeOpen,
                ),
                ("app-settings-ui-open", VisualFixture::AppSettingsUiOpen),
                (
                    "cleanup-review",
                    VisualFixture::Cleanup(CleanupFixture::Review),
                ),
                ("export-dialog", VisualFixture::ExportDialog),
                ("export-progress", VisualFixture::ExportProgress),
                (
                    "livestream-review",
                    VisualFixture::Livestream(LivestreamFixture::Review),
                ),
                ("m3-gallery", VisualFixture::M3Gallery),
                ("preview-crop", VisualFixture::PreviewCrop),
                ("preview-ready", VisualFixture::PreviewReady),
                ("preview-multitrack", VisualFixture::PreviewMultitrack),
                ("project-import", VisualFixture::ProjectImport),
                ("project-missing-media", VisualFixture::ProjectMissingMedia),
                ("project-timeline", VisualFixture::ProjectTimeline),
                (
                    "settings-audio-filters",
                    VisualFixture::SettingsAudioFilters,
                ),
                ("settings-presets", VisualFixture::SettingsPresets),
                (
                    "settings-video-filters",
                    VisualFixture::SettingsVideoFilters,
                ),
                ("workspace-audio", VisualFixture::WorkspaceAudio),
                ("workspace-empty", VisualFixture::WorkspaceEmpty),
                ("workspace-image", VisualFixture::WorkspaceImage),
            ];

            for (value, expected) in cases {
                assert_eq!(
                    visual_fixture_from_env_value(Some(value)),
                    Some(expected),
                    "fixture value {value:?} mapped incorrectly"
                );
            }
        }

        #[test]
        fn missing_or_unknown_value_disables_visual_fixtures() {
            assert_eq!(visual_fixture_from_env_value(None), None);
            assert_eq!(visual_fixture_from_env_value(Some("workspace")), None);
        }
    }

    mod format_total_size {
        use super::*;

        #[test]
        fn returns_zero_kilobytes_when_size_is_empty() {
            assert_eq!(format_total_size(0), "0 KB");
        }

        #[test]
        fn returns_megabytes_below_browser_threshold() {
            assert_eq!(format_total_size(512 * 1024 * 1024), "512.0 MB");
        }

        #[test]
        fn returns_gigabytes_above_browser_threshold() {
            assert_eq!(format_total_size(2 * 1024 * 1024 * 1024), "2.00 GB");
        }
    }

    mod layout_contract {
        use super::*;

        #[test]
        fn workspace_columns_preserve_original_left_right_split() {
            assert_eq!(LEFT_COLUMN_SPAN + RIGHT_COLUMN_SPAN, WORKSPACE_COLUMNS);
        }

        #[test]
        fn left_workspace_rows_preserve_original_preview_file_list_split() {
            assert_eq!(PREVIEW_ROW_SPAN + FILE_LIST_ROW_SPAN, LEFT_GRID_ROWS);
        }
    }
}

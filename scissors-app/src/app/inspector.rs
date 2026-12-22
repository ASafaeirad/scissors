//! The panel beside the preview: the selected clip's picture and sound, or the controls of a
//! crop or image overlay while one is being edited.
use super::labels::{codec_name, display_name, format_length};
use super::m3::{self, M3Text};
use super::media_assets::MediaAssetsState;
use super::preview_panel::{
    FlipAxis, PreviewShellState, crop_rect_is_full, overlay_opacity_for_key,
    preview_visual_controls_enabled,
};
use super::project::{ClipPlacement, ProjectRenderState};
use super::settings_panel::{
    audio_filter_groups, audio_filters_are_default, video_filter_groups, video_filters_are_default,
};
use super::timeline_edit::{AudioLink, audio_link, clip_extent};
use super::track_speed::speed_slider;
use super::{
    ASPECT_OPTIONS, ClickEvent, Context, ConversionConfig, FileItem, FocusHandle,
    MIN_OVERLAY_WIDTH, PathBuf, PreviewMediaRenderState, ProcessingMode, ScissorsRoot,
    SettingsRenderState, SettingsTab, SourceKind, SourceMetadata, SourceMetadataStore, Window,
    color, project_timeline::MediaDragPreview, theme, timeline_slider_percent_from_bounds,
    visible_settings_tabs,
};
use crate::material::{ColorScheme, Symbol, shape, typography};
use crate::settings::{SourceInfoRow, SourceInfoSection};
use gpui::{
    AppContext, DragMoveEvent, InteractiveElement, ObjectFit, ParentElement,
    StatefulInteractiveElement, Styled, StyledImage, div, prelude::FluentBuilder,
};

/// `WorkspaceState::tool` while the inspector shows a clip's picture settings.
pub(super) const VIDEO_TAB: usize = 1;
/// `WorkspaceState::tool` while the inspector shows a clip's sound settings.
pub(super) const AUDIO_TAB: usize = 2;

/// Space between the sections of the panel, and between the controls of one section.
const SECTION_GAP: f32 = 14.0;
const CONTROL_GAP: f32 = 6.0;

/// Controls other code moves the keyboard to when an edit opens or ends.
#[derive(Clone, Copy)]
pub(super) struct InspectorFocuses<'a> {
    pub(super) crop: &'a FocusHandle,
    pub(super) overlay: &'a FocusHandle,
    pub(super) crop_panel: &'a FocusHandle,
    pub(super) crop_first: &'a FocusHandle,
    pub(super) overlay_panel: &'a FocusHandle,
    pub(super) overlay_first: &'a FocusHandle,
}

#[derive(Clone, Copy)]
pub(super) struct InspectorProps<'a> {
    pub(super) file: Option<&'a FileItem>,
    pub(super) settings: &'a SettingsRenderState<'a>,
    pub(super) preview: &'a PreviewShellState,
    /// `None` for a standalone source.
    pub(super) project: Option<&'a ProjectRenderState>,
    pub(super) assets: &'a MediaAssetsState,
    pub(super) library_metadata: &'a SourceMetadataStore,
    /// [`VIDEO_TAB`] or [`AUDIO_TAB`]; anything else falls back to what the clip has.
    pub(super) tab: usize,
    /// The line about the source file is expanded.
    pub(super) details: bool,
    pub(super) focuses: InspectorFocuses<'a>,
}

/// The selected clip, resolved once for every section of the panel.
struct Subject<'a> {
    file: &'a FileItem,
    placement: Option<&'a ClipPlacement>,
    link: Option<AudioLink>,
    has_picture: bool,
    has_sound: bool,
    tab: usize,
    /// `V1, 14.0 s`.
    summary: String,
    disabled: bool,
}

const fn effective_tab(tab: usize, has_picture: bool, has_sound: bool) -> usize {
    if !has_picture || (tab == AUDIO_TAB && has_sound) {
        AUDIO_TAB
    } else {
        VIDEO_TAB
    }
}

fn clip_summary(track: &str, length: f64, locked: bool) -> String {
    let length = format_length(length);
    if locked {
        format!("{track}, {length}, locked")
    } else {
        format!("{track}, {length}")
    }
}

fn subject<'a>(props: &InspectorProps<'a>) -> Option<Subject<'a>> {
    let file = props.file?;
    let metadata = props.settings.metadata;
    let Some(project) = props.project else {
        let kind = metadata.map(SourceMetadata::source_kind);
        let has_picture = kind != Some(SourceKind::Audio);
        let has_sound = kind == Some(SourceKind::Audio)
            || metadata.is_some_and(|metadata| !metadata.audio_tracks.is_empty());
        return Some(Subject {
            file,
            placement: None,
            link: None,
            has_picture,
            has_sound,
            tab: effective_tab(props.tab, has_picture, has_sound),
            summary: file.original_format.to_uppercase(),
            disabled: props.settings.settings_disabled,
        });
    };
    let timeline = &project.timeline;
    let (placement, source) = timeline.clips.iter().find(|(clip, _)| clip.id == file.id)?;
    let track = timeline.tracks[placement.track];
    let has_picture = placement.kind != SourceKind::Audio;
    let has_sound =
        placement.kind == SourceKind::Audio || !source.config.selected_audio_tracks.is_empty();
    Some(Subject {
        file,
        placement: Some(placement),
        link: audio_link(&timeline.clips, &placement.id),
        has_picture,
        has_sound,
        tab: effective_tab(props.tab, has_picture, has_sound),
        summary: clip_summary(
            &timeline.tracks.label(placement.track),
            clip_extent(source).1,
            track.locked,
        ),
        disabled: props.settings.settings_disabled || track.locked || !timeline.enabled,
    })
}

pub(super) fn inspector_panel(
    props: InspectorProps<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &props.settings.scheme;
    let panel = m3::panel(scheme)
        .id("workspace-inspector")
        .role(gpui::Role::Region)
        .aria_label("Clip settings")
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(10.0))
        .pt(theme::ui_rem(14.0));
    let Some(subject) = subject(&props) else {
        return panel.child(empty_inspector(scheme));
    };
    if props.preview.crop.crop_mode && props.preview.crop.draft_crop.is_some() {
        return crop_panel(panel, &props, &subject, window, cx);
    }
    if props.preview.overlay.overlay_mode || props.preview.overlay.picking {
        return overlay_panel(panel, &props, &subject, window, cx);
    }
    clip_panel(panel, &props, &subject, window, cx)
}

fn empty_inspector(scheme: &ColorScheme) -> gpui::Div {
    div()
        .debug_selector(|| "inspector-empty".to_string())
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::ui_rem(6.0))
        .px(theme::ui_rem(28.0))
        .pb(theme::ui_rem(14.0))
        .text_center()
        .child(
            div()
                .m3_type(typography::TITLE_MEDIUM)
                .child("No clip selected"),
        )
        .child(
            div()
                .m3_type(typography::BODY_MEDIUM)
                .text_color(color(scheme.on_surface_variant))
                .child("Select a clip on the timeline to change its picture, sound or speed."),
        )
}

fn panel_heading(
    title: impl Into<gpui::SharedString>,
    detail: impl Into<gpui::SharedString>,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .m3_type(typography::TITLE_MEDIUM)
                .truncate()
                .child(title.into()),
        )
        .child(m3::caption(detail, scheme).truncate())
}

/// The part of the panel that scrolls.
fn panel_body(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(SECTION_GAP))
        .px(theme::ui_rem(14.0))
        .pt(theme::ui_rem(2.0))
        .pb(theme::ui_rem(14.0))
}

fn panel_footer() -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(CONTROL_GAP))
        .px(theme::ui_rem(14.0))
        .pb(theme::ui_rem(14.0))
}

fn section(title: &'static str, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(CONTROL_GAP))
        .child(m3::section_heading(title, scheme))
}

fn button_grid(columns: u16) -> gpui::Div {
    div()
        .grid()
        .grid_cols(columns)
        .gap(theme::ui_rem(CONTROL_GAP))
}

fn clip_panel(
    panel: gpui::Stateful<gpui::Div>,
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let settings = props.settings;
    let scheme = &settings.scheme;
    let audio = subject.tab == AUDIO_TAB;
    let disabled =
        subject.disabled || (audio && settings.config.processing_mode == ProcessingMode::Copy);
    let detached = matches!(subject.link, Some(AudioLink::Unlinked { .. })) && subject.has_picture;
    let filters_shown =
        visible_settings_tabs(settings.config, settings.metadata).contains(&if audio {
            SettingsTab::AudioFilters
        } else {
            SettingsTab::VideoFilters
        }) && !(audio && detached);
    let speed = subject
        .placement
        .map(|placement| speed_slider(placement, !subject.disabled, scheme, cx));
    let link = (audio)
        .then(|| link_section(props, subject, window, cx))
        .flatten();
    let frame = (!audio).then(|| frame_section(props, subject, window, cx));
    let filters = filters_shown.then(|| {
        if audio {
            audio_filter_groups(
                settings.config,
                disabled,
                settings.available_filters,
                scheme,
                window,
                cx,
            )
        } else {
            video_filter_groups(
                settings.config,
                disabled,
                settings.metadata.map(SourceMetadata::source_kind) == Some(SourceKind::Image),
                settings.available_filters,
                scheme,
                window,
                cx,
            )
        }
    });
    let details = settings.metadata.map(|metadata| {
        source_details(metadata, settings.config, audio, props.details, scheme, cx)
    });
    panel
        .child(clip_header(props, subject, audio, disabled, window, cx))
        .child(
            div()
                .flex_none()
                .px(theme::ui_rem(14.0))
                .child(tabs(subject, scheme, window, cx)),
        )
        .child(
            panel_body("workspace-track-properties")
                .children(details)
                .children(speed)
                .children(link)
                .children(frame)
                .children(filters),
        )
}

fn clip_header(
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    audio: bool,
    disabled: bool,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &props.settings.scheme;
    let changed = if audio {
        !audio_filters_are_default(props.settings.config)
    } else {
        !video_filters_are_default(props.settings.config)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::ui_rem(8.0))
        .h(theme::ui_rem(40.0))
        .px(theme::ui_rem(14.0))
        .child(panel_heading(
            display_name(&subject.file.name).to_string(),
            subject.summary.clone(),
            scheme,
        ))
        .child(
            m3::Button::new("inspector-reset", "Reset", m3::ButtonVariant::Tonal)
                .enabled(changed && !disabled)
                .build(scheme, window, cx)
                .aria_label(if audio {
                    "Reset sound settings"
                } else {
                    "Reset picture settings"
                })
                .debug_selector(|| "inspector-reset".to_string())
                .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                    let reset = if audio {
                        crate::settings::reset_audio_filters
                    } else {
                        crate::settings::reset_video_filters
                    };
                    if root.update_clip_selection_settings(reset) {
                        root.defer_filter_preview_reconfigure(cx);
                        cx.notify();
                    }
                })),
        )
}

fn tabs(
    subject: &Subject<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let mut unavailable = Vec::new();
    if !subject.has_picture {
        unavailable.push(0);
    }
    if !subject.has_sound {
        unavailable.push(1);
    }
    m3::SegmentedButton::new("inspector-tab", "Clip settings", ["Video", "Audio"])
        .selected(Some(subject.tab - VIDEO_TAB))
        .disabled_options(unavailable)
        .on_select(cx.listener(|root, index: &usize, _, cx| {
            root.workspace_ui.tool = VIDEO_TAB + *index;
            cx.notify();
        }))
        .build(scheme, window, cx)
}

/// `1920 × 1080, 24 fps, H.264`.
fn picture_summary(metadata: &SourceMetadata) -> String {
    let mut parts = Vec::new();
    if let (Some(width), Some(height)) = (metadata.width, metadata.height) {
        parts.push(format!("{width} × {height}"));
    }
    if metadata
        .frame_rate
        .is_some_and(|rate| rate.is_finite() && rate > 0.0)
        && metadata.source_kind() == SourceKind::Video
    {
        parts.push(crate::settings::format_source_frame_rate(
            metadata.frame_rate,
        ));
    }
    if let Some(codec) = metadata.video_codec.as_deref() {
        parts.push(codec_name(codec));
    }
    summary_line(parts, "No picture information")
}

/// `AAC, stereo, 48 kHz, 128 kb/s`.
fn sound_summary(metadata: &SourceMetadata, config: &ConversionConfig) -> String {
    let track = metadata
        .audio_tracks
        .iter()
        .find(|track| config.selected_audio_tracks.contains(&track.index))
        .or_else(|| metadata.audio_tracks.first());
    let Some(track) = track else {
        return metadata
            .audio_codec
            .as_deref()
            .map_or_else(|| "No sound".to_string(), codec_name);
    };
    let filled = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let mut parts = vec![codec_name(&track.codec)];
    parts.extend(
        filled(track.channels.as_deref()).map(|channels| match channels.as_str() {
            "1" | "mono" => "mono".to_string(),
            "2" | "stereo" => "stereo".to_string(),
            value => format!("{value} channels"),
        }),
    );
    parts.extend(
        filled(track.sample_rate.as_deref())
            .map(|rate| crate::settings::format_source_hz(Some(&rate))),
    );
    if track
        .bitrate_kbps
        .is_some_and(|bitrate| bitrate.is_finite() && bitrate > 0.0)
    {
        parts.push(crate::settings::format_source_bitrate_kbps(
            track.bitrate_kbps,
        ));
    }
    summary_line(parts, "No sound information")
}

fn summary_line(mut parts: Vec<String>, empty: &str) -> String {
    parts.retain(|part| !part.is_empty());
    if parts.is_empty() {
        empty.to_string()
    } else {
        parts.join(", ")
    }
}

/// The lines under the summary: the picture stream's, or the file's and every sound stream's.
fn source_rows(metadata: &SourceMetadata, audio: bool) -> Vec<SourceInfoRow> {
    if !audio && let Some(rows) = crate::settings::source_video_stream_rows(metadata) {
        return rows;
    }
    crate::settings::source_info_sections(metadata)
        .into_iter()
        .flat_map(|section| match section {
            SourceInfoSection::Rows {
                title: "File information",
                rows,
            } => rows,
            SourceInfoSection::Tracks { title, tracks } if audio && title == "Audio stream" => {
                tracks.into_iter().flat_map(|track| track.rows).collect()
            }
            _ => Vec::new(),
        })
        .collect()
}

/// What the file holds, as one line that opens into the full list.
fn source_details(
    metadata: &SourceMetadata,
    config: &ConversionConfig,
    audio: bool,
    expanded: bool,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    let summary = if audio {
        sound_summary(metadata, config)
    } else {
        picture_summary(metadata)
    };
    let muted = color(scheme.on_surface_variant);
    let ring = scheme.secondary;
    let toggle = div()
        .id("inspector-source-details")
        .debug_selector(|| "inspector-source-details".to_string())
        .flex()
        .items_center()
        .gap(theme::ui_rem(2.0))
        .ml(theme::ui_rem(-4.0))
        .rounded(theme::ui_rem(shape::CORNER_EXTRA_SMALL))
        .role(gpui::Role::Button)
        .aria_label(format!("File details, {summary}"))
        .aria_expanded(expanded)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus_visible(move |style| {
            style
                .ring_width(gpui::px(crate::material::state::FOCUS_INDICATOR_THICKNESS))
                .ring_color(color(ring))
        })
        .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
            root.workspace_ui.source_details = !root.workspace_ui.source_details;
            cx.notify();
        }))
        .child(m3::m3_icon(
            if expanded {
                Symbol::ArrowDropDown
            } else {
                Symbol::ArrowDropRight
            },
            false,
            16.0,
            muted,
        ))
        .child(m3::caption(summary, scheme).min_w_0().truncate());
    let rows = expanded.then(|| {
        div()
            .debug_selector(|| "inspector-source-information".to_string())
            .flex()
            .flex_col()
            .gap(theme::ui_rem(4.0))
            .pt(theme::ui_rem(6.0))
            .pl(theme::ui_rem(14.0))
            .children(source_rows(metadata, audio).into_iter().map(|row| {
                div()
                    .flex()
                    .justify_between()
                    .gap(theme::ui_rem(8.0))
                    .child(m3::caption(row.label, scheme).flex_none())
                    .child(
                        m3::caption(row.value, scheme)
                            .min_w_0()
                            .text_right()
                            .text_color(color(scheme.on_surface)),
                    )
            }))
    });
    div().flex_none().child(toggle).children(rows)
}

/// The state of a clip's sound and the button that changes it.
struct LinkCopy {
    title: &'static str,
    text: String,
    action: &'static str,
    symbol: Symbol,
    enabled: bool,
}

/// `sound_track` is the label of the track the separate sound is on.
fn link_copy(link: &AudioLink, video_selected: bool, sound_track: Option<&str>) -> LinkCopy {
    match link {
        AudioLink::Linked => LinkCopy {
            title: "Linked to the picture",
            text: "Cuts, trims and speed keep them in sync.".to_string(),
            action: "Unlink audio",
            symbol: Symbol::LinkOff,
            enabled: true,
        },
        AudioLink::Unlinked { sound, aligned, .. } => LinkCopy {
            title: "Unlinked",
            text: match (sound, aligned, video_selected) {
                (None, ..) => "The separate sound clip was deleted.".to_string(),
                (Some(_), false, _) => "The sound no longer lines up with the picture.".to_string(),
                (Some(_), true, true) => format!(
                    "The sound is now a clip on {}.",
                    sound_track.unwrap_or("its own track")
                ),
                (Some(_), true, false) => "The picture's own sound is muted.".to_string(),
            },
            action: if sound.is_none() {
                "Restore audio"
            } else {
                "Link audio"
            },
            symbol: Symbol::Link,
            enabled: link.can_link(),
        },
    }
}

fn link_section(
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let scheme = &props.settings.scheme;
    let link = subject.link.as_ref()?;
    let timeline = &props.project?.timeline;
    let sound_track = match link {
        AudioLink::Unlinked {
            sound: Some(sound), ..
        } => timeline
            .clips
            .iter()
            .find(|(clip, _)| clip.id == *sound)
            .map(|(clip, _)| timeline.tracks.label(clip.track)),
        _ => None,
    };
    let copy = link_copy(link, subject.has_picture, sound_track.as_deref());
    let id = subject.file.id.clone();
    Some(
        section(copy.title, scheme)
            .debug_selector(|| "inspector-audio-link".to_string())
            .child(m3::caption(copy.text, scheme))
            .child(
                m3::Button::new(
                    "inspector-link-audio",
                    copy.action,
                    m3::ButtonVariant::Tonal,
                )
                .icon(copy.symbol)
                .enabled(copy.enabled && !subject.disabled)
                .build(scheme, window, cx)
                .w_full()
                .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                    if root.toggle_audio_link(&id) {
                        cx.notify();
                    }
                })),
            ),
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "The six frame actions share their enabled state and layout."
)]
fn frame_section(
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &props.settings.scheme;
    let preview = props.preview;
    let transform = preview_visual_controls_enabled(preview) && !subject.disabled;
    let crop = transform && preview.crop.has_crop_dimensions;
    let overlay = transform && preview.availability.overlay_available;
    let button = |id: &'static str, label: &'static str, enabled: bool, active: bool| {
        m3::Button::new(id, label, m3::ButtonVariant::Tonal)
            .enabled(enabled)
            .selected(active)
    };
    let flip = |id, label, axis, active, window: &mut Window, cx: &mut Context<ScissorsRoot>| {
        button(id, label, transform, active)
            .build(scheme, window, cx)
            .w_full()
            .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                if root.toggle_selected_flip(axis) {
                    cx.notify();
                }
            }))
    };
    let cropped = preview
        .crop
        .applied_crop
        .is_some_and(|crop| !crop_rect_is_full(crop));
    section("Frame", scheme).child(
        button_grid(2)
            .child(
                button("preview-tool-crop", "Crop", crop, cropped)
                    .focus(props.focuses.crop)
                    .build(scheme, window, cx)
                    .w_full()
                    .debug_selector(|| "preview-tool-crop".to_string())
                    .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                        if root.toggle_selected_crop_mode() {
                            cx.notify();
                        }
                    })),
            )
            .child(
                button(
                    "preview-tool-detect",
                    "Detect bars",
                    crop && preview.crop.can_detect_bars,
                    false,
                )
                .build(scheme, window, cx)
                .w_full()
                .aria_label("Detect black bars")
                .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                    if root.toggle_selected_crop_mode() {
                        root.detect_preview_crop_bars(cx);
                        cx.notify();
                    }
                })),
            )
            .child(
                button(
                    "preview-tool-overlay",
                    "Image overlay",
                    overlay,
                    preview.overlay.has_overlay,
                )
                .focus(props.focuses.overlay)
                .build(scheme, window, cx)
                .w_full()
                .debug_selector(|| "preview-tool-overlay".to_string())
                .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                    if root.trigger_selected_overlay() {
                        cx.notify();
                    }
                })),
            )
            .child(
                button(
                    "preview-tool-rotate",
                    "Rotate 90°",
                    transform,
                    preview.crop.rotation != "0",
                )
                .build(scheme, window, cx)
                .w_full()
                .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
                    if root.rotate_selected_preview() {
                        cx.notify();
                    }
                })),
            )
            .child(flip(
                "preview-tool-flip-horizontal",
                "Flip horizontal",
                FlipAxis::Horizontal,
                preview.crop.flip_horizontal,
                window,
                cx,
            ))
            .child(flip(
                "preview-tool-flip-vertical",
                "Flip vertical",
                FlipAxis::Vertical,
                preview.crop.flip_vertical,
                window,
                cx,
            )),
    )
}

fn cancel_crop(root: &mut ScissorsRoot, window: &mut Window, cx: &mut Context<ScissorsRoot>) {
    if root.toggle_selected_crop_mode() {
        root.focus_registered_control("preview-tool-crop", window, cx);
        cx.notify();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "The crop controls are read top to bottom, as they are laid out."
)]
fn crop_panel(
    panel: gpui::Stateful<gpui::Div>,
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &props.settings.scheme;
    let crop = &props.preview.crop;
    let mut shapes = button_grid(3)
        .id("preview-crop-shapes")
        .role(gpui::Role::Group);
    for option in ASPECT_OPTIONS {
        let id = option.id;
        let mut button = m3::Button::new(
            format!("preview-crop-action-{id}"),
            option.display,
            m3::ButtonVariant::Tonal,
        )
        .selected(crop.crop_aspect == id);
        if id == "free" {
            button = button.focus(props.focuses.crop_first);
        }
        shapes = shapes.child(
            button
                .build(scheme, window, cx)
                .w_full()
                .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                    if root.select_preview_crop_aspect(id) {
                        cx.notify();
                    }
                })),
        );
    }
    let detect = m3::Button::new(
        "preview-crop-detect",
        if crop.detecting_bars {
            "Looking for bars"
        } else {
            "Detect black bars"
        },
        m3::ButtonVariant::Tonal,
    )
    .enabled(crop.can_detect_bars && !crop.detecting_bars)
    .build(scheme, window, cx)
    .w_full()
    .on_click(cx.listener(|root, _: &ClickEvent, _, cx| {
        if root.detect_preview_crop_bars(cx) {
            cx.notify();
        }
    }));
    panel
        .debug_selector(|| "preview-crop-toolbar".to_string())
        .track_focus(props.focuses.crop_panel)
        .tab_stop(false)
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                cancel_crop(root, window, cx);
            }
        }))
        .child(
            div()
                .flex_none()
                .flex()
                .h(theme::ui_rem(40.0))
                .px(theme::ui_rem(14.0))
                .child(panel_heading(
                    "Crop",
                    display_name(&subject.file.name).to_string(),
                    scheme,
                )),
        )
        .child(
            panel_body("inspector-crop")
                .child(section("Shape", scheme).child(shapes))
                .child(
                    section("Black bars", scheme).child(detect).child(
                        m3::caption(crop.detect_notice.unwrap_or_default(), scheme)
                            .min_h(theme::ui_rem(18.0)),
                    ),
                ),
        )
        .child(
            panel_footer()
                .child(
                    m3::Button::new(
                        "preview-crop-action-apply",
                        "Apply crop",
                        m3::ButtonVariant::Filled,
                    )
                    .enabled(crop.has_crop_dimensions)
                    .build(scheme, window, cx)
                    .w_full()
                    .on_click(cx.listener(
                        |root, _: &ClickEvent, window, cx| {
                            if root.apply_selected_crop() {
                                root.focus_registered_control("preview-tool-crop", window, cx);
                                cx.notify();
                            }
                        },
                    )),
                )
                .child(
                    button_grid(2)
                        .child(
                            m3::Button::new(
                                "preview-crop-action-reset",
                                "Reset",
                                m3::ButtonVariant::Tonal,
                            )
                            .enabled(crop.draft_crop.is_some_and(|crop| !crop_rect_is_full(crop)))
                            .build(scheme, window, cx)
                            .w_full()
                            .on_click(cx.listener(
                                |root, _: &ClickEvent, _, cx| {
                                    if root.reset_preview_crop_selection() {
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                        .child(
                            m3::Button::new(
                                "preview-crop-action-cancel",
                                "Cancel",
                                m3::ButtonVariant::Tonal,
                            )
                            .build(scheme, window, cx)
                            .w_full()
                            .on_click(cx.listener(
                                |root, _: &ClickEvent, window, cx| cancel_crop(root, window, cx),
                            )),
                        ),
                ),
        )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OverlaySlider {
    Size,
    Opacity,
}

impl OverlaySlider {
    const fn minimum(self) -> f64 {
        match self {
            Self::Size => MIN_OVERLAY_WIDTH,
            Self::Opacity => 0.0,
        }
    }

    fn at(self, fraction: f64) -> f64 {
        let minimum = self.minimum();
        ((1.0 - minimum).mul_add(fraction.clamp(0.0, 1.0), minimum) * 100.0).round() / 100.0
    }

    fn for_key(self, value: f64, key: &str) -> Option<f64> {
        overlay_opacity_for_key(value, key).map(|value| value.max(self.minimum()))
    }

    fn set(
        self,
        root: &mut ScissorsRoot,
        value: f64,
        media: Option<PreviewMediaRenderState>,
    ) -> bool {
        match self {
            Self::Size => root.set_selected_overlay_size(value, media),
            Self::Opacity => root.set_selected_overlay_opacity(value),
        }
    }
}

fn overlay_slider(
    slider: OverlaySlider,
    value: f64,
    enabled: bool,
    media: Option<PreviewMediaRenderState>,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let (id, label) = match slider {
        OverlaySlider::Size => ("preview-overlay-size", "Size"),
        OverlaySlider::Opacity => ("preview-overlay-opacity", "Opacity"),
    };
    let control = m3::Slider::new(id, label, value, slider.minimum(), 1.0)
        .value_text(format!("{:.0}%", value * 100.0))
        .enabled(enabled)
        .build(scheme);
    if !enabled {
        return control;
    }
    let step = |key: &'static str| {
        let owner = cx.entity();
        move |_: Option<&gpui::accesskit::ActionData>, _: &mut Window, cx: &mut gpui::App| {
            owner.update(cx, |root, cx| {
                if let Some(value) = slider.for_key(value, key)
                    && slider.set(root, value, media)
                {
                    cx.notify();
                }
            });
        }
    };
    control
        .on_a11y_action(gpui::AccessibleAction::Increment, step("right"))
        .on_a11y_action(gpui::AccessibleAction::Decrement, step("left"))
        .on_drag(slider, |_, _, _, cx| cx.new(|_| MediaDragPreview))
        .on_drag_move(
            cx.listener(move |root, event: &DragMoveEvent<OverlaySlider>, _, cx| {
                if *event.drag(cx) != slider {
                    return;
                }
                let fraction =
                    timeline_slider_percent_from_bounds(event.event.position, event.bounds);
                if slider.set(root, slider.at(fraction), media) {
                    cx.notify();
                }
            }),
        )
        .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
            let Some(value) = slider.for_key(value, event.keystroke.key.as_str()) else {
                return;
            };
            cx.stop_propagation();
            if slider.set(root, value, media) {
                cx.notify();
            }
        }))
}

fn finish_overlay(root: &mut ScissorsRoot, window: &mut Window, cx: &mut Context<ScissorsRoot>) {
    if root.finish_overlay_editor() {
        root.focus_registered_control("preview-tool-overlay", window, cx);
        cx.notify();
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "The overlay controls are read top to bottom, as they are laid out."
)]
fn overlay_panel(
    panel: gpui::Stateful<gpui::Div>,
    props: &InspectorProps<'_>,
    subject: &Subject<'_>,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let scheme = &props.settings.scheme;
    let enabled = preview_visual_controls_enabled(props.preview) && !subject.disabled;
    let media = props.preview.media;
    let overlay = props
        .preview
        .overlay
        .overlay
        .as_ref()
        .filter(|overlay| overlay.enabled && !overlay.path.is_empty());
    let stills: Vec<_> = props
        .project
        .into_iter()
        .flat_map(|project| project.library.files())
        .filter(|file| {
            super::library::media_kind(file, props.library_metadata) == SourceKind::Image
                && super::is_supported_overlay_image_path(std::path::Path::new(&file.path))
        })
        .collect();
    let current = overlay.map(|overlay| {
        let still = stills
            .iter()
            .find(|file| file.path == overlay.path)
            .copied();
        overlay_image_row(&overlay.path, still, props, scheme, cx)
    });
    let sliders = overlay.map(|overlay| {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(theme::ui_rem(CONTROL_GAP))
            .child(overlay_slider(
                OverlaySlider::Size,
                overlay.width,
                enabled,
                media,
                scheme,
                cx,
            ))
            .child(overlay_slider(
                OverlaySlider::Opacity,
                overlay.opacity,
                enabled,
                media,
                scheme,
                cx,
            ))
    });
    let mut cards = button_grid(2);
    let no_stills = stills.is_empty();
    for file in stills {
        cards = cards.child(still_card(
            file,
            overlay.is_some_and(|overlay| overlay.path == file.path),
            enabled,
            props,
            scheme,
            cx,
        ));
    }
    let choose = section(
        if overlay.is_some() {
            "Replace with"
        } else {
            "Choose an image"
        },
        scheme,
    )
    .when(no_stills, |section| {
        section.child(m3::caption("No images in the library yet.", scheme))
    })
    .when(!no_stills, |section| section.child(cards))
    .child(
        m3::Button::new(
            "preview-overlay-replace",
            "Choose a file",
            m3::ButtonVariant::Tonal,
        )
        .focus(props.focuses.overlay_first)
        .enabled(enabled)
        .build(scheme, window, cx)
        .w_full()
        .on_click(cx.listener(|root, _: &ClickEvent, window, cx| {
            root.prompt_selected_overlay_image(window, cx);
        })),
    );
    let has_overlay = overlay.is_some();
    panel
        .debug_selector(|| "preview-overlay-toolbar".to_string())
        .track_focus(props.focuses.overlay_panel)
        .tab_stop(false)
        .on_key_down(cx.listener(|root, event: &gpui::KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                finish_overlay(root, window, cx);
            }
        }))
        .child(
            div()
                .flex_none()
                .flex()
                .h(theme::ui_rem(40.0))
                .px(theme::ui_rem(14.0))
                .child(panel_heading(
                    "Image overlay",
                    format!("On {}", display_name(&subject.file.name)),
                    scheme,
                )),
        )
        .child(
            panel_body("inspector-overlay")
                .children(current)
                .children(sliders)
                .child(choose),
        )
        .child(
            panel_footer()
                .child(
                    m3::Button::new("preview-overlay-done", "Done", m3::ButtonVariant::Filled)
                        .build(scheme, window, cx)
                        .w_full()
                        .on_click(cx.listener(|root, _: &ClickEvent, window, cx| {
                            finish_overlay(root, window, cx);
                        })),
                )
                .child(
                    m3::Button::new(
                        "preview-overlay-remove",
                        "Remove overlay",
                        m3::ButtonVariant::Danger,
                    )
                    .enabled(has_overlay && enabled)
                    .build(scheme, window, cx)
                    .w_full()
                    .on_click(cx.listener(
                        |root, _: &ClickEvent, window, cx| {
                            if root.remove_selected_overlay() {
                                root.focus_registered_control("preview-tool-overlay", window, cx);
                                cx.notify();
                            }
                        },
                    )),
                ),
        )
}

/// `PNG, from the library`.
fn overlay_origin(path: &str, in_library: bool) -> String {
    let format = std::path::Path::new(path)
        .extension()
        .map(|extension| extension.to_string_lossy().to_uppercase())
        .unwrap_or_default();
    let origin = if in_library {
        "from the library"
    } else {
        "from your files"
    };
    if format.is_empty() {
        origin.to_string()
    } else {
        format!("{format}, {origin}")
    }
}

fn overlay_image_row(
    path: &str,
    still: Option<&FileItem>,
    props: &InspectorProps<'_>,
    scheme: &ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let picture = still.map_or_else(
        || {
            div()
                .w_full()
                .aspect_ratio(16.0 / 9.0)
                .rounded(theme::ui_rem(shape::CORNER_SMALL))
                .bg(color(scheme.lane))
                .overflow_hidden()
                .child(
                    gpui::img(PathBuf::from(path))
                        .size_full()
                        .rounded(theme::ui_rem(shape::CORNER_SMALL))
                        .object_fit(ObjectFit::Cover),
                )
        },
        |file| {
            super::library::media_thumbnail(
                file,
                SourceKind::Image,
                props.assets,
                props.library_metadata,
                scheme,
                cx,
            )
        },
    );
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(theme::ui_rem(12.0))
        .child(div().flex_none().w(theme::ui_rem(96.0)).child(picture))
        .child(
            div()
                .min_w_0()
                .child(
                    div()
                        .m3_type(typography::LABEL_LARGE)
                        .truncate()
                        .child(display_name(&name).to_string()),
                )
                .child(m3::caption(overlay_origin(path, still.is_some()), scheme).truncate()),
        )
}

fn still_card(
    file: &FileItem,
    selected: bool,
    enabled: bool,
    props: &InspectorProps<'_>,
    scheme: &ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let name = display_name(&file.name).to_string();
    let path = PathBuf::from(&file.path);
    let (container, content, hovered) = if selected {
        (scheme.primary, scheme.on_primary, scheme.primary)
    } else {
        (
            scheme.surface_container,
            scheme.on_surface,
            scheme.surface_container_high,
        )
    };
    let ring = scheme.secondary;
    div()
        .id(format!("preview-overlay-still-{}", file.id))
        .min_w_0()
        .p(theme::ui_rem(5.0))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(container))
        .text_color(color(content))
        .role(gpui::Role::Button)
        .aria_label(format!("Use {name}"))
        .aria_selected(selected)
        .child(super::library::media_thumbnail(
            file,
            SourceKind::Image,
            props.assets,
            props.library_metadata,
            scheme,
            cx,
        ))
        .child(
            div()
                .mt(theme::ui_rem(5.0))
                .m3_type(typography::BODY_SMALL)
                .font_weight(gpui::FontWeight::MEDIUM)
                .truncate()
                .child(name),
        )
        .when(enabled, |card| {
            card.hover(move |style| style.bg(color(hovered)))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .focus_visible(move |style| {
                    style
                        .ring_width(gpui::px(crate::material::state::FOCUS_INDICATOR_THICKNESS))
                        .ring_color(color(ring))
                })
                .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                    root.use_overlay_image(path.clone(), cx);
                }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::AudioTrack;

    #[test]
    fn the_tab_falls_back_to_what_the_clip_has() {
        assert_eq!(effective_tab(0, true, true), VIDEO_TAB);
        assert_eq!(effective_tab(AUDIO_TAB, true, true), AUDIO_TAB);
        assert_eq!(effective_tab(AUDIO_TAB, true, false), VIDEO_TAB);
        assert_eq!(effective_tab(VIDEO_TAB, false, true), AUDIO_TAB);
    }

    #[test]
    fn sound_summary_follows_the_selected_track() {
        let metadata = SourceMetadata {
            audio_tracks: vec![
                AudioTrack {
                    index: 0,
                    codec: "pcm_s16le".to_string(),
                    ..Default::default()
                },
                AudioTrack {
                    index: 2,
                    codec: "aac".to_string(),
                    channels: Some("2".to_string()),
                    sample_rate: Some("44100".to_string()),
                    bitrate_kbps: Some(128.0),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut config = ConversionConfig {
            selected_audio_tracks: vec![2],
            ..Default::default()
        };
        assert_eq!(
            sound_summary(&metadata, &config),
            "AAC, stereo, 44.1 kHz, 128 kb/s"
        );
        config.selected_audio_tracks = vec![99];
        assert_eq!(sound_summary(&metadata, &config), "PCM");
        assert_eq!(
            sound_summary(&SourceMetadata::default(), &ConversionConfig::default()),
            "No sound"
        );
    }

    #[test]
    fn picture_summary_leaves_out_what_is_unknown() {
        let mut metadata = SourceMetadata {
            width: Some(1920),
            height: Some(1080),
            frame_rate: Some(24.0),
            video_codec: Some("h264".to_string()),
            ..Default::default()
        };
        assert_eq!(picture_summary(&metadata), "1920 × 1080, 24 fps, H.264");
        metadata.frame_rate = None;
        assert_eq!(picture_summary(&metadata), "1920 × 1080, H.264");
    }

    #[test]
    fn link_text_says_where_the_sound_went() {
        assert_eq!(
            link_copy(&AudioLink::Linked, true, None).action,
            "Unlink audio"
        );
        let mut link = AudioLink::Unlinked {
            video: "v".to_string(),
            sound: Some("s".to_string()),
            aligned: true,
        };
        let copy = link_copy(&link, true, Some("A3"));
        assert_eq!(copy.text, "The sound is now a clip on A3.");
        assert!(copy.enabled);
        if let AudioLink::Unlinked { aligned, .. } = &mut link {
            *aligned = false;
        }
        assert!(!link_copy(&link, true, Some("A3")).enabled);
        if let AudioLink::Unlinked { sound, .. } = &mut link {
            *sound = None;
        }
        let copy = link_copy(&link, true, None);
        assert_eq!(copy.action, "Restore audio");
        assert!(copy.enabled);
    }

    #[test]
    fn overlay_sliders_stay_in_range() {
        assert!((OverlaySlider::Size.at(0.0) - MIN_OVERLAY_WIDTH).abs() < 1e-9);
        assert!((OverlaySlider::Size.at(1.0) - 1.0).abs() < 1e-9);
        assert_eq!(
            OverlaySlider::Size.for_key(MIN_OVERLAY_WIDTH, "left"),
            Some(MIN_OVERLAY_WIDTH)
        );
        assert_eq!(OverlaySlider::Opacity.for_key(0.5, "home"), Some(0.0));
        assert_eq!(OverlaySlider::Opacity.for_key(0.5, "a"), None);
        assert_eq!(
            overlay_origin("/a/night.png", true),
            "PNG, from the library"
        );
        assert_eq!(
            overlay_origin("/a/night.png", false),
            "PNG, from your files"
        );
    }

    #[test]
    fn a_sound_source_shows_filters_and_expands_its_details() {
        let mut app = gpui::TestAppContext::single();
        let (root, cx) = app.add_window_view(|_, _| {
            let mut root = ScissorsRoot::new();
            root.apply_visual_fixture(Some(super::super::VisualFixture::SettingsAudioFilters));
            root
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("audio-filters").is_some());
        assert!(cx.debug_bounds("video-filters").is_none());
        assert!(cx.debug_bounds("inspector-source-information").is_none());
        let details = cx
            .debug_bounds("inspector-source-details")
            .unwrap()
            .center();
        cx.simulate_click(details, gpui::Modifiers::default());
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("inspector-source-information").is_some());
        root.read_with(cx, |root, _| assert!(root.workspace_ui.source_details));
    }
}

//! The library panel: imported media as cards to add to the timeline.
use super::components::TooltipButton;
use super::labels::{display_name, format_clock};
use super::m3::{self, M3Text};
use super::media_assets::MediaAssetsState;
use super::project::ProjectRenderState;
use super::project_timeline::{LibraryDragPreview, LibrarySourceDrag};
use super::{
    ClickEvent, Context, DragDropUiState, FileItem, FileQueue, ScissorsRoot, SourceKind,
    SourceMetadataStore, Window, color, preview_panel::preview_duration_seconds, theme,
};
use crate::material::{ColorScheme, Symbol, shape, state as state_tokens, typography};
use gpui::{
    AppContext, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, StyledImage,
    div, prelude::FluentBuilder, px, relative,
};

const FILTERS: [&str; 4] = ["All", "Video", "Audio", "Images"];
/// Space between a card's edge and what it holds.
const CARD_PADDING: f32 = 5.0;
const THUMBNAIL_ASPECT: f32 = 16.0 / 9.0;

#[derive(Clone, Copy)]
pub(super) struct LibraryProps<'a> {
    pub(super) queue: &'a FileQueue,
    /// Index into [`FILTERS`].
    pub(super) filter: usize,
    pub(super) assets: &'a MediaAssetsState,
    pub(super) metadata: &'a SourceMetadataStore,
    /// `None` for a standalone source, which has no timeline to add to.
    pub(super) project: Option<&'a ProjectRenderState>,
    /// Off while an export reads the project.
    pub(super) delete_enabled: bool,
    pub(super) drag: &'a DragDropUiState,
    pub(super) tooltip_visible_id: Option<&'a str>,
}

/// What a file holds, from its probe or, until that is done, from its extension.
pub(super) fn media_kind(file: &FileItem, metadata: &SourceMetadataStore) -> SourceKind {
    if let Some(metadata) = metadata.metadata_for(&file.id) {
        return metadata.source_kind();
    }
    let extension = file.original_format.to_ascii_lowercase();
    if crate::file_filters::AUDIO_FILE_EXTENSIONS.contains(&extension.as_str()) {
        SourceKind::Audio
    } else if crate::file_filters::IMAGE_FILE_EXTENSIONS.contains(&extension.as_str()) {
        SourceKind::Image
    } else {
        SourceKind::Video
    }
}

const fn matches_filter(filter: usize, kind: SourceKind) -> bool {
    match filter {
        1 => matches!(kind, SourceKind::Video),
        2 => matches!(kind, SourceKind::Audio),
        3 => matches!(kind, SourceKind::Image),
        _ => true,
    }
}

/// `MP4, 2 uses`. Standalone sources have no timeline to be used on.
fn card_caption(format: &str, uses: Option<usize>) -> String {
    let format = format.to_uppercase();
    match uses {
        None => format,
        Some(0) => format!("{format}, not used"),
        Some(1) => format!("{format}, 1 use"),
        Some(uses) => format!("{format}, {uses} uses"),
    }
}

pub(super) fn library_panel(
    props: LibraryProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let empty = props.queue.files().is_empty();
    let panel = m3::panel(scheme)
        .id("workspace-library")
        .role(gpui::Role::Region)
        .aria_label("Library")
        .relative()
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(10.0))
        .p(theme::ui_rem(14.0))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap(theme::ui_rem(8.0))
                .h(theme::ui_rem(40.0))
                .child(div().m3_type(typography::TITLE_MEDIUM).child("Library"))
                .when(!empty, |header| {
                    header.child(
                        m3::Button::new("library-import", "Import media", m3::ButtonVariant::Tonal)
                            .icon(Symbol::Add)
                            .build(scheme, window, cx)
                            .on_click(cx.listener(|_, _, window, cx| {
                                ScissorsRoot::prompt_add_source(window, cx);
                            })),
                    )
                }),
        );
    let panel = if empty {
        panel.child(empty_library(scheme, window, cx))
    } else {
        panel
            .child(library_filters(props.filter, scheme, window, cx))
            .child(library_cards(props, scheme, window, cx))
    };
    panel
        .children(props.assets.removed.as_ref().map(|removed| {
            div()
                .flex_none()
                .mx(theme::ui_rem(-8.0))
                .mb(theme::ui_rem(-8.0))
                .child(
                    m3::Toast::new(
                        "library-removed",
                        format!("{} deleted", display_name(&removed.file.name)),
                    )
                    .action(
                        "Undo",
                        cx.listener(|root, _: &ClickEvent, _, cx| {
                            if root.restore_removed_library_source() {
                                cx.notify();
                            }
                        }),
                    )
                    .build(scheme)
                    .justify_between(),
                )
        }))
        .when(props.drag.is_open, |panel| {
            panel.child(drop_overlay(props.drag, scheme))
        })
}

fn library_filters(
    filter: usize,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    m3::SegmentedButton::new("library-filter", "Show", FILTERS)
        .selected(Some(filter))
        .fit_labels()
        .on_select(cx.listener(|root, index: &usize, _, cx| {
            root.workspace_ui.filter = *index;
            cx.notify();
        }))
        .build(scheme, window, cx)
}

fn library_cards(
    props: LibraryProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let cards: Vec<_> = props
        .queue
        .files()
        .iter()
        .filter(|file| matches_filter(props.filter, media_kind(file, props.metadata)))
        .map(|file| media_card(file, props, scheme, window, cx))
        .collect();
    // The cards' own padding reaches into the panel's, so their pictures line up with the title.
    let list = div()
        .id("library-media")
        .flex_1()
        .min_h_0()
        .mx(theme::ui_rem(-9.0))
        .px(theme::ui_rem(4.0))
        .py(theme::ui_rem(2.0))
        .overflow_y_scroll();
    if cards.is_empty() {
        return list.child(
            div()
                .px(theme::ui_rem(12.0))
                .py(theme::ui_rem(24.0))
                .text_center()
                .m3_type(typography::BODY_MEDIUM)
                .text_color(color(scheme.on_surface_variant))
                .child("Nothing of this kind in the library"),
        );
    }
    list.child(
        div()
            .min_w_0()
            .content_start()
            .items_start()
            .grid()
            .grid_cols(2)
            .gap(theme::ui_rem(2.0))
            .children(cards),
    )
}

fn empty_library(
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    div()
        .debug_selector(|| "library-drop-zone".to_string())
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::ui_rem(14.0))
        .px(theme::ui_rem(12.0))
        .text_center()
        .child(
            div()
                .m3_type(typography::TITLE_MEDIUM)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child("Drop files or folders here"),
        )
        .child(
            m3::Button::new("library-import", "Import media", m3::ButtonVariant::Filled)
                .icon(Symbol::Add)
                .build(scheme, window, cx)
                .on_click(cx.listener(|_, _, window, cx| {
                    ScissorsRoot::prompt_add_source(window, cx);
                })),
        )
        .child(m3::caption(
            "Video, audio, images and GIFs. Your original files are never changed.",
            scheme,
        ))
}

/// The drop overlay's two lines: what will be added, and what won't.
fn drop_overlay_text(
    contents: Option<crate::file_filters::DroppedFiles>,
) -> (String, Option<String>) {
    let Some(contents) = contents else {
        return ("Drop to add files".to_string(), None);
    };
    let headline = match contents.supported {
        0 => "Nothing here can be added".to_string(),
        1 => "Drop to add 1 file".to_string(),
        count => format!("Drop to add {count} files"),
    };
    let skipped = match (contents.skipped, contents.supported) {
        (0, _) => None,
        (_, 0) => Some("Scissors takes video, audio, images and GIFs.".to_string()),
        (1, _) => Some("1 file can't be used and will be skipped.".to_string()),
        (count, _) => Some(format!("{count} files can't be used and will be skipped.")),
    };
    (headline, skipped)
}

fn drop_overlay(drag: &DragDropUiState, scheme: &ColorScheme) -> gpui::Div {
    let (headline, detail) = drop_overlay_text(drag.contents);
    m3::panel(scheme)
        .debug_selector(|| "library-drop-overlay".to_string())
        .absolute()
        .inset_0()
        .border_2()
        .border_color(color(scheme.secondary))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme::ui_rem(6.0))
        .p(theme::ui_rem(20.0))
        .text_center()
        .child(div().m3_type(typography::TITLE_MEDIUM).child(headline))
        .children(detail.map(|detail| m3::caption(detail, scheme)))
}

/// The picture of a library entry: a frame, a waveform, or its kind until one is decoded.
pub(super) fn media_thumbnail(
    file: &FileItem,
    kind: SourceKind,
    assets: &MediaAssetsState,
    metadata: &SourceMetadataStore,
    scheme: &ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let frame = div()
        .relative()
        .w_full()
        .flex_none()
        .aspect_ratio(THUMBNAIL_ASPECT)
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .overflow_hidden()
        .bg(color(scheme.lane));
    if let Some(thumbnail) = assets.thumbnails.get(&file.id).cloned() {
        return frame.child(
            gpui::img(thumbnail)
                .size_full()
                .rounded(theme::ui_rem(shape::CORNER_SMALL))
                .object_fit(gpui::ObjectFit::Cover),
        );
    }
    let duration = preview_duration_seconds(metadata.metadata_for(&file.id));
    if kind == SourceKind::Audio
        && duration > 0.0
        && let Some(waveform) = super::waveform::request(&file.path, None, duration, cx)
    {
        return frame.child(
            super::waveform::element(waveform, vec![(0.0, duration)], color(scheme.wave), 2.0)
                .top(relative(0.12))
                .bottom(relative(0.12)),
        );
    }
    frame
        .flex()
        .items_center()
        .justify_center()
        .child(m3::m3_icon(
            match kind {
                SourceKind::Video => Symbol::Movie,
                SourceKind::Audio => Symbol::MusicNote,
                SourceKind::Image => Symbol::Image,
            },
            false,
            24.0,
            color(scheme.on_surface_variant),
        ))
}

#[expect(
    clippy::too_many_lines,
    reason = "A library card combines accessible source selection, drag, add, and removal actions."
)]
fn media_card(
    file: &FileItem,
    props: LibraryProps<'_>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let id = file.id.clone();
    let name = display_name(&file.name).to_string();
    let selected = props.queue.selected_file_id() == Some(id.as_str());
    let kind = media_kind(file, props.metadata);
    let can_add = props.project.is_some_and(|project| {
        project.ready_sources.contains(&file.id) && project.timeline.enabled
    });
    let uses = props.project.map(|project| {
        project
            .timeline
            .clips
            .iter()
            .filter(|(clip, _)| clip.source_id == file.id)
            .count()
    });
    let length = if kind == SourceKind::Image {
        Some("Still".to_string())
    } else {
        Some(preview_duration_seconds(props.metadata.metadata_for(&id)))
            .filter(|duration| *duration > 0.0)
            .map(format_clock)
    };
    let (background, content, muted) = if selected {
        (scheme.primary, scheme.on_primary, scheme.on_primary)
    } else {
        (
            scheme.transparent,
            scheme.on_surface,
            scheme.on_surface_variant,
        )
    };
    let hovered = if selected {
        scheme.primary
    } else {
        scheme.surface_container
    };
    let ring = scheme.secondary;
    let group = format!("library-card-{id}");

    let select = div()
        .id(format!("library-media-{id}"))
        .w_full()
        .min_w_0()
        .p(theme::ui_rem(CARD_PADDING))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(background))
        .text_color(color(content))
        .hover(move |style| style.bg(color(hovered)))
        .role(gpui::Role::Button)
        .aria_label(format!("Select {name}"))
        .aria_selected(selected)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus_visible(move |style| {
            style
                .ring_width(px(state_tokens::FOCUS_INDICATOR_THICKNESS))
                .ring_color(color(ring))
        })
        .on_click(cx.listener({
            let id = id.clone();
            move |root, _: &ClickEvent, _, cx| {
                if root.select_library_source(&id) {
                    cx.notify();
                }
            }
        }))
        .on_key_down(cx.listener({
            let id = id.clone();
            move |root, event: &gpui::KeyDownEvent, _, cx| {
                // Space is left to the play/pause shortcut.
                if event.keystroke.key == "enter" {
                    cx.stop_propagation();
                    if root.select_library_source(&id) {
                        cx.notify();
                    }
                }
            }
        }))
        .child(
            media_thumbnail(file, kind, props.assets, props.metadata, scheme, cx).children(
                length.map(|length| {
                    m3::media_tag(length, scheme)
                        .absolute()
                        .right(theme::ui_rem(5.0))
                        .bottom(theme::ui_rem(5.0))
                }),
            ),
        )
        .child(
            div()
                .mt(theme::ui_rem(5.0))
                .m3_type(typography::BODY_SMALL)
                .font_weight(gpui::FontWeight::MEDIUM)
                .truncate()
                .child(name.clone()),
        )
        .child(
            div()
                .m3_type(typography::BODY_SMALL)
                .text_color(color(muted))
                .truncate()
                .child(card_caption(&file.original_format, uses)),
        )
        .when(can_add, |card| {
            let name = name.clone();
            let scheme = *scheme;
            card.cursor_grab()
                .on_drag(LibrarySourceDrag(id.clone()), move |_, _, _, cx| {
                    cx.new(|_| LibraryDragPreview {
                        name: name.clone(),
                        scheme,
                    })
                })
        });

    div()
        .id(group.clone())
        .group(group.clone())
        .relative()
        .min_w_0()
        .child(select)
        .child(
            div()
                .id(format!("library-actions-{id}"))
                .absolute()
                .top(theme::ui_rem(10.0))
                .left(theme::ui_rem(10.0))
                .right(theme::ui_rem(10.0))
                .flex()
                .justify_between()
                .opacity(if selected { 1.0 } else { 0.0 })
                .group_hover(group, |style| style.opacity(1.0))
                .contains_focus(|style| style.opacity(1.0))
                .child(card_action(
                    CardAction::Add,
                    &id,
                    &name,
                    can_add,
                    props.tooltip_visible_id,
                    scheme,
                    window,
                    cx,
                ))
                .child(card_action(
                    CardAction::Delete,
                    &id,
                    &name,
                    props.delete_enabled,
                    props.tooltip_visible_id,
                    scheme,
                    window,
                    cx,
                )),
        )
}

#[derive(Clone, Copy)]
enum CardAction {
    Add,
    Delete,
}

#[expect(
    clippy::too_many_arguments,
    reason = "Card actions pass the source and its state beside the render context."
)]
fn card_action(
    action: CardAction,
    id: &str,
    name: &str,
    enabled: bool,
    tooltip_visible_id: Option<&str>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let (key, symbol, tooltip, label) = match action {
        CardAction::Add => (
            "add",
            Symbol::Add,
            "Add to timeline",
            format!("Add {name} to timeline"),
        ),
        CardAction::Delete => (
            "delete",
            Symbol::Delete,
            "Delete",
            format!("Delete {name} from library"),
        ),
    };
    let button_id = format!("library-{key}-{id}");
    let source = id.to_string();
    TooltipButton::new(button_id.clone(), symbol, tooltip, tooltip_visible_id)
        .accessible_label(label)
        .variant(m3::IconButtonVariant::Media)
        .size(m3::IconButtonSize::Compact)
        .enabled(enabled)
        .build(scheme, window, cx)
        .debug_selector(move || button_id)
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .on_click(cx.listener(move |root, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    let changed = match action {
                        CardAction::Add => root.add_library_clip(&source),
                        CardAction::Delete if root.project.enabled => {
                            root.remove_library_source_with_undo(&source, cx)
                        }
                        CardAction::Delete => root.remove_file_from_queue(&source),
                    };
                    if changed {
                        cx.notify();
                    }
                }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::project_timeline::TimelineView;
    use crate::app::{Entity, FocusHandle, IntoElement, Render, VisualFixture};
    use crate::file_filters::DroppedFiles;
    use gpui::{Modifiers, MouseButton, TestAppContext, point};

    #[test]
    fn captions_count_timeline_uses() {
        assert_eq!(card_caption("mp4", Some(0)), "MP4, not used");
        assert_eq!(card_caption("mp4", Some(1)), "MP4, 1 use");
        assert_eq!(card_caption("mov", Some(2)), "MOV, 2 uses");
        assert_eq!(card_caption("wav", None), "WAV");
    }

    #[test]
    fn the_drop_overlay_says_what_will_be_skipped() {
        let text = |supported, skipped| {
            let (headline, detail) = drop_overlay_text(Some(DroppedFiles { supported, skipped }));
            format!("{headline} / {}", detail.unwrap_or_default())
        };
        assert_eq!(text(1, 0), "Drop to add 1 file / ");
        assert_eq!(
            text(6, 2),
            "Drop to add 6 files / 2 files can't be used and will be skipped."
        );
        assert_eq!(
            text(0, 3),
            "Nothing here can be added / Scissors takes video, audio, images and GIFs."
        );
        assert_eq!(drop_overlay_text(None).0, "Drop to add files");
    }

    struct LibraryTestView {
        root: Entity<ScissorsRoot>,
        focus: FocusHandle,
        timeline: bool,
    }

    impl Render for LibraryTestView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.root.update(cx, |root, cx| {
                let project = root.project_render_state(cx).unwrap();
                let props = LibraryProps {
                    queue: &project.library,
                    filter: root.workspace_ui.filter,
                    assets: &root.media_assets,
                    metadata: &root.source_metadata,
                    project: Some(&project),
                    delete_enabled: !root.is_processing,
                    drag: &root.drag_drop_ui,
                    tooltip_visible_id: None,
                };
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_none()
                            .w(theme::ui_rem(300.0))
                            .h(theme::ui_rem(320.0))
                            .child(library_panel(props, &project.timeline.scheme, window, cx)),
                    )
                    .when(self.timeline, |view| {
                        view.child(super::super::project_timeline::project_timeline(
                            &project.timeline,
                            &self.focus,
                            window,
                            cx,
                        ))
                    })
            })
        }
    }

    fn library_view(
        app: &mut TestAppContext,
        timeline: bool,
        setup: impl FnOnce(&mut ScissorsRoot),
    ) -> (Entity<ScissorsRoot>, &mut gpui::VisualTestContext) {
        let (view, cx) = app.add_window_view(|_, cx| {
            let root = cx.new(|_| {
                let mut root = ScissorsRoot::new();
                root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
                setup(&mut root);
                root
            });
            LibraryTestView {
                root,
                focus: cx.focus_handle(),
                timeline,
            }
        });
        let root = view.read_with(cx, |view, _| view.root.clone());
        cx.update(|window, cx| window.draw(cx).clear());
        (root, cx)
    }

    #[test]
    fn cards_add_to_the_timeline_and_leave_the_library() {
        let mut app = TestAppContext::single();
        let (root, cx) = library_view(&mut app, false, |_| {});
        let count = root.read_with(cx, |root, _| root.project.clips.len());
        let add = cx.debug_bounds("library-add-library-video").unwrap();
        cx.simulate_click(add.center(), Modifiers::default());
        root.read_with(cx, |root, _| {
            assert_eq!(root.project.clips.len(), count + 1);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let delete = cx.debug_bounds("library-delete-library-video").unwrap();
        cx.simulate_click(delete.center(), Modifiers::default());
        root.read_with(cx, |root, _| {
            assert!(root.project.library.file_by_id("library-video").is_none());
            assert_eq!(root.project.clips.len(), count + 1);
        });
        cx.update(|window, cx| window.draw(cx).clear());
        let undo = cx.debug_bounds("library-removed-action").unwrap();
        cx.simulate_click(undo.center(), Modifiers::default());
        root.read_with(cx, |root, _| {
            assert!(root.project.library.file_by_id("library-video").is_some());
        });
    }

    #[test]
    fn drop_zone_only_appears_when_the_library_is_empty() {
        let mut app = TestAppContext::single();
        let (root, cx) = library_view(&mut app, false, |_| {});
        assert!(cx.debug_bounds("library-drop-zone").is_none());
        root.update(cx, |root, cx| {
            root.workspace_ui.filter = 3;
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("library-drop-zone").is_none());
        root.update(cx, |root, cx| {
            root.project.library = FileQueue::new();
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear());
        assert!(cx.debug_bounds("library-drop-zone").is_some());
    }

    #[test]
    fn media_card_drop_places_a_new_clip_at_visible_time() {
        for (empty, processing) in [(false, false), (true, false), (false, true)] {
            let mut app = TestAppContext::single();
            let (root, cx) = library_view(&mut app, true, |root| {
                root.preview_ui.timeline_snap = false;
                root.is_processing = processing;
                if empty {
                    root.project.clips.replace(
                        Vec::new(),
                        &mut root.file_queue,
                        &mut root.source_metadata,
                    );
                }
            });
            // The middle of the picture, clear of the action buttons above it.
            let add = cx.debug_bounds("library-add-library-video").unwrap();
            let start = add.center() + point(px(30.0), px(24.0));
            let bounds =
                root.read_with(cx, |root, _| root.preview_ui.timeline_track_bounds.unwrap());
            let initial_count = root.read_with(cx, |root, _| root.project.clips.len());
            // Zoom and pan before dropping; fitting the project would give a different time.
            cx.simulate_event(gpui::PinchEvent {
                position: bounds.center(),
                delta: 1.0,
                ..Default::default()
            });
            cx.simulate_event(gpui::ScrollWheelEvent {
                position: bounds.center(),
                delta: gpui::ScrollDelta::Pixels(point(-bounds.size.width * 0.5, px(0.0))),
                ..Default::default()
            });
            cx.update(|window, cx| window.draw(cx).clear());
            let original_view = root.read_with(cx, |root, _| root.project_timeline_view());
            let end = point(bounds.left() + bounds.size.width * 0.75, bounds.center().y);
            let expected = root.read_with(cx, |root, _| {
                // The full view zoomed to its middle half: 25% in, plus 75% of half.
                let full = TimelineView::fit(root.project_duration()).span();
                let requested = crate::numeric::rounded_f64_to_u64(full * 625.0);
                let preceding_end = root
                    .project_timeline_clips()
                    .iter()
                    .filter(|(clip, _)| {
                        clip.track == root.project.tracks.primary()
                            && clip.offset_millis <= requested
                    })
                    .map(|(_, source)| {
                        source.offset_millis.saturating_add(
                            scissors_core::project_timeline::clip_duration_millis(source),
                        )
                    })
                    .max()
                    .unwrap_or(0);
                requested.max(preceding_end)
            });
            cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
            cx.simulate_mouse_move(
                point(start.x + px(8.0), start.y),
                MouseButton::Left,
                Modifiers::default(),
            );
            cx.update(|window, cx| window.draw(cx).clear());
            cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
            cx.update(|window, cx| window.draw(cx).clear());
            cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
            root.read_with(cx, |root, _| {
                assert_eq!(
                    root.project.clips.len(),
                    initial_count + usize::from(!processing)
                );
                if processing {
                    return;
                }
                let clip = root.project.clips.last().unwrap();
                assert_eq!(clip.source_id, "library-video");
                assert!(clip.offset_millis.abs_diff(expected) <= 1);
                assert_eq!(root.project.library.files().len(), 2);
                assert_eq!(root.file_queue.selected_file_id(), Some(clip.id.as_str()));
                assert_eq!(root.project_timeline_view(), original_view);
            });
        }
    }
}

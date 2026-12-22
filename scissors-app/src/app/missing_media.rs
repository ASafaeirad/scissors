//! Project media that was moved, renamed, or deleted: which files are gone, and pointing the
//! project at where they are now.
use super::accessibility::{ScissorsFocusKey, handle_modal_tab_navigation};
use super::m3::{self, M3Text};
use super::{
    ClickEvent, Context, FileItem, InteractiveElement, ParentElement, PathBuf, ScissorsRoot,
    StatefulInteractiveElement, Styled, Window, color, discover_supported_source_paths, div,
    missing_file_dialog, pick_missing_file, pick_source_folder, source_folder_dialog, theme,
};
use crate::material::{Symbol, shape, typography};
use gpui::AppContext;
use std::path::Path;

/// `One file is missing` or `3 files are missing`.
fn missing_headline(count: usize) -> String {
    if count == 1 {
        "One file is missing".to_string()
    } else {
        format!("{count} files are missing")
    }
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |name| name.to_string_lossy().into())
}

/// Points `file` at `path`, keeping its settings.
fn relink(file: &mut FileItem, path: &Path) {
    let moved = FileItem::from_os_path(file.id.clone(), path);
    file.path = moved.path;
    file.name = moved.name;
    file.size_bytes = moved.size_bytes;
    file.original_format = moved.original_format;
}

impl ScissorsRoot {
    fn project_media_paths(&self) -> std::collections::BTreeSet<String> {
        self.project
            .library
            .files()
            .iter()
            .chain(
                self.project
                    .clips
                    .iter()
                    .filter_map(|clip| self.file_queue.file_by_id(&clip.id)),
            )
            .map(|file| file.path.clone())
            .collect()
    }

    /// Checks a project that was just opened, and asks about files that are gone.
    pub(super) fn look_for_missing_media(&self, cx: &Context<Self>) {
        let paths = self.project_media_paths();
        cx.spawn(async move |this, cx| {
            let missing = cx
                .background_spawn(async move {
                    paths
                        .into_iter()
                        .filter(|path| !Path::new(path).exists())
                        .collect::<Vec<_>>()
                })
                .await;
            this.update(cx, |root, cx| {
                // The project can have been replaced during the check.
                let current = root.project_media_paths();
                root.project.missing = missing
                    .into_iter()
                    .filter(|path| current.contains(path))
                    .collect();
                root.project.missing_dialog = !root.project.missing.is_empty();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn show_missing_media(&mut self) {
        self.project.missing_dialog = !self.project.missing.is_empty();
    }

    /// Replaces missing paths with the ones found. Returns the files to probe again.
    fn relink_missing_media(&mut self, found: &[(String, PathBuf)]) -> Vec<(String, String)> {
        let mut targets = Vec::new();
        for (old, path) in found {
            if !self.project.missing.remove(old) {
                continue;
            }
            for file in self
                .project
                .library
                .files_mut()
                .iter_mut()
                .chain(self.file_queue.files_mut())
                .filter(|file| file.path == *old)
            {
                relink(file, path);
                targets.push((file.id.clone(), file.path.clone()));
            }
        }
        if !targets.is_empty() {
            // Undo steps still hold the old paths.
            self.project.history.clear();
        }
        self.project.missing_dialog &= !self.project.missing.is_empty();
        targets
    }

    fn apply_found_media(&mut self, found: &[(String, PathBuf)], cx: &mut Context<Self>) {
        for (id, path) in self.relink_missing_media(found) {
            self.media_assets.thumbnails.remove(&id);
            self.queue_restored_source_metadata_probe(id, path, cx);
        }
        cx.notify();
    }

    fn prompt_missing_file(missing: String, window: &Window, cx: &Context<Self>) {
        let dialog = missing_file_dialog(window, &file_name(&missing));
        cx.spawn(async move |this, cx| {
            let Some(path) = pick_missing_file(dialog).await else {
                return;
            };
            this.update(cx, |root, cx| {
                root.apply_found_media(&[(missing, path)], cx);
            })
            .ok();
        })
        .detach();
    }

    fn prompt_missing_folder(&self, window: &Window, cx: &Context<Self>) {
        let dialog = source_folder_dialog(window);
        let missing: Vec<_> = self.project.missing.iter().cloned().collect();
        cx.spawn(async move |this, cx| {
            let Some(folder) = pick_source_folder(dialog).await else {
                return;
            };
            let found = cx
                .background_spawn(async move {
                    match_by_name(&missing, &discover_supported_source_paths(vec![folder]))
                })
                .await;
            this.update(cx, |root, cx| root.apply_found_media(&found, cx))
                .ok();
        })
        .detach();
    }

    fn close_missing_media(&mut self, cx: &mut Context<Self>) {
        self.project.missing_dialog = false;
        cx.notify();
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The dialog lists the missing files between its text and its actions."
    )]
    pub(super) fn render_missing_media_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = &m3::scheme(self.appearance.color_theme, cx);
        let mut missing: Vec<_> = self.project.missing.iter().cloned().collect();
        missing.sort_by_key(|path| file_name(path));
        let find_focuses: Vec<_> = (0..missing.len())
            .map(|index| {
                self.ensure_focus(
                    ScissorsFocusKey::Control(format!("missing-media-find-{index}")),
                    true,
                    cx,
                )
            })
            .collect();
        let [open_focus, folder_focus] = ["open", "folder"].map(|control| {
            self.ensure_focus(
                ScissorsFocusKey::Control(format!("missing-media-{control}")),
                true,
                cx,
            )
        });
        if !find_focuses
            .iter()
            .chain([&open_focus, &folder_focus])
            .any(|focus| focus.contains_focused(window, cx))
        {
            folder_focus.focus(window, cx);
        }
        let first_focus = find_focuses.first().unwrap_or(&open_focus).clone();
        let last_focus = folder_focus.clone();
        let project = self.project_header_props().title;
        let text = if missing.len() == 1 {
            format!(
                "It was moved, renamed or deleted since you last opened {project}. Its clips keep their cuts and settings."
            )
        } else {
            format!(
                "They were moved, renamed or deleted since you last opened {project}. Their clips keep their cuts and settings."
            )
        };
        let plural = missing.len() > 1;
        let rows: Vec<_> = missing
            .into_iter()
            .zip(&find_focuses)
            .enumerate()
            .map(|(index, (path, focus))| {
                let folder = Path::new(&path)
                    .parent()
                    .map_or_else(String::new, |folder| folder.display().to_string());
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::ui_rem(12.0))
                    .h(theme::ui_rem(56.0))
                    .pl(theme::ui_rem(12.0))
                    .pr(theme::ui_rem(8.0))
                    .rounded(theme::ui_rem(shape::CORNER_SMALL))
                    .bg(color(scheme.surface_container))
                    .child(m3::m3_icon(Symbol::Error, true, 18.0, color(scheme.error)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .m3_type(typography::LABEL_LARGE)
                                    .text_color(color(scheme.on_surface))
                                    .child(file_name(&path)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .m3_type(typography::BODY_SMALL)
                                    .child(format!("Was in {folder}")),
                            ),
                    )
                    .child(
                        m3::Button::new(
                            format!("missing-media-find-{index}"),
                            "Find file",
                            m3::ButtonVariant::Tonal,
                        )
                        .focus(focus)
                        .build(scheme, window, cx)
                        .on_click(cx.listener(
                            move |_, _: &ClickEvent, window, cx| {
                                Self::prompt_missing_file(path.clone(), window, cx);
                            },
                        )),
                    )
            })
            .collect();
        let dialog = m3::message_dialog(
            "missing-media-dialog",
            missing_headline(rows.len()),
            text,
            scheme,
        )
        .child(
            div()
                .id("missing-media-files")
                .max_h(theme::ui_rem(304.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(theme::ui_rem(6.0))
                .children(rows),
        )
        .child(
            m3::dialog_actions()
                .child(
                    m3::Button::new(
                        "missing-media-open",
                        if plural {
                            "Open without them"
                        } else {
                            "Open without it"
                        },
                        m3::ButtonVariant::Tonal,
                    )
                    .focus(&open_focus)
                    .build(scheme, window, cx)
                    .on_click(
                        cx.listener(|root, _: &ClickEvent, _, cx| root.close_missing_media(cx)),
                    ),
                )
                .child(
                    m3::Button::new(
                        "missing-media-folder",
                        "Look in a folder",
                        m3::ButtonVariant::Filled,
                    )
                    .focus(&folder_focus)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(
                        |root, _: &ClickEvent, window, cx| {
                            root.prompt_missing_folder(window, cx);
                        },
                    )),
                ),
        );
        m3::scrim("missing-media-scrim", 1.0, scheme)
            .on_key_down(
                cx.listener(move |root, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        root.close_missing_media(cx);
                        return;
                    }
                    handle_modal_tab_navigation(event, &first_focus, &last_focus, window, cx);
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(dialog)
    }
}

/// Pairs missing paths with files of the same name.
fn match_by_name(missing: &[String], candidates: &[PathBuf]) -> Vec<(String, PathBuf)> {
    missing
        .iter()
        .filter_map(|path| {
            let name = file_name(path);
            let found = candidates
                .iter()
                .find(|candidate| candidate.file_name().is_some_and(|other| *other == *name))?;
            Some((path.clone(), found.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::VisualFixture;

    #[test]
    fn found_files_replace_the_missing_path_in_the_library_and_on_the_timeline() {
        let mut root = ScissorsRoot::new();
        root.apply_visual_fixture(Some(VisualFixture::ProjectTimeline));
        let old = root.project.library.files()[0].path.clone();
        let clips = root
            .file_queue
            .files()
            .iter()
            .filter(|file| file.path == old)
            .count();
        root.project.missing.insert(old.clone());
        root.show_missing_media();
        assert!(root.project.missing_dialog);

        let targets = root.relink_missing_media(&[(old.clone(), PathBuf::from("/new/found.mov"))]);
        assert_eq!(targets.len(), clips + 1);
        assert!(root.project.missing.is_empty());
        assert!(!root.project.missing_dialog);
        assert!(!root.project_media_paths().contains(&old));
        let file = &root.project.library.files()[0];
        assert_eq!(
            (file.name.as_str(), file.original_format.as_str()),
            ("found.mov", "mov")
        );
    }

    #[test]
    fn a_folder_is_searched_by_file_name() {
        let missing = ["/a/one.mp4".to_string(), "/a/two.mp4".to_string()];
        let candidates = [PathBuf::from("/b/c/two.mp4"), PathBuf::from("/b/other.mp4")];
        assert_eq!(
            match_by_name(&missing, &candidates),
            [("/a/two.mp4".to_string(), PathBuf::from("/b/c/two.mp4"))]
        );
        assert_eq!(missing_headline(1), "One file is missing");
        assert_eq!(missing_headline(2), "2 files are missing");
    }
}

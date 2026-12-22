//! Cached source thumbnails and the media just deleted from the library.
use super::{Context, FileItem, RenderImage, ScissorsRoot};
use std::time::Duration;
use std::{collections::HashMap, process::Command, sync::Arc};

#[derive(Default)]
pub(super) struct MediaAssetsState {
    pub(super) thumbnails: HashMap<String, Arc<RenderImage>>,
    /// The last library entry deleted, while its Undo is on offer.
    pub(super) removed: Option<RemovedSource>,
    removals: u64,
}

/// How long a deleted library entry can be brought back.
const UNDO_REMOVAL_WINDOW: Duration = Duration::from_secs(8);

/// A library entry with everything needed to put it back.
pub(super) struct RemovedSource {
    pub(super) file: FileItem,
    index: usize,
    selected: bool,
    thumbnail: Option<Arc<RenderImage>>,
    removal: u64,
}

impl ScissorsRoot {
    /// Deletes a library entry and offers to undo that for a while. Clips made from it stay.
    pub(super) fn remove_library_source_with_undo(&mut self, id: &str, cx: &Context<Self>) -> bool {
        let library = &self.project.library;
        let Some(index) = library.files().iter().position(|file| file.id == id) else {
            return false;
        };
        let file = library.files()[index].clone();
        let selected = library.selected_file_id() == Some(id);
        let thumbnail = self.media_assets.thumbnails.get(id).cloned();
        if !self.remove_library_source(id) {
            return false;
        }
        self.media_assets.removals += 1;
        let removal = self.media_assets.removals;
        self.media_assets.removed = Some(RemovedSource {
            file,
            index,
            selected,
            thumbnail,
            removal,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_REMOVAL_WINDOW).await;
            this.update(cx, |root, cx| {
                if root
                    .media_assets
                    .removed
                    .as_ref()
                    .is_some_and(|removed| removed.removal == removal)
                {
                    root.media_assets.removed = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        true
    }

    pub(super) fn restore_removed_library_source(&mut self) -> bool {
        // An export keeps the project as it was when it started.
        if self.is_processing {
            return false;
        }
        let Some(removed) = self.media_assets.removed.take() else {
            return false;
        };
        let id = removed.file.id.clone();
        if let Some(thumbnail) = removed.thumbnail {
            self.media_assets.thumbnails.insert(id.clone(), thumbnail);
        }
        self.project
            .library
            .insert_file(removed.index, removed.file);
        if removed.selected {
            self.project.library.select_existing_file(&id);
        }
        true
    }
}

/// Decode a single small frame off the UI thread. GPUI uploads BGRA pixels.
pub(super) fn video_thumbnail(path: &str) -> Option<Arc<RenderImage>> {
    let output = Command::new(crate::runtime_binaries::ffmpeg_executable())
        .args([
            "-v",
            "error",
            "-nostdin",
            "-i",
            path,
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=256:144:force_original_aspect_ratio=decrease",
            "-threads",
            "1",
            "-f",
            "image2pipe",
            "-c:v",
            "png",
            "pipe:1",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let mut pixels = image::load_from_memory(&output.stdout).ok()?.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(pixels)
    ])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext;

    #[gpui::test]
    fn a_deleted_library_entry_comes_back_in_place(cx: &mut gpui::TestAppContext) {
        let root = cx.new(|_| {
            let mut root = ScissorsRoot::new();
            root.project.enabled = true;
            for id in ["a", "b", "c"] {
                root.project
                    .library
                    .add_file(FileItem::from_path(id, format!("/tmp/{id}.mp4"), 1));
            }
            root.project.library.select_existing_file("b");
            root
        });
        let ids = |root: &ScissorsRoot| {
            root.project
                .library
                .files()
                .iter()
                .map(|file| file.id.clone())
                .collect::<Vec<_>>()
        };
        root.update(cx, |root, cx| {
            assert!(root.remove_library_source_with_undo("b", cx));
            assert_eq!(ids(root), ["a", "c"]);
            assert!(root.restore_removed_library_source());
            assert_eq!(ids(root), ["a", "b", "c"]);
            assert_eq!(root.project.library.selected_file_id(), Some("b"));
            assert!(root.remove_library_source_with_undo("a", cx));
        });
        cx.executor().advance_clock(UNDO_REMOVAL_WINDOW);
        cx.run_until_parked();
        root.update(cx, |root, _| {
            assert!(!root.restore_removed_library_source());
            assert_eq!(ids(root), ["b", "c"]);
        });
    }

    #[test]
    #[ignore = "requires FFmpeg; run with --ignored"]
    fn video_thumbnail_decodes_a_bounded_bgra_frame_and_handles_missing_media() {
        let path = std::env::temp_dir().join(format!(
            "scissors-library-thumbnail-{}.mp4",
            std::process::id()
        ));
        let status = Command::new(crate::runtime_binaries::ffmpeg_executable())
            .args([
                "-v",
                "error",
                "-nostdin",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=640x360:d=0.1",
                "-threads",
                "1",
            ])
            .arg(&path)
            .status()
            .expect("generate thumbnail fixture");
        assert!(status.success());
        let thumbnail = video_thumbnail(path.to_str().unwrap()).expect("decode video thumbnail");
        std::fs::remove_file(path).unwrap();
        assert_eq!(thumbnail.size(0).width, gpui::DevicePixels(256));
        assert_eq!(thumbnail.size(0).height, gpui::DevicePixels(144));
        let pixel = &thumbnail.as_bytes(0).unwrap()[..4];
        assert!(pixel[2] > 240 && pixel[0] < 10 && pixel[1] < 10);
        assert_eq!(pixel[3], 255);
        assert!(video_thumbnail("/missing/scissors-library-thumbnail.mp4").is_none());
    }
}

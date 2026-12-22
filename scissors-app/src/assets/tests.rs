use super::*;

mod scissors_assets {
    use super::*;

    #[test]
    fn load_returns_scissors_icon_svg() {
        let loaded = ScissorsAssets
            .load(ICON_APP)
            .expect("asset load should not fail");

        assert!(
            loaded
                .as_deref()
                .is_some_and(|bytes| bytes.starts_with(b"<svg"))
        );
    }

    #[test]
    fn load_returns_none_for_unknown_asset() {
        let loaded = ScissorsAssets
            .load("icons/missing.svg")
            .expect("asset load should not fail");

        assert!(loaded.is_none());
    }

    #[test]
    fn list_returns_original_scissors_icon_assets() {
        let listed = ScissorsAssets
            .list("icons")
            .expect("asset list should not fail");

        for icon_name in [
            "arrow-down.svg",
            "bookmark.svg",
            "captions.svg",
            "check.svg",
            "close.svg",
            "copy.svg",
            "crop.svg",
            "download-02.svg",
            "file-image.svg",
            "file-import.svg",
            "file-video.svg",
            "flip-horizontal.svg",
            "flip-vertical.svg",
            "folder-import.svg",
            "hard-drive.svg",
            "audio-filters.svg",
            "layout-list.svg",
            "list-checks.svg",
            "minus.svg",
            "music.svg",
            "pause.svg",
            "pause2.svg",
            "play.svg",
            "plus.svg",
            "refresh.svg",
            "rotate-cw.svg",
            "settings.svg",
            "spinner.svg",
            "square.svg",
            "tags.svg",
            "terminal.svg",
            "trash.svg",
            "unfold-more.svg",
            "video-filters.svg",
        ] {
            assert!(
                listed.iter().any(|name| name.as_ref() == icon_name),
                "{icon_name} should be listed"
            );
            let path = format!("icons/{icon_name}");
            assert!(
                ScissorsAssets
                    .load(&path)
                    .expect("asset load should not fail")
                    .is_some(),
                "{path} should load"
            );
        }
    }

    #[test]
    fn ui_icon_assets_use_hugeicons_stroke_style() {
        let renderer = gpui::SvgRenderer::new(std::sync::Arc::new(ScissorsAssets));

        for icon in [
            ICON_ARROW_DOWN,
            ICON_LAYOUT_LIST,
            ICON_LIST_CHECKS,
            ICON_TERMINAL,
            ICON_CHECK,
            ICON_COPY,
            ICON_UNFOLD_MORE,
            ICON_CLOSE,
            ICON_DOWNLOAD_02,
            ICON_FILE_IMPORT,
            ICON_FOLDER_IMPORT,
            ICON_HARD_DRIVE,
            ICON_FILE_VIDEO,
            ICON_FILE_IMAGE,
            ICON_MUSIC,
            ICON_VIDEO_FILTERS,
            ICON_AUDIO_FILTERS,
            ICON_CAPTIONS,
            ICON_TAGS,
            ICON_BOOKMARK,
            ICON_SETTINGS,
            ICON_PLUS,
            ICON_MINUS,
            ICON_PLAY,
            ICON_PAUSE,
            ICON_PAUSE_2,
            ICON_ROTATE_CW,
            ICON_REFRESH,
            ICON_FLIP_HORIZONTAL,
            ICON_FLIP_VERTICAL,
            ICON_CROP,
            ICON_SPINNER,
            ICON_SQUARE,
            ICON_TRASH,
            ICON_SCISSORS,
        ] {
            let loaded = ScissorsAssets
                .load(icon)
                .expect("asset load should not fail")
                .expect("icon asset should exist");
            let svg = std::str::from_utf8(loaded.as_ref()).expect("svg should be utf8");

            assert!(
                svg.contains(r#"viewBox="0 0 24 24""#),
                "{icon} should use the Hugeicons 24px grid"
            );
            assert!(
                svg.contains(r#"fill="none""#),
                "{icon} should use stroke rendering"
            );
            assert!(
                svg.contains(r#"stroke="currentColor""#),
                "{icon} should inherit GPUI text_color"
            );
            assert!(
                svg.contains(r#"stroke-width="1.5""#),
                "{icon} should use the Hugeicons stroke weight"
            );
            assert!(
                !svg.contains(r#" key=""#),
                "{icon} should not include React-only metadata"
            );
            renderer
                .render_single_frame(loaded.as_ref(), 1.0)
                .unwrap_or_else(|error| panic!("{icon} should render: {error}"));
        }
    }

    #[test]
    fn scissors_font_features_enable_requested_opentype_tags() {
        let features = scissors_font_features();

        assert_eq!(features.tag_value_list(), [("kern".to_string(), 1)]);
    }

    #[test]
    fn scissors_tabular_number_font_features_enable_requested_opentype_tags() {
        let features = scissors_tabular_number_font_features();

        assert_eq!(
            features.tag_value_list(),
            [("kern".to_string(), 1), ("tnum".to_string(), 1)]
        );
    }

    #[test]
    fn list_returns_bundled_font_faces() {
        let listed = ScissorsAssets
            .list("fonts")
            .expect("asset list should not fail");

        assert_eq!(
            listed,
            [
                SharedString::from("OverusedGrotesk-Roman.ttf"),
                SharedString::from("OverusedGrotesk-Medium.ttf"),
                SharedString::from("Inter-Regular.ttf"),
                SharedString::from("Inter-Medium.ttf"),
                SharedString::from("Inter-SemiBold.ttf"),
                SharedString::from("Inter-Bold.ttf"),
                SharedString::from("RobotoMono-Regular.ttf"),
            ]
        );
    }

    #[test]
    fn load_returns_each_bundled_font_face() {
        for path in [
            SCISSORS_FONT_REGULAR_PATH,
            SCISSORS_FONT_MEDIUM_PATH,
            INTER_REGULAR_PATH,
            INTER_MEDIUM_PATH,
            INTER_SEMIBOLD_PATH,
            INTER_BOLD_PATH,
            ROBOTO_MONO_REGULAR_PATH,
        ] {
            assert!(
                ScissorsAssets
                    .load(path)
                    .expect("asset load should not fail")
                    .is_some(),
                "{path} should load"
            );
        }
    }
}

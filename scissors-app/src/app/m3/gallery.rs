//! Every component on one page, for reviewing changes in both themes. Run it with
//! `SCISSORS_GPUI_VISUAL_FIXTURE=m3-gallery SCISSORS_VISUAL_THEME=dark cargo xtask run`.

use super::{
    Button, ButtonSize, ButtonVariant, Checkbox, Chip, ColorScheme, ColorSwatch, IconButton,
    IconButtonSize, IconButtonVariant, LinearProgress, ListItem, ListRow, M3Text, Menu, MenuItem,
    Notice, PresetItem, SegmentedButton, Select, Slider, Switch, SwitchRow, Symbol, TextField,
    Toast, Toggle, caption, color, div, key_hint, list_subheader, media_tag, panel,
    section_heading, theme, tooltip_bubble,
};
use crate::app::{Context, ScissorsRoot, Window};
use crate::material::{spacing, typography};
use gpui::{ParentElement, StatefulInteractiveElement, Styled};

#[derive(Clone, Debug)]
pub(in crate::app) struct M3GalleryState {
    segment: usize,
    choice: usize,
    preset: usize,
    on: bool,
}

impl M3GalleryState {
    pub(in crate::app) const fn new() -> Self {
        Self {
            segment: 0,
            choice: 0,
            preset: 0,
            on: true,
        }
    }
}

const FORMATS: [&str; 3] = ["MP4", "WebM", "MOV"];
const PRESETS: [&str; 3] = ["YouTube 1080p", "TikTok and Reels", "Discord"];

impl ScissorsRoot {
    pub(in crate::app) fn render_m3_gallery(
        &self,
        state: &M3GalleryState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        super::update_color_schemes(self.appearance.accent_color, cx);
        let scheme = &super::scheme(self.appearance.color_theme, cx);
        div()
            .size_full()
            .flex()
            .gap(theme::ui_rem(spacing::SPACE_3))
            .p(theme::ui_rem(spacing::SPACE_4))
            .bg(color(scheme.surface))
            .text_color(color(scheme.on_surface))
            .m3_type(typography::BODY_MEDIUM)
            .child(
                column(scheme)
                    .child(section_heading("Buttons", scheme))
                    .child(button_rows(scheme, window, cx))
                    .child(section_heading("Icon buttons", scheme))
                    .child(icon_button_rows(state, scheme, window, cx))
                    .child(section_heading("Toggles", scheme))
                    .child(Self::toggle_row(state, scheme, window, cx))
                    .child(section_heading("Words", scheme))
                    .child(chip_row(scheme, window, cx))
                    .child(section_heading("Accents", scheme))
                    .child(self.swatch_row(scheme, window, cx)),
            )
            .child(
                column(scheme)
                    .child(section_heading("Choices", scheme))
                    .child(Self::segments(state, scheme, window, cx))
                    .child(Self::switches(state, scheme, window, cx))
                    .child(section_heading("Sliders", scheme))
                    .child(
                        Slider::new("gallery-slider", "Brightness", 35.0, 0.0, 100.0).build(scheme),
                    )
                    .child(Slider::new("gallery-slider-min", "Blur", 0.0, 0.0, 20.0).build(scheme))
                    .child(
                        Slider::new("gallery-slider-off", "Volume", 100.0, 0.0, 200.0)
                            .value_text("100%")
                            .enabled(false)
                            .build(scheme),
                    )
                    .child(section_heading("Progress", scheme))
                    .child(LinearProgress::new("gallery-progress", "Export", 0.42).build(scheme))
                    .child(section_heading("Over footage", scheme))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme::ui_rem(spacing::SPACE_2))
                            .child(media_tag("0:31", scheme))
                            .child(tooltip_bubble("Split", Some("X".into()), scheme)),
                    )
                    .child(
                        Toast::new("gallery-toast", "Open water deleted")
                            .action("Undo", |_, _, _| {})
                            .build(scheme),
                    )
                    .child(section_heading("Notice", scheme))
                    .child(notice(scheme, window, cx)),
            )
            .child(
                column(scheme)
                    .child(section_heading("Fields", scheme))
                    .child(Self::format_select(state, scheme, window, cx))
                    .child(
                        TextField::new("gallery-field", "File name")
                            .input("Low Tide")
                            .suffix(".mp4")
                            .supporting_text("Saved as Low Tide.mp4")
                            .build(scheme, window, cx),
                    )
                    .child(
                        TextField::new("gallery-field-error", "Width")
                            .input("7")
                            .error(Some("Use an even number from 16 up."))
                            .build(scheme, window, cx),
                    )
                    .child(section_heading("Presets", scheme))
                    .child(Self::preset_list(state, scheme, window, cx))
                    .child(section_heading("Menu", scheme))
                    .child(Self::gallery_menu(scheme, window, cx))
                    .child(list_subheader("Details", scheme))
                    .child(
                        ListRow::new("gallery-list-row", "Selected recording")
                            .selected(true)
                            .build(scheme)
                            .h(theme::ui_rem(40.0))
                            .px(theme::ui_rem(spacing::SPACE_3))
                            .child("Selected recording"),
                    )
                    .child(ListItem::new("Length").value("0:31").build(scheme)),
            )
    }

    fn gallery_menu(
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        Menu::new(
            "gallery-menu",
            vec![
                MenuItem::new("New project").shortcut("Ctrl N"),
                MenuItem::new("Open project")
                    .description("Choose a saved file")
                    .shortcut("Ctrl O"),
                MenuItem::new("Save").shortcut("Ctrl S").enabled(false),
            ],
        )
        .build(scheme, window, cx)
    }

    fn update_m3_gallery(
        &mut self,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut M3GalleryState),
    ) {
        if let Some(gallery) = self.m3_gallery.as_mut() {
            update(gallery);
            cx.notify();
        }
    }

    fn toggle_row(
        state: &M3GalleryState,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        row()
            .child(
                Toggle::new("gallery-snap", "Snap", Symbol::Snap, state.on)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.update_m3_gallery(cx, |gallery| gallery.on = !gallery.on);
                    })),
            )
            .child(
                Toggle::new("gallery-guides", "Smart guides", Symbol::SmartGuides, true)
                    .build(scheme, window, cx),
            )
            .child(
                Toggle::new("gallery-axis", "Preview axis", Symbol::PreviewAxis, false)
                    .build(scheme, window, cx),
            )
    }

    fn segments(
        state: &M3GalleryState,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let group = |id: &'static str| {
            SegmentedButton::new(id, "Sound", ["Off", "Low", "Medium", "High"])
                .selected(Some(state.segment))
        };
        div()
            .flex()
            .flex_col()
            .gap(theme::ui_rem(spacing::SPACE_2))
            .child(
                group("gallery-segments")
                    .on_select(cx.listener(|root, index: &usize, _, cx| {
                        root.update_m3_gallery(cx, |gallery| gallery.segment = *index);
                    }))
                    .build(scheme, window, cx),
            )
            .child(
                group("gallery-segments-off")
                    .enabled(false)
                    .build(scheme, window, cx),
            )
    }

    fn switches(
        state: &M3GalleryState,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(theme::ui_rem(spacing::SPACE_2))
            .child(
                SwitchRow::new("gallery-switch-row", "Grayscale", state.on)
                    .build(scheme, window, cx)
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.update_m3_gallery(cx, |gallery| gallery.on = !gallery.on);
                    })),
            )
            .child(
                row()
                    .child(Switch::new("gallery-switch", "On", true).build(scheme, window, cx))
                    .child(Switch::new("gallery-switch-2", "Off", false).build(scheme, window, cx))
                    .child(
                        Checkbox::new("gallery-check", "Include sound", state.on)
                            .build(scheme, window, cx),
                    ),
            )
    }

    fn format_select(
        state: &M3GalleryState,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut select = Select::new("gallery-select", "Format");
        for (index, format) in FORMATS.into_iter().enumerate() {
            select.push(format, index == state.choice, true);
        }
        select
            .on_select(cx.listener(|root, index: &usize, _, cx| {
                root.update_m3_gallery(cx, |gallery| gallery.choice = *index);
            }))
            .build(scheme, window, cx)
    }

    fn preset_list(
        state: &M3GalleryState,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut list = div().flex().flex_col().gap(theme::ui_rem(2.0));
        for (index, name) in PRESETS.into_iter().enumerate() {
            let selected = index == state.preset;
            let mut item = PresetItem::new(format!("gallery-preset-{index}"), name, selected);
            if selected {
                item = item.note("Edited");
            }
            list = list.child(item.build(scheme, window, cx).on_click(cx.listener(
                move |root, _, _, cx| {
                    root.update_m3_gallery(cx, |gallery| gallery.preset = index);
                },
            )));
        }
        list
    }

    fn swatch_row(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        row().children(
            crate::material::accent_preset_schemes(self.appearance.color_theme)
                .iter()
                .enumerate()
                .map(|(index, preview)| {
                    ColorSwatch::new(
                        format!("gallery-swatch-{index}"),
                        crate::appearance::AccentColor::PRESETS[index].0,
                        preview,
                    )
                    .selected(index == 0)
                    .build(scheme, window, cx)
                }),
        )
    }
}

fn button_rows(
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let mut rows = div().flex().flex_col().gap(theme::ui_rem(spacing::SPACE_2));
    for enabled in [true, false] {
        let mut buttons = row();
        for (name, variant) in [
            ("Export", ButtonVariant::Filled),
            ("Settings", ButtonVariant::Tonal),
            ("Discard", ButtonVariant::Danger),
            ("Add track", ButtonVariant::Text),
        ] {
            buttons = buttons.child(
                Button::new(format!("gallery-{name}-{enabled}"), name, variant)
                    .enabled(enabled)
                    .build(scheme, window, cx),
            );
        }
        rows = rows.child(buttons);
    }
    rows.child(
        row()
            .child(
                Button::new("gallery-small", "Undo", ButtonVariant::Tonal)
                    .size(ButtonSize::ExtraSmall)
                    .icon(Symbol::Undo)
                    .build(scheme, window, cx),
            )
            .child(
                Button::new("gallery-selected", "Crop", ButtonVariant::Tonal)
                    .selected(true)
                    .build(scheme, window, cx),
            )
            .child(
                Button::new("gallery-caret", "Low Tide", ButtonVariant::Text)
                    .trailing_icon(Symbol::ArrowDropDown)
                    .build(scheme, window, cx),
            ),
    )
}

fn icon_button_rows(
    state: &M3GalleryState,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    row()
        .child(
            IconButton::new("gallery-play", Symbol::PlayArrow, "Play")
                .variant(IconButtonVariant::Filled)
                .size(IconButtonSize::Medium)
                .build(scheme, window, cx),
        )
        .child(
            IconButton::new("gallery-split", Symbol::Split, "Split")
                .variant(IconButtonVariant::Tonal)
                .build(scheme, window, cx),
        )
        .child(
            IconButton::new("gallery-split-off", Symbol::Split, "Split")
                .variant(IconButtonVariant::Tonal)
                .enabled(false)
                .build(scheme, window, cx),
        )
        .child(
            IconButton::new("gallery-lock", Symbol::Lock, "Lock track")
                .size(IconButtonSize::ExtraSmall)
                .toggle(state.on)
                .build(scheme, window, cx),
        )
        .child(
            IconButton::new("gallery-media", Symbol::Add, "Add to timeline")
                .variant(IconButtonVariant::Media)
                .size(IconButtonSize::Compact)
                .build(scheme, window, cx),
        )
}

/// A notice whose main action shows the key that does the same.
fn notice(
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    Notice::new("gallery-notice", "The first 1:12:40 are saved.")
        .title("The scan stopped when Scissors closed")
        .action(
            Button::new(
                "gallery-notice-resume",
                "Resume scan",
                ButtonVariant::Filled,
            )
            .leading(key_hint("R", true, scheme))
            .build(scheme, window, cx),
        )
        .build(scheme)
}

fn chip_row(
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    row()
        .child(
            Chip::new("gallery-word", "um")
                .on_remove("Remove um", |_, _, _| {})
                .build(scheme, window, cx),
        )
        .child(
            Chip::new("gallery-word-off", "like")
                .selected(false)
                .on_remove("Remove like", |_, _, _| {})
                .build(scheme, window, cx),
        )
        .child(caption("Muted words stay in the video.", scheme))
}

fn column(scheme: &ColorScheme) -> gpui::Div {
    panel(scheme)
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(spacing::SPACE_2))
        .p(theme::ui_rem(14.0))
}

fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme::ui_rem(spacing::SPACE_2))
}

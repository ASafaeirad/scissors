//! The full-screen Clean up speech views: setup, scan progress and review.
use super::review::{Fate, Kind, Show, THRESHOLD_LABELS, Token, clock, count, minutes, ruler};
use super::*;
use crate::material::{ColorScheme, Symbol, shape, spacing, state, typography};
use gpui::{AnyElement, Bounds, ElementId, MouseButton, MouseDownEvent, Pixels, SharedString};
use m3::{
    Button, ButtonSize, ButtonVariant, Chip, ChipKind, IconButton, IconButtonVariant, M3Text,
    SegmentedButton, Switch,
};
use std::{cell::Cell, ops::Range, rc::Rc};

struct Clip {
    id: String,
    selected: bool,
    has_audio: bool,
    start: f64,
    end: f64,
    name: SharedString,
}

impl Clip {
    fn toggle(
        &self,
        index: usize,
        in_strip: bool,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<ScissorsRoot>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = self.id.clone();
        let audio = if self.has_audio { "" } else { "No audio · " };
        let details: SharedString =
            format!("{}   {audio}{}", clock(self.start, true), self.name).into();
        let target = if in_strip { "strip" } else { "clip" };
        let label = if in_strip {
            self.name.clone()
        } else {
            details.clone()
        };
        m3::Checkbox::new(format!("cleanup-{target}-{index}"), label, self.selected)
            .build(scheme, window, cx)
            .aria_label(details)
            .debug_selector(move || format!("cleanup-{target}-{index}"))
            .w_full()
            .truncate()
            .on_click(cx.listener(move |root, _, _, cx| {
                root.toggle_cleanup_clip(&id);
                if in_strip {
                    root.project
                        .cleanup
                        .clip_scroll
                        .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                }
                cx.notify();
            }))
    }
}

/// The V1 layout shown in the header and along the bottom.
struct Track {
    clips: Rc<[Clip]>,
    selected: usize,
    selected_duration: f64,
    duration: f64,
}

impl Track {
    fn subtitle(&self) -> String {
        let length = clock(self.selected_duration, false);
        if self.clips.len() == 1 && self.selected == 1 {
            return format!("1 clip on V1 · {length}");
        }
        format!(
            "{} of {} clips on V1 selected · {length}",
            self.selected,
            self.clips.len()
        )
    }

    /// Map progress through the selection back to a position on the full timeline.
    fn scan_position(&self, fraction: f32) -> f64 {
        let mut elapsed = f64::from(fraction) * self.selected_duration;
        for clip in self.clips.iter().filter(|clip| clip.selected) {
            let length = clip.end - clip.start;
            if elapsed < length {
                return clip.start + elapsed;
            }
            elapsed -= length;
        }
        self.duration
    }

    fn fraction(&self, time: f64) -> f32 {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "A layout fraction needs no more precision than f32."
        )]
        let fraction = (time / self.duration.max(0.001)).clamp(0.0, 1.0) as f32;
        fraction
    }
}

const fn rem(value: f32) -> gpui::Rems {
    theme::ui_rem(value)
}

fn label(
    style: crate::material::TypeStyle,
    token: theme::RgbaToken,
    text: impl Into<SharedString>,
) -> gpui::Div {
    div()
        .m3_type(style)
        .text_color(color(token))
        .child(text.into())
}

/// A rounded panel on the screen's surface.
fn panel(scheme: &ColorScheme) -> gpui::Div {
    m3::m3_surface(scheme.surface_container_low, shape::CORNER_LARGE)
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
}

fn badge(
    symbol: Symbol,
    container: theme::RgbaToken,
    content: theme::RgbaToken,
    size: f32,
) -> gpui::Div {
    div()
        .flex_none()
        .size(rem(size))
        .rounded(rem(if size > 36.0 {
            shape::CORNER_MEDIUM
        } else {
            shape::CORNER_SMALL
        }))
        .bg(color(container))
        .flex()
        .items_center()
        .justify_center()
        .child(m3::m3_icon(
            symbol,
            false,
            if size > 36.0 { 24.0 } else { 18.0 },
            color(content),
        ))
}

fn divider(scheme: &ColorScheme) -> gpui::Div {
    div()
        .h(px(1.0))
        .w_full()
        .flex_none()
        .bg(color(scheme.outline_variant))
}

impl ScissorsRoot {
    fn cleanup_layout(&self) -> Track {
        let primary = self.project.tracks.primary();
        let selection = &self.project.cleanup.selection;
        let clips: Rc<[_]> = main_track(&self.project_timeline_clips(), primary)
            .into_iter()
            .map(|clip| {
                let start = Duration::from_millis(clip.offset).as_secs_f64();
                Clip {
                    selected: selection.as_ref().is_none_or(|ids| ids.contains(&clip.id)),
                    has_audio: clip.stream.is_some(),
                    id: clip.id,
                    start,
                    end: start + Duration::from_millis(clip.length).as_secs_f64(),
                    name: std::path::Path::new(&clip.path)
                        .file_name()
                        .map_or_else(
                            || clip.path.clone(),
                            |name| name.to_string_lossy().into_owned(),
                        )
                        .into(),
                }
            })
            .collect();
        let selected = clips.iter().filter(|clip| clip.selected);
        Track {
            selected: selected.clone().count(),
            selected_duration: selected.map(|clip| clip.end - clip.start).sum(),
            clips,
            duration: self.project_duration(),
        }
    }

    pub(in crate::app) fn render_cleanup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        let track = self.cleanup_layout();
        let body = match &self.project.cleanup.stage {
            Stage::Setup | Stage::Paused(_) => self.cleanup_setup(&scheme, &track, window, cx),
            Stage::Scanning(progress) => {
                let status = progress.lock().unwrap().clone();
                self.cleanup_scanning(&scheme, &track, &status, window, cx)
            }
            Stage::Reviewing(_) if self.cleanup_stale() => changed(&scheme, window, cx),
            Stage::Reviewing(_) => self.cleanup_review(&scheme, &track, window, cx),
        };
        div()
            .id("cleanup-screen")
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(color(scheme.surface))
            .text_color(color(scheme.on_surface))
            .m3_type(typography::BODY_MEDIUM)
            .child(self.cleanup_header(&scheme, &track, window, cx))
            .children(
                self.project
                    .error
                    .as_ref()
                    .map(|message| notice_box(&scheme, Symbol::Warning, message.clone())),
            )
            .child(body)
            .child(self.cleanup_strip(&scheme, &track, window, cx))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The header switches its actions for each stage."
    )]
    fn cleanup_header(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cleanup = &self.project.cleanup;
        let back = IconButton::new("cleanup-back", Symbol::ArrowBack, "Back to the editor")
            .build(scheme, window, cx)
            .debug_selector(|| "cleanup-back".into())
            .on_click(cx.listener(|root, _, _, cx| {
                root.close_cleanup(false, cx);
                cx.notify();
            }));
        let cancel = |window: &mut Window, cx: &mut Context<Self>| {
            Button::new(
                "cleanup-cancel",
                if matches!(cleanup.stage, Stage::Reviewing(_)) {
                    "Discard review"
                } else {
                    "Cancel"
                },
                ButtonVariant::Text,
            )
            .build(scheme, window, cx)
            .debug_selector(|| "cleanup-cancel".into())
            .on_click(cx.listener(|root, _, _, cx| {
                root.close_cleanup(true, cx);
                cx.notify();
            }))
        };
        let save = |window: &mut Window, cx: &mut Context<Self>| {
            Button::new("cleanup-save", "Save project", ButtonVariant::Tonal)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-save".into())
                .on_click(cx.listener(|root, _, window, cx| {
                    root.save_project(false, window, cx);
                }))
        };
        let actions = div().flex().items_center().gap(rem(spacing::SPACE_2));
        let actions = match &cleanup.stage {
            Stage::Setup | Stage::Paused(_) => actions.child(cancel(window, cx)),
            Stage::Scanning(progress) => {
                let fraction = progress.lock().unwrap().overall();
                actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rem(spacing::SPACE_3))
                            .child(label(
                                typography::BODY_MEDIUM,
                                scheme.on_surface,
                                format!("Scanning, {:.0}%", (fraction * 100.0).floor()),
                            ))
                            .child(
                                div().w(rem(160.0)).child(
                                    m3::LinearProgress::new(
                                        "cleanup-header-progress",
                                        "Scan progress",
                                        fraction,
                                    )
                                    .build(scheme),
                                ),
                            ),
                    )
                    .child(save(window, cx))
            }
            Stage::Reviewing(review) => {
                let stale = self.cleanup_stale();
                let cuts = review.session.count(&cleanup.rules, Fate::Remove);
                actions
                    .child(
                        IconButton::new("cleanup-undo", Symbol::Undo, "Undo last decision")
                            .enabled(review.session.can_undo() && !stale)
                            .build(scheme, window, cx)
                            .debug_selector(|| "cleanup-undo".into())
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.undo_decision(cx);
                                cx.notify();
                            })),
                    )
                    .child(cancel(window, cx))
                    .child(save(window, cx))
                    .child(
                        Button::new(
                            "cleanup-apply",
                            if cuts == 1 {
                                "Apply 1 cut".to_owned()
                            } else {
                                format!("Apply {} cuts", count(cuts))
                            },
                            ButtonVariant::Filled,
                        )
                        .icon(Symbol::ContentCut)
                        .enabled(cuts > 0 && !stale && !self.is_processing)
                        .build(scheme, window, cx)
                        .debug_selector(|| "cleanup-apply".into())
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.apply_cleanup(cx);
                            cx.notify();
                        })),
                    )
            }
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(rem(spacing::SPACE_2))
            .min_h(rem(64.0))
            .pl(rem(spacing::SPACE_2))
            .pr(rem(spacing::SPACE_4))
            .py(rem(spacing::SPACE_2))
            .child(back)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(label(
                        typography::TITLE_LARGE,
                        scheme.on_surface,
                        "Clean up speech",
                    ))
                    .child(label(
                        typography::BODY_SMALL,
                        scheme.on_surface_variant,
                        track.subtitle(),
                    )),
            )
            .child(div().flex_1())
            .child(actions)
    }

    fn rule_header(
        &self,
        scheme: &ColorScheme,
        pauses: bool,
        detail: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = &self.project.cleanup.rules;
        let (symbol, container, content, title, checked) = if pauses {
            (
                Symbol::Pause,
                scheme.secondary_container,
                scheme.on_secondary_container,
                "Pauses",
                rules.pauses,
            )
        } else {
            (
                Symbol::ChatBubble,
                scheme.tertiary_container,
                scheme.on_tertiary_container,
                "Filler words",
                rules.fillers,
            )
        };
        let id = if pauses {
            "cleanup-pauses"
        } else {
            "cleanup-fillers"
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(rem(spacing::SPACE_3))
            .child(badge(symbol, container, content, 32.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(label(typography::BODY_LARGE, scheme.on_surface, title))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        detail,
                    )),
            )
            .child(
                Switch::new(id, title, checked)
                    .build(scheme, window, cx)
                    .debug_selector(move || id.into())
                    .on_click(cx.listener(move |root, _, _, cx| {
                        let rules = &mut root.project.cleanup.rules;
                        if pauses {
                            rules.pauses = !rules.pauses;
                        } else {
                            rules.fillers = !rules.fillers;
                        }
                        cx.notify();
                    })),
            )
    }

    fn threshold_picker(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        SegmentedButton::new("cleanup-threshold", "Pause length", THRESHOLD_LABELS)
            .selected(Some(self.project.cleanup.rules.threshold))
            .on_select(cx.listener(|root, index: &usize, _, cx| {
                root.project.cleanup.rules.threshold = (*index).min(THRESHOLD_LABELS.len() - 1);
                cx.notify();
            }))
            .build(scheme, window, cx)
    }

    /// One input chip per phrase in the user's list, with counts after a scan. Tapping a chip
    /// turns that word off without losing it; the remove button deletes it.
    fn word_chips(
        &mut self,
        scheme: &ColorScheme,
        counts: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let words = match &self.project.cleanup.stage {
            Stage::Scanning(progress) => progress
                .lock()
                .unwrap()
                .checkpoint
                .as_ref()
                .map(|scan| model::phrases(&scan.vocabulary)),
            _ => None,
        }
        .unwrap_or_else(|| model::phrases(self.cleanup_vocabulary()));
        let editing = self.project.cleanup.editing_words;
        let editable = !matches!(self.project.cleanup.stage, Stage::Scanning(_));
        let mut chips = div().flex().flex_wrap().gap(rem(spacing::SPACE_2));
        for (index, word) in words.iter().enumerate() {
            let on = !self.project.cleanup.rules.off_words.contains(word);
            let text = self.review().filter(|_| counts).map_or_else(
                || format!("«{word}»"),
                |review| format!("«{word}» {}", count(review.session.word_count(word))),
            );
            let word = word.clone();
            let removed = word.clone();
            let toggled = word.clone();
            let mut chip =
                Chip::new(format!("cleanup-word-{index}"), text, ChipKind::Input).selected(on);
            if editable {
                chip = chip.on_remove(
                    format!("Remove «{word}»"),
                    cx.listener(move |root, _, _, cx| {
                        root.remove_filler_word(&removed);
                        cx.notify();
                    }),
                );
            }
            chips = chips.child(
                chip.build(scheme, window, cx)
                    .debug_selector(move || format!("cleanup-word-{index}"))
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.toggle_word(&toggled);
                        cx.notify();
                    })),
            );
        }
        if editable {
            chips = chips.child(
                Chip::new(
                    "cleanup-add-word",
                    if editing { "Done" } else { "Add a word" },
                    ChipKind::Assist,
                )
                .icon(if editing { Symbol::Check } else { Symbol::Add })
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-add-word".into())
                .on_click(cx.listener(|root, _, window, cx| {
                    root.toggle_filler_editor(window, cx);
                    cx.notify();
                })),
            );
        }
        let mut column = div()
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_3))
            .child(chips);
        if editing && editable {
            column = column.child(self.words_field(scheme, window, cx));
        }
        column
    }

    fn words_field(
        &mut self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focus = self.ensure_text_input_focus(ScissorsTextInputKind::PersianFillers, cx);
        let value = self.project.cleanup.word_draft.clone();
        let focused = focus.is_focused(window);
        let colors = m3::text_field_colors(focused, false, scheme);
        let input = input::m3_text_input(
            input::ScissorsTextInputSpec {
                id: "cleanup-words-input",
                value: &value,
                placeholder: "",
                disabled: false,
                focus: Some(&focus),
                kind: ScissorsTextInputKind::PersianFillers,
            },
            input::ScissorsTextInputColors {
                text: colors.input,
                placeholder: colors.affix,
                caret: colors.caret,
                selection: colors.selection,
            },
            cx,
        )
        .debug_selector(|| "cleanup-words-input".into());
        m3::TextField::new("cleanup-words", "One filler word or phrase")
            .input(input)
            .populated(!value.is_empty())
            .focused(focused)
            .container(scheme.surface_container)
            .supporting_text(
                "Press Enter to add it. Saved on this computer. Matching is whole words only.",
            )
            .build(scheme, window, cx)
            .w_full()
    }

    fn cleanup_clip_picker(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let timeline = self.timeline_cleanup_selection();
        let all = track.selected == track.clips.len();
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(rem(spacing::SPACE_1))
            .child(
                Button::new(
                    "cleanup-all",
                    if all { "Clear all" } else { "Select all" },
                    ButtonVariant::Text,
                )
                .size(ButtonSize::ExtraSmall)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-all".into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.project.cleanup.selection = all.then(HashSet::new);
                    cx.notify();
                })),
            )
            .child(
                Button::new(
                    "cleanup-timeline-selection",
                    "Use timeline selection",
                    ButtonVariant::Text,
                )
                .size(ButtonSize::ExtraSmall)
                .enabled(!timeline.is_empty())
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-timeline-selection".into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    if !timeline.is_empty() {
                        root.project.cleanup.selection = Some(timeline.clone());
                        cx.notify();
                    }
                })),
            );
        let clips = track.clips.clone();
        let rows = crate::numeric::usize_to_f32(clips.len());
        let row_scheme = *scheme;
        let scroll = &self.project.cleanup.clip_scroll;
        let list = gpui::uniform_list(
            "cleanup-clips",
            clips.len(),
            cx.processor(move |_, range: Range<usize>, window, cx| {
                range
                    .map(|index| {
                        clips[index]
                            .toggle(index, false, &row_scheme, window, cx)
                            .h(rem(48.0))
                            .px(rem(spacing::SPACE_3))
                            .hover(move |style| {
                                style.bg(color(row_scheme.surface_container_highest))
                            })
                    })
                    .collect()
            }),
        )
        .track_scroll(scroll)
        .size_full();
        div().flex().flex_col().gap(rem(spacing::SPACE_2))
            .child(
                div().flex().flex_wrap().justify_between().items_center()
                    .child(label(typography::TITLE_MEDIUM, scheme.on_surface, "Clips to scan"))
                    .when(rows > 1.0, |row| row.child(actions)),
            )
            .child(
                m3::m3_surface(scheme.surface_container, shape::CORNER_MEDIUM)
                    .relative().overflow_hidden().h(rem(48.0 * rows.min(5.0)))
                    .child(list)
                    .child(m3::uniform_list_scrollbar("cleanup-clips-scroll", scroll, rows * 48.0, scheme)),
            )
            .child(label(typography::BODY_SMALL, scheme.on_surface_variant,
                "Gaps next to skipped clips stay intact. Applying cuts moves later clips on V1 earlier."))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The setup screen composes the clip card and the rule cards."
    )]
    fn cleanup_setup(
        &mut self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = self.project.cleanup.rules.clone();
        let has_words = !model::phrases(&self.persian_fillers).is_empty();
        let can_start = track.selected > 0 && (rules.pauses || (rules.fillers && has_words));
        let gpu = self.project.cleanup_gpu;
        let notice = self.project.cleanup.notice;
        let clip_card = div()
            .flex_1()
            .min_w_0()
            .flex_basis(rem(320.0))
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_4))
            .p(rem(spacing::SPACE_4))
            .rounded(rem(shape::CORNER_LARGE))
            .bg(color(scheme.surface_container_low))
            .when(track.clips.len() == 1, |card| card.child(self.frame(scheme, None)))
            .child(self.cleanup_clip_picker(scheme, track, window, cx))
            .child(divider(scheme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rem(spacing::SPACE_2))
                    .child(label(typography::LABEL_LARGE, scheme.on_surface, "Spoken language"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rem(spacing::SPACE_2))
                            .child(
                                Chip::new("cleanup-language", "Persian", ChipKind::Assist)
                                    .build(scheme, window, cx),
                            )
                            .child(label(
                                typography::BODY_SMALL,
                                scheme.on_surface_variant,
                                "Filler words differ by language. Speech is recognized as Persian.",
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label(typography::BODY_MEDIUM, scheme.on_surface, "Use NVIDIA GPU"))
                            .child(label(
                                typography::BODY_SMALL,
                                scheme.on_surface_variant,
                                "Faster and more accurate. The first scan downloads Whisper Turbo and CUDA libraries.",
                            )),
                    )
                    .child(
                        Switch::new("cleanup-gpu", "Use NVIDIA GPU", gpu)
                            .build(scheme, window, cx)
                            .debug_selector(|| "cleanup-gpu".into())
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.project.cleanup_gpu = !root.project.cleanup_gpu;
                                cx.notify();
                            })),
                    ),
            );
        let card = |scheme: &ColorScheme| {
            div()
                .flex()
                .flex_col()
                .gap(rem(spacing::SPACE_3))
                .p(rem(spacing::SPACE_4))
                .rounded(rem(shape::CORNER_MEDIUM))
                .bg(color(scheme.surface_container))
        };
        let mut pauses = card(scheme).child(self.rule_header(
            scheme,
            true,
            "Silence between sentences or words".into(),
            window,
            cx,
        ));
        if rules.pauses {
            pauses = pauses.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .pl(rem(44.0))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        "Longer than",
                    ))
                    .child(self.threshold_picker(scheme, window, cx)),
            );
        }
        let mut fillers = card(scheme).child(self.rule_header(
            scheme,
            false,
            "Sounds and words that add nothing".into(),
            window,
            cx,
        ));
        if rules.fillers {
            fillers = fillers.child(self.word_chips(scheme, false, window, cx).pl(rem(44.0)));
        }
        let message = if track.selected == 0 {
            Some((
                Symbol::Info,
                "Select at least one clip on V1 to start a scan.",
            ))
        } else if !rules.pauses && !rules.fillers {
            Some((
                Symbol::Info,
                "Turn on pauses or filler words to start a scan.",
            ))
        } else if !can_start {
            Some((Symbol::Info, "Add a filler word, or turn on pauses."))
        } else {
            notice.map(|notice| (Symbol::Warning, notice))
        };
        let looking_for = div()
            .flex_1()
            .min_w_0()
            .flex_basis(rem(420.0))
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_4))
            .p(rem(spacing::SPACE_6))
            .rounded(rem(shape::CORNER_LARGE))
            .bg(color(scheme.surface_container_low))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rem(spacing::SPACE_1))
                    .child(label(typography::HEADLINE_SMALL, scheme.on_surface, "What should we look for?"))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        "The project saves your scan, transcript and review progress. Nothing is cut until you apply the changes.",
                    ).max_w(rem(520.0))),
            )
            .child(pauses)
            .child(fillers)
            .children(message.map(|(symbol, text)| notice_box(scheme, symbol, text)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rem(spacing::SPACE_4))
                    .pt(rem(spacing::SPACE_2))
                    .child(
                        Button::new("cleanup-start", "Start scan", ButtonVariant::Filled)
                            .icon(Symbol::GraphicEq)
                            .size(ButtonSize::Medium)
                            .enabled(can_start && !self.is_processing)
                            .build(scheme, window, cx)
                            .debug_selector(|| "cleanup-start".into())
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.start_cleanup(cx);
                                cx.notify();
                            })),
                    )
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        "You can keep editing while it runs",
                    )),
            );
        div().flex_1().min_h_0().child(
            div()
                .id("cleanup-setup-scroll")
                .size_full()
                .overflow_y_scroll()
                .px(rem(spacing::SPACE_4))
                .pt(rem(spacing::SPACE_2))
                .pb(rem(spacing::SPACE_4))
                .child(
                    div()
                        .w_full()
                        .max_w(rem(1120.0))
                        .mx_auto()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(rem(spacing::SPACE_4))
                        .child(clip_card)
                        .child(looking_for),
                ),
        )
    }

    /// The preview at the playhead, letterboxed in 16:9, with an optional caption.
    fn frame(&self, scheme: &ColorScheme, caption: Option<gpui::Div>) -> gpui::Div {
        let image = self.preview_render_image().and_then(|image| {
            crate::app::preview_panel::preview_still(image, self.preview_ui.render_presentation)
        });
        let stage = div()
            .relative()
            .w_full()
            .aspect_ratio(16.0 / 9.0)
            .rounded(rem(shape::CORNER_MEDIUM))
            .overflow_hidden()
            .bg(color(scheme.surface_container_highest))
            .flex()
            .items_center()
            .justify_center();
        let stage = match image {
            Some((image, aspect)) => {
                let fitted = div().relative().aspect_ratio(aspect);
                let fitted = if aspect >= 16.0 / 9.0 {
                    fitted.w_full()
                } else {
                    fitted.h_full()
                };
                stage.child(fitted.child(image))
            }
            None => stage.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(rem(spacing::SPACE_2))
                    .child(m3::m3_icon(
                        Symbol::Movie,
                        false,
                        36.0,
                        color(scheme.on_surface_variant),
                    ))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        "The frame at the playhead shows here",
                    )),
            ),
        };
        stage.children(caption.map(|caption| {
            div()
                .absolute()
                .left(rem(spacing::SPACE_3))
                .right(rem(spacing::SPACE_3))
                .bottom(rem(spacing::SPACE_3))
                .px(rem(10.0))
                .py(rem(6.0))
                .rounded(rem(shape::CORNER_SMALL))
                .bg(color(scheme.inverse_surface))
                .text_color(color(scheme.inverse_on_surface))
                .m3_type(typography::BODY_MEDIUM)
                .child(caption)
        }))
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The scan screen composes its rules, placeholder transcript and progress steps."
    )]
    fn cleanup_scanning(
        &mut self,
        scheme: &ColorScheme,
        track: &Track,
        status: &scan::Status,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = self.project.cleanup.rules.clone();
        let fraction = status.overall();
        let mut fillers = div()
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_3))
            .p(rem(spacing::SPACE_3))
            .rounded(rem(shape::CORNER_MEDIUM))
            .bg(color(scheme.surface_container))
            .child(self.rule_header(
                scheme,
                false,
                if rules.fillers { "On" } else { "Off" }.into(),
                window,
                cx,
            ));
        if rules.fillers {
            fillers = fillers.child(self.word_chips(scheme, false, window, cx));
        }
        let aside = panel(scheme).flex_none().w(rem(320.0)).child(
            div()
                .id("cleanup-scan-rules")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .p(rem(spacing::SPACE_4))
                .flex()
                .flex_col()
                .gap(rem(spacing::SPACE_4))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rem(spacing::SPACE_1))
                        .child(label(
                            typography::TITLE_MEDIUM,
                            scheme.on_surface,
                            "What to remove",
                        ))
                        .child(label(
                            typography::BODY_MEDIUM,
                            scheme.on_surface_variant,
                            "You can change these now. They apply when you review.",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .p(rem(spacing::SPACE_3))
                        .rounded(rem(shape::CORNER_MEDIUM))
                        .bg(color(scheme.surface_container))
                        .child(self.rule_header(
                            scheme,
                            true,
                            if rules.pauses {
                                format!("Over {}", THRESHOLD_LABELS[rules.threshold])
                            } else {
                                "Off".into()
                            },
                            window,
                            cx,
                        )),
                )
                .child(fillers),
        );
        let (title, text) = match status.step {
            0 => (
                "Getting the audio ready",
                "Reading the sound from the video.",
            ),
            1 => (
                "Transcribing speech",
                "The transcript appears here when transcription finishes.",
            ),
            _ => ("Almost done", "Marking pauses and filler words."),
        };
        let rtl = scan::transcript_rtl(status.transcribes);
        let skeleton = |width: f32| {
            div()
                .h(rem(12.0))
                .w(gpui::relative(width))
                .rounded(rem(6.0))
                .bg(color(scheme.surface_container_high))
        };
        let transcript = panel(scheme)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .px(rem(spacing::SPACE_4))
                    .py(rem(spacing::SPACE_3))
                    .child(
                        label(typography::TITLE_MEDIUM, scheme.on_surface, "Transcript").flex_1(),
                    )
                    .child(label(
                        typography::BODY_SMALL,
                        scheme.on_surface_variant,
                        if status.transcribes {
                            "Local Whisper, Persian"
                        } else {
                            "Pauses only, no transcript"
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .px(rem(spacing::SPACE_4))
                    .py(rem(spacing::SPACE_16))
                    .child(m3::m3_icon(
                        Symbol::GraphicEq,
                        false,
                        36.0,
                        color(scheme.on_surface_variant),
                    ))
                    .child(label(typography::BODY_LARGE, scheme.on_surface, title))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        text,
                    )),
            )
            .child(
                div().px(rem(spacing::SPACE_4)).child(transcript_row(
                    0,
                    rtl,
                    track.scan_position(fraction),
                    scheme.primary,
                    div()
                        .flex()
                        .flex_col()
                        .when(rtl, Styled::items_end)
                        .gap(rem(10.0))
                        .pt(rem(spacing::SPACE_2))
                        .child(skeleton(0.92))
                        .child(skeleton(0.78))
                        .child(skeleton(0.6)),
                )),
            );
        let steps: Vec<(&str, &str)> = if status.transcribes {
            vec![
                ("Prepare the audio", "Reading the sound from the video"),
                ("Transcribe speech", "Recognizing Persian words locally"),
                (
                    "Mark pauses and filler words",
                    "Checking which words are filler",
                ),
            ]
        } else {
            vec![
                ("Find pauses", "Measuring silence in the audio"),
                ("Mark pauses", "Checking gaps between clips"),
            ]
        };
        let current = if status.transcribes {
            status.step
        } else {
            status.step.min(2) / 2
        };
        let mut list = div().flex().flex_col().gap(rem(spacing::SPACE_1));
        for (index, (name, detail)) in steps.into_iter().enumerate() {
            let done = index < current;
            let active = index == current;
            let (container, content) = if done {
                (scheme.primary, scheme.on_primary)
            } else if active {
                (scheme.primary_container, scheme.on_primary_container)
            } else {
                (scheme.surface_container_highest, scheme.on_surface_variant)
            };
            let detail = if done {
                "Done".to_owned()
            } else if active && index == 1 && status.transcribes {
                format!(
                    "{} of {}",
                    clock(f64::from(status.fraction) * track.selected_duration, false),
                    clock(track.selected_duration, false)
                )
            } else if active {
                detail.to_owned()
            } else {
                "Waiting".to_owned()
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .min_h(rem(48.0))
                    .child(
                        div()
                            .flex_none()
                            .size(rem(28.0))
                            .rounded_full()
                            .bg(color(container))
                            .text_color(color(content))
                            .flex()
                            .items_center()
                            .justify_center()
                            .m3_type(typography::LABEL_MEDIUM)
                            .child(if done {
                                m3::m3_icon(Symbol::Check, false, 18.0, color(content))
                                    .into_any_element()
                            } else {
                                (index + 1).to_string().into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(label(
                                if active {
                                    typography::LABEL_LARGE
                                } else {
                                    typography::BODY_MEDIUM
                                },
                                scheme.on_surface,
                                name,
                            ))
                            .child(label(
                                typography::BODY_SMALL,
                                scheme.on_surface_variant,
                                detail,
                            )),
                    ),
            );
        }
        let remaining = status.remaining().map_or_else(
            || "Estimating time left".to_owned(),
            |seconds| {
                if seconds >= 60.0 {
                    format!("About {} min left", (seconds / 60.0).ceil())
                } else {
                    "Less than a minute left".to_owned()
                }
            },
        );
        let progress = panel(scheme).flex_none().w(rem(400.0)).child(
            div()
                .id("cleanup-scan-progress")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .p(rem(spacing::SPACE_4))
                .flex()
                .flex_col()
                .gap(rem(spacing::SPACE_4))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rem(spacing::SPACE_1))
                        .child(label(
                            typography::DISPLAY_MEDIUM,
                            scheme.on_surface,
                            format!("{:.0}%", (fraction * 100.0).floor()),
                        ))
                        .child(label(
                            typography::BODY_MEDIUM,
                            scheme.on_surface_variant,
                            remaining,
                        )),
                )
                .child(
                    m3::LinearProgress::new("cleanup-scan-bar", "Scan progress", fraction)
                        .build(scheme),
                )
                .child(list)
                .child(divider(scheme))
                .child(
                    Button::new(
                        "cleanup-hide",
                        "Keep editing while it scans",
                        ButtonVariant::Outlined,
                    )
                    .build(scheme, window, cx)
                    .debug_selector(|| "cleanup-hide".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.close_cleanup(false, cx);
                        cx.notify();
                    })),
                )
                .child(label(
                    typography::BODY_SMALL,
                    scheme.on_surface_variant,
                    if status.transcribes {
                        "The project saves each completed three-minute section of speech. You can resume from the timeline after reopening."
                    } else {
                        "The project saves each completed clip. You can resume from the timeline after reopening."
                    },
                ))
                .child(
                    div().child(
                        Button::new("cleanup-stop", "Stop scan", ButtonVariant::Text)
                            .icon(Symbol::Stop)
                            .build(scheme, window, cx)
                            .debug_selector(|| "cleanup-stop".into())
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.stop_scan();
                                cx.notify();
                            })),
                    ),
                ),
        );
        columns(aside, transcript, progress)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The review screen composes its rule panel, transcript and current suggestion."
    )]
    fn cleanup_review(
        &mut self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return div();
        };
        let session = &review.session;
        let pause_count = session.pause_count(&rules);
        let filler_count = session.filler_count(&rules);
        let unsure = session.unsure_count(&rules);
        let kept = session.count(&rules, Fate::Keep);
        let saved = session.saved(&rules);
        let show = review.show;
        let transcribed = session.transcribed;
        let notice = review.notice.clone();
        let list = review.list.clone();
        let width = review.width.clone();
        let first_unsure = session
            .entries
            .iter()
            .position(|entry| entry.kind == Kind::Unsure);
        let unsure_example = first_unsure.map(|index| session.entries[index].label());

        // What to remove.
        let mut pauses = div()
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_3))
            .p(rem(spacing::SPACE_3))
            .rounded(rem(shape::CORNER_MEDIUM))
            .bg(color(scheme.surface_container))
            .child(self.rule_header(
                scheme,
                true,
                if rules.pauses {
                    format!("{} found", count(pause_count))
                } else {
                    "Off".into()
                },
                window,
                cx,
            ));
        if rules.pauses {
            pauses = pauses
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rem(spacing::SPACE_2))
                        .child(label(
                            typography::BODY_MEDIUM,
                            scheme.on_surface_variant,
                            "Only pauses longer than",
                        ))
                        .child(self.threshold_picker(scheme, window, cx)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rem(spacing::SPACE_3))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(label(
                                    typography::BODY_MEDIUM,
                                    scheme.on_surface,
                                    "Shorten, don't remove",
                                ))
                                .child(label(
                                    typography::BODY_SMALL,
                                    scheme.on_surface_variant,
                                    "Leaves 0.2 s so speech doesn't sound rushed",
                                )),
                        )
                        .child(
                            Switch::new("cleanup-shorten", "Shorten, don't remove", rules.shorten)
                                .build(scheme, window, cx)
                                .debug_selector(|| "cleanup-shorten".into())
                                .on_click(cx.listener(|root, _, _, cx| {
                                    let rules = &mut root.project.cleanup.rules;
                                    rules.shorten = !rules.shorten;
                                    cx.notify();
                                })),
                        ),
                );
        }
        let mut fillers = div()
            .flex()
            .flex_col()
            .gap(rem(spacing::SPACE_3))
            .p(rem(spacing::SPACE_3))
            .rounded(rem(shape::CORNER_MEDIUM))
            .bg(color(scheme.surface_container))
            .child(self.rule_header(
                scheme,
                false,
                if !transcribed {
                    "Not transcribed".into()
                } else if rules.fillers {
                    format!("{} found", count(filler_count))
                } else {
                    "Off".into()
                },
                window,
                cx,
            ));
        if rules.fillers && transcribed {
            fillers = fillers
                .child(label(
                    typography::BODY_MEDIUM,
                    scheme.on_surface_variant,
                    "Pick which words count as filler",
                ))
                .child(self.word_chips(scheme, true, window, cx));
        }
        let unsure_card = (unsure > 0).then(|| {
            div()
                .flex()
                .gap(rem(spacing::SPACE_3))
                .p(rem(spacing::SPACE_3))
                .rounded(rem(shape::CORNER_MEDIUM))
                .border_1()
                .border_color(color(scheme.outline_variant))
                .child(m3::m3_icon(Symbol::Help, false, 24.0, color(scheme.primary)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(rem(spacing::SPACE_2))
                        .child(label(
                            typography::BODY_MEDIUM,
                            scheme.on_surface,
                            format!(
                                "{} suggestions might be real words or noise{}. These are the ones worth checking by hand.",
                                count(unsure),
                                unsure_example
                                    .filter(|example| example != "…")
                                    .map(|example| format!(", like «{example}»"))
                                    .unwrap_or_default()
                            ),
                        ))
                        .child(
                            Button::new("cleanup-review-unsure", format!("Review the {}", count(unsure)), ButtonVariant::Tonal)
                                .size(ButtonSize::ExtraSmall)
                                .icon(Symbol::FilterList)
                                .build(scheme, window, cx)
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.set_show(Show::Unsure, cx);
                                    cx.notify();
                                })),
                        ),
                )
        });
        let stat = |title: &'static str, value: String, token: theme::RgbaToken| {
            div()
                .flex()
                .flex_col()
                .child(label(
                    typography::BODY_SMALL,
                    scheme.on_surface_variant,
                    title,
                ))
                .child(label(typography::HEADLINE_SMALL, token, value))
        };
        let aside = panel(scheme)
            .flex_none()
            .w(rem(320.0))
            .child(
                div()
                    .id("cleanup-rules")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(rem(spacing::SPACE_4))
                    .flex()
                    .flex_col()
                    .gap(rem(spacing::SPACE_4))
                    .child(label(
                        typography::TITLE_MEDIUM,
                        scheme.on_surface,
                        "What to remove",
                    ))
                    .child(pauses)
                    .child(fillers)
                    .children(unsure_card)
                    .children(notice.map(|notice| notice_box(scheme, Symbol::Warning, notice))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(rem(spacing::SPACE_3))
                    .p(rem(spacing::SPACE_4))
                    .border_t_1()
                    .border_color(color(scheme.outline_variant))
                    .child(stat("Time saved", minutes(saved), scheme.primary).flex_1())
                    .child(
                        stat(
                            "New length",
                            clock(track.duration - saved, false),
                            scheme.on_surface,
                        )
                        .flex_1(),
                    ),
            );

        // Transcript.
        let mut views = div().flex().flex_wrap().gap(rem(spacing::SPACE_2));
        for (index, (name, value)) in [
            ("All suggestions".to_owned(), Show::All),
            (format!("Unsure ({unsure})"), Show::Unsure),
            (format!("Kept by you ({kept})"), Show::Kept),
        ]
        .into_iter()
        .enumerate()
        {
            views = views.child(
                Chip::new(format!("cleanup-show-{index}"), name, ChipKind::Filter)
                    .selected(show == value)
                    .build(scheme, window, cx)
                    .debug_selector(move || format!("cleanup-show-{index}"))
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.set_show(value, cx);
                        cx.notify();
                    })),
            );
        }
        let sample = |text: &'static str| {
            div()
                .px(rem(4.0))
                .rounded(rem(shape::CORNER_EXTRA_SMALL))
                .child(text)
        };
        let legend = div()
            .flex()
            .flex_wrap()
            .gap(rem(spacing::SPACE_4))
            .px(rem(spacing::SPACE_4))
            .pb(rem(spacing::SPACE_2))
            .m3_type(typography::BODY_SMALL)
            .text_color(color(scheme.on_surface_variant))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(6.0))
                    .child(
                        sample("مثلا")
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .left(rem(4.0))
                                    .right(rem(4.0))
                                    .top(gpui::relative(0.55))
                                    .h(px(1.0))
                                    .bg(color(scheme.on_tertiary_container)),
                            )
                            .bg(color(scheme.tertiary_container))
                            .text_color(color(scheme.on_tertiary_container)),
                    )
                    .child("Will be removed"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(6.0))
                    .child(
                        sample("مثلا")
                            .border_1()
                            .border_dashed()
                            .border_color(color(scheme.outline)),
                    )
                    .child("Kept by you"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(6.0))
                    .child(sample("مثلا").border_2().border_color(color(scheme.primary)))
                    .child("Reviewing now"),
            )
            .child("Click a highlight to review it, or a word to seek");
        let mut transcript = panel(scheme)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(rem(spacing::SPACE_3))
                    .px(rem(spacing::SPACE_4))
                    .py(rem(spacing::SPACE_3))
                    .child(
                        label(typography::TITLE_MEDIUM, scheme.on_surface, "Transcript").flex_1(),
                    )
                    .child(views),
            )
            .child(legend);
        if !transcribed {
            transcript = transcript.child(
                div().px(rem(spacing::SPACE_4)).pb(rem(spacing::SPACE_2)).child(notice_box(
                    scheme,
                    Symbol::Info,
                    "Filler words were off, so the speech wasn't transcribed. Pauses are listed by clip.",
                )),
            );
        }
        transcript = transcript.child(
            // The list lays items out at its full bounds, so pad a wrapper instead.
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .relative()
                .px(rem(spacing::SPACE_4))
                .pt(rem(spacing::SPACE_2))
                .child(width_probe(&width, &list))
                .child(
                    gpui::list(
                        list,
                        cx.processor(|root: &mut Self, index: usize, window, cx| {
                            root.render_paragraph(index, window, cx)
                        }),
                    )
                    .flex_1()
                    .min_w_0()
                    .h_full(),
                ),
        );

        let current = self.current_card(scheme, window, cx);
        columns(aside, transcript, current)
    }

    fn render_paragraph(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        let rules = &self.project.cleanup.rules;
        let Some(review) = self.review() else {
            return div().into_any_element();
        };
        let Some(paragraph) = review.session.paragraphs.get(index) else {
            return div().into_any_element();
        };
        // The list's width less the timestamp column and the gap beside it.
        let rem_size = window.rem_size();
        let width =
            review.width.get() - rem(TIMESTAMP_WIDTH + spacing::SPACE_3).to_pixels(rem_size);
        let words = paragraph_text(&scheme, review, rules, index, width, window, cx);
        transcript_row(
            index,
            paragraph.rtl,
            paragraph.time,
            scheme.on_surface_variant,
            words,
        )
        .pb(rem(spacing::SPACE_5))
        .into_any_element()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The suggestion card lays out its frame, details and decision controls."
    )]
    fn current_card(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = &self.project.cleanup.rules;
        let card = panel(scheme).flex_none().w(rem(400.0));
        let Some(review) = self.review() else {
            return card;
        };
        let session = &review.session;
        let shown = session.shown(review.show, rules);
        let Some(index) = review
            .current
            .filter(|&index| index < session.entries.len())
        else {
            return card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rem(spacing::SPACE_3))
                    .p(rem(spacing::SPACE_4))
                    .child(self.frame(scheme, None))
                    .child(label(
                        typography::TITLE_MEDIUM,
                        scheme.on_surface,
                        "Nothing to review",
                    ))
                    .child(label(
                        typography::BODY_MEDIUM,
                        scheme.on_surface_variant,
                        "The scan found no pauses or filler words that match your settings.",
                    )),
            );
        };
        let entry = &session.entries[index];
        let fate = session.fate(index, rules);
        let playing = review.preview.map(|preview| preview.cut);
        let (container, content, symbol) = match entry.kind {
            Kind::Pause => (
                scheme.secondary_container,
                scheme.on_secondary_container,
                Symbol::Pause,
            ),
            Kind::Filler | Kind::Unsure => (
                scheme.tertiary_container,
                scheme.on_tertiary_container,
                Symbol::ChatBubble,
            ),
        };
        let position = shown
            .iter()
            .position(|&other| other == index)
            .map(|at| format!("{} of {} shown", count(at + 1), count(shown.len())))
            .unwrap_or_default();
        let status = match fate {
            Fate::Keep => "You're keeping this one.",
            Fate::Remove if entry.kind == Kind::Pause && rules.shorten => {
                "Will be shortened to 0.2 s."
            }
            Fate::Remove => "Will be removed.",
            Fate::Off => "Not selected by your settings.",
        };
        let caption = session.context(index).map(|(_, tokens)| {
            div()
                .w_full()
                .text_center()
                .line_clamp(2)
                .child(join(&pieces(review, rules, &tokens, true)))
        });
        let word = entry.word.clone();
        let listen = Button::new(
            "cleanup-listen",
            if playing == Some(false) {
                "Stop"
            } else {
                "Listen"
            },
            ButtonVariant::Tonal,
        )
        .icon(if playing == Some(false) {
            Symbol::Stop
        } else {
            Symbol::PlayArrow
        })
        .build(scheme, window, cx)
        .debug_selector(|| "cleanup-listen".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.toggle_listen(false, cx);
            cx.notify();
        }));
        let hear_cut = Button::new(
            "cleanup-hear-cut",
            if playing == Some(true) {
                "Stop"
            } else {
                "Hear it cut"
            },
            ButtonVariant::Text,
        )
        .icon(if playing == Some(true) {
            Symbol::Stop
        } else {
            Symbol::ContentCut
        })
        .build(scheme, window, cx)
        .debug_selector(|| "cleanup-hear-cut".into())
        .on_click(cx.listener(|root, _, _, cx| {
            root.toggle_listen(true, cx);
            cx.notify();
        }));
        let decide = |id: &'static str,
                      text: &'static str,
                      symbol: Symbol,
                      chosen: bool,
                      value: Fate,
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            div().flex_1().child(
                Button::new(
                    id,
                    text,
                    if chosen {
                        ButtonVariant::Filled
                    } else {
                        ButtonVariant::Outlined
                    },
                )
                .icon(symbol)
                .selected(chosen)
                .build(scheme, window, cx)
                .w_full()
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.decide_entry(value, cx);
                    cx.notify();
                })),
            )
        };
        let step = |id: &'static str,
                    symbol: Symbol,
                    text: &'static str,
                    forward: bool,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            IconButton::new(id, symbol, text)
                .variant(IconButtonVariant::Outlined)
                .build(scheme, window, cx)
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.step_entry(forward, cx);
                    cx.notify();
                }))
        };
        let row = || div().flex().items_center().gap(rem(spacing::SPACE_2));
        card.child(
            div()
                .id("cleanup-current")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p(rem(spacing::SPACE_3))
                .flex()
                .flex_col()
                .gap(rem(spacing::SPACE_3))
                .child(self.frame(scheme, caption))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rem(spacing::SPACE_3))
                        .child(badge(symbol, container, content, 40.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(label(
                                    typography::TITLE_MEDIUM,
                                    scheme.on_surface,
                                    entry.title(),
                                ))
                                .child(label(
                                    typography::BODY_MEDIUM,
                                    scheme.on_surface_variant,
                                    format!(
                                        "{}, {:.1} s long",
                                        clock(entry.range.0, true),
                                        entry.range.1 - entry.range.0
                                    ),
                                )),
                        )
                        .child(label(
                            typography::BODY_SMALL,
                            scheme.on_surface_variant,
                            position,
                        )),
                )
                .children((entry.kind == Kind::Unsure).then(|| {
                    notice_box(
                        scheme,
                        Symbol::Help,
                        "This might be a real word or background noise. Listen before deciding.",
                    )
                }))
                .child(row().child(listen).child(hear_cut))
                .child(
                    row()
                        .child(step(
                            "cleanup-prev",
                            Symbol::ChevronLeft,
                            "Previous suggestion",
                            false,
                            window,
                            cx,
                        ))
                        .child(decide(
                            "cleanup-keep",
                            "Keep",
                            Symbol::Check,
                            fate == Fate::Keep,
                            Fate::Keep,
                            window,
                            cx,
                        ))
                        .child(decide(
                            "cleanup-remove",
                            "Remove",
                            Symbol::ContentCut,
                            fate == Fate::Remove,
                            Fate::Remove,
                            window,
                            cx,
                        ))
                        .child(step(
                            "cleanup-next",
                            Symbol::ChevronRight,
                            "Next suggestion",
                            true,
                            window,
                            cx,
                        )),
                )
                .child(label(
                    typography::BODY_MEDIUM,
                    scheme.on_surface_variant,
                    status,
                ))
                .child(label(
                    typography::BODY_SMALL,
                    scheme.on_surface_variant,
                    "Space listens. Left and right step. K keeps, X removes.",
                ))
                .child(divider(scheme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rem(spacing::SPACE_3))
                        .min_h(rem(48.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(label(
                                    typography::BODY_MEDIUM,
                                    scheme.on_surface,
                                    "Jump to the next one",
                                ))
                                .child(label(
                                    typography::BODY_SMALL,
                                    scheme.on_surface_variant,
                                    "After you keep or remove",
                                )),
                        )
                        .child(
                            Switch::new("cleanup-auto", "Jump to the next one", review.auto)
                                .build(scheme, window, cx)
                                .debug_selector(|| "cleanup-auto".into())
                                .on_click(cx.listener(|root, _, _, cx| {
                                    if let Some(review) = root.review_mut() {
                                        review.auto = !review.auto;
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(rem(spacing::SPACE_3))
                        .min_h(rem(48.0))
                        .child(
                            label(
                                typography::BODY_MEDIUM,
                                scheme.on_surface,
                                word.as_ref().map_or_else(
                                    || "Every match of this kind".to_owned(),
                                    |word| format!("Every «{word}» in this video"),
                                ),
                            )
                            .flex_1(),
                        )
                        .child(
                            Button::new("cleanup-keep-all", "Keep all", ButtonVariant::Outlined)
                                .size(ButtonSize::ExtraSmall)
                                .enabled(word.is_some())
                                .build(scheme, window, cx)
                                .debug_selector(|| "cleanup-keep-all".into())
                                .on_click(cx.listener(|root, _, _, cx| {
                                    root.keep_every_word();
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }

    /// The V1 overview along the bottom: a ruler, the suggestions and the clips.
    #[expect(
        clippy::too_many_lines,
        reason = "The strip draws its legend, ruler, markers, clips and scan overlay."
    )]
    fn cleanup_strip(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cleanup = &self.project.cleanup;
        let ruler_row = div()
            .relative()
            .h(rem(16.0))
            .m3_type(typography::LABEL_SMALL)
            .text_color(color(scheme.on_surface_variant))
            .children(ruler(track.duration).into_iter().map(|time| {
                div()
                    .absolute()
                    .left(gpui::relative(track.fraction(time)))
                    .child(if time == 0.0 {
                        "0:00".to_owned()
                    } else {
                        clock(time, false)
                    })
            }));
        let clips = div()
            .relative()
            .h(rem(48.0))
            .rounded(rem(6.0))
            .bg(color(scheme.surface_container))
            .overflow_hidden()
            .children(track.clips.iter().enumerate().map(|(index, clip)| {
                let left = track.fraction(clip.start);
                let width = (track.fraction(clip.end) - left).max(0.0);
                let (fill, text) = if clip.selected {
                    (scheme.secondary_container, scheme.on_secondary_container)
                } else {
                    (scheme.surface_container_high, scheme.on_surface_variant)
                };
                let block = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(gpui::relative(left))
                    .w(gpui::relative(width))
                    .rounded(rem(6.0))
                    .bg(color(fill))
                    .border_1()
                    .border_color(color(scheme.surface_container_low))
                    .overflow_hidden();
                if matches!(cleanup.stage, Stage::Setup) {
                    let hover = state::state_layer(fill, text, state::HOVER_OPACITY);
                    return block.child(
                        clip.toggle(index, true, scheme, window, cx)
                            .min_h_0()
                            .h_full()
                            .px(rem(spacing::SPACE_2))
                            .gap(rem(spacing::SPACE_2))
                            .m3_type(typography::LABEL_MEDIUM)
                            .text_color(color(text))
                            .hover(move |style| style.bg(color(hover))),
                    );
                }
                block
                    .px(rem(spacing::SPACE_2))
                    .py(rem(spacing::SPACE_1))
                    .child(
                        label(
                            typography::LABEL_MEDIUM,
                            text,
                            if clip.selected {
                                clip.name.clone()
                            } else {
                                format!("Skipped · {}", clip.name).into()
                            },
                        )
                        .whitespace_nowrap()
                        .truncate(),
                    )
            }));
        let strip = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(rem(6.0))
            .mx(rem(spacing::SPACE_4))
            .mt(rem(spacing::SPACE_2))
            .mb(rem(spacing::SPACE_4))
            .px(rem(spacing::SPACE_4))
            .pt(rem(spacing::SPACE_2))
            .pb(rem(spacing::SPACE_3))
            .rounded(rem(shape::CORNER_LARGE))
            .bg(color(scheme.surface_container_low));
        let legend = |token: theme::RgbaToken, text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(rem(6.0))
                .m3_type(typography::BODY_SMALL)
                .text_color(color(scheme.on_surface_variant))
                .child(div().size(rem(10.0)).rounded(rem(2.0)).bg(color(token)))
                .child(text)
        };
        match &cleanup.stage {
            Stage::Setup | Stage::Paused(_) => strip
                .child(ruler_row)
                .child(
                    div()
                        .h(rem(28.0))
                        .rounded(rem(6.0))
                        .border_1()
                        .border_dashed()
                        .border_color(color(scheme.outline_variant))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(label(
                            typography::BODY_SMALL,
                            scheme.on_surface_variant,
                            "Click a clip below to include it in the scan or skip it",
                        )),
                )
                .child(clips),
            Stage::Scanning(progress) => {
                let status = progress.lock().unwrap().clone();
                let done = match status.step {
                    0 => 0.0,
                    1 if status.transcribes => status.fraction,
                    _ => 1.0,
                };
                let done = track.fraction(track.scan_position(done));
                strip.child(ruler_row).child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap(rem(spacing::SPACE_1))
                        .child(
                            div()
                                .h(rem(28.0))
                                .rounded(rem(6.0))
                                .bg(color(scheme.surface_container)),
                        )
                        .child(clips)
                        .when(done < 1.0, |area| {
                            area.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .right_0()
                                    .left(gpui::relative(done))
                                    .rounded(rem(6.0))
                                    .bg(color(scheme.surface.with_alpha(0.72)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .overflow_hidden()
                                    .child(
                                        label(
                                            typography::BODY_SMALL,
                                            scheme.on_surface_variant,
                                            "Not scanned yet",
                                        )
                                        .whitespace_nowrap(),
                                    ),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(rem(-4.0))
                                    .bottom(rem(-4.0))
                                    .left(gpui::relative(done))
                                    .w(px(2.0))
                                    .bg(color(scheme.primary)),
                            )
                        }),
                )
            }
            Stage::Reviewing(review) => {
                let rules = &cleanup.rules;
                let session = &review.session;
                let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::clone(&review_lane(review));
                let markers = (0..session.entries.len()).filter_map(|index| {
                    let fate = session.fate(index, rules);
                    if fate == Fate::Off {
                        return None;
                    }
                    let entry = &session.entries[index];
                    let token = match (fate, entry.kind) {
                        (Fate::Keep, _) => scheme.outline,
                        (_, Kind::Pause) => scheme.secondary,
                        _ => scheme.tertiary,
                    };
                    let current = review.current == Some(index);
                    Some(
                        div()
                            .absolute()
                            .top(rem(if current { 0.0 } else { 4.0 }))
                            .bottom(rem(if current { 0.0 } else { 4.0 }))
                            .left(gpui::relative(track.fraction(entry.range.0)))
                            .w(rem(if current { 6.0 } else { 3.0 }))
                            .rounded(rem(1.0))
                            .bg(color(if current { scheme.primary } else { token })),
                    )
                });
                let lane_bounds = Rc::clone(&bounds);
                let duration = track.duration;
                let lane = div()
                    .id("cleanup-lane")
                    .relative()
                    .h(rem(28.0))
                    .rounded(rem(6.0))
                    .bg(color(scheme.surface_container))
                    .cursor_pointer()
                    .child(
                        gpui::canvas(
                            move |area, _, _| lane_bounds.set(Some(area)),
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(markers)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |root, event: &MouseDownEvent, _, cx| {
                            let Some(area) = bounds.get() else {
                                return;
                            };
                            let width = area.size.width.as_f32();
                            if width <= 0.0 {
                                return;
                            }
                            let fraction = ((event.position.x - area.origin.x).as_f32() / width)
                                .clamp(0.0, 1.0);
                            root.select_nearest(f64::from(fraction) * duration, cx);
                            cx.notify();
                        }),
                    );
                strip
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(rem(spacing::SPACE_4))
                            .min_h(rem(32.0))
                            .child(
                                label(
                                    typography::TITLE_SMALL,
                                    scheme.on_surface,
                                    "Where the cuts are",
                                )
                                .flex_1(),
                            )
                            .child(legend(scheme.secondary, "Pause"))
                            .child(legend(scheme.tertiary, "Filler word"))
                            .child(legend(scheme.outline, "Kept")),
                    )
                    .child(ruler_row)
                    .child(lane)
                    .child(clips)
            }
        }
    }

    /// Selects the shown suggestion nearest a project time, from a click on the overview.
    fn select_nearest(&mut self, time: f64, cx: &Context<Self>) {
        let rules = &self.project.cleanup.rules;
        let Some(review) = self.review() else {
            return;
        };
        let nearest = review
            .session
            .shown(review.show, rules)
            .into_iter()
            .min_by(|&a, &b| {
                let distance = |index: usize| (review.session.entries[index].range.0 - time).abs();
                distance(a).total_cmp(&distance(b))
            });
        if let Some(index) = nearest {
            self.select_entry(index, cx);
        }
    }

    pub(super) fn seek_cleanup(&mut self, time: f64, cx: &Context<Self>) {
        self.stop_cleanup_preview(cx);
        let duration = self.project_duration();
        self.preview_ui.playback.sync_media(MediaSnapshot {
            current_time: time,
            duration,
            paused: true,
        });
        self.apply_preview_media_command(
            PlaybackMediaCommand::pause_and_seek(time),
            true,
            Some(cx),
        );
        self.reveal_project_playhead();
    }
}

fn review_lane(review: &Review) -> Rc<Cell<Option<Bounds<Pixels>>>> {
    Rc::clone(&review.lane)
}

fn columns(left: gpui::Div, middle: gpui::Div, right: gpui::Div) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .gap(rem(spacing::SPACE_2))
        .px(rem(spacing::SPACE_4))
        .overflow_hidden()
        .child(left)
        .child(middle)
        .child(right)
}

fn notice_box(scheme: &ColorScheme, symbol: Symbol, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(rem(spacing::SPACE_2))
        .px(rem(spacing::SPACE_3))
        .py(rem(spacing::SPACE_2))
        .rounded(rem(shape::CORNER_MEDIUM))
        .bg(color(scheme.surface_container_high))
        .child(m3::m3_icon(symbol, false, 18.0, color(scheme.primary)))
        .child(label(typography::BODY_MEDIUM, scheme.on_surface, text).flex_1())
}

fn changed(scheme: &ColorScheme, window: &mut Window, cx: &mut Context<ScissorsRoot>) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(rem(spacing::SPACE_4))
        .child(label(typography::TITLE_MEDIUM, scheme.on_surface, CHANGED))
        .child(
            Button::new("cleanup-rescan", "Scan again", ButtonVariant::Filled)
                .icon(Symbol::GraphicEq)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-rescan".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.project.cleanup.stage = Stage::Setup;
                    cx.notify();
                })),
        )
}

/// The timestamp column beside each paragraph, in rems.
const TIMESTAMP_WIDTH: f32 = 72.0;

/// List items otherwise shrink to their longest line. Give the timestamp the
/// same fixed column at the reading edge during loading and review.
fn transcript_row(
    index: usize,
    rtl: bool,
    time: f64,
    ink: theme::RgbaToken,
    content: gpui::Div,
) -> gpui::Div {
    let timestamp = label(typography::BODY_SMALL, ink, clock(time, false))
        .debug_selector(|| format!("cleanup-timestamp-{index}"))
        .flex_none()
        .w(rem(TIMESTAMP_WIDTH))
        .whitespace_nowrap()
        .line_height(rem(28.0))
        .when(rtl, Styled::text_right);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .when(rtl, Styled::flex_row_reverse)
        .gap(rem(spacing::SPACE_3))
        .child(timestamp)
        .child(content.flex_1().min_w_0())
}

/// What a click on part of a paragraph does.
#[derive(Clone, Copy)]
enum Target {
    Seek(f64),
    Select(usize),
}

/// A word or a suggestion as it reads in the transcript.
struct Piece {
    /// The token's position in its paragraph.
    token: usize,
    text: String,
    look: Look,
    target: Target,
}

/// How a piece is drawn.
#[derive(Clone, Copy, PartialEq)]
enum Look {
    Word,
    /// A pause, drawn as a pill with its length.
    Pause {
        fate: Fate,
        current: bool,
    },
    /// A filler or an unsure word.
    Mark {
        fate: Fate,
        unsure: bool,
        current: bool,
    },
}

/// A paragraph's tokens as pieces. Pauses turned off by the rules drop out; in a caption
/// every pause is an ellipsis.
fn pieces(review: &Review, rules: &review::Rules, tokens: &[Token], caption: bool) -> Vec<Piece> {
    let session = &review.session;
    let mut out = Vec::new();
    for (position, token) in tokens.iter().enumerate() {
        let piece = match token {
            Token::Word { text, time } => Piece {
                token: position,
                text: text.clone(),
                look: Look::Word,
                target: Target::Seek(*time),
            },
            Token::Mark { entry, text } => {
                let index = *entry;
                let item = &session.entries[index];
                let fate = session.fate(index, rules);
                let current = review.current == Some(index);
                let target = Target::Select(index);
                match (item.kind, caption) {
                    (Kind::Pause, true) => Piece {
                        token: position,
                        text: "…".to_owned(),
                        look: Look::Word,
                        target,
                    },
                    (Kind::Pause, false) if fate == Fate::Off => continue,
                    (Kind::Pause, false) => Piece {
                        token: position,
                        text: text.clone(),
                        look: Look::Pause { fate, current },
                        target,
                    },
                    (_, true) => Piece {
                        token: position,
                        text: text.clone(),
                        look: Look::Word,
                        target,
                    },
                    (kind, false) => Piece {
                        token: position,
                        text: text.clone(),
                        look: Look::Mark {
                            fate,
                            unsure: kind == Kind::Unsure,
                            current,
                        },
                        target,
                    },
                }
            }
        };
        out.push(piece);
    }
    out
}

/// Horizontal room a piece's decoration takes beyond its text, in rems.
const fn decoration(look: Look) -> f32 {
    match look {
        Look::Word => 0.0,
        // Padding, borders, the pause icon and the gap after it.
        Look::Pause { .. } => 2.0 * 6.0 + 4.0 + 14.0 + 3.0,
        // Padding, borders and the question mark's gap.
        Look::Mark { unsure: true, .. } => 2.0 * 4.0 + 4.0 + 3.0,
        Look::Mark { .. } => 2.0 * 4.0 + 4.0,
    }
}

/// Draws one piece: a clickable word, a pause pill or a highlighted filler.
fn piece_element(
    scheme: &ColorScheme,
    piece: &Piece,
    id: ElementId,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let target = piece.target;
    let base = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .cursor_pointer()
        .on_click(cx.listener(move |root, _, _, cx| {
            match target {
                Target::Seek(time) => root.seek_cleanup(time, cx),
                Target::Select(index) => root.select_entry(index, cx),
            }
            cx.notify();
        }));
    let outline = |element: gpui::Stateful<gpui::Div>, fate: Fate, current: bool| {
        if current {
            element.border_2().border_color(color(scheme.primary))
        } else if fate == Fate::Keep {
            element
                .border_1()
                .border_dashed()
                .border_color(color(scheme.outline))
        } else {
            element.border_1().border_color(gpui::transparent_black())
        }
    };
    match piece.look {
        Look::Word => base
            .text_color(color(scheme.on_surface))
            .hover(|word| word.text_color(color(scheme.primary)))
            .child(piece.text.clone()),
        Look::Pause { fate, current } => {
            let (fill, ink) = if fate == Fate::Remove {
                (scheme.secondary_container, scheme.on_secondary_container)
            } else {
                (scheme.surface_container_highest, scheme.on_surface_variant)
            };
            outline(base, fate, current)
                .gap(rem(3.0))
                .h(rem(22.0))
                .px(rem(6.0))
                .rounded(rem(11.0))
                .bg(color(fill))
                .text_color(color(ink))
                .m3_type(typography::LABEL_MEDIUM)
                .child(m3::m3_icon(Symbol::Pause, false, 14.0, color(ink)))
                .child(piece.text.clone())
        }
        Look::Mark {
            fate,
            unsure,
            current,
        } => {
            let element = outline(base, fate, current)
                .gap(rem(3.0))
                .px(rem(4.0))
                .rounded(rem(4.0));
            let element = if fate == Fate::Remove {
                element
                    .bg(color(scheme.tertiary_container))
                    .text_color(color(scheme.on_tertiary_container))
            } else {
                element.text_color(color(scheme.on_surface))
            };
            // GPUI draws strikethroughs past the end of right-to-left words, so draw a bar.
            let text =
                div()
                    .relative()
                    .child(piece.text.clone())
                    .when(fate == Fate::Remove, |text| {
                        text.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(gpui::relative(0.55))
                                .h(px(1.0))
                                .bg(color(scheme.on_tertiary_container)),
                        )
                    });
            element
                .when(current, |element| {
                    element.font_weight(gpui::FontWeight::MEDIUM)
                })
                .child(text)
                .when(unsure, |element| {
                    element.child(
                        div()
                            .m3_type(typography::LABEL_SMALL)
                            .text_color(color(scheme.tertiary))
                            .child("?"),
                    )
                })
        }
    }
}

/// Pieces joined by spaces into plain text.
fn join(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .map(|piece| piece.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Breaks pieces into lines no wider than `width`, given each piece's width and a space's.
/// A piece wider than the line gets a line of its own.
fn break_lines(widths: &[f32], space: f32, width: f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (index, piece) in widths.iter().enumerate() {
        if index > start && used + space + piece > width {
            lines.push(start..index);
            start = index;
            used = 0.0;
        }
        used = if index == start {
            *piece
        } else {
            used + space + piece
        };
    }
    if start < widths.len() {
        lines.push(start..widths.len());
    }
    lines
}

/// Keeps `width` at the transcript list's width and lays the list out again when it changes.
/// GPUI's text wrapping misplaces breaks in right-to-left lines, so paragraphs break their own.
fn width_probe(width: &Rc<Cell<Pixels>>, list: &gpui::ListState) -> impl IntoElement {
    let width = width.clone();
    let list = list.clone();
    gpui::canvas(
        move |bounds, window, _| {
            let inner = bounds.size.width;
            if (width.get() - inner).abs() > px(0.5) {
                width.set(inner);
                list.remeasure();
                window.refresh();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .bottom_0()
    .left(rem(spacing::SPACE_4))
    .right(rem(spacing::SPACE_4))
}

/// GPUI shapes each clickable word separately. Resolve their visual order
/// together so an English phrase inside Persian keeps its left-to-right order.
/// Pause pills belong to the timeline, independent of the digits inside them.
fn visual_order(line: &[Piece], rtl: bool) -> Vec<usize> {
    use unicode_bidi::{Level, ParagraphBidiInfo};

    let mut text = String::new();
    let mut positions = Vec::with_capacity(line.len());
    for piece in line {
        positions.push(text.len());
        if matches!(piece.look, Look::Pause { .. }) {
            text.push(if rtl { '\u{200f}' } else { '\u{200e}' });
        } else {
            text.push_str(&piece.text);
        }
        text.push(' ');
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = ParagraphBidiInfo::new(&text, Some(base));
    let levels: Vec<_> = positions.iter().map(|&i| bidi.levels[i]).collect();
    ParagraphBidiInfo::reorder_visual(&levels)
}

/// One paragraph as rows of words and marks, right to left for Persian: click a mark to
/// review it, or a word to seek to it.
fn paragraph_text(
    scheme: &ColorScheme,
    review: &Review,
    rules: &review::Rules,
    paragraph_index: usize,
    width: Pixels,
    window: &Window,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    let paragraph = &review.session.paragraphs[paragraph_index];
    let pieces = pieces(review, rules, &paragraph.tokens, false);
    let rem_size = window.rem_size();
    let measure = |piece: &Piece| -> f32 {
        let style = match piece.look {
            Look::Pause { .. } => typography::LABEL_MEDIUM,
            _ => typography::BODY_LARGE,
        };
        let mut font = gpui::font(typography::TYPEFACE);
        font.weight = match piece.look {
            Look::Mark { current: true, .. } => gpui::FontWeight::MEDIUM,
            _ => style.weight,
        };
        let run = gpui::TextRun {
            len: piece.text.len(),
            font,
            color: gpui::Hsla::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(
            SharedString::from(piece.text.clone()),
            rem(style.size).to_pixels(rem_size),
            &[run],
            None,
        );
        f32::from(line.width + rem(decoration(piece.look)).to_pixels(rem_size))
    };
    let widths: Vec<f32> = pieces.iter().map(measure).collect();
    let gap = rem(5.0);
    // Before the first paint the width is unknown: keep each paragraph on one line.
    let limit = if width > px(0.0) {
        f32::from(width) - 2.0
    } else {
        f32::INFINITY
    };
    let lines = break_lines(&widths, f32::from(gap.to_pixels(rem_size)), limit);
    let mut block = div()
        .flex()
        .flex_col()
        .m3_type(typography::BODY_LARGE)
        .text_color(color(scheme.on_surface));
    for range in lines {
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .gap(gap)
            .h(rem(28.0))
            .when(paragraph.rtl, Styled::justify_end);
        let line = &pieces[range];
        block = block.child(
            row.children(visual_order(line, paragraph.rtl).into_iter().map(|index| {
                let piece = &line[index];
                let id = ("cleanup-token", (paragraph_index << 16) | piece.token);
                piece_element(scheme, piece, id.into(), cx)
            })),
        );
    }
    block
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_language_lines_preserve_word_and_pause_order() {
        let mut line: Vec<_> = ["سلام", "Docker", "Compose", "1.2 s", "امروز"]
            .into_iter()
            .enumerate()
            .map(|(token, text)| Piece {
                token,
                text: text.into(),
                target: Target::Select(token),
                look: Look::Word,
            })
            .collect();
        line[3].look = Look::Pause {
            fate: Fate::Keep,
            current: false,
        };
        assert_eq!(visual_order(&line, true), [4, 3, 1, 2, 0]);
        assert_eq!(visual_order(&line, false), [0, 1, 2, 3, 4]);
        assert_eq!(visual_order(&line[1..3], true), [0, 1]);
    }

    #[test]
    fn lines_fill_to_the_width_and_an_overlong_piece_stands_alone() {
        assert_eq!(
            break_lines(&[30.0, 30.0, 30.0], 5.0, 70.0),
            vec![0..2, 2..3]
        );
        assert_eq!(break_lines(&[100.0, 10.0], 5.0, 50.0), vec![0..1, 1..2]);
        assert_eq!(
            break_lines(&[], 5.0, 50.0),
            Vec::<std::ops::Range<usize>>::new()
        );
    }
}

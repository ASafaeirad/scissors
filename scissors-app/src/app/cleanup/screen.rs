//! The full-screen Clean up speech views: setup, scan progress and review.
use super::review::{Fate, Kind, Show, THRESHOLD_LABELS, Token, clock, count};
use super::*;
use crate::material::{ColorScheme, Symbol, shape, typography};
use gpui::{AnyElement, Bounds, ElementId, MouseButton, MouseDownEvent, Pixels, SharedString};
use m3::{Button, ButtonVariant, Chip, M3Text, SegmentedButton, Switch};
use std::{cell::Cell, ops::Range, rc::Rc};

const PANEL_PADDING: f32 = 20.0;
const SIDE_WIDTH: f32 = 400.0;
const CLIP_ROW: f32 = 68.0;
const CLIP_ROW_GAP: f32 = 6.0;
const THUMBNAIL: (f32, f32) = (85.0, 48.0);
const STRIP_HEIGHT: f32 = 64.0;
/// Pictures of clips the scan skips.
const SKIPPED_OPACITY: f32 = 0.25;

struct Clip {
    id: String,
    path: String,
    image: bool,
    /// The source's full length, and the parts of it this clip plays, in source seconds.
    duration: f64,
    ranges: Vec<(f64, f64)>,
    selected: bool,
    has_audio: bool,
    start: f64,
    end: f64,
    name: SharedString,
}

impl Clip {
    /// Frames of the clip in time order, `height` unscaled pixels tall.
    fn pictures(
        &self,
        height: f32,
        scheme: &ColorScheme,
        cx: &mut Context<ScissorsRoot>,
    ) -> Option<AnyElement> {
        let divider = color(scheme.media_scrim.with_alpha(0.5));
        if self.image {
            return Some(filmstrip::still(
                std::path::Path::new(&self.path),
                height,
                divider,
            ));
        }
        filmstrip::request(&self.path, self.duration, cx).map(|strip| {
            filmstrip::element(strip, self.ranges.clone(), divider)
                .top_0()
                .bottom_0()
                .into_any_element()
        })
    }

    /// A row of the setup list. The whole row checks or unchecks the clip.
    fn row(
        &self,
        index: usize,
        frame_rate: f64,
        scheme: &ColorScheme,
        cx: &mut Context<ScissorsRoot>,
    ) -> gpui::Stateful<gpui::Div> {
        let id = self.id.clone();
        let starts = labels::format_timecode(self.start, frame_rate);
        let note = if self.has_audio {
            format!("Starts at {starts}")
        } else {
            format!("Starts at {starts}. No sound, so only empty gaps are found")
        };
        let hover = scheme.surface_container_high;
        let pictures = self.pictures(THUMBNAIL.1, scheme, cx);
        let row = div()
            .id(format!("cleanup-clip-{index}"))
            .debug_selector(move || format!("cleanup-clip-{index}"))
            .flex()
            .items_center()
            .gap(rem(14.0))
            .h(rem(CLIP_ROW))
            .px(rem(14.0))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.surface_container))
            .hover(move |row| row.bg(color(hover)))
            .cursor_pointer()
            .child(m3::checkbox_mark(self.selected, true, scheme))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(rem(THUMBNAIL.0))
                    .h(rem(THUMBNAIL.1))
                    .rounded(rem(shape::CORNER_EXTRA_SMALL))
                    .overflow_hidden()
                    .bg(color(scheme.surface_container_highest))
                    .children(pictures),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .m3_type(typography::LABEL_LARGE)
                            .child(self.name.clone()),
                    )
                    .child(m3::caption(note.clone(), scheme).truncate()),
            )
            .child(div().flex_none().child(length(self.end - self.start)))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.toggle_cleanup_clip(&id);
                cx.notify();
            }));
        m3::apply_accessible(
            row,
            gpui::Role::CheckBox,
            format!("{}, {note}", self.name),
            true,
            None,
            scheme,
        )
        .aria_toggled(gpui::Toggled::from(self.selected))
    }
}

/// The V1 layout listed during setup and drawn along the bottom.
struct Track {
    clips: Rc<[Clip]>,
    selected: usize,
    selected_duration: f64,
    duration: f64,
    frame_rate: f64,
}

impl Track {
    fn summary(&self) -> String {
        format!(
            "{} of {} selected, {}",
            count(self.selected),
            count(self.clips.len()),
            length(self.selected_duration)
        )
    }

    fn timecode(&self, time: f64) -> String {
        labels::format_timecode(time, self.frame_rate)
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
        crate::numeric::f64_to_f32((time / self.duration.max(0.001)).clamp(0.0, 1.0))
    }
}

const fn rem(value: f32) -> gpui::Rems {
    theme::ui_rem(value)
}

fn panel(scheme: &ColorScheme) -> gpui::Div {
    m3::panel(scheme)
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
        .gap(rem(14.0))
        .p(rem(PANEL_PADDING))
}

fn heading(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .m3_type(typography::TITLE_MEDIUM)
        .child(text.into())
}

/// What the scan's setup still needs before it can start.
const fn setup_note(
    selected: usize,
    rules: &review::Rules,
    has_words: bool,
) -> Option<&'static str> {
    if selected == 0 {
        Some("Select a clip to scan")
    } else if rules.pauses || (rules.fillers && has_words) {
        None
    } else if rules.fillers {
        Some("Add a filler word, or turn on pauses")
    } else {
        Some("Turn on pauses or filler words")
    }
}

impl ScissorsRoot {
    fn cleanup_layout(&self) -> Track {
        let primary = self.project.tracks.primary();
        let selection = &self.project.cleanup.selection;
        let sources = self.project_timeline_clips();
        let clips: Rc<[_]> = main_track(&sources, primary)
            .into_iter()
            .map(|clip| {
                let start = Duration::from_millis(clip.offset).as_secs_f64();
                let source = sources
                    .iter()
                    .find(|(placement, _)| placement.id == clip.id);
                Clip {
                    selected: selection.as_ref().is_none_or(|ids| ids.contains(&clip.id)),
                    has_audio: clip.stream.is_some(),
                    image: source.is_some_and(|(placement, _)| placement.kind == SourceKind::Image),
                    duration: source.map_or(0.0, |(_, source)| {
                        Duration::from_millis(source.duration_millis).as_secs_f64()
                    }),
                    ranges: source.map_or_else(Vec::new, |(_, source)| {
                        scissors_core::clip_time::retained_ranges(source)
                    }),
                    id: clip.id,
                    start,
                    end: start + Duration::from_millis(clip.length).as_secs_f64(),
                    name: clip_name(&clip.path).into(),
                    path: clip.path,
                }
            })
            .collect();
        let selected = clips.iter().filter(|clip| clip.selected);
        Track {
            selected: selected.clone().count(),
            selected_duration: selected.map(|clip| clip.end - clip.start).sum(),
            clips,
            duration: self.project_duration(),
            frame_rate: self.project_frame_rate(),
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
                self.cleanup_scanning(&scheme, &status, window, cx)
            }
            Stage::Reviewing(_) if self.cleanup_stale() => changed(&scheme),
            Stage::Reviewing(_) => self.cleanup_review(&scheme, window, cx),
        };
        div()
            .id("cleanup-screen")
            .size_full()
            .flex()
            .flex_col()
            .gap(rem(14.0))
            .p(rem(16.0))
            .overflow_hidden()
            .bg(color(scheme.surface))
            .text_color(color(scheme.on_surface))
            .m3_type(typography::BODY_MEDIUM)
            .child(self.cleanup_header(&scheme, &track, window, cx))
            .child(body)
            .child(self.cleanup_strip(&scheme, &track, cx))
    }

    /// The muted line beside the title, and whether it reports a problem.
    fn cleanup_note(&self, track: &Track) -> (String, bool) {
        let cleanup = &self.project.cleanup;
        if let Some(error) = &self.project.error {
            return (error.clone(), true);
        }
        let note = match &cleanup.stage {
            Stage::Setup | Stage::Paused(_) => {
                let has_words = !model::phrases(&self.persian_fillers).is_empty();
                cleanup
                    .notice
                    .or_else(|| setup_note(track.selected, &cleanup.rules, has_words))
                    .unwrap_or_default()
                    .to_owned()
            }
            Stage::Scanning(_) => String::new(),
            Stage::Reviewing(_) if self.cleanup_stale() => String::new(),
            Stage::Reviewing(review) => {
                if review.session.count(&cleanup.rules, Fate::Remove) == 0 {
                    "No cuts to apply".to_owned()
                } else {
                    let saved = review.session.saved(&cleanup.rules);
                    format!(
                        "Saves {}, V1 will be {} long",
                        length(saved),
                        track.timecode(track.duration - saved)
                    )
                }
            }
        };
        (note, false)
    }

    fn cleanup_header(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let (note, failed) = self.cleanup_note(track);
        let back = Button::new("cleanup-back", "Back to editor", ButtonVariant::Tonal)
            .build(scheme, window, cx)
            .debug_selector(|| "cleanup-back".into())
            .on_click(cx.listener(|root, _, _, cx| {
                root.close_cleanup(false, cx);
                cx.notify();
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(6.0))
            .when(cfg!(target_os = "macos"), |header| {
                // The window's own close, minimize, and zoom buttons sit here.
                header.pl(rem(
                    crate::TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_PLACEHOLDER_WIDTH,
                ))
            })
            .child(back)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(rem(8.0))
                    .ml(rem(10.0))
                    .m3_type(typography::PROJECT_TITLE)
                    .child(m3::m3_icon(
                        Symbol::Sparkle,
                        false,
                        20.0,
                        color(scheme.on_surface),
                    ))
                    .child("Clean up speech"),
            )
            .child(
                chrome::titlebar_drag_surface(cx)
                    .flex_1()
                    .min_w_0()
                    .h(rem(40.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(rem(10.0))
                    .m3_type(typography::BODY_SMALL)
                    .text_color(color(if failed {
                        scheme.error
                    } else {
                        scheme.on_surface_variant
                    }))
                    .child(div().truncate().child(note)),
            )
            .children(self.cleanup_actions(scheme, track, window, cx))
    }

    /// The header's buttons for the current stage, primary last.
    fn cleanup_actions(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Stateful<gpui::Div>> {
        let cleanup = &self.project.cleanup;
        let rescan = |variant, window: &mut Window, cx: &mut Context<Self>| {
            Button::new("cleanup-rescan", "Scan again", variant)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-rescan".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.stop_cleanup_preview(cx);
                    root.project.cleanup.stage = Stage::Setup;
                    cx.notify();
                }))
        };
        match &cleanup.stage {
            Stage::Setup | Stage::Paused(_) => {
                let has_words = !model::phrases(&self.persian_fillers).is_empty()
                    || model::is_phrase(cleanup.word_draft.trim());
                let ready = setup_note(track.selected, &cleanup.rules, has_words).is_none();
                let label = if self.resumable_scan().is_some() {
                    "Resume scan"
                } else {
                    "Start scan"
                };
                vec![
                    Button::new("cleanup-start", label, ButtonVariant::Filled)
                        .enabled(ready && !self.is_processing)
                        .build(scheme, window, cx)
                        .px(rem(20.0))
                        .debug_selector(|| "cleanup-start".into())
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.start_cleanup(cx);
                            cx.notify();
                        })),
                ]
            }
            Stage::Scanning(_) => vec![
                Button::new("cleanup-stop", "Stop scan", ButtonVariant::Tonal)
                    .build(scheme, window, cx)
                    .debug_selector(|| "cleanup-stop".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.stop_scan();
                        cx.notify();
                    })),
            ],
            Stage::Reviewing(_) if self.cleanup_stale() => {
                vec![rescan(ButtonVariant::Filled, window, cx)]
            }
            Stage::Reviewing(review) => {
                let cuts = review.session.count(&cleanup.rules, Fate::Remove);
                vec![
                    rescan(ButtonVariant::Tonal, window, cx),
                    Button::new("cleanup-hide", "Review on V1", ButtonVariant::Tonal)
                        .build(scheme, window, cx)
                        .debug_selector(|| "cleanup-hide".into())
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.project.cleanup.timeline_hidden = false;
                            root.close_cleanup(false, cx);
                            cx.notify();
                        })),
                    Button::new(
                        "cleanup-apply",
                        match cuts {
                            0 => "Apply cuts".to_owned(),
                            1 => "Apply 1 cut".to_owned(),
                            _ => format!("Apply {} cuts", count(cuts)),
                        },
                        ButtonVariant::Filled,
                    )
                    .enabled(cuts > 0 && !self.is_processing)
                    .build(scheme, window, cx)
                    .px(rem(20.0))
                    .debug_selector(|| "cleanup-apply".into())
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.apply_cleanup(cx);
                        cx.notify();
                    })),
                ]
            }
        }
    }

    /// What counts as a pause. The review can also leave a little of each one.
    fn pause_rules(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = &self.project.cleanup.rules;
        let section = div().flex().flex_col().gap(rem(6.0)).child(rule_switch(
            "cleanup-pauses",
            "Pauses",
            rules.pauses,
            |rules| rules.pauses = !rules.pauses,
            scheme,
            window,
            cx,
        ));
        if !rules.pauses {
            return section;
        }
        let limits =
            SegmentedButton::new("cleanup-threshold", "Pauses longer than", THRESHOLD_LABELS)
                .selected(Some(rules.threshold))
                .on_select(cx.listener(|root, index: &usize, _, cx| {
                    root.project.cleanup.rules.threshold = (*index).min(THRESHOLD_LABELS.len() - 1);
                    cx.notify();
                }))
                .build(scheme, window, cx);
        section
            .child(m3::caption("Longer than", scheme))
            .child(limits)
            .when(self.review().is_some(), |section| {
                section.child(rule_switch(
                    "cleanup-shorten",
                    "Leave 0.2 s of each pause",
                    rules.shorten,
                    |rules| rules.shorten = !rules.shorten,
                    scheme,
                    window,
                    cx,
                ))
            })
    }

    /// The user's filler words, with counts after a scan. Clicking one turns it off without
    /// losing it; its remove button takes it off the list.
    fn filler_rules(
        &mut self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let fillers = self.project.cleanup.rules.fillers;
        let section = div().flex().flex_col().gap(rem(6.0)).child(rule_switch(
            "cleanup-fillers",
            "Filler words",
            fillers,
            |rules| rules.fillers = !rules.fillers,
            scheme,
            window,
            cx,
        ));
        if !fillers {
            return section;
        }
        if self
            .review()
            .is_some_and(|review| !review.session.transcribed)
        {
            return section.child(m3::caption(
                "This scan only looked for pauses. Scan again to find filler words.",
                scheme,
            ));
        }
        let words = model::phrases(self.cleanup_vocabulary());
        let note = if words.is_empty() {
            "The list is empty, so no filler words will be found."
        } else {
            "Click a word to skip it this time. The list is saved on this computer."
        };
        let chips = words.into_iter().enumerate().map(|(index, word)| {
            let on = !self.project.cleanup.rules.off_words.contains(&word);
            let text = self.review().map_or_else(
                || word.clone(),
                |review| format!("{word}  {}", count(review.session.word_count(&word))),
            );
            let label = format!("Remove {word} from the list");
            let removed = word.clone();
            Chip::new(format!("cleanup-word-{index}"), text)
                .selected(on)
                .on_remove(
                    label,
                    cx.listener(move |root, _, _, cx| {
                        root.remove_filler_word(&removed);
                        cx.notify();
                    }),
                )
                .build(scheme, window, cx)
                .debug_selector(move || format!("cleanup-word-{index}"))
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.toggle_word(&word);
                    cx.notify();
                }))
        });
        let chips: Vec<_> = chips.collect();
        section
            .when(!chips.is_empty(), |section| {
                section.child(div().flex().flex_wrap().gap(rem(6.0)).children(chips))
            })
            .child(self.word_field(scheme, window, cx))
            .child(m3::caption(note, scheme))
    }

    fn word_field(
        &mut self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind = ScissorsTextInputKind::PersianFillers;
        let focus = self.ensure_text_input_focus(kind, cx);
        let value = self.project.cleanup.word_draft.clone();
        let focused = focus.is_focused(window);
        let colors = m3::text_field_colors(focused, false, scheme);
        let input = input::m3_text_input(
            input::ScissorsTextInputSpec {
                id: "cleanup-words-input",
                value: &value,
                placeholder: "Word or phrase",
                disabled: self.is_processing,
                focus: Some(&focus),
                kind,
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
        let field = m3::TextField::new("cleanup-words", "Word or phrase to add")
            .hide_label()
            .input(input)
            .focused(focused)
            .build(scheme, window, cx);
        let add = Button::new("cleanup-add-word", "Add", ButtonVariant::Tonal)
            .enabled(!value.trim().is_empty() && !self.is_processing)
            .build(scheme, window, cx)
            .debug_selector(|| "cleanup-add-word".into())
            .on_click(cx.listener(|root, _, _, cx| {
                root.commit_filler_draft();
                cx.notify();
            }));
        div()
            .flex()
            .gap(rem(6.0))
            .child(div().flex_1().min_w_0().child(field))
            .child(add)
    }

    fn cleanup_setup(
        &mut self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let clips = self.cleanup_clip_picker(scheme, track, window, cx);
        let pauses = self.pause_rules(scheme, window, cx);
        let fillers = self.filler_rules(scheme, window, cx);
        let listening = self.listening(scheme, window, cx);
        let rules = side_panel("What to find")
            .child(pauses)
            .child(fillers)
            .child(listening);
        columns(clips, side(scheme, rules))
    }

    fn cleanup_clip_picker(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let timeline = self.timeline_cleanup_selection();
        let pick = |id: &'static str,
                    label: &'static str,
                    enabled: bool,
                    selection: Option<HashSet<String>>,
                    window: &mut Window,
                    cx: &mut Context<Self>| {
            Button::new(id, label, ButtonVariant::Tonal)
                .enabled(enabled)
                .build(scheme, window, cx)
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    root.project.cleanup.selection.clone_from(&selection);
                    cx.notify();
                }))
        };
        let from_timeline = pick(
            "cleanup-timeline-selection",
            "Use timeline selection",
            !timeline.is_empty(),
            Some(timeline),
            window,
            cx,
        );
        let all = pick("cleanup-all", "Select all", true, None, window, cx);
        let none = pick(
            "cleanup-none",
            "Clear all",
            track.selected > 0,
            Some(HashSet::new()),
            window,
            cx,
        );
        let clips = track.clips.clone();
        let rows = crate::numeric::usize_to_f32(clips.len());
        let row_scheme = *scheme;
        let frame_rate = track.frame_rate;
        let scroll = &self.project.cleanup.clip_scroll;
        let list = gpui::uniform_list(
            "cleanup-clips",
            clips.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                range
                    .map(|index| {
                        div()
                            .h(rem(CLIP_ROW + CLIP_ROW_GAP))
                            .child(clips[index].row(index, frame_rate, &row_scheme, cx))
                    })
                    .collect()
            }),
        )
        .track_scroll(scroll)
        .size_full();
        panel(scheme)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(rem(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(heading("Clips on V1"))
                            .child(m3::caption(track.summary(), scheme)),
                    )
                    .child(from_timeline)
                    .child(all)
                    .child(none),
            )
            .child(div().relative().flex_1().min_h_0().child(list).child(
                m3::uniform_list_scrollbar(
                    "cleanup-clips-scroll",
                    scroll,
                    rows * (CLIP_ROW + CLIP_ROW_GAP),
                    scheme,
                ),
            ))
    }

    /// How speech is recognized. Pauses alone need none of it.
    fn listening(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let section = div()
            .flex()
            .flex_col()
            .gap(rem(8.0))
            .child(m3::section_heading("Listening", scheme));
        if !self.project.cleanup.rules.fillers {
            return section.child(m3::caption(
                "Finding pauses alone needs no speech model and gives no transcript.",
                scheme,
            ));
        }
        let device = SegmentedButton::new("cleanup-device", "Run on", ["Processor", "NVIDIA GPU"])
            .selected(Some(usize::from(self.project.cleanup_gpu)))
            .on_select(cx.listener(|root, index: &usize, _, cx| {
                root.project.cleanup_gpu = *index == 1;
                cx.notify();
            }))
            .build(scheme, window, cx);
        section
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(rem(40.0))
                    .px(rem(12.0))
                    .rounded(rem(shape::CORNER_SMALL))
                    .bg(color(scheme.surface_container))
                    .child("Spoken language")
                    .child(
                        div()
                            .text_color(color(scheme.on_surface_variant))
                            .child("Persian"),
                    ),
            )
            .child(device)
            .child(m3::caption(
                "Speech is recognized on this computer and never leaves it. The first scan downloads the speech model.",
                scheme,
            ))
    }

    fn cleanup_scanning(
        &mut self,
        scheme: &ColorScheme,
        status: &scan::Status,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let steps: &[&str] = if status.transcribes {
            &[
                "Prepare the sound",
                "Write down the speech",
                "Mark suggestions",
            ]
        } else {
            &["Find pauses", "Mark suggestions"]
        };
        let current = if status.transcribes {
            status.step
        } else {
            status.step.min(2) / 2
        };
        let rows = steps.iter().enumerate().map(|(index, &name)| {
            let active = index == current;
            let state = if index < current {
                "Done".to_owned()
            } else if active {
                format!("{:.0}%", (status.fraction.clamp(0.0, 1.0) * 100.0).floor())
            } else {
                "Next".to_owned()
            };
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(rem(44.0))
                .px(rem(14.0))
                .rounded(rem(shape::CORNER_SMALL))
                .bg(color(if active {
                    scheme.surface_container_highest
                } else {
                    scheme.surface_container
                }))
                .text_color(color(if index > current {
                    scheme.on_surface_variant
                } else {
                    scheme.on_surface
                }))
                .child(div().m3_type(typography::LABEL_LARGE).child(name))
                .child(state)
        });
        let progress = panel(scheme)
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(rem(460.0))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(rem(18.0))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(rem(12.0))
                            .child(
                                div()
                                    .m3_type(typography::DISPLAY_LARGE)
                                    .child(format!("{:.0}%", (status.overall() * 100.0).floor())),
                            )
                            .child(
                                div()
                                    .pb(rem(6.0))
                                    .text_color(color(scheme.on_surface_variant))
                                    .child(time_left(status.remaining())),
                            ),
                    )
                    .child(div().flex().flex_col().gap(rem(6.0)).children(rows))
                    .child(m3::caption(
                        "You can go back and keep editing. Finished parts are saved with the project, so a stopped scan picks up where it left off.",
                        scheme,
                    )),
            );
        let pauses = self.pause_rules(scheme, window, cx);
        let fillers = self.filler_rules(scheme, window, cx);
        let rules = side_panel("Rules, change them any time")
            .child(pauses)
            .child(fillers);
        columns(progress, side(scheme, rules))
    }

    fn cleanup_review(
        &mut self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let rules = self.project.cleanup.rules.clone();
        let Some(review) = self.review() else {
            return div();
        };
        let session = &review.session;
        let views = [Show::All, Show::Unsure, Show::Kept];
        let show = SegmentedButton::new(
            "cleanup-show-filter",
            "Suggestions to step through",
            [
                format!("All {}", count(session.shown(Show::All, &rules).len())),
                format!("Unsure {}", count(session.unsure_count(&rules))),
                format!("Kept by you {}", count(session.count(&rules, Fate::Keep))),
            ],
        )
        .fit_labels()
        .selected(views.iter().position(|&view| view == review.show))
        .on_select(cx.listener(move |root, index: &usize, _, cx| {
            root.set_show(views[*index], cx);
            cx.notify();
        }))
        .build(scheme, window, cx);
        let list = review.list.clone();
        let notice = review.notice.clone();
        let probe = width_probe(&review.width, &list);
        let transcript = panel(scheme)
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(rem(12.0))
                    .child(
                        heading(if session.transcribed {
                            "Transcript"
                        } else {
                            "Pauses by clip"
                        })
                        .flex_1(),
                    )
                    .child(show.w_auto().flex_none()),
            )
            .child(
                // The list lays items out at its full bounds, so its rows pad themselves.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(probe)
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
        let pauses = self.pause_rules(scheme, window, cx);
        let fillers = self.filler_rules(scheme, window, cx);
        let rules = scroll_column()
            .gap(rem(14.0))
            .children(notice.map(|notice| m3::caption(notice, scheme)))
            .child(pauses)
            .child(fillers);
        columns(
            transcript,
            div()
                .w(rem(SIDE_WIDTH))
                .flex_none()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(rem(14.0))
                .child(current)
                .child(panel(scheme).flex_1().child(rules)),
        )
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
        let width = review.width.get() - rem(2.0 * PARAGRAPH_INSET).to_pixels(window.rem_size());
        let heard = (review.preview.is_some() && self.preview_ui.playback.is_playing())
            .then(|| heard_token(&paragraph.tokens, self.preview_ui.playback.current_time()))
            .flatten();
        let words = paragraph_text(&scheme, review, rules, index, width, heard, window, cx);
        let time = labels::format_timecode(paragraph.time, self.project_frame_rate());
        let clip = review.session.track.iter().rfind(|clip| {
            Duration::from_millis(clip.offset).as_secs_f64() <= paragraph.time + 1e-6
        });
        let caption = clip.map_or_else(
            || time.clone(),
            |clip| format!("{}, {time}", clip_name(&clip.path)),
        );
        // List items otherwise shrink to their longest line.
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .px(rem(PARAGRAPH_INSET))
            .pb(rem(26.0))
            .child(
                div()
                    .flex()
                    .mb(rem(6.0))
                    .when(paragraph.rtl, Styled::justify_end)
                    .child(
                        m3::caption(caption, &scheme)
                            .debug_selector(|| format!("cleanup-timestamp-{index}")),
                    ),
            )
            .child(words)
            .into_any_element()
    }

    /// The current suggestion: its frame, stepping and listening, and the decision.
    fn current_card(
        &self,
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let card = panel(scheme).flex_none();
        let Some(review) = self.review() else {
            return card;
        };
        let session = &review.session;
        let rules = &self.project.cleanup.rules;
        let shown = session.shown(review.show, rules);
        let current = review
            .current
            .filter(|&index| index < session.entries.len() && !shown.is_empty());
        let card = if let Some(index) = current {
            card.children(self.current_suggestion(index, &shown, scheme, window, cx))
        } else {
            card.child(div().text_color(color(scheme.on_surface_variant)).child(
                match review.show {
                    _ if !shown.is_empty() => "Choose a mark in the transcript to review it.",
                    Show::Unsure => "Nothing here needs a second listen.",
                    Show::Kept => "Nothing kept yet. Suggestions you keep show up here.",
                    Show::All => "Nothing to remove. Try a shorter pause or add a filler word.",
                },
            ))
        };
        card.child(
            div()
                .flex()
                .items_center()
                .gap(rem(12.0))
                .child(
                    div().flex_1().min_w_0().child(
                        m3::Checkbox::new(
                            "cleanup-auto",
                            "Go to the next one after deciding",
                            review.auto,
                        )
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
                    Button::new("cleanup-undo", "Undo", ButtonVariant::Tonal)
                        .enabled(session.can_undo())
                        .build(scheme, window, cx)
                        .debug_selector(|| "cleanup-undo".into())
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.undo_decision(cx);
                            cx.notify();
                        })),
                ),
        )
    }

    #[expect(
        clippy::too_many_lines,
        reason = "The card shows one suggestion with everything that can be done to it."
    )]
    fn current_suggestion(
        &self,
        index: usize,
        shown: &[usize],
        scheme: &ColorScheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::Div> {
        let Some(review) = self.review() else {
            return Vec::new();
        };
        let entry = &review.session.entries[index];
        let fate = review.session.fate(index, &self.project.cleanup.rules);
        let playing = review.preview.map(|preview| preview.cut);
        let at = shown.iter().position(|&other| other == index);
        let button = |id: &'static str,
                      label: SharedString,
                      enabled: bool,
                      selected: Option<bool>,
                      act: fn(&mut Self, &mut Context<Self>),
                      window: &mut Window,
                      cx: &mut Context<Self>| {
            Button::new(id, label, ButtonVariant::Tonal)
                .enabled(enabled)
                .selected(selected == Some(true))
                .build(scheme, window, cx)
                .when_some(selected, |button, selected| {
                    button.aria_toggled(gpui::Toggled::from(selected))
                })
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    act(root, cx);
                    cx.notify();
                }))
        };
        let listen_label = |cut: bool, label: &'static str| {
            if playing == Some(cut) { "Stop" } else { label }.into()
        };
        let title = div()
            .flex()
            .items_center()
            .gap(rem(6.0))
            .child(view::mark(entry.kind, fate == Fate::Keep, scheme))
            .child(heading(entry.title()).flex_1())
            .children(at.map(|at| {
                m3::caption(
                    format!("{} of {}", count(at + 1), count(shown.len())),
                    scheme,
                )
                .flex_none()
            }));
        let time = format!(
            "{}, {}",
            labels::format_timecode(entry.range.0, self.project_frame_rate()),
            labels::format_length(entry.range.1 - entry.range.0)
        );
        let step = |forward: bool| {
            at.is_none_or(|at| {
                if forward {
                    at + 1 < shown.len()
                } else {
                    at > 0
                }
            })
        };
        let listen = div()
            .flex()
            .gap(rem(6.0))
            .child(button(
                "cleanup-prev",
                "Previous".into(),
                step(false),
                None,
                |root, cx| root.step_entry(false, cx),
                window,
                cx,
            ))
            .child(
                button(
                    "cleanup-listen",
                    listen_label(false, "Listen"),
                    true,
                    None,
                    |root, cx| root.toggle_listen(false, cx),
                    window,
                    cx,
                )
                .flex_1()
                .px_0(),
            )
            .child(
                button(
                    "cleanup-hear-cut",
                    listen_label(true, "Hear it cut"),
                    true,
                    None,
                    |root, cx| root.toggle_listen(true, cx),
                    window,
                    cx,
                )
                .flex_1()
                .px_0(),
            )
            .child(button(
                "cleanup-next",
                "Next".into(),
                step(true),
                None,
                |root, cx| root.step_entry(true, cx),
                window,
                cx,
            ));
        let decide = div()
            .flex()
            .gap(rem(6.0))
            .child(
                button(
                    "cleanup-keep",
                    "Keep".into(),
                    true,
                    Some(fate == Fate::Keep),
                    |root, cx| root.decide_entry(Fate::Keep, cx),
                    window,
                    cx,
                )
                .flex_1(),
            )
            .child(
                button(
                    "cleanup-remove",
                    "Remove".into(),
                    true,
                    Some(fate == Fate::Remove),
                    |root, cx| root.decide_entry(Fate::Remove, cx),
                    window,
                    cx,
                )
                .flex_1(),
            );
        let mut rows = vec![title, self.frame(scheme, time), listen, decide];
        if let Some(word) = &entry.word {
            // Isolate the word, which can read right to left inside the label.
            rows.push(
                div().flex().child(
                    button(
                        "cleanup-keep-all",
                        format!("Keep every \u{2068}{word}\u{2069}").into(),
                        true,
                        None,
                        |root, _| root.keep_every_word(),
                        window,
                        cx,
                    )
                    .flex_1(),
                ),
            );
        }
        rows
    }

    /// The preview at the playhead, filling a wide still, with the suggestion's time over it.
    fn frame(&self, scheme: &ColorScheme, time: String) -> gpui::Div {
        const ASPECT: f32 = 16.0 / 6.6;
        let image = self.preview_render_image().and_then(|image| {
            crate::app::preview_panel::preview_still(image, self.preview_ui.render_presentation)
        });
        div()
            .relative()
            .flex_none()
            .w_full()
            .aspect_ratio(ASPECT)
            .overflow_hidden()
            .bg(color(scheme.surface_container))
            .flex()
            .items_center()
            .justify_center()
            .children(image.map(|(image, aspect)| {
                let cover = div().relative().flex_none().aspect_ratio(aspect);
                if aspect < ASPECT {
                    cover.w_full()
                } else {
                    cover.h_full()
                }
                .child(image)
            }))
            .child(filmstrip::corner_mask(
                color(scheme.surface_container_low),
                shape::CORNER_SMALL,
                true,
            ))
            .child(
                m3::media_tag(time, scheme)
                    .absolute()
                    .left(rem(8.0))
                    .bottom(rem(8.0)),
            )
    }

    /// V1 along the bottom: its pictures, how far a scan got, or where the suggestions are.
    fn cleanup_strip(
        &self,
        scheme: &ColorScheme,
        track: &Track,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let cleanup = &self.project.cleanup;
        let picking = matches!(cleanup.stage, Stage::Setup | Stage::Paused(_));
        let clips: Vec<_> = track
            .clips
            .iter()
            .enumerate()
            .map(|(index, clip)| strip_clip(track, clip, index, picking, scheme, cx))
            .collect();
        let lane = div()
            .id("cleanup-lane")
            .debug_selector(|| "cleanup-lane".into())
            .relative()
            .h(rem(STRIP_HEIGHT))
            .children(clips);
        let (note, time, lane) = match &cleanup.stage {
            Stage::Setup | Stage::Paused(_) => (
                "V1. Click a clip to include or skip it.".to_owned(),
                track.duration,
                lane,
            ),
            Stage::Scanning(progress) => {
                let status = progress.lock().unwrap().clone();
                let done = match status.step {
                    0 if status.transcribes => 0.0,
                    0 | 1 => status.fraction,
                    _ => 1.0,
                };
                let reached = track.scan_position(done);
                (
                    format!("Scanned up to {}", track.timecode(reached)),
                    track.duration,
                    lane.when(done < 1.0, |lane| {
                        lane.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .left(gpui::relative(track.fraction(reached)))
                                .bg(color(scheme.media_scrim.with_alpha(0.72)))
                                .rounded_r(rem(shape::CORNER_SMALL))
                                .border_l(rem(3.0))
                                .border_color(color(scheme.on_media_scrim)),
                        )
                    }),
                )
            }
            Stage::Reviewing(review) => {
                let now = self.preview_ui.playback.current_time();
                (
                    "Striped is a pause, solid a filler word, dotted unsure, dashed kept"
                        .to_owned(),
                    now,
                    review_lane(lane, review, &cleanup.rules, track, now, scheme, cx),
                )
            }
        };
        m3::panel(scheme)
            .flex_none()
            .flex()
            .flex_col()
            .gap(rem(8.0))
            .px(rem(20.0))
            .py(rem(16.0))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(rem(12.0))
                    .child(m3::caption(note, scheme).min_w_0().truncate())
                    .child(m3::caption(track.timecode(time), scheme).flex_none()),
            )
            .child(lane)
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

/// A clip on the overview. Clicking it during setup includes or skips it.
fn strip_clip(
    track: &Track,
    clip: &Clip,
    index: usize,
    picking: bool,
    scheme: &ColorScheme,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let left = track.fraction(clip.start);
    let width = (track.fraction(clip.end) - left).max(0.0);
    let pictures = clip.pictures(STRIP_HEIGHT, scheme, cx);
    let tag: SharedString = if clip.selected {
        clip.name.clone()
    } else {
        "Skipped".into()
    };
    let block = div()
        .id(("cleanup-strip", index))
        .absolute()
        .top_0()
        .bottom_0()
        .left(gpui::relative(left))
        .w(gpui::relative(width))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .right(px(2.0))
                .overflow_hidden()
                .bg(color(scheme.lane))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(!clip.selected, |pictures| pictures.opacity(SKIPPED_OPACITY))
                        .children(pictures),
                )
                .child(filmstrip::corner_mask(
                    color(scheme.surface_container_low),
                    shape::CORNER_SMALL,
                    true,
                ))
                .child(
                    m3::media_tag(tag, scheme)
                        .absolute()
                        .left(rem(6.0))
                        .top(rem(6.0)),
                ),
        );
    if !picking {
        return block;
    }
    let id = clip.id.clone();
    m3::apply_accessible(
        block
            .debug_selector(move || format!("cleanup-strip-{index}"))
            .cursor_pointer()
            .on_click(cx.listener(move |root, _, _, cx| {
                root.toggle_cleanup_clip(&id);
                root.project
                    .cleanup
                    .clip_scroll
                    .scroll_to_item(index, gpui::ScrollStrategy::Nearest);
                cx.notify();
            })),
        gpui::Role::CheckBox,
        clip.name.clone(),
        true,
        None,
        scheme,
    )
    .aria_toggled(gpui::Toggled::from(clip.selected))
}

/// Suggestions and the playhead over the overview. A click selects the nearest suggestion.
fn review_lane(
    lane: gpui::Stateful<gpui::Div>,
    review: &Review,
    rules: &review::Rules,
    track: &Track,
    now: f64,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let session = &review.session;
    let bands = (0..session.entries.len())
        // The current band draws last, over any neighbour it touches.
        .filter(|&index| review.current != Some(index))
        .chain(
            review
                .current
                .filter(|&index| index < session.entries.len()),
        )
        .filter(|&index| session.fate(index, rules) != Fate::Off)
        .map(|index| {
            let entry = &session.entries[index];
            let left = track.fraction(entry.range.0);
            view::band_shape(
                entry.kind,
                session.fate(index, rules) == Fate::Keep,
                review.current == Some(index),
                scheme,
            )
            .absolute()
            .top_0()
            .bottom_0()
            .left(gpui::relative(left))
            .w(gpui::relative(track.fraction(entry.range.1) - left))
            .min_w(rem(if review.current == Some(index) {
                10.0
            } else {
                6.0
            }))
        });
    let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::clone(&review.lane);
    let painted = Rc::clone(&bounds);
    let duration = track.duration;
    lane.cursor_pointer()
        .child(
            gpui::canvas(move |area, _, _| painted.set(Some(area)), |_, (), _, _| {})
                .absolute()
                .size_full(),
        )
        .children(bands)
        .child(
            div()
                .absolute()
                .top(rem(-4.0))
                .bottom(rem(-4.0))
                .left(gpui::relative(track.fraction(now)))
                .ml(rem(-1.5))
                .w(rem(3.0))
                .rounded(rem(2.0))
                .bg(color(scheme.on_surface)),
        )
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
                let fraction =
                    ((event.position.x - area.origin.x).as_f32() / width).clamp(0.0, 1.0);
                root.select_nearest(f64::from(fraction) * duration, cx);
                cx.notify();
            }),
        )
}

/// A 40px row with a rule's name and its switch.
fn rule_switch(
    id: &'static str,
    label: &'static str,
    checked: bool,
    flip: fn(&mut review::Rules),
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .min_h(rem(40.0))
        .m3_type(typography::LABEL_LARGE)
        .child(label)
        .child(
            Switch::new(id, label, checked)
                .build(scheme, window, cx)
                .debug_selector(move || id.into())
                .on_click(cx.listener(move |root, _, _, cx| {
                    flip(&mut root.project.cleanup.rules);
                    cx.notify();
                })),
        )
}

fn columns(main: gpui::Div, side: gpui::Div) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .gap(rem(14.0))
        .child(main)
        .child(side)
}

fn side(scheme: &ColorScheme, content: gpui::Stateful<gpui::Div>) -> gpui::Div {
    panel(scheme).flex_none().w(rem(SIDE_WIDTH)).child(content)
}

fn scroll_column() -> gpui::Stateful<gpui::Div> {
    div()
        .id("cleanup-rules")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
}

fn side_panel(title: &'static str) -> gpui::Stateful<gpui::Div> {
    scroll_column().gap(rem(20.0)).child(heading(title))
}

pub(in crate::app) fn clip_name(path: &str) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.into(), std::ffi::OsStr::to_string_lossy);
    labels::display_name(&name).to_owned()
}

/// `8.4 s`, or `0:02:10` once seconds stop being readable.
pub(super) fn length(seconds: f64) -> String {
    if seconds < 60.0 {
        labels::format_length(seconds)
    } else {
        clock(seconds, false)
    }
}

pub(in crate::app) fn time_left(seconds: Option<f64>) -> String {
    match seconds {
        None => "Working out the time left".to_owned(),
        Some(seconds) if seconds >= 60.0 => {
            format!("About {:.0} min left", (seconds / 60.0).ceil())
        }
        Some(seconds) => format!("About {:.0} s left", seconds.max(1.0).ceil()),
    }
}

fn changed(scheme: &ColorScheme) -> gpui::Div {
    panel(scheme)
        .flex_1()
        .items_center()
        .justify_center()
        .child(heading("V1 changed since the scan"))
        .child(m3::caption(
            "Scan again to update the suggestions, or go back and undo the change.",
            scheme,
        ))
}

/// Room for the outline of the current suggestion at the transcript's edges.
const PARAGRAPH_INSET: f32 = 6.0;
/// A transcript line, as tall as the marks in it.
const LINE_HEIGHT: f32 = 46.0;

/// The token being spoken at `time`, if the paragraph is playing.
fn heard_token(tokens: &[Token], time: f64) -> Option<usize> {
    /// How long the last word of a paragraph can stay lit.
    const LAST_WORD: f64 = 1.0;
    let starts = |token: &Token| match token {
        Token::Word { time, .. } => Some(*time),
        Token::Mark { .. } => None,
    };
    let index = tokens
        .iter()
        .rposition(|token| starts(token).is_some_and(|start| start <= time))?;
    let next = tokens[index + 1..].iter().find_map(starts);
    let from = starts(&tokens[index])?;
    (time < next.unwrap_or(f64::INFINITY).min(from + LAST_WORD)).then_some(index)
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

/// A paragraph's tokens as pieces. Pauses turned off by the rules drop out.
fn pieces(review: &Review, rules: &review::Rules, tokens: &[Token]) -> Vec<Piece> {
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
                let fate = session.fate(index, rules);
                let current = review.current == Some(index);
                let look = match session.entries[index].kind {
                    Kind::Pause if fate == Fate::Off => continue,
                    Kind::Pause => Look::Pause { fate, current },
                    kind => Look::Mark {
                        fate,
                        unsure: kind == Kind::Unsure,
                        current,
                    },
                };
                Piece {
                    token: position,
                    text: text.clone(),
                    look,
                    target: Target::Select(index),
                }
            }
        };
        out.push(piece);
    }
    out
}

/// Padding on either side of a piece, and the margin outside it.
const fn piece_spacing(look: Look) -> (f32, f32) {
    match look {
        Look::Word => (5.0, 1.0),
        Look::Pause { .. } => (12.0, 4.0),
        Look::Mark { .. } => (10.0, 4.0),
    }
}

/// Draws one piece: a clickable word, a pause's length or a marked word. Kinds differ by
/// pattern, like the bands on V1.
fn piece_element(
    scheme: &ColorScheme,
    piece: &Piece,
    heard: bool,
    id: ElementId,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let target = piece.target;
    let (padding, margin) = piece_spacing(piece.look);
    let corner = rem(shape::CORNER_EXTRA_SMALL);
    let base = div()
        .id(id)
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .whitespace_nowrap()
        .px(rem(padding))
        .when(!matches!(piece.look, Look::Pause { .. }), Styled::h_full)
        .mx(rem(margin))
        .rounded(corner)
        .cursor_pointer()
        .on_click(cx.listener(move |root, _, _, cx| {
            match target {
                Target::Seek(time) => root.seek_cleanup(time, cx),
                Target::Select(index) => root.select_entry(index, cx),
            }
            cx.notify();
        }));
    let muted = color(scheme.on_surface_variant);
    let strong = color(scheme.surface_container_highest);
    let layer = || div().absolute().inset_0().rounded(corner);
    let (fate, current) = match piece.look {
        Look::Word => {
            let hover = color(scheme.surface_container_high);
            return base
                .when(heard, |word| word.bg(strong))
                .hover(move |word| word.bg(hover))
                .child(piece.text.clone());
        }
        Look::Pause { fate, current } | Look::Mark { fate, current, .. } => (fate, current),
    };
    let marked = match (fate, piece.look) {
        (Fate::Keep, _) => base.child(layer().border_2().border_dashed().border_color(muted)),
        (Fate::Off, _) => base,
        (Fate::Remove, Look::Pause { .. }) => base
            .child(layer().bg(gpui::pattern_slash(strong, 2.0, 5.0)))
            .child(layer().border_1().border_color(muted)),
        (Fate::Remove, Look::Mark { unsure: true, .. }) => base
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| view::dots(bounds, muted, window),
                )
                .absolute()
                .inset_0(),
            )
            .child(layer().border_1().border_color(muted)),
        (Fate::Remove, _) => base.bg(strong),
    };
    let struck = fate == Fate::Remove && matches!(piece.look, Look::Mark { unsure: false, .. });
    // GPUI draws strikethroughs past the end of right-to-left words, so draw a bar.
    let text = div()
        .relative()
        .child(piece.text.clone())
        .when(struck, |text| {
            text.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(gpui::relative(0.52))
                    .h(rem(2.0))
                    .bg(color(scheme.on_surface)),
            )
        });
    marked
        .when(matches!(piece.look, Look::Pause { .. }), |pause| {
            pause.py(rem(7.0)).m3_type(typography::LABEL_MEDIUM)
        })
        .child(text)
        .when(current, |element| {
            element.child(
                div()
                    .absolute()
                    .inset(rem(-5.0))
                    .rounded(rem(8.0))
                    .border(rem(3.0))
                    .border_color(color(scheme.on_surface)),
            )
        })
}

/// Breaks pieces into lines no wider than `width`, given each piece's width and a space's.
/// A piece wider than the line gets a line of its own.
pub(in crate::app) fn break_lines(widths: &[f32], space: f32, width: f32) -> Vec<Range<usize>> {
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
    .inset_0()
}

/// GPUI shapes each clickable word separately. Resolve their visual order
/// together so an English phrase inside Persian keeps its left-to-right order.
/// Pauses belong to the timeline, independent of the digits inside them.
fn visual_order(line: &[Piece], rtl: bool) -> Vec<usize> {
    let words = line.iter().map(|piece| match piece.look {
        Look::Pause { .. } if rtl => "\u{200f}",
        Look::Pause { .. } => "\u{200e}",
        _ => piece.text.as_str(),
    });
    word_order(words, rtl)
}

/// The visual order of words that are shaped one by one, first the leftmost.
pub(in crate::app) fn word_order<'a>(
    words: impl IntoIterator<Item = &'a str>,
    rtl: bool,
) -> Vec<usize> {
    use unicode_bidi::{Level, ParagraphBidiInfo};

    let mut text = String::new();
    let mut positions = Vec::new();
    for word in words {
        positions.push(text.len());
        text.push_str(word);
        text.push(' ');
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = ParagraphBidiInfo::new(&text, Some(base));
    let levels: Vec<_> = positions.iter().map(|&i| bidi.levels[i]).collect();
    ParagraphBidiInfo::reorder_visual(&levels)
}

/// One paragraph as rows of words and marks, right to left for Persian: click a mark to
/// review it, or a word to seek to it.
#[expect(
    clippy::too_many_arguments,
    reason = "Laying a paragraph out needs its review, its width and what is playing."
)]
fn paragraph_text(
    scheme: &ColorScheme,
    review: &Review,
    rules: &review::Rules,
    paragraph_index: usize,
    width: Pixels,
    heard: Option<usize>,
    window: &Window,
    cx: &Context<ScissorsRoot>,
) -> gpui::Div {
    let paragraph = &review.session.paragraphs[paragraph_index];
    let pieces = pieces(review, rules, &paragraph.tokens);
    let rem_size = window.rem_size();
    let measure = |piece: &Piece| -> f32 {
        let style = match piece.look {
            Look::Pause { .. } => typography::LABEL_MEDIUM,
            _ => typography::TRANSCRIPT,
        };
        let mut font = gpui::font(typography::TYPEFACE);
        font.weight = style.weight;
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
        let (padding, margin) = piece_spacing(piece.look);
        f32::from(line.width + rem(2.0 * (padding + margin)).to_pixels(rem_size))
    };
    let widths: Vec<f32> = pieces.iter().map(measure).collect();
    // Before the first paint the width is unknown: keep each paragraph on one line.
    let limit = if width > px(0.0) {
        f32::from(width) - 2.0
    } else {
        f32::INFINITY
    };
    let mut block = div()
        .flex()
        .flex_col()
        .m3_type(typography::TRANSCRIPT)
        .text_color(color(scheme.on_surface));
    for range in break_lines(&widths, 0.0, limit) {
        let row = div()
            .w_full()
            .flex()
            .items_center()
            .h(rem(LINE_HEIGHT))
            .when(paragraph.rtl, Styled::justify_end);
        let line = &pieces[range];
        block = block.child(
            row.children(visual_order(line, paragraph.rtl).into_iter().map(|index| {
                let piece = &line[index];
                let id = ("cleanup-token", (paragraph_index << 16) | piece.token);
                piece_element(scheme, piece, heard == Some(piece.token), id.into(), cx)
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

    #[test]
    fn the_spoken_word_stays_lit_until_the_next_one() {
        let word = |time: f64| Token::Word {
            text: "word".into(),
            time,
        };
        let tokens = [
            word(1.0),
            Token::Mark {
                entry: 0,
                text: "1.2 s".into(),
            },
            word(1.5),
        ];
        assert_eq!(heard_token(&tokens, 0.5), None);
        assert_eq!(heard_token(&tokens, 1.2), Some(0));
        assert_eq!(heard_token(&tokens, 1.6), Some(2));
        assert_eq!(heard_token(&tokens, 9.0), None);
    }

    #[test]
    fn setup_says_what_a_scan_still_needs() {
        let mut rules = review::Rules::default();
        assert_eq!(setup_note(1, &rules, true), None);
        assert!(setup_note(0, &rules, true).is_some());
        rules.pauses = false;
        assert_eq!(setup_note(1, &rules, true), None);
        assert!(setup_note(1, &rules, false).is_some());
        rules.fillers = false;
        assert!(setup_note(1, &rules, true).is_some());
    }

    #[test]
    fn time_left_rounds_up_to_whole_units() {
        assert_eq!(time_left(None), "Working out the time left");
        assert_eq!(time_left(Some(26.2)), "About 27 s left");
        assert_eq!(time_left(Some(61.0)), "About 2 min left");
    }
}

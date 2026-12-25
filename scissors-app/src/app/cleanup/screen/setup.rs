//! Choosing clips and what to find in them.
use super::*;
use run::Models;

const COLUMNS: usize = 3;

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    columns()
        .child(clips(root, shown, ui))
        .child(rules(root, ui))
}

fn clips(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let audible = shown.clips.iter().filter(|clip| clip.sound).count();
    let chosen: Vec<_> = shown.clips.iter().filter(|clip| clip.chosen).collect();
    let summary = format!(
        "{} of {} selected, {}",
        count(chosen.len()),
        count(audible),
        length(chosen.iter().map(|clip| clip.end - clip.start).sum())
    );
    let picked = !root.timeline_cleanup_selection().is_empty();
    let selection = Button::new(
        "cleanup-timeline-selection",
        "Use timeline selection",
        ButtonVariant::Tonal,
    );
    let selection = ui.press(
        selection,
        "cleanup-timeline-selection",
        picked,
        |root, _, _| {
            root.project.cleanup.selection = Some(root.timeline_cleanup_selection());
        },
    );
    let all = Button::new("cleanup-all", "Select all", ButtonVariant::Tonal);
    let all = ui.press(all, "cleanup-all", chosen.len() < audible, |root, _, _| {
        root.project.cleanup.selection = None;
    });
    let none = Button::new("cleanup-none", "Clear all", ButtonVariant::Tonal);
    let none = ui.press(none, "cleanup-none", !chosen.is_empty(), |root, _, _| {
        root.project.cleanup.selection = Some(HashSet::new());
    });
    let mut cards: Vec<_> = shown
        .clips
        .iter()
        .enumerate()
        .map(|(index, clip)| card(index, clip, shown, ui).into_any_element())
        .collect();
    while !cards.len().is_multiple_of(COLUMNS) {
        // Padded like a card, so every column is as wide as the others.
        let empty = div().flex_1().flex_basis(rem(0.0)).px(rem(10.0));
        cards.push(empty.into_any_element());
    }
    let mut rows = Vec::new();
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        rows.push(
            div()
                .flex()
                .flex_none()
                .gap(rem(10.0))
                .children(cards.by_ref().take(COLUMNS)),
        );
    }
    let status = status(root, ui);
    let details = (root.project.cleanup.details && !needs_model(root)).then(|| device(root, ui));
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(heading("Which clips on V1?"))
                        .child(m3::caption(summary, &scheme)),
                )
                .child(selection)
                .child(all)
                .child(none),
        )
        .child(scroll("cleanup-clips").gap(rem(10.0)).children(rows))
        .child(status)
        .children(details)
}

/// A clip's card. The whole card checks or unchecks it.
#[expect(
    clippy::too_many_lines,
    reason = "The card shows one clip, its picture and whether it is included."
)]
fn card(index: usize, clip: &Clip, shown: &Shown, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let ground = if clip.sound {
        scheme.surface_container
    } else {
        scheme.surface_container_low
    };
    let picture = if clip.image {
        Some(
            gpui::img(std::path::PathBuf::from(&clip.path))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(gpui::ObjectFit::Cover)
                .into_any_element(),
        )
    } else {
        ui.picture(
            &shown.layout,
            (clip.end - clip.start).mul_add(0.4, clip.start),
        )
    };
    let note = if clip.sound {
        format!("Starts at {}", shown.timecode(clip.start))
    } else {
        "No sound, skipped".to_owned()
    };
    let check = clip.sound.then(|| {
        div()
            .absolute()
            .left(rem(8.0))
            .top(rem(8.0))
            .rounded(rem(shape::CORNER_SLIM))
            .bg(color(scheme.surface_container))
            .p(rem(4.0))
            .child(m3::checkbox_mark(clip.chosen, true, &scheme))
    });
    let (id, enabled, chosen) = (clip.id.clone(), clip.sound, clip.chosen);
    let hover = scheme.surface_container_high;
    let selector = format!("cleanup-clip-{index}");
    let card = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_1()
        .flex_basis(rem(0.0))
        .min_w_0()
        .flex()
        .flex_col()
        .gap(rem(10.0))
        .p(rem(10.0))
        .pb(rem(12.0))
        .rounded(rem(shape::CORNER_SMALL))
        .when(enabled, |card| {
            card.bg(color(ground))
                .hover(move |card| card.bg(color(hover)))
                .cursor_pointer()
        })
        .child(
            div()
                .relative()
                .w_full()
                .aspect_ratio(16.0 / 9.0)
                .overflow_hidden()
                .bg(color(scheme.lane))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(!chosen, |picture| picture.opacity(0.35))
                        .children(picture),
                )
                .child(filmstrip::corner_mask(
                    color(ground),
                    shape::CORNER_SLIM,
                    true,
                ))
                .children(check)
                .child(
                    m3::media_tag(length(clip.end - clip.start), &scheme)
                        .absolute()
                        .right(rem(8.0))
                        .top(rem(8.0)),
                ),
        )
        .child(
            div()
                .min_w_0()
                .px(rem(4.0))
                .when(!enabled, |text| {
                    text.text_color(color(scheme.on_surface_variant))
                })
                .child(
                    div()
                        .truncate()
                        .m3_type(typography::TITLE_MEDIUM)
                        .child(clip.name.clone()),
                )
                .child(m3::caption(note.clone(), &scheme).truncate()),
        )
        .on_click(ui.listen(move |root, _, _| {
            if enabled {
                root.toggle_cleanup_clip(&id);
            }
        }));
    m3::apply_accessible(
        card,
        gpui::Role::CheckBox,
        format!("{}, {note}", clip.name),
        enabled,
        None,
        &scheme,
    )
    .aria_toggled(gpui::Toggled::from(chosen))
}

/// Whether the scan as it is set up can't run without a download.
fn needs_model(root: &ScissorsRoot) -> bool {
    let cleanup = &root.project.cleanup;
    cleanup.rules.fillers && cleanup.models.here() == Some(false)
}

/// Whether this computer is ready to scan, and the way out when it isn't.
fn status(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let cleanup = &root.project.cleanup;
    let row = div().flex().flex_none().items_center().gap(rem(12.0));
    if let Models::Downloading(progress) = &cleanup.models
        && cleanup.rules.fillers
    {
        let done = *progress.lock().unwrap();
        let cancel = ui.button(
            "cleanup-download-cancel",
            "Cancel",
            ButtonVariant::Tonal,
            |root, _, _| root.cancel_cleanup_download(),
        );
        return row
            .gap(rem(16.0))
            .child(
                div()
                    .flex_none()
                    .w(rem(190.0))
                    .child(format!("Downloading, {}%", progress_percent(done))),
            )
            .child(div().flex_1().child(
                m3::LinearProgress::new("cleanup-download", "Download", done).build(&scheme),
            ))
            .child(cancel);
    }
    if needs_model(root) {
        return row.child(missing(root, ui).flex_1());
    }
    let details = ui.button(
        "cleanup-details",
        if cleanup.details {
            "Hide details"
        } else {
            "Details"
        },
        ButtonVariant::Text,
        |root, _, _| {
            let details = &mut root.project.cleanup.details;
            *details = !*details;
        },
    );
    row.child(
        div()
            .flex_none()
            .size(rem(10.0))
            .rounded(rem(shape::CORNER_FULL))
            .bg(color(scheme.on_surface)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .gap(rem(4.0))
            .child(
                div()
                    .flex_none()
                    .m3_type(typography::TITLE_SMALL)
                    .child("Runs on this computer."),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(color(scheme.on_surface_variant))
                    .child(if !cleanup.rules.fillers {
                        "Finding pauses alone needs no speech model."
                    } else if cleanup.models.here() == Some(true) {
                        "Ready. You can keep editing while it scans."
                    } else {
                        "Looking for the speech model."
                    }),
            ),
    )
    .child(details)
}

fn missing(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let idle = !matches!(root.project.cleanup.models, Models::Checking(_));
    let download = Button::new(
        "cleanup-download-model",
        "Download the model",
        ButtonVariant::Filled,
    );
    let download = ui.press(download, "cleanup-download-model", idle, |root, _, cx| {
        root.download_cleanup_model(cx);
    });
    let again = Button::new("cleanup-check", "Check again", ButtonVariant::Tonal);
    let ground = color(ui.scheme.surface_container_highest);
    let again = ui
        .press(again, "cleanup-check", idle, |root, _, cx| {
            root.check_cleanup_models(true, cx);
        })
        .bg(ground);
    let pauses = ui
        .button(
            "cleanup-only-pauses",
            "Only find pauses",
            ButtonVariant::Tonal,
            |root, _, _| {
                let rules = &mut root.project.cleanup.rules;
                rules.pauses = true;
                rules.fillers = false;
            },
        )
        .bg(ground);
    m3::Notice::new(
        "cleanup-missing",
        "Scissors needs it to find words. Pauses work without it. It downloads once, only when you start it.",
    )
    .title("The speech model is not on this computer")
    .action(download)
    .action(again)
    .action(pauses)
    .build(&ui.scheme)
}

/// What the speech model runs on.
fn device(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let options = vec![
        ("Processor".to_owned(), false),
        ("NVIDIA GPU".to_owned(), true),
    ];
    let control = ui.even_segments(
        "cleanup-device",
        "Run the speech model on",
        options,
        Some(usize::from(root.project.cleanup_gpu)),
        |root, graphics, cx| root.set_cleanup_device(graphics, cx),
    );
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rem(24.0))
        .child(
            div()
                .flex_1()
                .text_color(color(ui.scheme.on_surface_variant))
                .child("Run the speech model on"),
        )
        .child(div().flex_none().w(rem(260.0)).child(control))
}

fn rules(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let rules = root.project.cleanup.rules.clone();
    let pauses = rule_switch(
        "cleanup-pauses",
        "Pauses",
        rules.pauses,
        |rules| &mut rules.pauses,
        ui,
    );
    let limits = rules.pauses.then(|| threshold(root, ui));
    let fillers = rule_switch(
        "cleanup-fillers",
        "Filler words",
        rules.fillers,
        |rules| &mut rules.fillers,
        ui,
    );
    let words = rules.fillers.then(|| words(root, ui));
    pane(&scheme)
        .flex_none()
        .w(rem(440.0))
        .child(heading("What should it find?").flex_none())
        .child(
            scroll("cleanup-rules")
                .gap(rem(24.0))
                .child(
                    column()
                        .flex_none()
                        .gap(rem(8.0))
                        .child(pauses)
                        .children(limits.map(|limits| {
                            column()
                                .gap(rem(8.0))
                                .child(m3::caption("Longer than", &scheme))
                                .child(limits)
                        })),
                )
                .child(
                    column()
                        .flex_none()
                        .gap(rem(8.0))
                        .child(fillers)
                        .children(words),
                ),
        )
}

/// The user's list of words, and the field that adds to it.
fn words(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let list = model::phrases(&root.persian_fillers);
    let empty = list.is_empty();
    let chips: Vec<_> = list
        .into_iter()
        .enumerate()
        .map(|(index, word)| {
            let id = format!("cleanup-word-{index}");
            let label = format!("Remove {word} from the list");
            m3::Chip::new(id.clone(), capitalized(&word))
                .on_remove(
                    label,
                    ui.listen(move |root, _, _| root.remove_filler_word(&word)),
                )
                .build(&scheme, ui.window, ui.cx)
                .debug_selector(move || id)
        })
        .collect();
    let field = word_field(root, ui);
    column()
        .gap(rem(8.0))
        .when(!empty, |words| {
            words.child(div().flex().flex_wrap().gap(rem(6.0)).children(chips))
        })
        .child(field)
        .when(empty, |words| {
            words.child(m3::caption(
                "The list is empty, so no words will be found.",
                &scheme,
            ))
        })
        .child(m3::caption(
            "This list is saved on this computer for your next scan.",
            &scheme,
        ))
}

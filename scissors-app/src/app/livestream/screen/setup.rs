//! Choosing recordings, a goal and the terms to listen for.
use super::*;

/// What the header says before a scan.
pub(super) fn note(root: &ScissorsRoot) -> Option<String> {
    if let Some(why) = root.livestream_blocked() {
        return Some(why.to_owned());
    }
    let sections = root.project.livestream.edit()?.sections.len();
    (sections > 0).then(|| {
        format!(
            "Starting replaces the saved review of {}",
            many(sections, "section", "sections")
        )
    })
}

pub(super) fn screen(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    columns()
        .child(recordings(root, ui))
        .child(listening(root, ui))
}

fn recordings(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let track = root.livestream_track();
    let skipped = &root.project.livestream.skipped_clips;
    let chosen = root.livestream_recordings();
    let summary = format!(
        "{}, {}",
        many(chosen.len(), "recording", "recordings"),
        length(Layout::new(chosen).duration)
    );
    let mut cards: Vec<_> = track
        .iter()
        .enumerate()
        .map(|(index, clip)| {
            recording(
                index,
                clip,
                clip.stream.is_some() && !skipped.contains(&clip.id),
                ui,
            )
        })
        .collect();
    if cards.len() % 2 == 1 {
        cards.push(div().id("livestream-recording-none").flex_1());
    }
    let mut rows = Vec::new();
    let mut cards = cards.into_iter();
    while let Some(first) = cards.next() {
        rows.push(
            div()
                .flex()
                .flex_none()
                .gap(rem(10.0))
                .child(first)
                .children(cards.next()),
        );
    }
    let goals = GOALS
        .iter()
        .enumerate()
        .map(|(index, (name, _))| ((*name).to_owned(), index))
        .collect();
    let goal = root.project.livestream.goal.unwrap_or(DEFAULT_GOAL);
    let goal = ui.even_segments(
        "livestream-goal",
        "Goal",
        goals,
        Some(goal),
        |root, goal, _| root.project.livestream.goal = Some(goal),
    );
    let details = root
        .project
        .livestream
        .details
        .then(|| details(root, &scheme));
    let status = status(root, ui);
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex_none()
                .child(heading("Which recordings?"))
                .child(m3::caption(summary, &scheme)),
        )
        .child(
            scroll("livestream-recordings")
                .gap(rem(10.0))
                .children(rows)
                .child(
                    column()
                        .flex_none()
                        .gap(rem(8.0))
                        .mt(rem(18.0))
                        .max_w(rem(640.0))
                        .child(heading("How long should the video be?"))
                        .child(goal)
                        .child(m3::caption(
                            "The goal only shows how far you are. It never makes a cut for you.",
                            &scheme,
                        )),
                ),
        )
        .child(status)
        .children(details)
}

/// A recording's card. The whole card checks or unchecks it.
#[expect(
    clippy::too_many_lines,
    reason = "The card shows one recording, its picture and whether it is included."
)]
fn recording(
    index: usize,
    clip: &MainClip,
    chosen: bool,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let layout = Layout::new(vec![clip.clone()]);
    let picture = ui.picture(&layout, layout.duration * 0.4);
    let path = std::path::Path::new(&clip.path);
    let name = path.file_stem().map_or_else(
        || clip.path.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    let kind = path
        .extension()
        .map(|kind| format!("{}, ", kind.to_string_lossy().to_uppercase()))
        .unwrap_or_default();
    let starts = clock(Duration::from_millis(clip.offset).as_secs_f64());
    let note = if clip.stream.is_some() {
        format!("{kind}starts at {starts}")
    } else {
        format!("{kind}starts at {starts}. No sound, so nothing to find")
    };
    let id = clip.id.clone();
    let selector = format!("livestream-recording-{index}");
    let hover = scheme.surface_container_high;
    let enabled = clip.stream.is_some();
    let check = div()
        .absolute()
        .left(rem(8.0))
        .top(rem(8.0))
        .rounded(rem(shape::CORNER_SLIM))
        .bg(color(scheme.surface_container))
        .p(rem(4.0))
        .child(m3::checkbox_mark(chosen, enabled, &scheme));
    let card = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(rem(10.0))
        .p(rem(10.0))
        .pb(rem(12.0))
        .rounded(rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
        .when(enabled, |card| {
            card.hover(move |card| card.bg(color(hover)))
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
                    color(scheme.surface_container),
                    shape::CORNER_SLIM,
                    true,
                ))
                .child(check)
                .child(
                    m3::media_tag(length(layout.duration), &scheme)
                        .absolute()
                        .right(rem(8.0))
                        .top(rem(8.0)),
                ),
        )
        .child(
            div()
                .min_w_0()
                .px(rem(4.0))
                .child(
                    div()
                        .truncate()
                        .m3_type(typography::TITLE_MEDIUM)
                        .child(name.clone()),
                )
                .child(m3::caption(note.clone(), &scheme).truncate()),
        )
        .on_click(ui.listen(move |root, _, _| {
            if !enabled {
                return;
            }
            let skipped = &mut root.project.livestream.skipped_clips;
            if !skipped.remove(&id) {
                skipped.insert(id.clone());
            }
        }));
    m3::apply_accessible(
        card,
        gpui::Role::CheckBox,
        format!("{name}, {note}"),
        enabled,
        None,
        &scheme,
    )
    .aria_toggled(gpui::Toggled::from(chosen))
}

/// Whether this computer is ready to scan, and the way out when it isn't.
fn status(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let livestream = &root.project.livestream;
    let row = div().flex().flex_none().items_center().gap(rem(12.0));
    let lacks = match &livestream.models {
        Models::Downloading(progress, _) => {
            let done = *progress.lock().unwrap();
            let cancel = ui.button(
                "livestream-download-cancel",
                "Cancel",
                ButtonVariant::Tonal,
                |root, _, _| root.cancel_livestream_download(),
            );
            return row
                .child(
                    div()
                        .flex_none()
                        .w(rem(190.0))
                        .child(format!("Downloading, {:.0}%", (done * 100.0).floor())),
                )
                .child(div().flex_1().child(
                    m3::LinearProgress::new("livestream-download", "Download", done).build(&scheme),
                ))
                .child(cancel);
        }
        models => models.report().and_then(|report| report.lacks),
    };
    if let Some(lacks) = lacks {
        return row.child(missing(root, lacks, ui).flex_1());
    }
    let ready = livestream.models.report().is_some();
    let details = ui.button(
        "livestream-details",
        if livestream.details {
            "Hide details"
        } else {
            "Details"
        },
        ButtonVariant::Text,
        |root, _, _| {
            let details = &mut root.project.livestream.details;
            *details = !*details;
        },
    );
    row.child(
        div()
            .flex_none()
            .size(rem(10.0))
            .rounded(rem(shape::CORNER_FULL))
            .map(|dot| {
                if ready {
                    dot.bg(color(scheme.on_surface))
                } else {
                    dot.border(rem(1.5))
                        .border_color(color(scheme.on_surface_variant))
                }
            }),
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
                    .child(if ready {
                        "Ready. You can keep editing while it scans."
                    } else {
                        "Checking that everything is here."
                    }),
            ),
    )
    .child(details)
}

fn missing(root: &ScissorsRoot, lacks: machine::Lacks, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let checking = matches!(root.project.livestream.models, Models::Checking(_));
    let mut notice =
        m3::Notice::new("livestream-missing", missing_text(root, lacks)).title(lacks.title());
    if lacks != machine::Lacks::Service {
        let button = Button::new(
            "livestream-download-model",
            "Download the model",
            ButtonVariant::Filled,
        );
        notice = notice.action(ui.press(
            button,
            "livestream-download-model",
            !checking,
            |root, _, cx| root.download_livestream_model(cx),
        ));
    }
    let again = Button::new("livestream-check", "Check again", ButtonVariant::Tonal);
    let again = ui.press(again, "livestream-check", !checking, |root, _, cx| {
        root.check_livestream_models(true, cx);
    });
    let setup = matches!(root.project.cleanup.stage, cleanup::Stage::Setup);
    let mut notice = notice.action(again);
    if setup || matches!(root.project.cleanup.stage, cleanup::Stage::Reviewing(_)) {
        let pauses = ui.button(
            "livestream-only-pauses",
            if setup {
                "Only remove pauses"
            } else {
                "Open speech cleanup"
            },
            ButtonVariant::Tonal,
            move |root, _, cx| {
                let selection = root
                    .livestream_recordings()
                    .into_iter()
                    .map(|clip| clip.id)
                    .collect();
                root.close_livestream(cx);
                root.open_cleanup(cx);
                if setup && matches!(root.project.cleanup.stage, cleanup::Stage::Setup) {
                    let cleanup = &mut root.project.cleanup;
                    cleanup.selection = Some(selection);
                    cleanup.rules.pauses = true;
                    cleanup.rules.fillers = false;
                }
            },
        );
        notice = notice.action(pauses);
    }
    notice.build(&scheme)
}

/// What is missing, naming the language model so it can also be pulled by hand.
fn missing_text(root: &ScissorsRoot, lacks: machine::Lacks) -> String {
    let model = root
        .project
        .livestream
        .models
        .report()
        .filter(|_| lacks == machine::Lacks::Language)
        .map(|report| report.machine.language_model());
    model.map_or_else(
        || lacks.text().to_owned(),
        |model| format!("{} In Ollama it is called {model}.", lacks.text()),
    )
}

fn details(root: &ScissorsRoot, scheme: &ColorScheme) -> gpui::Div {
    let report = root.project.livestream.models.report();
    let lacks = report.and_then(|report| report.lacks);
    let installed = |missing: bool| match report {
        None => "Checking",
        Some(_) if missing => "Missing",
        Some(_) => "Installed",
    };
    let language = report.map_or_else(
        || "Checking".to_owned(),
        |report| {
            let model = report.machine.language_model();
            match lacks {
                Some(machine::Lacks::Language) => format!("{model}, missing"),
                Some(_) => model,
                None => format!("{model}, installed"),
            }
        },
    );
    facts(
        vec![
            (
                "Speech model".into(),
                installed(lacks == Some(machine::Lacks::Speech)).into(),
            ),
            ("Language model".into(), language),
            (
                "Runs on".into(),
                report
                    .map_or("Checking", |report| report.machine.runs_on())
                    .into(),
            ),
            ("Recordings".into(), "Never leave this computer".into()),
        ],
        scheme,
    )
}

fn listening(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let own = root.project.livestream.terms.clone();
    let saved = root.technical_terms.clone();
    let own = chips(root, own, false, ui);
    let saved = chips(root, saved, true, ui);
    let any_saved = saved.is_some();
    let field = term_field(root, ui);
    pane(&scheme)
        .flex_none()
        .w(rem(440.0))
        .child(heading("Words to listen for").flex_none())
        .child(
            scroll("livestream-terms")
                .gap(rem(22.0))
                .child(
                    div()
                        .flex()
                        .flex_none()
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
                                .child("Persian with English terms"),
                        ),
                )
                .child(
                    column()
                        .flex_none()
                        .gap(rem(8.0))
                        .child(m3::section_heading("For this project", &scheme))
                        .children(own)
                        .child(field)
                        .child(m3::caption(
                            "Scissors spells these exactly this way in the transcript.",
                            &scheme,
                        )),
                )
                .when(any_saved, |list| {
                    list.child(
                        column()
                            .flex_none()
                            .gap(rem(8.0))
                            .child(m3::section_heading("Saved from other recordings", &scheme))
                            .children(saved)
                            .child(m3::caption("Click a word to skip it this time.", &scheme)),
                    )
                }),
        )
}

/// Terms as chips. Clicking one skips it this time; its button takes it off the list.
fn chips(root: &ScissorsRoot, terms: Vec<String>, saved: bool, ui: &mut Ui) -> Option<gpui::Div> {
    let group = if saved { "saved" } else { "own" };
    let chips: Vec<_> = terms
        .into_iter()
        .enumerate()
        .map(|(index, term)| {
            let on = !root.project.livestream.skipped_terms.contains(&term);
            let removed = term.clone();
            let id = format!("livestream-{group}-{index}");
            m3::Chip::new(id.clone(), term.clone())
                .selected(on)
                .on_remove(
                    format!("Remove {term}"),
                    ui.listen(move |root, _, _| root.remove_livestream_term(&removed, saved)),
                )
                .build(&ui.scheme, ui.window, ui.cx)
                .debug_selector(move || id)
                .when(!on, gpui::Styled::line_through)
                .on_click(ui.listen(move |root, _, _| root.toggle_livestream_term(&term)))
        })
        .collect();
    (!chips.is_empty()).then(|| div().flex().flex_wrap().gap(rem(6.0)).children(chips))
}

fn term_field(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let kind = LivestreamField::Term;
    let value = root.project.livestream.term_draft.clone();
    let field = field(
        root,
        kind,
        "livestream-term",
        "Name of a library, hook or file",
        ui,
    );
    let add = Button::new("livestream-add-term", "Add", ButtonVariant::Tonal);
    let add = ui.press(
        add,
        "livestream-add-term",
        !value.trim().is_empty(),
        move |root, _, cx| root.commit_livestream_draft(kind, cx),
    );
    div()
        .flex()
        .gap(rem(CONTROL_GAP))
        .child(div().flex_1().min_w_0().child(field))
        .child(add)
}

/// A text field of this editor.
pub(super) fn field(
    root: &mut ScissorsRoot,
    field: LivestreamField,
    id: &'static str,
    placeholder: &'static str,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let kind = ScissorsTextInputKind::Livestream(field);
    let focus = root.ensure_text_input_focus(kind, ui.cx);
    let value = root.livestream_draft(field).to_owned();
    let focused = focus.is_focused(ui.window);
    let colors = m3::text_field_colors(focused, false, &ui.scheme);
    let input = input::m3_text_input(
        input::ScissorsTextInputSpec {
            id,
            value: &value,
            placeholder,
            disabled: root.is_processing,
            focus: Some(&focus),
            kind,
        },
        input::ScissorsTextInputColors {
            text: colors.input,
            placeholder: colors.affix,
            caret: colors.caret,
            selection: colors.selection,
        },
        ui.cx,
    )
    .debug_selector(move || id.into());
    m3::TextField::new(format!("{id}-field"), kind.accessibility_label())
        .hide_label()
        .input(input)
        .focused(focused)
        .build(&ui.scheme, ui.window, ui.cx)
}

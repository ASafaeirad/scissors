//! Checking the words the scan was not sure of.
use super::*;

const SIZES: [(&str, f32); 3] = [("100%", 1.0), ("125%", 1.25), ("150%", 1.5)];
const SENTENCE: f32 = 30.0;

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let current = root
        .project
        .livestream
        .place
        .term
        .and_then(|id| shown.edit.terms.iter().position(|term| term.id == id));
    let list = list(shown, current, ui);
    let Some(index) = current else {
        let scheme = ui.scheme;
        return columns().child(list).child(
            pane(&scheme)
                .flex_1()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .m3_type(typography::HEADLINE_MEDIUM)
                        .child("Every word was clear"),
                )
                .child(m3::caption(
                    "Words the scan is not sure of show up here.",
                    &scheme,
                )),
        );
    };
    let word = word(root, shown, index, ui);
    let reason = reason(root, shown, index, ui);
    columns().child(list).child(word).child(reason)
}

fn list(shown: &Shown, current: Option<usize>, ui: &Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let left = shown.edit.words_left();
    let note = if left > 0 {
        format!("{} a check", many(left, "word needs", "words need"))
    } else {
        "All words are checked".to_owned()
    };
    let rows = shown.edit.terms.iter().enumerate().map(|(index, term)| {
        let selected = current == Some(index);
        let state = match term.answer {
            None => "To check",
            Some(Answer::Use | Answer::Edit(_)) => "Corrected",
            Some(Answer::Keep) => "Left as heard",
            Some(Answer::Later) => "Saved for later",
        };
        let mark = match term.answer {
            None => mark(State::Open, selected, &scheme),
            Some(Answer::Use | Answer::Edit(_)) => solid_mark(selected, &scheme),
            Some(Answer::Keep) => mark(State::Keep, selected, &scheme),
            Some(Answer::Later) => mark(State::Later, selected, &scheme),
        };
        let id = term.id;
        ui.row(
            format!("livestream-word-{index}"),
            format!("{}, {state}", term.name()),
            selected,
            move |root, _, cx| root.select_livestream_term(id, cx),
        )
        .gap(rem(12.0))
        .min_h(rem(54.0))
        .px(rem(10.0))
        .py(rem(6.0))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .m3_type(typography::LABEL_LARGE)
                        .child(term.name().to_owned()),
                )
                .child(sub(
                    format!("{}, {state}", clock(term_time(&shown.edit, term))),
                    selected,
                    &scheme,
                )),
        )
    });
    pane(&scheme)
        .flex_none()
        .w(rem(260.0))
        .child(
            div()
                .flex_none()
                .child(heading("Words to check"))
                .child(m3::caption(note, &scheme)),
        )
        .child(
            scroll("livestream-words")
                .gap(rem(CONTROL_GAP))
                .children(rows),
        )
        .child(m3::caption(
            "Fixing a word changes the transcript only. The recorded sound stays as it is.",
            &scheme,
        ))
}

/// The line a word is in, with the word as heard or as suggested.
fn sentence(shown: &Shown, term: &Term, spelling: Option<&str>, lit: bool) -> Vec<Piece> {
    let edit = &shown.edit;
    let Some(line) = line_of(edit, term) else {
        return Vec::new();
    };
    let (from, to) = edit.lines[line].words;
    let (start, end) = term.spans[0];
    let mut pieces = Vec::new();
    let mut index = from;
    while index < to {
        // Corrections of other words show, so only this one is in question.
        let fix = edit.fixes.iter().find(|fix| fix.span.0 == index);
        let other = edit
            .terms
            .iter()
            .filter(|other| other.id != term.id)
            .find_map(|other| {
                let span = other.spans.iter().find(|span| span.0 == index)?;
                Some((span.1, other.spelling()?.to_owned()))
            })
            .or_else(|| fix.map(|fix| (fix.span.1, fix.text.clone())));
        let (next, text, look) = if index == start {
            let heard = model::spoken(&edit.words, (start, end), &[]);
            spelling.map_or((end, heard, Look::Hot), |text| {
                (end, text.to_owned(), Look::Term)
            })
        } else if let Some((next, text)) = other {
            (next, text, Look::Plain)
        } else {
            let text = edit.words[index].text.trim().to_owned();
            (index + 1, text, Look::Plain)
        };
        let next = next.max(index + 1);
        let ends = edit.words[next.min(edit.words.len()) - 1].end;
        pieces.push(Piece {
            text,
            look,
            now: lit && shown.time >= edit.words[index].start && shown.time < ends + 0.1,
        });
        index = next;
    }
    pieces
}

#[expect(
    clippy::too_many_lines,
    reason = "The pane lays out one word: as heard, as suggested, and what to do about it."
)]
fn word(root: &mut ScissorsRoot, shown: &Shown, index: usize, ui: &mut Ui) -> gpui::Div {
    /// The panes beside this one, the gaps and every padding.
    const TAKEN: f32 = 260.0 + 380.0 + 2.0 * GAP + 2.0 * PANE_PADDING + 2.0 * 22.0;
    let scheme = ui.scheme;
    let term = &shown.edit.terms[index];
    let livestream = &root.project.livestream;
    let typed = livestream.spelling.clone();
    let size = livestream.text_size.min(SIZES.len() - 1);
    let settled = term.spelling().map(str::to_owned);
    let suggestion = settled.clone().unwrap_or_else(|| {
        typed.clone().map_or_else(
            || term.suggestion.clone(),
            |typed| {
                if typed.is_empty() {
                    "…".into()
                } else {
                    typed
                }
            },
        )
    });
    let look = Speech {
        width: ui.room(TAKEN),
        size: SENTENCE * SIZES[size].1,
        line: SENTENCE * SIZES[size].1 * 1.9,
        center: true,
    };
    let playing = shown.is_playing(Play::Word);
    let heard = ui.speech(&sentence(shown, term, None, playing), look);
    let fixed = ui.speech(&sentence(shown, term, Some(&suggestion), playing), look);
    let sizes = SIZES
        .iter()
        .enumerate()
        .map(|(index, (name, _))| ((*name).to_owned(), index))
        .collect();
    let sizes = ui.even_segments(
        "livestream-text-size",
        "Text size",
        sizes,
        Some(size),
        |root, size, _| root.project.livestream.text_size = size,
    );
    let listen = ui
        .play(
            "livestream-listen",
            "Listen",
            playing,
            ButtonVariant::Tonal,
            |root, _, cx| root.play_livestream_word(cx),
        )
        .bg(color(scheme.surface_container_highest));
    let version = |id: &'static str,
                   name: &'static str,
                   active: bool,
                   rows: Vec<gpui::Div>,
                   listen: Option<gpui::Stateful<gpui::Div>>| {
        div()
            .id(id)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(rem(8.0))
            .px(rem(20.0))
            .py(rem(16.0))
            .rounded(rem(shape::CORNER_SMALL))
            .border_2()
            .border_color(color(if active {
                scheme.primary
            } else {
                scheme.surface_container
            }))
            .bg(color(scheme.surface_container))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(rem(40.0))
                    .m3_type(typography::BODY_SMALL)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(
                        div()
                            .text_color(color(scheme.on_surface_variant))
                            .child(name),
                    )
                    .children(listen),
            )
            .child(
                column()
                    .flex_1()
                    .flex_shrink_0()
                    .justify_center()
                    .children(rows),
            )
    };
    let kept = term.answer == Some(Answer::Keep);
    let controls = if typed.is_some() {
        edit_spelling(root, ui)
    } else {
        let spelling = term.name().to_owned();
        let use_it = Button::new("livestream-use", "Use suggestion", ButtonVariant::Filled);
        let edit = Button::new("livestream-edit", "Edit spelling", ButtonVariant::Tonal);
        let keep =
            Button::new("livestream-heard", "Keep original", ButtonVariant::Tonal).selected(kept);
        let later = Button::new(
            "livestream-word-later",
            "Review later",
            ButtonVariant::Tonal,
        )
        .selected(term.answer == Some(Answer::Later));
        let buttons = [
            ui.press(
                use_it.size(m3::ButtonSize::Medium),
                "livestream-use",
                true,
                |root, _, cx| root.settle_livestream_term(Answer::Use, cx),
            ),
            ui.press(
                edit.size(m3::ButtonSize::Medium),
                "livestream-edit",
                true,
                move |root, window, cx| {
                    root.start_livestream_text(
                        ScissorsTextInputKind::LivestreamSpelling,
                        &spelling,
                        window,
                        cx,
                    );
                },
            ),
            ui.press(
                keep.size(m3::ButtonSize::Medium),
                "livestream-heard",
                true,
                |root, _, cx| root.settle_livestream_term(Answer::Keep, cx),
            ),
            ui.press(
                later.size(m3::ButtonSize::Medium),
                "livestream-word-later",
                true,
                |root, _, cx| root.settle_livestream_term(Answer::Later, cx),
            ),
        ];
        div()
            .flex()
            .flex_none()
            .gap(rem(CONTROL_GAP))
            .children(buttons.map(|button| {
                button
                    .flex_1()
                    .min_w_0()
                    .px(rem(8.0))
                    .m3_type(typography::LABEL_LARGE)
            }))
    };
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(12.0))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .gap(rem(6.0))
                        .m3_type(typography::TITLE_MEDIUM)
                        .child(clock(term_time(&shown.edit, term)))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::NORMAL)
                                .text_color(color(scheme.on_surface_variant))
                                .child(format!("{} of {}", index + 1, shown.edit.terms.len())),
                        ),
                )
                .child(m3::caption("Text size", &scheme))
                .child(div().w(rem(210.0)).child(sizes)),
        )
        .child(version(
            "livestream-version-heard",
            "Heard",
            kept,
            heard,
            Some(listen),
        ))
        .child(version(
            "livestream-version-suggested",
            "Suggested",
            settled.is_some(),
            fixed,
            None,
        ))
        .child(controls)
}

fn edit_spelling(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let kind = ScissorsTextInputKind::LivestreamSpelling;
    let empty = root.livestream_draft(kind).trim().is_empty();
    let field = setup::field(root, kind, "livestream-spelling", "Correct spelling", ui);
    let save = Button::new(
        "livestream-use-spelling",
        "Use this spelling",
        ButtonVariant::Filled,
    )
    .size(m3::ButtonSize::Medium);
    let save = ui.press(
        save,
        "livestream-use-spelling",
        !empty,
        move |root, _, cx| {
            root.commit_livestream_draft(kind, cx);
        },
    );
    let cancel = Button::new("livestream-cancel-spelling", "Cancel", ButtonVariant::Tonal)
        .size(m3::ButtonSize::Medium);
    let cancel = ui.press(
        cancel,
        "livestream-cancel-spelling",
        true,
        move |root, _, _| {
            root.cancel_livestream_draft(kind);
        },
    );
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rem(CONTROL_GAP))
        .child(div().flex_1().min_w_0().child(field.h(rem(48.0))))
        .child(save)
        .child(cancel)
}

fn reason(root: &ScissorsRoot, shown: &Shown, index: usize, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let term = &shown.edit.terms[index];
    let waiting = shown
        .edit
        .cuts
        .iter()
        .filter(|cut| {
            shown
                .edit
                .waits_for(cut)
                .is_some_and(|word| word.id == term.id)
        })
        .count();
    let notice = (waiting > 0).then(|| {
        m3::Notice::new(
            "livestream-word-holds",
            format!(
                "{} until you settle this word.",
                match waiting {
                    1 => "One suggested cut waits".to_owned(),
                    count => format!("{count} suggested cuts wait"),
                }
            ),
        )
        .mark(mark(State::Held, false, &scheme))
        .build(&scheme)
    });
    let places = (term.spans.len() > 1).then(|| {
        m3::caption(
            format!(
                "It was heard {} times. Your answer covers all of them.",
                term.spans.len()
            ),
            &scheme,
        )
    });
    let remember = m3::Checkbox::new(
        "livestream-remember",
        "Remember this word for future recordings",
        root.project.livestream.remember,
    )
    .build(&scheme, ui.window, ui.cx)
    .debug_selector(|| "livestream-remember".into())
    .on_click(ui.listen(|root, _, _| {
        let remember = &mut root.project.livestream.remember;
        *remember = !*remember;
    }));
    pane(&scheme)
        .flex_none()
        .w(rem(380.0))
        .child(
            ui.frame(
                root,
                &shown.layout,
                shown.time,
                scheme.surface_container_low,
            )
            .flex_none()
            .child(corner_tag(clock(shown.time), &scheme)),
        )
        .child(
            div()
                .child(m3::section_heading("Why this suggestion", &scheme))
                .child(div().mt(rem(4.0)).child(term.reason.clone())),
        )
        .children(places)
        .children(notice)
        .child(grow())
        .child(remember)
}

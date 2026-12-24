//! Deciding about one suggestion at a time.
use super::*;

const LEFT: f32 = 280.0;
const RIGHT: f32 = 380.0;
/// Small and large steps of a cut edge's arrow keys, in seconds.
const NUDGE: (f64, f64) = (1.0, 5.0);
/// Lines of the transcript shown on each side of a cut.
const LINES_AROUND: usize = 2;
/// Lines of a long cut shown at once.
const LINES_INSIDE: usize = 60;

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let view = shown.section();
    let finished = root.project.livestream.finished;
    // Whatever moved the section's edges, the suggestion on screen is one of its own.
    let place = root.project.livestream.place.cut;
    let cut = view
        .cuts
        .iter()
        .map(|&index| &shown.edit.cuts[index])
        .find(|cut| Some(cut.id) == place)
        .or_else(|| view.cuts.first().map(|&index| &shown.edit.cuts[index]));
    root.project.livestream.place.cut = cut.map(|cut| cut.id);
    let cut = cut.filter(|_| !finished);
    let queue = queue(root, shown, cut, ui);
    let player = player(root, shown, cut, ui);
    let side = if finished {
        summary(shown, ui)
    } else {
        match cut {
            Some(cut) => why(root, shown, cut, ui),
            None => nothing(ui),
        }
    };
    let top = columns().child(queue).child(player).child(side);
    let timeline = timeline(root, shown, cut, ui);
    column().flex_1().gap(rem(GAP)).child(top).child(timeline)
}

#[expect(
    clippy::too_many_lines,
    reason = "The queue stacks the section's length, its filter and its suggestions."
)]
fn queue(root: &ScissorsRoot, shown: &Shown, current: Option<&Cut>, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let view = shown.section();
    let filter = root.project.livestream.filter;
    let back = ui.button(
        "livestream-all-sections",
        "All sections",
        ButtonVariant::Tonal,
        |root, _, cx| root.livestream_go(Screen::Sections, cx),
    );
    let options = Filter::ALL
        .into_iter()
        .map(|filter| {
            let name = match filter {
                Filter::All => format!("All {}", view.cuts.len()),
                Filter::Open => format!("Open {}", view.open),
                Filter::Later => format!("Later {}", view.later),
            };
            (name, filter)
        })
        .collect();
    let tabs = ui.segments(
        "livestream-queue",
        "Show",
        options,
        Filter::ALL.iter().position(|it| *it == filter),
        |root, filter, _| root.project.livestream.filter = filter,
    );
    let rows: Vec<_> = view
        .cuts
        .iter()
        .map(|&index| (index, &shown.edit.cuts[index]))
        .filter(|(_, cut)| match filter {
            Filter::All => true,
            Filter::Open => cut.decision.is_none(),
            Filter::Later => cut.decision == Some(Decision::Later),
        })
        .map(|(index, cut)| {
            let selected = current.is_some_and(|current| current.id == cut.id);
            let state = shown.edit.state(cut);
            let id = cut.id;
            ui.row(
                format!("livestream-cut-{index}"),
                format!("{}, {}", cut.title, state.label()),
                selected,
                move |root, _, cx| root.open_livestream_cut(id, false, cx),
            )
            .gap(rem(12.0))
            .min_h(rem(54.0))
            .px(rem(10.0))
            .py(rem(6.0))
            .child(mark(state, selected, &scheme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .m3_type(typography::LABEL_LARGE)
                            .child(cut.title.clone()),
                    )
                    .child(sub(
                        format!("{}, {}", clock(cut.range().0), state.label()),
                        selected,
                        &scheme,
                    )),
            )
            .child(div().flex_none().child(length(cut.length())))
        })
        .collect();
    let empty = rows.is_empty().then(|| {
        m3::caption(
            if view.cuts.is_empty() {
                "No suggestions in this section"
            } else {
                "Nothing here"
            },
            &scheme,
        )
        .px(rem(8.0))
    });
    let cut = view.length() - view.draft > 0.5;
    pane(&scheme)
        .flex_none()
        .w(rem(LEFT))
        .child(back.justify_start())
        .child(
            div()
                .flex_none()
                .child(m3::caption(
                    format!("Section {} of {}", view.index + 1, shown.views.len()),
                    &scheme,
                ))
                .child(
                    div()
                        .m3_type(typography::TIMECODE)
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(view.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(rem(4.0))
                        .mt(rem(8.0))
                        .child(
                            div()
                                .m3_type(typography::TITLE_LARGE)
                                .child(length(view.draft)),
                        )
                        .child(m3::caption(
                            if cut {
                                format!("was {}", length(view.length()))
                            } else {
                                "nothing cut yet".to_owned()
                            },
                            &scheme,
                        )),
                )
                .child(
                    m3::LinearProgress::new(
                        "livestream-section-length",
                        "Section duration kept",
                        crate::numeric::f64_to_f32(view.draft / view.length().max(1.0)),
                    )
                    .build(&scheme)
                    .mt(rem(6.0)),
                ),
        )
        .child(tabs.flex_none())
        .child(
            scroll("livestream-queue-rows")
                .mx(rem(-8.0))
                .gap(rem(2.0))
                .children(rows)
                .children(empty),
        )
}

// ---- Player

fn player(root: &ScissorsRoot, shown: &Shown, cut: Option<&Cut>, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let livestream = &root.project.livestream;
    let need = cut
        .filter(|_| livestream.comparing)
        .and_then(|cut| Some((cut, cut.need.as_ref()?)));
    let rate = root.preview_ui.playback_rate;
    let picture = if let Some((cut, need)) = need {
        comparison(root, shown, cut, need, ui)
    } else {
        let over = cut.and_then(|cut| overlay(shown, cut.range()));
        stage(
            ui.frame(root, &shown.layout, shown.time, scheme.surface)
                .child(corner_tag(clock(shown.time), &scheme))
                .children(over.map(|text| title_tag(text, &scheme))),
        )
    };
    let speeds = ui.speeds(rate);
    let hint = ui.key_hint("P", true);
    let controls = match (cut, need) {
        (Some(_), Some(_)) => div()
            .child(
                ui.play(
                    "livestream-play-need",
                    "Play the first version",
                    shown.is_playing(Play::Need),
                    ButtonVariant::Filled,
                    |root, _, cx| root.play_livestream_need(cx),
                )
                .flex_1(),
            )
            .child(original(shown, ui)),
        (Some(_), None) => div()
            .child(
                ui.play(
                    "livestream-preview-cut",
                    "Preview cut",
                    shown.is_playing(Play::Joined),
                    ButtonVariant::Filled,
                    |root, _, cx| root.play_livestream_cut(true, cx),
                )
                .flex_1()
                .children(hint),
            )
            .child(original(shown, ui)),
        (None, _) => div().justify_center().child(
            ui.play_section("livestream-play-all", root, shown)
                .flex_1()
                .max_w(rem(340.0)),
        ),
    };
    let controls = controls
        .flex()
        .flex_none()
        .items_center()
        .gap(rem(CONTROL_GAP))
        .when(cut.is_some() || livestream.finished, |row| {
            row.child(speeds)
        });
    let decisions = cut.map(|cut| decisions(shown, cut, ui));
    let width = ui.room(2.0f32.mul_add(GAP, LEFT + RIGHT));
    column()
        .flex_1()
        .min_w_0()
        .gap(rem(10.0))
        .child(picture)
        .child(shown.caption(ui, width))
        .child(controls)
        .children(decisions)
}

fn original(shown: &Shown, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let hint = ui.key_hint("O", false);
    ui.play(
        "livestream-play-original",
        "Play original",
        shown.is_playing(Play::Original),
        ButtonVariant::Tonal,
        |root, _, cx| root.play_livestream_cut(false, cx),
    )
    .flex_1()
    .children(hint)
}

/// What the picture is, while a cut plays.
fn overlay(shown: &Shown, (start, end): (f64, f64)) -> Option<String> {
    match shown.playing? {
        Play::Joined if shown.time < start => {
            Some(format!("Cut in {:.0} s", (start - shown.time).ceil()))
        }
        Play::Joined => Some("After the cut".into()),
        Play::Original if shown.time >= start && shown.time < end => {
            Some("Inside the passage".into())
        }
        Play::Original => Some("Original".into()),
        _ => None,
    }
}

/// The version that stays beside the passage in question. The one that plays is live.
fn comparison(
    root: &ScissorsRoot,
    shown: &Shown,
    cut: &Cut,
    need: &model::Need,
    ui: &mut Ui,
) -> gpui::Div {
    let scheme = ui.scheme;
    let first = shown.is_playing(Play::Need);
    let mut version = |live: bool, time: f64, name: String| {
        let time = if live { shown.time } else { time };
        let picture = if live {
            ui.frame(root, &shown.layout, time, scheme.surface)
        } else {
            let picture = ui.picture(&shown.layout, time + 1.0);
            frame(picture, scheme.surface, &scheme)
        };
        let picture = picture
            .child(title_tag(name, &scheme))
            .child(corner_tag(clock(time), &scheme));
        div().flex_1().min_w_0().child(picture)
    };
    let fate = if shown.edit.loose(cut) {
        "also cut"
    } else {
        "stays"
    };
    let first_version = version(first, need.start, format!("First version, {fate}"));
    let passage = version(
        shown.is_playing(Play::Original),
        cut.range().0,
        "This passage".into(),
    );
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .gap(rem(CONTROL_GAP))
        .child(first_version)
        .child(passage)
}

fn decisions(shown: &Shown, cut: &Cut, ui: &mut Ui) -> gpui::Div {
    let held = cut.checking || shown.edit.waits_for(cut).is_some();
    let options = [
        ("keep", "Keep", "K", State::Keep, Decision::Keep, 1.0),
        (
            "remove",
            "Mark for removal",
            "R",
            State::Remove,
            Decision::Remove,
            1.45,
        ),
        (
            "later",
            "Review later",
            "L",
            State::Later,
            Decision::Later,
            1.2,
        ),
    ];
    div()
        .flex()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .children(options.map(|(id, name, key, state, decision, share)| {
            let scheme = ui.scheme;
            let on = cut.decision == Some(decision);
            let enabled = decision != Decision::Remove || !held;
            let id = match id {
                "keep" => "livestream-keep",
                "remove" => "livestream-remove",
                _ => "livestream-later",
            };
            let hint = ui.key_hint(key, on);
            let button = Button::new(id, name, ButtonVariant::Tonal)
                .leading(mark(state, on, &scheme))
                .selected(on);
            let mut button = ui
                .press(button, id, enabled, move |root, _, cx| {
                    root.decide_livestream_cut(decision, cx);
                })
                .flex_basis(rem(0.0))
                .min_w_0()
                .gap(rem(10.0))
                .m3_type(typography::TITLE_SMALL)
                .children(hint);
            button.style().flex_grow = Some(share);
            button
        }))
}

// ---- Why

fn nothing(ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let done = ui.button(
        "livestream-finish",
        "Mark as reviewed",
        ButtonVariant::Filled,
        |root, _, _| root.finish_livestream_section(),
    );
    let sections = ui.button(
        "livestream-other-sections",
        "All sections",
        ButtonVariant::Tonal,
        |root, _, cx| root.livestream_go(Screen::Sections, cx),
    );
    pane(&scheme)
        .flex_none()
        .w(rem(RIGHT))
        .child(
            div()
                .flex_none()
                .child(title("Nothing to cut here".into()))
                .child(
                    div()
                        .mt(rem(6.0))
                        .text_color(color(scheme.on_surface_variant))
                        .child(
                            "No repeats, waiting or off-topic talk in this section. It can stay as long as it is.",
                        ),
                ),
        )
        .child(done)
        .child(sections)
}

#[expect(
    clippy::too_many_lines,
    reason = "The panel shows one suggestion with everything that explains it."
)]
fn why(root: &ScissorsRoot, shown: &Shown, cut: &Cut, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let edit = &shown.edit;
    let view = shown.section();
    let at = view
        .cuts
        .iter()
        .position(|&index| edit.cuts[index].id == cut.id)
        .unwrap_or(0)
        + 1;
    let place = format!("{at} of {}", view.cuts.len());
    let comparing = root.project.livestream.comparing;
    let later = edit.saved_for_later();
    let welcome = root.project.livestream.welcome.then(|| {
        let close = ui.button(
            "livestream-got-it",
            "Got it",
            ButtonVariant::Text,
            |root, _, _| root.project.livestream.welcome = false,
        );
        let saved = if later > 0 {
            format!(", with {later} saved for later.")
        } else {
            ".".into()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(10.0))
            .py(rem(8.0))
            .pl(rem(14.0))
            .pr(rem(8.0))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.surface_container))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .m3_type(typography::BODY_SMALL)
                    .child(format!(
                        "Welcome back. You stopped at suggestion {place}{saved}"
                    )),
            )
            .child(close.flex_none())
    });
    let word = edit.waits_for(cut).map(|term| {
        let id = term.id;
        let check = ui.button(
            "livestream-check-word",
            "Check the word",
            ButtonVariant::Tonal,
            move |root, _, cx| {
                root.livestream_go(Screen::Words, cx);
                root.select_livestream_term(id, cx);
            },
        );
        m3::Notice::new(
            "livestream-held",
            format!(
                "This cut depends on a word you have not settled, {}.",
                term.name()
            ),
        )
        .action(check)
        .build(&scheme)
    });
    let loose = cut.need.as_ref().filter(|_| edit.loose(cut)).map(|need| {
        m3::Notice::new(
            "livestream-loose",
            format!(
                "The first version at {} is now cut too. Keep one of the two.",
                clock(need.start)
            ),
        )
        .build(&scheme)
    });
    let compare = cut.need.is_some().then(|| {
        let id = cut.id;
        let button = Button::new(
            "livestream-compare",
            if comparing {
                "Close comparison"
            } else {
                "Compare with the first version"
            },
            ButtonVariant::Tonal,
        )
        .selected(comparing);
        ui.press(button, "livestream-compare", true, move |root, _, cx| {
            root.open_livestream_cut(id, !comparing, cx);
        })
    });
    let transcript = transcript(shown, cut, ui);
    let (start, end) = cut.range();
    pane(&scheme)
        .flex_none()
        .w(rem(RIGHT))
        .children(welcome)
        .child(
            div()
                .flex_none()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .child(m3::caption(cut.kind.label(), &scheme))
                        .child(m3::caption(place, &scheme)),
                )
                .child(title(cut.title.clone()))
                .child(
                    div()
                        .flex()
                        .gap(rem(4.0))
                        .mt(rem(4.0))
                        .child(m3::caption(
                            format!("{} to {}, could save", clock(start), clock(end)),
                            &scheme,
                        ))
                        .child(
                            div()
                                .m3_type(typography::LABEL_MEDIUM)
                                .child(length(cut.length())),
                        ),
                ),
        )
        .child(div().flex_none().child(cut.reason.clone()))
        .children(word)
        .when(cut.checking, |pane| {
            pane.child(m3::caption(
                "The wording changed. Finish the scan to recheck this suggestion.",
                &scheme,
            ))
        })
        .children(loose)
        .children(compare)
        .child(transcript)
}

/// What is said before, inside and after the cut.
fn transcript(shown: &Shown, cut: &Cut, ui: &Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let edit = &shown.edit;
    let (start, end) = cut.range();
    let inside = edit.lines_in(start, end);
    let before = inside.start.saturating_sub(LINES_AROUND)..inside.start;
    let after = inside.end..(inside.end + LINES_AROUND).min(edit.lines.len());
    let near = |line: &model::Line| line.end > start - 30.0 && line.start < end + 30.0;
    let now = shown.playing.and_then(|_| edit.line_at(shown.time));
    let lines = |range: Range<usize>, gone: bool| -> Vec<_> {
        range
            .filter(|&index| gone || near(&edit.lines[index]))
            .map(|index| line(&edit.lines[index], index, gone, now == Some(index), ui))
            .collect()
    };
    let middle = if shown.is_playing(Play::Joined) {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(10.0))
            .p(rem(8.0))
            .m3_type(typography::BODY_SMALL)
            .text_color(color(scheme.on_surface_variant))
            .child(rule(&scheme))
            .child(format!("{} removed here", length(cut.length())))
            .child(rule(&scheme))
    } else {
        // A long cut shows the lines around the playhead, so the list stays quick.
        let at = edit
            .line_at(shown.time)
            .filter(|index| inside.contains(index))
            .unwrap_or(inside.start);
        let from = inside.start + (at - inside.start) / LINES_INSIDE * LINES_INSIDE;
        let to = (from + LINES_INSIDE).min(inside.end);
        let earlier = (from > inside.start).then(|| {
            let target = edit.lines[from - 1].start;
            more(
                "livestream-earlier-lines",
                from - inside.start,
                "earlier",
                target,
                ui,
            )
        });
        let further = (to < inside.end).then(|| {
            let target = edit.lines[to].start;
            more("livestream-more-lines", inside.end - to, "more", target, ui)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .my(rem(2.0))
            .rounded(rem(shape::CORNER_SMALL))
            .border_1()
            .border_color(color(scheme.surface_container_highest))
            .bg(gpui::pattern_slash(
                color(scheme.surface_container_highest),
                2.0,
                7.0,
            ))
            .children(earlier)
            .children(lines(from..to, true))
            .children(further)
            .when(inside.is_empty(), |gone| {
                gone.child(
                    div()
                        .self_start()
                        .mx(rem(8.0))
                        .my(rem(10.0))
                        .px(rem(10.0))
                        .py(rem(4.0))
                        .rounded(rem(shape::CORNER_EXTRA_SMALL))
                        .bg(color(scheme.surface_container_low))
                        .child(format!("No speech for {}", length(cut.length()))),
                )
            })
    };
    scroll("livestream-transcript")
        .mx(rem(-8.0))
        .gap(rem(2.0))
        .child(
            m3::section_heading("Around the cut", &scheme)
                .flex_none()
                .px(rem(8.0))
                .pb(rem(4.0)),
        )
        .children(lines(before, false))
        .child(middle)
        .children(lines(after, false))
}

fn rule(scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex_1()
        .h(rem(2.0))
        .bg(color(scheme.on_surface_variant))
}

/// The rest of a long cut's lines, one step further.
fn more(
    id: &'static str,
    count: usize,
    which: &str,
    target: f64,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let label = many(count, &format!("{which} line"), &format!("{which} lines"));
    ui.row(id.into(), label.clone(), false, move |root, _, cx| {
        root.seek_livestream(target + 0.05, cx);
    })
    .p(rem(6.0))
    .child(
        div()
            .px(rem(6.0))
            .rounded(rem(shape::CORNER_EXTRA_SMALL))
            .bg(color(ui.scheme.surface_container_low))
            .m3_type(typography::BODY_SMALL)
            .child(label),
    )
}

/// A transcript line. Lines of the cut lie on stripes, so their text gets the panel's color.
fn line(
    line: &model::Line,
    index: usize,
    gone: bool,
    now: bool,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    const TIME: f32 = 62.0;
    let scheme = ui.scheme;
    let start = line.start;
    let inset = if gone { 6.0 } else { 0.0 };
    // The pane, its padding and the list's own margins and paddings.
    let width = 2.0f32.mul_add(-PANE_PADDING, RIGHT) - TIME - 10.0 - if gone { 2.0 } else { 0.0 };
    let text = ui.speech(
        &Piece::words(&line.text),
        Speech {
            width: 2.0f32.mul_add(-inset, width),
            size: 16.0,
            line: 27.0,
            center: false,
        },
    );
    let ground = color(if now {
        scheme.surface_container_highest
    } else {
        scheme.surface_container_low
    });
    let hover = scheme.surface_container;
    let selector = format!("livestream-line-{index}");
    let row = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex()
        .flex_none()
        .items_start()
        .gap(rem(10.0))
        .px(rem(8.0 - if gone { 1.0 } else { 0.0 }))
        .py(rem(6.0))
        .rounded(rem(shape::CORNER_SLIM))
        .cursor_pointer()
        .when(!gone, |row| {
            row.when(now, |row| row.bg(ground))
                .when(!now, |row| row.hover(move |row| row.bg(color(hover))))
        })
        .child(
            div().flex_none().w(rem(TIME)).flex().child(
                div()
                    .m3_type(typography::LABEL_SMALL)
                    .font_weight(gpui::FontWeight::NORMAL)
                    .line_height(rem(typography::TRANSCRIPT.line_height))
                    .text_color(color(scheme.on_surface_variant))
                    .when(gone, |time| {
                        time.ml(rem(-inset + 6.0))
                            .px(rem(4.0))
                            .rounded(rem(shape::CORNER_EXTRA_SMALL))
                            .bg(ground)
                    })
                    .child(clock(start)),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(gone, |text| {
                    text.px(rem(inset))
                        .rounded(rem(shape::CORNER_EXTRA_SMALL))
                        .bg(ground)
                })
                .children(text),
        )
        .on_click(ui.listen(move |root, _, cx| {
            root.stop_livestream_playback(cx);
            root.seek_livestream(start, cx);
        }));
    m3::apply_accessible(
        row,
        gpui::Role::Button,
        format!("{}, {}", clock(start), line.text),
        true,
        None,
        &scheme,
    )
}

// ---- Reviewed

#[expect(
    clippy::too_many_lines,
    reason = "The summary shows the section's length, its decisions and what is next."
)]
fn summary(shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let view = shown.section();
    let count = |decision| {
        view.cuts
            .iter()
            .filter(|&&index| shown.edit.cuts[index].decision == Some(decision))
            .count()
    };
    let rows: Vec<_> = [
        ("Marked for removal", State::Remove, count(Decision::Remove)),
        ("Kept", State::Keep, count(Decision::Keep)),
        ("Saved for later", State::Later, count(Decision::Later)),
    ]
    .into_iter()
    .filter(|(.., count)| *count > 0)
    .map(|(name, state, count)| {
        let name = div()
            .flex()
            .items_center()
            .gap(rem(12.0))
            .child(mark(state, false, &scheme))
            .child(name);
        step(name, count.to_string(), false, false, &scheme)
    })
    .collect();
    let none = rows
        .is_empty()
        .then(|| step("Everything stays", "", false, false, &scheme));
    let (before, after) = shown.views.split_at(view.index);
    let next = after
        .iter()
        .chain(before)
        .find(|view| view.progress != model::Progress::Done && view.ready);
    let main = match next {
        Some(next) => {
            let id = next.id;
            ui.button(
                "livestream-next-section",
                format!("Next: {}", next.title),
                ButtonVariant::Filled,
                move |root, _, cx| root.review_livestream_section(id, cx),
            )
        }
        None => ui.button(
            "livestream-preview-draft",
            "Preview draft",
            ButtonVariant::Filled,
            |root, _, cx| root.livestream_go(Screen::Draft, cx),
        ),
    };
    let sections = ui.button(
        "livestream-other-sections",
        "All sections",
        ButtonVariant::Tonal,
        |root, _, cx| root.livestream_go(Screen::Sections, cx),
    );
    let stop = ui.button(
        "livestream-stop",
        "Stop for now",
        ButtonVariant::Tonal,
        |root, _, cx| root.close_livestream(cx),
    );
    pane(&scheme)
        .flex_none()
        .w(rem(RIGHT))
        .child(
            scroll("livestream-reviewed-summary")
                .gap(rem(20.0))
                .child(
                    div()
                        .child(
                            div()
                                .text_color(color(scheme.on_surface_variant))
                                .child("Section reviewed"),
                        )
                        .child(
                            div()
                                .m3_type(typography::HEADLINE_MEDIUM)
                                .child(view.title.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(rem(14.0))
                        .child(
                            div()
                                .m3_type(typography::DISPLAY_MEDIUM)
                                .child(length(view.draft)),
                        )
                        .child(
                            div()
                                .pb(rem(6.0))
                                .text_color(color(scheme.on_surface_variant))
                                .child(format!("was {}", length(view.length()))),
                        ),
                )
                .child(column().gap(rem(6.0)).children(rows).children(none))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rem(CONTROL_GAP))
                        .child(main.px(rem(20.0)).max_w_full())
                        .child(sections)
                        .child(stop),
                )
                .child(m3::caption(
                    "Everything is saved with the project. You can close Scissors and come back to this exact place.",
                    &scheme,
                )),
        )
}

// ---- Timeline

#[expect(
    clippy::too_many_lines,
    reason = "One lane layers the footage, sound, cuts, grips and the playhead."
)]
fn timeline(root: &ScissorsRoot, shown: &Shown, cut: Option<&Cut>, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let edit = &shown.edit;
    let view = shown.section();
    let zoom = match (cut, root.project.livestream.zoom) {
        (None, Zoom::Cut) => Zoom::Section,
        (_, zoom) => zoom,
    };
    let window = match (zoom, cut) {
        (Zoom::Cut, Some(cut)) => cut.room(edit.duration),
        (Zoom::Recording, _) => (0.0, edit.duration),
        _ => (view.start, view.end),
    };
    let span = (window.1 - window.0).max(f64::EPSILON);
    let at = |time: f64| (time - window.0) / span;
    let edges = cut.map(|cut| edges(cut, ui));
    let play = cut.map(|_| {
        let hint = ui.key_hint("Space", false);
        ui.play(
            "livestream-play-from-here",
            "Play from here",
            shown.is_playing(Play::FromPlayhead),
            ButtonVariant::Tonal,
            |root, _, cx| root.play_livestream_from_playhead(cx),
        )
        .flex_none()
        .children(hint)
    });
    let zooms = [
        ("Cut", Zoom::Cut),
        ("Section", Zoom::Section),
        ("Recording", Zoom::Recording),
    ];
    let zooms = &zooms[usize::from(cut.is_none())..];
    let options = zooms
        .iter()
        .map(|(name, zoom)| ((*name).to_owned(), *zoom))
        .collect();
    let zooms = ui
        .segments(
            "livestream-zoom",
            "Show on the timeline",
            options,
            zooms.iter().position(|(_, it)| *it == zoom),
            |root, zoom, _| root.project.livestream.zoom = zoom,
        )
        .w_auto();
    let area = root.project.livestream.lanes.cut.clone();
    let marks: Vec<_> = ticks(window.0, window.1, 9.0)
        .into_iter()
        .map(|time| tick(at(time), clock(time), &scheme))
        .collect();
    let seek = move |root: &mut ScissorsRoot, at: f64, cx: &mut Context<ScissorsRoot>| {
        root.seek_livestream(at.mul_add(span, window.0), cx);
    };
    let current = (at(shown.time).clamp(0.0, 1.0), 1.0 / span);
    let ruler = scrubbed(
        div()
            .id("livestream-ruler")
            .debug_selector(|| "livestream-ruler".into())
            .relative()
            .flex_none()
            .h(rem(22.0))
            .children(marks),
        "Playhead",
        clock(shown.time),
        &area,
        current,
        ui,
        seek,
    );
    let film = ui.film(&shown.layout, window, zoom == Zoom::Cut);
    let wave = ui.wave(&shown.layout, window);
    let others: Vec<_> = edit
        .cuts
        .iter()
        .enumerate()
        .filter(|(_, other)| {
            let (start, end) = other.range();
            end > window.0 && start < window.1 && cut.is_none_or(|cut| cut.id != other.id)
        })
        .map(|(index, other)| cut_band(edit, index, other, window, ui).top_0().bottom_0())
        .collect();
    let now = cut.map(|cut| current_band(edit, cut, window, &scheme));
    let grips: Vec<_> = cut
        .filter(|_| zoom == Zoom::Cut)
        .into_iter()
        .flat_map(|cut| [grip(cut, true, window, ui), grip(cut, false, window, ui)])
        .collect();
    let visible = shown.time >= window.0 && shown.time <= window.1;
    let lane_label = match zoom {
        Zoom::Cut => "Timeline around the cut",
        Zoom::Section => "Section timeline",
        Zoom::Recording => "Recording timeline",
    };
    let dragged = area.clone();
    let lane = scrubbed(
        div()
            .id("livestream-lane")
            .debug_selector(|| "livestream-lane".into())
            .relative()
            .flex_none()
            .h(rem(92.0))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.lane))
            .child(measured(&area))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(rem(56.0))
                    .overflow_hidden()
                    .children(film)
                    .child(filmstrip::corner_mask(
                        color(scheme.surface_container_low),
                        shape::CORNER_SMALL,
                        false,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(rem(36.0))
                    .overflow_hidden()
                    .children(wave),
            )
            .children(others)
            .children(now)
            .children(grips)
            .when(visible, |lane| {
                lane.child(playhead(at(shown.time), &scheme))
            }),
        lane_label,
        clock(shown.time),
        &area,
        current,
        ui,
        seek,
    )
    .on_drag_move(
        ui.cx
            .listener(move |root, event: &DragMoveEvent<EdgeDrag>, _, cx| {
                let start = event.drag(cx).start;
                if let Some(at) = along(&dragged, event.event.position) {
                    root.stop_livestream_playback(cx);
                    root.move_livestream_edge(start, at.mul_add(span, window.0), cx);
                    cx.notify();
                }
            }),
    );
    pane(&scheme)
        .flex_none()
        .gap(rem(8.0))
        .child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .min_h(rem(40.0))
                .children(play)
                .children(edges)
                .child(grow())
                .child(m3::caption("Show", &scheme))
                .child(div().flex_none().child(zooms)),
        )
        .child(ruler)
        .child(lane)
}

/// Where the cut starts and ends, with buttons that move either by a second.
fn edges(cut: &Cut, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let (start, end) = cut.range();
    let mut nudge = |name: &'static str, start: bool, time: f64| {
        let button = |id: &'static str, symbol, label: String, step: f64, ui: &mut Ui| {
            m3::IconButton::new(id, symbol, label)
                .variant(m3::IconButtonVariant::Tonal)
                .build(&ui.scheme, ui.window, ui.cx)
                .debug_selector(move || id.into())
                .w(rem(36.0))
                .on_click(ui.listen(move |root, _, cx| {
                    root.stop_livestream_playback(cx);
                    root.move_livestream_edge(start, time + step, cx);
                }))
        };
        let (earlier, later) = if start {
            ("livestream-start-earlier", "livestream-start-later")
        } else {
            ("livestream-end-earlier", "livestream-end-later")
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .h(rem(40.0))
            .pl(rem(12.0))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.surface_container))
            .child(
                div()
                    .text_color(color(scheme.on_surface_variant))
                    .child(name),
            )
            .child(button(
                earlier,
                Symbol::Remove,
                format!("{name} one second earlier"),
                -1.0,
                ui,
            ))
            .child(div().m3_type(typography::TITLE_SMALL).child(clock(time)))
            .child(button(
                later,
                Symbol::Add,
                format!("{name} one second later"),
                1.0,
                ui,
            ))
    };
    let starts = nudge("Starts", true, start);
    let ends = nudge("Ends", false, end);
    let reset = cut.edges.is_some().then(|| {
        ui.button(
            "livestream-reset-edges",
            "Reset edges",
            ButtonVariant::Text,
            |root, _, cx| root.reset_livestream_edges(cx),
        )
    });
    div()
        .flex()
        .gap(rem(CONTROL_GAP))
        .child(starts)
        .child(ends)
        .children(reset)
}

/// The cut being decided, with an edge along its top and bottom.
fn current_band(edit: &Edit, cut: &Cut, window: (f64, f64), scheme: &ColorScheme) -> gpui::Div {
    let state = edit.state(cut);
    let ground = if state == State::Open {
        div().bg(color(scheme.on_media_scrim.with_alpha(0.22)))
    } else {
        band(state, scheme)
    };
    let line = || {
        div()
            .absolute()
            .left_0()
            .right_0()
            .h(rem(3.0))
            .bg(color(scheme.primary))
    };
    placed(div(), cut.range(), window)
        .top_0()
        .bottom_0()
        .child(ground.absolute().inset_0())
        .child(line().top_0())
        .child(line().bottom_0())
}

/// The handle on an edge of the cut.
fn grip(cut: &Cut, start: bool, window: (f64, f64), ui: &Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let (from, to) = cut.range();
    let time = if start { from } else { to };
    let (id, name) = if start {
        ("livestream-grip-start", "Start")
    } else {
        ("livestream-grip-end", "End")
    };
    let grip = div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(
            (time - window.0) / (window.1 - window.0).max(0.001),
        ))
        .ml(rem(-11.0))
        .w(rem(22.0))
        .flex()
        .justify_center()
        .occlude()
        .cursor_ew_resize()
        .child(
            div()
                .h_full()
                .w(rem(13.0))
                .p(rem(1.5))
                .rounded(rem(shape::CORNER_EXTRA_SMALL))
                .bg(color(scheme.media_scrim))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(rem(shape::CORNER_EXTRA_SMALL))
                        .bg(color(scheme.on_media_scrim))
                        .child(
                            div()
                                .w(rem(2.0))
                                .h(rem(20.0))
                                .bg(color(scheme.media_scrim.with_alpha(1.0))),
                        ),
                ),
        )
        .on_drag(EdgeDrag { start }, |_, _, _, cx| {
            cx.new(|_| project_timeline::MediaDragPreview)
        })
        .on_key_down(
            ui.cx
                .listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    if let Some(step) = arrow_step(event, NUDGE) {
                        cx.stop_propagation();
                        root.stop_livestream_playback(cx);
                        root.move_livestream_edge(start, time + step, cx);
                        cx.notify();
                    }
                }),
        );
    m3::apply_accessible(
        grip,
        gpui::Role::Slider,
        format!(
            "{name} of the cut, {}. Move with the arrow keys",
            clock(time)
        ),
        true,
        None,
        &scheme,
    )
}

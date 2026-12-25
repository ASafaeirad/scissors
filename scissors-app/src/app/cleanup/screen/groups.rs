//! Suggestions by group: what each group is, what it saves, and one decision for all of it.
use super::*;
use review_ui::word_order;

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let selected = root.selected_group();
    let list = list(root, shown, selected.as_ref(), ui);
    let side = side(root, shown, selected, ui);
    let strip = strip::timeline(root, shown, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(columns().child(list).child(side))
        .child(strip)
}

fn list(
    root: &mut ScissorsRoot,
    shown: &Shown,
    selected: Option<&GroupView>,
    ui: &mut Ui,
) -> gpui::Div {
    let scheme = ui.scheme;
    let open = shown.open();
    let headline = match shown.groups.len() {
        0 => "No groups".to_owned(),
        groups if open > 0 => format!(
            "{}, {} to decide",
            many(groups, "group", "groups"),
            many(open, "suggestion", "suggestions")
        ),
        groups => format!("{}, all decided", many(groups, "group", "groups")),
    };
    let some = !shown.groups.is_empty();
    let timeline = some.then(|| {
        ui.button(
            "cleanup-on-timeline",
            "Review on the timeline",
            ButtonVariant::Tonal,
            |root, _, cx| {
                root.project.cleanup.timeline_hidden = false;
                root.close_cleanup(false, cx);
            },
        )
        .flex_none()
    });
    let changed = changed(root, ui);
    let steps = shown.steps();
    let mut rows = Vec::new();
    for (index, view) in shown.groups.iter().enumerate() {
        let step = view.group.step();
        let first = index == 0 || shown.groups[index - 1].group.step() != step;
        if first && steps.len() > 1 {
            let place = steps.iter().position(|&it| it == step).unwrap_or(0);
            rows.push(order(step, place, steps.len(), &scheme).into_any_element());
        }
        let on = selected.is_some_and(|selected| selected.group == view.group);
        rows.push(row(root, index, view, on, ui).into_any_element());
    }
    let empty = (!some).then(|| nothing(root, ui));
    // Without its group, the limit that hides every pause could not be lowered again.
    let hidden =
        (some && shown.of(Step::Pauses).next().is_none() && hides_pauses(root)).then(|| {
            let limit = THRESHOLD_LABELS[root.project.cleanup.rules.threshold];
            labeled(format!("No pause is longer than {limit}"), &scheme)
                .flex_none()
                .max_w(rem(420.0))
                .child(threshold(root, ui))
        });
    let field = root
        .review()
        .is_some_and(|review| review.session.transcribed)
        .then(|| word_field(root, ui));
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .min_h(rem(40.0))
                .gap(rem(12.0))
                .child(heading(headline).flex_1())
                .children(timeline),
        )
        .children(changed)
        .children(hidden)
        .when(some, |pane| {
            pane.child(scroll("cleanup-groups").gap(rem(4.0)).children(rows))
        })
        .children(empty)
        .children(field.map(|field| {
            column()
                .flex_none()
                .gap(rem(CONTROL_GAP))
                .child(m3::caption("Also look for", &scheme))
                .child(field.max_w(rem(420.0)))
        }))
}

/// Whether the scan heard pauses that are all shorter than the rules ask for.
fn hides_pauses(root: &ScissorsRoot) -> bool {
    root.project.cleanup.rules.pauses
        && root.review().is_some_and(|review| {
            let entries = &review.session.entries;
            entries.iter().any(|entry| entry.step() == Step::Pauses)
        })
}

/// When a type of suggestion is reviewed, over its groups.
fn order(step: Step, place: usize, steps: usize, scheme: &ColorScheme) -> gpui::Div {
    let when = match place {
        0 => "First",
        place if place + 1 == steps => "Last",
        _ => "Then",
    };
    m3::caption(format!("{when}, {}", step.name().to_lowercase()), scheme)
        .flex_none()
        .px(rem(12.0))
        .when(place > 0, |caption| caption.pt(rem(8.0)))
}

/// Clips that were edited after the scan, whose suggestions would point to the wrong place.
fn changed(root: &ScissorsRoot, ui: &mut Ui) -> Option<gpui::Stateful<gpui::Div>> {
    let review = root.review()?;
    let mut names: Vec<_> = review
        .session
        .changed
        .iter()
        .map(|clip| clip_name(&clip.path))
        .collect();
    names.dedup();
    let headline = match names.as_slice() {
        [] => return None,
        [name] => format!("{name} was edited after the scan"),
        names => format!(
            "{} were edited after the scan",
            many(names.len(), "clip", "clips")
        ),
    };
    let checking = review.checking.is_some();
    let button = Button::new(
        "cleanup-recheck",
        if checking {
            "Checking"
        } else {
            "Check it again"
        },
        ButtonVariant::Filled,
    );
    let button = ui.press(button, "cleanup-recheck", !checking, |root, _, cx| {
        root.recheck_cleanup(cx);
    });
    Some(
        m3::Notice::new(
            "cleanup-changed",
            "Its suggestions are hidden until it is checked again. The other clips still fit.",
        )
        .title(headline)
        .beside()
        .action(button)
        .build(&ui.scheme),
    )
}

fn row(
    root: &ScissorsRoot,
    index: usize,
    view: &GroupView,
    on: bool,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    /// The savings that fill the bar.
    const FULL: f64 = 6.0;
    const BAR: f32 = 112.0;
    let scheme = ui.scheme;
    let ink = color(if on {
        scheme.on_primary
    } else {
        scheme.on_surface
    });
    let group = view.group.clone();
    let count = many(view.entries.len(), "time", "times");
    let example = root.review().map(|review| {
        example(
            &review.session.around(view.entries[0], 3),
            view.group == Group::Pauses,
            on,
            &scheme,
        )
    });
    let saved = crate::numeric::f64_to_f32((view.saves / FULL).clamp(0.04, 1.0));
    let cell = |width: f32| div().flex_none().w(rem(width));
    ui.row(
        format!("cleanup-group-{index}"),
        format!(
            "{}, {count}, {}, {}",
            view.name,
            length(view.saves),
            view.status()
        ),
        on,
        move |root, _, cx| root.select_group(group.clone(), cx),
    )
    .min_h(rem(58.0))
    .px(rem(12.0))
    .gap(rem(16.0))
    .child(
        cell(150.0)
            .child(
                div()
                    .truncate()
                    .m3_type(typography::TIMECODE)
                    .child(view.name.clone()),
            )
            .child(sub(count, on, &scheme)),
    )
    .child(div().flex_1().min_w_0().overflow_hidden().children(example))
    .child(
        cell(120.0)
            .child(
                div()
                    .m3_type(typography::TITLE_SMALL)
                    .child(length(view.saves)),
            )
            .child(
                div()
                    .mt(rem(4.0))
                    .h(rem(6.0))
                    .w(rem(BAR * saved))
                    .rounded(rem(3.0))
                    .bg(ink),
            ),
    )
    .child(
        cell(140.0)
            .flex()
            .items_center()
            .gap(rem(8.0))
            .child(progress_box(view.progress(), on, &scheme))
            .child(
                div()
                    .truncate()
                    .m3_type(typography::LABEL_LARGE)
                    .child(view.status()),
            ),
    )
}

/// The first of a group with what is said around it. Words are placed one by one, so Persian
/// and English lines both keep their order.
fn example(
    around: &crate::app::cleanup::groups::Around,
    pause: bool,
    selected: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    enum Part<'a> {
        Said(&'a str),
        Mark(&'a str),
    }
    let ink = color(if selected {
        scheme.on_primary
    } else {
        scheme.on_surface
    });
    let mut parts = vec![Part::Said("…")];
    parts.extend(around.before.iter().map(|word| Part::Said(word)));
    parts.push(Part::Mark(&around.inside));
    parts.extend(around.after.iter().map(|word| Part::Said(word)));
    parts.push(Part::Said("…"));
    let rtl = around
        .before
        .iter()
        .chain(&around.after)
        .any(|word| review_ui::is_rtl(word));
    let order = word_order(
        parts.iter().map(|part| match part {
            Part::Mark(_) if pause && rtl => "\u{200f}",
            Part::Mark(_) if pause => "\u{200e}",
            Part::Said("…") if rtl => "\u{200f}",
            Part::Said(word) | Part::Mark(word) => word,
        }),
        rtl,
    );
    let words = order.into_iter().map(|index| match parts[index] {
        Part::Said(word) => div().child(word.to_owned()),
        Part::Mark(length) if pause => div()
            .px(rem(7.0))
            .rounded(rem(shape::CORNER_EXTRA_SMALL))
            .border(rem(1.5))
            .border_color(ink)
            .text_color(ink)
            .m3_type(typography::LABEL_MEDIUM)
            .child(length.to_owned()),
        Part::Mark(word) => div()
            .relative()
            .mx(rem(2.0))
            .text_color(ink)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(word.to_owned())
            .child(words::strike(ink)),
    });
    div()
        .flex()
        .items_center()
        .gap(rem(4.5))
        .whitespace_nowrap()
        .m3_type(typography::BODY_LARGE)
        .when(!selected, |example| {
            example.text_color(color(scheme.on_surface_variant))
        })
        .children(words.map(gpui::Styled::flex_none))
}

/// Shown when the rules find nothing at all.
fn nothing(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let rules = &root.project.cleanup.rules;
    let limit = THRESHOLD_LABELS[rules.threshold];
    let words = root
        .review()
        .is_some_and(|review| review.session.transcribed);
    let text = if words {
        format!(
            "No pause is longer than {limit} and none of your words are said. That can be a good sign."
        )
    } else {
        format!("No pause is longer than {limit}. That can be a good sign.")
    };
    let limits = threshold(root, ui);
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .child(
            column()
                .w(rem(420.0))
                .gap(rem(16.0))
                .child(
                    div()
                        .child(
                            div()
                                .m3_type(typography::HEADLINE_MEDIUM)
                                .child("Nothing to cut here"),
                        )
                        .child(
                            div()
                                .mt(rem(8.0))
                                .text_color(color(scheme.on_surface_variant))
                                .child(text),
                        ),
                )
                .child(
                    column()
                        .gap(rem(8.0))
                        .child(m3::caption("Look for shorter pauses", &scheme))
                        .child(limits),
                ),
        )
}

fn side(root: &ScissorsRoot, shown: &Shown, selected: Option<GroupView>, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let picture = shown.picture(root, ui);
    let details = selected
        .map(|view| details(root, view, ui))
        .unwrap_or_default();
    pane(&scheme).flex_none().w(rem(SIDE)).child(
        scroll("cleanup-group")
            .gap(rem(GAP))
            .child(picture)
            .children(details),
    )
}

/// How a group of this size is described, played and decided about.
fn naming(count: usize, saves: f64) -> (String, String, String) {
    match count {
        1 => (
            format!("1 found, {}", length(saves)),
            "Listen".to_owned(),
            "For this one".to_owned(),
        ),
        2 => (
            format!("2 found, {} together", length(saves)),
            "Play both".to_owned(),
            "For both".to_owned(),
        ),
        _ => {
            let count = super::count(count);
            (
                format!("{count} found, {} together", length(saves)),
                format!("Play all {count}"),
                format!("For all {count}"),
            )
        }
    }
}

/// The selected group with everything that can be done to it.
fn details(root: &ScissorsRoot, view: GroupView, ui: &mut Ui) -> Vec<AnyElement> {
    let scheme = ui.scheme;
    let count = view.entries.len();
    let (found, play, all) = naming(count, view.saves);
    let playing = root
        .review()
        .is_some_and(|review| review.is_playing(Play::Group));
    let button = Button::new(
        "cleanup-play-group",
        if playing { "Stop".to_owned() } else { play },
        ButtonVariant::Tonal,
    )
    .icon(if playing {
        Symbol::Stop
    } else {
        Symbol::PlayArrow
    });
    let play = ui
        .press(button, "cleanup-play-group", true, |root, _, cx| {
            root.play_group(cx);
        })
        .aria_toggled(gpui::Toggled::from(playing));
    let group = view.group.clone();
    let review = ui
        .button(
            "cleanup-review-group",
            if count == 1 {
                "Open in review"
            } else {
                "Review one by one"
            },
            ButtonVariant::Tonal,
            move |root, _, cx| root.review_group(group.clone(), cx),
        )
        .bg(color(scheme.surface_container_highest));
    let on = [Fate::Keep, Fate::Remove, Fate::Later]
        .into_iter()
        .find(|&fate| view.all(fate));
    let decisions = decision_column(on, view.held, ui, |root, fate, cx| {
        if let Some(view) = root.selected_group() {
            root.decide_group(&view, fate, cx);
        }
    });
    let mut out = vec![
        div()
            .flex_none()
            .child(title(view.name.clone()))
            .child(m3::caption(found, &scheme))
            .into_any_element(),
        halves(play, review).into_any_element(),
        labeled(all, &scheme)
            .child(decisions)
            .when(view.held, |choices| {
                choices.child(m3::caption(
                    "Listen first. These are too short to be certain, so Scissors never cuts them for you.",
                    &scheme,
                ))
            })
            .into_any_element(),
    ];
    match view.group {
        Group::Pauses => {
            let limits = threshold(root, ui);
            let shorten = shorten(root, "Leave 0.2 s of each", ui);
            out.push(
                labeled("Which pauses count", &scheme)
                    .child(limits)
                    .child(shorten)
                    .into_any_element(),
            );
        }
        Group::Word(word) => out.push(
            ui.button(
                "cleanup-stop-looking",
                "Stop looking for this word",
                ButtonVariant::Tonal,
                move |root, _, cx| root.stop_looking(&word, cx),
            )
            .into_any_element(),
        ),
        Group::Sounds | Group::Starts => {}
    }
    out
}

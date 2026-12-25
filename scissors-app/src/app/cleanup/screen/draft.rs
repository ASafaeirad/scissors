//! V1 as it would be cut: its length, its joins and the way onto the timeline.
use super::*;
use crate::app::livestream::model::kept;

const RIGHT: f32 = 420.0;
/// The space after each clip on the draft's lane.
const CLIP_GAP: f32 = 3.0;

/// The draft's joins, worked out once per frame.
struct Draft {
    joins: Vec<Join>,
    /// Index of the selected join.
    join: usize,
}

impl Draft {
    /// The names of the suggestions that meet at a join.
    fn name(root: &ScissorsRoot, join: &Join) -> String {
        let Some(review) = root.review() else {
            return String::new();
        };
        let names: Vec<_> = join
            .entries
            .iter()
            .map(|&index| review.session.entries[index].title())
            .collect();
        names.join(", ")
    }
}

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let rules = root.project.cleanup.rules.clone();
    let mut draft = Draft {
        joins: Vec::new(),
        join: 0,
    };
    if let Some(review) = root.review_mut() {
        draft.joins = review.session.joins(&rules);
        // Changed rules can leave fewer joins.
        review.join = review.join.min(draft.joins.len().saturating_sub(1));
        draft.join = review.join;
    }
    let player = player(root, shown, &draft, ui);
    let size = size(root, shown, ui);
    let joins = joins(root, shown, &draft, ui);
    let strip = lane(root, shown, &draft, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(
            columns().child(player).child(
                column()
                    .flex_none()
                    .w(rem(RIGHT))
                    .gap(rem(GAP))
                    .child(size)
                    .child(joins),
            ),
        )
        .child(strip)
}

fn player(root: &ScissorsRoot, shown: &Shown, draft: &Draft, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let time = shown.time;
    let over = draft.joins.get(draft.join).and_then(|join| {
        if time >= join.start - 1.3 && time < join.start {
            Some("Before the cut")
        } else if time >= join.start && time <= join.end + 1.2 {
            Some("After the cut")
        } else {
            None
        }
    });
    let playing = |play| root.review().is_some_and(|review| review.is_playing(play));
    let joining = playing(Play::Joins);
    let every = Button::new(
        "cleanup-play-joins",
        if joining { "Stop" } else { "Hear every join" },
        ButtonVariant::Filled,
    )
    .icon(if joining {
        Symbol::Stop
    } else {
        Symbol::PlayArrow
    });
    let every = ui
        .press(
            every,
            "cleanup-play-joins",
            !draft.joins.is_empty(),
            |root, _, cx| root.play_joins(cx),
        )
        .aria_toggled(gpui::Toggled::from(joining));
    let play = ui.play(
        "cleanup-play-draft",
        "Play draft",
        playing(Play::Draft),
        ButtonVariant::Tonal,
        |root, _, cx| root.play_draft(cx),
    );
    let speeds = ui.speeds(root.preview_ui.playback_rate);
    let picture = ui
        .frame(root, &shown.layout, time, scheme.surface)
        .child(corner_tag(
            format!(
                "{} in the draft",
                shown.timecode(drafted(&shown.removed, time))
            ),
            &scheme,
        ))
        .children(over.map(|text| title_tag(text, &scheme)));
    let width = ui.room(RIGHT + GAP);
    let caption = root
        .review()
        .map(|review| shown.caption(review, &shown.removed, width, ui));
    column()
        .flex_1()
        .min_w_0()
        .gap(rem(10.0))
        .child(stage(picture))
        .children(caption)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .child(halves(every, play).flex_1())
                .child(speeds),
        )
}

/// `Night sky, Narration and Tide theme`.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [name] => name.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What moves once the cuts are made, and what doesn't.
fn moves(root: &ScissorsRoot) -> String {
    const NAMED: usize = 3;
    let primary = root.project.tracks.primary();
    let mut names = Vec::new();
    for (clip, source) in root.project_timeline_clips() {
        let name = clip_name(&source.path);
        if clip.track != primary && !names.contains(&name) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return "Later clips on V1 move earlier.".into();
    }
    if names.len() > NAMED {
        let rest = names.len() - (NAMED - 1);
        names.truncate(NAMED - 1);
        names.push(format!("{} more", count(rest)));
    }
    let verb = if names.len() == 1 {
        "stays where it is"
    } else {
        "stay where they are"
    };
    format!("Later clips on V1 move earlier. {} {verb}.", listed(&names))
}

fn size(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let waiting = shown.open() + shown.later();
    let locked = root.cleanup_locked().then(|| {
        let unlock = ui.button(
            "cleanup-unlock",
            "Unlock V1",
            ButtonVariant::Filled,
            |root, _, _| root.unlock_main_track(),
        );
        m3::Notice::new(
            "cleanup-locked",
            "V1 is locked, so nothing can be cut on it.",
        )
        .beside()
        .action(unlock)
        .build(&scheme)
    });
    pane(&scheme)
        .flex_none()
        .gap(rem(10.0))
        .child(
            div()
                .flex()
                .items_end()
                .gap(rem(12.0))
                .child(
                    div()
                        .m3_type(typography::DISPLAY_SMALL)
                        .child(length(shown.now)),
                )
                .child(
                    div()
                        .pb(rem(4.0))
                        .text_color(color(scheme.on_surface_variant))
                        .child(format!("was {}", length(shown.whole))),
                ),
        )
        .when(waiting > 0, |pane| {
            pane.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(10.0))
                    .m3_type(typography::BODY_SMALL)
                    .child(mark(State::Open, false, &scheme))
                    .child(many(
                        waiting,
                        "suggestion is not decided and stays in.",
                        "suggestions are not decided and stay in.",
                    )),
            )
        })
        .child(m3::caption(moves(root), &scheme))
        .children(locked)
}

fn joins(root: &ScissorsRoot, shown: &Shown, draft: &Draft, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let selected = draft
        .joins
        .get(draft.join)
        .map(|join| selected_join(root, draft, join, ui));
    let rows: Vec<_> = draft
        .joins
        .iter()
        .enumerate()
        .map(|(index, join)| {
            let on = index == draft.join;
            let name = Draft::name(root, join);
            let time = shown.timecode(drafted(&shown.removed, join.start));
            ui.row(
                format!("cleanup-join-{index}"),
                format!("Join {}, {name}, {time}", index + 1),
                on,
                move |root, _, cx| root.select_join(index, cx),
            )
            .gap(rem(12.0))
            .min_h(rem(40.0))
            .px(rem(10.0))
            .child(
                sub(time, on, &scheme)
                    .flex_none()
                    .m3_type(typography::BODY_MEDIUM)
                    .w(rem(64.0)),
            )
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(
                sub(format!("−{}", length(join.end - join.start)), on, &scheme)
                    .flex_none()
                    .m3_type(typography::BODY_MEDIUM),
            )
        })
        .collect();
    let empty = rows.is_empty().then(|| {
        m3::caption(
            "No cuts yet. What you mark shows up here as joins you can hear.",
            &scheme,
        )
        .px(rem(8.0))
    });
    pane(&scheme)
        .flex_1()
        .gap(rem(12.0))
        .children(selected)
        .child(
            scroll("cleanup-joins")
                .mx(rem(-8.0))
                .min_h(rem(60.0))
                .gap(rem(2.0))
                .children(rows)
                .children(empty),
        )
}

fn selected_join(root: &ScissorsRoot, draft: &Draft, join: &Join, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let index = draft.join;
    let previous = Button::new("cleanup-join-previous", "Previous", ButtonVariant::Tonal);
    let previous = ui.press(
        previous,
        "cleanup-join-previous",
        index > 0,
        move |root, _, cx| root.select_join(index - 1, cx),
    );
    let next = Button::new("cleanup-join-next", "Next", ButtonVariant::Tonal);
    let next = ui.press(
        next,
        "cleanup-join-next",
        index + 1 < draft.joins.len(),
        move |root, _, cx| root.select_join(index + 1, cx),
    );
    let entries = join.entries.clone();
    let back = ui.button(
        "cleanup-put-back",
        "Put it back",
        ButtonVariant::Tonal,
        move |root, _, cx| root.put_back(&entries, cx),
    );
    let first = join.entries.first().copied();
    let open = Button::new("cleanup-open-join", "Open in review", ButtonVariant::Tonal);
    let open = ui.press(
        open,
        "cleanup-open-join",
        first.is_some(),
        move |root, _, cx| {
            if let Some(index) = first {
                root.open_entry(index, Some(Show::All), cx);
            }
        },
    );
    column()
        .flex_none()
        .gap(rem(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(m3::caption(
                            format!("Join {} of {}", index + 1, draft.joins.len()),
                            &scheme,
                        ))
                        .child(heading(Draft::name(root, join))),
                )
                .child(previous)
                .child(next),
        )
        .children(pair(root, join, ui))
        .child(halves(back, open))
}

/// What is said right before and right after a join.
fn pair(root: &ScissorsRoot, join: &Join, ui: &Ui) -> Option<gpui::Div> {
    const WORDS: usize = 6;
    let scheme = ui.scheme;
    let session = &root.review()?.session;
    if !session.transcribed {
        return None;
    }
    let (first, last) = (*join.entries.first()?, *join.entries.last()?);
    let before = session.around(first, WORDS).before;
    let after = session.around(last, WORDS).after;
    let said = |words: Vec<String>, none: &'static str, before: bool| {
        if words.is_empty() {
            return div()
                .truncate()
                .text_color(color(scheme.on_surface_variant))
                .child(none);
        }
        let text = words.join(" ");
        let text = if before {
            format!("… {text}")
        } else {
            format!("{text} …")
        };
        let rows = ui.speech(
            &Piece::words(&text),
            Speech {
                // Six words fit on one line.
                width: 10_000.0,
                size: typography::BODY_LARGE.size,
                line: typography::BODY_LARGE.line_height,
                center: false,
            },
        );
        div().overflow_hidden().children(rows)
    };
    Some(
        div()
            .flex_none()
            .px(rem(14.0))
            .py(rem(12.0))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.surface_container))
            .m3_type(typography::BODY_LARGE)
            .child(said(before, "(start of the clip)", true))
            .child(
                div()
                    .my(rem(8.0))
                    .h_0()
                    .border_t_2()
                    .border_dashed()
                    .border_color(color(scheme.on_surface_variant)),
            )
            .child(said(after, "(end of the clip)", false)),
    )
}

fn lane(root: &ScissorsRoot, shown: &Shown, draft: &Draft, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let whole = shown.now.max(0.1);
    let area = root.project.cleanup.lanes.draft.clone();
    let pieces: Vec<_> = shown
        .clips
        .iter()
        .filter_map(|clip| {
            let parts = kept(&shown.removed, clip.start, clip.end);
            let left: f64 = parts.iter().map(|(from, to)| to - from).sum();
            if left < 0.001 {
                return None;
            }
            let mut at = 0.0;
            let film = parts
                .into_iter()
                .map(|(from, to)| {
                    let part = div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(fraction(at / left))
                        .w(fraction((to - from) / left))
                        .overflow_hidden()
                        .child(strip::film(clip, (from, to), shown, ui))
                        .into_any_element();
                    at += to - from;
                    part
                })
                .collect();
            let start = drafted(&shown.removed, clip.start);
            Some(strip::piece(
                (start / whole, left / whole),
                film,
                clip.name.clone(),
                CLIP_GAP,
                &scheme,
            ))
        })
        .collect();
    let marks: Vec<_> = draft
        .joins
        .iter()
        .enumerate()
        .map(|(index, join)| join_mark(root, shown, draft, index, join, ui))
        .collect();
    let at = (drafted(&shown.removed, shown.time) / whole).clamp(0.0, 1.0);
    let removed = shown.removed.clone();
    let lane = scrubbed(
        div()
            .id("cleanup-draft-lane")
            .debug_selector(|| "cleanup-draft-lane".into())
            .relative()
            .flex_none()
            .h(rem(68.0))
            .child(measured(&area))
            .children(pieces)
            .children(marks)
            .child(playhead(at, &scheme)),
        "Position in the draft",
        shown.timecode(drafted(&shown.removed, shown.time)),
        &area,
        (at, 1.0 / whole),
        ui,
        move |root, at, cx| {
            root.stop_cleanup_preview(cx);
            root.seek_cleanup(undrafted(&removed, at * whole), cx);
        },
    );
    pane(&scheme)
        .flex_none()
        .gap(rem(8.0))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_between()
                .child(m3::caption(
                    "V1 after the cuts. Each line is a join.",
                    &scheme,
                ))
                .child(m3::caption(length(shown.now), &scheme)),
        )
        .child(lane)
}

fn join_mark(
    root: &ScissorsRoot,
    shown: &Shown,
    draft: &Draft,
    index: usize,
    join: &Join,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let on = index == draft.join;
    let selector = format!("cleanup-join-mark-{index}");
    let at = drafted(&shown.removed, join.start) / shown.now.max(0.1);
    let mark = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(at))
        .ml(rem(-7.0))
        .w(rem(14.0))
        .flex()
        .justify_center()
        .occlude()
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top(rem(if on { 0.0 } else { 26.0 }))
                .bottom_0()
                .w(rem(if on { 8.0 } else { 4.0 }))
                .p(rem(1.0))
                .rounded(rem(shape::CORNER_HANDLE))
                .bg(color(scheme.media_scrim))
                .child(
                    div()
                        .size_full()
                        .rounded(rem(shape::CORNER_HANDLE))
                        .bg(color(scheme.on_media_scrim)),
                ),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(ui.listen(move |root, _, cx| root.select_join(index, cx)));
    m3::apply_accessible(
        mark,
        gpui::Role::Button,
        format!("Join {}, {}", index + 1, Draft::name(root, join)),
        true,
        None,
        &scheme,
    )
    .aria_selected(on)
}

/// The last question before the cuts go to V1.
pub(super) fn confirm(
    root: &ScissorsRoot,
    shown: &Shown,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let suggestions = |number: usize| {
        if number == 0 {
            "None".to_owned()
        } else {
            many(number, "suggestion", "suggestions")
        }
    };
    let kept = shown.groups.iter().map(|group| group.keep).sum();
    let rows = vec![
        ("V1 now".to_owned(), length(shown.whole)),
        ("V1 after".to_owned(), length(shown.now)),
        ("Kept by you".to_owned(), suggestions(kept)),
        (
            "Not decided, stays in".to_owned(),
            suggestions(shown.open() + shown.later()),
        ),
    ];
    let close = |root: &mut ScissorsRoot| {
        if let Some(review) = root.review_mut() {
            review.confirming = false;
        }
    };
    let back = ui.button(
        "cleanup-go-back",
        "Go back",
        ButtonVariant::Tonal,
        move |root, _, _| close(root),
    );
    let cuts = shown.removed.len();
    let ready = !root.is_processing && !root.cleanup_locked();
    let apply = Button::new(
        "cleanup-apply-now",
        apply_label(cuts),
        ButtonVariant::Filled,
    );
    let apply = ui.press(apply, "cleanup-apply-now", ready, |root, _, cx| {
        root.apply_cleanup(cx);
    });
    let headline = format!("{} to V1?", apply_label(cuts));
    let dialog = m3::Dialog::new("cleanup-confirm", headline.clone())
        .build(&scheme)
        .w(rem(520.0))
        .max_w_full()
        .p(rem(PANE_PADDING))
        .gap(rem(GAP))
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface))
        .child(div().m3_type(typography::TITLE_LARGE).child(headline))
        .child(facts(rows, &scheme))
        .child(
            div()
                .text_color(color(scheme.on_surface_variant))
                .child("All cuts are one step, so one Undo brings everything back. Your original files are not changed."),
        )
        .child(
            m3::dialog_actions()
                .child(back.px(rem(16.0)))
                .child(apply.px(rem(20.0))),
        );
    m3::scrim("cleanup-confirm-scrim", 1.0, &scheme)
        .child(dialog)
        .on_click(ui.listen(move |root, _, _| close(root)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_as_a_sentence() {
        let names =
            |names: &[&str]| listed(&names.iter().map(|it| (*it).into()).collect::<Vec<_>>());
        assert_eq!(names(&["Night sky"]), "Night sky");
        assert_eq!(names(&["Night sky", "Tide"]), "Night sky and Tide");
        assert_eq!(names(&["A", "B", "C"]), "A, B and C");
    }
}

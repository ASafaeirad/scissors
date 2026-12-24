//! The draft as it would be cut: its length, its joins and the way onto the timeline.
use super::*;
use model::kept;

const SIDE: f32 = 420.0;

struct SpeedDrag;

/// Where a recording time falls in the draft.
fn drafted(removed: &[(f64, f64)], time: f64) -> f64 {
    time - model::covered(removed, 0.0, time)
}

/// The recording time at a place in the draft.
fn recorded(removed: &[(f64, f64)], place: f64) -> f64 {
    let mut time = place;
    for &(start, end) in removed {
        if start > time {
            break;
        }
        time += end - start;
    }
    time
}

fn speed_text(speed: f64) -> String {
    format!("{speed:.2}×")
}

/// The draft's joins, worked out once per frame.
struct Draft {
    removed: Vec<(f64, f64)>,
    joins: Vec<model::Join>,
    length: f64,
    /// Index of the selected join.
    join: usize,
}

impl Draft {
    fn name(shown: &Shown, join: &model::Join) -> String {
        let title = &shown.edit.cuts[join.cuts[0]].title;
        match join.cuts.len() {
            1 => title.clone(),
            count => format!("{title} and {} more", count - 1),
        }
    }

    /// The cut in a join that relies on a passage that is cut too.
    fn flagged<'a>(shown: &'a Shown, join: &model::Join) -> Option<&'a Cut> {
        join.cuts
            .iter()
            .map(|&index| &shown.edit.cuts[index])
            .find(|cut| shown.edit.loose(cut))
    }
}

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let joins = shown.edit.joins();
    let join = root
        .project
        .livestream
        .place
        .join
        .min(joins.len().saturating_sub(1));
    root.project.livestream.place.join = join;
    let draft = Draft {
        removed: shown.edit.removed(),
        joins,
        length: shown.edit.draft_length(),
        join,
    };
    let player = player(root, shown, &draft, ui);
    let size = size(root, shown, &draft, ui);
    let joins = joins_pane(shown, &draft, ui);
    let strip = strip(root, shown, &draft, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(
            columns().child(player).child(
                column()
                    .flex_none()
                    .w(rem(SIDE))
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
        let near = JOIN_CONTEXT + 0.5;
        if time >= join.start - near && time < join.start {
            Some(format!("Cut in {:.0} s", (join.start - time).ceil()))
        } else if time >= join.end && time < join.end + near {
            Some("After the cut".into())
        } else {
            None
        }
    });
    let rate = root.preview_ui.playback_rate;
    let joining = shown.is_playing(Play::Joins);
    let join = draft.join;
    let review = Button::new(
        "livestream-play-joins",
        if joining { "Stop" } else { "Review joins" },
        ButtonVariant::Filled,
    )
    .icon(if joining {
        Symbol::Stop
    } else {
        Symbol::PlayArrow
    });
    let review = ui
        .press(
            review,
            "livestream-play-joins",
            !draft.joins.is_empty(),
            move |root, _, cx| {
                root.stop_livestream_playback(cx);
                if !joining {
                    root.play_livestream_join(join, cx);
                }
            },
        )
        .flex_1();
    let play = ui
        .play(
            "livestream-play-draft",
            "Play draft",
            shown.is_playing(Play::Draft),
            ButtonVariant::Tonal,
            |root, _, cx| root.play_livestream_draft(cx),
        )
        .flex_1();
    let speeds = ui.speeds(rate);
    let picture = ui
        .frame(root, &shown.layout, time, scheme.surface)
        .child(corner_tag(
            format!("{} in the draft", length(drafted(&draft.removed, time))),
            &scheme,
        ))
        .children(over.map(|text| title_tag(text, &scheme)));
    let width = ui.room(SIDE + GAP);
    column()
        .flex_1()
        .min_w_0()
        .gap(rem(10.0))
        .child(stage(picture))
        .child(shown.caption(ui, width))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .child(review)
                .child(play)
                .child(speeds),
        )
}

fn size(root: &ScissorsRoot, shown: &Shown, draft: &Draft, ui: &Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let speed = root.project.livestream.speed();
    let exports = if speed > 1.001 {
        format!(
            "Exports as {} at {}",
            length(shown.output_length),
            speed_text(speed)
        )
    } else {
        format!(
            "Exports as {} at the timeline speed",
            length(shown.output_length)
        )
    };
    let undecided = shown.edit.undecided();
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
                        .child(length(draft.length)),
                )
                .child(
                    div()
                        .pb(rem(4.0))
                        .text_color(color(scheme.on_surface_variant))
                        .child(format!("was {}", length(shown.edit.duration))),
                ),
        )
        .child(speed_slider(speed, ui))
        .child(m3::caption(exports, &scheme))
        .when(undecided > 0, |pane| {
            pane.child(
                div()
                    .flex()
                    .items_center()
                    .gap(rem(10.0))
                    .m3_type(typography::BODY_SMALL)
                    .child(mark(State::Open, false, &scheme))
                    .child(format!(
                        "{} not decided. All of that footage stays in.",
                        many(undecided, "suggestion is", "suggestions are")
                    )),
            )
        })
}

fn speed_slider(speed: f64, ui: &Ui) -> gpui::Stateful<gpui::Div> {
    let set = |root: &mut ScissorsRoot, speed: f64| {
        let steps = ((speed - 1.0) / SPEED_STEP).round();
        let speed = steps.mul_add(SPEED_STEP, 1.0).clamp(1.0, FASTEST);
        root.project.livestream.speed = Some(speed);
    };
    m3::Slider::new("livestream-speed", "Output speed", speed, 1.0, FASTEST)
        .value_text(speed_text(speed))
        .build(&ui.scheme)
        .debug_selector(|| "livestream-speed".into())
        .on_drag(SpeedDrag, |_, _, _, cx| {
            cx.new(|_| project_timeline::MediaDragPreview)
        })
        .on_drag_move(
            ui.cx
                .listener(move |root, event: &DragMoveEvent<SpeedDrag>, _, cx| {
                    let at =
                        timeline_slider_percent_from_bounds(event.event.position, event.bounds);
                    set(root, at.mul_add(FASTEST - 1.0, 1.0));
                    cx.notify();
                }),
        )
        .on_key_down(
            ui.cx
                .listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "left" | "down" => speed - SPEED_STEP,
                        "right" | "up" => speed + SPEED_STEP,
                        "home" => 1.0,
                        "end" => FASTEST,
                        _ => return,
                    };
                    cx.stop_propagation();
                    set(root, next);
                    cx.notify();
                }),
        )
}

fn joins_pane(shown: &Shown, draft: &Draft, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let selected = draft
        .joins
        .get(draft.join)
        .map(|join| selected_join(shown, draft, join, ui));
    let rows: Vec<_> = draft
        .joins
        .iter()
        .enumerate()
        .map(|(index, join)| {
            let on = index == draft.join;
            let name = Draft::name(shown, join);
            let flagged = Draft::flagged(shown, join).is_some();
            ui.row(
                format!("livestream-join-{index}"),
                format!("Join {}, {name}", index + 1),
                on,
                move |root, _, cx| root.select_livestream_join(index, cx),
            )
            .gap(rem(12.0))
            .min_h(rem(40.0))
            .px(rem(10.0))
            .child(
                sub(length(drafted(&draft.removed, join.start)), on, &scheme)
                    .flex_none()
                    .m3_type(typography::BODY_MEDIUM)
                    .w(rem(48.0)),
            )
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(flagged, |row| {
                row.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(rem(6.0))
                        .m3_type(typography::LABEL_MEDIUM)
                        .child(m3::m3_icon(
                            Symbol::Warning,
                            false,
                            16.0,
                            color(if on {
                                scheme.on_primary
                            } else {
                                scheme.on_surface
                            }),
                        ))
                        .child("Check"),
                )
            })
            .child(
                sub(format!("−{}", length(join.end - join.start)), on, &scheme)
                    .flex_none()
                    .m3_type(typography::BODY_MEDIUM),
            )
        })
        .collect();
    let empty = rows.is_empty().then(|| {
        m3::caption(
            "No cuts yet. Marked passages show up here as joins you can check.",
            &scheme,
        )
        .px(rem(8.0))
    });
    pane(&scheme)
        .flex_1()
        .gap(rem(12.0))
        .children(selected)
        .child(
            scroll("livestream-joins")
                .mx(rem(-8.0))
                .min_h(rem(60.0))
                .gap(rem(2.0))
                .children(rows)
                .children(empty),
        )
}

fn selected_join(shown: &Shown, draft: &Draft, join: &model::Join, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let index = draft.join;
    let previous = Button::new("livestream-join-previous", "Previous", ButtonVariant::Tonal);
    let previous = ui.press(
        previous,
        "livestream-join-previous",
        index > 0,
        move |root, _, cx| root.select_livestream_join(index - 1, cx),
    );
    let next = Button::new("livestream-join-next", "Next", ButtonVariant::Tonal);
    let next = ui.press(
        next,
        "livestream-join-next",
        index + 1 < draft.joins.len(),
        move |root, _, cx| root.select_livestream_join(index + 1, cx),
    );
    let flag = Draft::flagged(shown, join)
        .and_then(|cut| Some((cut.id, cut.need.as_ref()?.start)))
        .map(|(id, first)| {
            let both = ui
                .button(
                    "livestream-compare-both",
                    "Compare both",
                    ButtonVariant::Tonal,
                    move |root, _, cx| root.open_livestream_cut(id, true, cx),
                );
            let keep = ui.button(
                "livestream-keep-passage",
                "Keep this passage",
                ButtonVariant::Filled,
                move |root, _, cx| root.keep_livestream_passage(id, cx),
            );
            m3::Notice::new(
                "livestream-evidence",
                format!(
                    "This cut relies on the first version at {}, which is now cut too. Viewers would never see it.",
                    clock(first)
                ),
            )
            .action(both)
            .action(keep)
            .build(&scheme)
        });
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
                        .child(heading(Draft::name(shown, join))),
                )
                .child(previous)
                .child(next),
        )
        .children(flag)
        .child(pair(shown, draft, join, ui))
        .child(decisions(shown, join, ui))
}

fn decisions(shown: &Shown, join: &model::Join, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let change = join
        .cuts
        .iter()
        .map(|&index| {
            let cut = &shown.edit.cuts[index];
            let id = cut.id;
            let label = if join.cuts.len() == 1 {
                "Change this decision".to_owned()
            } else {
                format!("Change {}", cut.title)
            };
            let selector = if join.cuts.len() == 1 {
                "livestream-change-decision".to_owned()
            } else {
                format!("livestream-change-decision-{id}")
            };
            Button::new(selector.clone(), label, ButtonVariant::Tonal)
                .build(&scheme, ui.window, ui.cx)
                .debug_selector(move || selector)
                .on_click(ui.listen(move |root, _, cx| root.open_livestream_cut(id, false, cx)))
        })
        .collect::<Vec<_>>();
    let visible = crate::numeric::usize_to_f32(change.len().min(3));
    div()
        .id("livestream-join-decisions")
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .h(rem(visible.mul_add(40.0 + CONTROL_GAP, -CONTROL_GAP)))
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .children(change)
}

/// What is said right before and right after a join.
fn pair(shown: &Shown, draft: &Draft, join: &model::Join, ui: &Ui) -> gpui::Div {
    /// Further away, a line has nothing to do with the join.
    const FAR: f64 = 60.0;
    let scheme = ui.scheme;
    let lines = &shown.edit.lines;
    let stays = |line: &&model::Line| {
        model::covered(&draft.removed, line.start, line.end) < 0.5 * (line.end - line.start)
    };
    let after = lines.partition_point(|line| line.start < join.end - 0.5);
    let before = lines.partition_point(|line| line.end <= join.start + 0.5);
    let before = lines[..before]
        .iter()
        .rev()
        .take_while(|line| line.end > join.start - FAR)
        .find(stays);
    let after = lines[after..]
        .iter()
        .take_while(|line| line.start < join.end + FAR)
        .find(stays);
    let said = |line: Option<&model::Line>| {
        let text = line.map(|line| {
            ui.speech(
                &Piece::words(&line.text),
                Speech {
                    width: 2.0f32.mul_add(-PANE_PADDING, SIDE) - 28.0,
                    size: 16.0,
                    line: 27.0,
                    center: false,
                },
            )
        });
        div()
            .when(text.is_none(), |none| {
                none.text_color(color(scheme.on_surface_variant))
                    .child("No speech here")
            })
            .children(text.into_iter().flatten())
    };
    div()
        .flex_none()
        .px(rem(14.0))
        .py(rem(12.0))
        .rounded(rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
        .child(said(before))
        .child(
            div()
                .my(rem(8.0))
                .h_0()
                .border_t_2()
                .border_dashed()
                .border_color(color(scheme.on_surface_variant)),
        )
        .child(said(after))
}

fn strip(root: &ScissorsRoot, shown: &Shown, draft: &Draft, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let whole = draft.length.max(1.0);
    let area = root.project.livestream.lanes.draft.clone();
    let pieces: Vec<_> = shown
        .views
        .iter()
        .filter(|view| view.draft > 0.0)
        .map(|view| {
            let start = drafted(&draft.removed, view.start);
            let mut at = 0.0;
            let film: Vec<_> = kept(&draft.removed, view.start, view.end)
                .into_iter()
                .map(|(from, to)| {
                    let part = div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(fraction(at / view.draft))
                        .w(fraction((to - from) / view.draft))
                        .overflow_hidden()
                        .children(ui.film(&shown.layout, (from, to), false));
                    at += to - from;
                    part
                })
                .collect();
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(fraction(start / whole))
                .w(fraction(view.draft / whole))
                .pr(rem(2.0))
                .child(
                    div()
                        .relative()
                        .size_full()
                        .overflow_hidden()
                        .rounded(rem(shape::CORNER_SMALL))
                        .bg(color(scheme.lane))
                        .children(film)
                        .child(filmstrip::corner_mask(
                            color(scheme.surface_container_low),
                            shape::CORNER_SMALL,
                            true,
                        ))
                        .child(piece_tag(view.index, &scheme)),
                )
        })
        .collect();
    let marks: Vec<_> = draft
        .joins
        .iter()
        .enumerate()
        .map(|(index, join)| join_mark(shown, draft, index, join, whole, ui))
        .collect();
    let at = drafted(&draft.removed, shown.time) / whole;
    let removed = draft.removed.clone();
    let lane = scrubbed(
        div()
            .id("livestream-draft-lane")
            .debug_selector(|| "livestream-draft-lane".into())
            .relative()
            .flex_none()
            .h(rem(68.0))
            .child(measured(&area))
            .children(pieces)
            .children(marks)
            .child(playhead(at, &scheme)),
        "Position in the draft",
        length(drafted(&draft.removed, shown.time)),
        &area,
        (at, 1.0 / whole),
        ui,
        move |root, at, cx| {
            let time = recorded(&removed, at * whole);
            // The list follows to the join that was just passed.
            let next = root
                .project
                .livestream
                .edit()
                .map(|edit| edit.joins().partition_point(|join| join.start <= time));
            root.project.livestream.place.join = next.unwrap_or(0).saturating_sub(1);
            root.seek_livestream(time, cx);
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
                .child(m3::caption("Draft. Each line is a join.", &scheme))
                .child(m3::caption(length(draft.length), &scheme)),
        )
        .child(lane)
}

/// A join on the draft's timeline. One that needs a look carries a dot.
fn join_mark(
    shown: &Shown,
    draft: &Draft,
    index: usize,
    join: &model::Join,
    whole: f64,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let on = index == draft.join;
    let selector = format!("livestream-join-mark-{index}");
    let mark = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(drafted(&draft.removed, join.start) / whole))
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
        .when(Draft::flagged(shown, join).is_some(), |mark| {
            mark.child(
                div()
                    .absolute()
                    .top(rem(14.0))
                    .size(rem(16.0))
                    .rounded(rem(shape::CORNER_FULL))
                    .border_2()
                    .border_color(color(scheme.media_scrim))
                    .bg(color(scheme.error)),
            )
        })
        .on_click(ui.listen(move |root, _, cx| root.select_livestream_join(index, cx)));
    m3::apply_accessible(
        mark,
        gpui::Role::Button,
        format!("Join {}, {}", index + 1, Draft::name(shown, join)),
        true,
        None,
        &scheme,
    )
    .aria_selected(on)
}

/// The last question before the draft goes to the timeline.
#[expect(
    clippy::too_many_lines,
    reason = "The dialog reads top to bottom: lengths, counts, the fade and the answers."
)]
pub(super) fn confirm(
    root: &ScissorsRoot,
    shown: &Shown,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let edit = &shown.edit;
    let livestream = &root.project.livestream;
    let speed = livestream.speed();
    let cuts = root.livestream_cuts_left().len();
    let kept: Vec<_> = edit
        .cuts
        .iter()
        .filter(|cut| cut.decision == Some(Decision::Keep))
        .collect();
    let loose = edit
        .cuts
        .iter()
        .filter(|cut| edit.approved(cut) && edit.loose(cut))
        .count();
    let after = edit.draft_length();
    let mut rows = vec![
        ("Length now".to_owned(), length(edit.duration)),
        ("Length after".to_owned(), length(after)),
    ];
    if speed > 1.001 || (after - shown.output_length).abs() > 0.5 {
        rows.push((
            format!("Exported at {}", speed_text(speed)),
            length(shown.output_length),
        ));
    }
    let none = |count: usize| {
        if count == 0 {
            "None".to_owned()
        } else {
            count.to_string()
        }
    };
    let undecided = edit.undecided();
    rows.push((
        "Kept by you".to_owned(),
        match kept.as_slice() {
            [cut] => cut.title.clone(),
            kept => none(kept.len()),
        },
    ));
    rows.push(("Not decided, stays in".to_owned(), none(undecided)));
    let flags = (loose > 0).then(|| {
        m3::Notice::new(
            "livestream-confirm-loose",
            format!(
                "{} on a passage that is also cut. You can still apply, or go back and check.",
                many(loose, "cut relies", "cuts rely")
            ),
        )
        .build(&scheme)
    });
    let fade = m3::SwitchRow::new(
        "livestream-fade",
        "Short fade between sections",
        livestream.fade,
    )
    .build(&scheme, ui.window, ui.cx)
    .debug_selector(|| "livestream-fade".into())
    .on_click(ui.listen(|root, _, _| {
        let fade = &mut root.project.livestream.fade;
        *fade = !*fade;
    }));
    let back = ui.button(
        "livestream-go-back",
        "Go back",
        ButtonVariant::Tonal,
        |root, _, _| root.project.livestream.confirming = false,
    );
    let apply = ui.button(
        "livestream-apply-now",
        format!("Apply {}", many(cuts, "cut", "cuts")),
        ButtonVariant::Filled,
        |root, _, cx| root.apply_livestream(cx),
    );
    let headline = format!("Apply {}?", many(cuts, "approved cut", "approved cuts"));
    let dialog = m3::Dialog::new("livestream-confirm", headline.clone())
        .build(&scheme)
        .w(rem(520.0))
        .max_w_full()
        .p(rem(20.0))
        .gap(rem(14.0))
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface))
        .child(div().m3_type(typography::TITLE_LARGE).child(headline))
        .child(facts(rows, &scheme))
        .children(flags)
        .child(fade)
        .child(
            div()
                .text_color(color(scheme.on_surface_variant))
                .child("All cuts are one step, so one Undo brings everything back. Your recording files are not changed."),
        )
        .child(
            m3::dialog_actions()
                .child(back.px(rem(16.0)))
                .child(apply.px(rem(20.0))),
        );
    m3::scrim("livestream-confirm-scrim", 1.0, &scheme)
        .child(dialog)
        .on_click(ui.listen(|root, _, _| root.project.livestream.confirming = false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_the_draft_and_in_the_recording_convert_both_ways() {
        let removed = [(10.0, 20.0), (50.0, 70.0)];
        for (time, place) in [(5.0, 5.0), (30.0, 20.0), (80.0, 50.0)] {
            assert!((drafted(&removed, time) - place).abs() < 1e-9);
            assert!((recorded(&removed, place) - time).abs() < 1e-9);
        }
        // Inside a cut the draft waits at its join.
        assert!((drafted(&removed, 15.0) - 10.0).abs() < 1e-9);
        assert_eq!(kept(&removed, 15.0, 100.0), [(20.0, 50.0), (70.0, 100.0)]);
    }
}

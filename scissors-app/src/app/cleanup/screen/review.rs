//! Deciding about one suggestion at a time.
use super::*;
use crate::app::cleanup::{
    actions::EDGE_STEP,
    model::{AudioKind, Finding},
    review::Entry,
};

const LEFT: f32 = 280.0;
/// Small and large steps of a cut edge's arrow keys, in seconds.
const NUDGE: (f64, f64) = (EDGE_STEP, 0.5);
/// The longest stretch whose words are written under its sound.
const WORDS: f64 = 16.0;
const NEARBY: words::Setting = words::Setting {
    size: 17.0,
    line: 41.0,
};

/// The suggestion being decided.
struct Current<'a> {
    index: usize,
    entry: &'a Entry,
    state: State,
    /// Project seconds its cut covers.
    range: (f64, f64),
    /// Its one-based place in the queue, and how many there are.
    place: (usize, usize),
}

pub(super) fn screen(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let Some(review) = root.review() else {
        return div();
    };
    let rules = &root.project.cleanup.rules;
    let queue = review.queued(rules);
    let current = review
        .current
        .filter(|_| !review.finished)
        .and_then(|index| {
            let state = review.session.state(index, rules)?;
            let all;
            let list = if queue.contains(&index) {
                &queue
            } else {
                all = review.session.in_step(review.step(), Show::All, rules);
                &all
            };
            Some(Current {
                index,
                entry: &review.session.entries[index],
                state,
                range: review.session.cut_range(index, rules),
                place: (
                    list.iter().position(|&it| it == index).unwrap_or(0) + 1,
                    list.len(),
                ),
            })
        });
    let list = list(review, shown, &queue, current.as_ref(), rules, ui);
    let top = columns().child(list);
    let top = if let Some(current) = &current {
        top.child(player(root, review, shown, current, ui))
            .child(why(root, review, shown, current, ui))
    } else {
        top.child(summary(review, shown, ui))
    };
    let timeline = timeline(root, review, shown, current.as_ref(), ui);
    column().flex_1().gap(rem(GAP)).child(top).child(timeline)
}

/// The group the queue holds, while it holds one.
fn queue_group<'a>(review: &Review, shown: &'a Shown) -> Option<&'a GroupView> {
    shown
        .groups
        .iter()
        .find(|group| Some(&group.group) == review.queue.as_ref())
        .filter(|group| group.group.step() == review.step())
}

#[expect(
    clippy::too_many_lines,
    reason = "The queue stacks the draft's length, its filter and its suggestions."
)]
fn list(
    review: &Review,
    shown: &Shown,
    queue: &[usize],
    current: Option<&Current>,
    rules: &Rules,
    ui: &mut Ui,
) -> gpui::Div {
    let scheme = ui.scheme;
    let back = ui.button(
        "cleanup-all-groups",
        "All groups",
        ButtonVariant::Tonal,
        |root, _, cx| root.cleanup_go(Screen::Groups, cx),
    );
    let group = queue_group(review, shown);
    let step = review.step();
    let later = shown.sum(step, |group| group.later);
    let several = shown.of(step).count() > 1;
    let mut options = Vec::new();
    // A type that is one group needs no tab for it.
    let all = if several {
        if let Some(group) = group {
            options.push((group.group.short_name(), Show::Group));
        }
        Show::All
    } else {
        review.show_all()
    };
    let found = shown.sum(step, |group| group.entries.len());
    let open = shown.sum(step, |group| group.open);
    options.push((format!("All {}", count(found)), all));
    options.push((format!("Open {}", count(open)), Show::Open));
    if later > 0 {
        options.push((format!("Later {}", count(later)), Show::Later));
    }
    let selected = options.iter().position(|(_, show)| *show == review.show);
    let tabs = ui.segments(
        "cleanup-queue",
        "Show",
        options,
        selected,
        |root, show, cx| root.set_cleanup_show(show, cx),
    );
    let rows: Vec<_> = queue
        .iter()
        .filter_map(|&index| {
            let on = current.is_some_and(|current| current.index == index);
            let state = review.session.state(index, rules)?;
            let (start, end) = review.session.cut_range(index, rules);
            let name = review.session.entries[index].title();
            let place = format!("{}, {}", shown.timecode(start), status(state));
            Some(
                ui.row(
                    format!("cleanup-row-{index}"),
                    format!("{name}, {place}"),
                    on,
                    move |root, _, cx| root.open_entry(index, None, cx),
                )
                .gap(rem(12.0))
                .min_h(rem(54.0))
                .px(rem(10.0))
                .py(rem(6.0))
                .child(mark(state, on, &scheme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .m3_type(typography::LABEL_LARGE)
                                .child(name),
                        )
                        .child(sub(place, on, &scheme)),
                )
                .child(div().flex_none().child(length(end - start))),
            )
        })
        .collect();
    let empty = rows
        .is_empty()
        .then(|| m3::caption("Nothing here", &scheme).px(rem(8.0)));
    let name = match group {
        Some(group) if review.show == Show::Group => group.name.clone(),
        _ => step.name().to_owned(),
    };
    let steps = shown.steps();
    let place = steps
        .iter()
        .position(|&it| it == step)
        .filter(|_| steps.len() > 1)
        .map(|at| m3::caption(format!("Step {} of {}", at + 1, steps.len()), &scheme));
    let cut = shown.whole - shown.now > 0.001;
    pane(&scheme)
        .flex_none()
        .w(rem(LEFT))
        .child(back.justify_start())
        .child(
            div()
                .flex_none()
                .children(place)
                .child(div().truncate().m3_type(typography::TIMECODE).child(name))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(rem(4.0))
                        .mt(rem(8.0))
                        .child("V1")
                        .child(
                            div()
                                .m3_type(typography::TITLE_LARGE)
                                .child(length(shown.now)),
                        )
                        .child(m3::caption(
                            if cut {
                                format!("was {}", length(shown.whole))
                            } else {
                                "nothing cut yet".to_owned()
                            },
                            &scheme,
                        )),
                )
                .child(
                    bar(
                        [(shown.now / shown.whole.max(0.1), scheme.primary)],
                        6.0,
                        &scheme,
                    )
                    .mt(rem(6.0)),
                ),
        )
        .child(tabs.flex_none())
        .child(
            scroll("cleanup-queue-rows")
                .mx(rem(-8.0))
                .gap(rem(2.0))
                .children(rows)
                .children(empty),
        )
}

// ---- Player

fn player(
    root: &ScissorsRoot,
    review: &Review,
    shown: &Shown,
    current: &Current,
    ui: &mut Ui,
) -> gpui::Div {
    let scheme = ui.scheme;
    let cutting = review.is_playing(Play::Cut);
    let over = overlay(review, shown.time, current);
    let picture = ui
        .frame(root, &shown.layout, shown.time, scheme.surface)
        .child(corner_tag(shown.timecode(shown.time), &scheme))
        .children(over.map(|text| title_tag(text, &scheme)));
    let hint = ui.key_hint("P", true);
    let cut = ui
        .play(
            "cleanup-preview-cut",
            "Preview cut",
            cutting,
            ButtonVariant::Filled,
            |root, _, cx| root.play_entry(true, cx),
        )
        .children(hint);
    let hint = ui.key_hint("O", false);
    let original = ui
        .play(
            "cleanup-play-original",
            "Play original",
            review.is_playing(Play::Original),
            ButtonVariant::Tonal,
            |root, _, cx| root.play_entry(false, cx),
        )
        .children(hint);
    let speeds = ui.speeds(root.preview_ui.playback_rate);
    let skips = if cutting {
        vec![current.range]
    } else {
        Vec::new()
    };
    let width = ui.room(2.0f32.mul_add(GAP, LEFT + SIDE));
    let decided = review.session.decision(current.entry.key);
    let decisions: Vec<_> = DECISIONS
        .into_iter()
        .map(|(id, name, key, state, fate, share)| {
            let on = decided == Some(fate);
            let enabled = fate != Fate::Remove || current.state != State::Held;
            let hint = ui.key_hint(key, on);
            let mut button = decision(id, name, state, (on, enabled), ui, move |root, _, cx| {
                root.decide_entry(fate, cx);
            })
            .h(rem(52.0))
            .flex_basis(rem(0.0))
            .min_w_0()
            .children(hint);
            button.style().flex_grow = Some(share);
            button
        })
        .collect();
    column()
        .flex_1()
        .min_w_0()
        .gap(rem(10.0))
        .child(stage(picture))
        .child(shown.caption(review, &skips, width, ui))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(rem(CONTROL_GAP))
                .child(halves(cut, original).flex_1())
                .child(speeds),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(rem(CONTROL_GAP))
                .children(decisions),
        )
}

/// What the picture is, while a suggestion plays.
fn overlay(review: &Review, time: f64, current: &Current) -> Option<&'static str> {
    let (start, end) = current.range;
    if review.is_playing(Play::Cut) {
        return Some(if time < start {
            "Before the cut"
        } else {
            "After the cut"
        });
    }
    review.is_playing(Play::Original).then(|| {
        if time < start || time >= end {
            return "Original";
        }
        match current.entry.kind {
            Kind::Pause => "In the pause",
            Kind::Filler => "The word",
            Kind::Unsure => "The sound",
        }
    })
}

// ---- Why

/// Why the scan suggests it, in plain words.
fn reason(review: &Review, shown: &Shown, current: &Current) -> String {
    let clip = shown
        .clips
        .iter()
        .find(|clip| clip.id == current.entry.item.clip)
        .map_or("this clip", |clip| clip.name.as_str());
    let kind = match &current.entry.item.finding {
        Finding::Gap => {
            return format!("There is nothing on V1 here. {clip} moves up when the gap goes.");
        }
        Finding::Audio { kind, .. } => kind,
    };
    match kind {
        AudioKind::Pause => {
            format!("Nobody speaks in {clip} here. The picture jumps a little when it goes.")
        }
        AudioKind::Filler(_) => {
            let group = current.entry.group();
            let said = shown
                .groups
                .iter()
                .find(|view| view.group == group)
                .map_or(1, |view| view.entries.len());
            if said == 1 {
                "You asked to find this word. It is said once in these clips.".into()
            } else {
                format!(
                    "You asked to find this word. It is said {} times in these clips.",
                    count(said)
                )
            }
        }
        AudioKind::Hesitation => {
            let heard = review.session.around(current.index, 0).inside;
            if heard == "…" {
                "It is a sound by itself, but it is too short to be certain.".into()
            } else {
                format!("It sounds like “{heard}”, but it is too short to be certain.")
            }
        }
        AudioKind::Restart(_) => {
            "It is said, dropped and said again. That can be on purpose, so it is not certain."
                .into()
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "The panel shows one suggestion with everything that explains it."
)]
fn why(
    root: &ScissorsRoot,
    review: &Review,
    shown: &Shown,
    current: &Current,
    ui: &mut Ui,
) -> gpui::Div {
    let scheme = ui.scheme;
    let open = shown.open();
    let welcome = (review.welcome && open > 0).then(|| {
        let close = ui.button(
            "cleanup-got-it",
            "Got it",
            ButtonVariant::Text,
            |root, _, _| {
                if let Some(review) = root.review_mut() {
                    review.welcome = false;
                }
            },
        );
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
                        "Welcome back. You stopped here, with {} to decide.",
                        count(open)
                    )),
            )
            .child(close.flex_none())
    });
    let kind = match current.entry.kind {
        Kind::Pause => "Pause",
        Kind::Filler => "Filler word",
        Kind::Unsure => "Not sure what this is",
    };
    let (start, end) = current.range;
    let held = (current.state == State::Held).then(|| {
        m3::Notice::new(
            "cleanup-held",
            "Listen to it first. Play the original or the cut, then you can mark it.",
        )
        .build(&scheme)
    });
    let tokens = review.session.near(current.index);
    let nearby = (review.session.transcribed && !tokens.is_empty()).then(|| {
        let rtl = review.session.entry_paragraph[current.index]
            .is_some_and(|index| review.session.paragraphs[index].rtl);
        let width = rem(2.0f32.mul_add(-PANE_PADDING, SIDE) + 8.0);
        let words = words::Passage {
            review,
            rules: &root.project.cleanup.rules,
            tokens: &tokens,
            id: review.session.paragraphs.len(),
            rtl,
            heard: review.playing.as_ref().map(|_| shown.time),
            joined: review.is_playing(Play::Cut),
        }
        .draw(width.to_pixels(ui.window.rem_size()), NEARBY, ui);
        div().flex_none().mx(rem(-4.0)).child(words)
    });
    let group = shown
        .groups
        .iter()
        .find(|view| view.group == current.entry.group())
        .filter(|view| view.entries.len() > 1 && !view.group.unsure());
    let together = group.map(|view| {
        let number = match view.entries.len() {
            2 => "Both".to_owned(),
            number => format!("All {}", count(number)),
        };
        let name = match view.group {
            Group::Pauses => "pauses",
            _ => view.name.as_str(),
        };
        let mut every = |id, name, state, fate: Fate| {
            let view = view.clone();
            let on = view.all(fate);
            decision(id, name, state, (on, true), ui, move |root, _, cx| {
                root.decide_group(&view, fate, cx);
            })
            .h(rem(44.0))
        };
        let keep = every("cleanup-keep-all", "Keep all", State::Keep, Fate::Keep);
        let remove = every("cleanup-mark-all", "Mark all", State::Remove, Fate::Remove);
        labeled(format!("{number} {name}"), &scheme).child(halves(keep, remove))
    });
    let shorten = (current.entry.kind == Kind::Pause)
        .then(|| shorten(root, "Leave 0.2 s of each pause", ui).flex_none());
    let (at, all) = current.place;
    pane(&scheme).flex_none().w(rem(SIDE)).child(
        scroll("cleanup-why")
            // Room for the outline around the current word.
            .mx(rem(-8.0))
            .px(rem(8.0))
            .gap(rem(16.0))
            .children(welcome)
            .child(
                div()
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(m3::caption(kind, &scheme))
                            .child(m3::caption(
                                format!("{} of {}", count(at), count(all)),
                                &scheme,
                            )),
                    )
                    .child(title(current.entry.title()))
                    .child(
                        div()
                            .flex()
                            .gap(rem(4.0))
                            .mt(rem(4.0))
                            .child(m3::caption(
                                format!(
                                    "{} to {}, could save",
                                    shown.timecode(start),
                                    shown.timecode(end)
                                ),
                                &scheme,
                            ))
                            .child(
                                div()
                                    .m3_type(typography::LABEL_MEDIUM)
                                    .child(length(end - start)),
                            ),
                    ),
            )
            .child(div().flex_none().child(reason(review, shown, current)))
            .children(held)
            .children(nearby)
            .children(together)
            .children(shorten),
    )
}

// ---- Decided

fn summary(review: &Review, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let current = review.step();
    let sum = |part| shown.sum(current, part);
    let rows: Vec<_> = [
        ("Marked for removal", State::Remove, sum(|it| it.remove)),
        ("Kept", State::Keep, sum(|it| it.keep)),
        ("Saved for later", State::Later, sum(|it| it.later)),
    ]
    .into_iter()
    .filter(|(.., number)| *number > 0)
    .map(|(name, state, number)| {
        let name = div()
            .flex()
            .items_center()
            .gap(rem(12.0))
            .child(mark(state, false, &scheme))
            .child(name);
        step(name, count(number), false, false, &scheme)
    })
    .collect();
    let main = go_on(review, shown, ui);
    let groups = ui.button(
        "cleanup-other-groups",
        "All groups",
        ButtonVariant::Tonal,
        |root, _, cx| root.cleanup_go(Screen::Groups, cx),
    );
    let stop = ui.button(
        "cleanup-stop",
        "Stop for now",
        ButtonVariant::Tonal,
        |root, _, cx| root.close_cleanup(false, cx),
    );
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .child(
            column()
                .w(rem(480.0))
                .max_w_full()
                .gap(rem(20.0))
                .child(
                    div()
                        .child(
                            div()
                                .text_color(color(scheme.on_surface_variant))
                                .child("Decided"),
                        )
                        .child(
                            div()
                                .m3_type(typography::HEADLINE_MEDIUM)
                                .child(current.name()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(rem(14.0))
                        .child(
                            div()
                                .m3_type(typography::DISPLAY_LARGE)
                                .text_size(rem(56.0))
                                .line_height(rem(56.0))
                                .child(length(shown.now)),
                        )
                        .child(
                            div()
                                .pb(rem(5.0))
                                .text_color(color(scheme.on_surface_variant))
                                .child(format!("V1 now, it was {}", length(shown.whole))),
                        ),
                )
                .child(column().gap(rem(CONTROL_GAP)).children(rows))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(rem(CONTROL_GAP))
                        .child(main.px(rem(20.0)).max_w_full())
                        .child(groups)
                        .child(stop),
                )
                .child(m3::caption(
                    "Everything is saved with the project. You can close Scissors and come back to this exact place.",
                    &scheme,
                )),
        )
}

/// Goes on with what is left to decide, or to the draft.
fn go_on(review: &Review, shown: &Shown, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    if let Some(next) = shown.next_group(review) {
        let group = next.group.clone();
        ui.button(
            "cleanup-next-group",
            // A new type starts with its first word, but it is the type that comes next.
            format!(
                "Next: {}",
                if next.group.step() == review.step() {
                    next.name.as_str()
                } else {
                    next.group.step().name()
                }
            ),
            ButtonVariant::Filled,
            move |root, _, cx| root.review_group(group.clone(), cx),
        )
    } else {
        to_draft(ui)
    }
}

// ---- Timeline

/// The stretch of V1 the timeline shows.
fn window(shown: &Shown, zoom: Zoom, current: &Current) -> (f64, f64) {
    let whole = shown.whole.max(0.1);
    let (start, end) = current.range;
    match zoom {
        Zoom::Cut => {
            let room = ((end - start) * 0.7).max(1.6);
            ((start - room).max(0.0), (end + room).min(whole))
        }
        Zoom::Clip => shown
            .clips
            .iter()
            .find(|clip| clip.id == current.entry.item.clip)
            .map_or((0.0, whole), |clip| (clip.start.min(start), clip.end)),
        Zoom::Track => (0.0, whole),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "One lane layers the footage, sound, words, cuts, grips and the playhead."
)]
fn timeline(
    root: &ScissorsRoot,
    review: &Review,
    shown: &Shown,
    current: Option<&Current>,
    ui: &mut Ui,
) -> gpui::Div {
    const FILM: f32 = 56.0;
    const SOUND: f32 = 36.0;
    const SPEECH: f32 = 24.0;
    let scheme = ui.scheme;
    let zoom = current.map_or(Zoom::Track, |_| review.zoom);
    let window = current.map_or_else(
        || (0.0, shown.whole.max(0.1)),
        |current| window(shown, zoom, current),
    );
    let span = (window.1 - window.0).max(0.001);
    let at = |time: f64| (time - window.0) / span;
    let refinable = current.filter(|current| review.session.refinable(current.index));
    let edges = refinable.map(|current| edges(review, shown, current, ui));
    let zooms = [
        ("Cut", Zoom::Cut),
        ("Clip", Zoom::Clip),
        ("V1", Zoom::Track),
    ];
    // With no suggestion to look at, there is only V1 to show.
    let zooms = if review.current.is_some() {
        &zooms[..]
    } else {
        &zooms[2..]
    };
    let options = zooms
        .iter()
        .map(|(name, zoom)| ((*name).to_owned(), *zoom))
        .collect();
    let zooms = ui
        .segments(
            "cleanup-zoom",
            "Show on the timeline",
            options,
            zooms.iter().position(|(_, it)| *it == zoom),
            |root, zoom, _| {
                if let Some(review) = root.review_mut() {
                    review.zoom = zoom;
                    // After the last decision, looking closer goes back to that suggestion.
                    review.finished &= zoom == Zoom::Track;
                }
            },
        )
        .w_auto();
    let area = root.project.cleanup.lanes.cut.clone();
    let marks: Vec<_> = ticks(window.0, window.1, 9.0, 0.25)
        .into_iter()
        .map(|time| tick(at(time), shown.timecode(time), &scheme))
        .collect();
    let seek = move |root: &mut ScissorsRoot, at: f64, cx: &mut Context<ScissorsRoot>| {
        root.seek_cleanup(at.mul_add(span, window.0), cx);
    };
    let place = (at(shown.time).clamp(0.0, 1.0), EDGE_STEP / span);
    let ruler = scrubbed(
        div()
            .id("cleanup-cut-ruler")
            .debug_selector(|| "cleanup-cut-ruler".into())
            .relative()
            .flex_none()
            .h(rem(22.0))
            .children(marks),
        "Playhead",
        shown.timecode(shown.time),
        &area,
        place,
        ui,
        seek,
    );
    let film = ui.film(&shown.layout, window, zoom == Zoom::Cut);
    let stills = stills(shown, window, &scheme);
    let wave = ui.wave(&shown.layout, window);
    let said = (span < WORDS && review.session.transcribed).then(|| {
        said(
            review,
            window,
            current.map(|current| current.range),
            &scheme,
        )
    });
    let height = FILM + SOUND + if said.is_some() { SPEECH } else { 0.0 };
    let bands = strip::bands(
        root,
        review,
        window,
        current.map(|current| current.index),
        |_| false,
        shown,
        ui,
    )
    .into_iter()
    .map(|band| band.top_0().bottom_0());
    let now = current.map(|current| current_band(current.state, current.range, window, &scheme));
    let grips: Vec<_> = refinable
        .filter(|_| zoom == Zoom::Cut)
        .into_iter()
        .flat_map(|current| {
            [
                ("cleanup-grip-start", true, current.range.0),
                ("cleanup-grip-end", false, current.range.1),
            ]
        })
        .map(|(id, start, time)| {
            grip(
                id,
                start,
                (at(time), shown.timecode(time)),
                NUDGE,
                ui,
                move |root, step, cx| root.move_cleanup_edge(start, time + step, cx),
            )
        })
        .collect();
    let visible = shown.time >= window.0 && shown.time <= window.1;
    let dragged = area.clone();
    let lane = scrubbed(
        div()
            .id("cleanup-cut-lane")
            .debug_selector(|| "cleanup-cut-lane".into())
            .relative()
            .flex_none()
            .h(rem(height))
            .rounded(rem(shape::CORNER_SMALL))
            .bg(color(scheme.lane))
            .child(measured(&area))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(rem(FILM))
                    .overflow_hidden()
                    .children(film)
                    .children(stills)
                    .child(filmstrip::corner_mask(
                        color(scheme.surface_container_low),
                        shape::CORNER_SMALL,
                        false,
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(rem(FILM))
                    .left_0()
                    .right_0()
                    .h(rem(SOUND))
                    .overflow_hidden()
                    .children(wave),
            )
            .children(said.map(|said| said.absolute().bottom_0().left_0().right_0().h(rem(SPEECH))))
            .children(bands)
            .children(now)
            .children(grips)
            .when(visible, |lane| {
                lane.child(playhead(at(shown.time), &scheme))
            }),
        "Timeline around the cut",
        shown.timecode(shown.time),
        &area,
        place,
        ui,
        seek,
    )
    .on_drag_move(
        ui.cx
            .listener(move |root, event: &DragMoveEvent<EdgeDrag>, _, cx| {
                let start = event.drag(cx).start;
                if let Some(at) = along(&dragged, event.event.position) {
                    root.move_cleanup_edge(start, at.mul_add(span, window.0), cx);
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
                .children(edges)
                .child(grow())
                .child(m3::caption("Show", &scheme))
                .child(div().flex_none().child(zooms)),
        )
        .child(ruler)
        .child(lane)
}

/// Images on V1, which have no film to cut from.
fn stills(shown: &Shown, window: (f64, f64), scheme: &ColorScheme) -> Vec<gpui::Div> {
    let divider = color(scheme.media_scrim.with_alpha(0.5));
    shown
        .clips
        .iter()
        .filter(|clip| clip.image && clip.end > window.0 && clip.start < window.1)
        .map(|clip| {
            let path = std::path::Path::new(&clip.path);
            placed(div(), (clip.start, clip.end), window)
                .top_0()
                .bottom_0()
                .overflow_hidden()
                .child(filmstrip::still(path, 56.0, divider))
        })
        .collect()
}

/// The words under their sound. Those that go are bold.
fn said(
    review: &Review,
    window: (f64, f64),
    cut: Option<(f64, f64)>,
    scheme: &ColorScheme,
) -> gpui::Div {
    let words = review
        .session
        .words
        .iter()
        .filter(|word| word.end > window.0 && word.start < window.1)
        .map(|word| {
            let middle = f64::midpoint(word.start, word.end);
            let gone = cut.is_some_and(|(start, end)| start <= middle && middle <= end);
            placed(div(), (word.start, word.end), window)
                .top_0()
                .h_full()
                .flex()
                .items_center()
                .pl(rem(4.0))
                .border_l_1()
                .border_color(color(scheme.surface_container_highest))
                .whitespace_nowrap()
                .overflow_hidden()
                .m3_type(typography::LABEL_SMALL)
                .map(|label| {
                    if gone {
                        label.font_weight(gpui::FontWeight::BOLD)
                    } else {
                        label
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(color(scheme.on_surface_variant))
                    }
                })
                .child(word.text.clone())
        });
    div().overflow_hidden().children(words)
}

/// Where the cut starts and ends, with buttons that move either by a tenth of a second.
fn edges(review: &Review, shown: &Shown, current: &Current, ui: &mut Ui) -> gpui::Div {
    let (start, end) = current.range;
    let mut nudge = |name, start, time| {
        let ids = if start {
            ("cleanup-start-earlier", "cleanup-start-later")
        } else {
            ("cleanup-end-earlier", "cleanup-end-later")
        };
        nudger(
            ids,
            name,
            "a tenth of a second",
            shown.timecode(time),
            ui,
            move |root, forward, cx| {
                let step = if forward { EDGE_STEP } else { -EDGE_STEP };
                root.move_cleanup_edge(start, time + step, cx);
            },
        )
    };
    let starts = nudge("Starts", true, start);
    let ends = nudge("Ends", false, end);
    let reset = review.session.refined(current.index).then(|| {
        ui.button(
            "cleanup-reset-edges",
            "Reset edges",
            ButtonVariant::Text,
            |root, _, cx| root.reset_cleanup_edges(cx),
        )
    });
    div()
        .flex()
        .gap(rem(CONTROL_GAP))
        .child(starts)
        .child(ends)
        .children(reset)
}

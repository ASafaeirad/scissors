//! Every section with how far it is, and the full recording to move their boundaries on.
use super::*;

const SIDE: f32 = 380.0;
/// Small and large steps of a boundary's arrow keys, in seconds.
const NUDGE: (f64, f64) = (5.0, 60.0);

pub(super) fn screen(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let list = list(root, shown, ui);
    let side = side(root, shown, ui);
    let strip = strip(root, shown, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(columns().child(list).child(side))
        .child(strip)
}

fn list(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let views = &shown.views;
    let filter = root.project.livestream.list;
    let reviewed = views
        .iter()
        .filter(|view| view.progress == model::Progress::Done)
        .count();
    let options = Filter::ALL
        .into_iter()
        .map(|filter| {
            let name = match filter {
                Filter::All => format!("All {}", views.len()),
                Filter::Open => format!("To review {}", views.len() - reviewed),
                Filter::Later => format!("Saved for later {}", shown.edit.saved_for_later()),
            };
            (name, filter)
        })
        .collect();
    let tabs = ui
        .segments(
            "livestream-list",
            "Show",
            options,
            Filter::ALL.iter().position(|it| *it == filter),
            |root, filter, _| root.project.livestream.list = filter,
        )
        .w_auto();
    let changed = changed(root, shown, ui);
    let rows: Vec<_> = if filter == Filter::Later {
        saved(shown, ui)
    } else {
        let longest = views.iter().map(SectionView::length).fold(1.0, f64::max);
        views
            .iter()
            .filter(|view| filter == Filter::All || view.progress != model::Progress::Done)
            .map(|view| section(root, shown, view, longest, ui))
            .collect()
    };
    let empty = rows.is_empty().then(|| {
        m3::caption(
            if filter == Filter::Later {
                "Nothing saved for later. When you are unsure about a cut, it waits here."
            } else {
                "Every section is reviewed."
            },
            &scheme,
        )
    });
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
                    heading(format!(
                        "{}, {reviewed} reviewed",
                        many(views.len(), "section", "sections")
                    ))
                    .flex_1(),
                )
                .child(div().flex_none().child(tabs)),
        )
        .children(changed)
        .child(
            scroll("livestream-sections")
                .gap(rem(4.0))
                .children(rows)
                .children(empty),
        )
}

/// What to do about sections that were edited on the timeline since the scan.
fn changed(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> Option<gpui::Stateful<gpui::Div>> {
    if root.project.livestream.needs_rescan {
        let setup = ui.button(
            "livestream-rescan",
            "Choose recordings",
            ButtonVariant::Tonal,
            |root, _, cx| root.open_livestream_setup(cx),
        );
        return Some(m3::Notice::new("livestream-ambiguous","A trim added footage or made split clips overlap. Scan the current recordings before applying cuts.").action(setup).build(&ui.scheme));
    }
    let count = shown
        .views
        .iter()
        .filter(|view| shown.is_changed(view))
        .count();
    if count == 0 {
        return None;
    }
    let running = root.project.livestream.scanning.is_some();
    let label = if running && root.project.livestream.rechecking {
        "Checking".to_owned()
    } else {
        format!("Check {} again", many(count, "section", "sections"))
    };
    let button = Button::new("livestream-recheck", label, ButtonVariant::Filled);
    let button = ui.press(
        button,
        "livestream-recheck",
        !running && !root.is_processing,
        |root, _, cx| root.recheck_livestream(cx),
    );
    let rest = shown.views.len() - count;
    let text = match rest {
        0 => "Your decisions are kept where the footage is still there.".to_owned(),
        1 => "Your decisions in the other section still fit.".to_owned(),
        rest => format!("Your decisions in the other {rest} sections still fit."),
    };
    Some(
        m3::Notice::new("livestream-changed", text)
            .title(format!(
                "{} edited on the timeline since the scan",
                many(count, "section was", "sections were")
            ))
            .action(button)
            .beside()
            .build(&ui.scheme),
    )
}

/// The first line of a row and the muted one under it.
fn names(title: &str, text: String, selected: bool, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .child(heading(title.to_owned()))
        .child(sub(text, selected, scheme))
}

#[expect(
    clippy::too_many_lines,
    reason = "The row lays out one section from its number to its progress."
)]
fn section(
    root: &ScissorsRoot,
    shown: &Shown,
    view: &SectionView,
    longest: f64,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let selected = view.index == shown.section;
    let status = if shown.is_changed(view) {
        "Timeline changed".to_owned()
    } else if !view.ready {
        let running = root.project.livestream.scanning.is_some();
        if running {
            "Still scanning"
        } else {
            "Not scanned yet"
        }
        .to_owned()
    } else {
        match view.progress {
            model::Progress::Done => "Reviewed".to_owned(),
            model::Progress::Begun if view.open > 0 => format!("{} to decide", view.open),
            _ => "Not started".to_owned(),
        }
    };
    let tint = if selected {
        scheme.primary
    } else {
        scheme.surface_container_low
    };
    let picture = ui.thumbnail(&shown.layout, view.start + 1.0, (104.0, 58.0), tint);
    let ink = color(if selected {
        scheme.on_primary
    } else {
        scheme.on_surface
    });
    let id = view.id;
    ui.row(
        format!("livestream-section-{}", view.index),
        format!("Section {}, {}, {status}", view.index + 1, view.title),
        selected,
        move |root, _, cx| root.select_livestream_section(id, cx),
    )
    .gap(rem(16.0))
    .min_h(rem(72.0))
    .pl(rem(12.0))
    .pr(rem(14.0))
    .py(rem(6.0))
    .child(
        div()
            .flex_none()
            .w(rem(24.0))
            .when(!selected, |number| {
                number.text_color(color(scheme.on_surface_variant))
            })
            .child(format!("{:02}", view.index + 1)),
    )
    .child(picture)
    .child(names(
        &view.title,
        format!("{} to {}", clock(view.start), clock(view.end)),
        selected,
        &scheme,
    ))
    .child(
        div()
            .flex_none()
            .w(rem(170.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(rem(4.0))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(length(view.draft)),
                    )
                    .child(sub(
                        format!("of {}", length(view.length())),
                        selected,
                        &scheme,
                    )),
            )
            // What stays is solid, what goes is striped.
            .child(
                div()
                    .mt(rem(6.0))
                    .h(rem(6.0))
                    .min_w(rem(4.0))
                    .w(fraction(view.length() / longest))
                    .rounded(rem(3.0))
                    .overflow_hidden()
                    .bg(gpui::pattern_slash(ink, 1.5, 3.5))
                    .child(
                        div()
                            .h_full()
                            .rounded(rem(3.0))
                            .w(fraction(view.draft / view.length().max(1.0)))
                            .bg(ink),
                    ),
            ),
    )
    .child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(8.0))
            .w(rem(150.0))
            .child(progress_box(view.progress, selected, &scheme))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .m3_type(typography::LABEL_LARGE)
                            .child(status),
                    )
                    .when(view.later > 0, |status| {
                        status.child(sub(format!("{} for later", view.later), selected, &scheme))
                    }),
            ),
    )
}

/// Every suggestion saved for later, in any section.
fn saved(shown: &Shown, ui: &mut Ui) -> Vec<gpui::Stateful<gpui::Div>> {
    let scheme = ui.scheme;
    let edit = &shown.edit;
    let later = |cut: &Cut| cut.decision == Some(Decision::Later);
    edit.cuts
        .iter()
        .enumerate()
        .filter(|(_, cut)| later(cut))
        .map(|(index, cut)| {
            let start = cut.range().0;
            let title = shown
                .views
                .iter()
                .find(|view| view.cuts.contains(&index))
                .map_or("", |view| view.title.as_str());
            let picture = ui.thumbnail(
                &shown.layout,
                start + 1.0,
                (104.0, 58.0),
                scheme.surface_container_low,
            );
            let id = cut.id;
            ui.row(
                format!("livestream-saved-{index}"),
                format!("{}, decide now", cut.title),
                false,
                move |root, _, cx| root.open_livestream_cut(id, false, cx),
            )
            .gap(rem(16.0))
            .min_h(rem(72.0))
            .pl(rem(12.0))
            .pr(rem(14.0))
            .py(rem(6.0))
            .child(mark(State::Later, false, &scheme))
            .child(picture)
            .child(names(
                &cut.title,
                format!("{title}, {}", clock(start)),
                false,
                &scheme,
            ))
            .child(
                sub(
                    format!("could save {}", length(cut.length())),
                    false,
                    &scheme,
                )
                .flex_none(),
            )
            .child(
                div()
                    .flex_none()
                    .m3_type(typography::LABEL_LARGE)
                    .child("Decide now"),
            )
        })
        .collect()
}

#[expect(
    clippy::too_many_lines,
    reason = "The panel shows one section with everything that can be done to it."
)]
fn side(root: &mut ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let view = shown.section();
    let id = view.id;
    let kinds: Vec<_> = model::Kind::ALL
        .into_iter()
        .filter_map(|kind| {
            let count = view
                .cuts
                .iter()
                .filter(|&&index| shown.edit.cuts[index].kind == kind)
                .count();
            (count > 0).then(|| div().child(format!("{} {count}", kind.label())))
        })
        .collect();
    let none = kinds.is_empty().then(|| div().child("No suggestions"));
    let review = match view.progress {
        model::Progress::Done => "Open again",
        model::Progress::Begun if view.open < view.cuts.len() => "Continue review",
        _ => "Review section",
    };
    let review = Button::new("livestream-review", review, ButtonVariant::Tonal);
    let review = ui
        .press(
            review,
            "livestream-review",
            view.ready,
            move |root, _, cx| {
                root.review_livestream_section(id, cx);
            },
        )
        .flex_1();
    let play = ui
        .play(
            "livestream-play-section",
            "Play section",
            shown.is_playing(Play::Section),
            ButtonVariant::Tonal,
            |root, _, cx| root.play_livestream_section(cx),
        )
        .flex_1();
    let name = if root.project.livestream.naming.is_some() {
        rename(root, ui)
    } else {
        div()
            .flex_none()
            .child(m3::caption(
                format!(
                    "Section {}, {} to {}",
                    view.index + 1,
                    clock(view.start),
                    clock(view.end)
                ),
                &scheme,
            ))
            .child(title(view.title.clone()))
    };
    let picture = ui
        .frame(
            root,
            &shown.layout,
            shown.time,
            scheme.surface_container_low,
        )
        .flex_none()
        .child(corner_tag(clock(shown.time), &scheme));
    let controls = controls(shown, ui);
    pane(&scheme)
        .flex_none()
        .w(rem(SIDE))
        .child(picture)
        .child(name)
        .child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .gap_x(rem(16.0))
                .gap_y(rem(4.0))
                .m3_type(typography::BODY_SMALL)
                .text_color(color(scheme.on_surface_variant))
                .child(
                    div()
                        .flex()
                        .gap(rem(4.0))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(color(scheme.on_surface))
                                .child(length(view.draft)),
                        )
                        .child(format!("of {}", length(view.length()))),
                )
                .children(kinds)
                .children(none),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .gap(rem(CONTROL_GAP))
                .child(review)
                .child(play),
        )
        .child(grow())
        .child(controls)
}

fn rename(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let kind = LivestreamField::Section;
    let empty = root.livestream_draft(kind).trim().is_empty();
    let field = setup::field(root, kind, "livestream-name", "Section name", ui);
    let save = Button::new("livestream-save-name", "Save", ButtonVariant::Filled);
    let save = ui.press(save, "livestream-save-name", !empty, move |root, _, cx| {
        root.commit_livestream_draft(kind, cx);
    });
    div()
        .flex()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .child(div().flex_1().min_w_0().child(field))
        .child(save)
}

fn controls(shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let view = shown.section();
    let name = view.title.clone();
    let rename = Button::new("livestream-rename", "Rename", ButtonVariant::Tonal);
    let split = Button::new("livestream-split", "Split here", ButtonVariant::Tonal);
    let merge = Button::new("livestream-merge", "Merge next", ButtonVariant::Tonal);
    let buttons = [
        ui.press(
            rename,
            "livestream-rename",
            true,
            move |root, window, cx| {
                root.start_livestream_text(LivestreamField::Section, &name, window, cx);
            },
        ),
        ui.press(
            split,
            "livestream-split",
            splits(view, shown.time),
            |root, _, _| root.split_livestream_section(),
        ),
        ui.press(
            merge,
            "livestream-merge",
            view.index + 1 < shown.views.len(),
            |root, _, _| root.merge_livestream_section(),
        ),
    ];
    div()
        .flex()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .children(buttons.map(|button| button.flex_1().min_w_0().px(rem(8.0))))
}

fn strip(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let whole = shown.edit.duration.max(1.0);
    let area = root.project.livestream.lanes.sections.clone();
    let marks = ticks(0.0, whole, 7.0)
        .into_iter()
        .map(|time| tick(time / whole, clock(time), &scheme));
    let ruler = scrubbed(
        div()
            .id("livestream-sections-ruler")
            .debug_selector(|| "livestream-sections-ruler".into())
            .relative()
            .flex_none()
            .h(rem(22.0))
            .child(measured(&area))
            .children(marks),
        "Position in the recording",
        clock(shown.time),
        &area,
        (shown.time / whole, 1.0 / whole),
        ui,
        move |root, at, cx| {
            let time = at * whole;
            let section = root.project.livestream.edit().and_then(|edit| {
                edit.sections
                    .iter()
                    .rfind(|section| section.start <= time)
                    .map(|section| section.id)
            });
            if let Some(section) = section {
                if root.project.livestream.place.section != section {
                    root.project.livestream.naming = None;
                }
                root.project.livestream.place.section = section;
            }
            root.seek_livestream(time, cx);
        },
    );
    let pieces: Vec<_> = shown
        .views
        .iter()
        .map(|view| piece(shown, view, whole, ui))
        .collect();
    let bands: Vec<_> = shown
        .edit
        .cuts
        .iter()
        .enumerate()
        .map(|(index, cut)| {
            cut_band(&shown.edit, index, cut, (0.0, whole), ui)
                .top(rem(28.0))
                .bottom_0()
        })
        .collect();
    let boundaries: Vec<_> = shown
        .views
        .iter()
        .skip(1)
        .map(|view| boundary(view, whole, ui))
        .collect();
    let lane = div()
        .id("livestream-sections-lane")
        .relative()
        .flex_none()
        .h(rem(68.0))
        .children(pieces)
        .children(bands)
        .children(boundaries)
        .child(playhead(shown.time / whole, &scheme))
        .on_drag_move(ui.cx.listener({
            move |root, event: &DragMoveEvent<BoundaryDrag>, _, cx| {
                let index = event.drag(cx).0;
                if let Some(at) = along(&area, event.event.position) {
                    move_boundary(root, index, at * whole);
                    cx.notify();
                }
            }
        }));
    pane(&scheme)
        .flex_none()
        .gap(rem(6.0))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_between()
                .child(m3::caption(
                    "Full recording. Drag a line between two sections to move it.",
                    &scheme,
                ))
                .child(
                    div()
                        .m3_type(typography::LABEL_MEDIUM)
                        .child(clock(shown.time)),
                ),
        )
        .child(ruler)
        .child(lane)
}

fn move_boundary(root: &mut ScissorsRoot, index: usize, time: f64) {
    if let Some(edit) = root.project.livestream.edit_mut() {
        edit.move_section(index, time.round());
    }
}

fn piece(shown: &Shown, view: &SectionView, whole: f64, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let selected = view.index == shown.section;
    let film = ui.film(&shown.layout, (view.start, view.end), false);
    let id = view.id;
    let selector = format!("livestream-piece-{}", view.index);
    let piece = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(view.start / whole))
        .w(fraction(view.length() / whole))
        .pr(rem(2.0))
        .cursor_pointer()
        .child(
            div()
                .relative()
                .size_full()
                .overflow_hidden()
                .rounded(rem(shape::CORNER_SMALL))
                .bg(color(scheme.lane))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .when(!selected, |film| film.opacity(0.55))
                        .children(film),
                )
                .child(filmstrip::corner_mask(
                    color(scheme.surface_container_low),
                    shape::CORNER_SMALL,
                    true,
                ))
                .child(piece_tag(view.index, &scheme))
                .when(selected, |piece| {
                    piece.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(rem(shape::CORNER_SMALL))
                            .border(rem(3.0))
                            .border_color(color(scheme.primary)),
                    )
                }),
        )
        .on_click(ui.listen(move |root, _, cx| root.select_livestream_section(id, cx)));
    m3::apply_accessible(
        piece,
        gpui::Role::Button,
        format!("Section {}, {}", view.index + 1, view.title),
        true,
        None,
        &scheme,
    )
    .aria_selected(selected)
}

/// The draggable line where a section starts.
fn boundary(view: &SectionView, whole: f64, ui: &Ui) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let (index, start) = (view.index, view.start);
    let selector = format!("livestream-boundary-{index}");
    let line = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(start / whole))
        .ml(rem(-12.0))
        .w(rem(22.0))
        .flex()
        .justify_center()
        .occlude()
        .cursor_ew_resize()
        .child(
            div()
                .h_full()
                .w(rem(6.0))
                .p(rem(1.5))
                .rounded(rem(shape::CORNER_HANDLE))
                .bg(color(scheme.media_scrim))
                .child(
                    div()
                        .size_full()
                        .rounded(rem(shape::CORNER_HANDLE))
                        .bg(color(scheme.on_media_scrim)),
                ),
        )
        .on_drag(BoundaryDrag(index), |_, _, _, cx| {
            cx.new(|_| project_timeline::MediaDragPreview)
        })
        .on_key_down(
            ui.cx
                .listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    if let Some(step) = arrow_step(event, NUDGE) {
                        cx.stop_propagation();
                        move_boundary(root, index, start + step);
                        cx.notify();
                    }
                }),
        );
    m3::apply_accessible(
        line,
        gpui::Role::Slider,
        format!(
            "Start of section {}, {}. Move with the arrow keys",
            index + 1,
            clock(start)
        ),
        true,
        None,
        &scheme,
    )
}

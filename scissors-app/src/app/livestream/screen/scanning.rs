//! A scan in progress, a stopped one, and what it found.
use super::*;
use crate::app::cleanup::screen::time_left;

pub(super) fn screen(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let left = if root.project.livestream.unfinished() {
        progress(root, ui)
    } else {
        found(shown, ui)
    };
    columns()
        .child(
            pane(&scheme)
                .flex_1()
                .min_w_0()
                .items_center()
                .justify_center()
                .child(left.w(rem(480.0)).max_w_full()),
        )
        .child(ready(root, shown, ui))
}

fn progress(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let livestream = &root.project.livestream;
    let running = livestream.scanning.as_ref().map(|progress| {
        let status = progress.lock().unwrap();
        (status.step, status.fraction, status.remaining())
    });
    let (current, part) = running.map_or_else(
        || {
            livestream
                .job
                .as_ref()
                .map_or((0, 0.0), super::super::scan::Job::position)
        },
        |(step, part, _)| (step, part),
    );
    let note = match (&running, &livestream.ended) {
        (Some((.., left)), _) => time_left(*left),
        (None, Ended::Paused) => "Paused".to_owned(),
        (None, _) => "Scan stopped".to_owned(),
    };
    let stopped = match (&running, &livestream.ended) {
        (None, Ended::Closed) => Some((
            "Scissors closed before the scan was done".to_owned(),
            "Everything up to here is saved, with every decision you made.".to_owned(),
        )),
        (None, Ended::Failed(message)) => Some((
            "The scan stopped".to_owned(),
            format!("{message} Everything up to here is saved."),
        )),
        _ => None,
    };
    let whole = stopped.is_none();
    let notice = stopped.map(|(title, text)| {
        let resume = ui.button(
            "livestream-resume",
            "Resume scan",
            ButtonVariant::Filled,
            |root, _, cx| root.start_livestream_scan(cx),
        );
        m3::Notice::new("livestream-stopped", text)
            .title(title)
            .action(resume)
            .build(&scheme)
    });
    let steps = scan::STEPS.into_iter().enumerate().map(|(index, name)| {
        let state = match index.cmp(&current) {
            std::cmp::Ordering::Less => "Done".to_owned(),
            std::cmp::Ordering::Equal => {
                format!("{:.0}%", (part.clamp(0.0, 1.0) * 100.0).floor())
            }
            std::cmp::Ordering::Greater => "Next".to_owned(),
        };
        step(name, state, index == current, index > current, &scheme)
    });
    column()
        .gap(rem(18.0))
        .child(
            div()
                .flex()
                .items_end()
                .gap(rem(12.0))
                .child(
                    div()
                        .m3_type(typography::DISPLAY_LARGE)
                        .child(format!("{:.0}%", (livestream.fraction() * 100.0).floor())),
                )
                .child(
                    div()
                        .pb(rem(8.0))
                        .text_color(color(scheme.on_surface_variant))
                        .child(note),
                ),
        )
        .children(notice)
        .child(column().gap(rem(6.0)).children(steps))
        .when(whole, |progress| {
            progress.child(m3::caption(
                "You can go back and keep editing. Finished parts are saved with the project.",
                &scheme,
            ))
        })
}

fn found(shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let words = shown.edit.words_left();
    let text = if words > 0 {
        "Nothing has been cut. A few words were hard to hear, and checking them first makes the suggestions better."
    } else {
        "Nothing has been cut. Go through the sections one by one, and stop whenever you like."
    };
    let review = (!shown.edit.terms.is_empty()).then(|| {
        ui.button(
            "livestream-review-words",
            if words > 0 {
                format!("Review {}", many(words, "word", "words"))
            } else {
                "Review corrections".to_owned()
            },
            if words > 0 {
                ButtonVariant::Filled
            } else {
                ButtonVariant::Tonal
            },
            |root, _, cx| root.livestream_go(Screen::Words, cx),
        )
        .px(rem(20.0))
    });
    let variant = if words > 0 {
        ButtonVariant::Tonal
    } else {
        ButtonVariant::Filled
    };
    let open = ui
        .button(
            "livestream-open-sections",
            "Open sections",
            variant,
            |root, _, cx| root.livestream_go(Screen::Sections, cx),
        )
        .px(rem(20.0));
    column()
        .gap(rem(18.0))
        .child(
            div()
                .child(div().m3_type(typography::HEADLINE_MEDIUM).child(format!(
                    "Your livestream has {}",
                    many(shown.views.len(), "section", "sections")
                )))
                .child(
                    div()
                        .mt(rem(8.0))
                        .text_color(color(scheme.on_surface_variant))
                        .child(text),
                ),
        )
        .child(
            div()
                .flex()
                .gap(rem(CONTROL_GAP))
                .children(review)
                .child(open),
        )
}

/// Sections that can already be opened.
fn ready(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let title = if root.project.livestream.unfinished() {
        "Sections ready so far"
    } else {
        "Sections"
    };
    let rows: Vec<_> = shown
        .views
        .iter()
        .filter(|view| view.ready)
        .map(|view| {
            let id = view.id;
            let picture = ui.thumbnail(
                &shown.layout,
                view.start + 1.0,
                (85.0, 48.0),
                scheme.surface_container,
            );
            let name = format!("{:02}  {}", view.index + 1, view.title);
            ui.card(
                format!("livestream-found-{}", view.index),
                name.clone(),
                move |root, _, cx| root.review_livestream_section(id, cx),
            )
            .gap(rem(14.0))
            .h(rem(68.0))
            .px(rem(14.0))
            .child(picture)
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
                    .child(sub(
                        format!(
                            "{} to {}, {}",
                            clock(view.start),
                            clock(view.end),
                            many(view.cuts.len(), "suggestion", "suggestions")
                        ),
                        false,
                        &scheme,
                    )),
            )
        })
        .collect();
    let empty = rows.is_empty();
    pane(&scheme)
        .flex_none()
        .w(rem(440.0))
        .child(heading(title).flex_none())
        .when(empty, |pane| {
            pane.child(m3::caption(
                "They show up here one by one, and you can open each as soon as it is ready.",
                &scheme,
            ))
        })
        .when(!empty, |pane| {
            pane.child(
                scroll("livestream-found")
                    .gap(rem(CONTROL_GAP))
                    .children(rows),
            )
        })
}

//! A scan in progress, a stopped one, and what it found.
use super::*;
use review_ui::time_left;

pub(super) fn screen(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let left = if root.review().is_some() {
        finished(root, shown, ui)
    } else {
        progress(root, ui)
    };
    let side = found(root, shown, ui);
    let strip = strip::timeline(root, shown, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(
            columns()
                .child(
                    pane(&scheme)
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .justify_center()
                        .child(left.w(rem(480.0)).max_w_full()),
                )
                .child(side),
        )
        .child(strip)
}

/// Where a scan is: the step it is at and the completed fraction of that step.
pub(super) fn position(stage: &Stage) -> Option<(usize, f32)> {
    Some(match stage {
        Stage::Scanning(progress) => {
            let status = progress.lock().unwrap();
            match (status.transcribes, status.step) {
                (true, 0) => (0, status.fraction),
                (true, 1) => (2, status.fraction),
                (true, _) => (3, status.fraction),
                (false, 0) => (1, status.fraction),
                (false, _) => (1, 1.0),
            }
        }
        Stage::Paused(scan) => match (scan.transcribes, scan.done()) {
            (true, done) if done > 0.0 => (2, done),
            (true, _) => (0, 0.0),
            (false, done) => (1, done),
        },
        _ => return None,
    })
}

fn progress(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    const STEPS: [&str; 4] = [
        "Prepare the sound",
        "Find pauses",
        "Write down the speech",
        "Find filler words",
    ];
    let scheme = ui.scheme;
    let cleanup = &root.project.cleanup;
    let (transcribes, done, note) = match &cleanup.stage {
        Stage::Scanning(progress) => {
            let status = progress.lock().unwrap();
            (
                status.transcribes,
                status.overall(),
                time_left(status.remaining()),
            )
        }
        Stage::Paused(scan) => (
            scan.transcribes,
            scan.overall(),
            if cleanup.interrupted {
                "Scan stopped".to_owned()
            } else {
                "Paused".to_owned()
            },
        ),
        _ => (false, 0.0, String::new()),
    };
    let stopped = cleanup.interrupted && matches!(cleanup.stage, Stage::Paused(_));
    let notice = stopped.then(|| {
        let resume = ui.button(
            "cleanup-resume",
            "Resume scan",
            ButtonVariant::Filled,
            |root, _, cx| root.resume_cleanup_scan(cx),
        );
        m3::Notice::new(
            "cleanup-stopped",
            "Everything up to here is saved with the project.",
        )
        .title("Scissors closed before the scan was done")
        .action(resume)
        .build(&scheme)
    });
    let (current, part) = position(&cleanup.stage).unwrap_or_default();
    let steps = if transcribes { &STEPS[..] } else { &STEPS[..2] };
    let steps = steps.iter().enumerate().map(|(index, name)| {
        let state = match index.cmp(&current) {
            std::cmp::Ordering::Less => "Done".to_owned(),
            std::cmp::Ordering::Equal => format!("{}%", progress_percent(part)),
            std::cmp::Ordering::Greater => "Next".to_owned(),
        };
        step(*name, state, index == current, index > current, &scheme)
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
                        .child(format!("{}%", progress_percent(done))),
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
        .when(!stopped, |progress| {
            progress.child(m3::caption(
                "Go back and keep editing if you like. The scan carries on.",
                &scheme,
            ))
        })
}

fn finished(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let rules = &root.project.cleanup.rules;
    let found = shown.found();
    let clear = root
        .review()
        .map_or(0, |review| review.session.clear(rules).len());
    let (headline, text) = if found > 0 {
        let clips: HashSet<_> = root
            .review()
            .into_iter()
            .flat_map(|review| {
                shown
                    .groups
                    .iter()
                    .flat_map(|group| &group.entries)
                    .map(|&index| review.session.entries[index].item.clip.as_str())
            })
            .collect();
        (
            format!(
                "{} in {}",
                many(found, "suggestion", "suggestions"),
                many(clips.len(), "clip", "clips")
            ),
            format!(
                "Together they could save {}. Nothing has been cut yet.",
                length(shown.whole - shown.could)
            ),
        )
    } else {
        (
            "Nothing to cut".to_owned(),
            "No pauses or filler words match your rules.".to_owned(),
        )
    };
    let choose = ui
        .button(
            "cleanup-choose",
            "Choose what to cut",
            ButtonVariant::Filled,
            |root, _, cx| root.cleanup_go(Screen::Groups, cx),
        )
        .px(rem(20.0));
    let clear = (clear > 0).then(|| {
        let label = if clear == 1 {
            "Mark the clear one".to_owned()
        } else {
            format!("Mark the {} clear ones", count(clear))
        };
        ui.button(
            "cleanup-mark-clear",
            label,
            ButtonVariant::Tonal,
            |root, _, cx| root.mark_clear(cx),
        )
        .px(rem(20.0))
    });
    column()
        .gap(rem(18.0))
        .child(
            div()
                .child(div().m3_type(typography::HEADLINE_MEDIUM).child(headline))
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
                .child(choose)
                .children(clear),
        )
        .when(found > 0, |done| {
            done.child(m3::caption(
                "“Clear” leaves out short sounds that need a listen. Marking changes the draft only, and you can undo it.",
                &scheme,
            ))
        })
}

/// The groups found so far. Once the scan is done, each opens.
fn found(root: &ScissorsRoot, shown: &Shown, ui: &Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let done = root.review().is_some();
    let cleanup = &root.project.cleanup;
    let partial = cleanup
        .found
        .as_ref()
        .map(|(_, session)| session.groups(&cleanup.rules));
    let groups: Vec<&GroupView> = if done {
        shown.groups.iter().collect()
    } else {
        // What sounds unsure depends on the words around it, which are still coming.
        partial
            .iter()
            .flatten()
            .filter(|view| !view.group.unsure())
            .collect()
    };
    let rows: Vec<_> = groups
        .into_iter()
        .enumerate()
        .map(|(index, view)| {
            let count = many(view.entries.len(), "time", "times");
            let saves = length(view.saves);
            let id = format!("cleanup-found-{index}");
            let label = format!("{}, {count}, {saves}", view.name);
            let row = if done {
                let group = view.group.clone();
                ui.card(id, label, move |root, _, cx| {
                    root.select_group(group.clone(), cx);
                })
            } else {
                div()
                    .id(SharedString::from(id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .rounded(rem(shape::CORNER_SMALL))
                    .bg(color(scheme.surface_container))
            };
            row.h(rem(56.0))
                .px(rem(14.0))
                .gap(rem(14.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .m3_type(typography::TITLE_MEDIUM)
                        .child(view.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_color(color(scheme.on_surface_variant))
                        .child(count),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .justify_end()
                        .min_w(rem(52.0))
                        .child(saves),
                )
        })
        .collect();
    let empty = rows.is_empty();
    pane(&scheme)
        .flex_none()
        .w(rem(440.0))
        .child(
            // Not `heading`: a truncated text here is measured without a width and stays cut off.
            div()
                .flex_none()
                .m3_type(typography::TITLE_MEDIUM)
                .child(if done {
                    "What it found"
                } else {
                    "Found so far"
                }),
        )
        .when(empty && !done, |pane| {
            pane.child(m3::caption(
                "Pauses show up first, then each word as it is found.",
                &scheme,
            ))
        })
        .when(empty && done, |pane| {
            pane.child(m3::caption("Nothing.", &scheme))
        })
        .when(!empty, |pane| {
            pane.child(scroll("cleanup-found").gap(rem(CONTROL_GAP)).children(rows))
        })
}

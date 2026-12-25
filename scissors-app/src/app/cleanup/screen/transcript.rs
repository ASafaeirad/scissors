//! The whole transcript with the suggestions marked in it.
use super::{
    AnyElement, ButtonVariant, Cell, FluentBuilder, GAP, InteractiveElement, IntoElement, M3Text,
    ParentElement, Play, Rc, Review, SIDE, ScissorsRoot, Show, Shown, State, Step, Styled, Ui,
    clip_name, column, columns, count, decision_column, div, halves, heading, labels, length, m3,
    mark, pane, px, rem, scroll, strip, title, typography, words,
};
use gpui::Pixels;

/// The widest a line gets, so the eye finds the next one.
const MEASURE: f32 = 760.0;
const SETTING: words::Setting = words::Setting {
    size: 20.0,
    line: 46.0,
};

pub(super) fn screen(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let text = text(root, shown, ui);
    let side = side(root, shown, ui);
    let strip = strip::timeline(root, shown, ui);
    column()
        .flex_1()
        .gap(rem(GAP))
        .child(columns().child(text).child(side))
        .child(strip)
}

fn text(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let step = root.review().map_or(Step::Pauses, Review::step);
    let sum = |part| shown.sum(step, part);
    let steps = root
        .review()
        .and_then(|review| super::steps(review, shown, ui));
    let legend = [
        ("To decide", State::Open, sum(|group| group.open)),
        (
            "Marked for removal",
            State::Remove,
            sum(|group| group.remove),
        ),
        ("Kept", State::Keep, sum(|group| group.keep)),
        ("Saved for later", State::Later, sum(|group| group.later)),
    ]
    .map(|(name, state, number)| {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(rem(8.0))
            .child(mark(state, false, &scheme))
            .child(format!("{name} {}", count(number)))
    });
    let words = root.review().map(|review| {
        if !review.session.transcribed {
            return m3::caption(
                "Only pauses were scanned, so there are no words here.",
                &scheme,
            )
            .into_any_element();
        }
        let list = review.list.clone();
        if list.item_count() != review.session.paragraphs.len() {
            list.reset(review.session.paragraphs.len());
        }
        let probe = width_probe(&review.width, &list);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .mx(rem(-words::INSET))
            .flex()
            .child(probe)
            .child(
                gpui::list(
                    list,
                    ui.cx.processor(|root, index: usize, window, cx| {
                        let scheme = m3::scheme(root.appearance.color_theme, cx);
                        paragraph(root, index, &Ui { scheme, window, cx })
                    }),
                )
                .flex_1()
                .min_w_0()
                .h_full(),
            )
            .into_any_element()
    });
    pane(&scheme)
        .flex_1()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(rem(18.0))
                .m3_type(typography::BODY_SMALL)
                .child(div().flex_1().map(|side| match steps {
                    Some(steps) => side.flex().child(steps.flex_none()),
                    None => side.child(heading("Transcript")),
                }))
                .children(legend),
        )
        .children(words)
}

fn paragraph(root: &ScissorsRoot, index: usize, ui: &Ui) -> AnyElement {
    let scheme = ui.scheme;
    let Some(review) = root.review() else {
        return div().into_any_element();
    };
    let Some(paragraph) = review.session.paragraphs.get(index) else {
        return div().into_any_element();
    };
    let rem_size = ui.window.rem_size();
    let inset = rem(2.0 * words::INSET).to_pixels(rem_size);
    let width = (review.width.get() - inset).min(rem(MEASURE).to_pixels(rem_size));
    let words = words::Passage {
        review,
        rules: &root.project.cleanup.rules,
        tokens: &paragraph.tokens,
        id: index,
        rtl: paragraph.rtl,
        heard: review
            .playing
            .as_ref()
            .map(|_| root.preview_ui.playback.current_time()),
        joined: false,
    }
    .draw(width, SETTING, ui);
    let time = labels::format_timecode(paragraph.time, root.project_frame_rate());
    let clip = &review.session.track[paragraph.clip];
    let caption = format!("{}, {time}", clip_name(&clip.path));
    // List items otherwise shrink to their longest line.
    div()
        .w_full()
        .min_w_0()
        .px(rem(words::INSET))
        .pb(rem(22.0))
        .child(
            column()
                .max_w(rem(MEASURE))
                .when(paragraph.rtl, Styled::ml_auto)
                .child(
                    div().flex().when(paragraph.rtl, Styled::justify_end).child(
                        m3::caption(caption, &scheme)
                            .debug_selector(|| format!("cleanup-timestamp-{index}")),
                    ),
                )
                .child(div().mx(rem(-4.0)).child(words)),
        )
        .into_any_element()
}

/// Keeps `width` at the transcript list's width and lays the list out again when it changes.
/// GPUI's text wrapping misplaces breaks in right-to-left lines, so paragraphs break their own.
fn width_probe(width: &Rc<Cell<Pixels>>, list: &gpui::ListState) -> impl gpui::IntoElement {
    let width = width.clone();
    let list = list.clone();
    gpui::canvas(
        move |bounds, window, _| {
            let inner = bounds.size.width;
            if (width.get() - inner).abs() > px(0.5) {
                width.set(inner);
                list.remeasure();
                window.refresh();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}

fn side(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let picture = shown.picture(root, ui);
    let playing = |play| root.review().is_some_and(|review| review.is_playing(play));
    let play = ui.play(
        "cleanup-play-here",
        "Play from here",
        playing(Play::Here),
        ButtonVariant::Tonal,
        |root, _, cx| root.play_cleanup_here(cx),
    );
    let current = root.review().and_then(|review| {
        let index = review.current?;
        let rules = &root.project.cleanup.rules;
        let state = review.session.state(index, rules)?;
        Some((review, index, state))
    });
    let details = current.map(|(review, index, state)| {
        let entry = &review.session.entries[index];
        let (start, end) = review.session.cut_range(index, &root.project.cleanup.rules);
        let held = state == State::Held;
        let cut = ui.play(
            "cleanup-preview-cut",
            "Preview cut",
            playing(Play::Cut),
            ButtonVariant::Tonal,
            |root, _, cx| root.play_entry(true, cx),
        );
        let open = ui.button(
            "cleanup-open-entry",
            "Open in review",
            ButtonVariant::Tonal,
            move |root, _, cx| root.open_entry(index, Some(Show::All), cx),
        );
        let decided = review.session.decision(entry.key);
        let decisions = decision_column(decided, held, ui, |root, fate, cx| {
            root.decide_entry(fate, cx);
        });
        column()
            .flex_none()
            .gap(rem(GAP))
            .child(
                div()
                    .mt(rem(6.0))
                    .child(title(entry.title()))
                    .child(m3::caption(
                        format!("{} at {}", length(end - start), shown.timecode(start)),
                        &scheme,
                    )),
            )
            .child(halves(cut, open))
            .child(decisions)
            .when(held, |details| {
                details.child(m3::caption(
                    "Listen to it first, then you can mark it.",
                    &scheme,
                ))
            })
    });
    let none = details
        .is_none()
        .then(|| m3::caption("Click a mark in the text to decide on it.", &scheme));
    pane(&scheme).flex_none().w(rem(SIDE)).child(
        scroll("cleanup-current")
            .gap(rem(GAP))
            .child(picture)
            .child(play)
            .children(details)
            .children(none),
    )
}

//! All of V1 along the bottom of the scan, the groups and the transcript.
use super::*;

/// Where the suggestions lie on a lane, below the clip names.
const BANDS: f32 = 28.0;

pub(super) fn timeline(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let whole = shown.whole.max(0.1);
    let at = (shown.time / whole).clamp(0.0, 1.0);
    let now = shown.timecode(shown.time);
    let area = root.project.cleanup.lanes.strip.clone();
    let marks: Vec<_> = ticks(0.0, whole, 7.0, 1.0)
        .into_iter()
        .map(|time| tick(time / whole, shown.timecode(time), &scheme))
        .collect();
    let seek = move |root: &mut ScissorsRoot, at: f64, cx: &mut Context<ScissorsRoot>| {
        root.seek_cleanup(at * whole, cx);
    };
    let ruler = scrubbed(
        div()
            .id("cleanup-ruler")
            .debug_selector(|| "cleanup-ruler".into())
            .relative()
            .flex_none()
            .h(rem(22.0))
            .children(marks),
        "Position on V1",
        now.clone(),
        &area,
        (at, 1.0 / whole),
        ui,
        seek,
    );
    let pieces: Vec<_> = shown
        .clips
        .iter()
        .map(|clip| {
            let place = (clip.start / whole, (clip.end - clip.start) / whole);
            let film = film(clip, (clip.start, clip.end), shown, ui);
            let name = if clip.sound && !clip.chosen {
                "Skipped".to_owned()
            } else {
                clip.name.clone()
            };
            piece(place, vec![film], name, 2.0, &scheme)
                .when(!clip.chosen, |piece| piece.opacity(0.25))
        })
        .collect();
    let bands = root
        .review()
        .filter(|review| review.screen != Screen::Found)
        .map(|review| {
            let marked = |index: usize| match review.screen {
                Screen::Groups => root
                    .selected_group()
                    .is_some_and(|group| group.entries.contains(&index)),
                _ => review.current == Some(index),
            };
            bands(root, review, (0.0, whole), None, marked, shown, ui)
        })
        .unwrap_or_default()
        .into_iter()
        .map(|band| band.top(rem(BANDS)).bottom_0());
    let cover = scanned_to(root, shown).map(|time| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .left(fraction((time / whole).clamp(0.0, 1.0)))
            .right_0()
            .bg(color(scheme.surface_container_low.with_alpha(0.78)))
            .border_l_2()
            .border_color(color(scheme.on_surface))
    });
    let lane = scrubbed(
        div()
            .id("cleanup-lane")
            .debug_selector(|| "cleanup-lane".into())
            .relative()
            .flex_none()
            .h(rem(68.0))
            .child(measured(&area))
            .children(pieces)
            .children(bands)
            .children(cover)
            .child(playhead(at, &scheme)),
        "Position on V1, over its clips",
        now.clone(),
        &area,
        (at, 1.0 / whole),
        ui,
        seek,
    );
    pane(&scheme)
        .flex_none()
        .gap(rem(6.0))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_between()
                .child(m3::caption("V1", &scheme))
                .child(div().m3_type(typography::LABEL_MEDIUM).child(now)),
        )
        .child(ruler)
        .child(lane)
}

/// A clip on a lane, with its name. `place` is its start and width as fractions of the lane,
/// and `gap` the space after it.
pub(super) fn piece(
    (start, width): (f64, f64),
    film: Vec<AnyElement>,
    name: String,
    gap: f32,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(start))
        .w(fraction(width))
        .pr(rem(gap))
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
                .child(
                    m3::media_tag(name, scheme)
                        .absolute()
                        .left(rem(4.0))
                        .top(rem(4.0))
                        .whitespace_nowrap(),
                ),
        )
}

/// The pictures of part of a clip, filling their parent. An image repeats itself.
pub(super) fn film(clip: &Clip, range: (f64, f64), shown: &Shown, ui: &mut Ui) -> AnyElement {
    let layer = div().absolute().inset_0();
    if clip.image {
        let divider = color(ui.scheme.media_scrim.with_alpha(0.5));
        let path = std::path::Path::new(&clip.path);
        return layer
            .child(filmstrip::still(path, 68.0, divider))
            .into_any_element();
    }
    layer
        .children(ui.film(&shown.layout, range, false))
        .into_any_element()
}

/// The suggestions on a lane that shows `window`, except `without`. Those `marked` get an
/// outline. A click opens one in the review of its type.
pub(super) fn bands(
    root: &ScissorsRoot,
    review: &Review,
    window: (f64, f64),
    without: Option<usize>,
    marked: impl Fn(usize) -> bool,
    shown: &Shown,
    ui: &Ui,
) -> Vec<gpui::Stateful<gpui::Div>> {
    let scheme = ui.scheme;
    let rules = &root.project.cleanup.rules;
    let session = &review.session;
    session
        .shown(Show::All, None, rules)
        .into_iter()
        .filter(|&index| Some(index) != without && review.marks(index, rules))
        .filter_map(|index| {
            let range = session.cut_range(index, rules);
            let state = session.state(index, rules)?;
            (range.1 > window.0 && range.0 < window.1).then(|| {
                let selector = format!("cleanup-mark-{index}");
                let element = placed(div(), range, window)
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector)
                    .occlude()
                    .cursor_pointer()
                    .child(band(state, &scheme).absolute().inset_0())
                    .when(marked(index), |element| {
                        element.child(
                            div()
                                .absolute()
                                .inset(rem(-5.0))
                                .rounded(rem(shape::CORNER_SMALL))
                                .border(rem(3.0))
                                .border_color(color(scheme.on_surface)),
                        )
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(ui.listen(move |root, _, cx| {
                        root.open_entry(index, Some(Show::All), cx);
                    }));
                m3::apply_accessible(
                    element,
                    gpui::Role::Button,
                    format!(
                        "{}, {}, {}",
                        session.entries[index].title(),
                        status(state),
                        shown.timecode(range.0)
                    ),
                    true,
                    None,
                    &scheme,
                )
            })
        })
        .collect()
}

/// How far the scan has got on V1, in project seconds. None once it is done.
fn scanned_to(root: &ScissorsRoot, shown: &Shown) -> Option<f64> {
    let (step, part) = scanning::position(&root.project.cleanup.stage)?;
    if step == 0 {
        return Some(0.0);
    }
    if step == 3 {
        return Some(shown.whole);
    }
    let chosen: Vec<_> = shown.clips.iter().filter(|clip| clip.chosen).collect();
    let total: f64 = chosen.iter().map(|clip| clip.end - clip.start).sum();
    Some(reached(
        chosen.iter().map(|clip| (clip.start, clip.end)),
        total * f64::from(part),
    ))
}

/// The time on V1 once `heard` seconds of these clips were listened to.
fn reached(clips: impl Iterator<Item = (f64, f64)>, heard: f64) -> f64 {
    let mut left = heard;
    let mut last = 0.0;
    for (start, end) in clips {
        if left < end - start {
            return if left > 0.0 { start + left } else { last };
        }
        left -= end - start;
        last = end;
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scan_moves_over_the_clips_it_covers() {
        let clips = [(0.0, 10.0), (20.0, 30.0)];
        let at = |heard| reached(clips.into_iter(), heard);
        assert!((at(0.0)).abs() < 1e-9);
        assert!((at(4.0) - 4.0).abs() < 1e-9);
        assert!((at(10.0) - 10.0).abs() < 1e-9);
        assert!((at(15.0) - 25.0).abs() < 1e-9);
        assert!((at(20.0) - 30.0).abs() < 1e-9);
    }
}

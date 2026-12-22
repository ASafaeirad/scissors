//! The track speed slider in the inspector.
//!
//! The slider is discrete: its stops are spread evenly along the track, so the common slow
//! and near-original speeds get as much room as the large multipliers.

use super::{Context, InteractiveElement, ScissorsRoot, m3};
use crate::material::ColorScheme;
use gpui::{AppContext, StatefulInteractiveElement, prelude::FluentBuilder};

/// Speeds the slider snaps to, in order. Must start at the minimum and end at the maximum
/// accepted by `set_project_clip_speed`.
const SPEED_STOPS: [f64; 18] = [
    0.5, 0.75, 1.0, 1.1, 1.2, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0,
];
const SPEED_EPSILON: f64 = 1e-6;
#[derive(Clone)]
struct TrackSpeedDrag(String);

/// Discrete speed slider. Dragging snaps to the nearest stop; arrow keys step between stops.
pub(super) fn speed_slider(
    clip: &super::project::ClipPlacement,
    enabled: bool,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
) -> gpui::Stateful<gpui::Div> {
    let speed = clip.speed;
    let id = clip.id.clone();
    let key_id = id.clone();
    m3::Slider::new(
        "track-speed",
        "Track speed",
        speed_fraction(speed),
        0.0,
        1.0,
    )
    .value_text(format_speed(speed))
    .enabled(enabled)
    .build(scheme)
    .when(enabled, |slider| {
        slider
            .on_drag(TrackSpeedDrag(id.clone()), |_, _, _, cx| {
                cx.new(|_| super::project_timeline::MediaDragPreview)
            })
            .on_drag_move(cx.listener(
                move |root, event: &gpui::DragMoveEvent<TrackSpeedDrag>, _, cx| {
                    if event.drag(cx).0 != id {
                        return;
                    }
                    let fraction = super::timeline_slider_percent_from_bounds(
                        event.event.position,
                        event.bounds,
                    );
                    if root.set_project_clip_speed(&id, speed_at_fraction(fraction)) {
                        cx.notify();
                    }
                },
            ))
            .on_key_down(cx.listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                let next = match event.keystroke.key.as_str() {
                    "left" | "down" => step_speed(speed, false),
                    "right" | "up" => step_speed(speed, true),
                    "home" => SPEED_STOPS[0],
                    "end" => SPEED_STOPS[SPEED_STOPS.len() - 1],
                    _ => return,
                };
                cx.stop_propagation();
                if root.set_project_clip_speed(&key_id, next) {
                    cx.notify();
                }
            }))
    })
}

#[cfg(test)]
fn is_speed(speed: f64, target: f64) -> bool {
    (speed - target).abs() < SPEED_EPSILON
}

#[expect(
    clippy::cast_precision_loss,
    reason = "There are only a handful of speed stops."
)]
const fn last_stop_index() -> f64 {
    (SPEED_STOPS.len() - 1) as f64
}

/// Slider position for `speed`, interpolating between the neighboring stops.
fn speed_fraction(speed: f64) -> f64 {
    if !speed.is_finite() || speed <= SPEED_STOPS[0] {
        return 0.0;
    }
    SPEED_STOPS
        .windows(2)
        .enumerate()
        .find(|(_, pair)| speed <= pair[1])
        .map_or(1.0, |(index, pair)| {
            #[expect(
                clippy::cast_precision_loss,
                reason = "There are only a handful of speed stops."
            )]
            let index = index as f64;
            (index + (speed - pair[0]) / (pair[1] - pair[0])) / last_stop_index()
        })
}

/// The stop nearest to a slider position in `0..=1`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "The index is rounded from a fraction clamped to 0..=1."
)]
fn speed_at_fraction(fraction: f64) -> f64 {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    SPEED_STOPS[(fraction * last_stop_index()).round() as usize]
}

/// The next stop above (`faster`) or below `speed`, staying at the ends of the range.
fn step_speed(speed: f64, faster: bool) -> f64 {
    if faster {
        SPEED_STOPS
            .into_iter()
            .find(|&stop| stop > speed + SPEED_EPSILON)
            .unwrap_or(SPEED_STOPS[SPEED_STOPS.len() - 1])
    } else {
        SPEED_STOPS
            .into_iter()
            .rev()
            .find(|&stop| stop < speed - SPEED_EPSILON)
            .unwrap_or(SPEED_STOPS[0])
    }
}

/// `1×`, `0.75×`, `2.5×`: up to two decimals, without trailing zeros.
pub(super) fn format_speed(speed: f64) -> String {
    let number = format!("{speed:.2}");
    let number = number.trim_end_matches('0').trim_end_matches('.');
    format!("{number}×")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_are_evenly_spaced_and_cover_the_accepted_range() {
        assert!(is_speed(SPEED_STOPS[0], 0.5));
        assert!(is_speed(SPEED_STOPS[SPEED_STOPS.len() - 1], 20.0));
        assert!(SPEED_STOPS.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(speed_fraction(0.5).abs() < f64::EPSILON);
        assert!((speed_fraction(20.0) - 1.0).abs() < f64::EPSILON);
        assert!((speed_fraction(1.0) - 2.0 / 17.0).abs() < 1e-9);
    }

    #[test]
    fn speeds_between_stops_interpolate() {
        let halfway = f64::midpoint(speed_fraction(4.0), speed_fraction(5.0));
        assert!((speed_fraction(4.5) - halfway).abs() < 1e-9);
        assert!(speed_fraction(f64::NAN).abs() < f64::EPSILON);
        assert!((speed_fraction(40.0) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn dragging_snaps_to_the_nearest_stop() {
        assert!(is_speed(speed_at_fraction(-1.0), 0.5));
        assert!(is_speed(speed_at_fraction(speed_fraction(1.0) + 0.01), 1.0));
        assert!(is_speed(speed_at_fraction(speed_fraction(1.1)), 1.1));
        assert!(is_speed(speed_at_fraction(2.0), 20.0));
        assert!(is_speed(speed_at_fraction(f64::NAN), 0.5));
    }

    #[test]
    fn keys_step_between_stops() {
        assert!(is_speed(step_speed(1.0, true), 1.1));
        assert!(is_speed(step_speed(1.1, true), 1.2));
        assert!(is_speed(step_speed(1.2, true), 1.25));
        assert!(is_speed(step_speed(1.25, false), 1.2));
        assert!(is_speed(step_speed(1.0, false), 0.75));
        assert!(is_speed(step_speed(1.1, false), 1.0));
        assert!(is_speed(step_speed(20.0, true), 20.0));
        assert!(is_speed(step_speed(0.5, false), 0.5));
    }

    #[test]
    fn labels_drop_trailing_zeros() {
        assert_eq!(format_speed(1.0), "1×");
        assert_eq!(format_speed(0.75), "0.75×");
        assert_eq!(format_speed(2.5), "2.5×");
    }
}

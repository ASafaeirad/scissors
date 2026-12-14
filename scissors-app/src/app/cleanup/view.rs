//! The timeline toolbar while a scan or review waits behind the editor.
use super::{project_timeline::ProjectTimelineState, *};
use crate::material::{Symbol, spacing, typography};
use m3::{Button, ButtonSize, ButtonVariant, M3Text};

pub(in crate::app) fn toolbar(
    state: &ProjectTimelineState,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let scheme = &state.scheme;
    let (status, progress, action) = match state.cleanup {
        View::Closed => return div(),
        View::Scanning(fraction) => (
            format!("Scanning speech, {:.0}%", fraction * 100.0),
            Some(fraction),
            "Show scan",
        ),
        View::Loading => ("Loading V1 clips…".into(), None, "Resume"),
        View::Paused => ("Scan paused".into(), None, "Resume scan"),
        View::Ready(cuts) => (
            format!(
                "Scan complete. {} cuts ready to review.",
                review::count(cuts)
            ),
            None,
            "Resume review",
        ),
        View::Changed => (CHANGED.to_owned(), None, "Scan again"),
    };
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(theme::ui_rem(spacing::SPACE_3))
        .m3_type(typography::BODY_MEDIUM)
        .text_color(color(scheme.on_surface))
        .child(
            div()
                .m3_type(typography::TITLE_SMALL)
                .child("Clean up speech"),
        )
        .child(
            div()
                .flex_1()
                .min_w(theme::ui_rem(160.0))
                .text_color(color(scheme.on_surface_variant))
                .child(status),
        )
        .children(progress.map(|fraction| {
            div().w(theme::ui_rem(160.0)).child(
                m3::LinearProgress::new("cleanup-mini-progress", "Scan progress", fraction)
                    .build(scheme),
            )
        }))
        .child(
            Button::new("cleanup-show", action, ButtonVariant::Tonal)
                .size(ButtonSize::ExtraSmall)
                .icon(Symbol::RateReview)
                .enabled(state.enabled && !matches!(state.cleanup, View::Loading))
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-show".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.open_cleanup(cx);
                    cx.notify();
                })),
        )
        .child(
            m3::IconButton::new("cleanup-discard", Symbol::Close, "Discard the scan")
                .size(m3::IconButtonSize::ExtraSmall)
                .build(scheme, window, cx)
                .debug_selector(|| "cleanup-discard".into())
                .on_click(cx.listener(|root, _, _, cx| {
                    root.close_cleanup(true, cx);
                    cx.notify();
                })),
        )
}

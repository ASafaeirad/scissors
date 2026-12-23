//! Pieces the livestream screens share: panes, marks, footage and right-to-left text.
use super::*;
use crate::app::cleanup::{
    dots,
    screen::{break_lines, word_order},
};
use gpui::{AnyElement, Bounds, Pixels, SharedString};
use std::{cell::Cell, rc::Rc};

pub(super) const PANE_PADDING: f32 = 20.0;
pub(super) const GAP: f32 = 14.0;
pub(super) const CONTROL_GAP: f32 = 6.0;

pub(super) const fn rem(value: f32) -> gpui::Rems {
    theme::ui_rem(value)
}

pub(super) const fn fraction(value: f64) -> gpui::DefiniteLength {
    gpui::relative(crate::numeric::f64_to_f32(value))
}

/// What every piece of a screen needs to draw itself.
pub(super) struct Ui<'a, 'b> {
    pub scheme: ColorScheme,
    pub window: &'a mut Window,
    pub cx: &'a mut Context<'b, ScissorsRoot>,
}

/// What a button does.
pub(super) trait Act:
    Fn(&mut ScissorsRoot, &mut Window, &mut Context<ScissorsRoot>) + 'static
{
}
impl<T: Fn(&mut ScissorsRoot, &mut Window, &mut Context<ScissorsRoot>) + 'static> Act for T {}

impl Ui<'_, '_> {
    pub(super) fn listen(
        &self,
        act: impl Act,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        self.cx.listener(move |root, _: &ClickEvent, window, cx| {
            act(root, window, cx);
            cx.notify();
        })
    }

    /// The width left beside panes that take `taken`, in unscaled pixels.
    pub(super) fn room(&self, taken: f32) -> f32 {
        let scale = f32::from(self.window.rem_size()) / crate::appearance::BASE_REM_PX;
        (f32::from(self.window.viewport_size().width) / scale - 32.0 - taken).max(200.0)
    }

    /// The key beside a button's label. Small windows need the room for the label.
    pub(super) fn key_hint(&self, key: &'static str, accent: bool) -> Option<gpui::Div> {
        const ROOM: f32 = 1300.0;
        (self.room(0.0) >= ROOM - 32.0).then(|| m3::key_hint(key, accent, &self.scheme))
    }

    pub(super) fn button(
        &mut self,
        id: &'static str,
        label: impl Into<SharedString>,
        variant: ButtonVariant,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        self.press(Button::new(id, label, variant), id, true, act)
    }

    /// Builds a configured button. A disabled one keeps its place but does nothing.
    pub(super) fn press(
        &mut self,
        button: Button,
        id: &'static str,
        enabled: bool,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        button
            .enabled(enabled)
            .build(&self.scheme, self.window, self.cx)
            .debug_selector(move || id.into())
            .when(enabled, |button| button.on_click(self.listen(act)))
    }

    /// A play button that offers to stop while its own playback runs.
    pub(super) fn play(
        &mut self,
        id: &'static str,
        label: &'static str,
        playing: bool,
        variant: ButtonVariant,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        let button =
            Button::new(id, if playing { "Stop" } else { label }, variant).icon(if playing {
                Symbol::Stop
            } else {
                Symbol::PlayArrow
            });
        self.press(button, id, true, act)
            .aria_toggled(gpui::Toggled::from(playing))
    }

    pub(super) fn segments<T: Copy + 'static>(
        &mut self,
        id: &'static str,
        label: &'static str,
        options: Vec<(String, T)>,
        selected: Option<usize>,
        act: impl Fn(&mut ScissorsRoot, T, &mut Context<ScissorsRoot>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        self.choice(
            id,
            label,
            options,
            selected,
            SegmentedButton::fit_labels,
            act,
        )
    }

    /// Like [`Self::segments`], with every option as wide as the others.
    pub(super) fn even_segments<T: Copy + 'static>(
        &mut self,
        id: &'static str,
        label: &'static str,
        options: Vec<(String, T)>,
        selected: Option<usize>,
        act: impl Fn(&mut ScissorsRoot, T, &mut Context<ScissorsRoot>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        self.choice(id, label, options, selected, |button| button, act)
    }

    fn choice<T: Copy + 'static>(
        &mut self,
        id: &'static str,
        label: &'static str,
        options: Vec<(String, T)>,
        selected: Option<usize>,
        widths: impl FnOnce(SegmentedButton) -> SegmentedButton,
        act: impl Fn(&mut ScissorsRoot, T, &mut Context<ScissorsRoot>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let (names, values): (Vec<_>, Vec<_>) = options.into_iter().unzip();
        widths(SegmentedButton::new(id, label, names))
            .selected(selected)
            .on_select(self.cx.listener(move |root, index: &usize, _, cx| {
                act(root, values[*index], cx);
                cx.notify();
            }))
            .build(&self.scheme, self.window, self.cx)
    }

    /// The preview speeds, as the segmented control beside the play buttons.
    pub(super) fn speeds(&mut self, rate: f64) -> gpui::Div {
        const RATES: [f64; 3] = [1.0, 1.5, 2.0];
        let options = RATES
            .iter()
            .map(|&rate| (track_speed::format_speed(rate), rate))
            .collect();
        let selected = RATES.iter().position(|it| (it - rate).abs() < 0.01);
        let control = self.even_segments(
            "livestream-rate",
            "Listening speed",
            options,
            selected,
            |root, rate, cx| root.set_preview_playback_rate(rate, Some(cx)),
        );
        div().flex_none().w(rem(170.0)).child(control)
    }

    /// A list row that is a button. Selected rows sit on the accent.
    pub(super) fn row(
        &self,
        id: String,
        label: String,
        selected: bool,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = self.scheme;
        self.colored_row(
            id,
            label,
            selected,
            (scheme.transparent, scheme.surface_container),
            act,
        )
    }

    /// A row that lies on a fill of its own.
    pub(super) fn card(
        &self,
        id: String,
        label: String,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = self.scheme;
        let colors = (scheme.surface_container, scheme.surface_container_high);
        self.colored_row(id, label, false, colors, act)
    }

    fn colored_row(
        &self,
        id: String,
        label: String,
        selected: bool,
        (ground, hover): (theme::RgbaToken, theme::RgbaToken),
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        let scheme = self.scheme;
        let selector = id.clone();
        let row = div()
            .id(SharedString::from(id))
            .debug_selector(move || selector)
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .rounded(rem(shape::CORNER_SMALL))
            .cursor_pointer()
            .map(|row| {
                if selected {
                    row.bg(color(scheme.primary))
                        .text_color(color(scheme.on_primary))
                } else {
                    row.bg(color(ground)).hover(move |row| row.bg(color(hover)))
                }
            })
            .on_click(self.listen(act));
        m3::apply_accessible(row, gpui::Role::Button, label, true, None, &scheme)
            .aria_selected(selected)
    }

    /// A still of the recording, filling its parent.
    pub(super) fn picture(&mut self, layout: &Layout, time: f64) -> Option<AnyElement> {
        let (index, source) = layout.source(time.min(layout.duration - 0.5))?;
        let picture = filmstrip::picture(&layout.clips[index].path, source, self.cx)?;
        Some(
            gpui::img(gpui::ImageSource::Render(picture.0.clone()))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(gpui::ObjectFit::Cover)
                .into_any_element(),
        )
    }

    /// A small picture in a row. `tint` is what it lies on, to round its corners.
    pub(super) fn thumbnail(
        &mut self,
        layout: &Layout,
        time: f64,
        (width, height): (f32, f32),
        tint: theme::RgbaToken,
    ) -> gpui::Div {
        div()
            .relative()
            .flex_none()
            .w(rem(width))
            .h(rem(height))
            .overflow_hidden()
            .rounded(rem(shape::CORNER_SLIM))
            .bg(color(self.scheme.surface_container_highest))
            .children(self.picture(layout, time))
            .child(filmstrip::corner_mask(
                color(tint),
                shape::CORNER_SLIM,
                true,
            ))
    }

    /// Pictures of a stretch of the recording, side by side. Fills its positioned parent.
    pub(super) fn film(
        &mut self,
        layout: &Layout,
        (start, end): (f64, f64),
        close: bool,
    ) -> Vec<AnyElement> {
        let divider = color(self.scheme.media_scrim.with_alpha(0.5));
        pieces(layout, start, end)
            .into_iter()
            .filter_map(|piece| {
                let clip = &layout.clips[piece.clip];
                let (from, to) = piece.source;
                // A short window decodes its own frames. Longer ones share the whole file's.
                let strip = if close {
                    filmstrip::request_part(&clip.path, (from.floor(), to.ceil()), self.cx)
                } else {
                    filmstrip::request(&clip.path, clip.ranges.last()?.1, self.cx)
                }?;
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(fraction(piece.left))
                        .w(fraction(piece.width))
                        .overflow_hidden()
                        .child(
                            filmstrip::element(strip, vec![(from, to)], divider)
                                .top_0()
                                .bottom_0(),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// The sound of a stretch of the recording. Fills its positioned parent.
    pub(super) fn wave(&mut self, layout: &Layout, (start, end): (f64, f64)) -> Vec<AnyElement> {
        const BAR: f32 = 3.4;
        pieces(layout, start, end)
            .into_iter()
            .filter_map(|piece| {
                let clip = &layout.clips[piece.clip];
                let wave = waveform::request(
                    &clip.path,
                    Some(clip.stream?),
                    clip.ranges.last()?.1,
                    self.cx,
                )?;
                Some(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(fraction(piece.left))
                        .w(fraction(piece.width))
                        .overflow_hidden()
                        .child(
                            waveform::element(
                                wave,
                                vec![piece.source],
                                color(self.scheme.wave),
                                BAR,
                            )
                            .top(rem(3.0))
                            .bottom(rem(3.0)),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// The live preview in a 16:9 frame, or a still while the preview has no picture yet.
    pub(super) fn frame(
        &mut self,
        root: &ScissorsRoot,
        layout: &Layout,
        time: f64,
        ground: theme::RgbaToken,
    ) -> gpui::Div {
        let scheme = self.scheme;
        let live = root.preview_render_image().and_then(|image| {
            preview_panel::preview_still(image, root.preview_ui.render_presentation)
        });
        let picture = live.map_or_else(
            || self.picture(layout, time),
            |(image, aspect)| {
                Some(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .aspect_ratio(aspect)
                                .map(|fit| {
                                    if aspect < 16.0 / 9.0 {
                                        fit.h_full()
                                    } else {
                                        fit.w_full()
                                    }
                                })
                                .child(image),
                        )
                        .into_any_element(),
                )
            },
        );
        frame(picture, ground, &scheme)
    }

    /// Text that breaks into lines by itself. GPUI misplaces breaks in right-to-left lines, so
    /// every word is placed here. `width` is in unscaled pixels.
    pub(super) fn speech(&self, words: &[Piece], look: Speech) -> Vec<gpui::Div> {
        let Speech {
            width,
            size,
            line,
            center,
        } = look;
        let rem_size = self.window.rem_size();
        let rtl = words.iter().any(|piece| is_rtl(&piece.text));
        let words: Vec<_> = words
            .iter()
            .map(|piece| Piece {
                text: directed(&piece.text, rtl),
                ..piece.clone()
            })
            .collect();
        let measure = |piece: &Piece| {
            let mut font = gpui::font(if piece.look == Look::Term {
                typography::MONO_TYPEFACE
            } else {
                typography::TYPEFACE
            });
            if piece.look == Look::Term {
                font.weight = gpui::FontWeight::SEMIBOLD;
            }
            let run = gpui::TextRun {
                len: piece.text.len(),
                font,
                color: gpui::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let text = self.window.text_system().shape_line(
                SharedString::from(piece.text.clone()),
                rem(size * piece.look.scale()).to_pixels(rem_size),
                &[run],
                None,
            );
            f32::from(rem(piece.look.padding()).to_pixels(rem_size))
                .mul_add(2.0, f32::from(text.width))
        };
        let widths: Vec<_> = words.iter().map(measure).collect();
        let space = size * 0.28;
        let pixels = |value: f32| f32::from(rem(value).to_pixels(rem_size));
        break_lines(&widths, pixels(space), pixels(width))
            .into_iter()
            .map(|range| {
                let row = &words[range];
                let order = word_order(row.iter().map(|piece| piece.text.as_str()), rtl);
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(rem(line))
                    .gap(rem(space))
                    .when(center, Styled::justify_center)
                    .when(!center && rtl, Styled::justify_end)
                    .whitespace_nowrap()
                    .font_family(typography::TYPEFACE)
                    .text_size(rem(size))
                    .line_height(rem(line))
                    .children(
                        order
                            .into_iter()
                            .map(|index| row[index].element(size, &self.scheme)),
                    )
            })
            .collect()
    }
}

/// How a paragraph of speech is set, in unscaled pixels.
#[derive(Clone, Copy)]
pub(super) struct Speech {
    pub width: f32,
    pub size: f32,
    pub line: f32,
    pub center: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Look {
    Plain,
    /// The word in question, as it was heard.
    Hot,
    /// The word in question, spelled as code.
    Term,
}

impl Look {
    const fn padding(self) -> f32 {
        match self {
            Self::Plain => 0.0,
            Self::Hot | Self::Term => 10.0,
        }
    }

    const fn scale(self) -> f32 {
        match self {
            Self::Term => 0.9,
            _ => 1.0,
        }
    }
}

/// A word, or words that stay together.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    pub text: String,
    pub look: Look,
    /// Being spoken right now.
    pub now: bool,
}

impl Piece {
    pub(super) fn words(text: &str) -> Vec<Self> {
        text.split_whitespace()
            .map(|word| Self {
                text: word.to_owned(),
                look: Look::Plain,
                now: false,
            })
            .collect()
    }

    fn element(&self, size: f32, scheme: &ColorScheme) -> gpui::Div {
        let word = div().flex_none().child(self.text.clone());
        let word = match self.look {
            Look::Plain => word,
            Look::Hot => word
                .line_height(rem(size * 1.5))
                .px(rem(self.look.padding()))
                .border_b_2()
                .border_color(color(scheme.on_surface)),
            Look::Term => word
                .line_height(rem(size * 1.35))
                .px(rem(self.look.padding()))
                .rounded_t(rem(shape::CORNER_SLIM))
                .border_b_2()
                .border_color(color(scheme.on_surface))
                .bg(color(scheme.surface_container_highest))
                .font_family(typography::MONO_TYPEFACE)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(rem(size * self.look.scale())),
        };
        word.when(self.now, |word| {
            word.rounded(rem(shape::CORNER_SLIM))
                .bg(color(scheme.primary))
                .text_color(color(scheme.on_primary))
        })
    }
}

/// Whether a word is written right to left.
fn is_rtl(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'))
}

/// Keeps the comma or full stop after an English word on its left in a right-to-left line, as
/// each word is shaped alone.
fn directed(word: &str, rtl: bool) -> String {
    const RIGHT_TO_LEFT_MARK: char = '\u{200f}';
    let trailing = word.ends_with([',', '.', '،', '؛', ':', '?', '؟', '!']);
    if rtl && trailing && !is_rtl(word.trim_end_matches(['،', '؛', '؟'])) {
        format!("{RIGHT_TO_LEFT_MARK}{word}")
    } else {
        word.to_owned()
    }
}

/// Part of a clip inside a stretch of the recording, placed as fractions of that stretch.
struct Part {
    clip: usize,
    source: (f64, f64),
    left: f64,
    width: f64,
}

fn pieces(layout: &Layout, start: f64, end: f64) -> Vec<Part> {
    let total = (end - start).max(0.001);
    let mut at = start.max(0.0);
    layout
        .sources(start, end)
        .into_iter()
        .map(|(clip, from, to)| {
            let length = (to - from) / layout.clips[clip].speed;
            let piece = Part {
                clip,
                source: (from, to),
                left: (at - start) / total,
                width: length / total,
            };
            at += length;
            piece
        })
        .collect()
}

pub(super) fn pane(scheme: &ColorScheme) -> gpui::Div {
    m3::panel(scheme)
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
        .gap(rem(GAP))
        .p(rem(PANE_PADDING))
}

/// A 16:9 frame for a picture, with rounded corners.
pub(super) fn frame(
    picture: Option<AnyElement>,
    ground: theme::RgbaToken,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .aspect_ratio(16.0 / 9.0)
        .overflow_hidden()
        .rounded(rem(shape::CORNER_SMALL))
        .bg(color(scheme.lane))
        .children(picture)
        .child(filmstrip::corner_mask(
            color(ground),
            shape::CORNER_SMALL,
            true,
        ))
}

/// The time in the corner of a picture.
pub(super) fn corner_tag(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    m3::media_tag(text, scheme)
        .absolute()
        .left(rem(10.0))
        .bottom(rem(10.0))
}

/// What a picture shows, larger, at its top.
pub(super) fn title_tag(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    m3::media_tag(text, scheme)
        .absolute()
        .left(rem(10.0))
        .top(rem(10.0))
        .px(rem(10.0))
        .py(rem(5.0))
        .m3_type(typography::TITLE_SMALL)
}

pub(super) fn heading(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .m3_type(typography::TITLE_MEDIUM)
        .child(text.into())
}

/// Muted small text that takes the row's color on an accent row.
pub(super) fn sub(
    text: impl Into<SharedString>,
    selected: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .m3_type(typography::BODY_SMALL)
        .when(!selected, |sub| {
            sub.text_color(color(scheme.on_surface_variant))
        })
        .child(text.into())
}

pub(super) fn column() -> gpui::Div {
    div().flex().flex_col().min_h_0()
}

pub(super) fn grow() -> gpui::Div {
    div().flex_1()
}

/// A scrolling list that takes the room its pane has left.
pub(super) fn scroll(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
}

/// A 44px row of a summary: a name and its value.
pub(super) fn step(
    name: impl gpui::IntoElement,
    value: impl Into<SharedString>,
    strong: bool,
    muted: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .h(rem(44.0))
        .px(rem(14.0))
        .rounded(rem(shape::CORNER_SMALL))
        .bg(color(if strong {
            scheme.surface_container_highest
        } else {
            scheme.surface_container
        }))
        .text_color(color(if muted {
            scheme.on_surface_variant
        } else {
            scheme.on_surface
        }))
        .child(div().m3_type(typography::LABEL_LARGE).child(name))
        .child(value.into())
}

/// Names on the left, values on the right.
pub(super) fn facts(rows: Vec<(String, String)>, scheme: &ColorScheme) -> gpui::Div {
    column()
        .flex_none()
        .gap(rem(8.0))
        .children(rows.into_iter().map(|(name, value)| {
            div()
                .flex()
                .gap(rem(24.0))
                .justify_between()
                .child(
                    div()
                        .flex_none()
                        .text_color(color(scheme.on_surface_variant))
                        .child(name),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_right()
                        .m3_type(typography::LABEL_LARGE)
                        .child(value),
                )
        }))
}

/// A thin bar filled to `part`.
pub(super) fn bar(part: f64, height: f32, scheme: &ColorScheme) -> gpui::Div {
    let corner = rem(height / 2.0);
    div()
        .w_full()
        .flex_none()
        .h(rem(height))
        .rounded(corner)
        .overflow_hidden()
        .bg(color(scheme.surface_container))
        .child(
            div()
                .h_full()
                .rounded(corner)
                .w(fraction(part.clamp(0.0, 1.0)))
                .bg(color(scheme.primary)),
        )
}

/// How a decision looks. Stripes go, dashes stay, dots wait and an empty box is undecided, so
/// nothing depends on telling colors apart.
fn pattern(state: State, ink: gpui::Rgba) -> Option<AnyElement> {
    let layer = div()
        .absolute()
        .inset_0()
        .rounded(rem(shape::CORNER_EXTRA_SMALL));
    match state {
        State::Remove => Some(
            layer
                .bg(gpui::pattern_slash(ink, 2.0, 5.0))
                .into_any_element(),
        ),
        State::Later | State::Held => Some(
            layer
                .child(
                    gpui::canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| dots(bounds, ink, window),
                    )
                    .size_full(),
                )
                .into_any_element(),
        ),
        State::Open | State::Keep => None,
    }
}

/// A 12px sample of a decision's pattern, beside its text.
pub(super) fn mark(state: State, selected: bool, scheme: &ColorScheme) -> gpui::Div {
    let ink = color(if selected {
        scheme.on_primary
    } else {
        scheme.on_surface
    });
    let quiet = if selected {
        ink
    } else {
        color(scheme.on_surface_variant)
    };
    let edge = || {
        div()
            .absolute()
            .inset_0()
            .rounded(rem(shape::CORNER_EXTRA_SMALL))
    };
    div()
        .relative()
        .flex_none()
        .w(rem(12.0))
        .h(rem(24.0))
        .rounded(rem(shape::CORNER_EXTRA_SMALL))
        .overflow_hidden()
        .children(pattern(state, ink))
        .child(match state {
            State::Keep => edge().border_2().border_dashed().border_color(ink),
            State::Open => edge().border(rem(1.5)).border_color(quiet),
            _ => edge().border_1().border_color(ink),
        })
}

/// The mark of a word that was corrected.
pub(super) fn solid_mark(selected: bool, scheme: &ColorScheme) -> gpui::Div {
    div()
        .flex_none()
        .w(rem(12.0))
        .h(rem(24.0))
        .rounded(rem(shape::CORNER_EXTRA_SMALL))
        .bg(color(if selected {
            scheme.on_primary
        } else {
            scheme.on_surface
        }))
}

/// A suggestion over footage. The caller places and sizes it.
pub(super) fn band(state: State, scheme: &ColorScheme) -> gpui::Div {
    let over = scheme.on_media_scrim;
    let ground = scheme.media_scrim;
    let edge = || {
        div()
            .absolute()
            .inset_0()
            .rounded(rem(shape::CORNER_EXTRA_SMALL))
    };
    let ink = color(over.with_alpha(if state == State::Remove { 0.75 } else { 0.95 }));
    div()
        .overflow_hidden()
        .rounded(rem(shape::CORNER_EXTRA_SMALL))
        .when(state != State::Keep, |band| {
            let ground = ground.with_alpha(if state == State::Open { 0.45 } else { 0.6 });
            band.bg(color(ground))
        })
        .children(pattern(state, ink))
        .child(match state {
            State::Keep => edge()
                .border_2()
                .border_dashed()
                .border_color(color(over.with_alpha(0.9))),
            _ => edge().border_1().border_color(color(over.with_alpha(0.8))),
        })
}

/// A 16px box that is empty, half or full.
pub(super) fn progress_box(
    progress: model::Progress,
    selected: bool,
    scheme: &ColorScheme,
) -> gpui::Div {
    let ink = color(if selected {
        scheme.on_primary
    } else {
        scheme.on_surface
    });
    div()
        .relative()
        .flex_none()
        .size(rem(16.0))
        .rounded(rem(shape::CORNER_EXTRA_SMALL))
        .map(|mark| match progress {
            model::Progress::Done => mark.bg(ink),
            _ => mark.border(rem(1.5)).border_color(ink),
        })
        .when(progress == model::Progress::Begun, |mark| {
            mark.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(gpui::relative(0.5))
                    .bg(ink),
            )
        })
}

/// The playhead over a lane, at a fraction of its width.
pub(super) fn playhead(at: f64, scheme: &ColorScheme) -> gpui::Div {
    div()
        .absolute()
        .top(rem(-6.0))
        .bottom(rem(-4.0))
        .left(fraction(at))
        .ml(rem(-2.5))
        .w(rem(5.0))
        .p(rem(1.0))
        .rounded(rem(shape::CORNER_HANDLE))
        .bg(color(scheme.surface))
        .child(
            div()
                .size_full()
                .rounded(rem(shape::CORNER_HANDLE))
                .bg(color(scheme.on_surface)),
        )
}

/// A labeled mark on a ruler.
pub(super) fn tick(at: f64, text: String, scheme: &ColorScheme) -> gpui::Div {
    div()
        .absolute()
        .top_0()
        .left(fraction(at))
        .h(rem(18.0))
        .pl(rem(5.0))
        .border_l_1()
        .border_color(color(scheme.surface_container_highest))
        .text_color(color(scheme.on_surface_variant))
        .m3_type(typography::LABEL_SMALL)
        .font_weight(gpui::FontWeight::NORMAL)
        .whitespace_nowrap()
        .child(text)
}

/// Round times to label on a ruler, at most `most` of them, clear of its right end.
pub(super) fn ticks(start: f64, end: f64, most: f64) -> Vec<f64> {
    const STEPS: [f64; 13] = [
        1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0,
    ];
    let span = end - start;
    let step = STEPS
        .into_iter()
        .find(|step| span / step <= most)
        .unwrap_or(7200.0);
    let limit = 0.06f64.mul_add(-span, end);
    let first = (start / step).ceil() * step;
    std::iter::successors(Some(first), |time| Some(time + step))
        .take_while(|time| *time < limit)
        .collect()
}

/// A lane's bounds from the last paint, to turn clicks into times.
pub(super) type Area = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(super) fn measured(area: &Area) -> impl gpui::IntoElement {
    let area = area.clone();
    gpui::canvas(move |bounds, _, _| area.set(Some(bounds)), |_, (), _, _| {})
        .absolute()
        .inset_0()
}

/// Where along a lane a pointer is, `0..=1`.
pub(super) fn along(area: &Area, position: gpui::Point<Pixels>) -> Option<f64> {
    area.get()
        .map(|bounds| timeline_slider_percent_from_bounds(position, bounds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rulers_use_round_times_and_stay_readable() {
        assert_eq!(
            ticks(0.0, 10_800.0, 6.0),
            [0.0, 1800.0, 3600.0, 5400.0, 7200.0, 9000.0]
        );
        let close = ticks(3076.0, 3322.0, 9.0);
        assert_eq!(close.first(), Some(&3090.0));
        assert!(close.len() <= 9);
        assert!(ticks(0.0, 0.5, 9.0).len() <= 1);
    }

    #[test]
    fn persian_is_told_from_english() {
        assert!(is_rtl("سلام"));
        assert!(is_rtl("useEffect‌ها"));
        assert!(!is_rtl("React.StrictMode"));
        assert_eq!(directed("request،", true), "\u{200f}request،");
        assert_eq!(directed("داریم.", true), "داریم.");
        assert_eq!(directed("request.", false), "request.");
    }

    #[test]
    fn a_stretch_over_two_clips_is_split_where_they_meet() {
        let clip = |path: &str, length: f64| MainClip {
            id: path.into(),
            path: path.into(),
            stream: Some(1),
            offset: 0,
            skip_gap: false,
            length: 0,
            speed: 1.0,
            ranges: vec![(0.0, length)],
        };
        let layout = Layout::new(vec![clip("a", 100.0), clip("b", 100.0)]);
        let parts = pieces(&layout, 75.0, 175.0);
        assert_eq!(parts.len(), 2);
        assert!((parts[0].width - 0.25).abs() < 1e-9);
        assert!((parts[1].left - 0.25).abs() < 1e-9);
        assert_eq!(parts[1].source, (0.0, 75.0));
    }
}

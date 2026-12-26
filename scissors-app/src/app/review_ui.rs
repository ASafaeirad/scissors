//! Pieces the full-screen speech reviews share, Clean up speech and Edit livestream: panes, marks,
//! footage, lanes that move the playhead and right-to-left text.
use super::{
    footage::Layout,
    livestream::model::{self, State},
    *,
};
use crate::material::{ColorScheme, Symbol, shape, typography};
use gpui::{AnyElement, Bounds, Pixels, SharedString};
use m3::{Button, ButtonVariant, M3Text, SegmentedButton};
use std::{cell::Cell, rc::Rc};

pub(in crate::app) const PANE_PADDING: f32 = 20.0;
pub(in crate::app) const GAP: f32 = 14.0;
pub(in crate::app) const CONTROL_GAP: f32 = 6.0;

pub(in crate::app) const fn rem(value: f32) -> gpui::Rems {
    theme::ui_rem(value)
}

pub(in crate::app) const fn fraction(value: f64) -> gpui::DefiniteLength {
    gpui::relative(crate::numeric::f64_to_f32(value))
}

/// What every piece of a screen needs to draw itself.
pub(in crate::app) struct Ui<'a, 'b> {
    pub scheme: ColorScheme,
    pub window: &'a mut Window,
    pub cx: &'a mut Context<'b, ScissorsRoot>,
}

/// What a button does.
pub(in crate::app) trait Act:
    Fn(&mut ScissorsRoot, &mut Window, &mut Context<ScissorsRoot>) + 'static
{
}
impl<T: Fn(&mut ScissorsRoot, &mut Window, &mut Context<ScissorsRoot>) + 'static> Act for T {}

impl Ui<'_, '_> {
    pub(in crate::app) fn listen(
        &self,
        act: impl Act,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        self.cx.listener(move |root, _: &ClickEvent, window, cx| {
            act(root, window, cx);
            cx.notify();
        })
    }

    /// The width left beside panes that take `taken`, in unscaled pixels.
    pub(in crate::app) fn room(&self, taken: f32) -> f32 {
        let scale = f32::from(self.window.rem_size()) / crate::appearance::BASE_REM_PX;
        (f32::from(self.window.viewport_size().width) / scale - 32.0 - taken).max(200.0)
    }

    /// The key beside a button's label. Small windows need the room for the label.
    pub(in crate::app) fn key_hint(&self, key: &'static str, accent: bool) -> Option<gpui::Div> {
        const ROOM: f32 = 1300.0;
        (self.room(0.0) >= ROOM - 32.0).then(|| m3::key_hint(key, accent, &self.scheme))
    }

    pub(in crate::app) fn button(
        &mut self,
        id: &'static str,
        label: impl Into<SharedString>,
        variant: ButtonVariant,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        self.press(Button::new(id, label, variant), id, true, act)
    }

    /// Builds a configured button. A disabled one keeps its place but does nothing.
    pub(in crate::app) fn press(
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
    pub(in crate::app) fn play(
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

    pub(in crate::app) fn segments<T: Copy + 'static>(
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
    pub(in crate::app) fn even_segments<T: Copy + 'static>(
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
    pub(in crate::app) fn speeds(&mut self, rate: f64) -> gpui::Div {
        const RATES: [f64; 3] = [1.0, 1.5, 2.0];
        let options = RATES
            .iter()
            .map(|&rate| (track_speed::format_speed(rate), rate))
            .collect();
        let selected = RATES.iter().position(|it| (it - rate).abs() < 0.01);
        let control = self.even_segments(
            "listening-rate",
            "Listening speed",
            options,
            selected,
            |root, rate, cx| root.set_preview_playback_rate(rate, Some(cx)),
        );
        div().flex_none().w(rem(170.0)).child(control)
    }

    /// A list row that is a button. Selected rows sit on the accent.
    pub(in crate::app) fn row(
        &self,
        id: String,
        label: String,
        selected: bool,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        m3::ListRow::new(id, label)
            .selected(selected)
            .build(&self.scheme)
            .on_click(self.listen(act))
    }

    /// A row that lies on a fill of its own.
    pub(in crate::app) fn card(
        &self,
        id: String,
        label: String,
        act: impl Act,
    ) -> gpui::Stateful<gpui::Div> {
        m3::ListRow::new(id, label)
            .filled()
            .build(&self.scheme)
            .on_click(self.listen(act))
    }

    /// A still of the recording, filling its parent.
    pub(in crate::app) fn picture(&mut self, layout: &Layout, time: f64) -> Option<AnyElement> {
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
    pub(in crate::app) fn thumbnail(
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
    pub(in crate::app) fn film(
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
    pub(in crate::app) fn wave(
        &mut self,
        layout: &Layout,
        (start, end): (f64, f64),
    ) -> Vec<AnyElement> {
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
    pub(in crate::app) fn frame(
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
    pub(in crate::app) fn speech(&self, words: &[Piece], look: Speech) -> Vec<gpui::Div> {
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
pub(in crate::app) struct Speech {
    pub width: f32,
    pub size: f32,
    pub line: f32,
    pub center: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum Look {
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
pub(in crate::app) struct Piece {
    pub text: String,
    pub look: Look,
    /// Being spoken right now.
    pub now: bool,
}

impl Piece {
    pub(in crate::app) fn words(text: &str) -> Vec<Self> {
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
pub(in crate::app) fn is_rtl(text: &str) -> bool {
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
    layout
        .sources(start, end)
        .into_iter()
        .filter_map(|(clip, from, to)| {
            let length = (to - from) / layout.clips[clip].speed;
            Some(Part {
                clip,
                source: (from, to),
                left: (layout.time(clip, from)? - start) / total,
                width: length / total,
            })
        })
        .collect()
}

pub(in crate::app) fn pane(scheme: &ColorScheme) -> gpui::Div {
    m3::panel(scheme)
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_hidden()
        .gap(rem(GAP))
        .p(rem(PANE_PADDING))
}

/// A 16:9 frame for a picture, with rounded corners.
pub(in crate::app) fn frame(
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
pub(in crate::app) fn corner_tag(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    m3::media_tag(text, scheme)
        .absolute()
        .left(rem(10.0))
        .bottom(rem(10.0))
}

/// What a picture shows, larger, at its top.
pub(in crate::app) fn title_tag(text: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    m3::media_tag(text, scheme)
        .absolute()
        .left(rem(10.0))
        .top(rem(10.0))
        .px(rem(10.0))
        .py(rem(5.0))
        .m3_type(typography::TITLE_SMALL)
}

pub(in crate::app) fn heading(text: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .m3_type(typography::TITLE_MEDIUM)
        .child(text.into())
}

/// Muted small text that takes the row's color on an accent row.
pub(in crate::app) fn sub(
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

pub(in crate::app) fn column() -> gpui::Div {
    div().flex().flex_col().min_h_0()
}

pub(in crate::app) fn grow() -> gpui::Div {
    div().flex_1()
}

/// A scrolling list that takes the room its pane has left.
pub(in crate::app) fn scroll(id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
}

/// A 44px row of a summary: a name and its value.
pub(in crate::app) fn step(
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
pub(in crate::app) fn facts(rows: Vec<(String, String)>, scheme: &ColorScheme) -> gpui::Div {
    column().flex_none().gap(rem(8.0)).children(
        rows.into_iter()
            .map(|(name, value)| m3::ListItem::new(name).value(value).build(scheme)),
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
pub(in crate::app) fn mark(state: State, selected: bool, scheme: &ColorScheme) -> gpui::Div {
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
pub(in crate::app) fn solid_mark(selected: bool, scheme: &ColorScheme) -> gpui::Div {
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
pub(in crate::app) fn band(state: State, scheme: &ColorScheme) -> gpui::Div {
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
pub(in crate::app) fn progress_box(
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
pub(in crate::app) fn playhead(at: f64, scheme: &ColorScheme) -> gpui::Div {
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
pub(in crate::app) fn tick(at: f64, text: String, scheme: &ColorScheme) -> gpui::Div {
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

/// Round times to label on a ruler, at most `most` of them and at least `least` seconds apart,
/// clear of its right end.
pub(in crate::app) fn ticks(start: f64, end: f64, most: f64, least: f64) -> Vec<f64> {
    const STEPS: [f64; 15] = [
        0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0,
        3600.0,
    ];
    let span = end - start;
    let step = STEPS
        .into_iter()
        .find(|step| *step >= least && span / step <= most)
        .unwrap_or(7200.0);
    let limit = 0.06f64.mul_add(-span, end);
    let first = (start / step).ceil() * step;
    std::iter::successors(Some(first), |time| Some(time + step))
        .take_while(|time| *time < limit)
        .collect()
}

/// A lane's bounds from the last paint, to turn clicks into times.
pub(in crate::app) type Area = Rc<Cell<Option<Bounds<Pixels>>>>;

pub(in crate::app) fn measured(area: &Area) -> impl gpui::IntoElement {
    let area = area.clone();
    gpui::canvas(move |bounds, _, _| area.set(Some(bounds)), |_, (), _, _| {})
        .absolute()
        .inset_0()
}

/// Where along a lane a pointer is, `0..=1`.
pub(in crate::app) fn along(area: &Area, position: gpui::Point<Pixels>) -> Option<f64> {
    area.get()
        .map(|bounds| timeline_slider_percent_from_bounds(position, bounds))
}

/// Moves the playhead along a lane.
pub(in crate::app) struct ScrubDrag(&'static str);
/// Moves an edge of the current cut.
pub(in crate::app) struct EdgeDrag {
    pub(in crate::app) start: bool,
}

/// Two or three panes side by side, taking the height that is left.
pub(in crate::app) fn columns() -> gpui::Div {
    div().flex().flex_1().min_w_0().min_h_0().gap(rem(GAP))
}

/// The name of the selected thing, over its details.
pub(in crate::app) fn title(text: String) -> gpui::Div {
    div()
        .min_w_0()
        .m3_type(typography::TRANSCRIPT)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
}

/// How far an arrow key moves something, a little or, with Shift, a lot.
pub(in crate::app) fn arrow_step(
    event: &gpui::KeyDownEvent,
    (small, large): (f64, f64),
) -> Option<f64> {
    let step = if event.keystroke.modifiers.shift {
        large
    } else {
        small
    };
    match event.keystroke.key.as_str() {
        "left" => Some(-step),
        "right" => Some(step),
        _ => None,
    }
}

/// Makes a lane move the playhead: by a click, a drag or the arrow keys. `at` and `step` are
/// fractions of the lane.
pub(in crate::app) fn scrubbed(
    lane: gpui::Stateful<gpui::Div>,
    label: &'static str,
    value: String,
    area: &Area,
    (at, step): (f64, f64),
    ui: &Ui,
    seek: impl Fn(&mut ScissorsRoot, f64, &mut Context<ScissorsRoot>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let seek = std::rc::Rc::new(seek);
    let (press, drag) = (seek.clone(), seek.clone());
    let (pressed, dragged) = (area.clone(), area.clone());
    let lane = lane
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            ui.cx.listener(move |root, event: &MouseDownEvent, _, cx| {
                if let Some(at) = along(&pressed, event.position) {
                    root.pause_preview(cx);
                    press(root, at, cx);
                    cx.notify();
                }
            }),
        )
        .on_drag(ScrubDrag(label), |_, _, _, cx| {
            cx.new(|_| project_timeline::MediaDragPreview)
        })
        .on_drag_move(
            ui.cx
                .listener(move |root, event: &DragMoveEvent<ScrubDrag>, _, cx| {
                    if event.drag(cx).0 == label
                        && let Some(at) = along(&dragged, event.event.position)
                    {
                        drag(root, at, cx);
                        cx.notify();
                    }
                }),
        )
        .on_key_down(
            ui.cx
                .listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    if let Some(step) = arrow_step(event, (step, step * 10.0)) {
                        cx.stop_propagation();
                        root.pause_preview(cx);
                        seek(root, (at + step).clamp(0.0, 1.0), cx);
                        cx.notify();
                    }
                }),
        );
    // No focus ring: a click focuses the lane, and the playhead already shows where the keys act.
    lane.role(gpui::Role::Slider)
        .aria_label(label)
        .aria_value(value)
        .focusable()
        .tab_stop(true)
}

/// Places a range on a lane that shows `window`, cut off at its ends.
pub(in crate::app) fn placed(
    element: gpui::Div,
    (start, end): (f64, f64),
    window: (f64, f64),
) -> gpui::Div {
    let span = (window.1 - window.0).max(0.001);
    let at = |time: f64| ((time - window.0) / span).clamp(0.0, 1.0);
    element
        .absolute()
        .left(fraction(at(start)))
        .w(fraction(at(end) - at(start)))
        .min_w(rem(5.0))
}

/// The preview as large as the room allows, in 16:9.
pub(in crate::app) fn stage(frame: gpui::Div) -> gpui::Div {
    div().relative().flex_1().min_h_0().child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(frame.max_h_full()),
    )
}

/// The cut being decided, with an edge along its top and bottom.
pub(in crate::app) fn current_band(
    state: State,
    range: (f64, f64),
    window: (f64, f64),
    scheme: &ColorScheme,
) -> gpui::Div {
    let ground = if state == State::Open {
        div().bg(color(scheme.on_media_scrim.with_alpha(0.22)))
    } else {
        band(state, scheme)
    };
    let line = || {
        div()
            .absolute()
            .left_0()
            .right_0()
            .h(rem(3.0))
            .bg(color(scheme.primary))
    };
    placed(div(), range, window)
        .top_0()
        .bottom_0()
        .child(ground.absolute().inset_0())
        .child(line().top_0())
        .child(line().bottom_0())
}

/// The handle on an edge of the cut.
/// `at` is a fraction of the lane, and `time` its label. `nudge` moves it by a number of
/// seconds, for the arrow keys.
pub(in crate::app) fn grip(
    id: &'static str,
    start: bool,
    (at, time): (f64, String),
    (small, large): (f64, f64),
    ui: &Ui,
    nudge: impl Fn(&mut ScissorsRoot, f64, &mut Context<ScissorsRoot>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let name = if start { "Start" } else { "End" };
    let grip = div()
        .id(id)
        .debug_selector(move || id.into())
        .absolute()
        .top_0()
        .bottom_0()
        .left(fraction(at))
        .ml(rem(-11.0))
        .w(rem(22.0))
        .flex()
        .justify_center()
        .occlude()
        .cursor_ew_resize()
        .child(
            div()
                .h_full()
                .w(rem(13.0))
                .p(rem(1.5))
                .rounded(rem(shape::CORNER_EXTRA_SMALL))
                .bg(color(scheme.media_scrim))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(rem(shape::CORNER_EXTRA_SMALL))
                        .bg(color(scheme.on_media_scrim))
                        .child(
                            div()
                                .w(rem(2.0))
                                .h(rem(20.0))
                                .bg(color(scheme.media_scrim.with_alpha(1.0))),
                        ),
                ),
        )
        .on_drag(EdgeDrag { start }, |_, _, _, cx| {
            cx.new(|_| project_timeline::MediaDragPreview)
        })
        .on_key_down(
            ui.cx
                .listener(move |root, event: &gpui::KeyDownEvent, _, cx| {
                    if let Some(step) = arrow_step(event, (small, large)) {
                        cx.stop_propagation();
                        nudge(root, step, cx);
                        cx.notify();
                    }
                }),
        );
    m3::apply_accessible(
        grip,
        gpui::Role::Slider,
        format!("{name} of the cut, {time}. Move with the arrow keys"),
        true,
        None,
        &scheme,
    )
}

/// A time with buttons that move it by one step either way.
pub(in crate::app) fn nudger(
    (earlier, later): (&'static str, &'static str),
    name: &'static str,
    step: &'static str,
    time: String,
    ui: &mut Ui,
    act: impl Fn(&mut ScissorsRoot, bool, &mut Context<ScissorsRoot>) + 'static,
) -> gpui::Div {
    let scheme = ui.scheme;
    let act = Rc::new(act);
    let mut button = |id: &'static str, symbol, forward: bool| {
        let act = act.clone();
        let way = if forward { "later" } else { "earlier" };
        m3::IconButton::new(id, symbol, format!("{name} {step} {way}"))
            .variant(m3::IconButtonVariant::Tonal)
            .build(&ui.scheme, ui.window, ui.cx)
            .debug_selector(move || id.into())
            .w(rem(36.0))
            .on_click(ui.listen(move |root, _, cx| act(root, forward, cx)))
    };
    let back = button(earlier, Symbol::Remove, false);
    let forward = button(later, Symbol::Add, true);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(rem(40.0))
        .pl(rem(12.0))
        .rounded(rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
        .child(
            div()
                .text_color(color(scheme.on_surface_variant))
                .child(name),
        )
        .child(back)
        .child(div().m3_type(typography::TITLE_SMALL).child(time))
        .child(forward)
}

/// A decision with its pattern. The one that was made is selected.
pub(in crate::app) fn decision(
    id: &'static str,
    name: &'static str,
    state: State,
    (on, enabled): (bool, bool),
    ui: &mut Ui,
    act: impl Act,
) -> gpui::Stateful<gpui::Div> {
    let button = Button::new(id, name, ButtonVariant::Tonal)
        .leading(mark(state, on, &ui.scheme))
        .selected(on);
    ui.press(button, id, enabled, act)
        .aria_toggled(gpui::Toggled::from(on))
        .gap(rem(10.0))
        .m3_type(typography::TITLE_SMALL)
}

/// A refusal needs the full message, even when the header has no room beside its tabs.
pub(in crate::app) fn cut_error(
    message: &str,
    ui: &mut Ui,
    dismiss: impl Act,
) -> gpui::Stateful<gpui::Div> {
    let dismiss = ui.button(
        "review-dismiss-error",
        "Dismiss",
        ButtonVariant::Text,
        dismiss,
    );
    m3::Notice::new("review-cut-error", message.to_owned())
        .beside()
        .action(dismiss)
        .build(&ui.scheme)
}

/// The bar above a review.
pub(in crate::app) struct TopBar {
    pub back: gpui::Stateful<gpui::Div>,
    pub title: &'static str,
    pub tabs: Option<gpui::Div>,
    /// Muted text beside the actions, or an error.
    pub note: Option<String>,
    pub failed: bool,
    pub toast: Option<gpui::Stateful<gpui::Div>>,
    pub meter: Option<gpui::Stateful<gpui::Div>>,
    pub action: Option<gpui::Stateful<gpui::Div>>,
}

pub(in crate::app) fn top_bar(bar: TopBar, ui: &Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let title = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(rem(8.0))
        .mx(rem(10.0))
        .m3_type(typography::PROJECT_TITLE)
        .child(m3::m3_icon(
            Symbol::Sparkle,
            false,
            20.0,
            color(scheme.on_surface),
        ))
        .child(bar.title);
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(rem(40.0))
        .gap(rem(CONTROL_GAP))
        .when(cfg!(target_os = "macos"), |header| {
            // The window's own close, minimize, and zoom buttons sit here.
            header.pl(rem(
                crate::TITLEBAR_MACOS_NATIVE_TRAFFIC_LIGHT_PLACEHOLDER_WIDTH,
            ))
        })
        .child(bar.back)
        .child(title)
        .children(bar.tabs)
        .child(
            chrome::titlebar_drag_surface(ui.cx)
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_end()
                .px(rem(10.0))
                .m3_type(typography::BODY_SMALL)
                .text_color(color(if bar.failed {
                    scheme.error
                } else {
                    scheme.on_surface_variant
                }))
                .children(bar.note.map(|note| div().truncate().child(note))),
        )
        .children(bar.toast)
        .children(bar.meter)
        .children(bar.action)
}

/// What just happened, in the bar. It goes away by itself after `left`, even when nothing else
/// changes. `scheduled` remembers that across frames.
pub(in crate::app) fn toast(
    id: &'static str,
    text: String,
    (left, scheduled): (Duration, &Cell<bool>),
    undo: Option<fn(&mut ScissorsRoot, &Context<ScissorsRoot>)>,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let toast = m3::Toast::new(id, text);
    let toast = match undo {
        Some(undo) => toast.action("Undo", ui.listen(move |root, _, cx| undo(root, cx))),
        None => toast,
    };
    if !scheduled.replace(true) {
        ui.cx
            .spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(left + Duration::from_millis(50))
                    .await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
    }
    toast
        .build(&ui.scheme)
        .min_h(rem(40.0))
        .h(rem(40.0))
        .max_w(rem(430.0))
        .mr(rem(GAP))
        .whitespace_nowrap()
}

impl ScissorsRoot {
    /// Pauses whatever a review plays.
    fn pause_preview(&mut self, cx: &Context<Self>) {
        if self.preview_ui.playback.is_playing() {
            self.apply_preview_media_command(PlaybackMediaCommand::pause(), true, Some(cx));
        }
    }
}

/// Breaks pieces into lines no wider than `width`, given each piece's width and a space's.
/// A piece wider than the line gets a line of its own.
pub(in crate::app) fn break_lines(widths: &[f32], space: f32, width: f32) -> Vec<Range<usize>> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut used = 0.0;
    for (index, piece) in widths.iter().enumerate() {
        if index > start && used + space + piece > width {
            lines.push(start..index);
            start = index;
            used = 0.0;
        }
        used = if index == start {
            *piece
        } else {
            used + space + piece
        };
    }
    if start < widths.len() {
        lines.push(start..widths.len());
    }
    lines
}

/// The visual order of words that are shaped one by one, first the leftmost.
pub(in crate::app) fn word_order<'a>(
    words: impl IntoIterator<Item = &'a str>,
    rtl: bool,
) -> Vec<usize> {
    use unicode_bidi::{Level, ParagraphBidiInfo};

    let mut text = String::new();
    let mut positions = Vec::new();
    for word in words {
        positions.push(text.len());
        text.push_str(word);
        text.push(' ');
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let bidi = ParagraphBidiInfo::new(&text, Some(base));
    let levels: Vec<_> = positions.iter().map(|&i| bidi.levels[i]).collect();
    ParagraphBidiInfo::reorder_visual(&levels)
}

/// Paints a grid of small dots over the visible part of `bounds`.
pub(in crate::app) fn dots(bounds: Bounds<Pixels>, ink: gpui::Rgba, window: &mut Window) {
    let scale = window.rem_size().as_f32() / crate::appearance::BASE_REM_PX;
    let (step, dot) = (6.0 * scale, 2.4 * scale);
    let visible = bounds.intersect(&window.content_mask().bounds);
    let count = |start: Pixels, end: Pixels| {
        crate::numeric::f64_to_u32(f64::from(((end - start).as_f32() / step).floor().max(0.0)))
    };
    let first_column = crate::numeric::f64_to_u32(f64::from(
        ((visible.left() - bounds.left()).as_f32() / step)
            .floor()
            .max(0.0),
    ));
    for column in first_column..count(bounds.left(), visible.right()) {
        for row in 0..count(bounds.top(), visible.bottom()) {
            let offset = |index: u32| {
                px((crate::numeric::u32_to_f32(index) + 0.5).mul_add(step, -dot / 2.0))
            };
            window.paint_quad(
                gpui::fill(
                    Bounds::new(
                        point(bounds.left() + offset(column), bounds.top() + offset(row)),
                        gpui::size(px(dot), px(dot)),
                    ),
                    ink,
                )
                .corner_radii(px(dot / 2.0)),
            );
        }
    }
}

pub(in crate::app) fn time_left(seconds: Option<f64>) -> String {
    match seconds {
        None => "Working out the time left".to_owned(),
        Some(seconds) if seconds >= 60.0 => {
            format!("About {:.0} min left", (seconds / 60.0).ceil())
        }
        Some(seconds) => format!("About {:.0} s left", seconds.max(1.0).ceil()),
    }
}

pub(in crate::app) fn clip_name(path: &str) -> String {
    let name = std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.into(), std::ffi::OsStr::to_string_lossy);
    labels::display_name(&name).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use footage::MainClip;

    #[test]
    fn rulers_use_round_times_and_stay_readable() {
        assert_eq!(
            ticks(0.0, 10_800.0, 6.0, 1.0),
            [0.0, 1800.0, 3600.0, 5400.0, 7200.0, 9000.0]
        );
        let close = ticks(3076.0, 3322.0, 9.0, 1.0);
        assert_eq!(close.first(), Some(&3090.0));
        assert!(close.len() <= 9);
        assert!(ticks(0.0, 0.5, 9.0, 1.0).len() <= 1);
        assert_eq!(
            ticks(4.0, 5.5, 9.0, 0.25),
            [4.0, 4.25, 4.5, 4.75, 5.0, 5.25]
        );
    }

    #[test]
    fn lines_fill_to_the_width_and_an_overlong_piece_stands_alone() {
        assert_eq!(
            break_lines(&[30.0, 30.0, 30.0], 5.0, 70.0),
            vec![0..2, 2..3]
        );
        assert_eq!(break_lines(&[100.0, 10.0], 5.0, 50.0), vec![0..1, 1..2]);
        assert_eq!(
            break_lines(&[], 5.0, 50.0),
            Vec::<std::ops::Range<usize>>::new()
        );
    }

    #[test]
    fn time_left_rounds_up_to_whole_units() {
        assert_eq!(time_left(None), "Working out the time left");
        assert_eq!(time_left(Some(26.2)), "About 27 s left");
        assert_eq!(time_left(Some(61.0)), "About 2 min left");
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

//! The words of the transcript with the suggestions among them. Every word is a button, and a
//! suggestion's pattern says what happens to it.
use super::*;
use crate::app::cleanup::review::Token;
use gpui::{ElementId, Pixels};
use review_ui::{break_lines, word_order};

/// How transcript text is set, in unscaled pixels. A line is as tall as the marks in it.
#[derive(Clone, Copy)]
pub(super) struct Setting {
    pub size: f32,
    pub line: f32,
}

/// Room for the outline of the current suggestion at the text's edges.
pub(super) const INSET: f32 = 8.0;
/// What a word keeps free on either side.
const WORD_SPACE: f32 = 4.0;

/// A stretch of the transcript to draw.
pub(super) struct Passage<'a> {
    pub review: &'a Review,
    pub rules: &'a Rules,
    pub tokens: &'a [Token],
    /// Tells the words of one passage from another's.
    pub id: usize,
    pub rtl: bool,
    /// The project time that is heard, while something plays.
    pub heard: Option<f64>,
    /// The current suggestion is cut while its preview plays, so only its join is left.
    pub joined: bool,
}

/// The token being spoken at `time`, if the passage is playing.
fn heard_token(tokens: &[Token], time: f64) -> Option<usize> {
    /// How long the last word of a passage can stay lit.
    const LAST_WORD: f64 = 1.0;
    let starts = |token: &Token| match token {
        Token::Word { time, .. } => Some(*time),
        Token::Mark { .. } => None,
    };
    let index = tokens
        .iter()
        .rposition(|token| starts(token).is_some_and(|start| start <= time))?;
    let next = tokens[index + 1..].iter().find_map(starts);
    let from = starts(&tokens[index])?;
    (time < next.unwrap_or(f64::INFINITY).min(from + LAST_WORD)).then_some(index)
}

/// What a click on part of a passage does.
#[derive(Clone, Copy)]
enum Target {
    Seek(f64),
    Select(usize),
}

/// A word or a suggestion as it reads in the transcript.
struct Part {
    /// Its position in the passage.
    token: usize,
    text: String,
    style: Style,
    target: Target,
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Word,
    /// A pause shows its length instead of a word.
    Mark {
        state: State,
        pause: bool,
        current: bool,
    },
    /// Where the current suggestion was.
    Join,
}

impl Style {
    const fn small(self) -> bool {
        matches!(self, Self::Mark { pause: true, .. } | Self::Join)
    }

    /// Padding on either side of a part, and the margin outside it.
    const fn spacing(self) -> (f32, f32) {
        match self {
            Self::Word => (WORD_SPACE - 1.0, 1.0),
            Self::Mark { pause: true, .. } => (10.0, 5.0),
            Self::Mark { .. } => (9.0, 5.0),
            Self::Join => (6.0, 5.0),
        }
    }
}

impl Passage<'_> {
    /// Pauses that are left out drop out, and words that are left out read like any other.
    fn parts(&self) -> Vec<Part> {
        let session = &self.review.session;
        let part = |(token, it): (usize, &Token)| {
            let (text, style, target) = match it {
                Token::Word { text, time } => (text.clone(), Style::Word, Target::Seek(*time)),
                Token::Mark { entry, text } => {
                    let current = self.review.current == Some(*entry);
                    let pause = session.entries[*entry].kind == Kind::Pause;
                    let state = session
                        .state(*entry, self.rules)
                        .filter(|_| self.review.marks(*entry, self.rules));
                    let time = session.entries[*entry].range.0;
                    let (text, style) = match state {
                        None if pause => return None,
                        None => (text.clone(), Style::Word),
                        Some(_) if current && self.joined => {
                            let (start, end) = session.cut_range(*entry, self.rules);
                            (format!("−{}", length(end - start)), Style::Join)
                        }
                        Some(state) => {
                            let style = Style::Mark {
                                state,
                                pause,
                                current,
                            };
                            (text.clone(), style)
                        }
                    };
                    let target = match style {
                        Style::Word => Target::Seek(time),
                        _ => Target::Select(*entry),
                    };
                    (text, style, target)
                }
            };
            Some(Part {
                token,
                text,
                style,
                target,
            })
        };
        self.tokens.iter().enumerate().filter_map(part).collect()
    }

    /// The passage as rows of words and marks, right to left for Persian.
    pub(super) fn draw(&self, width: Pixels, setting: Setting, ui: &Ui) -> gpui::Div {
        let parts = self.parts();
        let rem_size = ui.window.rem_size();
        let measure = |part: &Part| -> f32 {
            let mut font = gpui::font(typography::TYPEFACE);
            let size = if part.style.small() {
                font.weight = typography::LABEL_MEDIUM.weight;
                typography::LABEL_MEDIUM.size
            } else {
                setting.size
            };
            let run = gpui::TextRun {
                len: part.text.len(),
                font,
                color: gpui::Hsla::default(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = ui.window.text_system().shape_line(
                SharedString::from(part.text.clone()),
                rem(size).to_pixels(rem_size),
                &[run],
                None,
            );
            let (padding, margin) = part.style.spacing();
            f32::from(line.width + rem(2.0 * (padding + margin)).to_pixels(rem_size))
        };
        let widths: Vec<f32> = parts.iter().map(measure).collect();
        // Before the first paint the width is unknown: keep each passage on one line.
        let limit = if width > px(0.0) {
            f32::from(width) - 2.0
        } else {
            f32::INFINITY
        };
        let heard = self.heard.and_then(|time| heard_token(self.tokens, time));
        let rows = break_lines(&widths, 0.0, limit).into_iter().map(|range| {
            let line = &parts[range];
            let words = order(line, self.rtl).into_iter().map(|index| {
                let part = &line[index];
                let id = ("cleanup-token", (self.id << 16) | part.token);
                draw_part(part, heard == Some(part.token), id.into(), setting, ui)
            });
            div()
                .w_full()
                .flex()
                .flex_none()
                .items_center()
                .h(rem(setting.line))
                .when(self.rtl, Styled::justify_end)
                .children(words)
        });
        column()
            .flex_none()
            .font_family(typography::TYPEFACE)
            .text_size(rem(setting.size))
            .line_height(rem(setting.size * 1.5))
            .children(rows)
    }
}

/// GPUI shapes each clickable word separately. Resolve their visual order together so an
/// English phrase inside Persian keeps its left-to-right order. Pauses belong to the timeline,
/// independent of the digits inside them.
fn order(line: &[Part], rtl: bool) -> Vec<usize> {
    let words = line.iter().map(|part| {
        if !part.style.small() {
            part.text.as_str()
        } else if rtl {
            "\u{200f}"
        } else {
            "\u{200e}"
        }
    });
    word_order(words, rtl)
}

fn draw_part(
    part: &Part,
    heard: bool,
    id: ElementId,
    setting: Setting,
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let scheme = ui.scheme;
    let target = part.target;
    let (padding, margin) = part.style.spacing();
    let hover = color(scheme.surface_container_high);
    let base = div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h_full()
        .whitespace_nowrap()
        .px(rem(padding))
        .mx(rem(margin))
        .rounded(rem(shape::CORNER_EXTRA_SMALL))
        .cursor_pointer()
        .on_click(ui.listen(move |root, _, cx| match target {
            Target::Seek(time) => {
                root.stop_cleanup_preview(cx);
                root.seek_cleanup(time, cx);
            }
            Target::Select(index) => root.select_entry(index, cx),
        }));
    let (state, pause, current) = match part.style {
        Style::Word => {
            return base
                .when(heard, |word| {
                    word.bg(color(scheme.surface_container_highest))
                })
                .hover(move |word| word.bg(hover))
                .child(part.text.clone());
        }
        Style::Join => {
            return base
                .gap(rem(8.0))
                .m3_type(typography::LABEL_MEDIUM)
                .text_color(color(scheme.on_surface_variant))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(rem(3.0))
                        .bg(color(scheme.on_surface)),
                )
                .child(div().pl(rem(4.0)).child(part.text.clone()));
        }
        Style::Mark {
            state,
            pause,
            current,
        } => (state, pause, current),
    };
    let label = format!("{}, {}", part.text, status(state));
    let struck = state == State::Remove && !pause;
    // GPUI draws strikethroughs past the end of right-to-left words, so draw a bar.
    let text = div()
        .relative()
        .child(part.text.clone())
        .when(struck, |text| text.child(strike(color(scheme.on_surface))));
    let mark = base
        .when(pause, |mark| {
            mark.h(rem(setting.line - 8.0))
                .m3_type(typography::LABEL_MEDIUM)
        })
        .hover(move |mark| mark.bg(hover))
        .children(ground(state, &scheme))
        .child(text)
        .when(current, |mark| {
            mark.child(
                div()
                    .absolute()
                    .inset(rem(-5.0))
                    .rounded(rem(shape::CORNER_SMALL))
                    .border(rem(3.0))
                    .border_color(color(scheme.on_surface)),
            )
        });
    m3::apply_accessible(mark, gpui::Role::Button, label, true, None, &scheme)
}

/// The bar through a word that goes.
pub(super) fn strike(ink: gpui::Rgba) -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(gpui::relative(0.52))
        .h(rem(2.0))
        .bg(ink)
}

/// How a decision looks behind a word: a box waits, stripes go, dashes stay and dots are for
/// later.
fn ground(state: State, scheme: &ColorScheme) -> Vec<AnyElement> {
    let layer = || {
        div()
            .absolute()
            .inset_0()
            .rounded(rem(shape::CORNER_EXTRA_SMALL))
    };
    let muted = color(scheme.on_surface_variant);
    let strong = color(scheme.surface_container_highest);
    match state {
        State::Open => vec![
            layer()
                .border(rem(1.5))
                .border_color(color(scheme.on_surface))
                .into_any_element(),
        ],
        State::Remove => vec![
            layer()
                .bg(gpui::pattern_slash(strong, 2.0, 5.0))
                .into_any_element(),
            layer().border_1().border_color(strong).into_any_element(),
        ],
        State::Keep => vec![
            layer()
                .border_2()
                .border_dashed()
                .border_color(muted)
                .into_any_element(),
        ],
        State::Later | State::Held => vec![
            gpui::canvas(
                |_, _, _| (),
                move |bounds, (), window, _| dotted(bounds, muted, window),
            )
            .absolute()
            .inset_0()
            .into_any_element(),
        ],
    }
}

/// Paints an outline of dots, which GPUI has no border style for.
fn dotted(bounds: gpui::Bounds<Pixels>, ink: gpui::Rgba, window: &mut Window) {
    let scale = window.rem_size().as_f32() / crate::appearance::BASE_REM_PX;
    let (dot, step) = (3.0 * scale, 6.0 * scale);
    let (width, height) = (
        bounds.size.width.as_f32() - dot,
        bounds.size.height.as_f32() - dot,
    );
    let mut paint = |x: f32, y: f32| {
        let at = bounds.origin + gpui::point(px(x), px(y));
        let dot = gpui::Bounds::new(at, gpui::size(px(dot), px(dot)));
        window.paint_quad(gpui::fill(dot, ink).corner_radii(dot.size.width / 2.0));
    };
    for (length, across) in [(width, true), (height, false)] {
        let count = crate::numeric::f64_to_u32(f64::from((length / step).round().max(1.0)));
        for index in 0..=count {
            let along =
                length * crate::numeric::u32_to_f32(index) / crate::numeric::u32_to_f32(count);
            if across {
                paint(along, 0.0);
                paint(along, height);
            } else if index > 0 && index < count {
                paint(0.0, along);
                paint(width, along);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_language_lines_preserve_word_and_pause_order() {
        let mut line: Vec<_> = ["سلام", "Docker", "Compose", "1.2 s", "امروز"]
            .into_iter()
            .enumerate()
            .map(|(token, text)| Part {
                token,
                text: text.into(),
                target: Target::Select(token),
                style: Style::Word,
            })
            .collect();
        line[3].style = Style::Mark {
            state: State::Keep,
            pause: true,
            current: false,
        };
        assert_eq!(order(&line, true), [4, 3, 1, 2, 0]);
        assert_eq!(order(&line, false), [0, 1, 2, 3, 4]);
        assert_eq!(order(&line[1..3], true), [0, 1]);
    }

    #[test]
    fn the_spoken_word_stays_lit_until_the_next_one() {
        let word = |time: f64| Token::Word {
            text: "word".into(),
            time,
        };
        let tokens = [
            word(1.0),
            Token::Mark {
                entry: 0,
                text: "1.2 s".into(),
            },
            word(1.5),
        ];
        assert_eq!(heard_token(&tokens, 0.5), None);
        assert_eq!(heard_token(&tokens, 1.2), Some(0));
        assert_eq!(heard_token(&tokens, 1.6), Some(2));
        assert_eq!(heard_token(&tokens, 9.0), None);
    }
}

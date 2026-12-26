//! The full-screen livestream views: setup, scan, words, sections, review and draft.
mod draft;
mod review;
mod scanning;
mod sections;
mod setup;
mod words;

use super::{
    model::{State, Term},
    *,
};
use crate::material::{ColorScheme, Symbol, shape, typography};
use m3::{Button, ButtonVariant, M3Text};
use review_ui::{
    Area, CONTROL_GAP, EdgeDrag, GAP, Look, PANE_PADDING, Piece, Speech, TopBar, Ui, along,
    arrow_step, band, column, columns, corner_tag, current_band, decision, facts, fraction, frame,
    grip, grow, heading, mark, measured, nudger, pane, placed, playhead, progress_box, rem, scroll,
    scrubbed, solid_mark, stage, step, sub, tick, ticks, title, title_tag, toast, top_bar,
};

/// Lanes that turn a pointer into a time, measured on the last paint.
#[derive(Default)]
pub(super) struct Lanes {
    sections: Area,
    cut: Area,
    draft: Area,
}

/// Moves the line in front of a section.
struct BoundaryDrag(usize);
/// Everything a screen reads, worked out once per frame.
pub(super) struct Shown {
    edit: Edit,
    layout: Arc<Layout>,
    views: Vec<SectionView>,
    /// Position of the selected section.
    section: usize,
    /// The playhead in recording time.
    time: f64,
    changed: Vec<(f64, f64)>,
    output_length: f64,
    playing: Option<Play>,
}

impl Shown {
    fn section(&self) -> &SectionView {
        &self.views[self.section]
    }

    fn is_playing(&self, play: Play) -> bool {
        self.playing == Some(play)
    }

    /// Whether a section was edited on the timeline since the scan.
    fn is_changed(&self, view: &SectionView) -> bool {
        footage::covered(&self.changed, view.start, view.end) > 0.05
    }

    /// The line being said at the playhead.
    fn caption(&self, ui: &Ui, width: f32) -> gpui::Div {
        let row = div()
            .flex_none()
            .h(rem(32.0))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden();
        let Some(line) = self.edit.caption_at(self.time) else {
            return row.when(!self.edit.lines.is_empty(), |row| {
                row.text_color(color(ui.scheme.on_surface_variant))
                    .m3_type(typography::VIDEO_CAPTION)
                    .child("No speech here")
            });
        };
        let line = &self.edit.lines[line];
        let mut rows = ui.speech(
            &Piece::words(&line.text),
            Speech {
                width,
                size: typography::VIDEO_CAPTION.size,
                line: typography::VIDEO_CAPTION.line_height,
                center: true,
            },
        );
        if rows.is_empty() {
            return row;
        }
        // A long line shows the part being said.
        let done = ((self.time - line.start) / (line.end - line.start).max(0.1)).clamp(0.0, 0.999);
        let at =
            crate::numeric::f64_to_u64(done * f64::from(crate::numeric::usize_to_f32(rows.len())));
        let at = usize::try_from(at).unwrap_or(0).min(rows.len() - 1);
        row.child(rows.swap_remove(at))
    }
}

/// Where the line with a word starts.
pub(super) fn term_time(edit: &Edit, term: &Term) -> f64 {
    line_of(edit, term).map_or(0.0, |index| edit.lines[index].start)
}

/// The line a word was heard in, with a moment around it.
pub(super) fn term_line(edit: &Edit, term: &Term) -> (f64, f64) {
    let (start, end) = line_of(edit, term).map_or((0.0, 1.0), |index| {
        (edit.lines[index].start, edit.lines[index].end)
    });
    ((start - 0.3).max(0.0), (end + 0.4).min(edit.duration))
}

fn line_of(edit: &Edit, term: &Term) -> Option<usize> {
    let (from, _) = term.spans[0];
    let index = edit.lines.partition_point(|line| line.words.1 <= from);
    (index < edit.lines.len()).then_some(index)
}

/// Where to start looking at a cut: the line before it, unless that is far away.
pub(super) fn lead_in(edit: &Edit, cut: &Cut) -> f64 {
    const FAR: f64 = 30.0;
    let (start, _) = cut.range();
    edit.lines
        .partition_point(|line| line.start < start - 0.5)
        .checked_sub(1)
        .map(|index| edit.lines[index].start)
        .filter(|time| start - time < FAR)
        .unwrap_or_else(|| (start - JOIN_CONTEXT).max(0.0))
}

/// Whether a section can be split at `time`, leaving both parts worth having.
pub(super) fn splits(view: &SectionView, time: f64) -> bool {
    const SHORTEST: f64 = 10.0;
    time > view.start + SHORTEST && time < view.end - SHORTEST
}

/// The section to go on with: one already begun, or else the first that isn't reviewed.
fn next_up(views: &[SectionView]) -> Option<&SectionView> {
    let begun = |view: &&SectionView| view.progress == model::Progress::Begun;
    let left = |view: &&SectionView| view.progress != model::Progress::Done && view.ready;
    views.iter().find(begun).or_else(|| views.iter().find(left))
}

impl ScissorsRoot {
    fn livestream_shown(&self) -> Option<Shown> {
        let livestream = &self.project.livestream;
        let job = livestream.job.as_ref()?;
        let views = job.edit.views();
        let section = views
            .iter()
            .position(|view| view.id == livestream.place.section)
            .unwrap_or(0);
        Some(Shown {
            output_length: Timeline {
                scanned: &job.layout,
                track: &self.livestream_track(),
            }
            .playback(0.0, job.edit.duration, &job.edit.removed())
            .iter()
            .map(|(from, to)| to - from)
            .sum::<f64>()
                / livestream.multiplier(),
            edit: job.edit.clone(),
            layout: job.layout.clone(),
            views,
            section,
            time: self.livestream_time(),
            changed: livestream.changed(),
            playing: self.preview_ui.review.livestream(),
        })
    }

    pub(in crate::app) fn render_livestream(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.project.livestream.absorb();
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        let mut ui = Ui { scheme, window, cx };
        let shown = self.livestream_shown();
        let screen = self.project.livestream.screen();
        // Without sections there is nothing to show but the scan.
        let shown = shown.filter(|shown| screen == Screen::Scan || !shown.views.is_empty());
        let (header, body) = match (&shown, screen) {
            (_, Screen::Setup) | (None, _) => {
                let header = header(self, None, &mut ui);
                (header, setup::screen(self, &mut ui))
            }
            (Some(shown), screen) => {
                let header = header(self, Some(shown), &mut ui);
                let body = match screen {
                    Screen::Setup | Screen::Scan => scanning::screen(self, shown, &mut ui),
                    Screen::Words => words::screen(self, shown, &mut ui),
                    Screen::Sections => sections::screen(self, shown, &mut ui),
                    Screen::Review => review::screen(self, shown, &mut ui),
                    Screen::Draft => draft::screen(self, shown, &mut ui),
                };
                (header, body)
            }
        };
        let confirm = shown
            .filter(|_| self.project.livestream.confirming)
            .map(|shown| draft::confirm(self, &shown, &mut ui));
        div()
            .id("livestream-screen")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap(rem(GAP))
            .p(rem(16.0))
            .overflow_hidden()
            .bg(color(scheme.surface))
            .text_color(color(scheme.on_surface))
            .m3_type(typography::BODY_MEDIUM)
            .font_features(crate::assets::scissors_tabular_number_font_features())
            .child(header)
            .children(self.project.livestream.cut_error.as_ref().map(|message| {
                review_ui::cut_error(message, &mut ui, |root, _, _| {
                    root.project.livestream.cut_error = None;
                })
            }))
            .child(body)
            .children(confirm)
    }
}

fn header(root: &ScissorsRoot, shown: Option<&Shown>, ui: &mut Ui) -> gpui::Div {
    let scheme = ui.scheme;
    let livestream = &root.project.livestream;
    let screen = livestream.screen();
    let reviewing = shown.filter(|_| !matches!(screen, Screen::Setup | Screen::Scan));
    let back = ui.button(
        "livestream-back",
        "Back to editor",
        ButtonVariant::Tonal,
        |root, _, cx| root.close_livestream(cx),
    );
    let tabs = reviewing.map(|shown| {
        let left = shown.edit.words_left();
        let words = if left > 0 {
            format!("Words {left}")
        } else {
            "Words".to_owned()
        };
        let options = vec![
            (words, Screen::Words),
            ("Sections".to_owned(), Screen::Sections),
            ("Draft".to_owned(), Screen::Draft),
        ];
        let selected = match screen {
            Screen::Words => 0,
            Screen::Draft => 2,
            _ => 1,
        };
        div().flex_none().child(
            ui.segments(
                "livestream-tabs",
                "Where you are",
                options,
                Some(selected),
                |root, screen, cx| root.livestream_go(screen, cx),
            )
            // As wide as in the design, where each tab has room around its label.
            .w(rem(if left > 0 { 249.0 } else { 236.0 })),
        )
    });
    let error = root.project.error.clone();
    let failed = error.is_some();
    let note = error.or_else(|| {
        if reviewing.is_some() && livestream.needs_rescan {
            return Some("New or overlapping footage. Start a new scan from Sections.".to_owned());
        }
        (screen == Screen::Setup)
            .then(|| setup::note(root))
            .flatten()
    });
    let toast = livestream
        .said
        .as_ref()
        .filter(|said| said.since.elapsed() < TOAST)
        .map(|said| {
            let undo: Option<fn(&mut ScissorsRoot, &Context<ScissorsRoot>)> =
                said.undo.is_some().then_some(ScissorsRoot::undo_livestream);
            let left = TOAST.saturating_sub(said.since.elapsed());
            toast(
                "livestream-said",
                said.text.clone(),
                (left, &said.scheduled),
                undo,
                ui,
            )
        });
    let meter = reviewing.map(|shown| meter(livestream, shown, &scheme));
    let action = action(root, shown, ui);
    top_bar(
        TopBar {
            back,
            title: "Edit livestream",
            tabs,
            note,
            failed,
            toast,
            meter,
            action,
        },
        ui,
    )
}

/// The main action of the screen, last in the header.
fn action(
    root: &ScissorsRoot,
    shown: Option<&Shown>,
    ui: &mut Ui,
) -> Option<gpui::Stateful<gpui::Div>> {
    let livestream = &root.project.livestream;
    let screen = livestream.screen();
    let Some(shown) = shown.filter(|_| screen != Screen::Setup) else {
        let ready = root.livestream_blocked().is_none() && !root.is_processing;
        let button = Button::new("livestream-start", "Start scan", ButtonVariant::Filled);
        return Some(
            ui.press(button, "livestream-start", ready, |root, _, cx| {
                root.new_livestream_scan(cx);
            })
            .px(rem(20.0)),
        );
    };
    let button = match screen {
        Screen::Scan if livestream.scanning.is_some() => {
            return Some(ui.button(
                "livestream-pause",
                "Pause",
                ButtonVariant::Tonal,
                |root, _, _| root.pause_livestream_scan(),
            ));
        }
        Screen::Scan if livestream.unfinished() && livestream.ended == Ended::Paused => {
            return Some(ui.button(
                "livestream-resume",
                "Resume scan",
                ButtonVariant::Tonal,
                |root, _, cx| root.start_livestream_scan(cx),
            ));
        }
        Screen::Setup | Screen::Scan | Screen::Review => return None,
        Screen::Words => ui.button(
            "livestream-to-sections",
            "Continue to sections",
            ButtonVariant::Filled,
            |root, _, cx| root.livestream_go(Screen::Sections, cx),
        ),
        Screen::Sections => match next_up(&shown.views) {
            Some(view) => {
                let id = view.id;
                ui.button(
                    "livestream-continue",
                    format!("Continue with {:02}", view.index + 1),
                    ButtonVariant::Filled,
                    move |root, _, cx| root.review_livestream_section(id, cx),
                )
            }
            None => ui.button(
                "livestream-to-draft",
                "Preview draft",
                ButtonVariant::Filled,
                |root, _, cx| root.livestream_go(Screen::Draft, cx),
            ),
        },
        Screen::Draft => {
            let cuts = root.livestream_cuts_left().len();
            let ready = cuts > 0
                && !root.is_processing
                && shown.changed.is_empty()
                && !livestream.needs_rescan;
            let button = Button::new(
                "livestream-apply",
                format!("Apply {}", many(cuts, "cut", "cuts")),
                ButtonVariant::Filled,
            );
            ui.press(button, "livestream-apply", ready, |root, _, cx| {
                root.stop_livestream_playback(cx);
                root.project.livestream.confirming = true;
            })
        }
    };
    Some(button.px(rem(20.0)))
}

/// The draft's length against the goal. The accent part is what reviewed sections add up to.
fn meter(
    livestream: &Livestream,
    shown: &Shown,
    scheme: &ColorScheme,
) -> gpui::Stateful<gpui::Div> {
    const HEIGHT: f32 = 8.0;
    let edit = &shown.edit;
    let whole = edit.duration.max(1.0);
    let draft = edit.draft_length();
    let reviewed: f64 = shown
        .views
        .iter()
        .filter(|view| view.progress == model::Progress::Done)
        .map(|view| view.draft)
        .sum();
    let (name, goal) = livestream.goal();
    let goal_text = if goal.is_some() {
        format!("Goal {name}")
    } else {
        name.to_owned()
    };
    let fill = |part: f64, role: theme::RgbaToken| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(fraction(part / whole))
            .rounded(rem(HEIGHT / 2.0))
            .bg(color(role))
    };
    div()
        .id("livestream-meter")
        .role(gpui::Role::Meter)
        .aria_label(format!(
            "Draft is {} of {}. {} reviewed. {goal_text}.",
            length(draft),
            length(whole),
            length(reviewed)
        ))
        .aria_numeric_value(reviewed)
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(whole)
        .flex_none()
        .w(rem(270.0))
        .mr(rem(10.0))
        .pb(rem(5.0))
        .child(
            div()
                .flex()
                .justify_between()
                .gap(rem(12.0))
                .m3_type(typography::BODY_SMALL)
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format!("Draft {}", length(draft))),
                )
                .child(
                    div()
                        .text_color(color(scheme.on_surface_variant))
                        .child(goal_text),
                ),
        )
        .child(
            div()
                .relative()
                .mt(rem(3.0))
                .h(rem(HEIGHT))
                .rounded(rem(HEIGHT / 2.0))
                .bg(color(scheme.surface_container))
                .child(fill(draft, scheme.surface_container_highest))
                .child(
                    fill(reviewed, scheme.primary).child(
                        div()
                            .size_full()
                            .rounded(rem(HEIGHT / 2.0))
                            .bg(gpui::pattern_slash(color(scheme.on_primary), 1.5, 6.0)),
                    ),
                )
                .children(goal.map(|(low, high)| {
                    let high = high.min(whole);
                    let low = low.min(high);
                    div()
                        .absolute()
                        .top(rem(-4.5))
                        .bottom(rem(-4.5))
                        .left(fraction(low / whole))
                        .w(fraction((high - low) / whole))
                        .min_w(rem(8.0))
                        .rounded(rem(5.5))
                        .border(rem(1.5))
                        .border_color(color(scheme.surface))
                        .child(
                            div()
                                .size_full()
                                .rounded(rem(shape::CORNER_EXTRA_SMALL))
                                .border(rem(1.5))
                                .border_color(color(scheme.on_surface)),
                        )
                })),
        )
}

/// A row of pictures over the whole recording, or over the draft.
fn piece_tag(index: usize, scheme: &ColorScheme) -> gpui::Div {
    m3::media_tag(format!("{:02}", index + 1), scheme)
        .absolute()
        .left(rem(4.0))
        .top(rem(4.0))
}

/// A suggestion on a lane that shows `window` of the recording. Clicking it opens it.
fn cut_band(
    edit: &Edit,
    index: usize,
    cut: &Cut,
    window: (f64, f64),
    ui: &Ui,
) -> gpui::Stateful<gpui::Div> {
    let state = edit.state(cut);
    let id = cut.id;
    let selector = format!("livestream-band-{index}");
    let band = placed(band(state, &ui.scheme), cut.range(), window)
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .occlude()
        .cursor_pointer()
        .on_click(ui.listen(move |root, _, cx| root.open_livestream_cut(id, false, cx)));
    m3::apply_accessible(
        band,
        gpui::Role::Button,
        format!("{}, {}, {}", cut.title, state.label(), clock(cut.range().0)),
        true,
        None,
        &ui.scheme,
    )
}

/// Plays the section at the playhead, as the draft has it once cuts are marked.
fn play_section(
    id: &'static str,
    root: &ScissorsRoot,
    shown: &Shown,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    let view = shown.section();
    let edited = root.project.livestream.previews_edited_section(view);
    let (play, label) = if edited {
        (Play::EditedSection, "Play edited section")
    } else {
        (Play::Section, "Play section")
    };
    let variant = ButtonVariant::Tonal;
    if edited && view.draft <= 0.0 && !shown.is_playing(play) {
        return ui.press(
            Button::new(id, label, variant).icon(Symbol::PlayArrow),
            id,
            false,
            |_, _, _| {},
        );
    }
    ui.play(id, label, shown.is_playing(play), variant, |root, _, cx| {
        root.play_livestream_section(cx);
    })
}

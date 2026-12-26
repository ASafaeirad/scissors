//! The full-screen Clean up speech views: setup, scan, cuts by group, transcript, review and
//! draft.
mod draft;
mod groups;
mod review;
mod scanning;
mod setup;
mod strip;
mod transcript;
mod words;

use super::{
    groups::{Group, GroupView, Join, Step},
    playback::Play,
    review::{Fate, Kind, Rules, State, THRESHOLD_LABELS, capitalized, count, status},
    *,
};
use crate::app::{footage::Layout, livestream::progress_percent};
use crate::material::{ColorScheme, Symbol, shape, typography};
use gpui::{AnyElement, SharedString};
use m3::{Button, ButtonVariant, M3Text};
use review_ui::{
    Area, CONTROL_GAP, EdgeDrag, GAP, Look, PANE_PADDING, Piece, Speech, TopBar, Ui, along, band,
    clip_name, column, columns, corner_tag, current_band, decision, facts, fraction, grip, grow,
    heading, mark, measured, nudger, pane, placed, playhead, progress_box, rem, scroll, scrubbed,
    stage, step, sub, tick, ticks, title, title_tag, toast, top_bar,
};

/// The panel on the right of the groups, the transcript and the review.
const SIDE: f32 = 380.0;

/// Lanes that turn a pointer into a time, measured on the last paint.
#[derive(Default)]
pub(super) struct Lanes {
    strip: Area,
    cut: Area,
    draft: Area,
}

/// A clip on V1.
struct Clip {
    id: String,
    name: String,
    path: String,
    image: bool,
    /// Whether there is anything to listen to.
    sound: bool,
    /// Part of the scan.
    chosen: bool,
    /// Project seconds.
    start: f64,
    end: f64,
}

/// Everything a screen reads, worked out once per frame.
struct Shown {
    playing: Option<Play>,
    clips: Vec<Clip>,
    /// Every clip of V1 where it lies, so its times are project seconds.
    layout: Layout,
    /// The playhead.
    time: f64,
    frame_rate: f64,
    /// Where V1 ends, and where it would end with what is marked, or everything not kept, gone.
    whole: f64,
    now: f64,
    could: f64,
    /// Stretches the marked cuts take out.
    removed: Vec<(f64, f64)>,
    groups: Vec<GroupView>,
}

impl Shown {
    fn is_playing(&self, play: Play) -> bool {
        self.playing == Some(play)
    }

    fn new(root: &ScissorsRoot) -> Self {
        let primary = root.project.tracks.primary();
        let selection = root.project.cleanup.selection.as_ref();
        let sources = root.project_timeline_clips();
        let track = main_track(&sources, primary);
        let clips = track
            .iter()
            .map(|clip| {
                let source = sources.iter().find(|(it, _)| it.id == clip.id);
                let sound = source.is_some_and(|(_, source)| has_sound(source));
                let start = Duration::from_millis(clip.offset).as_secs_f64();
                Clip {
                    id: clip.id.clone(),
                    name: clip_name(&clip.path),
                    path: clip.path.clone(),
                    image: source.is_some_and(|(clip, _)| clip.kind == SourceKind::Image),
                    sound,
                    chosen: sound && selection.is_none_or(|ids| ids.contains(&clip.id)),
                    start,
                    end: start + Duration::from_millis(clip.length).as_secs_f64(),
                }
            })
            .collect();
        let whole = root.cleanup_length();
        let rules = &root.project.cleanup.rules;
        let session = root.review().map(|review| &review.session);
        Self {
            clips,
            playing: root.preview_ui.review.cleanup(),
            layout: Layout::placed(track),
            time: root.displayed_project_time(),
            frame_rate: root.project_frame_rate(),
            whole,
            now: root.cleanup_draft_length(),
            could: whole - session.map_or(0.0, |session| session.could_save(rules)),
            removed: session.map_or_else(Vec::new, |session| session.removed(rules)),
            groups: session.map_or_else(Vec::new, |session| session.groups(rules)),
        }
    }

    fn timecode(&self, time: f64) -> String {
        labels::format_timecode(time, self.frame_rate)
    }

    /// Suggestions that still wait for a decision.
    fn open(&self) -> usize {
        self.groups.iter().map(|group| group.open).sum()
    }

    fn later(&self) -> usize {
        self.groups.iter().map(|group| group.later).sum()
    }

    fn found(&self) -> usize {
        self.groups.iter().map(|group| group.entries.len()).sum()
    }

    /// The types there are, in the order they are reviewed.
    fn steps(&self) -> Vec<Step> {
        Step::ALL
            .into_iter()
            .filter(|&step| self.of(step).next().is_some())
            .collect()
    }

    /// The groups of one type.
    fn of(&self, step: Step) -> impl Iterator<Item = &GroupView> {
        self.groups
            .iter()
            .filter(move |view| view.group.step() == step)
    }

    fn sum(&self, step: Step, part: fn(&GroupView) -> usize) -> usize {
        self.of(step).map(part).sum()
    }

    /// The group the main button goes on with: the selected one, the next of its type, or the
    /// first left to decide.
    fn next_group<'a>(&'a self, review: &Review) -> Option<&'a GroupView> {
        let left = |group: &&GroupView| group.open > 0;
        self.groups
            .iter()
            .filter(left)
            .find(|group| Some(&group.group) == review.group.as_ref())
            .or_else(|| self.of(review.step()).find(left))
            .or_else(|| self.groups.iter().find(left))
    }

    /// The live picture with its time, as wide as its panel.
    fn picture(&self, root: &ScissorsRoot, ui: &mut Ui) -> gpui::Div {
        let ground = ui.scheme.surface_container_low;
        ui.frame(root, &self.layout, self.time, ground)
            .flex_none()
            .child(corner_tag(self.timecode(self.time), &ui.scheme))
    }

    /// What is said at the playhead, under the picture. `skips` are not heard.
    fn caption(&self, review: &Review, skips: &[(f64, f64)], width: f32, ui: &Ui) -> gpui::Div {
        let row = div()
            .flex_none()
            .h(rem(32.0))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .text_color(color(ui.scheme.on_surface_variant))
            .m3_type(typography::VIDEO_CAPTION);
        if !review.session.transcribed {
            return row;
        }
        let Some((words, now)) = review.session.line_at(self.time, skips) else {
            return row.child("No sound here");
        };
        let now = now.filter(|_| self.playing.is_some());
        let pieces: Vec<_> = words
            .into_iter()
            .enumerate()
            .map(|(index, text)| Piece {
                text,
                look: Look::Plain,
                now: Some(index) == now,
            })
            .collect();
        let rows = ui.speech(
            &pieces,
            Speech {
                width,
                size: typography::VIDEO_CAPTION.size,
                line: typography::VIDEO_CAPTION.line_height,
                center: true,
            },
        );
        row.children(rows.into_iter().next())
    }
}

impl ScissorsRoot {
    pub(in crate::app) fn render_cleanup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        // An edit elsewhere can leave the scan behind while this is open.
        if self.cleanup_stale() && !self.cleanup_loading() {
            self.set_up_cleanup();
            self.choose_cleanup_clips();
            self.project.cleanup.notice = Some(CHANGED);
        }
        let rules = self.project.cleanup.rules.clone();
        if let Some(review) = self.review_mut() {
            review.settle(&rules);
        }
        self.refresh_found();
        let scheme = m3::scheme(self.appearance.color_theme, cx);
        let shown = Shown::new(self);
        let mut ui = Ui { scheme, window, cx };
        let header = header(self, &shown, &mut ui);
        let screen = self.review().map(|review| review.screen);
        let body = match (&self.project.cleanup.stage, screen) {
            (Stage::Setup, _) => setup::screen(self, &shown, &mut ui),
            (Stage::Scanning(_) | Stage::Paused(_), _) | (_, None | Some(Screen::Found)) => {
                scanning::screen(self, &shown, &mut ui)
            }
            (_, Some(Screen::Groups)) => groups::screen(self, &shown, &mut ui),
            (_, Some(Screen::Transcript)) => transcript::screen(self, &shown, &mut ui),
            (_, Some(Screen::Review)) => review::screen(self, &shown, &mut ui),
            (_, Some(Screen::Draft)) => draft::screen(self, &shown, &mut ui),
        };
        let confirm = self
            .review()
            .is_some_and(|review| review.confirming)
            .then(|| draft::confirm(self, &shown, &mut ui));
        div()
            .id("cleanup-screen")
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
            .children(self.project.cleanup.cut_error.as_ref().map(|message| {
                review_ui::cut_error(message, &mut ui, |root, _, _| {
                    root.project.cleanup.cut_error = None;
                })
            }))
            .child(body)
            .children(confirm)
    }
}

fn header(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let cleanup = &root.project.cleanup;
    let reviewing = root
        .review()
        .filter(|review| review.screen != Screen::Found);
    let back = ui.button(
        "cleanup-back",
        "Back to editor",
        ButtonVariant::Tonal,
        |root, _, cx| root.close_cleanup(false, cx),
    );
    let tabs = reviewing.map(|review| tabs(review, shown, ui));
    let error = root.project.error.clone();
    let failed = error.is_some();
    let note = error.or_else(|| {
        let notice = cleanup.notice.map(str::to_owned).or_else(|| {
            let review = root.review()?;
            review.notice.clone()
        });
        match cleanup.stage {
            Stage::Setup => notice.or_else(|| root.cleanup_blocked().map(str::to_owned)),
            _ => notice,
        }
    });
    let toast = cleanup
        .said
        .as_ref()
        .filter(|said| said.since.elapsed() < TOAST)
        .map(|said| {
            let undo: Option<fn(&mut ScissorsRoot, &Context<ScissorsRoot>)> =
                said.undo.then_some(|root, cx| {
                    root.undo_cleanup(cx);
                });
            let left = TOAST.saturating_sub(said.since.elapsed());
            toast(
                "cleanup-said",
                said.text.clone(),
                (left, &said.scheduled),
                undo,
                ui,
            )
        });
    let meter = reviewing.map(|_| meter(shown, &ui.scheme));
    let action = action(root, shown, ui);
    top_bar(
        TopBar {
            back,
            title: "Clean up speech",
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

/// Switches between the types of suggestions, with what is left to decide in each.
fn steps(review: &Review, shown: &Shown, ui: &mut Ui) -> Option<gpui::Stateful<gpui::Div>> {
    let steps = shown.steps();
    if steps.len() < 2 {
        return None;
    }
    let selected = steps.iter().position(|&step| step == review.step());
    let options = steps
        .into_iter()
        .map(|step| {
            let name = match shown.sum(step, |group| group.open) {
                0 => step.name().to_owned(),
                open => format!("{} {}", step.name(), count(open)),
            };
            (name, step)
        })
        .collect();
    Some(ui.segments(
        "cleanup-step",
        "Type of suggestion",
        options,
        selected,
        |root, step, cx| root.go_to_step(step, cx),
    ))
}

fn tabs(review: &Review, shown: &Shown, ui: &mut Ui) -> gpui::Div {
    let open = shown.open();
    let (cuts, width) = if open > 0 {
        let count = count(open);
        let digits = crate::numeric::usize_to_f32(count.len());
        (format!("Cuts {count}"), 8.5f32.mul_add(digits, 239.0))
    } else {
        ("Cuts".to_owned(), 234.0)
    };
    let options = vec![
        (cuts, Screen::Groups),
        ("Transcript".to_owned(), Screen::Transcript),
        ("Draft".to_owned(), Screen::Draft),
    ];
    let selected = match review.screen {
        Screen::Transcript => 1,
        Screen::Draft => 2,
        _ => 0,
    };
    div().flex_none().child(
        ui.segments(
            "cleanup-tabs",
            "Where you are",
            options,
            Some(selected),
            |root, screen, cx| root.cleanup_go(screen, cx),
        )
        // As wide as in the design, where each tab has room around its label.
        .w(rem(width)),
    )
}

/// The main action of the screen, last in the header.
fn action(root: &ScissorsRoot, shown: &Shown, ui: &mut Ui) -> Option<gpui::Stateful<gpui::Div>> {
    let screen = match &root.project.cleanup.stage {
        Stage::Setup => {
            let ready = root.cleanup_blocked().is_none() && !root.is_processing;
            let button = Button::new("cleanup-start", "Start scan", ButtonVariant::Filled);
            return Some(
                ui.press(button, "cleanup-start", ready, |root, _, cx| {
                    root.start_cleanup(cx);
                })
                .px(rem(20.0)),
            );
        }
        Stage::Scanning(_) => {
            return Some(ui.button(
                "cleanup-pause",
                "Pause",
                ButtonVariant::Tonal,
                |root, _, _| root.pause_cleanup_scan(),
            ));
        }
        Stage::Paused(_) if root.project.cleanup.interrupted => return None,
        Stage::Paused(_) => {
            return Some(ui.button(
                "cleanup-resume",
                "Resume scan",
                ButtonVariant::Tonal,
                |root, _, cx| root.resume_cleanup_scan(cx),
            ));
        }
        Stage::Reviewing(review) => review.screen,
    };
    let review = root.review()?;
    let button = match screen {
        Screen::Found | Screen::Review => return None,
        Screen::Groups => match shown.next_group(review) {
            Some(view) => {
                let group = view.group.clone();
                ui.button(
                    "cleanup-next-group",
                    format!("Review {}", view.name),
                    ButtonVariant::Filled,
                    move |root, _, cx| root.review_group(group.clone(), cx),
                )
            }
            None if shown.groups.is_empty() => return None,
            None => to_draft(ui),
        },
        Screen::Transcript if shown.removed.is_empty() => return None,
        Screen::Transcript => to_draft(ui),
        Screen::Draft => {
            let cuts = shown.removed.len();
            let ready = cuts > 0 && !root.is_processing && !root.cleanup_locked();
            let button = Button::new("cleanup-apply", apply_label(cuts), ButtonVariant::Filled);
            ui.press(button, "cleanup-apply", ready, |root, _, cx| {
                root.stop_cleanup_preview(cx);
                if let Some(review) = root.review_mut() {
                    review.confirming = true;
                }
            })
        }
    };
    Some(button.px(rem(20.0)))
}

fn apply_label(cuts: usize) -> String {
    format!("Apply {}", many(cuts, "cut", "cuts"))
}

fn to_draft(ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    ui.button(
        "cleanup-to-draft",
        "Preview draft",
        ButtonVariant::Filled,
        |root, _, cx| root.preview_draft(cx),
    )
}

/// How long V1 would be. The accent part stays even if every open suggestion goes.
fn meter(shown: &Shown, scheme: &ColorScheme) -> gpui::Stateful<gpui::Div> {
    const HEIGHT: f32 = 8.0;
    let whole = shown.whole.max(0.001);
    let goal = if shown.open() + shown.later() > 0 {
        format!("could be {}", length(shown.could))
    } else {
        format!("was {}", length(shown.whole))
    };
    div()
        .id("cleanup-meter")
        .role(gpui::Role::Meter)
        .aria_label(format!(
            "V1 is {} of {}. It could be {}.",
            length(shown.now),
            length(shown.whole),
            length(shown.could)
        ))
        .aria_numeric_value(shown.now)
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
                        .child(format!("V1 {}", length(shown.now))),
                )
                .child(
                    div()
                        .text_color(color(scheme.on_surface_variant))
                        .child(goal),
                ),
        )
        .child(
            bar(
                [
                    (shown.now / whole, scheme.surface_container_highest),
                    (shown.could / whole, scheme.primary),
                ],
                HEIGHT,
                scheme,
            )
            .mt(rem(3.0)),
        )
}

/// A track filled to each of some fractions, the last one on top.
fn bar<const N: usize>(
    fills: [(f64, theme::RgbaToken); N],
    height: f32,
    scheme: &ColorScheme,
) -> gpui::Div {
    let fill = |(part, role): (f64, theme::RgbaToken)| {
        div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(fraction(part.clamp(0.0, 1.0)))
            .rounded(rem(height / 2.0))
            .bg(color(role))
    };
    div()
        .relative()
        .h(rem(height))
        .rounded(rem(height / 2.0))
        .bg(color(scheme.surface_container))
        .children(fills.map(fill))
}

/// The field for a new word, with its button.
fn word_field(root: &mut ScissorsRoot, ui: &mut Ui) -> gpui::Div {
    let kind = ScissorsTextInputKind::PersianFillers;
    let focus = root.ensure_text_input_focus(kind, ui.cx);
    let value = root.project.cleanup.word_draft.clone();
    let focused = focus.is_focused(ui.window);
    let colors = m3::text_field_colors(focused, false, &ui.scheme);
    let input = input::m3_text_input(
        input::ScissorsTextInputSpec {
            id: "cleanup-words-input",
            value: &value,
            placeholder: "Word or phrase",
            disabled: root.is_processing,
            focus: Some(&focus),
            kind,
        },
        input::ScissorsTextInputColors {
            text: colors.input,
            placeholder: colors.affix,
            caret: colors.caret,
            selection: colors.selection,
        },
        ui.cx,
    )
    .debug_selector(|| "cleanup-words-input".into());
    let field = m3::TextField::new("cleanup-words", "Word or phrase to look for")
        .hide_label()
        .input(input)
        .focused(focused)
        .build(&ui.scheme, ui.window, ui.cx);
    let add = Button::new("cleanup-add-word", "Add", ButtonVariant::Tonal);
    let ready = !value.trim().is_empty() && !root.is_processing;
    let add = ui.press(add, "cleanup-add-word", ready, |root, _, cx| {
        root.add_filler_word(cx);
    });
    div()
        .flex()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .child(div().flex_1().min_w_0().child(field))
        .child(add)
}

/// The shortest pause that counts, as a choice.
fn threshold(root: &ScissorsRoot, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    let options = THRESHOLD_LABELS
        .iter()
        .enumerate()
        .map(|(index, name)| ((*name).to_owned(), index))
        .collect();
    ui.even_segments(
        "cleanup-threshold",
        "Pauses longer than",
        options,
        Some(root.project.cleanup.rules.threshold),
        |root, index, cx| {
            root.stop_cleanup_preview(cx);
            root.project.cleanup.rules.threshold = index;
        },
    )
}

/// The switch that leaves a little of every pause in.
fn shorten(root: &ScissorsRoot, label: &'static str, ui: &mut Ui) -> gpui::Stateful<gpui::Div> {
    rule_switch(
        "cleanup-shorten",
        label,
        root.project.cleanup.rules.shorten,
        |rules| &mut rules.shorten,
        ui,
    )
}

fn rule_switch(
    id: &'static str,
    label: &'static str,
    on: bool,
    rule: fn(&mut Rules) -> &mut bool,
    ui: &mut Ui,
) -> gpui::Stateful<gpui::Div> {
    m3::SwitchRow::new(id, label, on)
        .build(&ui.scheme, ui.window, ui.cx)
        .debug_selector(move || id.into())
        .on_click(ui.listen(move |root, _, cx| {
            root.stop_cleanup_preview(cx);
            let rule = rule(&mut root.project.cleanup.rules);
            *rule = !*rule;
        }))
}

/// Keep, Mark for removal and Review later, one under another. `on` is the decision that was
/// made, if it is the same for everything it covers.
fn decision_column(
    on: Option<Fate>,
    held: bool,
    ui: &mut Ui,
    act: impl Fn(&mut ScissorsRoot, Fate, &mut Context<ScissorsRoot>) + Copy + 'static,
) -> gpui::Div {
    column()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .children(DECISIONS.map(|(id, name, _, state, fate, _)| {
            let enabled = fate != Fate::Remove || !held;
            decision(id, name, state, (on == Some(fate), enabled), ui, {
                move |root, _, cx| act(root, fate, cx)
            })
            .w_full()
            .h(rem(44.0))
            .px(rem(14.0))
            .justify_start()
        }))
}

/// Each decision's id, name, key, look, meaning and share of a row.
const DECISIONS: [(&str, &str, &str, State, Fate, f32); 3] = [
    ("cleanup-keep", "Keep", "K", State::Keep, Fate::Keep, 1.0),
    (
        "cleanup-remove",
        "Mark for removal",
        "R",
        State::Remove,
        Fate::Remove,
        1.45,
    ),
    (
        "cleanup-later",
        "Review later",
        "L",
        State::Later,
        Fate::Later,
        1.2,
    ),
];

/// A label over the controls it names.
fn labeled(name: impl Into<SharedString>, scheme: &ColorScheme) -> gpui::Div {
    column()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .child(m3::section_heading(name, scheme))
}

/// Two controls of the same width.
fn halves(left: gpui::Stateful<gpui::Div>, right: gpui::Stateful<gpui::Div>) -> gpui::Div {
    let half = |button: gpui::Stateful<gpui::Div>| button.flex_1().flex_basis(rem(0.0)).min_w_0();
    div()
        .flex()
        .flex_none()
        .gap(rem(CONTROL_GAP))
        .child(half(left))
        .child(half(right))
}

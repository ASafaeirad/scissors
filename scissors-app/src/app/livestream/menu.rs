//! What the AI Assistant button offers: to go on with a livestream or a speech review, or to
//! start a new one.
use super::*;
use crate::material::{ColorScheme, Symbol, shape, typography};
use gpui::SharedString;
use m3::{Button, ButtonVariant, M3Text};
use popup_menu::{MenuPlacement, MenuTarget, OpenMenu, popup};

const WIDTH: f32 = 400.0;

/// What the button and its menu show, taken once per frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::app) struct Assistant {
    /// The fraction of a running scan.
    pub(in crate::app) scanning: Option<f32>,
    saved: Option<Saved>,
    items: Vec<Item>,
}

/// Earlier work to go on with, on a card above the other choices.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Saved {
    pub heading: &'static str,
    pub title: String,
    pub text: String,
    /// The file and the second its picture comes from.
    pub picture: Option<(String, f64)>,
    /// Buttons under the text, the main one first.
    pub actions: Vec<(Choice, &'static str)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    choice: Choice,
    label: &'static str,
    description: Option<String>,
}

/// Everything the menu can do.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::app) enum Choice {
    ResumeLivestream,
    Sections,
    NewLivestream,
    /// Clean up speech where it was left, or its setup.
    Cleanup,
    CleanupGroups,
    CleanupTranscript,
    CleanupScan,
    NewCleanup,
}

impl Choice {
    const fn selector(self) -> &'static str {
        match self {
            Self::ResumeLivestream => "timeline-assistant-resume",
            Self::Sections => "timeline-assistant-sections",
            Self::NewLivestream => "timeline-assistant-livestream",
            Self::Cleanup => "timeline-assistant-cleanup",
            Self::CleanupGroups => "timeline-assistant-cleanup-groups",
            Self::CleanupTranscript => "timeline-assistant-cleanup-transcript",
            Self::CleanupScan => "timeline-assistant-cleanup-scan",
            Self::NewCleanup => "timeline-assistant-new-cleanup",
        }
    }

    fn run(self, root: &mut ScissorsRoot, cx: &Context<ScissorsRoot>) {
        match self {
            Self::ResumeLivestream => root.resume_livestream(cx),
            Self::Sections => root.open_livestream_sections(cx),
            Self::NewLivestream => root.open_livestream_setup(cx),
            Self::Cleanup => root.resume_cleanup(cx),
            Self::CleanupGroups => root.open_cleanup_groups(cx),
            Self::CleanupTranscript => root.open_cleanup_transcript(cx),
            Self::CleanupScan => root.open_cleanup(cx),
            Self::NewCleanup => root.new_cleanup(cx),
        }
    }
}

impl ScissorsRoot {
    pub(in crate::app) fn assistant(&self) -> Assistant {
        let livestream = &self.project.livestream;
        let stream = self.saved_livestream();
        let cleanup = self.saved_cleanup();
        let item = |choice, label, description: &str| Item {
            choice,
            label,
            description: Some(description.to_owned()),
        };
        let mut items = vec![item(
            Choice::NewLivestream,
            if stream.is_some() {
                "Edit another livestream"
            } else {
                "Edit a livestream"
            },
            "Turn a long recording into a tutorial, one section at a time",
        )];
        // The livestream has the card, so a speech review becomes an item.
        if let (Some(_), Some(cleanup)) = (&stream, &cleanup) {
            items.push(item(
                Choice::Cleanup,
                "Resume speech cleanup",
                &cleanup.text,
            ));
        }
        items.push(if cleanup.is_some() {
            item(
                Choice::NewCleanup,
                "Start a new scan",
                "Remove pauses and filler words",
            )
        } else {
            item(
                Choice::Cleanup,
                "Clean up speech",
                "Remove pauses and filler words",
            )
        });
        let saved = stream.or(cleanup);
        let actions = saved.iter().flat_map(|saved| &saved.actions);
        let items = actions
            .map(|&(choice, label)| Item {
                choice,
                label,
                description: None,
            })
            .chain(items)
            .collect();
        Assistant {
            scanning: livestream.scanning.is_some().then(|| livestream.fraction()),
            saved,
            items,
        }
    }

    fn saved_livestream(&self) -> Option<Saved> {
        let livestream = &self.project.livestream;
        let job = livestream.job.as_ref()?;
        let edit = &job.edit;
        let views = edit.views();
        let section = livestream.section(&views);
        let mut time = section.map_or(0.0, |view| view.start) + 1.0;
        let percent = progress_percent(livestream.fraction());
        let (heading, title, text, action);
        if livestream.scanning.is_some() {
            heading = "Edit livestream";
            title = format!("Scanning, {percent}%");
            text = "You can keep editing. Finished parts are saved.".to_owned();
            action = "Show the scan";
        } else if livestream.unfinished() {
            heading = "Edit livestream";
            title = format!("Scan paused at {percent}%");
            text = "Finished parts are saved. It picks up where it stopped.".to_owned();
            action = "Resume scan";
        } else {
            let view = section?;
            heading = "Resume review";
            title = view.title.clone();
            action = "Continue review";
            let mut place = format!("Section {} of {}", view.index + 1, views.len());
            let cut = view
                .cuts
                .iter()
                .position(|&index| Some(edit.cuts[index].id) == livestream.place.cut);
            if let Some(cut) = cut {
                time = edit.cuts[view.cuts[cut]].range().0;
                place = format!("{place}, suggestion {} of {}", cut + 1, view.cuts.len());
            }
            let later = edit.saved_for_later();
            text = if later > 0 {
                format!("{place}, {later} saved for later")
            } else {
                place
            };
        }
        let picture = job
            .layout
            .source(time)
            .map(|(index, source)| (job.layout.clips[index].path.clone(), source));
        let mut actions = vec![(Choice::ResumeLivestream, action)];
        if !edit.sections.is_empty() {
            actions.push((Choice::Sections, "All sections"));
        }
        Some(Saved {
            heading,
            title,
            text,
            picture,
            actions,
        })
    }
}

/// The menu of the AI Assistant button while it is open.
pub(in crate::app) fn assistant_menu(
    assistant: &Assistant,
    open: Option<&OpenMenu>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> Option<gpui::Div> {
    let open = open.filter(|menu| menu.target == MenuTarget::Assistant)?;
    let buttons = assistant
        .saved
        .as_ref()
        .map_or(0, |saved| saved.actions.len());
    let choices: Vec<_> = assistant.items.iter().map(|item| item.choice).collect();
    let items = assistant
        .items
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let mut item = m3::MenuItem::new(choice.label).selector(choice.choice.selector());
            if let Some(text) = &choice.description {
                item = item.description(text.clone());
            }
            if index < buttons {
                item = item.button();
            }
            match open.focus(index) {
                Some(focus) => item.focus(focus),
                None => item,
            }
        })
        .collect();
    let mut menu = m3::Menu::new("timeline-assistant", items);
    if let Some(saved) = &assistant.saved {
        menu = menu.header(card(saved, scheme, cx));
    }
    let menu = menu
        .on_select(cx.listener(move |root, index: &usize, window, cx| {
            root.close_menu(true, window, cx);
            choices[*index].run(root, cx);
            cx.notify();
        }))
        .build(scheme, window, cx)
        .w(theme::ui_rem(WIDTH))
        .child(
            m3::caption(
                "Runs on this computer. Nothing is cut until you apply it.",
                scheme,
            )
            .px(theme::ui_rem(10.0))
            .py(theme::ui_rem(6.0)),
        );
    Some(popup(
        MenuTarget::Assistant,
        menu,
        MenuPlacement::Above(46.0),
        cx,
    ))
}

/// The work to go on with, above the other choices. The menu adds its buttons.
fn card(saved: &Saved, scheme: &ColorScheme, cx: &mut Context<ScissorsRoot>) -> gpui::Div {
    let picture = saved
        .picture
        .as_ref()
        .and_then(|(path, source)| filmstrip::picture(path, *source, cx));
    div()
        .flex()
        .flex_col()
        .gap(theme::ui_rem(12.0))
        .p(theme::ui_rem(10.0))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .bg(color(scheme.surface_container))
        .child(
            div()
                .flex()
                .items_center()
                .gap(theme::ui_rem(12.0))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .w(theme::ui_rem(104.0))
                        .h(theme::ui_rem(58.0))
                        .overflow_hidden()
                        .rounded(theme::ui_rem(shape::CORNER_SLIM))
                        .bg(color(scheme.lane))
                        .children(picture.map(|picture| {
                            img(gpui::ImageSource::Render(picture.0.clone()))
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Cover)
                        }))
                        .child(filmstrip::corner_mask(
                            color(scheme.surface_container),
                            shape::CORNER_SLIM,
                            true,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(m3::caption(saved.heading, scheme))
                        .child(
                            div()
                                .truncate()
                                .m3_type(typography::TITLE_MEDIUM)
                                .child(SharedString::from(saved.title.clone())),
                        ),
                ),
        )
        .child(m3::caption(saved.text.clone(), scheme))
}

/// The button that opens the menu, which shows how far a running scan is.
pub(in crate::app) fn assistant_button(
    assistant: &Assistant,
    cleanup: Option<f32>,
    enabled: bool,
    open: Option<&OpenMenu>,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let label = assistant.scanning.or(cleanup).map_or_else(
        || "AI Assistant".to_string(),
        |fraction| format!("Scanning {}%", progress_percent(fraction)),
    );
    let count = assistant.items.len();
    let menu = assistant_menu(assistant, open, scheme, window, cx);
    div()
        .relative()
        .flex_none()
        .child(
            Button::new("timeline-cleanup", label, ButtonVariant::Tonal)
                .icon(Symbol::Sparkle)
                .enabled(enabled)
                .build(scheme, window, cx)
                .debug_selector(|| "timeline-cleanup".to_string())
                .aria_expanded(menu.is_some())
                .when(enabled, |button| {
                    button.on_click(cx.listener(move |root, event: &ClickEvent, window, cx| {
                        root.toggle_menu(MenuTarget::Assistant, count, event, window, cx);
                    }))
                }),
        )
        .children(menu)
}

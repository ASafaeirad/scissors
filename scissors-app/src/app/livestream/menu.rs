//! What the AI Assistant button offers: the saved livestream, a new one, or cleaning up speech.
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
}

/// An earlier livestream to go on with.
#[derive(Clone, Debug, PartialEq)]
struct Saved {
    heading: &'static str,
    title: String,
    text: String,
    action: &'static str,
    /// The file and the second its picture comes from.
    picture: Option<(String, f64)>,
    /// Whether there are sections to list.
    sections: bool,
}

impl ScissorsRoot {
    pub(in crate::app) fn assistant(&self) -> Assistant {
        let livestream = &self.project.livestream;
        Assistant {
            scanning: livestream.scanning.is_some().then(|| livestream.fraction()),
            saved: self.saved_livestream(),
        }
    }

    fn saved_livestream(&self) -> Option<Saved> {
        let livestream = &self.project.livestream;
        let job = livestream.job.as_ref()?;
        let edit = &job.edit;
        let views = edit.views();
        let section = livestream.section(&views);
        let mut time = section.map_or(0.0, |view| view.start) + 1.0;
        let percent = (livestream.fraction() * 100.0).floor();
        let (heading, title, text, action);
        if livestream.scanning.is_some() {
            heading = "Edit livestream";
            title = format!("Scanning, {percent:.0}%");
            text = "You can keep editing. Finished parts are saved.".to_owned();
            action = "Show the scan";
        } else if livestream.unfinished() {
            heading = "Edit livestream";
            title = format!("Scan paused at {percent:.0}%");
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
        Some(Saved {
            heading,
            title,
            text,
            action,
            picture,
            sections: !edit.sections.is_empty(),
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
    let mut actions = Vec::new();
    let mut items = Vec::new();
    let mut push = |id: &'static str,
                    label: &'static str,
                    description: Option<&'static str>,
                    action: fn(&mut ScissorsRoot, &Context<ScissorsRoot>)| {
        let mut item = m3::MenuItem::new(label).selector(id);
        if let Some(text) = description {
            item = item.description(text);
        }
        if let Some(focus) = open.focus(items.len()) {
            item = item.focus(focus);
        }
        items.push(item);
        actions.push(action);
    };
    if let Some(saved) = &assistant.saved {
        push(
            "timeline-assistant-resume",
            saved.action,
            None,
            ScissorsRoot::resume_livestream,
        );
        if saved.sections {
            push(
                "timeline-assistant-sections",
                "All sections",
                None,
                ScissorsRoot::open_livestream_sections,
            );
        }
    }
    let edit = if assistant.saved.is_some() {
        "Edit another livestream"
    } else {
        "Edit a livestream"
    };
    push(
        "timeline-assistant-livestream",
        edit,
        Some("Turn a long recording into a tutorial, one section at a time"),
        ScissorsRoot::open_livestream_setup,
    );
    push(
        "timeline-assistant-cleanup",
        "Clean up speech",
        Some("Remove pauses and filler words"),
        ScissorsRoot::open_cleanup,
    );
    let mut menu = m3::Menu::new("timeline-assistant", items);
    if let Some(saved) = &assistant.saved {
        menu = menu.header(card(saved, scheme, cx));
    }
    let menu = menu
        .on_select(cx.listener(move |root, index: &usize, window, cx| {
            root.close_menu(true, window, cx);
            actions[*index](root, cx);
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

/// The livestream to go on with, above the other choices.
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
        |fraction| format!("Scanning {:.0}%", (fraction * 100.0).floor()),
    );
    let count = 2 + assistant
        .saved
        .as_ref()
        .map_or(0, |saved| 1 + usize::from(saved.sections));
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

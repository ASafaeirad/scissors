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
    let colors = m3::menu_colors(true, scheme);
    let saved = assistant
        .saved
        .as_ref()
        .map(|saved| card(saved, scheme, window, cx));
    let edit = if saved.is_some() {
        "Edit another livestream"
    } else {
        "Edit a livestream"
    };
    let menu = div()
        .id("timeline-assistant")
        .flex()
        .flex_col()
        .w(theme::ui_rem(WIDTH))
        .p(theme::ui_rem(10.0))
        .gap(theme::ui_rem(4.0))
        .rounded(theme::ui_rem(shape::CORNER_LARGE))
        .shadow(m3::menu_shadows(scheme))
        .occlude()
        .bg(color(colors.container))
        .text_color(color(colors.content))
        .role(gpui::Role::Menu)
        .children(saved)
        .child(item(
            "timeline-assistant-livestream",
            edit,
            "Turn a long recording into a tutorial, one section at a time",
            open.focus(0),
            scheme,
            cx,
            |root, cx| root.open_livestream_setup(cx),
        ))
        .child(item(
            "timeline-assistant-cleanup",
            "Clean up speech",
            "Remove pauses and filler words",
            open.focus(1),
            scheme,
            cx,
            |root, cx| root.open_cleanup(cx),
        ))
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

/// A two-line choice.
fn item(
    id: &'static str,
    title: &'static str,
    text: &'static str,
    focus: Option<&FocusHandle>,
    scheme: &ColorScheme,
    cx: &Context<ScissorsRoot>,
    act: impl Fn(&mut ScissorsRoot, &mut Context<ScissorsRoot>) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let hover = scheme.surface_container;
    let row = div()
        .id(id)
        .debug_selector(move || id.into())
        .p(theme::ui_rem(10.0))
        .rounded(theme::ui_rem(shape::CORNER_SMALL))
        .cursor_pointer()
        .hover(move |row| row.bg(color(hover)))
        .child(div().m3_type(typography::TITLE_SMALL).child(title))
        .child(m3::caption(text, scheme))
        .on_click(cx.listener(move |root, _, window, cx| {
            root.close_menu(true, window, cx);
            act(root, cx);
            cx.notify();
        }));
    m3::apply_accessible(row, gpui::Role::MenuItem, title, true, focus, scheme)
}

/// The livestream to go on with, above the other choices.
fn card(
    saved: &Saved,
    scheme: &ColorScheme,
    window: &mut Window,
    cx: &mut Context<ScissorsRoot>,
) -> gpui::Div {
    let picture = saved
        .picture
        .as_ref()
        .and_then(|(path, source)| filmstrip::picture(path, *source, cx));
    let mut button = |id: &'static str,
                      label: &'static str,
                      variant: ButtonVariant,
                      act: fn(&mut ScissorsRoot, &Context<ScissorsRoot>)| {
        Button::new(id, label, variant)
            .build(scheme, window, cx)
            .debug_selector(move || id.into())
            .flex_1()
            .when(variant == ButtonVariant::Tonal, |button| {
                button.bg(color(scheme.surface_container_highest))
            })
            .on_click(cx.listener(move |root, _, window, cx| {
                root.close_menu(true, window, cx);
                act(root, cx);
                cx.notify();
            }))
    };
    let resume = button(
        "timeline-assistant-resume",
        saved.action,
        ButtonVariant::Filled,
        ScissorsRoot::resume_livestream,
    );
    let sections = saved.sections.then(|| {
        button(
            "timeline-assistant-sections",
            "All sections",
            ButtonVariant::Tonal,
            ScissorsRoot::open_livestream_sections,
        )
    });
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
        .child(
            div()
                .flex()
                .gap(theme::ui_rem(6.0))
                .child(resume)
                .children(sections),
        )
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
                    button.on_click(cx.listener(|root, event: &ClickEvent, window, cx| {
                        root.toggle_menu(MenuTarget::Assistant, 2, event, window, cx);
                    }))
                }),
        )
        .children(menu)
}

//! Shared media of a chat: a tab per kind (media, files, links, music,
//! voice, GIFs), each a virtualized grid or list over a
//! [`model::SharedMediaList`] that loads further pages while scrolling.

use std::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::media_cell::MediaCell;
use crate::model;
use crate::model::SharedMediaKind;
use crate::strings;
use crate::ui;
use crate::utils;

pub(crate) fn shared_media_title(kind: SharedMediaKind) -> String {
    match kind {
        SharedMediaKind::Media => gettext("Media"),
        SharedMediaKind::Files => gettext("Files"),
        SharedMediaKind::Links => gettext("Links"),
        SharedMediaKind::Music => gettext("Music"),
        SharedMediaKind::Voice => gettext("Voice"),
        SharedMediaKind::Gifs => gettext("GIFs"),
    }
}

pub(crate) fn shared_media_icon(kind: SharedMediaKind) -> &'static str {
    match kind {
        SharedMediaKind::Media => "image-x-generic-symbolic",
        SharedMediaKind::Files => "folder-documents-symbolic",
        SharedMediaKind::Links => "chain-link-symbolic",
        SharedMediaKind::Music => "audio-x-generic-symbolic",
        SharedMediaKind::Voice => "audio-input-microphone-symbolic",
        SharedMediaKind::Gifs => "video-x-generic-symbolic",
    }
}

/// Icon, title and subtitle of a list row.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RowText {
    pub(crate) icon: &'static str,
    pub(crate) title: String,
    pub(crate) subtitle: String,
}

/// What a list row shows for a message. `sender` and `date` are only used
/// where the content has no name of its own (voice and video notes).
pub(crate) fn row_text(
    content: &tdlib::enums::MessageContent,
    sender: &str,
    date: &str,
) -> RowText {
    use tdlib::enums::MessageContent::*;

    let join = |parts: &[&str]| {
        parts
            .iter()
            .filter(|part| !part.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ")
    };

    match content {
        MessageDocument(data) => RowText {
            icon: "text-x-generic-symbolic",
            title: data.document.file_name.clone(),
            subtitle: join(&[
                &helpers::file_size_text(data.document.document.expected_size),
                date,
            ]),
        },
        MessageAudio(data) => {
            let title = if data.audio.title.is_empty() {
                data.audio.file_name.clone()
            } else {
                data.audio.title.clone()
            };
            RowText {
                icon: "audio-x-generic-symbolic",
                title,
                subtitle: join(&[
                    &data.audio.performer,
                    &utils::format_duration(data.audio.duration),
                ]),
            }
        }
        MessageVoiceNote(data) => RowText {
            icon: "audio-input-microphone-symbolic",
            title: sender.to_owned(),
            subtitle: join(&[&utils::format_duration(data.voice_note.duration), date]),
        },
        MessageVideoNote(data) => RowText {
            icon: "camera-video-symbolic",
            title: sender.to_owned(),
            subtitle: join(&[&utils::format_duration(data.video_note.duration), date]),
        },
        MessageText(data) => {
            let url = helpers::first_url(&data.text).unwrap_or_default();
            let title = data
                .link_preview
                .as_ref()
                .map(|preview| preview.title.clone())
                .filter(|title| !title.is_empty())
                .unwrap_or_else(|| {
                    if url.is_empty() {
                        data.text.text.clone()
                    } else {
                        helpers::display_link(&url).to_owned()
                    }
                });
            RowText {
                icon: "chain-link-symbolic",
                title,
                subtitle: join(&[&url, date]),
            }
        }
        other => {
            // Captioned media found by the link filter, and anything new.
            let caption = match other {
                MessagePhoto(data) => Some(&data.caption),
                MessageVideo(data) => Some(&data.caption),
                MessageAnimation(data) => Some(&data.caption),
                _ => None,
            };
            let url = caption.and_then(helpers::first_url).unwrap_or_default();
            RowText {
                icon: "chain-link-symbolic",
                title: if url.is_empty() {
                    sender.to_owned()
                } else {
                    helpers::display_link(&url).to_owned()
                },
                subtitle: join(&[&url, date]),
            }
        }
    }
}

/// The URL a link row opens, if the message has one.
fn message_url(content: &tdlib::enums::MessageContent) -> Option<String> {
    use tdlib::enums::MessageContent::*;
    match content {
        MessageText(data) => helpers::first_url(&data.text),
        MessagePhoto(data) => helpers::first_url(&data.caption),
        MessageVideo(data) => helpers::first_url(&data.caption),
        MessageAnimation(data) => helpers::first_url(&data.caption),
        MessageDocument(data) => helpers::first_url(&data.caption),
        _ => None,
    }
}

/// A URL the system can open: bare domains get a scheme.
fn launchable_url(url: &str) -> String {
    if url.contains("://") {
        url.to_owned()
    } else {
        format!("https://{url}")
    }
}

fn grid_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&MediaCell::default()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(cell) = item.child().and_downcast::<MediaCell>() {
            cell.set_message(item.item().and_downcast_ref::<model::Message>());
        }
    });
    factory.connect_unbind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(cell) = item.child().and_downcast::<MediaCell>() {
            cell.set_message(None);
        }
    });
    factory
}

fn list_factory(nav: &Nav) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(clone!(
        #[strong]
        nav,
        move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();

            let icon = gtk::Image::builder().pixel_size(24).build();
            icon.add_css_class("dim-label");
            let title = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            let subtitle = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .css_classes(["caption", "dim-label"])
                .build();
            let labels = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .hexpand(true)
                .valign(gtk::Align::Center)
                .build();
            labels.append(&title);
            labels.append(&subtitle);

            let show = gtk::Button::builder()
                .icon_name("go-jump-symbolic")
                .tooltip_text(gettext("Show in Chat"))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            show.connect_clicked(clone!(
                #[weak]
                item,
                #[strong]
                nav,
                move |_| {
                    if let Some(message) = item.item().and_downcast::<model::Message>() {
                        nav.open_message(message.chat_().id(), message.id());
                    }
                }
            ));

            let row = gtk::Box::builder()
                .spacing(12)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(6)
                .margin_end(6)
                .build();
            row.append(&icon);
            row.append(&labels);
            row.append(&show);
            item.set_child(Some(&row));
        }
    ));
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(message) = item.item().and_downcast::<model::Message>() else {
            return;
        };
        let Some(row) = item.child() else {
            return;
        };
        let text = row_text(
            &message.content().0,
            &strings::message_sender(&message.sender(), true),
            &super::date_time_text(message.date()),
        );

        let icon = row.first_child().and_downcast::<gtk::Image>();
        let labels = icon.as_ref().and_then(|icon| icon.next_sibling());
        let title = labels
            .as_ref()
            .and_then(|labels| labels.first_child())
            .and_downcast::<gtk::Label>();
        let subtitle = title
            .as_ref()
            .and_then(|title| title.next_sibling())
            .and_downcast::<gtk::Label>();
        if let (Some(icon), Some(title), Some(subtitle)) = (icon, title, subtitle) {
            icon.set_icon_name(Some(text.icon));
            title.set_label(&text.title);
            subtitle.set_label(&text.subtitle);
            subtitle.set_visible(!text.subtitle.is_empty());
        }
    });
    factory
}

/// Opens the message a cell or row stands for.
fn activate(nav: &Nav, kind: SharedMediaKind, message: &model::Message) {
    let content = message.content().0;
    use tdlib::enums::MessageContent::*;

    match content {
        MessagePhoto(_) | MessageVideo(_) | MessageAnimation(_) => {
            // The viewer lives in the main window, underneath this dialog.
            let window = nav
                .ui_session()
                .and_then(|session| session.root())
                .and_downcast::<ui::Window>();
            nav.close();
            match window {
                Some(window) => window.open_media_viewer(message),
                None => nav.open_message(message.chat_().id(), message.id()),
            }
        }
        ref content if kind == SharedMediaKind::Links => match message_url(content) {
            Some(url) => {
                gtk::UriLauncher::new(&launchable_url(&url)).launch(
                    nav.window().as_ref(),
                    gio::Cancellable::NONE,
                    |result| {
                        if let Err(e) = result {
                            log::warn!("Failed to open a shared link: {e:?}");
                        }
                    },
                );
            }
            None => nav.open_message(message.chat_().id(), message.id()),
        },
        _ => nav.open_message(message.chat_().id(), message.id()),
    }
}

/// Loads the next page and keeps going while the view is not yet scrollable.
fn load_more(
    nav: &Nav,
    list: &model::SharedMediaList,
    scrolled: &gtk::ScrolledWindow,
    stack: &gtk::Stack,
) {
    if list.is_loading() || !list.has_more() {
        return;
    }
    utils::spawn(clone!(
        #[strong]
        nav,
        #[strong]
        list,
        #[weak]
        scrolled,
        #[weak]
        stack,
        async move {
            if let Err(e) = list.load_more().await {
                nav.error(&e);
                return;
            }
            stack.set_visible_child_name(if list.n_items() == 0 && !list.has_more() {
                "empty"
            } else {
                "list"
            });

            // Let the new rows be measured before deciding to fetch more.
            glib::timeout_future(std::time::Duration::from_millis(50)).await;
            let adjustment = scrolled.vadjustment();
            if list.has_more() && adjustment.upper() <= adjustment.page_size() * 1.5 {
                load_more(&nav, &list, &scrolled, &stack);
            }
        }
    ));
}

/// The scrolling view of one tab.
fn tab_view(nav: &Nav, chat: &model::Chat, kind: SharedMediaKind) -> gtk::Stack {
    let list = model::SharedMediaList::new(chat, kind);
    let selection = gtk::NoSelection::new(Some(list.clone()));

    let view: gtk::Widget = if kind.is_grid() {
        let grid = gtk::GridView::builder()
            .model(&selection)
            .factory(&grid_factory())
            .min_columns(3)
            .max_columns(12)
            .single_click_activate(true)
            .build();
        grid.connect_activate(clone!(
            #[strong]
            nav,
            move |grid, position| {
                if let Some(message) = grid
                    .model()
                    .and_then(|model| model.item(position))
                    .and_downcast::<model::Message>()
                {
                    activate(&nav, kind, &message);
                }
            }
        ));
        grid.upcast()
    } else {
        let list_view = gtk::ListView::builder()
            .model(&selection)
            .factory(&list_factory(nav))
            .single_click_activate(true)
            .css_classes(["navigation-sidebar"])
            .build();
        list_view.connect_activate(clone!(
            #[strong]
            nav,
            move |list_view, position| {
                if let Some(message) = list_view
                    .model()
                    .and_then(|model| model.item(position))
                    .and_downcast::<model::Message>()
                {
                    activate(&nav, kind, &message);
                }
            }
        ));
        list_view.upcast()
    };

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&view)
        .vexpand(true)
        .build();

    let stack = gtk::Stack::new();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&scrolled, Some("list"));
    stack.add_named(
        &super::placeholder(shared_media_icon(kind), &gettext("Nothing Here Yet")),
        Some("empty"),
    );

    let on_scroll = clone!(
        #[strong]
        nav,
        #[strong]
        list,
        #[weak]
        scrolled,
        #[weak]
        stack,
        move |adjustment: &gtk::Adjustment| {
            let remaining = adjustment.upper() - adjustment.value() - adjustment.page_size();
            if remaining < adjustment.page_size() {
                load_more(&nav, &list, &scrolled, &stack);
            }
        }
    );
    scrolled.vadjustment().connect_value_changed(on_scroll);

    load_more(nav, &list, &scrolled, &stack);
    stack
}

pub(crate) fn shared_media_page(
    nav: &Nav,
    chat: &model::Chat,
    initial: SharedMediaKind,
) -> adw::NavigationPage {
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    let (page, _header) = super::page(&gettext("Shared Media"), &stack);

    let tabs = gtk::Box::builder()
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .css_classes(["filter-strip"])
        .build();
    let tabs_scroller = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .hscrollbar_policy(gtk::PolicyType::External)
        .child(&tabs)
        .build();
    // Six tabs are wider than a phone: the edge shadows say the strip scrolls.
    tabs_scroller.add_css_class("undershoot-start");
    tabs_scroller.add_css_class("undershoot-end");
    if let Some(toolbar_view) = page.child().and_downcast::<adw::ToolbarView>() {
        toolbar_view.add_top_bar(&tabs_scroller);
    }

    // Tabs are created the first time they are shown.
    let created: Rc<RefCell<HashMap<SharedMediaKind, gtk::Stack>>> = Default::default();
    let show = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        stack,
        move |kind: SharedMediaKind| {
            let view = created
                .borrow_mut()
                .entry(kind)
                .or_insert_with(|| {
                    let view = tab_view(&nav, &chat, kind);
                    stack.add_child(&view);
                    view
                })
                .clone();
            stack.set_visible_child(&view);
        }
    ));

    let mut group: Option<gtk::ToggleButton> = None;
    for kind in SharedMediaKind::ALL {
        let button = gtk::ToggleButton::builder()
            .label(shared_media_title(kind))
            .css_classes(["flat"])
            .build();
        if let Some(group) = &group {
            button.set_group(Some(group));
        } else {
            group = Some(button.clone());
        }
        button.connect_toggled(clone!(
            #[strong]
            show,
            move |button| {
                if button.is_active() {
                    show(kind);
                }
            }
        ));
        tabs.append(&button);
        if kind == initial {
            button.set_active(true);
        }
    }

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_message(text: &str) -> tdlib::enums::MessageContent {
        tdlib::enums::MessageContent::MessageText(tdlib::types::MessageText {
            text: tdlib::types::FormattedText {
                text: text.into(),
                entities: vec![],
            },
            link_preview: None,
            link_preview_options: None,
        })
    }

    #[test]
    fn link_rows_show_the_url() {
        let text = row_text(
            &text_message("look at https://example.org/page please"),
            "Ann",
            "today",
        );
        assert_eq!(text.title, "example.org/page");
        assert_eq!(text.subtitle, "https://example.org/page · today");
        assert_eq!(text.icon, "chain-link-symbolic");
    }

    #[test]
    fn link_rows_without_a_url_fall_back_to_the_text() {
        let text = row_text(&text_message("no link"), "Ann", "");
        assert_eq!(text.title, "no link");
        assert_eq!(text.subtitle, "");
        assert_eq!(message_url(&text_message("no link")), None);
    }

    #[test]
    fn bare_domains_get_a_scheme() {
        assert_eq!(launchable_url("example.org"), "https://example.org");
        assert_eq!(launchable_url("http://example.org"), "http://example.org");
        assert_eq!(launchable_url("tg://resolve?domain=x"), "tg://resolve?domain=x");
    }
}

//! The list of people who viewed (and reacted to) an own story.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

const PAGE_SIZE: i32 = 50;

/// What a row says about one interaction: the reaction emoji, or a note for
/// forwards and reposts.
fn interaction_note(interaction: &tdlib::types::StoryInteraction) -> Option<String> {
    use tdlib::enums::ReactionType;
    use tdlib::enums::StoryInteractionType::*;

    match &interaction.r#type {
        View(data) => match &data.chosen_reaction_type {
            Some(ReactionType::Emoji(reaction)) => Some(reaction.emoji.clone()),
            // Custom emoji and paid reactions have no text form.
            Some(ReactionType::CustomEmoji(_)) | Some(ReactionType::Paid) => {
                Some("❤".to_owned())
            }
            None => None,
        },
        Forward(_) => Some(gettext("Forwarded")),
        Repost(_) => Some(gettext("Reposted")),
    }
}

fn interaction_row(
    session: &model::ClientStateSession,
    interaction: &tdlib::types::StoryInteraction,
) -> adw::ActionRow {
    let (item, title): (Option<glib::Object>, String) = match &interaction.actor_id {
        tdlib::enums::MessageSender::User(data) => {
            let user = session.user_or_fetch(data.user_id);
            let title = strings::user_display_name(&user, true);
            (Some(user.upcast()), title)
        }
        tdlib::enums::MessageSender::Chat(data) => match session.try_chat(data.chat_id) {
            Some(chat) => {
                let title = chat.title();
                (Some(chat.upcast()), title)
            }
            None => (None, String::new()),
        },
    };

    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&title))
        .subtitle(strings::format_date_time(interaction.interaction_date))
        .build();
    let avatar = ui::Avatar::new();
    avatar.set_size(36);
    avatar.set_item(item);
    row.add_prefix(&avatar);
    if let Some(note) = interaction_note(interaction) {
        row.add_suffix(&gtk::Label::new(Some(&note)));
    }
    row
}

/// A dialog listing the interactions with `story` (`getStoryInteractions`),
/// paged with a "Load More" row. Only meaningful for own stories.
pub(crate) fn viewers_dialog(
    session: &model::ClientStateSession,
    story: &tdlib::types::Story,
) -> adw::Dialog {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");

    let more = adw::ButtonRow::builder()
        .title(gettext("Load More"))
        .visible(false)
        .build();
    let more_list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    more_list.add_css_class("boxed-list");
    more_list.append(&more);

    let status = adw::StatusPage::builder()
        .icon_name("view-reveal-symbolic")
        .title(gettext("Loading…"))
        .build();
    status.add_css_class("compact");

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    list.set_visible(false);
    content.append(&status);
    content.append(&list);
    content.append(&more_list);
    more_list.set_visible(false);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&content).build())
        .build();
    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());
    toolbar_view.set_content(Some(&scrolled));

    let dialog = adw::Dialog::builder()
        .title(gettext("Viewers"))
        .content_width(400)
        .content_height(560)
        .child(&toolbar_view)
        .build();

    let story_id = story.id;
    let has_expired_viewers = story.has_expired_viewers;
    let offset: Rc<RefCell<String>> = Default::default();
    let session = session.clone();

    let load = Rc::new(clone!(
        #[weak]
        list,
        #[weak]
        more,
        #[weak]
        more_list,
        #[weak]
        status,
        #[strong]
        offset,
        move || {
            let session = session.clone();
            let offset = offset.clone();
            more.set_sensitive(false);
            utils::spawn(async move {
                let from = offset.borrow().clone();
                let result = tdlib::functions::get_story_interactions(
                    story_id,
                    String::new(),
                    false,
                    false,
                    true,
                    from,
                    PAGE_SIZE,
                    session.client_().id(),
                )
                .await;
                more.set_sensitive(true);
                match result {
                    Ok(tdlib::enums::StoryInteractions::StoryInteractions(data)) => {
                        for interaction in &data.interactions {
                            list.append(&interaction_row(&session, interaction));
                        }
                        let has_rows = list.first_child().is_some();
                        list.set_visible(has_rows);
                        status.set_visible(!has_rows);
                        if !has_rows {
                            status.set_title(&if has_expired_viewers {
                                gettext("The list of viewers is no longer available")
                            } else {
                                gettext("Nobody has viewed this story yet")
                            });
                        }
                        let has_more = !data.next_offset.is_empty();
                        offset.replace(data.next_offset);
                        more.set_visible(has_more);
                        more_list.set_visible(has_more);
                    }
                    Err(e) => {
                        log::warn!("Failed to load story viewers: {e:?}");
                        if list.first_child().is_none() {
                            status.set_title(&e.message);
                        }
                    }
                }
            });
        }
    ));

    more.connect_activated(clone!(
        #[strong]
        load,
        move |_| load()
    ));
    load();

    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(reaction: Option<tdlib::enums::ReactionType>) -> tdlib::types::StoryInteraction {
        tdlib::types::StoryInteraction {
            actor_id: tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: 1,
            }),
            interaction_date: 0,
            block_list: None,
            r#type: tdlib::enums::StoryInteractionType::View(
                tdlib::types::StoryInteractionTypeView {
                    chosen_reaction_type: reaction,
                },
            ),
        }
    }

    #[test]
    fn plain_views_have_no_note() {
        assert_eq!(interaction_note(&view(None)), None);
    }

    #[test]
    fn reactions_show_their_emoji() {
        let reaction = tdlib::enums::ReactionType::Emoji(tdlib::types::ReactionTypeEmoji {
            emoji: "🔥".to_owned(),
        });
        assert_eq!(interaction_note(&view(Some(reaction))).as_deref(), Some("🔥"));
    }
}

use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Unread shown for a chat row: forums count topics holding unread, as
/// TDLib keeps the forum chat's own counter at 0.
pub(super) fn effective_unread(chat: &model::Chat) -> i32 {
    match chat.try_forum_topic_list() {
        Some(list) if chat.is_forum() => list.unread_topic_count(),
        _ => chat.unread_count(),
    }
}

thread_local! {
    /// The "three lines" chat list view, read once and followed.
    static THREE_LINES: Cell<Option<bool>> = const { Cell::new(None) };
    /// Every row made so far: they change their look with the setting.
    static ROWS: RefCell<Vec<glib::WeakRef<super::Row>>> = const { RefCell::new(Vec::new()) };
}

/// Avatar edge in the default view and in the "three lines" one
/// (Android `DialogCell`: 52 and 56 dp, in rows of 70 and 76 dp).
const AVATAR_SIZE: i32 = 52;
const AVATAR_SIZE_THREE_LINES: i32 = 56;

/// Whether the chat list shows two lines of preview under each title (the
/// "three lines" view of the official clients) instead of one.
pub(super) fn three_lines() -> bool {
    THREE_LINES.with(|cached| {
        cached.get().unwrap_or_else(|| {
            let settings = utils::PaperPlaneSettings::default();
            settings.connect_changed(Some("chat-list-three-lines"), |settings, key| {
                THREE_LINES.with(|cached| cached.set(Some(settings.boolean(key))));
                let rows: Vec<super::Row> = ROWS.with(|rows| {
                    let mut rows = rows.borrow_mut();
                    rows.retain(|row| row.upgrade().is_some());
                    rows.iter().filter_map(glib::WeakRef::upgrade).collect()
                });
                for row in rows {
                    row.apply_list_view();
                }
            });
            let value = settings.boolean("chat-list-three-lines");
            cached.set(Some(value));
            // The handler lives as long as its settings object: for good.
            std::mem::forget(settings);
            value
        })
    })
}

impl super::Row {
    /// Gives the row the look of the current chat list view and keeps it in
    /// step with the setting.
    pub(super) fn follow_list_view(&self) {
        ROWS.with(|rows| rows.borrow_mut().push(self.downgrade()));
        self.apply_list_view();
    }

    fn apply_list_view(&self) {
        let imp = self.imp();
        let three_lines = three_lines();
        imp.sidebar_avatar.set_avatar_size(if three_lines {
            AVATAR_SIZE_THREE_LINES
        } else {
            AVATAR_SIZE
        });
        if three_lines {
            self.add_css_class("three-lines");
        } else {
            self.remove_css_class("three-lines");
        }
        // The picture stands beside the first of two lines there.
        imp.minithumbnail.set_valign(if three_lines {
            gtk::Align::Start
        } else {
            gtk::Align::Center
        });
        if self.item().is_some() && !self.defers() {
            self.update_subtitle_prefix_label();
        }
    }
}

impl super::Row {
    pub(super) fn update_message_status_icon(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();
            let icon = &imp.message_status_icon;

            if chat.is_own_chat() {
                icon.set_visible(false);
            } else if let Some(message) = chat.last_message().filter(model::Message::is_outgoing) {
                let (icon_name, css_class) = match message.sending_state() {
                    Some(state) => match state.0 {
                        tdlib::enums::MessageSendingState::Failed(_) => {
                            ("message-failed-symbolic", "error")
                        }
                        tdlib::enums::MessageSendingState::Pending(_) => {
                            ("message-pending-symbolic", "dim-label")
                        }
                    },
                    None => (
                        if message.id() == chat.last_read_outbox_message_id() {
                            "message-read-symbolic"
                        } else {
                            "message-unread-right-symbolic"
                        },
                        "accent",
                    ),
                };

                icon.set_icon_name(Some(icon_name));
                icon.set_css_classes(&[css_class]);
                icon.set_visible(true);
            } else {
                icon.set_visible(false);
            }
        }
    }

    pub(super) fn update_timestamp(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();
            let label = &imp.timestamp_label;

            let date = chat
                .draft_message()
                .map(|m| m.0.date)
                .or_else(|| chat.last_message().map(|m| m.date()));

            if let Some(date) = date {
                label.set_label(&timestamp_text(date as i64));
                label.set_visible(true);
            } else {
                label.set_visible(false);
            }
        }
    }

    /// Who wrote the last message: in front of its text on the same line,
    /// or on a line of its own in the "three lines" view.
    pub(super) fn update_subtitle_prefix_label(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();
            let inline = &imp.subtitle_prefix_label;
            let own_line = &imp.sender_line_label;

            // A draft keeps its red "Draft:" in front of the text in either
            // view, as the official clients show it.
            let typing = chat.actions().last().is_some();
            let is_draft = !typing && chat.draft_message().is_some();
            let sender = if typing || is_draft {
                None
            } else {
                chat.last_message().and_then(sender_label)
            };
            let on_own_line = three_lines() && !is_draft;

            if is_draft {
                inline.set_label(&gettext("Draft:"));
                inline.add_css_class("error");
                inline.set_visible(true);
            } else if let Some(sender) = sender.as_ref().filter(|_| !on_own_line) {
                inline.set_label(&format!("{sender}:"));
                inline.remove_css_class("error");
                inline.set_visible(true);
            } else {
                inline.set_visible(false);
            }
            match sender.filter(|_| on_own_line) {
                Some(sender) => {
                    own_line.set_label(&sender);
                    own_line.set_visible(true);
                }
                None => own_line.set_visible(false),
            }
            self.update_preview_lines();
        }
    }

    /// One line of text in the default view. The "three lines" view has two
    /// under the title: the sender and one line of text, or two lines of text.
    fn update_preview_lines(&self) {
        let imp = self.imp();
        // Its own flag: `is_visible` also asks the parents, and the wrapper
        // of the label follows the label only afterwards.
        let lines = if three_lines() && !imp.sender_line_label.get_visible() {
            2
        } else {
            1
        };
        let label = &imp.subtitle_label;
        if label.min_lines() != lines {
            label.set_min_lines(lines);
            label.set_nat_lines(lines);
            // A short text starts under the title, not between the two lines.
            label.set_yalign(if lines == 2 { 0.0 } else { 0.5 });
        }
    }

    pub(super) fn update_minithumbnail(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();
            let minithumbnail = &imp.minithumbnail;

            if chat.actions().n_items() > 0 || chat.draft_message().is_some() {
                minithumbnail.set_visible(false);
            } else if let Some(texture) = chat.last_message().and_then(message_thumbnail_texture) {
                minithumbnail.set_paintable(Some(texture.upcast()));
                minithumbnail.set_visible(true);
            } else {
                minithumbnail.set_visible(false);
            }
        }
    }

    pub(super) fn update_subtitle_label(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();
            let label = &imp.subtitle_label;

            let typing_indicator = &imp.typing_indicator;
            if let Some(actions) = chat.actions().last().map(|a| strings::chat_action(&a)) {
                label.set_text(Some(&actions));
                label.remove_css_class("dim-label");
                label.add_css_class("accent");
                // Drop the label's expansion so the animated dots hug the typing text.
                label.set_hexpand(false);
                typing_indicator.set_visible(true);
            } else {
                label.set_hexpand(true);
                typing_indicator.set_visible(false);

                if let Some(draft_message) = chat.draft_message().map(|d| draft_message_text(d.0)) {
                    label.set_text(Some(&draft_message));
                    label.add_css_class("dim-label");
                    label.remove_css_class("accent");
                } else if let Some(last_message) =
                    chat.last_message().map(|m| strings::message_content(&m))
                {
                    label.set_text(Some(preview(&last_message)));
                    label.add_css_class("dim-label");
                    label.remove_css_class("accent");
                } else {
                    label.set_text(None);
                }
            }
        }
    }

    /// The badges under the time, as `DialogCell` shows them: the heart
    /// of unread reactions, the "@" of unread mentions and the unread count
    /// side by side; the pin only when there is none of them.
    pub(super) fn update_badges(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let chat = item.chat_();

            // A forum's unread lives on its topics (TDLib keeps the chat
            // counter at 0), so the badge counts topics holding unread.
            let unread = effective_unread(&chat);
            let mentions = chat.unread_mention_count() > 0;
            let reactions = chat.unread_reaction_count() > 0;
            let count = unread > 0 || chat.is_marked_as_unread();

            let label = &imp.unread_count_label;
            if count {
                // "Marked as unread" is an empty pill.
                let text = if unread > 0 {
                    unread.to_string()
                } else {
                    String::new()
                };
                if label.label() != text {
                    label.set_label(&text);
                }
            }
            label.set_visible(count);
            imp.unread_mention_icon.set_visible(mentions);
            imp.unread_reaction_icon.set_visible(reactions);
            imp.pin_icon
                .set_visible(item.is_pinned() && !count && !mentions && !reactions);
        }
    }

    /// A muted chat's count and reaction badges are grey; its mention badge
    /// keeps the accent colour (Android `isCounterMuted`).
    pub(super) fn update_unread_count_style(&self) {
        if let Some(item) = self.item() {
            let imp = self.imp();
            let muted = item.chat_().is_muted();
            for badge in [
                imp.unread_count_label.upcast_ref::<gtk::Widget>(),
                imp.unread_reaction_icon.upcast_ref(),
            ] {
                if muted {
                    badge.add_css_class("muted");
                } else {
                    badge.remove_css_class("muted");
                }
            }
        }
    }

    pub(super) fn update_actions(&self) {
        if let Some(item) = self.item() {
            let chat = item.chat_();

            if chat.is_own_chat() {
                self.update_archive_actions(false, false);
            } else {
                match item.chat_list_type().0 {
                    tdlib::enums::ChatList::Main => self.update_archive_actions(true, false),
                    tdlib::enums::ChatList::Archive => self.update_archive_actions(false, true),
                    _ => self.update_archive_actions(false, false),
                }
            }

            self.update_pin_actions(!item.is_pinned(), item.is_pinned());

            if effective_unread(&chat) > 0 {
                self.update_mark_as_unread_actions(false, true);
            } else {
                self.update_mark_as_unread_actions(
                    !chat.is_marked_as_unread(),
                    chat.is_marked_as_unread(),
                );
            }
        } else {
            self.update_archive_actions(false, false);
            self.update_pin_actions(false, false);
            self.update_mark_as_unread_actions(false, false);
        }
    }

    fn update_archive_actions(&self, archive: bool, unarchive: bool) {
        self.action_set_enabled("sidebar-row.archive", archive);
        self.action_set_enabled("sidebar-row.unarchive", unarchive);
    }

    fn update_pin_actions(&self, pin: bool, unpin: bool) {
        self.action_set_enabled("sidebar-row.pin", pin);
        self.action_set_enabled("sidebar-row.unpin", unpin);
    }

    fn update_mark_as_unread_actions(&self, unread: bool, read: bool) {
        self.action_set_enabled("sidebar-row.mark-as-unread", unread);
        self.action_set_enabled("sidebar-row.mark-as-read", read);
    }
}

/// More than the two lines of the widest sidebar show. A message can be
/// four thousand characters in one paragraph, and Pango shapes a paragraph
/// to its end before it breaks the first line, each time the row is measured.
const PREVIEW_CHARS: usize = 512;

/// The part of a message text the row can show.
fn preview(text: &str) -> &str {
    match text.char_indices().nth(PREVIEW_CHARS) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

fn sender_label(message: model::Message) -> Option<String> {
    use tdlib::enums::MessageContent::*;

    // Just use a sender label for specific messages.
    match message.content().0 {
        MessageText(_)
        | MessageLocation(_)
        | MessageLiveLocation(_)
        | MessageSticker(_)
        | MessagePhoto(_)
        | MessageAudio(_)
        | MessageAnimation(_)
        | MessageVideo(_)
        | MessageDocument(_)
        | MessageVoiceNote(_)
        | MessageCall(_)
        | MessageVenue(_) => {}
        _ => return None,
    }

    if message.chat_().is_own_chat() {
        if message.is_outgoing() {
            None
        } else {
            message
                .forward_info()
                .map(|forward_info| forward_info.origin())
                .map(|forward_origin| match forward_origin {
                    model::MessageForwardOrigin::User(user) => {
                        strings::user_display_name(&user, false)
                    }
                    model::MessageForwardOrigin::Chat { chat, .. }
                    | model::MessageForwardOrigin::Channel { chat, .. } => chat.title(),
                    model::MessageForwardOrigin::HiddenUser { sender_name }
                    | model::MessageForwardOrigin::MessageImport { sender_name } => {
                        sender_name.clone()
                    }
                })
        }
    } else {
        let show_sender = match message.chat_().chat_type() {
            model::ChatType::BasicGroup(_) => true,
            model::ChatType::Supergroup(supergroup) => !supergroup.is_channel(),
            model::ChatType::Private(_) | model::ChatType::Secret(_) => message.is_outgoing(),
        };
        if show_sender {
            Some(if message.is_outgoing() {
                gettext("You")
            } else {
                strings::message_sender(&message.sender(), false)
            })
        } else {
            None
        }
    }
}

fn message_thumbnail_texture(message: model::Message) -> Option<gdk::Texture> {
    use tdlib::enums::MessageContent::*;

    match message.content().0 {
        MessageAnimation(data) => data.animation.minithumbnail,
        MessageAudio(data) => data.audio.album_cover_minithumbnail,
        MessageChatChangePhoto(data) => data.photo.minithumbnail,
        MessageDocument(data) => data.document.minithumbnail,
        MessagePhoto(data) => data.photo.minithumbnail,
        MessageVideo(data) => data.video.minithumbnail,
        _ => None,
    }
    // Decoded once per distinct image: this runs on every row update.
    .and_then(|thumbnail| utils::texture_cache::minithumbnail(&thumbnail))
}

fn draft_message_text(message: tdlib::types::DraftMessage) -> String {
    match message.content {
        tdlib::enums::DraftMessageContent::Text(data) => data.text.text,
        other => {
            log::warn!("Unexpected draft message content: {other:?}");
            String::new()
        }
    }
}

pub(crate) fn timestamp_text(date: i64) -> glib::GString {
    let datetime_now = glib::DateTime::now_local().unwrap();
    let datetime = glib::DateTime::from_unix_utc(date)
        .and_then(|t| t.to_local())
        .unwrap();

    let difference = datetime_now.difference(&datetime);
    let hours_difference = difference.as_hours();
    let days_difference = difference.as_days();

    if hours_difference <= 16 {
        datetime.format(&gettext("%l:%M %p"))
    } else if days_difference < 6 {
        // Show the day of the week
        datetime.format("%a")
    } else if days_difference < 364 {
        // Show the day and the month
        datetime.format("%d %b")
    } else {
        // Show the entire date
        datetime.format("%x")
    }
    .unwrap()
}

/// Chips for a collapsed forum row: the topic of the chat's last message
/// first, then the next most recent topic. `recent` is (topic id, last
/// message date) pairs; unknown topics are ignored.
fn forum_chip_topics(last_topic: Option<i32>, recent: &[(i32, i32)]) -> Vec<i32> {
    let mut chips = Vec::with_capacity(2);
    if let Some(id) = last_topic.filter(|id| recent.iter().any(|(topic, _)| topic == id)) {
        chips.push(id);
    }
    for (id, _) in recent {
        if chips.len() == 2 {
            break;
        }
        if !chips.contains(id) {
            chips.push(*id);
        }
    }
    chips
}

impl super::Row {
    /// Renders the collapsed forum row (tdesktop image 1): up to two topic
    /// chips above the `Author: message` line, the pair wrapped in one
    /// outline. Chips show the topic's dot color + name.
    /// shortcut: chips use a colored dot, not the topic emoji image; upgrade
    /// when the sidebar shares the custom-emoji decode with topic rows.
    pub(super) fn update_forum_chips(&self) {
        let imp = self.imp();
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };

        let list = chat.try_forum_topic_list();
        imp.forum_list_signal_group
            .get()
            .unwrap()
            .set_target(list.as_ref());

        let is_forum = chat.is_forum();
        if is_forum {
            imp.sidebar_avatar.add_css_class("forum-squircle");
        } else {
            imp.sidebar_avatar.remove_css_class("forum-squircle");
        }
        imp.sidebar_avatar.set_picture_radius(if is_forum { 0.3 } else { 0.5 });

        let mut chips: Vec<(i32, String, i32, i64)> = Vec::new();
        if let (true, Some(list)) = (is_forum, list.as_ref()) {
            let mut topics: Vec<(i32, i32, String, i32, i64)> = (0..list.n_items())
                .filter_map(|i| list.item(i).and_downcast::<model::Topic>())
                .map(|topic| {
                    let date = topic.last_message().map(|m| m.date()).unwrap_or(0);
                    (
                        topic.forum_topic_id(),
                        date,
                        topic.name(),
                        topic.icon_color(),
                        topic.icon_custom_emoji_id(),
                    )
                })
                .collect();
            topics.sort_by_key(|(_, date, _, _, _)| std::cmp::Reverse(*date));
            let recency: Vec<(i32, i32)> = topics
                .iter()
                .map(|(id, date, _, _, _)| (*id, *date))
                .collect();
            chips = forum_chip_topics(
                chat.last_message().and_then(|m| m.topic_forum_id()),
                &recency,
            )
            .iter()
            .filter_map(|id| {
                topics
                    .iter()
                    .find(|(topic, _, _, _, _)| topic == id)
                    .map(|(topic, _, name, color, emoji)| (*topic, name.clone(), *color, *emoji))
            })
            .collect();
        }

        let slots = [
            (
                imp.forum_chip_1.get(),
                imp.forum_chip_1_icon.get(),
                imp.forum_chip_1_emoji.get(),
                imp.forum_chip_1_name.get(),
            ),
            (
                imp.forum_chip_2.get(),
                imp.forum_chip_2_icon.get(),
                imp.forum_chip_2_emoji.get(),
                imp.forum_chip_2_name.get(),
            ),
        ];
        for (index, (slot, icon, emoji_pic, name)) in slots.into_iter().enumerate() {
            match chips.get(index) {
                Some((id, topic_name, color, emoji)) => {
                    icon.set_markup(&format!("<span foreground='#{color:06X}'>#</span>"));
                    name.set_text(topic_name);
                    // tdesktop shows the topic emoji when it has one, the
                    // colored dot otherwise; the texture arrives async.
                    let loaded = imp.forum_emoji_loaded_for[index].get() == *emoji && *emoji != 0;
                    icon.set_visible(*emoji == 0 || !loaded);
                    emoji_pic.set_visible(loaded);
                    slot.set_visible(true);
                    imp.forum_chip_topics[index].set(*id);
                }
                None => {
                    slot.set_visible(false);
                    imp.forum_chip_topics[index].set(0);
                    imp.forum_emoji_loaded_for[index].set(0);
                    emoji_pic.set_visible(false);
                }
            }
        }
        imp.forum_chips_box.set_visible(!chips.is_empty());

        // The badge mirrors the chips' source: re-evaluate the forum total
        // and the menu's read/unread gating.
        self.update_badges();
        self.update_actions();

        // Off-screen rows do zero work (AGENTS.md): decode only while mapped.
        if self.is_mapped() {
            for (index, (_, _, _, emoji)) in chips.iter().enumerate() {
                if *emoji != 0 {
                    self.load_chip_emoji(index, *emoji, &chat);
                }
            }
        }
    }

    /// Decodes one chip's topic emoji while the row is demanded; mirrors
    /// `TopicRow::load_emoji` at chip size.
    fn load_chip_emoji(&self, index: usize, emoji_id: i64, chat: &model::Chat) {
        let imp = self.imp();
        let demand = imp.forum_demand.clone();
        demand.set(self.is_mapped());
        if !demand.get() || imp.forum_emoji_loaded_for[index].get() == emoji_id {
            return;
        }
        imp.forum_emoji_loaded_for[index].set(emoji_id);
        let session = chat.session_();
        utils::spawn(clone!(
            #[weak(rename_to = row)]
            self,
            async move {
                let client_id = session.client_().id();
                // Known after the first row that showed it: no request then.
                let Some(sticker) =
                    crate::model::resolve_custom_emoji_sticker(client_id, emoji_id).await
                else {
                    return;
                };
                let Ok(texture) =
                    ui::load_custom_emoji_preview(&sticker, 16, &session, demand.clone()).await
                else {
                    return;
                };
                // The row may have been recycled to another chat meanwhile.
                let imp = row.imp();
                if !demand.get()
                    || imp.forum_emoji_loaded_for[index].get() != emoji_id
                    || imp.forum_chip_topics[index].get() == 0
                {
                    return;
                }
                let (icon, emoji_pic) = if index == 0 {
                    (
                        imp.forum_chip_1_icon.get().clone(),
                        imp.forum_chip_1_emoji.get().clone(),
                    )
                } else {
                    (
                        imp.forum_chip_2_icon.get().clone(),
                        imp.forum_chip_2_emoji.get().clone(),
                    )
                };
                emoji_pic.set_paintable(Some(&texture));
                emoji_pic.set_visible(true);
                icon.set_visible(false);
            }
        ));
    }

    /// Opens the topic shown on chip `index` directly in the content pane.
    pub(super) fn open_chip_topic(&self, index: usize) {
        let topic_id = self.imp().forum_chip_topics[index].get();
        let Some(chat) = self
            .item()
            .map(|item| item.chat_())
            .filter(|_| topic_id != 0)
        else {
            return;
        };
        if let Some(session) = crate::utils::ancestor::<_, crate::ui::Session>(self) {
            session.open_topic(&chat, topic_id);
            session.show_chat_content();
        }
    }

    /// On map: kick the lazy topic-list fetch a collapsed forum row needs for
    /// its chips (the list dedupes concurrent refreshes).
    pub(super) fn on_map_forum(&self) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        // A row near the end of what is loaded came on screen: the reader is
        // about to run out of chats, so the next batch is fetched now rather
        // than when the background loader gets to it.
        model::ChatList::note_chat_shown(chat.id());
        if chat.is_forum() {
            self.imp().forum_demand.set(true);
            chat.forum_topic_list();
            self.update_forum_chips();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::forum_chip_topics;
    use super::preview;

    #[test]
    fn a_preview_is_cut_between_characters() {
        assert_eq!(preview("короткое 👍"), "короткое 👍");
        let long = "я👍".repeat(600);
        assert_eq!(preview(&long).chars().count(), super::PREVIEW_CHARS);
        assert!(long.starts_with(preview(&long)));
    }

    #[test]
    fn chips_lead_with_last_message_topic_then_recency() {
        let recent = [(5, 100), (2, 90), (1, 80)];
        // Leftmost chip = topic of the last message, then the freshest others.
        assert_eq!(forum_chip_topics(Some(2), &recent), [2, 5]);
        // No last-message topic known: two most recent.
        assert_eq!(forum_chip_topics(None, &recent), [5, 2]);
        // Unknown last-message topic is ignored, not shown.
        assert_eq!(forum_chip_topics(Some(99), &recent), [5, 2]);
        // A one-topic forum shows a single chip.
        assert_eq!(forum_chip_topics(Some(7), &[(7, 10)]), [7]);
    }
}

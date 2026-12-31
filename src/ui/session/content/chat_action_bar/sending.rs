//! Everything the composer sends: the common send path (target, reply and
//! quote, options), the send-options menu, the attach menu and its dialogs,
//! drag and drop and clipboard files.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::ChatActionBarState;
use super::compose;
use super::panel;
use super::text_split;
use crate::model;
use crate::ui;
use crate::utils;

/// Where a message composed in the bar goes.
pub(super) struct SendTarget {
    pub(super) chat: model::Chat,
    pub(super) chat_id: i64,
    pub(super) client_id: i32,
    pub(super) topic: Option<tdlib::enums::MessageTopic>,
    pub(super) reply_to: Option<tdlib::enums::InputMessageReplyTo>,
}

/// Which files the file chooser offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AttachKind {
    Media,
    File,
}

const MEDIA_MIME_TYPES: &[&str] = &["image/*", "video/*"];

/// The permissions that apply to the current user in `chat`: everything in
/// private chats and for administrators, the chat defaults for members, and
/// the intersection with the personal restrictions for restricted members.
pub(super) fn effective_permissions(chat: &model::Chat) -> tdlib::types::ChatPermissions {
    use tdlib::enums::ChatMemberStatus::*;

    let all = tdlib::types::ChatPermissions {
        can_send_basic_messages: true,
        can_send_audios: true,
        can_send_documents: true,
        can_send_photos: true,
        can_send_videos: true,
        can_send_video_notes: true,
        can_send_voice_notes: true,
        can_send_polls: true,
        can_send_other_messages: true,
        can_add_link_previews: true,
        ..Default::default()
    };
    let status = match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => return all,
        model::ChatType::BasicGroup(group) => group.status().0,
        model::ChatType::Supergroup(group) => group.status().0,
    };
    let defaults = chat.permissions().0;
    match status {
        Creator(_) | Administrator(_) => all,
        Restricted(data) => {
            let own = data.permissions;
            tdlib::types::ChatPermissions {
                can_send_basic_messages: defaults.can_send_basic_messages
                    && own.can_send_basic_messages,
                can_send_audios: defaults.can_send_audios && own.can_send_audios,
                can_send_documents: defaults.can_send_documents && own.can_send_documents,
                can_send_photos: defaults.can_send_photos && own.can_send_photos,
                can_send_videos: defaults.can_send_videos && own.can_send_videos,
                can_send_video_notes: defaults.can_send_video_notes && own.can_send_video_notes,
                can_send_voice_notes: defaults.can_send_voice_notes && own.can_send_voice_notes,
                can_send_polls: defaults.can_send_polls && own.can_send_polls,
                can_send_other_messages: defaults.can_send_other_messages
                    && own.can_send_other_messages,
                can_add_link_previews: defaults.can_add_link_previews
                    && own.can_add_link_previews,
                ..defaults
            }
        }
        Member(_) | Left | Banned(_) => defaults,
    }
}

pub(super) fn chat_kind(chat: &model::Chat) -> panel::ChatKind {
    match chat.chat_type() {
        model::ChatType::Private(_) => panel::ChatKind::Private,
        model::ChatType::Secret(_) => panel::ChatKind::Secret,
        model::ChatType::BasicGroup(_) => panel::ChatKind::BasicGroup,
        model::ChatType::Supergroup(data) if data.is_channel() => panel::ChatKind::Channel,
        model::ChatType::Supergroup(_) => panel::ChatKind::Supergroup,
    }
}

/// Send options that only silence the notification.
fn silent_options() -> tdlib::types::MessageSendOptions {
    tdlib::types::MessageSendOptions {
        disable_notification: true,
        ..Default::default()
    }
}

fn scheduled_options(
    state: tdlib::enums::MessageSchedulingState,
) -> tdlib::types::MessageSendOptions {
    tdlib::types::MessageSendOptions {
        scheduling_state: Some(state),
        ..Default::default()
    }
}

impl ChatActionBar {
    /// The reply the next message carries, with the quoted fragment if the
    /// reply was started from a text selection.
    pub(super) fn reply_to(&self) -> Option<tdlib::enums::InputMessageReplyTo> {
        let imp = self.imp();
        if let ChatActionBarState::ReplyingExternal(chat_id, message_id) = imp.state.get() {
            return Some(tdlib::enums::InputMessageReplyTo::ExternalMessage(
                tdlib::types::InputMessageReplyToExternalMessage {
                    chat_id,
                    message_id,
                    ..Default::default()
                },
            ));
        }
        let message_id = imp.state.get().replying();
        (message_id != 0).then(|| {
            tdlib::enums::InputMessageReplyTo::Message(tdlib::types::InputMessageReplyToMessage {
                message_id,
                quote: imp.reply_quote.borrow().clone(),
                ..Default::default()
            })
        })
    }

    pub(super) fn send_target(&self) -> Option<SendTarget> {
        let chat = self.chat()?;
        let client_id = chat.session_().client_().id();
        let mut chat_id = chat.id();

        // In a comment thread, send into the discussion chat under the thread
        // topic so the comment lands in the right place; in a topic window,
        // the chat stays and the forum topic routes the send.
        let topic = utils::ancestor::<_, ui::ChatHistory>(self).and_then(|history| {
            history
                .thread_send_context()
                .map(|(discussion_chat_id, message_thread_id)| {
                    chat_id = discussion_chat_id;
                    tdlib::enums::MessageTopic::Thread(tdlib::types::MessageTopicThread {
                        message_thread_id,
                    })
                })
                .or_else(|| history.forum_topic())
        });

        Some(SendTarget {
            chat,
            chat_id,
            client_id,
            topic,
            reply_to: self.reply_to(),
        })
    }

    /// Sends `content` to the composer's target, replying to the message the
    /// bar is replying to. The reply state is consumed on success; failures
    /// are shown as a toast. Returns the sent message.
    pub(crate) async fn send_content(
        &self,
        content: tdlib::enums::InputMessageContent,
        options: Option<tdlib::types::MessageSendOptions>,
    ) -> Option<tdlib::types::Message> {
        let target = self.send_target()?;
        let result = tdlib::functions::send_message(
            target.chat_id,
            target.topic,
            target.reply_to,
            options,
            content,
            target.client_id,
        )
        .await;
        match result {
            Ok(tdlib::enums::Message::Message(message)) => {
                if let ChatActionBarState::Replying(_) | ChatActionBarState::ReplyingExternal(..) =
                    self.imp().state.get()
                {
                    self.set_state(ChatActionBarState::Composing);
                }
                Some(message)
            }
            Err(e) => {
                log::warn!("Error sending a message: {e:?}");
                utils::show_toast(self, e.message);
                None
            }
        }
    }

    /// [`send_content`](Self::send_content) for callbacks of dialogs.
    pub(super) fn send_content_later(&self, content: tdlib::enums::InputMessageContent) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.send_content(content, None).await;
            }
        ));
    }

    /// Builds the content for the text in the entry: a dice when the text is
    /// a single dice emoji, a text message with the link preview choice
    /// otherwise.
    pub(super) async fn compose_text_message(
        &self,
    ) -> Option<tdlib::enums::InputMessageContent> {
        let imp = self.imp();
        let formatted_text = imp.message_entry.as_markdown().await?;

        let editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));
        if !editing
            && formatted_text.entities.is_empty()
            && let Some(emoji) = utils::compose::dice_emoji(&formatted_text.text)
        {
            return Some(tdlib::enums::InputMessageContent::InputMessageDice(
                tdlib::types::InputMessageDice {
                    emoji: emoji.to_owned(),
                    clear_draft: true,
                },
            ));
        }

        Some(tdlib::enums::InputMessageContent::InputMessageText(
            tdlib::types::InputMessageText {
                text: formatted_text,
                link_preview_options: self.link_preview_options(),
                clear_draft: true,
            },
        ))
    }

    /// `message_text_length_max`, in UTF-16 code units.
    pub(super) fn text_length_max(&self) -> usize {
        self.length_option("message_text_length_max")
            .unwrap_or(text_split::DEFAULT_TEXT_LENGTH_MAX)
    }

    /// `message_caption_length_max`, in UTF-16 code units.
    pub(super) fn caption_length_max(&self) -> usize {
        self.length_option("message_caption_length_max")
            .unwrap_or(text_split::DEFAULT_CAPTION_LENGTH_MAX)
    }

    fn length_option(&self, name: &str) -> Option<usize> {
        let value = self.chat()?.session_().option_i64(name)?;
        usize::try_from(value).ok().filter(|value| *value > 0)
    }

    /// Splits a text message that is over the length limit into several;
    /// any other content passes through.
    fn split_long_text(
        &self,
        content: tdlib::enums::InputMessageContent,
    ) -> Vec<tdlib::enums::InputMessageContent> {
        let tdlib::enums::InputMessageContent::InputMessageText(data) = content else {
            return vec![content];
        };
        let mut link_preview_options = data.link_preview_options;
        text_split::split_formatted_text(&data.text, self.text_length_max())
            .into_iter()
            .map(|text| {
                tdlib::enums::InputMessageContent::InputMessageText(
                    tdlib::types::InputMessageText {
                        text,
                        link_preview_options: link_preview_options.take(),
                        clear_draft: true,
                    },
                )
            })
            .collect()
    }

    pub(super) async fn send_text_message(
        &self,
        options: Option<tdlib::types::MessageSendOptions>,
    ) {
        // While an inline bot query is being typed, Enter must not post the
        // raw "@bot query" text; a result is chosen from the popup instead.
        if self.inline_query_active() {
            return;
        }

        // Capture the plain text up front for the send flourish (compose/reset clears it).
        let ghost_text = self
            .imp()
            .message_entry
            .formatted_text()
            .map(|formatted| formatted.0.text)
            .unwrap_or_default();
        let scheduled = options
            .as_ref()
            .is_some_and(|options| options.scheduling_state.is_some());

        let Some(content) = self.compose_text_message().await else {
            return;
        };
        // The emoji of the text count as used once it is sent.
        let sent_text = match &content {
            tdlib::enums::InputMessageContent::InputMessageText(data) => Some(data.text.clone()),
            _ => None,
        };
        // A text over `message_text_length_max` goes out as several messages,
        // the reply and the link preview on the first one.
        let mut first_message = None;
        for content in self.split_long_text(content) {
            let Some(message) = self.send_content(content, options.clone()).await else {
                // The parts already sent stay; the entry keeps the text.
                return;
            };
            first_message.get_or_insert(message);
        }
        let Some(message) = first_message else {
            return;
        };
        if let Some(text) = &sent_text {
            utils::emoji_history::note_sent_formatted(text);
        }

        // A scheduled message does not enter the history, so nothing flies up.
        if !scheduled && let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self) {
            let start = self.imp().message_entry.compute_bounds(&chat_history);
            chat_history.play_send_animation(&ghost_text, start, message.id);
        }

        self.reset();
        self.bot_keyboard_used();
    }

    // -----------------------------------------------------------------------
    // Send options (right-click / long-press on the send button)
    // -----------------------------------------------------------------------

    pub(super) fn setup_send_options(&self) {
        let imp = self.imp();

        let right_click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        right_click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, _, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                obj.show_send_options();
            }
        ));
        imp.send_message_button.add_controller(right_click);

        let long_press = gtk::GestureLongPress::new();
        long_press.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                obj.show_send_options();
            }
        ));
        imp.send_message_button.add_controller(long_press);
    }

    fn show_send_options(&self) {
        let imp = self.imp();
        // Editing saves in place: there is nothing to silence or schedule.
        if matches!(imp.state.get(), ChatActionBarState::Editing(_)) {
            return;
        }
        let popover = imp.send_options_popover.get_or_init(|| {
            let popover = gtk::PopoverMenu::from_model(Some(&*imp.send_options_menu));
            popover.set_parent(&*imp.send_message_button);
            popover.set_position(gtk::PositionType::Top);
            popover.set_has_arrow(false);
            popover
        });
        popover.popup();
    }

    pub(super) async fn send_silently(&self) {
        self.send_text_message(Some(silent_options())).await;
    }

    pub(super) async fn send_when_online(&self) {
        self.send_text_message(Some(scheduled_options(
            tdlib::enums::MessageSchedulingState::SendWhenOnline,
        )))
        .await;
    }

    pub(super) fn send_scheduled(&self) {
        compose::schedule_dialog::present(
            self,
            None,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |send_date| {
                    utils::spawn(async move {
                        let state = tdlib::enums::MessageSchedulingState::SendAtDate(
                            tdlib::types::MessageSchedulingStateSendAtDate {
                                send_date,
                                repeat_period: 0,
                            },
                        );
                        obj.send_text_message(Some(scheduled_options(state))).await;
                    });
                }
            ),
        );
    }

    pub(super) fn show_scheduled_messages(&self) {
        if let Some(chat) = self.chat() {
            compose::scheduled_dialog::present(self, &chat);
        }
    }

    /// "Send when online" needs someone whose presence can be watched: a
    /// private chat with another real user.
    pub(super) fn update_send_option_actions(&self) {
        let options = self
            .chat()
            .map(|chat| {
                let partner_offline_since_known = match chat.chat_type() {
                    model::ChatType::Private(user) => {
                        matches!(user.user_type().0, tdlib::enums::UserType::Regular)
                            && matches!(user.status().0, tdlib::enums::UserStatus::Offline(_))
                    }
                    model::ChatType::Secret(_)
                    | model::ChatType::BasicGroup(_)
                    | model::ChatType::Supergroup(_) => false,
                };
                panel::send_options(&panel::SendOptionsInput {
                    own_chat: chat.is_own_chat(),
                    secret: matches!(chat.chat_type(), model::ChatType::Secret(_)),
                    partner_offline_since_known,
                })
            })
            .unwrap_or_default();
        for (action, option) in [
            ("chat-action-bar.send-scheduled", panel::SendOption::Schedule),
            ("chat-action-bar.set-reminder", panel::SendOption::SetReminder),
            ("chat-action-bar.send-when-online", panel::SendOption::WhenOnline),
            ("chat-action-bar.send-silently", panel::SendOption::WithoutSound),
        ] {
            self.action_set_enabled(action, options.contains(&option));
        }
    }

    // -----------------------------------------------------------------------
    // Attach menu
    // -----------------------------------------------------------------------

    pub(super) fn show_attach_menu(&self) {
        let imp = self.imp();
        let popover = imp.attach_popover.get_or_init(|| {
            let popover = gtk::PopoverMenu::from_model(Some(&*imp.attach_menu));
            popover.set_parent(&*imp.select_file_button);
            popover.set_position(gtk::PositionType::Top);
            popover.set_has_arrow(false);
            popover
        });
        popover.popup();
    }

    /// Enables the attach menu entries the chat accepts.
    pub(super) fn update_attach_actions(&self) {
        let options = self
            .chat()
            .map(|chat| {
                let permissions = effective_permissions(&chat);
                let private_allows_polls = match chat.chat_type() {
                    model::ChatType::Private(user) => {
                        chat.is_own_chat()
                            || matches!(user.user_type().0, tdlib::enums::UserType::Bot(_))
                    }
                    model::ChatType::Secret(_)
                    | model::ChatType::BasicGroup(_)
                    | model::ChatType::Supergroup(_) => false,
                };
                panel::attach_options(&panel::AttachInput {
                    kind: chat_kind(&chat),
                    can_send_photos_or_videos: permissions.can_send_photos
                        || permissions.can_send_videos,
                    can_send_documents: permissions.can_send_documents,
                    can_send_polls: permissions.can_send_polls,
                    can_send_other: permissions.can_send_basic_messages,
                    private_allows_polls,
                })
            })
            .unwrap_or_default();

        for (action, enabled) in [
            ("chat-action-bar.attach-media", options.media),
            ("chat-action-bar.attach-file", options.file),
            ("chat-action-bar.create-poll", options.poll),
            ("chat-action-bar.send-location", options.location),
            ("chat-action-bar.send-contact", options.contact),
            ("chat-action-bar.create-checklist", options.checklist),
        ] {
            self.action_set_enabled(action, enabled);
        }
        self.action_set_enabled(
            "chat-action-bar.attach-menu",
            options != panel::AttachOptions::default(),
        );
    }

    pub(super) async fn select_file(&self, kind: AttachKind) {
        let dialog = gtk::FileDialog::new();
        let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };

        if kind == AttachKind::Media {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(&gettext("Photos and Videos")));
            for mime in MEDIA_MIME_TYPES {
                filter.add_mime_type(mime);
            }
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            dialog.set_filters(Some(&filters));
        }

        if let Ok(files) = dialog.open_multiple_future(Some(&parent)).await {
            let files: Vec<gio::File> = (0..files.n_items())
                .filter_map(|index| files.item(index).and_downcast::<gio::File>())
                .collect();
            self.open_send_media_window(&files, kind == AttachKind::File);
        }
    }

    /// Opens the send-media window for `files` (local files only).
    pub(super) fn open_send_media_window(&self, files: &[gio::File], as_file: bool) {
        // Portal/non-local files have no path, and paths need not be UTF-8.
        let paths: Vec<String> = files
            .iter()
            .filter_map(|file| file.path())
            .filter(|path| path.is_file())
            .filter_map(|path| path.to_str().map(str::to_owned))
            .collect();
        if paths.is_empty() {
            utils::show_toast(self, gettext("Could not open the selected file"));
            return;
        }
        let Some(chat) = self.chat() else {
            return;
        };
        let Some(parent) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };

        // While a media message is being edited, a picked, dropped or pasted
        // file replaces its media (`editMessageMedia`).
        if let ChatActionBarState::Editing(message_id) = self.imp().state.get()
            && let Some(message) = chat.message(message_id)
            && super::super::captioned_media_caption(&message.content().0).is_some()
        {
            let caption = self.imp().message_entry.formatted_text().map(|text| text.0);
            let window = ui::SendMediaWindow::new_for_edit(
                &parent,
                &chat,
                paths.into_iter().next().unwrap(),
                message_id,
                caption,
            );
            window.set_on_saved(clone!(
                #[weak(rename_to = obj)]
                self,
                move || obj.cancel_action()
            ));
            window.present();
            return;
        }

        let topic = utils::ancestor::<_, ui::ChatHistory>(self).and_then(|h| h.send_topic());
        let window = ui::SendMediaWindow::new(
            &parent,
            &chat,
            paths,
            self.imp().state.get().replying(),
            topic,
        );
        window.set_reply_quote(self.imp().reply_quote.borrow().clone());
        window.set_send_as_file(as_file);
        window.present();
    }

    pub(super) fn create_poll(&self, options: compose::poll_dialog::PollDialogOptions) {
        let Some(chat) = self.chat() else {
            return;
        };
        let options = compose::poll_dialog::PollDialogOptions {
            // Non-anonymous polls can't be sent to channels.
            force_anonymous: options.force_anonymous
                || chat_kind(&chat) == panel::ChatKind::Channel,
            ..options
        };
        compose::poll_dialog::present(
            self,
            chat.session_().client_().id(),
            options,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |content| obj.send_content_later(content)
            ),
        );
    }

    pub(super) fn send_location(&self) {
        compose::location_dialog::present(
            self,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |content| obj.send_content_later(content)
            ),
        );
    }

    pub(super) fn create_checklist(&self) {
        compose::checklist_dialog::present(
            self,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |content| obj.send_content_later(content)
            ),
        );
    }

    /// Picks one of the user's contacts and sends it as a contact card.
    pub(super) fn send_contact(&self) {
        let Some(session) = utils::ancestor::<_, ui::Session>(self) else {
            return;
        };
        let parent = self.root().and_downcast::<gtk::Window>();
        let contacts = ui::ContactsWindow::new(parent.as_ref(), session);
        contacts.connect_contact_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, user_id| {
                let Some(chat) = obj.chat() else {
                    return;
                };
                let user = chat.session_().user_or_fetch(user_id);
                obj.send_user_as_contact(&user);
            }
        ));
        contacts.present();
    }

    pub(super) fn send_user_as_contact(&self, user: &model::User) {
        self.send_content_later(tdlib::enums::InputMessageContent::InputMessageContact(
            tdlib::types::InputMessageContact {
                contact: tdlib::types::Contact {
                    phone_number: user.phone_number(),
                    first_name: user.first_name(),
                    last_name: user.last_name(),
                    vcard: String::new(),
                    user_id: user.id(),
                },
            },
        ));
    }

    // -----------------------------------------------------------------------
    // Drag and drop, clipboard files
    // -----------------------------------------------------------------------

    /// Accepts files and text dropped anywhere on the chat. The target lives
    /// on the history view (the whole content area), installed from here once
    /// the bar is inside one.
    pub(super) fn install_drop_target(&self) {
        let imp = self.imp();
        if imp.drop_target_installed.get() {
            return;
        }
        let Some(history) = utils::ancestor::<_, ui::ChatHistory>(self) else {
            return;
        };
        imp.drop_target_installed.set(true);

        let target = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
        target.set_types(&[gdk::FileList::static_type(), String::static_type()]);
        target.connect_drop(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            false,
            move |target, value, _, _| {
                // A drag that started in this window is a message being
                // dragged out (to the sidebar or another app), not an upload.
                if target.current_drop().and_then(|drop| drop.drag()).is_some() {
                    return false;
                }
                if !obj.accepts_input() {
                    return false;
                }
                if let Ok(files) = value.get::<gdk::FileList>() {
                    obj.open_send_media_window(&files.files(), false);
                    true
                } else if let Ok(text) = value.get::<String>() {
                    let entry = &obj.imp().message_entry;
                    entry.insert_at_cursor(&text);
                    entry.grab_focus();
                    true
                } else {
                    false
                }
            }
        ));
        history.add_controller(target);
    }

    /// Pastes files from the clipboard as attachments; returns false when the
    /// clipboard holds none.
    pub(super) async fn paste_files(&self) -> bool {
        let clipboard = self.clipboard();
        if !clipboard
            .formats()
            .contains_type(gdk::FileList::static_type())
        {
            return false;
        }
        match clipboard
            .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
            .await
            .map(|value| value.get::<gdk::FileList>())
        {
            Ok(Ok(files)) => {
                self.open_send_media_window(&files.files(), false);
                true
            }
            other => {
                log::warn!("Could not read files from the clipboard: {other:?}");
                false
            }
        }
    }
}

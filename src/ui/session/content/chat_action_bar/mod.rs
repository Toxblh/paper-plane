use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

mod bot_keyboard;
mod composer_actions;
mod extras;
mod inline_bots;
mod link_preview;
mod panel;
mod recording;
mod sending;
mod state;
pub(crate) mod text_split;

use self::state::ChatActionBarState;
use super::compose;

const PHOTO_MIME_TYPES: &[&str] = &["image/png", "image/jpeg"];

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/chat_action_bar.ui")]
    pub(crate) struct ChatActionBar {
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) chat_action_in_cooldown: Cell<bool>,
        /// Thread ("comments") mode: the composer targets a discussion group
        /// only as the vehicle for commenting on a channel post. Commenting
        /// does not require joining the group, so a `Left` status must not
        /// replace the entry with a "Join" button here.
        pub(super) comments_mode: std::cell::Cell<bool>,
        /// The history's pinned-messages page (its `pinned_view`), followed
        /// to hide the bot-menu button while it is open; looked up once.
        pub(super) pinned_view: glib::WeakRef<gtk::Widget>,
        pub(super) pinned_view_watched: std::cell::Cell<bool>,
        /// True while an open forum topic blocks the composer (closed topic the
        /// user may not write in); set by the history view.
        pub(super) topic_closed: std::cell::Cell<bool>,
        pub(super) state: Cell<ChatActionBarState>,
        pub(super) state_change_generation: Cell<u64>,
        /// The fragment quoted by the reply in progress (`Replying` state
        /// only), set when the reply was started from a text selection.
        pub(super) reply_quote: RefCell<Option<tdlib::types::InputTextQuote>>,
        /// The history is in multi-select mode; see `set_selection_mode`.
        pub(super) selection_mode: Cell<bool>,
        pub(super) link_preview: RefCell<link_preview::LinkPreviewState>,
        pub(super) link_preview_debounce: RefCell<Option<glib::SourceId>>,
        pub(super) link_preview_generation: Cell<u64>,
        pub(super) inline: RefCell<inline_bots::InlineState>,
        pub(super) inline_debounce: RefCell<Option<glib::SourceId>>,
        pub(super) inline_generation: Cell<u64>,
        /// Usernames already probed for being an inline bot (`None`: not one).
        pub(super) inline_bots: RefCell<HashMap<String, Option<i64>>>,
        /// The inline query id each listed result has to be sent with.
        pub(super) inline_result_queries: RefCell<HashMap<String, i64>>,
        pub(super) inline_popup: OnceCell<Rc<compose::inline_results::InlineResultsPopup>>,
        pub(super) bot_keyboard: RefCell<Option<bot_keyboard::BotKeyboard>>,
        pub(super) bot_keyboard_hidden: Cell<bool>,
        pub(super) reply_markup_generation: Cell<u64>,
        pub(super) recording: RefCell<Option<recording::RecordingSession>>,
        pub(super) attach_popover: OnceCell<gtk::PopoverMenu>,
        pub(super) send_options_popover: OnceCell<gtk::PopoverMenu>,
        pub(super) drop_target_installed: Cell<bool>,
        pub(super) sticker_suggestions_debounce: RefCell<Option<glib::SourceId>>,
        pub(super) sticker_suggestions_generation: Cell<u64>,
        /// The identities offered by the "send as" button, as last fetched.
        pub(super) send_as_senders: RefCell<Vec<tdlib::types::ChatMessageSender>>,
        pub(super) send_as_generation: Cell<u64>,
        pub(super) send_as_popover: OnceCell<gtk::Popover>,
        #[template_child]
        pub(super) sticker_suggestions_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) sticker_suggestions_scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) send_as_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) send_as_avatar: TemplateChild<ui::Avatar>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) basic_group_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) supergroup_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) bindings: RefCell<Vec<gtk::ExpressionWatch>>,
        #[template_child]
        pub(super) top_bar_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) top_bar_image: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) top_bar_title_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) top_bar_message_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) message_entry: TemplateChild<ui::MessageEntry>,
        /// The emoji panel is open under the composer (one-pane layout).
        pub(super) picker_panel_open: Cell<bool>,
        #[template_child]
        pub(super) send_message_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) select_file_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) menu_button: TemplateChild<gtk::Button>,
        /// The command list shown by the menu button; rebuilt on every open,
        /// parented to the button once.
        pub(super) menu_popover: OnceCell<gtk::Popover>,
        #[template_child]
        pub(super) restriction_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) bot_start_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) action_bar_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) link_preview_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) link_preview_title_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) link_preview_description_label: TemplateChild<gtk::Inscription>,
        #[template_child]
        pub(super) input_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) scheduled_button: TemplateChild<gtk::Button>,
        /// The one-pane (phone) layout, see `ChatActionBar::set_compact`.
        pub(super) compact: Cell<bool>,
        #[template_child]
        pub(super) keyboard_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) recording_time_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) recording_level: TemplateChild<gtk::LevelBar>,
        #[template_child]
        pub(super) recording_hint_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) record_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) bot_keyboard_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) bot_keyboard_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) attach_menu: TemplateChild<gio::MenuModel>,
        #[template_child]
        pub(super) send_options_menu: TemplateChild<gio::MenuModel>,
        pub(super) resting: crate::utils::render_node::RestingImage,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatActionBar {
        const NAME: &'static str = "PaplChatActionBar";
        type Type = super::ChatActionBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action(
                "chat-action-bar.cancel-action",
                None,
                move |widget, _, _| {
                    widget.cancel_action();
                },
            );
            klass.install_action("chat-action-bar.bot-menu", None, move |widget, _, _| {
                widget.show_bot_menu();
            });
            klass.install_action("chat-action-bar.send-as", None, |widget, _, _| {
                widget.show_send_as_menu();
            });
            klass.install_action("chat-action-bar.attach-menu", None, |widget, _, _| {
                widget.show_attach_menu();
            });
            klass.install_action_async(
                "chat-action-bar.attach-media",
                None,
                |widget, _, _| async move {
                    widget.select_file(sending::AttachKind::Media).await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.attach-file",
                None,
                |widget, _, _| async move {
                    widget.select_file(sending::AttachKind::File).await;
                },
            );
            klass.install_action("chat-action-bar.create-poll", None, |widget, _, _| {
                widget.create_poll(Default::default());
            });
            klass.install_action("chat-action-bar.send-location", None, |widget, _, _| {
                widget.send_location();
            });
            klass.install_action("chat-action-bar.send-contact", None, |widget, _, _| {
                widget.send_contact();
            });
            klass.install_action(
                "chat-action-bar.create-checklist",
                None,
                |widget, _, _| {
                    widget.create_checklist();
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-message",
                None,
                |widget, _, _| async move {
                    if let ChatActionBarState::Editing(_) = widget.imp().state.get() {
                        widget.edit_message().await;
                    } else {
                        widget.send_text_message(None).await;
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-silently",
                None,
                |widget, _, _| async move {
                    widget.send_silently().await;
                },
            );
            klass.install_action_async(
                "chat-action-bar.send-when-online",
                None,
                |widget, _, _| async move {
                    widget.send_when_online().await;
                },
            );
            klass.install_action("chat-action-bar.send-scheduled", None, |widget, _, _| {
                widget.send_scheduled();
            });
            // "Schedule" under the name it has in Saved Messages.
            klass.install_action("chat-action-bar.set-reminder", None, |widget, _, _| {
                widget.send_scheduled();
            });
            klass.install_action("chat-action-bar.show-scheduled", None, |widget, _, _| {
                widget.show_scheduled_messages();
            });
            klass.install_action(
                "chat-action-bar.dismiss-link-preview",
                None,
                |widget, _, _| {
                    widget.dismiss_link_preview();
                },
            );
            klass.install_action(
                "chat-action-bar.link-preview-above",
                None,
                |widget, _, _| {
                    widget.toggle_link_preview_above();
                },
            );
            klass.install_action(
                "chat-action-bar.link-preview-media",
                Some(glib::VariantTy::STRING),
                |widget, _, param| {
                    if let Some(media) = param.and_then(|p| p.str()) {
                        widget.set_link_preview_media(media);
                    }
                },
            );
            klass.install_action(
                "chat-action-bar.cancel-recording",
                None,
                |widget, _, _| {
                    widget.cancel_recording();
                },
            );
            // For the history view: multi-select mode on or off. As an action
            // so the history needs no compile-time knowledge of the bar.
            klass.install_action(
                "chat-action-bar.selection-mode",
                Some(glib::VariantTy::BOOLEAN),
                |widget, _, param| {
                    if let Some(on) = param.and_then(|p| p.get::<bool>()) {
                        widget.set_selection_mode(on);
                    }
                },
            );
            // Reply quoting a fragment: (message id, quoted text, position of
            // the fragment in the message in UTF-16 code units).
            klass.install_action(
                "chat-action-bar.reply-with-quote",
                Some(glib::VariantTy::new("(xsi)").unwrap()),
                |widget, _, param| {
                    if let Some((message_id, text, position)) =
                        param.and_then(|p| p.get::<(i64, String, i32)>())
                    {
                        widget.reply_with_quote_at(message_id, &text, position);
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.join-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    match tdlib::functions::join_chat(chat.id(), chat.session_().client_().id())
                        .await
                    {
                        Ok(_) => {
                            if let Some(sidebar) = utils::ancestor::<_, ui::Sidebar>(&widget) {
                                // Select chat recently joined by the user
                                sidebar.set_selected_chat(Some(&chat));
                            }
                        }
                        Err(e) => {
                            log::warn!("Failed to join chat: {e:?}");
                            utils::show_toast(
                                &widget,
                                gettext_f("Failed to join chat: {error}", &[("error", &e.message)]),
                            );
                        }
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.toggle-mute",
                None,
                |widget, _, _| async move {
                    widget.toggle_mute().await;
                },
            );
            // "Start" and "Restart bot": a stopped bot is unblocked first.
            klass.install_action_async(
                "chat-action-bar.bot-start",
                None,
                |widget, _, _| async move {
                    let Some(chat) = widget.chat() else {
                        return;
                    };
                    let model::ChatType::Private(user) = chat.chat_type() else {
                        return;
                    };
                    if chat.is_blocked() {
                        let sender =
                            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                                user_id: user.id(),
                            });
                        if let Err(e) = tdlib::functions::set_message_sender_block_list(
                            sender,
                            None,
                            chat.session_().client_().id(),
                        )
                        .await
                        {
                            utils::show_toast(&widget, e.message);
                            return;
                        }
                    }
                    crate::ui::session::chat_actions::send_command(&widget, &chat, "/start");
                },
            );
            klass.install_action_async(
                "chat-action-bar.unblock-chat",
                None,
                |widget, _, _| async move {
                    let chat = widget.chat().unwrap();
                    if let model::ChatType::Private(user) = chat.chat_type() {
                        let message_sender =
                            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                                user_id: user.id(),
                            });
                        let result = tdlib::functions::set_message_sender_block_list(
                            message_sender,
                            None,
                            chat.session_().client_().id(),
                        )
                        .await;
                        if let Err(e) = result {
                            log::warn!("Failed to unblock user: {e:?}");
                        }
                    }
                },
            );
            klass.install_action_async(
                "chat-action-bar.delete-chat",
                None,
                |widget, _, _| async move {
                    widget.delete_chat().await;
                },
            )
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatActionBar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.obj().set_chat(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "chat" => self.obj().chat().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            obj.layout_manager()
                .and_then(|l| l.downcast::<gtk::BoxLayout>().ok())
                .unwrap()
                .set_orientation(gtk::Orientation::Vertical);

            self.message_entry.connect_formatted_text_notify(clone!(
                #[weak]
                obj,
                move |message_entry, _| {
                    // Enable the send-message action only when the message entry contains
                    // at least one non-whitespace character
                    let should_enable = message_entry
                        .formatted_text()
                        .map(|f| f.0.text.contains(|c: char| !c.is_whitespace()))
                        .unwrap_or_default();
                    obj.action_set_enabled("chat-action-bar.send-message", should_enable);
                    obj.action_set_enabled("chat-action-bar.send-silently", should_enable);
                    obj.update_send_option_actions_for_text(should_enable);
                    obj.update_send_button();
                    obj.schedule_link_preview();
                    obj.schedule_inline_query();
                    obj.schedule_sticker_suggestions();

                    // Send typing action
                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        async move {
                            obj.send_chat_action(tdlib::enums::ChatAction::Typing).await;
                        }
                    ));
                }
            ));

            self.message_entry.connect_paste_clipboard(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.handle_paste_action();
                }
            ));

            self.message_entry.connect_emoji_button_press(clone!(
                #[weak]
                obj,
                move |_, _| {
                    if let Some(session) = utils::ancestor::<_, ui::Session>(&obj) {
                        session.toggle_content_picker_sidebar();
                    }
                }
            ));
            // The panel stands where the keyboard would be: the entry taking
            // the focus (a tap on it, mostly) closes it.
            let focus = gtk::EventControllerFocus::new();
            focus.connect_enter(clone!(
                #[weak]
                obj,
                move |_| {
                    if obj.imp().picker_panel_open.get()
                        && let Some(session) = utils::ancestor::<_, ui::Session>(&obj)
                    {
                        session.close_picker_panel();
                    }
                }
            ));
            self.message_entry.add_controller(focus);
            self.message_entry.connect_emoji_button_hover(clone!(
                #[weak]
                obj,
                move |_, button| {
                    if let Some(session) = utils::ancestor::<_, ui::Session>(&obj) {
                        session.show_content_picker_popup(&button);
                    }
                }
            ));
            self.message_entry.connect_emoji_button_leave(clone!(
                #[weak]
                obj,
                move |_| {
                    if let Some(session) = utils::ancestor::<_, ui::Session>(&obj) {
                        session.schedule_content_picker_close();
                    }
                }
            ));

            // The message entry is always empty at this point, so disable the
            // send-message action
            obj.action_set_enabled("chat-action-bar.send-message", false);

            self.message_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("chat-action-bar.send-message", None)
                        .unwrap()
                }
            ));

            self.message_entry.connect_edit_last_message(clone!(
                #[weak]
                obj,
                move |_| {
                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        async move {
                            obj.edit_last_message().await;
                        }
                    ));
                }
            ));

            obj.setup_send_options();
            obj.setup_recording();
            obj.setup_bot_keyboard();
            obj.update_send_button();
            obj.update_attach_actions();
            obj.update_send_option_actions_for_text(false);

            // The drop target sits on the history view, which only exists
            // once the bar is in the tree.
            obj.connect_realize(|obj| obj.install_drop_target());

            obj.create_signal_groups();
        }

        fn dispose(&self) {
            if let Some(session) = self.recording.take() {
                session.discard();
            }
            for source in [
                self.link_preview_debounce.take(),
                self.inline_debounce.take(),
                self.sticker_suggestions_debounce.take(),
            ]
            .into_iter()
            .flatten()
            {
                source.remove();
            }
            if let Some(popover) = self.menu_popover.get() {
                popover.unparent();
            }
            if let Some(popover) = self.attach_popover.get() {
                popover.unparent();
            }
            if let Some(popover) = self.send_options_popover.get() {
                popover.unparent();
            }
            if let Some(popover) = self.send_as_popover.get() {
                popover.unparent();
            }
            if let Some(popup) = self.inline_popup.get() {
                popup.unparent();
            }
            self.top_bar_revealer.unparent();
            self.link_preview_revealer.unparent();
            self.action_bar_stack.unparent();
        }
    }

    impl WidgetImpl for ChatActionBar {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            // The bar lies over the history and is drawn again in every
            // frame of a scroll. Longer than a cursor blinks, so the bar
            // that is typed in stays as it is.
            self.resting.snapshot(&*self.obj(), snapshot, 700, false, |snapshot| self.parent_snapshot(snapshot));
        }

        fn unmap(&self) {
            self.resting.forget();
            self.parent_unmap();
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatActionBar(ObjectSubclass<imp::ChatActionBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatActionBar {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatActionBar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("notification-settings"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        // A bot's bar turns from "Start" into the entry with the first message.
        chat_signal_group.connect_notify_local(
            Some("last-message"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("block-list"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("permissions"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                    obj.update_attach_actions();
                    obj.update_send_button();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("reply-markup-message-id"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_markup();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("has-scheduled-messages"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_scheduled_button();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("bot-commands"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_menu_button_visibility();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("message-sender-id"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_send_as();
                }
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("bot-menu-button"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_menu_button_visibility();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();

        let basic_group_signal_group = glib::SignalGroup::new::<model::BasicGroup>();
        basic_group_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                    obj.update_attach_actions();
                    obj.update_send_button();
                }
            ),
        );
        imp.basic_group_signal_group
            .set(basic_group_signal_group)
            .unwrap();

        let supergroup_signal_group = glib::SignalGroup::new::<model::Supergroup>();
        supergroup_signal_group.connect_notify_local(
            Some("status"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_stack_page();
                    obj.update_attach_actions();
                    obj.update_send_button();
                }
            ),
        );
        imp.supergroup_signal_group
            .set(supergroup_signal_group)
            .unwrap();
    }

    pub(crate) fn insert_emoji(&self, emoji: &str) {
        self.imp().message_entry.insert_at_cursor(emoji);
        self.focus_after_insertion();
    }

    pub(crate) fn insert_custom_emoji(&self, emoji: &str, custom_emoji_id: i64) {
        self.imp()
            .message_entry
            .insert_custom_emoji(emoji, custom_emoji_id);
        self.focus_after_insertion();
    }

    /// The entry takes the focus back after an insertion from the picker,
    /// except from the panel under the composer: focusing the entry there
    /// would close the panel and bring the on-screen keyboard up.
    fn focus_after_insertion(&self) {
        if !self.imp().picker_panel_open.get() {
            self.imp().message_entry.grab_focus();
        }
    }

    /// Tells the composer that the emoji panel is open under it: the emoji
    /// button then leads back to the keyboard.
    pub(crate) fn set_picker_panel_open(&self, open: bool) {
        let imp = self.imp();
        imp.picker_panel_open.set(open);
        imp.message_entry.set_emoji_button_shows_keyboard(open);
    }

    pub(crate) fn focus_message_entry(&self) {
        self.imp().message_entry.grab_focus();
    }

    pub(crate) fn message_entry_backspace(&self) {
        self.imp().message_entry.backspace();
    }

    async fn delete_chat(&self) {
        let Some(chat) = self.chat() else {
            return;
        };

        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Delete chat?"),
            &gettext("This will permanently delete the chat for you."),
            ("cancel", &gettext("_Cancel")),
            ("delete", &gettext("_Delete")),
        );
        dialog.set_close_response("cancel");

        if dialog.choose_future(Some(self)).await != "delete" {
            return;
        }

        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        if let Err(e) = tdlib::functions::delete_chat(chat_id, client_id).await {
            log::warn!("Failed to delete chat: {e:?}");
        }
    }

    async fn edit_message(&self) {
        if let Some(chat) = self.chat()
            && let ChatActionBarState::Editing(message_id) = self.imp().state.get()
        {
            let client_id = chat.session_().client_().id();
            let chat_id = chat.id();

            let is_caption = chat.message(message_id).is_some_and(|message| {
                super::captioned_media_caption(&message.content().0).is_some()
            });

            // An edit cannot be split into several messages: over the limit
            // it is refused here, with the overflow, instead of by the server.
            let limit = if is_caption {
                self.caption_length_max()
            } else {
                self.text_length_max()
            };
            let typed = self
                .imp()
                .message_entry
                .formatted_text()
                .map(|text| text.0.text)
                .unwrap_or_default();
            let left = text_split::remaining(&typed, limit);
            if left < 0 {
                utils::show_toast(
                    self,
                    gettext_f(
                        "The text is {count} characters too long",
                        &[("count", &(-left).to_string())],
                    ),
                );
                return;
            }

            let result = if is_caption {
                let caption = self.imp().message_entry.as_markdown().await;
                tdlib::functions::edit_message_caption(
                    chat_id, message_id, caption, false, client_id,
                )
                .await
            } else if let Some(message) = self.compose_text_message().await {
                tdlib::functions::edit_message_text(chat_id, message_id, message, client_id).await
            } else {
                // Telegram rejects empty edits; keep the edit state so the user can
                // fix it, and tell them why nothing happened.
                utils::show_toast(self, gettext("A message can't be empty"));
                return;
            };

            if let Err(e) = result {
                log::warn!("Error editing a message: {e:?}");
            }

            self.cancel_action();
        }
    }

    fn is_chat_muted(&self) -> bool {
        let chat = self.chat().unwrap();
        let notifications = chat.notification_settings().0;
        if notifications.use_default_mute_for {
            chat.session_()
                .channel_chats_notification_settings()
                .0
                .mute_for
                != 0
        } else {
            notifications.mute_for != 0
        }
    }

    async fn toggle_mute(&self) {
        let chat = self.chat().unwrap();
        let mut notifications = chat.clone().notification_settings().0;
        let default = chat.session_().channel_chats_notification_settings().0;
        if default.mute_for == notifications.mute_for {
            notifications.use_default_mute_for = false;
            if notifications.mute_for == 0 {
                let now = glib::DateTime::now_utc().unwrap().to_unix() as i32;
                notifications.mute_for = i32::MAX - now
            } else {
                notifications.mute_for = 0
            }
        } else {
            notifications.use_default_mute_for = true;
        }

        let result = tdlib::functions::set_chat_notification_settings(
            chat.id(),
            notifications.clone(),
            chat.session_().client_().id(),
        )
        .await;
        if let Err(e) = result {
            log::warn!("Failed to unmute/mute chat: {e:?}");
        }
    }

    pub(crate) fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.upgrade()
    }

    /// The menu button appears exactly when there is something to put in it:
    /// cached commands, or a bot menu button with a URL to open.
    fn update_menu_button_visibility(&self) {
        let imp = self.imp();
        // Not in a comment thread: the commands belong to the chat, and the
        // button would only take width from the entry there.
        // Nor on the pinned-messages page, for the same reason.
        let visible = !imp.comments_mode.get()
            && !self.pinned_page_open()
            && self.chat().is_some_and(|chat| {
                !chat.bot_commands().0.is_empty()
                    || chat
                        .bot_menu_button()
                        .is_some_and(|button| !button.0.url.is_empty())
            });
        imp.menu_button.set_visible(visible);
    }

    /// Whether the history shows its pinned-messages page. The page is a
    /// template child of the history (`pinned_view`); it is found once and
    /// its visibility followed from then on.
    fn pinned_page_open(&self) -> bool {
        let imp = self.imp();
        if !imp.pinned_view_watched.get()
            && let Some(history) = utils::ancestor::<_, ui::ChatHistory>(self)
        {
            imp.pinned_view_watched.set(true);
            let mut found = None;
            utils::for_each_descendant::<_, gtk::Box>(&history, &mut |candidate| {
                if found.is_none() && candidate.buildable_id().as_deref() == Some("pinned_view") {
                    found = Some(candidate.clone());
                }
            });
            if let Some(view) = found {
                view.connect_visible_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.update_menu_button_visibility()
                ));
                imp.pinned_view.set(Some(view.upcast_ref::<gtk::Widget>()));
            }
        }
        imp.pinned_view
            .upgrade()
            .is_some_and(|view| view.is_visible())
    }

    /// Opens the bot menu: the configured Web App URL when the bot sets one,
    /// otherwise a popover of the chat's commands. Picking a command inserts
    /// it into the composer (the same path as '/'-completion).
    fn show_bot_menu(&self) {
        let Some(chat) = self.chat() else {
            return;
        };

        if let Some(button) = chat.bot_menu_button()
            && !button.0.url.is_empty()
        {
            gtk::UriLauncher::new(&button.0.url).launch(
                gtk::Window::NONE,
                gio::Cancellable::NONE,
                |_| {},
            );
            return;
        }

        let commands = chat.bot_commands().0;
        if commands.is_empty() {
            return;
        }

        let imp = self.imp();
        let popover = imp.menu_popover.get_or_init(|| {
            let popover = gtk::Popover::builder().has_arrow(false).build();
            popover.set_parent(&*imp.menu_button);
            popover
        });

        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .max_content_height(320)
            .child(&list)
            .build();
        for command in commands {
            let row = gtk::Button::builder()
                .css_classes(["flat", "menu-cmd-row"])
                .halign(gtk::Align::Fill)
                .build();
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(8)
                .build();
            let name = gtk::Label::builder()
                .label(format!("/{}", command.command))
                .css_classes(["caption-heading"])
                .xalign(0.0)
                .build();
            content.append(&name);
            if !command.description.is_empty() {
                let description = gtk::Label::builder()
                    .label(&command.description)
                    .css_classes(["dim-label"])
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .hexpand(true)
                    .build();
                content.append(&description);
            }
            row.set_child(Some(&content));
            // Weak captures: the popover owns the row, so strong entry or
            // popover references in this closure would retain the composer
            // after the bar is disposed (AGENTS.md).
            let entry = imp.message_entry.get().clone();
            row.connect_clicked(clone!(
                #[weak]
                entry,
                #[weak]
                popover,
                move |_| {
                    entry.insert_command(&command.command);
                    popover.popdown();
                }
            ));
            list.append(&row);
        }
        popover.set_child(Some(&scroller));
        popover.popup();
    }

    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        if self.chat().as_ref() == chat {
            return;
        }

        let imp = self.imp();
        imp.state_change_generation
            .set(imp.state_change_generation.get().wrapping_add(1));

        // Persist the OUTGOING chat's in-progress draft. Capture its chat, reply state, and
        // composed text now; the save runs deferred, after imp.chat and the composer have
        // already been swapped to the new chat, so reading them then would save the wrong chat.
        // A recording, a link preview and inline results belong to the chat
        // they were started in.
        self.cancel_recording();
        self.close_inline_results();
        self.reset_link_preview();

        if let Some(outgoing_chat) = self.chat() {
            let reply_to_message_id = if let ChatActionBarState::Replying(id) = imp.state.get() {
                id
            } else {
                0
            };
            let reply_quote = imp.reply_quote.borrow().clone();
            // When the switch leaves a topic window, the chat history hands the
            // topic over before clearing it; plain switches save at chat level.
            let topic = utils::ancestor::<_, ui::ChatHistory>(self)
                .and_then(|history| history.take_outgoing_topic());
            let formatted_text = imp.message_entry.formatted_text();
            utils::spawn(async move {
                Self::save_draft_for(
                    outgoing_chat,
                    reply_to_message_id,
                    reply_quote,
                    formatted_text,
                    topic,
                )
                .await;
            });
        }

        let mut bindings = imp.bindings.borrow_mut();
        while let Some(binding) = bindings.pop() {
            binding.unwatch();
        }

        if let Some(chat) = chat {
            if let Some(draft_message) = chat.draft_message() {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }

            imp.chat_action_in_cooldown.set(false);

            // Handle restriction_label caption
            let restriction_label_binding = expressions::restriction_expression(chat).bind(
                &*imp.restriction_label,
                "label",
                Some(chat),
            );

            bindings.push(restriction_label_binding);
        }

        imp.chat.set(chat);

        self.update_stack_page();
        self.update_signal_groups();

        // Refresh the bot commands behind the menu button and '/'-completion;
        // TDLib caches the full-info responses, so this is cheap per switch.
        if let Some(chat) = chat {
            chat.fetch_bot_commands();
        }
        self.update_menu_button_visibility();
        self.imp()
            .menu_popover
            .get()
            .inspect(|popover| popover.popdown());

        self.update_attach_actions();
        let has_text = self
            .imp()
            .message_entry
            .formatted_text()
            .is_some_and(|text| text.0.text.contains(|c: char| !c.is_whitespace()));
        self.update_send_option_actions_for_text(has_text);
        self.update_send_button();
        self.update_scheduled_button();
        self.update_reply_markup();
        self.hide_sticker_suggestions();
        self.imp()
            .send_as_popover
            .get()
            .inspect(|popover| popover.popdown());
        self.update_send_as();

        self.notify("chat");
    }

    /// Marks the composer as writing comments into a channel thread (see
    /// `imp::comments_mode`). Called by the history view on entering and
    /// leaving thread mode.
    pub(crate) fn set_comments_mode(&self, on: bool) {
        if self.imp().comments_mode.get() == on {
            return;
        }
        self.imp().comments_mode.set(on);
        self.update_stack_page();
        self.update_menu_button_visibility();
    }

    /// Shows the "This topic is closed" notice in place of the composer. Called
    /// by the history view when opening a topic the user may not write in, and
    /// with `false` on leaving the topic window.
    pub(crate) fn set_topic_closed(&self, on: bool) {
        if self.imp().topic_closed.get() == on {
            return;
        }
        self.imp().topic_closed.set(on);
        self.update_stack_page();
    }

    /// Starts a reply to the message `id`. If part of that message's text is
    /// selected in the history, the reply quotes the selected fragment.
    pub(crate) fn reply_to_message_id(&self, id: MessageId) {
        let quote = self.selected_quote(id);
        self.reply_with_quote(id, quote);
    }

    /// Starts a reply to `id` quoting `quote` (`None` for a plain reply).
    pub(crate) fn reply_with_quote(
        &self,
        id: MessageId,
        quote: Option<tdlib::types::InputTextQuote>,
    ) {
        self.set_state(ChatActionBarState::Replying(id));
        self.imp().reply_quote.replace(quote);
        self.update_top_bar();
        // Focus the composer so the user can start typing the reply immediately.
        self.imp().message_entry.grab_focus();
    }

    /// `chat-action-bar.reply-with-quote`: the caller knows the fragment and
    /// where it starts; the entities to keep are taken from the message.
    fn reply_with_quote_at(&self, id: MessageId, text: &str, position: i32) {
        let quote = self.message_text(id).and_then(|message_text| {
            let hint = utils::compose::char_index_of_utf16(&message_text.text, position);
            utils::compose::quote_from_selection(&message_text, text, hint)
        });
        self.reply_with_quote(id, quote);
    }

    /// The text or caption of the message `id` of the current chat.
    fn message_text(&self, id: MessageId) -> Option<tdlib::types::FormattedText> {
        let message = self.chat()?.message(id)?;
        match message.content().0 {
            tdlib::enums::MessageContent::MessageText(data) => Some(data.text),
            other => super::captioned_media_caption(&other).cloned(),
        }
    }

    /// The fragment of message `id` that is selected in its bubble, as a
    /// quote. Looks for a label with a selection inside the row of that
    /// message, so the row itself needs no knowledge of quoting.
    fn selected_quote(&self, id: MessageId) -> Option<tdlib::types::InputTextQuote> {
        let message_text = self.message_text(id)?;
        let history = utils::ancestor::<_, ui::ChatHistory>(self)?;

        let mut quote = None;
        utils::for_each_descendant::<_, gtk::Label>(&history, &mut |label| {
            if quote.is_some() {
                return;
            }
            let Some((start, end)) = label.selection_bounds().filter(|(start, end)| start < end)
            else {
                return;
            };
            let in_row_of_message = utils::ancestor::<_, ui::MessageRow>(label)
                .and_then(|row| row.message().downcast::<model::Message>().ok())
                .is_some_and(|message| message.id() == id);
            if !in_row_of_message {
                return;
            }
            let selected: String = label
                .text()
                .chars()
                .skip(start as usize)
                .take((end - start) as usize)
                .collect();
            quote = utils::compose::quote_from_selection(&message_text, &selected, start as usize);
        });
        quote
    }

    /// Tells the composer the history entered or left multi-select mode, in
    /// which the history's own selection bar replaces it.
    fn set_selection_mode(&self, on: bool) {
        if self.imp().selection_mode.replace(on) != on {
            self.update_stack_page();
        }
    }

    /// Whether the entry is what the bar currently shows, so text and files
    /// can be put into it.
    pub(super) fn accepts_input(&self) -> bool {
        self.is_visible()
            && self.imp().action_bar_stack.visible_child_name().as_deref() == Some("entry")
            && !self.is_recording()
    }

    fn update_scheduled_button(&self) {
        let visible = self
            .chat()
            .is_some_and(|chat| chat.has_scheduled_messages());
        // On the one-pane layout the button left the entry about 160 px; the
        // chat header menu has "Scheduled Messages" there.
        self.imp()
            .scheduled_button
            .set_visible(visible && !self.imp().compact.get());
    }

    /// Tells the bar that the window shows one pane (a phone).
    pub(crate) fn set_compact(&self, compact: bool) {
        if self.imp().compact.replace(compact) != compact {
            self.update_scheduled_button();
        }
    }

    /// The text-dependent send options follow the send action; "send when
    /// online" additionally depends on the chat.
    fn update_send_option_actions_for_text(&self, has_text: bool) {
        self.update_send_option_actions();
        if !has_text {
            for action in [
                "chat-action-bar.send-silently",
                "chat-action-bar.send-scheduled",
                "chat-action-bar.set-reminder",
                "chat-action-bar.send-when-online",
            ] {
                self.action_set_enabled(action, false);
            }
        }
    }

    /// Up arrow in an empty entry: edit the last message the user sent here.
    async fn edit_last_message(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        if self.imp().state.get() != ChatActionBarState::Composing || !self.accepts_input() {
            return;
        }
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();

        let mut candidates: Vec<MessageId> = chat
            .last_message()
            .filter(|message| message.is_outgoing())
            .map(|message| message.id())
            .into_iter()
            .collect();

        // Not the newest message: ask TDLib for the user's recent ones. Secret
        // chats can't be searched by sender.
        if candidates.is_empty() && !matches!(chat.chat_type(), model::ChatType::Secret(_)) {
            let topic = utils::ancestor::<_, ui::ChatHistory>(self).and_then(|h| h.send_topic());
            let me = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: session.me_().id(),
            });
            if let Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) =
                tdlib::functions::search_chat_messages(
                    chat_id,
                    topic,
                    String::new(),
                    Some(me),
                    0,
                    0,
                    10,
                    None,
                    client_id,
                )
                .await
            {
                for message in found.messages {
                    candidates.push(message.id);
                    // The edit state loads the text from the chat's cache.
                    chat.upsert_message(message);
                }
            }
        }

        for id in candidates {
            if self.message_text(id).is_none() {
                continue;
            }
            let editable = matches!(
                tdlib::functions::get_message_properties(chat_id, id, client_id).await,
                Ok(tdlib::enums::MessageProperties::MessageProperties(properties))
                    if properties.can_be_edited
            );
            // The user may have typed or switched chats while this was resolving.
            if self.chat().as_ref() != Some(&chat)
                || self.imp().state.get() != ChatActionBarState::Composing
                || !self.imp().message_entry.is_empty()
            {
                return;
            }
            if editable {
                self.edit_message_id(id);
                return;
            }
        }
    }

    pub(crate) fn edit_message_id(&self, id: MessageId) {
        self.set_state(ChatActionBarState::Editing(id));
        self.imp().message_entry.grab_focus();
    }

    /// Gathers the state the panel decision depends on.
    fn panel_input(&self, chat: &model::Chat) -> panel::PanelInput {
        use tdlib::enums::ChatMemberStatus;

        let imp = self.imp();
        let membership = |status: ChatMemberStatus| match status {
            ChatMemberStatus::Creator(_) | ChatMemberStatus::Administrator(_) => {
                panel::Membership::Admin
            }
            ChatMemberStatus::Member(_) => panel::Membership::Member,
            ChatMemberStatus::Restricted(data) => panel::Membership::Restricted {
                can_send_basic_messages: data.permissions.can_send_basic_messages,
            },
            ChatMemberStatus::Left => panel::Membership::Left,
            ChatMemberStatus::Banned(_) => panel::Membership::Banned,
        };
        let (membership, peer_gone) = match chat.chat_type() {
            model::ChatType::Private(user) => (
                panel::Membership::Member,
                matches!(user.user_type().0, tdlib::enums::UserType::Deleted),
            ),
            model::ChatType::Secret(secret) => (
                panel::Membership::Member,
                matches!(secret.state(), model::SecretChatState::Closed),
            ),
            model::ChatType::Supergroup(data) => (membership(data.status().0), false),
            model::ChatType::BasicGroup(data) => (membership(data.status().0), false),
        };

        panel::PanelInput {
            kind: sending::chat_kind(chat),
            membership,
            can_send_basic_messages: chat.permissions().0.can_send_basic_messages,
            peer_gone,
            is_blocked: chat.is_blocked(),
            is_bot: matches!(
                chat.chat_type(),
                model::ChatType::Private(user)
                    if matches!(user.user_type().0, tdlib::enums::UserType::Bot(_))
            ),
            history_empty: chat.last_message().is_none(),
            topic_closed: imp.topic_closed.get(),
            comments_mode: imp.comments_mode.get(),
            editing: matches!(imp.state.get(), ChatActionBarState::Editing(_)),
            recording: self.is_recording(),
            has_bot_keyboard: imp.bot_keyboard.borrow().is_some(),
            bot_keyboard_hidden: imp.bot_keyboard_hidden.get(),
            selection_mode: imp.selection_mode.get(),
        }
    }

    /// Applies the panel decision (`panel::panels`) to the widgets.
    pub(super) fn update_stack_page(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let imp = self.imp();
        let panels = panel::panels(&self.panel_input(&chat));

        match panels.main.stack_page() {
            Some(page) => {
                imp.action_bar_stack.set_visible_child_name(page);
                self.set_visible(true);
            }
            None => self.set_visible(false),
        }

        match panels.main {
            panel::PanelKind::BotStart => imp.bot_start_button.set_label(&gettext("Start")),
            panel::PanelKind::BotRestart => {
                imp.bot_start_button.set_label(&gettext("Restart bot"))
            }
            _ => {}
        }

        if panels.main == panel::PanelKind::Mute {
            if self.is_chat_muted() {
                imp.mute_button.set_label(&gettext("Unmute"));
            } else {
                imp.mute_button.set_label(&gettext("Mute"));
            }
        }

        imp.input_stack
            .set_visible_child_name(if panels.main == panel::PanelKind::Recording {
                "recording"
            } else {
                "text"
            });

        // Hide the toggle before syncing it: its handler ignores changes made
        // while it is not offered, so an edit or a recording does not record
        // "the user collapsed the keyboard".
        imp.keyboard_button.set_visible(panels.keyboard_toggle);
        if panels.keyboard_toggle && imp.keyboard_button.is_active() != panels.bot_keyboard {
            imp.keyboard_button.set_active(panels.bot_keyboard);
        }
        imp.bot_keyboard_revealer
            .set_reveal_child(panels.bot_keyboard);
    }

    fn update_signal_groups(&self) {
        let imp = self.imp();

        let chat = self.chat();
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(chat.as_ref());

        let basic_group = chat
            .as_ref()
            .and_then(|c| c.chat_type().basic_group().cloned());
        imp.basic_group_signal_group
            .get()
            .unwrap()
            .set_target(basic_group.as_ref());

        let supergroup = chat.and_then(|c| c.chat_type().supergroup().cloned());
        imp.supergroup_signal_group
            .get()
            .unwrap()
            .set_target(supergroup.as_ref());
    }
}

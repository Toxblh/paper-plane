//! The chat header's menu: built for the current chat from
//! `chat_menu_items::header_groups`, so each kind of chat and each role gets
//! the entries Telegram for Android shows, in its order.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatHistory;
use super::chat_bars::BarAction;
use crate::model;
use crate::ui::session::chat_actions;
use crate::ui::session::chat_menu_items::ChatKind;
use crate::ui::session::chat_menu_items::ContactBar;
use crate::ui::session::chat_menu_items::HeaderFacts;
use crate::ui::session::chat_menu_items::HeaderItem;
use crate::ui::session::chat_menu_items::MuteItem;
use crate::ui::session::chat_menu_items::contact_entry;
use crate::ui::session::chat_menu_items::header_groups;
use crate::ui::session::chat_menu_items::header_item_is_destructive;
use crate::ui::session::chat_menu_items::mute_items;
use crate::ui::session::profile;

/// Telegram's service notifications account.
const SERVICE_USER_ID: i64 = 777000;

/// Whether a member of this status may start a video chat
/// (`can_manage_video_chats`).
fn can_manage_video_chats(status: &tdlib::enums::ChatMemberStatus) -> bool {
    use tdlib::enums::ChatMemberStatus::*;

    match status {
        Creator(data) => data.is_member,
        Administrator(data) => data.rights.can_manage_video_chats,
        Member(_) | Restricted(_) | Left | Banned(_) => false,
    }
}

/// The label and the action of a header menu entry.
fn item_spec(item: HeaderItem) -> (String, &'static str) {
    use HeaderItem::*;

    match item {
        ViewAsChats => (gettext("View as Chats"), "session.show-saved-topics"),
        Mute => (gettext("Mute"), "chat-history.mute"),
        Unmute => (gettext("Unmute"), "chat-history.unmute"),
        Call => (gettext("Call"), "chat-history.call"),
        VideoCall => (gettext("Video Call"), "chat-history.video-call"),
        Search => (gettext("Search"), "chat-history.search"),
        BoostChannel => (gettext("Boost Channel"), "chat-history.show-boosts"),
        BoostGroup => (gettext("Boost Group"), "chat-history.show-boosts"),
        Report | ReportBot => (gettext("Report"), "chat-history.report"),
        AddToContacts => (gettext("Add to contacts"), "chat-history.add-contact"),
        ShareMyContact => (gettext("Share my contact"), "chat-history.share-contact"),
        SetSelfDestructTimer => (
            gettext("Set self-destruct timer"),
            "chat-history.set-self-destruct-timer",
        ),
        ViewAsTopics => (gettext("View as topics"), "chat-history.view-as-topics"),
        ClearHistory => (gettext("Clear history"), "chat-history.clear-history"),
        LeaveGroup => (gettext("Leave Group"), "chat-history.leave"),
        LeaveChannel => (gettext("Leave channel"), "chat-history.leave"),
        DeleteAndLeaveGroup => (gettext("Delete and leave group"), "chat-history.leave"),
        BotSettings => (gettext("Settings"), "chat-history.bot-settings"),
        BotHelp => (gettext("Help"), "chat-history.bot-help"),
        DeleteAndBlock => (gettext("Delete and Block"), "chat-history.delete-and-block"),
        DeleteChat => (gettext("Delete Chat"), "chat-history.delete-chat"),
        StartVideoChat => (gettext("Start Video Chat"), "chat-history.start-video-chat"),
        ScheduledMessages => (gettext("Scheduled Messages"), "chat-history.show-scheduled"),
        ShowPinnedPanel => (gettext("Show Pinned Panel"), "chat-history.show-pinned"),
        EncryptionKey => (gettext("Encryption Key"), "chat-history.show-encryption-key"),
        CloseSecretChat => (gettext("Close Secret Chat"), "chat-history.close-secret-chat"),
    }
}

/// The choices behind "Mute": a label, an action and its target.
fn mute_item_spec(item: MuteItem) -> (String, &'static str, Option<&'static str>) {
    match item {
        MuteItem::DisableSound => (gettext("Disable sound"), "chat-history.sound-off", None),
        MuteItem::EnableSound => (gettext("Enable sound"), "chat-history.sound-on", None),
        MuteItem::ForOneHour => (
            gettext("Mute for 1 hour"),
            "chat-history.mute-for",
            Some("3600"),
        ),
        MuteItem::ForPeriod => (gettext("Mute for…"), "chat-history.mute-period", None),
        MuteItem::Forever => (
            gettext("Mute forever"),
            "chat-history.mute-for",
            Some("forever"),
        ),
    }
}

pub(super) fn install_actions(klass: &mut <super::imp::ChatHistory as ObjectSubclass>::Class) {
    klass.install_action(
        "chat-history.mute-for",
        Some(glib::VariantTy::STRING),
        |widget, _, target| {
            let seconds = match target.and_then(|target| target.str().map(str::to_owned)) {
                Some(target) if target == "forever" => chat_actions::MUTE_FOREVER,
                Some(target) => target.parse().unwrap_or(0),
                None => 0,
            };
            if let Some(chat) = widget.chat().filter(|_| seconds > 0) {
                chat_actions::mute(widget, &chat, seconds);
            }
        },
    );
    klass.install_action("chat-history.unmute", None, |widget, _, _| {
        if let Some(chat) = widget.chat() {
            chat_actions::mute(widget, &chat, 0);
        }
    });
    klass.install_action_async(
        "chat-history.mute-period",
        None,
        |widget, _, _| async move {
            if let Some(chat) = widget.chat() {
                chat_actions::mute_for_period(&widget, &chat).await;
            }
        },
    );
    for (name, enabled) in [
        ("chat-history.sound-on", true),
        ("chat-history.sound-off", false),
    ] {
        klass.install_action(name, None, move |widget, _, _| {
            if let Some(chat) = widget.chat() {
                chat_actions::set_sound_enabled(widget, &chat, enabled);
            }
        });
    }
    klass.install_action("chat-history.report", None, |widget, _, _| {
        widget.report_chat();
    });
    for (name, action) in [
        ("chat-history.add-contact", BarAction::AddContact),
        ("chat-history.share-contact", BarAction::SharePhoneNumber),
    ] {
        klass.install_action_async(name, None, move |widget, _, _| async move {
            if let Some(chat) = widget.chat() {
                widget.run_bar_action(&chat, action).await;
            }
        });
    }
    klass.install_action_async(
        "chat-history.clear-history",
        None,
        |widget, _, _| async move {
            if let Some(chat) = widget.chat() {
                chat_actions::delete_history(&widget, &chat, false).await;
            }
        },
    );
    klass.install_action_async(
        "chat-history.delete-chat",
        None,
        |widget, _, _| async move {
            if let Some(chat) = widget.chat() {
                chat_actions::delete_history(&widget, &chat, true).await;
            }
        },
    );
    klass.install_action_async("chat-history.leave", None, |widget, _, _| async move {
        if let Some(chat) = widget.chat() {
            chat_actions::leave_chat(&widget, &chat).await;
        }
    });
    klass.install_action_async(
        "chat-history.delete-and-block",
        None,
        |widget, _, _| async move {
            if let Some(chat) = widget.chat() {
                chat_actions::delete_and_block(&widget, &chat).await;
            }
        },
    );
    for (name, command) in [
        ("chat-history.bot-settings", "/settings"),
        ("chat-history.bot-help", "/help"),
    ] {
        klass.install_action(name, None, move |widget, _, _| {
            if let Some(chat) = widget.chat() {
                chat_actions::send_command(widget, &chat, command);
            }
        });
    }
}

impl ChatHistory {
    /// Everything the header menu of `chat` depends on.
    fn header_facts(&self, chat: &model::Chat) -> HeaderFacts {
        let kind = chat_actions::kind(chat);
        let session = chat.session_();
        let mut facts = HeaderFacts {
            kind,
            role: chat_actions::role(chat),
            muted: chat.is_muted(),
            is_public: chat_actions::is_public(chat),
            is_forum: chat.is_forum(),
            forum_as_chat: chat.is_forum() && !chat.view_as_topics(),
            is_premium: session.me_().is_premium(),
            is_replies: chat.is_replies_chat(),
            has_scheduled: chat.has_scheduled_messages(),
            pinned_hidden: self.imp().hidden_pinned_chats.borrow().contains(&chat.id()),
            ..Default::default()
        };
        // The topics dialog loads its list itself and says so when there
        // are none.
        facts.has_saved_topics = kind == ChatKind::SavedMessages;

        match chat.chat_type() {
            model::ChatType::Private(user) => {
                self.fill_user_facts(&mut facts, chat, &user);
            }
            model::ChatType::Secret(secret) => {
                let state = secret.state();
                facts.secret_open = state != model::SecretChatState::Closed;
                facts.secret_ready = state == model::SecretChatState::Ready;
                self.fill_user_facts(&mut facts, chat, &secret.user_());
            }
            model::ChatType::BasicGroup(group) => {
                facts.can_start_video_chat = can_manage_video_chats(&group.status().0);
            }
            model::ChatType::Supergroup(group) => {
                facts.can_start_video_chat = can_manage_video_chats(&group.status().0);
            }
        }
        facts
    }

    fn fill_user_facts(&self, facts: &mut HeaderFacts, chat: &model::Chat, user: &model::User) {
        use tdlib::enums::ChatActionBar as Bar;

        if facts.kind == ChatKind::SavedMessages {
            return;
        }
        if let Some(info) = user.full_info() {
            facts.can_call = info.0.can_be_called;
            facts.can_video_call = info.0.supports_video_calls;
        }
        facts.is_support = user.is_support();
        let bar = match chat.action_bar().map(|bar| bar.0) {
            Some(Bar::AddContact | Bar::ReportAddBlock(_)) => ContactBar::AddContact,
            Some(Bar::SharePhoneNumber) => ContactBar::SharePhoneNumber,
            _ => ContactBar::None,
        };
        let is_regular = matches!(
            user.user_type().0,
            tdlib::enums::UserType::Regular | tdlib::enums::UserType::Bot(_)
        );
        facts.contact = contact_entry(
            bar,
            user.is_contact(),
            user.id() == SERVICE_USER_ID || !is_regular,
        );
        if facts.kind == ChatKind::Bot {
            let commands = chat.bot_commands().0;
            let has = |name: &str| {
                commands
                    .iter()
                    .any(|command| command.command.eq_ignore_ascii_case(name))
            };
            facts.bot_has_settings = has("settings");
            facts.bot_has_help = has("help");
        }
    }

    /// Builds the header menu for the current chat.
    pub(super) fn rebuild_header_menu(&self) {
        let imp = self.imp();
        let groups = self
            .chat()
            .map(|chat| header_groups(&self.header_facts(&chat)))
            .unwrap_or_default();
        imp.header_menu_button.set_visible(!groups.is_empty());

        let sound_enabled = self.chat().is_none_or(|chat| chat.is_sound_enabled());
        let menu = gio::Menu::new();
        let mut destructive = Vec::new();
        for group in groups {
            let section = gio::Menu::new();
            for item in group {
                let (label, action) = item_spec(item);
                if item == HeaderItem::Mute {
                    let choices = gio::Menu::new();
                    for choice in mute_items(sound_enabled) {
                        let (label, action, target) = mute_item_spec(choice);
                        let entry = gio::MenuItem::new(Some(&label), None);
                        entry.set_action_and_target_value(
                            Some(action),
                            target.map(|target| target.to_variant()).as_ref(),
                        );
                        choices.append_item(&entry);
                    }
                    section.append_submenu(Some(&label), &choices);
                    continue;
                }
                let entry = gio::MenuItem::new(Some(&label), Some(action));
                if header_item_is_destructive(item) {
                    // A menu model has no colours: the red entries are
                    // widgets of their own in the popover.
                    let id = format!("destructive-{}", destructive.len());
                    entry.set_attribute_value("custom", Some(&id.to_variant()));
                    destructive.push((id, label, action));
                }
                section.append_item(&entry);
            }
            menu.append_section(None, &section);
        }

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        for (id, label, action) in destructive {
            let button = gtk::Button::builder()
                .child(&gtk::Label::builder().label(label).xalign(0.0).build())
                .action_name(action)
                .css_classes(["flat", "menu-destructive-item"])
                .build();
            button.connect_clicked(clone!(
                #[weak]
                popover,
                move |_| popover.popdown()
            ));
            popover.add_child(&button, &id);
        }
        imp.header_menu_button.set_popover(Some(&popover));
    }

    /// Starts the report flow for the current chat in a dialog of its own.
    fn report_chat(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let (dialog, nav) = profile::host_dialog(&chat.session_(), self, 420, 560);
        // The flow pushes its pages onto this one and pops them when it is
        // over: being back here means the report is done.
        let (root, ..) = profile::prefs_page(&gettext("Report"));
        nav.push(&root);
        if let Some(view) = dialog
            .child()
            .and_downcast::<adw::ToastOverlay>()
            .and_then(|toasts| toasts.child())
            .and_downcast::<adw::NavigationView>()
        {
            view.connect_popped(clone!(
                #[weak]
                dialog,
                #[weak]
                root,
                move |view, _| {
                    if view.visible_page().as_ref() == Some(&root) {
                        // Long enough to read the toast the flow ends with.
                        glib::timeout_add_seconds_local_once(
                            2,
                            clone!(
                                #[weak]
                                dialog,
                                move || {
                                    dialog.close();
                                }
                            ),
                        );
                    }
                }
            ));
        }
        profile::report_chat(&nav, &chat);
        dialog.present(Some(self));
    }
}

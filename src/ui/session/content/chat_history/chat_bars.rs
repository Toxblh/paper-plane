//! Bars and header pieces that follow per-chat TDLib state: the action bar of
//! new and unknown chats (`chat.action_bar`, all `ChatActionBar` kinds), the
//! auto-delete timer in the header (`updateChatMessageAutoDeleteTime`) and
//! "Unpin All" of the pinned messages view (`unpinAllChatMessages`).

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatHistory;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::secret_chat::timer_button;
use crate::utils;

/// One button of the new-chat bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BarAction {
    ReportSpam,
    Block,
    AddContact,
    SharePhoneNumber,
    InviteMembers,
    Unarchive,
}

impl BarAction {
    fn label(self) -> String {
        match self {
            Self::ReportSpam => gettext("Report Spam"),
            Self::Block => gettext("Block"),
            Self::AddContact => gettext("Add to Contacts"),
            Self::SharePhoneNumber => gettext("Share My Phone Number"),
            Self::InviteMembers => gettext("Add Members"),
            Self::Unarchive => gettext("Unarchive"),
        }
    }

    fn is_destructive(self) -> bool {
        matches!(self, Self::ReportSpam | Self::Block)
    }
}

/// The buttons a `ChatActionBar` asks for, in display order.
pub(super) fn bar_actions(bar: &tdlib::enums::ChatActionBar) -> Vec<BarAction> {
    use tdlib::enums::ChatActionBar as B;

    let mut actions = match bar {
        B::ReportSpam(_) => vec![BarAction::ReportSpam],
        B::InviteMembers => vec![BarAction::InviteMembers],
        B::ReportAddBlock(_) => vec![BarAction::Block, BarAction::AddContact],
        B::AddContact => vec![BarAction::AddContact],
        B::SharePhoneNumber => vec![BarAction::SharePhoneNumber],
        // Informational only: it is dismissed, not acted upon.
        B::JoinRequest(_) => Vec::new(),
    };
    let can_unarchive = match bar {
        B::ReportSpam(data) => data.can_unarchive,
        B::ReportAddBlock(data) => data.can_unarchive,
        B::InviteMembers | B::AddContact | B::SharePhoneNumber | B::JoinRequest(_) => false,
    };
    if can_unarchive {
        actions.push(BarAction::Unarchive);
    }
    actions
}

/// "Registered in March 2021", from `accountInfo`; `None` when unknown.
pub(super) fn registration_text(month: i32, year: i32) -> Option<String> {
    if !(1..=12).contains(&month) || year <= 0 {
        return None;
    }
    let date = glib::DateTime::from_local(year, month, 1, 0, 0, 0.0).ok()?;
    // Translators: month and year, e.g. "March 2021".
    let formatted = date.format(&gettext("%B %Y")).ok()?;
    Some(gettext_f("Registered in {date}", &[("date", &formatted)]))
}

/// A compact label of an auto-delete period: "30s", "5m", "1h", "1d", "1w",
/// "1mo", "1y". Periods that are not a whole number of a unit round up, so
/// the label never promises less time than there is.
pub(super) fn auto_delete_label(seconds: i32) -> String {
    const UNITS: [(i32, &str); 6] = [
        (365 * 86400, "y"),
        (30 * 86400, "mo"),
        (7 * 86400, "w"),
        (86400, "d"),
        (3600, "h"),
        (60, "m"),
    ];
    let seconds = seconds.max(0);
    for (unit, suffix) in UNITS {
        if seconds >= unit {
            return format!("{}{suffix}", (seconds + unit - 1) / unit);
        }
    }
    format!("{seconds}s")
}

impl ChatHistory {
    // -----------------------------------------------------------------------
    // New-chat action bar
    // -----------------------------------------------------------------------

    /// Rebuilds the action bar from `chat.action_bar`; hidden when TDLib
    /// wants none.
    pub(super) fn update_new_chat_bar(&self) {
        let imp = self.imp();
        let slot = imp.new_chat_bar_slot.get_or_init(|| {
            let slot = adw::Bin::new();
            imp.top_bars.append(&slot);
            slot
        });

        let chat = self.chat();
        let bar = chat
            .as_ref()
            .and_then(|chat| chat.action_bar())
            .map(|bar| bar.0);
        let (Some(chat), Some(bar)) = (chat, bar) else {
            slot.set_child(gtk::Widget::NONE);
            slot.set_visible(false);
            return;
        };

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .hexpand(true)
            .build();

        if let Some(text) = self.new_chat_bar_text(&chat, &bar) {
            content.append(
                &gtk::Label::builder()
                    .label(text)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .justify(gtk::Justification::Center)
                    .css_classes(["caption", "dim-label"])
                    .build(),
            );
        }

        let actions = bar_actions(&bar);
        if !actions.is_empty() {
            // Wraps to a second line on a 360 px screen instead of clipping.
            let buttons = adw::WrapBox::builder()
                .child_spacing(6)
                .line_spacing(6)
                .justify(adw::JustifyMode::None)
                .align(0.5)
                .build();
            for action in actions {
                let button = gtk::Button::builder()
                    .label(action.label())
                    .css_classes(["flat", "new-chat-bar-button"])
                    .build();
                if action.is_destructive() {
                    button.add_css_class("error");
                } else {
                    button.add_css_class("accent");
                }
                button.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    #[weak]
                    chat,
                    move |_| {
                        utils::spawn(async move {
                            obj.run_bar_action(&chat, action).await;
                        });
                    }
                ));
                buttons.append(&button);
            }
            content.append(&buttons);
        }

        let close = gtk::Button::builder()
            .icon_name("big-x-symbolic")
            .tooltip_text(gettext("Hide"))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        close.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            move |_| obj.dismiss_new_chat_bar(&chat)
        ));

        let row = gtk::Box::builder()
            .spacing(6)
            .css_classes(["new-chat-bar"])
            .build();
        row.append(&content);
        row.append(&close);
        slot.set_child(Some(&row));
        slot.set_visible(true);
    }

    /// The explanatory line above the buttons, for the kinds that have one.
    fn new_chat_bar_text(
        &self,
        chat: &model::Chat,
        bar: &tdlib::enums::ChatActionBar,
    ) -> Option<String> {
        use tdlib::enums::ChatActionBar as B;

        match bar {
            B::JoinRequest(data) => {
                let date = strings::format_date_time(data.request_date);
                Some(if data.is_channel {
                    gettext_f(
                        "{user} is an admin of {title}, a channel you asked to join on {date}.",
                        &[("user", &chat.title()), ("title", &data.title), ("date", &date)],
                    )
                } else {
                    gettext_f(
                        "{user} is an admin of {title}, a group you asked to join on {date}.",
                        &[("user", &chat.title()), ("title", &data.title), ("date", &date)],
                    )
                })
            }
            B::ReportAddBlock(data) => {
                let mut parts = Vec::new();
                if let Some(info) = &data.account_info {
                    parts.extend(registration_text(
                        info.registration_month,
                        info.registration_year,
                    ));
                }
                // The schema asks for a notice when a stranger shows an emoji
                // status: it is not a verification mark.
                if chat
                    .chat_type()
                    .user()
                    .is_some_and(|user| user.emoji_status_custom_emoji_id() != 0)
                {
                    parts.push(gettext(
                        "The emoji next to the name is a status the user chose, not a verification.",
                    ));
                }
                (!parts.is_empty()).then(|| parts.join(" · "))
            }
            B::ReportSpam(_) => chat
                .chat_type()
                .user()
                .is_some_and(|user| user.emoji_status_custom_emoji_id() != 0)
                .then(|| {
                    gettext(
                        "The emoji next to the name is a status the user chose, not a verification.",
                    )
                }),
            B::InviteMembers => Some(gettext("The group is new: add people to it.")),
            B::AddContact | B::SharePhoneNumber => None,
        }
    }

    fn dismiss_new_chat_bar(&self, chat: &model::Chat) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            async move {
                // TDLib answers with `updateChatActionBar`, which hides the bar.
                if let Err(e) = chat.remove_action_bar().await {
                    log::warn!("removeChatActionBar failed: {e:?}");
                    utils::show_toast(&obj, e.message);
                }
            }
        ));
    }

    pub(super) async fn run_bar_action(&self, chat: &model::Chat, action: BarAction) {
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();
        let user = chat.chat_type().user();

        let result = match action {
            BarAction::ReportSpam => {
                let dialog = ui::destructive_confirmation_dialog(
                    &gettext("Report Spam?"),
                    &gettext("The chat will be reported to the Telegram moderators."),
                    ("cancel", &gettext("_Cancel")),
                    ("report", &gettext("_Report")),
                );
                dialog.set_close_response("cancel");
                if dialog.choose_future(Some(self)).await != "report" {
                    return;
                }
                // Spam is reported with an empty option and no messages.
                let reported = tdlib::functions::report_chat(
                    chat_id,
                    String::new(),
                    Vec::new(),
                    String::new(),
                    client_id,
                )
                .await
                .map(|_| ());
                if reported.is_ok() {
                    utils::show_toast(self, gettext("Thank you! The chat was reported."));
                }
                reported
            }
            BarAction::Block => {
                let Some(user) = user else {
                    return;
                };
                let report = gtk::CheckButton::builder()
                    .label(gettext("Report spam"))
                    .active(true)
                    .build();
                let dialog = ui::destructive_confirmation_dialog(
                    &gettext_f(
                        "Block {user}?",
                        &[("user", &strings::user_display_name(&user, true))],
                    ),
                    &gettext("They will not be able to write to you or call you."),
                    ("cancel", &gettext("_Cancel")),
                    ("block", &gettext("_Block")),
                );
                dialog.set_close_response("cancel");
                dialog.set_extra_child(Some(&report));
                if dialog.choose_future(Some(self)).await != "block" {
                    return;
                }
                if report.is_active()
                    && let Err(e) = tdlib::functions::report_chat(
                        chat_id,
                        String::new(),
                        Vec::new(),
                        String::new(),
                        client_id,
                    )
                    .await
                {
                    log::warn!("reportChat failed: {e:?}");
                }
                tdlib::functions::set_message_sender_block_list(
                    tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                        user_id: user.id(),
                    }),
                    Some(tdlib::enums::BlockList::Main),
                    client_id,
                )
                .await
            }
            BarAction::AddContact => {
                let Some(user) = user else {
                    return;
                };
                let Some((first_name, last_name, share_phone_number)) =
                    self.ask_contact_name(&user).await
                else {
                    return;
                };
                tdlib::functions::add_contact(
                    user.id(),
                    tdlib::types::ImportedContact {
                        phone_number: user.phone_number(),
                        first_name,
                        last_name,
                        note: tdlib::types::FormattedText::default(),
                    },
                    share_phone_number,
                    client_id,
                )
                .await
            }
            BarAction::SharePhoneNumber => {
                let Some(user) = user else {
                    return;
                };
                let dialog = adw::AlertDialog::builder()
                    .heading(gettext("Share Your Phone Number?"))
                    .body(gettext_f(
                        "{user} will see your phone number.",
                        &[("user", &strings::user_display_name(&user, true))],
                    ))
                    .build();
                dialog.add_responses(&[
                    ("cancel", &gettext("_Cancel")),
                    ("share", &gettext("_Share")),
                ]);
                dialog.set_default_response(Some("share"));
                dialog.set_close_response("cancel");
                if dialog.choose_future(Some(self)).await != "share" {
                    return;
                }
                tdlib::functions::share_phone_number(user.id(), client_id).await
            }
            BarAction::InviteMembers => {
                self.pick_member_to_invite(chat);
                return;
            }
            BarAction::Unarchive => {
                // Per the schema: back to the main list together with the
                // default notification settings.
                let moved = tdlib::functions::add_chat_to_list(
                    chat_id,
                    tdlib::enums::ChatList::Main,
                    client_id,
                )
                .await;
                if moved.is_ok() {
                    let mut settings = chat.notification_settings().0;
                    settings.use_default_mute_for = true;
                    if let Err(e) = tdlib::functions::set_chat_notification_settings(
                        chat_id, settings, client_id,
                    )
                    .await
                    {
                        log::warn!("Failed to reset the notification settings: {e:?}");
                    }
                }
                moved
            }
        };

        match result {
            // The bar has served its purpose; TDLib usually removes it by
            // itself, the explicit removal covers the cases where it stays.
            Ok(()) => {
                if chat.action_bar().is_some()
                    && let Err(e) = chat.remove_action_bar().await
                {
                    log::debug!("removeChatActionBar after an action failed: {e:?}");
                }
            }
            Err(e) => {
                log::warn!("Chat action bar action {action:?} failed: {e:?}");
                utils::show_toast(self, e.message);
            }
        }
    }

    /// Asks under which name to save `user`; `None` when cancelled.
    async fn ask_contact_name(&self, user: &model::User) -> Option<(String, String, bool)> {
        let first_name = adw::EntryRow::builder()
            .title(gettext("First Name"))
            .text(user.first_name())
            .activates_default(true)
            .build();
        let last_name = adw::EntryRow::builder()
            .title(gettext("Last Name"))
            .text(user.last_name())
            .activates_default(true)
            .build();
        let share = adw::SwitchRow::builder()
            .title(gettext("Share My Phone Number"))
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.append(&first_name);
        list.append(&last_name);
        list.append(&share);

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Add to Contacts"))
            .extra_child(&list)
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("add", &gettext("_Add"))]);
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");
        first_name.connect_changed(clone!(
            #[weak]
            dialog,
            move |entry| dialog.set_response_enabled("add", !entry.text().trim().is_empty())
        ));

        if dialog.choose_future(Some(self)).await != "add" {
            return None;
        }
        let first = first_name.text().trim().to_owned();
        if first.is_empty() {
            return None;
        }
        Some((first, last_name.text().trim().to_owned(), share.is_active()))
    }

    /// "Add Members" of a freshly created group: pick a contact, add it.
    fn pick_member_to_invite(&self, chat: &model::Chat) {
        let Some(session) = utils::ancestor::<_, ui::Session>(self) else {
            return;
        };
        let parent = self.root().and_downcast::<gtk::Window>();
        let contacts = ui::ContactsWindow::new(parent.as_ref(), session);
        contacts.connect_contact_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            chat,
            move |contacts, user_id| {
                contacts.close();
                let client_id = chat.session_().client_().id();
                let chat_id = chat.id();
                utils::spawn(async move {
                    match tdlib::functions::add_chat_member(chat_id, user_id, 0, client_id).await {
                        Ok(tdlib::enums::FailedToAddMembers::FailedToAddMembers(failed)) => {
                            if !failed.failed_to_add_members.is_empty() {
                                utils::show_toast(
                                    &obj,
                                    gettext("The user's privacy settings do not allow adding them"),
                                );
                            }
                        }
                        Err(e) => {
                            log::warn!("addChatMember failed: {e:?}");
                            utils::show_toast(&obj, e.message);
                        }
                    }
                });
            }
        ));
        contacts.present();
    }

    // -----------------------------------------------------------------------
    // Auto-delete timer in the header
    // -----------------------------------------------------------------------

    /// The header's timer: the self-destruct button of a secret chat, or a
    /// read-only auto-delete indicator of any other chat that has a timer.
    /// Called on chat switch and on every `updateChatMessageAutoDeleteTime`.
    pub(super) fn update_header_timer(&self) {
        let imp = self.imp();
        let timer: Option<gtk::Widget> = self.chat().and_then(|chat| match chat.chat_type() {
            // Rebuilt on change: the button reads the current value on map.
            model::ChatType::Secret(_) => Some(timer_button(&chat).upcast()),
            model::ChatType::Private(_)
            | model::ChatType::BasicGroup(_)
            | model::ChatType::Supergroup(_) => {
                let seconds = chat.message_auto_delete_time();
                (seconds > 0).then(|| {
                    let content = gtk::Box::builder()
                        .spacing(4)
                        .valign(gtk::Align::Center)
                        .css_classes(["dim-label", "auto-delete-indicator"])
                        .tooltip_text(gettext_f(
                            "Messages in this chat are deleted automatically after {period}",
                            &[("period", &auto_delete_label(seconds))],
                        ))
                        .build();
                    content.append(&gtk::Image::from_icon_name("alarm-symbolic"));
                    content.append(
                        &gtk::Label::builder()
                            .label(auto_delete_label(seconds))
                            .css_classes(["caption", "numeric"])
                            .build(),
                    );
                    content.upcast()
                })
            }
        });
        imp.header_timer_slot.set_child(timer.as_ref());
        imp.header_timer_slot.set_visible(timer.is_some());
    }

    // -----------------------------------------------------------------------
    // Unpin all
    // -----------------------------------------------------------------------

    /// "Unpin All" of the pinned messages view (`unpinAllChatMessages`).
    pub(super) async fn unpin_all_messages(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let count = self.imp().pinned_messages.borrow().len();
        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Unpin All Messages?"),
            &gettext_f(
                "All {count} pinned messages of this chat will be unpinned.",
                &[("count", &count.to_string())],
            ),
            ("cancel", &gettext("_Cancel")),
            ("unpin", &gettext("_Unpin All")),
        );
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(self)).await != "unpin" {
            return;
        }

        let generation = self.imp().generation.get();
        let chat_id = chat.id();
        let result =
            tdlib::functions::unpin_all_chat_messages(chat_id, chat.session_().client_().id())
                .await;
        if !self.is_current_chat(generation, chat_id) {
            return;
        }
        match result {
            Ok(()) => {
                let imp = self.imp();
                imp.pinned_view.set_visible(false);
                imp.pinned_messages.borrow_mut().clear();
                imp.pinned_index.set(0);
                self.update_pinned_bar();
                // The server is the source of truth (e.g. a topic keeps its
                // own pins).
                self.refresh_pinned_messages();
            }
            Err(e) => {
                log::warn!("unpinAllChatMessages failed: {e:?}");
                utils::show_toast(self, e.message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::enums::ChatActionBar as B;
    use tdlib::types::ChatActionBarJoinRequest;
    use tdlib::types::ChatActionBarReportAddBlock;
    use tdlib::types::ChatActionBarReportSpam;

    use super::*;

    #[test]
    fn every_bar_kind_maps_to_its_buttons() {
        assert_eq!(
            bar_actions(&B::ReportSpam(ChatActionBarReportSpam {
                can_unarchive: false
            })),
            [BarAction::ReportSpam]
        );
        assert_eq!(
            bar_actions(&B::ReportSpam(ChatActionBarReportSpam {
                can_unarchive: true
            })),
            [BarAction::ReportSpam, BarAction::Unarchive]
        );
        assert_eq!(bar_actions(&B::InviteMembers), [BarAction::InviteMembers]);
        assert_eq!(
            bar_actions(&B::ReportAddBlock(ChatActionBarReportAddBlock {
                can_unarchive: true,
                account_info: None,
            })),
            [BarAction::Block, BarAction::AddContact, BarAction::Unarchive]
        );
        assert_eq!(bar_actions(&B::AddContact), [BarAction::AddContact]);
        assert_eq!(
            bar_actions(&B::SharePhoneNumber),
            [BarAction::SharePhoneNumber]
        );
        assert!(bar_actions(&B::JoinRequest(ChatActionBarJoinRequest::default())).is_empty());
    }

    #[test]
    fn registration_needs_a_valid_month_and_year() {
        assert_eq!(registration_text(0, 2021), None);
        assert_eq!(registration_text(13, 2021), None);
        assert_eq!(registration_text(3, 0), None);
        assert!(registration_text(3, 2021).is_some_and(|text| text.contains("2021")));
    }

    #[test]
    fn auto_delete_label_rounds_up_to_the_unit() {
        assert_eq!(auto_delete_label(0), "0s");
        assert_eq!(auto_delete_label(30), "30s");
        assert_eq!(auto_delete_label(60), "1m");
        assert_eq!(auto_delete_label(3600), "1h");
        assert_eq!(auto_delete_label(86400), "1d");
        assert_eq!(auto_delete_label(86400 + 1), "2d");
        assert_eq!(auto_delete_label(7 * 86400), "1w");
        assert_eq!(auto_delete_label(31 * 86400), "2mo");
        assert_eq!(auto_delete_label(30 * 86400), "1mo");
        assert_eq!(auto_delete_label(365 * 86400), "1y");
    }
}

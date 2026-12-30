use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::UserPrivacySetting;

use super::DynamicRows;
use super::chat_picker::ChatPickerKind;
use super::chat_picker::pick_chat;
use super::peer_row;
use super::row_button;
use super::show_error;
use crate::model;
use crate::model::privacy_rules;
use crate::model::privacy_rules::PrivacyBase;
use crate::model::privacy_rules::PrivacyRules;
use crate::strings;
use crate::ui;
use crate::utils;

/// Which exception list an entry belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum List {
    Allow,
    Restrict,
}

/// An exception entry: a user or (the members of) a group chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    User(i64),
    Chat(i64),
}

settings_page! {
    /// One privacy setting: the base choice and its exception lists.
    PrivacyRulePage,
    "PaplSettingsPrivacyRulePage",
    "/io/github/toxblh/strizh/ui/session/settings/privacy_rule_page.ui",
    children {
        base_group: adw::PreferencesGroup,
        everybody_check: gtk::CheckButton,
        contacts_check: gtk::CheckButton,
        nobody_row: adw::ActionRow,
        nobody_check: gtk::CheckButton,
        allow_group: adw::PreferencesGroup,
        add_allow_row: adw::ButtonRow,
        restrict_group: adw::PreferencesGroup,
        add_restrict_row: adw::ButtonRow,
    }
    state {
        setting: RefCell<Option<UserPrivacySetting>>,
        rules: RefCell<PrivacyRules>,
        allow_rows: DynamicRows,
        restrict_rows: DynamicRows,
    }
}

impl PrivacyRulePage {
    pub(crate) fn new(session: &ui::Session, setting: UserPrivacySetting, title: &str) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        obj.set_title(title);
        imp.nobody_row
            .set_visible(privacy_rules::supports_nobody(&setting));
        if privacy_rules::is_allow_list_only(&setting) {
            // No base choice: contacts never pay, the list adds to them.
            imp.base_group.set_visible(false);
            imp.allow_group.set_description(Some(&gettext(
                "Your contacts can always message you for free. These users and the members of these groups can too.",
            )));
        }
        imp.setting.replace(Some(setting));

        for (check, base) in [
            (&*imp.everybody_check, PrivacyBase::Everybody),
            (&*imp.contacts_check, PrivacyBase::Contacts),
            (&*imp.nobody_check, PrivacyBase::Nobody),
        ] {
            check.connect_active_notify(clone!(
                #[weak]
                obj,
                move |check| {
                    if obj.is_filling() || !check.is_active() {
                        return;
                    }
                    obj.imp().rules.borrow_mut().base = base;
                    obj.show_rules();
                    obj.apply();
                }
            ));
        }

        for (row, list) in [
            (&*imp.add_allow_row, List::Allow),
            (&*imp.add_restrict_row, List::Restrict),
        ] {
            row.connect_activated(clone!(
                #[weak]
                obj,
                move |_| obj.add_exception(list)
            ));
        }

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load().await;
            }
        ));
        obj
    }

    fn setting(&self) -> UserPrivacySetting {
        self.imp()
            .setting
            .borrow()
            .clone()
            .expect("the setting is set in new()")
    }

    async fn load(&self) {
        match tdlib::functions::get_user_privacy_setting_rules(self.setting(), self.client_id())
            .await
        {
            Ok(tdlib::enums::UserPrivacySettingRules::UserPrivacySettingRules(rules)) => {
                let mut rules = PrivacyRules::from_td(&rules.rules);
                if privacy_rules::is_allow_list_only(&self.setting()) {
                    rules = rules.into_allow_list_only();
                }
                self.imp().rules.replace(rules);
                self.imp().base_group.set_sensitive(true);
                self.show_rules();
            }
            Err(e) => show_error(self, &gettext("Failed to load the privacy setting"), &e),
        }
    }

    /// Shows the current rules in the rows.
    fn show_rules(&self) {
        let imp = self.imp();
        let rules = imp.rules.borrow().clone();

        self.fill(|| match rules.base {
            PrivacyBase::Everybody => imp.everybody_check.set_active(true),
            PrivacyBase::Contacts => imp.contacts_check.set_active(true),
            PrivacyBase::Nobody => imp.nobody_check.set_active(true),
        });

        let exceptions = privacy_rules::supports_exceptions(&self.setting());
        imp.allow_group
            .set_visible(exceptions && rules.uses_allow_list());
        imp.restrict_group.set_visible(
            exceptions
                && rules.uses_restrict_list()
                && !privacy_rules::is_allow_list_only(&self.setting()),
        );

        self.show_list(List::Allow, &rules.allow_users, &rules.allow_chats);
        self.show_list(List::Restrict, &rules.restrict_users, &rules.restrict_chats);
    }

    fn show_list(&self, list: List, user_ids: &[i64], chat_ids: &[i64]) {
        let imp = self.imp();
        let (group, rows) = match list {
            List::Allow => (&*imp.allow_group, &imp.allow_rows),
            List::Restrict => (&*imp.restrict_group, &imp.restrict_rows),
        };
        let model = self.model();

        rows.clear(group);
        for user_id in user_ids {
            let user = model.user_or_fetch(*user_id);
            let row = peer_row(&user, &strings::user_display_name(&user, true), "");
            self.add_remove_button(&row, list, Entry::User(*user_id));
            rows.add(group, &row);
        }
        for chat_id in chat_ids {
            let row = match model.try_chat(*chat_id) {
                Some(chat) => peer_row(&chat, &chat.title(), &gettext("Group members")),
                // Not loaded in this session: still show it, so it can be removed.
                None => adw::ActionRow::builder()
                    .title(gettext("Group"))
                    .subtitle(chat_id.to_string())
                    .build(),
            };
            self.add_remove_button(&row, list, Entry::Chat(*chat_id));
            rows.add(group, &row);
        }
    }

    fn add_remove_button(&self, row: &adw::ActionRow, list: List, entry: Entry) {
        let button = row_button("edit-delete-symbolic", &gettext("Remove"));
        button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.edit_list(list, |ids_users, ids_chats| match entry {
                    Entry::User(id) => ids_users.retain(|other| *other != id),
                    Entry::Chat(id) => ids_chats.retain(|other| *other != id),
                });
            }
        ));
        row.add_suffix(&button);
    }

    /// Changes one exception list, then shows and sends the new rules.
    fn edit_list(&self, list: List, edit: impl FnOnce(&mut Vec<i64>, &mut Vec<i64>)) {
        {
            let mut rules = self.imp().rules.borrow_mut();
            let rules = &mut *rules;
            match list {
                List::Allow => edit(&mut rules.allow_users, &mut rules.allow_chats),
                List::Restrict => edit(&mut rules.restrict_users, &mut rules.restrict_chats),
            }
        }
        self.show_rules();
        self.apply();
    }

    fn add_exception(&self, list: List) {
        pick_chat(
            self,
            self.session(),
            ChatPickerKind::UsersAndGroups,
            &gettext("Add an Exception"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat: model::Chat| {
                    let entry = match chat.chat_type() {
                        model::ChatType::Private(user) => Entry::User(user.id()),
                        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => {
                            Entry::Chat(chat.id())
                        }
                        model::ChatType::Secret(_) => return,
                    };
                    {
                        let mut rules = obj.imp().rules.borrow_mut();
                        let rules = &mut *rules;
                        // Somebody cannot be both always and never allowed.
                        let (target, other) = match (list, entry) {
                            (List::Allow, Entry::User(_)) => {
                                (&mut rules.allow_users, &mut rules.restrict_users)
                            }
                            (List::Allow, Entry::Chat(_)) => {
                                (&mut rules.allow_chats, &mut rules.restrict_chats)
                            }
                            (List::Restrict, Entry::User(_)) => {
                                (&mut rules.restrict_users, &mut rules.allow_users)
                            }
                            (List::Restrict, Entry::Chat(_)) => {
                                (&mut rules.restrict_chats, &mut rules.allow_chats)
                            }
                        };
                        let (Entry::User(id) | Entry::Chat(id)) = entry;
                        other.retain(|other_id| *other_id != id);
                        if !target.contains(&id) {
                            target.push(id);
                        }
                    }
                    obj.show_rules();
                    obj.apply();
                }
            ),
        );
    }

    fn apply(&self) {
        let setting = self.setting();
        let rules = tdlib::types::UserPrivacySettingRules {
            rules: self.imp().rules.borrow().to_td(),
        };
        let client_id = self.client_id();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) =
                    tdlib::functions::set_user_privacy_setting_rules(setting, rules, client_id)
                        .await
                {
                    show_error(&obj, &gettext("Failed to change the privacy setting"), &e);
                    // Show what the server still has.
                    obj.load().await;
                }
            }
        ));
    }
}

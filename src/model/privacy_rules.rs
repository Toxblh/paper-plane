//! An editable view of a TDLib privacy rule list.
//!
//! TDLib stores a privacy setting as an ordered list of rules where the first
//! matching rule wins. The settings UI edits the shape every client shows: one
//! base choice (everybody / contacts / nobody) plus "always allow" and "never
//! allow" exceptions. [`PrivacyRules`] converts between the two.

use tdlib::enums::UserPrivacySetting;
use tdlib::enums::UserPrivacySettingRule as Rule;

/// The base choice of a privacy setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PrivacyBase {
    Everybody,
    Contacts,
    #[default]
    Nobody,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PrivacyRules {
    pub(crate) base: PrivacyBase,
    /// "Always allow" users and members of chats.
    pub(crate) allow_users: Vec<i64>,
    pub(crate) allow_chats: Vec<i64>,
    /// "Never allow" users and members of chats.
    pub(crate) restrict_users: Vec<i64>,
    pub(crate) restrict_chats: Vec<i64>,
    pub(crate) allow_premium: bool,
    pub(crate) allow_bots: bool,
    pub(crate) restrict_bots: bool,
    pub(crate) restrict_contacts: bool,
}

fn push_unique(list: &mut Vec<i64>, ids: &[i64]) {
    for id in ids {
        if !list.contains(id) {
            list.push(*id);
        }
    }
}

impl PrivacyRules {
    /// Reads a TDLib rule list.
    ///
    /// A list without a base rule means "nobody" (TDLib's implicit default),
    /// except when it only restricts: restricting from nothing would be
    /// meaningless, so that is read as "everybody except…", as Android does.
    pub(crate) fn from_td(rules: &[Rule]) -> Self {
        let mut result = Self::default();
        let mut base = None;

        for rule in rules {
            match rule {
                Rule::AllowAll => base = base.or(Some(PrivacyBase::Everybody)),
                Rule::AllowContacts => base = base.or(Some(PrivacyBase::Contacts)),
                Rule::RestrictAll => base = base.or(Some(PrivacyBase::Nobody)),
                Rule::AllowBots => result.allow_bots = true,
                Rule::AllowPremiumUsers => result.allow_premium = true,
                Rule::RestrictBots => result.restrict_bots = true,
                Rule::RestrictContacts => result.restrict_contacts = true,
                Rule::AllowUsers(data) => push_unique(&mut result.allow_users, &data.user_ids),
                Rule::AllowChatMembers(data) => {
                    push_unique(&mut result.allow_chats, &data.chat_ids)
                }
                Rule::RestrictUsers(data) => {
                    push_unique(&mut result.restrict_users, &data.user_ids)
                }
                Rule::RestrictChatMembers(data) => {
                    push_unique(&mut result.restrict_chats, &data.chat_ids)
                }
            }
        }

        result.base = base.unwrap_or_else(|| {
            let restricts = !result.restrict_users.is_empty() || !result.restrict_chats.is_empty();
            let allows = !result.allow_users.is_empty() || !result.allow_chats.is_empty();
            if restricts && !allows {
                PrivacyBase::Everybody
            } else {
                PrivacyBase::Nobody
            }
        });
        result
    }

    /// Whether the "always allow" list can change anything under the base.
    pub(crate) fn uses_allow_list(&self) -> bool {
        self.base != PrivacyBase::Everybody
    }

    /// Whether the "never allow" list can change anything under the base.
    pub(crate) fn uses_restrict_list(&self) -> bool {
        self.base != PrivacyBase::Nobody
    }

    /// Number of "always allow" entries that take effect.
    pub(crate) fn allow_count(&self) -> usize {
        if self.uses_allow_list() {
            self.allow_users.len() + self.allow_chats.len()
        } else {
            0
        }
    }

    /// Number of "never allow" entries that take effect.
    pub(crate) fn restrict_count(&self) -> usize {
        if self.uses_restrict_list() {
            self.restrict_users.len() + self.restrict_chats.len()
        } else {
            0
        }
    }

    /// Builds the TDLib rule list: exceptions first (allow before restrict, the
    /// order the official clients send), then flags, then the base rule.
    /// Exceptions the base makes pointless are left out.
    pub(crate) fn to_td(&self) -> Vec<Rule> {
        let mut rules = Vec::new();

        if self.uses_allow_list() {
            if !self.allow_users.is_empty() {
                rules.push(Rule::AllowUsers(
                    tdlib::types::UserPrivacySettingRuleAllowUsers {
                        user_ids: self.allow_users.clone(),
                    },
                ));
            }
            if !self.allow_chats.is_empty() {
                rules.push(Rule::AllowChatMembers(
                    tdlib::types::UserPrivacySettingRuleAllowChatMembers {
                        chat_ids: self.allow_chats.clone(),
                    },
                ));
            }
        }
        if self.uses_restrict_list() {
            if !self.restrict_users.is_empty() {
                rules.push(Rule::RestrictUsers(
                    tdlib::types::UserPrivacySettingRuleRestrictUsers {
                        user_ids: self.restrict_users.clone(),
                    },
                ));
            }
            if !self.restrict_chats.is_empty() {
                rules.push(Rule::RestrictChatMembers(
                    tdlib::types::UserPrivacySettingRuleRestrictChatMembers {
                        chat_ids: self.restrict_chats.clone(),
                    },
                ));
            }
        }

        if self.base != PrivacyBase::Everybody {
            if self.allow_premium {
                rules.push(Rule::AllowPremiumUsers);
            }
            if self.allow_bots {
                rules.push(Rule::AllowBots);
            }
        }
        if self.base != PrivacyBase::Nobody {
            if self.restrict_bots {
                rules.push(Rule::RestrictBots);
            }
            if self.restrict_contacts && self.base == PrivacyBase::Everybody {
                rules.push(Rule::RestrictContacts);
            }
        }

        rules.push(match self.base {
            PrivacyBase::Everybody => Rule::AllowAll,
            PrivacyBase::Contacts => Rule::AllowContacts,
            PrivacyBase::Nobody => Rule::RestrictAll,
        });
        rules
    }
}

/// Whether "Nobody" can be chosen for a setting. Finding by phone number only
/// offers everybody / contacts (Android `PrivacyControlActivity.updateRows`).
pub(crate) fn supports_nobody(setting: &UserPrivacySetting) -> bool {
    !matches!(setting, UserPrivacySetting::AllowFindingByPhoneNumber)
}

/// Whether a setting is only a list of exceptions. Who may write without
/// paying the message fee has no base choice: contacts always may, and the
/// rules add users and groups to them (Android `PrivacyControlActivity`
/// sends `allowContacts` plus the allowed users and chats).
pub(crate) fn is_allow_list_only(setting: &UserPrivacySetting) -> bool {
    matches!(setting, UserPrivacySetting::AllowUnpaidMessages)
}

impl PrivacyRules {
    /// Brings rules read from TDLib into the only shape an allow-list-only
    /// setting has: contacts plus "always allow" exceptions.
    pub(crate) fn into_allow_list_only(mut self) -> Self {
        self.base = PrivacyBase::Contacts;
        self.restrict_users.clear();
        self.restrict_chats.clear();
        self.allow_premium = false;
        self.allow_bots = false;
        self.restrict_bots = false;
        self.restrict_contacts = false;
        self
    }
}

/// Whether a setting has exception lists at all.
pub(crate) fn supports_exceptions(setting: &UserPrivacySetting) -> bool {
    !matches!(setting, UserPrivacySetting::AllowFindingByPhoneNumber)
}

#[cfg(test)]
mod tests {
    use tdlib::types::UserPrivacySettingRuleAllowChatMembers as AllowChats;
    use tdlib::types::UserPrivacySettingRuleAllowUsers as AllowUsers;
    use tdlib::types::UserPrivacySettingRuleRestrictChatMembers as RestrictChats;
    use tdlib::types::UserPrivacySettingRuleRestrictUsers as RestrictUsers;

    use super::*;

    #[test]
    fn allow_list_only_rules_are_contacts_plus_exceptions() {
        assert!(is_allow_list_only(&UserPrivacySetting::AllowUnpaidMessages));
        assert!(!is_allow_list_only(&UserPrivacySetting::AllowCalls));

        // Whatever the server holds, what is sent back is the one valid shape.
        let rules = PrivacyRules::from_td(&[
            Rule::RestrictUsers(RestrictUsers { user_ids: vec![9] }),
            Rule::AllowUsers(AllowUsers { user_ids: vec![1, 2] }),
            Rule::AllowChatMembers(AllowChats { chat_ids: vec![-5] }),
            Rule::AllowAll,
        ])
        .into_allow_list_only();
        assert_eq!(
            rules.to_td(),
            vec![
                Rule::AllowUsers(AllowUsers { user_ids: vec![1, 2] }),
                Rule::AllowChatMembers(AllowChats { chat_ids: vec![-5] }),
                Rule::AllowContacts,
            ]
        );
        // Nobody allowed in particular: contacts only.
        assert_eq!(
            PrivacyRules::default().into_allow_list_only().to_td(),
            vec![Rule::AllowContacts]
        );
    }

    fn allow_users(ids: &[i64]) -> Rule {
        Rule::AllowUsers(AllowUsers {
            user_ids: ids.to_vec(),
        })
    }

    fn restrict_users(ids: &[i64]) -> Rule {
        Rule::RestrictUsers(RestrictUsers {
            user_ids: ids.to_vec(),
        })
    }

    #[test]
    fn base_rules_are_read() {
        assert_eq!(
            PrivacyRules::from_td(&[Rule::AllowAll]).base,
            PrivacyBase::Everybody
        );
        assert_eq!(
            PrivacyRules::from_td(&[Rule::AllowContacts]).base,
            PrivacyBase::Contacts
        );
        assert_eq!(
            PrivacyRules::from_td(&[Rule::RestrictAll]).base,
            PrivacyBase::Nobody
        );
    }

    #[test]
    fn a_list_without_a_base_rule() {
        assert_eq!(PrivacyRules::from_td(&[]).base, PrivacyBase::Nobody);
        assert_eq!(
            PrivacyRules::from_td(&[allow_users(&[1])]).base,
            PrivacyBase::Nobody
        );
        assert_eq!(
            PrivacyRules::from_td(&[restrict_users(&[1])]).base,
            PrivacyBase::Everybody
        );
        assert_eq!(
            PrivacyRules::from_td(&[allow_users(&[1]), restrict_users(&[2])]).base,
            PrivacyBase::Nobody
        );
    }

    #[test]
    fn the_first_base_rule_wins() {
        assert_eq!(
            PrivacyRules::from_td(&[Rule::AllowContacts, Rule::RestrictAll]).base,
            PrivacyBase::Contacts
        );
    }

    #[test]
    fn exceptions_round_trip() {
        let td = vec![
            allow_users(&[1, 2]),
            Rule::AllowChatMembers(AllowChats {
                chat_ids: vec![-10],
            }),
            restrict_users(&[3]),
            Rule::RestrictChatMembers(RestrictChats {
                chat_ids: vec![-20],
            }),
            Rule::AllowContacts,
        ];
        let rules = PrivacyRules::from_td(&td);
        assert_eq!(rules.base, PrivacyBase::Contacts);
        assert_eq!(rules.allow_users, [1, 2]);
        assert_eq!(rules.allow_chats, [-10]);
        assert_eq!(rules.restrict_users, [3]);
        assert_eq!(rules.restrict_chats, [-20]);
        assert_eq!(rules.allow_count(), 3);
        assert_eq!(rules.restrict_count(), 2);
        assert_eq!(rules.to_td(), td);
        assert_eq!(PrivacyRules::from_td(&rules.to_td()), rules);
    }

    #[test]
    fn duplicate_ids_are_merged() {
        let rules = PrivacyRules::from_td(&[
            allow_users(&[1, 2]),
            allow_users(&[2, 3]),
            Rule::RestrictAll,
        ]);
        assert_eq!(rules.allow_users, [1, 2, 3]);
    }

    #[test]
    fn pointless_exceptions_are_not_sent() {
        let everybody = PrivacyRules {
            base: PrivacyBase::Everybody,
            allow_users: vec![1],
            restrict_users: vec![2],
            allow_premium: true,
            ..Default::default()
        };
        assert_eq!(everybody.to_td(), [restrict_users(&[2]), Rule::AllowAll]);
        assert_eq!(everybody.allow_count(), 0);
        assert_eq!(everybody.restrict_count(), 1);

        let nobody = PrivacyRules {
            base: PrivacyBase::Nobody,
            allow_users: vec![1],
            restrict_users: vec![2],
            restrict_bots: true,
            ..Default::default()
        };
        assert_eq!(nobody.to_td(), [allow_users(&[1]), Rule::RestrictAll]);
        assert_eq!(nobody.allow_count(), 1);
        assert_eq!(nobody.restrict_count(), 0);
    }

    #[test]
    fn flags_round_trip() {
        let td = vec![Rule::AllowPremiumUsers, Rule::AllowBots, Rule::RestrictAll];
        let rules = PrivacyRules::from_td(&td);
        assert!(rules.allow_premium && rules.allow_bots);
        assert_eq!(rules.to_td(), td);

        let td = vec![Rule::RestrictBots, Rule::RestrictContacts, Rule::AllowAll];
        let rules = PrivacyRules::from_td(&td);
        assert!(rules.restrict_bots && rules.restrict_contacts);
        assert_eq!(rules.to_td(), td);
    }

    #[test]
    fn the_rule_list_always_ends_with_a_base_rule() {
        for base in [
            PrivacyBase::Everybody,
            PrivacyBase::Contacts,
            PrivacyBase::Nobody,
        ] {
            let rules = PrivacyRules {
                base,
                allow_users: vec![1],
                restrict_chats: vec![-2],
                ..Default::default()
            };
            let td = rules.to_td();
            assert!(matches!(
                td.last(),
                Some(Rule::AllowAll | Rule::AllowContacts | Rule::RestrictAll)
            ));
            assert_eq!(PrivacyRules::from_td(&td).base, base);
        }
    }

    #[test]
    fn serialisation_uses_the_tdlib_type_names() {
        let json = serde_json::to_value(tdlib::types::UserPrivacySettingRules {
            rules: PrivacyRules {
                base: PrivacyBase::Contacts,
                restrict_users: vec![42],
                ..Default::default()
            }
            .to_td(),
        })
        .unwrap();
        assert_eq!(
            json["rules"][0]["@type"],
            "userPrivacySettingRuleRestrictUsers"
        );
        assert_eq!(json["rules"][0]["user_ids"][0], 42);
        assert_eq!(
            json["rules"][1]["@type"],
            "userPrivacySettingRuleAllowContacts"
        );

        let parsed: tdlib::types::UserPrivacySettingRules = serde_json::from_value(json).unwrap();
        assert_eq!(
            PrivacyRules::from_td(&parsed.rules).restrict_users,
            vec![42]
        );
    }

    #[test]
    fn finding_by_phone_number_has_no_nobody() {
        assert!(!supports_nobody(
            &UserPrivacySetting::AllowFindingByPhoneNumber
        ));
        assert!(supports_nobody(&UserPrivacySetting::ShowStatus));
        assert!(!supports_exceptions(
            &UserPrivacySetting::AllowFindingByPhoneNumber
        ));
        assert!(supports_exceptions(&UserPrivacySetting::AllowCalls));
    }
}

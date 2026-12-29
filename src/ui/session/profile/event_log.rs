//! The "recent actions" log of a supergroup or channel: a simple list of
//! what administrators and members did in the last 48 hours.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::helpers::GroupKind;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Events requested per page; `getChatEventLog` allows up to 100.
const PAGE_SIZE: i32 = 50;

fn on_off(enabled: bool) -> String {
    if enabled {
        gettext("on")
    } else {
        gettext("off")
    }
}

/// Describes how a member's status changed ("promoted", the changed rights,
/// "restricted", "banned", …).
fn describe_status_change(
    name: &str,
    old: &tdlib::enums::ChatMemberStatus,
    new: &tdlib::enums::ChatMemberStatus,
    kind: GroupKind,
) -> String {
    use tdlib::enums::ChatMemberStatus::*;

    match (old, new) {
        (Administrator(old), Administrator(new)) => {
            let changes: Vec<(String, bool)> = helpers::admin_right_changes(&old.rights, &new.rights)
                .into_iter()
                .map(|(right, enabled)| (right.label(kind), enabled))
                .collect();
            gettext_f(
                "changed the admin rights of {name} ({changes})",
                &[
                    ("name", name),
                    ("changes", &helpers::describe_changes(&changes)),
                ],
            )
        }
        (_, Administrator(_)) => gettext_f("promoted {name} to admin", &[("name", name)]),
        (Administrator(_), Member(_)) => gettext_f("dismissed admin {name}", &[("name", name)]),
        (old, Restricted(new)) => {
            let before = match old {
                Restricted(old) => old.permissions.clone(),
                _ => helpers::all_permissions(),
            };
            let changes: Vec<(String, bool)> =
                helpers::permission_changes(&before, &new.permissions)
                    .into_iter()
                    .filter(|(permission, _)| permission.applies_to(kind))
                    .map(|(permission, enabled)| (permission.label(), enabled))
                    .collect();
            gettext_f(
                "restricted {name} ({changes})",
                &[
                    ("name", name),
                    ("changes", &helpers::describe_changes(&changes)),
                ],
            )
        }
        (_, Banned(_)) => gettext_f("banned {name}", &[("name", name)]),
        (Banned(_), _) => gettext_f("unbanned {name}", &[("name", name)]),
        (Restricted(_), _) => gettext_f("lifted the restrictions of {name}", &[("name", name)]),
        (_, Creator(_)) => gettext_f("made {name} the owner", &[("name", name)]),
        (_, Member(_)) => gettext_f("added {name}", &[("name", name)]),
        (_, Left) => gettext_f("removed {name}", &[("name", name)]),
    }
}

/// One line describing an event. `user_name` resolves user identifiers and
/// `sender_name` message senders.
pub(crate) fn describe_event(
    action: &tdlib::enums::ChatEventAction,
    kind: GroupKind,
    user_name: &dyn Fn(i64) -> String,
    sender_name: &dyn Fn(&tdlib::enums::MessageSender) -> String,
) -> String {
    use tdlib::enums::ChatEventAction::*;

    match action {
        ChatEventMessageEdited(_) => gettext("edited a message"),
        ChatEventMessageDeleted(data) => gettext_f(
            "deleted a message from {name}",
            &[("name", &sender_name(&data.message.sender_id))],
        ),
        ChatEventMessagePinned(_) => gettext("pinned a message"),
        ChatEventMessageUnpinned(_) => gettext("unpinned a message"),
        ChatEventPollStopped(_) => gettext("stopped a poll"),
        ChatEventMemberJoined => gettext("joined"),
        ChatEventMemberJoinedByInviteLink(data) => gettext_f(
            "joined via the invite link {link}",
            &[("link", helpers::display_link(&data.invite_link.invite_link))],
        ),
        ChatEventMemberJoinedByRequest(data) => gettext_f(
            "joined after approval by {name}",
            &[("name", &user_name(data.approver_user_id))],
        ),
        ChatEventMemberInvited(data) => {
            gettext_f("added {name}", &[("name", &user_name(data.user_id))])
        }
        ChatEventMemberLeft => gettext("left"),
        ChatEventMemberPromoted(data) => describe_status_change(
            &user_name(data.user_id),
            &data.old_status,
            &data.new_status,
            kind,
        ),
        ChatEventMemberRestricted(data) => describe_status_change(
            &sender_name(&data.member_id),
            &data.old_status,
            &data.new_status,
            kind,
        ),
        ChatEventMemberTagChanged(data) => gettext_f(
            "changed the tag of {name} to “{tag}”",
            &[("name", &user_name(data.user_id)), ("tag", &data.new_tag)],
        ),
        ChatEventMemberSubscriptionExtended(_) => gettext("extended a subscription"),
        ChatEventAvailableReactionsChanged(_) => gettext("changed the available reactions"),
        ChatEventBackgroundChanged(_) => gettext("changed the chat background"),
        ChatEventDescriptionChanged(data) => gettext_f(
            "changed the description to “{text}”",
            &[("text", &data.new_description)],
        ),
        ChatEventEmojiStatusChanged(_) => gettext("changed the emoji status"),
        ChatEventLinkedChatChanged(_) => gettext("changed the linked chat"),
        ChatEventLocationChanged(_) => gettext("changed the location"),
        ChatEventMessageAutoDeleteTimeChanged(data) => gettext_f(
            "set the auto-delete timer to {time}",
            &[(
                "time",
                &helpers::duration_option_label(data.new_message_auto_delete_time),
            )],
        ),
        ChatEventPermissionsChanged(data) => {
            let changes: Vec<(String, bool)> =
                helpers::permission_changes(&data.old_permissions, &data.new_permissions)
                    .into_iter()
                    .map(|(permission, enabled)| (permission.label(), enabled))
                    .collect();
            gettext_f(
                "changed the default permissions ({changes})",
                &[("changes", &helpers::describe_changes(&changes))],
            )
        }
        ChatEventPhotoChanged(_) => gettext("changed the photo"),
        ChatEventSlowModeDelayChanged(data) => gettext_f(
            "set slow mode to {time}",
            &[(
                "time",
                &helpers::duration_option_label(data.new_slow_mode_delay),
            )],
        ),
        ChatEventStickerSetChanged(_) => gettext("changed the sticker set"),
        ChatEventCustomEmojiStickerSetChanged(_) => gettext("changed the emoji set"),
        ChatEventTitleChanged(data) => {
            gettext_f("renamed the chat to “{title}”", &[("title", &data.new_title)])
        }
        ChatEventUsernameChanged(data) => {
            if data.new_username.is_empty() {
                gettext("removed the public link")
            } else {
                gettext_f(
                    "changed the public link to {link}",
                    &[(
                        "link",
                        helpers::display_link(&helpers::username_link(&data.new_username)),
                    )],
                )
            }
        }
        ChatEventActiveUsernamesChanged(_) => gettext("changed the list of public links"),
        ChatEventAccentColorChanged(_) => gettext("changed the name colour"),
        ChatEventProfileAccentColorChanged(_) => gettext("changed the profile colour"),
        ChatEventHasProtectedContentToggled(data) => gettext_f(
            "turned content protection {state}",
            &[("state", &on_off(data.has_protected_content))],
        ),
        ChatEventInvitesToggled(data) => gettext_f(
            "turned member invitations {state}",
            &[("state", &on_off(data.can_invite_users))],
        ),
        ChatEventIsAllHistoryAvailableToggled(data) => gettext_f(
            "turned chat history for new members {state}",
            &[("state", &on_off(data.is_all_history_available))],
        ),
        ChatEventHasAggressiveAntiSpamEnabledToggled(_) => {
            gettext("changed the aggressive anti-spam setting")
        }
        ChatEventSignMessagesToggled(data) => gettext_f(
            "turned message signatures {state}",
            &[("state", &on_off(data.sign_messages))],
        ),
        ChatEventShowMessageSenderToggled(_) => gettext("changed whether authors are shown"),
        ChatEventAutomaticTranslationToggled(_) => gettext("changed automatic translation"),
        ChatEventInviteLinkEdited(_) => gettext("edited an invite link"),
        ChatEventInviteLinkRevoked(data) => gettext_f(
            "revoked the invite link {link}",
            &[("link", helpers::display_link(&data.invite_link.invite_link))],
        ),
        ChatEventInviteLinkDeleted(_) => gettext("deleted an invite link"),
        ChatEventVideoChatCreated(_) => gettext("started a video chat"),
        ChatEventVideoChatEnded(_) => gettext("ended the video chat"),
        ChatEventVideoChatMuteNewParticipantsToggled(_) => {
            gettext("changed whether new video chat participants are muted")
        }
        ChatEventVideoChatParticipantIsMutedToggled(_) => {
            gettext("muted or unmuted a video chat participant")
        }
        ChatEventVideoChatParticipantVolumeLevelChanged(_) => {
            gettext("changed the volume of a video chat participant")
        }
        ChatEventIsForumToggled(data) => {
            gettext_f("turned topics {state}", &[("state", &on_off(data.is_forum))])
        }
        ChatEventForumTopicCreated(data) => gettext_f(
            "created the topic “{name}”",
            &[("name", &data.topic_info.name)],
        ),
        ChatEventForumTopicEdited(_) => gettext("edited a topic"),
        ChatEventForumTopicToggleIsClosed(_) => gettext("closed or reopened a topic"),
        ChatEventForumTopicToggleIsHidden(_) => gettext("hid or unhid the General topic"),
        ChatEventForumTopicDeleted(_) => gettext("deleted a topic"),
        ChatEventForumTopicPinned(_) => gettext("pinned or unpinned a topic"),
    }
}

pub(crate) fn event_log_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Recent Actions"));
    let kind = super::group_kind(chat).unwrap_or(GroupKind::Channel);

    let group = adw::PreferencesGroup::builder()
        .description(gettext(
            "Actions taken by members and administrators in the last 48 hours.",
        ))
        .build();
    prefs.add(&group);
    let more_group = adw::PreferencesGroup::new();
    let more = super::button_row(&gettext("Load More"), false);
    more_group.add(&more);
    more_group.set_visible(false);
    prefs.add(&more_group);

    // Identifier of the oldest event shown; the next page continues there.
    let last_event_id = Rc::new(Cell::new(0i64));
    let load = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        group,
        #[weak]
        more_group,
        move || {
            let (chat_id, client_id) = (chat.id(), nav.client_id());
            let (nav, last_event_id) = (nav.clone(), last_event_id.clone());
            utils::spawn(async move {
                let result = tdlib::functions::get_chat_event_log(
                    chat_id,
                    String::new(),
                    last_event_id.get(),
                    PAGE_SIZE,
                    None,
                    vec![],
                    client_id,
                )
                .await;
                let events = match result {
                    Ok(tdlib::enums::ChatEvents::ChatEvents(events)) => events.events,
                    Err(e) => {
                        nav.error(&e);
                        return;
                    }
                };

                let session = nav.session().clone();
                let user_name =
                    |user_id: i64| strings::user_display_name(&session.user_or_fetch(user_id), true);
                let sender_name = |sender: &tdlib::enums::MessageSender| {
                    strings::message_sender(&model::MessageSender::new(&session, sender), true)
                };

                more_group.set_visible(events.len() as i32 >= PAGE_SIZE);
                if events.is_empty() && last_event_id.get() == 0 {
                    group.set_description(Some(&gettext(
                        "No actions were taken in the last 48 hours.",
                    )));
                }
                for event in events {
                    last_event_id.set(event.id);
                    let actor = model::MessageSender::new(&session, &event.member_id);
                    let avatar = ui::Avatar::new();
                    avatar.set_size(32);
                    avatar.set_item(Some(match &actor {
                        model::MessageSender::User(user) => user.clone().upcast(),
                        model::MessageSender::Chat(chat) => chat.clone().upcast(),
                    }));
                    let row = adw::ActionRow::builder()
                        .title(strings::message_sender(&actor, true))
                        .subtitle(format!(
                            "{}\n{}",
                            describe_event(&event.action, kind, &user_name, &sender_name),
                            super::date_time_text(event.date)
                        ))
                        .use_markup(false)
                        .subtitle_lines(4)
                        .build();
                    row.add_prefix(&avatar);
                    group.add(&row);
                }
            });
        }
    ));
    load();
    more.connect_activated(move |_| load());

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: GroupKind = GroupKind::Supergroup { is_forum: false };

    fn describe(action: tdlib::enums::ChatEventAction) -> String {
        describe_event(&action, GROUP, &|id| format!("user{id}"), &|_| {
            "sender".to_owned()
        })
    }

    #[test]
    fn simple_events() {
        use tdlib::enums::ChatEventAction::*;
        assert_eq!(describe(ChatEventMemberJoined), "joined");
        assert_eq!(
            describe(ChatEventTitleChanged(tdlib::types::ChatEventTitleChanged {
                old_title: "A".into(),
                new_title: "B".into(),
            })),
            "renamed the chat to “B”"
        );
        assert_eq!(
            describe(ChatEventSlowModeDelayChanged(
                tdlib::types::ChatEventSlowModeDelayChanged {
                    old_slow_mode_delay: 0,
                    new_slow_mode_delay: 30,
                }
            )),
            "set slow mode to 30 seconds"
        );
        assert_eq!(
            describe(ChatEventUsernameChanged(
                tdlib::types::ChatEventUsernameChanged {
                    old_username: "old".into(),
                    new_username: String::new(),
                }
            )),
            "removed the public link"
        );
    }

    #[test]
    fn promotions_list_the_changed_rights() {
        use tdlib::enums::ChatMemberStatus;

        let member = ChatMemberStatus::Member(Default::default());
        let old_rights = helpers::default_admin_rights(GROUP);
        let mut new_rights = old_rights.clone();
        new_rights.can_pin_messages = false;
        let admin = |rights| {
            ChatMemberStatus::Administrator(tdlib::types::ChatMemberStatusAdministrator {
                can_be_edited: true,
                rights,
            })
        };

        assert_eq!(
            describe_status_change("Ann", &member, &admin(old_rights.clone()), GROUP),
            "promoted Ann to admin"
        );
        assert_eq!(
            describe_status_change("Ann", &admin(old_rights.clone()), &admin(new_rights), GROUP),
            "changed the admin rights of Ann (Pin Messages: off)"
        );
        assert_eq!(
            describe_status_change("Ann", &admin(old_rights), &member, GROUP),
            "dismissed admin Ann"
        );
    }

    #[test]
    fn restrictions_and_bans() {
        use tdlib::enums::ChatMemberStatus;

        let member = ChatMemberStatus::Member(Default::default());
        let mut permissions = helpers::all_permissions();
        permissions.can_send_polls = false;
        let restricted = ChatMemberStatus::Restricted(tdlib::types::ChatMemberStatusRestricted {
            is_member: true,
            restricted_until_date: 0,
            permissions,
        });
        let banned = ChatMemberStatus::Banned(Default::default());

        assert_eq!(
            describe_status_change("Bob", &member, &restricted, GROUP),
            "restricted Bob (Send Polls: off)"
        );
        assert_eq!(
            describe_status_change("Bob", &restricted, &member, GROUP),
            "lifted the restrictions of Bob"
        );
        assert_eq!(
            describe_status_change("Bob", &member, &banned, GROUP),
            "banned Bob"
        );
        assert_eq!(
            describe_status_change("Bob", &banned, &ChatMemberStatus::Left, GROUP),
            "unbanned Bob"
        );
    }
}

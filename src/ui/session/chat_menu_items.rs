//! Which entries the chat-level menus offer and in which order: the chat
//! header's menu, the chat list's row menu and the forum topic's menu.
//!
//! The reference is Telegram for Android (`ChatActivity.createView` and
//! `checkActionBarMenu`, `DialogsActivity.updateCounters`,
//! `TopicsFragment.chekActionMode`). Everything here is a plain function of
//! the chat's kind, the user's role in it and a few facts, so each menu can
//! be checked without a chat at hand.

/// What the chat is, as far as the menus tell chats apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ChatKind {
    /// The chat with oneself.
    SavedMessages,
    #[default]
    User,
    Bot,
    Secret,
    BasicGroup,
    Supergroup,
    Channel,
}

impl ChatKind {
    fn is_group_or_channel(self) -> bool {
        matches!(self, Self::BasicGroup | Self::Supergroup | Self::Channel)
    }
}

/// The user's standing in a group or channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Role {
    Owner,
    Admin,
    #[default]
    Member,
    /// Left, removed or never joined.
    Outside,
}

/// The contact entry of a private chat's header menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ContactEntry {
    #[default]
    None,
    Add,
    ShareMine,
}

/// What TDLib's `chat.action_bar` says about a private chat, as far as the
/// contact entry depends on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ContactBar {
    #[default]
    None,
    /// `chatActionBarAddContact` and `chatActionBarReportAddBlock`.
    AddContact,
    /// `chatActionBarSharePhoneNumber`.
    SharePhoneNumber,
}

/// The contact entry for a chat with a user: "Add to contacts" while the
/// chat's bar offers that, "Share my contact" for everyone else who is not a
/// contact yet (`ChatActivity.updateTopPanel`).
pub(crate) fn contact_entry(bar: ContactBar, is_contact: bool, is_service: bool) -> ContactEntry {
    match bar {
        ContactBar::AddContact if !is_contact => ContactEntry::Add,
        ContactBar::SharePhoneNumber => ContactEntry::ShareMine,
        _ if !is_contact && !is_service => ContactEntry::ShareMine,
        _ => ContactEntry::None,
    }
}

/// Everything the header menu depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct HeaderFacts {
    pub(crate) kind: ChatKind,
    pub(crate) role: Role,
    pub(crate) muted: bool,
    /// The group or channel has a public username.
    pub(crate) is_public: bool,
    pub(crate) is_forum: bool,
    /// The forum is shown as one chat, so "View as topics" has an effect.
    pub(crate) forum_as_chat: bool,
    pub(crate) contact: ContactEntry,
    /// `userFullInfo.can_be_called`.
    pub(crate) can_call: bool,
    /// `userFullInfo.supports_video_calls`.
    pub(crate) can_video_call: bool,
    pub(crate) is_premium: bool,
    /// The bot lists a `/settings` command.
    pub(crate) bot_has_settings: bool,
    /// The bot lists a `/help` command.
    pub(crate) bot_has_help: bool,
    /// A support account cannot be reported.
    pub(crate) is_support: bool,
    /// The "Replies" service chat has no menu of its own.
    pub(crate) is_replies: bool,
    /// Saved Messages holds topics, so it can be viewed as chats.
    pub(crate) has_saved_topics: bool,
    /// A secret chat whose key exchange has finished.
    pub(crate) secret_ready: bool,
    /// A secret chat that is not closed yet.
    pub(crate) secret_open: bool,
    /// `can_manage_video_chats`.
    pub(crate) can_start_video_chat: bool,
    pub(crate) has_scheduled: bool,
    /// The pinned message bar was hidden by the user.
    pub(crate) pinned_hidden: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeaderItem {
    ViewAsChats,
    /// Opens the mute choices.
    Mute,
    /// A muted chat is unmuted at once, without the choices.
    Unmute,
    Call,
    VideoCall,
    Search,
    BoostChannel,
    BoostGroup,
    Report,
    AddToContacts,
    ShareMyContact,
    SetSelfDestructTimer,
    ViewAsTopics,
    ClearHistory,
    LeaveGroup,
    LeaveChannel,
    DeleteAndLeaveGroup,
    BotSettings,
    BotHelp,
    ReportBot,
    DeleteAndBlock,
    DeleteChat,
    // What Android keeps elsewhere (the profile, the composer) and this
    // application reaches from the header.
    StartVideoChat,
    ScheduledMessages,
    ShowPinnedPanel,
    EncryptionKey,
    CloseSecretChat,
}

/// Entries Android draws in red.
pub(crate) fn header_item_is_destructive(item: HeaderItem) -> bool {
    matches!(item, HeaderItem::ReportBot | HeaderItem::DeleteAndBlock)
}

/// The header menu as groups of entries; a gap separates the groups.
pub(crate) fn header_groups(facts: &HeaderFacts) -> Vec<Vec<HeaderItem>> {
    use HeaderItem::*;

    if facts.is_replies {
        return Vec::new();
    }
    let kind = facts.kind;
    let outside = kind.is_group_or_channel() && facts.role == Role::Outside;
    let manages = matches!(facts.role, Role::Owner | Role::Admin);

    let mut top = Vec::new();
    if kind == ChatKind::SavedMessages {
        if facts.has_saved_topics {
            top.push(ViewAsChats);
        }
    } else if !outside {
        top.push(if facts.muted { Unmute } else { Mute });
    }

    let mut main = Vec::new();
    if matches!(kind, ChatKind::User | ChatKind::Secret) && facts.can_call {
        main.push(Call);
        if facts.can_video_call {
            main.push(VideoCall);
        }
    }
    if kind.is_group_or_channel() && facts.can_start_video_chat && !outside {
        main.push(StartVideoChat);
    }
    main.push(Search);
    if matches!(kind, ChatKind::Supergroup | ChatKind::Channel) && (facts.is_premium || manages) {
        main.push(if kind == ChatKind::Channel {
            BoostChannel
        } else {
            BoostGroup
        });
    }
    if kind.is_group_or_channel() && !manages {
        main.push(Report);
    }
    if matches!(kind, ChatKind::User | ChatKind::Bot | ChatKind::Secret) {
        match facts.contact {
            ContactEntry::Add => main.push(AddToContacts),
            ContactEntry::ShareMine => main.push(ShareMyContact),
            ContactEntry::None => {}
        }
    }
    if kind == ChatKind::Secret {
        if facts.secret_ready {
            main.push(SetSelfDestructTimer);
            main.push(EncryptionKey);
        }
        if facts.secret_open {
            main.push(CloseSecretChat);
        }
    }
    if facts.is_forum && facts.forum_as_chat {
        main.push(ViewAsTopics);
    }
    if facts.has_scheduled {
        main.push(ScheduledMessages);
    }
    if facts.pinned_hidden {
        main.push(ShowPinnedPanel);
    }
    // A channel's history and a public group's history are the same for
    // everyone: only its owner may clear them, by deleting the chat.
    let clears = match kind {
        ChatKind::Channel => false,
        ChatKind::Supergroup => !facts.is_public,
        _ => true,
    };
    if clears {
        main.push(ClearHistory);
    }
    match kind {
        ChatKind::Supergroup | ChatKind::Channel => {
            // The owner cannot leave from here: the profile deletes the chat.
            if facts.role != Role::Owner && !outside {
                main.push(if kind == ChatKind::Channel {
                    LeaveChannel
                } else {
                    LeaveGroup
                });
            }
        }
        ChatKind::BasicGroup => main.push(DeleteAndLeaveGroup),
        ChatKind::Bot => {
            if facts.bot_has_settings {
                main.push(BotSettings);
            }
            if facts.bot_has_help {
                main.push(BotHelp);
            }
            if !facts.is_support {
                main.push(ReportBot);
            }
            main.push(DeleteAndBlock);
        }
        ChatKind::SavedMessages | ChatKind::User | ChatKind::Secret => main.push(DeleteChat),
    }

    [top, main]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
}

/// The choices behind "Mute", top to bottom.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MuteItem {
    DisableSound,
    EnableSound,
    ForOneHour,
    /// Asks for the period.
    ForPeriod,
    Forever,
}

pub(crate) fn mute_items(sound_enabled: bool) -> Vec<MuteItem> {
    vec![
        if sound_enabled {
            MuteItem::DisableSound
        } else {
            MuteItem::EnableSound
        },
        MuteItem::ForOneHour,
        MuteItem::ForPeriod,
        MuteItem::Forever,
    ]
}

/// What the chat list's row menu depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct ListFacts {
    pub(crate) kind: ChatKind,
    pub(crate) is_public: bool,
    pub(crate) pinned: bool,
    pub(crate) muted: bool,
    pub(crate) archived: bool,
    /// Unread messages or the unread mark.
    pub(crate) unread: bool,
    /// The Telegram service notifications chat.
    pub(crate) is_service: bool,
    pub(crate) is_support: bool,
    pub(crate) is_blocked: bool,
    /// The list shown is a folder, so the chat can be taken out of it.
    pub(crate) in_folder: bool,
    /// The account has folders the chat can be added to.
    pub(crate) has_folders: bool,
    pub(crate) has_history: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ListItem {
    Pin,
    Unpin,
    Mute,
    Unmute,
    Archive,
    Unarchive,
    Delete,
    AddToFolder,
    RemoveFromFolder,
    MarkAsRead,
    MarkAsUnread,
    ClearHistory,
    BlockUser,
    UnblockUser,
}

/// The row menu: the four actions of Android's selection bar, then the
/// entries of its overflow menu.
pub(crate) fn list_groups(facts: &ListFacts) -> Vec<Vec<ListItem>> {
    use ListItem::*;

    let own = facts.kind == ChatKind::SavedMessages;
    let mut bar = vec![if facts.pinned { Unpin } else { Pin }];
    if !own {
        bar.push(if facts.muted { Unmute } else { Mute });
    }
    if facts.archived {
        bar.push(Unarchive);
    } else if !own && !facts.is_service {
        bar.push(Archive);
    }
    bar.push(Delete);

    let mut more = Vec::new();
    if facts.has_folders && !facts.archived {
        more.push(AddToFolder);
    }
    if facts.in_folder {
        more.push(RemoveFromFolder);
    }
    more.push(if facts.unread { MarkAsRead } else { MarkAsUnread });
    let clears = match facts.kind {
        ChatKind::Channel => false,
        ChatKind::Supergroup => !facts.is_public,
        _ => true,
    };
    if clears && facts.has_history {
        more.push(ClearHistory);
    }
    if matches!(facts.kind, ChatKind::User | ChatKind::Bot) && !facts.is_support && !facts.is_service
    {
        more.push(if facts.is_blocked { UnblockUser } else { BlockUser });
    }

    [bar, more]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
}

/// What deleting a chat from the list means, for the question asked first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Removal {
    /// Private, secret and Saved Messages chats, and chats already left.
    DeleteChat,
    LeaveGroup,
    LeaveChannel,
}

pub(crate) fn removal(kind: ChatKind, role: Role) -> Removal {
    match kind {
        ChatKind::BasicGroup | ChatKind::Supergroup if role != Role::Outside => Removal::LeaveGroup,
        ChatKind::Channel if role != Role::Outside => Removal::LeaveChannel,
        _ => Removal::DeleteChat,
    }
}

/// What the menu of a forum topic depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct TopicFacts {
    /// `can_manage_topics` as an administrator (the owner has it).
    pub(crate) can_manage_topics: bool,
    /// `can_delete_messages`.
    pub(crate) can_delete_messages: bool,
    /// The user created the topic.
    pub(crate) is_mine: bool,
    pub(crate) is_general: bool,
    pub(crate) is_hidden: bool,
    pub(crate) is_closed: bool,
    pub(crate) is_pinned: bool,
    pub(crate) is_muted: bool,
    pub(crate) unread: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TopicItem {
    Pin,
    Unpin,
    Mute,
    Unmute,
    MarkAsRead,
    Close,
    Reopen,
    Edit,
    HideGeneral,
    ShowGeneral,
    Delete,
}

pub(crate) fn topic_groups(facts: &TopicFacts) -> Vec<Vec<TopicItem>> {
    use TopicItem::*;

    // One's own topic can be renamed and closed without being an admin.
    let manages_this = facts.can_manage_topics || facts.is_mine;

    let mut main = Vec::new();
    // Pinning reorders the list for everyone: admins only.
    if facts.can_manage_topics && !facts.is_hidden {
        main.push(if facts.is_pinned { Unpin } else { Pin });
    }
    main.push(if facts.is_muted { Unmute } else { Mute });
    if facts.unread {
        main.push(MarkAsRead);
    }
    if manages_this {
        if !facts.is_hidden {
            main.push(if facts.is_closed { Reopen } else { Close });
        }
        main.push(Edit);
        if facts.is_general {
            main.push(if facts.is_hidden {
                ShowGeneral
            } else {
                HideGeneral
            });
        }
    }

    let mut danger = Vec::new();
    // General is the chat itself and cannot be deleted.
    if !facts.is_general && (facts.can_delete_messages || facts.is_mine) {
        danger.push(Delete);
    }

    [main, danger]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
}

/// What the profile's row of action buttons depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct ProfileFacts {
    pub(crate) kind: ChatKind,
    pub(crate) role: Role,
    /// `userFullInfo.can_be_called`.
    pub(crate) can_call: bool,
    /// `userFullInfo.supports_video_calls`.
    pub(crate) can_video_call: bool,
    /// The channel has a discussion group.
    pub(crate) has_discussion: bool,
    pub(crate) is_blocked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ProfileButton {
    Message,
    /// Mute or unmute, by the chat's state.
    Mute,
    Call,
    Video,
    Join,
    Report,
    Discuss,
    Leave,
    /// Stops (blocks) a bot.
    Stop,
    /// Unblocks a stopped bot.
    Restart,
}

/// The profile's action buttons, left to right, as Android's
/// `ProfileActionsView.applyVisibleActions`.
pub(crate) fn profile_buttons(facts: &ProfileFacts) -> Vec<ProfileButton> {
    use ProfileButton::*;

    let outside = facts.role == Role::Outside;
    let mut buttons = Vec::new();
    match facts.kind {
        ChatKind::SavedMessages => buttons.push(Message),
        ChatKind::User | ChatKind::Secret => {
            buttons.extend([Message, Mute]);
            if facts.can_call {
                buttons.push(Call);
                if facts.can_video_call {
                    buttons.push(Video);
                }
            }
        }
        ChatKind::Bot => {
            buttons.extend([Message, Mute]);
            buttons.push(if facts.is_blocked { Restart } else { Stop });
        }
        ChatKind::Channel => {
            if outside {
                buttons.extend([Join, Report]);
            } else {
                buttons.push(Mute);
                if facts.has_discussion {
                    buttons.push(Discuss);
                }
                if facts.role != Role::Owner {
                    buttons.push(Leave);
                }
            }
        }
        ChatKind::Supergroup => {
            if outside {
                buttons.extend([Join, Report]);
            } else {
                buttons.extend([Message, Mute]);
                if facts.role != Role::Owner {
                    buttons.push(Leave);
                }
            }
        }
        ChatKind::BasicGroup => {
            buttons.push(Message);
            // A basic group is joined by invitation only.
            if !outside {
                buttons.extend([Mute, Leave]);
            }
        }
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(kind: ChatKind, role: Role) -> Vec<ProfileButton> {
        profile_buttons(&ProfileFacts {
            kind,
            role,
            ..Default::default()
        })
    }

    #[test]
    fn a_person_is_messaged_muted_and_called() {
        use ProfileButton::*;
        let mut facts = ProfileFacts {
            kind: ChatKind::User,
            ..Default::default()
        };
        assert_eq!(profile_buttons(&facts), [Message, Mute]);
        facts.can_call = true;
        assert_eq!(profile_buttons(&facts), [Message, Mute, Call]);
        facts.can_video_call = true;
        assert_eq!(profile_buttons(&facts), [Message, Mute, Call, Video]);
        assert_eq!(profile(ChatKind::Secret, Role::Member), [Message, Mute]);
        assert_eq!(profile(ChatKind::SavedMessages, Role::Member), [Message]);
    }

    #[test]
    fn a_bot_is_stopped_or_restarted() {
        use ProfileButton::*;
        let mut facts = ProfileFacts {
            kind: ChatKind::Bot,
            can_call: true,
            ..Default::default()
        };
        assert_eq!(profile_buttons(&facts), [Message, Mute, Stop]);
        facts.is_blocked = true;
        assert_eq!(profile_buttons(&facts), [Message, Mute, Restart]);
    }

    #[test]
    fn a_channel_has_no_message_button() {
        use ProfileButton::*;
        assert_eq!(profile(ChatKind::Channel, Role::Member), [Mute, Leave]);
        assert_eq!(profile(ChatKind::Channel, Role::Admin), [Mute, Leave]);
        assert_eq!(profile(ChatKind::Channel, Role::Owner), [Mute]);
        assert_eq!(profile(ChatKind::Channel, Role::Outside), [Join, Report]);
        let discussed = ProfileFacts {
            kind: ChatKind::Channel,
            has_discussion: true,
            ..Default::default()
        };
        assert_eq!(profile_buttons(&discussed), [Mute, Discuss, Leave]);
    }

    #[test]
    fn a_group_by_membership() {
        use ProfileButton::*;
        assert_eq!(
            profile(ChatKind::Supergroup, Role::Member),
            [Message, Mute, Leave]
        );
        assert_eq!(profile(ChatKind::Supergroup, Role::Owner), [Message, Mute]);
        assert_eq!(profile(ChatKind::Supergroup, Role::Outside), [Join, Report]);
        assert_eq!(
            profile(ChatKind::BasicGroup, Role::Owner),
            [Message, Mute, Leave]
        );
        assert_eq!(profile(ChatKind::BasicGroup, Role::Outside), [Message]);
    }

    fn header(facts: HeaderFacts) -> Vec<HeaderItem> {
        header_groups(&facts).concat()
    }

    fn group(kind: ChatKind, role: Role) -> HeaderFacts {
        HeaderFacts {
            kind,
            role,
            ..Default::default()
        }
    }

    #[test]
    fn a_private_chat_lists_calls_search_contact_clear_and_delete() {
        use HeaderItem::*;
        let facts = HeaderFacts {
            kind: ChatKind::User,
            can_call: true,
            can_video_call: true,
            contact: ContactEntry::Add,
            ..Default::default()
        };
        assert_eq!(
            header_groups(&facts),
            [
                vec![Mute],
                vec![Call, VideoCall, Search, AddToContacts, ClearHistory, DeleteChat]
            ]
        );
    }

    #[test]
    fn calls_follow_what_the_user_allows() {
        use HeaderItem::*;
        let mut facts = HeaderFacts {
            kind: ChatKind::User,
            ..Default::default()
        };
        assert!(!header(facts).contains(&Call));
        facts.can_call = true;
        let shown = header(facts);
        assert!(shown.contains(&Call));
        assert!(!shown.contains(&VideoCall));
    }

    #[test]
    fn a_muted_chat_is_unmuted_at_once() {
        let mut facts = group(ChatKind::Supergroup, Role::Member);
        facts.muted = true;
        assert_eq!(header_groups(&facts)[0], [HeaderItem::Unmute]);
    }

    #[test]
    fn saved_messages_have_no_mute_and_view_as_chats_only_with_topics() {
        use HeaderItem::*;
        let mut facts = HeaderFacts {
            kind: ChatKind::SavedMessages,
            ..Default::default()
        };
        assert_eq!(header(facts), [Search, ClearHistory, DeleteChat]);
        facts.has_saved_topics = true;
        assert_eq!(
            header_groups(&facts),
            [vec![ViewAsChats], vec![Search, ClearHistory, DeleteChat]]
        );
    }

    #[test]
    fn a_bot_ends_with_its_commands_report_and_block() {
        use HeaderItem::*;
        let mut facts = HeaderFacts {
            kind: ChatKind::Bot,
            contact: ContactEntry::ShareMine,
            bot_has_settings: true,
            bot_has_help: true,
            ..Default::default()
        };
        assert_eq!(
            header(facts),
            [
                Mute,
                Search,
                ShareMyContact,
                ClearHistory,
                BotSettings,
                BotHelp,
                ReportBot,
                DeleteAndBlock
            ]
        );
        facts.bot_has_settings = false;
        facts.bot_has_help = false;
        facts.is_support = true;
        assert_eq!(
            header(facts),
            [Mute, Search, ShareMyContact, ClearHistory, DeleteAndBlock]
        );
        assert!(header_item_is_destructive(ReportBot));
        assert!(header_item_is_destructive(DeleteAndBlock));
        assert!(!header_item_is_destructive(DeleteChat));
    }

    #[test]
    fn a_secret_chat_adds_its_timer_and_key() {
        use HeaderItem::*;
        let facts = HeaderFacts {
            kind: ChatKind::Secret,
            secret_ready: true,
            secret_open: true,
            ..Default::default()
        };
        assert_eq!(
            header(facts),
            [
                Mute,
                Search,
                SetSelfDestructTimer,
                EncryptionKey,
                CloseSecretChat,
                ClearHistory,
                DeleteChat
            ]
        );
    }

    #[test]
    fn a_basic_group_is_deleted_and_left_by_everyone() {
        use HeaderItem::*;
        assert_eq!(
            header(group(ChatKind::BasicGroup, Role::Member)),
            [Mute, Search, Report, ClearHistory, DeleteAndLeaveGroup]
        );
        assert_eq!(
            header(group(ChatKind::BasicGroup, Role::Owner)),
            [Mute, Search, ClearHistory, DeleteAndLeaveGroup]
        );
    }

    #[test]
    fn a_supergroup_by_role() {
        use HeaderItem::*;
        assert_eq!(
            header(group(ChatKind::Supergroup, Role::Member)),
            [Mute, Search, Report, ClearHistory, LeaveGroup]
        );
        assert_eq!(
            header(group(ChatKind::Supergroup, Role::Admin)),
            [Mute, Search, BoostGroup, ClearHistory, LeaveGroup]
        );
        // The owner does not get "Leave Group".
        assert_eq!(
            header(group(ChatKind::Supergroup, Role::Owner)),
            [Mute, Search, BoostGroup, ClearHistory]
        );
        // Someone looking in from outside can neither mute nor leave.
        assert_eq!(
            header(group(ChatKind::Supergroup, Role::Outside)),
            [Search, Report, ClearHistory]
        );
    }

    #[test]
    fn a_public_supergroup_has_no_clear_history() {
        let mut facts = group(ChatKind::Supergroup, Role::Member);
        facts.is_public = true;
        assert!(!header(facts).contains(&HeaderItem::ClearHistory));
    }

    #[test]
    fn a_channel_by_role() {
        use HeaderItem::*;
        assert_eq!(
            header(group(ChatKind::Channel, Role::Member)),
            [Mute, Search, Report, LeaveChannel]
        );
        assert_eq!(
            header(group(ChatKind::Channel, Role::Admin)),
            [Mute, Search, BoostChannel, LeaveChannel]
        );
        assert_eq!(
            header(group(ChatKind::Channel, Role::Owner)),
            [Mute, Search, BoostChannel]
        );
        assert_eq!(
            header(group(ChatKind::Channel, Role::Outside)),
            [Search, Report]
        );
        let mut premium = group(ChatKind::Channel, Role::Member);
        premium.is_premium = true;
        assert!(header(premium).contains(&BoostChannel));
    }

    #[test]
    fn a_forum_shown_as_one_chat_offers_its_topics() {
        let mut facts = group(ChatKind::Supergroup, Role::Member);
        facts.is_forum = true;
        assert!(!header(facts).contains(&HeaderItem::ViewAsTopics));
        facts.forum_as_chat = true;
        assert!(header(facts).contains(&HeaderItem::ViewAsTopics));
    }

    #[test]
    fn video_chats_need_the_right() {
        let mut facts = group(ChatKind::Supergroup, Role::Admin);
        assert!(!header(facts).contains(&HeaderItem::StartVideoChat));
        facts.can_start_video_chat = true;
        assert!(header(facts).contains(&HeaderItem::StartVideoChat));
    }

    #[test]
    fn the_replies_chat_has_no_menu() {
        let facts = HeaderFacts {
            is_replies: true,
            ..Default::default()
        };
        assert!(header_groups(&facts).is_empty());
    }

    #[test]
    fn the_contact_entry_follows_the_chat_bar() {
        use ContactBar as Bar;
        assert_eq!(contact_entry(Bar::AddContact, false, false), ContactEntry::Add);
        assert_eq!(contact_entry(Bar::AddContact, true, false), ContactEntry::None);
        assert_eq!(
            contact_entry(Bar::SharePhoneNumber, true, false),
            ContactEntry::ShareMine
        );
        assert_eq!(contact_entry(Bar::None, false, false), ContactEntry::ShareMine);
        assert_eq!(contact_entry(Bar::None, true, false), ContactEntry::None);
        assert_eq!(contact_entry(Bar::None, false, true), ContactEntry::None);
    }

    #[test]
    fn the_mute_choices_start_with_the_sound() {
        use MuteItem::*;
        assert_eq!(mute_items(true), [DisableSound, ForOneHour, ForPeriod, Forever]);
        assert_eq!(mute_items(false)[0], EnableSound);
    }

    fn list(facts: ListFacts) -> Vec<ListItem> {
        list_groups(&facts).concat()
    }

    #[test]
    fn a_private_chat_in_the_list() {
        use ListItem::*;
        let facts = ListFacts {
            kind: ChatKind::User,
            has_history: true,
            has_folders: true,
            unread: true,
            ..Default::default()
        };
        assert_eq!(
            list_groups(&facts),
            [
                vec![Pin, Mute, Archive, Delete],
                vec![AddToFolder, MarkAsRead, ClearHistory, BlockUser]
            ]
        );
    }

    #[test]
    fn states_flip_the_list_entries() {
        use ListItem::*;
        let facts = ListFacts {
            kind: ChatKind::User,
            pinned: true,
            muted: true,
            archived: true,
            is_blocked: true,
            in_folder: true,
            has_folders: true,
            has_history: true,
            ..Default::default()
        };
        assert_eq!(
            list(facts),
            [
                Unpin,
                Unmute,
                Unarchive,
                Delete,
                RemoveFromFolder,
                MarkAsUnread,
                ClearHistory,
                UnblockUser
            ]
        );
    }

    #[test]
    fn saved_messages_cannot_be_muted_archived_or_blocked() {
        use ListItem::*;
        let facts = ListFacts {
            kind: ChatKind::SavedMessages,
            has_history: true,
            ..Default::default()
        };
        assert_eq!(list(facts), [Pin, Delete, MarkAsUnread, ClearHistory]);
    }

    #[test]
    fn clear_history_is_not_for_channels_and_public_groups() {
        use ListItem::*;
        let mut facts = ListFacts {
            kind: ChatKind::Channel,
            has_history: true,
            ..Default::default()
        };
        assert_eq!(list(facts), [Pin, Mute, Archive, Delete, MarkAsUnread]);
        facts.kind = ChatKind::Supergroup;
        assert!(list(facts).contains(&ClearHistory));
        facts.is_public = true;
        assert!(!list(facts).contains(&ClearHistory));
        facts.kind = ChatKind::BasicGroup;
        assert!(list(facts).contains(&ClearHistory));
        assert!(!list(facts).contains(&BlockUser));
    }

    #[test]
    fn service_and_support_chats_cannot_be_blocked() {
        use ListItem::*;
        let mut facts = ListFacts {
            kind: ChatKind::User,
            is_service: true,
            ..Default::default()
        };
        let shown = list(facts);
        assert!(!shown.contains(&BlockUser));
        assert!(!shown.contains(&Archive));
        facts.is_service = false;
        assert!(list(facts).contains(&Archive));
        facts.is_service = true;
        facts.is_service = false;
        facts.is_support = true;
        assert!(!list(facts).contains(&BlockUser));
        facts.kind = ChatKind::Bot;
        facts.is_support = false;
        assert!(list(facts).contains(&BlockUser));
    }

    #[test]
    fn deleting_asks_by_kind_and_membership() {
        assert_eq!(removal(ChatKind::User, Role::Member), Removal::DeleteChat);
        assert_eq!(removal(ChatKind::Secret, Role::Member), Removal::DeleteChat);
        assert_eq!(removal(ChatKind::BasicGroup, Role::Member), Removal::LeaveGroup);
        assert_eq!(removal(ChatKind::Supergroup, Role::Owner), Removal::LeaveGroup);
        assert_eq!(removal(ChatKind::Channel, Role::Admin), Removal::LeaveChannel);
        assert_eq!(removal(ChatKind::Channel, Role::Outside), Removal::DeleteChat);
        assert_eq!(removal(ChatKind::BasicGroup, Role::Outside), Removal::DeleteChat);
    }

    fn topic(facts: TopicFacts) -> Vec<TopicItem> {
        topic_groups(&facts).concat()
    }

    #[test]
    fn a_member_mutes_and_reads_a_topic() {
        use TopicItem::*;
        let mut facts = TopicFacts::default();
        assert_eq!(topic(facts), [Mute]);
        facts.unread = true;
        facts.is_muted = true;
        assert_eq!(topic(facts), [Unmute, MarkAsRead]);
    }

    #[test]
    fn the_author_manages_and_deletes_their_own_topic_but_does_not_pin() {
        use TopicItem::*;
        let facts = TopicFacts {
            is_mine: true,
            ..Default::default()
        };
        assert_eq!(topic_groups(&facts), [vec![Mute, Close, Edit], vec![Delete]]);
    }

    #[test]
    fn an_admin_with_manage_topics_pins_and_closes_but_needs_delete_messages() {
        use TopicItem::*;
        let mut facts = TopicFacts {
            can_manage_topics: true,
            is_closed: true,
            is_pinned: true,
            ..Default::default()
        };
        assert_eq!(topic(facts), [Unpin, Mute, Reopen, Edit]);
        facts.can_delete_messages = true;
        assert_eq!(topic(facts), [Unpin, Mute, Reopen, Edit, Delete]);
    }

    #[test]
    fn delete_messages_alone_deletes_only() {
        use TopicItem::*;
        let facts = TopicFacts {
            can_delete_messages: true,
            ..Default::default()
        };
        assert_eq!(topic(facts), [Mute, Delete]);
    }

    #[test]
    fn general_is_hidden_by_managers_and_never_deleted() {
        use TopicItem::*;
        let mut facts = TopicFacts {
            is_general: true,
            can_delete_messages: true,
            ..Default::default()
        };
        assert_eq!(topic(facts), [Mute]);
        facts.can_manage_topics = true;
        assert_eq!(topic(facts), [Pin, Mute, Close, Edit, HideGeneral]);
        facts.is_hidden = true;
        assert_eq!(topic(facts), [Mute, Edit, ShowGeneral]);
    }
}

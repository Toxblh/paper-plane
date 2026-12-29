//! Pure helpers of the profile and management pages: permission and
//! administrator-right tables, status construction, option lists and the
//! formatting of links, dates and durations. Nothing here touches GTK.

use gettextrs::gettext;
use tdlib::enums::ChatMemberStatus;
use tdlib::types::ChatAdministratorRights;
use tdlib::types::ChatPermissions;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;

/// What kind of group chat a rights or permission editor works on; decides
/// which entries apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupKind {
    BasicGroup,
    Supergroup { is_forum: bool },
    Channel,
}

// ---------------------------------------------------------------------------
// Member permissions
// ---------------------------------------------------------------------------

/// One switch of the member permission editors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Permission {
    SendMessages,
    SendPhotos,
    SendVideos,
    SendAudios,
    SendDocuments,
    SendVoiceNotes,
    SendVideoNotes,
    SendPolls,
    SendOther,
    AddLinkPreviews,
    React,
    EditTag,
    ChangeInfo,
    InviteUsers,
    PinMessages,
    CreateTopics,
}

impl Permission {
    pub(crate) const ALL: [Self; 16] = [
        Self::SendMessages,
        Self::SendPhotos,
        Self::SendVideos,
        Self::SendAudios,
        Self::SendDocuments,
        Self::SendVoiceNotes,
        Self::SendVideoNotes,
        Self::SendPolls,
        Self::SendOther,
        Self::AddLinkPreviews,
        Self::React,
        Self::EditTag,
        Self::ChangeInfo,
        Self::InviteUsers,
        Self::PinMessages,
        Self::CreateTopics,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::SendMessages => gettext("Send Messages"),
            Self::SendPhotos => gettext("Send Photos"),
            Self::SendVideos => gettext("Send Videos"),
            Self::SendAudios => gettext("Send Music"),
            Self::SendDocuments => gettext("Send Files"),
            Self::SendVoiceNotes => gettext("Send Voice Messages"),
            Self::SendVideoNotes => gettext("Send Video Messages"),
            Self::SendPolls => gettext("Send Polls"),
            Self::SendOther => gettext("Send Stickers and GIFs"),
            Self::AddLinkPreviews => gettext("Embed Links"),
            Self::React => gettext("Add Reactions"),
            Self::EditTag => gettext("Edit Own Tag"),
            Self::ChangeInfo => gettext("Change Chat Info"),
            Self::InviteUsers => gettext("Add Members"),
            Self::PinMessages => gettext("Pin Messages"),
            Self::CreateTopics => gettext("Create Topics"),
        }
    }

    /// Whether the permission exists in this kind of chat.
    pub(crate) fn applies_to(self, kind: GroupKind) -> bool {
        match self {
            Self::CreateTopics => matches!(kind, GroupKind::Supergroup { is_forum: true }),
            _ => !matches!(kind, GroupKind::Channel),
        }
    }

    pub(crate) fn get(self, permissions: &ChatPermissions) -> bool {
        match self {
            Self::SendMessages => permissions.can_send_basic_messages,
            Self::SendPhotos => permissions.can_send_photos,
            Self::SendVideos => permissions.can_send_videos,
            Self::SendAudios => permissions.can_send_audios,
            Self::SendDocuments => permissions.can_send_documents,
            Self::SendVoiceNotes => permissions.can_send_voice_notes,
            Self::SendVideoNotes => permissions.can_send_video_notes,
            Self::SendPolls => permissions.can_send_polls,
            Self::SendOther => permissions.can_send_other_messages,
            Self::AddLinkPreviews => permissions.can_add_link_previews,
            Self::React => permissions.can_react_to_messages,
            Self::EditTag => permissions.can_edit_tag,
            Self::ChangeInfo => permissions.can_change_info,
            Self::InviteUsers => permissions.can_invite_users,
            Self::PinMessages => permissions.can_pin_messages,
            Self::CreateTopics => permissions.can_create_topics,
        }
    }

    pub(crate) fn set(self, permissions: &mut ChatPermissions, value: bool) {
        let field = match self {
            Self::SendMessages => &mut permissions.can_send_basic_messages,
            Self::SendPhotos => &mut permissions.can_send_photos,
            Self::SendVideos => &mut permissions.can_send_videos,
            Self::SendAudios => &mut permissions.can_send_audios,
            Self::SendDocuments => &mut permissions.can_send_documents,
            Self::SendVoiceNotes => &mut permissions.can_send_voice_notes,
            Self::SendVideoNotes => &mut permissions.can_send_video_notes,
            Self::SendPolls => &mut permissions.can_send_polls,
            Self::SendOther => &mut permissions.can_send_other_messages,
            Self::AddLinkPreviews => &mut permissions.can_add_link_previews,
            Self::React => &mut permissions.can_react_to_messages,
            Self::EditTag => &mut permissions.can_edit_tag,
            Self::ChangeInfo => &mut permissions.can_change_info,
            Self::InviteUsers => &mut permissions.can_invite_users,
            Self::PinMessages => &mut permissions.can_pin_messages,
            Self::CreateTopics => &mut permissions.can_create_topics,
        };
        *field = value;
    }
}

/// Permissions with every switch on.
pub(crate) fn all_permissions() -> ChatPermissions {
    let mut permissions = ChatPermissions::default();
    for permission in Permission::ALL {
        permission.set(&mut permissions, true);
    }
    permissions
}

/// `(allowed, total)` over the permissions that exist in this kind of chat.
pub(crate) fn permission_counts(permissions: &ChatPermissions, kind: GroupKind) -> (usize, usize) {
    let applicable = Permission::ALL
        .into_iter()
        .filter(|permission| permission.applies_to(kind));
    let total = applicable.clone().count();
    let allowed = applicable
        .filter(|permission| permission.get(permissions))
        .count();
    (allowed, total)
}

/// Short "13/15" summary shown on the row that opens a permission editor.
pub(crate) fn permission_summary(permissions: &ChatPermissions, kind: GroupKind) -> String {
    let (allowed, total) = permission_counts(permissions, kind);
    format!("{allowed}/{total}")
}

/// The permissions that differ between two sets, with their new value.
pub(crate) fn permission_changes(
    old: &ChatPermissions,
    new: &ChatPermissions,
) -> Vec<(Permission, bool)> {
    Permission::ALL
        .into_iter()
        .filter(|permission| permission.get(old) != permission.get(new))
        .map(|permission| (permission, permission.get(new)))
        .collect()
}

/// The status that applies `permissions` to a member until `until_date`
/// (0 for no time limit).
///
/// Lifting every restriction makes the user an ordinary member again (or
/// removes the restriction record if they already left), which is what the
/// official clients send instead of a "restricted" status with all rights.
pub(crate) fn restricted_status(
    permissions: &ChatPermissions,
    until_date: i32,
    is_member: bool,
    kind: GroupKind,
) -> ChatMemberStatus {
    let (allowed, total) = permission_counts(permissions, kind);
    if allowed == total {
        return if is_member {
            ChatMemberStatus::Member(Default::default())
        } else {
            ChatMemberStatus::Left
        };
    }

    ChatMemberStatus::Restricted(tdlib::types::ChatMemberStatusRestricted {
        is_member,
        restricted_until_date: until_date,
        permissions: permissions.clone(),
    })
}

// ---------------------------------------------------------------------------
// Administrator rights
// ---------------------------------------------------------------------------

/// One switch of the administrator rights editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdminRight {
    ChangeInfo,
    PostMessages,
    EditMessages,
    DeleteMessages,
    RestrictMembers,
    InviteUsers,
    PinMessages,
    ManageTopics,
    ManageVideoChats,
    PostStories,
    EditStories,
    DeleteStories,
    ManageDirectMessages,
    ManageTags,
    PromoteMembers,
    Anonymous,
}

impl AdminRight {
    pub(crate) const ALL: [Self; 16] = [
        Self::ChangeInfo,
        Self::PostMessages,
        Self::EditMessages,
        Self::DeleteMessages,
        Self::RestrictMembers,
        Self::InviteUsers,
        Self::PinMessages,
        Self::ManageTopics,
        Self::ManageVideoChats,
        Self::PostStories,
        Self::EditStories,
        Self::DeleteStories,
        Self::ManageDirectMessages,
        Self::ManageTags,
        Self::PromoteMembers,
        Self::Anonymous,
    ];

    pub(crate) fn label(self, kind: GroupKind) -> String {
        let is_channel = kind == GroupKind::Channel;
        match self {
            Self::ChangeInfo if is_channel => gettext("Change Channel Info"),
            Self::ChangeInfo => gettext("Change Group Info"),
            Self::PostMessages => gettext("Post Messages"),
            Self::EditMessages => gettext("Edit Messages of Others"),
            Self::DeleteMessages if is_channel => gettext("Delete Messages of Others"),
            Self::DeleteMessages => gettext("Delete Messages"),
            Self::RestrictMembers => gettext("Ban Users"),
            Self::InviteUsers if is_channel => gettext("Add Subscribers"),
            Self::InviteUsers => gettext("Invite Users via Link"),
            Self::PinMessages => gettext("Pin Messages"),
            Self::ManageTopics => gettext("Manage Topics"),
            Self::ManageVideoChats if is_channel => gettext("Manage Live Streams"),
            Self::ManageVideoChats => gettext("Manage Video Chats"),
            Self::PostStories => gettext("Post Stories"),
            Self::EditStories => gettext("Edit Stories of Others"),
            Self::DeleteStories => gettext("Delete Stories of Others"),
            Self::ManageDirectMessages => gettext("Manage Direct Messages"),
            Self::ManageTags => gettext("Manage Member Tags"),
            Self::PromoteMembers => gettext("Add New Admins"),
            Self::Anonymous => gettext("Remain Anonymous"),
        }
    }

    /// Whether the right exists in this kind of chat (see the
    /// `chatAdministratorRights` documentation).
    pub(crate) fn applies_to(self, kind: GroupKind) -> bool {
        let is_channel = kind == GroupKind::Channel;
        let is_basic = kind == GroupKind::BasicGroup;
        match self {
            Self::ChangeInfo
            | Self::DeleteMessages
            | Self::RestrictMembers
            | Self::InviteUsers
            | Self::ManageVideoChats => true,
            Self::PostMessages | Self::EditMessages | Self::ManageDirectMessages => is_channel,
            Self::PinMessages | Self::ManageTags => !is_channel,
            Self::ManageTopics => matches!(kind, GroupKind::Supergroup { is_forum: true }),
            Self::PromoteMembers | Self::PostStories | Self::EditStories | Self::DeleteStories => {
                !is_basic
            }
            Self::Anonymous => matches!(kind, GroupKind::Supergroup { .. }),
        }
    }

    pub(crate) fn get(self, rights: &ChatAdministratorRights) -> bool {
        match self {
            Self::ChangeInfo => rights.can_change_info,
            Self::PostMessages => rights.can_post_messages,
            Self::EditMessages => rights.can_edit_messages,
            Self::DeleteMessages => rights.can_delete_messages,
            Self::RestrictMembers => rights.can_restrict_members,
            Self::InviteUsers => rights.can_invite_users,
            Self::PinMessages => rights.can_pin_messages,
            Self::ManageTopics => rights.can_manage_topics,
            Self::ManageVideoChats => rights.can_manage_video_chats,
            Self::PostStories => rights.can_post_stories,
            Self::EditStories => rights.can_edit_stories,
            Self::DeleteStories => rights.can_delete_stories,
            Self::ManageDirectMessages => rights.can_manage_direct_messages,
            Self::ManageTags => rights.can_manage_tags,
            Self::PromoteMembers => rights.can_promote_members,
            Self::Anonymous => rights.is_anonymous,
        }
    }

    pub(crate) fn set(self, rights: &mut ChatAdministratorRights, value: bool) {
        let field = match self {
            Self::ChangeInfo => &mut rights.can_change_info,
            Self::PostMessages => &mut rights.can_post_messages,
            Self::EditMessages => &mut rights.can_edit_messages,
            Self::DeleteMessages => &mut rights.can_delete_messages,
            Self::RestrictMembers => &mut rights.can_restrict_members,
            Self::InviteUsers => &mut rights.can_invite_users,
            Self::PinMessages => &mut rights.can_pin_messages,
            Self::ManageTopics => &mut rights.can_manage_topics,
            Self::ManageVideoChats => &mut rights.can_manage_video_chats,
            Self::PostStories => &mut rights.can_post_stories,
            Self::EditStories => &mut rights.can_edit_stories,
            Self::DeleteStories => &mut rights.can_delete_stories,
            Self::ManageDirectMessages => &mut rights.can_manage_direct_messages,
            Self::ManageTags => &mut rights.can_manage_tags,
            Self::PromoteMembers => &mut rights.can_promote_members,
            Self::Anonymous => &mut rights.is_anonymous,
        };
        *field = value;
    }
}

/// The rights a new administrator is offered by default: everything that
/// applies to the chat except adding admins and anonymity, as in the
/// official clients.
pub(crate) fn default_admin_rights(kind: GroupKind) -> ChatAdministratorRights {
    let mut rights = ChatAdministratorRights::default();
    for right in AdminRight::ALL {
        let enabled = right.applies_to(kind)
            && !matches!(right, AdminRight::PromoteMembers | AdminRight::Anonymous);
        right.set(&mut rights, enabled);
    }
    rights.can_manage_chat = true;
    rights
}

/// The rights that differ between two sets, with their new value.
pub(crate) fn admin_right_changes(
    old: &ChatAdministratorRights,
    new: &ChatAdministratorRights,
) -> Vec<(AdminRight, bool)> {
    AdminRight::ALL
        .into_iter()
        .filter(|right| right.get(old) != right.get(new))
        .map(|right| (right, right.get(new)))
        .collect()
}

/// Builds the administrator status for the edited rights. Rights that do not
/// exist in this kind of chat are cleared and `can_manage_chat`, which every
/// other privilege implies, is always set.
pub(crate) fn admin_status(rights: &ChatAdministratorRights, kind: GroupKind) -> ChatMemberStatus {
    let mut rights = rights.clone();
    for right in AdminRight::ALL {
        if !right.applies_to(kind) {
            right.set(&mut rights, false);
        }
    }
    rights.can_manage_chat = true;

    ChatMemberStatus::Administrator(tdlib::types::ChatMemberStatusAdministrator {
        can_be_edited: true,
        rights,
    })
}

/// The rights of a status, if it is an administrator or the owner. The owner
/// has every right that applies to the chat.
pub(crate) fn rights_of_status(
    status: &ChatMemberStatus,
    kind: GroupKind,
) -> Option<ChatAdministratorRights> {
    match status {
        ChatMemberStatus::Administrator(admin) => Some(admin.rights.clone()),
        ChatMemberStatus::Creator(creator) => {
            let mut rights = ChatAdministratorRights::default();
            for right in AdminRight::ALL {
                right.set(&mut rights, right.applies_to(kind));
            }
            rights.can_manage_chat = true;
            rights.is_anonymous = creator.is_anonymous;
            Some(rights)
        }
        ChatMemberStatus::Member(_)
        | ChatMemberStatus::Restricted(_)
        | ChatMemberStatus::Left
        | ChatMemberStatus::Banned(_) => None,
    }
}

/// Whether the current user's status allows `right`.
pub(crate) fn status_allows(status: &ChatMemberStatus, right: AdminRight, kind: GroupKind) -> bool {
    rights_of_status(status, kind).is_some_and(|rights| right.get(&rights))
}

/// "Pin Messages on, Ban Users off" – a readable list of changed switches.
pub(crate) fn describe_changes(changes: &[(String, bool)]) -> String {
    changes
        .iter()
        .map(|(label, enabled)| {
            if *enabled {
                gettext_f("{right}: on", &[("right", label)])
            } else {
                gettext_f("{right}: off", &[("right", label)])
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------
// Durations and option lists
// ---------------------------------------------------------------------------

/// How long a restriction or ban lasts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestrictDuration {
    Forever,
    Day,
    Week,
    Month,
}

impl RestrictDuration {
    pub(crate) const ALL: [Self; 4] = [Self::Forever, Self::Day, Self::Week, Self::Month];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Forever => gettext("Forever"),
            Self::Day => gettext("1 day"),
            Self::Week => gettext("1 week"),
            Self::Month => gettext("1 month"),
        }
    }

    /// The Unix time at which the restriction ends, or 0 for no limit.
    pub(crate) fn until_date(self, now: i64) -> i32 {
        let seconds = match self {
            Self::Forever => return 0,
            Self::Day => 86_400,
            Self::Week => 7 * 86_400,
            Self::Month => 30 * 86_400,
        };
        i32::try_from(now + seconds).unwrap_or(0)
    }
}

/// The slow mode delays TDLib accepts, in seconds.
pub(crate) const SLOW_MODE_DELAYS: [i32; 8] = [0, 5, 10, 30, 60, 300, 900, 3600];

/// The auto-delete timers offered, in seconds (must be divisible by a day).
pub(crate) const AUTO_DELETE_TIMES: [i32; 4] = [0, 86_400, 7 * 86_400, 31 * 86_400];

/// The invite link lifetimes offered, in seconds; 0 for no expiry.
pub(crate) const LINK_LIFETIMES: [i32; 4] = [0, 3600, 86_400, 7 * 86_400];

/// The invite link member limits offered; 0 for no limit.
pub(crate) const LINK_MEMBER_LIMITS: [i32; 5] = [0, 1, 10, 100, 1000];

/// "Off", "30 seconds", "5 minutes", "1 hour", "1 day", "1 week", "1 month".
pub(crate) fn duration_option_label(seconds: i32) -> String {
    let count = |n: i32| n.to_string();
    match seconds {
        s if s <= 0 => gettext("Off"),
        s if s < 60 => ngettext_f(
            "{num} second",
            "{num} seconds",
            s as u32,
            &[("num", &count(s))],
        ),
        s if s < 3600 => ngettext_f(
            "{num} minute",
            "{num} minutes",
            (s / 60) as u32,
            &[("num", &count(s / 60))],
        ),
        s if s < 86_400 => ngettext_f(
            "{num} hour",
            "{num} hours",
            (s / 3600) as u32,
            &[("num", &count(s / 3600))],
        ),
        s if s < 7 * 86_400 => ngettext_f(
            "{num} day",
            "{num} days",
            (s / 86_400) as u32,
            &[("num", &count(s / 86_400))],
        ),
        s if s < 30 * 86_400 => ngettext_f(
            "{num} week",
            "{num} weeks",
            (s / (7 * 86_400)) as u32,
            &[("num", &count(s / (7 * 86_400)))],
        ),
        s => ngettext_f(
            "{num} month",
            "{num} months",
            (s / (30 * 86_400)) as u32,
            &[("num", &count(s / (30 * 86_400)))],
        ),
    }
}

/// The index of `value` in `options`, or of the closest smaller option when
/// the server reports a value the list does not offer.
pub(crate) fn option_index(options: &[i32], value: i32) -> u32 {
    options
        .iter()
        .rposition(|option| *option <= value)
        .unwrap_or(0) as u32
}

// ---------------------------------------------------------------------------
// Links, usernames, phone numbers, dates
// ---------------------------------------------------------------------------

/// The public `https://t.me/…` link of a username.
pub(crate) fn username_link(username: &str) -> String {
    format!("https://t.me/{}", username.trim_start_matches('@'))
}

/// `@name` as shown in info rows.
pub(crate) fn username_mention(username: &str) -> String {
    format!("@{}", username.trim_start_matches('@'))
}

/// A link without its scheme, as shown in rows (`t.me/+AbCd`).
pub(crate) fn display_link(link: &str) -> &str {
    link.strip_prefix("https://")
        .or_else(|| link.strip_prefix("http://"))
        .unwrap_or(link)
}

/// A phone number with its leading plus sign.
pub(crate) fn display_phone_number(phone_number: &str) -> String {
    let digits = phone_number.trim().trim_start_matches('+');
    format!("+{digits}")
}

/// Why a username can not be submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UsernameError {
    TooShort,
    TooLong,
    InvalidCharacter,
    InvalidStart,
}

impl UsernameError {
    pub(crate) fn message(self) -> String {
        match self {
            Self::TooShort => gettext("A username must have at least 5 characters."),
            Self::TooLong => gettext("A username can have at most 32 characters."),
            Self::InvalidCharacter => {
                gettext("Only a-z, 0-9 and underscores are allowed in a username.")
            }
            Self::InvalidStart => gettext("A username must start with a letter."),
        }
    }
}

/// Local username check, so obviously invalid input is not sent to the
/// server. An empty string is valid: it removes the username.
pub(crate) fn validate_username(username: &str) -> Result<(), UsernameError> {
    if username.is_empty() {
        return Ok(());
    }
    if !username
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(UsernameError::InvalidCharacter);
    }
    if !username.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Err(UsernameError::InvalidStart);
    }
    match username.len() {
        0..=4 => Err(UsernameError::TooShort),
        5..=32 => Ok(()),
        _ => Err(UsernameError::TooLong),
    }
}

/// Number of days in a month; February counts 29 so a birthdate without a
/// year can still be the 29th.
fn days_in_month(month: i32, year: i32) -> i32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = year == 0 || (year % 4 == 0 && (year % 100 != 0 || year % 400 == 0));
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

/// Whether a birthdate is a real calendar date; `year` 0 means "not set".
pub(crate) fn is_valid_birthdate(day: i32, month: i32, year: i32) -> bool {
    (year == 0 || (1800..=3000).contains(&year))
        && (1..=12).contains(&month)
        && day >= 1
        && day <= days_in_month(month, year)
}

/// The localized month names, January first.
pub(crate) fn month_names() -> [String; 12] {
    [
        gettext("January"),
        gettext("February"),
        gettext("March"),
        gettext("April"),
        gettext("May"),
        gettext("June"),
        gettext("July"),
        gettext("August"),
        gettext("September"),
        gettext("October"),
        gettext("November"),
        gettext("December"),
    ]
}

/// "14 March 1990" or "14 March" when the year is hidden.
pub(crate) fn birthdate_text(birthdate: &tdlib::types::Birthdate) -> String {
    let months = month_names();
    let month = usize::try_from(birthdate.month - 1)
        .ok()
        .and_then(|index| months.get(index))
        .cloned()
        .unwrap_or_default();
    if birthdate.year > 0 {
        format!("{} {} {}", birthdate.day, month, birthdate.year)
    } else {
        format!("{} {}", birthdate.day, month)
    }
}

/// The state of an invite link relative to `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InviteLinkState {
    Active,
    Expired,
    LimitReached,
    Revoked,
}

pub(crate) fn invite_link_state(link: &tdlib::types::ChatInviteLink, now: i64) -> InviteLinkState {
    if link.is_revoked {
        InviteLinkState::Revoked
    } else if link.expiration_date != 0 && i64::from(link.expiration_date) <= now {
        InviteLinkState::Expired
    } else if link.member_limit != 0 && link.member_count >= link.member_limit {
        InviteLinkState::LimitReached
    } else {
        InviteLinkState::Active
    }
}

/// The subtitle of an invite link row: who joined and what limits it.
pub(crate) fn invite_link_subtitle(link: &tdlib::types::ChatInviteLink, now: i64) -> String {
    let mut parts = Vec::new();

    parts.push(if link.member_count == 0 {
        gettext("No one joined yet")
    } else {
        ngettext_f(
            "{num} joined",
            "{num} joined",
            link.member_count as u32,
            &[("num", &link.member_count.to_string())],
        )
    });

    if link.pending_join_request_count > 0 {
        parts.push(ngettext_f(
            "{num} request",
            "{num} requests",
            link.pending_join_request_count as u32,
            &[("num", &link.pending_join_request_count.to_string())],
        ));
    }

    match invite_link_state(link, now) {
        InviteLinkState::Revoked => parts.push(gettext("revoked")),
        InviteLinkState::Expired => parts.push(gettext("expired")),
        InviteLinkState::LimitReached => parts.push(gettext("limit reached")),
        InviteLinkState::Active => {
            if link.member_limit != 0 {
                let remaining = link.member_limit - link.member_count;
                parts.push(ngettext_f(
                    "{num} can still join",
                    "{num} can still join",
                    remaining as u32,
                    &[("num", &remaining.to_string())],
                ));
            }
            if link.expiration_date != 0 {
                let left = i64::from(link.expiration_date) - now;
                parts.push(gettext_f(
                    "expires in {time}",
                    &[("time", &duration_option_label(left.clamp(1, i32::MAX as i64) as i32))],
                ));
            }
        }
    }

    parts.join(" · ")
}

/// A file size with a binary-free, human readable unit ("1.4 MB").
pub(crate) fn file_size_text(bytes: i64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes.max(0) as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes.max(0), UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// The first URL of a text with entities: an explicit text link wins over a
/// bare URL entity, and without entities the first `http(s)://` word is used.
pub(crate) fn first_url(text: &tdlib::types::FormattedText) -> Option<String> {
    use tdlib::enums::TextEntityType;

    let units: Vec<u16> = text.text.encode_utf16().collect();
    for entity in &text.entities {
        match &entity.r#type {
            TextEntityType::TextUrl(data) => return Some(data.url.clone()),
            TextEntityType::Url => {
                let start = usize::try_from(entity.offset).ok()?;
                let end = start.checked_add(usize::try_from(entity.length).ok()?)?;
                if let Some(slice) = units.get(start..end) {
                    return Some(String::from_utf16_lossy(slice));
                }
            }
            _ => {}
        }
    }

    text.text
        .split_whitespace()
        .find(|word| word.starts_with("https://") || word.starts_with("http://"))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUP: GroupKind = GroupKind::Supergroup { is_forum: false };
    const FORUM: GroupKind = GroupKind::Supergroup { is_forum: true };

    #[test]
    fn permission_table_round_trips() {
        for permission in Permission::ALL {
            let mut permissions = ChatPermissions::default();
            assert!(!permission.get(&permissions));
            permission.set(&mut permissions, true);
            assert!(permission.get(&permissions));
            // Exactly one field was touched.
            let set = Permission::ALL
                .into_iter()
                .filter(|other| other.get(&permissions))
                .count();
            assert_eq!(set, 1, "{permission:?} aliases another field");
        }
        assert_eq!(permission_counts(&all_permissions(), FORUM), (16, 16));
    }

    #[test]
    fn permission_summary_ignores_inapplicable_entries() {
        let mut permissions = all_permissions();
        permissions.can_create_topics = false;
        // Topics do not exist outside forums, so nothing is missing there.
        assert_eq!(permission_summary(&permissions, GROUP), "15/15");
        assert_eq!(permission_summary(&permissions, FORUM), "15/16");
        assert_eq!(permission_counts(&permissions, GroupKind::Channel), (0, 0));
    }

    #[test]
    fn permission_changes_list_only_differences() {
        let old = all_permissions();
        let mut new = old.clone();
        new.can_send_polls = false;
        new.can_pin_messages = false;
        assert_eq!(
            permission_changes(&old, &new),
            vec![
                (Permission::SendPolls, false),
                (Permission::PinMessages, false)
            ]
        );
        assert!(permission_changes(&old, &old).is_empty());
    }

    #[test]
    fn lifting_all_restrictions_restores_membership() {
        let all = all_permissions();
        assert_eq!(
            restricted_status(&all, 0, true, GROUP),
            ChatMemberStatus::Member(Default::default())
        );
        assert_eq!(
            restricted_status(&all, 0, false, GROUP),
            ChatMemberStatus::Left
        );

        // Missing only a permission that does not exist here is not a restriction.
        let mut no_topics = all.clone();
        no_topics.can_create_topics = false;
        assert_eq!(
            restricted_status(&no_topics, 0, true, GROUP),
            ChatMemberStatus::Member(Default::default())
        );

        let mut muted = all;
        muted.can_send_basic_messages = false;
        match restricted_status(&muted, 1234, true, GROUP) {
            ChatMemberStatus::Restricted(status) => {
                assert!(status.is_member);
                assert_eq!(status.restricted_until_date, 1234);
                assert!(!status.permissions.can_send_basic_messages);
                assert!(status.permissions.can_send_photos);
            }
            other => panic!("unexpected status {other:?}"),
        }
    }

    #[test]
    fn admin_right_table_round_trips() {
        for right in AdminRight::ALL {
            let mut rights = ChatAdministratorRights::default();
            right.set(&mut rights, true);
            let set = AdminRight::ALL
                .into_iter()
                .filter(|other| other.get(&rights))
                .count();
            assert_eq!(set, 1, "{right:?} aliases another field");
        }
    }

    #[test]
    fn admin_status_clears_inapplicable_rights() {
        let mut rights = ChatAdministratorRights::default();
        for right in AdminRight::ALL {
            right.set(&mut rights, true);
        }

        let ChatMemberStatus::Administrator(admin) = admin_status(&rights, GroupKind::Channel)
        else {
            panic!("not an administrator status");
        };
        assert!(admin.rights.can_manage_chat);
        assert!(admin.rights.can_post_messages);
        assert!(!admin.rights.can_pin_messages);
        assert!(!admin.rights.can_manage_topics);
        assert!(!admin.rights.is_anonymous);

        let ChatMemberStatus::Administrator(admin) = admin_status(&rights, GROUP) else {
            panic!("not an administrator status");
        };
        assert!(!admin.rights.can_post_messages);
        assert!(admin.rights.can_pin_messages);
        assert!(!admin.rights.can_manage_topics);
        assert!(admin.rights.is_anonymous);
    }

    #[test]
    fn default_admin_rights_withhold_promotion_and_anonymity() {
        let rights = default_admin_rights(FORUM);
        assert!(rights.can_manage_chat);
        assert!(rights.can_delete_messages);
        assert!(rights.can_manage_topics);
        assert!(!rights.can_promote_members);
        assert!(!rights.is_anonymous);
        assert!(!rights.can_post_messages);
    }

    #[test]
    fn admin_right_changes_and_description() {
        let old = default_admin_rights(GROUP);
        let mut new = old.clone();
        new.can_promote_members = true;
        new.can_pin_messages = false;
        let changes = admin_right_changes(&old, &new);
        assert_eq!(
            changes,
            vec![
                (AdminRight::PinMessages, false),
                (AdminRight::PromoteMembers, true)
            ]
        );
        let labelled: Vec<_> = changes
            .iter()
            .map(|(right, enabled)| (right.label(GROUP), *enabled))
            .collect();
        assert_eq!(
            describe_changes(&labelled),
            "Pin Messages: off, Add New Admins: on"
        );
    }

    #[test]
    fn owner_has_every_applicable_right() {
        let owner = ChatMemberStatus::Creator(Default::default());
        assert!(status_allows(&owner, AdminRight::PromoteMembers, GROUP));
        assert!(!status_allows(&owner, AdminRight::PostMessages, GROUP));
        let member = ChatMemberStatus::Member(Default::default());
        assert!(!status_allows(&member, AdminRight::InviteUsers, GROUP));
        assert_eq!(rights_of_status(&ChatMemberStatus::Left, GROUP), None);
    }

    #[test]
    fn restriction_durations() {
        assert_eq!(RestrictDuration::Forever.until_date(1_000), 0);
        assert_eq!(RestrictDuration::Day.until_date(1_000), 87_400);
        assert_eq!(RestrictDuration::Week.until_date(0), 604_800);
        // An overflowing date degrades to "forever" instead of wrapping.
        assert_eq!(RestrictDuration::Month.until_date(i64::from(i32::MAX)), 0);
    }

    #[test]
    fn duration_labels_and_indices() {
        assert_eq!(duration_option_label(0), "Off");
        assert_eq!(duration_option_label(30), "30 seconds");
        assert_eq!(duration_option_label(300), "5 minutes");
        assert_eq!(duration_option_label(3600), "1 hour");
        assert_eq!(duration_option_label(86_400), "1 day");
        assert_eq!(duration_option_label(7 * 86_400), "1 week");
        assert_eq!(duration_option_label(31 * 86_400), "1 month");

        assert_eq!(option_index(&SLOW_MODE_DELAYS, 0), 0);
        assert_eq!(option_index(&SLOW_MODE_DELAYS, 60), 4);
        // An unlisted value selects the closest smaller option.
        assert_eq!(option_index(&SLOW_MODE_DELAYS, 45), 3);
        assert_eq!(option_index(&AUTO_DELETE_TIMES, 2 * 86_400), 1);
    }

    #[test]
    fn links_and_phone_numbers() {
        assert_eq!(username_link("durov"), "https://t.me/durov");
        assert_eq!(username_link("@durov"), "https://t.me/durov");
        assert_eq!(username_mention("durov"), "@durov");
        assert_eq!(display_link("https://t.me/+AbCd"), "t.me/+AbCd");
        assert_eq!(display_link("t.me/x"), "t.me/x");
        assert_eq!(display_phone_number("15551234567"), "+15551234567");
        assert_eq!(display_phone_number("+15551234567"), "+15551234567");
    }

    #[test]
    fn username_validation() {
        assert_eq!(validate_username(""), Ok(()));
        assert_eq!(validate_username("paper_plane"), Ok(()));
        assert_eq!(validate_username("abcd"), Err(UsernameError::TooShort));
        assert_eq!(
            validate_username(&"a".repeat(33)),
            Err(UsernameError::TooLong)
        );
        assert_eq!(
            validate_username("1plane"),
            Err(UsernameError::InvalidStart)
        );
        assert_eq!(
            validate_username("paper-plane"),
            Err(UsernameError::InvalidCharacter)
        );
        assert_eq!(
            validate_username("бумага"),
            Err(UsernameError::InvalidCharacter)
        );
    }

    #[test]
    fn birthdates() {
        assert!(is_valid_birthdate(29, 2, 0));
        assert!(is_valid_birthdate(29, 2, 2000));
        assert!(!is_valid_birthdate(29, 2, 1900));
        assert!(!is_valid_birthdate(31, 4, 1990));
        assert!(!is_valid_birthdate(1, 13, 1990));
        assert!(!is_valid_birthdate(0, 1, 1990));

        let with_year = tdlib::types::Birthdate {
            day: 14,
            month: 3,
            year: 1990,
        };
        assert_eq!(birthdate_text(&with_year), "14 March 1990");
        let without_year = tdlib::types::Birthdate {
            day: 1,
            month: 12,
            year: 0,
        };
        assert_eq!(birthdate_text(&without_year), "1 December");
    }

    fn link() -> tdlib::types::ChatInviteLink {
        tdlib::types::ChatInviteLink {
            invite_link: "https://t.me/+AbCd".into(),
            name: String::new(),
            creator_user_id: 1,
            date: 0,
            edit_date: 0,
            expiration_date: 0,
            subscription_pricing: None,
            member_limit: 0,
            member_count: 0,
            expired_member_count: 0,
            pending_join_request_count: 0,
            creates_join_request: false,
            is_primary: false,
            is_revoked: false,
        }
    }

    #[test]
    fn invite_link_states() {
        let mut link = link();
        assert_eq!(invite_link_state(&link, 100), InviteLinkState::Active);
        assert_eq!(invite_link_subtitle(&link, 100), "No one joined yet");

        link.member_count = 3;
        link.member_limit = 10;
        link.expiration_date = 100 + 3600;
        assert_eq!(
            invite_link_subtitle(&link, 100),
            "3 joined · 7 can still join · expires in 1 hour"
        );

        link.member_count = 10;
        assert_eq!(invite_link_state(&link, 100), InviteLinkState::LimitReached);
        link.member_limit = 0;
        assert_eq!(invite_link_state(&link, 4000), InviteLinkState::Expired);
        link.is_revoked = true;
        assert_eq!(invite_link_state(&link, 100), InviteLinkState::Revoked);
        assert_eq!(invite_link_subtitle(&link, 100), "10 joined · revoked");
    }

    #[test]
    fn file_sizes() {
        assert_eq!(file_size_text(0), "0 B");
        assert_eq!(file_size_text(1023), "1023 B");
        assert_eq!(file_size_text(1536), "1.5 KB");
        assert_eq!(file_size_text(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn first_url_prefers_entities() {
        use tdlib::enums::TextEntityType;
        use tdlib::types::FormattedText;
        use tdlib::types::TextEntity;

        // The emoji takes two UTF-16 units, so the entity offset is 3.
        let text = FormattedText {
            text: "😀 example.org and https://plain.example".into(),
            entities: vec![TextEntity {
                offset: 3,
                length: 11,
                r#type: TextEntityType::Url,
            }],
        };
        assert_eq!(first_url(&text).as_deref(), Some("example.org"));

        let plain = FormattedText {
            text: "see https://plain.example now".into(),
            entities: vec![],
        };
        assert_eq!(first_url(&plain).as_deref(), Some("https://plain.example"));

        let none = FormattedText {
            text: "nothing here".into(),
            entities: vec![],
        };
        assert_eq!(first_url(&none), None);
    }
}

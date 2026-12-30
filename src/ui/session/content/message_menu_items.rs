//! Which rows the message menu shows, and in which order.
//!
//! One place decides it from (chat kind, message state, what TDLib says the
//! message allows), so the rules can be tested without GTK. The order is the
//! one of the Android client's `fillMessageMenu`; rows that client does not
//! have (text selection, desktop file actions, "Select") sit next to their
//! closest relatives, "Select" last after a separator as on iOS.

/// A row of the message menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Item {
    /// "N Reactions": who reacted, in groups.
    Reactors,
    /// "N Seen" in groups, the read time in private chats.
    Viewers,
    Retry,
    CancelSending,
    Reply,
    /// Reply with the fragment selected in the bubble.
    Quote,
    Copy,
    SelectText,
    ViewReplies,
    ViewThread,
    CopyLink,
    ViewInTopic,
    /// Open a location or venue.
    Open,
    SaveAs,
    CopyImage,
    ShowInFolder,
    SaveToGifs,
    StopPoll,
    StickerPack,
    FavoriteSticker,
    Forward,
    Pin,
    Unpin,
    Translate,
    Edit,
    Report,
    RemoveFromAlbum,
    Delete,
    Select,
    CopyDebug,
}

/// A row or the gap between two blocks of rows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Entry {
    Item(Item),
    Separator,
}

/// Where the message is on its way to the server.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum State {
    /// Still being sent or uploaded.
    Sending,
    /// TDLib gave up on it.
    Failed,
    #[default]
    Sent,
    /// Waiting in the scheduled list.
    Scheduled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ChatKind {
    #[default]
    Private,
    Secret,
    BasicGroup,
    Supergroup,
    Channel,
}

impl ChatKind {
    fn is_group(self) -> bool {
        matches!(self, Self::BasicGroup | Self::Supergroup)
    }
}

/// What TDLib answers for the message (`getMessageProperties`). Roles and
/// chat permissions are already folded in there, which is why the menu has
/// no rights logic of its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Allowed {
    pub(crate) reply: bool,
    pub(crate) reply_in_another_chat: bool,
    pub(crate) save: bool,
    pub(crate) forward: bool,
    pub(crate) pin: bool,
    pub(crate) edit: bool,
    pub(crate) delete: bool,
    pub(crate) link: bool,
    pub(crate) thread: bool,
    pub(crate) report: bool,
}

/// Everything the menu depends on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Context {
    pub(crate) state: State,
    pub(crate) chat: ChatKind,
    pub(crate) allowed: Allowed,
    /// The history shows one comment thread, not the chat.
    pub(crate) in_thread: bool,
    /// The message belongs to a forum topic while the forum is shown as one
    /// chat.
    pub(crate) in_other_topic: bool,
    pub(crate) is_pinned: bool,
    /// Text or a caption that can be copied.
    pub(crate) has_text: bool,
    /// The bubble has a label "Select Text" can make selectable.
    pub(crate) can_select_text: bool,
    /// The menu is the phone's bottom sheet: the mobile clients have no
    /// pointer-driven entries ("Select Text", "Show in Folder") there.
    pub(crate) touch_layout: bool,
    /// Part of the text is selected in the bubble.
    pub(crate) has_selected_fragment: bool,
    /// Text `translateMessageText` takes.
    pub(crate) has_translatable_text: bool,
    /// Text or a caption the composer can edit (not a poll, a sticker…).
    pub(crate) has_editable_content: bool,
    pub(crate) reply_count: u32,
    pub(crate) is_location: bool,
    pub(crate) has_media_file: bool,
    pub(crate) media_file_on_disk: bool,
    pub(crate) has_copyable_image: bool,
    pub(crate) is_animation: bool,
    pub(crate) is_open_poll: bool,
    pub(crate) has_sticker_set: bool,
    /// A sticker whose favourite state is known.
    pub(crate) is_sticker: bool,
    /// The menu was opened on one cell of an album.
    pub(crate) on_album_member: bool,
    /// Reactions that can be listed per user.
    pub(crate) has_listable_reactions: bool,
    /// The seen list or the read time has arrived.
    pub(crate) has_viewers: bool,
    pub(crate) debug: bool,
}

/// The rows for `ctx`, top to bottom.
pub(crate) fn entries(ctx: &Context) -> Vec<Entry> {
    use Item::*;

    let mut blocks: Vec<Vec<Item>> = Vec::new();
    let allowed = &ctx.allowed;
    let can_copy = ctx.has_text && allowed.save;

    match ctx.state {
        // Android `type == -1`: only what does not need the server's copy.
        State::Sending => {
            let mut block = Vec::new();
            if ctx.has_text {
                block.push(Copy);
            }
            block.push(CancelSending);
            blocks.push(block);
        }
        // Android `type == 0` and `20`: Retry, Copy for text, Delete.
        State::Failed => {
            let mut block = vec![Retry];
            if ctx.has_text {
                block.push(Copy);
            }
            block.push(Delete);
            blocks.push(block);
        }
        State::Sent | State::Scheduled => {
            let scheduled = ctx.state == State::Scheduled;
            let secret = ctx.chat == ChatKind::Secret;

            // The people rows come first, in a block of their own. Reactions
            // are listed per user in groups only; the seen list is offered
            // when there is no reactions row.
            let mut info = Vec::new();
            if !scheduled && !secret && ctx.chat.is_group() && ctx.has_listable_reactions {
                info.push(Reactors);
            } else if !scheduled && ctx.has_viewers {
                info.push(Viewers);
            }
            blocks.push(info);

            let mut block = Vec::new();
            // A channel post can be answered in another chat by someone who
            // cannot write in the channel.
            let reply_elsewhere = ctx.chat == ChatKind::Channel
                && !ctx.in_thread
                && allowed.reply_in_another_chat;
            let can_reply = !scheduled && (allowed.reply || reply_elsewhere);
            if can_reply {
                block.push(Reply);
                if allowed.reply && ctx.has_selected_fragment {
                    block.push(Quote);
                }
            }
            if can_copy {
                block.push(Copy);
            }
            if ctx.can_select_text && allowed.save && !ctx.touch_layout {
                block.push(SelectText);
            }
            if !scheduled && !ctx.in_thread && ctx.chat == ChatKind::Supergroup && allowed.thread {
                block.push(if ctx.reply_count > 0 {
                    ViewReplies
                } else {
                    ViewThread
                });
            }
            if !scheduled
                && !secret
                && matches!(ctx.chat, ChatKind::Supergroup | ChatKind::Channel)
                && allowed.link
            {
                block.push(CopyLink);
            }
            if !scheduled && ctx.in_other_topic {
                block.push(ViewInTopic);
            }

            // What the content itself offers.
            if ctx.is_location {
                block.push(Open);
            }
            if allowed.save && ctx.has_media_file {
                block.push(SaveAs);
            }
            if allowed.save && ctx.has_copyable_image {
                block.push(CopyImage);
            }
            if allowed.save && ctx.media_file_on_disk && !ctx.touch_layout {
                block.push(ShowInFolder);
            }
            if allowed.save && ctx.is_animation && !secret {
                block.push(SaveToGifs);
            }
            if !scheduled && ctx.is_open_poll && allowed.edit {
                block.push(StopPoll);
            }
            if ctx.has_sticker_set {
                block.push(StickerPack);
            }
            if ctx.is_sticker && !secret {
                block.push(FavoriteSticker);
            }

            if !scheduled && !secret && allowed.forward {
                block.push(Forward);
            }
            if !scheduled && !secret && !ctx.in_thread && allowed.pin {
                block.push(if ctx.is_pinned { Unpin } else { Pin });
            }
            // `translateMessageText` must not be used in secret chats.
            if !secret && ctx.has_translatable_text {
                block.push(Translate);
            }
            if !secret && allowed.edit && ctx.has_editable_content {
                block.push(Edit);
            }
            if !scheduled && !secret && allowed.report {
                block.push(Report);
            }
            if allowed.delete {
                if ctx.on_album_member {
                    block.push(RemoveFromAlbum);
                }
                block.push(Delete);
            }
            blocks.push(block);

            // Long press opens this menu here, so selection starts from it.
            if !scheduled {
                blocks.push(vec![Select]);
            }
        }
    }

    if ctx.debug {
        blocks.push(vec![CopyDebug]);
    }

    let mut entries = Vec::new();
    for block in blocks.into_iter().filter(|block| !block.is_empty()) {
        if !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.extend(block.into_iter().map(Entry::Item));
    }
    entries
}

/// Whether the row is drawn in the destructive colour. On Android only the
/// deleting rows are red; "Report" is not.
pub(crate) fn is_destructive(item: Item) -> bool {
    matches!(
        item,
        Item::Delete | Item::RemoveFromAlbum | Item::CancelSending
    )
}

/// What the multi-select bar offers for the selected messages.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct SelectionActions {
    pub(crate) reply: bool,
    pub(crate) edit: bool,
    pub(crate) copy: bool,
    pub(crate) forward: bool,
    pub(crate) delete: bool,
}

/// One selected message, as far as the bar cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Selected {
    pub(crate) has_text: bool,
    pub(crate) can_be_saved: bool,
    pub(crate) can_be_forwarded: bool,
    pub(crate) can_be_deleted: bool,
    pub(crate) can_be_edited: bool,
    pub(crate) can_be_replied: bool,
}

/// Android `addToSelectedMessages`: Copy when something can be copied and
/// nothing is protected, Forward when every message can be forwarded, Delete
/// when every message can be deleted, Edit and Reply for a single message
/// (`single_item`: one message or one album).
pub(crate) fn selection_actions(selected: &[Selected], single_item: bool) -> SelectionActions {
    if selected.is_empty() {
        return SelectionActions::default();
    }
    let all = |f: fn(&Selected) -> bool| selected.iter().all(f);
    SelectionActions {
        reply: single_item && selected[0].can_be_replied,
        edit: single_item
            && selected[0].can_be_edited
            // An album is edited through its one caption.
            && selected.iter().filter(|message| message.has_text).count() <= 1,
        copy: selected.iter().any(|message| message.has_text) && all(|m| m.can_be_saved),
        forward: all(|m| m.can_be_forwarded),
        delete: all(|m| m.can_be_deleted),
    }
}

/// The choice the delete dialog offers besides "Delete".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DeleteChoice {
    /// Nothing to choose: the messages go for everyone (supergroups,
    /// channels, secret chats) or only here (Saved Messages, bots).
    None,
    /// Private chat: "Also delete for NAME".
    AlsoForPartner,
    /// Group, when messages of others are among those that can be revoked or
    /// all of them can be: "Delete for all members".
    ForAllMembers,
    /// Group, only some of my own messages can be revoked: "Unsend My
    /// Messages".
    UnsendMine,
}

/// One message to delete: what TDLib allows for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Deletable {
    pub(crate) is_outgoing: bool,
    pub(crate) only_for_self: bool,
    pub(crate) for_all_users: bool,
}

/// Android `createDeleteMessagesAlert`: the check box exists in private
/// chats with people and in basic groups when at least one message can
/// still be taken back, and it starts unchecked.
pub(crate) fn delete_choice(
    chat: ChatKind,
    partner_is_person: bool,
    messages: &[Deletable],
) -> DeleteChoice {
    // A message that cannot stay on the other side has nothing to choose.
    let revocable: Vec<&Deletable> = messages
        .iter()
        .filter(|message| message.for_all_users && message.only_for_self)
        .collect();
    if revocable.is_empty() {
        return DeleteChoice::None;
    }
    match chat {
        ChatKind::Private if partner_is_person => DeleteChoice::AlsoForPartner,
        ChatKind::BasicGroup => {
            let has_incoming = revocable.iter().any(|message| !message.is_outgoing);
            if has_incoming || revocable.len() == messages.len() {
                DeleteChoice::ForAllMembers
            } else {
                DeleteChoice::UnsendMine
            }
        }
        _ => DeleteChoice::None,
    }
}

/// Whether `message` is deleted for everyone, given the dialog's check box.
pub(crate) fn delete_revokes(message: &Deletable, checked: bool) -> bool {
    message.for_all_users && (checked || !message.only_for_self)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(ctx: &Context) -> Vec<Item> {
        entries(ctx)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item),
                Entry::Separator => None,
            })
            .collect()
    }

    /// A sent text message TDLib allows everything for.
    fn text(chat: ChatKind) -> Context {
        Context {
            chat,
            allowed: Allowed {
                reply: true,
                reply_in_another_chat: true,
                save: true,
                forward: true,
                pin: true,
                edit: true,
                delete: true,
                link: true,
                thread: false,
                report: false,
            },
            has_text: true,
            can_select_text: true,
            has_translatable_text: true,
            has_editable_content: true,
            ..Default::default()
        }
    }

    #[test]
    fn own_text_in_a_private_chat_follows_the_android_order() {
        use Item::*;
        assert_eq!(
            items(&text(ChatKind::Private)),
            [
                Reply, Copy, SelectText, Forward, Pin, Translate, Edit, Delete, Select
            ]
        );
        assert_eq!(
            entries(&text(ChatKind::Private))
                .iter()
                .filter(|entry| **entry == Entry::Separator)
                .count(),
            1
        );
    }

    #[test]
    fn incoming_text_of_a_group_member() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.allowed.edit = false;
        ctx.allowed.delete = false;
        ctx.allowed.pin = false;
        ctx.allowed.report = true;
        assert_eq!(
            items(&ctx),
            [
                Reply, Copy, SelectText, CopyLink, Forward, Translate, Report, Select
            ]
        );
    }

    #[test]
    fn a_group_admin_pins_and_deletes_messages_of_others() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.allowed.edit = false;
        ctx.allowed.report = true;
        ctx.is_pinned = true;
        assert_eq!(
            items(&ctx),
            [
                Reply, Copy, SelectText, CopyLink, Forward, Unpin, Translate, Report, Delete,
                Select
            ]
        );
    }

    #[test]
    fn a_member_pins_where_the_default_permissions_allow_it() {
        // The right comes from TDLib (`can_be_pinned`), whatever the role.
        for chat in [
            ChatKind::Private,
            ChatKind::BasicGroup,
            ChatKind::Supergroup,
            ChatKind::Channel,
        ] {
            let mut ctx = text(chat);
            assert!(items(&ctx).contains(&Item::Pin), "{chat:?}");
            ctx.allowed.pin = false;
            assert!(!items(&ctx).contains(&Item::Pin), "{chat:?}");
            assert!(!items(&ctx).contains(&Item::Unpin), "{chat:?}");
        }
    }

    #[test]
    fn a_channel_subscriber_replies_in_another_chat() {
        use Item::*;
        let mut ctx = text(ChatKind::Channel);
        ctx.allowed = Allowed {
            reply_in_another_chat: true,
            save: true,
            forward: true,
            link: true,
            report: true,
            ..Default::default()
        };
        assert_eq!(
            items(&ctx),
            [
                Reply, Copy, SelectText, CopyLink, Forward, Translate, Report, Select
            ]
        );
        // Not from a group one cannot write in.
        ctx.chat = ChatKind::Supergroup;
        assert!(!items(&ctx).contains(&Reply));
    }

    #[test]
    fn a_channel_owner_gets_the_whole_menu() {
        use Item::*;
        assert_eq!(
            items(&text(ChatKind::Channel)),
            [
                Reply, Copy, SelectText, CopyLink, Forward, Pin, Translate, Edit, Delete, Select
            ]
        );
    }

    #[test]
    fn protected_content_cannot_be_copied_saved_or_forwarded() {
        use Item::*;
        let mut ctx = text(ChatKind::Channel);
        ctx.allowed.save = false;
        ctx.allowed.forward = false;
        ctx.allowed.reply_in_another_chat = false;
        ctx.has_media_file = true;
        ctx.has_copyable_image = true;
        ctx.media_file_on_disk = true;
        ctx.is_animation = true;
        let shown = items(&ctx);
        for hidden in [Copy, SelectText, SaveAs, CopyImage, ShowInFolder, SaveToGifs, Forward] {
            assert!(!shown.contains(&hidden), "{hidden:?}");
        }
    }

    #[test]
    fn the_phone_sheet_has_no_pointer_entries() {
        use Item::*;
        let mut ctx = text(ChatKind::Private);
        ctx.has_media_file = true;
        ctx.media_file_on_disk = true;
        ctx.touch_layout = true;
        let shown = items(&ctx);
        assert!(!shown.contains(&SelectText));
        assert!(!shown.contains(&ShowInFolder));
        assert!(shown.contains(&SaveAs));
        assert_eq!(shown[shown.len() - 1], Select);
    }

    #[test]
    fn secret_chats_have_no_forward_pin_edit_translate_or_report() {
        use Item::*;
        let mut ctx = text(ChatKind::Secret);
        ctx.allowed.report = true;
        ctx.has_listable_reactions = true;
        assert_eq!(items(&ctx), [Reply, Copy, SelectText, Delete, Select]);
    }

    #[test]
    fn a_message_being_sent_can_only_be_copied_or_cancelled() {
        use Item::*;
        let mut ctx = text(ChatKind::Private);
        ctx.state = State::Sending;
        assert_eq!(items(&ctx), [Copy, CancelSending]);
        ctx.has_text = false;
        assert_eq!(items(&ctx), [CancelSending]);
    }

    #[test]
    fn a_failed_message_offers_retry_and_delete_only() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.state = State::Failed;
        assert_eq!(items(&ctx), [Retry, Copy, Delete]);
        ctx.has_text = false;
        assert_eq!(items(&ctx), [Retry, Delete]);
    }

    #[test]
    fn a_scheduled_message_is_not_replied_forwarded_pinned_or_selected() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.state = State::Scheduled;
        assert_eq!(
            items(&ctx),
            [Copy, SelectText, Translate, Edit, Delete]
        );
    }

    #[test]
    fn threads_are_offered_in_supergroups_outside_a_thread() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.allowed.thread = true;
        ctx.reply_count = 3;
        assert!(items(&ctx).contains(&ViewReplies));
        ctx.reply_count = 0;
        assert!(items(&ctx).contains(&ViewThread));
        ctx.in_thread = true;
        assert!(!items(&ctx).contains(&ViewThread));
        // A channel post opens its comments from the button under it.
        let mut ctx = text(ChatKind::Channel);
        ctx.allowed.thread = true;
        ctx.reply_count = 3;
        assert!(!items(&ctx).contains(&ViewReplies));
    }

    #[test]
    fn thread_rows_sit_between_copy_and_copy_link() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.allowed.thread = true;
        ctx.reply_count = 2;
        ctx.in_other_topic = true;
        let shown = items(&ctx);
        let at = |item| shown.iter().position(|shown| *shown == item).unwrap();
        assert!(at(Copy) < at(ViewReplies));
        assert!(at(ViewReplies) < at(CopyLink));
        assert!(at(CopyLink) < at(ViewInTopic));
        assert!(at(ViewInTopic) < at(Forward));
    }

    #[test]
    fn people_rows_come_first_and_exclude_each_other() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.has_listable_reactions = true;
        ctx.has_viewers = true;
        let shown = entries(&ctx);
        assert_eq!(shown[0], Entry::Item(Reactors));
        assert_eq!(shown[1], Entry::Separator);
        assert!(!items(&ctx).contains(&Viewers));

        ctx.has_listable_reactions = false;
        assert_eq!(entries(&ctx)[0], Entry::Item(Viewers));

        // Reactions are not listed per user in private chats and channels.
        for chat in [ChatKind::Private, ChatKind::Channel] {
            let mut ctx = text(chat);
            ctx.has_listable_reactions = true;
            assert!(!items(&ctx).contains(&Reactors), "{chat:?}");
        }
    }

    #[test]
    fn media_rows_stand_between_the_link_and_forward() {
        use Item::*;
        let mut ctx = text(ChatKind::Private);
        ctx.has_text = false;
        ctx.can_select_text = false;
        ctx.has_translatable_text = false;
        ctx.has_editable_content = false;
        ctx.has_media_file = true;
        ctx.has_copyable_image = true;
        ctx.media_file_on_disk = true;
        assert_eq!(
            items(&ctx),
            [
                Reply, SaveAs, CopyImage, ShowInFolder, Forward, Pin, Delete, Select
            ]
        );
    }

    #[test]
    fn a_poll_is_stopped_by_who_may_edit_it_and_never_edited() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.has_text = false;
        ctx.has_editable_content = false;
        ctx.is_open_poll = true;
        assert!(items(&ctx).contains(&StopPoll));
        assert!(!items(&ctx).contains(&Edit));
        ctx.allowed.edit = false;
        assert!(!items(&ctx).contains(&StopPoll));
    }

    #[test]
    fn an_album_cell_adds_remove_from_album_before_delete() {
        use Item::*;
        let mut ctx = text(ChatKind::Private);
        ctx.on_album_member = true;
        let shown = items(&ctx);
        let at = |item| shown.iter().position(|shown| *shown == item).unwrap();
        assert_eq!(at(RemoveFromAlbum) + 1, at(Delete));
        ctx.allowed.delete = false;
        assert!(!items(&ctx).contains(&RemoveFromAlbum));
    }

    #[test]
    fn quote_needs_a_selection_and_a_reply_in_this_chat() {
        use Item::*;
        let mut ctx = text(ChatKind::Supergroup);
        ctx.has_selected_fragment = true;
        assert_eq!(items(&ctx)[..2], [Reply, Quote]);
        ctx.allowed.reply = false;
        assert!(!items(&ctx).contains(&Quote));
    }

    #[test]
    fn the_debug_row_is_last_after_a_separator() {
        let mut ctx = text(ChatKind::Private);
        ctx.debug = true;
        let shown = entries(&ctx);
        assert_eq!(shown[shown.len() - 1], Entry::Item(Item::CopyDebug));
        assert_eq!(shown[shown.len() - 2], Entry::Separator);
    }

    #[test]
    fn only_deleting_rows_are_red() {
        assert!(is_destructive(Item::Delete));
        assert!(is_destructive(Item::CancelSending));
        assert!(!is_destructive(Item::Report));
        assert!(!is_destructive(Item::Forward));
    }

    fn selected() -> Selected {
        Selected {
            has_text: true,
            can_be_saved: true,
            can_be_forwarded: true,
            can_be_deleted: true,
            can_be_edited: true,
            can_be_replied: true,
        }
    }

    #[test]
    fn the_selection_bar_needs_every_message_to_allow_the_action() {
        let all = selection_actions(&[selected(), selected()], false);
        assert_eq!(
            all,
            SelectionActions {
                reply: false,
                edit: false,
                copy: true,
                forward: true,
                delete: true,
            }
        );

        let protected = Selected {
            can_be_saved: false,
            can_be_forwarded: false,
            ..selected()
        };
        let mixed = selection_actions(&[selected(), protected], false);
        assert!(!mixed.copy);
        assert!(!mixed.forward);
        assert!(mixed.delete);

        let foreign = Selected {
            can_be_deleted: false,
            ..selected()
        };
        assert!(!selection_actions(&[selected(), foreign], false).delete);
        assert_eq!(selection_actions(&[], false), SelectionActions::default());
    }

    #[test]
    fn reply_and_edit_are_for_a_single_selected_message() {
        let one = selection_actions(&[selected()], true);
        assert!(one.reply && one.edit);
        // An album with two captions cannot be edited as one.
        let album = selection_actions(&[selected(), selected()], true);
        assert!(album.reply);
        assert!(!album.edit);
        let media_only = Selected {
            has_text: false,
            ..selected()
        };
        assert!(selection_actions(&[selected(), media_only], true).edit);
        assert!(!selection_actions(&[media_only], true).copy);
    }

    const MINE: Deletable = Deletable {
        is_outgoing: true,
        only_for_self: true,
        for_all_users: true,
    };
    const THEIRS_REVOCABLE: Deletable = Deletable {
        is_outgoing: false,
        only_for_self: true,
        for_all_users: true,
    };
    const THEIRS: Deletable = Deletable {
        is_outgoing: false,
        only_for_self: true,
        for_all_users: false,
    };
    const FOR_EVERYONE: Deletable = Deletable {
        is_outgoing: true,
        only_for_self: false,
        for_all_users: true,
    };

    #[test]
    fn a_private_chat_offers_to_delete_for_the_partner_too() {
        assert_eq!(
            delete_choice(ChatKind::Private, true, &[MINE]),
            DeleteChoice::AlsoForPartner
        );
        assert_eq!(
            delete_choice(ChatKind::Private, true, &[THEIRS_REVOCABLE]),
            DeleteChoice::AlsoForPartner
        );
        // Saved Messages and bots: nobody else to delete for.
        assert_eq!(
            delete_choice(ChatKind::Private, false, &[MINE]),
            DeleteChoice::None
        );
        // Too old to take back.
        assert_eq!(
            delete_choice(ChatKind::Private, true, &[THEIRS]),
            DeleteChoice::None
        );
    }

    #[test]
    fn a_basic_group_names_the_choice_by_whose_messages_go() {
        assert_eq!(
            delete_choice(ChatKind::BasicGroup, false, &[MINE]),
            DeleteChoice::ForAllMembers
        );
        // An admin taking back messages of others.
        assert_eq!(
            delete_choice(ChatKind::BasicGroup, false, &[MINE, THEIRS_REVOCABLE]),
            DeleteChoice::ForAllMembers
        );
        // Only my part of the selection can be revoked.
        assert_eq!(
            delete_choice(ChatKind::BasicGroup, false, &[MINE, THEIRS]),
            DeleteChoice::UnsendMine
        );
        assert_eq!(
            delete_choice(ChatKind::BasicGroup, false, &[THEIRS]),
            DeleteChoice::None
        );
    }

    #[test]
    fn supergroups_channels_and_secret_chats_always_delete_for_everyone() {
        for chat in [ChatKind::Supergroup, ChatKind::Channel, ChatKind::Secret] {
            assert_eq!(
                delete_choice(chat, false, &[FOR_EVERYONE]),
                DeleteChoice::None,
                "{chat:?}"
            );
        }
        assert!(delete_revokes(&FOR_EVERYONE, false));
    }

    #[test]
    fn the_check_box_decides_for_messages_that_may_stay() {
        assert!(!delete_revokes(&MINE, false));
        assert!(delete_revokes(&MINE, true));
        // Checked or not, a message that cannot be revoked stays there.
        assert!(!delete_revokes(&THEIRS, true));
    }
}

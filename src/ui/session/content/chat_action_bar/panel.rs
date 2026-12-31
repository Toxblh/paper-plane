//! Which panel the composer shows, as a pure function of the chat state (the
//! approach of iOS `ChatInterfaceInputNodes.swift` / `inputPanelForChat…`).
//! `ChatActionBar::update_stack_page` only gathers [`PanelInput`] from the
//! model and applies the returned [`Panels`]; all decisions live here.

/// The kind of chat the composer points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChatKind {
    Private,
    Secret,
    BasicGroup,
    Supergroup,
    Channel,
}

/// The current user's standing in a group or channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Membership {
    /// Creator or administrator.
    Admin,
    Member,
    /// A restricted member; the flag is its own `can_send_basic_messages`.
    Restricted { can_send_basic_messages: bool },
    Left,
    Banned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PanelInput {
    pub(crate) kind: ChatKind,
    pub(crate) membership: Membership,
    /// Chat-wide default permission `can_send_basic_messages`.
    pub(crate) can_send_basic_messages: bool,
    /// Private chat: the peer account is deleted. Secret chat: it is closed.
    pub(crate) peer_gone: bool,
    pub(crate) is_blocked: bool,
    /// The other side of a private chat is a bot.
    pub(crate) is_bot: bool,
    /// The chat has no messages (never started, or its history was cleared).
    pub(crate) history_empty: bool,
    /// The open forum topic is closed for the user.
    pub(crate) topic_closed: bool,
    /// The composer writes comments into a channel thread; membership of the
    /// discussion group is not required for that.
    pub(crate) comments_mode: bool,
    pub(crate) editing: bool,
    pub(crate) recording: bool,
    /// The chat has a bot reply keyboard.
    pub(crate) has_bot_keyboard: bool,
    /// The user collapsed the bot keyboard with its toggle button.
    pub(crate) bot_keyboard_hidden: bool,
    /// The history is in multi-select mode (it shows its own selection bar).
    pub(crate) selection_mode: bool,
}

impl Default for PanelInput {
    fn default() -> Self {
        Self {
            kind: ChatKind::Private,
            membership: Membership::Member,
            can_send_basic_messages: true,
            peer_gone: false,
            is_blocked: false,
            is_bot: false,
            history_empty: false,
            topic_closed: false,
            comments_mode: false,
            editing: false,
            recording: false,
            has_bot_keyboard: false,
            bot_keyboard_hidden: false,
            selection_mode: false,
        }
    }
}

/// The panel occupying the composer's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelKind {
    /// The text entry with its buttons.
    Entry,
    /// The voice recording strip (inside the entry row).
    Recording,
    /// "You can't write here" notice.
    Restricted,
    TopicClosed,
    Unblock,
    /// "Start": a bot nothing was written to yet.
    BotStart,
    /// "Restart bot": a bot the user stopped (blocked).
    BotRestart,
    Delete,
    Mute,
    Join,
    /// Nothing: the history's selection bar stands in for the composer.
    Selection,
}

impl PanelKind {
    /// Name of the page of the action bar stack showing this panel; `None`
    /// when the whole composer is hidden.
    pub(crate) fn stack_page(self) -> Option<&'static str> {
        match self {
            Self::Entry | Self::Recording => Some("entry"),
            Self::Restricted => Some("restricted"),
            Self::TopicClosed => Some("topic-closed"),
            Self::Unblock => Some("unblock"),
            Self::BotStart | Self::BotRestart => Some("bot-start"),
            Self::Delete => Some("delete"),
            Self::Mute => Some("mute"),
            Self::Join => Some("join"),
            Self::Selection => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Panels {
    pub(crate) main: PanelKind,
    /// The bot keyboard panel under the entry is expanded.
    pub(crate) bot_keyboard: bool,
    /// The button toggling the bot keyboard is offered.
    pub(crate) keyboard_toggle: bool,
}

/// The panel a chat gets while nothing transient (editing, recording,
/// selection) is going on.
fn base_panel(input: &PanelInput) -> PanelKind {
    // A closed topic outranks every chat-level page: writing there is simply
    // not available.
    if input.topic_closed {
        return PanelKind::TopicClosed;
    }

    match input.kind {
        ChatKind::Private | ChatKind::Secret => {
            if input.peer_gone {
                PanelKind::Delete
            } else if input.is_blocked {
                if input.is_bot {
                    PanelKind::BotRestart
                } else {
                    PanelKind::Unblock
                }
            } else if input.is_bot && input.history_empty {
                PanelKind::BotStart
            } else {
                PanelKind::Entry
            }
        }
        ChatKind::Channel => match input.membership {
            Membership::Admin => PanelKind::Entry,
            // Commenting through a thread does not require membership even
            // when the discussion itself is channel-shaped.
            Membership::Left if input.comments_mode => PanelKind::Entry,
            Membership::Left => PanelKind::Join,
            Membership::Member | Membership::Restricted { .. } | Membership::Banned => {
                PanelKind::Mute
            }
        },
        ChatKind::Supergroup => match input.membership {
            Membership::Restricted {
                can_send_basic_messages: false,
            } => PanelKind::Restricted,
            Membership::Left if !input.comments_mode => PanelKind::Join,
            Membership::Admin => PanelKind::Entry,
            Membership::Member
            | Membership::Restricted { .. }
            | Membership::Left
            | Membership::Banned => {
                if input.can_send_basic_messages || input.comments_mode {
                    PanelKind::Entry
                } else {
                    PanelKind::Restricted
                }
            }
        },
        ChatKind::BasicGroup => match input.membership {
            Membership::Restricted { .. } => PanelKind::Restricted,
            // A discussion can be an old basic group too; the thread composer
            // must survive `Left` there as well.
            Membership::Left if !input.comments_mode => PanelKind::Join,
            Membership::Admin => PanelKind::Entry,
            Membership::Member | Membership::Left | Membership::Banned => {
                if input.can_send_basic_messages || input.comments_mode {
                    PanelKind::Entry
                } else {
                    PanelKind::Restricted
                }
            }
        },
    }
}

pub(crate) fn panels(input: &PanelInput) -> Panels {
    let base = base_panel(input);

    let main = if input.selection_mode {
        PanelKind::Selection
    } else if input.editing {
        // An edit in progress keeps its entry even if the right to write new
        // messages went away meanwhile (own messages stay editable), but a
        // closed topic or a vanished peer still wins.
        match base {
            PanelKind::Restricted | PanelKind::Mute | PanelKind::Join => PanelKind::Entry,
            other => other,
        }
    } else if input.recording && base == PanelKind::Entry {
        PanelKind::Recording
    } else {
        base
    };

    // The keyboard belongs to the plain entry: it gives way to an edit, to a
    // recording and to every replacement panel.
    let keyboard_toggle = input.has_bot_keyboard && main == PanelKind::Entry && !input.editing;
    Panels {
        main,
        bot_keyboard: keyboard_toggle && !input.bot_keyboard_hidden,
        keyboard_toggle,
    }
}

/// What the button at the end of the entry row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendButtonKind {
    /// Send the text.
    Send,
    /// Save the edit.
    Save,
    /// Start (or, while recording, finish) a voice message.
    Record,
}

pub(crate) fn send_button_kind(
    text_is_blank: bool,
    editing: bool,
    recording: bool,
    can_send_voice_notes: bool,
) -> SendButtonKind {
    if editing {
        SendButtonKind::Save
    } else if recording || (text_is_blank && can_send_voice_notes) {
        SendButtonKind::Record
    } else {
        SendButtonKind::Send
    }
}

/// What the attach menu offers in a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct AttachOptions {
    pub(crate) media: bool,
    pub(crate) file: bool,
    pub(crate) poll: bool,
    pub(crate) location: bool,
    pub(crate) contact: bool,
    pub(crate) checklist: bool,
}

/// The permissions the attach menu depends on (the effective ones of the
/// current user, already resolved against the member status).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AttachInput {
    pub(crate) kind: ChatKind,
    pub(crate) can_send_photos_or_videos: bool,
    pub(crate) can_send_documents: bool,
    pub(crate) can_send_polls: bool,
    pub(crate) can_send_other: bool,
    /// Private chat with a bot, or Saved Messages: the only private chats
    /// that accept polls.
    pub(crate) private_allows_polls: bool,
}

pub(crate) fn attach_options(input: &AttachInput) -> AttachOptions {
    AttachOptions {
        media: input.can_send_photos_or_videos,
        file: input.can_send_documents,
        poll: match input.kind {
            ChatKind::Secret => false,
            ChatKind::Private => input.private_allows_polls,
            ChatKind::BasicGroup | ChatKind::Supergroup | ChatKind::Channel => {
                input.can_send_polls
            }
        },
        // Locations and contacts are plain messages everywhere.
        location: input.can_send_other,
        contact: input.can_send_other,
        // Checklists can't be sent to secret chats and channels.
        checklist: !matches!(input.kind, ChatKind::Secret | ChatKind::Channel)
            && input.can_send_other,
    }
}

/// What the send button's menu depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct SendOptionsInput {
    /// Saved Messages.
    pub(crate) own_chat: bool,
    pub(crate) secret: bool,
    /// A chat with a person whose last seen time is known exactly and who
    /// is offline now; "recently" and the like give nothing to wait for.
    pub(crate) partner_offline_since_known: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendOption {
    Schedule,
    /// "Schedule" of Saved Messages.
    SetReminder,
    WhenOnline,
    WithoutSound,
}

/// The send button's menu, top to bottom, as Android's
/// `ChatActivityEnterView.onSendLongClick`.
pub(crate) fn send_options(input: &SendOptionsInput) -> Vec<SendOption> {
    let mut options = Vec::new();
    // Secret chats cannot hold scheduled messages at all.
    if !input.secret {
        options.push(if input.own_chat {
            SendOption::SetReminder
        } else {
            SendOption::Schedule
        });
        if !input.own_chat && input.partner_offline_since_known {
            options.push(SendOption::WhenOnline);
        }
    }
    // A note to oneself makes no sound anyway.
    if !input.own_chat {
        options.push(SendOption::WithoutSound);
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> PanelInput {
        PanelInput::default()
    }

    #[test]
    fn private_chat_shows_the_entry() {
        assert_eq!(panels(&input()).main, PanelKind::Entry);
    }

    #[test]
    fn the_send_menu_by_chat() {
        use SendOption::*;
        let mut input = SendOptionsInput::default();
        assert_eq!(send_options(&input), [Schedule, WithoutSound]);
        input.partner_offline_since_known = true;
        assert_eq!(send_options(&input), [Schedule, WhenOnline, WithoutSound]);
        let saved = SendOptionsInput {
            own_chat: true,
            partner_offline_since_known: true,
            ..Default::default()
        };
        assert_eq!(send_options(&saved), [SetReminder]);
        let secret = SendOptionsInput {
            secret: true,
            partner_offline_since_known: true,
            ..Default::default()
        };
        assert_eq!(send_options(&secret), [WithoutSound]);
    }

    #[test]
    fn a_bot_is_started_and_restarted_from_the_bar() {
        let fresh = PanelInput {
            is_bot: true,
            history_empty: true,
            ..input()
        };
        assert_eq!(panels(&fresh).main, PanelKind::BotStart);
        let talking = PanelInput {
            is_bot: true,
            ..input()
        };
        assert_eq!(panels(&talking).main, PanelKind::Entry);
        let stopped = PanelInput {
            is_bot: true,
            is_blocked: true,
            ..input()
        };
        assert_eq!(panels(&stopped).main, PanelKind::BotRestart);
        // An empty chat with a person is written to as usual.
        let person = PanelInput {
            history_empty: true,
            ..input()
        };
        assert_eq!(panels(&person).main, PanelKind::Entry);
        assert_eq!(PanelKind::BotStart.stack_page(), Some("bot-start"));
        assert_eq!(PanelKind::BotRestart.stack_page(), Some("bot-start"));
    }

    #[test]
    fn deleted_peer_outranks_block() {
        let state = PanelInput {
            peer_gone: true,
            is_blocked: true,
            ..input()
        };
        assert_eq!(panels(&state).main, PanelKind::Delete);
        let state = PanelInput {
            is_blocked: true,
            ..input()
        };
        assert_eq!(panels(&state).main, PanelKind::Unblock);
        let state = PanelInput {
            kind: ChatKind::Secret,
            peer_gone: true,
            ..input()
        };
        assert_eq!(panels(&state).main, PanelKind::Delete);
    }

    #[test]
    fn channel_panels_follow_membership() {
        let channel = PanelInput {
            kind: ChatKind::Channel,
            ..input()
        };
        let with = |membership| PanelInput {
            membership,
            ..channel
        };
        assert_eq!(panels(&with(Membership::Admin)).main, PanelKind::Entry);
        assert_eq!(panels(&with(Membership::Member)).main, PanelKind::Mute);
        assert_eq!(panels(&with(Membership::Left)).main, PanelKind::Join);
        assert_eq!(panels(&with(Membership::Banned)).main, PanelKind::Mute);
        let comments = PanelInput {
            comments_mode: true,
            ..with(Membership::Left)
        };
        assert_eq!(panels(&comments).main, PanelKind::Entry);
    }

    #[test]
    fn supergroup_restrictions() {
        let group = PanelInput {
            kind: ChatKind::Supergroup,
            ..input()
        };
        let muted = PanelInput {
            membership: Membership::Restricted {
                can_send_basic_messages: false,
            },
            ..group
        };
        assert_eq!(panels(&muted).main, PanelKind::Restricted);
        let media_only = PanelInput {
            membership: Membership::Restricted {
                can_send_basic_messages: true,
            },
            ..group
        };
        assert_eq!(panels(&media_only).main, PanelKind::Entry);
        let left = PanelInput {
            membership: Membership::Left,
            ..group
        };
        assert_eq!(panels(&left).main, PanelKind::Join);
        let commenting = PanelInput {
            comments_mode: true,
            ..left
        };
        assert_eq!(panels(&commenting).main, PanelKind::Entry);
    }

    #[test]
    fn chat_permissions_restrict_members_but_not_admins() {
        let read_only = PanelInput {
            kind: ChatKind::Supergroup,
            can_send_basic_messages: false,
            ..input()
        };
        assert_eq!(panels(&read_only).main, PanelKind::Restricted);
        let admin = PanelInput {
            membership: Membership::Admin,
            ..read_only
        };
        assert_eq!(panels(&admin).main, PanelKind::Entry);
        let basic = PanelInput {
            kind: ChatKind::BasicGroup,
            ..read_only
        };
        assert_eq!(panels(&basic).main, PanelKind::Restricted);
    }

    #[test]
    fn basic_group_restricted_and_left() {
        let group = PanelInput {
            kind: ChatKind::BasicGroup,
            ..input()
        };
        let restricted = PanelInput {
            membership: Membership::Restricted {
                can_send_basic_messages: true,
            },
            ..group
        };
        assert_eq!(panels(&restricted).main, PanelKind::Restricted);
        let left = PanelInput {
            membership: Membership::Left,
            ..group
        };
        assert_eq!(panels(&left).main, PanelKind::Join);
    }

    #[test]
    fn closed_topic_outranks_everything_but_selection() {
        let closed = PanelInput {
            kind: ChatKind::Supergroup,
            topic_closed: true,
            editing: true,
            recording: true,
            ..input()
        };
        assert_eq!(panels(&closed).main, PanelKind::TopicClosed);
        let selecting = PanelInput {
            selection_mode: true,
            ..closed
        };
        assert_eq!(panels(&selecting).main, PanelKind::Selection);
        assert_eq!(PanelKind::Selection.stack_page(), None);
    }

    #[test]
    fn editing_keeps_the_entry_where_writing_is_not_allowed() {
        let channel_reader = PanelInput {
            kind: ChatKind::Channel,
            editing: true,
            ..input()
        };
        assert_eq!(panels(&channel_reader).main, PanelKind::Entry);
        let muted = PanelInput {
            kind: ChatKind::Supergroup,
            membership: Membership::Restricted {
                can_send_basic_messages: false,
            },
            editing: true,
            ..input()
        };
        assert_eq!(panels(&muted).main, PanelKind::Entry);
        // But not across a block.
        let blocked = PanelInput {
            is_blocked: true,
            editing: true,
            ..input()
        };
        assert_eq!(panels(&blocked).main, PanelKind::Unblock);
    }

    #[test]
    fn recording_replaces_only_the_entry() {
        let recording = PanelInput {
            recording: true,
            ..input()
        };
        assert_eq!(panels(&recording).main, PanelKind::Recording);
        assert_eq!(PanelKind::Recording.stack_page(), Some("entry"));
        let editing = PanelInput {
            editing: true,
            ..recording
        };
        assert_eq!(panels(&editing).main, PanelKind::Entry);
        let blocked = PanelInput {
            is_blocked: true,
            ..recording
        };
        assert_eq!(panels(&blocked).main, PanelKind::Unblock);
    }

    #[test]
    fn bot_keyboard_shows_only_with_the_plain_entry() {
        let bot = PanelInput {
            has_bot_keyboard: true,
            ..input()
        };
        let shown = panels(&bot);
        assert!(shown.bot_keyboard && shown.keyboard_toggle);

        let hidden = panels(&PanelInput {
            bot_keyboard_hidden: true,
            ..bot
        });
        assert!(!hidden.bot_keyboard && hidden.keyboard_toggle);

        for state in [
            PanelInput {
                editing: true,
                ..bot
            },
            PanelInput {
                recording: true,
                ..bot
            },
            PanelInput {
                is_blocked: true,
                ..bot
            },
            PanelInput {
                selection_mode: true,
                ..bot
            },
        ] {
            let result = panels(&state);
            assert!(!result.bot_keyboard && !result.keyboard_toggle, "{state:?}");
        }

        assert!(!panels(&input()).keyboard_toggle);
    }

    #[test]
    fn send_button_modes() {
        use SendButtonKind::*;
        assert_eq!(send_button_kind(true, false, false, true), Record);
        assert_eq!(send_button_kind(false, false, false, true), Send);
        assert_eq!(send_button_kind(true, false, false, false), Send);
        assert_eq!(send_button_kind(true, true, false, true), Save);
        assert_eq!(send_button_kind(false, true, false, true), Save);
        assert_eq!(send_button_kind(false, false, true, true), Record);
    }

    #[test]
    fn attach_menu_rules() {
        let everything = AttachInput {
            kind: ChatKind::Supergroup,
            can_send_photos_or_videos: true,
            can_send_documents: true,
            can_send_polls: true,
            can_send_other: true,
            private_allows_polls: false,
        };
        let all = attach_options(&everything);
        assert!(all.media && all.file && all.poll && all.location && all.contact && all.checklist);

        let private = attach_options(&AttachInput {
            kind: ChatKind::Private,
            ..everything
        });
        assert!(!private.poll && private.checklist);
        let bot = attach_options(&AttachInput {
            kind: ChatKind::Private,
            private_allows_polls: true,
            ..everything
        });
        assert!(bot.poll);

        let secret = attach_options(&AttachInput {
            kind: ChatKind::Secret,
            private_allows_polls: true,
            ..everything
        });
        assert!(!secret.poll && !secret.checklist && secret.media);

        let channel = attach_options(&AttachInput {
            kind: ChatKind::Channel,
            ..everything
        });
        assert!(channel.poll && !channel.checklist);

        let no_polls = attach_options(&AttachInput {
            can_send_polls: false,
            can_send_documents: false,
            ..everything
        });
        assert!(!no_polls.poll && !no_polls.file && no_polls.media);
    }
}

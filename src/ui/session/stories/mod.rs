//! Stories: the strip above the chat list, the viewer, posting and the
//! profile/archive grids.
//!
//! Entry points for other modules:
//!
//! - [`open_story`]`(session, chat_id, story_id)`: opens the viewer on one
//!   story (for story messages, link previews, `t.me/…/s/…` links).
//! - [`open_chat_stories`]`(parent, model_session, chat_id)`: opens the
//!   viewer on the active stories of a chat (e.g. from an avatar).
//! - [`profile_grid`]`(chat)` / [`archive_grid`]`(chat)`: grid widgets.
//! - [`StoriesStrip`]: the strip; it has `session`, `list-kind` and
//!   `compact` properties.
//! - Session actions installed by [`install_actions`]: `session.post-story`
//!   and `session.show-story-archive` (no parameter),
//!   `session.open-chat-stories` (`x`: chat id), `session.open-story`
//!   (`(xi)`: poster chat id and story id).
//!
//! Not implemented: story areas (links, locations, suggested reactions),
//! live stories, reposts, albums, statistics, media editing before posting.

mod grid;
mod playback;
mod post;
mod ring;
mod segments;
mod strip;
mod viewer;
mod viewers;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib;

pub(crate) use self::playback::ChatEntry;
pub(crate) use self::post::present_post_story;
pub(crate) use self::ring::StoryRing;
pub(crate) use self::ring::snapshot_ring;
pub(crate) use self::strip::StoriesStrip;
pub(crate) use self::viewer::StoryViewer;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Installs the story actions on the session widget class.
pub(super) fn install_actions(klass: &mut <super::imp::Session as ObjectSubclass>::Class) {
    klass.install_action("session.post-story", None, |session, _, _| {
        present_post_story(session);
    });
    klass.install_action("session.show-story-archive", None, |session, _, _| {
        present_archive(session);
    });
    klass.install_action(
        "session.open-chat-stories",
        Some(glib::VariantTy::INT64),
        |session, _, param| {
            if let (Some(chat_id), Some(model)) =
                (param.and_then(|param| param.get::<i64>()), session.model())
            {
                open_chat_stories(session, &model, chat_id);
            }
        },
    );
    klass.install_action(
        "session.open-story",
        Some(glib::VariantTy::new("(xi)").unwrap()),
        |session, _, param| {
            if let Some((chat_id, story_id)) = param.and_then(|param| param.get::<(i64, i32)>()) {
                open_story(session, chat_id, story_id);
            }
        },
    );
}

/// The session widget showing `model`, searched from the window `widget`
/// lives in. Dialogs are not descendants of the session widget, so a plain
/// ancestor lookup is not enough.
pub(crate) fn ui_session_for(
    widget: &impl IsA<gtk::Widget>,
    model: &model::ClientStateSession,
) -> Option<ui::Session> {
    if let Some(session) = utils::ancestor::<_, ui::Session>(widget)
        && session.model().as_ref() == Some(model)
    {
        return Some(session);
    }
    let root = widget.root()?;
    let mut found = None;
    utils::for_each_descendant::<_, ui::Session>(&root, &mut |session: &ui::Session| {
        if found.is_none() && session.model().as_ref() == Some(model) {
            found = Some(session.clone());
        }
    });
    found
}

/// Opens the viewer on story `story_id` of chat `chat_id`. When the story
/// is one of the chat's active stories the others are reachable too;
/// otherwise (an expired story kept on the profile, a story from a message)
/// only that story is shown.
pub(crate) fn open_story(session: &ui::Session, chat_id: i64, story_id: i32) {
    let Some(model) = session.model() else {
        return;
    };
    let active_ids = model
        .story_store()
        .active_stories(chat_id)
        .map(|active| active.story_ids())
        .unwrap_or_default();
    let entry = match active_ids.iter().position(|id| *id == story_id) {
        Some(index) => ChatEntry::new(chat_id, active_ids, index),
        None => ChatEntry::new(chat_id, vec![story_id], 0),
    };
    if let Some(entry) = entry {
        StoryViewer::present_sequence(session, &model, vec![entry], 0);
    }
}

/// The viewer entry of a chat's active stories, starting at the first
/// unread one.
pub(crate) fn active_entry(active: &model::ActiveStories) -> Option<ChatEntry> {
    let ids = active.story_ids();
    let start = model::first_unread_index(&ids, active.max_read_story_id());
    ChatEntry::new(active.chat_id(), ids, start)
}

/// Opens the viewer on the active stories of a chat, asking TDLib for them
/// when they are not known yet. Shows a toast when there are none.
pub(crate) fn open_chat_stories(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    chat_id: i64,
) {
    let parent = parent.clone().upcast::<gtk::Widget>();
    let session = session.clone();
    utils::spawn(async move {
        let store = session.story_store();
        let active = match store.active_stories(chat_id) {
            Some(active) => Some(active),
            None => match store.fetch_active_stories(chat_id).await {
                Ok(active) => active,
                Err(e) => {
                    log::warn!("Failed to get the active stories of {chat_id}: {e:?}");
                    None
                }
            },
        };
        match active.as_ref().and_then(active_entry) {
            Some(entry) => StoryViewer::present_sequence(&parent, &session, vec![entry], 0),
            None => utils::show_toast(&parent, gettext("No active stories")),
        }
    });
}

/// The grid of stories a chat keeps on its profile
/// (`getChatPostedToChatPageStories`), for the profile page of any chat.
pub(crate) fn profile_grid(chat: &model::Chat) -> gtk::Widget {
    grid::story_grid(chat, grid::GridSource::Profile)
}

/// The grid of all stories of a chat (`getChatArchivedStories`); only the
/// owner (or an administrator with `can_edit_stories`) may list them.
pub(crate) fn archive_grid(chat: &model::Chat) -> gtk::Widget {
    grid::story_grid(chat, grid::GridSource::Archive)
}

/// Presents the current user's story archive with a second tab for the
/// stories kept on the profile.
pub(crate) fn present_archive(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let me = model.me_().id();
    let model_for_chat = model.clone();
    let session = session.clone();
    utils::spawn(async move {
        // Own stories belong to the Saved Messages chat.
        let Some(chat) = model_for_chat.chat_or_fetch(me).await else {
            utils::show_toast(&session, gettext("The story archive is not available"));
            return;
        };

        let stack = adw::ViewStack::new();
        stack.add_titled_with_icon(
            &archive_grid(&chat),
            Some("archive"),
            &gettext("Archive"),
            "folder-symbolic",
        );
        stack.add_titled_with_icon(
            &profile_grid(&chat),
            Some("profile"),
            &gettext("On Profile"),
            "avatar-default-symbolic",
        );
        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Wide)
            .build();
        let header = adw::HeaderBar::builder().title_widget(&switcher).build();
        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.set_content(Some(&stack));

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar_view));
        let dialog = adw::Dialog::builder()
            .title(gettext("My Stories"))
            .content_width(460)
            .content_height(640)
            .child(&toasts)
            .build();
        dialog.present(Some(&session));
    });
}

/// How the age of a story is worded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Age {
    JustNow,
    Minutes(u32),
    Hours(u32),
    /// Older than a day: an absolute date is shown.
    Date,
}

pub(crate) fn age(now: i64, date: i64) -> Age {
    let seconds = (now - date).max(0);
    if seconds < 60 {
        Age::JustNow
    } else if seconds < 3600 {
        Age::Minutes((seconds / 60) as u32)
    } else if seconds < 86400 {
        Age::Hours((seconds / 3600) as u32)
    } else {
        Age::Date
    }
}

/// "just now", "5 minutes ago", "3 hours ago", or the date and time.
pub(crate) fn relative_time(date: i32) -> String {
    let now = glib::DateTime::now_utc().map_or(0, |now| now.to_unix());
    match age(now, i64::from(date)) {
        Age::JustNow => gettext("just now"),
        Age::Minutes(n) => ngettext_f(
            "{num} minute ago",
            "{num} minutes ago",
            n,
            &[("num", &n.to_string())],
        ),
        Age::Hours(n) => ngettext_f(
            "{num} hour ago",
            "{num} hours ago",
            n,
            &[("num", &n.to_string())],
        ),
        Age::Date => strings::format_date_time(date),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages() {
        assert_eq!(age(1000, 1000), Age::JustNow);
        assert_eq!(age(1000, 941), Age::JustNow);
        assert_eq!(age(1000, 940), Age::Minutes(1));
        assert_eq!(age(10_000, 10_000 - 3599), Age::Minutes(59));
        assert_eq!(age(10_000, 10_000 - 3600), Age::Hours(1));
        assert_eq!(age(100_000, 100_000 - 86_399), Age::Hours(23));
        assert_eq!(age(100_000, 100_000 - 86_400), Age::Date);
        // A clock slightly behind the server must not show nonsense.
        assert_eq!(age(1000, 1050), Age::JustNow);
    }
}

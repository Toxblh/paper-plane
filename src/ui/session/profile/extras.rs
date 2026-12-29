//! The parts of a chat profile that belong to other features: calls, gifts,
//! stories, boosts, the secret chat's key and the Premium badge.
//!
//! The profile page itself adds them with two calls:
//!
//! - [`extras_groups`]`(nav, chat)`: the groups to add below the header;
//! - [`status_badge`]`(chat, page)`: the emoji status or Premium star to put
//!   next to the name.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use crate::model;
use crate::ui;
use crate::ui::session::premium;
use crate::ui::session::secret_chat;
use crate::ui::session::stories;
use crate::utils;

/// What a profile offers beyond its own rows, by chat kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Extras {
    pub(crate) call: bool,
    pub(crate) send_gift: bool,
    pub(crate) gifts: bool,
    pub(crate) stories: bool,
    pub(crate) boosts: bool,
    pub(crate) encryption_key: bool,
    pub(crate) secret_chat: bool,
}

/// The kinds of chat the extras distinguish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfileKind {
    /// Saved Messages: the current user.
    Own,
    User,
    Bot,
    /// A deleted or unknown account.
    OtherUser,
    Secret,
    BasicGroup,
    Supergroup,
    Channel,
}

pub(crate) fn extras_for(kind: ProfileKind) -> Extras {
    match kind {
        ProfileKind::Own => Extras {
            gifts: true,
            stories: true,
            ..Default::default()
        },
        ProfileKind::User => Extras {
            call: true,
            send_gift: true,
            gifts: true,
            stories: true,
            secret_chat: true,
            ..Default::default()
        },
        ProfileKind::Bot => Extras {
            stories: true,
            ..Default::default()
        },
        ProfileKind::OtherUser | ProfileKind::BasicGroup => Extras::default(),
        ProfileKind::Secret => Extras {
            call: true,
            encryption_key: true,
            ..Default::default()
        },
        ProfileKind::Supergroup => Extras {
            stories: true,
            boosts: true,
            ..Default::default()
        },
        ProfileKind::Channel => Extras {
            gifts: true,
            stories: true,
            boosts: true,
            ..Default::default()
        },
    }
}

fn user_kind(user: &model::User) -> ProfileKind {
    match user.user_type().0 {
        tdlib::enums::UserType::Regular => ProfileKind::User,
        tdlib::enums::UserType::Bot(_) => ProfileKind::Bot,
        tdlib::enums::UserType::Deleted | tdlib::enums::UserType::Unknown => {
            ProfileKind::OtherUser
        }
    }
}

pub(crate) fn profile_kind(chat: &model::Chat) -> ProfileKind {
    if chat.is_own_chat() {
        return ProfileKind::Own;
    }
    match chat.chat_type() {
        model::ChatType::Private(user) => user_kind(&user),
        model::ChatType::Secret(_) => ProfileKind::Secret,
        model::ChatType::BasicGroup(_) => ProfileKind::BasicGroup,
        model::ChatType::Supergroup(supergroup) => {
            if supergroup.is_channel() {
                ProfileKind::Channel
            } else {
                ProfileKind::Supergroup
            }
        }
    }
}

/// The user on the other side of a private or secret chat.
fn peer_user(chat: &model::Chat) -> Option<model::User> {
    match chat.chat_type() {
        model::ChatType::Private(user) => Some(user),
        model::ChatType::Secret(secret) => Some(secret.user_()),
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => None,
    }
}

/// The owner of the gifts shown on the profile of `chat`.
fn gift_owner(chat: &model::Chat) -> tdlib::enums::MessageSender {
    match chat.chat_type() {
        model::ChatType::Private(user) => {
            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: user.id(),
            })
        }
        model::ChatType::Secret(_)
        | model::ChatType::BasicGroup(_)
        | model::ChatType::Supergroup(_) => {
            tdlib::enums::MessageSender::Chat(tdlib::types::MessageSenderChat {
                chat_id: chat.id(),
            })
        }
    }
}

/// A row that runs `activate` with the session widget of the main window.
fn session_row(
    nav: &Nav,
    title: &str,
    icon_name: &str,
    activate: impl Fn(&ui::Session) + 'static,
) -> adw::ActionRow {
    let row = super::link_row(title, "", Some(icon_name));
    row.connect_activated(clone!(
        #[strong]
        nav,
        move |_| match nav.ui_session() {
            Some(session) => activate(&session),
            None => log::warn!("No session widget behind the profile"),
        }
    ));
    row
}

/// A page with `child` scrolling under a header.
fn scrolled_page(title: &str, child: &gtk::Widget) -> adw::NavigationPage {
    child.set_margin_top(12);
    child.set_margin_bottom(12);
    child.set_margin_start(12);
    child.set_margin_end(12);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build();
    super::page(title, &scrolled).0
}

/// The feature groups of the profile of `chat`: calls and gifts for a user,
/// the stories and gifts kept on the profile, boosts of a group or channel,
/// the encryption key of a secret chat. Empty when nothing applies.
pub(crate) fn extras_groups(nav: &Nav, chat: &model::Chat) -> Vec<adw::PreferencesGroup> {
    let extras = extras_for(profile_kind(chat));
    let mut groups = Vec::new();

    let actions = adw::PreferencesGroup::new();
    let mut has_actions = false;
    if let Some(user) = peer_user(chat) {
        let user_id = user.id();
        if extras.call {
            actions.add(&session_row(
                nav,
                &gettext("Call"),
                "call-start-symbolic",
                move |session| session.start_call(user_id, false),
            ));
            actions.add(&session_row(
                nav,
                &gettext("Video Call"),
                "camera-video-symbolic",
                move |session| session.start_call(user_id, true),
            ));
            has_actions = true;
        }
        if extras.send_gift {
            actions.add(&session_row(
                nav,
                &gettext("Send a Gift"),
                "emote-love-symbolic",
                move |session| premium::send_gift(session, user_id),
            ));
            has_actions = true;
        }
        if extras.secret_chat {
            let row = super::link_row(
                &gettext("Start Secret Chat"),
                "",
                Some("channel-secure-symbolic"),
            );
            row.connect_activated(clone!(
                #[strong]
                nav,
                move |_| {
                    let (nav_, client_id) = (nav.clone(), nav.client_id());
                    nav.run(async move {
                        let tdlib::enums::Chat::Chat(secret) =
                            tdlib::functions::create_new_secret_chat(user_id, client_id).await?;
                        nav_.open_chat(secret.id);
                        Ok(())
                    });
                }
            ));
            actions.add(&row);
            has_actions = true;
        }
    }
    if extras.encryption_key {
        actions.add(&session_row(
            nav,
            &gettext("Encryption Key"),
            "channel-secure-symbolic",
            clone!(
                #[strong]
                chat,
                move |session: &ui::Session| secret_chat::present_encryption_key(session, &chat)
            ),
        ));
        has_actions = true;
    }
    if has_actions {
        groups.push(actions);
    }

    let collections = adw::PreferencesGroup::new();
    let mut has_collections = false;
    if extras.stories {
        let row = super::link_row(&gettext("Stories"), "", Some("image-x-generic-symbolic"));
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_| {
                nav.push(&scrolled_page(
                    &gettext("Stories"),
                    &stories::profile_grid(&chat),
                ));
            }
        ));
        collections.add(&row);
        has_collections = true;
    }
    if extras.gifts {
        let row = super::link_row(&gettext("Gifts"), "", Some("emote-love-symbolic"));
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_| {
                nav.push(&scrolled_page(
                    &gettext("Gifts"),
                    &premium::profile_gifts(nav.session(), gift_owner(&chat)),
                ));
            }
        ));
        collections.add(&row);
        has_collections = true;
    }
    if extras.boosts {
        // A page of this profile, not a second dialog over it.
        let chat_id = chat.id();
        let row = super::link_row(&gettext("Boosts"), "", Some("starred-symbolic"));
        row.connect_activated(clone!(
            #[strong]
            nav,
            move |_| nav.push(&premium::chat_boosts_page(&nav, chat_id))
        ));
        collections.add(&row);
        has_collections = true;
    }
    if has_collections {
        groups.push(collections);
    }

    groups
}

/// The current user's own entries on the profile editor: emoji status, the
/// story archive, received gifts and the Star balance.
pub(crate) fn own_account_group(nav: &Nav, owner: &impl IsA<gtk::Widget>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    group.add(&session_row(
        nav,
        &gettext("Emoji Status"),
        "face-smile-symbolic",
        premium::pick_emoji_status,
    ));
    group.add(&session_row(
        nav,
        &gettext("My Stories"),
        "image-x-generic-symbolic",
        stories::present_archive,
    ));
    let me = nav.session().me_().id();
    group.add(&session_row(
        nav,
        &gettext("My Gifts"),
        "emote-love-symbolic",
        move |session| premium::show_chat_gifts(session, me),
    ));

    let stars = session_row(
        nav,
        &gettext("Telegram Stars"),
        "starred-symbolic",
        premium::show_stars,
    );
    let update = clone!(
        #[weak]
        stars,
        #[strong]
        nav,
        move || stars.set_subtitle(&nav.session().star_balance().to_string())
    );
    update();
    super::watch_property(owner, nav.session(), "star-balance", update);
    group.add(&stars);
    group
}

/// The badge next to the name on a user's profile: the emoji status, or the
/// Premium star for a subscriber without one. Invisible for everything else;
/// follows the user for as long as `owner` lives.
pub(crate) fn status_badge(chat: &model::Chat, owner: &impl IsA<gtk::Widget>) -> gtk::Widget {
    match chat.chat_type() {
        model::ChatType::Private(user) => status_badge_for_user(&user, owner),
        model::ChatType::Secret(_)
        | model::ChatType::BasicGroup(_)
        | model::ChatType::Supergroup(_) => gtk::Box::builder().visible(false).build().upcast(),
    }
}

/// [`status_badge`] for a user.
pub(crate) fn status_badge_for_user(
    user: &model::User,
    owner: &impl IsA<gtk::Widget>,
) -> gtk::Widget {
    const SIZE: i32 = 24;

    let star = gtk::Image::from_icon_name("starred-symbolic");
    star.add_css_class("chat-badge");
    star.add_css_class("chat-premium");
    star.set_tooltip_text(Some(&gettext("Telegram Premium")));
    let sticker: ui::Sticker = glib::Object::new();
    sticker.set_longer_side_size(SIZE);
    let badge = gtk::Box::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    badge.add_css_class("profile-status-badge");
    badge.append(&star);
    badge.append(&sticker);

    let shown = std::rc::Rc::new(std::cell::Cell::new(0i64));
    let update = std::rc::Rc::new(clone!(
        #[weak]
        badge,
        #[weak]
        star,
        #[weak]
        sticker,
        #[weak]
        user,
        move || {
            let emoji_id = user.emoji_status_custom_emoji_id();
            star.set_visible(emoji_id == 0);
            sticker.set_visible(emoji_id != 0);
            badge.set_visible(emoji_id != 0 || user.is_premium());
            if emoji_id == 0 || shown.replace(emoji_id) == emoji_id {
                return;
            }
            let session = user.session_();
            let client_id = session.client_().id();
            utils::spawn(clone!(
                #[weak]
                sticker,
                #[weak]
                user,
                async move {
                    let resolved = model::resolve_custom_emoji_sticker(client_id, emoji_id).await;
                    if let Some(resolved) = resolved
                        && user.emoji_status_custom_emoji_id() == emoji_id
                    {
                        sticker.update_sticker(resolved, true, session);
                    }
                }
            ));
        }
    ));
    update();
    for property in ["is-premium", "emoji-status-custom-emoji-id"] {
        let update = update.clone();
        super::watch_property(owner, user, property, move || update());
    }
    badge.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_get_calls_and_gifts() {
        let extras = extras_for(ProfileKind::User);
        assert!(extras.call && extras.send_gift && extras.gifts && extras.stories);
        assert!(extras.secret_chat && !extras.encryption_key && !extras.boosts);
    }

    #[test]
    fn bots_and_deleted_accounts_cannot_be_called() {
        assert!(!extras_for(ProfileKind::Bot).call);
        assert!(!extras_for(ProfileKind::Bot).send_gift);
        assert_eq!(extras_for(ProfileKind::OtherUser), Extras::default());
    }

    #[test]
    fn secret_chats_show_the_key_and_no_second_secret_chat() {
        let extras = extras_for(ProfileKind::Secret);
        assert!(extras.encryption_key && extras.call);
        assert!(!extras.secret_chat && !extras.gifts && !extras.stories);
    }

    #[test]
    fn groups_and_channels() {
        assert_eq!(extras_for(ProfileKind::BasicGroup), Extras::default());
        assert!(extras_for(ProfileKind::Supergroup).boosts);
        assert!(!extras_for(ProfileKind::Supergroup).gifts);
        let channel = extras_for(ProfileKind::Channel);
        assert!(channel.boosts && channel.gifts && channel.stories && !channel.call);
    }

    #[test]
    fn own_profile_has_no_actions_on_oneself() {
        let own = extras_for(ProfileKind::Own);
        assert!(own.gifts && own.stories);
        assert!(!own.call && !own.send_gift && !own.secret_chat);
    }
}

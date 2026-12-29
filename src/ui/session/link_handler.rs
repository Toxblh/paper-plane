//! Opens links: Telegram's own (`tg:`, `t.me`) and external ones.
//!
//! TDLib classifies a Telegram link (`getInternalLinkType`); the dispatcher
//! below then performs what the schema documents for each
//! `InternalLinkType`. Every variant has its own arm, so a TDLib upgrade that
//! adds link types fails to compile here instead of silently doing nothing.
//! Features the client does not have yet answer with a toast naming them:
//! mini apps and games (no web view), adding a bot to a channel and managed
//! bots, themes and text composition styles, language packs and backgrounds
//! by link, Telegram Passport, OAuth logins, live stories and story albums,
//! channel direct messages, gift auctions/collections/collectibles by link,
//! affiliate programs, buying Premium as a gift and restoring purchases.
//!
//! Reference behaviour: Android `LaunchActivity.handleIntent`/`runLinkRequest`
//! and `Browser.openUrl`, iOS `OpenResolvedUrl.swift`.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::types::ChatId;
use crate::ui;
use crate::ui::session::calls;
use crate::ui::session::payments;
use crate::ui::session::premium;
use crate::ui::session::profile;
use crate::ui::session::settings;
use crate::ui::session::stories;
use crate::utils;
use crate::utils::tg_link;

impl ui::Session {
    /// Opens `uri` the way a click on it should behave. Telegram links are
    /// resolved in-app and web links go through TDLib's external-link check
    /// (login widgets, confirmation) before reaching the default browser.
    /// Returns `false` for anything else (`mailto:` …) so the caller can fall
    /// back to the default opener.
    pub(crate) fn open_link(&self, uri: &str) -> bool {
        if let Some(link) = tg_link::normalize(uri) {
            self.open_telegram_link(link);
            return true;
        }
        if tg_link::is_web_link(uri) {
            self.open_external_link(uri.to_owned());
            return true;
        }
        false
    }

    /// Resolves and opens a (normalised) Telegram link.
    pub(crate) fn open_telegram_link(&self, link: String) {
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                dispatch(&session, link).await;
            }
        ));
    }

    /// Opens the first Telegram link found in the clipboard.
    pub(crate) fn paste_link(&self) {
        let clipboard = self.clipboard();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                let text = match clipboard.read_text_future().await {
                    Ok(text) => text.map(|text| text.to_string()).unwrap_or_default(),
                    Err(e) => {
                        log::debug!("Failed to read the clipboard: {e}");
                        String::new()
                    }
                };
                match tg_link::find_link(&text) {
                    Some(link) => dispatch(&session, link).await,
                    None => toast(&session, gettext("No Telegram link in the clipboard")),
                }
            }
        ));
    }

    /// Shows `message_id` of `chat_id`: scrolls to it when the chat is already
    /// open, otherwise switches to the chat first.
    pub(crate) fn reveal_message_in_chat(&self, chat_id: ChatId, message_id: i64) {
        let content = &self.imp().content;
        if content.chat().is_some_and(|chat| chat.id() == chat_id) {
            if let Some(history) = utils::descendant::<_, ui::ChatHistory>(&**content) {
                history.reveal_message(message_id);
            }
        } else {
            self.select_chat_and_reveal(chat_id, message_id);
        }
        self.show_chat_content();
    }

    /// Opens a web link, asking TDLib first what clicking it means
    /// (`getExternalLinkInfo`): a plain open, an open that needs the user's
    /// confirmation, or a Telegram login on the target site.
    fn open_external_link(&self, link: String) {
        // TDLib: don't use the method for links from secret chats (it would
        // leak the link to the server).
        let in_secret_chat = self
            .imp()
            .content
            .chat()
            .is_some_and(|chat| matches!(chat.chat_type(), model::ChatType::Secret(_)));
        let Some(model) = self.model() else {
            launch(self, &link);
            return;
        };
        if in_secret_chat {
            launch(self, &link);
            return;
        }
        let client_id = model.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                use tdlib::enums::LoginUrlInfo;

                match tdlib::functions::get_external_link_info(link.clone(), client_id).await {
                    Ok(LoginUrlInfo::Open(data)) => {
                        if data.skip_confirmation || confirm_open(&session, &data.url).await {
                            launch(&session, &data.url);
                        }
                    }
                    Ok(LoginUrlInfo::RequestConfirmation(data)) => {
                        confirm_login_url(&session, link, data, client_id).await;
                    }
                    Err(e) => {
                        // The check is advisory; the link itself is still good.
                        log::debug!("getExternalLinkInfo failed: {e:?}");
                        launch(&session, &link);
                    }
                }
            }
        ));
    }
}

fn toast(session: &ui::Session, text: impl Into<glib::GString>) {
    utils::show_toast(session, text);
}

/// Hands `url` to the desktop's default handler.
fn launch(session: &ui::Session, url: &str) {
    let window = session.root().and_downcast::<gtk::Window>();
    let url = url.to_owned();
    gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, move |result| {
        if let Err(e) = result {
            log::warn!("Failed to open {url}: {e}");
        }
    });
}

/// Selects `chat_id` and brings the chat page forward on a narrow layout.
fn show_chat(session: &ui::Session, chat_id: ChatId) {
    session.select_chat(chat_id);
    session.show_chat_content();
}

/// A plain question dialog; returns whether `confirm` was chosen.
async fn confirm(session: &ui::Session, heading: &str, body: &str, confirm: &str) -> bool {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("confirm", confirm)]);
    dialog.set_default_response(Some("confirm"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
    dialog.choose_future(Some(session)).await == "confirm"
}

/// An information dialog with a single "OK".
async fn inform(session: &ui::Session, heading: &str, body: &str) {
    let dialog = adw::AlertDialog::builder()
        .heading(heading)
        .body(body)
        .build();
    dialog.add_responses(&[("ok", &gettext("_OK"))]);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("ok");
    dialog.choose_future(Some(session)).await;
}

async fn confirm_open(session: &ui::Session, url: &str) -> bool {
    confirm(session, &gettext("Open Link?"), url, &gettext("_Open")).await
}

/// The Telegram-login confirmation for a site (`loginUrlInfoRequestConfirmation`).
async fn confirm_login_url(
    session: &ui::Session,
    link: String,
    data: tdlib::types::LoginUrlInfoRequestConfirmation,
    client_id: i32,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Open Link?"))
        .body(data.url.as_str())
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");

    let options = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let log_in = gtk::CheckButton::with_label(&gettext_f(
        "Log in to {domain} with my Telegram account",
        &[("domain", &data.domain)],
    ));
    log_in.set_active(true);
    options.append(&log_in);
    let write_access = data.request_write_access.then(|| {
        let bot_name = session
            .model()
            .and_then(|model| model.try_user(data.bot_user_id))
            .map(|user| crate::strings::user_display_name(&user, true))
            .unwrap_or_else(|| gettext("the bot"));
        let check = gtk::CheckButton::with_label(&gettext_f(
            "Allow {bot} to send me messages",
            &[("bot", &bot_name)],
        ));
        check.set_active(true);
        // Write access only makes sense together with the login.
        log_in
            .bind_property("active", &check, "sensitive")
            .sync_create()
            .build();
        options.append(&check);
        check
    });
    dialog.set_extra_child(Some(&options));

    if dialog.choose_future(Some(session)).await != "open" {
        return;
    }
    if !log_in.is_active() {
        launch(session, &data.url);
        return;
    }
    let allow_write_access = write_access.is_some_and(|check| check.is_active());
    match tdlib::functions::get_external_link(link, allow_write_access, client_id).await {
        Ok(tdlib::enums::HttpUrl::HttpUrl(url)) => launch(session, &url.url),
        Err(e) => {
            toast(session, e.message);
            launch(session, &data.url);
        }
    }
}

/// Resolves a public username to its chat, reporting failures.
async fn resolve_username(session: &ui::Session, username: String) -> Option<model::Chat> {
    let model = session.model()?;
    match tdlib::functions::search_public_chat(username, model.client_().id()).await {
        Ok(tdlib::enums::Chat::Chat(chat)) => {
            let found = model.chat_or_fetch(chat.id).await;
            if found.is_none() {
                toast(session, gettext("Chat not found"));
            }
            found
        }
        Err(e) => {
            toast(session, e.message);
            None
        }
    }
}

/// The bot behind `chat`, if the chat is a private chat with a bot.
fn bot_of(chat: &model::Chat) -> Option<model::User> {
    match chat.chat_type() {
        model::ChatType::Private(user) => {
            matches!(user.user_type().0, tdlib::enums::UserType::Bot(_)).then_some(user)
        }
        model::ChatType::BasicGroup(_)
        | model::ChatType::Supergroup(_)
        | model::ChatType::Secret(_) => None,
    }
}

/// Stores `text` as the chat's draft so the composer shows it once the chat
/// opens (links carrying `?text=`).
async fn set_draft(
    session: &ui::Session,
    chat_id: ChatId,
    text: tdlib::types::FormattedText,
) {
    if text.text.is_empty() {
        return;
    }
    let Some(model) = session.model() else {
        return;
    };
    let date = glib::DateTime::now_utc()
        .map(|now| now.to_unix() as i32)
        .unwrap_or_default();
    let draft = tdlib::types::DraftMessage {
        reply_to: None,
        date,
        content: tdlib::enums::DraftMessageContent::Text(tdlib::types::DraftMessageContentText {
            text,
            link_preview_options: None,
        }),
        effect_id: 0,
        suggested_post_info: None,
    };
    if let Err(e) =
        tdlib::functions::set_chat_draft_message(chat_id, None, Some(draft), model.client_().id())
            .await
    {
        log::warn!("Failed to set the draft from a link: {e:?}");
    }
}

fn plain_text(text: String) -> tdlib::types::FormattedText {
    tdlib::types::FormattedText {
        text,
        entities: Vec::new(),
    }
}

/// Opens the private chat with `user` (links by phone number or token).
async fn open_user(
    session: &ui::Session,
    user: tdlib::types::User,
    draft_text: String,
    open_profile: bool,
) {
    let Some(model) = session.model() else {
        return;
    };
    let chat_id = match tdlib::functions::create_private_chat(user.id, false, model.client_().id())
        .await
    {
        Ok(tdlib::enums::Chat::Chat(chat)) => chat.id,
        Err(e) => {
            toast(session, e.message);
            return;
        }
    };
    if open_profile {
        session.show_chat_info(chat_id);
        return;
    }
    set_draft(session, chat_id, plain_text(draft_text)).await;
    show_chat(session, chat_id);
}

/// Lets the user pick one of their chats. Only chats already loaded into the
/// main chat list are offered.
async fn choose_chat(
    session: &ui::Session,
    title: &str,
    filter: impl Fn(&model::Chat) -> bool,
) -> Option<model::Chat> {
    /// Rows are real widgets (no virtualisation), so the list is bounded.
    const MAX_ROWS: usize = 200;

    let model = session.model()?;
    let chats = model.main_chat_list();

    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(380)
        .content_height(520)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .valign(gtk::Align::Start)
        .build();
    list.add_css_class("boxed-list");

    let (sender, receiver) = async_channel::bounded::<Option<model::Chat>>(1);
    let mut shown = 0;
    for position in 0..chats.n_items() {
        if shown == MAX_ROWS {
            break;
        }
        let Some(chat) = chats
            .item(position)
            .and_downcast::<model::ChatListItem>()
            .map(|item| item.chat_())
        else {
            continue;
        };
        if !filter(&chat) {
            continue;
        }
        shown += 1;
        let name = if chat.is_own_chat() {
            gettext("Saved Messages")
        } else {
            chat.title()
        };
        let row = adw::ActionRow::builder()
            .title(&name)
            .use_markup(false)
            .activatable(true)
            .build();
        let avatar = ui::Avatar::new();
        avatar.set_size(32);
        avatar.set_item(Some(chat.clone().upcast()));
        row.add_prefix(&avatar);
        row.connect_activated(clone!(
            #[strong]
            sender,
            #[weak]
            dialog,
            move |_| {
                let _ = sender.try_send(Some(chat.clone()));
                dialog.close();
            }
        ));
        list.append(&row);
    }

    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search"))
        .margin_top(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    search.connect_search_changed(clone!(
        #[weak]
        list,
        move |_| list.invalidate_filter()
    ));
    list.set_filter_func(clone!(
        #[weak]
        search,
        #[upgrade_or]
        true,
        move |row| {
            let query = search.text().to_lowercase();
            query.is_empty()
                || row
                    .downcast_ref::<adw::ActionRow>()
                    .is_some_and(|row| row.title().to_lowercase().contains(&query))
        }
    ));
    let empty = adw::StatusPage::builder()
        .icon_name("system-search-symbolic")
        .title(gettext("No Chats"))
        .build();
    empty.add_css_class("compact");
    list.set_placeholder(Some(&empty));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.append(&search);
    content.append(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build(),
    );
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&content));
    dialog.set_child(Some(&toolbar));
    dialog.connect_closed(move |_| {
        // A no-op when a row already answered.
        let _ = sender.try_send(None);
    });
    dialog.present(Some(session));

    receiver.recv().await.ok().flatten()
}

/// Whether bots can be added to `chat` by a link (a group the user is in).
fn is_group(chat: &model::Chat) -> bool {
    match chat.chat_type() {
        model::ChatType::BasicGroup(_) => true,
        model::ChatType::Supergroup(group) => !group.is_channel(),
        model::ChatType::Private(_) | model::ChatType::Secret(_) => false,
    }
}

async fn open_message_link(session: &ui::Session, url: String) {
    let Some(model) = session.model() else {
        return;
    };
    let info = match tdlib::functions::get_message_link_info(url, model.client_().id()).await {
        Ok(tdlib::enums::MessageLinkInfo::MessageLinkInfo(info)) => info,
        Err(e) => {
            toast(session, e.message);
            return;
        }
    };
    if info.chat_id == 0 {
        toast(session, gettext("This chat is not accessible"));
        return;
    }
    // The chat may be known to TDLib only; materialise it before selecting.
    if model.chat_or_fetch(info.chat_id).await.is_none() {
        toast(session, gettext("This chat is not accessible"));
        return;
    }
    let Some(message) = info.message else {
        show_chat(session, info.chat_id);
        toast(session, gettext("Message not found"));
        return;
    };
    match info.topic_id {
        Some(tdlib::enums::MessageTopic::Forum(topic)) => {
            session.select_chat_open_topic(info.chat_id, topic.forum_topic_id, Some(message.id));
        }
        // A comment or thread reply is shown in place inside its chat; the
        // remaining topic kinds have no dedicated view yet.
        Some(tdlib::enums::MessageTopic::Thread(_))
        | Some(tdlib::enums::MessageTopic::DirectMessages(_))
        | Some(tdlib::enums::MessageTopic::SavedMessages(_))
        | None => session.reveal_message_in_chat(info.chat_id, message.id),
    }
    session.show_chat_content();
}

async fn open_chat_invite(session: &ui::Session, invite_link: String) {
    use tdlib::enums::ChatJoinResult;
    use tdlib::enums::InviteLinkChatType;

    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    let info = match tdlib::functions::check_chat_invite_link(invite_link.clone(), client_id).await
    {
        Ok(tdlib::enums::ChatInviteLinkInfo::ChatInviteLinkInfo(info)) => info,
        Err(e) => {
            toast(session, e.message);
            return;
        }
    };
    // A member (or a chat open for preview) goes straight in.
    if info.chat_id != 0 && info.accessible_for == 0 {
        show_chat(session, info.chat_id);
        return;
    }

    let kind = match info.r#type {
        InviteLinkChatType::BasicGroup | InviteLinkChatType::Supergroup => gettext("Group"),
        InviteLinkChatType::Channel => gettext("Channel"),
    };
    let members = match info.r#type {
        InviteLinkChatType::BasicGroup | InviteLinkChatType::Supergroup => ngettext_f(
            "{n} member",
            "{n} members",
            info.member_count as u32,
            &[("n", &info.member_count.to_string())],
        ),
        InviteLinkChatType::Channel => ngettext_f(
            "{n} subscriber",
            "{n} subscribers",
            info.member_count as u32,
            &[("n", &info.member_count.to_string())],
        ),
    };
    let mut body = format!("{kind} · {members}");
    if !info.description.is_empty() {
        body.push_str("\n\n");
        body.push_str(&info.description);
    }
    if info.creates_join_request {
        body.push_str("\n\n");
        body.push_str(&gettext(
            "An administrator has to approve your request to join.",
        ));
    }
    if info.subscription_info.is_some() {
        // Paid subscriptions need the Stars payment flow.
        inform(session, &info.title, &body).await;
        toast(session, gettext("Paid subscriptions are not supported yet"));
        return;
    }
    let join_label = if info.creates_join_request {
        gettext("_Request to Join")
    } else {
        gettext("_Join")
    };
    if !confirm(session, &info.title, &body, &join_label).await {
        return;
    }

    match tdlib::functions::join_chat_by_invite_link(invite_link, client_id).await {
        Ok(ChatJoinResult::Success(data)) => {
            if model.chat_or_fetch(data.chat_id).await.is_some() {
                show_chat(session, data.chat_id);
            }
        }
        Ok(ChatJoinResult::RequestSent) => toast(session, gettext("Join request sent")),
        Ok(ChatJoinResult::GuardBotApprovalRequired(_)) => toast(
            session,
            gettext("Joining this chat needs a verification that is not supported yet"),
        ),
        Ok(ChatJoinResult::Declined) => toast(session, gettext("Your join request was declined")),
        Err(e) => toast(session, e.message),
    }
}

async fn open_chat_folder_invite(session: &ui::Session, invite_link: String) {
    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    let info =
        match tdlib::functions::check_chat_folder_invite_link(invite_link.clone(), client_id).await
        {
            Ok(tdlib::enums::ChatFolderInviteLinkInfo::ChatFolderInviteLinkInfo(info)) => info,
            Err(e) => {
                toast(session, e.message);
                return;
            }
        };
    let name = info.chat_folder_info.name.text.text;
    if info.missing_chat_ids.is_empty() {
        toast(
            session,
            gettext_f("You already have the folder {name}", &[("name", &name)]),
        );
        return;
    }
    let count = info.missing_chat_ids.len() as u32;
    let body = ngettext_f(
        "Add the folder and join {n} chat from it?",
        "Add the folder and join {n} chats from it?",
        count,
        &[("n", &count.to_string())],
    );
    if !confirm(session, &name, &body, &gettext("_Add Folder")).await {
        return;
    }
    match tdlib::functions::add_chat_folder_by_invite_link(
        invite_link,
        info.missing_chat_ids,
        client_id,
    )
    .await
    {
        Ok(()) => toast(session, gettext_f("Folder {name} added", &[("name", &name)])),
        Err(e) => toast(session, e.message),
    }
}

async fn start_bot(session: &ui::Session, data: tdlib::types::InternalLinkTypeBotStart) {
    let Some(chat) = resolve_username(session, data.bot_username).await else {
        return;
    };
    let Some(bot) = bot_of(&chat) else {
        toast(session, gettext("This link does not lead to a bot"));
        return;
    };
    show_chat(session, chat.id());
    if data.start_parameter.is_empty() {
        return;
    }
    // Without autostart the official clients wait for the Start button.
    if !data.autostart
        && !confirm(
            session,
            &gettext("Start Bot?"),
            &gettext_f(
                "{name} will receive the start command from this link.",
                &[("name", &chat.title())],
            ),
            &gettext("_Start"),
        )
        .await
    {
        return;
    }
    if let Err(e) = tdlib::functions::send_bot_start_message(
        bot.id(),
        chat.id(),
        data.start_parameter,
        chat.session_().client_().id(),
    )
    .await
    {
        toast(session, e.message);
    }
}

async fn start_bot_in_group(
    session: &ui::Session,
    data: tdlib::types::InternalLinkTypeBotStartInGroup,
) {
    let Some(bot_chat) = resolve_username(session, data.bot_username).await else {
        return;
    };
    let Some(bot) = bot_of(&bot_chat) else {
        toast(session, gettext("This link does not lead to a bot"));
        return;
    };
    let Some(group) = choose_chat(session, &gettext("Add Bot to Group"), is_group).await else {
        return;
    };
    let client_id = group.session_().client_().id();
    // shortcut: the link's suggested administrator rights are not applied;
    // the bot joins as a regular member.
    let result = if data.start_parameter.is_empty() {
        tdlib::functions::add_chat_member(group.id(), bot.id(), 0, client_id)
            .await
            .map(|_| ())
    } else {
        tdlib::functions::send_bot_start_message(
            bot.id(),
            group.id(),
            data.start_parameter,
            client_id,
        )
        .await
        .map(|_| ())
    };
    match result {
        Ok(()) => show_chat(session, group.id()),
        Err(e) => toast(session, e.message),
    }
}

fn open_proxy(session: &ui::Session, proxy: Option<tdlib::types::Proxy>) {
    use tdlib::enums::ProxyType;
    use utils::proxy_link::ProxyKindTag;

    let Some(proxy) = proxy else {
        toast(session, gettext("The proxy link is invalid"));
        return;
    };
    let (Some(model), Some(window)) = (
        session.model(),
        session.root().and_downcast::<gtk::Window>(),
    ) else {
        return;
    };
    ui::ProxyEditor::for_link(&window, &model.client_(), &proxy_link(proxy));

    /// The proxy editor's prefill format for a TDLib proxy.
    fn proxy_link(proxy: tdlib::types::Proxy) -> utils::proxy_link::ProxyLink {
        let (kind, secret, username, password) = match proxy.r#type {
            ProxyType::Mtproto(data) => (
                ProxyKindTag::Mtproto,
                data.secret,
                String::new(),
                String::new(),
            ),
            ProxyType::Socks5(data) => (
                ProxyKindTag::Socks5,
                String::new(),
                data.username,
                data.password,
            ),
            ProxyType::Http(data) => (
                ProxyKindTag::Http,
                String::new(),
                data.username,
                data.password,
            ),
        };
        utils::proxy_link::ProxyLink {
            server: proxy.server,
            port: u16::try_from(proxy.port).unwrap_or_default(),
            kind,
            secret,
            username,
            password,
            name: None,
        }
    }
}

async fn confirm_phone_number(
    session: &ui::Session,
    data: tdlib::types::InternalLinkTypePhoneNumberConfirmation,
) {
    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    if let Err(e) = tdlib::functions::send_phone_number_code(
        data.phone_number.clone(),
        None,
        tdlib::enums::PhoneNumberCodeType::ConfirmOwnership(
            tdlib::types::PhoneNumberCodeTypeConfirmOwnership { hash: data.hash },
        ),
        client_id,
    )
    .await
    {
        toast(session, e.message);
        return;
    }

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Confirm Phone Number"))
        .body(gettext_f(
            "Enter the code sent to {number} to keep the account from being deleted.",
            &[("number", &data.phone_number)],
        ))
        .build();
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("confirm", &gettext("C_onfirm")),
    ]);
    dialog.set_default_response(Some("confirm"));
    dialog.set_close_response("cancel");
    let entry = gtk::Entry::builder()
        .placeholder_text(gettext("Code"))
        .input_purpose(gtk::InputPurpose::Digits)
        .activates_default(true)
        .build();
    dialog.set_extra_child(Some(&entry));
    if dialog.choose_future(Some(session)).await != "confirm" {
        return;
    }
    match tdlib::functions::check_phone_number_code(entry.text().trim().to_owned(), client_id)
        .await
    {
        Ok(()) => toast(session, gettext("Phone number confirmed")),
        Err(e) => toast(session, e.message),
    }
}

async fn confirm_qr_login(session: &ui::Session, link: String) {
    let Some(model) = session.model() else {
        return;
    };
    if !confirm(
        session,
        &gettext("Log In Another Device?"),
        &gettext(
            "The device showing this QR code will get full access to your account. Only \
             continue if you started this login yourself.",
        ),
        &gettext("_Log In"),
    )
    .await
    {
        return;
    }
    match tdlib::functions::confirm_qr_code_authentication(link, model.client_().id()).await {
        Ok(tdlib::enums::Session::Session(device)) => toast(
            session,
            gettext_f(
                "Logged in: {device}",
                &[(
                    "device",
                    &format!("{} ({})", device.application_name, device.device_model),
                )],
            ),
        ),
        Err(e) => toast(session, e.message),
    }
}

async fn show_deep_link_info(session: &ui::Session, link: String) {
    let Some(model) = session.model() else {
        return;
    };
    match tdlib::functions::get_deep_link_info(link, model.client_().id()).await {
        Ok(tdlib::enums::DeepLinkInfo::DeepLinkInfo(info)) => {
            let mut body = info.text.text;
            if info.need_update_application {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(&gettext(
                    "This link needs a newer version of the application.",
                ));
            }
            inform(session, &gettext("Telegram Link"), &body).await;
        }
        Err(e) => toast(session, e.message),
    }
}

/// Classifies `link` through TDLib and acts on the result.
async fn dispatch(session: &ui::Session, link: String) {
    use tdlib::enums::InternalLinkType as Link;

    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    let link_type = match tdlib::functions::get_internal_link_type(link.clone(), client_id).await {
        Ok(link_type) => link_type,
        Err(e) => {
            // Not an internal link (a t.me page without special handling).
            if tg_link::is_web_link(&link) {
                launch(session, &link);
            } else {
                toast(session, e.message);
            }
            return;
        }
    };

    match link_type {
        // --- Chats, users and messages ---
        Link::PublicChat(data) => {
            let Some(chat) = resolve_username(session, data.chat_username).await else {
                return;
            };
            if data.open_profile {
                session.show_chat_info(chat.id());
            } else {
                set_draft(session, chat.id(), plain_text(data.draft_text)).await;
                show_chat(session, chat.id());
            }
        }
        Link::Message(data) => open_message_link(session, data.url).await,
        Link::MessageDraft(data) => {
            let Some(chat) = choose_chat(session, &gettext("Share to…"), |_| true).await else {
                return;
            };
            set_draft(session, chat.id(), data.text).await;
            show_chat(session, chat.id());
        }
        Link::UserPhoneNumber(data) => {
            match tdlib::functions::search_user_by_phone_number(
                data.phone_number,
                false,
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::User::User(user)) => {
                    open_user(session, user, data.draft_text, data.open_profile).await
                }
                Err(e) => toast(session, e.message),
            }
        }
        Link::UserToken(data) => {
            match tdlib::functions::search_user_by_token(data.token, client_id).await {
                Ok(tdlib::enums::User::User(user)) => {
                    open_user(session, user, String::new(), false).await
                }
                Err(e) => toast(session, e.message),
            }
        }
        Link::SavedMessages => show_chat(session, model.me_().id()),
        Link::MyProfilePage(_) => session.show_chat_info(model.me_().id()),
        Link::ChatSelection => session.imp().split_view.set_show_content(false),
        Link::Search => session.begin_chats_search(),
        Link::ContactsPage(_) | Link::NewPrivateChat => {
            if let Err(e) = WidgetExt::activate_action(session, "session.show-contacts", None) {
                log::warn!("Failed to show the contacts: {e}");
            }
        }

        // --- Invitations ---
        Link::ChatInvite(data) => open_chat_invite(session, data.invite_link).await,
        Link::ChatFolderInvite(data) => open_chat_folder_invite(session, data.invite_link).await,

        // --- Bots ---
        Link::BotStart(data) => start_bot(session, data).await,
        Link::BotStartInGroup(data) => start_bot_in_group(session, data).await,
        Link::Game(data) => {
            // The bot is reachable; the game itself needs a web view.
            if let Some(chat) = resolve_username(session, data.bot_username).await {
                show_chat(session, chat.id());
            }
            toast(session, gettext("Games are not supported yet"));
        }
        Link::WebApp(_) | Link::MainWebApp(_) | Link::AttachmentMenuBot(_) => {
            toast(session, gettext("Mini apps are not supported yet"))
        }
        Link::BotAddToChannel(_) | Link::RequestManagedBot(_) => {
            toast(session, gettext("This bot link is not supported yet"))
        }

        // --- Stickers and appearance ---
        Link::StickerSet(data) => {
            match tdlib::functions::search_sticker_set(data.sticker_set_name, false, client_id)
                .await
            {
                Ok(tdlib::enums::StickerSet::StickerSet(set)) => session.show_sticker_pack(set.id),
                Err(e) => toast(session, e.message),
            }
        }
        Link::Background(_) => toast(
            session,
            gettext("Chat backgrounds from links are not supported yet"),
        ),
        Link::Theme(_) => toast(session, gettext("Themes from links are not supported yet")),
        Link::TextCompositionStyle(_) => toast(
            session,
            gettext("Text composition styles are not supported yet"),
        ),
        Link::LanguagePack(_) => {
            toast(session, gettext("Language packs are not supported yet"))
        }

        // --- Settings, connection and account ---
        Link::Settings(data) => {
            open_settings(session, data.section).await;
        }
        Link::Proxy(data) => open_proxy(session, data.proxy),
        Link::PhoneNumberConfirmation(data) => confirm_phone_number(session, data).await,
        Link::AuthenticationCode(data) => {
            // The code belongs to a login in progress elsewhere; the logged-in
            // account only shows it with the warning the official clients use.
            inform(
                session,
                &gettext("Login Code"),
                &gettext_f(
                    "{code}\n\nThis code can be used to log in to your Telegram account. Never \
                     give it to anyone, even if they say they are from Telegram.",
                    &[("code", &data.code)],
                ),
            )
            .await;
        }
        Link::QrCodeAuthentication => confirm_qr_login(session, link).await,
        Link::PassportDataRequest(_) => {
            toast(session, gettext("Telegram Passport is not supported yet"))
        }
        Link::Oauth(_) => toast(session, gettext("Logging in to sites is not supported yet")),

        // --- Pages ---
        // The reader itself falls back to the browser when TDLib has no
        // instant view for the page.
        Link::InstantView(data) => ui::session::instant_view::open(session, &data.url),
        Link::UnknownDeepLink(data) => show_deep_link_info(session, data.link).await,

        // --- Calls and stories ---
        Link::VideoChat(data) => {
            if let Some(chat) = resolve_username(session, data.chat_username).await {
                show_chat(session, chat.id());
                // shortcut: `invite_hash` (joining as a speaker) is not passed
                // on; the window joins the way its Join button does.
                open_video_chat(session, &chat).await;
            }
        }
        Link::GroupCall(data) => {
            calls::GroupCallWindow::present_for_link(&model, &data.invite_link, session)
        }
        Link::CallsPage(_) => session.show_calls(),
        Link::Story(data) => {
            if let Some(chat) = resolve_username(session, data.story_poster_username).await {
                stories::open_story(session, chat.id(), data.story_id);
            }
        }
        Link::NewStory(_) => stories::present_post_story(session),
        Link::StoryAlbum(data) => {
            // The album's poster is reachable; albums have no view yet.
            if let Some(chat) = resolve_username(session, data.story_album_owner_username).await {
                session.show_chat_info(chat.id());
            }
            toast(session, gettext("Story albums are not supported yet"));
        }
        Link::LiveStory(_) => toast(session, gettext("Live stories are not supported yet")),

        // --- Creating chats ---
        Link::NewGroupChat => profile::present_new_chat(session, profile::NewChatKind::Group),
        Link::NewChannelChat => profile::present_new_chat(session, profile::NewChatKind::Channel),
        Link::DirectMessagesChat(data) => {
            if let Some(chat) = resolve_username(session, data.channel_username).await {
                show_chat(session, chat.id());
            }
            toast(
                session,
                gettext("Channel direct messages are not supported yet"),
            );
        }
        Link::BusinessChat(data) => {
            match tdlib::functions::get_business_chat_link_info(data.link_name, client_id).await {
                Ok(tdlib::enums::BusinessChatLinkInfo::BusinessChatLinkInfo(info)) => {
                    if model.chat_or_fetch(info.chat_id).await.is_none() {
                        toast(session, gettext("This chat is not accessible"));
                        return;
                    }
                    set_draft(session, info.chat_id, info.text).await;
                    show_chat(session, info.chat_id);
                }
                Err(e) => toast(session, e.message),
            }
        }

        // --- Payments, Premium, Stars and gifts ---
        Link::Invoice(data) => payments::open_invoice_name(session, data.invoice_name),
        Link::PremiumFeaturesPage(_) => premium::show_premium(session),
        Link::PremiumGiftCode(data) => apply_premium_gift_code(session, data.code).await,
        Link::PremiumGiftPurchase(_) => toast(
            session,
            gettext("Buying Telegram Premium as a gift is not supported yet"),
        ),
        Link::RestorePurchases => toast(
            session,
            gettext("Purchases are made in the mobile apps; there is nothing to restore here"),
        ),
        Link::StarPurchase(_) => premium::show_stars(session),
        Link::GiftAuction(_) | Link::GiftCollection(_) | Link::UpgradedGift(_) => {
            toast(session, gettext("Gifts from links are not supported yet"))
        }
        Link::ChatBoost(data) => {
            match tdlib::functions::get_chat_boost_link_info(data.url, client_id).await {
                Ok(tdlib::enums::ChatBoostLinkInfo::ChatBoostLinkInfo(info)) => {
                    if info.chat_id == 0 || model.chat_or_fetch(info.chat_id).await.is_none() {
                        toast(session, gettext("This chat is not accessible"));
                        return;
                    }
                    premium::show_chat_boosts(session, info.chat_id);
                }
                Err(e) => toast(session, e.message),
            }
        }
        Link::ChatAffiliateProgram(_) => {
            toast(session, gettext("Affiliate programs are not supported yet"))
        }
    }
}

/// Opens the window of `chat`'s video chat, asking TDLib for the chat when
/// the video chat is not known yet.
async fn open_video_chat(session: &ui::Session, chat: &model::Chat) {
    let Some(model) = session.model() else {
        return;
    };
    let manager = model.call_manager();
    if manager.video_chat(chat.id()).is_none()
        && let Ok(tdlib::enums::Chat::Chat(td_chat)) =
            tdlib::functions::get_chat(chat.id(), model.client_().id()).await
    {
        manager.set_chat_video_chat(chat.id(), &td_chat.video_chat);
    }
    let group_call_id = manager
        .video_chat(chat.id())
        .map(|video_chat| video_chat.group_call_id)
        .unwrap_or(0);
    if group_call_id == 0 {
        toast(session, gettext("This chat has no video chat right now"));
        return;
    }
    let window = session.root().and_downcast::<gtk::Window>();
    calls::GroupCallWindow::present_for(
        &model,
        &manager.group_call(group_call_id),
        Some(chat),
        window.as_ref(),
    );
}

/// Shows what a Premium gift code gives and applies it on confirmation
/// (`checkPremiumGiftCode`, `applyPremiumGiftCode`).
async fn apply_premium_gift_code(session: &ui::Session, code: String) {
    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    let info = match tdlib::functions::check_premium_gift_code(code.clone(), client_id).await {
        Ok(tdlib::enums::PremiumGiftCodeInfo::PremiumGiftCodeInfo(info)) => info,
        Err(e) => {
            toast(session, e.message);
            return;
        }
    };
    let duration = if info.month_count > 0 {
        ngettext_f(
            "{n} month of Telegram Premium",
            "{n} months of Telegram Premium",
            info.month_count as u32,
            &[("n", &info.month_count.to_string())],
        )
    } else {
        ngettext_f(
            "{n} day of Telegram Premium",
            "{n} days of Telegram Premium",
            info.day_count as u32,
            &[("n", &info.day_count.to_string())],
        )
    };
    let heading = gettext("Gift Link");
    if info.use_date != 0 {
        let body = gettext_f(
            "{duration}\n\nThis link was already used.",
            &[("duration", &duration)],
        );
        inform(session, &heading, &body).await;
        return;
    }
    if info.user_id != 0 && info.user_id != model.me_().id() {
        let body = gettext_f(
            "{duration}\n\nThis link is meant for another user.",
            &[("duration", &duration)],
        );
        inform(session, &heading, &body).await;
        return;
    }
    if !confirm(session, &heading, &duration, &gettext("_Activate")).await {
        return;
    }
    match tdlib::functions::apply_premium_gift_code(code, client_id).await {
        Ok(()) => toast(session, gettext("Telegram Premium activated")),
        Err(e) => toast(session, e.message),
    }
}

/// Opens the part of the application a settings link names. Sections
/// without a page of their own open the preferences at the top.
async fn open_settings(session: &ui::Session, section: Option<tdlib::enums::SettingsSection>) {
    use tdlib::enums::SettingsSection as Section;

    let preferences = |tag: Option<&str>| {
        let window = ui::PreferencesWindow::new(session);
        window.present(Some(session));
        if let Some(tag) = tag {
            window.open_page(tag);
        }
        window
    };
    let Some(section) = section else {
        preferences(None);
        return;
    };
    match section {
        Section::Appearance(_) => {
            preferences(Some("appearance"));
        }
        Section::ChatFolders(_) => {
            preferences(Some("folders"));
        }
        Section::DataAndStorage(data) => {
            let window = preferences(Some("data-storage"));
            let subsection = data.subsection.as_str();
            if subsection.starts_with("storage") {
                window.push_subpage(&settings::StorageUsagePage::new(session));
            } else if subsection.starts_with("usage") {
                window.push_subpage(&settings::NetworkUsagePage::new(session));
            }
        }
        Section::Devices(_) => {
            preferences(Some("sessions"));
        }
        Section::Language(_) => {
            preferences(Some("language"));
        }
        Section::Notifications(_) => {
            preferences(Some("notifications"));
        }
        Section::PrivacyAndSecurity(data) => {
            let subsection = data.subsection.as_str();
            if subsection.starts_with("2sv") {
                preferences(Some("two-step"));
            } else if subsection.starts_with("passcode") {
                preferences(Some("passcode"));
            } else {
                let window = preferences(Some("privacy"));
                if subsection.starts_with("blocked") {
                    window.push_subpage(&settings::BlockedUsersPage::new(session));
                } else if subsection.starts_with("active-websites") {
                    window.push_subpage(&settings::ConnectedWebsitesPage::new(session));
                }
            }
        }
        Section::Business(_) => ui::session::business::show_business_settings(session),
        Section::EditProfile(data) => {
            if data.subsection == "emoji-status" {
                premium::pick_emoji_status(session);
            } else {
                profile::present_own_profile(session);
            }
        }
        Section::MyStars(_) => premium::show_stars(session),
        Section::Premium => premium::show_premium(session),
        Section::SendGift(data) => {
            let Some(model) = session.model() else {
                return;
            };
            if data.subsection == "self" {
                premium::send_gift(session, model.me_().id());
                return;
            }
            let is_person = |chat: &model::Chat| match chat.chat_type() {
                model::ChatType::Private(user) => {
                    matches!(user.user_type().0, tdlib::enums::UserType::Regular)
                }
                model::ChatType::BasicGroup(_)
                | model::ChatType::Supergroup(_)
                | model::ChatType::Secret(_) => false,
            };
            if let Some(chat) = choose_chat(session, &gettext("Send a Gift"), is_person).await {
                premium::send_gift(session, chat.id());
            }
        }
        Section::Faq => launch(session, "https://telegram.org/faq"),
        Section::PrivacyPolicy => launch(session, "https://telegram.org/privacy"),
        // No page of their own in this client.
        Section::AskQuestion
        | Section::Features
        | Section::InAppBrowser(_)
        | Section::MyGrams
        | Section::PowerSaving(_)
        | Section::QrCode(_)
        | Section::Search => {
            preferences(None);
        }
    }
}

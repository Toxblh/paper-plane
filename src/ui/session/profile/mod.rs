//! Profile and chat management pages.
//!
//! The pages are plain `AdwNavigationPage`s pushed onto the navigation view
//! of a hosting `AdwDialog` (the chat info dialog, or a bare host created by
//! [`host_dialog`] for flows that start from the session, such as creating a
//! group). Every page gets a [`Nav`], which carries the session, pushes and
//! pops pages and reports errors as toasts.

mod admin_rights;
mod contacts;
mod create_chat;
mod edit_chat;
mod event_log;
mod extras;
mod helpers;
mod invite_links;
mod media_cell;
mod members;
mod own_profile;
mod permissions;
mod photo_gallery;
mod reactions;
mod report;
mod shared_media;
mod user_picker;

use std::future::Future;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

pub(crate) use self::contacts::blocked_users_page;
pub(crate) use self::contacts::common_groups_page;
pub(crate) use self::contacts::contact_editor_page;
pub(crate) use self::create_chat::NewChatKind;
pub(crate) use self::create_chat::present_new_chat;
pub(crate) use self::edit_chat::edit_chat_page;
pub(crate) use self::event_log::event_log_page;
// `extras_groups` and `status_badge` are the profile page's hooks for calls,
// gifts, stories, boosts and the Premium badge (see `extras.rs`).
pub(crate) use self::extras::extras_groups;
pub(crate) use self::extras::own_account_group;
pub(crate) use self::extras::status_badge;
pub(crate) use self::extras::status_badge_for_user;
pub(crate) use self::helpers::AdminRight;
pub(crate) use self::helpers::GroupKind;
pub(crate) use self::helpers::birthdate_text;
pub(crate) use self::helpers::display_link;
pub(crate) use self::helpers::display_phone_number;
pub(crate) use self::helpers::permission_summary;
pub(crate) use self::helpers::username_link;
pub(crate) use self::helpers::username_mention;
pub(crate) use self::invite_links::invite_links_page;
pub(crate) use self::members::MembersMode;
pub(crate) use self::members::add_members;
pub(crate) use self::members::members_page;
pub(crate) use self::own_profile::own_profile_page;
pub(crate) use self::own_profile::present_own_profile;
pub(crate) use self::permissions::default_permissions_page;
pub(crate) use self::photo_gallery::photo_gallery_page;
pub(crate) use self::report::report_chat;
pub(crate) use self::shared_media::shared_media_icon;
pub(crate) use self::shared_media::shared_media_page;
pub(crate) use self::shared_media::shared_media_title;
pub(crate) use self::user_picker::user_matches;
use crate::model;
use crate::ui;
use crate::utils;

/// Navigation and feedback handle shared by all profile pages.
///
/// Widgets are held weakly, so closures stored on rows and buttons can keep a
/// `Nav` without creating reference cycles through the page they live in.
#[derive(Clone, Debug)]
pub(crate) struct Nav {
    session: model::ClientStateSession,
    view: glib::WeakRef<adw::NavigationView>,
    toasts: glib::WeakRef<adw::ToastOverlay>,
    /// The main window the hosting dialog was presented on.
    parent: glib::WeakRef<gtk::Widget>,
}

impl Nav {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        view: &adw::NavigationView,
        toasts: &adw::ToastOverlay,
        parent: Option<&gtk::Widget>,
    ) -> Self {
        let weak_parent = glib::WeakRef::new();
        weak_parent.set(parent);
        Self {
            session: session.clone(),
            view: view.downgrade(),
            toasts: toasts.downgrade(),
            parent: weak_parent,
        }
    }

    pub(crate) fn session(&self) -> &model::ClientStateSession {
        &self.session
    }

    pub(crate) fn client_id(&self) -> i32 {
        self.session.client_().id()
    }

    pub(crate) fn push(&self, page: &adw::NavigationPage) {
        if let Some(view) = self.view.upgrade() {
            view.push(page);
        }
    }

    pub(crate) fn pop(&self) {
        if let Some(view) = self.view.upgrade() {
            view.pop();
        }
    }

    /// Leaves the current page; closes the host when it is the only page.
    pub(crate) fn pop_or_close(&self) {
        match self.view.upgrade() {
            Some(view) if view.navigation_stack().n_items() > 1 => {
                view.pop();
            }
            _ => self.close(),
        }
    }

    pub(crate) fn toast(&self, text: &str) {
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(adw::Toast::builder().title(text).use_markup(false).timeout(3).build());
        }
    }

    pub(crate) fn error(&self, error: &tdlib::types::Error) {
        log::warn!("Profile request failed: {error:?}");
        self.toast(&error.message);
    }

    /// A widget to parent dialogs and file choosers on.
    pub(crate) fn widget(&self) -> Option<gtk::Widget> {
        self.view.upgrade().map(|view| view.upcast())
    }

    /// The toplevel window, for file dialogs.
    pub(crate) fn window(&self) -> Option<gtk::Window> {
        self.widget()
            .and_then(|widget| widget.root())
            .and_downcast::<gtk::Window>()
    }

    /// The session widget of the main window this was opened from.
    pub(crate) fn ui_session(&self) -> Option<ui::Session> {
        let from = |widget: gtk::Widget| {
            let root = widget.root()?;
            utils::descendant::<_, ui::Session>(&root)
        };
        self.parent
            .upgrade()
            .and_then(from)
            .or_else(|| self.widget().and_then(from))
    }

    /// Closes the host: the dialog the pages live in, or their own window
    /// (the contacts window) – never the main window.
    pub(crate) fn close(&self) {
        let Some(widget) = self.widget() else {
            return;
        };
        if let Some(dialog) = widget
            .ancestor(adw::Dialog::static_type())
            .and_downcast::<adw::Dialog>()
        {
            dialog.close();
            return;
        }
        let main_root = self.parent.upgrade().and_then(|parent| parent.root());
        if let Some(window) = widget.root().and_downcast::<gtk::Window>()
            && main_root.is_some_and(|root| root != *window.upcast_ref::<gtk::Root>())
        {
            window.close();
        }
    }

    /// Closes the dialog and switches the main window to the chat.
    pub(crate) fn open_chat(&self, chat_id: i64) {
        let session = self.ui_session();
        self.close();
        if let Some(session) = session {
            session.select_chat_with_return(chat_id);
        }
    }

    /// Closes the dialog and scrolls the chat to a message.
    pub(crate) fn open_message(&self, chat_id: i64, message_id: i64) {
        let session = self.ui_session();
        self.close();
        if let Some(session) = session {
            session.select_chat_and_reveal(chat_id, message_id);
        }
    }

    /// Opens the profile of another chat on top of the current pages.
    pub(crate) fn push_chat_profile(&self, chat: &model::Chat) {
        self.push(&ui::ChatInfoWindow::profile_page(self, chat));
    }

    /// Opens the profile of a user, creating the private chat when needed.
    pub(crate) fn push_user_profile(&self, user_id: i64) {
        if let Some(chat) = self.session.try_chat(user_id) {
            self.push_chat_profile(&chat);
            return;
        }
        let nav = self.clone();
        let client_id = self.client_id();
        self.run(async move {
            let tdlib::enums::Chat::Chat(chat) =
                tdlib::functions::create_private_chat(user_id, false, client_id).await?;
            if let Some(chat) = nav.session.chat_or_fetch(chat.id).await {
                nav.push_chat_profile(&chat);
            }
            Ok(())
        });
    }

    /// Runs a request in the background and shows its error as a toast.
    pub(crate) fn run<F>(&self, future: F)
    where
        F: Future<Output = Result<(), tdlib::types::Error>> + 'static,
    {
        let nav = self.clone();
        utils::spawn(async move {
            if let Err(e) = future.await {
                nav.error(&e);
            }
        });
    }
}

/// A navigation page with a header bar around `child`.
pub(crate) fn page(
    title: &str,
    child: &impl IsA<gtk::Widget>,
) -> (adw::NavigationPage, adw::HeaderBar) {
    let header = adw::HeaderBar::new();
    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header);
    toolbar_view.set_content(Some(child));
    let page = adw::NavigationPage::new(&toolbar_view, title);
    (page, header)
}

/// A navigation page holding an `AdwPreferencesPage`.
pub(crate) fn prefs_page(title: &str) -> (adw::NavigationPage, adw::HeaderBar, adw::PreferencesPage) {
    let prefs = adw::PreferencesPage::new();
    let (page, header) = page(title, &prefs);
    (page, header, prefs)
}

/// A preferences group, already added to `prefs`.
pub(crate) fn group(prefs: &adw::PreferencesPage, title: &str) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder().title(title).build();
    prefs.add(&group);
    group
}

/// A "property" row: dim field name above the value.
pub(crate) fn property_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(value)
        .subtitle_selectable(false)
        .use_markup(false)
        .build();
    row.add_css_class("property");
    row
}

/// A row that navigates somewhere: title, optional subtitle, chevron.
pub(crate) fn link_row(title: &str, subtitle: &str, icon_name: Option<&str>) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .activatable(true)
        .build();
    if let Some(icon_name) = icon_name {
        row.add_prefix(&gtk::Image::from_icon_name(icon_name));
    }
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

/// A button-like row for an action.
pub(crate) fn button_row(title: &str, destructive: bool) -> adw::ButtonRow {
    let row = adw::ButtonRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    if destructive {
        row.add_css_class("destructive-action");
    }
    row
}

/// A suggested-action header button ("Save", "Create", …).
pub(crate) fn header_action_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("suggested-action");
    button
}

/// A combo row over a list of second counts ("Off", "1 hour", …).
pub(crate) fn duration_combo_row(title: &str, options: &[i32], selected: i32) -> adw::ComboRow {
    let labels: Vec<String> = options
        .iter()
        .map(|seconds| helpers::duration_option_label(*seconds))
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .build();
    row.set_selected(helpers::option_index(options, selected));
    row
}

/// The value currently chosen in a [`duration_combo_row`].
pub(crate) fn selected_option(row: &adw::ComboRow, options: &[i32]) -> i32 {
    options
        .get(row.selected() as usize)
        .copied()
        .unwrap_or_default()
}

/// A centered status page for empty or failed lists.
pub(crate) fn placeholder(icon_name: &str, title: &str) -> adw::StatusPage {
    let status = adw::StatusPage::builder()
        .icon_name(icon_name)
        .title(title)
        .build();
    status.add_css_class("compact");
    status
}

/// Copies `text` and confirms with a toast.
pub(crate) fn copy_to_clipboard(nav: &Nav, text: &str) {
    if let Some(widget) = nav.widget() {
        widget.clipboard().set_text(text);
        nav.toast(&gettext("Copied to clipboard"));
    }
}

/// Makes a row copy `text` when activated.
pub(crate) fn make_copyable(row: &adw::ActionRow, nav: &Nav, text: &str) {
    row.set_activatable(true);
    row.set_tooltip_text(Some(&gettext("Copy")));
    let nav = nav.clone();
    let text = text.to_owned();
    row.connect_activated(move |_| copy_to_clipboard(&nav, &text));
}

/// Asks for a destructive confirmation; resolves to `true` when confirmed.
pub(crate) async fn confirm(nav: &Nav, heading: &str, body: &str, action: &str) -> bool {
    let Some(widget) = nav.widget() else {
        return false;
    };
    let dialog = ui::destructive_confirmation_dialog(
        heading,
        body,
        ("cancel", &gettext("_Cancel")),
        ("confirm", action),
    );
    dialog.choose_future(Some(&widget)).await == "confirm"
}

/// Lets the user pick one image file; resolves to its local path.
pub(crate) async fn choose_image(nav: &Nav) -> Option<String> {
    let window = nav.window()?;
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Images")));
    for mime in ["image/png", "image/jpeg", "image/webp"] {
        filter.add_mime_type(mime);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);

    let dialog = gtk::FileDialog::builder()
        .title(gettext("Choose a Photo"))
        .filters(&filters)
        .modal(true)
        .build();

    let file = dialog.open_future(Some(&window)).await.ok()?;
    file.path()
        .and_then(|path| path.to_str().map(str::to_owned))
}

/// The `InputChatPhoto` of a local image file.
pub(crate) fn input_photo(path: String) -> tdlib::enums::InputChatPhoto {
    tdlib::enums::InputChatPhoto::Static(tdlib::types::InputChatPhotoStatic {
        photo: tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal { path }),
    })
}

/// Which kind of group a chat is, or `None` for private and secret chats.
pub(crate) fn group_kind(chat: &model::Chat) -> Option<GroupKind> {
    match chat.chat_type() {
        model::ChatType::BasicGroup(_) => Some(GroupKind::BasicGroup),
        model::ChatType::Supergroup(supergroup) => Some(if supergroup.is_channel() {
            GroupKind::Channel
        } else {
            GroupKind::Supergroup {
                is_forum: supergroup.is_forum(),
            }
        }),
        model::ChatType::Private(_) | model::ChatType::Secret(_) => None,
    }
}

/// The current user's member status in a group chat.
pub(crate) fn my_status(chat: &model::Chat) -> Option<tdlib::enums::ChatMemberStatus> {
    match chat.chat_type() {
        model::ChatType::BasicGroup(basic_group) => Some(basic_group.status().0),
        model::ChatType::Supergroup(supergroup) => Some(supergroup.status().0),
        model::ChatType::Private(_) | model::ChatType::Secret(_) => None,
    }
}

/// Whether the current user holds an administrator right in the chat.
pub(crate) fn i_can(chat: &model::Chat, right: helpers::AdminRight) -> bool {
    match (my_status(chat), group_kind(chat)) {
        (Some(status), Some(kind)) => helpers::status_allows(&status, right, kind),
        _ => false,
    }
}

/// Whether the current user is the owner or an administrator of the chat.
pub(crate) fn i_am_admin(chat: &model::Chat) -> bool {
    matches!(
        my_status(chat),
        Some(
            tdlib::enums::ChatMemberStatus::Creator(_)
                | tdlib::enums::ChatMemberStatus::Administrator(_)
        )
    )
}

pub(crate) fn i_am_owner(chat: &model::Chat) -> bool {
    matches!(
        my_status(chat),
        Some(tdlib::enums::ChatMemberStatus::Creator(_))
    )
}

/// The current Unix time.
pub(crate) fn unix_now() -> i64 {
    glib::DateTime::now_utc().map_or(0, |now| now.to_unix())
}

/// A short localized date and time for list rows.
pub(crate) fn date_time_text(unix_time: i32) -> String {
    glib::DateTime::from_unix_local(i64::from(unix_time))
        .and_then(|date| date.format("%x %H:%M"))
        .map(Into::into)
        .unwrap_or_default()
}

/// A bare dialog with a toast overlay and a navigation view, for flows that
/// are not attached to a chat profile.
pub(crate) fn host_dialog(
    session: &model::ClientStateSession,
    parent: &impl IsA<gtk::Widget>,
    content_width: i32,
    content_height: i32,
) -> (adw::Dialog, Nav) {
    let view = adw::NavigationView::new();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder()
        .child(&toasts)
        .content_width(content_width)
        .content_height(content_height)
        .build();
    let nav = Nav::new(session, &view, &toasts, Some(parent.upcast_ref()));
    (dialog, nav)
}

/// Calls `callback` whenever `property` of a model object changes, for as
/// long as `owner` is alive. The callback must only hold weak widget
/// references; the handler is disconnected when `owner` is destroyed.
pub(crate) fn watch_property<O: IsA<glib::Object>>(
    owner: &impl IsA<gtk::Widget>,
    object: &O,
    property: &str,
    callback: impl Fn() + 'static,
) {
    let handler = object.connect_notify_local(Some(property), move |_, _| callback());
    let object = object.downgrade();
    let handler = std::cell::RefCell::new(Some(handler));
    owner.connect_destroy(move |_| {
        if let (Some(object), Some(handler)) = (object.upgrade(), handler.take()) {
            object.disconnect(handler);
        }
    });
}

/// "12 members" / "12 subscribers".
pub(crate) fn member_count_text(count: i32, is_channel: bool) -> String {
    use crate::i18n::ngettext_f;
    let num = count.to_string();
    if is_channel {
        ngettext_f(
            "{num} subscriber",
            "{num} subscribers",
            count.max(0) as u32,
            &[("num", &num)],
        )
    } else {
        ngettext_f(
            "{num} member",
            "{num} members",
            count.max(0) as u32,
            &[("num", &num)],
        )
    }
}

/// Decodes the inline JPEG preview TDLib ships with media.
pub(crate) fn minithumbnail_texture(
    minithumbnail: &tdlib::types::Minithumbnail,
) -> Option<gtk::gdk::Texture> {
    utils::texture_cache::minithumbnail(minithumbnail)
}

/// What [`load_texture`] would give, if it is already decoded: a memory
/// lookup, for showing a picture in the same call that binds it.
pub(crate) fn cached_texture(
    session: &model::ClientStateSession,
    file: &tdlib::types::File,
    max_size: Option<u32>,
) -> Option<gtk::gdk::Texture> {
    let key = utils::texture_cache::TextureKey::fitted(session.client_().id(), file.id, max_size);
    utils::texture_cache::cached(utils::texture_cache::Pool::Media, &key)
}

/// Downloads `file` if needed and decodes it off the main thread, scaled
/// down to `max_size` when given.
pub(crate) async fn load_texture(
    session: &model::ClientStateSession,
    file: &tdlib::types::File,
    max_size: Option<u32>,
) -> Option<gtk::gdk::Texture> {
    let path = if file.local.is_downloading_completed {
        file.local.path.clone()
    } else if let Some(texture) = cached_texture(session, file, max_size) {
        // The file was downloaded after this snapshot of it was taken.
        return Some(texture);
    } else {
        match session.download_file(file.id).await {
            Ok(file) => file.local.path,
            Err(e) => {
                log::warn!("Failed to download an image: {e:?}");
                return None;
            }
        }
    };
    // Decoded once per file and size, whichever page asks: a grid cell that
    // scrolls back, a gallery opened again.
    let key = utils::texture_cache::TextureKey::fitted(session.client_().id(), file.id, max_size);
    utils::texture_cache::load(utils::texture_cache::Pool::Media, key, path).await
}

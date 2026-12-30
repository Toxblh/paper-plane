//! The profile dialog of a user, group or channel.
//!
//! The dialog itself is only a host: a toast overlay around a navigation
//! view. The first page is the profile built by [`ChatInfoWindow::profile_page`];
//! everything reachable from it (shared media, members, editors, …) lives in
//! `ui::session::profile` and is pushed as further pages.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;

use crate::expressions;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::chat_actions;
use crate::ui::session::chat_menu_items::ProfileButton;
use crate::ui::session::chat_menu_items::ProfileFacts;
use crate::ui::session::chat_menu_items::profile_buttons;
use crate::ui::session::content::passive_links;
use crate::ui::session::profile;
use crate::ui::session::profile::Nav;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/chat_info_window.ui")]
    pub(crate) struct ChatInfoWindow {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) parent: glib::WeakRef<gtk::Window>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatInfoWindow {
        const NAME: &'static str = "PaplChatInfoWindow";
        type Type = super::ChatInfoWindow;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatInfoWindow {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::Chat>("chat")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "chat" => self.chat.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "chat" => obj.chat().to_value(),
                _ => unimplemented!(),
            }
        }
    }

    impl WidgetImpl for ChatInfoWindow {}
    impl AdwDialogImpl for ChatInfoWindow {}
}

glib::wrapper! {
    pub(crate) struct ChatInfoWindow(ObjectSubclass<imp::ChatInfoWindow>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ChatInfoWindow {
    pub(crate) fn new(parent_window: &Option<gtk::Window>, chat: &model::Chat) -> Self {
        let obj: Self = glib::Object::builder().property("chat", chat).build();
        let imp = obj.imp();
        imp.parent.set(parent_window.as_ref());

        let nav = Nav::new(
            &chat.session_(),
            &imp.navigation_view,
            &imp.toast_overlay,
            parent_window.as_ref().map(|window| window.upcast_ref()),
        );
        imp.navigation_view.push(&Self::profile_page(&nav, chat));

        obj
    }

    /// Presents the dialog on the window it was created for. Shadows
    /// `AdwDialogExt::present` so callers do not need to pass the parent again.
    pub(crate) fn present(&self) {
        let parent = self.imp().parent.upgrade();
        AdwDialogExt::present(self, parent.as_ref());
    }

    /// The profile dialog currently shown on the toplevel `window`, if any.
    pub(crate) fn find_open(window: &gtk::Widget) -> Option<Self> {
        let dialog = if let Some(window) = window.downcast_ref::<adw::ApplicationWindow>() {
            window.visible_dialog()
        } else {
            window
                .downcast_ref::<adw::Window>()
                .and_then(|window| window.visible_dialog())
        };
        dialog.and_downcast()
    }

    pub(crate) fn chat(&self) -> Option<&model::Chat> {
        self.imp().chat.get()
    }

    /// Snapshot of the visible page's rows (title, whether it is activatable
    /// and whether it carries a trailing chevron) for the Devel automation
    /// bridge.
    pub(crate) fn debug_state(&self) -> String {
        use std::fmt::Write;

        let mut out = String::new();
        let _ = writeln!(out, "chat: {:?}", self.chat().map(|c| (c.id(), c.title())));
        let Some(page) = self.imp().navigation_view.visible_page() else {
            return out;
        };
        let _ = writeln!(out, "page: {:?}", page.title());
        utils::for_each_descendant::<_, adw::ActionRow>(&page, &mut |row| {
            let _ = writeln!(
                out,
                "row title={:?} subtitle={:?} activatable={} chevron={}",
                row.title(),
                row.subtitle().unwrap_or_default(),
                row.is_activatable(),
                has_descendant_icon(row, "go-next-symbolic")
            );
        });
        out
    }

    /// Builds the profile page of `chat`: header with actions, info rows,
    /// shared media and, for groups, the management entries.
    pub(crate) fn profile_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
        let (page, header, prefs) =
            profile::prefs_page(&expressions::chat_display_name_str(chat));
        header.set_show_title(false);

        let actions = install_actions(nav, chat);
        page.insert_action_group("profile", Some(&actions));

        add_header_buttons(chat, &header);
        prefs.add(&header_group(nav, chat, &page));
        for group in profile::extras_groups(nav, chat) {
            prefs.add(&group);
        }

        let info = adw::PreferencesGroup::new();
        prefs.add(&info);
        prefs.add(&notifications_group(nav, chat, &page));
        let manage = adw::PreferencesGroup::new();
        prefs.add(&manage);
        prefs.add(&shared_media_group(nav, chat));
        if let Some(group) = footer_group(chat) {
            prefs.add(&group);
        }

        // The info and management rows depend on data that arrives later
        // (full info, the user's own status), so they are rebuilt in place.
        let rows: Rc<RefCell<Rows>> = Default::default();
        let refresh: Rc<dyn Fn()> = Rc::new(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            #[weak]
            info,
            #[weak]
            manage,
            move || {
                for (group, row) in rows.take() {
                    group.remove(&row);
                }
                let mut added = Vec::new();
                fill_info(&nav, &chat, &info, &mut added);
                fill_management(&nav, &chat, &manage, &mut added);
                info.set_visible(added.iter().any(|(group, _)| *group == info));
                manage.set_visible(added.iter().any(|(group, _)| *group == manage));
                rows.replace(added);
            }
        ));
        refresh();

        let watch = |object: &glib::Object, properties: &[&str]| {
            for property in properties {
                let refresh = refresh.clone();
                profile::watch_property(&page, object, property, move || refresh());
            }
        };
        let client_id = nav.client_id();
        match chat.chat_type() {
            model::ChatType::Private(user) => {
                watch(
                    user.upcast_ref(),
                    &["phone-number", "username", "full-info", "is-contact"],
                );
                nav.run(async move { user.load_full_info().await.map(|_| ()) });
            }
            model::ChatType::Secret(secret) => {
                let user = secret.user_();
                watch(user.upcast_ref(), &["phone-number", "username", "full-info"]);
                nav.run(async move { user.load_full_info().await.map(|_| ()) });
            }
            model::ChatType::BasicGroup(basic_group) => {
                watch(basic_group.upcast_ref(), &["status", "full-info"]);
                nav.run(async move { basic_group.load_full_info(client_id).await.map(|_| ()) });
            }
            model::ChatType::Supergroup(supergroup) => {
                watch(
                    supergroup.upcast_ref(),
                    &["status", "username", "full-info", "is-forum"],
                );
                nav.run(async move { supergroup.load_full_info(client_id).await.map(|_| ()) });
            }
        }

        page
    }
}

/// The user behind a private or secret chat.
fn chat_user(chat: &model::Chat) -> Option<model::User> {
    match chat.chat_type() {
        model::ChatType::Private(user) => Some(user),
        model::ChatType::Secret(secret) => Some(secret.user_()),
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => None,
    }
}

fn is_channel(chat: &model::Chat) -> bool {
    matches!(chat.chat_type(), model::ChatType::Supergroup(supergroup) if supergroup.is_channel())
}

/// Status line under the name: last seen, "bot", or the member count.
fn subtitle_text(chat: &model::Chat) -> String {
    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => {
            let Some(user) = chat_user(chat) else {
                return String::new();
            };
            if chat.is_own_chat() {
                String::new()
            } else if let tdlib::enums::UserType::Bot(_) = user.user_type().0 {
                gettext("bot")
            } else {
                strings::user_status(&user.status().0)
            }
        }
        model::ChatType::BasicGroup(basic_group) => {
            profile::member_count_text(basic_group.member_count(), false)
        }
        model::ChatType::Supergroup(supergroup) => {
            let count = supergroup
                .full_info()
                .map(|info| info.0.member_count)
                .filter(|count| *count > 0)
                .unwrap_or_else(|| supergroup.member_count());
            profile::member_count_text(count, supergroup.is_channel())
        }
    }
}

/// Large avatar, name, status and the row of action buttons.
fn header_group(nav: &Nav, chat: &model::Chat, page: &adw::NavigationPage) -> adw::PreferencesGroup {
    let avatar = ui::Avatar::new();
    avatar.set_size(112);
    avatar.set_item(Some(chat.clone().upcast()));

    let avatar_button = gtk::Button::builder()
        .child(&avatar)
        .halign(gtk::Align::Center)
        .tooltip_text(gettext("View Photos"))
        .css_classes(["flat", "circular"])
        .build();
    avatar_button.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| nav.push(&profile::photo_gallery_page(&nav, &chat))
    ));

    let name = gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .css_classes(["title-1"])
        .build();
    expressions::chat_display_name(&gtk::ConstantExpression::for_value(&chat.to_value()).upcast()).bind(
        &name,
        "label",
        glib::Object::NONE,
    );

    let subtitle = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["dim-label"])
        .build();
    let update_subtitle = Rc::new(clone!(
        #[weak]
        subtitle,
        #[strong]
        chat,
        move || {
            let text = subtitle_text(&chat);
            subtitle.set_visible(!text.is_empty());
            subtitle.set_label(&text);
        }
    ));
    update_subtitle();
    let watch = |object: &glib::Object, properties: &[&str]| {
        for property in properties {
            let update = update_subtitle.clone();
            profile::watch_property(page, object, property, move || update());
        }
    };
    match chat.chat_type() {
        model::ChatType::Private(user) => watch(user.upcast_ref(), &["status", "user-type"]),
        model::ChatType::Secret(secret) => watch(secret.user_().upcast_ref(), &["status"]),
        model::ChatType::BasicGroup(group) => watch(group.upcast_ref(), &["member-count"]),
        model::ChatType::Supergroup(group) => {
            watch(group.upcast_ref(), &["member-count", "full-info"])
        }
    }

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    content.append(&avatar_button);
    content.append(&name);
    content.append(&profile::status_badge(chat, page));
    content.append(&subtitle);
    content.append(&action_buttons(nav, chat, page));

    let group = adw::PreferencesGroup::new();
    group.add(&content);
    group
}

/// A square-ish button with an icon above a caption.
fn action_button_content(icon_name: &str, label: &str) -> (gtk::Box, gtk::Image, gtk::Label) {
    let image = gtk::Image::from_icon_name(icon_name);
    let caption = gtk::Label::builder()
        .label(label)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .css_classes(["caption"])
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    content.append(&image);
    content.append(&caption);
    (content, image, caption)
}

/// Everything the row of action buttons depends on.
fn profile_facts(chat: &model::Chat) -> ProfileFacts {
    let user = chat_user(chat);
    let calls = user
        .as_ref()
        .and_then(|user| user.full_info())
        .map(|info| (info.0.can_be_called, info.0.supports_video_calls))
        .unwrap_or_default();
    ProfileFacts {
        kind: chat_actions::kind(chat),
        role: chat_actions::role(chat),
        can_call: calls.0,
        can_video_call: calls.1,
        has_discussion: discussion_chat_id(chat).is_some(),
        is_blocked: chat.is_blocked(),
    }
}

/// The discussion group of a channel, once its full info is known.
fn discussion_chat_id(chat: &model::Chat) -> Option<i64> {
    chat.chat_type()
        .supergroup()
        .filter(|group| group.is_channel())
        .and_then(|group| group.full_info())
        .map(|info| info.0.linked_chat_id)
        .filter(|id| *id != 0)
}

/// A button of the action row with a fixed icon and caption.
fn action_button(
    icon_name: &str,
    label: &str,
    nav: &Nav,
    chat: &model::Chat,
    activate: impl Fn(&Nav, &model::Chat) + 'static,
) -> gtk::Button {
    let (content, ..) = action_button_content(icon_name, label);
    let button = gtk::Button::builder().child(&content).build();
    button.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| activate(&nav, &chat)
    ));
    button
}

/// Activates a `session.*` action of the main window for the chat's user.
fn activate_user_action(nav: &Nav, chat: &model::Chat, action: &str) {
    let (Some(session), Some(user)) = (nav.ui_session(), chat_user(chat)) else {
        return;
    };
    nav.close();
    if let Err(e) = session.activate_action(action, Some(&user.id().to_variant())) {
        log::warn!("Failed to activate {action}: {e}");
    }
}

/// The row of buttons under the name: which ones a chat gets is decided in
/// `chat_menu_items::profile_buttons`; "More" closes the row.
fn action_buttons(nav: &Nav, chat: &model::Chat, page: &adw::NavigationPage) -> gtk::Box {
    let buttons = gtk::Box::builder()
        .spacing(6)
        .homogeneous(true)
        .margin_top(12)
        .build();
    fill_action_buttons(&buttons, nav, chat, page);

    // The row follows what decides it: the membership, the block list and
    // the full info with the call settings and the discussion group.
    let refill = clone!(
        #[weak]
        buttons,
        #[weak]
        page,
        #[strong]
        nav,
        #[strong]
        chat,
        move || fill_action_buttons(&buttons, &nav, &chat, &page)
    );
    profile::watch_property(page, chat, "block-list", refill.clone());
    match chat.chat_type() {
        model::ChatType::Private(user) => {
            profile::watch_property(page, &user, "full-info", refill);
        }
        model::ChatType::Secret(secret) => {
            profile::watch_property(page, &secret.user_(), "full-info", refill);
        }
        model::ChatType::BasicGroup(group) => {
            profile::watch_property(page, &group, "status", refill);
        }
        model::ChatType::Supergroup(group) => {
            profile::watch_property(page, &group, "status", refill.clone());
            profile::watch_property(page, &group, "full-info", refill);
        }
    }

    buttons
}

fn fill_action_buttons(
    buttons: &gtk::Box,
    nav: &Nav,
    chat: &model::Chat,
    page: &adw::NavigationPage,
) {
    while let Some(child) = buttons.first_child() {
        buttons.remove(&child);
    }

    for button in profile_buttons(&profile_facts(chat)) {
        let widget = match button {
            ProfileButton::Message => action_button(
                "mail-send-symbolic",
                &gettext("Message"),
                nav,
                chat,
                |nav, chat| nav.open_chat(chat.id()),
            ),
            ProfileButton::Mute => mute_button(nav, chat, page),
            ProfileButton::Call => action_button(
                "call-start-symbolic",
                &gettext("Call"),
                nav,
                chat,
                |nav, chat| activate_user_action(nav, chat, "session.call-user"),
            ),
            ProfileButton::Video => action_button(
                "camera-video-symbolic",
                &gettext("Video"),
                nav,
                chat,
                |nav, chat| activate_user_action(nav, chat, "session.video-call-user"),
            ),
            ProfileButton::Join => action_button(
                "list-add-symbolic",
                &gettext("Join"),
                nav,
                chat,
                |nav, chat| {
                    let (chat_id, client_id) = (chat.id(), nav.client_id());
                    nav.run(async move {
                        tdlib::functions::join_chat(chat_id, client_id)
                            .await
                            .map(|_| ())
                    });
                },
            ),
            ProfileButton::Report => action_button(
                "dialog-warning-symbolic",
                &gettext("Report"),
                nav,
                chat,
                profile::report_chat,
            ),
            ProfileButton::Discuss => action_button(
                "chat-bubbles-text-symbolic",
                &gettext("Discuss"),
                nav,
                chat,
                |nav, chat| {
                    if let Some(chat_id) = discussion_chat_id(chat) {
                        nav.open_chat(chat_id);
                    }
                },
            ),
            ProfileButton::Leave => action_button(
                "application-exit-symbolic",
                &gettext("Leave"),
                nav,
                chat,
                |nav, chat| leave_chat(nav, chat, false),
            ),
            ProfileButton::Stop => action_button(
                "action-unavailable-symbolic",
                &gettext("Stop"),
                nav,
                chat,
                |nav, chat| set_blocked(nav, chat, true),
            ),
            ProfileButton::Restart => action_button(
                "view-refresh-symbolic",
                &gettext("Restart"),
                nav,
                chat,
                |nav, chat| set_blocked(nav, chat, false),
            ),
        };
        buttons.append(&widget);
    }

    let (content, ..) = action_button_content("view-more-symbolic", &gettext("More"));
    let more = gtk::MenuButton::builder().child(&content).build();
    more.set_create_popup_func(clone!(
        #[strong]
        chat,
        move |button| button.set_menu_model(Some(&more_menu(&chat)))
    ));
    buttons.append(&more);

    // Five of them share a 360 px window: the captions need the padding.
    let mut child = buttons.first_child();
    while let Some(button) = child {
        button.add_css_class("profile-action");
        child = button.next_sibling();
    }
}

/// The button that mutes or unmutes, named after what it will do.
fn mute_button(nav: &Nav, chat: &model::Chat, page: &adw::NavigationPage) -> gtk::Button {
    let (content, image, caption) = action_button_content("", "");
    let mute = gtk::Button::builder().child(&content).build();
    let update = Rc::new(clone!(
        #[weak]
        image,
        #[weak]
        caption,
        #[strong]
        chat,
        move || {
            if chat.is_muted() {
                image.set_icon_name(Some("notifications-disabled-symbolic"));
                caption.set_label(&gettext("Unmute"));
            } else {
                image.set_icon_name(Some("preferences-system-notifications-symbolic"));
                caption.set_label(&gettext("Mute"));
            }
        }
    ));
    update();
    profile::watch_property(page, chat, "notification-settings", move || update());
    mute.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| set_muted(&nav, &chat, !chat.is_muted())
    ));
    mute
}

/// Opens the chat with its search bar shown.
fn search_in_chat(nav: &Nav, chat: &model::Chat) {
    let session = nav.ui_session();
    nav.close();
    if let Some(session) = session {
        session.select_chat_with_return(chat.id());
        if let Some(history) = utils::descendant::<_, ui::ChatHistory>(&session) {
            let _ = history.activate_action("chat-history.search", None);
        }
    }
}

/// Mutes or unmutes the chat. The buttons follow
/// `updateChatNotificationSettings`, so nothing is changed optimistically.
fn set_muted(nav: &Nav, chat: &model::Chat, muted: bool) {
    let mut settings = chat.notification_settings().0;
    settings.use_default_mute_for = false;
    settings.mute_for = if muted { i32::MAX } else { 0 };

    let chat_id = chat.id();
    let client_id = nav.client_id();
    nav.run(async move {
        tdlib::functions::set_chat_notification_settings(chat_id, settings, client_id).await
    });
}

/// The items of the "More" menu for the current state of the chat.
fn more_menu(chat: &model::Chat) -> gio::Menu {
    let menu = gio::Menu::new();
    let main = gio::Menu::new();
    let danger = gio::Menu::new();

    // The mobile clients keep the search in this menu, not among the buttons.
    main.append(Some(&gettext("Search")), Some("profile.search"));

    match chat.chat_type() {
        model::ChatType::Private(user) if !chat.is_own_chat() => {
            let is_bot = matches!(user.user_type().0, tdlib::enums::UserType::Bot(_));
            if user.is_contact() {
                main.append(Some(&gettext("Edit Contact")), Some("profile.edit-contact"));
                main.append(
                    Some(&gettext("Share My Phone Number")),
                    Some("profile.share-phone"),
                );
                danger.append(
                    Some(&gettext("Delete Contact")),
                    Some("profile.delete-contact"),
                );
            } else if !is_bot {
                main.append(
                    Some(&gettext("Add to Contacts")),
                    Some("profile.edit-contact"),
                );
            }
            if chat.is_blocked() {
                danger.append(Some(&gettext("Unblock User")), Some("profile.unblock"));
            } else {
                danger.append(Some(&gettext("Block User")), Some("profile.block"));
            }
            danger.append(Some(&gettext("Report…")), Some("profile.report"));
        }
        model::ChatType::Private(_) => {
            main.append(Some(&gettext("Edit Profile")), Some("profile.edit-profile"));
        }
        model::ChatType::Secret(_) => {
            if chat.is_blocked() {
                danger.append(Some(&gettext("Unblock User")), Some("profile.unblock"));
            } else {
                danger.append(Some(&gettext("Block User")), Some("profile.block"));
            }
        }
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => {
            if profile::i_can(chat, profile::AdminRight::ChangeInfo) {
                main.append(Some(&gettext("Edit")), Some("profile.edit-chat"));
            }
            if profile::i_can(chat, profile::AdminRight::InviteUsers) {
                main.append(Some(&gettext("Add Members")), Some("profile.add-members"));
            }
            if !profile::i_am_owner(chat) {
                danger.append(Some(&gettext("Report…")), Some("profile.report"));
            }
            let leave = if is_channel(chat) {
                gettext("Leave Channel")
            } else {
                gettext("Leave Group")
            };
            danger.append(Some(&leave), Some("profile.leave"));
            if profile::i_am_owner(chat) {
                let delete = if is_channel(chat) {
                    gettext("Delete Channel")
                } else {
                    gettext("Delete Group")
                };
                danger.append(Some(&delete), Some("profile.delete-chat"));
            }
        }
    }

    menu.append_section(None, &main);
    menu.append_section(None, &danger);
    menu
}

/// The `profile.*` actions behind the "More" menu and the header buttons.
fn install_actions(nav: &Nav, chat: &model::Chat) -> gio::SimpleActionGroup {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, callback: ChatAction| {
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_, _| callback(&nav, &chat)
        ));
        group.add_action(&action);
    };

    add(
        "edit-contact",
        Box::new(|nav, chat| {
            if let Some(user) = chat_user(chat) {
                nav.push(&profile::contact_editor_page(nav, Some(&user)));
            }
        }),
    );
    add(
        "share-phone",
        Box::new(|nav, chat| {
            let (nav_, user_id, client_id) = (nav.clone(), chat.id(), nav.client_id());
            nav.run(async move {
                tdlib::functions::share_phone_number(user_id, client_id).await?;
                nav_.toast(&gettext("Phone number shared"));
                Ok(())
            });
        }),
    );
    add(
        "delete-contact",
        Box::new(|nav, chat| {
            let (nav, chat) = (nav.clone(), chat.clone());
            utils::spawn(async move {
                let heading = gettext("Delete Contact?");
                let body = gettext("The user will be removed from your contact list.");
                if !profile::confirm(&nav, &heading, &body, &gettext("_Delete")).await {
                    return;
                }
                let client_id = nav.client_id();
                if let Err(e) = tdlib::functions::remove_contacts(vec![chat.id()], client_id).await
                {
                    nav.error(&e);
                }
            });
        }),
    );
    add(
        "secret-chat",
        Box::new(|nav, chat| {
            let (nav_, user_id, client_id) = (nav.clone(), chat.id(), nav.client_id());
            nav.run(async move {
                let tdlib::enums::Chat::Chat(secret) =
                    tdlib::functions::create_new_secret_chat(user_id, client_id).await?;
                nav_.open_chat(secret.id);
                Ok(())
            });
        }),
    );
    add("search", Box::new(search_in_chat));
    add("block", Box::new(|nav, chat| set_blocked(nav, chat, true)));
    add("unblock", Box::new(|nav, chat| set_blocked(nav, chat, false)));
    add("report", Box::new(profile::report_chat));
    add(
        "edit-profile",
        Box::new(|nav, _| nav.push(&profile::own_profile_page(nav))),
    );
    add(
        "edit-chat",
        Box::new(|nav, chat| nav.push(&profile::edit_chat_page(nav, chat))),
    );
    add(
        "add-members",
        Box::new(profile::add_members),
    );
    add("leave", Box::new(|nav, chat| leave_chat(nav, chat, false)));
    add(
        "delete-chat",
        Box::new(|nav, chat| leave_chat(nav, chat, true)),
    );

    group
}

/// Blocks or unblocks the user of a private or secret chat. The menu follows
/// `updateChatBlockList`.
fn set_blocked(nav: &Nav, chat: &model::Chat, blocked: bool) {
    let Some(user) = chat_user(chat) else {
        return;
    };
    let sender = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
        user_id: user.id(),
    });
    let block_list = blocked.then_some(tdlib::enums::BlockList::Main);
    let client_id = nav.client_id();
    let nav_ = nav.clone();
    nav.run(async move {
        tdlib::functions::set_message_sender_block_list(sender, block_list, client_id).await?;
        nav_.toast(&if blocked {
            gettext("User blocked")
        } else {
            gettext("User unblocked")
        });
        Ok(())
    });
}

/// Leaves the group or, with `delete`, deletes it for everyone, after a
/// confirmation.
fn leave_chat(nav: &Nav, chat: &model::Chat, delete: bool) {
    let (nav, chat) = (nav.clone(), chat.clone());
    utils::spawn(async move {
        let title = expressions::chat_display_name_str(&chat);
        let (heading, body, action) = if delete {
            (
                gettext("Delete Chat?"),
                crate::i18n::gettext_f(
                    "“{chat}” and all of its messages will be deleted for all members. This can not be undone.",
                    &[("chat", &title)],
                ),
                gettext("_Delete"),
            )
        } else {
            (
                gettext("Leave Chat?"),
                crate::i18n::gettext_f("Do you want to leave “{chat}”?", &[("chat", &title)]),
                gettext("_Leave"),
            )
        };
        if !profile::confirm(&nav, &heading, &body, &action).await {
            return;
        }

        let client_id = nav.client_id();
        let result = if delete {
            tdlib::functions::delete_chat(chat.id(), client_id).await
        } else {
            tdlib::functions::leave_chat(chat.id(), client_id).await
        };
        match result {
            Ok(()) => nav.close(),
            Err(e) => nav.error(&e),
        }
    });
}

/// "Edit" in the header for chats the user may edit and for their own profile.
fn add_header_buttons(chat: &model::Chat, header: &adw::HeaderBar) {
    let action = if chat.is_own_chat() {
        "profile.edit-profile"
    } else if profile::i_can(chat, profile::AdminRight::ChangeInfo) {
        "profile.edit-chat"
    } else {
        return;
    };
    let button = gtk::Button::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text(gettext("Edit"))
        .action_name(action)
        .build();
    header.pack_end(&button);
}

/// A row whose value is a wrapped label with Pango markup (bio, description).
fn markup_row(title: &str, markup: &str) -> adw::PreferencesRow {
    let caption = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .css_classes(["caption", "dim-label"])
        .build();
    let value = gtk::Label::builder()
        .label(markup)
        .use_markup(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .selectable(true)
        .build();
    // Selectable for the pointer only: under a finger the text scrolls the
    // page, and a tap on a link in it opens the link.
    passive_links::install(&value);
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .margin_top(9)
        .margin_bottom(9)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&caption);
    content.append(&value);

    adw::PreferencesRow::builder()
        .title(title)
        .activatable(false)
        .child(&content)
        .build()
}

type Rows = Vec<(adw::PreferencesGroup, gtk::Widget)>;

/// What a menu item or a management row does with the chat.
type ChatAction = Box<dyn Fn(&Nav, &model::Chat)>;

fn add_row(group: &adw::PreferencesGroup, rows: &mut Rows, row: &impl IsA<gtk::Widget>) {
    group.add(row);
    rows.push((group.clone(), row.clone().upcast()));
}

/// Phone, usernames, bio, birthdate for users; description and link for
/// groups and channels.
fn fill_info(nav: &Nav, chat: &model::Chat, group: &adw::PreferencesGroup, rows: &mut Rows) {
    let copy_row = |title: &str, value: &str, copied: &str| {
        let row = profile::property_row(title, value);
        profile::make_copyable(&row, nav, copied);
        row.add_suffix(&gtk::Image::from_icon_name("edit-copy-symbolic"));
        row
    };

    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => {
            let Some(user) = chat_user(chat) else {
                return;
            };
            if !user.phone_number().is_empty() {
                let phone = profile::display_phone_number(&user.phone_number());
                add_row(group, rows, &copy_row(&gettext("Mobile"), &phone, &phone));
            }
            if !user.username().is_empty() {
                let mention = profile::username_mention(&user.username());
                add_row(
                    group,
                    rows,
                    &copy_row(&gettext("Username"), &mention, &mention),
                );
            }
            if let Some(info) = user.full_info() {
                let info = info.0;
                if let Some(bio) = info.bio.filter(|bio| !bio.text.is_empty()) {
                    let title = if matches!(user.user_type().0, tdlib::enums::UserType::Bot(_)) {
                        gettext("About")
                    } else {
                        gettext("Bio")
                    };
                    add_row(
                        group,
                        rows,
                        &markup_row(&title, &utils::parse_formatted_text(bio)),
                    );
                }
                if let Some(birthdate) = info.birthdate {
                    add_row(
                        group,
                        rows,
                        &profile::property_row(
                            &gettext("Birthday"),
                            &profile::birthdate_text(&birthdate),
                        ),
                    );
                }
                if info.group_in_common_count > 0 && !chat.is_own_chat() {
                    let row = profile::link_row(
                        &gettext("Groups in Common"),
                        &info.group_in_common_count.to_string(),
                        None,
                    );
                    let user_id = user.id();
                    row.connect_activated(clone!(
                        #[strong]
                        nav,
                        move |_| nav.push(&profile::common_groups_page(&nav, user_id))
                    ));
                    add_row(group, rows, &row);
                }
            }
        }
        model::ChatType::BasicGroup(basic_group) => {
            if let Some(info) = basic_group.full_info() {
                let info = info.0;
                if !info.description.is_empty() {
                    add_row(
                        group,
                        rows,
                        &markup_row(
                            &gettext("Description"),
                            &glib::markup_escape_text(&info.description),
                        ),
                    );
                }
                if let Some(link) = info.invite_link {
                    add_row(
                        group,
                        rows,
                        &copy_row(
                            &gettext("Invite Link"),
                            profile::display_link(&link.invite_link),
                            &link.invite_link,
                        ),
                    );
                }
            }
        }
        model::ChatType::Supergroup(supergroup) => {
            let info = supergroup.full_info().map(|info| info.0);
            if let Some(description) = info
                .as_ref()
                .map(|info| info.description.as_str())
                .filter(|description| !description.is_empty())
            {
                add_row(
                    group,
                    rows,
                    &markup_row(
                        &gettext("Description"),
                        &glib::markup_escape_text(description),
                    ),
                );
            }
            if !supergroup.username().is_empty() {
                let link = profile::username_link(&supergroup.username());
                add_row(
                    group,
                    rows,
                    &copy_row(&gettext("Link"), profile::display_link(&link), &link),
                );
            } else if let Some(link) = info.and_then(|info| info.invite_link) {
                add_row(
                    group,
                    rows,
                    &copy_row(
                        &gettext("Invite Link"),
                        profile::display_link(&link.invite_link),
                        &link.invite_link,
                    ),
                );
            }
        }
    }
}

/// Members, administrators, permissions, invite links and the event log.
fn fill_management(nav: &Nav, chat: &model::Chat, group: &adw::PreferencesGroup, rows: &mut Rows) {
    let Some(kind) = profile::group_kind(chat) else {
        return;
    };
    let channel = kind == profile::GroupKind::Channel;
    let admin = profile::i_am_admin(chat);

    let mut add_link = |title: &str, subtitle: &str, icon: &str, open: ChatAction| {
        let row = profile::link_row(title, subtitle, Some(icon));
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_| open(&nav, &chat)
        ));
        add_row(group, rows, &row);
    };

    let (member_count, can_get_members, admin_count, banned_count) = match chat.chat_type() {
        model::ChatType::BasicGroup(basic_group) => (basic_group.member_count(), true, 0, 0),
        model::ChatType::Supergroup(supergroup) => match supergroup.full_info() {
            Some(info) => (
                info.0.member_count,
                info.0.can_get_members,
                info.0.administrator_count,
                info.0.banned_count + info.0.restricted_count,
            ),
            None => (supergroup.member_count(), admin || !channel, 0, 0),
        },
        model::ChatType::Private(_) | model::ChatType::Secret(_) => return,
    };
    let count_text = |count: i32| {
        if count > 0 {
            count.to_string()
        } else {
            String::new()
        }
    };

    if can_get_members {
        let title = if channel {
            gettext("Subscribers")
        } else {
            gettext("Members")
        };
        add_link(
            &title,
            &count_text(member_count),
            "system-users-symbolic",
            Box::new(|nav, chat| {
                nav.push(&profile::members_page(nav, chat, profile::MembersMode::Members))
            }),
        );
    }
    if can_get_members || admin {
        add_link(
            &gettext("Administrators"),
            &count_text(admin_count),
            "security-high-symbolic",
            Box::new(|nav, chat| {
                nav.push(&profile::members_page(
                    nav,
                    chat,
                    profile::MembersMode::Administrators,
                ))
            }),
        );
    }
    if profile::i_can(chat, profile::AdminRight::RestrictMembers) {
        if !channel {
            add_link(
                &gettext("Permissions"),
                &profile::permission_summary(&chat.permissions().0, kind),
                "preferences-system-symbolic",
                Box::new(|nav, chat| nav.push(&profile::default_permissions_page(nav, chat))),
            );
        }
        if kind != profile::GroupKind::BasicGroup {
            add_link(
                &gettext("Removed Users"),
                &count_text(banned_count),
                "action-unavailable-symbolic",
                Box::new(|nav, chat| {
                    nav.push(&profile::members_page(nav, chat, profile::MembersMode::Banned))
                }),
            );
        }
    }
    if profile::i_can(chat, profile::AdminRight::InviteUsers) && admin {
        add_link(
            &gettext("Invite Links"),
            "",
            "chain-link-symbolic",
            Box::new(|nav, chat| nav.push(&profile::invite_links_page(nav, chat))),
        );
    }
    if admin && kind != profile::GroupKind::BasicGroup {
        add_link(
            &gettext("Recent Actions"),
            "",
            "document-open-recent-symbolic",
            Box::new(|nav, chat| nav.push(&profile::event_log_page(nav, chat))),
        );
    }
}

/// The notifications switch. It follows `updateChatNotificationSettings`
/// instead of flipping optimistically.
fn notifications_group(
    nav: &Nav,
    chat: &model::Chat,
    page: &adw::NavigationPage,
) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    if chat.is_own_chat() {
        group.set_visible(false);
        return group;
    }

    let row = adw::SwitchRow::builder()
        .title(gettext("Notifications"))
        .active(!chat.is_muted())
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(
        "preferences-system-notifications-symbolic",
    ));

    // Set while the switch is being synchronized from the model, so that
    // does not send a request of its own.
    let syncing = Rc::new(Cell::new(false));
    row.connect_active_notify(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[strong]
        syncing,
        move |row| {
            if syncing.get() || row.is_active() != chat.is_muted() {
                return;
            }
            set_muted(&nav, &chat, !row.is_active());
            // Stay on the confirmed state until the update arrives.
            syncing.set(true);
            row.set_active(!chat.is_muted());
            syncing.set(false);
        }
    ));
    profile::watch_property(
        page,
        chat,
        "notification-settings",
        clone!(
            #[weak]
            row,
            #[strong]
            chat,
            move || {
                syncing.set(true);
                row.set_active(!chat.is_muted());
                syncing.set(false);
            }
        ),
    );

    group.add(&row);
    group
}

/// One row per shared media tab, with the number of matching messages.
fn shared_media_group(nav: &Nav, chat: &model::Chat) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Shared Media"))
        .visible(false)
        .build();

    for kind in model::SharedMediaKind::ALL {
        let row = profile::link_row(
            &profile::shared_media_title(kind),
            "",
            Some(profile::shared_media_icon(kind)),
        );
        row.set_visible(false);
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_| nav.push(&profile::shared_media_page(&nav, &chat, kind))
        ));
        group.add(&row);

        // The count decides whether the tab is offered at all.
        let chat_id = chat.id();
        let client_id = nav.client_id();
        utils::spawn(clone!(
            #[weak]
            row,
            #[weak]
            group,
            async move {
                let result = tdlib::functions::get_chat_message_count(
                    chat_id,
                    None,
                    kind.filter(),
                    false,
                    client_id,
                )
                .await;
                match result {
                    Ok(tdlib::enums::Count::Count(count)) if count.count > 0 => {
                        row.set_subtitle(&count.count.to_string());
                        row.set_visible(true);
                        group.set_visible(true);
                    }
                    Ok(_) => {}
                    Err(e) => log::warn!("Failed to count shared media: {e:?}"),
                }
            }
        ));
    }

    group
}

/// The identifier of the chat, as the last (dim) line of the page.
fn footer_group(chat: &model::Chat) -> Option<adw::PreferencesGroup> {
    let secret = match chat.chat_type() {
        model::ChatType::Secret(_) => true,
        model::ChatType::Private(_)
        | model::ChatType::BasicGroup(_)
        | model::ChatType::Supergroup(_) => false,
    };
    secret.then(|| {
        adw::PreferencesGroup::builder()
            .description(gettext(
                "Messages in this chat are end-to-end encrypted and are not stored on Telegram's servers.",
            ))
            .build()
    })
}

/// Whether `root`'s widget tree contains an image with this icon name.
fn has_descendant_icon(root: &impl IsA<gtk::Widget>, icon_name: &str) -> bool {
    let mut stack = vec![root.as_ref().clone()];
    while let Some(widget) = stack.pop() {
        if let Some(image) = widget.downcast_ref::<gtk::Image>()
            && image.icon_name().as_deref() == Some(icon_name)
        {
            return true;
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            stack.push(c.clone());
            child = c.next_sibling();
        }
    }
    false
}

//! The pages of the preferences dialog.
//!
//! Every page is an `AdwNavigationPage` with its own Blueprint template that
//! the dialog pushes as a sub-page. Pages talk to TDLib directly; a failed
//! request shows a toast and leaves the page usable.

/// Declares a settings page: the GObject subclass with its template children,
/// the session it works on and a `loading` flag that row handlers check so
/// that filling the rows from TDLib is not mistaken for user input.
///
/// The page type gets `create(session)`, `session()`, `model()`,
/// `client_id()` and `fill(f)`; each page writes its own `new` on top.
macro_rules! settings_page {
    (
        $(#[$meta:meta])*
        $name:ident, $type_name:literal, $resource:literal,
        children { $($child:ident : $child_ty:ty),* $(,)? }
        state { $($(#[$field_meta:meta])* $field:ident : $field_ty:ty),* $(,)? }
    ) => {
        mod imp {
            use super::*;

            #[derive(Debug, Default, gtk::CompositeTemplate)]
            #[template(resource = $resource)]
            pub(crate) struct $name {
                pub(super) session: std::cell::OnceCell<crate::ui::Session>,
                pub(super) loading: std::cell::Cell<bool>,
                $(
                    #[template_child]
                    pub(super) $child: gtk::TemplateChild<$child_ty>,
                )*
                $(
                    $(#[$field_meta])*
                    pub(super) $field: $field_ty,
                )*
            }

            #[glib::object_subclass]
            impl ObjectSubclass for $name {
                const NAME: &'static str = $type_name;
                type Type = super::$name;
                type ParentType = adw::NavigationPage;

                fn class_init(klass: &mut Self::Class) {
                    klass.bind_template();
                }

                fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
                    obj.init_template();
                }
            }

            impl ObjectImpl for $name {
                fn dispose(&self) {
                    self.dispose_template();
                }
            }

            impl WidgetImpl for $name {}
            impl NavigationPageImpl for $name {}
        }

        glib::wrapper! {
            $(#[$meta])*
            pub(crate) struct $name(ObjectSubclass<imp::$name>)
                @extends gtk::Widget, adw::NavigationPage,
                @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
        }

        #[allow(dead_code)]
        impl $name {
            /// Builds the page for a session without loading anything.
            fn create(session: &crate::ui::Session) -> Self {
                let obj: Self = glib::Object::new();
                obj.imp()
                    .session
                    .set(session.clone())
                    .expect("the session is set once");
                obj
            }

            pub(crate) fn session(&self) -> &crate::ui::Session {
                self.imp().session.get().expect("the session is set in create()")
            }

            pub(crate) fn model(&self) -> crate::model::ClientStateSession {
                self.session()
                    .model()
                    .expect("settings are only shown for a logged in session")
            }

            pub(crate) fn client_id(&self) -> i32 {
                self.model().client_().id()
            }

            /// Runs `f` with the `loading` flag set; row handlers ignore the
            /// changes made meanwhile.
            fn fill<R>(&self, f: impl FnOnce() -> R) -> R {
                let previous = self.imp().loading.replace(true);
                let result = f();
                self.imp().loading.set(previous);
                result
            }

            fn is_filling(&self) -> bool {
                self.imp().loading.get()
            }
        }
    };
}

mod active_sessions_page;
mod appearance_css;
mod appearance_page;
mod backgrounds_page;
mod blocked_users_page;
mod change_number;
mod chat_picker;
mod close_friends;
mod connected_websites_page;
mod data_storage_page;
mod downloads_page;
mod folders_page;
mod language_page;
mod lock;
mod lock_screen;
mod network_usage_page;
mod notification_exceptions_page;
mod notifications_page;
mod passcode_page;
mod privacy_page;
mod privacy_rule_page;
mod storage_usage_page;
mod two_step_page;

use std::cell::RefCell;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

pub(crate) use self::active_sessions_page::ActiveSessionsPage;
pub(crate) use self::appearance_page::AppearancePage;
pub(crate) use self::backgrounds_page::BackgroundsPage;
pub(crate) use self::blocked_users_page::BlockedUsersPage;
pub(crate) use self::change_number::present_change_phone_number;
pub(crate) use self::connected_websites_page::ConnectedWebsitesPage;
pub(crate) use self::data_storage_page::DataStoragePage;
pub(crate) use self::downloads_page::DownloadsPage;
pub(crate) use self::folders_page::FoldersPage;
pub(crate) use self::language_page::LanguagePage;
pub(crate) use self::lock::lock_all_windows;
pub(crate) use self::lock_screen::LockScreen;
pub(crate) use self::network_usage_page::NetworkUsagePage;
pub(crate) use self::notification_exceptions_page::NotificationExceptionsPage;
pub(crate) use self::notifications_page::NotificationsPage;
pub(crate) use self::passcode_page::PasscodePage;
pub(crate) use self::privacy_page::PrivacyPage;
pub(crate) use self::privacy_rule_page::PrivacyRulePage;
pub(crate) use self::storage_usage_page::StorageUsagePage;
pub(crate) use self::two_step_page::TwoStepPage;
use crate::model;
use crate::model::notification_mute;
use crate::strings;
use crate::ui;
use crate::utils;

/// Installs what the settings need at application level: the passcode lock
/// (the `app.lock` action, the lock at start-up, auto-lock) and the stylesheet
/// for the message text size and corner radius. Call once at start-up.
pub(crate) fn setup_app_settings(app: &impl IsA<gtk::Application>) {
    lock::setup_app_lock(app);
    appearance_css::setup();
}

/// Logs a failed TDLib request and tells the user about it.
pub(crate) fn show_error(
    widget: &impl IsA<gtk::Widget>,
    context: &str,
    error: &tdlib::types::Error,
) {
    log::warn!("{context}: {error:?}");
    utils::show_toast(widget, format!("{context}: {}", error.message));
}

/// Pushes a sub-page on the preferences dialog that contains `widget`.
pub(crate) fn push_page(widget: &impl IsA<gtk::Widget>, page: &impl IsA<adw::NavigationPage>) {
    match utils::ancestor::<_, adw::PreferencesDialog>(widget) {
        Some(dialog) => dialog.push_subpage(page),
        None => log::warn!("A settings page was opened outside of the preferences dialog"),
    }
}

/// A row that opens something: activatable, with an arrow at the end.
pub(crate) fn navigation_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        // Titles are plain text ("A & B" is not markup).
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

/// A flat icon button for the end of a row.
pub(crate) fn row_button(icon_name: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon_name)
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button
}

/// A row for a chat or a user: avatar, title and a subtitle.
pub(crate) fn peer_row(
    item: &impl IsA<glib::Object>,
    title: &str,
    subtitle: &str,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(title))
        .subtitle(glib::markup_escape_text(subtitle))
        .build();
    let avatar = ui::Avatar::new();
    avatar.set_size(32);
    avatar.set_item(Some(item.clone().upcast()));
    row.add_prefix(&avatar);
    row
}

/// Text for a point in time, or a dash when TDLib reports none.
pub(crate) fn date_text(timestamp: i32) -> String {
    if timestamp > 0 {
        strings::format_date_time(timestamp)
    } else {
        "—".to_string()
    }
}

/// The rows a page added to a group from code, so they can be replaced when
/// the data is loaded again (`AdwPreferencesGroup` cannot list its rows).
#[derive(Debug, Default)]
pub(crate) struct DynamicRows(RefCell<Vec<gtk::Widget>>);

impl DynamicRows {
    pub(crate) fn add(&self, group: &adw::PreferencesGroup, row: &impl IsA<gtk::Widget>) {
        group.add(row);
        self.0.borrow_mut().push(row.clone().upcast());
    }

    pub(crate) fn clear(&self, group: &adw::PreferencesGroup) {
        let rows = self.0.take();
        for row in rows {
            group.remove(&row);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// Asks for confirmation of something that cannot be undone. Resolves to
/// `true` when the user chose the destructive answer.
pub(crate) async fn confirm_destructive(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    confirm_label: &str,
) -> bool {
    let dialog = ui::destructive_confirmation_dialog(
        heading,
        body,
        ("cancel", &gettext("_Cancel")),
        ("confirm", confirm_label),
    );
    dialog.choose_future(Some(parent)).await == "confirm"
}

/// Label for a mute duration of the mute menu.
pub(crate) fn mute_duration_label(mute_for: i32) -> String {
    match mute_for {
        notification_mute::UNMUTE => gettext("Unmute"),
        notification_mute::MUTE_1_HOUR => gettext("Mute for 1 Hour"),
        notification_mute::MUTE_8_HOURS => gettext("Mute for 8 Hours"),
        notification_mute::MUTE_2_DAYS => gettext("Mute for 2 Days"),
        other if notification_mute::is_forever(other) => gettext("Mute Forever"),
        other => crate::i18n::gettext_f(
            "Mute for {duration}",
            &[("duration", &utils::human_friendly_duration(other))],
        ),
    }
}

/// The menu of mute choices: 1 hour, 8 hours, 2 days, forever and unmute.
/// Each item activates `<action_prefix>.mute-for` with the duration in
/// seconds, so it works with [`chat_mute_action_group`] inserted under that
/// prefix (`"chat"` gives `chat.mute-for(i)`).
#[allow(dead_code)] // for the chat menus of other areas
pub(crate) fn chat_mute_menu(action_prefix: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    let action = format!("{action_prefix}.mute-for");
    for mute_for in notification_mute::MUTE_CHOICES
        .into_iter()
        .chain([notification_mute::UNMUTE])
    {
        let item = gio::MenuItem::new(Some(&mute_duration_label(mute_for)), None);
        item.set_action_and_target_value(Some(&action), Some(&mute_for.to_variant()));
        menu.append_item(&item);
    }
    menu
}

/// An action group with one action, `mute-for(i)`: mutes `chat` for that many
/// seconds (0 unmutes, `i32::MAX` is forever). Insert it into any widget with
/// `widget.insert_action_group("chat", Some(&group))`; errors are shown as a
/// toast on `widget`.
#[allow(dead_code)] // for the chat menus of other areas
pub(crate) fn chat_mute_action_group(
    widget: &impl IsA<gtk::Widget>,
    chat: &model::Chat,
) -> gio::SimpleActionGroup {
    let group = gio::SimpleActionGroup::new();
    let action = gio::SimpleAction::new("mute-for", Some(glib::VariantTy::INT32));
    let widget = widget.as_ref().downgrade();
    action.connect_activate(clone!(
        #[weak]
        chat,
        move |_, parameter| {
            let Some(mute_for) = parameter.and_then(|parameter| parameter.get::<i32>()) else {
                return;
            };
            let widget = widget.clone();
            utils::spawn(async move {
                if let Err(e) = notification_mute::mute_chat(&chat, mute_for).await
                    && let Some(widget) = widget.upgrade()
                {
                    show_error(
                        &widget,
                        &gettext("Failed to change the notification settings"),
                        &e,
                    );
                }
            });
        }
    ));
    group.add_action(&action);
    group
}

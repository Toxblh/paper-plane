//! Changing the account's phone number: `sendPhoneNumberCode` with
//! `phoneNumberCodeTypeChange`, then `checkPhoneNumberCode`.
//!
//! Two pages (number, code). From the privacy settings they are pushed onto
//! the preferences dialog, so Back leaves them like any other settings page;
//! from the "check your phone number" suggestion in the chat list, where
//! there is no dialog to push onto, they get a dialog of their own.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::AuthenticationCodeType;
use tdlib::types::AuthenticationCodeInfo;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

/// Keeps the digits of a typed phone number and a single leading plus; the
/// number is sent in international format.
pub(crate) fn normalize_phone_number(input: &str) -> String {
    let digits: String = input.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() {
        String::new()
    } else {
        format!("+{digits}")
    }
}

/// How the code travels, for "sent via …".
fn code_type_label(code_type: &AuthenticationCodeType) -> String {
    use AuthenticationCodeType::*;

    match code_type {
        TelegramMessage(_) => gettext("a Telegram message"),
        Sms(_) | SmsWord(_) | SmsPhrase(_) | FirebaseAndroid(_) | FirebaseIos(_) => gettext("SMS"),
        Call(_) => gettext("a phone call"),
        FlashCall(_) => gettext("a flash call"),
        MissedCall(_) => gettext("a missed call"),
        Fragment(_) => gettext("Fragment"),
    }
}

/// The label of the resend row: what is sent next and, while the server's
/// timeout runs, how long until it may be requested.
pub(crate) fn resend_label(next: &str, seconds_left: i32) -> String {
    if seconds_left > 0 {
        gettext_f(
            "Send the code via {type} in {time}",
            &[
                ("type", next),
                (
                    "time",
                    &format!("{}:{:02}", seconds_left / 60, seconds_left % 60),
                ),
            ],
        )
    } else {
        gettext_f("Send the code via {type}", &[("type", next)])
    }
}

/// Where the two pages are shown. The flow is owned by the number page
/// (see `present_change_phone_number`), so it only has weak references to
/// what contains that page.
enum Host {
    /// Sub-pages of the preferences dialog.
    Preferences {
        dialog: glib::WeakRef<adw::PreferencesDialog>,
        /// Not in any view until the first code is sent.
        code_page: adw::NavigationPage,
    },
    /// A dialog of its own.
    Dialog {
        dialog: glib::WeakRef<adw::Dialog>,
        view: glib::WeakRef<adw::NavigationView>,
        toasts: glib::WeakRef<adw::ToastOverlay>,
    },
}

struct Flow {
    client_id: i32,
    host: Host,
    /// Whether the code page is on screen (or under a later page).
    code_shown: Cell<bool>,
    code_group: adw::PreferencesGroup,
    code_row: adw::EntryRow,
    resend_row: adw::ButtonRow,
    /// The code currently awaited.
    code_info: RefCell<Option<AuthenticationCodeInfo>>,
    /// Seconds until the next code may be requested.
    seconds_left: Cell<i32>,
    countdown: RefCell<Option<glib::SourceId>>,
}

impl Flow {
    fn toast(&self, text: &str) {
        let toast = adw::Toast::builder()
            .title(text)
            .use_markup(false)
            .timeout(4)
            .build();
        match &self.host {
            Host::Preferences { dialog, .. } => {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.add_toast(toast);
                }
            }
            Host::Dialog { toasts, .. } => {
                if let Some(toasts) = toasts.upgrade() {
                    toasts.add_toast(toast);
                }
            }
        }
    }

    /// Leaves the flow: back to the page it was opened from, or closes its
    /// own dialog.
    fn close(&self) {
        match &self.host {
            Host::Preferences { dialog, .. } => {
                if let Some(dialog) = dialog.upgrade() {
                    if self.code_shown.get() {
                        dialog.pop_subpage();
                    }
                    dialog.pop_subpage();
                }
            }
            Host::Dialog { dialog, .. } => {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.close();
                }
            }
        }
    }

    fn error(&self, context: &str, error: &tdlib::types::Error) {
        log::warn!("{context}: {error:?}");
        self.toast(&format!("{context}: {}", error.message));
    }

    fn update_resend_row(&self) {
        let code_info = self.code_info.borrow();
        let next = code_info
            .as_ref()
            .and_then(|code_info| code_info.next_type.as_ref());
        match next {
            Some(next) => {
                let seconds_left = self.seconds_left.get();
                self.resend_row
                    .set_title(&resend_label(&code_type_label(next), seconds_left));
                self.resend_row.set_sensitive(seconds_left <= 0);
                self.resend_row.set_visible(true);
            }
            None => self.resend_row.set_visible(false),
        }
    }

    fn stop_countdown(&self) {
        if let Some(source) = self.countdown.take() {
            source.remove();
        }
    }

    /// Shows the page for the code that was just sent.
    fn show_code_sent(self: &Rc<Self>, code_info: AuthenticationCodeInfo) {
        self.code_group.set_description(Some(&gettext_f(
            "The code was sent to {number} via {type}.",
            &[
                ("number", &code_info.phone_number),
                ("type", &code_type_label(&code_info.r#type)),
            ],
        )));
        self.seconds_left.set(code_info.timeout.max(0));
        self.code_info.replace(Some(code_info));
        self.update_resend_row();

        self.stop_countdown();
        if self.seconds_left.get() > 0 {
            let flow = Rc::downgrade(self);
            let source = glib::timeout_add_seconds_local(1, move || {
                let Some(flow) = flow.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                flow.seconds_left.set(flow.seconds_left.get() - 1);
                flow.update_resend_row();
                if flow.seconds_left.get() <= 0 {
                    // The source ends by returning `Break`; forget its id.
                    flow.countdown.take();
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
            self.countdown.replace(Some(source));
        }

        if !self.code_shown.replace(true) {
            match &self.host {
                Host::Preferences {
                    dialog, code_page, ..
                } => {
                    if let Some(dialog) = dialog.upgrade() {
                        dialog.push_subpage(code_page);
                    }
                }
                Host::Dialog { view, .. } => {
                    if let Some(view) = view.upgrade() {
                        view.push_by_tag("code");
                    }
                }
            }
        }
        self.code_row.grab_focus();
    }

    async fn send_code(self: &Rc<Self>, phone_number: String) {
        let result = tdlib::functions::send_phone_number_code(
            phone_number,
            None,
            tdlib::enums::PhoneNumberCodeType::Change,
            self.client_id,
        )
        .await;
        match result {
            Ok(tdlib::enums::AuthenticationCodeInfo::AuthenticationCodeInfo(code_info)) => {
                self.show_code_sent(code_info)
            }
            Err(e) => self.error(&gettext("Failed to send the code"), &e),
        }
    }

    async fn resend_code(self: &Rc<Self>) {
        let result = tdlib::functions::resend_phone_number_code(
            Some(tdlib::enums::ResendCodeReason::UserRequest),
            self.client_id,
        )
        .await;
        match result {
            Ok(tdlib::enums::AuthenticationCodeInfo::AuthenticationCodeInfo(code_info)) => {
                self.toast(&gettext("The code was sent again"));
                self.show_code_sent(code_info);
            }
            Err(e) => self.error(&gettext("Failed to resend the code"), &e),
        }
    }

    async fn check_code(self: &Rc<Self>, parent: glib::WeakRef<gtk::Widget>) {
        let code = self.code_row.text().trim().to_string();
        if code.is_empty() {
            return;
        }
        match tdlib::functions::check_phone_number_code(code, self.client_id).await {
            Ok(()) => {
                self.stop_countdown();
                self.close();
                if let Some(parent) = parent.upgrade() {
                    utils::show_toast(&parent, gettext("Your phone number was changed"));
                }
            }
            Err(e) => self.error(&gettext("Failed to confirm the code"), &e),
        }
    }
}

fn page(title: &str, tag: &str, prefs: &adw::PreferencesPage) -> adw::NavigationPage {
    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());
    toolbar_view.set_content(Some(prefs));
    adw::NavigationPage::builder()
        .title(title)
        .tag(tag)
        .child(&toolbar_view)
        .build()
}

/// Opens "Change Number": as sub-pages of the preferences dialog `parent`
/// is in, or else as a dialog over `parent`.
pub(crate) fn present_change_phone_number(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
) {
    // Number page.
    let number_row = adw::EntryRow::builder()
        .title(gettext("New Phone Number"))
        .input_purpose(gtk::InputPurpose::Phone)
        .build();
    let send_row = adw::ButtonRow::builder()
        .title(gettext("Send Code"))
        .build();
    send_row.add_css_class("suggested-action");
    let number_group = adw::PreferencesGroup::builder()
        .description(gettext_f(
            "Your account and everything in it — messages, media, contacts — moves to the new number. Your current number is {number}.",
            &[(
                "number",
                &format!("+{}", session.me_().phone_number().trim_start_matches('+')),
            )],
        ))
        .build();
    number_group.add(&number_row);
    let send_group = adw::PreferencesGroup::new();
    send_group.add(&send_row);
    let number_prefs = adw::PreferencesPage::new();
    number_prefs.add(&number_group);
    number_prefs.add(&send_group);

    // Code page.
    let code_row = adw::EntryRow::builder()
        .title(gettext("Code"))
        .input_purpose(gtk::InputPurpose::Digits)
        .show_apply_button(true)
        .build();
    let resend_row = adw::ButtonRow::new();
    let code_group = adw::PreferencesGroup::new();
    code_group.add(&code_row);
    let resend_group = adw::PreferencesGroup::new();
    resend_group.add(&resend_row);
    let code_prefs = adw::PreferencesPage::new();
    code_prefs.add(&code_group);
    code_prefs.add(&resend_group);

    let number_page = page(&gettext("Change Number"), "number", &number_prefs);
    let code_page = page(&gettext("Enter the Code"), "code", &code_prefs);
    let preferences = parent
        .as_ref()
        .ancestor(adw::PreferencesDialog::static_type())
        .and_downcast::<adw::PreferencesDialog>();
    let (host, own_dialog) = match &preferences {
        Some(preferences) => (
            Host::Preferences {
                dialog: preferences.downgrade(),
                code_page: code_page.clone(),
            },
            None,
        ),
        None => {
            let view = adw::NavigationView::new();
            view.add(&number_page);
            view.add(&code_page);
            let toasts = adw::ToastOverlay::new();
            toasts.set_child(Some(&view));
            let dialog = adw::Dialog::builder()
                .title(gettext("Change Number"))
                .child(&toasts)
                .content_width(420)
                .content_height(420)
                .build();
            (
                Host::Dialog {
                    dialog: dialog.downgrade(),
                    view: view.downgrade(),
                    toasts: toasts.downgrade(),
                },
                Some(dialog),
            )
        }
    };

    let flow = Rc::new(Flow {
        client_id: session.client_().id(),
        host,
        code_shown: Cell::new(false),
        code_group,
        code_row: code_row.clone(),
        resend_row: resend_row.clone(),
        code_info: RefCell::default(),
        seconds_left: Cell::new(0),
        countdown: RefCell::default(),
    });
    // The handlers below hold the flow weakly; the number page owns it, so
    // it lives exactly as long as the page it started on.
    let weak_flow = Rc::downgrade(&flow);

    let send = clone!(
        #[strong]
        weak_flow,
        #[weak]
        number_row,
        #[weak]
        send_row,
        move || {
            let Some(flow) = weak_flow.upgrade() else {
                return;
            };
            let phone_number = normalize_phone_number(&number_row.text());
            if phone_number.is_empty() {
                flow.toast(&gettext("Enter the new phone number"));
                return;
            }
            send_row.set_sensitive(false);
            utils::spawn(async move {
                flow.send_code(phone_number).await;
                send_row.set_sensitive(true);
            });
        }
    );
    number_row.connect_entry_activated({
        let send = send.clone();
        move |_| send()
    });
    send_row.connect_activated(move |_| send());

    resend_row.connect_activated(clone!(
        #[strong]
        weak_flow,
        move |_| {
            if let Some(flow) = weak_flow.upgrade() {
                utils::spawn(async move {
                    flow.resend_code().await;
                });
            }
        }
    ));

    let toast_parent = parent.as_ref().downgrade();
    let check = clone!(
        #[strong]
        weak_flow,
        #[strong]
        toast_parent,
        move || {
            if let Some(flow) = weak_flow.upgrade() {
                let toast_parent = toast_parent.clone();
                utils::spawn(async move {
                    flow.check_code(toast_parent).await;
                });
            }
        }
    );
    code_row.connect_apply({
        let check = check.clone();
        move |_| check()
    });
    code_row.connect_entry_activated(move |_| check());

    // Back from the code page: the next code pushes it again.
    code_page.connect_hidden(clone!(
        #[strong]
        weak_flow,
        move |_| {
            if let Some(flow) = weak_flow.upgrade() {
                flow.code_shown.set(false);
            }
        }
    ));
    // The owner: dropped with the page, which ends the countdown too.
    number_page.connect_destroy(move |_| {
        flow.stop_countdown();
    });

    match (&preferences, own_dialog) {
        (Some(preferences), _) => preferences.push_subpage(&number_page),
        (None, Some(dialog)) => {
            dialog.connect_closed(clone!(
                #[strong]
                weak_flow,
                move |_| {
                    if let Some(flow) = weak_flow.upgrade() {
                        flow.stop_countdown();
                    }
                }
            ));
            dialog.present(Some(parent.as_ref()));
        }
        (None, None) => unreachable!("a dialog is made when there are no preferences"),
    }
    number_row.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_numbers_are_sent_in_international_format() {
        assert_eq!(normalize_phone_number("+1 (555) 010-99"), "+155501099");
        assert_eq!(normalize_phone_number("49 151 0000"), "+491510000");
        assert_eq!(normalize_phone_number("  "), "");
        assert_eq!(normalize_phone_number("+"), "");
    }

    #[test]
    fn resend_label_counts_down() {
        assert!(resend_label("SMS", 75).contains("1:15"));
        assert!(resend_label("SMS", 5).contains("0:05"));
        assert!(!resend_label("SMS", 0).contains("0:00"));
    }
}

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::lock_all_windows;
use crate::i18n::ngettext_f;
use crate::model::passcode;
use crate::ui;
use crate::utils;

/// Shortest passcode accepted (the official clients use four digits).
const MIN_PASSCODE_LENGTH: usize = 4;

/// Position of an auto-lock delay in the combo row; unknown delays show "Off".
pub(crate) fn auto_lock_position(seconds: i32) -> usize {
    passcode::AUTO_LOCK_CHOICES
        .iter()
        .position(|choice| *choice == seconds)
        .unwrap_or(0)
}

settings_page! {
    /// The local passcode: set, change, remove, auto-lock.
    PasscodePage,
    "PaplSettingsPasscodePage",
    "/io/github/toxblh/strizh/ui/session/settings/passcode_page.ui",
    children {
        passcode_group: adw::PreferencesGroup,
        current_row: adw::PasswordEntryRow,
        new_row: adw::PasswordEntryRow,
        confirm_row: adw::PasswordEntryRow,
        save_row: adw::ButtonRow,
        remove_row: adw::ButtonRow,
        options_group: adw::PreferencesGroup,
        auto_lock_row: adw::ComboRow,
        lock_now_row: adw::ButtonRow,
    }
    state {}
}

impl PasscodePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.save_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| obj.save()
        ));
        imp.remove_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| obj.remove()
        ));
        imp.auto_lock_row.connect_selected_notify(clone!(
            #[weak]
            obj,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let Some(seconds) = passcode::AUTO_LOCK_CHOICES
                    .get(row.selected() as usize)
                    .copied()
                else {
                    return;
                };
                if let Err(e) = passcode::set_auto_lock_seconds(seconds) {
                    log::warn!("Failed to store the auto-lock delay: {e}");
                    utils::show_toast(&obj, gettext("Failed to save the setting"));
                }
            }
        ));
        imp.lock_now_row.connect_activated(|row| {
            let app = row
                .root()
                .and_downcast::<gtk::Window>()
                .and_then(|window| window.application());
            if let Some(app) = app {
                lock_all_windows(&app);
            }
        });

        obj.show_state();
        obj
    }

    fn show_state(&self) {
        let imp = self.imp();
        let is_set = passcode::is_set();

        imp.passcode_group.set_title(&if is_set {
            gettext("Change the Passcode")
        } else {
            gettext("Set a Passcode")
        });
        imp.save_row.set_title(&if is_set {
            gettext("Change Passcode")
        } else {
            gettext("Set Passcode")
        });
        imp.current_row.set_visible(is_set);
        imp.remove_row.set_visible(is_set);
        imp.options_group.set_sensitive(is_set);

        self.fill(|| {
            imp.auto_lock_row
                .set_selected(auto_lock_position(passcode::auto_lock_seconds()) as u32)
        });
    }

    fn clear_rows(&self) {
        let imp = self.imp();
        imp.current_row.set_text("");
        imp.new_row.set_text("");
        imp.confirm_row.set_text("");
    }

    /// Whether the "current passcode" row holds the stored passcode (or none
    /// is set). Shows a toast when it does not.
    fn current_is_right(&self) -> bool {
        if !passcode::is_set() || passcode::check(&self.imp().current_row.text()) {
            return true;
        }
        utils::show_toast(self, gettext("The current passcode is wrong"));
        self.imp().current_row.grab_focus();
        false
    }

    fn save(&self) {
        let imp = self.imp();
        if !self.current_is_right() {
            return;
        }

        let new = imp.new_row.text();
        if new.chars().count() < MIN_PASSCODE_LENGTH {
            utils::show_toast(
                self,
                ngettext_f(
                    "The passcode needs at least {n} character",
                    "The passcode needs at least {n} characters",
                    MIN_PASSCODE_LENGTH as u32,
                    &[("n", &MIN_PASSCODE_LENGTH.to_string())],
                ),
            );
            return;
        }
        if new != imp.confirm_row.text() {
            utils::show_toast(self, gettext("The passcodes do not match"));
            return;
        }

        match passcode::set(&new) {
            Ok(()) => {
                self.clear_rows();
                self.show_state();
                utils::show_toast(self, gettext("The passcode was set"));
            }
            Err(e) => {
                log::warn!("Failed to store the passcode: {e}");
                utils::show_toast(self, gettext("Failed to save the passcode"));
            }
        }
    }

    fn remove(&self) {
        if !self.current_is_right() {
            return;
        }

        match passcode::clear() {
            Ok(()) => {
                self.clear_rows();
                self.show_state();
                utils::show_toast(self, gettext("The passcode was turned off"));
            }
            Err(e) => {
                log::warn!("Failed to remove the passcode: {e}");
                utils::show_toast(self, gettext("Failed to save the setting"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_lock_delays_map_to_combo_positions() {
        for (position, seconds) in passcode::AUTO_LOCK_CHOICES.iter().enumerate() {
            assert_eq!(auto_lock_position(*seconds), position);
        }
        assert_eq!(auto_lock_position(123), 0);
    }
}

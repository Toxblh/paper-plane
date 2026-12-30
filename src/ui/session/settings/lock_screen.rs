use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::i18n::ngettext_f;
use crate::model::passcode;

/// Wrong attempts allowed before each further one costs a pause.
const FREE_ATTEMPTS: u32 = 3;
/// Pause per wrong attempt above [`FREE_ATTEMPTS`], and its upper bound.
const PAUSE_STEP_SECONDS: u32 = 5;
const PAUSE_MAX_SECONDS: u32 = 60;

/// Seconds the input stays disabled after the `failures`-th wrong attempt.
pub(crate) fn pause_after(failures: u32) -> u32 {
    failures
        .saturating_sub(FREE_ATTEMPTS)
        .saturating_mul(PAUSE_STEP_SECONDS)
        .min(PAUSE_MAX_SECONDS)
}

mod imp {
    use super::*;

    #[derive(Default, gtk::CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/settings/lock_screen.ui")]
    pub(crate) struct LockScreen {
        pub(super) failures: Cell<u32>,
        pub(super) on_unlocked: RefCell<Option<Box<dyn Fn()>>>,
        #[template_child]
        pub(super) entry_row: TemplateChild<adw::PasswordEntryRow>,
        #[template_child]
        pub(super) unlock_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) error_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LockScreen {
        const NAME: &'static str = "PaplSettingsLockScreen";
        type Type = super::LockScreen;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LockScreen {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();

            self.entry_row.connect_entry_activated(clone!(
                #[weak]
                obj,
                move |_| obj.try_unlock()
            ));
            self.unlock_button.connect_clicked(clone!(
                #[weak]
                obj,
                move |_| obj.try_unlock()
            ));
        }

        fn dispose(&self) {
            self.on_unlocked.take();
            self.dispose_template();
        }
    }

    impl WidgetImpl for LockScreen {}
    impl BinImpl for LockScreen {}
}

glib::wrapper! {
    /// The overlay that covers a window while the application is locked.
    pub(crate) struct LockScreen(ObjectSubclass<imp::LockScreen>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LockScreen {
    /// `on_unlocked` runs once the right passcode was entered.
    pub(crate) fn new(on_unlocked: impl Fn() + 'static) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().on_unlocked.replace(Some(Box::new(on_unlocked)));
        obj
    }

    pub(crate) fn focus_entry(&self) {
        self.imp().entry_row.grab_focus();
    }

    fn try_unlock(&self) {
        let imp = self.imp();
        let passcode = imp.entry_row.text();
        imp.entry_row.set_text("");

        // A passcode removed elsewhere (dconf) must not leave the window stuck.
        if !passcode::is_set() || passcode::check(&passcode) {
            imp.failures.set(0);
            imp.error_label.set_visible(false);
            // Take the callback out before running it: it removes this widget.
            let on_unlocked = imp.on_unlocked.borrow_mut().take();
            if let Some(on_unlocked) = on_unlocked {
                on_unlocked();
            }
            return;
        }

        let failures = imp.failures.get() + 1;
        imp.failures.set(failures);

        let pause = pause_after(failures);
        if pause == 0 {
            imp.error_label.set_label(&gettext("Wrong passcode"));
            imp.error_label.set_visible(true);
            imp.entry_row.grab_focus();
            return;
        }

        imp.error_label.set_label(&ngettext_f(
            "Wrong passcode. Try again in {n} second.",
            "Wrong passcode. Try again in {n} seconds.",
            pause,
            &[("n", &pause.to_string())],
        ));
        imp.error_label.set_visible(true);
        self.set_input_sensitive(false);
        glib::timeout_add_seconds_local_once(
            pause,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.set_input_sensitive(true);
                    obj.imp().error_label.set_visible(false);
                    obj.imp().entry_row.grab_focus();
                }
            ),
        );
    }

    fn set_input_sensitive(&self, sensitive: bool) {
        let imp = self.imp();
        imp.entry_row.set_sensitive(sensitive);
        imp.unlock_button.set_sensitive(sensitive);
    }
}

#[cfg(test)]
mod tests {
    use super::pause_after;

    #[test]
    fn the_first_attempts_are_free() {
        assert_eq!(pause_after(0), 0);
        assert_eq!(pause_after(1), 0);
        assert_eq!(pause_after(3), 0);
    }

    #[test]
    fn later_attempts_cost_more_up_to_a_minute() {
        assert_eq!(pause_after(4), 5);
        assert_eq!(pause_after(5), 10);
        assert_eq!(pause_after(15), 60);
        assert_eq!(pause_after(u32::MAX), 60);
    }
}

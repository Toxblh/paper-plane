//! Locks the application windows behind the local passcode.
//!
//! The lock is an overlay added on top of a main window's content (which is a
//! `GtkOverlay`); the content below is made insensitive so that neither the
//! pointer nor keyboard focus can reach it. Secondary windows cannot be
//! covered that way and are closed instead.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::LockScreen;
use crate::model::passcode;

/// The overlay of a window that can be locked: an `AdwApplicationWindow`
/// whose content is a `GtkOverlay` (the main windows).
fn lockable_overlay(window: &gtk::Window) -> Option<gtk::Overlay> {
    window
        .downcast_ref::<adw::ApplicationWindow>()?
        .content()?
        .downcast::<gtk::Overlay>()
        .ok()
}

fn children(overlay: &gtk::Overlay) -> Vec<gtk::Widget> {
    let mut children = Vec::new();
    let mut child = overlay.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        children.push(widget);
    }
    children
}

fn lock_screen_of(overlay: &gtk::Overlay) -> Option<LockScreen> {
    children(overlay)
        .into_iter()
        .find_map(|child| child.downcast::<LockScreen>().ok())
}

fn unlock_window(overlay: &gtk::Overlay) {
    let Some(lock_screen) = lock_screen_of(overlay) else {
        return;
    };
    overlay.remove_overlay(&lock_screen);
    for child in children(overlay) {
        child.set_sensitive(true);
    }
}

fn lock_window(window: &gtk::Window) {
    let Some(overlay) = lockable_overlay(window) else {
        // Dialog-like windows show account data and cannot be covered.
        window.close();
        return;
    };
    if lock_screen_of(&overlay).is_some() {
        return;
    }

    // Dialogs float above the content, and so above the lock: close them.
    if let Some(window) = window.downcast_ref::<adw::ApplicationWindow>() {
        let dialogs: Vec<adw::Dialog> = window
            .dialogs()
            .iter::<adw::Dialog>()
            .filter_map(Result::ok)
            .collect();
        for dialog in dialogs {
            dialog.force_close();
        }
    }

    for child in children(&overlay) {
        child.set_sensitive(false);
    }

    let lock_screen = LockScreen::new(clone!(
        #[weak]
        overlay,
        move || unlock_window(&overlay)
    ));
    overlay.add_overlay(&lock_screen);
    lock_screen.focus_entry();
}

/// Locks every window of the application. Does nothing without a passcode.
pub(crate) fn lock_all_windows(app: &impl IsA<gtk::Application>) {
    if !passcode::is_set() {
        return;
    }
    for window in app.windows() {
        lock_window(&window);
    }
}

/// Locks a main window after it has been without focus for the configured
/// delay.
fn watch_for_auto_lock(window: &gtk::Window) {
    let pending: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();

    window.connect_is_active_notify(move |window| {
        if let Some(source_id) = pending.take() {
            source_id.remove();
        }
        if window.is_active() {
            return;
        }

        let seconds = passcode::auto_lock_seconds();
        if seconds <= 0 || !passcode::is_set() {
            return;
        }

        let source_id = glib::timeout_add_seconds_local_once(
            seconds as u32,
            clone!(
                #[weak]
                window,
                #[strong]
                pending,
                move || {
                    pending.take();
                    if let Some(app) = window.application() {
                        lock_all_windows(&app);
                    }
                }
            ),
        );
        pending.replace(Some(source_id));
    });
}

/// Installs the passcode lock on an application: the `app.lock` action, the
/// lock at start-up when a passcode is set, and the auto-lock timer of every
/// main window.
pub(crate) fn setup_app_lock(app: &impl IsA<gtk::Application>) {
    let app = app.as_ref();

    let action = gio::SimpleAction::new("lock", None);
    action.connect_activate(clone!(
        #[weak]
        app,
        move |_, _| lock_all_windows(&app)
    ));
    app.add_action(&action);

    app.connect_window_added(|app, window| {
        if lockable_overlay(window).is_none() {
            return;
        }
        watch_for_auto_lock(window);

        // A new main window starts locked when a passcode is set and either
        // this is the first window or the others are locked.
        let others_locked = app
            .windows()
            .iter()
            .filter(|other| *other != window)
            .filter_map(lockable_overlay)
            .all(|overlay| lock_screen_of(&overlay).is_some());
        if passcode::is_set() && others_locked {
            lock_window(window);
        }
    });
}

//! Whether the user's last input came from a finger or from a pointer.
//!
//! GTK gives the widget under a finger the same hover state as the one under
//! a mouse pointer, and keeps it after the finger has lifted: there is no
//! "leave" for a touch. So everything that reacts to hovering shows up on a
//! tap and then stays. Hover is for pointers; this is how the rest of the app
//! tells the two apart:
//!
//! - [`install`] gives a window the `touch` CSS class while the last input in
//!   it was a touch. The style sheets use it to take the hover tints away
//!   while the finger is down (`window.touch … :hover`). When the finger
//!   lifts, the hover state itself is taken from the widgets it was on, so
//!   nothing in the window stays highlighted, styled by us or by the theme.
//! - [`is_touch`] is the same as a question, for code that follows the hover
//!   state flag. GTK sets that flag *before* it delivers the event that
//!   caused it, so ask from an idle callback, not from `state_flags_changed`.

use std::cell::Cell;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;

const TOUCH_CLASS: &str = "touch";

thread_local! {
    static TOUCH: Cell<bool> = const { Cell::new(false) };
    /// Where the pointer was at its last motion event.
    static POINTER_AT: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
}

/// Whether the last input was a touch.
pub(crate) fn is_touch() -> bool {
    TOUCH.with(Cell::get)
}

/// Whether an input event comes from a finger on a touch screen.
pub(crate) fn is_touch_event(event: &gdk::Event) -> bool {
    matches!(
        event.event_type(),
        gdk::EventType::TouchBegin
            | gdk::EventType::TouchUpdate
            | gdk::EventType::TouchEnd
            | gdk::EventType::TouchCancel
    ) || event
        .device()
        .is_some_and(|device| device.source() == gdk::InputSource::Touchscreen)
}

/// What an event says about the input in use: `Some(true)` for a touch,
/// `Some(false)` for a pointer (mouse, touchpad, pen), `None` for events
/// that say nothing (keys, crossings, the end of a touch).
fn input_kind(event: &gdk::Event) -> Option<bool> {
    use gdk::EventType as T;
    match event.event_type() {
        T::TouchBegin | T::TouchUpdate => Some(true),
        T::MotionNotify => {
            if is_touch_event(event) || event.is_pointer_emulated() {
                return Some(true);
            }
            // GTK sends a motion event of its own making when the content
            // has moved under a pointer that did not (a list scrolled by a
            // finger on a laptop with a touch screen). Only a pointer that
            // went somewhere is input.
            let position = event.position();
            let moved = POINTER_AT.with(|at| at.replace(position) != position);
            moved.then_some(false)
        }
        T::ButtonPress | T::Scroll | T::TouchpadSwipe | T::TouchpadPinch | T::TouchpadHold => {
            Some(is_touch_event(event) || event.is_pointer_emulated())
        }
        _ => None,
    }
}

/// Takes the hover state from everything under `widget` that has it. The
/// hovered widgets are one chain from the window down to the one the finger
/// was on.
fn clear_hover(widget: &gtk::Widget) {
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if widget.state_flags().contains(gtk::StateFlags::PRELIGHT) {
            widget.unset_state_flags(gtk::StateFlags::PRELIGHT);
            clear_hover(&widget);
        }
        child = widget.next_sibling();
    }
}

/// Makes `window` follow the input in use, see the module comment.
pub(crate) fn install(window: &impl IsA<gtk::Widget>) {
    let watch = gtk::EventControllerLegacy::new();
    // Capture, on the window: every event passes here first, whatever
    // handles it further down.
    watch.set_propagation_phase(gtk::PropagationPhase::Capture);
    watch.connect_event(|watch, event| {
        if let Some(touch) = input_kind(event) {
            TOUCH.with(|cell| cell.set(touch));
            if let Some(window) = watch.widget()
                && window.has_css_class(TOUCH_CLASS) != touch
            {
                if touch {
                    window.add_css_class(TOUCH_CLASS);
                } else {
                    window.remove_css_class(TOUCH_CLASS);
                }
            }
        }
        // The finger is gone: so is what it "hovered". After GTK has dealt
        // with the event itself.
        if matches!(
            event.event_type(),
            gdk::EventType::TouchEnd | gdk::EventType::TouchCancel
        ) && let Some(window) = watch.widget()
        {
            glib::idle_add_local_once(move || {
                if is_touch() {
                    clear_hover(&window);
                }
            });
        }
        glib::Propagation::Proceed
    });
    window.add_controller(watch);
}

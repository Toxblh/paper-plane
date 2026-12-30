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
//!   The class changes only when the kind of input really changes (a mouse
//!   moved after a touch, a touch after the mouse), never per event: a
//!   change of the window's classes makes GTK recompute the style of every
//!   widget in the window. On a device with a touch screen and no pointer
//!   the class is there from the start.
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

/// What a frame cost after input, one line per frame that followed an input
/// event, to the file named by `PAPER_PLANE_TOUCH_LOG` (see
/// docs/dev-touch-rig.md):
///
/// ```text
/// t_ms update_us layout_us paint_us begin update end other
/// ```
///
/// `update_us` is the frame clock's update phase: tick callbacks, then the
/// style validation of the window (GTK restyles from the root after any
/// state or class change, which is what a touch-down and a lift cause).
/// `layout_us` and `paint_us` are the two phases after it. The last four
/// are the input events since the previous frame: touch begins, touch
/// updates, touch ends or cancels, and anything else (pointer, keys).
mod log {
    use std::cell::Cell;
    use std::cell::RefCell;
    use std::fs::File;
    use std::io::Write;
    use std::rc::Rc;
    use std::time::Instant;

    use gtk::gdk;
    use gtk::prelude::*;

    #[derive(Default)]
    struct State {
        file: RefCell<Option<File>>,
        start: Cell<Option<Instant>>,
        update: Cell<Option<Instant>>,
        styled: Cell<Option<Instant>>,
        laid_out: Cell<Option<Instant>>,
        /// Touch begins, updates, ends, other events since the last frame.
        events: Cell<[u32; 4]>,
    }

    pub(super) struct Log(Rc<State>);

    impl Log {
        pub(super) fn new() -> Option<Self> {
            let path = std::env::var_os("PAPER_PLANE_TOUCH_LOG")?;
            let file = File::create(path).ok()?;
            let state = State::default();
            state.file.replace(Some(file));
            state.start.set(Some(Instant::now()));
            Some(Self(Rc::new(state)))
        }

        pub(super) fn event(&self, event: &gdk::Event) {
            use gdk::EventType as T;
            let slot = match event.event_type() {
                T::TouchBegin => 0,
                T::TouchUpdate => 1,
                T::TouchEnd | T::TouchCancel => 2,
                _ => 3,
            };
            let mut events = self.0.events.get();
            events[slot] += 1;
            self.0.events.set(events);
        }

        /// Follows the frame clock of `window` once it has one.
        pub(super) fn watch(&self, window: &gtk::Widget) {
            let state = self.0.clone();
            window.connect_realize(move |window| {
                let Some(clock) = window.frame_clock() else {
                    return;
                };
                clock.connect_update({
                    let state = state.clone();
                    move |_| state.update.set(Some(Instant::now()))
                });
                // After the handler of the window itself, which validates
                // the styles: it was connected when the window was realized,
                // before this one.
                clock.connect_local("update", true, {
                    let state = state.clone();
                    move |_| {
                        state.styled.set(Some(Instant::now()));
                        None
                    }
                });
                clock.connect_layout({
                    let state = state.clone();
                    move |_| state.laid_out.set(Some(Instant::now()))
                });
                clock.connect_after_paint({
                    let state = state.clone();
                    move |_| {
                        let now = Instant::now();
                        let events = state.events.take();
                        let (Some(start), Some(update), Some(styled)) =
                            (state.start.get(), state.update.take(), state.styled.take())
                        else {
                            return;
                        };
                        let laid_out = state.laid_out.take().unwrap_or(styled);
                        if events == [0; 4] {
                            return;
                        }
                        if let Some(file) = &mut *state.file.borrow_mut() {
                            let _ = writeln!(
                                file,
                                "{:.1} {} {} {} {} {} {} {}",
                                update.duration_since(start).as_secs_f64() * 1e3,
                                styled.duration_since(update).as_micros(),
                                laid_out.duration_since(styled).as_micros(),
                                now.duration_since(laid_out).as_micros(),
                                events[0],
                                events[1],
                                events[2],
                                events[3],
                            );
                        }
                    }
                });
            });
        }
    }
}

/// Whether the only pointing device of the display is a touch screen (a
/// phone, a tablet): everything that comes will be a touch.
pub(crate) fn is_touch_only(display: &gdk::Display) -> bool {
    display.default_seat().is_some_and(|seat| {
        let capabilities = seat.capabilities();
        capabilities.contains(gdk::SeatCapabilities::TOUCH)
            && !capabilities.contains(gdk::SeatCapabilities::POINTER)
    })
}

/// Makes `window` follow the input in use, see the module comment.
pub(crate) fn install(window: &impl IsA<gtk::Widget>) {
    let log = log::Log::new();
    if let Some(log) = &log {
        log.watch(window.upcast_ref());
    }
    // A class on the window restyles every widget in it when it changes
    // (GTK recomputes all styles below a node whose classes changed), which
    // is a whole frame or several on a phone. Where a touch is all there can
    // be, say so now, while the window is empty, not at the first touch.
    if is_touch_only(&window.display()) {
        TOUCH.with(|cell| cell.set(true));
        window.add_css_class(TOUCH_CLASS);
    }
    let watch = gtk::EventControllerLegacy::new();
    // Capture, on the window: every event passes here first, whatever
    // handles it further down.
    watch.set_propagation_phase(gtk::PropagationPhase::Capture);
    watch.connect_event(move |watch, event| {
        if let Some(log) = &log {
            log.event(event);
        }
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

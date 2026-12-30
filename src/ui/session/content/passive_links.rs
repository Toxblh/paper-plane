//! Links in a label that a finger can still scroll from.
//!
//! A `GtkLabel` with an `<a>` in it claims every press that lands anywhere on
//! the label (and gives it up again when it was not on the link, which is too
//! late: a sequence that was claimed once is denied to the scrolled window
//! for good). A selectable label claims the drag as well, for its selection.
//! So a finger that goes down on such a text cannot scroll the view under it.
//!
//! [`install`] keeps the label's own gestures for the pointer, where they are
//! right (hand cursor, hover colour, selection by dragging), and takes them
//! away from touches: a touch is claimed by nothing until it is lifted, and a
//! tap that ends on a link activates it through the label's `activate-link`
//! signal, as the label itself would.
//!
//! [`install_touch_selection`] is the other half for a label that is
//! selectable: with its drag gesture kept from touches, a finger selects by
//! pressing and holding first (see there).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::pango;
use gtk::prelude::*;

pub(crate) use crate::ui::touch_mode::is_touch_event;

/// The name of the tap gesture [`install`] adds, to tell it from the label's
/// own click gesture.
const TAP_GESTURE: &str = "papl-link-tap";

/// The name of the controller [`gate_touch`] adds.
const GATE: &str = "papl-touch-gate";
/// The name of the drag gesture [`install_touch_selection`] adds.
const SELECT_GESTURE: &str = "papl-touch-select";

/// How long a finger rests on selectable text before it starts a selection.
/// Shorter than GTK's long press (500 ms), which opens menus on the widgets
/// above: the selection claims the touch first.
const SELECT_HOLD: Duration = Duration::from_millis(350);
/// A finger this close to the top or bottom edge of the scrolled view scrolls
/// it while it selects.
const AUTOSCROLL_EDGE: f64 = 64.0;
/// The fastest that scrolls, in pixels per frame (at the very edge).
const AUTOSCROLL_STEP: f64 = 14.0;

/// How far a finger may travel between going down and lifting for the touch
/// to still be a tap on a link (GTK's drag threshold).
const TAP_SLOP: f64 = 8.0;

/// Whether label markup has a link in it.
pub(crate) fn markup_has_links(markup: &str) -> bool {
    markup.contains("<a ")
}

/// The target of the `<a href>` that covers byte `index` of the text which
/// `markup` renders to (the index space of the label's Pango layout). Only
/// what `utils::convert_to_markup` and GtkLabel's markup can contain is
/// understood: tags, the five named entities and numeric ones.
pub(crate) fn markup_link_at(markup: &str, index: usize) -> Option<String> {
    fn entity(body: &str) -> Option<char> {
        match body {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let number = body.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }
        }
    }
    fn unescape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = rest.find('&') {
            out.push_str(&rest[..start]);
            rest = &rest[start..];
            match rest.find(';').and_then(|end| Some((end, entity(&rest[1..end])?))) {
                Some((end, c)) => {
                    out.push(c);
                    rest = &rest[end + 1..];
                }
                None => {
                    out.push('&');
                    rest = &rest[1..];
                }
            }
        }
        out.push_str(rest);
        out
    }
    fn href(tag: &str) -> Option<String> {
        let rest = &tag[tag.find("href=")? + 5..];
        let quote = rest.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let rest = &rest[1..];
        Some(unescape(&rest[..rest.find(quote)?]))
    }

    let mut rendered = 0usize;
    let mut open: Option<String> = None;
    let mut rest = markup;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => {
                let end = rest.find('>')?;
                let tag = &rest[1..end];
                if tag == "/a" {
                    open = None;
                } else if tag == "a" || tag.starts_with("a ") {
                    open = href(tag);
                }
                rest = &rest[end + 1..];
            }
            '&' => {
                let decoded = rest.find(';').and_then(|end| Some((end, entity(&rest[1..end])?)));
                let (advance, len) = match decoded {
                    Some((end, c)) => (end + 1, c.len_utf8()),
                    None => (1, 1),
                };
                if (rendered..rendered + len).contains(&index) {
                    return open;
                }
                rendered += len;
                rest = &rest[advance..];
            }
            c => {
                let len = c.len_utf8();
                if (rendered..rendered + len).contains(&index) {
                    return open;
                }
                rendered += len;
                rest = &rest[len..];
            }
        }
        if rendered > index {
            return None;
        }
    }
    None
}

/// The byte index into the label's laid-out text under `(x, y)` (label
/// coordinates), if the point is on text.
pub(crate) fn index_at(label: &gtk::Label, x: f64, y: f64) -> Option<usize> {
    let (off_x, off_y) = label.layout_offsets();
    let (inside, index, _trailing) = label.layout().xy_to_index(
        (x as i32 - off_x) * pango::SCALE,
        (y as i32 - off_y) * pango::SCALE,
    );
    inside.then_some(index as usize)
}

/// The target of the link under `(x, y)` (label coordinates) of a label that
/// shows markup.
pub(crate) fn link_at(label: &gtk::Label, x: f64, y: f64) -> Option<String> {
    if !label.uses_markup() {
        return None;
    }
    let index = index_at(label, x, y)?;
    markup_link_at(&label.label(), index)
}

/// Turns the label's own click and drag gestures (links, selection) on or
/// off. They are found by type: `GtkLabel` adds one of each while it has a
/// link or is selectable, and makes new ones whenever that starts again.
fn set_own_gestures_enabled(label: &gtk::Label, enabled: bool) {
    let phase = if enabled {
        gtk::PropagationPhase::Bubble
    } else {
        gtk::PropagationPhase::None
    };
    let controllers = label.observe_controllers();
    for controller in (0..controllers.n_items())
        .filter_map(|i| controllers.item(i).and_downcast::<gtk::EventController>())
    {
        let own = (controller.is::<gtk::GestureClick>() || controller.is::<gtk::GestureDrag>())
            && !controller.name().is_some_and(|name| name.starts_with("papl-"));
        if own && controller.propagation_phase() != phase {
            controller.set_propagation_phase(phase);
        }
    }
}

/// Lets only the pointer reach the label's own gestures: each touch that goes
/// down on the label turns them off before they see it, each button press
/// turns them on again. The label keeps its pointer behaviour whole, and a
/// touch on it is left to whoever is above (the scrolled window).
pub(crate) fn gate_touch(label: &gtk::Label) {
    if has_controller(label, GATE) {
        return;
    }
    let gate = gtk::EventControllerLegacy::new();
    gate.set_name(Some(GATE));
    // Capture: this runs before the gestures of the label, which are in the
    // bubble phase of the same widget.
    gate.set_propagation_phase(gtk::PropagationPhase::Capture);
    gate.connect_event(|gate, event| {
        let pointer = match event.event_type() {
            gdk::EventType::TouchBegin => false,
            gdk::EventType::ButtonPress => !is_touch_event(event),
            _ => return glib::Propagation::Proceed,
        };
        if let Some(label) = gate.widget().and_downcast::<gtk::Label>() {
            set_own_gestures_enabled(&label, pointer);
        }
        glib::Propagation::Proceed
    });
    label.add_controller(gate);
}

fn has_controller(label: &gtk::Label, name: &str) -> bool {
    let controllers = label.observe_controllers();
    (0..controllers.n_items())
        .filter_map(|i| controllers.item(i).and_downcast::<gtk::EventController>())
        .any(|controller| controller.name().as_deref() == Some(name))
}

/// Makes the links of `label` safe under a finger, see the module comment:
/// a touch drag that starts on the label scrolls, a tap on a link opens it.
/// For a selectable label this also means that only the pointer selects.
pub(crate) fn install(label: &gtk::Label) {
    gate_touch(label);

    let tap = gtk::GestureClick::builder()
        .name(TAP_GESTURE)
        .touch_only(true)
        .build();
    let pressed_at = Rc::new(Cell::new((0.0, 0.0)));
    tap.connect_pressed({
        let pressed_at = pressed_at.clone();
        // Nothing is claimed here: until the finger lifts this may be a scroll.
        move |_, _, x, y| pressed_at.set((x, y))
    });
    tap.connect_released(move |tap, n_press, x, y| {
        let (pressed_x, pressed_y) = pressed_at.get();
        if n_press != 1 || (x - pressed_x).hypot(y - pressed_y) > TAP_SLOP {
            return;
        }
        let Some(label) = tap.widget().and_downcast::<gtk::Label>() else {
            return;
        };
        if let Some(uri) = link_at(&label, x, y) {
            tap.set_state(gtk::EventSequenceState::Claimed);
            label.emit_by_name::<bool>("activate-link", &[&uri]);
        }
    });
    label.add_controller(tap);
}

/// The character offset (what `GtkLabel::select_region` counts in) nearest
/// to `(x, y)` in label coordinates: of the character under the point, or
/// with `caret` of the gap between characters that is closest to it. A point
/// outside the text gives the nearest end of the nearest line.
fn char_offset_at(label: &gtk::Label, x: f64, y: f64, caret: bool) -> usize {
    let (off_x, off_y) = label.layout_offsets();
    let (_inside, index, trailing) = label.layout().xy_to_index(
        (x as i32 - off_x) * pango::SCALE,
        (y as i32 - off_y) * pango::SCALE,
    );
    let text = label.text();
    let before = text.get(..index.max(0) as usize).unwrap_or(text.as_str());
    before.chars().count() + if caret { trailing.max(0) as usize } else { 0 }
}

/// The word around character `position` of `text`, as character offsets
/// `start..end`; a single character where there is no word.
fn word_at(text: &str, position: usize) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let position = position.min(chars.len() - 1);
    if !is_word(chars[position]) {
        return (position, position + 1);
    }
    let start = (0..position).rev().take_while(|&i| is_word(chars[i])).last().unwrap_or(position);
    let end = (position + 1..chars.len()).find(|&i| !is_word(chars[i])).unwrap_or(chars.len());
    (start, end)
}

/// The selection for a finger at character offset `position` after it
/// started on the word `anchor`: from the far end of the word to the finger.
fn selection_from(anchor: (usize, usize), position: usize) -> (usize, usize) {
    if position < anchor.0 {
        (position, anchor.1)
    } else if position > anchor.1 {
        (anchor.0, position)
    } else {
        anchor
    }
}

/// How far to scroll in one frame for a finger at `y` in a view `height`
/// tall: nothing in the middle, up to [`AUTOSCROLL_STEP`] at either edge.
fn autoscroll_step(y: f64, height: f64) -> f64 {
    let depth = if y < AUTOSCROLL_EDGE {
        -(AUTOSCROLL_EDGE - y)
    } else if y > height - AUTOSCROLL_EDGE {
        y - (height - AUTOSCROLL_EDGE)
    } else {
        0.0
    };
    (depth / AUTOSCROLL_EDGE).clamp(-1.0, 1.0) * AUTOSCROLL_STEP
}

/// A touch selection in progress.
#[derive(Default)]
struct TouchSelection {
    /// Runs out when the finger has rested long enough to select.
    hold: Option<glib::SourceId>,
    /// Scrolls the view while the finger is near its edge.
    tick: Option<gtk::TickCallbackId>,
    selecting: bool,
    /// The word the finger was held on (character offsets).
    anchor: (usize, usize),
    /// Where the finger went down, in label coordinates.
    start: (f64, f64),
    /// Where the finger is, in label coordinates.
    point: (f64, f64),
    /// The scrolled view around the label and the finger in its coordinates,
    /// which stay put while the label moves under the finger.
    view: Option<(gtk::ScrolledWindow, graphene::Point)>,
}

impl TouchSelection {
    fn stop(&mut self) {
        if let Some(hold) = self.hold.take() {
            hold.remove();
        }
        if let Some(tick) = self.tick.take() {
            tick.remove();
        }
        self.selecting = false;
        self.view = None;
    }
}

fn select_to(label: &gtk::Label, anchor: (usize, usize), x: f64, y: f64) {
    let (start, end) = selection_from(anchor, char_offset_at(label, x, y, true));
    if label.selection_bounds() != Some((start as i32, end as i32)) {
        label.select_region(start as i32, end as i32);
    }
}

/// Text selection by finger for a label that is (at times) selectable, as in
/// the phone clients: a plain drag scrolls; pressing and holding selects the
/// word under the finger, and dragging on from there extends the selection,
/// scrolling the view when the finger comes near its top or bottom edge.
/// `selected` runs when the finger lifts from a selection, with the label
/// and the finger's last point in it. The pointer selects as it always did.
/// Does nothing while the label is not selectable; safe to call again.
pub(crate) fn install_touch_selection(
    label: &gtk::Label,
    selected: impl Fn(&gtk::Label, f64, f64) + 'static,
) {
    gate_touch(label);
    if has_controller(label, SELECT_GESTURE) {
        return;
    }

    let drag = gtk::GestureDrag::builder()
        .name(SELECT_GESTURE)
        .touch_only(true)
        .build();
    let state = Rc::new(RefCell::new(TouchSelection::default()));

    drag.connect_drag_begin(clone!(
        #[strong]
        state,
        move |drag, x, y| {
            state.borrow_mut().stop();
            let Some(label) = drag.widget().and_downcast::<gtk::Label>() else {
                return;
            };
            if !label.is_selectable() {
                return;
            }
            let hold = glib::timeout_add_local_once(
                SELECT_HOLD,
                clone!(
                    #[weak]
                    drag,
                    #[weak]
                    label,
                    #[strong]
                    state,
                    move || {
                        state.borrow_mut().hold = None;
                        if !label.is_selectable() || !drag.is_active() {
                            return;
                        }
                        // From here on the touch is a selection: the view
                        // must not scroll with it, nor a menu open on it.
                        drag.set_state(gtk::EventSequenceState::Claimed);
                        let (x, y) = state.borrow().point;
                        let anchor = word_at(&label.text(), char_offset_at(&label, x, y, false));
                        label.select_region(anchor.0 as i32, anchor.1 as i32);
                        let view = label
                            .ancestor(gtk::ScrolledWindow::static_type())
                            .and_downcast::<gtk::ScrolledWindow>()
                            .and_then(|view| {
                                let point = label
                                    .compute_point(&view, &graphene::Point::new(x as f32, y as f32))?;
                                Some((view, point))
                            });
                        let tick = label.add_tick_callback(clone!(
                            #[strong]
                            state,
                            move |label, _| {
                                autoscroll(label, &state);
                                glib::ControlFlow::Continue
                            }
                        ));
                        let mut state = state.borrow_mut();
                        state.selecting = true;
                        state.anchor = anchor;
                        state.view = view;
                        state.tick = Some(tick);
                    }
                ),
            );
            let mut state = state.borrow_mut();
            state.hold = Some(hold);
            state.start = (x, y);
            state.point = (x, y);
        }
    ));
    drag.connect_drag_update(clone!(
        #[strong]
        state,
        move |drag, dx, dy| {
            let Some(label) = drag.widget().and_downcast::<gtk::Label>() else {
                return;
            };
            let (anchor, x, y) = {
                let mut state = state.borrow_mut();
                let (x, y) = (state.start.0 + dx, state.start.1 + dy);
                if !state.selecting {
                    // The finger moved before the hold ran out: a scroll or
                    // a swipe, none of ours.
                    if dx.hypot(dy) > TAP_SLOP
                        && let Some(hold) = state.hold.take()
                    {
                        hold.remove();
                    }
                    return;
                }
                state.point = (x, y);
                if let Some((view, point)) = state.view.as_mut()
                    && let Some(now) =
                        label.compute_point(view, &graphene::Point::new(x as f32, y as f32))
                {
                    *point = now;
                }
                (state.anchor, x, y)
            };
            select_to(&label, anchor, x, y);
        }
    ));
    drag.connect_drag_end(clone!(
        #[strong]
        state,
        move |drag, _, _| {
            let (was_selecting, (x, y)) = {
                let mut state = state.borrow_mut();
                let was_selecting = state.selecting;
                state.stop();
                (was_selecting, state.point)
            };
            if was_selecting
                && let Some(label) = drag.widget().and_downcast::<gtk::Label>()
                && label.selection_bounds().is_some_and(|(start, end)| start < end)
            {
                selected(&label, x, y);
            }
        }
    ));
    drag.connect_cancel(move |_, _| state.borrow_mut().stop());
    label.add_controller(drag);
}

/// One frame of scrolling for a finger that selects near the edge of the
/// view; the selection follows the text that comes under the finger.
fn autoscroll(label: &gtk::Label, state: &Rc<RefCell<TouchSelection>>) {
    let Some((view, point)) = state.borrow().view.clone() else {
        return;
    };
    let step = autoscroll_step(point.y() as f64, view.height() as f64);
    if step == 0.0 {
        return;
    }
    let adjustment = view.vadjustment();
    let before = adjustment.value();
    adjustment.set_value(before + step);
    if adjustment.value() == before {
        return;
    }
    // The label is where the last layout put it, one frame behind the
    // adjustment: close enough for a selection that keeps moving.
    let Some(now) = view.compute_point(label, &point) else {
        return;
    };
    let anchor = {
        let mut state = state.borrow_mut();
        state.point = (now.x() as f64, now.y() as f64);
        state.anchor
    };
    select_to(label, anchor, now.x() as f64, now.y() as f64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_selects_the_word_under_the_finger() {
        let text = "Gate code: 4711, под камнем_3!";
        let chars: Vec<char> = text.chars().collect();
        let word = |position| {
            let (start, end) = word_at(text, position);
            chars[start..end].iter().collect::<String>()
        };
        assert_eq!(word(0), "Gate");
        assert_eq!(word(3), "Gate");
        assert_eq!(word(4), " ");
        assert_eq!(word(9), ":");
        assert_eq!(word(12), "4711");
        assert_eq!(word(18), "под");
        assert_eq!(word(24), "камнем_3");
        assert_eq!(word(500), "!");
        assert_eq!(word_at("", 3), (0, 0));
    }

    #[test]
    fn selection_grows_from_the_far_end_of_the_held_word() {
        assert_eq!(selection_from((10, 14), 12), (10, 14));
        assert_eq!(selection_from((10, 14), 30), (10, 30));
        assert_eq!(selection_from((10, 14), 2), (2, 14));
    }

    #[test]
    fn autoscroll_only_near_the_edges() {
        assert_eq!(autoscroll_step(400.0, 800.0), 0.0);
        assert_eq!(autoscroll_step(AUTOSCROLL_EDGE, 800.0), 0.0);
        assert_eq!(autoscroll_step(0.0, 800.0), -AUTOSCROLL_STEP);
        assert_eq!(autoscroll_step(-50.0, 800.0), -AUTOSCROLL_STEP);
        assert_eq!(autoscroll_step(800.0, 800.0), AUTOSCROLL_STEP);
        assert!(autoscroll_step(800.0 - AUTOSCROLL_EDGE / 2.0, 800.0) > 0.0);
        assert!(autoscroll_step(800.0 - AUTOSCROLL_EDGE / 2.0, 800.0) < AUTOSCROLL_STEP);
    }

    #[test]
    fn link_under_a_text_index_is_found_through_tags_and_entities() {
        let markup = "a &amp; <b>b</b> <a href='https://x.org/?a=1&amp;b=2'>li&lt;nk</a> é <a href=\"tag:#t\">#t</a>.";
        // Rendered: "a & b li<nk é #t."
        let rendered = "a & b li<nk é #t.";
        let link = rendered.find("li<nk").unwrap();
        assert_eq!(markup_link_at(markup, 0), None);
        assert_eq!(markup_link_at(markup, link - 1), None);
        for i in link..link + 5 {
            assert_eq!(markup_link_at(markup, i).as_deref(), Some("https://x.org/?a=1&b=2"));
        }
        assert_eq!(markup_link_at(markup, link + 5), None);
        let tag = rendered.find("#t").unwrap();
        assert_eq!(markup_link_at(markup, tag).as_deref(), Some("tag:#t"));
        assert_eq!(markup_link_at(markup, tag + 1).as_deref(), Some("tag:#t"));
        assert_eq!(markup_link_at(markup, tag + 2), None);
        assert_eq!(markup_link_at(markup, 500), None);
        assert!(markup_has_links(markup));
        assert!(!markup_has_links("a <b>b</b>"));
    }
}

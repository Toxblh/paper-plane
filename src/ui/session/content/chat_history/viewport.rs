//! The scrollable between the history's `GtkScrolledWindow` and its list.
//!
//! A `GtkListView` keeps what is on screen in place when rows are added
//! above it by *raising the value* of its adjustment (and the upper bound) by
//! the height that was added. That is right for the list, and wrong for
//! whoever is scrolling it at that moment: `GtkScrolledWindow` owns the value
//! while a finger drags (it sets "value at touch-down minus the finger's
//! travel") and while a fling decelerates (it sets the position of its own
//! kinetic model), both as absolute numbers. The frame after a page of older
//! messages landed it wrote such a number back, the view was a whole page
//! further up, which asked for the next page, and so on once per frame until
//! the fling ran out: the history tore past under the finger.
//!
//! So the scrolled window gets an adjustment of its own, in coordinates that
//! do not move when the content above the viewport changes. Whatever the list
//! does to its value by itself (keeping its anchor across an insertion or a
//! re-measure, a `scroll_to`, a clamp) changes `offset` and the *bounds* of
//! the outer adjustment instead of its value; the lower bound goes negative
//! when content appears above. With the scrollbar policy `automatic`
//! `GtkScrolledWindow` feeds new bounds to a running fling, so it coasts on
//! into the page that has just landed. Only the scrolled window (and code
//! that means to move the view) changes the outer value, and that is passed
//! on to the list unchanged.
//!
//! The history's own code keeps using the list's adjustment
//! (`list_view.vadjustment()`), which is zero-based as before.
//!
//! This is the scheme of the windowed-list prototype ("rows added above the
//! screen move `lower`, not `value`"), kept on `GtkListView`.

use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// The value the list is given for an outer value: whole pixels. The list
/// lays its rows out on whole pixels and writes the truncated value back on
/// its next allocation; handing it a fraction would lose that fraction every
/// time the list then moves by itself, which adds up to a slow creep of the
/// content against the finger (seen on the touch rig at the slow end of a
/// fling, where the list re-estimates off-screen rows on every frame).
pub(super) fn list_value(outer_value: f64, offset: f64) -> f64 {
    (outer_value + offset).floor()
}

/// What the outer adjustment must become after the list moved its own value
/// to `inner_value` while the outer one stays at `outer_value`: the new
/// offset between the two and the outer bounds. The list's move is measured
/// from the value it was last given, so nothing is lost to rounding.
pub(super) fn absorb(
    outer_value: f64,
    offset: f64,
    inner_value: f64,
    inner_lower: f64,
    inner_upper: f64,
) -> (f64, f64, f64) {
    let offset = offset + (inner_value - list_value(outer_value, offset));
    (offset, inner_lower - offset, inner_upper - offset)
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct HistoryViewport {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// The scrolled window's adjustments.
        pub(super) outer: RefCell<Option<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub(super) hadjustment: RefCell<Option<gtk::Adjustment>>,
        /// The list's vertical adjustment.
        pub(super) inner: gtk::Adjustment,
        /// `inner.value - outer.value`.
        pub(super) offset: Cell<f64>,
        /// Set while this object writes to either adjustment.
        pub(super) syncing: Cell<bool>,
        /// `PAPER_PLANE_HISTORY_LEGACY=1`: hand the scrolled window's
        /// adjustment straight to the list, as it was before this widget,
        /// to compare on the touch rig.
        pub(super) passthrough: bool,
    }

    impl Default for HistoryViewport {
        fn default() -> Self {
            Self {
                child: Default::default(),
                outer: Default::default(),
                hadjustment: Default::default(),
                inner: gtk::Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                offset: Default::default(),
                syncing: Default::default(),
                passthrough: super::super::legacy_scrolling(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryViewport {
        const NAME: &'static str = "PaplHistoryViewport";
        type Type = super::HistoryViewport;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for HistoryViewport {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("child").build(),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hscroll-policy"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vscroll-policy"),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.set_child(value.get().unwrap()),
                "hadjustment" => {
                    let adjustment: Option<gtk::Adjustment> = value.get().unwrap();
                    if let Some(scrollable) = self.scrollable_child() {
                        scrollable.set_hadjustment(adjustment.as_ref());
                    }
                    self.hadjustment.replace(adjustment);
                }
                "vadjustment" => self.set_outer(value.get().unwrap()),
                "hscroll-policy" => {
                    if let Some(scrollable) = self.scrollable_child() {
                        scrollable.set_hscroll_policy(value.get().unwrap());
                    }
                }
                "vscroll-policy" => {
                    if let Some(scrollable) = self.scrollable_child() {
                        scrollable.set_vscroll_policy(value.get().unwrap());
                    }
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                "hadjustment" => self.hadjustment.borrow().to_value(),
                "vadjustment" => self
                    .outer
                    .borrow()
                    .as_ref()
                    .map(|(adjustment, _)| adjustment.clone())
                    .to_value(),
                "hscroll-policy" => self
                    .scrollable_child()
                    .map_or(gtk::ScrollablePolicy::Minimum, |child| child.hscroll_policy())
                    .to_value(),
                "vscroll-policy" => self
                    .scrollable_child()
                    .map_or(gtk::ScrollablePolicy::Minimum, |child| child.vscroll_policy())
                    .to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            // Property notifications come before `changed`, and the history
            // acts on `notify::upper` (it scrolls to the new bottom): the
            // outer bounds must be right by then. This handler is the first
            // one on the adjustment, and `configure` has set every field
            // before it notifies.
            self.inner.connect_notify_local(
                None,
                clone!(
                    #[weak]
                    obj,
                    move |_, _| obj.imp().inner_moved()
                ),
            );
            self.inner.connect_changed(clone!(
                #[weak]
                obj,
                move |_| obj.imp().inner_moved()
            ));
            self.inner.connect_value_changed(clone!(
                #[weak]
                obj,
                move |_| obj.imp().inner_moved()
            ));
        }

        fn dispose(&self) {
            self.set_outer(None);
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for HistoryViewport {}

    impl ScrollableImpl for HistoryViewport {
        fn border(&self) -> Option<gtk::Border> {
            self.scrollable_child().and_then(|child| child.border())
        }
    }

    impl HistoryViewport {
        fn scrollable_child(&self) -> Option<gtk::Scrollable> {
            self.child.borrow().as_ref().and_then(|child| child.clone().dynamic_cast().ok())
        }

        fn set_child(&self, child: Option<gtk::Widget>) {
            if let Some(old) = self.child.take() {
                old.unparent();
            }
            if let Some(child) = &child {
                child.set_parent(&*self.obj());
                if let Some(scrollable) = child.dynamic_cast_ref::<gtk::Scrollable>() {
                    if self.passthrough {
                        scrollable.set_vadjustment(self.outer_adjustment().as_ref());
                    } else {
                        scrollable.set_vadjustment(Some(&self.inner));
                    }
                    scrollable.set_hadjustment(self.hadjustment.borrow().as_ref());
                }
            }
            self.child.replace(child);
        }

        fn set_outer(&self, adjustment: Option<gtk::Adjustment>) {
            if let Some((old, handler)) = self.outer.take() {
                old.disconnect(handler);
            }
            let Some(adjustment) = adjustment else {
                return;
            };
            if self.passthrough
                && let Some(scrollable) = self.scrollable_child()
            {
                scrollable.set_vadjustment(Some(&adjustment));
            }
            let handler = adjustment.connect_value_changed(clone!(
                #[weak(rename_to = obj)]
                self.obj(),
                move |_| obj.imp().outer_moved()
            ));
            self.outer.replace(Some((adjustment, handler)));
            self.inner_moved();
        }

        fn outer_adjustment(&self) -> Option<gtk::Adjustment> {
            self.outer
                .borrow()
                .as_ref()
                .map(|(adjustment, _)| adjustment.clone())
        }

        /// The scrolled window (a drag, a fling, the wheel, the scrollbar)
        /// moved the view: the list follows.
        fn outer_moved(&self) {
            if self.syncing.get() || self.passthrough {
                return;
            }
            let Some(outer) = self.outer_adjustment() else {
                return;
            };
            let target = super::list_value(outer.value(), self.offset.get());
            self.syncing.set(true);
            self.inner.set_value(target);
            self.syncing.set(false);
            // The list did not take the value as it is (its bounds were not
            // what the outer adjustment last saw): agree on where it is.
            if self.inner.value() != target {
                self.inner_moved();
            }
        }

        /// The list changed its bounds or moved its value by itself.
        fn inner_moved(&self) {
            if self.syncing.get() || self.passthrough {
                return;
            }
            let Some(outer) = self.outer_adjustment() else {
                return;
            };
            let inner = &self.inner;
            let (offset, lower, upper) = super::absorb(
                outer.value(),
                self.offset.get(),
                inner.value(),
                inner.lower(),
                inner.upper(),
            );
            self.offset.set(offset);
            self.syncing.set(true);
            outer.configure(
                outer.value(),
                lower,
                upper,
                inner.step_increment(),
                inner.page_increment(),
                inner.page_size(),
            );
            self.syncing.set(false);
        }
    }
}

glib::wrapper! {
    pub(crate) struct HistoryViewport(ObjectSubclass<imp::HistoryViewport>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

#[cfg(test)]
mod tests {
    use super::absorb;
    use super::list_value;

    #[test]
    fn a_page_above_the_viewport_moves_the_lower_bound_not_the_value() {
        // The view is 400 px into 3000 px of content; both adjustments agree.
        let (offset, lower, upper) = absorb(400.0, 0.0, 400.0, 0.0, 3000.0);
        assert_eq!((offset, lower, upper), (0.0, 0.0, 3000.0));

        // 1800 px of older messages land above: the list raises its value
        // and its upper bound by that much.
        let (offset, lower, upper) = absorb(400.0, 0.0, 2200.0, 0.0, 4800.0);
        assert_eq!(offset, 1800.0);
        // The outer value (still 400) now has 2200 px above it and the same
        // 2600 px below it as before.
        assert_eq!(lower, -1800.0);
        assert_eq!(upper, 3000.0);
        assert_eq!(list_value(400.0, offset), 2200.0);
    }

    #[test]
    fn rows_trimmed_above_raise_the_lower_bound() {
        // 1000 px of rows above the viewport are dropped: the list lowers
        // its value and its upper bound.
        let (offset, lower, upper) = absorb(400.0, 800.0, 200.0, 0.0, 2800.0);
        assert_eq!((offset, lower, upper), (-200.0, 200.0, 3000.0));
    }

    #[test]
    fn the_list_gets_whole_pixels_and_its_own_moves_lose_nothing() {
        // A fling moves the outer value by fractions; the list sees 2200,
        // 2200, 2199 for 400.6, 400.2, 399.8.
        let offset = 1800.0;
        assert_eq!(list_value(400.6, offset), 2200.0);
        assert_eq!(list_value(400.2, offset), 2200.0);
        assert_eq!(list_value(399.8, offset), 2199.0);
        // The list is where it was put: nothing to take in.
        let (same, _, _) = absorb(400.6, offset, 2200.0, 0.0, 4800.0);
        assert_eq!(same, offset);

        // The list re-estimates rows above the viewport on every frame of a
        // slow fling and moves its value by 30 px each time, there and
        // back. The offset follows exactly, so after any number of such
        // moves the same outer value still maps to the same row position.
        let mut offset = offset;
        let mut inner = list_value(400.6, offset);
        for step in 0..1000 {
            let shift = if step % 2 == 0 { 30.0 } else { -30.0 };
            inner += shift;
            (offset, _, _) = absorb(400.6, offset, inner, 0.0, 9000.0);
            assert_eq!(list_value(400.6, offset), inner);
        }
        assert_eq!(offset, 1800.0);
    }
}

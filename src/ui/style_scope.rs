//! Keeps the parts of a window nobody can see out of GTK's style validation.
//!
//! GTK (4.24, `gtkcssnode.c`) restyles top-down and has no notion of "this
//! change cannot matter below": `gtk_css_node_invalidate_style` marks the
//! whole subtree of a changed node, and the following siblings with theirs,
//! and the next frame's `gtk_css_node_validate` visits every one of them.
//! The window itself changes state all the time: a touch-down makes it (and
//! every ancestor of the touched widget) `:active`, a lift takes that back,
//! a pointer crossing takes `:hover` away and gives it again, the focus
//! moving does the same with `:focus-within`. So every one of those costs a
//! walk over all CSS nodes of the window, measured at roughly a quarter of a
//! microsecond per node on a laptop core, several times that on a phone.
//!
//! The walk skips nodes that are not visible, and "visible" there is the
//! widget's `visible` property, not whether it is mapped: a page that is
//! behind another one in a navigation view, a stack page that is not the
//! shown one and the pane of a closed split view all count, with everything
//! in them. In the one-pane layout that is most of the window: the chat list
//! behind an open chat, the open chat's view behind the chat list, and the
//! emoji and sticker panel (two thousand nodes by itself) whenever it is
//! closed.
//!
//! [`hide_while_unmapped`] makes such a part invisible for as long as its
//! container is not mapped. Its pending style changes are then applied once,
//! when it comes back.

use glib::clone;
use gtk::glib;
use gtk::prelude::*;

/// Hides `content` (in the sense of its `visible` property) while
/// `container` is not mapped, and shows it again right when `container` is
/// mapped. `container` is what GTK maps and unmaps by itself (a navigation
/// page, the pane of a split view), `content` is its child, which nothing
/// else shows or hides.
pub(crate) fn hide_while_unmapped(
    container: &impl IsA<gtk::Widget>,
    content: &impl IsA<gtk::Widget>,
) {
    let container = container.upcast_ref::<gtk::Widget>();
    let content = content.upcast_ref::<gtk::Widget>();

    content.set_visible(container.is_mapped());
    // The class handler of `map` has mapped the children by now; this one
    // joins them, and is laid out in the frame that follows.
    container.connect_map(clone!(
        #[weak]
        content,
        move |_| content.set_visible(true)
    ));
    container.connect_unmap(clone!(
        #[weak]
        content,
        move |container| {
            // Not from inside whatever is unmapping it (a transition that
            // has just ended, an allocation): hiding queues a resize.
            glib::idle_add_local_once(clone!(
                #[weak]
                container,
                #[weak]
                content,
                move || {
                    if !container.is_mapped() {
                        content.set_visible(false);
                    }
                }
            ));
        }
    ));
}

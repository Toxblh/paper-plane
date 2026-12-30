//! The actions a chat row uncovers when it is swiped sideways, as in the
//! official mobile clients (iOS `ChatListController`, Android
//! `DialogsActivity.SwipeController`): moving the row right uncovers Read /
//! Unread and Pin on its left, moving it left uncovers Mute, Delete and
//! Archive on its right. A swipe most of the way across runs the outermost
//! action at once, unless that one deletes.
//!
//! The gesture lives in `ChatList` (one for the whole list); this file is
//! the row's part: which actions it has, the buttons, and how its content
//! and the buttons are placed for a given offset. The buttons are built on
//! the first swipe of a row, so rows that are never swiped carry nothing.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::subclass::prelude::*;

use super::super::swipe::RowSettle;
use super::super::swipe::Side;
use super::super::swipe::row_trigger_distance;
use super::super::swipe::settle_row;
use super::menu_actions::MUTE_FOREVER;
use super::menu_actions::Removal;
use super::menu_actions::removal_for;
use super::updates::effective_unread;
use crate::model;

/// Width of one action button when the row rests open.
const ACTION_WIDTH: i32 = 64;
const SETTLE_DURATION_MS: u32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SwipeAction {
    Read,
    Unread,
    Pin,
    Unpin,
    Mute,
    Unmute,
    Delete,
    Leave,
    Archive,
    Unarchive,
}

impl SwipeAction {
    /// Icon, caption and style class of the button.
    fn presentation(self) -> (&'static str, String, &'static str) {
        match self {
            Self::Read => ("mail-read-symbolic", gettext("Read"), "read"),
            Self::Unread => ("mail-unread-symbolic", gettext("Unread"), "read"),
            Self::Pin => ("view-pin-symbolic", gettext("Pin"), "pin"),
            Self::Unpin => ("pin-crossed-symbolic", gettext("Unpin"), "pin"),
            Self::Mute => ("notifications-disabled-symbolic", gettext("Mute"), "mute"),
            Self::Unmute => (
                "preferences-system-notifications-symbolic",
                gettext("Unmute"),
                "mute",
            ),
            Self::Delete => ("user-trash-symbolic", gettext("Delete"), "delete"),
            Self::Leave => ("user-trash-symbolic", gettext("Leave"), "delete"),
            Self::Archive => ("folder-symbolic", gettext("Archive"), "archive"),
            Self::Unarchive => (
                "move-archived-chats-to-chat-list-symbolic",
                gettext("Unarchive"),
                "archive",
            ),
        }
    }
}

/// What the actions of a row depend on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RowFacts {
    /// Saved Messages: it cannot be muted or archived.
    pub(super) own: bool,
    pub(super) unread: bool,
    pub(super) pinned: bool,
    pub(super) muted: bool,
    /// A group or channel one is a member of: it is left, not deleted.
    pub(super) leaves: bool,
    /// Whether the chat is in the archive; `None` when it cannot be moved.
    pub(super) archived: Option<bool>,
}

/// The buttons on `side`, from left to right.
pub(super) fn actions_for(side: Side, facts: &RowFacts) -> Vec<SwipeAction> {
    match side {
        Side::Left => vec![
            if facts.unread {
                SwipeAction::Read
            } else {
                SwipeAction::Unread
            },
            if facts.pinned {
                SwipeAction::Unpin
            } else {
                SwipeAction::Pin
            },
        ],
        Side::Right => {
            let mut actions = Vec::with_capacity(3);
            if !facts.own {
                actions.push(if facts.muted {
                    SwipeAction::Unmute
                } else {
                    SwipeAction::Mute
                });
            }
            actions.push(if facts.leaves {
                SwipeAction::Leave
            } else {
                SwipeAction::Delete
            });
            match facts.archived {
                Some(true) => actions.push(SwipeAction::Unarchive),
                Some(false) => actions.push(SwipeAction::Archive),
                None => {}
            }
            actions
        }
    }
}

/// The action a swipe most of the way across runs: the outermost one, as
/// long as it can be undone by doing it again.
pub(super) fn full_swipe_action(side: Side, actions: &[SwipeAction]) -> Option<SwipeAction> {
    let outermost = match side {
        Side::Left => actions.first(),
        Side::Right => actions.last(),
    };
    outermost.copied().filter(|action| {
        matches!(
            action,
            SwipeAction::Read | SwipeAction::Unread | SwipeAction::Archive | SwipeAction::Unarchive
        )
    })
}

/// A row's swipe state; see the module comment.
#[derive(Debug, Default)]
pub(crate) struct RowSwipe {
    /// How far the content is moved, in px; positive is to the right.
    offset: Cell<f64>,
    /// The side whose actions are (being) uncovered.
    side: Cell<Option<Side>>,
    actions: RefCell<Vec<SwipeAction>>,
    /// The left and the right button box.
    boxes: OnceCell<[gtk::Box; 2]>,
    animation: OnceCell<adw::TimedAnimation>,
}

impl RowSwipe {
    pub(super) fn offset(&self) -> f64 {
        self.offset.get()
    }
}

fn box_index(side: Side) -> usize {
    match side {
        Side::Left => 0,
        Side::Right => 1,
    }
}

impl super::Row {
    fn swipe_state(&self) -> &RowSwipe {
        &self.imp().swipe
    }

    fn swipe_facts(&self) -> Option<RowFacts> {
        let item = self.item()?;
        let chat = item.chat_();
        let own = chat.is_own_chat();
        let archived = if own {
            None
        } else {
            match item.chat_list_type().0 {
                tdlib::enums::ChatList::Main => Some(false),
                tdlib::enums::ChatList::Archive => Some(true),
                // A folder shows chats of both; ask the archive itself.
                tdlib::enums::ChatList::Folder(_) => {
                    let archive = chat.session_().archive_chat_list();
                    Some((0..archive.n_items()).any(|position| {
                        archive
                            .item(position)
                            .and_downcast::<model::ChatListItem>()
                            .and_then(|item| item.chat())
                            .is_some_and(|archived| archived.id() == chat.id())
                    }))
                }
            }
        };
        Some(RowFacts {
            own,
            unread: effective_unread(&chat) > 0 || chat.is_marked_as_unread(),
            pinned: item.is_pinned(),
            muted: chat.is_muted(),
            leaves: matches!(
                removal_for(&chat),
                Removal::LeaveGroup | Removal::LeaveChannel
            ),
            archived,
        })
    }

    fn swipe_boxes(&self) -> &[gtk::Box; 2] {
        self.swipe_state().boxes.get_or_init(|| {
            [Side::Left, Side::Right].map(|side| {
                let actions = gtk::Box::builder()
                    .homogeneous(true)
                    .visible(false)
                    .overflow(gtk::Overflow::Hidden)
                    .css_classes([
                        "row-swipe-actions",
                        match side {
                            Side::Left => "left",
                            Side::Right => "right",
                        },
                    ])
                    .build();
                actions.set_parent(self);
                actions
            })
        })
    }

    fn swipe_button(&self, action: SwipeAction) -> gtk::Button {
        let (icon, caption, class) = action.presentation();
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .valign(gtk::Align::Center)
            .build();
        content.append(&gtk::Image::from_icon_name(icon));
        content.append(
            &gtk::Label::builder()
                .label(&caption)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["caption"])
                .build(),
        );
        let button = gtk::Button::builder()
            .child(&content)
            .focusable(false)
            .tooltip_text(&caption)
            .css_classes(["row-swipe-action", class])
            .build();
        button.connect_clicked(clone!(
            #[weak(rename_to = row)]
            self,
            move |_| {
                row.run_swipe_action(action);
                row.close_swipe(true);
            }
        ));
        button
    }

    /// Readies the actions of `side` for a drag. Returns false when the row
    /// has none to show (it is not bound).
    pub(crate) fn begin_swipe(&self, side: Side) -> bool {
        let state = self.swipe_state();
        self.stop_swipe_animation();
        if state.side.get() == Some(side) {
            return true;
        }
        let Some(facts) = self.swipe_facts() else {
            return false;
        };
        if state.side.get().is_some() {
            self.close_swipe(false);
        }
        let actions = actions_for(side, &facts);
        let outermost = full_swipe_action(side, &actions);

        let actions_box = &self.swipe_boxes()[box_index(side)];
        while let Some(button) = actions_box.first_child() {
            actions_box.remove(&button);
        }
        for action in &actions {
            let button = self.swipe_button(*action);
            if Some(*action) == outermost {
                button.add_css_class("outermost");
            }
            actions_box.append(&button);
        }
        actions_box.set_visible(true);

        state.actions.replace(actions);
        state.side.set(Some(side));
        // The content slides under the row's own edges.
        self.set_overflow(gtk::Overflow::Hidden);
        self.add_css_class("swiped");
        true
    }

    /// The content's offset in px; positive is to the right.
    pub(crate) fn swipe_offset(&self) -> f64 {
        self.swipe_state().offset.get()
    }

    /// Whether the row is off its resting place or on its way there.
    pub(crate) fn is_swipe_open(&self) -> bool {
        self.swipe_state().side.get().is_some()
    }

    /// How far the open side's buttons are uncovered at rest.
    fn swipe_actions_width(&self) -> f64 {
        f64::from(ACTION_WIDTH) * self.swipe_state().actions.borrow().len() as f64
    }

    /// Moves the content to `offset` px, within what the open side allows.
    pub(crate) fn drag_swipe(&self, offset: f64) {
        let state = self.swipe_state();
        let Some(side) = state.side.get() else {
            return;
        };
        let width = f64::from(self.width());
        let offset = match side {
            Side::Left => offset.clamp(0.0, width),
            Side::Right => offset.clamp(-width, 0.0),
        };
        state.offset.set(offset);

        let armed = full_swipe_action(side, &state.actions.borrow()).is_some()
            && offset.abs() >= row_trigger_distance(self.swipe_actions_width(), width);
        if armed {
            self.add_css_class("swipe-armed");
        } else {
            self.remove_css_class("swipe-armed");
        }
        self.queue_allocate();
    }

    /// The finger left the row moving at `velocity` px/s (positive is to
    /// the right): close it, leave the buttons uncovered, or run the
    /// outermost action.
    pub(crate) fn end_swipe(&self, velocity: f64) {
        let state = self.swipe_state();
        let Some(side) = state.side.get() else {
            return;
        };
        let (reveal, opening) = match side {
            Side::Left => (state.offset.get(), velocity),
            Side::Right => (-state.offset.get(), -velocity),
        };
        let actions_width = self.swipe_actions_width();
        let full = full_swipe_action(side, &state.actions.borrow());
        match settle_row(reveal, opening, actions_width, f64::from(self.width())) {
            RowSettle::Close => self.settle_swipe(0.0),
            RowSettle::Trigger if full.is_some() => {
                if let Some(action) = full {
                    self.run_swipe_action(action);
                }
                self.settle_swipe(0.0);
            }
            RowSettle::Open | RowSettle::Trigger => self.settle_swipe(match side {
                Side::Left => actions_width,
                Side::Right => -actions_width,
            }),
        }
    }

    /// Returns the row to rest.
    pub(crate) fn close_swipe(&self, animate: bool) {
        let state = self.swipe_state();
        if state.side.get().is_none() {
            return;
        }
        if animate && self.is_mapped() && adw::is_animations_enabled(self) {
            self.settle_swipe(0.0);
            return;
        }
        self.stop_swipe_animation();
        state.offset.set(0.0);
        self.finish_swipe();
    }

    /// Stops a running settle where it is.
    fn stop_swipe_animation(&self) {
        let state = self.swipe_state();
        if let Some(animation) = state.animation.get() {
            // `reset` returns to the start value: make that the current one.
            let offset = state.offset.get();
            animation.set_value_from(offset);
            animation.set_value_to(offset);
            animation.reset();
        }
    }

    fn settle_swipe(&self, target: f64) {
        let state = self.swipe_state();
        self.remove_css_class("swipe-armed");
        let animation = state.animation.get_or_init(|| {
            let callback = adw::CallbackAnimationTarget::new(clone!(
                #[weak(rename_to = row)]
                self,
                move |value| {
                    row.swipe_state().offset.set(value);
                    row.queue_allocate();
                }
            ));
            let animation = adw::TimedAnimation::new(self, 0.0, 0.0, SETTLE_DURATION_MS, callback);
            animation.set_easing(adw::Easing::EaseOutCubic);
            animation.connect_done(clone!(
                #[weak(rename_to = row)]
                self,
                move |_| row.finish_swipe()
            ));
            animation
        });
        animation.set_value_from(state.offset.get());
        animation.set_value_to(target);
        animation.play();
    }

    /// Drops the swipe trappings once the row is back at rest.
    fn finish_swipe(&self) {
        let state = self.swipe_state();
        if state.offset.get() != 0.0 {
            return;
        }
        if let Some(side) = state.side.take()
            && let Some(boxes) = state.boxes.get()
        {
            boxes[box_index(side)].set_visible(false);
        }
        self.remove_css_class("swiped");
        self.remove_css_class("swipe-armed");
        self.set_overflow(gtk::Overflow::Visible);
        self.queue_allocate();
    }

    /// Places the uncovered button box; the row's `size_allocate` calls
    /// this after its content.
    pub(super) fn allocate_swipe(&self, width: i32, height: i32, offset: f64) {
        let state = self.swipe_state();
        let (Some(side), Some(boxes)) = (state.side.get(), state.boxes.get()) else {
            return;
        };
        let actions_box = &boxes[box_index(side)];
        let (minimum, ..) = actions_box.measure(gtk::Orientation::Horizontal, height);
        let reveal = offset.abs() as i32;
        // The buttons share what is uncovered, so all of them come in
        // together and grow with the drag (iOS); below their minimum the
        // box slides in with the content's edge instead.
        let box_width = minimum.max(reveal);
        let x = match side {
            Side::Left => reveal - box_width,
            Side::Right => width - reveal,
        };
        let transform = gsk::Transform::new().translate(&graphene::Point::new(x as f32, 0.0));
        actions_box.allocate(box_width, height, -1, Some(transform));
    }

    fn run_swipe_action(&self, action: SwipeAction) {
        match action {
            SwipeAction::Read | SwipeAction::Unread => self.toggle_chat_marked_as_unread(),
            SwipeAction::Pin | SwipeAction::Unpin => self.toggle_chat_is_pinned(),
            SwipeAction::Mute => self.set_mute_for(MUTE_FOREVER),
            SwipeAction::Unmute => self.set_mute_for(0),
            SwipeAction::Archive => self.set_chat_archived(true),
            SwipeAction::Unarchive => self.set_chat_archived(false),
            SwipeAction::Delete | SwipeAction::Leave => {
                let Some(chat) = self.item().map(|item| item.chat_()) else {
                    return;
                };
                // The menu's own entries, with their confirmation dialogs;
                // `prepare_menu` enables the one that applies.
                self.prepare_menu();
                let name = match removal_for(&chat) {
                    Removal::Delete | Removal::DeleteLeft => "sidebar-row.delete-chat",
                    Removal::LeaveGroup => "sidebar-row.leave-group",
                    Removal::LeaveChannel => "sidebar-row.leave-channel",
                };
                if let Err(e) = WidgetExt::activate_action(self, name, None) {
                    log::warn!("Failed to activate {name}: {e}");
                }
            }
        }
    }

    /// Opens the actions of a side without a finger (`sidebar-row.swipe`):
    /// `left`, `right` or anything else to close.
    pub(super) fn show_swipe_actions(&self, side: &str) {
        let side = match side {
            "left" => Side::Left,
            "right" => Side::Right,
            _ => {
                self.close_swipe(true);
                return;
            }
        };
        if let Some(list) = crate::utils::ancestor::<_, crate::ui::SidebarChatList>(self) {
            list.note_open_row(self);
        }
        if self.begin_swipe(side) {
            let width = self.swipe_actions_width();
            self.settle_swipe(match side {
                Side::Left => width,
                Side::Right => -width,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_left_side_reads_and_pins() {
        let facts = RowFacts::default();
        assert_eq!(
            actions_for(Side::Left, &facts),
            [SwipeAction::Unread, SwipeAction::Pin]
        );
        let facts = RowFacts {
            unread: true,
            pinned: true,
            ..Default::default()
        };
        assert_eq!(
            actions_for(Side::Left, &facts),
            [SwipeAction::Read, SwipeAction::Unpin]
        );
    }

    #[test]
    fn the_right_side_mutes_deletes_and_archives() {
        let facts = RowFacts {
            archived: Some(false),
            ..Default::default()
        };
        assert_eq!(
            actions_for(Side::Right, &facts),
            [SwipeAction::Mute, SwipeAction::Delete, SwipeAction::Archive]
        );
        let facts = RowFacts {
            muted: true,
            leaves: true,
            archived: Some(true),
            ..Default::default()
        };
        assert_eq!(
            actions_for(Side::Right, &facts),
            [
                SwipeAction::Unmute,
                SwipeAction::Leave,
                SwipeAction::Unarchive
            ]
        );
        // Saved Messages can only be deleted.
        let facts = RowFacts {
            own: true,
            ..Default::default()
        };
        assert_eq!(actions_for(Side::Right, &facts), [SwipeAction::Delete]);
    }

    #[test]
    fn a_full_swipe_never_deletes() {
        let left = [SwipeAction::Read, SwipeAction::Pin];
        assert_eq!(full_swipe_action(Side::Left, &left), Some(SwipeAction::Read));
        let right = [SwipeAction::Mute, SwipeAction::Delete, SwipeAction::Archive];
        assert_eq!(
            full_swipe_action(Side::Right, &right),
            Some(SwipeAction::Archive)
        );
        // No archive entry: the outermost is Delete, which needs a tap.
        assert_eq!(full_swipe_action(Side::Right, &[SwipeAction::Delete]), None);
        assert_eq!(
            full_swipe_action(Side::Right, &[SwipeAction::Mute, SwipeAction::Leave]),
            None
        );
        assert_eq!(full_swipe_action(Side::Left, &[]), None);
    }
}

mod album;
mod audio;
mod base;
mod blocks;
mod bubble;
mod checklist;
mod comments;
mod contact;
mod dice;
mod document;
mod game;
mod giveaway;
mod indicators;
mod invoice;
mod label;
mod link_preview;
mod location;
mod media_picture;
mod paid_media;
mod photo;
mod poll;
mod reactions;
mod reply;
mod sticker;
mod story;
mod text;
mod thumb;
mod transcription;
mod venue;
mod video;
mod video_note;
mod view_in_chat;
mod voice_note;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::subclass::prelude::*;

pub(crate) use self::album::MessageAlbum;
pub(crate) use self::audio::MessageAudio;
pub(crate) use self::base::MessageBase;
pub(crate) use self::base::MessageBaseExt;
pub(crate) use self::base::MessageBaseImpl;
pub(crate) use self::bubble::MessageBubble;
pub(crate) use self::checklist::MessageChecklist;
pub(crate) use self::comments::MessageCommentsBar;
pub(crate) use self::contact::MessageContact;
pub(crate) use self::dice::MessageDice;
pub(crate) use self::document::DocumentRow;
pub(crate) use self::document::MessageDocument;
pub(crate) use self::document::StatusIndicator as MessageDocumentStatusIndicator;
pub(crate) use self::game::MessageGame;
pub(crate) use self::giveaway::MessageGiveaway;
pub(crate) use self::indicators::MessageIndicators;
pub(crate) use self::invoice::MessageInvoice;
pub(crate) use self::label::MessageLabel;
pub(crate) use self::link_preview::LinkPreview as MessageLinkPreview;
pub(crate) use self::location::MessageLocation;
pub(crate) use self::media_picture::MediaPicture;
pub(crate) use self::paid_media::MessagePaidMedia;
pub(crate) use self::photo::MessagePhoto;
pub(crate) use self::poll::MessagePoll;
pub(crate) use self::reactions::MessageReactions;
pub(crate) use self::reactions::ReactionPresentation;
pub(crate) use self::reactions::reaction_icon_widget;
pub(crate) use self::reactions::toggle_reaction;
pub(crate) use self::reply::MessageReply;
pub(crate) use self::sticker::MessageSticker;
pub(crate) use self::story::MessageStory;
pub(crate) use self::text::MessageText;
pub(crate) use self::venue::MessageVenue;
pub(crate) use self::video::MessageVideo;
pub(crate) use self::video_note::MessageVideoNote;
pub(crate) use self::view_in_chat::MessageViewInChatBar;
pub(crate) use self::voice_note::MessageVoiceNote;
use crate::config;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;
use crate::utils::swipe_reply;

/// How long the row takes to slide back after a reply swipe, in milliseconds.
const SWIPE_RETURN_DURATION: u32 = 180;

/// Where a touch is in the swipe-to-reply gesture.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum SwipeState {
    /// No touch, or one that has not moved far enough to classify.
    #[default]
    Undecided,
    /// The row follows the finger; `start_dx` is the drag offset at which
    /// the swipe was recognised.
    Tracking { start_dx: f64 },
    /// This touch is a scroll or something else.
    Rejected,
}

/// How many detached content widgets of one type wait for reuse.
const CONTENT_POOL_PER_TYPE: usize = 4;
/// How long an unused content widget may wait before the pool is emptied.
const CONTENT_POOL_TTL: std::time::Duration = std::time::Duration::from_secs(10);

thread_local! {
    /// Content widgets (`MessageText`, `MessagePhoto`, …) taken off a row that
    /// was rebound to another kind of message. A recycled row asks here before
    /// it builds a new one: scrolling a mixed chat then swaps whole subtrees
    /// instead of destroying and rebuilding ~20 widgets per content change.
    /// Emptied once nothing was added for [`CONTENT_POOL_TTL`], so an idle
    /// application holds no detached widgets (nor the messages they show).
    static CONTENT_POOL: RefCell<HashMap<glib::Type, Vec<gtk::Widget>>> = RefCell::default();
    static CONTENT_POOL_TIMER: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
    /// The row kinds already reported by `PAPER_PLANE_ROW_STATS`.
    static ROW_STATS_SEEN: RefCell<HashSet<String>> = RefCell::default();
}

/// Offers a content widget that left its row for reuse.
fn pool_content(content: gtk::Widget) {
    let stored = CONTENT_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        let spare = pool.entry(content.type_()).or_default();
        if spare.len() < CONTENT_POOL_PER_TYPE {
            spare.push(content);
            true
        } else {
            false
        }
    });
    if !stored {
        return;
    }
    CONTENT_POOL_TIMER.with(|timer| {
        if let Some(timer) = timer.take() {
            timer.remove();
        }
        let source = glib::timeout_add_local_once(CONTENT_POOL_TTL, || {
            CONTENT_POOL_TIMER.with(|timer| timer.take());
            CONTENT_POOL.with(|pool| pool.borrow_mut().clear());
        });
        timer.replace(Some(source));
    });
}

/// A waiting content widget of type `B`, if any.
fn pooled_content<B: IsA<gtk::Widget>>() -> Option<B> {
    CONTENT_POOL.with(|pool| {
        pool.borrow_mut()
            .get_mut(&B::static_type())
            .and_then(|spare| spare.pop())
            .and_downcast::<B>()
    })
}

/// Whether `PAPER_PLANE_ROW_STATS=1` asks for the widget / controller counts
/// of message rows (see `Row::log_row_stats` and docs/PERF-AUDIT.md, item 17).
/// Whether the sequence a gesture is handling comes from a touch screen.
fn is_touch_gesture(gesture: &impl IsA<gtk::Gesture>) -> bool {
    gesture
        .as_ref()
        .current_event_device()
        .or_else(|| gesture.as_ref().device())
        .is_some_and(|device| device.source() == gdk::InputSource::Touchscreen)
}

fn row_stats_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("PAPER_PLANE_ROW_STATS").is_some_and(|value| value != "0" && !value.is_empty())
    })
}

/// The name a row kind is reported under: the content widget's type and the
/// optional parts the message has, e.g. `PaplMessageText+reply+reactions`.
fn row_stats_key(content_type: &str, parts: &[(&str, bool)]) -> String {
    let mut key = content_type.to_owned();
    for (name, present) in parts {
        if *present {
            key.push('+');
            key.push_str(name);
        }
    }
    key
}

/// Counts of one row's widget tree, the row itself included.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TreeStats {
    widgets: usize,
    /// Widgets that are themselves visible (hidden optional parts are not).
    visible: usize,
    /// Event controllers, GTK's own included (a selectable label has four).
    controllers: usize,
}

fn tree_stats(widget: &gtk::Widget, stats: &mut TreeStats) {
    stats.widgets += 1;
    if widget.get_visible() {
        stats.visible += 1;
    }
    stats.controllers += widget.observe_controllers().n_items() as usize;
    let mut child = widget.first_child();
    while let Some(widget) = child {
        tree_stats(&widget, stats);
        child = widget.next_sibling();
    }
}

const AVATAR_SIZE: i32 = 32;
/// Gap between the avatar column and the card.
const SPACING: i32 = 8;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/mod.ui")]
    pub(crate) struct Row {
        /// A `model::Message` or `SponsoredMessage`
        pub(super) message: RefCell<Option<glib::Object>>,
        /// Full-width overlay: the horizontal `row_box` (avatar + bubble + selection
        /// check) is its main child, and the hover-actions pill floats over it so the
        /// quick buttons can sit in the margin on the bubble's *opposite* side (like
        /// tdesktop) instead of overlapping the bubble itself.
        pub(super) overlay: RefCell<Option<gtk::Overlay>>,
        /// The horizontal box the avatar/content/check are actually parented to.
        pub(super) row_box: RefCell<Option<gtk::Box>>,
        pub(super) content: RefCell<Option<gtk::Widget>>,
        pub(super) avatar: RefCell<Option<ui::Avatar>>,
        /// Hover-actions island (Reply + favorite reaction), aligned to the side
        /// opposite the bubble and revealed only while the pointer is over the row.
        pub(super) hover_pill: RefCell<Option<gtk::Box>>,
        pub(super) hover_reply_button: RefCell<Option<gtk::Button>>,
        pub(super) hover_reaction_button: RefCell<Option<gtk::Button>>,
        /// The trailing selection checkbox, shown (empty or checked) for every message
        /// while in multi-select mode; created when that mode is first entered.
        pub(super) selection_check: RefCell<Option<gtk::CheckButton>>,
        /// Whether the chat is in multi-select mode (as last told to this row).
        pub(super) in_selection_mode: Cell<bool>,
        /// Whether the last message menu of this row was opened by touch
        /// (press-and-hold): "Select Text" then starts with everything selected.
        pub(super) menu_from_touch: Cell<bool>,
        /// While the text of this message is selectable ("Select Text"): the
        /// window and the click gesture on it that ends it on a press elsewhere.
        pub(super) text_selection: RefCell<Option<(gtk::Widget, gtk::GestureClick)>>,
        /// The text that was selected in this message when its menu was last
        /// opened: what "Copy Text" copies then, instead of the whole text.
        pub(super) menu_selected_text: RefCell<Option<String>>,
        /// Whether what only a pointer can use — the hover-actions island and the
        /// drag source — was built: on the first hover, never on a touch screen.
        pub(super) pointer_extras: Cell<bool>,
        /// The reaction chip the current click went down on.
        pub(super) pressed_chip: RefCell<Option<reactions::ReactionChip>>,
        /// Whether the row shows a thread's anchor post, whose comments bar is
        /// pinned off; applied to whatever content widget the row gets.
        pub(super) comments_suppressed: Cell<bool>,
        /// The specific album member the currently-open context menu was invoked on,
        /// if any. Set by [`MessageBase`](super::MessageBase) before the menu rebinds and
        /// cleared for non-album rows, so the per-item delete only appears when a real
        /// cell was clicked.
        pub(super) menu_member: RefCell<Option<model::Message>>,
        /// Touch swipe-left-to-reply: the reply icon revealed at the trailing
        /// edge, the current slide of the row (zero or negative, applied in
        /// `snapshot`), the gesture state and the slide-back animation.
        pub(super) swipe_icon: RefCell<Option<gtk::Image>>,
        pub(super) swipe_offset: Cell<f64>,
        pub(super) swipe_state: Cell<SwipeState>,
        pub(super) swipe_animation: RefCell<Option<adw::TimedAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "PaplMessageRow";
        type Type = super::Row;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("message-row.reply", None, move |widget, _, _| {
                widget.reply()
            });
            klass.install_action("message-row.forward", None, move |widget, _, _| {
                widget.show_forward()
            });
            klass.install_action("message-row.select", None, move |widget, _, _| {
                widget.begin_selection()
            });
            klass.install_action("message-row.select-text", None, move |widget, _, _| {
                widget.select_text()
            });
            klass.install_action("message-row.copy", None, move |widget, _, _| {
                widget.copy_text()
            });
            klass.install_action("message-row.copy-link", None, move |widget, _, _| {
                widget.copy_link()
            });
            klass.install_action("message-row.copy-debug", None, move |widget, _, _| {
                widget.copy_debug_entry()
            });
            klass.install_action("message-row.pin", None, move |widget, _, _| {
                widget.pin_message()
            });
            klass.install_action("message-row.unpin", None, move |widget, _, _| {
                widget.unpin_message()
            });
            klass.install_action("message-row.edit", None, move |widget, _, _| widget.edit());
            klass.install_action(
                "message-row.show-sticker-pack",
                None,
                move |widget, _, _| widget.show_sticker_pack(),
            );
            klass.install_action("message-row.revoke-delete", None, move |widget, _, _| {
                widget.show_delete_dialog(true)
            });
            klass.install_action("message-row.delete", None, move |widget, _, _| {
                widget.show_delete_dialog(false)
            });
            klass.install_action("message-row.resend", None, move |widget, _, _| {
                widget.resend_message()
            });
            klass.install_action(
                "message-row.delete-album-member",
                None,
                move |widget, _, _| widget.show_delete_member_dialog(),
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Row {
        fn constructed(&self) {
            self.parent_constructed();

            self.obj().ensure_container();
            self.obj().setup_gestures();
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("message")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.set_message(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "message" => obj.message().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            // The avatar/content/check/pill all live under the full-width overlay;
            // unparenting it tears down the whole subtree.
            if let Some(overlay) = self.overlay.borrow().as_ref() {
                overlay.unparent();
            }
            if let Some(icon) = self.swipe_icon.take() {
                icon.unparent();
            }
        }
    }

    impl WidgetImpl for Row {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let offset = self.swipe_offset.get();
            if offset == 0.0 {
                self.parent_snapshot(snapshot);
                return;
            }

            // A reply swipe in progress: the message slides with the finger
            // and the reply icon stays at the edge it uncovers.
            let obj = self.obj();
            if let Some(overlay) = self.overlay.borrow().as_ref() {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(offset as f32, 0.0));
                obj.snapshot_child(overlay, snapshot);
                snapshot.restore();
            }
            if let Some(icon) = self.swipe_icon.borrow().as_ref() {
                obj.snapshot_child(icon, snapshot);
            }
        }

        fn unmap(&self) {
            // A recycled row must not come back half-slid, or with text that
            // still takes touch drags for a selection.
            self.obj().reset_swipe();
            self.obj().end_text_selection();
            self.parent_unmap();
        }

        fn state_flags_changed(&self, old_flags: &gtk::StateFlags) {
            self.parent_state_flags_changed(old_flags);
            // GTK marks every widget under the pointer (and its ancestors) as
            // hovered: following the flag costs no event controller.
            let hovered = self
                .obj()
                .state_flags()
                .contains(gtk::StateFlags::PRELIGHT);
            if hovered != old_flags.contains(gtk::StateFlags::PRELIGHT) {
                self.obj().set_hovered(hovered);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Row {
    pub(crate) fn new(message: &glib::Object) -> Self {
        let _timer = utils::stall_stats::scope("message.row.create");
        // The row's single managed child is a full-width `Overlay` (built in
        // `constructed`); a BinLayout lets it fill the row so the hover pill can
        // float over the whole width.
        let layout_manager = gtk::BinLayout::new();
        glib::Object::builder()
            .property("layout-manager", layout_manager)
            .property("message", message)
            .build()
    }

    /// The row's four event controllers. Everything a message reacts to goes
    /// through them — its sub-widgets (reply and forward headers, topic badge,
    /// avatar, reaction chips, the content's menu) carry none of their own:
    ///
    /// 1. a click in the capture phase: multi-select toggling (primary button)
    ///    and the message menu (secondary button), both before any child;
    /// 2. a primary click in the bubble phase: whatever no child claimed —
    ///    clicks on the headers, the avatar and the chips, and the double click;
    /// 3. a touch long press: the message menu;
    /// 4. a touch drag in the capture phase: swipe to reply.
    ///
    /// Hovering is read from the widget's state flags (`state_flags_changed`),
    /// and the drag source is added on the first hover (`ensure_pointer_extras`).
    fn setup_gestures(&self) {
        let capture_click = gtk::GestureClick::new();
        capture_click.set_button(0);
        capture_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        capture_click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, x, y| {
                if gesture.current_button() == gdk::BUTTON_SECONDARY {
                    obj.on_secondary_pressed(gesture, x, y);
                }
            }
        ));
        capture_click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, x, y| {
                if gesture.current_button() == gdk::BUTTON_PRIMARY {
                    obj.on_selection_click(gesture, x, y);
                }
            }
        ));
        self.add_controller(capture_click);

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, x, y| obj.on_pressed(x, y)
        ));
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, n_press, x, y| obj.on_released(gesture, n_press, x, y)
        ));
        click.connect_cancel(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _| {
                obj.release_pressed_chip();
            }
        ));
        click.connect_stopped(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.release_pressed_chip();
            }
        ));
        self.add_controller(click);

        let long_press = gtk::GestureLongPress::new();
        long_press.set_touch_only(true);
        long_press.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, x, y| obj.on_long_pressed(gesture, x, y)
        ));
        self.add_controller(long_press);

        self.setup_swipe_to_reply();
    }

    /// The content widget and `(x, y)` (row coordinates) in its coordinates, if
    /// the point is on the content: the blank space beside the card and the
    /// avatar open no menu.
    fn content_at(&self, x: f64, y: f64) -> Option<(MessageBase, f64, f64)> {
        let content = self
            .imp()
            .content
            .borrow()
            .clone()
            .and_downcast::<MessageBase>()?;
        let point = self.compute_point(&content, &graphene::Point::new(x as f32, y as f32))?;
        let (x, y) = (point.x() as f64, point.y() as f64);
        content.contains(x, y).then_some((content, x, y))
    }

    /// The reaction chip under `(x, y)` (row coordinates).
    fn chip_at(&self, x: f64, y: f64) -> Option<reactions::ReactionChip> {
        self.pick(x, y, gtk::PickFlags::DEFAULT)
            .and_then(|target| MessageReactions::chip_for(&target))
    }

    /// A secondary press: who left the reaction when it lands on a chip, the
    /// message menu (or the selection menu) anywhere else on the content.
    fn on_secondary_pressed(&self, gesture: &gtk::GestureClick, x: f64, y: f64) {
        let Some((content, content_x, content_y)) = self.content_at(x, y) else {
            return;
        };
        let selecting = self.imp().in_selection_mode.get();
        if !selecting && let Some(chip) = self.chip_at(x, y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            chip.show_reactors();
            return;
        }
        self.imp().menu_from_touch.set(false);
        if content.secondary_press(content_x, content_y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    }

    /// On touch, press-and-hold opens the message menu (which offers "Select"
    /// to start multi-selection), or the reactors of the chip it was held on.
    fn on_long_pressed(&self, gesture: &gtk::GestureLongPress, x: f64, y: f64) {
        let Some((content, content_x, content_y)) = self.content_at(x, y) else {
            return;
        };
        if let Some(chip) = self.chip_at(x, y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            chip.show_reactors();
            return;
        }
        self.imp().menu_from_touch.set(true);
        // The touch is used up: without the claim, lifting the finger would
        // still be a click on what is under it (a link would open behind
        // the menu).
        gesture.set_state(gtk::EventSequenceState::Claimed);
        content.show_message_menu(content_x as i32, content_y as i32);
    }

    /// The primary button went down: a reaction chip under it looks pressed
    /// until the click ends.
    fn on_pressed(&self, x: f64, y: f64) {
        self.release_pressed_chip();
        if let Some(chip) = self.chip_at(x, y) {
            chip.set_pressed(true);
            self.imp().pressed_chip.replace(Some(chip));
        }
    }

    fn release_pressed_chip(&self) -> Option<reactions::ReactionChip> {
        let chip = self.imp().pressed_chip.take()?;
        chip.set_pressed(false);
        Some(chip)
    }

    /// Delivers a primary click to the part of the message under it that
    /// reacts to clicks but has no gesture of its own. Returns whether there
    /// was one (the click is then used up).
    fn route_click(
        &self,
        x: f64,
        y: f64,
        pressed_chip: Option<&reactions::ReactionChip>,
    ) -> bool {
        let Some(target) = self.pick(x, y, gtk::PickFlags::DEFAULT) else {
            return false;
        };

        // A reaction chip toggles its reaction, like the button it replaced:
        // only when the click also began on it.
        if let Some(chip) = MessageReactions::chip_for(&target) {
            if pressed_chip == Some(&chip) {
                chip.activate_reaction();
            }
            return true;
        }

        // Clicking the avatar reveals the sender's profile in a popover.
        let avatar = self.imp().avatar.borrow().clone();
        if let Some(avatar) = avatar
            && (target == *avatar.upcast_ref::<gtk::Widget>() || target.is_ancestor(&avatar))
        {
            show_avatar_profile(&avatar);
            return true;
        }

        // The card's clickable headers: reply, "Forwarded from", topic badge.
        let Some(bubble) = utils::ancestor::<_, ui::MessageBubble>(&target) else {
            return false;
        };
        let mut part = Some(target);
        while let Some(widget) = part {
            if widget == *bubble.upcast_ref::<gtk::Widget>() {
                break;
            }
            if bubble.activate_part(&widget) {
                return true;
            }
            part = widget.parent();
        }
        false
    }

    // Double click toggles the default reaction (and only replies where no
    // reaction can be set); replying is the hover button, the menu, or on
    // touch a swipe to the left (`setup_swipe_to_reply`).
    fn on_released(&self, gesture: &gtk::GestureClick, n_press: i32, x: f64, y: f64) {
        let pressed_chip = self.release_pressed_chip();
        if self.route_click(x, y, pressed_chip.as_ref()) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            return;
        }
        if n_press != 2 {
            return;
        }
        // Double click sends (or takes back) the default reaction, as the
        // official clients do; without one, or where the chat does not allow
        // it, it replies as before.
        if let Some(message) = self.primary_message()
            && reactions::react_with_default(&message)
        {
            return;
        }
        if self.can_reply_to_message() {
            self.reply();
        }
    }

    fn reply(&self) {
        if let Some(message) = self.primary_message() {
            self.activate_action("chat-history.reply", Some(&message.id().to_variant()))
                .unwrap();
        }
    }

    /// Builds the full-width overlay + horizontal box that host the row's children
    /// (avatar, bubble, selection check) and the hover pill. Lazy because the `message`
    /// property is set during construction — before `constructed` runs — so the first
    /// `set_message` already needs the box to exist.
    fn ensure_container(&self) {
        let imp = self.imp();
        if imp.overlay.borrow().is_some() {
            return;
        }
        let row_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(SPACING)
            .build();
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&row_box));
        overlay.set_parent(self);
        imp.overlay.replace(Some(overlay));
        imp.row_box.replace(Some(row_box));
    }

    /// Wires the touch swipe-left-to-reply gesture (thresholds as in the
    /// Android client, see [`utils::swipe_reply`]): the row follows the finger
    /// up to 80 px, a reply icon appears at the trailing edge, and releasing
    /// past 50 px replies. Touch only: a mouse drag keeps selecting messages
    /// and dragging media.
    fn setup_swipe_to_reply(&self) {
        let drag = gtk::GestureDrag::new();
        drag.set_touch_only(true);
        // Capture phase: the swipe is recognised before the bubble's own
        // gestures (text selection, media clicks) and takes the touch from
        // them once it is claimed. Until then nothing is claimed, so vertical
        // scrolling and taps work as before.
        drag.set_propagation_phase(gtk::PropagationPhase::Capture);
        drag.connect_drag_begin(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| obj.imp().swipe_state.set(SwipeState::Undecided)
        ));
        drag.connect_drag_update(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, dx, dy| obj.on_swipe_update(gesture, dx, dy)
        ));
        drag.connect_drag_end(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| obj.on_swipe_end(true)
        ));
        drag.connect_cancel(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _| obj.on_swipe_end(false)
        ));
        self.add_controller(drag);
    }

    /// The reply icon a swipe uncovers at the trailing edge, built for the
    /// first swipe of this row.
    fn ensure_swipe_icon(&self) {
        let imp = self.imp();
        if imp.swipe_icon.borrow().is_some() {
            return;
        }
        let icon = gtk::Image::builder()
            .icon_name("mail-reply-sender-symbolic")
            .halign(gtk::Align::End)
            .valign(gtk::Align::Center)
            .can_target(false)
            // Always laid out and only faded in, so a swipe never resizes the row.
            .opacity(0.0)
            .css_classes(["swipe-reply-icon"])
            .build();
        // After the overlay, so that stays the row's first child.
        icon.set_parent(self);
        imp.swipe_icon.replace(Some(icon));
    }

    fn on_swipe_update(&self, gesture: &gtk::GestureDrag, dx: f64, dy: f64) {
        let imp = self.imp();
        match imp.swipe_state.get() {
            SwipeState::Rejected => {}
            SwipeState::Undecided => match swipe_reply::decide(dx, dy) {
                swipe_reply::Decision::Undecided => {}
                swipe_reply::Decision::NotSwipe => imp.swipe_state.set(SwipeState::Rejected),
                swipe_reply::Decision::Swipe => {
                    let in_selection = utils::ancestor::<_, ui::ChatHistory>(self)
                        .is_some_and(|history| history.is_selection_mode());
                    if in_selection || !self.can_reply_to_message() {
                        imp.swipe_state.set(SwipeState::Rejected);
                        return;
                    }
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    self.ensure_swipe_icon();
                    if let Some(animation) = imp.swipe_animation.take() {
                        animation.pause();
                    }
                    // The slide is measured from here, as in the reference.
                    imp.swipe_state.set(SwipeState::Tracking { start_dx: dx });
                }
            },
            SwipeState::Tracking { start_dx } => {
                self.set_swipe_offset(swipe_reply::offset(dx - start_dx));
            }
        }
    }

    /// The touch ended (`released`) or was taken away: reply if the row was
    /// released far enough, and slide it back.
    fn on_swipe_end(&self, released: bool) {
        let imp = self.imp();
        let state = imp.swipe_state.replace(SwipeState::Undecided);
        if !matches!(state, SwipeState::Tracking { .. }) {
            return;
        }

        let offset = imp.swipe_offset.get();
        if released && swipe_reply::triggers(offset) && self.can_reply_to_message() {
            self.reply();
        }
        if offset == 0.0 {
            return;
        }

        let target = adw::CallbackAnimationTarget::new(clone!(
            #[weak(rename_to = obj)]
            self,
            move |value| obj.set_swipe_offset(value)
        ));
        let animation = adw::TimedAnimation::builder()
            .widget(self)
            .value_from(offset)
            .value_to(0.0)
            .duration(SWIPE_RETURN_DURATION)
            .easing(adw::Easing::EaseOutCubic)
            .target(&target)
            .build();
        animation.play();
        imp.swipe_animation.replace(Some(animation));
    }

    fn set_swipe_offset(&self, offset: f64) {
        let imp = self.imp();
        if imp.swipe_offset.replace(offset) == offset {
            return;
        }
        if let Some(icon) = imp.swipe_icon.borrow().as_ref() {
            icon.set_opacity(swipe_reply::icon_progress(offset));
            // The visual stand-in for the haptic tick at the threshold.
            if swipe_reply::triggers(offset) {
                icon.add_css_class("armed");
            } else {
                icon.remove_css_class("armed");
            }
        }
        self.queue_draw();
    }

    /// Drops any slide at once (the row left the screen or was rebound).
    fn reset_swipe(&self) {
        let imp = self.imp();
        if let Some(animation) = imp.swipe_animation.take() {
            animation.pause();
        }
        imp.swipe_state.set(SwipeState::Undecided);
        self.set_swipe_offset(0.0);
    }

    /// The pointer entered or left the row (`state_flags_changed`).
    fn set_hovered(&self, hovered: bool) {
        if !hovered {
            self.set_hover_actions_revealed(false);
            return;
        }
        // GTK also marks the row a finger lands on as hovered, and keeps the
        // mark after the finger has lifted. The island is for a pointer. The
        // flag changes before the event that caused it is delivered, so what
        // the input was is only known a moment later.
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                if !ui::touch_mode::is_touch()
                    && obj.state_flags().contains(gtk::StateFlags::PRELIGHT)
                {
                    obj.ensure_pointer_extras();
                    obj.set_hover_actions_revealed(true);
                }
            }
        ));
        // Hovering never makes the text selectable: a touch also "hovers" the
        // row it lands on, and a selectable label would then take the drag
        // that must scroll the list. See `select_text`.
    }

    /// "Select Text" of the message menu: the text of this one message becomes
    /// selectable (message text, captions, quotes, code blocks, the
    /// transcription), until a press lands outside the row, the chat enters
    /// multi-select mode or the row leaves the screen. Opened by touch, the
    /// whole text starts selected, as there is no pointer to start with; the
    /// message menu opened again on the selection then offers "Quote".
    fn select_text(&self) {
        let imp = self.imp();
        if imp.in_selection_mode.get() {
            return;
        }
        let Some(content) = imp.content.borrow().clone() else {
            return;
        };
        self.end_text_selection();
        if !label::set_tree_text_selectable(&content, true, imp.menu_from_touch.get()) {
            return;
        }

        // A press anywhere else in the window ends it. The gesture lives on
        // the window only while a message is in this state.
        let Some(root) = self.root() else {
            return;
        };
        let click = gtk::GestureClick::new();
        click.set_button(0);
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, x, y| {
                let root = gesture.widget();
                // A press in a popover (the label's own Copy menu, the message
                // menu) arrives here too, with a point that means nothing in
                // the window: only presses on the window itself count.
                let same_surface = match (
                    gesture.current_event().and_then(|event| event.surface()),
                    root.as_ref().and_then(|root| root.native()).and_then(|native| native.surface()),
                ) {
                    (Some(event_surface), Some(root_surface)) => event_surface == root_surface,
                    _ => true,
                };
                if !same_surface {
                    return;
                }
                let inside = root
                    .and_then(|root| root.pick(x, y, gtk::PickFlags::DEFAULT))
                    .is_some_and(|target| target == *obj.upcast_ref::<gtk::Widget>() || target.is_ancestor(&obj));
                if !inside {
                    // Not from inside the gesture's own handler: ending
                    // removes this controller.
                    glib::idle_add_local_once(clone!(
                        #[weak]
                        obj,
                        move || obj.end_text_selection()
                    ));
                }
            }
        ));
        let root = root.upcast::<gtk::Widget>();
        root.add_controller(click.clone());
        imp.text_selection.replace(Some((root, click)));
    }

    /// Ends what `select_text` started; does nothing otherwise.
    fn end_text_selection(&self) {
        let imp = self.imp();
        let Some((root, click)) = imp.text_selection.take() else {
            return;
        };
        root.remove_controller(&click);
        if let Some(content) = imp.content.borrow().as_ref() {
            label::set_tree_text_selectable(content, false, false);
        }
    }

    /// Whether "Select Text" applies: copyable text (not protected content)
    /// shown in a label of this row, outside multi-select mode.
    fn can_select_text(&self) -> bool {
        let imp = self.imp();
        !imp.in_selection_mode.get()
            && self.can_copy_text()
            && imp
                .content
                .borrow()
                .as_ref()
                .is_some_and(label::tree_has_text)
    }

    /// Builds what only a pointer uses — the hover-actions island and the drag
    /// source — the first time one is over the row.
    fn ensure_pointer_extras(&self) {
        if self.imp().pointer_extras.replace(true) {
            return;
        }
        self.setup_hover_actions();
        self.setup_drag_source();
    }

    /// Builds the hover-actions island (Reply + the favorite reaction) as a child of
    /// the row's full-width overlay, so it sits in the margin on the side *opposite*
    /// the bubble (tdesktop-style) instead of overlapping the bubble's face. Revealed
    /// only while the pointer is over the row and never in multi-select mode.
    fn setup_hover_actions(&self) {
        let imp = self.imp();

        let reply_button = hover_icon_button("mail-reply-sender-symbolic");
        reply_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.reply()
        ));

        let reaction_button = hover_icon_button("");
        reaction_button.set_visible(false);
        reaction_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.hover_react()
        ));

        let pill = gtk::Box::builder()
            .css_classes(["hover-actions"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .visible(false)
            .build();
        pill.append(&reply_button);
        pill.append(&reaction_button);

        if let Some(overlay) = imp.overlay.borrow().as_ref() {
            overlay.add_overlay(&pill);
        }
        imp.hover_pill.replace(Some(pill));
        imp.hover_reply_button.replace(Some(reply_button));
        imp.hover_reaction_button.replace(Some(reaction_button));
    }

    /// Sets the island up for the bound message: its side, the reaction glyph
    /// and whether a reply is possible. Done when it is revealed, so binding a
    /// row costs nothing for an island nobody sees.
    fn sync_hover_actions(&self) {
        let outgoing = self
            .imp()
            .content
            .borrow()
            .as_ref()
            .is_some_and(|content| content.halign() == gtk::Align::End);
        self.update_hover_actions_side(outgoing);
        let primary = self.primary_message();
        self.update_hover_reaction(primary.as_ref());
        if let Some(button) = self.imp().hover_reply_button.borrow().as_ref() {
            button.set_visible(self.can_reply_to_message());
        }
    }

    fn set_hover_actions_revealed(&self, revealed: bool) {
        let imp = self.imp();
        // Never while selecting: the pill would fight the selection click/drag.
        let in_selection = utils::ancestor::<_, ui::ChatHistory>(self)
            .is_some_and(|history| history.is_selection_mode());
        // Sponsored messages carry no reply/reaction affordances.
        let has_message = imp
            .message
            .borrow()
            .as_ref()
            .is_some_and(|m| m.downcast_ref::<model::Message>().is_some());
        let Some(pill) = imp.hover_pill.borrow().clone() else {
            return;
        };
        let visible = revealed && !in_selection && has_message;
        if visible {
            self.sync_hover_actions();
        }
        pill.set_visible(visible);
    }

    /// Places the hover pill on the side opposite the bubble: outgoing (right-aligned)
    /// messages get it on the left, incoming on the right — matching tdesktop.
    fn update_hover_actions_side(&self, outgoing: bool) {
        if let Some(pill) = self.imp().hover_pill.borrow().as_ref() {
            pill.set_halign(if outgoing {
                gtk::Align::Start
            } else {
                gtk::Align::End
            });
        }
    }

    fn hover_react(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let Some(reaction) = chat.session_().default_reaction_type() else {
            return;
        };
        if !reactions::reaction_allowed(&chat, &reaction.0) {
            return;
        }
        reactions::toggle_reaction(&message, reaction.0);
    }

    /// Refreshes the hover reaction button's glyph for the message's session default
    /// reaction, hiding it when there is none or the chat disallows it.
    fn update_hover_reaction(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        let Some(button) = imp.hover_reaction_button.borrow().clone() else {
            return;
        };
        let default = message.and_then(|message| {
            let chat = message.chat_();
            chat.session_()
                .default_reaction_type()
                .filter(|reaction| reactions::reaction_allowed(&chat, &reaction.0))
                .map(|reaction| (reaction.0, chat.session_()))
        });
        match default {
            Some((reaction_type, session)) => {
                let icon = reactions::reaction_icon_widget(
                    reaction_type,
                    &session,
                    16,
                    reactions::ReactionPresentation::Glyph,
                );
                button.set_child(Some(&icon));
                button.set_visible(true);
            }
            None => button.set_visible(false),
        }
    }

    /// Pins this message in its chat.
    fn pin_message(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();

        let chat_history = utils::ancestor::<_, ui::ChatHistory>(self);
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::pin_chat_message(chat_id, message_id, false, false, client_id)
                    .await
            {
                log::warn!("Failed to pin a message: {e:?}");
            } else if let Some(chat_history) = chat_history {
                chat_history.refresh_pinned_messages();
            }
        });
    }

    /// Sends a message that failed to send once more (`resendMessages`). The
    /// failed message is replaced by a new pending one through the regular
    /// `updateDeleteMessages` / `updateNewMessage` pair.
    fn resend_message(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let Some(state) = failed_sending_state(&message) else {
            return;
        };
        if !state.can_retry {
            utils::show_toast(
                self,
                gettext("This message can't be sent again. Delete it and write a new one."),
            );
            return;
        }
        // Agreeing to a (changed) price needs a confirmation this client does
        // not have yet; never spend Stars silently.
        if state.required_paid_message_star_count > 0 {
            utils::show_toast(
                self,
                gettext(
                    "Sending this message again requires a payment in Stars, which is not supported yet",
                ),
            );
            return;
        }
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) =
                    tdlib::functions::resend_messages(chat_id, vec![message_id], None, 0, client_id)
                        .await
                {
                    log::warn!("Failed to resend a message: {e:?}");
                    utils::show_toast(&obj, e.message);
                }
            }
        ));
    }

    /// Unpins this message in its chat (for everyone).
    fn unpin_message(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();

        let chat_history = utils::ancestor::<_, ui::ChatHistory>(self);
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::unpin_chat_message(chat_id, message_id, client_id).await
            {
                log::warn!("Failed to unpin a message: {e:?}");
            } else if let Some(chat_history) = chat_history {
                chat_history.refresh_pinned_messages();
            }
        });
    }

    /// Copies the message's text (or media caption) to the clipboard.
    /// Notes what is selected in the text of this message ("Select Text") as
    /// its menu opens: the press on a menu entry ends the selection before
    /// the entry runs, and "Copy Text" is to copy that part.
    pub(super) fn remember_selected_text(&self) {
        let imp = self.imp();
        let selected = imp
            .content
            .borrow()
            .as_ref()
            .filter(|_| self.can_copy_text())
            .and_then(label::tree_selected_text);
        imp.menu_selected_text.replace(selected);
    }

    fn copy_text(&self) {
        if let Some(selected) = self.imp().menu_selected_text.take() {
            self.clipboard().set_text(&selected);
            return;
        }
        if let Some(message) = self.primary_message()
            && let Some(text) = copyable_text(&message.content().0)
        {
            self.clipboard().set_text(&text);
        }
    }

    fn can_copy_text(&self) -> bool {
        self.primary_message()
            // Protected content cannot be copied.
            .filter(|message| message.can_be_saved())
            .and_then(|message| copyable_text(&message.content().0))
            .is_some()
    }

    /// Copies a public/shareable link to this message (supergroups and channels).
    fn copy_link(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();
        let clipboard = self.clipboard();

        utils::spawn(async move {
            match tdlib::functions::get_message_link(
                chat_id,
                message_id,
                0,
                0,
                String::new(),
                false,
                false,
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::MessageLink::MessageLink(data)) => clipboard.set_text(&data.link),
                Err(e) => log::warn!("Failed to get a message link: {e:?}"),
            }
        });
    }

    fn can_copy_link(&self) -> bool {
        self.primary_message()
            .map(|message| matches!(message.chat_().chat_type(), model::ChatType::Supergroup(_)))
            .unwrap_or(false)
    }

    /// Development builds only: copies everything the client knows about this
    /// message — its full `get_message` result, Debug-formatted — to the
    /// clipboard. Useful for bug reports, adding support for currently
    /// unsupported message types, and writing tests.
    fn copy_debug_entry(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();
        let clipboard = self.clipboard();

        utils::spawn(async move {
            let text = match tdlib::functions::get_message(chat_id, message_id, client_id).await {
                Ok(tdlib::enums::Message::Message(td_message)) => format!("{td_message:#?}"),
                Err(e) => format!("get_message({chat_id}, {message_id}) failed: {e:?}"),
            };
            clipboard.set_text(&text);
        });
    }

    /// Opens a chat picker to forward this message to another chat.
    fn show_forward(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let Some(session) = utils::ancestor::<_, ui::Session>(self) else {
            return;
        };
        let parent = self.root().and_downcast::<gtk::Window>();

        let window = ui::ForwardWindow::new(
            parent.as_ref(),
            &session,
            message.chat_().id(),
            // Forward an album as a whole, exactly like deletion.
            match self.message().downcast_ref::<model::ChatHistoryItem>() {
                Some(item) => item.messages().iter().map(|m| m.id()).collect(),
                None => vec![message.id()],
            },
        );
        window.present();
    }

    /// Whether the given `message-row.*` context-menu action applies to this row's
    /// message. The redesigned [`ui::MessageMenu`] renders custom icon rows instead
    /// of a `GMenuModel`, so it recomputes each row's visibility from this at popup
    /// time (replacing the model's `hidden-when: "action-disabled"`). Mirrors the
    /// enable logic in [`Self::update_actions`].
    pub(crate) fn menu_action_enabled(&self, action: &str) -> bool {
        match action {
            "message-row.reply" => self.can_reply_to_message(),
            "message-row.edit" => self.can_edit_message(),
            "message-row.copy" => self.can_copy_text(),
            "message-row.select-text" => self.can_select_text(),
            "message-row.copy-link" => self.can_copy_link(),
            "message-row.copy-debug" => debug_options_enabled(),
            "message-row.show-sticker-pack" => self
                .primary_message()
                .is_some_and(|message| sticker_message_set_id(&message) != 0),
            "message-row.delete" => self
                .primary_message()
                .is_some_and(|m| m.can_be_deleted_only_for_self()),
            "message-row.revoke-delete" => self
                .primary_message()
                .is_some_and(|m| m.can_be_deleted_for_all_users()),
            // Only a message that failed to send can be sent again.
            "message-row.resend" => self
                .primary_message()
                .is_some_and(|m| failed_sending_state(&m).is_some()),
            // Per-item delete only when the menu was opened on a specific album cell.
            "message-row.delete-album-member" => self.menu_member().is_some(),
            // Only location/venue message rows install `message-row.open`.
            "message-row.open" => matches!(
                self.primary_message().map(|m| m.content().0),
                Some(
                    tdlib::enums::MessageContent::MessageLocation(_)
                        | tdlib::enums::MessageContent::MessageLiveLocation(_)
                        | tdlib::enums::MessageContent::MessageVenue(_)
                )
            ),
            // Forward and select are always offered for real messages.
            "message-row.forward" | "message-row.select" => self.primary_message().is_some(),
            // Pin and Unpin are mutually exclusive, following the message's
            // live state — and only where the chat rights allow pinning.
            "message-row.pin" => self
                .primary_message()
                .is_some_and(|message| !message.is_pinned() && can_pin_in_chat(&message.chat_())),
            "message-row.unpin" => self
                .primary_message()
                .is_some_and(|message| message.is_pinned() && can_pin_in_chat(&message.chat_())),
            _ => true,
        }
    }

    fn edit(&self) {
        if let Some(message) = self.primary_message() {
            self.activate_action("chat-history.edit", Some(&message.id().to_variant()))
                .unwrap();
        }
    }

    fn show_delete_dialog(&self, revoke: bool) {
        // Admins deleting someone else's message in a group or forum get the
        // tdesktop option dialog (report spam, delete all, restrict/block).
        if revoke
            && let Some(primary) = self.primary_message()
            && !primary.is_outgoing()
            && primary.can_be_deleted_for_all_users()
            && primary.sender().as_user().is_some()
            && matches!(
                primary.chat_().chat_type(),
                model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
            )
        {
            let ids: Vec<i64> = match self.message().downcast_ref::<model::ChatHistoryItem>() {
                Some(item) => item.messages().iter().map(|m| m.id()).collect(),
                None => vec![primary.id()],
            };
            super::message_delete_dialog::show(self, &primary, ids);
            return;
        }

        let message = if revoke {
            gettext("Do you want to delete this message for <b>everyone</b>?")
        } else {
            gettext("Do you want to delete this message?")
        };

        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Confirm Message Deletion"),
            &message,
            ("no", &gettext("_No")),
            ("yes", &gettext("_Yes")),
        );
        dialog.set_body_use_markup(true);

        dialog.choose(
            Some(self),
            gio::Cancellable::NONE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |response| {
                    if response != "yes" {
                        return;
                    }
                    // An album is deleted as a whole: every member goes with it.
                    let ids: Vec<i64> = match obj.message().downcast_ref::<model::ChatHistoryItem>()
                    {
                        Some(item) => item.messages().iter().map(|m| m.id()).collect(),
                        None => match obj.primary_message() {
                            Some(message) => vec![message.id()],
                            None => return,
                        },
                    };
                    let Some(primary) = obj.primary_message() else {
                        return;
                    };
                    let chat = primary.chat_();
                    let chat_id = chat.id();
                    let client_id = chat.session_().client_().id();
                    utils::spawn(async move {
                        if let Err(e) =
                            tdlib::functions::delete_messages(chat_id, ids, revoke, client_id).await
                        {
                            log::warn!("Error deleting a message (revoke = {revoke}): {e:?}");
                        }
                    });
                }
            ),
        );
    }

    pub(crate) fn message(&self) -> glib::Object {
        self.imp().message.borrow().clone().unwrap()
    }

    /// The message this row acts on: plain messages themselves, albums through
    /// their primary (first, caption-carrying) member.
    fn primary_message(&self) -> Option<model::Message> {
        resolve_primary_message(&self.message())
    }

    /// The album member the currently-open context menu was invoked on, if any.
    pub(crate) fn menu_member(&self) -> Option<model::Message> {
        self.imp().menu_member.borrow().clone()
    }

    /// Records the album member under the right-click point and syncs the
    /// per-item delete action's enabled state. Called before every menu rebind,
    /// with `None` for non-album rows and clicks that miss every cell.
    pub(crate) fn set_menu_member(&self, member: Option<model::Message>) {
        let enabled = member.is_some();
        *self.imp().menu_member.borrow_mut() = member;
        self.action_set_enabled("message-row.delete-album-member", enabled);
    }

    /// Confirms and deletes only the album member the menu was opened on,
    /// leaving the rest of the album (which the model re-groups on removal).
    fn show_delete_member_dialog(&self) {
        let Some(member) = self.menu_member() else {
            return;
        };

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Confirm Message Deletion"))
            .body(gettext("Do you want to delete this item from the album?"))
            .build();
        dialog.add_response("cancel", &gettext("_Cancel"));
        dialog.add_response("self", &gettext("Delete for Me"));
        dialog.set_response_appearance("self", adw::ResponseAppearance::Destructive);
        // "For everyone" only makes sense for our own messages.
        if member.can_be_deleted_for_all_users() {
            dialog.add_response("everyone", &gettext("Delete for Everyone"));
            dialog.set_response_appearance("everyone", adw::ResponseAppearance::Destructive);
        }
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");

        dialog.choose(Some(self), gio::Cancellable::NONE, move |response| {
            let revoke = response == "everyone";
            if response != "self" && response != "everyone" {
                return;
            }
            let chat = member.chat_();
            let chat_id = chat.id();
            let client_id = chat.session_().client_().id();
            let message_id = member.id();
            utils::spawn(async move {
                if let Err(e) =
                    tdlib::functions::delete_messages(chat_id, vec![message_id], revoke, client_id)
                        .await
                {
                    log::warn!("Error deleting an album item (revoke = {revoke}): {e:?}");
                }
            });
        });
    }

    /// A primary click seen in the capture phase: once in selection mode it
    /// toggles this message. The selection *drag* lives on the stable list widget (see
    /// `ChatHistory`), not here, so scrolling can't recycle it out from under the drag.
    fn on_selection_click(&self, gesture: &gtk::GestureClick, x: f64, y: f64) {
        let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self) else {
            return;
        };
        let Some(message) = self.primary_message() else {
            return;
        };
        let shift = gesture
            .current_event_state()
            .contains(gdk::ModifierType::SHIFT_MASK);

        if chat_history.is_selection_mode() {
            // Blank space beside the bubble is inert; only a click that actually
            // lands on the bubble (or the trailing checkbox) affects selection.
            if !self.click_hits_message(x, y) {
                return;
            }
            // Shift-click extends the range from the anchor; a plain click toggles
            // this message (so clicking a checked message — or its checkbox —
            // deselects it). The selection actions live on the right-click menu.
            if shift {
                chat_history.extend_selection_to(message.id());
            } else {
                chat_history.toggle_message_selection(message.id());
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
        } else if shift {
            // Shift-click on a message enters selection mode with it selected.
            chat_history.select_message(message.id());
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    }

    fn setup_drag_source(&self) {
        // Drag messages out of the list. In selection mode (starting on an already-
        // selected message) the whole selection is dragged: an in-app drop on a sidebar
        // chat row forwards it, an external drop exports a .txt transcript plus any
        // downloaded media files. Outside selection mode, a drag starting on a message's
        // downloaded media picture drags that media: an in-app chat drop re-sends it
        // (copy, no forward header), an external drop saves the file. The list's
        // sweep-select stands down for exactly these cases (see `ChatHistory`), so this
        // never competes with drag-to-select.
        let drag_source = gtk::DragSource::new();
        drag_source.set_actions(gdk::DragAction::COPY);
        // Mouse only: a finger on a message scrolls the list (or swipes to
        // reply), it never starts a drag-and-drop.
        drag_source.connect_begin(|gesture, _| {
            if is_touch_gesture(gesture) {
                gesture.set_state(gtk::EventSequenceState::Denied);
            }
        });
        drag_source.connect_prepare(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            None,
            move |gesture, x, y| {
                if is_touch_gesture(gesture) {
                    return None;
                }
                let chat_history = utils::ancestor::<_, ui::ChatHistory>(&obj)?;
                let message = obj.message().downcast::<model::Message>().ok()?;

                if chat_history.is_selection_mode() {
                    if !chat_history.is_message_selected(message.id()) {
                        return None;
                    }
                    let payload = chat_history.message_drag_payload()?;
                    let mut providers = vec![gdk::ContentProvider::for_value(&payload.to_value())];
                    let files = chat_history.selected_export_files();
                    if !files.is_empty() {
                        let file_list = gdk::FileList::from_array(&files);
                        providers.push(gdk::ContentProvider::for_value(&file_list.to_value()));
                    }
                    return Some(gdk::ContentProvider::new_union(&providers));
                }

                // Single-media drag: only when the press landed on the media picture.
                let media = obj
                    .imp()
                    .content
                    .borrow()
                    .clone()
                    .and_then(|content| utils::descendant::<_, ui::MediaPicture>(&content))?;
                let bounds = media.compute_bounds(&obj)?;
                if !bounds.contains_point(&graphene::Point::new(x as f32, y as f32)) {
                    return None;
                }
                let path = utils::message_media_local_path(&message.content().0)?;
                let history = glib::WeakRef::new();
                history.set(Some(&chat_history));
                let payload = ui::MessageDragPayload {
                    from_chat_id: message.chat_().id(),
                    message_ids: vec![message.id()],
                    send_copy: true,
                    history,
                };
                let file_list = gdk::FileList::from_array(&[gio::File::for_path(path)]);
                Some(gdk::ContentProvider::new_union(&[
                    gdk::ContentProvider::for_value(&payload.to_value()),
                    gdk::ContentProvider::for_value(&file_list.to_value()),
                ]))
            }
        ));
        drag_source.connect_drag_begin(clone!(
            #[weak(rename_to = obj)]
            self,
            move |source, _| {
                source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&obj))), 0, 0);
            }
        ));
        self.add_controller(drag_source);
    }

    /// The trailing selection checkbox: a passive indicator (clicks fall through to
    /// the row's gesture). Built when multi-select mode is first entered; kept at
    /// the end, after the content, by `set_message`.
    fn ensure_selection_check(&self) -> gtk::CheckButton {
        let imp = self.imp();
        if let Some(check) = imp.selection_check.borrow().clone() {
            return check;
        }
        let check = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .can_target(false)
            .can_focus(false)
            .visible(false)
            .css_classes(["selection-check"])
            .build();
        self.ensure_container();
        check.insert_before(imp.row_box.borrow().as_ref().unwrap(), gtk::Widget::NONE);
        imp.selection_check.replace(Some(check.clone()));
        check
    }

    /// Whether a click at `(x, y)` (in this row's coordinates) landed on the message
    /// bubble or the trailing selection checkbox, as opposed to the blank space that
    /// flanks the bubble (which must not affect selection).
    fn click_hits_message(&self, x: f64, y: f64) -> bool {
        let point = graphene::Point::new(x as f32, y as f32);
        let imp = self.imp();
        [
            imp.content.borrow().clone(),
            imp.selection_check
                .borrow()
                .clone()
                .map(|check| check.upcast::<gtk::Widget>()),
        ]
        .into_iter()
        .flatten()
        .any(|widget| {
            widget
                .compute_bounds(self)
                .is_some_and(|bounds| bounds.contains_point(&point))
        })
    }

    /// Pops a menu with the selection actions at the click point — a right-click while in
    /// multi-select mode offers what the selection bar does, right at hand.
    pub(crate) fn show_selection_menu(&self, x: f64, y: f64) {
        let menu = gio::Menu::new();
        menu.append(
            Some(&gettext("Forward")),
            Some("chat-history.selection-forward"),
        );
        menu.append(
            Some(&gettext("Copy Text")),
            Some("chat-history.selection-copy"),
        );
        menu.append(
            Some(&gettext("Delete")),
            Some("chat-history.selection-delete"),
        );
        menu.append(
            Some(&gettext("Clear Selection")),
            Some("chat-history.selection-clear"),
        );

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(self);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|popover| {
            // Unparent once the close is fully processed, not from within the signal.
            glib::idle_add_local_once(clone!(
                #[weak]
                popover,
                move || popover.unparent()
            ));
        });
        popover.popup();
    }

    /// Reflects multi-select state on this row: shows the trailing checkbox while in
    /// selection mode and marks it checked when this message is selected.
    pub(crate) fn set_selection_state(&self, in_selection_mode: bool, selected: bool) {
        let imp = self.imp();
        let was_selecting = imp.in_selection_mode.replace(in_selection_mode);
        // Outside multi-select mode (nearly always) a row has no checkbox at all.
        if in_selection_mode {
            let check = self.ensure_selection_check();
            check.set_visible(true);
            check.set_active(selected);
        } else if let Some(check) = imp.selection_check.borrow().as_ref() {
            check.set_visible(false);
            check.set_active(false);
        }
        // In multi-select mode a click must toggle the message, so a text
        // selection started with "Select Text" ends.
        if in_selection_mode && !was_selecting {
            self.end_text_selection();
        }
    }

    /// Pins the comments bar of this row's message off (the thread's anchor
    /// post) or lets it show again. Kept on the row and applied to whatever
    /// content widget it gets: content widgets move between rows.
    pub(crate) fn set_comments_suppressed(&self, suppressed: bool) {
        self.imp().comments_suppressed.set(suppressed);
        self.apply_comments_suppressed();
    }

    fn apply_comments_suppressed(&self) {
        let imp = self.imp();
        let bubble = imp
            .content
            .borrow()
            .as_ref()
            .and_then(utils::descendant::<_, ui::MessageBubble>);
        if let Some(bubble) = bubble {
            bubble.set_comments_suppressed(imp.comments_suppressed.get());
        }
    }

    /// With `PAPER_PLANE_ROW_STATS=1`: prints, once per kind of row, how many
    /// widgets and event controllers the row's tree has right after a bind.
    /// What only shows later (the hover island, the selection checkbox, the
    /// swipe icon) is not in it — that is the point of building those lazily.
    fn log_row_stats(&self) {
        let imp = self.imp();
        let Some(content) = imp.content.borrow().clone() else {
            return;
        };
        let message = self.primary_message();
        let has = |test: &dyn Fn(&model::Message) -> bool| message.as_ref().is_some_and(test);
        let key = row_stats_key(
            content.type_().name(),
            &[
                ("avatar", imp.avatar.borrow().is_some()),
                ("reply", has(&|m| m.reply_to().is_some())),
                ("forward", has(&|m| m.forward_info().is_some())),
                (
                    "reactions",
                    has(&|m| m.interaction_info().reactions().n_items() > 0),
                ),
                ("keyboard", has(&|m| m.reply_markup().is_some())),
                ("outgoing", has(&|m| m.is_outgoing())),
            ],
        );
        if !ROW_STATS_SEEN.with(|seen| seen.borrow_mut().insert(key.clone())) {
            return;
        }
        let mut stats = TreeStats::default();
        tree_stats(self.upcast_ref(), &mut stats);
        eprintln!(
            "row-stats: {key}: widgets={} visible={} controllers={}",
            stats.widgets, stats.visible, stats.controllers
        );
    }

    /// Applies message-combining visuals for a run of consecutive same-sender messages:
    /// the avatar is kept only on the last (bottom) message and the sender name only on
    /// the first (top) one; the first message of a run sits 8px below the previous run.
    pub(crate) fn apply_grouping(&self, is_group_start: bool, is_group_end: bool) {
        // The avatar (valign: End) belongs on the last message of the run; other rows
        // keep it allocated but transparent so their bubbles stay aligned under it.
        if let Some(avatar) = self.imp().avatar.borrow().as_ref() {
            avatar.set_opacity(if is_group_end { 1.0 } else { 0.0 });
            avatar.set_can_target(is_group_end);
        }

        // The first message of a run (and standalone messages) gets extra top spacing to
        // separate groups; messages continuing a run sit tight beneath the previous one.
        if is_group_start {
            self.add_css_class("group-start");
        } else {
            self.remove_css_class("group-start");
        }

        if let Some(content) = self.imp().content.borrow().as_ref()
            && let Some(bubble) = utils::descendant::<_, ui::MessageBubble>(content)
        {
            if !is_group_start {
                bubble.hide_sender();
            }
            // The topic badge follows the sender line: heads only, and only
            // outside a single-topic window (where every row shares the topic).
            let in_topic_window = utils::ancestor::<_, ui::ChatHistory>(self)
                .and_then(|chat_history| chat_history.history_model())
                .is_some_and(|model| {
                    matches!(model.source(), model::HistorySource::ForumTopic { .. })
                });
            bubble.update_topic_chip(is_group_start && !in_topic_window);
        }
    }

    pub(crate) fn set_message(&self, message: glib::Object) {
        let _timer = utils::stall_stats::scope("message.row.bind");
        let imp = self.imp();

        // The `message` property is set before `constructed`, so make sure the
        // container the content attaches to exists before touching it.
        self.ensure_container();

        if imp.message.borrow().as_ref() == Some(&message) {
            return;
        }
        self.reset_swipe();
        self.end_text_selection();

        if let Some(message) = resolve_primary_message(&message) {
            let show_avatar = if message.is_outgoing() {
                false
            } else if message.chat_().is_own_chat() {
                message.forward_info().is_some()
            } else if message.attributed_forward_origin().is_some() {
                // The Replies chat (and any private chat) collects forwards
                // from other people: tdesktop anchors each one with the
                // original sender's avatar, which is the only identity cue
                // when every message technically comes from the peer. Forwards
                // of the peer's own message stay avatar-less.
                true
            } else {
                match message.chat_().chat_type() {
                    model::ChatType::BasicGroup(_) => true,
                    model::ChatType::Supergroup(supergroup) => !supergroup.is_channel(),
                    _ => false,
                }
            };

            if show_avatar {
                let avatar = {
                    let mut avatar_borrow = imp.avatar.borrow_mut();
                    if let Some(avatar) = avatar_borrow.clone() {
                        avatar
                    } else {
                        let avatar = ui::Avatar::new();
                        avatar.set_size(AVATAR_SIZE);
                        avatar.set_valign(gtk::Align::End);
                        avatar.add_css_class("message-avatar");

                        // Clicking the avatar reveals the sender's profile in a
                        // popover (`route_click`).
                        avatar.set_cursor_from_name(Some("pointer"));

                        // Insert at the beginning
                        avatar.insert_after(
                            imp.row_box.borrow().as_ref().unwrap(),
                            gtk::Widget::NONE,
                        );

                        *avatar_borrow = Some(avatar.clone());
                        avatar
                    }
                };

                // In Saved Messages and private chats (the Replies chat above
                // all) the bubble is attributed to whoever the message was
                // forwarded from, not to the technical sender; `show_avatar`
                // above guarantees attribution data exists on this path.
                if let Some(origin) = message.attributed_forward_origin() {
                    match origin {
                        model::MessageForwardOrigin::User(user) => {
                            avatar.set_custom_text(None);
                            avatar.set_item(Some(user.upcast()));
                        }
                        model::MessageForwardOrigin::Chat { chat, .. }
                        | model::MessageForwardOrigin::Channel { chat, .. } => {
                            avatar.set_custom_text(None);
                            avatar.set_item(Some(chat.upcast()));
                        }
                        model::MessageForwardOrigin::HiddenUser { sender_name }
                        | model::MessageForwardOrigin::MessageImport { sender_name } => {
                            avatar.set_item(None);
                            avatar.set_custom_text(Some(&sender_name));
                        }
                    }
                } else {
                    let avatar_item = match message.sender() {
                        model::MessageSender::User(user) => user.upcast(),
                        model::MessageSender::Chat(chat) => chat.upcast(),
                    };
                    avatar.set_custom_text(None);
                    avatar.set_item(Some(avatar_item));
                }
            } else {
                if let Some(avatar) = imp.avatar.borrow().as_ref() {
                    avatar.unparent();
                }
                imp.avatar.replace(None);
            }
        }

        // Publish the message before building content: `update_content` reads it back
        // (via `primary_message`/`can_reply_to_message`) to configure the hover pill.
        imp.message.replace(Some(message.clone()));

        self.update_content(message);

        // Keep the selection checkbox at the trailing edge, after the content.
        if let Some(check) = imp.selection_check.borrow().as_ref() {
            check.insert_before(imp.row_box.borrow().as_ref().unwrap(), gtk::Widget::NONE);
        }
        self.apply_comments_suppressed();

        // TODO: Update actions when needed (e.g. chat permissions change)
        self.update_actions();

        self.notify("message");

        if row_stats_enabled() {
            self.log_row_stats();
        }
    }

    /// Enters multi-select mode with this message selected (from the message menu).
    fn begin_selection(&self) {
        if let Some(message) = self.primary_message()
            && let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self)
        {
            chat_history.select_message(message.id());
        }
    }

    fn show_sticker_pack(&self) {
        let Some(message) = self.primary_message() else {
            return;
        };
        let set_id = sticker_message_set_id(&message);
        if set_id == 0 {
            return;
        }
        if let Some(session) = utils::ancestor::<_, ui::Session>(self) {
            session.show_sticker_pack(set_id);
        }
    }

    fn can_reply_to_message(&self) -> bool {
        let Some(message) = self.primary_message() else {
            return false;
        };
        if can_send_messages_in_chat(&message.chat_()) {
            return true;
        }
        // Commenting through a thread works without joining the discussion
        // group, exactly like the composer's entry in that mode.
        utils::ancestor::<_, ui::ChatHistory>(self).is_some_and(|history| history.is_thread_mode())
    }

    fn can_edit_message(&self) -> bool {
        if let Some(message) = self.primary_message() {
            use tdlib::enums::MessageContent::*;

            // Text messages edit their text; captioned media edit their caption.
            let content = message.content();
            let is_editable = matches!(content.0, MessageText(_))
                || super::captioned_media_caption(&content.0).is_some();

            is_editable && message.can_be_edited() && can_send_messages_in_chat(&message.chat_())
        } else {
            false
        }
    }

    /// Recomputes the action states for the context menu: property fetches
    /// resolve asynchronously after the row was bound.
    pub(crate) fn refresh_actions_for_menu(&self) {
        self.update_actions();
    }

    fn update_actions(&self) {
        self.action_set_enabled("message-row.reply", self.can_reply_to_message());
        self.action_set_enabled("message-row.edit", self.can_edit_message());
        self.action_set_enabled("message-row.copy", self.can_copy_text());
        self.action_set_enabled("message-row.select-text", self.can_select_text());
        self.action_set_enabled("message-row.copy-link", self.can_copy_link());
        // The debug-entry action is gated behind the Debug Options preference (and
        // always available in development builds).
        self.action_set_enabled("message-row.copy-debug", debug_options_enabled());
        self.action_set_enabled(
            "message-row.show-sticker-pack",
            self.primary_message()
                .is_some_and(|message| sticker_message_set_id(&message) != 0),
        );

        self.action_set_enabled(
            "message-row.resend",
            self.primary_message()
                .is_some_and(|message| failed_sending_state(&message).is_some()),
        );

        if let Some(message) = self.primary_message() {
            self.action_set_enabled("message-row.delete", message.can_be_deleted_only_for_self());
            self.action_set_enabled(
                "message-row.revoke-delete",
                message.can_be_deleted_for_all_users(),
            );
            // Pin and Unpin are mutually exclusive, following the message's
            // live state — and only offered where the rights allow it.
            let can_pin = can_pin_in_chat(&message.chat_());
            self.action_set_enabled("message-row.pin", can_pin && !message.is_pinned());
            self.action_set_enabled("message-row.unpin", can_pin && message.is_pinned());
        } else {
            self.action_set_enabled("message-row.delete", false);
            self.action_set_enabled("message-row.revoke-delete", false);
            self.action_set_enabled("message-row.pin", false);
            self.action_set_enabled("message-row.unpin", false);
        }
    }

    fn update_content(&self, message: glib::Object) {
        use tdlib::enums::MessageContent::*;

        let is_outgoing = if let Some(item) = message.downcast_ref::<model::ChatHistoryItem>() {
            // An album item renders as one grid bubble holding all its members.
            self.update_specific_content::<model::ChatHistoryItem, ui::MessageAlbum>(item);
            match item.message() {
                Some(primary) => match primary.chat_().chat_type() {
                    // Do not mark channel messages as outgoing
                    model::ChatType::Supergroup(data) if data.is_channel() => false,
                    _ => primary.is_outgoing(),
                },
                None => false,
            }
        } else if let Some(message_) = message.downcast_ref::<model::Message>() {
            // Do not mark channel messages as outgoing
            let is_outgoing = match message_.chat_().chat_type() {
                model::ChatType::Supergroup(data) if data.is_channel() => false,
                _ => message_.is_outgoing(),
            };

            match message_.content().0 {
                // Videos are display-only until clicked (issue #410): the full
                // file is downloaded on demand, not eagerly, so opening a chat
                // full of videos no longer floods the download queue.
                MessageAnimation(_) | MessageVideo(_) => {
                    self.update_specific_content::<_, ui::MessageVideo>(message_);
                }
                MessageAnimatedEmoji(data)
                    if data
                        .animated_emoji
                        .sticker
                        .clone()
                        .map(|s| {
                            matches!(
                                s.format,
                                tdlib::enums::StickerFormat::Webp
                                    | tdlib::enums::StickerFormat::Tgs
                                    | tdlib::enums::StickerFormat::Webm
                            )
                        })
                        .unwrap_or_default() =>
                {
                    self.update_specific_content::<_, ui::MessageSticker>(message_);
                }
                MessageLocation(_) | MessageLiveLocation(_) => {
                    self.update_specific_content::<_, ui::MessageLocation>(message_);
                }
                MessagePhoto(_) => {
                    self.update_specific_content::<_, ui::MessagePhoto>(message_);
                }
                MessagePoll(_) => {
                    self.update_specific_content::<_, ui::MessagePoll>(message_);
                }
                MessageSticker(data)
                    if matches!(
                        data.sticker.format,
                        tdlib::enums::StickerFormat::Webp
                            | tdlib::enums::StickerFormat::Tgs
                            | tdlib::enums::StickerFormat::Webm
                    ) =>
                {
                    self.update_specific_content::<_, ui::MessageSticker>(message_);
                }
                MessageDocument(_) => {
                    self.update_specific_content::<_, ui::MessageDocument>(message_);
                }
                MessageVoiceNote(_) => {
                    self.update_specific_content::<_, ui::MessageVoiceNote>(message_);
                }
                MessageAudio(_) => {
                    self.update_specific_content::<_, ui::MessageAudio>(message_);
                }
                MessageVideoNote(_) => {
                    self.update_specific_content::<_, ui::MessageVideoNote>(message_);
                }
                MessageVenue(_) => {
                    self.update_specific_content::<_, ui::MessageVenue>(message_);
                }
                MessageContact(_) => {
                    self.update_specific_content::<_, ui::MessageContact>(message_);
                }
                // Dice, and an animated emoji TDLib has no sticker for (the
                // guarded arm above took the ones it has).
                MessageDice(_) | MessageStakeDice(_) | MessageAnimatedEmoji(_) => {
                    self.update_specific_content::<_, ui::MessageDice>(message_);
                }
                MessageGame(_) => {
                    self.update_specific_content::<_, ui::MessageGame>(message_);
                }
                MessageInvoice(_) => {
                    self.update_specific_content::<_, ui::MessageInvoice>(message_);
                }
                MessagePaidMedia(_) => {
                    self.update_specific_content::<_, ui::MessagePaidMedia>(message_);
                }
                MessageStory(_) => {
                    self.update_specific_content::<_, ui::MessageStory>(message_);
                }
                MessageGiveaway(_) | MessageGiveawayWinners(_) => {
                    self.update_specific_content::<_, ui::MessageGiveaway>(message_);
                }
                MessageChecklist(_) => {
                    self.update_specific_content::<_, ui::MessageChecklist>(message_);
                }
                // Text, and what TDLib could not decode (`MessageText` shows
                // the "not supported" notice for `MessageUnsupported` only).
                // The sticker arm is the fallback of the guarded one above.
                MessageText(_) | MessageRichMessage(_) | MessageSticker(_) | MessageUnsupported => {
                    self.update_specific_content::<_, ui::MessageText>(&message);
                }
                // Service content is an event row in the history (see
                // `chat_history_row::is_service_content`); it only reaches a
                // bubble where a row is forced (a thread anchor), and then
                // `MessageText` shows its service line.
                MessageExpiredPhoto
                | MessageExpiredVideo
                | MessageExpiredVideoNote
                | MessageExpiredVoiceNote
                | MessageCall(_)
                | MessageGroupCall(_)
                | MessageVideoChatScheduled(_)
                | MessageVideoChatStarted(_)
                | MessageVideoChatEnded(_)
                | MessageInviteVideoChatParticipants(_)
                | MessagePollOptionAdded(_)
                | MessagePollOptionDeleted(_)
                | MessageBasicGroupChatCreate(_)
                | MessageSupergroupChatCreate(_)
                | MessageChatChangeTitle(_)
                | MessageChatChangePhoto(_)
                | MessageChatDeletePhoto
                | MessageChatOwnerLeft(_)
                | MessageChatOwnerChanged(_)
                | MessageChatHasProtectedContentToggled(_)
                | MessageChatHasProtectedContentDisableRequested(_)
                | MessageChatAddMembers(_)
                | MessageChatJoinByLink
                | MessageChatJoinByRequest
                | MessageChatDeleteMember(_)
                | MessageChatAddedToCommunity(_)
                | MessageChatRemovedFromCommunity
                | MessageChatUpgradeTo(_)
                | MessageChatUpgradeFrom(_)
                | MessagePinMessage(_)
                | MessageScreenshotTaken
                | MessageChatSetBackground(_)
                | MessageChatSetTheme(_)
                | MessageChatSetMessageAutoDeleteTime(_)
                | MessageChatBoost(_)
                | MessageForumTopicCreated(_)
                | MessageForumTopicEdited(_)
                | MessageForumTopicIsClosedToggled(_)
                | MessageForumTopicIsHiddenToggled(_)
                | MessageSuggestProfilePhoto(_)
                | MessageSuggestBirthdate(_)
                | MessageCustomServiceAction(_)
                | MessageGameScore(_)
                | MessageManagedBotCreated(_)
                | MessagePaymentSuccessful(_)
                | MessagePaymentSuccessfulBot(_)
                | MessagePaymentRefunded(_)
                | MessageGiftedPremium(_)
                | MessagePremiumGiftCode(_)
                | MessageGiveawayCreated(_)
                | MessageGiveawayCompleted(_)
                | MessageGiftedStars(_)
                | MessageGiftedTon(_)
                | MessageGiveawayPrizeStars(_)
                | MessageGift(_)
                | MessageUpgradedGift(_)
                | MessageRefundedUpgradedGift(_)
                | MessageUpgradedGiftPurchaseOffer(_)
                | MessageUpgradedGiftPurchaseOfferRejected(_)
                | MessagePaidMessagesRefunded(_)
                | MessagePaidMessagePriceChanged(_)
                | MessageDirectMessagePriceChanged(_)
                | MessageChecklistTasksDone(_)
                | MessageChecklistTasksAdded(_)
                | MessageSuggestedPostApprovalFailed(_)
                | MessageSuggestedPostApproved(_)
                | MessageSuggestedPostDeclined(_)
                | MessageSuggestedPostPaid(_)
                | MessageSuggestedPostRefunded(_)
                | MessageContactRegistered
                | MessageUsersShared(_)
                | MessageChatShared(_)
                | MessageBotWriteAccessAllowed(_)
                | MessageWebAppDataSent(_)
                | MessagePassportDataSent(_)
                | MessageProximityAlertTriggered(_) => {
                    self.update_specific_content::<_, ui::MessageText>(&message);
                }
            }

            is_outgoing
        } else {
            self.update_specific_content::<_, ui::MessageText>(&message);
            false
        };

        let content_ref = self.imp().content.borrow();
        let content = content_ref.as_ref().unwrap();

        if is_outgoing {
            content.set_halign(gtk::Align::End);
        } else {
            content.set_halign(gtk::Align::Start);
        }

        drop(content_ref);

        // Hover-actions island: set up when it is revealed (`sync_hover_actions`).
        // Only a row rebound under a resting pointer shows it right now.
        let pill_visible = self
            .imp()
            .hover_pill
            .borrow()
            .as_ref()
            .is_some_and(|pill| pill.get_visible());
        if pill_visible {
            self.sync_hover_actions();
        }
    }

    /// The type of the content widget, for the cost log.
    pub(crate) fn content_type(&self) -> Option<glib::Type> {
        self.imp().content.borrow().as_ref().map(|content| content.type_())
    }

    fn update_specific_content<M, B>(&self, message: &M)
    where
        B: MessageBaseExt<Message = M>,
    {
        let _timer = utils::stall_stats::scope_variant("message.content", &B::static_type());
        let imp = self.imp();
        let current = imp.content.borrow().clone();
        if let Some(content) = current.as_ref().and_then(|c| c.downcast_ref::<B>()) {
            content.set_message(message);
            return;
        }

        // Another kind of content: the old widget waits in the pool for a row
        // that needs its kind, and this row takes a waiting one if there is.
        if let Some(old_content) = current {
            old_content.unparent();
            pool_content(old_content);
        }

        let content = match pooled_content::<B>() {
            Some(content) => {
                content.set_message(message);
                content
            }
            None => {
                let content = B::new(message);
                content.set_hexpand(true);
                content.set_valign(gtk::Align::Start);
                content
            }
        };

        // A widget from the pool may come from a row whose text was being
        // selected.
        label::set_tree_text_selectable(content.upcast_ref(), false, false);

        // Insert at the end
        content.insert_before(imp.row_box.borrow().as_ref().unwrap(), gtk::Widget::NONE);

        imp.content.replace(Some(content.upcast()));
    }
}

/// The failure details of a message TDLib could not send
/// (`messageSendingStateFailed`), `None` for sent and still pending messages.
fn failed_sending_state(
    message: &model::Message,
) -> Option<tdlib::types::MessageSendingStateFailed> {
    match message.sending_state()?.0 {
        tdlib::enums::MessageSendingState::Failed(state) => Some(state),
        tdlib::enums::MessageSendingState::Pending(_) => None,
    }
}

/// A small flat, circular icon button for the hover-actions island.
fn hover_icon_button(icon_name: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .css_classes(["flat", "circular", "hover-action-button"])
        .valign(gtk::Align::Center)
        .build();
    if !icon_name.is_empty() {
        button.set_icon_name(icon_name);
    }
    button
}

/// Shows a small popover with the sender's profile (avatar, name, username/status,
/// phone) anchored to the clicked message avatar, plus a shortcut to open the chat.
/// Non-user avatars (e.g. forwarded channels) are left alone.
fn show_avatar_profile(avatar: &ui::Avatar) {
    let Some(item) = avatar.item() else {
        return;
    };
    let Some(user) = item.downcast_ref::<model::User>() else {
        return;
    };

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .width_request(220)
        .build();

    let big_avatar = ui::Avatar::new();
    big_avatar.set_size(96);
    big_avatar.set_halign(gtk::Align::Center);
    big_avatar.set_item(Some(item.clone()));
    content.append(&big_avatar);

    content.append(&profile_label(
        &strings::user_display_name(user, true),
        "title-4",
    ));

    let username = user.username();
    if !username.is_empty() {
        content.append(&profile_label(&format!("@{username}"), "dim-label"));
    } else {
        content.append(&profile_label(
            &strings::user_status(&user.status().0),
            "dim-label",
        ));
    }
    let phone = user.phone_number();
    if !phone.is_empty() {
        content.append(&profile_label(&format!("+{phone}"), "dim-label"));
    }

    let popover = gtk::Popover::builder().child(&content).build();
    popover.connect_closed(|popover| popover.unparent());

    let user_id = user.id();
    let button = gtk::Button::builder()
        .label(gettext("Send Message"))
        .css_classes(["pill", "suggested-action"])
        .halign(gtk::Align::Center)
        .margin_top(6)
        .build();
    button.connect_clicked(clone!(
        #[weak]
        avatar,
        #[weak]
        popover,
        move |_| {
            if let Some(session) = utils::ancestor::<_, ui::Session>(&avatar) {
                session.select_chat_with_return(user_id);
            }
            popover.popdown();
        }
    ));
    content.append(&button);

    popover.set_parent(avatar);
    popover.popup();
}

fn profile_label(text: &str, css_class: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes([css_class])
        .build()
}

/// Whether developer/debug message actions (e.g. "Copy Debug Entry") are available:
/// on in development builds, or when the user enables Debug Options in preferences.
fn debug_options_enabled() -> bool {
    // Called on the hot message-menu/action-update path, so reuse one Settings.
    thread_local! {
        static SETTINGS: gio::Settings = gio::Settings::new(config::APP_ID);
    }
    config::PROFILE == "Devel"
        || SETTINGS.with(|settings| settings.boolean("debug-options-enabled"))
}

/// The sticker set id of a sticker message, or 0 if the message is not a sticker or
/// the sticker belongs to no set.
fn sticker_message_set_id(message: &model::Message) -> i64 {
    if let tdlib::enums::MessageContent::MessageSticker(data) = message.content().0 {
        data.sticker.set_id
    } else {
        0
    }
}

/// Whether the current user may pin messages here (tdesktop): Saved Messages
/// and legacy basic groups allow every member; supergroups and channels need
/// the creator or the pin right.
fn can_pin_in_chat(chat: &model::Chat) -> bool {
    if chat.is_own_chat() {
        return true;
    }
    match chat.chat_type() {
        model::ChatType::BasicGroup(_) => true,
        model::ChatType::Supergroup(supergroup) => match supergroup.status().0 {
            tdlib::enums::ChatMemberStatus::Creator(_) => true,
            tdlib::enums::ChatMemberStatus::Administrator(admin) => admin.rights.can_pin_messages,
            _ => false,
        },
        _ => false,
    }
}

fn can_send_messages_in_chat(chat: &model::Chat) -> bool {
    use tdlib::enums::ChatMemberStatus::*;
    let member_status = match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) => Some(supergroup.status()),
        model::ChatType::BasicGroup(supergroup) => Some(supergroup.status()),
        _ => None,
    };
    member_status
        .map(|s| match s.0 {
            Creator(_) => true,
            Administrator(_) => true,
            Member(_) => chat.permissions().0.can_send_basic_messages,
            Restricted(data) => {
                chat.permissions().0.can_send_basic_messages
                    && data.permissions.can_send_basic_messages
            }
            Left => false,
            Banned(_) => false,
        })
        .unwrap_or(true)
}

/// The message's plain text or media caption, if non-empty (for the copy action).
/// The message a row object acts on: plain messages themselves, album items
/// through their primary (first, caption-carrying) member.
fn resolve_primary_message(obj: &glib::Object) -> Option<model::Message> {
    if let Some(message) = obj.downcast_ref::<model::Message>() {
        return Some(message.clone());
    }
    obj.downcast_ref::<model::ChatHistoryItem>()?
        .message()
        .cloned()
}

fn copyable_text(content: &tdlib::enums::MessageContent) -> Option<String> {
    use tdlib::enums::MessageContent::*;

    let text = match content {
        MessageText(data) => data.text.text.clone(),
        MessageRichMessage(data) => utils::rich_message_plain(&data.message),
        other => super::captioned_media_caption(other)?.text.clone(),
    };

    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_stats_key_names_the_parts_that_are_present() {
        assert_eq!(row_stats_key("PaplMessageText", &[]), "PaplMessageText");
        assert_eq!(
            row_stats_key(
                "PaplMessageText",
                &[("avatar", false), ("reply", true), ("reactions", true)]
            ),
            "PaplMessageText+reply+reactions"
        );
        // The order is that of the list, so the same row kind has one key.
        assert_eq!(
            row_stats_key("PaplMessagePhoto", &[("outgoing", true), ("reply", false)]),
            "PaplMessagePhoto+outgoing"
        );
    }
}

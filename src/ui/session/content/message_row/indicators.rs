use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui::session::secret_chat::SelfDestructBadge;

/// Gap between two neighbouring parts (an icon and its count, the time and the
/// ticks), in pixels.
const SPACING: i32 = 3;
/// Edge of the view / reply / sending-state icons (`-gtk-icon-size` of the old
/// image children).
const ICON_SIZE: i32 = 14;
/// Edge of the pin.
const PIN_SIZE: i32 = 12;

const VIEW_ICON: &str = "view-reveal-symbolic";
const REPLY_ICON: &str = "mail-reply-sender-symbolic";
const PIN_ICON: &str = "view-pin-symbolic";

thread_local! {
    /// The symbolic icons the indicators draw, shared by every row: looked up
    /// once per `(name, size, scale)`, not once per message.
    static ICONS: RefCell<HashMap<(&'static str, i32, i32), gtk::IconPaintable>> =
        RefCell::default();
}

/// One drawn part of the indicators, in visual (left to right) order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The self-destruct badge (a real child widget, present on few messages).
    Badge,
    ViewIcon,
    ViewCount,
    ReplyIcon,
    ReplyCount,
    Pin,
    /// The time, with "edited" in front of it when the message was edited.
    Info,
    SendingState,
}

/// Where one part goes: its left edge and top edge inside the content box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Lays `sizes` out in one row, `spacing` apart and centred vertically, in
/// reading order (mirrored for right-to-left). Returns the placements, in the
/// order of `sizes`, and the size of the row.
fn layout_row(sizes: &[(i32, i32)], spacing: i32, rtl: bool) -> (Vec<Placement>, i32, i32) {
    let count = sizes.len() as i32;
    let width = sizes.iter().map(|size| size.0).sum::<i32>() + spacing * (count - 1).max(0);
    let height = sizes.iter().map(|size| size.1).max().unwrap_or(0);

    let mut x = 0;
    let placements = sizes
        .iter()
        .map(|&(item_width, item_height)| {
            let left = if rtl { width - x - item_width } else { x };
            x += item_width + spacing;
            Placement {
                x: left,
                y: (height - item_height) / 2,
                width: item_width,
                height: item_height,
            }
        })
        .collect();
    (placements, width, height)
}

/// The parts a message shows, in order.
fn visible_parts(
    has_badge: bool,
    has_views: bool,
    has_replies: bool,
    pinned: bool,
    has_sending_state: bool,
) -> Vec<Part> {
    let mut parts = Vec::with_capacity(8);
    if has_badge {
        parts.push(Part::Badge);
    }
    if has_views {
        parts.extend([Part::ViewIcon, Part::ViewCount]);
    }
    if has_replies {
        parts.extend([Part::ReplyIcon, Part::ReplyCount]);
    }
    if pinned {
        parts.push(Part::Pin);
    }
    parts.push(Part::Info);
    if has_sending_state {
        parts.push(Part::SendingState);
    }
    parts
}

/// The shaped texts of one message, kept until the text or the direction
/// changes: scrolling measures and draws from here. A font change needs no
/// handling: a Pango layout notices that its context changed, and GTK asks for
/// a new size itself.
#[derive(Debug)]
struct Layouts {
    info: pango::Layout,
    views: Option<pango::Layout>,
    replies: Option<pango::Layout>,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/indicators.ui")]
    pub(crate) struct MessageIndicators {
        pub(super) message: glib::WeakRef<glib::Object>,
        pub(super) message_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) interaction_info_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        /// The countdown pill shown before the time for self-destructing
        /// content that has no picture to carry it (text, voice notes, files),
        /// created on first use.
        pub(super) destruct_badge: RefCell<Option<SelfDestructBadge>>,
        /// What is drawn: the time (with "edited"), the counters, the pin and
        /// the sending state.
        pub(super) info: RefCell<String>,
        pub(super) view_count: RefCell<Option<String>>,
        pub(super) reply_count: RefCell<Option<String>>,
        pub(super) pinned: Cell<bool>,
        pub(super) sending_icon: Cell<Option<&'static str>>,
        pub(super) sending_failed: Cell<bool>,
        pub(super) layouts: RefCell<Option<Layouts>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageIndicators {
        const NAME: &'static str = "PaplMessageIndicators";
        type Type = super::MessageIndicators;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messageindicators");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageIndicators {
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

        fn constructed(&self) {
            self.parent_constructed();

            self.obj().create_signal_groups();
        }

        fn dispose(&self) {
            if let Some(badge) = self.destruct_badge.take() {
                badge.unparent();
            }
        }
    }

    impl WidgetImpl for MessageIndicators {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (_, _, width, height) = self.obj().arrange();
            let size = if orientation == gtk::Orientation::Horizontal {
                width
            } else {
                height
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, _width: i32, height: i32, _baseline: i32) {
            let Some(badge) = self.destruct_badge.borrow().clone() else {
                return;
            };
            if !badge.should_layout() {
                return;
            }
            let (parts, placements, _, row_height) = self.obj().arrange();
            let offset = (height - row_height) / 2;
            if let Some(index) = parts.iter().position(|part| *part == Part::Badge) {
                let place = placements[index];
                badge.size_allocate(
                    &gtk::Allocation::new(place.x, place.y + offset, place.width, place.height),
                    -1,
                );
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.obj().draw(snapshot);
        }

        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            self.layouts.take();
            self.parent_direction_changed(previous_direction);
            self.obj().queue_resize();
        }

        fn system_setting_changed(&self, settings: &gtk::SystemSetting) {
            self.layouts.take();
            ICONS.with(|icons| icons.borrow_mut().clear());
            self.parent_system_setting_changed(settings);
            self.obj().queue_resize();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageIndicators(ObjectSubclass<imp::MessageIndicators>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageIndicators {
    /// Shows the self-destruct timer of the message beside the time; pass the
    /// message's `self_destruct_type` and `self_destruct_in`. `None` hides it.
    pub(crate) fn set_self_destruct(
        &self,
        self_destruct_type: Option<&tdlib::enums::MessageSelfDestructType>,
        self_destruct_in: f64,
    ) {
        let imp = self.imp();
        if self_destruct_type.is_none() && imp.destruct_badge.borrow().is_none() {
            return;
        }
        let badge = imp
            .destruct_badge
            .borrow_mut()
            .get_or_insert_with(|| {
                let badge = SelfDestructBadge::new();
                badge.set_valign(gtk::Align::Center);
                badge.add_css_class("inline-self-destruct");
                badge.set_parent(self);
                badge
            })
            .clone();
        badge.set_self_destruct(self_destruct_type, self_destruct_in);
        self.queue_resize();
    }

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let message_signal_group = glib::SignalGroup::new::<model::Message>();
        message_signal_group.connect_notify_local(
            Some("is-edited"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_message_info();
                }
            ),
        );
        message_signal_group.connect_notify_local(
            Some("is-pinned"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_pinned_icon();
                }
            ),
        );
        // A failed (or finally succeeded) send changes the state of the very
        // message object the row is bound to.
        message_signal_group.connect_notify_local(
            Some("sending-state"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_sending_state();
                }
            ),
        );
        imp.message_signal_group.set(message_signal_group).unwrap();

        let interaction_info_signal_group =
            glib::SignalGroup::new::<model::MessageInteractionInfo>();
        interaction_info_signal_group.connect_notify_local(
            Some("reply-count"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_reply_count();
                }
            ),
        );
        interaction_info_signal_group.connect_notify_local(
            Some("view-count"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_view_count();
                }
            ),
        );
        imp.interaction_info_signal_group
            .set(interaction_info_signal_group)
            .unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("last-read-outbox-message-id"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_sending_state();
                }
            ),
        );
        imp.chat_signal_group.set(chat_signal_group).unwrap();
    }

    pub(crate) fn message(&self) -> Option<glib::Object> {
        self.imp().message.upgrade()
    }

    pub(crate) fn set_message(&self, message: &glib::Object) {
        if self.message().as_ref() == Some(message) {
            return;
        }

        let imp = self.imp();

        imp.message.set(Some(message));

        let message = message.downcast_ref::<model::Message>();

        imp.message_signal_group.get().unwrap().set_target(message);
        imp.interaction_info_signal_group
            .get()
            .unwrap()
            .set_target(message.map(|message| message.interaction_info()).as_ref());
        imp.chat_signal_group
            .get()
            .unwrap()
            .set_target(message.map(|message| message.chat_()).as_ref());

        self.update_reply_count();
        self.update_view_count();
        self.update_sending_state();
        self.update_message_info();
        self.update_pinned_icon();

        self.notify("message");
    }

    /// A small pin next to the time while the message is pinned.
    fn update_pinned_icon(&self) {
        let pinned = self
            .message()
            .and_downcast::<model::Message>()
            .is_some_and(|message| message.is_pinned());
        if self.imp().pinned.replace(pinned) != pinned {
            self.queue_resize();
        }
    }

    /// Shows the view count on channel posts (where views are tracked), hidden
    /// elsewhere.
    fn update_view_count(&self) {
        let message = self.message().and_downcast::<model::Message>();

        let is_channel_message = message.as_ref().is_some_and(|message| {
            matches!(message.chat_().chat_type(), model::ChatType::Supergroup(data) if data.is_channel())
        });

        let view_count = message
            .as_ref()
            .map(|message| message.interaction_info().view_count())
            .unwrap_or(0);

        let text = (is_channel_message && view_count > 0).then(|| format_count(view_count));
        self.set_text(&self.imp().view_count, text);
    }

    fn update_reply_count(&self) {
        let message = self.message().and_downcast::<model::Message>();

        let is_channel_message = message.as_ref()
            .filter(|message| {
                matches!(message.chat_().chat_type(), model::ChatType::Supergroup(data) if data.is_channel())
            })
            .is_some();

        let reply_count = if is_channel_message {
            0
        } else {
            message
                .as_ref()
                .map(model::Message::interaction_info)
                .map(|interaction_info| interaction_info.reply_count())
                .unwrap_or(0)
        };

        let text = (reply_count > 0).then(|| reply_count.to_string());
        self.set_text(&self.imp().reply_count, text);
    }

    /// Stores one of the counter texts and asks for a new size when it changed.
    fn set_text(&self, slot: &RefCell<Option<String>>, text: Option<String>) {
        if *slot.borrow() == text {
            return;
        }
        slot.replace(text);
        self.imp().layouts.take();
        self.queue_resize();
    }

    fn update_sending_state(&self) {
        let message = self
            .message()
            .and_downcast::<model::Message>()
            .filter(|message| message.is_outgoing());

        let icon_name = message
            .as_ref()
            .map(|message| match message.sending_state() {
                Some(state) => match state.0 {
                    tdlib::enums::MessageSendingState::Failed(_) => "message-failed-symbolic",
                    tdlib::enums::MessageSendingState::Pending(_) => "message-pending-symbolic",
                },
                None => {
                    let chat = message.chat_();

                    if chat.is_own_chat() || message.id() <= chat.last_read_outbox_message_id() {
                        "message-read-symbolic"
                    } else {
                        "message-unread-left-symbolic"
                    }
                }
            });

        let imp = self.imp();

        // The failure mark stands out in the error colour and says why.
        let failure = message
            .and_then(|message| message.sending_state())
            .and_then(|state| match state.0 {
                tdlib::enums::MessageSendingState::Failed(state) => Some(state.error.message),
                tdlib::enums::MessageSendingState::Pending(_) => None,
            });
        let failed = failure.is_some();
        let tooltip = failure.as_deref().filter(|text| !text.is_empty());
        if self.tooltip_text().as_deref() != tooltip {
            self.set_tooltip_text(tooltip);
        }

        let had_icon = imp.sending_icon.replace(icon_name);
        let was_failed = imp.sending_failed.replace(failed);
        if had_icon.is_some() != icon_name.is_some() {
            self.queue_resize();
        } else if had_icon != icon_name || was_failed != failed {
            self.queue_draw();
        }
    }

    fn update_message_info(&self) {
        let message = self.message();

        let label = if let Some(message) = message.and_downcast_ref::<model::Message>() {
            let datetime = glib::DateTime::from_unix_utc(message.date() as i64)
                .and_then(|t| t.to_local())
                // Translators: This is a time representation, without seconds.
                // Here you may want to change to a 24-hours representation, based on your locale.
                // You can use this site to learn more: https://www.strfti.me/
                .and_then(|t| t.format(&gettext("%l:%M %p")))
                .unwrap();

            if message.is_edited()
                && !matches!(
                    message.content().0,
                    tdlib::enums::MessageContent::MessageLocation(_)
                        | tdlib::enums::MessageContent::MessageLiveLocation(_)
                )
            {
                format!("{} {}", gettext("edited"), datetime)
            } else {
                datetime.into()
            }
        } else if let Some(sponsored) = message.and_downcast_ref::<model::SponsoredMessage>() {
            if sponsored.is_recommended() {
                gettext("recommended")
            } else {
                gettext("sponsored")
            }
        } else {
            unreachable!()
        };

        let imp = self.imp();
        if *imp.info.borrow() == label {
            return;
        }
        self.update_property(&[gtk::accessible::Property::Label(&label)]);
        imp.info.replace(label);
        imp.layouts.take();
        self.queue_resize();
    }

    /// One shaped line of text in the widget's font, with tabular digits (the
    /// `font-feature-settings` of the style sheet reaches labels only).
    fn shape(&self, text: &str) -> pango::Layout {
        let layout = self.create_pango_layout(Some(text));
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrFontFeatures::new("tnum"));
        layout.set_attributes(Some(&attributes));
        layout
    }

    /// Shapes the texts unless they are still valid.
    fn ensure_layouts(&self) {
        let imp = self.imp();
        if imp.layouts.borrow().is_some() {
            return;
        }
        let layouts = Layouts {
            info: self.shape(&imp.info.borrow()),
            views: imp.view_count.borrow().as_deref().map(|text| self.shape(text)),
            replies: imp
                .reply_count
                .borrow()
                .as_deref()
                .map(|text| self.shape(text)),
        };
        imp.layouts.replace(Some(layouts));
    }

    /// The visible parts, where each goes, and the size of the whole row.
    fn arrange(&self) -> (Vec<Part>, Vec<Placement>, i32, i32) {
        let imp = self.imp();
        self.ensure_layouts();

        let badge = imp
            .destruct_badge
            .borrow()
            .clone()
            .filter(|badge| badge.should_layout());
        let parts = visible_parts(
            badge.is_some(),
            imp.view_count.borrow().is_some(),
            imp.reply_count.borrow().is_some(),
            imp.pinned.get(),
            imp.sending_icon.get().is_some(),
        );

        let layouts_ref = imp.layouts.borrow();
        let layouts = layouts_ref.as_ref().unwrap();
        let text_size = |layout: Option<&pango::Layout>| layout.map_or((0, 0), |l| l.pixel_size());
        let sizes: Vec<(i32, i32)> = parts
            .iter()
            .map(|part| match part {
                Part::Badge => badge.as_ref().map_or((0, 0), |badge| {
                    let (_, natural) = badge.preferred_size();
                    (natural.width(), natural.height())
                }),
                Part::ViewIcon | Part::ReplyIcon | Part::SendingState => (ICON_SIZE, ICON_SIZE),
                Part::Pin => (PIN_SIZE, PIN_SIZE),
                Part::ViewCount => text_size(layouts.views.as_ref()),
                Part::ReplyCount => text_size(layouts.replies.as_ref()),
                Part::Info => text_size(Some(&layouts.info)),
            })
            .collect();

        let rtl = self.direction() == gtk::TextDirection::Rtl;
        let (placements, width, height) = layout_row(&sizes, SPACING, rtl);
        (parts, placements, width, height)
    }

    /// The icon `name` at `size`, from the cache shared by all rows.
    fn icon(&self, name: &'static str, size: i32) -> gtk::IconPaintable {
        let scale = self.scale_factor();
        ICONS.with(|icons| {
            icons
                .borrow_mut()
                .entry((name, size, scale))
                .or_insert_with(|| {
                    gtk::IconTheme::for_display(&self.display()).lookup_icon(
                        name,
                        &[],
                        size,
                        scale,
                        self.direction(),
                        gtk::IconLookupFlags::empty(),
                    )
                })
                .clone()
        })
    }

    /// Draws everything in one pass: no child widgets but the rare badge.
    fn draw(&self, snapshot: &gtk::Snapshot) {
        let imp = self.imp();
        let (parts, placements, _, row_height) = self.arrange();
        let offset = (self.height() - row_height) / 2;
        let color = self.color();

        let layouts_ref = imp.layouts.borrow();
        let Some(layouts) = layouts_ref.as_ref() else {
            return;
        };

        for (part, place) in parts.iter().zip(&placements) {
            let (x, y) = (place.x as f32, (place.y + offset) as f32);
            let draw_icon = |name: &'static str, color: &gdk::RGBA| {
                snapshot.save();
                snapshot.translate(&graphene::Point::new(x, y));
                let icon = self.icon(name, place.width);
                // As a picture: in a translucent colour GTK draws overlapping
                // paths (the double check) off-screen in every frame.
                let (size, scale) = (place.width, self.scale_factor());
                let texture = (size == place.height)
                    .then(|| crate::utils::render_node::symbolic_texture(&icon, size, scale, color))
                    .flatten();
                if let Some(texture) = texture {
                    let bounds = graphene::Rect::new(0.0, 0.0, size as f32, size as f32);
                    snapshot.append_texture(&texture, &bounds);
                } else {
                    icon.snapshot_symbolic(snapshot, size as f64, place.height as f64, &[*color]);
                }
                snapshot.restore();
            };
            let draw_text = |layout: Option<&pango::Layout>| {
                if let Some(layout) = layout {
                    snapshot.save();
                    snapshot.translate(&graphene::Point::new(x, y));
                    snapshot.append_layout(layout, &color);
                    snapshot.restore();
                }
            };
            match part {
                Part::Badge => {
                    if let Some(badge) = imp.destruct_badge.borrow().as_ref() {
                        self.snapshot_child(badge, snapshot);
                    }
                }
                Part::ViewIcon => draw_icon(VIEW_ICON, &color),
                Part::ReplyIcon => draw_icon(REPLY_ICON, &color),
                Part::Pin => draw_icon(PIN_ICON, &color),
                Part::ViewCount => draw_text(layouts.views.as_ref()),
                Part::ReplyCount => draw_text(layouts.replies.as_ref()),
                Part::Info => draw_text(Some(&layouts.info)),
                Part::SendingState => {
                    if let Some(name) = imp.sending_icon.get() {
                        if imp.sending_failed.get() {
                            draw_icon(name, &self.error_color());
                        } else {
                            draw_icon(name, &color);
                        }
                    }
                }
            }
        }
    }

    /// The theme's error colour, for the mark of a message that failed to send.
    fn error_color(&self) -> gdk::RGBA {
        #[allow(deprecated)]
        self.style_context()
            .lookup_color("error_color")
            .unwrap_or_else(|| gdk::RGBA::new(0.88, 0.11, 0.14, 1.0))
    }
}

/// Humanizes a view count, e.g. 1234 -> "1.2K", 1_234_567 -> "1.2M".
fn format_count(count: i32) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}K", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_message_shows_only_the_time() {
        assert_eq!(
            visible_parts(false, false, false, false, false),
            [Part::Info]
        );
    }

    #[test]
    fn parts_keep_the_order_of_the_old_box() {
        assert_eq!(
            visible_parts(true, true, true, true, true),
            [
                Part::Badge,
                Part::ViewIcon,
                Part::ViewCount,
                Part::ReplyIcon,
                Part::ReplyCount,
                Part::Pin,
                Part::Info,
                Part::SendingState,
            ]
        );
        assert_eq!(
            visible_parts(false, false, false, true, true),
            [Part::Pin, Part::Info, Part::SendingState]
        );
    }

    #[test]
    fn row_is_spaced_and_centred() {
        // A pin, the time and the ticks.
        let (placements, width, height) = layout_row(&[(12, 12), (40, 11), (14, 14)], 3, false);
        assert_eq!((width, height), (12 + 3 + 40 + 3 + 14, 14));
        assert_eq!(
            placements,
            [
                Placement { x: 0, y: 1, width: 12, height: 12 },
                Placement { x: 15, y: 1, width: 40, height: 11 },
                Placement { x: 58, y: 0, width: 14, height: 14 },
            ]
        );
    }

    #[test]
    fn row_is_mirrored_for_rtl() {
        let (placements, width, _) = layout_row(&[(12, 12), (40, 11), (14, 14)], 3, true);
        assert_eq!(width, 72);
        // The first part ends at the right edge, the last starts at the left.
        assert_eq!(placements[0].x, 60);
        assert_eq!(placements[1].x, 17);
        assert_eq!(placements[2].x, 0);
    }

    #[test]
    fn single_and_empty_rows_have_no_spacing() {
        assert_eq!(layout_row(&[(40, 11)], 3, false).1, 40);
        assert_eq!(layout_row(&[], 3, false), (Vec::new(), 0, 0));
    }

    #[test]
    fn counts_are_humanized() {
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(1234), "1.2K");
        assert_eq!(format_count(1_234_567), "1.2M");
    }
}

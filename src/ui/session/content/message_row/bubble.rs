use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::hash::Hasher;
use std::sync::OnceLock;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::secret_chat::SelfDestructBadge;
use crate::utils;

/// Widest a card gets inside the 560px message lane (see `chat_history.ui`), leaving
/// room for the avatar column and a visible offset between the two sides.
const MAX_WIDTH: i32 = 480;

/// Where the message indicators (timestamp etc.) currently live. The template starts
/// them overlaid on the content (see `bubble.blp`), and they migrate as the message
/// gains a text label or reactions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum IndicatorPlacement {
    /// Overlaid bottom-right on media / an empty-caption bubble.
    #[default]
    Overlay,
    /// Trailing the text inside the message label.
    Label,
    /// Bottom-right under a link preview card that follows the text.
    Footer,
    /// Bottom-right of the reaction row.
    Reactions,
}

const SENDER_COLOR_CLASSES: &[&str] = &[
    "sender-text-red",
    "sender-text-orange",
    "sender-text-violet",
    "sender-text-green",
    "sender-text-cyan",
    "sender-text-blue",
    "sender-text-pink",
];

/// The children of the card's vertical box, top to bottom. Most are created on
/// demand; the numbers give every one its place whatever the order of creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BoxSlot {
    /// The header overlay (always there).
    Overlay,
    Suffix,
    PreviewAbove,
    Blocks,
    /// The text label (always there).
    Label,
    PreviewBelow,
    Footer,
    Keyboard,
    Reactions,
    Comments,
    ViewInChat,
}

impl BoxSlot {
    const ALL: [Self; 11] = [
        Self::Overlay,
        Self::Suffix,
        Self::PreviewAbove,
        Self::Blocks,
        Self::Label,
        Self::PreviewBelow,
        Self::Footer,
        Self::Keyboard,
        Self::Reactions,
        Self::Comments,
        Self::ViewInChat,
    ];
}

/// The children of the header box, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HeaderSlot {
    Sender,
    TopicChip,
    Forward,
    Reply,
    Prefix,
}

impl HeaderSlot {
    const ALL: [Self; 5] = [
        Self::Sender,
        Self::TopicChip,
        Self::Forward,
        Self::Reply,
        Self::Prefix,
    ];
}

/// The slot a new child goes after: the nearest occupied one before `slot`.
/// `occupied` lists the slots that have a widget, in any order.
fn slot_before<S: Copy + Ord>(slot: S, occupied: &[S]) -> Option<S> {
    occupied.iter().copied().filter(|other| *other < slot).max()
}

/// The forum topic badge under the sender name.
#[derive(Debug, Clone)]
pub(super) struct TopicChip {
    chip: gtk::Box,
    icon: gtk::Label,
    emoji: gtk::Picture,
    name: gtk::Label,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/bubble.ui")]
    pub(crate) struct MessageBubble {
        pub(super) sender_color_class: RefCell<Option<String>>,
        /// Follows the sender's name while the sender label shows it.
        pub(super) sender_watch: super::super::base::NameWatch,
        pub(super) indicator_placement: Cell<IndicatorPlacement>,
        pub(super) message: glib::WeakRef<model::Message>,
        /// The bound message's notifications: `reply-markup` (a bot editing
        /// only its keyboard), `self-destruct-in` and `content` (the
        /// self-destruct badge). One group for the life of the card, retargeted
        /// on every bind.
        pub(super) message_signals: OnceCell<glib::SignalGroup>,
        /// The bound message's reaction list and its `items-changed` handler.
        pub(super) reactions_handler: RefCell<Option<(gio::ListStore, glib::SignalHandlerId)>>,
        #[template_child]
        pub(super) box_: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) header_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) message_label: TemplateChild<ui::MessageLabel>,
        #[template_child]
        pub(super) indicators: TemplateChild<ui::MessageIndicators>,

        // Created for the first message that needs them (see `bubble.blp`).
        pub(super) sender_label: RefCell<Option<gtk::Label>>,
        pub(super) topic_chip: RefCell<Option<TopicChip>>,
        pub(super) forward_label: RefCell<Option<gtk::Label>>,
        pub(super) reply: RefCell<Option<ui::MessageReply>>,
        pub(super) prefix_bin: RefCell<Option<adw::Bin>>,
        pub(super) suffix_bin: RefCell<Option<adw::Bin>>,
        pub(super) blocks_box: RefCell<Option<gtk::Box>>,
        pub(super) link_preview: RefCell<Option<ui::MessageLinkPreview>>,
        pub(super) footer_bin: RefCell<Option<adw::Bin>>,
        pub(super) keyboard_box: RefCell<Option<gtk::Box>>,
        pub(super) reactions: RefCell<Option<ui::MessageReactions>>,
        pub(super) comments_bar: RefCell<Option<ui::MessageCommentsBar>>,
        pub(super) view_in_chat_bar: RefCell<Option<ui::MessageViewInChatBar>>,

        /// Set on the anchor post's card while its thread is open: the comments
        /// bar would open the thread from inside it.
        pub(super) comments_suppressed: Cell<bool>,
        /// Color class and topic id of the visible badge (0 = none).
        pub(super) topic_chip_color: RefCell<Option<String>>,
        pub(super) topic_chip_id: Cell<i32>,
        /// Emoji id whose texture is in place / fetch in flight (0 = none).
        pub(super) topic_chip_emoji_loaded: Cell<i64>,
        pub(super) topic_chip_emoji_requested: Cell<i64>,
        /// Whether chip emoji work is demanded (bubble mapped).
        pub(super) chip_demand: std::rc::Rc<std::cell::Cell<bool>>,
        /// The countdown pill of a self-destructing photo or video, created
        /// for the first message that needs one.
        pub(super) destruct_badge: RefCell<Option<SelfDestructBadge>>,
        /// Whether a link preview card sits under the text: the time then
        /// goes under the card instead of trailing the text above it.
        pub(super) preview_below_text: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageBubble {
        const NAME: &'static str = "PaplMessageBubble";
        type Type = super::MessageBubble;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagebubble");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageBubble {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("prefix")
                        .write_only()
                        .build(),
                    glib::ParamSpecString::builder("label").write_only().build(),
                    glib::ParamSpecObject::builder::<gtk::Widget>("suffix")
                        .write_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "prefix" => obj.set_prefix(value.get().unwrap()),
                "label" => obj.set_label(value.get().unwrap()),
                "suffix" => obj.set_suffix(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let signals = glib::SignalGroup::new::<model::Message>();
            signals.connect_notify_local(
                Some("reply-markup"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| {
                        if let Some(message) = obj.imp().message.upgrade() {
                            obj.update_reply_markup(&message);
                        }
                    }
                ),
            );
            // The self-destruct badge follows the timer (it starts when the
            // content is opened) and the content (an expired photo has none).
            for property in ["self-destruct-in", "content"] {
                signals.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            let message = obj.imp().message.upgrade();
                            obj.update_self_destruct(message.as_ref());
                        }
                    ),
                );
            }
            self.message_signals.set(signals).unwrap();

            // Badge emoji is per-row media: demanded only while mapped.
            obj.connect_map(clone!(
                #[weak]
                obj,
                move |_| obj.reload_chip_emoji()
            ));
            obj.connect_unmap(clone!(
                #[weak]
                obj,
                move |_| obj.imp().chip_demand.set(false)
            ));
        }

        fn dispose(&self) {
            if let Some((reactions, handler)) = self.reactions_handler.take() {
                reactions.disconnect(handler);
            }
            self.dispose_template();
        }
    }

    impl WidgetImpl for MessageBubble {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            // Limit the widget width
            if orientation == gtk::Orientation::Horizontal {
                let (minimum, natural, minimum_baseline, natural_baseline) =
                    self.box_.measure(orientation, for_size);

                (
                    minimum.min(MAX_WIDTH),
                    natural.min(MAX_WIDTH),
                    minimum_baseline,
                    natural_baseline,
                )
            } else {
                let adjusted_for_size = for_size.min(MAX_WIDTH);
                self.box_.measure(orientation, adjusted_for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.box_.allocate(width, height, baseline, None);
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageBubble(ObjectSubclass<imp::MessageBubble>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Opens a bot-provided URL in the system browser.
fn open_external_link(url: &str) {
    if url.is_empty() {
        return;
    }
    gtk::UriLauncher::new(url).launch(gtk::Window::NONE, gio::Cancellable::NONE, |_| {});
}

/// Handles an `inlineKeyboardButtonTypeLoginUrl` press. Per the schema, any
/// error means the button is to be treated as an ordinary URL button.
async fn open_login_url(
    button: &gtk::Button,
    session: &model::ClientStateSession,
    chat_id: i64,
    message_id: i64,
    button_id: i64,
    fallback_url: &str,
) {
    use tdlib::enums::LoginUrlInfo;

    let client_id = session.client_().id();
    let info =
        tdlib::functions::get_login_url_info(chat_id, message_id, button_id, client_id).await;
    let data = match info {
        Ok(LoginUrlInfo::Open(data)) => {
            if data.skip_confirmation || confirm_open_url(button, &data.url).await {
                open_external_link(&data.url);
            }
            return;
        }
        Ok(LoginUrlInfo::RequestConfirmation(data)) => data,
        Err(e) => {
            log::debug!("getLoginUrlInfo failed, opening as a plain link: {e:?}");
            if confirm_open_url(button, fallback_url).await {
                open_external_link(fallback_url);
            }
            return;
        }
    };

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Open Link?"))
        .body(data.url.as_str())
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");

    let options = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let me = crate::strings::user_display_name(&session.me_(), true);
    let log_in = gtk::CheckButton::new();
    log_in.set_child(Some(&wrapping_label(&gettext_f(
        "Log in to {domain} as {user}",
        &[("domain", &data.domain), ("user", &me)],
    ))));
    log_in.set_active(true);
    options.append(&log_in);
    let write_access = data.request_write_access.then(|| {
        let bot_name = session
            .try_user(data.bot_user_id)
            .map(|user| crate::strings::user_display_name(&user, true))
            .unwrap_or_else(|| gettext("the bot"));
        let check = gtk::CheckButton::new();
        check.set_child(Some(&wrapping_label(&gettext_f(
            "Allow {bot} to send me messages",
            &[("bot", &bot_name)],
        ))));
        check.set_active(true);
        // Write access only makes sense together with the login.
        log_in
            .bind_property("active", &check, "sensitive")
            .sync_create()
            .build();
        options.append(&check);
        check
    });
    dialog.set_extra_child(Some(&options));

    if dialog.choose_future(Some(button)).await != "open" {
        return;
    }
    if !log_in.is_active() {
        open_external_link(&data.url);
        return;
    }
    let allow_write_access = write_access.is_some_and(|check| check.is_active());
    match tdlib::functions::get_login_url(
        chat_id,
        message_id,
        button_id,
        allow_write_access,
        client_id,
    )
    .await
    {
        Ok(tdlib::enums::HttpUrl::HttpUrl(url)) => open_external_link(&url.url),
        Err(e) => {
            log::warn!("getLoginUrl failed: {e:?}");
            open_external_link(&data.url);
        }
    }
}

/// "What is this?" for a sponsored message: who pays for it and why it is
/// shown.
fn show_sponsored_info(parent: &gtk::Button, sponsored_message: &model::SponsoredMessage) {
    let mut body = if sponsored_message.is_recommended() {
        gettext("This message is recommended by Telegram.")
    } else {
        gettext(
            "Sponsored messages are shown in large public channels and bots. They are based \
             only on the topic of the chat they appear in: no user data is analysed or shared \
             to show them. Telegram Premium subscribers can turn them off.",
        )
    };
    for extra in [
        sponsored_message.sponsor_info(),
        sponsored_message.additional_info(),
    ] {
        if !extra.is_empty() {
            body.push_str("\n\n");
            body.push_str(&extra);
        }
    }
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("About This Ad"))
        .body(body)
        .build();
    dialog.add_responses(&[("ok", &gettext("_OK"))]);
    dialog.set_default_response(Some("ok"));
    dialog.set_close_response("ok");
    dialog.present(Some(parent));
}

/// Walks the report option tree of `reportChatSponsoredMessage`: every
/// `OptionRequired` answer opens a list of options, whose choice is sent back
/// until TDLib settles on a final result.
async fn report_sponsored_message(
    parent: &gtk::Button,
    sponsored_message: &model::SponsoredMessage,
) {
    use tdlib::enums::ReportSponsoredResult as R;

    let mut option_id = String::new();
    loop {
        let result = match sponsored_message.report(std::mem::take(&mut option_id)).await {
            Ok(result) => result,
            Err(e) => {
                log::warn!("reportChatSponsoredMessage failed: {e:?}");
                utils::show_toast(parent, e.message);
                return;
            }
        };
        match result {
            R::Ok => {
                utils::show_toast(parent, gettext("Thank you! The ad was reported."));
                sponsored_message.remove();
                return;
            }
            R::AdsHidden => {
                utils::show_toast(parent, gettext("Sponsored messages are now hidden"));
                sponsored_message.remove();
                return;
            }
            R::PremiumRequired => {
                utils::show_toast(
                    parent,
                    gettext("Hiding ads requires Telegram Premium"),
                );
                return;
            }
            R::Failed => {
                utils::show_toast(parent, gettext("The ad could not be reported"));
                return;
            }
            R::OptionRequired(data) => {
                match crate::ui::session::content::message_menu_actions::choose_report_option(
                    parent.upcast_ref(),
                    &data.title,
                    &data.options,
                )
                .await
                {
                    Some(chosen) => option_id = chosen,
                    None => return,
                }
            }
        }
    }
}

/// A check button label that wraps, so the dialog fits a 360 px screen.
fn wrapping_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build()
}

async fn confirm_open_url(parent: &impl IsA<gtk::Widget>, url: &str) -> bool {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Open Link?"))
        .body(url)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("open", &gettext("_Open"))]);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");
    dialog.choose_future(Some(parent)).await == "open"
}

impl MessageBubble {
    // --- Optional children: created on first use, placed by slot ---

    /// The widget in `slot` of the card's box, if it exists.
    fn box_child(&self, slot: BoxSlot) -> Option<gtk::Widget> {
        let imp = self.imp();
        fn up<W: IsA<gtk::Widget>>(cell: &RefCell<Option<W>>) -> Option<gtk::Widget> {
            cell.borrow().as_ref().map(|widget| widget.clone().upcast())
        }
        let preview = |below: bool| {
            up(&imp.link_preview).filter(|_| imp.preview_below_text.get() == below)
        };
        match slot {
            BoxSlot::Overlay => Some(imp.overlay.get().upcast()),
            BoxSlot::Suffix => up(&imp.suffix_bin),
            BoxSlot::PreviewAbove => preview(false),
            BoxSlot::Blocks => up(&imp.blocks_box),
            BoxSlot::Label => Some(imp.message_label.get().upcast()),
            BoxSlot::PreviewBelow => preview(true),
            BoxSlot::Footer => up(&imp.footer_bin),
            BoxSlot::Keyboard => up(&imp.keyboard_box),
            BoxSlot::Reactions => up(&imp.reactions),
            BoxSlot::Comments => up(&imp.comments_bar),
            BoxSlot::ViewInChat => up(&imp.view_in_chat_bar),
        }
    }

    /// Puts `widget` into `slot` of the card's box: after the nearest child
    /// that exists above it. Call before storing the widget in its field.
    fn place_in_box(&self, widget: &impl IsA<gtk::Widget>, slot: BoxSlot) {
        let imp = self.imp();
        let occupied: Vec<BoxSlot> = BoxSlot::ALL
            .into_iter()
            .filter(|other| *other != slot && self.box_child(*other).is_some())
            .collect();
        let previous = slot_before(slot, &occupied).and_then(|slot| self.box_child(slot));
        if widget.parent().is_some() {
            imp.box_.reorder_child_after(widget, previous.as_ref());
        } else {
            imp.box_.insert_child_after(widget, previous.as_ref());
        }
    }

    /// The widget in `slot` of the header box, if it exists.
    fn header_child(&self, slot: HeaderSlot) -> Option<gtk::Widget> {
        let imp = self.imp();
        fn up<W: IsA<gtk::Widget>>(cell: &RefCell<Option<W>>) -> Option<gtk::Widget> {
            cell.borrow().as_ref().map(|widget| widget.clone().upcast())
        }
        match slot {
            // The labels sit in the box inside their emoji wrappers.
            HeaderSlot::Sender => up(&imp.sender_label).and_then(|label| label.parent()),
            HeaderSlot::TopicChip => imp
                .topic_chip
                .borrow()
                .as_ref()
                .map(|chip| chip.chip.clone().upcast()),
            HeaderSlot::Forward => up(&imp.forward_label).and_then(|label| label.parent()),
            HeaderSlot::Reply => up(&imp.reply),
            HeaderSlot::Prefix => up(&imp.prefix_bin),
        }
    }

    /// Puts a new `widget` into `slot` of the header box.
    fn place_in_header(&self, widget: &impl IsA<gtk::Widget>, slot: HeaderSlot) {
        let occupied: Vec<HeaderSlot> = HeaderSlot::ALL
            .into_iter()
            .filter(|other| *other != slot && self.header_child(*other).is_some())
            .collect();
        let previous = slot_before(slot, &occupied).and_then(|slot| self.header_child(slot));
        self.imp()
            .header_box
            .insert_child_after(widget, previous.as_ref());
    }

    fn ensure_sender_label(&self) -> gtk::Label {
        let imp = self.imp();
        if let Some(label) = imp.sender_label.borrow().clone() {
            return label;
        }
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["caption-heading"])
            .build();
        self.place_in_header(
            &utils::telegram_emoji::EmojiText::new(&label),
            HeaderSlot::Sender,
        );
        imp.sender_label.replace(Some(label.clone()));
        label
    }

    /// The "Forwarded from …" header; a click on it (routed by the message row,
    /// see [`Self::activate_part`]) opens the origin chat/user.
    fn ensure_forward_label(&self) -> gtk::Label {
        let imp = self.imp();
        if let Some(label) = imp.forward_label.borrow().clone() {
            return label;
        }
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .css_classes(["caption-heading", "forward-header"])
            .build();
        label.set_cursor_from_name(Some("pointer"));
        self.place_in_header(
            &utils::telegram_emoji::EmojiText::new(&label),
            HeaderSlot::Forward,
        );
        imp.forward_label.replace(Some(label.clone()));
        label
    }

    /// The forum topic badge; a click on it jumps from the unified view into
    /// that topic's window.
    fn ensure_topic_chip(&self) -> TopicChip {
        let imp = self.imp();
        if let Some(chip) = imp.topic_chip.borrow().clone() {
            return chip;
        }
        let chip = gtk::Box::builder()
            .halign(gtk::Align::Start)
            .spacing(4)
            .margin_top(2)
            .margin_bottom(2)
            .css_classes(["topic-chip"])
            .build();
        chip.set_cursor_from_name(Some("pointer"));
        let icon = gtk::Label::builder().use_markup(true).build();
        let emoji = gtk::Picture::builder()
            .visible(false)
            .can_shrink(true)
            .width_request(16)
            .height_request(16)
            .build();
        let name = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        chip.append(&icon);
        chip.append(&emoji);
        chip.append(&name);
        self.place_in_header(&chip, HeaderSlot::TopicChip);

        let chip = TopicChip {
            chip,
            icon,
            emoji,
            name,
        };
        imp.topic_chip.replace(Some(chip.clone()));
        chip
    }

    fn ensure_blocks_box(&self) -> gtk::Box {
        let imp = self.imp();
        if let Some(blocks_box) = imp.blocks_box.borrow().clone() {
            return blocks_box;
        }
        let blocks_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .visible(false)
            .build();
        self.place_in_box(&blocks_box, BoxSlot::Blocks);
        imp.blocks_box.replace(Some(blocks_box.clone()));
        blocks_box
    }

    /// Holds the bot inline keyboard, or a sponsored message's controls.
    fn ensure_keyboard_box(&self) -> gtk::Box {
        let imp = self.imp();
        if let Some(keyboard_box) = imp.keyboard_box.borrow().clone() {
            return keyboard_box;
        }
        let keyboard_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .build();
        self.place_in_box(&keyboard_box, BoxSlot::Keyboard);
        imp.keyboard_box.replace(Some(keyboard_box.clone()));
        keyboard_box
    }

    /// Holds the time under a link preview card (see `set_link_preview`).
    fn ensure_footer_bin(&self) -> adw::Bin {
        let imp = self.imp();
        if let Some(footer_bin) = imp.footer_bin.borrow().clone() {
            return footer_bin;
        }
        let footer_bin = adw::Bin::builder()
            .halign(gtk::Align::End)
            .visible(false)
            .css_classes(["bubble-footer"])
            .build();
        self.place_in_box(&footer_bin, BoxSlot::Footer);
        imp.footer_bin.replace(Some(footer_bin.clone()));
        footer_bin
    }

    fn ensure_reactions(&self) -> ui::MessageReactions {
        let imp = self.imp();
        if let Some(reactions) = imp.reactions.borrow().clone() {
            return reactions;
        }
        let reactions = ui::MessageReactions::new();
        self.place_in_box(&reactions, BoxSlot::Reactions);
        imp.reactions.replace(Some(reactions.clone()));
        reactions
    }

    // --- Reactions ---

    /// Follows the reaction list of `message`. The reactions widget itself is
    /// created for the first reaction, so a message without any carries only
    /// this one signal connection.
    fn bind_reactions(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        let reactions = message.map(|message| message.interaction_info().reactions());
        let unchanged = match (imp.reactions_handler.borrow().as_ref(), reactions.as_ref()) {
            (Some((bound, _)), Some(reactions)) => bound == reactions,
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            if let Some((old, handler)) = imp.reactions_handler.take() {
                old.disconnect(handler);
            }
            if let Some(reactions) = reactions.as_ref() {
                let handler = reactions.connect_items_changed(clone!(
                    #[weak(rename_to = bubble)]
                    self,
                    move |_, position, removed, added| {
                        bubble.on_reactions_changed(position, removed, added)
                    }
                ));
                imp.reactions_handler
                    .replace(Some((reactions.clone(), handler)));
            }
        }

        let has_reactions = reactions.is_some_and(|reactions| reactions.n_items() > 0);
        if has_reactions {
            self.ensure_reactions().set_message(message);
        } else if let Some(widget) = imp.reactions.borrow().as_ref() {
            widget.set_message(None);
        }
    }

    fn on_reactions_changed(&self, position: u32, removed: u32, added: u32) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let existing = imp.reactions.borrow().clone();
        match existing {
            Some(widget) if widget.is_bound_to(&message) => {
                widget.splice(position, removed, added);
            }
            // The first reaction of this message: build the row from the list.
            _ => {
                if message.interaction_info().reactions().n_items() > 0 {
                    self.ensure_reactions().set_message(Some(&message));
                }
            }
        }
        // Reactions appearing/disappearing moves the timestamp on/off the
        // reaction row.
        self.update_indicators_position();
    }

    // --- Comments and "View in Chat" bars ---

    /// Shows the comments bar under a channel post that has a discussion
    /// thread; the bar is created for the first such post.
    fn update_comments_bar(&self) {
        let imp = self.imp();
        let message = imp
            .message
            .upgrade()
            .filter(|message| {
                !imp.comments_suppressed.get() && ui::MessageCommentsBar::applies_to(message)
            });
        let existing = imp.comments_bar.borrow().clone();
        match (message, existing) {
            (Some(message), Some(bar)) => bar.set_message(Some(&message)),
            (Some(message), None) => {
                let bar = ui::MessageCommentsBar::new();
                // Tapping the comments bar opens the post's discussion thread.
                bar.connect_clicked(clone!(
                    #[weak(rename_to = bubble)]
                    self,
                    move |_| bubble.open_thread()
                ));
                self.place_in_box(&bar, BoxSlot::Comments);
                bar.set_message(Some(&message));
                imp.comments_bar.replace(Some(bar));
            }
            (None, Some(bar)) => bar.set_message(None),
            (None, None) => {}
        }
    }

    /// Permanently hides the comments bar on this card (used for the thread
    /// anchor post, where opening the thread from inside it is pointless).
    pub(crate) fn set_comments_suppressed(&self, suppressed: bool) {
        if self.imp().comments_suppressed.replace(suppressed) != suppressed {
            self.update_comments_bar();
        }
    }

    /// Shows the "View in Chat" bar on a message mirrored from another chat.
    fn update_view_in_chat_bar(&self) {
        let imp = self.imp();
        let message = imp
            .message
            .upgrade()
            .filter(ui::MessageViewInChatBar::applies_to);
        let existing = imp.view_in_chat_bar.borrow().clone();
        match (message, existing) {
            (Some(message), Some(bar)) => bar.set_message(Some(&message)),
            (Some(message), None) => {
                let bar = ui::MessageViewInChatBar::new();
                self.place_in_box(&bar, BoxSlot::ViewInChat);
                bar.set_message(Some(&message));
                imp.view_in_chat_bar.replace(Some(bar));
            }
            (None, Some(bar)) => bar.set_message(None),
            (None, None) => {}
        }
    }

    // --- Clicks routed by the message row ---

    /// A primary click landed on `part`, a widget inside this card. The card's
    /// clickable headers have no gesture of their own (the row has one for the
    /// whole message): the forward header opens the origin, the topic badge its
    /// topic, the reply header jumps to the replied-to message. Returns whether
    /// `part` was one of them and the click is used up.
    pub(crate) fn activate_part(&self, part: &gtk::Widget) -> bool {
        let imp = self.imp();
        if imp
            .forward_label
            .borrow()
            .as_ref()
            .is_some_and(|label| label.upcast_ref::<gtk::Widget>() == part)
        {
            self.open_forward_origin();
            return true;
        }
        if imp
            .topic_chip
            .borrow()
            .as_ref()
            .is_some_and(|chip| chip.chip.upcast_ref::<gtk::Widget>() == part)
        {
            self.open_chip_topic();
            return true;
        }
        let reply = imp.reply.borrow().clone();
        if let Some(reply) = reply
            && reply.upcast_ref::<gtk::Widget>() == part
        {
            return reply.activate();
        }
        false
    }

    /// Opens the chat/user a forwarded message originates from (hidden origins have
    /// nothing to open).
    fn open_forward_origin(&self) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let Some(info) = message.forward_info() else {
            return;
        };
        let Some(session) = utils::ancestor::<_, ui::Session>(self) else {
            return;
        };
        match info.origin() {
            model::MessageForwardOrigin::User(user) => session.select_chat_with_return(user.id()),
            model::MessageForwardOrigin::Chat { chat }
            | model::MessageForwardOrigin::Channel { chat } => {
                session.select_chat_with_return(chat.id())
            }
            _ => {}
        }
    }

    /// Opens the discussion thread of the bound channel post, if any.
    fn open_thread(&self) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        if let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self) {
            chat_history.open_thread(&message);
        }
    }

    /// Renders the forum topic badge under the sender name: shown on grouped
    /// heads in a forum's unified view only (a topic window is single-topic,
    /// and the sidebar there shows the list anyway). Called both from the bind
    /// and from grouping updates, so it reads the bound message itself.
    pub(crate) fn update_topic_chip(&self, grouped_head: bool) {
        let imp = self.imp();
        let mut badge_chat = None;
        let topic = match (grouped_head, imp.message.upgrade()) {
            (true, Some(message)) => {
                let chat = message.chat_();
                if chat.is_forum() {
                    badge_chat = Some(chat.clone());
                    chat.try_forum_topic_list().and_then(|list| {
                        list.topic(message.topic_forum_id().unwrap_or(model::GENERAL_TOPIC_ID))
                    })
                } else {
                    None
                }
            }
            _ => None,
        };

        match topic {
            Some(topic) => {
                let chip = self.ensure_topic_chip();
                chip.name.set_text(&topic.name());
                let color = topic.icon_color();
                chip.icon
                    .set_markup(&format!("<span foreground='#{color:06X}'>#</span>"));
                let class = format!("topic-chip-color-{color:06X}");
                let old = imp.topic_chip_color.replace(Some(class.clone()));
                if old.as_deref() != Some(class.as_str()) {
                    if let Some(old) = old {
                        chip.chip.remove_css_class(&old);
                    }
                    chip.chip.add_css_class(&class);
                }
                // tdesktop shows the topic's emoji when it has one; the
                // colored # stays as the fallback until the texture is in.
                let emoji = topic.icon_custom_emoji_id();
                let ready = emoji != 0
                    && imp.topic_chip_emoji_loaded.get() == emoji
                    && chip.emoji.paintable().is_some();
                chip.emoji.set_visible(ready);
                chip.icon.set_visible(!ready);
                imp.topic_chip_id.set(topic.forum_topic_id());
                chip.chip.set_visible(true);
                if !ready
                    && emoji != 0
                    && let Some(chat) = &badge_chat
                {
                    self.maybe_load_chip_emoji(emoji, chat);
                }
            }
            None => {
                if let Some(chip) = imp.topic_chip.borrow().as_ref() {
                    chip.chip.set_visible(false);
                }
                imp.topic_chip_id.set(0);
            }
        }
    }

    /// Decodes the badge's topic emoji while the bubble is mapped
    /// (AGENTS.md: off-screen rows do zero work).
    fn maybe_load_chip_emoji(&self, emoji_id: i64, chat: &model::Chat) {
        let imp = self.imp();
        if !self.is_mapped()
            || imp.topic_chip_emoji_requested.get() == emoji_id
            || imp.topic_chip_emoji_loaded.get() == emoji_id
        {
            return;
        }
        imp.topic_chip_emoji_requested.set(emoji_id);
        let demand = imp.chip_demand.clone();
        demand.set(true);
        let session = chat.session_();
        utils::spawn(clone!(
            #[weak(rename_to = bubble)]
            self,
            async move {
                let client_id = session.client_().id();
                let Ok(tdlib::enums::Stickers::Stickers(data)) =
                    tdlib::functions::get_custom_emoji_stickers(vec![emoji_id], client_id).await
                else {
                    return;
                };
                let Some(sticker) = data.stickers.into_iter().next() else {
                    return;
                };
                let Ok(texture) =
                    ui::load_picker_preview(&sticker, 16, &session, demand.clone()).await
                else {
                    return;
                };
                let imp = bubble.imp();
                let Some(chip) = imp.topic_chip.borrow().clone() else {
                    return;
                };
                if !demand.get()
                    || imp.topic_chip_emoji_requested.get() != emoji_id
                    || !chip.chip.is_visible()
                {
                    return;
                }
                chip.emoji.set_paintable(Some(&texture));
                imp.topic_chip_emoji_loaded.set(emoji_id);
                chip.emoji.set_visible(true);
                chip.icon.set_visible(false);
            }
        ));
    }

    /// Re-issue the badge emoji fetch when the bubble maps back on screen.
    fn reload_chip_emoji(&self) {
        let imp = self.imp();
        // No badge (nearly every card): nothing to do on map.
        let Some(chip) = imp.topic_chip.borrow().clone() else {
            return;
        };
        if !chip.chip.is_visible() || chip.emoji.is_visible() {
            return;
        }
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let chat = message.chat_();
        let Some(topic) = chat.try_forum_topic_list().and_then(|list| {
            list.topic(message.topic_forum_id().unwrap_or(model::GENERAL_TOPIC_ID))
        }) else {
            return;
        };
        let emoji = topic.icon_custom_emoji_id();
        if emoji != 0 {
            imp.topic_chip_emoji_requested.set(0);
            self.maybe_load_chip_emoji(emoji, &chat);
        }
    }

    /// Jumps from the unified view into the badge's topic window.
    fn open_chip_topic(&self) {
        let imp = self.imp();
        let topic_id = imp.topic_chip_id.get();
        let Some(message) = imp.message.upgrade().filter(|_| topic_id != 0) else {
            return;
        };
        if let Some(session) = utils::ancestor::<_, ui::Session>(self) {
            session.open_topic(&message.chat_(), topic_id);
            session.show_chat_content();
        }
    }

    pub(crate) fn update_from_message(&self, message: &model::Message, force_hide_sender: bool) {
        let imp = self.imp();

        imp.message.set(Some(message));
        imp.message_signals
            .get()
            .unwrap()
            .set_target(Some(message));
        self.update_self_destruct(Some(message));

        imp.indicators.set_message(message.upcast_ref());
        self.bind_reactions(Some(message));
        self.update_comments_bar();
        self.update_view_in_chat_bar();
        self.update_reply_markup(message);

        let is_channel = if let model::ChatType::Supergroup(data) = message.chat_().chat_type() {
            data.is_channel()
        } else {
            false
        };

        if message.is_outgoing() && !is_channel {
            self.add_css_class("outgoing");
        } else {
            self.remove_css_class("outgoing");
        }

        imp.sender_watch.clear();

        let show_sender = if force_hide_sender {
            None
        } else if message.chat_().is_own_chat() {
            if message.is_outgoing() {
                None
            } else {
                Some(message.forward_info().unwrap().origin().id())
            }
        } else if message.is_outgoing() {
            if matches!(message.sender(), model::MessageSender::Chat(_)) {
                Some(Some(message.sender().id()))
            } else {
                None
            }
        } else if matches!(
            message.chat_().chat_type(),
            model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
        ) {
            Some(Some(message.sender().id()))
        } else {
            None
        };

        // tdesktop-style "Forwarded from …" header. The user's own chat (Saved Messages)
        // shows the origin as the sender instead, so no header there.
        let forward_origin = message
            .forward_info()
            .filter(|_| !message.chat_().is_own_chat())
            .map(|info| info.origin());
        if let Some(origin) = forward_origin {
            let name = match &origin {
                model::MessageForwardOrigin::User(user) => strings::user_display_name(user, true),
                model::MessageForwardOrigin::Chat { chat }
                | model::MessageForwardOrigin::Channel { chat } => chat.title(),
                model::MessageForwardOrigin::HiddenUser { sender_name }
                | model::MessageForwardOrigin::MessageImport { sender_name } => sender_name.clone(),
            };
            let forward_label = self.ensure_forward_label();
            forward_label.set_label(&gettext_f("Forwarded from {name}", &[("name", &name)]));
            forward_label.set_visible(true);
            // Media pictures overlap the bubble padding with negative margins; this class
            // makes them yield below the header (same mechanism as `with-reply`).
            self.add_css_class("with-forward");
        } else {
            if let Some(forward_label) = imp.forward_label.borrow().as_ref() {
                forward_label.set_visible(false);
            }
            self.remove_css_class("with-forward");
        }

        // Handle MessageReply (both message and story replies). The header is
        // kept and rebound when the card is recycled.
        // FIXME: Do not show message reply when message is being deleted
        if message.reply_to().is_some() {
            let existing = imp.reply.borrow().clone();
            match existing {
                Some(reply) => {
                    reply.rebind(message);
                    reply.set_visible(true);
                }
                None => {
                    let reply = ui::MessageReply::new_routed(message);
                    self.place_in_header(&reply, HeaderSlot::Reply);
                    imp.reply.replace(Some(reply));
                }
            }

            self.add_css_class("with-reply");
        } else {
            if let Some(reply) = imp.reply.borrow().as_ref() {
                reply.set_visible(false);
            }

            self.remove_css_class("with-reply");
        }

        // Show sender label, if needed
        if let Some(maybe_id) = show_sender {
            let sender_label = self.ensure_sender_label();
            self.bind_sender_name(message, &sender_label);

            self.update_sender_color(maybe_id);

            sender_label.set_visible(true);
        } else {
            self.clear_sender_label();
        }

        // Forum topic badge (unified view): chip under the sender name.
        self.update_topic_chip(show_sender.is_some());

        // Reactions were (re)bound above; place the indicators accordingly. Message types
        // that don't drive the bubble's `label` (polls, location, audio…) rely on this
        // call, while caption types re-run it from `set_label`.
        self.update_indicators_position();
    }

    pub(crate) fn update_from_sponsored_message(
        &self,
        sponsored_message: &model::SponsoredMessage,
    ) {
        let imp = self.imp();

        // Sponsored messages have no reply/reaction affordances.
        imp.message.set(None);
        imp.message_signals
            .get()
            .unwrap()
            .set_target(None::<&model::Message>);
        self.update_self_destruct(None);

        imp.indicators.set_message(sponsored_message.upcast_ref());

        // Bubbles are recycled between real and sponsored messages, so clear any
        // reactions/reply/forward header left over from a previously bound real message.
        self.bind_reactions(None);
        self.update_comments_bar();
        self.update_view_in_chat_bar();
        if let Some(reply) = imp.reply.borrow().as_ref() {
            reply.set_visible(false);
        }
        self.remove_css_class("with-reply");
        if let Some(forward_label) = imp.forward_label.borrow().as_ref() {
            forward_label.set_visible(false);
        }
        self.remove_css_class("with-forward");
        if let Some(chip) = imp.topic_chip.borrow().as_ref() {
            chip.chip.set_visible(false);
        }

        self.remove_css_class("outgoing");

        imp.sender_watch.clear();

        let sender_label = self.ensure_sender_label();
        sender_label.set_label(&sponsored_message.sponsor_label());

        let label_hash = hash_label(&sponsored_message.sponsor_label());

        self.update_sender_color(Some(label_hash));

        sender_label.set_visible(true);

        self.update_sponsored_actions(sponsored_message);
        self.update_indicators_position();
    }

    /// The advertisement's own controls, in place of an inline keyboard: the
    /// button that opens the advertised address (reported to TDLib with
    /// `clickChatSponsoredMessage`), "about this ad" and, when the schema
    /// allows it (`can_be_reported`), the report / hide entry.
    fn update_sponsored_actions(&self, sponsored_message: &model::SponsoredMessage) {
        let keyboard_box = self.ensure_keyboard_box();
        while let Some(child) = keyboard_box.first_child() {
            keyboard_box.remove(&child);
        }

        let additional_info = sponsored_message.additional_info();
        if !additional_info.is_empty() {
            let info = wrapping_label(&additional_info);
            info.add_css_class("caption");
            info.add_css_class("dim-label");
            keyboard_box.append(&info);
        }

        let button_text = sponsored_message.button_text();
        let open = gtk::Button::builder()
            .label(if button_text.is_empty() {
                gettext("Open")
            } else {
                button_text
            })
            .css_classes(["inline-keyboard-button"])
            .build();
        open.connect_clicked(clone!(
            #[weak]
            sponsored_message,
            move |button| {
                let url = sponsored_message.sponsor_url();
                utils::spawn(clone!(
                    #[weak]
                    sponsored_message,
                    async move {
                        if let Err(e) = sponsored_message.click(false).await {
                            log::warn!("clickChatSponsoredMessage failed: {e:?}");
                        }
                    }
                ));
                let handled = utils::ancestor::<_, ui::Session>(button)
                    .is_some_and(|session| session.open_link(&url));
                if !handled {
                    open_external_link(&url);
                }
            }
        ));
        keyboard_box.append(&open);

        let secondary = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(4)
            .homogeneous(true)
            .build();
        let about = gtk::Button::builder()
            .label(gettext("About This Ad"))
            .css_classes(["flat", "caption"])
            .build();
        about.connect_clicked(clone!(
            #[weak]
            sponsored_message,
            move |button| show_sponsored_info(button, &sponsored_message)
        ));
        secondary.append(&about);
        if sponsored_message.can_be_reported() {
            let report = gtk::Button::builder()
                .label(gettext("Report or Hide"))
                .css_classes(["flat", "caption"])
                .build();
            report.connect_clicked(clone!(
                #[weak]
                sponsored_message,
                move |button| {
                    let button = button.clone();
                    utils::spawn(async move {
                        report_sponsored_message(&button, &sponsored_message).await;
                    });
                }
            ));
            secondary.append(&report);
        }
        keyboard_box.append(&secondary);
        keyboard_box.set_visible(true);
    }

    /// Hides the sender name, used for messages combined with an earlier one from the
    /// same sender (only the first message of a run keeps the name).
    /// Shows the countdown pill of a self-destructing message and hides it
    /// for everything else. On a photo, video or video note it sits on the
    /// picture (top right); other content (secret-chat text, voice notes,
    /// files) has nothing to overlay, so the pill goes beside the time.
    fn update_self_destruct(&self, message: Option<&model::Message>) {
        use tdlib::enums::MessageContent::*;

        let imp = self.imp();
        let timer = message.and_then(|message| {
            let on_media = matches!(
                message.content().0,
                MessagePhoto(_) | MessageVideo(_) | MessageAnimation(_) | MessageVideoNote(_)
            );
            Some((
                message.self_destruct_type()?,
                message.self_destruct_in(),
                on_media,
            ))
        });

        let (on_media, inline) = match &timer {
            Some((self_destruct_type, self_destruct_in, true)) => {
                (Some((self_destruct_type, *self_destruct_in)), None)
            }
            Some((self_destruct_type, self_destruct_in, false)) => {
                (None, Some((self_destruct_type, *self_destruct_in)))
            }
            None => (None, None),
        };

        imp.indicators.set_self_destruct(
            inline.map(|(self_destruct_type, _)| self_destruct_type),
            inline.map_or(0.0, |(_, self_destruct_in)| self_destruct_in),
        );

        let Some((self_destruct_type, self_destruct_in)) = on_media else {
            if let Some(badge) = imp.destruct_badge.borrow().as_ref() {
                badge.set_self_destruct(None, 0.0);
            }
            return;
        };
        let badge = imp
            .destruct_badge
            .borrow_mut()
            .get_or_insert_with(|| {
                let badge = SelfDestructBadge::new();
                badge.set_halign(gtk::Align::End);
                badge.set_valign(gtk::Align::Start);
                badge.set_can_target(false);
                badge.add_css_class("media-self-destruct");
                imp.overlay.add_overlay(&badge);
                badge
            })
            .clone();
        badge.set_self_destruct(Some(self_destruct_type), self_destruct_in);
    }

    pub(crate) fn hide_sender(&self) {
        if let Some(sender_label) = self.imp().sender_label.borrow().as_ref() {
            sender_label.set_visible(false);
        }
    }

    /// Sets the sender name and keeps it current. The text comes from
    /// `Message::sender_display_name_expression` (in Saved Messages a forward is
    /// attributed to its origin), evaluated on the spot: no expression is kept
    /// watching per row, plain notify handlers on the named user or chat ask
    /// for it again.
    fn bind_sender_name(&self, message: &model::Message, sender_label: &gtk::Label) {
        let imp = self.imp();
        let name = |message: &model::Message| {
            message
                .sender_display_name_expression()
                .evaluate_as::<String, glib::Object>(None)
                .unwrap_or_default()
        };
        sender_label.set_label(&name(message));
        let update = clone!(
            #[weak]
            sender_label,
            #[weak]
            message,
            move || sender_label.set_label(&name(&message))
        );

        let origin = message
            .forward_info()
            .filter(|_| message.chat_().is_own_chat())
            .map(|forward_info| forward_info.origin());
        match origin {
            Some(model::MessageForwardOrigin::User(user)) => {
                imp.sender_watch.watch_user(&user, move |_| update());
            }
            Some(
                model::MessageForwardOrigin::Chat { chat, .. }
                | model::MessageForwardOrigin::Channel { chat, .. },
            ) => imp.sender_watch.watch_chat(&chat, move |_| update()),
            // A name without an account behind it never changes.
            Some(
                model::MessageForwardOrigin::HiddenUser { .. }
                | model::MessageForwardOrigin::MessageImport { .. },
            ) => {}
            None => match message.sender() {
                model::MessageSender::User(user) => {
                    imp.sender_watch.watch_user(&user, move |_| update());
                }
                model::MessageSender::Chat(chat) => {
                    imp.sender_watch.watch_chat(&chat, move |_| update());
                }
            },
        }
    }

    /// Empties and hides the sender label of a card that shows no sender.
    fn clear_sender_label(&self) {
        let imp = self.imp();
        let Some(sender_label) = imp.sender_label.borrow().clone() else {
            return;
        };
        if let Some(old_class) = imp.sender_color_class.take() {
            sender_label.remove_css_class(&old_class);
        }
        sender_label.set_label("");
        sender_label.set_visible(false);
    }

    pub(crate) fn set_prefix(&self, prefix: Option<&gtk::Widget>) {
        let imp = self.imp();
        let existing = imp.prefix_bin.borrow().clone();
        match (existing, prefix) {
            (Some(bin), _) => bin.set_child(prefix),
            (None, Some(_)) => {
                let bin = adw::Bin::new();
                bin.set_child(prefix);
                self.place_in_header(&bin, HeaderSlot::Prefix);
                imp.prefix_bin.replace(Some(bin));
            }
            (None, None) => {}
        }
    }

    pub(crate) fn set_label(&self, label: String) {
        let imp = self.imp();

        // The plain markup path (captions, sponsored/unsupported content) renders no
        // block widgets; clear any left over from a recycled rich text message.
        self.clear_blocks();
        imp.message_label.set_halign(gtk::Align::Fill);

        if label.is_empty() {
            imp.message_label.set_label(String::new());
            imp.message_label.set_visible(false);

            self.remove_css_class("with-label");
        } else {
            imp.message_label.set_label(label);
            imp.message_label.set_visible(true);

            self.add_css_class("with-label");
        }

        self.update_indicators_position();
    }

    /// Renders a message's full rich text: paragraphs, code blocks, and quotes as block
    /// widgets, with the trailing paragraph in the main label so the time indicators
    /// nest into its last line (as with plain text).
    pub(crate) fn set_formatted_text(
        &self,
        formatted: &tdlib::types::FormattedText,
        message: &model::Message,
    ) {
        let blocks = utils::parse_rich_text(formatted);
        // A text message that is one paragraph of emoji shows them large.
        if blocks.len() == 1 {
            self.imp().message_label.allow_big_emoji();
        }
        self.render_blocks(blocks, message);
    }

    /// Renders a rich message (`MessageRichMessage`): the block list comes from
    /// the TDLib page-block tree instead of entity parsing, but shares the
    /// paragraph/code/quote/photo widgets.
    pub(crate) fn set_rich_blocks(
        &self,
        rich: &tdlib::types::RichMessage,
        message: &model::Message,
    ) {
        self.render_blocks(utils::rich_message_to_blocks(rich), message);
    }

    fn render_blocks(&self, mut blocks: Vec<utils::RichBlock>, message: &model::Message) {
        let imp = self.imp();
        let session = message.chat_().session_();
        let spoiler_key = (message.chat_().id(), message.id());

        let tail = match blocks.last() {
            Some(utils::RichBlock::Paragraph(_)) => match blocks.pop() {
                Some(utils::RichBlock::Paragraph(inline)) => inline,
                _ => unreachable!(),
            },
            // Text ends in a code block / quote: the main label carries only the
            // indicators, right-aligned under the block.
            _ => utils::RichInline::default(),
        };

        self.clear_blocks();
        if !blocks.is_empty() {
            let blocks_box = self.ensure_blocks_box();
            for block in blocks {
                blocks_box.append(&super::blocks::block_widget(block, &session, spoiler_key));
            }
            blocks_box.set_visible(true);
        }

        // With no trailing paragraph the label carries only the time indicators; align
        // it to the trailing edge so the date sits bottom-right under the last block.
        imp.message_label.set_halign(if tail.plain.is_empty() {
            gtk::Align::End
        } else {
            gtk::Align::Fill
        });
        imp.message_label
            .set_rich(tail, Some(session), Some(spoiler_key));
        imp.message_label.set_visible(true);
        self.add_css_class("with-label");

        self.update_indicators_position();
    }

    /// Rebuilds the bot inline keyboard under the message text. The whole box
    /// is recreated on every bind and on markup edits (`reply-markup` notify),
    /// so button closures never outlive the message they were built for.
    fn update_reply_markup(&self, message: &model::Message) {
        let imp = self.imp();
        let existing = imp.keyboard_box.borrow().clone();
        if let Some(keyboard_box) = &existing {
            while let Some(child) = keyboard_box.first_child() {
                keyboard_box.remove(&child);
            }
        }

        let Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::InlineKeyboard(keyboard))) =
            message.reply_markup()
        else {
            // No keyboard (nearly every message): no box either.
            if let Some(keyboard_box) = &existing {
                keyboard_box.set_visible(false);
            }
            return;
        };
        let keyboard_box = existing.unwrap_or_else(|| self.ensure_keyboard_box());

        for row in keyboard.rows {
            if row.is_empty() {
                continue;
            }
            let row_box = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(4)
                .homogeneous(true)
                .build();
            for button in row {
                row_box.append(&self.keyboard_button(button, message));
            }
            keyboard_box.append(&row_box);
        }
        keyboard_box.set_visible(keyboard_box.first_child().is_some());
    }

    fn keyboard_button(
        &self,
        button: tdlib::types::InlineKeyboardButton,
        message: &model::Message,
    ) -> gtk::Widget {
        use tdlib::enums::InlineKeyboardButtonType as T;

        let widget = gtk::Button::builder()
            .label(&button.text)
            .tooltip_text(&button.text)
            .css_classes(["inline-keyboard-button"])
            .build();

        let chat_id = message.chat_().id();
        let message_id = message.id();
        let session = message.chat_().session_();
        match button.r#type {
            T::Url(data) => {
                // Telegram links resolve in-app; web links pass TDLib's
                // external-link check before reaching the browser.
                widget.connect_clicked(move |button| {
                    let handled = utils::ancestor::<_, ui::Session>(button)
                        .is_some_and(|session| session.open_link(&data.url));
                    if !handled {
                        open_external_link(&data.url);
                    }
                });
            }
            T::LoginUrl(data) => {
                // "Log in with Telegram": ask TDLib what the button needs
                // (`getLoginUrlInfo`), confirm with the user, then open the
                // authorized address (`getLoginUrl`).
                widget.connect_clicked(move |button| {
                    let session = session.clone();
                    let button = button.clone();
                    let (url, button_id) = (data.url.clone(), data.id);
                    utils::spawn(async move {
                        open_login_url(&button, &session, chat_id, message_id, button_id, &url)
                            .await;
                    });
                });
            }
            T::WebApp(data) => {
                // A full web-app surface is not implemented; opening in the
                // browser keeps the button useful.
                widget.connect_clicked(move |_| open_external_link(&data.url));
            }
            T::Callback(data) => {
                let payload = tdlib::enums::CallbackQueryPayload::Data(
                    tdlib::types::CallbackQueryPayloadData { data: data.data },
                );
                widget.connect_clicked(move |button| {
                    let session = session.clone();
                    let button = button.clone();
                    let payload = payload.clone();
                    utils::spawn(async move {
                        let client_id = session.client_().id();
                        match tdlib::functions::get_callback_query_answer(
                            chat_id, message_id, payload, client_id,
                        )
                        .await
                        {
                            Ok(tdlib::enums::CallbackQueryAnswer::CallbackQueryAnswer(answer)) => {
                                if !answer.url.is_empty() {
                                    open_external_link(&answer.url);
                                }
                                if answer.show_alert && !answer.text.is_empty() {
                                    utils::show_toast(&button, answer.text);
                                }
                            }
                            Err(e) => {
                                log::warn!("Callback query failed: {e:?}");
                                utils::show_toast(
                                    &button,
                                    gettext("The button is no longer available"),
                                );
                            }
                        }
                    });
                });
            }
            T::CopyText(data) => {
                let text = data.text;
                widget.connect_clicked(move |button| {
                    button.clipboard().set_text(&text);
                    utils::show_toast(button, gettext("Copied to clipboard"));
                });
            }
            T::CallbackGame => {
                widget.connect_clicked(clone!(
                    #[weak]
                    message,
                    move |button| super::game::play_game(button, &message)
                ));
            }
            T::CallbackWithPassword(_) => {
                // The 2-step verification prompt this needs is not built yet;
                // sending the callback without the password would be refused.
                widget.connect_clicked(move |button| {
                    utils::show_toast(
                        button,
                        gettext("This action requires confirmation with your password, which is not supported yet"),
                    );
                });
            }
            T::SwitchInline(data) => {
                // The bot behind the button: the one the message was sent
                // through or, in the bot's own chat, its sender.
                let bot_username = message
                    .sender()
                    .as_user()
                    .map(|user| user.username())
                    .unwrap_or_default();
                let needs_other_chat =
                    !matches!(data.target_chat, tdlib::enums::TargetChat::Current);
                widget.connect_clicked(move |button| {
                    if bot_username.is_empty() {
                        utils::show_toast(
                            button,
                            gettext("This button is not supported by your version of Strizh."),
                        );
                        return;
                    }
                    if let Some(session) = utils::ancestor::<_, ui::Session>(button) {
                        session.insert_emoji(&format!("@{bot_username} {}", data.query));
                    }
                    if needs_other_chat {
                        utils::show_toast(
                            button,
                            gettext("Choosing another chat is not supported yet, the inline query was put into this chat"),
                        );
                    }
                });
            }
            T::Buy => {
                // The button of an invoice message: pay it, or show the
                // receipt once it is paid.
                widget.connect_clicked(clone!(
                    #[weak]
                    message,
                    move |button| super::invoice::activate_invoice(button, &message)
                ));
            }
            T::User(data) => {
                widget.connect_clicked(move |button| {
                    if let Some(session) = utils::ancestor::<_, ui::Session>(button) {
                        session.show_chat_info(data.user_id);
                    }
                });
            }
        }
        widget.upcast()
    }

    fn clear_blocks(&self) {
        let Some(blocks_box) = self.imp().blocks_box.borrow().clone() else {
            return;
        };
        while let Some(child) = blocks_box.first_child() {
            blocks_box.remove(&child);
        }
        blocks_box.set_visible(false);
    }

    pub(crate) fn add_message_label_class(&self, class: &str) {
        self.imp().message_label.add_label_class(class);
    }

    pub(crate) fn set_suffix(&self, suffix: Option<&gtk::Widget>) {
        let imp = self.imp();
        let existing = imp.suffix_bin.borrow().clone();
        match (existing, suffix) {
            (Some(bin), _) => bin.set_child(suffix),
            (None, Some(_)) => {
                let bin = adw::Bin::new();
                bin.set_overflow(gtk::Overflow::Hidden);
                bin.set_child(suffix);
                self.place_in_box(&bin, BoxSlot::Suffix);
                imp.suffix_bin.replace(Some(bin));
            }
            (None, None) => {}
        }
    }

    /// Shows, updates or (with `None`) removes the link preview card of a text
    /// message: under the text, or above it when the sender chose that
    /// (`linkPreview.show_above_text`).
    pub(crate) fn set_link_preview(
        &self,
        preview: Option<(&tdlib::types::LinkPreview, &model::ClientStateSession)>,
    ) {
        let imp = self.imp();
        let existing = imp.link_preview.borrow().clone();

        let Some((preview, session)) = preview else {
            if let Some(card) = existing {
                imp.link_preview.replace(None);
                imp.box_.remove(&card);
            }
            imp.preview_below_text.set(false);
            self.update_indicators_position();
            return;
        };
        let slot = if preview.show_above_text {
            BoxSlot::PreviewAbove
        } else {
            BoxSlot::PreviewBelow
        };
        let card = existing.unwrap_or_default();
        // Not in its slot while it is placed: the neighbours are looked up
        // without it.
        imp.link_preview.replace(None);
        self.place_in_box(&card, slot);
        imp.preview_below_text.set(!preview.show_above_text);
        imp.link_preview.replace(Some(card.clone()));
        card.set_preview(preview, session);
        self.update_indicators_position();
    }

    fn update_sender_color(&self, sender_id: Option<i64>) {
        let imp = self.imp();
        let sender_label = self.ensure_sender_label();

        if let Some(old_class) = imp.sender_color_class.take() {
            sender_label.remove_css_class(&old_class);
        }

        let color_class = SENDER_COLOR_CLASSES[sender_id
            .map(|id| id as usize)
            .unwrap_or_else(|| hash_label(&sender_label.label()) as usize)
            % SENDER_COLOR_CLASSES.len()];

        sender_label.add_css_class(color_class);
        imp.sender_color_class.replace(Some(color_class.into()));
    }

    /// Places the message indicators in whichever slot suits the message's current
    /// content: on the reaction row when it has reactions (so the time sits bottom-right
    /// beside them), trailing the text when it has a caption/text, or overlaid on media
    /// otherwise. Idempotent — only reparents when the target slot actually changes.
    pub(crate) fn update_indicators_position(&self) {
        let imp = self.imp();

        // The reactions widget's own `visible` flag (set from its reaction count) — not the
        // ancestor-aware `is_visible()`, which is false while the row is still unmapped at
        // bind time and would misplace the indicators.
        let reactions = imp
            .reactions
            .borrow()
            .clone()
            .filter(|reactions| reactions.get_visible());
        let has_reactions = reactions.is_some();
        // An empty label with block widgets above it (text ending in a code block or quote)
        // still owns the indicators — its reserved trailing gutter places the time
        // bottom-right under the last block. Only an empty label with no blocks (bare media)
        // overlays them on the picture instead.
        let target = if has_reactions {
            IndicatorPlacement::Reactions
        } else if imp.preview_below_text.get() {
            IndicatorPlacement::Footer
        } else if imp.message_label.label().is_empty()
            && !imp
                .blocks_box
                .borrow()
                .as_ref()
                .is_some_and(|blocks_box| blocks_box.get_visible())
        {
            IndicatorPlacement::Overlay
        } else {
            IndicatorPlacement::Label
        };

        if imp.indicator_placement.get() == target {
            return;
        }

        match imp.indicator_placement.get() {
            IndicatorPlacement::Overlay => imp.overlay.remove_overlay(&*imp.indicators),
            IndicatorPlacement::Label => imp.message_label.set_indicators(None),
            IndicatorPlacement::Reactions => {
                if let Some(reactions) = imp.reactions.borrow().as_ref() {
                    reactions.set_indicators(None);
                }
            }
            IndicatorPlacement::Footer => {
                if let Some(footer_bin) = imp.footer_bin.borrow().as_ref() {
                    footer_bin.set_child(gtk::Widget::NONE);
                    footer_bin.set_visible(false);
                }
            }
        }

        match target {
            IndicatorPlacement::Overlay => imp.overlay.add_overlay(&*imp.indicators),
            IndicatorPlacement::Label => imp
                .message_label
                .set_indicators(Some(imp.indicators.clone())),
            IndicatorPlacement::Reactions => {
                if let Some(reactions) = &reactions {
                    reactions.set_indicators(Some(&imp.indicators));
                }
            }
            IndicatorPlacement::Footer => {
                let footer_bin = self.ensure_footer_bin();
                footer_bin.set_child(Some(&*imp.indicators));
                footer_bin.set_visible(true);
            }
        }

        imp.indicator_placement.set(target);
    }
}

fn hash_label(label: &str) -> i64 {
    let mut hasher = DefaultHasher::new();
    label.hash(&mut hasher);
    hasher.finish() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_child_goes_after_the_nearest_one_above_it() {
        // A plain text card: only the overlay and the label exist.
        let plain = [BoxSlot::Overlay, BoxSlot::Label];
        assert_eq!(slot_before(BoxSlot::Blocks, &plain), Some(BoxSlot::Overlay));
        assert_eq!(slot_before(BoxSlot::Reactions, &plain), Some(BoxSlot::Label));
        assert_eq!(slot_before(BoxSlot::Overlay, &plain), None);
    }

    #[test]
    fn creation_order_does_not_matter() {
        // The comments bar came first, the reactions later: they still go
        // between the keyboard and the bar.
        let occupied = [
            BoxSlot::Comments,
            BoxSlot::Overlay,
            BoxSlot::Keyboard,
            BoxSlot::Label,
        ];
        assert_eq!(
            slot_before(BoxSlot::Reactions, &occupied),
            Some(BoxSlot::Keyboard)
        );
        assert_eq!(
            slot_before(BoxSlot::ViewInChat, &occupied),
            Some(BoxSlot::Comments)
        );
    }

    #[test]
    fn link_preview_sits_above_or_below_the_text() {
        let occupied = [BoxSlot::Overlay, BoxSlot::Suffix, BoxSlot::Label];
        assert_eq!(
            slot_before(BoxSlot::PreviewAbove, &occupied),
            Some(BoxSlot::Suffix)
        );
        assert_eq!(
            slot_before(BoxSlot::PreviewBelow, &occupied),
            Some(BoxSlot::Label)
        );
        // The footer with the time goes under a card below the text.
        let with_card = [BoxSlot::Overlay, BoxSlot::Label, BoxSlot::PreviewBelow];
        assert_eq!(
            slot_before(BoxSlot::Footer, &with_card),
            Some(BoxSlot::PreviewBelow)
        );
    }

    #[test]
    fn header_parts_keep_their_order() {
        assert_eq!(slot_before(HeaderSlot::Sender, &[HeaderSlot::Reply]), None);
        assert_eq!(
            slot_before(HeaderSlot::Reply, &[HeaderSlot::Sender, HeaderSlot::Prefix]),
            Some(HeaderSlot::Sender)
        );
        assert_eq!(
            slot_before(HeaderSlot::Prefix, &[HeaderSlot::Sender, HeaderSlot::Reply]),
            Some(HeaderSlot::Reply)
        );
    }
}

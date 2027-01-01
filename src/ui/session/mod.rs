mod adaptive;
pub(crate) mod calls;
pub(crate) mod business;
mod chat_actions;
mod chat_menu_items;
mod contacts_window;
mod content;
mod forum;
pub(crate) mod instant_view;
mod keyboard_nav;
mod link_handler;
pub(crate) mod payments;
mod preferences_window;
pub(crate) mod premium;
mod profile;
mod row;
mod saved_messages;
mod server_prompts;
pub(crate) mod secret_chat;
pub(crate) mod settings;
mod sidebar;
pub(crate) mod stories;
mod switcher;

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;

pub(crate) use self::contacts_window::ContactsWindow;
pub(crate) use self::contacts_window::Row as ContactRow;
pub(crate) use self::content::Background;
pub(crate) use self::content::ChatActionBar;
pub(crate) use self::content::ChatHistory;
pub(crate) use self::content::ChatHistoryRow;
pub(crate) use self::content::ChatInfoWindow;
pub(crate) use self::content::Content;
pub(crate) use self::content::ContentPicker;
pub(crate) use self::content::DocumentRow;
pub(crate) use self::content::EventRow;
pub(crate) use self::content::ForwardWindow;
pub(crate) use self::content::MediaPicture;
pub(crate) use self::content::MediaViewer;
pub(crate) use self::content::MessageAlbum;
pub(crate) use self::content::MessageAudio;
pub(crate) use self::content::MessageBase;
pub(crate) use self::content::MessageBaseExt;
pub(crate) use self::content::MessageBaseImpl;
pub(crate) use self::content::MessageBubble;
pub(crate) use self::content::MessageCommentsBar;
pub(crate) use self::content::MessageDocument;
pub(crate) use self::content::MessageDocumentStatusIndicator;
pub(crate) use self::content::MessageDragPayload;
pub(crate) use self::content::MessageIndicators;
pub(crate) use self::content::MessageLabel;
pub(crate) use self::content::MessageLocation;
pub(crate) use self::content::MessageMenu;
pub(crate) use self::content::MessageMenuReactions;
pub(crate) use self::content::MessagePhoto;
pub(crate) use self::content::MessagePoll;
pub(crate) use self::content::MessageReactions;
pub(crate) use self::content::MessageReply;
pub(crate) use self::content::MessageRow;
pub(crate) use self::content::MessageSticker;
pub(crate) use self::content::MessageText;
pub(crate) use self::content::MessageVenue;
pub(crate) use self::content::MessageChecklist;
pub(crate) use self::content::MessageContact;
pub(crate) use self::content::MessageDice;
pub(crate) use self::content::MessageGame;
pub(crate) use self::content::MessageGiveaway;
pub(crate) use self::content::MessageInvoice;
pub(crate) use self::content::MessageLinkPreview;
pub(crate) use self::content::MessagePaidMedia;
pub(crate) use self::content::MessageStory;
pub(crate) use self::content::MessageVideo;
pub(crate) use self::content::MessageVideoNote;
pub(crate) use self::content::MessageViewInChatBar;
pub(crate) use self::content::MessageVoiceNote;
pub(crate) use self::content::SendMediaWindow;
pub(crate) use self::preferences_window::PreferencesWindow;
pub(crate) use self::row::Row;
pub(crate) use self::sidebar::Avatar as SidebarAvatar;
pub(crate) use self::sidebar::ChatFolderBar as SidebarChatFolderBar;
pub(crate) use self::sidebar::ChatFolderIcon as SidebarChatFolderIcon;
pub(crate) use self::sidebar::ChatFolderRow as SidebarChatFolderRow;
pub(crate) use self::sidebar::ChatFolderSelection as SidebarChatFolderSelection;
pub(crate) use self::sidebar::ChatList as SidebarChatList;
pub(crate) use self::sidebar::MiniThumbnail as SidebarMiniThumbnail;
pub(crate) use self::sidebar::Row as SidebarRow;
pub(crate) use self::sidebar::Search as SidebarSearch;
pub(crate) use self::sidebar::SearchItemRow as SidebarSearchItemRow;
pub(crate) use self::sidebar::SearchRow as SidebarSearchRow;
pub(crate) use self::sidebar::SearchSection as SidebarSearchSection;
pub(crate) use self::sidebar::SearchSectionRow as SidebarSearchSectionRow;
pub(crate) use self::sidebar::SearchSectionType as SidebarSearchSectionType;
pub(crate) use self::sidebar::Selection as SidebarSelection;
pub(crate) use self::sidebar::Sidebar;
pub(crate) use self::switcher::Switcher;
use crate::model;
use crate::types::ChatId;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

/// How long no frame must have been painted for [`Session::schedule_prebuild`]
/// to build something, and how often it looks.
const PREBUILD_QUIET: std::time::Duration = std::time::Duration::from_millis(400);
/// How many times it looks before it leaves the building to the first use
/// (two minutes).
const PREBUILD_TRIES: u32 = 300;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/mod.ui")]
    pub(crate) struct Session {
        pub(super) model: glib::WeakRef<model::ClientStateSession>,
        #[template_child]
        pub(super) split_view: TemplateChild<adw::NavigationSplitView>,
        #[template_child]
        pub(super) sidebar: TemplateChild<ui::Sidebar>,
        #[template_child]
        pub(super) content: TemplateChild<ui::Content>,
        #[template_child]
        pub(super) content_picker: TemplateChild<ui::ContentPicker>,
        #[template_child]
        pub(super) picker_pane: TemplateChild<adw::Bin>,
        /// The picker is the panel under the composer of the chat page (the
        /// one-pane layout), not the end pane of the split view.
        pub(super) picker_in_chat_page: Cell<bool>,
        /// Whether the picker's pane was on show when the layout last had a
        /// say in it (see `Session::track_picker_pane`).
        pub(super) picker_pane_shown: Cell<bool>,
        #[template_child]
        pub(super) content_picker_split: TemplateChild<adw::OverlaySplitView>,
        #[template_child]
        pub(super) sidebar_resize_handle: TemplateChild<gtk::Separator>,
        #[template_child]
        pub(super) picker_resize_handle: TemplateChild<gtk::Separator>,
        #[template_child]
        pub(super) collapse_breakpoint: TemplateChild<adw::Breakpoint>,
        #[template_child]
        pub(super) picker_breakpoint: TemplateChild<adw::Breakpoint>,
        /// The pinned widths of the two resizable panels, in pixels.
        pub(super) sidebar_width: Cell<i32>,
        pub(super) picker_width: Cell<i32>,
        pub(super) content_picker_popover: RefCell<Option<gtk::Popover>>,
        pub(super) popup_content_picker: RefCell<Option<ui::ContentPicker>>,
        pub(super) content_picker_close_timeout: RefCell<Option<glib::SourceId>>,
        /// The settings dialog, kept between its uses (see [`ui::kept`]).
        pub(super) preferences: RefCell<Option<ui::PreferencesWindow>>,
        /// The timer of [`Session::schedule_prebuild`].
        pub(super) prebuild_source: RefCell<Option<glib::SourceId>>,
        /// The frame counter at the last look of that timer, and how many
        /// looks are left.
        pub(super) prebuild_frame: Cell<i64>,
        pub(super) prebuild_tries: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Session {
        const NAME: &'static str = "Session";
        type Type = super::Session;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action("session.show-preferences", None, move |widget, _, _| {
                let preferences = match widget.imp().preferences.borrow().clone() {
                    Some(preferences) => {
                        ui::kept::hit(ui::kept::Kind::Preferences);
                        preferences
                    }
                    None => {
                        ui::kept::miss(ui::kept::Kind::Preferences);
                        widget.build_preferences()
                    }
                };
                preferences.present(Some(widget));
            });
            klass.install_action("session.new-group", None, |widget, _, _| {
                profile::present_new_chat(widget, profile::NewChatKind::Group);
            });
            klass.install_action("session.new-channel", None, |widget, _, _| {
                profile::present_new_chat(widget, profile::NewChatKind::Channel);
            });
            klass.install_action("session.new-secret-chat", None, |widget, _, _| {
                profile::present_new_chat(widget, profile::NewChatKind::SecretChat);
            });
            // Starts a secret chat with the user given by its identifier
            // (the chat list's context menu).
            klass.install_action(
                "session.new-secret-chat-with",
                Some(glib::VariantTy::INT64),
                |widget, _, param| {
                    if let Some(user_id) = param.and_then(|param| param.get::<i64>()) {
                        widget.start_secret_chat(user_id);
                    }
                },
            );
            klass.install_action("session.show-saved-messages", None, |widget, _, _| {
                if let Some(model) = widget.model() {
                    widget.select_chat(model.me_().id());
                    widget.show_chat_content();
                }
            });
            klass.install_action("session.edit-profile", None, |widget, _, _| {
                profile::present_own_profile(widget);
            });
            klass.install_action("session.show-contacts", None, move |widget, _, _| {
                let parent = widget.root().and_then(|r| r.downcast().ok());
                let contacts = ui::ContactsWindow::new(parent.as_ref(), widget.clone());

                contacts.connect_contact_activated(clone!(
                    #[weak]
                    widget,
                    move |_, user_id| {
                        widget.select_chat(user_id);
                    }
                ));

                contacts.present();
            });

            klass.add_binding_action(
                gdk::Key::F,
                gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK,
                "session.begin-chats-search",
            );
            klass.install_action("session.begin-chats-search", None, |widget, _, _| {
                widget.begin_chats_search();
            });

            klass.add_binding_action(
                gdk::Key::v,
                gdk::ModifierType::CONTROL_MASK,
                "session.paste",
            );
            klass.install_action("session.paste", None, move |widget, _, _| {
                widget.handle_paste_action();
            });
            klass.install_action("session.show-saved-topics", None, |widget, _, _| {
                widget.show_saved_messages_topics();
            });

            // Premium, Stars, gifts, business, payments and Instant View.
            klass.install_action("session.show-premium", None, |widget, _, _| {
                premium::show_premium(widget);
            });
            klass.install_action("session.show-stars", None, |widget, _, _| {
                premium::show_stars(widget);
            });
            klass.install_action("session.set-emoji-status", None, |widget, _, _| {
                premium::pick_emoji_status(widget);
            });
            klass.install_action("session.business-settings", None, |widget, _, _| {
                business::show_business_settings(widget);
            });
            klass.install_action(
                "session.send-gift",
                Some(glib::VariantTy::INT64),
                |widget, _, param| {
                    if let Some(user_id) = param.and_then(|param| param.get::<i64>()) {
                        premium::send_gift(widget, user_id);
                    }
                },
            );
            klass.install_action(
                "session.show-gifts",
                Some(glib::VariantTy::INT64),
                |widget, _, param| {
                    if let Some(chat_id) = param.and_then(|param| param.get::<i64>()) {
                        premium::show_chat_gifts(widget, chat_id);
                    }
                },
            );
            klass.install_action(
                "session.show-chat-boosts",
                Some(glib::VariantTy::INT64),
                |widget, _, param| {
                    if let Some(chat_id) = param.and_then(|param| param.get::<i64>()) {
                        premium::show_chat_boosts(widget, chat_id);
                    }
                },
            );
            klass.install_action(
                "session.show-giveaway-info",
                Some(glib::VariantTy::new("(xx)").unwrap()),
                |widget, _, param| {
                    if let Some((chat_id, message_id)) =
                        param.and_then(|param| param.get::<(i64, i64)>())
                    {
                        premium::show_giveaway_info(widget, chat_id, message_id);
                    }
                },
            );
            klass.install_action(
                "session.open-instant-view",
                Some(glib::VariantTy::STRING),
                |widget, _, param| {
                    if let Some(url) = param.and_then(|param| param.get::<String>()) {
                        instant_view::open(widget, &url);
                    }
                },
            );
            klass.install_action(
                "session.pay-invoice-message",
                Some(glib::VariantTy::new("(xx)").unwrap()),
                |widget, _, param| {
                    if let Some((chat_id, message_id)) =
                        param.and_then(|param| param.get::<(i64, i64)>())
                    {
                        payments::open_invoice_message(widget, chat_id, message_id);
                    }
                },
            );
            klass.install_action(
                "session.pay-invoice-link",
                Some(glib::VariantTy::STRING),
                |widget, _, param| {
                    if let Some(name) = param.and_then(|param| param.get::<String>()) {
                        payments::open_invoice_name(widget, name);
                    }
                },
            );
            klass.install_action(
                "session.show-payment-receipt",
                Some(glib::VariantTy::new("(xx)").unwrap()),
                |widget, _, param| {
                    if let Some((chat_id, message_id)) =
                        param.and_then(|param| param.get::<(i64, i64)>())
                    {
                        payments::open_receipt(widget, chat_id, message_id);
                    }
                },
            );
            calls::install_actions(klass);
            secret_chat::install_actions(klass);
            stories::install_actions(klass);
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Session {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ClientStateSession>("model")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "model" => self.model.set(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "model" => self.obj().model().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_resizable_panels();
            self.obj().setup_adaptive_layout();
            self.obj().setup_style_scopes();
            self.obj().setup_saved_messages_action();
            calls::setup(&self.obj());
            server_prompts::setup(&self.obj());
            self.obj().warm_history_rows();
        }

        fn dispose(&self) {
            if let Some(source) = self.content_picker_close_timeout.borrow_mut().take() {
                source.remove();
            }
            if let Some(popover) = self.content_picker_popover.borrow_mut().take() {
                popover.unparent();
            }
            self.popup_content_picker.borrow_mut().take();
            if let Some(source) = self.prebuild_source.take() {
                source.remove();
            }
            self.preferences.take();
        }
    }

    impl WidgetImpl for Session {}
    impl BinImpl for Session {}
}

glib::wrapper! {
    pub(crate) struct Session(ObjectSubclass<imp::Session>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&model::ClientStateSession> for Session {
    fn from(model: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("model", model).build()
    }
}

const SIDEBAR_MIN_WIDTH: i32 = 240;
const SIDEBAR_MAX_WIDTH: i32 = 500;
const PICKER_MIN_WIDTH: i32 = 260;
const PICKER_MAX_WIDTH: i32 = 560;

impl Session {
    /// Some time after start-up, when the chat list is there: has the
    /// history make its rows out of a text message of one of the first
    /// chats, so that the first chat opened finds them made.
    fn warm_history_rows(&self) {
        let tries = Cell::new(0u32);
        glib::timeout_add_local(
            std::time::Duration::from_millis(1500),
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    tries.set(tries.get() + 1);
                    let sample = obj.model().and_then(|session| {
                        let chats = session.main_chat_list();
                        (0..chats.n_items().min(30))
                            .filter_map(|index| chats.item(index).and_downcast::<model::ChatListItem>())
                            .filter_map(|item| item.chat().and_then(|chat| chat.last_message()))
                            .find(|message| {
                                matches!(message.content().0, tdlib::enums::MessageContent::MessageText(_))
                            })
                    });
                    match sample {
                        Some(message) => {
                            obj.imp().content.warm_rows(&message);
                            glib::ControlFlow::Break
                        }
                        None if tries.get() < 20 => glib::ControlFlow::Continue,
                        None => glib::ControlFlow::Break,
                    }
                }
            ),
        );
    }

    pub(crate) fn model(&self) -> Option<model::ClientStateSession> {
        self.imp().model.upgrade()
    }

    /// Fixes each split view's sidebar to its saved width and makes the divider handle
    /// draggable to resize it, persisting the new width.
    fn setup_resizable_panels(&self) {
        let settings = utils::PaperPlaneSettings::default();
        let imp = self.imp();

        // Chat list sidebar (start): dragging the handle right widens it.
        let sidebar_width = settings
            .int("sidebar-width")
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH) as f64;
        let split = imp.split_view.get();
        split.set_min_sidebar_width(sidebar_width);
        split.set_max_sidebar_width(sidebar_width);
        imp.sidebar_width.set(sidebar_width as i32);
        let split_apply = split.downgrade();
        let obj_weak = self.downgrade();
        self.setup_panel_resize(
            imp.sidebar_resize_handle.upcast_ref(),
            true,
            SIDEBAR_MIN_WIDTH,
            SIDEBAR_MAX_WIDTH,
            "sidebar-width",
            move |width| {
                if let Some(split) = split_apply.upgrade() {
                    split.set_min_sidebar_width(width);
                    split.set_max_sidebar_width(width);
                }
                if let Some(obj) = obj_weak.upgrade() {
                    obj.imp().sidebar_width.set(width as i32);
                    obj.update_breakpoints();
                }
            },
        );

        // Content picker (end): dragging the handle left widens it.
        let picker_width = settings
            .int("content-picker-width")
            .clamp(PICKER_MIN_WIDTH, PICKER_MAX_WIDTH) as f64;
        let picker_split = imp.content_picker_split.get();
        picker_split.set_min_sidebar_width(picker_width);
        picker_split.set_max_sidebar_width(picker_width);
        imp.picker_width.set(picker_width as i32);
        let picker_apply = picker_split.downgrade();
        let obj_weak = self.downgrade();
        let picker_reflow = imp.content_picker.downgrade();
        self.setup_panel_resize(
            imp.picker_resize_handle.upcast_ref(),
            false,
            PICKER_MIN_WIDTH,
            PICKER_MAX_WIDTH,
            "content-picker-width",
            move |width| {
                if let Some(split) = picker_apply.upgrade() {
                    split.set_min_sidebar_width(width);
                    split.set_max_sidebar_width(width);
                }
                if let Some(obj) = obj_weak.upgrade() {
                    obj.imp().picker_width.set(width as i32);
                    obj.update_breakpoints();
                }
                // The picker's own `size_allocate` override does not reliably fire for the
                // templated BoxLayout widget, so re-chunk the sticker/emoji grid to the new
                // width from here — the only place the (pinned) picker width changes.
                if let Some(picker) = picker_reflow.upgrade() {
                    picker.reflow_now();
                }
            },
        );
    }

    /// Points the two breakpoints at the widths the panes really need (see
    /// [`adaptive`]): both panels are pinned to their saved pixel widths, so a
    /// fixed threshold is wrong as soon as one of them is resized.
    fn update_breakpoints(&self) {
        let imp = self.imp();
        let (sidebar, picker) = (imp.sidebar_width.get(), imp.picker_width.get());
        let max_width = |px: i32| {
            adw::BreakpointCondition::new_length(
                adw::BreakpointConditionLengthType::MaxWidth,
                px as f64,
                adw::LengthUnit::Px,
            )
        };
        imp.collapse_breakpoint
            .set_condition(Some(&max_width(adaptive::collapse_threshold(sidebar))));
        imp.picker_breakpoint
            .set_condition(Some(&max_width(adaptive::picker_overlay_threshold(
                sidebar, picker,
            ))));
    }

    /// Keeps the phone layout in step with the split view: the `narrow` style
    /// class on the window (finger-sized targets, see the "Mobile fixes" block
    /// of the stylesheet), `low-gfx` with it (a phone GPU draws the bubbles
    /// with a hairline instead of a blurred shadow), and a content picker that
    /// is a panel under the composer instead of a pane beside the chat.
    fn setup_adaptive_layout(&self) {
        self.update_breakpoints();
        let imp = self.imp();
        imp.split_view.connect_collapsed_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.apply_adaptive_layout()
        ));
        imp.content_picker_split.connect_show_sidebar_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.track_picker_pane()
        ));
        // The panel belongs to the chat it was opened in: going back to the
        // chat list or to another chat closes it.
        imp.split_view.connect_show_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |split_view| {
                if !split_view.shows_content() {
                    obj.close_picker_panel();
                }
            }
        ));
        imp.content.connect_notify_local(
            Some("chat"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.close_picker_panel();
                }
            ),
        );
        // The window is only known once the view is in it; another account's
        // view leaving the window takes the classes with it, so re-apply
        // whenever this one comes on screen.
        self.connect_map(|obj| {
            obj.apply_adaptive_layout();
            obj.schedule_prebuild();
        });
        self.connect_unrealize(|obj| {
            obj.set_window_touch_classes(false);
            obj.drop_kept();
        });
        self.apply_adaptive_layout();
    }

    /// Makes the settings dialog and keeps it, unless keeping is off.
    fn build_preferences(&self) -> ui::PreferencesWindow {
        let _span = utils::frame_log::span("preferences.build");
        let preferences = ui::PreferencesWindow::new(self);
        if ui::kept::enabled(ui::kept::Kind::Preferences) {
            self.imp().preferences.replace(Some(preferences.clone()));
        }
        preferences
    }

    /// Lets go of what is kept for this view: the settings dialog holds the
    /// view, so the two would keep each other alive after the view left its
    /// window (a log-out, another account). Built again on the next use.
    fn drop_kept(&self) {
        let imp = self.imp();
        if let Some(source) = imp.prebuild_source.take() {
            source.remove();
        }
        if let Some(preferences) = imp.preferences.take() {
            preferences.force_close();
        }
    }

    /// Builds what the first use of an action would otherwise build inside
    /// its own frames, at a moment when nothing moves: the settings dialog
    /// and the emoji page of the picker. One of them per quiet moment, since
    /// each is a single piece of work (about 10 ms on a laptop core, several
    /// times that on a phone) that would cost frames of a scroll or of a
    /// transition. "Quiet" is no frame painted for [`PREBUILD_QUIET`]; after
    /// [`PREBUILD_TRIES`] looks without one the first use builds, as before.
    fn schedule_prebuild(&self) {
        let imp = self.imp();
        if imp.prebuild_source.borrow().is_some() || !self.has_prebuild_work() {
            return;
        }
        imp.prebuild_tries.set(PREBUILD_TRIES);
        imp.prebuild_frame.set(-1);
        let source = glib::timeout_add_local_full(
            PREBUILD_QUIET,
            glib::Priority::LOW,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    let imp = obj.imp();
                    let tries = imp.prebuild_tries.get().saturating_sub(1);
                    imp.prebuild_tries.set(tries);
                    let frame = obj
                        .frame_clock()
                        .filter(|_| obj.is_mapped())
                        .map(|clock| clock.frame_counter());
                    let quiet = frame.is_some_and(|frame| imp.prebuild_frame.replace(frame) == frame);
                    if quiet {
                        obj.prebuild_one();
                    }
                    if tries == 0 || !obj.has_prebuild_work() {
                        imp.prebuild_source.replace(None);
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                }
            ),
        );
        imp.prebuild_source.replace(Some(source));
    }

    fn has_prebuild_work(&self) -> bool {
        let imp = self.imp();
        (ui::kept::enabled(ui::kept::Kind::Preferences) && imp.preferences.borrow().is_none())
            || (ui::kept::enabled(ui::kept::Kind::Picker) && !imp.content_picker.is_emoji_built())
    }

    fn prebuild_one(&self) {
        let imp = self.imp();
        if ui::kept::enabled(ui::kept::Kind::Picker) && !imp.content_picker.is_emoji_built() {
            let _span = utils::frame_log::span("picker.prebuild");
            // The panel under the composer is as wide as this view.
            let width = if imp.picker_in_chat_page.get() {
                self.width()
            } else {
                imp.content_picker.width()
            };
            imp.content_picker.prebuild(width);
            // Without an account there is nothing to build from yet; leave
            // it to the first use rather than try again and again.
            if !imp.content_picker.is_emoji_built() {
                imp.prebuild_tries.set(0);
            }
        } else if ui::kept::enabled(ui::kept::Kind::Preferences)
            && imp.preferences.borrow().is_none()
        {
            self.build_preferences();
        }
    }

    /// Takes what is not on screen out of the style validation every touch
    /// causes (see [`ui::style_scope`]): the closed emoji and sticker panel
    /// always, and on the one-pane layout the page that is behind the other.
    fn setup_style_scopes(&self) {
        let imp = self.imp();
        if let Some(pane) = imp.picker_pane.parent() {
            ui::style_scope::hide_while_unmapped(&pane, &*imp.picker_pane);
        }
        for page in [imp.split_view.sidebar(), imp.split_view.content()]
            .into_iter()
            .flatten()
        {
            if let Some(child) = page.child() {
                ui::style_scope::hide_while_unmapped(&page, &child);
            }
        }
    }

    fn apply_adaptive_layout(&self) {
        let imp = self.imp();
        let collapsed = imp.split_view.is_collapsed();

        self.move_content_picker(collapsed);
        imp.picker_resize_handle.set_visible(!collapsed);
        // On one pane the handle would keep a strip at the screen edge that
        // swallows the start of an edge swipe on a chat row.
        imp.sidebar_resize_handle.set_visible(!collapsed);
        imp.content_picker.reflow_now();

        let (has_touch, has_pointer) = self
            .display()
            .default_seat()
            .map(|seat| {
                let capabilities = seat.capabilities();
                (
                    capabilities.contains(gdk::SeatCapabilities::TOUCH),
                    capabilities.contains(gdk::SeatCapabilities::POINTER),
                )
            })
            .unwrap_or((false, true));
        self.set_window_touch_classes(adaptive::wants_touch_density(
            collapsed,
            has_touch,
            has_pointer,
        ));
    }

    /// Remembers whether the picker's pane is open, for the move into the
    /// chat page. The split view cannot be asked then: it hides its pane by
    /// itself as soon as it collapses, which is before the session hears
    /// that the layout is down to one pane.
    fn track_picker_pane(&self) {
        let imp = self.imp();
        let split = imp.content_picker_split.get();
        if split.shows_sidebar() || !split.is_collapsed() {
            imp.picker_pane_shown.set(split.shows_sidebar());
            return;
        }
        // Hidden while collapsed: by that collapse on the way to one pane
        // (the picker then carries on in the chat page), or for good, with
        // two panes left. Which one shows once the breakpoint is through.
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                let imp = obj.imp();
                if !imp.split_view.is_collapsed() && !imp.content_picker_split.shows_sidebar() {
                    imp.picker_pane_shown.set(false);
                }
            }
        ));
    }

    /// Puts the content picker where the layout wants it: under the composer
    /// of the chat page on one pane (a page of its own there would hide the
    /// chat and the message being written), in the end pane otherwise. An
    /// open picker stays open across the move.
    fn move_content_picker(&self, into_chat_page: bool) {
        let imp = self.imp();
        if imp.picker_in_chat_page.get() == into_chat_page {
            return;
        }
        let was_panel_open = self.close_picker_panel();
        imp.picker_in_chat_page.set(into_chat_page);
        let picker = imp.content_picker.get();
        let split = imp.content_picker_split.get();
        // The pane is empty on one pane: an edge swipe must not reveal it.
        split.set_enable_show_gesture(!into_chat_page);
        if into_chat_page {
            let open = imp.picker_pane_shown.get();
            split.set_show_sidebar(false);
            imp.picker_pane.set_child(gtk::Widget::NONE);
            picker.set_bottom_panel(true);
            picker.set_visible(false);
            imp.content.set_picker_panel(Some(picker.upcast_ref()));
            if open {
                self.open_picker_panel();
            }
        } else {
            imp.content.set_picker_panel(None);
            picker.set_bottom_panel(false);
            picker.set_visible(true);
            imp.picker_pane.set_child(Some(&picker));
            split.set_show_sidebar(was_panel_open);
            imp.picker_pane_shown.set(was_panel_open);
        }
    }

    fn is_picker_panel_open(&self) -> bool {
        let imp = self.imp();
        imp.picker_in_chat_page.get() && imp.content_picker.is_visible()
    }

    /// Shows the picker under the composer. It stands in for the on-screen
    /// keyboard, so the focus leaves the message entry (which is what makes
    /// the shell hide the keyboard); the entry keeps its cursor for what the
    /// picker inserts.
    fn open_picker_panel(&self) {
        let imp = self.imp();
        if !imp.picker_in_chat_page.get() || imp.content.chat().is_none() {
            return;
        }
        if !imp.content_picker.is_visible() {
            imp.content.set_picker_panel_open(true);
            imp.content_picker.set_visible(true);
            imp.content_picker.refresh();
        }
        if !imp.content_picker.grab_panel_focus()
            && let Some(root) = self.root()
        {
            root.set_focus(gtk::Widget::NONE);
        }
    }

    /// Hides the picker panel of the one-pane layout; returns whether it
    /// was open.
    pub(crate) fn close_picker_panel(&self) -> bool {
        let imp = self.imp();
        if !self.is_picker_panel_open() {
            return false;
        }
        imp.content_picker.set_visible(false);
        imp.content.set_picker_panel_open(false);
        true
    }

    pub(crate) fn message_entry_backspace(&self) {
        self.imp().content.message_entry_backspace();
    }

    fn set_window_touch_classes(&self, touch: bool) {
        let Some(root) = self.root() else {
            return;
        };
        for class in ["narrow", "low-gfx"] {
            if touch {
                root.add_css_class(class);
            } else {
                root.remove_css_class(class);
            }
        }
    }

    /// Wires a resizable panel divider. `from_start` is true for a sidebar on the left
    /// (width grows as the handle moves right) and false for one on the right.
    ///
    /// The width is tracked live during the drag. The handle sits inside the panel it
    /// resizes, so naively using the drag offset would feed back into itself and
    /// flicker; instead the pointer is projected into this widget's own (stable)
    /// coordinate space each frame with `compute_point`, which cancels the handle's
    /// movement out exactly, giving smooth live resizing.
    fn setup_panel_resize(
        &self,
        handle: &gtk::Widget,
        from_start: bool,
        min: i32,
        max: i32,
        key: &'static str,
        apply: impl Fn(f64) + 'static,
    ) {
        handle.set_cursor_from_name(Some("col-resize"));

        let drag = gtk::GestureDrag::new();
        let min = min as f64;
        let max = max as f64;
        let last_width = Rc::new(Cell::new(0));

        drag.connect_drag_begin(clone!(
            #[weak]
            handle,
            move |_, _, _| handle.add_css_class("dragging")
        ));
        drag.connect_drag_update(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            handle,
            #[strong]
            last_width,
            move |gesture, offset_x, offset_y| {
                let Some((start_x, start_y)) = gesture.start_point() else {
                    return;
                };
                let point =
                    graphene::Point::new((start_x + offset_x) as f32, (start_y + offset_y) as f32);
                let Some(point) = handle.compute_point(&obj, &point) else {
                    return;
                };
                let pointer_x = point.x() as f64;
                let width = if from_start {
                    pointer_x
                } else {
                    obj.width() as f64 - pointer_x
                }
                .clamp(min, max);
                last_width.set(width as i32);
                apply(width);
            }
        ));
        drag.connect_drag_end(clone!(
            #[weak]
            handle,
            #[strong]
            last_width,
            move |_, _, _| {
                handle.remove_css_class("dragging");
                if last_width.get() > 0 {
                    let _ = utils::PaperPlaneSettings::default().set_int(key, last_width.get());
                }
            }
        ));
        handle.add_controller(drag);
    }

    /// Opens the chat `id`: selects it in the sidebar and reveals the chat
    /// page, which on a collapsed (phone) layout is not on screen while the
    /// chat list is. Every programmatic open (contacts, profiles,
    /// notifications, links, stories, search results) goes through here.
    pub(crate) fn select_chat(&self, id: ChatId) {
        match self.model().unwrap().try_chat(id) {
            Some(chat) => {
                self.imp().sidebar.set_selected_chat(Some(&chat));
                self.show_chat_content();
            }
            None => utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let model = obj.model().unwrap();
                    if id > 0 {
                        // Positive ids are private chats: create (or ensure)
                        // one before selecting.
                        match tdlib::functions::create_private_chat(id, true, model.client_().id())
                            .await
                        {
                            Ok(tdlib::enums::Chat::Chat(data)) => {
                                let chat = model.try_chat(data.id);
                                obj.imp().sidebar.set_selected_chat(chat.as_ref());
                                if chat.is_some() {
                                    obj.show_chat_content();
                                }
                            }
                            Err(e) => log::warn!("Failed to create private chat: {e:?}"),
                        }
                        return;
                    }
                    // Groups and channels can be referenced by id without ever
                    // appearing in a chat list (a discussion group reached from
                    // the Replies bot): `createPrivateChat` would reject them,
                    // so materialize the chat through `getChat` instead.
                    if let Some(chat) = model.chat_or_fetch(id).await {
                        obj.imp().sidebar.set_selected_chat(Some(&chat));
                        obj.show_chat_content();
                    }
                }
            )),
        }
    }

    /// Switches to `chat_id` remembering the currently open chat as the place to
    /// return to: the header shows a back arrow until the user navigates away
    /// normally. Used by jumps that originate inside a chat (the chat info
    /// window's open row, forward headers, avatar popovers).
    pub(crate) fn select_chat_with_return(&self, chat_id: ChatId) {
        if let Some(current) = self.imp().content.chat()
            && current.id() != chat_id
        {
            self.imp().content.arm_return_to(current.id(), chat_id);
        }
        self.select_chat(chat_id);
    }

    /// Switches to `chat_id` (remembering the current chat for the back arrow)
    /// and reveals `message_id` there once the history has loaded. Used by the
    /// "View in Chat" affordance and cross-chat reply quotes.
    pub(crate) fn select_chat_and_reveal(&self, chat_id: ChatId, message_id: MessageId) {
        self.imp().content.arm_reveal(chat_id, message_id);
        self.select_chat_with_return(chat_id);
    }

    /// Switches to `channel` and opens the comment thread of `post`, revealing
    /// `comment` inside it when given. When the channel is already on screen,
    /// the thread opens in place (no switch would fire).
    pub(crate) fn select_chat_and_open_thread(
        &self,
        channel: ChatId,
        post: MessageId,
        comment: Option<MessageId>,
    ) {
        if self
            .imp()
            .content
            .chat()
            .is_some_and(|chat| chat.id() == channel)
        {
            self.imp().content.jump_to_thread(post, comment);
            self.show_chat_content();
            return;
        }
        // Warm the anchor post in TDLib's cache while the UI switches: the
        // thread fetch in `jump_to_thread` would otherwise race the server
        // round trip and fall back to the plain channel view.
        if let Some(session) = self.model() {
            let weak = session.clone();
            utils::spawn(async move {
                if let Some(chat) = weak.chat_or_fetch(channel).await {
                    let _ = chat.fetch_message(post).await;
                }
            });
        }
        self.imp().content.arm_open_thread(channel, post, comment);
        self.select_chat_with_return(channel);
    }

    /// Switches to the forum `chat_id` and opens topic `forum_topic_id`,
    /// revealing `message_id` inside it when given. An already-open forum
    /// switches topics in place.
    pub(crate) fn select_chat_open_topic(
        &self,
        chat_id: ChatId,
        forum_topic_id: i32,
        message_id: Option<MessageId>,
    ) {
        let imp = self.imp();
        if imp.content.chat().is_some_and(|chat| chat.id() == chat_id) {
            if let Some(chat) = imp.content.chat() {
                imp.content.open_topic(&chat, forum_topic_id, message_id);
            }
            self.show_chat_content();
            return;
        }
        imp.content
            .arm_open_topic(chat_id, forum_topic_id, message_id);
        self.select_chat_with_return(chat_id);
    }

    /// Opens the chat holding the original of a mirrored message (the "View in
    /// Chat" bar and cross-chat reply quotes). When the original turns out to
    /// be a channel comment — its reply chain leads to the post's anchor mirror
    /// in the discussion group — the thread itself is opened and the comment
    /// revealed, matching tdesktop; otherwise the message is simply revealed in
    /// its chat.
    pub(crate) fn open_message_origin(&self, chat_id: ChatId, message_id: MessageId) {
        let Some(session) = self.model() else {
            return;
        };
        let weak = self.downgrade();
        utils::spawn(async move {
            let resolved = resolve_thread_origin(&session, chat_id, message_id).await;
            let Some(obj) = weak.upgrade() else {
                return;
            };
            match resolved {
                Some((channel, post, comment)) => {
                    obj.select_chat_and_open_thread(channel, post, comment)
                }
                None => {
                    // Not a thread: reveal at the message's forward source
                    // (the mirror itself has no origin to jump to).
                    let target = session
                        .try_chat(chat_id)
                        .and_then(|chat| chat.message(message_id))
                        .and_then(|message| message.forward_info()?.view_in_chat(chat_id))
                        .unwrap_or((chat_id, message_id));
                    obj.select_chat_and_reveal(target.0, target.1);
                }
            }
        });
    }

    /// Opens the chat info window for `chat_id`, creating the private chat first
    /// when needed. Mention links use this instead of jumping straight into the
    /// chat, so the current conversation is never left by surprise.
    pub(crate) fn show_chat_info(&self, chat_id: ChatId) {
        let Some(model) = self.model() else {
            log::warn!("show_chat_info: no session model");
            return;
        };
        if let Some(chat) = model.try_chat(chat_id) {
            self.present_chat_info(&chat);
            return;
        }
        let client_id = model.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::create_private_chat(chat_id, true, client_id).await {
                    Ok(tdlib::enums::Chat::Chat(chat)) => {
                        let model = obj.model().unwrap();
                        match model.try_chat(chat.id) {
                            Some(chat) => obj.present_chat_info(&chat),
                            None => obj.select_chat(chat_id),
                        }
                    }
                    Err(e) => utils::show_toast(&obj, e.message),
                }
            }
        ));
    }

    /// Creates a secret chat with `user_id` and opens it.
    pub(crate) fn start_secret_chat(&self, user_id: i64) {
        let Some(model) = self.model() else {
            return;
        };
        let client_id = model.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::create_new_secret_chat(user_id, client_id).await {
                    Ok(tdlib::enums::Chat::Chat(chat)) => {
                        if model.chat_or_fetch(chat.id).await.is_some() {
                            obj.select_chat(chat.id);
                            obj.show_chat_content();
                        }
                    }
                    Err(e) => utils::show_toast(&obj, e.message),
                }
            }
        ));
    }

    fn present_chat_info(&self, chat: &model::Chat) {
        let parent = self.root().and_then(|r| r.downcast().ok());
        ui::ChatInfoWindow::new(&parent, chat).present();
    }

    pub(crate) fn handle_paste_action(&self) {
        self.imp().content.handle_paste_action();
    }

    /// Jumps the open chat's history to its newest message (used when the user
    /// re-activates the already-selected chat).
    pub(crate) fn scroll_content_to_latest(&self) {
        self.imp().content.scroll_history_to_latest();
    }

    /// Opens a forum topic window in the content (sidebar topic row activation).
    pub(crate) fn open_topic(&self, chat: &model::Chat, forum_topic_id: i32) {
        self.imp().content.open_topic(chat, forum_topic_id, None);
    }

    /// Reveals the content (chat) page. On a collapsed (mobile) layout this navigates
    /// away from the chat-list sidebar; when expanded both are already visible, so it
    /// has no visible effect.
    pub(crate) fn show_chat_content(&self) {
        self.imp().split_view.set_show_content(true);
    }

    /// Opens the content-picker sidebar on the sticker tab, showing a single sticker
    /// pack (triggered by "Show Sticker Pack" in a sticker message's menu).
    pub(crate) fn show_sticker_pack(&self, set_id: i64) {
        if self.imp().picker_in_chat_page.get() {
            // The message menu that asks for this gives the focus back to
            // whatever had it when it closes; open after that, or a focused
            // message entry would close the panel again.
            glib::idle_add_local_once(clone!(
                #[weak(rename_to = obj)]
                self,
                move || obj.open_picker_panel()
            ));
        } else {
            self.imp().content_picker_split.set_show_sidebar(true);
        }
        self.imp().content_picker.show_sticker_pack(set_id);
    }

    pub(crate) fn toggle_content_picker_sidebar(&self) {
        if self.imp().picker_in_chat_page.get() {
            // The emoji button is the keyboard button while the panel is
            // open: closing by it goes back to typing.
            if self.close_picker_panel() {
                self.imp().content.focus_message_entry();
            } else {
                self.open_picker_panel();
            }
            return;
        }
        let split = &self.imp().content_picker_split;
        let show = !split.shows_sidebar();
        split.set_show_sidebar(show);
        if show {
            self.imp().content_picker.refresh();
        }
    }

    pub(crate) fn show_content_picker_popup(&self, anchor: &gtk::Image) {
        // The hover popover is a stand-in for the picker sidebar; when that sidebar is
        // already visible (side-by-side or as its own overlay), don't stack a popover on it.
        // Nor on one pane, where the picker is the panel under the composer
        // and a touch on the emoji button also counts as the pointer entering.
        if self.imp().content_picker_split.shows_sidebar() || self.imp().picker_in_chat_page.get() {
            return;
        }
        self.cancel_content_picker_close();
        let popover = self.content_picker_popover(anchor);
        if let Some(picker) = &*self.imp().popup_content_picker.borrow() {
            picker.set_property("chat", self.imp().content.chat());
            picker.refresh();
        }
        popover.popup();
    }

    pub(crate) fn schedule_content_picker_close(&self) {
        self.cancel_content_picker_close();
        let source = glib::timeout_add_local_once(
            std::time::Duration::from_millis(180),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().content_picker_close_timeout.borrow_mut().take();
                    if let Some(popover) = &*obj.imp().content_picker_popover.borrow() {
                        popover.popdown();
                    }
                }
            ),
        );
        *self.imp().content_picker_close_timeout.borrow_mut() = Some(source);
    }

    fn cancel_content_picker_close(&self) {
        if let Some(source) = self.imp().content_picker_close_timeout.borrow_mut().take() {
            source.remove();
        }
    }

    fn content_picker_popover(&self, anchor: &gtk::Image) -> gtk::Popover {
        if let Some(popover) = &*self.imp().content_picker_popover.borrow() {
            return popover.clone();
        }
        let popover = gtk::Popover::builder()
            .has_arrow(true)
            .autohide(false)
            .position(gtk::PositionType::Top)
            .build();
        let picker: ui::ContentPicker = glib::Object::builder()
            .property("session", self.model())
            .property("chat", self.imp().content.chat())
            .build();
        picker.set_size_request(360, 540);
        popover.set_child(Some(&picker));
        popover.set_parent(anchor);
        picker.connect_content_picked(clone!(
            #[weak]
            popover,
            move |_| popover.popdown()
        ));
        let motion = gtk::EventControllerMotion::new();
        motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        motion.connect_enter(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| obj.cancel_content_picker_close()
        ));
        motion.connect_leave(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.schedule_content_picker_close()
        ));
        popover.add_controller(motion);
        let picker_motion = gtk::EventControllerMotion::new();
        picker_motion.set_propagation_phase(gtk::PropagationPhase::Capture);
        picker_motion.connect_enter(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| obj.cancel_content_picker_close()
        ));
        picker_motion.connect_leave(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.schedule_content_picker_close()
        ));
        picker.add_controller(picker_motion);
        let picker_press = gtk::GestureClick::new();
        picker_press.set_propagation_phase(gtk::PropagationPhase::Capture);
        picker_press.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, _, _| {
                obj.cancel_content_picker_close();
                gesture.set_state(gtk::EventSequenceState::Denied);
            }
        ));
        picker.add_controller(picker_press);
        *self.imp().popup_content_picker.borrow_mut() = Some(picker);
        *self.imp().content_picker_popover.borrow_mut() = Some(popover.clone());
        popover
    }

    pub(crate) fn insert_emoji(&self, emoji: &str) {
        self.imp().content.insert_emoji(emoji);
    }

    pub(crate) fn insert_custom_emoji(&self, emoji: &str, custom_emoji_id: i64) {
        self.imp()
            .content
            .insert_custom_emoji(emoji, custom_emoji_id);
    }

    pub(crate) fn begin_chats_search(&self) {
        let imp = self.imp();
        imp.split_view.set_show_content(false);
        imp.sidebar.begin_chats_search();
    }

    /// Window-level Escape inside the chat area (the sidebar keeps its own
    /// plans for the key — see the caller). After the content ran its ladder,
    /// a closed chat on a collapsed layout returns to the chat list.
    pub(crate) fn handle_escape(&self) -> bool {
        let imp = self.imp();
        if self.close_picker_panel() {
            return true;
        }
        let consumed = imp.content.handle_escape();
        if consumed && imp.content.chat().is_none() && imp.split_view.is_collapsed() {
            imp.split_view.set_show_content(false);
        }
        consumed
    }
}

/// Resolve the "View in Chat" target of a message mirrored in the Replies
/// chat. A post mirror is sent on behalf of the channel and carries the post
/// as its forward source. A comment mirror is sent by its author and carries
/// the comment (inside the discussion group) as its source; the thread's post
/// is found by walking the comment's reply chain *inside that discussion* up
/// to the anchor, which mirrors the channel post. Returns
/// `(channel, post, comment)` — `comment` set only when the jump started from
/// a comment, so the thread reveals it.
async fn resolve_thread_origin(
    session: &model::ClientStateSession,
    chat_id: ChatId,
    message_id: MessageId,
) -> Option<(ChatId, MessageId, Option<MessageId>)> {
    let chat = session.chat_or_fetch(chat_id).await?;
    let first = chat.fetch_message(message_id).await.ok()?;
    let (src_chat, src_msg) = first.forward_info().and_then(|info| info.source_ids())?;
    if src_chat == chat_id {
        return None;
    }
    if matches!(first.sender(), model::MessageSender::Chat(sender) if sender.id() == src_chat) {
        return Some((src_chat, src_msg, None));
    }
    // A comment: its chain — and the anchor it replies to — live in the
    // discussion group, not in Replies. Reply targets in practice point
    // straight at the anchor; the loop also covers nested discussions.
    let discussion = session.chat_or_fetch(src_chat).await?;
    let mut current = src_msg;
    for _ in 0..10 {
        let Ok(message) = discussion.fetch_message(current).await else {
            return None;
        };
        let next = match message.reply_to().map(|reply| reply.0) {
            Some(tdlib::enums::MessageReplyTo::Message(data))
                if data.chat_id == src_chat || data.chat_id == 0 =>
            {
                data.message_id
            }
            _ => break,
        };
        if next == 0 || next == current {
            break;
        }
        current = next;
    }
    let anchor = discussion.fetch_message(current).await.ok()?;
    let (channel, post) = anchor.forward_info().and_then(|info| info.source_ids())?;
    if channel == src_chat {
        return None;
    }
    Some((channel, post, Some(src_msg)))
}

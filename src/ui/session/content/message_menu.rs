use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_noop;
use crate::model;
use crate::ui;
use crate::utils;

/// At or below this window width (the narrowest layout breakpoint of the
/// app) the menu is presented as a bottom sheet instead of a popover, as the
/// mobile clients do.
const SHEET_MAX_WINDOW_WIDTH: i32 = 560;

/// Whether a window `width` wide gets the bottom sheet.
fn uses_sheet(width: i32) -> bool {
    width > 0 && width <= SHEET_MAX_WINDOW_WIDTH
}

/// One icon+label row of the context menu, bound to a `message-row.*` action.
struct MenuEntry {
    action: &'static str,
    icon: &'static str,
    label: &'static str,
    destructive: bool,
}

/// The primary section of message actions. `Add Reaction` is intentionally absent
/// — the reactions bar above the menu (and its chevron to the full picker) fully
/// replaces it.
const PRIMARY: &[MenuEntry] = &[
    MenuEntry {
        action: "message-row.reply",
        icon: "mail-reply-sender-symbolic",
        label: gettext_noop("Reply"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.forward",
        icon: "mail-forward-symbolic",
        label: gettext_noop("Forward"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.select",
        icon: "checkbox-checked-symbolic",
        label: gettext_noop("Select"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.copy",
        icon: "edit-copy-symbolic",
        label: gettext_noop("Copy Text"),
        destructive: false,
    },
    // Message text is not selectable until this is picked (a selectable
    // label would take the touch that scrolls the list).
    MenuEntry {
        action: "message-row.select-text",
        icon: "edit-select-all-symbolic",
        label: gettext_noop("Select Text"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.copy-link",
        icon: "chain-link-symbolic",
        label: gettext_noop("Copy Link"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.pin",
        icon: "view-pin-symbolic",
        label: gettext_noop("Pin"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.unpin",
        icon: "pin-crossed-symbolic",
        label: gettext_noop("Unpin"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.edit",
        icon: "edit-symbolic",
        label: gettext_noop("Edit"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.open",
        icon: "find-location-symbolic",
        label: gettext_noop("Open"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.show-sticker-pack",
        icon: "emoji-symbols-symbolic",
        label: gettext_noop("Show Sticker Pack"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.resend",
        icon: "view-refresh-symbolic",
        label: gettext_noop("Resend"),
        destructive: false,
    },
    MenuEntry {
        action: "message-row.delete-album-member",
        icon: "user-trash-symbolic",
        label: gettext_noop("Remove from Album"),
        destructive: true,
    },
    MenuEntry {
        action: "message-row.revoke-delete",
        icon: "user-trash-symbolic",
        label: gettext_noop("Delete for Everyone"),
        destructive: true,
    },
    MenuEntry {
        action: "message-row.delete",
        icon: "user-trash-symbolic",
        label: gettext_noop("Delete for Me"),
        destructive: true,
    },
];

/// Which message-dependent label an [`ExtraEntry`] row shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ExtraKind {
    /// A fixed label; visibility decided synchronously from the message.
    Plain,
    /// "N Seen" / "Read …": hidden until the asynchronous lookup answers.
    Viewers,
    /// Shown once `messageProperties.can_report_chat` is known to be true.
    Report,
    /// Shown while part of the message's text is selected in its bubble.
    Quote,
    /// "Stop Poll": an open poll the user may edit
    /// (`messageProperties.can_be_edited`).
    StopPoll,
    /// "Add to Favorites" / "Remove from Favorites" of a sticker message,
    /// labelled once `getFavoriteStickers` answers.
    FavoriteSticker,
}

/// A menu row that is not backed by a `message-row.*` action: it carries its
/// own visibility predicate and handler over the menu's current message (the
/// album member under the pointer, else the row's primary message). `anchor`
/// is the message widget the menu was opened on — toasts, dialogs and popovers
/// attach to it because the menu itself is already closing.
#[derive(Debug)]
struct ExtraEntry {
    kind: ExtraKind,
    icon: &'static str,
    label: &'static str,
    destructive: bool,
    visible: fn(&model::Message) -> bool,
    activate: fn(&MessageMenu, &gtk::Widget, &model::Message),
}

fn media_file_of(message: &model::Message) -> Option<tdlib::types::File> {
    super::media::actions::message_media_file(&message.content().0, message.id())
        .map(|(file, _)| file)
}

/// Whether reactions of `message` can be listed per user: there are some and
/// the chat is not a channel (channels only expose anonymous counts).
fn can_list_reactors(message: &model::Message) -> bool {
    if message.interaction_info().reactions().n_items() == 0 {
        return false;
    }
    !matches!(
        message.chat_().chat_type(),
        model::ChatType::Supergroup(ref supergroup) if supergroup.is_channel()
    )
}

/// The text selected in the bubble of `row`, as the fragment and where it
/// starts in its label (UTF-16 code units): what
/// `chat-action-bar.reply-with-quote` takes after the message id.
fn selected_fragment(row: &ui::MessageRow) -> Option<(String, i32)> {
    let mut fragment = None;
    utils::for_each_descendant::<_, gtk::Label>(row, &mut |label| {
        if fragment.is_some() {
            return;
        }
        let Some((start, end)) = label.selection_bounds().filter(|(start, end)| start < end)
        else {
            return;
        };
        let text = label.text();
        let before: String = text.chars().take(start as usize).collect();
        let selected: String = text
            .chars()
            .skip(start as usize)
            .take((end - start) as usize)
            .collect();
        if !selected.trim().is_empty() {
            fragment = Some((selected, utils::compose::utf16_len(&before)));
        }
    });
    fragment
}

/// Entries added after the non-destructive [`PRIMARY`] rows.
const EXTRA: &[ExtraEntry] = &[
    ExtraEntry {
        kind: ExtraKind::Quote,
        icon: "mail-reply-sender-symbolic",
        label: gettext_noop("Quote"),
        destructive: false,
        visible: |_| false,
        activate: |menu, anchor, message| {
            let fragment = menu.imp().quote.take();
            if let Some((text, position)) = fragment
                && let Some(history) = utils::ancestor::<_, ui::ChatHistory>(anchor)
            {
                history.reply_with_quote(message.id(), &text, position);
            }
        },
    },
    ExtraEntry {
        kind: ExtraKind::Viewers,
        icon: "view-reveal-symbolic",
        label: gettext_noop("Seen"),
        destructive: false,
        visible: |_| false,
        activate: |menu, anchor, message| {
            let viewers = menu.imp().viewers.borrow().clone();
            if let Some(viewers) = viewers {
                super::message_menu_people::show_viewers(anchor, message, viewers);
            }
        },
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "emoji-people-symbolic",
        label: gettext_noop("Reactions"),
        destructive: false,
        visible: can_list_reactors,
        activate: |_, anchor, message| {
            super::message_menu_people::show_reactors(anchor, message, None)
        },
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "document-save-as-symbolic",
        label: gettext_noop("Save As…"),
        destructive: false,
        // Not for protected content (`message.can_be_saved`).
        visible: |message| message.can_be_saved() && media_file_of(message).is_some(),
        activate: |_, anchor, message| super::media::actions::save_as(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "image-x-generic-symbolic",
        label: gettext_noop("Copy Image"),
        destructive: false,
        visible: |message| {
            message.can_be_saved()
                && super::media::actions::has_copyable_image(&message.content().0)
        },
        activate: |_, anchor, message| super::media::actions::copy_image(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "starred-symbolic",
        label: gettext_noop("Save to GIFs"),
        destructive: false,
        visible: |message| {
            super::message_menu_actions::message_animation_file_id(&message.content().0).is_some()
        },
        activate: |_, anchor, message| super::message_menu_actions::save_to_gifs(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "folder-open-symbolic",
        label: gettext_noop("Show in Folder"),
        destructive: false,
        // Only for files already on disk: revealing must not start a download.
        visible: |message| {
            message.can_be_saved()
                && media_file_of(message).is_some_and(|file| {
                    file.local.is_downloading_completed && !file.local.path.is_empty()
                })
        },
        activate: |_, anchor, message| super::media::actions::show_in_folder(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::Plain,
        icon: "preferences-desktop-locale-symbolic",
        label: gettext_noop("Translate"),
        destructive: false,
        // `translateMessageText` must not be used in secret chats.
        visible: |message| {
            !matches!(message.chat_().chat_type(), model::ChatType::Secret(_))
                && super::message_menu_actions::has_translatable_text(&message.content().0)
        },
        activate: |_, anchor, message| super::message_menu_actions::translate(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::FavoriteSticker,
        icon: "starred-symbolic",
        label: gettext_noop("Add to Favorites"),
        destructive: false,
        visible: |_| false,
        activate: |menu, anchor, message| {
            if let Some(file_id) =
                super::message_menu_actions::message_sticker_file_id(&message.content().0)
            {
                super::message_menu_actions::set_sticker_favorite(
                    anchor,
                    file_id,
                    message.chat_().session_().client_().id(),
                    !menu.imp().sticker_is_favorite.get(),
                );
            }
        },
    },
    ExtraEntry {
        kind: ExtraKind::StopPoll,
        icon: "media-playback-stop-symbolic",
        label: gettext_noop("Stop Poll"),
        destructive: false,
        visible: |_| false,
        activate: |_, anchor, message| super::message_menu_actions::stop_poll(anchor, message),
    },
    ExtraEntry {
        kind: ExtraKind::Report,
        icon: "dialog-warning-symbolic",
        label: gettext_noop("Report"),
        destructive: true,
        visible: |_| false,
        activate: |_, anchor, message| super::message_menu_actions::report(anchor, message),
    },
];

/// Development-only tools, shown below a separator.
const SECONDARY: &[MenuEntry] = &[MenuEntry {
    action: "message-row.copy-debug",
    icon: "view-reveal-symbolic",
    label: gettext_noop("Copy Debug Entry"),
    destructive: false,
}];

mod imp {
    use std::cell::Cell;
    use std::cell::OnceCell;
    use std::cell::RefCell;

    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MessageMenu {
        pub(super) reactions: OnceCell<ui::MessageMenuReactions>,
        /// The menu's content (reactions bar + card): the popover's child,
        /// lent to the bottom sheet while that is open.
        pub(super) container: OnceCell<gtk::Box>,
        /// The open bottom sheet and the scroller holding the content in it.
        pub(super) sheet: RefCell<Option<(adw::Dialog, gtk::ScrolledWindow)>>,
        pub(super) separator: OnceCell<gtk::Separator>,
        /// Each menu row, keyed by its action, so visibility can be recomputed per
        /// message at popup time.
        pub(super) rows: RefCell<Vec<(&'static str, gtk::Button)>>,
        /// Set while the menu closes to hand off to the full reaction picker, so its
        /// close handler keeps the message spotlight instead of clearing it.
        pub(super) handoff: Cell<bool>,
        /// The [`EXTRA`] rows with their labels, in table order.
        pub(super) extra_rows: RefCell<Vec<(&'static ExtraEntry, gtk::Button, gtk::Label)>>,
        /// The message the extra rows act on: set on every `rebind`.
        pub(super) target: RefCell<Option<model::Message>>,
        /// Bumped on every `rebind`, so a late properties/viewers reply for the
        /// previously bound message is dropped (the menu is a shared singleton).
        pub(super) generation: Cell<u64>,
        /// The `getMessageViewers` result behind the "N Seen" row.
        pub(super) viewers: RefCell<Option<Vec<tdlib::types::MessageViewer>>>,
        /// The selected fragment behind the "Quote" row (text, position).
        pub(super) quote: RefCell<Option<(String, i32)>>,
        /// Whether the bound sticker message's sticker is a favourite one.
        pub(super) sticker_is_favorite: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageMenu {
        const NAME: &'static str = "PaplMessageMenu";
        type Type = super::MessageMenu;
        type ParentType = gtk::Popover;
    }

    impl ObjectImpl for MessageMenu {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_has_arrow(false);
            obj.add_css_class("message-menu");

            let container = gtk::Box::new(gtk::Orientation::Vertical, 6);

            let reactions: ui::MessageMenuReactions = glib::Object::new();
            reactions.set_menu(&obj);
            container.append(&reactions);
            let _ = self.reactions.set(reactions);

            let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
            card.add_css_class("message-menu-card");

            let mut rows = self.rows.borrow_mut();
            let mut extras_placed = false;
            for entry in PRIMARY {
                // The extra rows sit between the regular and the destructive ones.
                if entry.destructive && !extras_placed {
                    extras_placed = true;
                    let mut extra_rows = self.extra_rows.borrow_mut();
                    for extra in EXTRA {
                        let (button, label) = obj.build_extra_row(extra);
                        card.append(&button);
                        extra_rows.push((extra, button, label));
                    }
                }
                let button = obj.build_row(entry);
                card.append(&button);
                rows.push((entry.action, button));
            }

            let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
            separator.add_css_class("message-menu-separator");
            card.append(&separator);
            let _ = self.separator.set(separator);

            for entry in SECONDARY {
                let button = obj.build_row(entry);
                card.append(&button);
                rows.push((entry.action, button));
            }
            drop(rows);

            container.append(&card);
            obj.set_child(Some(&container));
            let _ = self.container.set(container);

            // Undo the spotlight dimming applied when the menu was popped (see
            // `ChatHistory::highlight_message_for_menu`). The menu is still parented under
            // the history at close time, so its ancestor is reachable here.
            obj.connect_closed(|menu| menu.on_closed());
        }

        fn dispose(&self) {
            if let Some((sheet, _)) = self.sheet.take() {
                sheet.force_close();
            }
        }
    }

    impl WidgetImpl for MessageMenu {}
    impl PopoverImpl for MessageMenu {}
}

glib::wrapper! {
    pub(crate) struct MessageMenu(ObjectSubclass<imp::MessageMenu>)
        @extends gtk::Widget, gtk::Popover,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::ShortcutManager;
}

impl Default for MessageMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageMenu {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Marks the next close as a handoff to the full reaction picker, so the message
    /// spotlight is kept rather than cleared.
    pub(crate) fn begin_picker_handoff(&self) {
        self.imp().handoff.set(true);
    }

    /// Opens the menu for the message widget `anchor`: a popover pointing at
    /// `pointing` (in `anchor`'s coordinates), or a bottom sheet when the
    /// window is narrow. The caller has already called [`Self::rebind`].
    pub(crate) fn present_for(&self, anchor: &impl IsA<gtk::Widget>, pointing: &gdk::Rectangle) {
        // A sheet still open (or closing) for the previous message gives the
        // content back and ends that message's spotlight; the caller
        // highlights the new one afterwards.
        if self.reclaim_container(true) {
            self.on_closed();
        }

        // The menu is parented to the message widget in both modes: that is
        // where its `message-row.*` actions resolve and what the extra rows
        // attach their dialogs to.
        self.set_pointing_to(Some(pointing));
        self.unparent();
        self.set_parent(anchor);

        // The window carries `narrow` on the one-pane layout and on
        // touch-only devices (`Session::apply_adaptive_layout`).
        let root = anchor.root();
        let window_width = root.as_ref().map_or(0, |root| root.width());
        let narrow = root.is_some_and(|root| root.has_css_class("narrow"));
        if narrow || uses_sheet(window_width) {
            self.present_sheet(anchor.upcast_ref());
        } else {
            self.popup();
        }
    }

    /// Closes the menu, whichever way it is shown.
    pub(crate) fn dismiss(&self) {
        let sheet = self
            .imp()
            .sheet
            .borrow()
            .as_ref()
            .map(|(sheet, _)| sheet.clone());
        match sheet {
            Some(sheet) => {
                sheet.close();
            }
            None => self.popdown(),
        }
    }

    fn present_sheet(&self, anchor: &gtk::Widget) {
        let imp = self.imp();
        let Some(container) = imp.container.get() else {
            return;
        };

        self.set_child(gtk::Widget::NONE);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(container)
            .build();
        // A short window (the on-screen keyboard is up) shows only part of
        // the menu: the edge shadows say that it scrolls.
        scroller.add_css_class("undershoot-top");
        scroller.add_css_class("undershoot-bottom");
        // The sheet is as wide as the window: the reactions share its width
        // instead of asking for their popover size (384 px for eight).
        if let Some(reactions) = imp.reactions.get() {
            reactions.set_homogeneous(true);
        }
        let sheet = adw::Dialog::builder()
            .presentation_mode(adw::DialogPresentationMode::BottomSheet)
            .follows_content_size(true)
            .child(&scroller)
            .build();
        sheet.add_css_class("message-menu-sheet");
        sheet.connect_closed(clone!(
            #[weak(rename_to = menu)]
            self,
            move |sheet| {
                // Only the sheet that is still current owns the content.
                let is_current = menu
                    .imp()
                    .sheet
                    .borrow()
                    .as_ref()
                    .is_some_and(|(current, _)| current == sheet);
                if is_current {
                    menu.reclaim_container(false);
                    menu.on_closed();
                }
            }
        ));
        imp.sheet.replace(Some((sheet.clone(), scroller)));
        sheet.present(Some(anchor));
    }

    /// Moves the content back from a bottom sheet into the popover, closing
    /// the sheet if `close` (it must still be presented then). Returns
    /// whether there was a sheet.
    fn reclaim_container(&self, close: bool) -> bool {
        let imp = self.imp();
        let Some((sheet, scroller)) = imp.sheet.take() else {
            return false;
        };
        scroller.set_child(gtk::Widget::NONE);
        if let Some(reactions) = imp.reactions.get() {
            reactions.set_homogeneous(false);
        }
        if let Some(container) = imp.container.get() {
            self.set_child(Some(container));
        }
        if close {
            sheet.force_close();
        }
        true
    }

    /// Undoes the spotlight dimming applied when the menu was opened (see
    /// `ChatHistory::highlight_message_for_menu`). The menu is still parented
    /// under the history at close time, so its ancestor is reachable here.
    fn on_closed(&self) {
        // A handoff to the reaction picker keeps the spotlight on the message.
        if self.imp().handoff.replace(false) {
            return;
        }
        if let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self) {
            chat_history.clear_menu_highlight();
        }
    }

    fn build_row(&self, entry: &MenuEntry) -> gtk::Button {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        content.append(&gtk::Image::from_icon_name(entry.icon));
        let label = gtk::Label::new(Some(&gettext(entry.label)));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        content.append(&label);

        let button = gtk::Button::builder().child(&content).build();
        button.add_css_class("flat");
        button.add_css_class("message-menu-item");
        if entry.destructive {
            button.add_css_class("message-menu-item-destructive");
        }

        let action = entry.action;
        button.connect_clicked(clone!(
            #[weak(rename_to = menu)]
            self,
            move |_| {
                let _ = menu.activate_action(action, None);
                menu.dismiss();
            }
        ));

        button
    }

    fn build_extra_row(&self, entry: &'static ExtraEntry) -> (gtk::Button, gtk::Label) {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        content.append(&gtk::Image::from_icon_name(entry.icon));
        let label = gtk::Label::new(Some(&gettext(entry.label)));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        content.append(&label);

        let button = gtk::Button::builder().child(&content).build();
        button.add_css_class("flat");
        button.add_css_class("message-menu-item");
        if entry.destructive {
            button.add_css_class("message-menu-item-destructive");
        }

        button.connect_clicked(clone!(
            #[weak(rename_to = menu)]
            self,
            move |_| {
                // Resolve everything before closing: the anchor is the menu's
                // parent and the handler may open a dialog on it.
                let anchor = menu.parent();
                let message = menu.imp().target.borrow().clone();
                menu.dismiss();
                if let (Some(anchor), Some(message)) = (anchor, message) {
                    (entry.activate)(&menu, &anchor, &message);
                }
            }
        ));

        (button, label)
    }

    /// Updates the extra rows for `message` and starts the asynchronous
    /// lookups (message properties, viewers, read date) behind the rows that
    /// depend on the server.
    fn rebind_extras(&self, message: Option<model::Message>) {
        let imp = self.imp();
        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.viewers.replace(None);
        imp.target.replace(message.clone());

        for (entry, button, label) in imp.extra_rows.borrow().iter() {
            button.set_visible(
                message
                    .as_ref()
                    .is_some_and(|message| (entry.visible)(message)),
            );
            button.set_sensitive(true);
            label.set_label(&gettext(entry.label));
        }

        let Some(message) = message else {
            return;
        };
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let (chat_id, message_id) = (chat.id(), message.id());
        let is_open_poll = super::message_menu_actions::is_open_poll(&message.content().0);

        // Sticker messages: offer the favourites entry with the right verb.
        if let Some(file_id) =
            super::message_menu_actions::message_sticker_file_id(&message.content().0)
        {
            utils::spawn(clone!(
                #[weak(rename_to = menu)]
                self,
                async move {
                    let favorite =
                        super::message_menu_actions::is_favorite_sticker(file_id, client_id).await;
                    if menu.imp().generation.get() != generation {
                        return;
                    }
                    menu.imp().sticker_is_favorite.set(favorite);
                    let label = if favorite {
                        gettext("Remove from Favorites")
                    } else {
                        gettext("Add to Favorites")
                    };
                    menu.show_extra(ExtraKind::FavoriteSticker, Some(&label), true);
                }
            ));
        }

        utils::spawn(clone!(
            #[weak(rename_to = menu)]
            self,
            async move {
                let Ok(tdlib::enums::MessageProperties::MessageProperties(properties)) =
                    tdlib::functions::get_message_properties(chat_id, message_id, client_id).await
                else {
                    return;
                };
                if menu.imp().generation.get() != generation {
                    return;
                }
                if is_open_poll && properties.can_be_edited {
                    menu.show_extra(ExtraKind::StopPoll, None, true);
                }
                if properties.can_report_chat {
                    menu.show_extra(ExtraKind::Report, None, true);
                }

                if properties.can_get_viewers {
                    // Groups: who has seen the message.
                    if let Ok(tdlib::enums::MessageViewers::MessageViewers(data)) =
                        tdlib::functions::get_message_viewers(chat_id, message_id, client_id).await
                        && menu.imp().generation.get() == generation
                    {
                        let label = super::message_menu_actions::viewers_label(data.viewers.len());
                        let has_viewers = !data.viewers.is_empty();
                        menu.imp().viewers.replace(Some(data.viewers));
                        menu.show_extra(ExtraKind::Viewers, Some(&label), has_viewers);
                    }
                } else if properties.can_get_read_date {
                    // Private chats: when the other side read it.
                    if let Ok(read_date) =
                        tdlib::functions::get_message_read_date(chat_id, message_id, client_id)
                            .await
                        && menu.imp().generation.get() == generation
                        && let Some(label) =
                            super::message_menu_actions::read_date_label(&read_date)
                    {
                        menu.show_extra(ExtraKind::Viewers, Some(&label), false);
                    }
                }
            }
        ));
    }

    /// Reveals the extra row of `kind`, optionally relabelled; an insensitive
    /// row is informational only.
    fn show_extra(&self, kind: ExtraKind, text: Option<&str>, sensitive: bool) {
        for (entry, button, label) in self.imp().extra_rows.borrow().iter() {
            if entry.kind == kind {
                if let Some(text) = text {
                    label.set_label(text);
                }
                button.set_sensitive(sensitive);
                button.set_visible(true);
            }
        }
    }

    /// Recomputes each row's visibility and the reactions bar for `row`'s message.
    /// Called just before popping up, since this menu is a shared singleton
    /// re-parented per message.
    pub(crate) fn rebind(&self, row: &ui::MessageRow) {
        row.refresh_actions_for_menu();
        let imp = self.imp();
        for (action, button) in imp.rows.borrow().iter() {
            button.set_visible(row.menu_action_enabled(action));
        }
        if let Some(separator) = imp.separator.get() {
            separator.set_visible(row.menu_action_enabled("message-row.copy-debug"));
        }

        // The extra rows act on the album member under the pointer when there is
        // one, otherwise on the row's (primary) message.
        let row_message = row.message();
        let target = row.menu_member().or_else(|| {
            row_message
                .downcast_ref::<model::Message>()
                .cloned()
                .or_else(|| {
                    row_message
                        .downcast_ref::<model::ChatHistoryItem>()
                        .and_then(|item| item.message().cloned())
                })
        });
        // "Quote" replies with the selected part of the text. Only for the
        // row's own message: an album member has no text label of its own.
        let quotable = row.menu_action_enabled("message-row.reply")
            && target.as_ref().is_some_and(|target| {
                row_message
                    .downcast_ref::<model::Message>()
                    .is_some_and(|message| message == target)
                    && super::message_menu_actions::has_translatable_text(&target.content().0)
            });
        let fragment = quotable.then(|| selected_fragment(row)).flatten();
        self.rebind_extras(target);
        if fragment.is_some() {
            self.show_extra(ExtraKind::Quote, None, true);
        }
        imp.quote.replace(fragment);

        if let Some(reactions) = imp.reactions.get() {
            if let Some(message) = row.message().downcast_ref::<model::Message>() {
                reactions.load_for(message);
            } else {
                reactions.set_visible(false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_is_for_narrow_windows_only() {
        assert!(uses_sheet(360));
        assert!(uses_sheet(SHEET_MAX_WINDOW_WIDTH));
        assert!(!uses_sheet(SHEET_MAX_WINDOW_WIDTH + 1));
        assert!(!uses_sheet(900));
        // An unrealized window reports no width: keep the popover.
        assert!(!uses_sheet(0));
    }
}

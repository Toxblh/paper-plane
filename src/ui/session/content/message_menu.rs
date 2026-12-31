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

use super::message_menu_items::Allowed;
use super::message_menu_items::ChatKind;
use super::message_menu_items::Context;
use super::message_menu_items::Entry;
use super::message_menu_items::Item;
use super::message_menu_items::State;
use super::message_menu_items::entries;
use super::message_menu_items::is_destructive;

/// How a row of the menu runs.
#[derive(Clone, Copy)]
enum Run {
    /// A `message-row.*` action of the row the menu is parented under.
    Action(&'static str),
    /// A handler over the menu's current message (the album member under
    /// the pointer, else the row's primary message). `anchor` is the message
    /// widget the menu was opened on — toasts, dialogs and popovers attach to
    /// it because the menu itself is already closing.
    Handler(fn(&MessageMenu, &gtk::Widget, &model::Message)),
}

/// The look and the handler of one [`Item`]. Which rows are shown, and in
/// which order, is decided in `message_menu_items::entries`. `Add Reaction` is
/// intentionally absent — the reactions bar above the menu (and its chevron
/// to the full picker) fully replaces it.
struct RowSpec {
    item: Item,
    icon: &'static str,
    label: &'static str,
    run: Run,
}

fn media_file_of(message: &model::Message) -> Option<tdlib::types::File> {
    super::media::actions::message_media_file(&message.content().0, message.id())
        .map(|(file, _)| file)
}

/// Whether the menu of a message under `widget` is the bottom sheet. The
/// window carries `narrow` on the one-pane layout and on touch-only devices
/// (`Session::apply_adaptive_layout`).
fn shows_as_sheet(widget: &gtk::Widget) -> bool {
    let root = widget.root();
    let window_width = root.as_ref().map_or(0, |root| root.width());
    root.is_some_and(|root| root.has_css_class("narrow")) || uses_sheet(window_width)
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

const ROWS: &[RowSpec] = &[
    RowSpec {
        item: Item::Reactors,
        icon: "emoji-people-symbolic",
        label: gettext_noop("Reactions"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_people::show_reactors(anchor, message, None)
        }),
    },
    RowSpec {
        item: Item::Viewers,
        icon: "view-reveal-symbolic",
        label: gettext_noop("Seen"),
        run: Run::Handler(|menu, anchor, message| {
            let viewers = menu.imp().viewers.borrow().clone();
            if let Some(viewers) = viewers {
                super::message_menu_people::show_viewers(anchor, message, viewers);
            }
        }),
    },
    RowSpec {
        item: Item::Retry,
        icon: "view-refresh-symbolic",
        label: gettext_noop("Retry"),
        run: Run::Action("message-row.resend"),
    },
    RowSpec {
        item: Item::CancelSending,
        icon: "user-trash-symbolic",
        label: gettext_noop("Cancel Sending"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::cancel_sending(anchor, message)
        }),
    },
    RowSpec {
        item: Item::Reply,
        icon: "mail-reply-sender-symbolic",
        label: gettext_noop("Reply"),
        run: Run::Handler(|menu, anchor, message| {
            // Where writing is not allowed (a channel for its subscribers)
            // the reply goes to a chat the user picks.
            if menu.imp().context.get().allowed.reply {
                let _ = anchor.activate_action("message-row.reply", None);
            } else {
                super::message_menu_actions::reply_in_another_chat(anchor, message);
            }
        }),
    },
    RowSpec {
        item: Item::Quote,
        icon: "mail-reply-sender-symbolic",
        label: gettext_noop("Quote"),
        run: Run::Handler(|menu, anchor, message| {
            let fragment = menu.imp().quote.take();
            if let Some((text, position)) = fragment
                && let Some(history) = utils::ancestor::<_, ui::ChatHistory>(anchor)
            {
                history.reply_with_quote(message.id(), &text, position);
            }
        }),
    },
    RowSpec {
        item: Item::Copy,
        icon: "edit-copy-symbolic",
        label: gettext_noop("Copy"),
        run: Run::Action("message-row.copy"),
    },
    // Message text is not selectable until this is picked (a selectable
    // label would take the touch that scrolls the list).
    RowSpec {
        item: Item::SelectText,
        icon: "edit-select-all-symbolic",
        label: gettext_noop("Select Text"),
        run: Run::Action("message-row.select-text"),
    },
    RowSpec {
        item: Item::ViewReplies,
        icon: "chat-bubbles-text-symbolic",
        label: gettext_noop("View Replies"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::view_thread(anchor, message)
        }),
    },
    RowSpec {
        item: Item::ViewThread,
        icon: "chat-bubbles-text-symbolic",
        label: gettext_noop("View Thread"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::view_thread(anchor, message)
        }),
    },
    RowSpec {
        item: Item::CopyLink,
        icon: "chain-link-symbolic",
        label: gettext_noop("Copy Link"),
        run: Run::Action("message-row.copy-link"),
    },
    RowSpec {
        item: Item::ViewInTopic,
        icon: "go-jump-symbolic",
        label: gettext_noop("View in Topic"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::view_in_topic(anchor, message)
        }),
    },
    RowSpec {
        item: Item::Open,
        icon: "find-location-symbolic",
        label: gettext_noop("Open"),
        run: Run::Action("message-row.open"),
    },
    RowSpec {
        item: Item::SaveAs,
        icon: "document-save-as-symbolic",
        label: gettext_noop("Save As…"),
        run: Run::Handler(|_, anchor, message| super::media::actions::save_as(anchor, message)),
    },
    RowSpec {
        item: Item::CopyImage,
        icon: "image-x-generic-symbolic",
        label: gettext_noop("Copy Image"),
        run: Run::Handler(|_, anchor, message| {
            super::media::actions::copy_image(anchor, message)
        }),
    },
    RowSpec {
        item: Item::ShowInFolder,
        icon: "folder-open-symbolic",
        label: gettext_noop("Show in Folder"),
        run: Run::Handler(|_, anchor, message| {
            super::media::actions::show_in_folder(anchor, message)
        }),
    },
    RowSpec {
        item: Item::SaveToGifs,
        icon: "starred-symbolic",
        label: gettext_noop("Save to GIFs"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::save_to_gifs(anchor, message)
        }),
    },
    RowSpec {
        item: Item::StopPoll,
        icon: "media-playback-stop-symbolic",
        label: gettext_noop("Stop Poll"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::stop_poll(anchor, message)
        }),
    },
    RowSpec {
        item: Item::StickerPack,
        icon: "emoji-symbols-symbolic",
        label: gettext_noop("Show Sticker Pack"),
        run: Run::Action("message-row.show-sticker-pack"),
    },
    RowSpec {
        item: Item::FavoriteSticker,
        icon: "starred-symbolic",
        label: gettext_noop("Add to Favorites"),
        run: Run::Handler(|menu, anchor, message| {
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
        }),
    },
    RowSpec {
        item: Item::Forward,
        icon: "mail-forward-symbolic",
        label: gettext_noop("Forward"),
        run: Run::Action("message-row.forward"),
    },
    RowSpec {
        item: Item::Pin,
        icon: "view-pin-symbolic",
        label: gettext_noop("Pin"),
        run: Run::Action("message-row.pin"),
    },
    RowSpec {
        item: Item::Unpin,
        icon: "pin-crossed-symbolic",
        label: gettext_noop("Unpin"),
        run: Run::Action("message-row.unpin"),
    },
    RowSpec {
        item: Item::Translate,
        icon: "preferences-desktop-locale-symbolic",
        label: gettext_noop("Translate"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::translate(anchor, message)
        }),
    },
    RowSpec {
        item: Item::Edit,
        icon: "edit-symbolic",
        label: gettext_noop("Edit"),
        run: Run::Action("message-row.edit"),
    },
    RowSpec {
        item: Item::Report,
        icon: "dialog-warning-symbolic",
        label: gettext_noop("Report"),
        run: Run::Handler(|_, anchor, message| {
            super::message_menu_actions::report(anchor, message)
        }),
    },
    RowSpec {
        item: Item::RemoveFromAlbum,
        icon: "user-trash-symbolic",
        label: gettext_noop("Remove from Album"),
        run: Run::Action("message-row.delete-album-member"),
    },
    RowSpec {
        item: Item::Delete,
        icon: "user-trash-symbolic",
        label: gettext_noop("Delete"),
        run: Run::Action("message-row.delete"),
    },
    RowSpec {
        item: Item::Select,
        icon: "checkbox-checked-symbolic",
        label: gettext_noop("Select"),
        run: Run::Action("message-row.select"),
    },
    // Development-only.
    RowSpec {
        item: Item::CopyDebug,
        icon: "view-reveal-symbolic",
        label: gettext_noop("Copy Debug Entry"),
        run: Run::Action("message-row.copy-debug"),
    },
];

/// What `chat` is to the message menu.
pub(super) fn chat_kind(chat: &model::Chat) -> ChatKind {
    match chat.chat_type() {
        model::ChatType::Private(_) => ChatKind::Private,
        model::ChatType::Secret(_) => ChatKind::Secret,
        model::ChatType::BasicGroup(_) => ChatKind::BasicGroup,
        model::ChatType::Supergroup(supergroup) if supergroup.is_channel() => ChatKind::Channel,
        model::ChatType::Supergroup(_) => ChatKind::Supergroup,
    }
}

/// The rights of `message` as TDLib gave them, or what the message object
/// itself knows while the first answer is on its way (nothing that needs
/// the server's word is offered until then).
fn allowed_for(message: &model::Message, in_thread: bool) -> Allowed {
    match message.properties() {
        Some(properties) => Allowed {
            // Commenting through a thread works without joining the
            // discussion group, exactly like the composer's entry there.
            reply: properties.can_be_replied || in_thread,
            reply_in_another_chat: properties.can_be_replied_in_another_chat,
            save: properties.can_be_saved,
            forward: properties.can_be_forwarded,
            pin: properties.can_be_pinned,
            edit: properties.can_be_edited,
            delete: properties.can_be_deleted_only_for_self
                || properties.can_be_deleted_for_all_users,
            link: properties.can_get_link,
            thread: properties.can_get_message_thread,
            report: properties.can_report_chat,
        },
        None => Allowed {
            reply: in_thread,
            save: message.can_be_saved(),
            edit: message.can_be_edited(),
            delete: message.can_be_deleted_only_for_self()
                || message.can_be_deleted_for_all_users(),
            ..Default::default()
        },
    }
}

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
        /// The bottom sheet and the scroller holding the content in it. The
        /// sheet is kept between its uses, with the content in it (see
        /// [`ui::kept`]): moving the content between the popover and a new
        /// sheet restyles every node of it, twice per use.
        pub(super) sheet: RefCell<Option<(adw::Dialog, gtk::ScrolledWindow)>>,
        /// Whether the sheet is presented.
        pub(super) sheet_open: Cell<bool>,
        /// The separators between the blocks of rows, made once.
        pub(super) separators: RefCell<Vec<gtk::Separator>>,
        /// The card the rows are laid out in, in the order
        /// `message_menu_items::entries` gives for the bound message.
        pub(super) card: OnceCell<gtk::Box>,
        /// Every row with its label, in [`ROWS`] order; only those due are
        /// children of the card.
        pub(super) rows: RefCell<Vec<(Item, gtk::Button, gtk::Label)>>,
        /// What the rows on screen were decided from.
        pub(super) context: Cell<Context>,
        /// Set while the menu closes to hand off to the full reaction picker, so its
        /// close handler keeps the message spotlight instead of clearing it.
        pub(super) handoff: Cell<bool>,
        /// The message the handler rows act on: set on every `rebind`.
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
            for spec in ROWS {
                let (button, label) = obj.build_row(spec);
                rows.push((spec.item, button, label));
            }
            drop(rows);

            container.append(&card);
            let _ = self.card.set(card);
            obj.set_child(Some(&container));
            let _ = self.container.set(container);

            // Undo the spotlight dimming applied when the menu was popped (see
            // `ChatHistory::highlight_message_for_menu`). The menu is still parented under
            // the history at close time, so its ancestor is reachable here.
            obj.connect_closed(|menu| menu.on_closed());
        }

        fn dispose(&self) {
            if let Some((sheet, _)) = self.sheet.take()
                && self.sheet_open.replace(false)
            {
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
        // A sheet still open (or closing) for the previous message ends that
        // message's spotlight; the caller highlights the new one afterwards.
        let as_sheet = shows_as_sheet(anchor.upcast_ref());
        if as_sheet && ui::kept::enabled(ui::kept::Kind::MenuSheet) {
            self.close_kept_sheet();
        } else if self.reclaim_container(true) {
            // The popover takes the content back from a sheet.
            self.on_closed();
        }

        // The menu is parented to the message widget in both modes: that is
        // where its `message-row.*` actions resolve and what the extra rows
        // attach their dialogs to.
        self.set_pointing_to(Some(pointing));
        self.unparent();
        self.set_parent(anchor);

        if as_sheet {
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
            .filter(|_| self.imp().sheet_open.get())
            .map(|(sheet, _)| sheet.clone());
        match sheet {
            Some(sheet) => {
                sheet.close();
            }
            None => self.popdown(),
        }
    }

    /// Closes the kept sheet at once if it is presented, with what its
    /// `closed` does.
    fn close_kept_sheet(&self) {
        let imp = self.imp();
        if !imp.sheet_open.get() {
            return;
        }
        let sheet = imp.sheet.borrow().as_ref().map(|(sheet, _)| sheet.clone());
        if let Some(sheet) = sheet {
            // Emits `closed`, which clears `sheet_open`.
            sheet.force_close();
        }
    }

    fn present_sheet(&self, anchor: &gtk::Widget) {
        let imp = self.imp();
        let Some(container) = imp.container.get() else {
            return;
        };

        // The sheet of the last use, with the content still in it.
        let kept = imp.sheet.borrow().as_ref().map(|(sheet, _)| sheet.clone());
        if let Some(sheet) = kept {
            ui::kept::hit(ui::kept::Kind::MenuSheet);
            imp.sheet_open.set(true);
            sheet.present(Some(anchor));
            return;
        }
        ui::kept::miss(ui::kept::Kind::MenuSheet);

        self.set_child(gtk::Widget::NONE);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(container)
            .build();
        // The reactions stay above the scrolling rows, so a long menu on a
        // short screen never pushes them out of sight.
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.add_css_class("message-menu-sheet-content");
        if let Some(reactions) = imp.reactions.get() {
            container.remove(reactions);
            content.append(reactions);
        }
        content.append(&scroller);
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
            .child(&content)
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
                    menu.imp().sheet_open.set(false);
                    if !ui::kept::enabled(ui::kept::Kind::MenuSheet) {
                        menu.reclaim_container(false);
                    }
                    menu.on_closed();
                }
            }
        ));
        imp.sheet.replace(Some((sheet.clone(), scroller)));
        imp.sheet_open.set(true);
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
        let was_open = imp.sheet_open.replace(false);
        scroller.set_child(gtk::Widget::NONE);
        if let (Some(reactions), Some(container)) = (imp.reactions.get(), imp.container.get()) {
            reactions.set_homogeneous(false);
            if let Some(holder) = reactions.parent().and_downcast::<gtk::Box>()
                && &holder != container
            {
                holder.remove(reactions);
                container.prepend(reactions);
            }
            self.set_child(Some(container));
        }
        if close && was_open {
            sheet.force_close();
        }
        // A kept sheet that was not on show has nothing to end.
        was_open || !ui::kept::enabled(ui::kept::Kind::MenuSheet)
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

    fn build_row(&self, spec: &'static RowSpec) -> (gtk::Button, gtk::Label) {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        // One size for every glyph keeps the icons and the labels in two
        // straight columns.
        let icon = gtk::Image::from_icon_name(spec.icon);
        icon.set_pixel_size(16);
        content.append(&icon);
        let label = gtk::Label::new(Some(&gettext(spec.label)));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&label);

        let button = gtk::Button::builder().child(&content).build();
        button.add_css_class("flat");
        button.add_css_class("message-menu-item");
        if is_destructive(spec.item) {
            button.add_css_class("message-menu-item-destructive");
        }

        button.connect_clicked(clone!(
            #[weak(rename_to = menu)]
            self,
            move |_| match spec.run {
                Run::Action(action) => {
                    let _ = menu.activate_action(action, None);
                    menu.dismiss();
                }
                Run::Handler(handler) => {
                    // Resolve everything before closing: the anchor is the menu's
                    // parent and the handler may open a dialog on it.
                    let anchor = menu.parent();
                    let message = menu.imp().target.borrow().clone();
                    menu.dismiss();
                    if let (Some(anchor), Some(message)) = (anchor, message) {
                        handler(&menu, &anchor, &message);
                    }
                }
            }
        ));

        (button, label)
    }

    /// Lays the rows out for `context`: the due ones in the order of
    /// `message_menu_items::entries`, a separator between the blocks.
    fn apply_context(&self, context: Context) {
        let imp = self.imp();
        let unchanged = imp.context.replace(context) == context;
        let Some(card) = imp.card.get() else {
            return;
        };
        // Nothing moves under the pointer when a late answer changes nothing.
        if unchanged && card.first_child().is_some() {
            ui::kept::hit(ui::kept::Kind::MenuRows);
            return;
        }
        let rows = imp.rows.borrow();
        let mut separators = imp.separators.borrow_mut();
        let mut used_separators = 0;
        let mut wanted: Vec<gtk::Widget> = Vec::new();
        for entry in entries(&context) {
            match entry {
                Entry::Item(item) => {
                    if let Some((_, button, _)) = rows.iter().find(|(row, ..)| *row == item) {
                        wanted.push(button.clone().upcast());
                    }
                }
                Entry::Separator => {
                    if used_separators == separators.len() {
                        let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                        separator.add_css_class("message-menu-separator");
                        separators.push(separator);
                    }
                    wanted.push(separators[used_separators].clone().upcast());
                    used_separators += 1;
                }
            }
        }
        if !ui::kept::enabled(ui::kept::Kind::MenuRows) {
            // As before: every row leaves the card and comes back.
            while let Some(child) = card.first_child() {
                card.remove(&child);
            }
        }
        // Only what differs is touched: a row that stays where it is keeps
        // its style and its layout, and most messages of a chat have the
        // same rows.
        let mut changed = false;
        let mut child = card.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            if !wanted.contains(&widget) {
                card.remove(&widget);
                changed = true;
            }
        }
        let mut previous: Option<gtk::Widget> = None;
        for widget in &wanted {
            if widget.parent().is_none() {
                card.insert_child_after(widget, previous.as_ref());
                changed = true;
            } else if widget.prev_sibling() != previous {
                card.reorder_child_after(widget, previous.as_ref());
                changed = true;
            }
            previous = Some(widget.clone());
        }
        if changed {
            ui::kept::miss(ui::kept::Kind::MenuRows);
        } else {
            ui::kept::hit(ui::kept::Kind::MenuRows);
        }
    }

    /// Changes what the rows were decided from and lays them out again (an
    /// answer of the server arrived while the menu is open).
    fn update_context(&self, change: impl FnOnce(&mut Context)) {
        let mut context = self.imp().context.get();
        change(&mut context);
        self.apply_context(context);
    }

    /// Sets the label of the row of `item`; an insensitive row is
    /// informational only.
    fn set_row(&self, item: Item, text: &str, sensitive: bool) {
        for (row, button, label) in self.imp().rows.borrow().iter() {
            if *row == item {
                label.set_label(text);
                button.set_sensitive(sensitive);
            }
        }
    }

    /// What the menu depends on, as far as it is known without asking the
    /// server.
    fn context_for(&self, row: &ui::MessageRow, target: &model::Message) -> Context {
        let chat = target.chat_();
        let content = target.content().0;
        let history = utils::ancestor::<_, ui::ChatHistory>(row);
        let in_thread = history
            .as_ref()
            .is_some_and(|history| history.is_thread_mode());
        let in_topic = history
            .as_ref()
            .is_some_and(|history| history.current_topic_id().is_some());
        let row_message = row.message();
        // Text actions are for the row's own message: an album member has no
        // text label of its own.
        let is_row_message = row_message
            .downcast_ref::<model::Message>()
            .is_some_and(|message| message == target);
        let media_file = media_file_of(target);
        let state = match target.sending_state().map(|state| state.0) {
            Some(tdlib::enums::MessageSendingState::Pending(_)) => State::Sending,
            Some(tdlib::enums::MessageSendingState::Failed(_)) => State::Failed,
            None => State::Sent,
        };

        Context {
            state,
            chat: chat_kind(&chat),
            allowed: allowed_for(target, in_thread),
            in_thread,
            // The General topic is the chat itself: nothing to jump to.
            in_other_topic: !in_topic
                && !in_thread
                && target.topic_forum_id().is_some_and(|id| id != 1),
            is_pinned: target.is_pinned(),
            has_text: row.has_copyable_text(),
            can_select_text: row.can_select_text(),
            touch_layout: shows_as_sheet(row.upcast_ref()),
            has_selected_fragment: is_row_message
                && super::message_menu_actions::has_translatable_text(&content)
                && selected_fragment(row).is_some(),
            has_translatable_text: super::message_menu_actions::has_translatable_text(&content)
                && super::message_menu_actions::worth_translating(&content),
            has_editable_content: matches!(content, tdlib::enums::MessageContent::MessageText(_))
                || super::captioned_media_caption(&content).is_some(),
            reply_count: target.interaction_info().reply_count(),
            is_location: matches!(
                content,
                tdlib::enums::MessageContent::MessageLocation(_)
                    | tdlib::enums::MessageContent::MessageLiveLocation(_)
                    | tdlib::enums::MessageContent::MessageVenue(_)
            ),
            has_media_file: media_file.is_some(),
            // Only for files already on disk: revealing must not start a download.
            media_file_on_disk: media_file.is_some_and(|file| {
                file.local.is_downloading_completed && !file.local.path.is_empty()
            }),
            has_copyable_image: super::media::actions::has_copyable_image(&content),
            is_animation: super::message_menu_actions::message_animation_file_id(&content)
                .is_some(),
            is_open_poll: super::message_menu_actions::is_open_poll(&content),
            has_sticker_set: matches!(
                &content,
                tdlib::enums::MessageContent::MessageSticker(data) if data.sticker.set_id != 0
            ),
            // Shown once `getFavoriteStickers` has answered.
            is_sticker: false,
            on_album_member: row.menu_member().is_some(),
            has_listable_reactions: can_list_reactors(target),
            has_viewers: false,
            debug: row.debug_entry_enabled(),
        }
    }

    /// Starts the asynchronous lookups (message properties, viewers, read
    /// date, favourite stickers) behind the rows that depend on the server.
    fn start_lookups(&self, message: &model::Message, generation: u64) {
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let (chat_id, message_id) = (chat.id(), message.id());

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
                        gettext("Delete from Favorites")
                    } else {
                        gettext("Add to Favorites")
                    };
                    menu.set_row(Item::FavoriteSticker, &label, true);
                    menu.update_context(|context| context.is_sticker = true);
                }
            ));
        }

        // A message that is not on the server yet has nothing to ask about.
        if message.sending_state().is_some() {
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = menu)]
            self,
            #[weak]
            message,
            async move {
                let Ok(tdlib::enums::MessageProperties::MessageProperties(properties)) =
                    tdlib::functions::get_message_properties(chat_id, message_id, client_id).await
                else {
                    return;
                };
                let (can_get_viewers, can_get_read_date) =
                    (properties.can_get_viewers, properties.can_get_read_date);
                // The rights may have changed since the row was bound (an
                // edit window that ran out, a new admin right).
                message.set_properties(properties);
                if menu.imp().generation.get() != generation {
                    return;
                }
                menu.update_context(|context| {
                    context.allowed = allowed_for(&message, context.in_thread);
                });

                if can_get_viewers {
                    // Groups: who has seen the message.
                    if let Ok(tdlib::enums::MessageViewers::MessageViewers(data)) =
                        tdlib::functions::get_message_viewers(chat_id, message_id, client_id).await
                        && menu.imp().generation.get() == generation
                    {
                        let label = super::message_menu_actions::viewers_label(data.viewers.len());
                        let has_viewers = !data.viewers.is_empty();
                        menu.imp().viewers.replace(Some(data.viewers));
                        menu.set_row(Item::Viewers, &label, has_viewers);
                        menu.update_context(|context| context.has_viewers = true);
                    }
                } else if can_get_read_date {
                    // Private chats: when the other side read it.
                    if let Ok(read_date) =
                        tdlib::functions::get_message_read_date(chat_id, message_id, client_id)
                            .await
                        && menu.imp().generation.get() == generation
                        && let Some(label) =
                            super::message_menu_actions::read_date_label(&read_date)
                    {
                        menu.set_row(Item::Viewers, &label, false);
                        menu.update_context(|context| context.has_viewers = true);
                    }
                }
            }
        ));
    }

    /// Recomputes the rows and the reactions bar for `row`'s message.
    /// Called just before popping up, since this menu is a shared singleton
    /// re-parented per message.
    pub(crate) fn rebind(&self, row: &ui::MessageRow) {
        row.refresh_actions_for_menu();
        let imp = self.imp();
        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        imp.viewers.replace(None);

        // The handler rows act on the album member under the pointer when there is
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
        imp.target.replace(target.clone());

        match target.as_ref() {
            Some(target) => {
                let context = self.context_for(row, target);
                // "Quote" replies with the selected part of the text.
                imp.quote.replace(
                    context
                        .has_selected_fragment
                        .then(|| selected_fragment(row))
                        .flatten(),
                );
                let replies = context.reply_count;
                self.set_row(
                    Item::ViewReplies,
                    &crate::i18n::ngettext_f(
                        "View {n} Reply",
                        "View {n} Replies",
                        replies,
                        &[("n", &replies.to_string())],
                    ),
                    true,
                );
                let reactions = super::message_menu_actions::reactions_total(target);
                self.set_row(
                    Item::Reactors,
                    &crate::i18n::ngettext_f(
                        "{n} Reaction",
                        "{n} Reactions",
                        reactions,
                        &[("n", &reactions.to_string())],
                    ),
                    true,
                );
                self.apply_context(context);
                self.start_lookups(target, generation);
            }
            None => {
                imp.quote.replace(None);
                self.apply_context(Context {
                    // Nothing applies to a row without a message.
                    state: State::Scheduled,
                    ..Default::default()
                });
            }
        }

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

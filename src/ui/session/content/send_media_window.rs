use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use super::ALBUM_CELL_SIZE;
use super::ALBUM_CELL_SPACING;
use super::ALBUM_MAX_MEMBERS;
use super::album_placements;
use super::chat_action_bar::text_split;
use crate::model;
use crate::ui;
use crate::utils;
use crate::utils::compose::MediaKind;
use crate::utils::compose::album_groups;
use crate::utils::compose::media_kind_for_path;

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/send_media_window.ui")]
    pub(crate) struct SendMediaDialog {
        /// The facade this dialog is driven through; destroyed with it.
        pub(super) facade: glib::WeakRef<super::SendMediaWindow>,
        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) paths: RefCell<Vec<String>>,
        pub(super) reply_to: OnceCell<i64>,
        /// The fragment the reply quotes, when it was started from a
        /// selection.
        pub(super) reply_quote: RefCell<Option<tdlib::types::InputTextQuote>>,
        /// Comment-thread topic to send into, when the media was composed from
        /// a thread view (`None` for ordinary chats). The dialog is not a
        /// descendant of the chat view, so the caller resolves it before
        /// construction.
        pub(super) topic: RefCell<Option<tdlib::enums::MessageTopic>>,
        pub(super) emoji_chooser: RefCell<Option<gtk::EmojiChooser>>,
        /// Non-zero when the window replaces the media of an existing
        /// message (`editMessageMedia`) instead of sending new ones.
        pub(super) edit_message_id: Cell<i64>,
        /// Called once the replaced media was accepted.
        pub(super) on_saved: RefCell<Option<Box<dyn Fn()>>>,
        #[template_child]
        pub(super) caption_counter_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) send_button: TemplateChild<adw::SplitButton>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) preview_grid: TemplateChild<gtk::Grid>,
        #[template_child]
        pub(super) preview_scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) file_count_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) caption_entry: TemplateChild<ui::MessageEntry>,
        #[template_child]
        pub(super) compress_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub(super) caption_above_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub(super) spoiler_check: TemplateChild<gtk::CheckButton>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SendMediaDialog {
        const NAME: &'static str = "PaplSendMediaDialog";
        type Type = super::SendMediaDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action_async(
                "send-media-window.send-message",
                None,
                |widget, _, _| async move {
                    let as_file = !widget.imp().compress_check.is_active();
                    widget.send_message(as_file, None).await;
                },
            );
            klass.install_action_async(
                "send-media-window.send-as-file",
                None,
                |widget, _, _| async move {
                    widget.send_message(true, None).await;
                },
            );
            // The composer's send options, for media: without a
            // notification, or at a chosen time.
            klass.install_action_async(
                "send-media-window.send-silently",
                None,
                |widget, _, _| async move {
                    let as_file = !widget.imp().compress_check.is_active();
                    let options = tdlib::types::MessageSendOptions {
                        disable_notification: true,
                        ..Default::default()
                    };
                    widget.send_message(as_file, Some(options)).await;
                },
            );
            klass.install_action(
                "send-media-window.send-scheduled",
                None,
                |widget, _, _| widget.send_scheduled(),
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for SendMediaDialog {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            self.caption_entry.connect_activate(clone!(
                #[weak]
                obj,
                move |_| {
                    obj.activate_action("send-media-window.send-message", None)
                        .unwrap()
                }
            ));

            // Caption placement and spoilers only exist for compressed media.
            self.compress_check.connect_toggled(clone!(
                #[weak]
                obj,
                move |_| obj.update_option_sensitivity()
            ));

            self.caption_entry.connect_formatted_text_notify(clone!(
                #[weak]
                obj,
                move |_, _| obj.update_caption_counter()
            ));

            self.caption_entry.connect_emoji_button_press(clone!(
                #[weak]
                obj,
                move |_, button| {
                    obj.show_emoji_chooser(&button);
                }
            ));
        }

        fn dispose(&self) {
            if let Some(emoji_chooser) = self.emoji_chooser.take() {
                emoji_chooser.unparent();
            }
        }
    }

    impl WidgetImpl for SendMediaDialog {}

    impl AdwDialogImpl for SendMediaDialog {
        fn closed(&self) {
            // The hidden facade window is a toplevel: GTK keeps it alive
            // until it is destroyed.
            if let Some(facade) = self.facade.upgrade() {
                facade.destroy();
            }
        }
    }

    /// See [`super::SendMediaWindow`].
    #[derive(Default)]
    pub(crate) struct SendMediaWindow {
        pub(super) dialog: OnceCell<super::SendMediaDialog>,
        pub(super) parent: glib::WeakRef<gtk::Window>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SendMediaWindow {
        const NAME: &'static str = "PaplSendMediaWindow";
        type Type = super::SendMediaWindow;
        type ParentType = gtk::Window;

        fn class_init(klass: &mut Self::Class) {
            // The dialog's actions, reachable on the facade too.
            for action in SEND_ACTIONS {
                klass.install_action(action, None, move |widget, _, _| {
                    let _ = widget.dialog().activate_action(action, None);
                });
            }
        }
    }

    impl ObjectImpl for SendMediaWindow {}
    impl WidgetImpl for SendMediaWindow {}

    impl WindowImpl for SendMediaWindow {}
}

glib::wrapper! {
    /// The "Send Files" sheet: preview, options, caption and the send button.
    pub(crate) struct SendMediaDialog(ObjectSubclass<imp::SendMediaDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

glib::wrapper! {
    /// The handle callers hold for a [`SendMediaDialog`]. The dialog used to
    /// be this window; the automation bridge still finds an open one among
    /// the toplevels and closes it or activates its actions, so the handle
    /// stays a (never shown) window that forwards to the dialog. Once the
    /// bridge looks the dialog up itself this type can go.
    pub(crate) struct SendMediaWindow(ObjectSubclass<imp::SendMediaWindow>)
        @extends gtk::Widget, gtk::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl SendMediaWindow {
    pub(crate) fn new(
        parent: &gtk::Window,
        chat: &model::Chat,
        paths: Vec<String>,
        reply_to: i64,
        topic: Option<tdlib::enums::MessageTopic>,
    ) -> Self {
        let obj: Self = glib::Object::new();
        let dialog = SendMediaDialog::new(chat, paths, reply_to, topic);
        dialog.imp().facade.set(Some(&obj));
        obj.imp().parent.set(Some(parent));
        obj.imp().dialog.set(dialog).unwrap();
        obj
    }

    /// A dialog that replaces the media of `message_id` with the file at
    /// `path` (`editMessageMedia`); `caption` is the message's current one.
    pub(crate) fn new_for_edit(
        parent: &gtk::Window,
        chat: &model::Chat,
        path: String,
        message_id: i64,
        caption: Option<tdlib::types::FormattedText>,
    ) -> Self {
        let obj = Self::new(parent, chat, vec![path], 0, None);
        obj.dialog().set_edit(message_id, caption);
        obj
    }

    fn dialog(&self) -> &SendMediaDialog {
        self.imp().dialog.get().unwrap()
    }

    /// Shows the dialog over the window given at construction.
    pub(crate) fn present(&self) {
        let parent = self.imp().parent.upgrade();
        AdwDialogExt::present(self.dialog(), parent.as_ref());
    }

    /// Closes the dialog. (`gtk_window_close` does nothing on a window that
    /// was never shown, hence a method of this name.)
    pub(crate) fn close(&self) {
        self.dialog().finish();
    }

    /// Runs `f` once the replaced media was accepted (edit mode only).
    pub(crate) fn set_on_saved(&self, f: impl Fn() + 'static) {
        self.dialog().imp().on_saved.replace(Some(Box::new(f)));
    }

    /// Makes the reply quote the given fragment of the replied message.
    pub(crate) fn set_reply_quote(&self, quote: Option<tdlib::types::InputTextQuote>) {
        self.dialog().imp().reply_quote.replace(quote);
    }

    /// Preselects "send as file" (the attach menu's File entry).
    pub(crate) fn set_send_as_file(&self, as_file: bool) {
        self.dialog().imp().compress_check.set_active(!as_file);
    }

    /// Focuses the caption entry and inserts `text`, for driving the mention
    /// popup in this dialog from the automation bridge.
    pub(crate) fn focus_caption_and_type(&self, text: &str) {
        let imp = self.dialog().imp();
        imp.caption_entry.grab_focus();
        imp.caption_entry.insert_at_cursor(text);
    }
}

impl SendMediaDialog {
    fn new(
        chat: &model::Chat,
        paths: Vec<String>,
        reply_to: i64,
        topic: Option<tdlib::enums::MessageTopic>,
    ) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();

        imp.caption_entry.set_chat(Some(chat.clone()));
        imp.chat.set(Some(chat));
        imp.paths.replace(paths);
        imp.reply_to.set(reply_to).unwrap();
        *imp.topic.borrow_mut() = topic;
        obj.update_preview();
        obj.update_option_sensitivity();

        obj
    }

    fn set_edit(&self, message_id: i64, caption: Option<tdlib::types::FormattedText>) {
        let imp = self.imp();
        imp.edit_message_id.set(message_id);
        imp.send_button.set_label(&gettext("Save"));
        imp.send_button.set_menu_model(gio::MenuModel::NONE);
        if let Some(caption) = caption.filter(|caption| !caption.text.is_empty()) {
            imp.caption_entry
                .set_formatted_text(Some(model::BoxedFormattedText(caption)));
        }
    }

    /// Closes the dialog when it is on screen and drops the facade either
    /// way (the automation bridge sends without presenting).
    fn finish(&self) {
        if self.parent().is_some() {
            self.close();
        } else if let Some(facade) = self.imp().facade.upgrade() {
            facade.destroy();
        }
    }

    /// `message_caption_length_max` of the session, in UTF-16 code units.
    fn caption_length_max(&self) -> usize {
        self.imp()
            .chat
            .upgrade()
            .and_then(|chat| chat.session_().option_i64("message_caption_length_max"))
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| *value > 0)
            .unwrap_or(text_split::DEFAULT_CAPTION_LENGTH_MAX)
    }

    fn caption_text(&self) -> String {
        self.imp()
            .caption_entry
            .formatted_text()
            .map(|text| text.0.text)
            .unwrap_or_default()
    }

    /// Shows the characters left when the caption nears the limit. Over the
    /// limit the counter turns red: the caption then goes out as a separate
    /// text message after the media (a replaced media cannot do that, so
    /// saving is refused).
    fn update_caption_counter(&self) {
        let imp = self.imp();
        let text = self.caption_text();
        let limit = self.caption_length_max();
        let label = &*imp.caption_counter_label;
        match text_split::counter_label(&text, limit) {
            Some(counter) => {
                label.set_label(&counter);
                label.set_visible(true);
                let over = text_split::remaining(&text, limit) < 0;
                if over {
                    label.add_css_class("error");
                    label.remove_css_class("dim-label");
                    label.set_tooltip_text(Some(&if imp.edit_message_id.get() != 0 {
                        gettext("The caption is too long")
                    } else {
                        gettext("The caption is too long and will be sent as a separate message")
                    }));
                } else {
                    label.remove_css_class("error");
                    label.add_css_class("dim-label");
                    label.set_tooltip_text(Some(&gettext("Characters left")));
                }
            }
            None => label.set_visible(false),
        }
    }

    fn show_toast(&self, text: impl Into<glib::GString>) {
        self.imp().toast_overlay.add_toast(
            adw::Toast::builder()
                .title(text.into())
                .timeout(3)
                .priority(adw::ToastPriority::High)
                .build(),
        );
    }

    /// The kinds the files go out as with the current "compress" choice.
    fn kinds(&self, as_file: bool) -> Vec<MediaKind> {
        self.imp()
            .paths
            .borrow()
            .iter()
            .map(|path| media_kind_for_path(path, as_file))
            .collect()
    }

    fn update_option_sensitivity(&self) {
        let imp = self.imp();
        let compress = imp.compress_check.is_active();
        let has_visual_media = self.kinds(false).iter().any(|kind| {
            matches!(
                kind,
                MediaKind::Photo | MediaKind::Video | MediaKind::Animation
            )
        });
        imp.compress_check.set_sensitive(has_visual_media);
        imp.caption_above_check
            .set_sensitive(compress && has_visual_media);
        imp.spoiler_check
            .set_sensitive(compress && has_visual_media);
    }

    /// One file previews as a large picture; several files preview as the same
    /// album grid the chat bubble uses, so the dialog shows what will be sent.
    /// Beyond the ten members an album holds, a `+N` badge marks how many are
    /// hidden (they go out in a second album).
    fn update_preview(&self) {
        let imp = self.imp();
        let paths = imp.paths.borrow().clone();

        while let Some(child) = imp.preview_grid.first_child() {
            imp.preview_grid.remove(&child);
        }

        if paths.len() == 1 {
            let path = &paths[0];
            if media_kind_for_path(path, false) == MediaKind::Photo {
                imp.picture.set_filename(Some(path.as_str()));
            } else {
                // Not an image: show the file's icon instead of a blank area.
                imp.picture
                    .set_paintable(Some(&file_icon_paintable(self, path)));
                imp.picture.set_content_fit(gtk::ContentFit::ScaleDown);
            }
            self.set_title(&file_display_name(path));
            imp.picture.set_visible(true);
            imp.preview_scroller.set_visible(false);
            imp.file_count_label.set_visible(false);
            return;
        }

        imp.picture.set_visible(false);
        imp.preview_scroller.set_visible(true);

        let shown = paths.len().min(ALBUM_MAX_MEMBERS);
        let scale = self.scale_factor().max(1);
        let target_px = ALBUM_CELL_SIZE * scale;
        // Decode to small thumbnails and feed them as paintables. Doing it
        // synchronously here (a one-time cost when the dialog opens) is
        // deliberate: `set_filename` would load each full-resolution image and
        // let its natural size inflate the window to thousands of pixels, and a
        // background decode spawned from this synchronous action callback does
        // not reliably resume on the main context.
        for (path, (col, row, w, h)) in paths[..shown].iter().zip(album_placements(shown)) {
            let cell = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .build();
            let width = if w == 2 {
                ALBUM_CELL_SIZE * 2 + ALBUM_CELL_SPACING
            } else {
                ALBUM_CELL_SIZE
            };
            let height = if h == 2 {
                ALBUM_CELL_SIZE * 2 + ALBUM_CELL_SPACING
            } else {
                ALBUM_CELL_SIZE
            };
            cell.set_size_request(width, height);
            if media_kind_for_path(path, false) == MediaKind::Photo
                && let Ok(texture) =
                    utils::decode_image_from_path_at_size(path, Some(target_px as u32))
            {
                cell.set_paintable(Some(&texture));
            } else {
                cell.set_paintable(Some(&file_icon_paintable(self, path)));
                cell.set_content_fit(gtk::ContentFit::ScaleDown);
                cell.set_tooltip_text(Some(&file_display_name(path)));
            }
            imp.preview_grid.attach(&cell, col, row, w, h);
        }

        if paths.len() > shown {
            imp.file_count_label
                .set_label(&format!("+{}", paths.len() - shown));
            imp.file_count_label.set_visible(true);
        } else {
            imp.file_count_label.set_visible(false);
        }
    }

    fn show_emoji_chooser(&self, parent: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        let mut emoji_chooser = imp.emoji_chooser.borrow_mut();
        if emoji_chooser.is_none() {
            let chooser = gtk::EmojiChooser::new();
            chooser.set_parent(parent);
            chooser.connect_emoji_picked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, emoji| {
                    obj.imp().caption_entry.insert_at_cursor(emoji);
                }
            ));
            chooser.connect_hide(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.imp().caption_entry.grab_focus();
                }
            ));
            *emoji_chooser = Some(chooser);
        }
        emoji_chooser.as_ref().unwrap().popup();
    }

    /// Asks for a date and sends the files as scheduled messages.
    fn send_scheduled(&self) {
        super::compose::schedule_dialog::present(
            self,
            None,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |send_date| {
                    utils::spawn(async move {
                        let as_file = !obj.imp().compress_check.is_active();
                        let options = tdlib::types::MessageSendOptions {
                            scheduling_state: Some(
                                tdlib::enums::MessageSchedulingState::SendAtDate(
                                    tdlib::types::MessageSchedulingStateSendAtDate {
                                        send_date,
                                        repeat_period: 0,
                                    },
                                ),
                            ),
                            ..Default::default()
                        };
                        obj.send_message(as_file, Some(options)).await;
                    });
                }
            ),
        );
    }

    async fn send_message(
        &self,
        send_as_file: bool,
        options: Option<tdlib::types::MessageSendOptions>,
    ) {
        use tdlib::enums::*;
        use tdlib::types::*;

        let imp = self.imp();

        let Some(chat) = imp.chat.upgrade() else {
            return;
        };

        // Decoding and sending run in the background now; lock the buttons so
        // the same album cannot be fired off twice meanwhile.
        for action in SEND_ACTIONS {
            self.action_set_enabled(action, false);
        }

        let paths = imp.paths.borrow().clone();
        let caption = imp.caption_entry.as_markdown().await;
        let edit_message_id = imp.edit_message_id.get();

        // A caption over `message_caption_length_max` follows the media as
        // text messages of its own, as in the mobile apps.
        let caption_too_long = caption.as_ref().is_some_and(|caption| {
            text_split::remaining(&caption.text, self.caption_length_max()) < 0
        });
        if caption_too_long && edit_message_id != 0 {
            self.show_toast(gettext("The caption is too long"));
            self.restore_send_actions();
            return;
        }
        let (caption, overflow_text) = if caption_too_long {
            (None, caption)
        } else {
            (caption, None)
        };
        let show_caption_above_media =
            imp.caption_above_check.is_sensitive() && imp.caption_above_check.is_active();
        let has_spoiler = imp.spoiler_check.is_sensitive() && imp.spoiler_check.is_active();

        // Decode every file off the main thread: a phone-sized photo takes a
        // noticeable moment, and decoding them inline froze the whole window.
        let built = gio::spawn_blocking(move || {
            let mut contents: Vec<(MediaKind, InputMessageContent)> =
                Vec::with_capacity(paths.len());
            for (index, path) in paths.iter().enumerate() {
                // The caption belongs to the send as a whole, so it rides on
                // the first file only (an album's primary).
                let caption = (index == 0).then(|| caption.clone()).flatten();
                contents.push(build_content(
                    path,
                    send_as_file,
                    caption,
                    show_caption_above_media,
                    has_spoiler,
                ));
            }
            contents
        })
        .await;

        let contents = match built {
            Ok(contents) => contents,
            Err(e) => {
                log::warn!("Media decode task failed: {e:?}");
                self.restore_send_actions();
                return;
            }
        };

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        let topic = imp.topic.borrow().clone();

        if edit_message_id != 0 {
            let Some((_, content)) = contents.into_iter().next() else {
                self.restore_send_actions();
                return;
            };
            let result = tdlib::functions::edit_message_media(
                chat_id,
                edit_message_id,
                content,
                client_id,
            )
            .await;
            match result {
                Ok(_) => {
                    let on_saved = imp.on_saved.take();
                    if let Some(on_saved) = on_saved {
                        on_saved();
                    }
                    self.finish();
                }
                Err(e) => {
                    log::warn!("Failed to replace the media: {e:?}");
                    self.show_toast(e.message);
                    self.restore_send_actions();
                }
            }
            return;
        }

        let reply_to_message_id = *imp.reply_to.get().unwrap();
        let mut reply_to = if reply_to_message_id != 0 {
            Some(InputMessageReplyTo::Message(InputMessageReplyToMessage {
                message_id: reply_to_message_id,
                quote: imp.reply_quote.borrow().clone(),
                ..Default::default()
            }))
        } else {
            None
        };

        // Files that may share an album (photos with videos, documents with
        // documents, audio with audio, at most ten) go out together so every
        // client groups them into one bubble; everything else is sent on its
        // own, in the picked order. Only the first send carries the reply
        // target. Upload progress belongs to the chat bubbles, so the window
        // closes as soon as TDLib has accepted the messages.
        let kinds: Vec<MediaKind> = contents.iter().map(|(kind, _)| *kind).collect();
        let mut contents: Vec<Option<InputMessageContent>> =
            contents.into_iter().map(|(_, content)| Some(content)).collect();
        let mut result = Ok(());
        for group in album_groups(&kinds) {
            let mut members: Vec<InputMessageContent> = group
                .iter()
                .filter_map(|index| contents[*index].take())
                .collect();
            let sent = if members.len() == 1 {
                tdlib::functions::send_message(
                    chat_id,
                    topic.clone(),
                    reply_to.take(),
                    options.clone(),
                    members.remove(0),
                    client_id,
                )
                .await
                .map(|_| ())
            } else {
                tdlib::functions::send_message_album(
                    chat_id,
                    topic.clone(),
                    reply_to.take(),
                    options.clone(),
                    members,
                    client_id,
                )
                .await
                .map(|_| ())
            };
            if let Err(e) = sent {
                result = Err(e);
                break;
            }
        }

        if result.is_ok()
            && let Some(text) = overflow_text
        {
            let text_limit = chat
                .session_()
                .option_i64("message_text_length_max")
                .and_then(|value| usize::try_from(value).ok())
                .filter(|value| *value > 0)
                .unwrap_or(text_split::DEFAULT_TEXT_LENGTH_MAX);
            for part in text_split::split_formatted_text(&text, text_limit) {
                let content = InputMessageContent::InputMessageText(InputMessageText {
                    text: part,
                    link_preview_options: None,
                    clear_draft: false,
                });
                if let Err(e) = tdlib::functions::send_message(
                    chat_id,
                    topic.clone(),
                    None,
                    options.clone(),
                    content,
                    client_id,
                )
                .await
                {
                    result = Err(e);
                    break;
                }
            }
        }

        match result {
            Ok(()) => self.finish(),
            Err(e) => {
                self.show_toast(e.message);
                self.restore_send_actions();
            }
        }
    }

    fn restore_send_actions(&self) {
        for action in SEND_ACTIONS {
            self.action_set_enabled(action, true);
        }
    }
}

/// Every action that sends: locked together while a send is under way.
const SEND_ACTIONS: [&str; 4] = [
    "send-media-window.send-message",
    "send-media-window.send-as-file",
    "send-media-window.send-silently",
    "send-media-window.send-scheduled",
];

/// The last path component, for titles and tooltips.
fn file_display_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

/// The themed icon of the file's content type, as a preview for files that
/// are not images.
fn file_icon_paintable(widget: &impl IsA<gtk::Widget>, path: &str) -> gdk::Paintable {
    let (content_type, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    let icon = gio::content_type_get_icon(&content_type);
    let widget = widget.as_ref();
    gtk::IconTheme::for_display(&widget.display())
        .lookup_by_gicon(
            &icon,
            96,
            widget.scale_factor().max(1),
            widget.direction(),
            gtk::IconLookupFlags::empty(),
        )
        .upcast()
}

/// Builds the message content one file goes out as.
///
/// There is no cheap way to probe video or audio metadata here (GStreamer is
/// not a dependency), so duration and dimensions are left at zero for the
/// server to fill in, and videos are marked as streamable.
fn build_content(
    path: &str,
    send_as_file: bool,
    caption: Option<tdlib::types::FormattedText>,
    show_caption_above_media: bool,
    has_spoiler: bool,
) -> (MediaKind, tdlib::enums::InputMessageContent) {
    use tdlib::enums::InputMessageContent;
    use tdlib::types::*;

    let file = tdlib::enums::InputFile::Local(InputFileLocal {
        path: path.to_owned(),
    });
    let document = |file, caption| {
        InputMessageContent::InputMessageDocument(InputMessageDocument {
            document: InputDocument {
                document: file,
                thumbnail: None,
                // Sent as a file on purpose: keep it a file.
                disable_content_type_detection: true,
            },
            caption,
        })
    };

    let kind = media_kind_for_path(path, send_as_file);
    match kind {
        MediaKind::Photo => match utils::decode_image_from_path(path) {
            Ok(texture) => (
                kind,
                InputMessageContent::InputMessagePhoto(InputMessagePhoto {
                    photo: InputPhoto {
                        photo: file,
                        thumbnail: None,
                        video: None,
                        added_sticker_file_ids: vec![],
                        width: texture.intrinsic_width(),
                        height: texture.intrinsic_height(),
                    },
                    caption,
                    show_caption_above_media,
                    self_destruct_type: None,
                    has_spoiler,
                }),
            ),
            // Not decodable as an image after all: fall back to a document.
            Err(_) => (MediaKind::Document, document(file, caption)),
        },
        MediaKind::Video => (
            kind,
            InputMessageContent::InputMessageVideo(InputMessageVideo {
                video: InputVideo {
                    video: file,
                    thumbnail: None,
                    cover: None,
                    start_timestamp: 0,
                    added_sticker_file_ids: vec![],
                    duration: 0,
                    width: 0,
                    height: 0,
                    supports_streaming: true,
                },
                caption,
                show_caption_above_media,
                self_destruct_type: None,
                has_spoiler,
            }),
        ),
        MediaKind::Animation => (
            kind,
            InputMessageContent::InputMessageAnimation(InputMessageAnimation {
                animation: InputAnimation {
                    animation: file,
                    thumbnail: None,
                    added_sticker_file_ids: vec![],
                    duration: 0,
                    width: 0,
                    height: 0,
                },
                caption,
                show_caption_above_media,
                has_spoiler,
            }),
        ),
        MediaKind::Audio => (
            kind,
            InputMessageContent::InputMessageAudio(InputMessageAudio {
                audio: InputAudio {
                    audio: file,
                    album_cover_thumbnail: None,
                    duration: 0,
                    title: String::new(),
                    performer: String::new(),
                },
                caption,
            }),
        ),
        MediaKind::Document => (kind, document(file, caption)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_goes_out_as_streamable_video() {
        let (kind, content) = build_content("/tmp/clip.mp4", false, None, true, true);
        assert_eq!(kind, MediaKind::Video);
        let tdlib::enums::InputMessageContent::InputMessageVideo(video) = content else {
            panic!("not a video");
        };
        assert!(video.video.supports_streaming);
        assert!(video.show_caption_above_media && video.has_spoiler);
    }

    #[test]
    fn gif_and_audio_use_their_own_content_types() {
        let (kind, content) = build_content("/tmp/fun.gif", false, None, false, false);
        assert_eq!(kind, MediaKind::Animation);
        assert!(matches!(
            content,
            tdlib::enums::InputMessageContent::InputMessageAnimation(_)
        ));
        let (kind, content) = build_content("/tmp/song.mp3", false, None, false, false);
        assert_eq!(kind, MediaKind::Audio);
        assert!(matches!(
            content,
            tdlib::enums::InputMessageContent::InputMessageAudio(_)
        ));
    }

    #[test]
    fn send_as_file_makes_everything_a_document() {
        for path in ["/tmp/a.jpg", "/tmp/clip.mp4", "/tmp/fun.gif", "/tmp/x.pdf"] {
            let (kind, content) = build_content(path, true, None, false, false);
            assert_eq!(kind, MediaKind::Document);
            assert!(matches!(
                content,
                tdlib::enums::InputMessageContent::InputMessageDocument(_)
            ));
        }
    }

    #[test]
    fn undecodable_photo_falls_back_to_a_document() {
        let (kind, content) =
            build_content("/nonexistent/missing.jpg", false, None, false, false);
        assert_eq!(kind, MediaKind::Document);
        assert!(matches!(
            content,
            tdlib::enums::InputMessageContent::InputMessageDocument(_)
        ));
    }
}

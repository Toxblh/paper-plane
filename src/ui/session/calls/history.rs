use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;

use crate::model;
use crate::model::calls::text;
use crate::strings;
use crate::ui;
use crate::utils;

/// How many calls one `searchCallMessages` asks for.
const PAGE_SIZE: i32 = 50;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/calls/history.ui")]
    pub(crate) struct CallsDialog {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// The offset of the next page; empty when everything is loaded.
        pub(super) next_offset: RefCell<String>,
        /// Bumped on every reload, so that a slow answer of an older
        /// request does not land in the list of a newer one.
        pub(super) generation: Cell<u32>,
        pub(super) more_row: RefCell<Option<adw::ButtonRow>>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) missed_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) empty_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub(super) list_box: TemplateChild<gtk::ListBox>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CallsDialog {
        const NAME: &'static str = "PaplCallsDialog";
        type Type = super::CallsDialog;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for CallsDialog {}
    impl WidgetImpl for CallsDialog {}
    impl AdwDialogImpl for CallsDialog {}
}

glib::wrapper! {
    /// The calls history: all calls or the missed ones, with call-back buttons.
    pub(crate) struct CallsDialog(ObjectSubclass<imp::CallsDialog>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl CallsDialog {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.session.set(Some(session));
        // One of the two linked buttons is always active: a toggle of this
        // one is a change of the filter.
        imp.missed_button.connect_toggled(clone!(
            #[weak]
            obj,
            move |_| obj.reload()
        ));
        obj.reload();
        obj
    }

    fn only_missed(&self) -> bool {
        self.imp().missed_button.is_active()
    }

    fn reload(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        imp.next_offset.take();
        imp.more_row.take();
        imp.list_box.remove_all();
        imp.stack.set_visible_child_name("loading");
        self.load_more();
    }

    fn load_more(&self) {
        let imp = self.imp();
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let generation = imp.generation.get();
        let offset = imp.next_offset.borrow().clone();
        let only_missed = self.only_missed();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::search_call_messages(
                    offset,
                    PAGE_SIZE,
                    only_missed,
                    session.client_().id(),
                )
                .await;
                if obj.imp().generation.get() != generation {
                    return;
                }
                match result {
                    Ok(tdlib::enums::FoundMessages::FoundMessages(found)) => {
                        obj.append(&session, found)
                    }
                    Err(e) => {
                        obj.imp().toast_overlay.add_toast(
                            adw::Toast::builder()
                                .title(&e.message)
                                .use_markup(false)
                                .build(),
                        );
                        obj.finish_page();
                    }
                }
            }
        ));
    }

    fn append(&self, session: &model::ClientStateSession, found: tdlib::types::FoundMessages) {
        let imp = self.imp();
        if let Some(row) = imp.more_row.take() {
            imp.list_box.remove(&row);
        }
        for message in &found.messages {
            if let Some(row) = self.call_row(session, message) {
                imp.list_box.append(&row);
            }
        }
        imp.next_offset.replace(found.next_offset);
        if !imp.next_offset.borrow().is_empty() {
            let row = adw::ButtonRow::builder().title(gettext("Show More")).build();
            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |row| {
                    row.set_sensitive(false);
                    obj.load_more();
                }
            ));
            imp.list_box.append(&row);
            imp.more_row.replace(Some(row));
        }
        self.finish_page();
    }

    fn finish_page(&self) {
        let imp = self.imp();
        if imp.list_box.first_child().is_some() {
            imp.stack.set_visible_child_name("list");
        } else {
            imp.empty_page.set_title(&if self.only_missed() {
                gettext("No Missed Calls")
            } else {
                gettext("No Calls")
            });
            imp.stack.set_visible_child_name("empty");
        }
    }

    fn call_row(
        &self,
        session: &model::ClientStateSession,
        message: &tdlib::types::Message,
    ) -> Option<adw::ActionRow> {
        let call = match &message.content {
            tdlib::enums::MessageContent::MessageCall(call) => call,
            tdlib::enums::MessageContent::MessageGroupCall(call) => {
                return self.group_call_row(session, message, call);
            }
            _ => return None,
        };
        // A call lives in the private chat with the other user, whose
        // identifier is the chat's.
        let user_id = message.chat_id;
        if user_id <= 0 {
            return None;
        }
        let user = session.user_or_fetch(user_id);

        let mut subtitle =
            text::call_message_text(message.is_outgoing, call.is_video, &call.discard_reason);
        if call.duration > 0 {
            subtitle.push_str(&format!(" ({})", text::format_call_duration(call.duration)));
        }
        subtitle.push_str(" · ");
        subtitle.push_str(&strings::format_date_time(message.date));

        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&strings::user_display_name(&user, true)))
            .subtitle(glib::markup_escape_text(&subtitle))
            .build();
        if text::call_message_is_missed(message.is_outgoing, &call.discard_reason) {
            row.add_css_class("error");
        }

        let avatar = ui::Avatar::new();
        avatar.set_size(40);
        avatar.set_item(Some(user.upcast()));
        row.add_prefix(&avatar);

        for (icon, tooltip, is_video) in [
            ("camera-video-symbolic", gettext("Video Call"), true),
            ("call-start-symbolic", gettext("Call"), false),
        ] {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.call_back(user_id, is_video)
            ));
            row.add_suffix(&button);
        }
        Some(row)
    }

    /// The row of a conference call message (`messageGroupCall`): who else
    /// took part, whether it was missed, and a button to open the chat the
    /// message is in (a conference is rejoined from its message).
    fn group_call_row(
        &self,
        session: &model::ClientStateSession,
        message: &tdlib::types::Message,
        call: &tdlib::types::MessageGroupCall,
    ) -> Option<adw::ActionRow> {
        let chat = session.try_chat(message.chat_id);
        let others = call
            .other_participant_ids
            .iter()
            .map(|sender| {
                super::sender_name(session, model::calls::sender_id(sender))
            })
            .collect::<Vec<_>>();
        let title = match (&chat, others.is_empty()) {
            (_, false) => others.join(", "),
            (Some(chat), true) => chat.title(),
            (None, true) => gettext("Group Call"),
        };

        let mut subtitle = text::group_call_message_text(
            message.is_outgoing,
            call.is_video,
            call.is_active,
            call.was_missed,
        );
        if call.duration > 0 {
            subtitle.push_str(&format!(" ({})", text::format_call_duration(call.duration)));
        }
        subtitle.push_str(" · ");
        subtitle.push_str(&strings::format_date_time(message.date));

        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&title))
            .subtitle(glib::markup_escape_text(&subtitle))
            .build();
        if call.was_missed && !message.is_outgoing {
            row.add_css_class("error");
        }

        let avatar = ui::Avatar::new();
        avatar.set_size(40);
        avatar.set_item(chat.map(|chat| chat.upcast()));
        row.add_prefix(&avatar);

        let (chat_id, message_id) = (message.chat_id, message.id);
        let button = gtk::Button::builder()
            .icon_name("go-next-symbolic")
            .tooltip_text(gettext("Show in Chat"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.show_in_chat(chat_id, message_id)
        ));
        row.add_suffix(&button);
        Some(row)
    }

    /// Closes the dialog and reveals the call's message in its chat.
    fn show_in_chat(&self, chat_id: i64, message_id: i64) {
        let session = self
            .root()
            .and_then(|root| utils::descendant::<_, ui::Session>(&root));
        self.close();
        if let Some(session) = session {
            session.reveal_message_in_chat(chat_id, message_id);
        }
    }

    fn call_back(&self, user_id: i64, is_video: bool) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        // The call window opens through the manager's "call-added".
        if session.call_manager().start_call(user_id, is_video).is_some() {
            self.close();
        } else {
            self.imp()
                .toast_overlay
                .add_toast(
                    adw::Toast::builder()
                        .title(gettext("You are already in a call"))
                        .use_markup(false)
                        .build(),
                );
        }
    }
}

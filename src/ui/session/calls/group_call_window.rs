use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use tdlib::enums::InviteGroupCallParticipantResult;

use super::participant_row;
use super::sender_name;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::calls::GroupCall;
use crate::model::calls::GroupCallParticipant;
use crate::model::calls::JoinError;
use crate::model::calls::JoinState;
use crate::model::calls::sender_id;
use crate::model::calls::text;
use crate::strings;
use crate::ui;
use crate::utils;

/// `inviteVideoChatParticipants` takes at most this many users at once.
const MAX_INVITES: usize = 10;
/// A video chat can be scheduled at most 8 days ahead, in minutes.
const MAX_SCHEDULE_MINUTES: f64 = 8.0 * 24.0 * 60.0;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/calls/group_call_window.ui")]
    pub(crate) struct GroupCallWindow {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) group_call: OnceCell<GroupCall>,
        /// The chat of a video chat; `None` for a conference call.
        pub(super) chat: RefCell<Option<model::Chat>>,
        pub(super) handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
        pub(super) actions: OnceCell<gio::SimpleActionGroup>,
        #[template_child]
        pub(super) window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub(super) recording_image: TemplateChild<gtk::Image>,
        #[template_child]
        pub(super) banner: TemplateChild<adw::Banner>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) status_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub(super) start_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) verification_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) verification_row: TemplateChild<adw::ActionRow>,
        #[template_child]
        pub(super) participants_list: TemplateChild<gtk::ListBox>,
        #[template_child]
        pub(super) more_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) hand_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) join_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) leave_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GroupCallWindow {
        const NAME: &'static str = "PaplGroupCallWindow";
        type Type = super::GroupCallWindow;
        type ParentType = adw::Window;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for GroupCallWindow {
        fn dispose(&self) {
            for (object, handler) in self.handlers.take() {
                object.disconnect(handler);
            }
        }
    }

    impl WidgetImpl for GroupCallWindow {}

    impl WindowImpl for GroupCallWindow {
        fn close_request(&self) -> glib::Propagation {
            // Closing the window leaves the call.
            if let Some(session) = self.session.upgrade()
                && let Some(group_call) = self.group_call.get().cloned()
                && group_call.join_state() != JoinState::NotJoined
            {
                utils::spawn(async move {
                    session.call_manager().leave_group_call(&group_call).await;
                });
            }
            self.parent_close_request()
        }
    }

    impl AdwWindowImpl for GroupCallWindow {}
}

glib::wrapper! {
    /// The window of a video chat or conference call: the participants panel
    /// and the controls.
    pub(crate) struct GroupCallWindow(ObjectSubclass<imp::GroupCallWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl GroupCallWindow {
    /// Shows the window of `group_call`, raising it if it exists already, and
    /// joins an active call. `chat` is the chat of a video chat.
    pub(crate) fn present_for(
        session: &model::ClientStateSession,
        group_call: &GroupCall,
        chat: Option<&model::Chat>,
        parent: Option<&gtk::Window>,
    ) {
        let existing = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|window| window.downcast::<Self>().ok())
            .find(|window| window.group_call() == group_call);
        if let Some(window) = existing {
            window.present();
            return;
        }

        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.session.set(Some(session));
        imp.group_call.set(group_call.clone()).unwrap();
        imp.chat.replace(chat.cloned());
        if let Some(parent) = parent {
            obj.set_application(parent.application().as_ref());
        }
        obj.setup();
        obj.present();

        utils::spawn(clone!(
            #[weak]
            obj,
            #[strong]
            session,
            async move {
                if let Err(e) = session
                    .call_manager()
                    .fetch_group_call(obj.group_call().id())
                    .await
                {
                    obj.toast(&e.message);
                }
                if obj.group_call().is_active()
                    && obj.group_call().join_state() == JoinState::NotJoined
                {
                    obj.join();
                }
            }
        ));
    }

    /// Opens a group call that is not bound to a chat by its link. Without a
    /// media engine the call cannot be joined: its participants are shown.
    pub(crate) fn present_for_link(
        session: &model::ClientStateSession,
        link: &str,
        parent: &impl IsA<gtk::Widget>,
    ) {
        let input = tdlib::enums::InputGroupCall::Link(tdlib::types::InputGroupCallLink {
            link: link.to_owned(),
        });
        Self::present_for_input(session, input, parent);
    }

    /// Opens a group call that is not bound to a chat: by its link or by the
    /// message that invited the current user to it.
    pub(crate) fn present_for_input(
        session: &model::ClientStateSession,
        input: tdlib::enums::InputGroupCall,
        parent: &impl IsA<gtk::Widget>,
    ) {
        let parent = parent.upcast_ref::<gtk::Widget>().clone();
        let session = session.clone();
        utils::spawn(async move {
            let manager = session.call_manager();
            match manager.join_group_call(input.clone()).await {
                Ok(group_call) => {
                    let window = parent.root().and_downcast::<gtk::Window>();
                    Self::present_for(&session, &group_call, None, window.as_ref());
                }
                Err(JoinError::NotBuilt) => {
                    let names = match manager.conference_participants(input).await {
                        Ok(participants) => participants
                            .iter()
                            .map(|sender| sender_name(&session, sender_id(sender)))
                            .collect::<Vec<_>>()
                            .join("\n"),
                        Err(e) => e.message,
                    };
                    let dialog = adw::AlertDialog::builder()
                        .heading(gettext("Group Call"))
                        .body(format!("{}\n\n{}", text::not_in_this_build(), names))
                        .build();
                    dialog.add_response("close", &gettext("Close"));
                    dialog.present(Some(&parent));
                }
                Err(e) => utils::show_toast(&parent, e.text()),
            }
        });
    }

    fn group_call(&self) -> &GroupCall {
        self.imp().group_call.get().unwrap()
    }

    fn session(&self) -> Option<model::ClientStateSession> {
        self.imp().session.upgrade()
    }

    fn client_id(&self) -> Option<i32> {
        Some(self.session()?.client_().id())
    }

    fn chat(&self) -> Option<model::Chat> {
        self.imp().chat.borrow().clone()
    }

    fn toast(&self, text: &str) {
        self.imp().toast_overlay.add_toast(
            adw::Toast::builder()
                .title(text)
                .use_markup(false)
                .build(),
        );
    }

    /// Runs a TDLib request and shows its error, if any.
    fn run<F>(&self, future: F)
    where
        F: std::future::Future<Output = Result<(), tdlib::types::Error>> + 'static,
    {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = future.await {
                    obj.toast(&e.message);
                }
            }
        ));
    }

    fn setup(&self) {
        let imp = self.imp();
        let group_call = self.group_call().clone();
        let participants = group_call.participants();

        if let Some(session) = self.session() {
            imp.participants_list.bind_model(
                Some(&participants),
                clone!(
                    #[weak]
                    session,
                    #[weak]
                    group_call,
                    #[upgrade_or_panic]
                    move |item| {
                        let participant = item.downcast_ref::<GroupCallParticipant>().unwrap();
                        participant_row::build(&session, &group_call, participant)
                    }
                ),
            );
        }

        let update = clone!(
            #[weak(rename_to = obj)]
            self,
            move || obj.update()
        );
        let handler = group_call.connect_notify_local(None, {
            let update = update.clone();
            move |_, _| update()
        });
        imp.handlers
            .borrow_mut()
            .push((group_call.clone().upcast(), handler));
        let handler = participants.connect_items_changed({
            let update = update.clone();
            move |_, _, _, _| update()
        });
        imp.handlers
            .borrow_mut()
            .push((participants.clone().upcast(), handler));

        imp.join_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.join()
        ));
        imp.leave_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.close()
        ));
        imp.start_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if let Some(client_id) = obj.client_id() {
                    obj.run(tdlib::functions::start_scheduled_video_chat(
                        obj.group_call().id(),
                        client_id,
                    ));
                }
            }
        ));
        imp.more_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if let Some(session) = obj.session() {
                    let id = obj.group_call().id();
                    utils::spawn(async move {
                        session.call_manager().load_participants(id).await;
                    });
                }
            }
        ));
        imp.mute_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.set_own_muted(button.is_active())
        ));
        imp.hand_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.set_own_hand_raised(button.is_active())
        ));

        self.setup_actions();
        self.update();
    }

    fn setup_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, f: fn(&Self)| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| f(&obj)
            ));
            group.add_action(&action);
        };
        add("invite", Self::invite);
        add("copy-link", Self::copy_link);
        add("edit-title", Self::edit_title);
        add("share-screen", Self::share_screen);
        add("watch-stream", Self::watch_stream);
        add("rtmp", Self::show_rtmp_url);
        add("end", Self::end);
        self.insert_action_group("group-call", Some(&group));
        self.imp().actions.set(group).unwrap();
    }

    fn set_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .imp()
            .actions
            .get()
            .and_then(|group| group.lookup_action(name))
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
    }

    fn own_participant(&self) -> Option<GroupCallParticipant> {
        let participants = self.group_call().participants();
        (0..participants.n_items())
            .filter_map(|position| {
                participants
                    .item(position)
                    .and_downcast::<GroupCallParticipant>()
            })
            .find(|participant| participant.is_current_user())
    }

    fn update(&self) {
        let imp = self.imp();
        let group_call = self.group_call();
        let td = group_call.td();
        let join_state = group_call.join_state();
        let is_active = group_call.is_active();
        let scheduled = group_call.scheduled_start_date();
        let can_manage = group_call.can_be_managed();
        let is_video_chat = td.as_ref().is_none_or(|td| td.is_video_chat);
        let count = group_call.participant_count().max(0) as u32;
        let count_text = ngettext_f(
            "{n} participant",
            "{n} participants",
            count,
            &[("n", &count.to_string())],
        );

        let title = group_call.title();
        let title = if !title.is_empty() {
            title
        } else if let Some(chat) = self.chat() {
            chat.title()
        } else if is_video_chat {
            gettext("Video Chat")
        } else {
            gettext("Group Call")
        };
        imp.window_title.set_title(&title);
        imp.window_title
            .set_subtitle(&if td.is_some() && is_active {
                count_text.clone()
            } else {
                String::new()
            });
        self.set_title(Some(&title));
        imp.recording_image.set_visible(group_call.is_recording());

        // The honest notice: looking without joining.
        imp.banner.set_title(&text::no_media_notice());
        imp.banner.set_revealed(join_state == JoinState::Viewing);

        // Conference calls show the emoji of their encryption state.
        let emojis = group_call.verification_emojis();
        imp.verification_list
            .set_visible(td.is_some() && !is_video_chat);
        imp.verification_row.set_subtitle(&if emojis.is_empty() {
            gettext("Verifying…")
        } else {
            emojis
        });

        let has_rows = group_call.participants().n_items() > 0;
        let page = if td.is_none() {
            "loading"
        } else if has_rows {
            "list"
        } else {
            let (page_title, description) = if scheduled != 0 && !is_active {
                (
                    gettext("Scheduled"),
                    gettext_f(
                        "Starts {date}",
                        &[("date", &strings::format_date_time(scheduled))],
                    ),
                )
            } else if !is_active {
                (gettext("The video chat has ended"), String::new())
            } else if join_state == JoinState::Viewing {
                (count_text, self.recent_speakers_text())
            } else {
                (count_text, gettext("Join to see who is here"))
            };
            imp.status_page.set_title(&page_title);
            imp.status_page.set_description(Some(&description));
            "status"
        };
        imp.stack.set_visible_child_name(page);
        imp.start_button
            .set_visible(scheduled != 0 && !is_active && can_manage);
        imp.more_button.set_visible(
            join_state == JoinState::Joined
                && td.as_ref().is_some_and(|td| !td.loaded_all_participants),
        );

        let joined = join_state == JoinState::Joined;
        imp.join_button.set_visible(!joined && is_active);
        imp.join_button
            .set_sensitive(join_state != JoinState::Joining);
        imp.leave_button.set_visible(joined);
        imp.mute_button.set_sensitive(joined);
        imp.hand_button.set_sensitive(joined);
        if let Some(own) = self.own_participant() {
            if imp.mute_button.is_active() != own.is_muted_for_all_users() {
                imp.mute_button.set_active(own.is_muted_for_all_users());
            }
            if imp.hand_button.is_active() != own.is_hand_raised() {
                imp.hand_button.set_active(own.is_hand_raised());
            }
        }

        self.set_action_enabled("invite", is_active);
        self.set_action_enabled("copy-link", td.is_some());
        self.set_action_enabled("edit-title", can_manage && is_video_chat);
        self.set_action_enabled("rtmp", can_manage && self.chat().is_some());
        self.set_action_enabled("end", can_manage);
    }

    /// Who spoke recently, for a call that is only looked at.
    fn recent_speakers_text(&self) -> String {
        let (Some(session), Some(td)) = (self.session(), self.group_call().td()) else {
            return String::new();
        };
        let names: Vec<String> = td
            .recent_speakers
            .iter()
            .map(|speaker| sender_name(&session, sender_id(&speaker.participant_id)))
            .collect();
        if names.is_empty() {
            gettext("The list of participants is only available after joining.")
        } else {
            gettext_f(
                "Recently speaking: {names}. The full list is only available after joining.",
                &[("names", &names.join(", "))],
            )
        }
    }

    fn join(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let group_call = self.group_call().clone();
        // Join as the participant the chat prefers (a channel, for example).
        let participant_id = self
            .chat()
            .and_then(|chat| session.call_manager().video_chat(chat.id()))
            .and_then(|video_chat| video_chat.default_participant_id);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = session
                    .call_manager()
                    .join_video_chat(&group_call, participant_id, String::new())
                    .await;
                match result {
                    Ok(()) => {}
                    // The banner already says it.
                    Err(JoinError::NotBuilt) => {}
                    Err(e) => obj.toast(&e.text()),
                }
            }
        ));
    }

    fn set_own_muted(&self, muted: bool) {
        let (Some(session), Some(own)) = (self.session(), self.own_participant()) else {
            return;
        };
        if own.is_muted_for_all_users() == muted {
            return;
        }
        if !muted && !own.can_unmute_self() {
            self.imp().mute_button.set_active(true);
            self.toast(&gettext(
                "Only administrators can let you speak. Raise your hand to ask.",
            ));
            return;
        }
        let id = self.group_call().id();
        session.call_manager().set_group_muted(id, muted);
        self.run(tdlib::functions::toggle_group_call_participant_is_muted(
            id,
            own.message_sender(),
            muted,
            session.client_().id(),
        ));
    }

    fn set_own_hand_raised(&self, raised: bool) {
        let (Some(client_id), Some(own)) = (self.client_id(), self.own_participant()) else {
            return;
        };
        if own.is_hand_raised() == raised {
            return;
        }
        self.run(
            tdlib::functions::toggle_group_call_participant_is_hand_raised(
                self.group_call().id(),
                own.message_sender(),
                raised,
                client_id,
            ),
        );
    }

    // ---- menu ----

    fn share_screen(&self) {
        let Some(session) = self.session() else {
            return;
        };
        if let Err(e) = session
            .call_manager()
            .screen_sharing_payload(self.group_call().id())
        {
            self.toast(&e.text());
        }
    }

    fn watch_stream(&self) {
        let Some(session) = self.session() else {
            return;
        };
        if let Err(e) = session
            .call_manager()
            .start_stream_playback(self.group_call().id())
        {
            self.toast(&e.text());
        }
    }

    fn copy_link(&self) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        let group_call = self.group_call().clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let is_video_chat = group_call.is_video_chat();
                let link = if is_video_chat {
                    tdlib::functions::get_video_chat_invite_link(group_call.id(), false, client_id)
                        .await
                        .map(|tdlib::enums::HttpUrl::HttpUrl(url)| url.url)
                } else {
                    Ok(group_call.td().map(|td| td.invite_link).unwrap_or_default())
                };
                match link {
                    Ok(link) if !link.is_empty() => {
                        obj.clipboard().set_text(&link);
                        obj.toast(&gettext("Link copied"));
                    }
                    Ok(_) => obj.toast(&gettext("This call has no invite link")),
                    Err(e) => obj.toast(&e.message),
                }
            }
        ));
    }

    fn edit_title(&self) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        let entry = gtk::Entry::builder()
            .text(self.group_call().title())
            .max_length(64)
            .activates_default(true)
            .build();
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Video Chat Title"))
            .extra_child(&entry)
            .build();
        dialog.add_responses(&[("cancel", &gettext("Cancel")), ("save", &gettext("Save"))]);
        dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("save"));
        dialog.connect_response(
            Some("save"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.run(tdlib::functions::set_video_chat_title(
                        obj.group_call().id(),
                        entry.text().to_string(),
                        client_id,
                    ));
                }
            ),
        );
        dialog.present(Some(self));
    }

    fn end(&self) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        let dialog = ui::destructive_confirmation_dialog(
            &gettext("End Video Chat?"),
            &gettext("The call will end for all participants."),
            ("cancel", &gettext("Cancel")),
            ("end", &gettext("End")),
        );
        dialog.connect_response(
            Some("end"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.run(tdlib::functions::end_group_call(
                        obj.group_call().id(),
                        client_id,
                    ));
                }
            ),
        );
        dialog.present(Some(self));
    }

    /// The RTMP server address and stream key, for streaming with an
    /// external application.
    fn show_rtmp_url(&self) {
        let (Some(client_id), Some(chat)) = (self.client_id(), self.chat()) else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let rtmp = match tdlib::functions::get_video_chat_rtmp_url(chat.id(), client_id)
                    .await
                {
                    Ok(tdlib::enums::RtmpUrl::RtmpUrl(rtmp)) => rtmp,
                    Err(e) => {
                        obj.toast(&e.message);
                        return;
                    }
                };
                let list = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .build();
                for (title, value) in [
                    (gettext("Server URL"), &rtmp.url),
                    (gettext("Stream Key"), &rtmp.stream_key),
                ] {
                    let row = adw::ActionRow::builder()
                        .title(title)
                        .subtitle(glib::markup_escape_text(value))
                        .subtitle_selectable(true)
                        .css_classes(["property"])
                        .build();
                    let copy = gtk::Button::builder()
                        .icon_name("edit-copy-symbolic")
                        .tooltip_text(gettext("Copy"))
                        .valign(gtk::Align::Center)
                        .css_classes(["flat"])
                        .build();
                    let value = value.clone();
                    copy.connect_clicked(move |button| button.clipboard().set_text(&value));
                    row.add_suffix(&copy);
                    list.append(&row);
                }
                let dialog = adw::AlertDialog::builder()
                    .heading(gettext("Streaming Settings"))
                    .body(gettext(
                        "Use these in your streaming application. Never share the stream key.",
                    ))
                    .extra_child(&list)
                    .build();
                dialog.add_response("close", &gettext("Close"));
                dialog.present(Some(&obj));
            }
        ));
    }

    /// Lets the user pick contacts and invites them.
    fn invite(&self) {
        let Some(session) = self.session() else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let contacts = match session.fetch_contacts().await {
                    Ok(contacts) => contacts,
                    Err(e) => {
                        obj.toast(&e.message);
                        return;
                    }
                };
                let list = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .build();
                let mut checks = Vec::new();
                for user in &contacts {
                    let check = gtk::CheckButton::new();
                    check.set_valign(gtk::Align::Center);
                    let row = adw::ActionRow::builder()
                        .title(glib::markup_escape_text(&strings::user_display_name(
                            user, true,
                        )))
                        .activatable_widget(&check)
                        .build();
                    row.add_prefix(&check);
                    list.append(&row);
                    checks.push((user.id(), check));
                }
                let scrolled = gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .propagate_natural_height(true)
                    .max_content_height(360)
                    .child(&list)
                    .build();
                let dialog = adw::AlertDialog::builder()
                    .heading(gettext("Invite Members"))
                    .extra_child(&scrolled)
                    .build();
                if contacts.is_empty() {
                    dialog.set_body(&gettext("You have no contacts to invite."));
                }
                dialog.add_responses(&[
                    ("cancel", &gettext("Cancel")),
                    ("invite", &gettext("Invite")),
                ]);
                dialog.set_response_appearance("invite", adw::ResponseAppearance::Suggested);
                dialog.connect_response(
                    Some("invite"),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| {
                            let user_ids: Vec<i64> = checks
                                .iter()
                                .filter(|(_, check)| check.is_active())
                                .map(|(user_id, _)| *user_id)
                                .collect();
                            obj.send_invites(user_ids);
                        }
                    ),
                );
                dialog.present(Some(&obj));
            }
        ));
    }

    fn send_invites(&self, user_ids: Vec<i64>) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        if user_ids.is_empty() {
            return;
        }
        let group_call = self.group_call().clone();
        let id = group_call.id();
        if group_call.is_video_chat() {
            if user_ids.len() > MAX_INVITES {
                self.toast(&gettext("At most 10 users can be invited at once"));
                return;
            }
            self.run(async move {
                tdlib::functions::invite_video_chat_participants(id, user_ids, client_id).await
            });
            return;
        }
        // A conference call invites one user at a time and answers for each.
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                for user_id in user_ids {
                    let result = tdlib::functions::invite_group_call_participant(
                        id, user_id, false, client_id,
                    )
                    .await;
                    let text = match result {
                        Ok(InviteGroupCallParticipantResult::Success(_)) => continue,
                        Ok(InviteGroupCallParticipantResult::UserPrivacyRestricted) => {
                            gettext("This user's privacy settings don't allow invitations")
                        }
                        Ok(InviteGroupCallParticipantResult::UserAlreadyParticipant) => {
                            gettext("This user already takes part in the call")
                        }
                        Ok(InviteGroupCallParticipantResult::UserWasBanned) => {
                            gettext("This user was removed from the call by its owner")
                        }
                        Err(e) => e.message,
                    };
                    obj.toast(&text);
                }
            }
        ));
    }
}

/// Asks for the details of a new video chat in `chat` and creates it:
/// started right away or scheduled, as an ordinary video chat or as an RTMP
/// stream (`createVideoChat`).
pub(crate) fn present_create_video_chat(parent: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    let title_row = adw::EntryRow::builder().title(gettext("Title")).build();
    let delay_row = adw::SpinRow::with_range(0.0, MAX_SCHEDULE_MINUTES, 5.0);
    delay_row.set_title(&gettext("Start In (Minutes)"));
    delay_row.set_subtitle(&gettext("0 starts the video chat now"));
    let rtmp_row = adw::SwitchRow::builder()
        .title(gettext("Stream With an External App"))
        .subtitle(gettext("Creates an RTMP stream instead of a video chat"))
        .build();
    let group = adw::PreferencesGroup::new();
    group.add(&title_row);
    group.add(&delay_row);
    group.add(&rtmp_row);

    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Start Video Chat"))
        .extra_child(&group)
        .build();
    dialog.add_responses(&[("cancel", &gettext("Cancel")), ("create", &gettext("Start"))]);
    dialog.set_response_appearance("create", adw::ResponseAppearance::Suggested);

    let parent = parent.upcast_ref::<gtk::Widget>().clone();
    dialog.connect_response(
        Some("create"),
        clone!(
            #[weak]
            parent,
            #[weak]
            chat,
            move |_, _| {
                let title = title_row.text().to_string();
                let delay_minutes = delay_row.value() as i64;
                // The server wants a date at least 10 seconds ahead; 0 is "now".
                let start_date = if delay_minutes > 0 {
                    (glib::DateTime::now_utc().map(|now| now.to_unix()).unwrap_or(0)
                        + delay_minutes * 60) as i32
                } else {
                    0
                };
                let is_rtmp_stream = rtmp_row.is_active();
                utils::spawn(async move {
                    let session = chat.session_();
                    let result = tdlib::functions::create_video_chat(
                        chat.id(),
                        title,
                        start_date,
                        is_rtmp_stream,
                        session.client_().id(),
                    )
                    .await;
                    match result {
                        Ok(tdlib::enums::GroupCallId::GroupCallId(id)) => {
                            let group_call = session.call_manager().group_call(id.id);
                            let window = parent.root().and_downcast::<gtk::Window>();
                            GroupCallWindow::present_for(
                                &session,
                                &group_call,
                                Some(&chat),
                                window.as_ref(),
                            );
                        }
                        Err(e) => utils::show_toast(&parent, e.message),
                    }
                });
            }
        ),
    );
    dialog.present(Some(&parent));
}

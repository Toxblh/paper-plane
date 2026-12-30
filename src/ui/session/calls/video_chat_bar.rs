use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;

use super::GroupCallWindow;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::calls::CallManager;
use crate::model::calls::GroupCall;
use crate::model::calls::JoinState;
use crate::strings;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/calls/video_chat_bar.ui")]
    pub(crate) struct VideoChatBar {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) manager: OnceCell<CallManager>,
        pub(super) manager_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) group_call: RefCell<Option<(GroupCall, glib::SignalHandlerId)>>,
        /// Whether the chat was asked for its video chat already.
        pub(super) asked: Cell<bool>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) subtitle_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) join_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for VideoChatBar {
        const NAME: &'static str = "PaplVideoChatBar";
        type Type = super::VideoChatBar;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for VideoChatBar {
        fn dispose(&self) {
            if let Some(manager) = self.manager.get()
                && let Some(handler) = self.manager_handler.take()
            {
                manager.disconnect(handler);
            }
            if let Some((group_call, handler)) = self.group_call.take() {
                group_call.disconnect(handler);
            }
        }
    }

    impl WidgetImpl for VideoChatBar {
        fn map(&self) {
            self.parent_map();
            // The details are only fetched for a bar that is on screen.
            self.obj().fetch();
        }
    }

    impl BoxImpl for VideoChatBar {}
}

glib::wrapper! {
    /// The bar of a chat's video chat: its title, how many take part, "Join".
    /// It hides itself while the chat has no video chat.
    pub(crate) struct VideoChatBar(ObjectSubclass<imp::VideoChatBar>)
        @extends gtk::Widget, gtk::Box,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl VideoChatBar {
    pub(crate) fn new(chat: &model::Chat) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        let manager = chat.session_().call_manager();
        imp.chat.set(chat.clone()).unwrap();

        let chat_id = chat.id();
        let handler = manager.connect_video_chat_changed(clone!(
            #[weak]
            obj,
            move |_, changed| {
                if changed == chat_id {
                    obj.refresh();
                }
            }
        ));
        imp.manager_handler.replace(Some(handler));
        imp.manager.set(manager).unwrap();

        imp.join_button.connect_clicked(clone!(
            #[weak]
            obj,
            move |_| obj.open()
        ));
        obj.refresh();
        obj
    }

    fn chat(&self) -> &model::Chat {
        self.imp().chat.get().unwrap()
    }

    fn manager(&self) -> &CallManager {
        self.imp().manager.get().unwrap()
    }

    fn current(&self) -> Option<GroupCall> {
        self.imp()
            .group_call
            .borrow()
            .as_ref()
            .map(|(group_call, _)| group_call.clone())
    }

    /// Follows the chat's current video chat, if it has one.
    fn refresh(&self) {
        let imp = self.imp();
        let group_call_id = self
            .manager()
            .video_chat(self.chat().id())
            .map(|video_chat| video_chat.group_call_id)
            .unwrap_or(0);

        if self.current().map(|group_call| group_call.id()) != Some(group_call_id) {
            if let Some((old, handler)) = imp.group_call.take() {
                old.disconnect(handler);
            }
            if group_call_id != 0 {
                let group_call = self.manager().group_call(group_call_id);
                let handler = group_call.connect_notify_local(
                    None,
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        move |_, _| obj.update()
                    ),
                );
                imp.group_call.replace(Some((group_call, handler)));
                if self.is_mapped() {
                    self.fetch();
                }
            }
        }
        self.update();
    }

    /// Loads what the bar shows: the group call, and — for a chat that was
    /// announced before the manager existed — the chat's video chat itself.
    fn fetch(&self) {
        let manager = self.manager().clone();
        if let Some(group_call) = self.current() {
            if group_call.td().is_none() {
                utils::spawn(async move {
                    if let Err(e) = manager.fetch_group_call(group_call.id()).await {
                        log::warn!("Failed to load a group call: {e:?}");
                    }
                });
            }
            return;
        }
        let chat_id = self.chat().id();
        if manager.video_chat(chat_id).is_some() || self.imp().asked.replace(true) {
            return;
        }
        let client_id = self.chat().session_().client_().id();
        utils::spawn(async move {
            // `getChat` is answered from TDLib's memory.
            if let Ok(tdlib::enums::Chat::Chat(chat)) =
                tdlib::functions::get_chat(chat_id, client_id).await
            {
                manager.set_chat_video_chat(chat_id, &chat.video_chat);
            }
        });
    }

    fn update(&self) {
        let imp = self.imp();
        let Some(group_call) = self.current() else {
            self.set_visible(false);
            return;
        };
        // An ended call stays known to TDLib for a moment: hide it.
        let td = group_call.td();
        let is_over = td
            .as_ref()
            .is_some_and(|td| !td.is_active && td.scheduled_start_date == 0);
        self.set_visible(!is_over);

        let title = group_call.title();
        imp.title_label.set_label(&if !title.is_empty() {
            title
        } else if td.as_ref().is_some_and(|td| td.is_rtmp_stream) {
            gettext("Live Stream")
        } else {
            gettext("Video Chat")
        });

        let scheduled = group_call.scheduled_start_date();
        let count = group_call.participant_count().max(0) as u32;
        imp.subtitle_label.set_label(&if scheduled != 0 {
            gettext_f(
                "Starts {date}",
                &[("date", &strings::format_date_time(scheduled))],
            )
        } else if td.is_none() {
            String::new()
        } else {
            ngettext_f(
                "{n} participant",
                "{n} participants",
                count,
                &[("n", &count.to_string())],
            )
        });

        imp.join_button
            .set_label(&match (group_call.join_state(), scheduled != 0) {
                (JoinState::Joined | JoinState::Joining | JoinState::Viewing, _) => gettext("Open"),
                (JoinState::NotJoined, true) => gettext("View"),
                (JoinState::NotJoined, false) => gettext("Join"),
            });
    }

    fn open(&self) {
        if let Some(group_call) = self.current() {
            let parent = self.root().and_downcast::<gtk::Window>();
            GroupCallWindow::present_for(
                &self.chat().session_(),
                &group_call,
                Some(self.chat()),
                parent.as_ref(),
            );
        }
    }
}

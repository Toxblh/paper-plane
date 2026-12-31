use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use glib::clone;
use glib::closure;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/sidebar/avatar.ui")]
    pub(crate) struct Avatar {
        /// A `Chat` or `User`
        pub(super) item: RefCell<Option<glib::Object>>,
        pub(super) binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) is_online: Cell<bool>,
        /// Whether a click on the avatar opens the chat's unread stories.
        pub(super) stories_clickable: Cell<bool>,
        /// The chat whose active stories the ring shows; 0 for none.
        pub(super) story_chat_id: Cell<i64>,
        /// Stories of that chat: total, read, whether for close friends.
        pub(super) stories: Cell<(u32, u32, bool)>,
        pub(super) story_handler: RefCell<Option<(model::StoryStore, glib::SignalHandlerId)>>,
        #[template_child]
        pub(super) avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) online_indicator_mask: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) online_indicator_dot: TemplateChild<adw::Bin>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Avatar {
        const NAME: &'static str = "PaplSidebarAvatar";
        type Type = super::Avatar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Avatar {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("item")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("is-online")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecBoolean::builder("stories-clickable").build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "is-online" => obj.set_is_online(value.get().unwrap()),
                "stories-clickable" => self.stories_clickable.set(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                "is-online" => obj.is_online().to_value(),
                "stories-clickable" => self.stories_clickable.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.avatar.set_plain_radius(0.5);

            // A click on an avatar with unread stories opens them (the
            // official clients); anything else falls through to the row.
            // The touch is taken only when it ends as a click on the
            // avatar: taking it at the press would deny it to the gestures
            // above, and a row swipe or a folder swipe that happens to
            // start on the avatar would open the stories instead.
            let click = gtk::GestureClick::new();
            click.set_button(gtk::gdk::BUTTON_PRIMARY);
            click.connect_pressed(clone!(
                #[weak(rename_to = imp)]
                self,
                move |gesture, _, _, _| {
                    let (total, read, _) = imp.stories.get();
                    if !(imp.stories_clickable.get() && total > read) {
                        gesture.set_state(gtk::EventSequenceState::Denied);
                    }
                }
            ));
            click.connect_released(clone!(
                #[weak(rename_to = imp)]
                self,
                move |gesture, _, x, y| {
                    let obj = imp.obj();
                    let chat_id = imp.story_chat_id.get();
                    if chat_id == 0 || !obj.contains(x, y) {
                        return;
                    }
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    if let Err(e) = WidgetExt::activate_action(
                        &*obj,
                        "session.open-chat-stories",
                        Some(&chat_id.to_variant()),
                    ) {
                        log::warn!("Failed to open the stories: {e}");
                    }
                }
            ));
            self.obj().add_controller(click);
        }

        fn dispose(&self) {
            if let Some((store, handler)) = self.story_handler.take() {
                store.disconnect(handler);
            }
            self.avatar.unparent();
            self.online_indicator_mask.unparent();
            self.online_indicator_dot.unparent();
        }
    }

    impl WidgetImpl for Avatar {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();

            if !obj.is_online() {
                obj.snapshot_child(&*self.avatar, snapshot);
                self.snapshot_story_ring(snapshot);
                return;
            }

            snapshot.push_mask(gsk::MaskMode::InvertedAlpha);

            obj.snapshot_child(&*self.online_indicator_mask, snapshot);
            snapshot.pop();

            obj.snapshot_child(&*self.avatar, snapshot);
            self.snapshot_story_ring(snapshot);
            snapshot.pop();

            obj.snapshot_child(&*self.online_indicator_dot, snapshot);
        }
    }

    impl Avatar {
        /// The story ring, drawn over the rim of the avatar.
        fn snapshot_story_ring(&self, snapshot: &gtk::Snapshot) {
            let (total, read, close_friends) = self.stories.get();
            if total == 0 {
                return;
            }
            let obj = self.obj();
            ui::session::stories::snapshot_ring(
                snapshot,
                f64::from(obj.width()),
                f64::from(obj.height()),
                2.5,
                total,
                read,
                close_friends,
                &obj.color(),
            );
        }
    }
}

glib::wrapper! {
    pub(crate) struct Avatar(ObjectSubclass<imp::Avatar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for Avatar {
    fn default() -> Self {
        Self::new()
    }
}

impl Avatar {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    fn setup_is_online_binding(&self, user: &model::User) {
        if !matches!(user.user_type().0, tdlib::enums::UserType::Regular) {
            self.set_is_online(false);
            return;
        }

        let session = user.session_();
        let my_id = session.me_().id();
        let user_id = user.id();
        let is_online_binding = gtk::ObjectExpression::new(user)
            .chain_property::<model::User>("status")
            .chain_closure::<bool>(closure!(
                |_: Option<model::ClientStateSession>,
                 interlocutor_status: model::BoxedUserStatus| {
                    matches!(interlocutor_status.0, tdlib::enums::UserStatus::Online(_))
                        && my_id != user_id
                }
            ))
            .bind(self, "is-online", Some(&session));

        self.imp().binding.replace(Some(is_online_binding));
    }

    /// The corners of the picture, in parts of the edge: the same as the
    /// style sheet gives the avatar (a circle, or the squircle of a forum).
    pub(crate) fn set_picture_radius(&self, radius: f32) {
        self.imp().avatar.set_plain_radius(radius);
    }

    /// The edge of the avatar (48 px unless set).
    pub(crate) fn set_avatar_size(&self, size: i32) {
        let avatar = &self.imp().avatar;
        if avatar.size() != size {
            avatar.set_size(size);
        }
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().to_owned()
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        if self.item() == item {
            return;
        }

        let imp = self.imp();

        if let Some(binding) = imp.binding.take() {
            binding.unwatch();
        }
        self.watch_stories(item.as_ref());

        if let Some(ref item) = item {
            if let Some(chat) = item.downcast_ref::<model::Chat>() {
                if chat.is_own_chat() {
                    imp.avatar.set_item(Some(item.clone()));
                } else {
                    match chat.chat_type().user() {
                        Some(user) => {
                            self.setup_is_online_binding(&user);
                            imp.avatar.set_item(Some(user.clone().upcast()));
                        }
                        None => {
                            self.set_is_online(false);
                            imp.avatar.set_item(Some(item.clone()));
                        }
                    }
                }
            } else if let Some(user) = item.downcast_ref::<model::User>() {
                self.setup_is_online_binding(user);
                imp.avatar.set_item(Some(user.clone().upcast()));
            } else {
                unreachable!("Unexpected item type: {:?}", item);
            }
        }

        imp.item.replace(item);
        self.notify("item");
    }

    /// Follows the active stories of the chat or user behind `item`.
    fn watch_stories(&self, item: Option<&glib::Object>) {
        let imp = self.imp();
        if let Some((store, handler)) = imp.story_handler.take() {
            store.disconnect(handler);
        }
        // Active stories are keyed by the poster's chat, which for a user is
        // the private chat (same identifier). Saved Messages and secret chats
        // show no ring.
        let target = item.and_then(|item| {
            if let Some(chat) = item.downcast_ref::<model::Chat>() {
                let plain = !chat.is_own_chat()
                    && !matches!(chat.chat_type(), model::ChatType::Secret(_));
                plain.then(|| (chat.session_(), chat.id()))
            } else {
                item.downcast_ref::<model::User>()
                    .map(|user| (user.session_(), user.id()))
            }
        });
        let Some((session, chat_id)) = target else {
            imp.story_chat_id.set(0);
            self.update_stories(None);
            return;
        };
        imp.story_chat_id.set(chat_id);
        let store = session.story_store();
        let handler = store.connect_active_stories_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |store, changed| {
                if changed == chat_id {
                    obj.update_stories(store.active_stories(chat_id).as_ref());
                }
            }
        ));
        self.update_stories(store.active_stories(chat_id).as_ref());
        imp.story_handler.replace(Some((store, handler)));
    }

    fn update_stories(&self, active: Option<&model::ActiveStories>) {
        let stories = active.map_or((0, 0, false), |active| {
            let ids = active.story_ids();
            let max_read = active.max_read_story_id();
            let read = ids.iter().filter(|id| **id <= max_read).count() as u32;
            (ids.len() as u32, read, active.is_for_close_friends())
        });
        if self.imp().stories.replace(stories) != stories {
            self.queue_draw();
        }
    }

    pub(crate) fn is_online(&self) -> bool {
        self.imp().is_online.get()
    }

    pub(crate) fn set_is_online(&self, is_online: bool) {
        if self.is_online() == is_online {
            return;
        }
        self.imp().is_online.set(is_online);
        self.notify("is-online");
    }
}

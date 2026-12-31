use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::subclass::prelude::*;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;

use crate::model;
use crate::strings;
use crate::utils;
use crate::utils::texture_cache;
use crate::utils::texture_cache::Pool;
use crate::utils::texture_cache::TextureKey;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/components/avatar.ui")]
    pub(crate) struct Avatar {
        /// A `Chat` or `User`
        pub(super) item: RefCell<Option<glib::Object>>,
        pub(super) user_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) chat_signal_group: OnceCell<glib::SignalGroup>,
        pub(super) generation: Cell<u64>,
        pub(super) demand: Cell<bool>,
        /// Keeps the avatar file wanted while its download is in flight;
        /// dropped on unmap, which lets a still-queued download be cancelled.
        pub(super) hold: RefCell<Option<utils::Defer>>,
        /// The `(file id, pixel size)` of the custom image in place.
        pub(super) shown: Cell<Option<(i32, i32)>>,
        /// The picture in place, and the corner radius (a part of the edge)
        /// it is drawn with by the avatar itself; 0 leaves the drawing to
        /// the libadwaita widget.
        pub(super) texture: RefCell<Option<gdk::Texture>>,
        pub(super) plain_radius: Cell<f32>,
        #[template_child]
        pub(super) avatar: TemplateChild<adw::Avatar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Avatar {
        const NAME: &'static str = "PaplAvatar";
        type Type = super::Avatar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("avatar");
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
                    glib::ParamSpecString::builder("custom-text")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecInt::builder("size")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "custom-text" => obj.set_custom_text(value.get().unwrap()),
                "size" => obj.set_size(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                "custom-text" => obj.custom_text().to_value(),
                "size" => obj.size().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().create_signal_groups();
        }
    }

    impl WidgetImpl for Avatar {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let radius = self.plain_radius.get();
            let texture = self.texture.borrow();
            let bounds = texture
                .as_ref()
                .filter(|_| radius > 0.0 && plain_pictures())
                .and_then(|_| self.avatar.compute_bounds(&*obj))
                .filter(|bounds| bounds.width() > 0.0 && bounds.height() > 0.0);
            let (Some(texture), Some(bounds)) = (texture.as_ref(), bounds) else {
                self.parent_snapshot(snapshot);
                return;
            };
            // libadwaita draws a picture scaled through a mipmap and clipped
            // by a rounded widget: three more render passes for one avatar.
            // The texture is decoded at the size shown, so here it is one
            // texture in a rounded clip. It is not moved onto the device
            // pixel grid: where the avatar is on the surface changes after
            // this is drawn (a page sliding in, a scroll) without it being
            // drawn again.
            let edge = bounds.width().min(bounds.height());
            let clip = gsk::RoundedRect::from_rect(bounds, edge * radius);
            // The picture covers the avatar, whatever its proportions.
            let (width, height) = (texture.width() as f32, texture.height() as f32);
            let cover = (bounds.width() / width).max(bounds.height() / height);
            let (width, height) = (width * cover, height * cover);
            let picture = graphene::Rect::new(
                bounds.x() + (bounds.width() - width) / 2.0,
                bounds.y() + (bounds.height() - height) / 2.0,
                width,
                height,
            );
            snapshot.push_rounded_clip(&clip);
            snapshot.append_texture(texture, &picture);
            snapshot.pop();
        }

        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            self.obj().update_avatar();
        }

        fn unmap(&self) {
            self.demand.set(false);
            self.generation.set(self.generation.get().wrapping_add(1));
            self.hold.take();
            self.parent_unmap();
        }
    }
    impl BinImpl for Avatar {}
}

/// `PAPER_PLANE_AVATAR_PLAIN=0`: every avatar picture is drawn by libadwaita.
fn plain_pictures() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_AVATAR_PLAIN").is_none_or(|value| value != "0"))
}

glib::wrapper! {
    pub(crate) struct Avatar(ObjectSubclass<imp::Avatar>)
        @extends gtk::Widget, adw::Bin,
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

    fn create_signal_groups(&self) {
        let imp = self.imp();

        let user_signal_group = glib::SignalGroup::new::<model::User>();
        user_signal_group.connect_notify_local(
            Some("type"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                    obj.update_avatar();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("first-name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("last-name"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_display_name();
                }
            ),
        );
        user_signal_group.connect_notify_local(
            Some("avatar"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_avatar();
                }
            ),
        );
        imp.user_signal_group.set(user_signal_group).unwrap();

        let chat_signal_group = glib::SignalGroup::new::<model::Chat>();
        chat_signal_group.connect_notify_local(
            Some("title"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| obj.update_display_name()
            ),
        );
        chat_signal_group.connect_notify_local(
            Some("avatar"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| {
                    obj.update_avatar();
                }
            ),
        );

        imp.chat_signal_group.set(chat_signal_group).unwrap();
    }

    /// The edge of the avatar in device pixels (0 when the size is unset).
    fn pixel_size(&self) -> i32 {
        let size = self.size();
        if size <= 0 {
            return 0;
        }
        (f64::from(size) * texture_cache::pixel_scale(self)).ceil() as i32
    }

    /// Puts the picture in place, or takes it away.
    fn set_picture(&self, texture: Option<&gdk::Texture>) {
        let imp = self.imp();
        imp.avatar.set_custom_image(texture);
        imp.texture.replace(texture.cloned());
        self.queue_draw();
    }

    /// The avatar draws its picture itself, with corners of `radius` parts
    /// of its edge (0.5 is a circle); 0 leaves it to the libadwaita widget.
    pub(crate) fn set_plain_radius(&self, radius: f32) {
        if self.imp().plain_radius.replace(radius) != radius {
            self.queue_draw();
        }
    }

    fn clear_image(&self) {
        let imp = self.imp();
        imp.hold.take();
        imp.shown.set(None);
        if imp.avatar.custom_image().is_none() {
            return;
        }
        self.set_picture(None);
        // While it had a picture the avatar did not size its initials (see
        // `set_item`); taking the picture away does not make it, this does.
        if imp.avatar.shows_initials() {
            imp.avatar.set_show_initials(false);
            imp.avatar.set_show_initials(true);
        }
    }

    /// The decoded picture of the item, if it is at hand.
    fn cached_image(&self) -> Option<gdk::Texture> {
        let item = self.item()?;
        let (avatar, session) = if let Some(user) = item.downcast_ref::<model::User>() {
            (user.avatar(), user.session_())
        } else {
            let chat = item.downcast_ref::<model::Chat>()?;
            (chat.avatar(), chat.session_())
        };
        let pixel_size = self.pixel_size();
        let key = TextureKey::new(session.client_().id(), avatar?.0.id, (pixel_size, pixel_size));
        texture_cache::cached(Pool::Avatars, &key)
    }

    /// Shows the avatar picture. A texture that is already decoded — by this
    /// row earlier, or by any other row showing the same chat or user — is put
    /// in place at once; otherwise the initials stand in until the file is
    /// downloaded and decoded on a worker thread, and only while mapped.
    fn load_image(
        &self,
        avatar: Option<model::Avatar>,
        session: model::ClientStateSession,
        generation: u64,
    ) {
        let imp = self.imp();
        let Some(model::Avatar(file)) = avatar else {
            self.clear_image();
            return;
        };

        let pixel_size = self.pixel_size();
        let shown = Some((file.id, pixel_size));
        if imp.shown.get() == shown {
            return;
        }

        let key = TextureKey::new(session.client_().id(), file.id, (pixel_size, pixel_size));
        if let Some(texture) = texture_cache::cached(Pool::Avatars, &key) {
            imp.hold.take();
            self.set_picture(Some(&texture));
            imp.shown.set(shown);
            return;
        }

        // The same picture at another size (a scale change) stays until its
        // replacement is ready; anything else gives way to the initials.
        if imp.shown.get().map(|(file_id, _)| file_id) != Some(file.id) {
            self.clear_image();
        }
        if !imp.demand.get() {
            return;
        }

        let file_id = file.id;
        let needs_download = !file.local.is_downloading_completed;
        // Taken before the task starts, so an unmap that comes first drops it.
        imp.hold
            .replace(needs_download.then(|| session.hold_download(file_id)));

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let path = if needs_download {
                    let result = session
                        .download_held_file(file_id, model::ClientStateSession::PRIORITY_THUMBNAIL)
                        .await;
                    if !obj.is_current(file_id, generation) {
                        // Unmapped or rebound meanwhile; the request may have
                        // been cancelled on purpose.
                        return;
                    }
                    obj.imp().hold.take();
                    match result {
                        Ok(file) if file.local.is_downloading_completed => file.local.path,
                        Ok(_) => return,
                        Err(e) => {
                            log::warn!("Failed to download an avatar: {e:?}");
                            return;
                        }
                    }
                } else {
                    file.local.path
                };

                let texture = texture_cache::load(Pool::Avatars, key, path).await;
                if let Some(texture) = texture
                    && obj.is_current(file_id, generation)
                {
                    obj.set_picture(Some(&texture));
                    obj.imp().shown.set(shown);
                }
            }
        ));
    }

    fn update_avatar(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let generation = imp.generation.get();

        let Some(item) = self.item() else {
            imp.avatar.set_icon_name(None);
            imp.avatar.set_show_initials(true);
            self.clear_image();
            return;
        };

        let (icon, source) = if let Some(user) = item.downcast_ref::<model::User>() {
            if user.user_type().0 == tdlib::enums::UserType::Deleted {
                (Some("ghost-symbolic"), None)
            } else {
                (None, Some((user.avatar(), user.session_())))
            }
        } else if let Some(chat) = item.downcast_ref::<model::Chat>() {
            if chat.is_own_chat() {
                (Some("user-bookmarks-symbolic"), None)
            } else {
                (None, Some((chat.avatar(), chat.session_())))
            }
        } else {
            (None, None)
        };

        imp.avatar.set_icon_name(icon);
        imp.avatar.set_show_initials(icon.is_none());
        match source {
            Some((avatar, session)) => self.load_image(avatar, session, generation),
            None => self.clear_image(),
        }
    }

    fn update_display_name(&self) {
        let imp = self.imp();

        if let Some(item) = self.item() {
            if let Some(user) = item.downcast_ref::<model::User>() {
                let name = strings::user_display_name(user, true);
                imp.avatar.set_text(Some(&name));
                // Hovering the avatar reveals the name as a tooltip.
                self.set_tooltip_text(Some(&name));
            } else if let Some(chat) = item.downcast_ref::<model::Chat>() {
                if chat.is_own_chat() {
                    imp.avatar.set_text(Some("-"));
                    self.set_tooltip_text(None);
                } else {
                    let title = chat.title();
                    imp.avatar.set_text(Some(&title));
                    self.set_tooltip_text(Some(&title));
                };
            }
        }
    }

    fn is_current(&self, file_id: i32, generation: u64) -> bool {
        let imp = self.imp();
        imp.demand.get()
            && self.is_mapped()
            && imp.generation.get() == generation
            && self.item().is_some_and(|item| {
                let avatar = if let Some(user) = item.downcast_ref::<model::User>() {
                    user.avatar()
                } else {
                    item.downcast_ref::<model::Chat>()
                        .and_then(|chat| chat.avatar())
                };
                avatar.is_some_and(|avatar| avatar.0.id == file_id)
            })
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.borrow().clone()
    }

    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        let imp = self.imp();

        imp.chat_signal_group.get().unwrap().set_target(
            item.as_ref()
                .and_then(|item| item.downcast_ref::<model::Chat>()),
        );
        imp.user_signal_group.get().unwrap().set_target(
            item.as_ref()
                .and_then(|item| item.downcast_ref::<model::User>()),
        );

        imp.item.replace(item);

        // With a picture in place `AdwAvatar` skips the initials, and sizing
        // them is a Pango layout per avatar: most of what binding a chat row
        // cost. So a picture that is already decoded (the chat is on screen
        // in another folder, or was a moment ago) goes in before the name.
        if self.cached_image().is_some() {
            self.update_avatar();
            self.update_display_name();
        } else {
            self.update_display_name();
            self.update_avatar();
        }

        self.notify("item");
    }

    pub(crate) fn custom_text(&self) -> Option<String> {
        self.imp().avatar.text().map(Into::into)
    }

    pub(crate) fn set_custom_text(&self, text: Option<&str>) {
        self.imp().avatar.set_text(text);
        self.notify("custom-text");
    }

    pub(crate) fn size(&self) -> i32 {
        self.imp().avatar.size()
    }

    pub(crate) fn set_size(&self, size: i32) {
        self.imp().avatar.set_size(size);
        self.notify("size");
    }
}

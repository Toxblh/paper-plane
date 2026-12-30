use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use super::thumb::ThumbLoader;
use super::thumb::ThumbSource;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/paid_media.ui")]
    #[properties(wrapper_type = super::MessagePaidMedia)]
    pub(crate) struct MessagePaidMedia {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        pub(super) thumb: ThumbLoader,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) sizer: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) price_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) count_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessagePaidMedia {
        const NAME: &'static str = "PaplMessagePaidMedia";
        type Type = super::MessagePaidMedia;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessagePaidMedia {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl WidgetImpl for MessagePaidMedia {
        fn map(&self) {
            self.parent_map();
            self.thumb.map();
        }

        fn unmap(&self) {
            self.thumb.unmap();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessagePaidMedia {}

    #[gtk::template_callbacks]
    impl MessagePaidMedia {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        /// A click on media that is still locked opens its checkout.
        #[template_callback]
        fn on_released(&self, n_press: i32, _x: f64, _y: f64, gesture: &gtk::GestureClick) {
            if n_press != 1 || !self.price_label.is_visible() {
                return;
            }
            let Some(message) = self.message.upgrade() else {
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let target = (message.chat_().id(), message.id()).to_variant();
            if let Err(e) = self
                .obj()
                .activate_action("session.pay-invoice-message", Some(&target))
            {
                log::warn!("Failed to open the checkout: {e}");
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessagePaidMedia(ObjectSubclass<imp::MessagePaidMedia>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessagePaidMedia {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.message_bubble.update_from_message(message, false);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| obj.update_row(message)
        ));
        imp.handler.set(message, handler_id);
        // The row reads `message` (weak) for its actions, so it is set first.
        imp.message.set(Some(message));
        self.update_row(message);

        self.notify("message");
    }
}

impl MessagePaidMedia {
    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessagePaidMedia(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();

        imp.message_bubble
            .set_label(utils::parse_formatted_text(data.caption));

        let first = data.media.first();
        let source = first.map(paid_media_source).unwrap_or_default();
        let (width, height) = picture_size(source.width, source.height);
        imp.sizer.set_size_request(width, height);
        imp.thumb
            .set(&imp.picture, source, &message.chat_().session_());

        // Media that is still locked carries only a blurred preview: the
        // price sits on top of it. Bought media shows as is.
        let is_locked = first.is_none_or(is_locked);
        imp.price_label.set_visible(is_locked);
        imp.price_label
            .set_label(&format!("⭐ {}", strings::stars_text(data.star_count)));
        if is_locked {
            imp.picture.add_css_class("locked");
        } else {
            imp.picture.remove_css_class("locked");
        }

        imp.count_label.set_visible(data.media.len() > 1);
        imp.count_label
            .set_label(&format!("1/{}", data.media.len()));
    }
}

fn is_locked(media: &tdlib::enums::PaidMedia) -> bool {
    match media {
        tdlib::enums::PaidMedia::Preview(_) | tdlib::enums::PaidMedia::Unsupported => true,
        tdlib::enums::PaidMedia::Photo(_) | tdlib::enums::PaidMedia::Video(_) => false,
    }
}

/// The still picture of one paid media item: the blurred placeholder while it
/// is locked, the photo or video cover once bought.
pub(super) fn paid_media_source(media: &tdlib::enums::PaidMedia) -> ThumbSource {
    match media {
        tdlib::enums::PaidMedia::Preview(preview) => ThumbSource {
            minithumbnail: preview.minithumbnail.clone(),
            file: None,
            width: preview.width,
            height: preview.height,
        },
        tdlib::enums::PaidMedia::Photo(photo) => ThumbSource::from_photo(&photo.photo, 400),
        tdlib::enums::PaidMedia::Video(video) => match video.cover.as_ref() {
            Some(cover) => ThumbSource::from_photo(cover, 400),
            None => ThumbSource::from_thumbnail(
                video.video.minithumbnail.clone(),
                video.video.thumbnail.as_ref(),
                video.video.width,
                video.video.height,
            ),
        },
        tdlib::enums::PaidMedia::Unsupported => ThumbSource::default(),
    }
}

/// Size request for the preview: 260 px wide, as tall as the media's
/// proportions ask for within a band that keeps the bubble reasonable.
/// Unknown dimensions (0) give a square.
pub(super) fn picture_size(width: i32, height: i32) -> (i32, i32) {
    const WIDTH: i32 = 260;
    if width <= 0 || height <= 0 {
        return (WIDTH, WIDTH);
    }
    let ratio = (height as f64 / width as f64).clamp(0.5, 1.4);
    (WIDTH, (WIDTH as f64 * ratio).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::picture_size;

    #[test]
    fn preview_size_is_clamped() {
        assert_eq!(picture_size(0, 0), (260, 260));
        assert_eq!(picture_size(1000, 1000), (260, 260));
        assert_eq!(picture_size(1600, 900), (260, 146));
        assert_eq!(picture_size(4000, 100), (260, 130));
        assert_eq!(picture_size(100, 4000), (260, 364));
    }
}

use std::cell::RefCell;

use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use super::thumb::ThumbLoader;
use super::thumb::ThumbSource;
use crate::model;
use crate::ui;
use crate::utils;

/// Width the large preview picture is requested at; the small one is a
/// 56 px square, shown at up to 2× scale.
const LARGE_TARGET: i32 = 400;
const SMALL_TARGET: i32 = 112;

/// How a preview's media is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaLayout {
    /// Full-width picture under the text.
    Large,
    /// Square thumbnail beside the text.
    Small,
}

/// The type-specific part of a link preview, reduced to what the generic card
/// renders.
#[derive(Debug, Default, PartialEq)]
pub(super) struct PreviewParts {
    pub(super) media: ThumbSource,
    /// Whether the type only ever shows a small picture (avatars, stickers),
    /// regardless of `show_large_media`.
    pub(super) force_small: bool,
    /// Call-to-action under the card, e.g. "View Channel".
    pub(super) action: Option<String>,
    /// Badge over the picture, e.g. a video duration.
    pub(super) badge: Option<String>,
}

/// TDLib decides the size through `show_large_media`; avatar-like media never
/// grows.
pub(crate) fn media_layout(show_large_media: bool, force_small: bool) -> MediaLayout {
    if show_large_media && !force_small {
        MediaLayout::Large
    } else {
        MediaLayout::Small
    }
}

/// Height of the large picture for a card about 260 px wide: the media's
/// proportions within a band, so neither a banner nor a tall screenshot
/// distorts the bubble. Unknown dimensions (0) give a 16:9-ish default.
fn large_height(width: i32, height: i32) -> i32 {
    const WIDTH: f64 = 260.0;
    if width <= 0 || height <= 0 {
        return 146;
    }
    (WIDTH * (height as f64 / width as f64).clamp(0.4, 1.2)).round() as i32
}

fn duration_badge(duration: i32) -> Option<String> {
    (duration > 0).then(|| utils::format_duration(duration))
}

fn chat_photo_source(photo: Option<&tdlib::types::ChatPhoto>) -> ThumbSource {
    photo
        .map(|photo| ThumbSource::from_chat_photo(photo, SMALL_TARGET))
        .unwrap_or_default()
}

fn photo_source(photo: Option<&tdlib::types::Photo>) -> ThumbSource {
    photo
        .map(|photo| ThumbSource::from_photo(photo, LARGE_TARGET))
        .unwrap_or_default()
}

fn sticker_source(sticker: &tdlib::types::Sticker) -> ThumbSource {
    ThumbSource::from_thumbnail(
        None,
        sticker.thumbnail.as_ref(),
        sticker.width,
        sticker.height,
    )
}

fn video_source(video: &tdlib::types::Video, cover: Option<&tdlib::types::Photo>) -> ThumbSource {
    match cover {
        Some(cover) => ThumbSource::from_photo(cover, LARGE_TARGET),
        None => ThumbSource::from_thumbnail(
            video.minithumbnail.clone(),
            video.thumbnail.as_ref(),
            video.width,
            video.height,
        ),
    }
}

fn document_source(document: &tdlib::types::Document) -> ThumbSource {
    ThumbSource::from_thumbnail(
        document.minithumbnail.clone(),
        document.thumbnail.as_ref(),
        0,
        0,
    )
}

pub(super) fn preview_parts(preview: &tdlib::enums::LinkPreviewType) -> PreviewParts {
    use tdlib::enums::LinkPreviewAlbumMedia;
    use tdlib::enums::LinkPreviewType::*;

    let media = |media: ThumbSource| PreviewParts {
        media,
        ..Default::default()
    };
    let avatar = |photo: Option<&tdlib::types::ChatPhoto>, action: String| PreviewParts {
        media: chat_photo_source(photo),
        force_small: true,
        action: Some(action),
        badge: None,
    };
    let action = |action: String| PreviewParts {
        action: Some(action),
        ..Default::default()
    };

    match preview {
        Article(data) => media(photo_source(data.photo.as_ref())),
        Photo(data) => media(photo_source(Some(&data.photo))),
        Album(data) => media(match data.media.first() {
            Some(LinkPreviewAlbumMedia::Photo(photo)) => photo_source(Some(&photo.photo)),
            Some(LinkPreviewAlbumMedia::Video(video)) => video_source(&video.video, None),
            None => ThumbSource::default(),
        }),
        Animation(data) => PreviewParts {
            media: ThumbSource::from_thumbnail(
                data.animation.minithumbnail.clone(),
                data.animation.thumbnail.as_ref(),
                data.animation.width,
                data.animation.height,
            ),
            badge: Some(gettext("GIF")),
            ..Default::default()
        },
        Video(data) => PreviewParts {
            media: video_source(&data.video, data.cover.as_ref()),
            badge: duration_badge(data.video.duration),
            ..Default::default()
        },
        VideoNote(data) => PreviewParts {
            media: ThumbSource::from_thumbnail(
                data.video_note.minithumbnail.clone(),
                data.video_note.thumbnail.as_ref(),
                data.video_note.length,
                data.video_note.length,
            ),
            force_small: true,
            badge: None,
            action: None,
        },
        EmbeddedVideoPlayer(data) => PreviewParts {
            media: photo_source(data.thumbnail.as_ref()),
            badge: duration_badge(data.duration),
            action: Some(gettext("Watch")),
            ..Default::default()
        },
        EmbeddedAnimationPlayer(data) => PreviewParts {
            media: photo_source(data.thumbnail.as_ref()),
            badge: duration_badge(data.duration),
            action: Some(gettext("Watch")),
            ..Default::default()
        },
        EmbeddedAudioPlayer(data) => PreviewParts {
            media: photo_source(data.thumbnail.as_ref()),
            badge: duration_badge(data.duration),
            action: Some(gettext("Listen")),
            ..Default::default()
        },
        ExternalVideo(data) => PreviewParts {
            badge: duration_badge(data.duration),
            action: Some(gettext("Watch")),
            ..Default::default()
        },
        ExternalAudio(data) => PreviewParts {
            badge: duration_badge(data.duration),
            action: Some(gettext("Listen")),
            ..Default::default()
        },
        Audio(data) => PreviewParts {
            media: ThumbSource::from_thumbnail(
                data.audio.album_cover_minithumbnail.clone(),
                data.audio.album_cover_thumbnail.as_ref(),
                0,
                0,
            ),
            force_small: true,
            ..Default::default()
        },
        VoiceNote(_) => PreviewParts::default(),
        Document(data) => PreviewParts {
            media: document_source(&data.document),
            force_small: true,
            ..Default::default()
        },
        Sticker(data) => PreviewParts {
            media: sticker_source(&data.sticker),
            force_small: true,
            ..Default::default()
        },
        StickerSet(data) => PreviewParts {
            media: data
                .stickers
                .first()
                .map(sticker_source)
                .unwrap_or_default(),
            force_small: true,
            action: Some(gettext("View Stickers")),
            badge: None,
        },
        App(data) => PreviewParts {
            media: photo_source(Some(&data.photo)),
            action: Some(gettext("Open App")),
            ..Default::default()
        },
        WebApp(data) => PreviewParts {
            media: photo_source(data.photo.as_ref()),
            action: Some(gettext("Open App")),
            ..Default::default()
        },
        Chat(data) => avatar(
            data.photo.as_ref(),
            if data.creates_join_request {
                gettext("Request to Join")
            } else {
                match data.r#type {
                    tdlib::enums::InviteLinkChatType::Channel => gettext("View Channel"),
                    tdlib::enums::InviteLinkChatType::BasicGroup
                    | tdlib::enums::InviteLinkChatType::Supergroup => gettext("View Group"),
                }
            },
        ),
        User(data) => avatar(
            data.photo.as_ref(),
            if data.is_bot {
                gettext("Open Bot")
            } else {
                gettext("Send Message")
            },
        ),
        DirectMessagesChat(data) => avatar(data.photo.as_ref(), gettext("Send Message")),
        ChannelBoost(data) => avatar(data.photo.as_ref(), gettext("Boost Channel")),
        SupergroupBoost(data) => avatar(data.photo.as_ref(), gettext("Boost Group")),
        VideoChat(data) => avatar(
            data.photo.as_ref(),
            if data.is_live_stream {
                gettext("Join Live Stream")
            } else {
                gettext("Join Video Chat")
            },
        ),
        GroupCall => action(gettext("Join Call")),
        Message => action(gettext("View Message")),
        Story(_) => action(gettext("View Story")),
        LiveStory(_) => action(gettext("Watch Live Story")),
        StoryAlbum(data) => PreviewParts {
            media: match (data.photo_icon.as_ref(), data.video_icon.as_ref()) {
                (Some(photo), _) => photo_source(Some(photo)),
                (None, Some(video)) => video_source(video, None),
                (None, None) => ThumbSource::default(),
            },
            action: Some(gettext("View Album")),
            ..Default::default()
        },
        Theme(data) => PreviewParts {
            media: data
                .documents
                .first()
                .map(document_source)
                .unwrap_or_default(),
            action: Some(gettext("View Theme")),
            ..Default::default()
        },
        Background(data) => PreviewParts {
            media: data
                .document
                .as_ref()
                .map(document_source)
                .unwrap_or_default(),
            action: Some(gettext("View Background")),
            ..Default::default()
        },
        Invoice => action(gettext("View Invoice")),
        PremiumGiftCode => action(gettext("Open Gift Link")),
        ShareableChatFolder => action(gettext("View Folder")),
        RequestManagedBot => action(gettext("Create Bot")),
        GiftAuction(data) => PreviewParts {
            media: sticker_source(&data.gift.sticker),
            force_small: true,
            action: Some(gettext("View Auction")),
            badge: None,
        },
        GiftCollection(data) => PreviewParts {
            media: data.icons.first().map(sticker_source).unwrap_or_default(),
            force_small: true,
            action: Some(gettext("View Collection")),
            badge: None,
        },
        UpgradedGift(_) => action(gettext("View Gift")),
        TextCompositionStyle(_) => action(gettext("View Style")),
        Unsupported => PreviewParts::default(),
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/link_preview.ui")]
    pub(crate) struct LinkPreview {
        pub(super) url: RefCell<String>,
        pub(super) thumb: ThumbLoader,
        #[template_child]
        pub(super) site_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) description_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) small_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) small_picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) large_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) large_sizer: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) large_picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) badge_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) action_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) instant_view_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LinkPreview {
        const NAME: &'static str = "PaplMessageLinkPreview";
        type Type = super::LinkPreview;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for LinkPreview {}

    impl WidgetImpl for LinkPreview {
        fn map(&self) {
            self.parent_map();
            self.thumb.map();
        }

        fn unmap(&self) {
            self.thumb.unmap();
            self.parent_unmap();
        }
    }

    impl BinImpl for LinkPreview {}

    #[gtk::template_callbacks]
    impl LinkPreview {
        #[template_callback]
        fn on_released(&self, _n_press: i32, _x: f64, _y: f64) {
            let url = self.url.borrow().clone();
            if url.is_empty() {
                return;
            }
            // Telegram links resolve in-app and web links pass TDLib's
            // external-link check; anything else goes to the default opener.
            let obj = self.obj();
            if utils::ancestor::<_, ui::Session>(&*obj).is_some_and(|s| s.open_link(&url)) {
                return;
            }
            let window = obj.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(&url).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
        }

        /// Opens the page in the in-app Instant View reader.
        #[template_callback]
        fn on_instant_view_clicked(&self) {
            let url = self.url.borrow().clone();
            if url.is_empty() {
                return;
            }
            if let Err(e) = self
                .obj()
                .activate_action("session.open-instant-view", Some(&url.to_variant()))
            {
                log::warn!("Failed to open Instant View: {e}");
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct LinkPreview(ObjectSubclass<imp::LinkPreview>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for LinkPreview {
    fn default() -> Self {
        Self::new()
    }
}

impl LinkPreview {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_preview(
        &self,
        preview: &tdlib::types::LinkPreview,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        imp.url.replace(preview.url.clone());
        self.set_tooltip_text(Some(preview.display_url.as_str()).filter(|url| !url.is_empty()));

        let set_text = |label: &gtk::Label, text: &str| {
            label.set_label(text);
            label.set_visible(!text.is_empty());
        };
        // A preview with no site name still names where it leads.
        set_text(
            &imp.site_label,
            if preview.site_name.is_empty() {
                &preview.display_url
            } else {
                &preview.site_name
            },
        );
        set_text(
            &imp.title_label,
            if preview.title.is_empty() {
                &preview.author
            } else {
                &preview.title
            },
        );
        set_text(&imp.description_label, &preview.description.text);

        let parts = preview_parts(&preview.r#type);
        set_text(&imp.action_label, parts.action.as_deref().unwrap_or_default());
        // A page TDLib can render itself gets a button for the in-app reader;
        // a click elsewhere on the card still opens the link.
        imp.instant_view_button
            .set_visible(preview.instant_view_version > 0);

        let layout = media_layout(preview.show_large_media, parts.force_small);
        let has_media = !parts.media.is_empty();
        imp.small_overlay
            .set_visible(has_media && layout == MediaLayout::Small);
        imp.large_overlay
            .set_visible(has_media && layout == MediaLayout::Large);
        // A badge without a picture to sit on (external players) has no anchor.
        let badge = parts
            .badge
            .filter(|_| has_media && layout == MediaLayout::Large);
        set_text(&imp.badge_label, badge.as_deref().unwrap_or_default());

        if has_media {
            let picture = match layout {
                MediaLayout::Large => &*imp.large_picture,
                MediaLayout::Small => &*imp.small_picture,
            };
            if layout == MediaLayout::Large {
                imp.large_sizer
                    .set_height_request(large_height(parts.media.width, parts.media.height));
            }
            imp.thumb.set(picture, parts.media, session);
        } else {
            imp.thumb.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_follows_show_large_media_unless_forced_small() {
        assert_eq!(media_layout(true, false), MediaLayout::Large);
        assert_eq!(media_layout(false, false), MediaLayout::Small);
        assert_eq!(media_layout(true, true), MediaLayout::Small);
    }

    #[test]
    fn link_types_get_their_action_label() {
        use tdlib::enums::LinkPreviewType;

        assert_eq!(
            preview_parts(&LinkPreviewType::Message).action.as_deref(),
            Some("View Message")
        );
        assert_eq!(
            preview_parts(&LinkPreviewType::Invoice).action.as_deref(),
            Some("View Invoice")
        );
        let user = |is_bot| {
            preview_parts(&LinkPreviewType::User(tdlib::types::LinkPreviewTypeUser {
                photo: None,
                is_bot,
            }))
        };
        assert_eq!(user(true).action.as_deref(), Some("Open Bot"));
        assert_eq!(user(false).action.as_deref(), Some("Send Message"));
        assert!(user(true).force_small);
        assert_eq!(preview_parts(&LinkPreviewType::Unsupported).action, None);
        assert_eq!(large_height(0, 0), 146);
        assert_eq!(large_height(1600, 900), 146);
        assert_eq!(large_height(3000, 300), 104);
        assert_eq!(large_height(300, 3000), 312);
        assert_eq!(duration_badge(0), None);
        assert_eq!(duration_badge(75).as_deref(), Some("1:15"));
    }
}

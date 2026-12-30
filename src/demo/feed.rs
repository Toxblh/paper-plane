//! A news channel as people read them: a hundred and fifty posts, most with
//! one to ten photos, some with a long caption, link previews with a picture,
//! a few videos, GIFs and stickers, and view counters and reactions on all of
//! them. It is what the cost of scrolling picture posts is measured on
//! (`build-aux/dev-drive.sh bench` with this chat open).
//!
//! The pictures are JPEGs with detail in them, in the three sizes Telegram
//! stores (`m`, `x`, `y`), so that decoding and choosing a size cost what
//! they cost with real photos; a flat gradient decodes in no time. A few
//! dozen distinct pictures are drawn, but every post has file ids of its
//! own: nothing is in the texture cache before its post is first shown.

use super::*;

pub(super) const FEED_SUPERGROUP: i64 = 102;
pub(super) const FEED_CHAT: i64 = -1_000_000_000_102;
/// Posts of the channel (an album is one post of several messages).
pub(super) const FEED_POSTS: usize = 150;

/// Distinct pictures drawn; posts take them in turn.
const PICTURES: usize = 36;
/// (type, longest side) of the stored sizes of a photo, as Telegram has them.
const SIZES: &[(&str, u32)] = &[("m", 320), ("x", 800), ("y", 1280)];
/// Width and height of the full size, by shape.
const SHAPES: &[(u32, u32)] = &[(1280, 853), (960, 1280), (1280, 720), (1280, 1280), (1280, 960), (853, 1280)];

const HEADLINES: &[&str] = &[
    "Мост через реку открыли на месяц раньше срока 🌉",
    "Storm warning for the northern passes until Friday ⚠️",
    "В горах выпал первый снег: фотографии читателей ❄️",
    "The upper hut reopens after two years of repairs",
    "Фестиваль уличной еды собрал двадцать тысяч гостей 🍜",
    "New night train links the coast with the capital 🚆",
];

/// A picture with large shapes and fine grain, like a photograph as far as a
/// JPEG decoder is concerned. `u`, `v` are 0..1 across it, so every stored
/// size is drawn from the same function.
fn feed_pixel(seed: u32, u: f32, v: f32, x: u32, y: u32) -> image::Rgb<u8> {
    let s = seed as f32;
    let wave = |a: f32, b: f32, c: f32| ((u * a + v * b + s * c).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    let sky = wave(2.1, 4.7, 0.9);
    let hill = wave(9.0, -3.0, 1.7) * wave(3.0, 11.0, 0.3);
    let stripe = wave(40.0, 31.0, 2.3);
    // Grain: a cheap hash of the pixel.
    let hash = (x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77) ^ seed.wrapping_mul(0xC2B2_AE3D)).wrapping_mul(0x27D4_EB2F);
    let grain = ((hash >> 24) as f32 / 255.0 - 0.5) * 0.16;
    let base = [
        0.25 + 0.6 * ((s * 0.37).sin() * 0.5 + 0.5),
        0.25 + 0.6 * ((s * 0.61 + 1.0).sin() * 0.5 + 0.5),
        0.25 + 0.6 * ((s * 0.83 + 2.0).sin() * 0.5 + 0.5),
    ];
    let channel = |base: f32, k: f32| {
        let value = base * (0.45 + 0.55 * sky) + k * hill * 0.5 + (stripe - 0.5) * 0.12 + grain;
        (value.clamp(0.0, 1.0) * 255.0) as u8
    };
    image::Rgb([channel(base[0], 0.3), channel(base[1], 0.5), channel(base[2], 0.2)])
}

impl World {
    /// The JPEG `name` of `width × height`, written once.
    fn feed_jpeg(&mut self, name: &str, seed: u32, width: u32, height: u32) -> types::File {
        let path = self.media_dir.join(format!("{name}.jpg"));
        if std::fs::metadata(&path).map_or(true, |m| m.len() == 0) {
            let buffer = image::RgbImage::from_fn(width, height, |x, y| {
                feed_pixel(seed, x as f32 / width as f32, y as f32 / height as f32, x, y)
            });
            // Under another name first: a start that was killed half-way
            // must not leave a truncated file that every later run keeps.
            let partial = self.media_dir.join(format!("{name}.partial.jpg"));
            let written = std::fs::File::create(&partial)
                .map_err(|e| e.to_string())
                .and_then(|file| {
                    let mut writer = std::io::BufWriter::new(file);
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 82)
                        .encode_image(&buffer)
                        .map_err(|e| e.to_string())
                })
                .and_then(|()| std::fs::rename(&partial, &path).map_err(|e| e.to_string()));
            if let Err(e) = written {
                log::warn!("Demo mode: cannot write {}: {e}", path.display());
            }
        }
        self.local_file(&path)
    }

    /// Picture number `picture` as a photo with files of its own.
    fn feed_photo(&mut self, picture: usize) -> types::Photo {
        let picture = picture % PICTURES;
        let (width, height) = SHAPES[picture % SHAPES.len()];
        let seed = picture as u32 + 1;
        let sizes = SIZES
            .iter()
            .map(|&(kind, longest)| {
                let scale = longest as f32 / width.max(height) as f32;
                let (w, h) = ((width as f32 * scale).round() as u32, (height as f32 * scale).round() as u32);
                let photo = self.feed_jpeg(&format!("feed-{picture}-{kind}"), seed, w, h);
                types::PhotoSize {
                    r#type: kind.into(),
                    photo,
                    width: w as i32,
                    height: h as i32,
                    ..zero()
                }
            })
            .collect();
        let tint = feed_pixel(seed, 0.2, 0.2, 0, 0).0;
        let shade = feed_pixel(seed, 0.8, 0.8, 0, 0).0;
        types::Photo {
            minithumbnail: Some(typed(Self::minithumbnail(width, height, tint, shade))),
            sizes,
            ..zero()
        }
    }

    fn feed_thumbnail(&mut self, picture: usize) -> Value {
        let picture = picture % PICTURES;
        let file = self.feed_jpeg(&format!("feed-thumb-{picture}"), picture as u32 + 1, 320, 180);
        obj(
            "thumbnail",
            j!({ "format": { "@type": "thumbnailFormatJpeg" }, "width": 320, "height": 180, "file": json(file) }),
        )
    }

    pub(super) fn populate_feed(&mut self) {
        use enums::TextEntityType as E;

        self.supergroups.insert(
            FEED_SUPERGROUP,
            types::Supergroup {
                id: FEED_SUPERGROUP,
                date: NOW - 86400 * 500,
                status: enums::ChatMemberStatus::Member(zero()),
                member_count: 184_300,
                is_channel: true,
                usernames: Some(types::Usernames {
                    active_usernames: vec!["demo_picture_news".to_owned()],
                    ..zero()
                }),
                ..zero()
            },
        );
        self.add_chat(
            FEED_CHAT,
            "Picture News",
            enums::ChatType::Supergroup(types::ChatTypeSupergroup {
                supergroup_id: FEED_SUPERGROUP,
                is_channel: true,
            }),
            850,
            false,
        );

        let mut picture = 0;
        let mut album_id = 30_000;
        for n in 0..FEED_POSTS {
            let ago = (FEED_POSTS - n) as i32 * 23 + 10;
            let headline = HEADLINES[n % HEADLINES.len()];
            let caption = |words: usize| -> types::FormattedText {
                if words == 0 {
                    return rich(headline, &[(headline, E::Bold)]);
                }
                let tag = "#новости";
                let link = "https://example.org/news/full-story";
                let text = format!("{headline}\n\n{}\n\n{link} {tag}", walls::prose(n, words));
                rich(&text, &[(headline, E::Bold), (link, E::Url), (tag, E::Hashtag)])
            };
            let photo_content = |photo: types::Photo, caption: types::FormattedText| {
                enums::MessageContent::MessagePhoto(types::MessagePhoto { photo, caption, ..zero() })
            };

            // How many photos the post has; 0 is one of the other kinds.
            let photos = [10, 1, 4, 0, 2, 1, 0, 7, 0, 3][n % 10];
            let first = self.messages.get(&FEED_CHAT).map_or(0, Vec::len);
            match (photos, n % 10) {
                (1, kind) => {
                    let photo = self.feed_photo(picture);
                    picture += 1;
                    let words = if kind == 5 { 220 } else { 30 };
                    self.post(FEED_CHAT, chat_sender(FEED_CHAT), ago, photo_content(photo, caption(words)));
                }
                (count @ 2.., kind) => {
                    album_id += 1;
                    for i in 0..count {
                        let photo = self.feed_photo(picture);
                        picture += 1;
                        let text = match (i, kind) {
                            (0, 0) => caption(120),
                            (0, 7) => caption(0),
                            (0, _) => caption(25),
                            _ => plain(""),
                        };
                        let m = self.post(FEED_CHAT, chat_sender(FEED_CHAT), ago, photo_content(photo, text));
                        m.media_album_id = album_id;
                    }
                }
                // A link with a picture card under the text.
                (_, 3) => {
                    let card = self.feed_photo(picture);
                    picture += 1;
                    let url = "https://example.org/news/full-story";
                    let text = format!("{headline}\n{} {url}", walls::prose(n, 40));
                    let preview = types::LinkPreview {
                        url: url.into(),
                        display_url: "example.org/news/full-story".into(),
                        site_name: "Example News".into(),
                        title: headline.into(),
                        description: plain(&walls::prose(n + 3, 30)),
                        r#type: typed(obj("linkPreviewTypeArticle", j!({ "photo": json(card) }))),
                        ..zero()
                    };
                    self.post(
                        FEED_CHAT,
                        chat_sender(FEED_CHAT),
                        ago,
                        enums::MessageContent::MessageText(types::MessageText {
                            text: rich(&text, &[(headline, E::Bold), (url, E::Url)]),
                            link_preview: Some(preview),
                            ..zero()
                        }),
                    );
                }
                // A video that is not downloaded: its thumbnail and a button.
                (_, 6) => {
                    let thumbnail = self.feed_thumbnail(picture);
                    picture += 1;
                    let file = self.remote_file(24_000_000);
                    let content = obj(
                        "messageVideo",
                        j!({
                            "video": obj("video", j!({
                                "duration": 61 + n as i32, "width": 1280, "height": 720,
                                "file_name": "report.mp4", "mime_type": "video/mp4",
                                "supports_streaming": true, "thumbnail": thumbnail, "video": json(file),
                                "minithumbnail": Self::minithumbnail(640, 360, [40, 50, 80], [150, 170, 210]),
                            })),
                            "caption": json(caption(35)),
                        }),
                    );
                    self.post(FEED_CHAT, chat_sender(FEED_CHAT), ago, typed(content));
                }
                // In turn: a GIF, a sticker, a long read without pictures.
                _ => match n / 10 % 3 {
                    0 => {
                        let thumbnail = self.feed_thumbnail(picture);
                        picture += 1;
                        let file = self.optional_file("marmot.mp4", 820_000);
                        let content = obj(
                            "messageAnimation",
                            j!({
                                "animation": obj("animation", j!({
                                    "duration": 4, "width": 480, "height": 360,
                                    "file_name": "marmot.mp4", "mime_type": "video/mp4",
                                    "thumbnail": thumbnail, "animation": json(file),
                                    "minithumbnail": Self::minithumbnail(480, 360, [240, 200, 80], [240, 110, 60]),
                                })),
                                "caption": json(caption(0)),
                            }),
                        );
                        self.post(FEED_CHAT, chat_sender(FEED_CHAT), ago, typed(content));
                    }
                    1 if !self.stickers.is_empty() => {
                        let sticker = self.stickers[n % self.stickers.len()].clone();
                        let content = obj("messageSticker", j!({ "sticker": json(sticker) }));
                        self.post(FEED_CHAT, chat_sender(FEED_CHAT), ago, typed(content));
                    }
                    _ => {
                        self.post(
                            FEED_CHAT,
                            chat_sender(FEED_CHAT),
                            ago,
                            enums::MessageContent::MessageText(types::MessageText { text: caption(260), ..zero() }),
                        );
                    }
                },
            }

            // Counters on every message of the post, reactions on its first
            // one, as a channel has them.
            let list = self.messages.get_mut(&FEED_CHAT).unwrap();
            for (i, m) in list[first..].iter_mut().enumerate() {
                m.is_channel_post = true;
                let mut reactions = Vec::new();
                if i == 0 && n % 7 != 6 {
                    for (k, emoji) in ["👍", "❤", "🔥", "😁", "🤔", "🎉"].into_iter().enumerate().take(2 + n % 5) {
                        reactions.push(reaction(emoji, 900 / (k as i32 + 1) + n as i32, false));
                    }
                }
                m.interaction_info = Some(types::MessageInteractionInfo {
                    view_count: 18_000 + (n as i32 * 137) % 9_000,
                    forward_count: 20 + n as i32 % 40,
                    reactions: Some(types::MessageReactions { reactions, ..zero() }),
                    ..zero()
                });
            }
        }
    }
}

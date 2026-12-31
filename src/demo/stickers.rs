//! Sticker sets, drawn on the spot as WebP files.

use super::*;

const SET_CRITTERS: i64 = 4001;
const SET_WEATHER: i64 = 4002;

/// (emoji, body colour) of each sticker, per set.
const CRITTERS: &[(&str, [u8; 3])] = &[
    ("😀", [250, 200, 70]),
    ("😎", [240, 150, 60]),
    ("🥶", [110, 180, 240]),
    ("😴", [170, 150, 230]),
    ("🤩", [245, 120, 150]),
    ("🥳", [120, 210, 150]),
    ("😱", [230, 110, 100]),
    ("🤔", [200, 190, 120]),
];
const WEATHER: &[(&str, [u8; 3])] = &[
    ("☀", [255, 205, 60]),
    ("⛅", [200, 215, 235]),
    ("🌧", [120, 150, 200]),
    ("⛈", [100, 100, 150]),
    ("❄", [190, 230, 250]),
    ("🌈", [240, 140, 190]),
];

/// One sticker picture: a round face on a transparent background. `mood`
/// varies the mouth so the stickers of a set differ in more than colour.
fn draw_sticker(colour: [u8; 3], mood: usize) -> image::RgbaImage {
    const SIZE: u32 = 256;
    let centre = SIZE as f32 / 2.0;
    image::RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let (dx, dy) = (x as f32 - centre, y as f32 - centre);
        let distance = (dx * dx + dy * dy).sqrt();
        if distance > 118.0 {
            return image::Rgba([0, 0, 0, 0]);
        }
        let dark = image::Rgba([50, 40, 40, 255]);
        if distance > 110.0 {
            return dark;
        }
        // Eyes.
        for eye_x in [-40.0, 40.0] {
            let (ex, ey) = (dx - eye_x, dy + 28.0);
            if ex * ex + ey * ey < 13.0 * 13.0 {
                return dark;
            }
        }
        // Mouth: an arc whose bend and width depend on the mood.
        let bend = [0.012, 0.006, -0.008, 0.0, 0.016, 0.01, -0.012, 0.003][mood % 8];
        let width = [56.0, 44.0, 40.0, 30.0, 62.0, 50.0, 36.0, 24.0][mood % 8];
        let mouth_y = 44.0 - bend * dx * dx + bend * width * width * 0.5;
        if dx.abs() < width && (dy - mouth_y).abs() < 6.0 {
            return dark;
        }
        let shade = 1.0 - 0.18 * ((dx + dy) / 236.0 + 0.5).clamp(0.0, 1.0);
        image::Rgba([
            (colour[0] as f32 * shade) as u8,
            (colour[1] as f32 * shade) as u8,
            (colour[2] as f32 * shade) as u8,
            255,
        ])
    })
}

impl World {
    pub(super) fn populate_stickers(&mut self) {
        for (set_id, prefix, list) in [(SET_CRITTERS, "critter", CRITTERS), (SET_WEATHER, "weather", WEATHER)] {
            for (i, (emoji, colour)) in list.iter().enumerate() {
                let path = self.media_dir.join(format!("sticker-{prefix}-{i}.webp"));
                if !path.exists()
                    && let Err(e) = draw_sticker(*colour, i + set_id as usize).save(&path)
                {
                    log::warn!("Demo mode: cannot write {}: {e}", path.display());
                }
                let file = self.local_file(&path);
                let sticker: types::Sticker = typed(obj(
                    "sticker",
                    j!({
                        "id": int64(set_id * 100 + i as i64),
                        "set_id": int64(set_id),
                        "width": 256, "height": 256,
                        "emoji": emoji,
                        "format": obj("stickerFormatWebp", j!({})),
                        "full_type": obj("stickerFullTypeRegular", j!({})),
                        "sticker": json(file),
                    }),
                ));
                if set_id == SET_CRITTERS {
                    self.stickers.push(sticker);
                } else {
                    self.trending_stickers.push(sticker);
                }
            }
        }
    }

    pub(super) fn all_stickers(&self) -> impl Iterator<Item = &types::Sticker> {
        self.stickers.iter().chain(&self.trending_stickers)
    }

    fn set_stickers(&self, set_id: i64) -> Option<(&'static str, &'static str, &[types::Sticker])> {
        match set_id {
            SET_CRITTERS => Some(("Trail Critters", "trail_critters", &self.stickers)),
            SET_WEATHER => Some(("Mountain Weather", "mountain_weather", &self.trending_stickers)),
            _ => None,
        }
    }

    fn set_info(&self, set_id: i64) -> Value {
        let (title, name, stickers) = self.set_stickers(set_id).expect("a fixture set id");
        obj(
            "stickerSetInfo",
            j!({
                "id": int64(set_id), "title": title, "name": name,
                "is_installed": self.installed_sets.contains(&set_id), "is_official": false, "is_viewed": true,
                "sticker_type": obj("stickerTypeRegular", j!({})),
                "size": stickers.len(),
                "covers": json(&stickers[..stickers.len().min(5)]),
            }),
        )
    }

    fn sticker_set(&self, set_id: i64) -> Option<Value> {
        let (title, name, stickers) = self.set_stickers(set_id)?;
        let emojis: Vec<Value> = stickers
            .iter()
            .map(|sticker| obj("emojis", j!({ "emojis": [sticker.emoji] })))
            .collect();
        Some(obj(
            "stickerSet",
            j!({
                "id": int64(set_id), "title": title, "name": name,
                "is_installed": self.installed_sets.contains(&set_id), "is_viewed": true,
                "sticker_type": obj("stickerTypeRegular", j!({})),
                "stickers": json(stickers),
                "emojis": emojis,
            }),
        ))
    }

    pub(super) fn answer_stickers(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let regular = || {
            let kind = request["sticker_type"]["@type"].as_str();
            kind.is_none() || kind == Some("stickerTypeRegular")
        };
        Some(match name {
            "getInstalledStickerSets" => {
                let sets: Vec<Value> = if regular() {
                    self.installed_sets.iter().map(|id| self.set_info(*id)).collect()
                } else {
                    Vec::new()
                };
                Reply::new(obj("stickerSets", j!({ "total_count": sets.len(), "sets": sets })))
            }
            "getTrendingStickerSets" => {
                let sets: Vec<Value> = if regular() && int(request, "offset") == 0 {
                    vec![self.set_info(SET_WEATHER)]
                } else {
                    Vec::new()
                };
                Reply::new(obj("trendingStickerSets", j!({ "total_count": sets.len(), "sets": sets })))
            }
            "getStickerSet" => Reply::new(self.sticker_set(int(request, "set_id"))?),
            "searchStickerSet" => {
                let name = string(request, "name");
                let set_id = [SET_CRITTERS, SET_WEATHER]
                    .into_iter()
                    .find(|id| self.set_stickers(*id).is_some_and(|(_, n, _)| n == name))?;
                Reply::new(self.sticker_set(set_id)?)
            }
            "getRecentStickers" => {
                let recent: Vec<&types::Sticker> = self.stickers.iter().rev().take(4).collect();
                Reply::new(obj("stickers", j!({ "stickers": json(recent) })))
            }
            "getFavoriteStickers" => Reply::new(obj("stickers", j!({ "stickers": json(&self.stickers[..2]) }))),
            "getStickers" => {
                let query = string(request, "query");
                let mut found: Vec<&types::Sticker> = self.all_stickers().filter(|s| query.contains(&s.emoji)).collect();
                // More than a screen is wide, as an emoji finds in a real
                // account: the suggestion strip has something to scroll.
                if !found.is_empty() {
                    found.extend(self.all_stickers().filter(|s| !query.contains(&s.emoji)));
                }
                Reply::new(obj("stickers", j!({ "stickers": json(found) })))
            }
            "changeStickerSet" => {
                let set_id = int(request, "set_id");
                self.set_stickers(set_id)?;
                self.installed_sets.retain(|id| *id != set_id);
                if flag(request, "is_installed") {
                    self.installed_sets.insert(0, set_id);
                }
                Reply::ok()
            }
            _ => return None,
        })
    }
}

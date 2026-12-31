use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::rc::Weak;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;

use adw::prelude::*;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::utils;
use crate::utils::mem_cache;
use crate::utils::mem_cache::Kind;
use crate::utils::texture_cache::LruBytes;

const MAX_CONCURRENT_STICKER_DOWNLOADS: usize = 8;
const MAX_CONCURRENT_STICKER_DECODES: usize = 4;
/// The previews that are kept whatever the byte budget says: the pool was
/// bounded by this count alone before it had a budget.
const PREVIEW_CACHE_MIN_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct PreviewKey {
    /// File ids are per client.
    pub(super) client_id: i32,
    pub(super) file_id: i32,
    pub(super) size: i32,
}

/// Which pool keeps a preview. Custom emoji of message text and of chat
/// titles have their own, so that a scroll through the sticker picker (many
/// large previews) does not evict what every chat screen draws.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum PreviewPool {
    Stickers,
    CustomEmoji,
}

impl PreviewPool {
    fn kind(self) -> Kind {
        match self {
            PreviewPool::Stickers => Kind::Stickers,
            PreviewPool::CustomEmoji => Kind::CustomEmoji,
        }
    }

    fn other(self) -> Self {
        match self {
            PreviewPool::Stickers => PreviewPool::CustomEmoji,
            PreviewPool::CustomEmoji => PreviewPool::Stickers,
        }
    }
}

struct PreviewCache {
    stickers: LruBytes<PreviewKey, gdk::Texture>,
    custom_emoji: LruBytes<PreviewKey, gdk::Texture>,
    waiters: HashMap<PreviewKey, Vec<PreviewWaiter>>,
}

struct PreviewWaiter {
    sender: async_channel::Sender<Result<gdk::Texture, String>>,
    demand: Weak<Cell<bool>>,
}

/// What a preview keeps alive: its RGBA pixels and their copy on the GPU.
fn preview_cost(texture: &gdk::Texture) -> usize {
    texture.width().max(0) as usize * texture.height().max(0) as usize * 8
}

impl PreviewCache {
    fn new(stickers_budget: usize, custom_emoji_budget: usize) -> Self {
        Self {
            stickers: LruBytes::new(stickers_budget).with_min_entries(PREVIEW_CACHE_MIN_ENTRIES),
            custom_emoji: LruBytes::new(custom_emoji_budget)
                .with_min_entries(PREVIEW_CACHE_MIN_ENTRIES),
            waiters: HashMap::new(),
        }
    }

    fn pool(&mut self, pool: PreviewPool) -> &mut LruBytes<PreviewKey, gdk::Texture> {
        match pool {
            PreviewPool::Stickers => &mut self.stickers,
            PreviewPool::CustomEmoji => &mut self.custom_emoji,
        }
    }

    /// The texture from `pool`, or from the other pool: the same file at the
    /// same size is one texture wherever it was decoded for. It is then kept
    /// by `pool` as well, which costs a reference, not a copy.
    fn get(&mut self, pool: PreviewPool, key: PreviewKey) -> Option<gdk::Texture> {
        if let Some(texture) = self.pool(pool).get(&key) {
            return Some(texture);
        }
        let texture = self.pool(pool.other()).get(&key)?;
        self.insert(pool, key, texture.clone());
        Some(texture)
    }

    fn insert(&mut self, pool: PreviewPool, key: PreviewKey, texture: gdk::Texture) {
        let cost = preview_cost(&texture);
        self.pool(pool).insert(key, texture, cost);
    }
}

thread_local! {
    static PREVIEW_CACHE: RefCell<PreviewCache> = {
        for pool in [PreviewPool::Stickers, PreviewPool::CustomEmoji] {
            mem_cache::register(mem_cache::Pool {
                kind: pool.kind(),
                used: Box::new(move || {
                    PREVIEW_CACHE.with(|cache| cache.borrow_mut().pool(pool).used())
                }),
                set_budget: Box::new(move |budget| {
                    PREVIEW_CACHE.with(|cache| cache.borrow_mut().pool(pool).set_budget(budget))
                }),
                clear: Box::new(move || {
                    PREVIEW_CACHE.with(|cache| cache.borrow_mut().pool(pool).clear())
                }),
            });
        }
        RefCell::new(PreviewCache::new(
            mem_cache::budget(Kind::Stickers),
            mem_cache::budget(Kind::CustomEmoji),
        ))
    };
}

/// The cached preview, if there is one. Free and synchronous.
pub(crate) fn cached_texture(pool: PreviewPool, key: PreviewKey) -> Option<gdk::Texture> {
    let texture = PREVIEW_CACHE.with(|cache| cache.borrow_mut().get(pool, key));
    if texture.is_some() {
        mem_cache::hit(pool.kind());
    }
    texture
}

pub(super) fn cache_texture(pool: PreviewPool, key: PreviewKey, texture: gdk::Texture) {
    PREVIEW_CACHE.with(|cache| cache.borrow_mut().insert(pool, key, texture));
}

fn limiter(slots: usize) -> (async_channel::Sender<()>, async_channel::Receiver<()>) {
    let (sender, receiver) = async_channel::bounded(slots);
    for _ in 0..slots {
        sender.try_send(()).unwrap();
    }
    (sender, receiver)
}

fn download_limiter() -> &'static (async_channel::Sender<()>, async_channel::Receiver<()>) {
    static LIMITER: OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> =
        OnceLock::new();
    LIMITER.get_or_init(|| limiter(MAX_CONCURRENT_STICKER_DOWNLOADS))
}

fn decode_limiter() -> &'static (async_channel::Sender<()>, async_channel::Receiver<()>) {
    static LIMITER: OnceLock<(async_channel::Sender<()>, async_channel::Receiver<()>)> =
        OnceLock::new();
    LIMITER.get_or_init(|| limiter(MAX_CONCURRENT_STICKER_DECODES))
}

pub(super) struct Permit(&'static async_channel::Sender<()>);

impl Permit {
    async fn acquire(
        limiter: &'static (async_channel::Sender<()>, async_channel::Receiver<()>),
    ) -> Self {
        limiter.1.recv().await.unwrap();
        Self(&limiter.0)
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.0.try_send(()).unwrap();
    }
}

pub(super) async fn acquire_decode() -> Permit {
    Permit::acquire(decode_limiter()).await
}

fn select_preview_file(
    thumbnail: Option<&tdlib::types::Thumbnail>,
    full_file: &tdlib::types::File,
    target_size: i32,
    accept_small_thumbnail: bool,
) -> tdlib::types::File {
    thumbnail
        .filter(|thumbnail| {
            thumbnail_is_sufficient(
                thumbnail.width,
                thumbnail.height,
                target_size,
                accept_small_thumbnail,
            )
        })
        .map(|thumbnail| thumbnail.file.clone())
        .unwrap_or_else(|| full_file.clone())
}

fn thumbnail_is_sufficient(
    width: i32,
    height: i32,
    target_size: i32,
    accept_small_thumbnail: bool,
) -> bool {
    accept_small_thumbnail || width.max(height) >= target_size
}

pub(super) async fn download_sticker_path(
    file: tdlib::types::File,
    session: &model::ClientStateSession,
) -> Option<String> {
    if file.local.is_downloading_completed {
        return Some(file.local.path);
    }
    let queue_started = Instant::now();
    let permit = Permit::acquire(download_limiter()).await;
    let queue_elapsed = queue_started.elapsed();
    let download_started = Instant::now();
    let result = session.download_file(file.id).await;
    let download_elapsed = download_started.elapsed();
    drop(permit);
    match result {
        Ok(file) => {
            log::debug!(
                target: "strizh::sticker",
                "preview download finished; file_id={} queue={queue_elapsed:?} download={download_elapsed:?}",
                file.id,
            );
            Some(file.local.path)
        }
        Err(error) => {
            log::warn!(target: "strizh::sticker", "failed to download sticker preview {}: {error:?}", file.id);
            None
        }
    }
}

async fn load_preview_texture(
    pool: PreviewPool,
    file: tdlib::types::File,
    target_size: i32,
    session: &model::ClientStateSession,
    demand: Rc<Cell<bool>>,
) -> Result<gdk::Texture, String> {
    let key = PreviewKey {
        client_id: session.client_().id(),
        file_id: file.id,
        size: target_size,
    };
    if let Some(texture) = cached_texture(pool, key) {
        return Ok(texture);
    }

    let (receiver, initiate) = PREVIEW_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let (sender, receiver) = async_channel::bounded(1);
        let waiter = PreviewWaiter {
            sender,
            demand: Rc::downgrade(&demand),
        };
        if let Some(waiters) = cache.waiters.get_mut(&key) {
            waiters.push(waiter);
            (receiver, false)
        } else {
            cache.waiters.insert(key, vec![waiter]);
            (receiver, true)
        }
    });
    if initiate {
        // One miss per load, however many rows wait for it.
        mem_cache::miss(pool.kind());
        let session = session.clone();
        utils::spawn(async move {
            let result = load_preview_texture_uncached(key, file, target_size, &session).await;
            PREVIEW_CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                if let Ok(texture) = &result {
                    cache.insert(pool, key, texture.clone());
                }
                for waiter in cache.waiters.remove(&key).unwrap_or_default() {
                    if waiter.demand.upgrade().is_some_and(|demand| demand.get()) {
                        let _ = waiter.sender.try_send(result.clone());
                    }
                }
            });
        });
    }
    receiver.recv().await.map_err(|error| error.to_string())?
}

pub(crate) async fn load_picker_preview(
    sticker: &tdlib::types::Sticker,
    target_size: i32,
    session: &model::ClientStateSession,
    demand: Rc<Cell<bool>>,
) -> Result<gdk::Texture, String> {
    let file = select_preview_file(
        sticker.thumbnail.as_ref(),
        &sticker.sticker,
        target_size,
        !matches!(&sticker.format, tdlib::enums::StickerFormat::Webp),
    );
    load_preview_texture(PreviewPool::Stickers, file, target_size, session, demand).await
}

/// What [`load_custom_emoji_preview`] keeps for `sticker` at `target_size`,
/// if it is there: for a synchronous look in a draw or bind path.
pub(crate) fn custom_emoji_preview(
    sticker: &tdlib::types::Sticker,
    target_size: i32,
    client_id: i32,
) -> Option<gdk::Texture> {
    let file = select_preview_file(
        sticker.thumbnail.as_ref(),
        &sticker.sticker,
        target_size,
        !matches!(&sticker.format, tdlib::enums::StickerFormat::Webp),
    );
    cached_texture(
        PreviewPool::CustomEmoji,
        PreviewKey {
            client_id,
            file_id: file.id,
            size: target_size,
        },
    )
}

/// Like [`load_picker_preview`], kept in the pool of custom emoji.
pub(crate) async fn load_custom_emoji_preview(
    sticker: &tdlib::types::Sticker,
    target_size: i32,
    session: &model::ClientStateSession,
    demand: Rc<Cell<bool>>,
) -> Result<gdk::Texture, String> {
    let file = select_preview_file(
        sticker.thumbnail.as_ref(),
        &sticker.sticker,
        target_size,
        !matches!(&sticker.format, tdlib::enums::StickerFormat::Webp),
    );
    load_preview_texture(PreviewPool::CustomEmoji, file, target_size, session, demand).await
}

pub(crate) async fn load_picker_file_preview(
    file: tdlib::types::File,
    target_size: i32,
    session: &model::ClientStateSession,
    demand: Rc<Cell<bool>>,
) -> Result<gdk::Texture, String> {
    load_preview_texture(PreviewPool::Stickers, file, target_size, session, demand).await
}

fn preview_is_demanded(key: PreviewKey) -> bool {
    PREVIEW_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let Some(waiters) = cache.waiters.get_mut(&key) else {
            return false;
        };
        waiters.retain(|waiter| waiter.demand.upgrade().is_some_and(|demand| demand.get()));
        !waiters.is_empty()
    })
}

async fn acquire_demanded_decode(key: PreviewKey) -> Option<Permit> {
    loop {
        if !preview_is_demanded(key) {
            return None;
        }
        match decode_limiter().1.try_recv() {
            Ok(()) => return Some(Permit(&decode_limiter().0)),
            Err(async_channel::TryRecvError::Empty) => {
                glib::timeout_future(Duration::from_millis(5)).await;
            }
            Err(async_channel::TryRecvError::Closed) => return None,
        }
    }
}

async fn load_preview_texture_uncached(
    key: PreviewKey,
    file: tdlib::types::File,
    target_size: i32,
    session: &model::ClientStateSession,
) -> Result<gdk::Texture, String> {
    let total_started = Instant::now();
    async {
        let download_started = Instant::now();
        let path = download_sticker_path(file, session)
            .await
            .ok_or_else(|| "download failed".to_string())?;
        let download_elapsed = download_started.elapsed();
        let queue_started = Instant::now();
        let permit = acquire_demanded_decode(key)
            .await
            .ok_or_else(|| "preview no longer visible".to_string())?;
        let decode_queue_elapsed = queue_started.elapsed();
        let decode_started = Instant::now();
        let size = target_size as u32;
        let decoded =
            gio::spawn_blocking(move || utils::decode_image_from_path_at_size(&path, Some(size)))
                .await
                .map_err(|_| "decode task failed".to_string())?
                .map(|texture| texture.upcast::<gdk::Texture>())
                .map_err(|error| error.to_string());
        let decode_elapsed = decode_started.elapsed();
        drop(permit);
        log_preview_timing(
            key.file_id,
            download_elapsed,
            decode_queue_elapsed,
            decode_elapsed,
            total_started.elapsed(),
        );
        decoded
    }
    .await
}

fn log_preview_timing(
    file_id: i32,
    download: Duration,
    decode_queue: Duration,
    decode: Duration,
    total: Duration,
) {
    log::debug!(
        target: "strizh::sticker",
        "preview loaded; file_id={file_id} download={download:?} decode_queue={decode_queue:?} decode={decode:?} total={total:?}",
    );
    if total.as_millis() > 250 {
        log::warn!(
            target: "strizh::sticker",
            "slow sticker preview load; file_id={file_id} download={download:?} decode_queue={decode_queue:?} decode={decode:?} total={total:?}",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texture(side: i32) -> gdk::Texture {
        let bytes = glib::Bytes::from_owned(vec![0u8; (side * side * 4) as usize]);
        gdk::MemoryTexture::new(
            side,
            side,
            gdk::MemoryFormat::R8g8b8a8,
            &bytes,
            side as usize * 4,
        )
        .upcast()
    }

    fn key(file_id: i32) -> PreviewKey {
        PreviewKey {
            client_id: 1,
            file_id,
            size: 64,
        }
    }

    #[test]
    fn preview_cache_keeps_its_minimum_over_the_budget() {
        // A budget of one preview: the former count still holds.
        let mut cache = PreviewCache::new(preview_cost(&texture(8)), usize::MAX);
        for file_id in 0..=PREVIEW_CACHE_MIN_ENTRIES as i32 {
            cache.insert(PreviewPool::Stickers, key(file_id), texture(8));
        }
        assert!(cache.get(PreviewPool::Stickers, key(0)).is_none());
        assert!(cache.get(PreviewPool::Stickers, key(1)).is_some());
        assert!(
            cache
                .get(PreviewPool::Stickers, key(PREVIEW_CACHE_MIN_ENTRIES as i32))
                .is_some()
        );
    }

    #[test]
    fn preview_cache_returns_inserted_texture_per_client() {
        let mut cache = PreviewCache::new(usize::MAX, usize::MAX);
        cache.insert(PreviewPool::Stickers, key(7), texture(1));
        assert!(cache.get(PreviewPool::Stickers, key(7)).is_some());
        let other_client = PreviewKey {
            client_id: 2,
            ..key(7)
        };
        assert!(cache.get(PreviewPool::Stickers, other_client).is_none());
    }

    #[test]
    fn a_preview_decoded_for_one_pool_serves_the_other() {
        let mut cache = PreviewCache::new(usize::MAX, usize::MAX);
        let picture = texture(2);
        cache.insert(PreviewPool::Stickers, key(3), picture.clone());
        assert_eq!(
            cache.get(PreviewPool::CustomEmoji, key(3)).as_ref(),
            Some(&picture)
        );
        // Now it is the custom emoji pool's too: the picker cannot evict it.
        cache.stickers.clear();
        assert!(cache.get(PreviewPool::CustomEmoji, key(3)).is_some());
    }

    #[test]
    fn static_preview_requires_enough_pixels_for_scale() {
        assert!(thumbnail_is_sufficient(128, 96, 128, false));
        assert!(!thumbnail_is_sufficient(100, 100, 128, false));
    }

    #[test]
    fn animated_preview_accepts_small_thumbnail() {
        assert!(thumbnail_is_sufficient(32, 32, 128, true));
    }
}

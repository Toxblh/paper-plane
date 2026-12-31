//! Derived results kept on disk across restarts: pictures that cost far more
//! to make again from their file than to read back (a rasterised vector
//! pattern, a blurred wallpaper). The store itself is
//! [`super::cache_core::DiskStore`]; this is where it lives, how a texture
//! is written into it, and when it is rotated.
//!
//! The directory is `strizh/derived` in the user's cache directory. It holds
//! nothing that cannot be made again: clearing it costs time, never data.
//!
//! Reading and writing block and are for worker threads only.

use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;

use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use super::cache_core::DiskStore;
use super::cache_core::Rotation;
use super::mem_cache;
use super::mem_cache::Kind;

/// Bumped when the layout of an entry's payload changes: entries of another
/// version are never read and are deleted at the next start.
const FORMAT_VERSION: u32 = 1;

fn store() -> DiskStore {
    DiskStore::new(root(), FORMAT_VERSION)
}

fn root() -> PathBuf {
    glib::user_cache_dir().join("strizh").join("derived")
}

/// Identifies the source file of a derived picture across restarts: TDLib
/// keeps a downloaded file at the same path (its file ids are per run), and
/// the length tells a file that was downloaded again with other content.
/// `None` when the file cannot be looked at.
pub(crate) fn file_key(kind: &str, path: &str) -> Option<Vec<u8>> {
    let length = std::fs::metadata(path).ok()?.len();
    Some(format!("{kind}\0{path}\0{length}").into_bytes())
}

/// Pixel formats an entry can hold, by the number written to disk.
fn format_code(format: gdk::MemoryFormat) -> Option<(u8, usize)> {
    match format {
        gdk::MemoryFormat::R8g8b8 => Some((1, 3)),
        gdk::MemoryFormat::R8g8b8a8 => Some((2, 4)),
        _ => None,
    }
}

fn encode(width: u32, height: u32, code: u8, pixels: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(9 + pixels.len());
    payload.extend_from_slice(&width.to_le_bytes());
    payload.extend_from_slice(&height.to_le_bytes());
    payload.push(code);
    payload.extend_from_slice(pixels);
    payload
}

/// Width, height, format code and tightly packed pixels of a payload that is
/// whole.
fn decode(payload: &[u8]) -> Option<(u32, u32, u8, &[u8])> {
    let (width, rest) = payload.split_first_chunk::<4>()?;
    let (height, rest) = rest.split_first_chunk::<4>()?;
    let (code, pixels) = rest.split_first()?;
    let (width, height) = (u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    let bytes_per_pixel = match code {
        1 => 3,
        2 => 4,
        _ => return None,
    };
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(bytes_per_pixel)?;
    (width > 0 && height > 0 && pixels.len() == expected)
        .then_some((width, height, *code, pixels))
}

/// The texture stored under `key`, if there is one.
pub(crate) fn read_texture(key: &[u8]) -> Option<gdk::Texture> {
    let _timer = super::stall_stats::scope("cache.disk.read");
    let texture = store().read(key).and_then(|payload| {
        let (width, height, code, pixels) = decode(&payload)?;
        let (format, bytes_per_pixel) = match code {
            1 => (gdk::MemoryFormat::R8g8b8, 3),
            _ => (gdk::MemoryFormat::R8g8b8a8, 4),
        };
        let pixels = glib::Bytes::from(pixels);
        Some(
            gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                format,
                &pixels,
                width as usize * bytes_per_pixel,
            )
            .upcast::<gdk::Texture>(),
        )
    });
    mem_cache::counted(Kind::Disk, texture)
}

/// Stores a texture under `key`. Failures are logged and otherwise ignored:
/// the picture is simply made again next time.
pub(crate) fn write_texture(key: &[u8], texture: &gdk::Texture) {
    let _timer = super::stall_stats::scope("cache.disk.write");
    // Opaque pictures keep their three bytes per pixel.
    let format = match texture.format() {
        gdk::MemoryFormat::R8g8b8 | gdk::MemoryFormat::R8g8b8x8 => gdk::MemoryFormat::R8g8b8,
        _ => gdk::MemoryFormat::R8g8b8a8,
    };
    let Some((code, bytes_per_pixel)) = format_code(format) else {
        return;
    };
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(format);
    let (bytes, stride) = downloader.download_bytes();
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let row = width * bytes_per_pixel;
    let payload = if stride == row {
        encode(width as u32, height as u32, code, &bytes)
    } else {
        let mut pixels = Vec::with_capacity(row * height);
        for line in bytes.chunks(stride).take(height) {
            pixels.extend_from_slice(&line[..row.min(line.len())]);
        }
        encode(width as u32, height as u32, code, &pixels)
    };
    if let Err(error) = store().write(key, &payload) {
        log::warn!("Failed to write a derived cache entry: {error}");
    }
}

/// The rotation limits from the same two settings as Telegram's media:
/// "Keep media" and "Maximum cache size".
fn limits() -> (Option<Duration>, Option<u64>) {
    let settings = super::PaperPlaneSettings::default();
    let days = settings.int("keep-media-days");
    let mib = settings.int("max-cache-size-mib");
    (
        (days > 0).then(|| Duration::from_secs(days as u64 * 24 * 60 * 60)),
        (mib > 0).then(|| mib as u64 * 1024 * 1024),
    )
}

/// Applies the limits now, on a worker: at start and after a change of
/// either setting. Also deletes the entries of other format versions.
pub(crate) fn rotate() {
    let (max_age, max_bytes) = limits();
    super::spawn(async move {
        let rotation = gio::spawn_blocking(move || {
            let store = store();
            store.remove_other_versions();
            store.rotate(max_age, max_bytes, SystemTime::now())
        })
        .await;
        if let Ok(Rotation {
            removed_files,
            removed_bytes,
            kept_bytes,
        }) = rotation
        {
            log::info!(
                "Derived cache rotated: removed {removed_files} files ({removed_bytes} bytes), kept {kept_bytes} bytes"
            );
        }
    });
}

/// Rotates now and after every change of the two settings. Call once, at
/// start.
pub(crate) fn init() {
    thread_local! {
        static SETTINGS: gio::Settings = {
            let settings = gio::Settings::new(crate::config::APP_ID);
            for key in ["keep-media-days", "max-cache-size-mib"] {
                settings.connect_changed(Some(key), |_, _| rotate());
            }
            settings
        };
    }
    SETTINGS.with(|_| ());
    rotate();
}

/// The bytes the derived cache takes on disk.
pub(crate) async fn size() -> u64 {
    gio::spawn_blocking(|| store().size()).await.unwrap_or(0)
}

/// Deletes every entry.
pub(crate) async fn clear() {
    let _ = gio::spawn_blocking(|| store().clear()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_is_read_back_only_when_whole() {
        let pixels = [1u8, 2, 3, 4, 5, 6];
        let payload = encode(2, 1, 1, &pixels);
        assert_eq!(decode(&payload), Some((2, 1, 1, &pixels[..])));
        // Cut short, a wrong format, sizes that do not match the pixels.
        assert_eq!(decode(&payload[..payload.len() - 1]), None);
        assert_eq!(decode(&encode(2, 1, 9, &pixels)), None);
        assert_eq!(decode(&encode(2, 1, 2, &pixels)), None);
        assert_eq!(decode(&encode(0, 1, 1, &[])), None);
        assert_eq!(decode(&encode(u32::MAX, u32::MAX, 2, &pixels)), None);
    }

    #[test]
    fn the_key_follows_the_file() {
        let path = std::env::temp_dir().join(format!("strizh-key-test-{}", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let name = path.to_str().unwrap();
        let first = file_key("pattern", name).unwrap();
        assert_eq!(file_key("pattern", name).unwrap(), first);
        assert_ne!(file_key("blur", name).unwrap(), first);
        std::fs::write(&path, b"abcd").unwrap();
        assert_ne!(file_key("pattern", name).unwrap(), first);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file_key("pattern", name), None);
    }
}

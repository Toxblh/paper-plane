mod async_runtime;
pub(crate) mod cache_core;
pub(crate) mod compose;
pub(crate) mod derived_cache;
pub(crate) mod emoji_data;
pub(crate) mod emoji_history;
pub(crate) mod frame_log;
pub(crate) mod frame_stats;
pub(crate) mod freeform_gradient;
mod image_decode;
mod markup;
mod media;
pub(crate) mod mem_cache;
pub(crate) mod mosaic_layout;
mod paths;
pub(crate) mod playlist;
// Re-exported wholesale: consumers reference utils::proxy_link::… until
// later tasks use the individual names, which keeps unused re-exports
// out of the crate (clippy -D warnings).
pub(crate) mod proxy_link;
pub(crate) mod render_node;
mod settings;
pub(crate) mod stall_stats;
pub(crate) mod swipe_reply;
pub(crate) mod syntax_highlight;
pub(crate) mod telegram_emoji;
pub(crate) mod texture_cache;
pub(crate) mod tg_link;
pub(crate) mod viewer_math;
pub(crate) mod voice_waveform;
pub(crate) mod waveform;
mod widgets;

pub(crate) use async_runtime::spawn;
pub(crate) use image_decode::decode_image_from_path;
pub(crate) use image_decode::decode_image_from_path_at_size;
pub(crate) use image_decode::pick_photo_size;
pub(crate) use markup::RichBlock;
pub(crate) use markup::RichInline;
pub(crate) use markup::freplace;
pub(crate) use markup::human_friendly_duration;
pub(crate) use markup::parse_formatted_text;
pub(crate) use markup::parse_rich_text;
pub(crate) use markup::rich_message_plain;
pub(crate) use markup::rich_message_summary;
pub(crate) use markup::rich_message_to_blocks;
pub(crate) use media::content_minithumbnail;
pub(crate) use media::cover_paintable;
pub(crate) use media::message_media_local_path;
pub(crate) use media::retire_media;
pub(crate) use paths::data_dir;
pub(crate) use paths::temp_dir;
pub(crate) use settings::PaperPlaneSettings;
pub(crate) use widgets::ancestor;
pub(crate) use widgets::descendant;
pub(crate) use widgets::for_each_descendant;
pub(crate) use widgets::show_toast;

/// Formats a duration in seconds as `M:SS` (used by voice and video notes).
pub(crate) fn format_duration(seconds: i32) -> String {
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    format!("{minutes}:{seconds:02}")
}

/// Runs a closure when dropped: a guard for "this is wanted for as long as I
/// exist" (see `ClientStateSession::hold_download`).
pub(crate) struct Defer(Option<Box<dyn FnOnce()>>);

impl Defer {
    pub(crate) fn new(f: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(f)))
    }
}

impl Drop for Defer {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

impl std::fmt::Debug for Defer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Defer")
    }
}

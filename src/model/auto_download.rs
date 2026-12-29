//! Media auto-download policy.
//!
//! The policy answers one question for the code that shows media: "may this
//! file be fetched without the user asking?". Its shape is that of the
//! official Android client (`DownloadController.java`; TDLib has the same
//! three levels in `getAutoDownloadSettingsPresets`): one preset per network
//! kind, each with a per-chat-kind mask of media kinds and a size limit per
//! media kind.
//!
//! The network kind comes from `gio::NetworkMonitor`: a metered connection
//! (mobile data, a phone's hotspot, a connection the user marked as metered)
//! uses the mobile preset, anything else the Wi-Fi one. The default for a
//! metered connection is more careful than Android's "medium":
//! [`Preset::metered`].
//!
//! The decision itself ([`AutoDownloadPolicy::allows`]) is pure; the policy is
//! stored as JSON in the `auto-download-policy` GSettings key.

use std::cell::RefCell;

use gtk::gio;
use gtk::prelude::*;
use serde::Deserialize;
use serde::Serialize;

use crate::utils;

const SETTINGS_KEY: &str = "auto-download-policy";

const KIB: i64 = 1024;
const MIB: i64 = 1024 * KIB;

/// Voice notes are downloaded up to this size whatever the masks say
/// (Android: `Math.max(512 * 1024, preset.sizes[AUDIO])`, the mask is ignored).
pub(crate) const VOICE_NOTE_SIZE_LIMIT: i64 = 512 * KIB;

/// What is being downloaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    /// Photos and stickers. The size is not checked (Android does not either).
    Photo,
    /// Videos, GIFs and video notes.
    Video,
    /// Any other document, including music.
    File,
    /// Voice notes.
    VoiceNote,
}

/// Where the message is. The order is the index order of the Android masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatKind {
    /// A private chat with a contact, or a group message sent by a contact.
    Contact = 0,
    /// A private chat with somebody who is not a contact.
    PrivateChat = 1,
    /// Basic groups and supergroups.
    Group = 2,
    /// Broadcast channels.
    Channel = 3,
}

impl ChatKind {
    pub(crate) const ALL: [ChatKind; 4] = [
        ChatKind::Contact,
        ChatKind::PrivateChat,
        ChatKind::Group,
        ChatKind::Channel,
    ];
}

/// The connection the download would use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetworkKind {
    Mobile,
    WiFi,
    Roaming,
}

impl NetworkKind {
    /// The kind for what the network monitor reports: a metered connection
    /// is treated as mobile data, everything else as Wi-Fi. Roaming is never
    /// detected (the monitor does not know about it).
    pub(crate) fn for_metered(is_metered: bool) -> Self {
        if is_metered { Self::Mobile } else { Self::WiFi }
    }

    /// The kind of the connection in use now.
    pub(crate) fn current() -> Self {
        Self::for_metered(gio::NetworkMonitor::default().is_network_metered())
    }
}

const MASK_PHOTO: u8 = 1;
const MASK_VIDEO: u8 = 4;
const MASK_FILE: u8 = 8;

fn mask_bit(kind: MediaKind) -> u8 {
    match kind {
        MediaKind::Photo => MASK_PHOTO,
        MediaKind::Video => MASK_VIDEO,
        MediaKind::File => MASK_FILE,
        MediaKind::VoiceNote => 0,
    }
}

/// The rules for one network kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Preset {
    pub(crate) enabled: bool,
    /// One mask per [`ChatKind`], bits as in Android (1 photo, 4 video, 8 file).
    pub(crate) masks: [u8; 4],
    pub(crate) photo_size: i64,
    pub(crate) video_size: i64,
    pub(crate) file_size: i64,
}

impl Preset {
    /// Android `defaultLow`: `1_1_1_1_1048576_512000_512000_…`.
    pub(crate) fn low() -> Self {
        Self {
            enabled: true,
            masks: [MASK_PHOTO; 4],
            photo_size: MIB,
            video_size: 512_000,
            file_size: 512_000,
        }
    }

    /// The default for a metered connection, between Android's "low" and
    /// "medium": photos everywhere; GIFs and video messages up to 2 MiB,
    /// but not in channels; no files. Voice notes are small and always
    /// allowed (see [`VOICE_NOTE_SIZE_LIMIT`]).
    pub(crate) fn metered() -> Self {
        Self {
            enabled: true,
            masks: [
                MASK_PHOTO | MASK_VIDEO,
                MASK_PHOTO | MASK_VIDEO,
                MASK_PHOTO | MASK_VIDEO,
                MASK_PHOTO,
            ],
            photo_size: MIB,
            video_size: 2 * MIB,
            file_size: 512_000,
        }
    }

    /// Android `defaultMedium`: `13_13_13_13_1048576_10485760_1048576_…`,
    /// its default for mobile data. Kept as the reference that
    /// [`Self::metered`] must stay below.
    #[cfg(test)]
    pub(crate) fn medium() -> Self {
        Self {
            enabled: true,
            masks: [MASK_PHOTO | MASK_VIDEO | MASK_FILE; 4],
            photo_size: MIB,
            video_size: 10 * MIB,
            file_size: MIB,
        }
    }

    /// Android `defaultHigh`: `13_13_13_13_1048576_15728640_3145728_…`.
    pub(crate) fn high() -> Self {
        Self {
            enabled: true,
            masks: [MASK_PHOTO | MASK_VIDEO | MASK_FILE; 4],
            photo_size: MIB,
            video_size: 15 * MIB,
            file_size: 3 * MIB,
        }
    }

    pub(crate) fn is_set(&self, kind: MediaKind, chat_kind: ChatKind) -> bool {
        self.masks[chat_kind as usize] & mask_bit(kind) != 0
    }

    pub(crate) fn set(&mut self, kind: MediaKind, chat_kind: ChatKind, enabled: bool) {
        let bit = mask_bit(kind);
        let mask = &mut self.masks[chat_kind as usize];
        if enabled {
            *mask |= bit;
        } else {
            *mask &= !bit;
        }
    }

    pub(crate) fn size_limit(&self, kind: MediaKind) -> i64 {
        match kind {
            MediaKind::Photo => self.photo_size,
            MediaKind::Video => self.video_size,
            MediaKind::File => self.file_size,
            MediaKind::VoiceNote => VOICE_NOTE_SIZE_LIMIT,
        }
    }

    pub(crate) fn set_size_limit(&mut self, kind: MediaKind, size: i64) {
        match kind {
            MediaKind::Photo => self.photo_size = size,
            MediaKind::Video => self.video_size = size,
            MediaKind::File => self.file_size = size,
            MediaKind::VoiceNote => {}
        }
    }

    /// Port of `DownloadController.canDownloadMediaInternal` without the
    /// "preload the beginning of a large video" result, which needs streaming.
    fn allows(&self, kind: MediaKind, chat_kind: ChatKind, size: i64) -> bool {
        if !self.enabled {
            return false;
        }
        match kind {
            MediaKind::Photo => self.is_set(kind, chat_kind),
            MediaKind::VoiceNote => size != 0 && size <= VOICE_NOTE_SIZE_LIMIT,
            MediaKind::Video | MediaKind::File => {
                size != 0 && size <= self.size_limit(kind) && self.is_set(kind, chat_kind)
            }
        }
    }
}

/// The whole policy: one preset per network kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct AutoDownloadPolicy {
    pub(crate) mobile: Preset,
    pub(crate) wifi: Preset,
    pub(crate) roaming: Preset,
}

impl Default for AutoDownloadPolicy {
    /// Careful on a metered connection, Android's "high" on Wi-Fi and "low"
    /// in roaming.
    fn default() -> Self {
        Self {
            mobile: Preset::metered(),
            wifi: Preset::high(),
            roaming: Preset::low(),
        }
    }
}

impl AutoDownloadPolicy {
    pub(crate) fn preset(&self, network: NetworkKind) -> &Preset {
        match network {
            NetworkKind::Mobile => &self.mobile,
            NetworkKind::WiFi => &self.wifi,
            NetworkKind::Roaming => &self.roaming,
        }
    }

    pub(crate) fn preset_mut(&mut self, network: NetworkKind) -> &mut Preset {
        match network {
            NetworkKind::Mobile => &mut self.mobile,
            NetworkKind::WiFi => &mut self.wifi,
            NetworkKind::Roaming => &mut self.roaming,
        }
    }

    /// Whether a file of `size` bytes may be downloaded without asking.
    pub(crate) fn allows(
        &self,
        kind: MediaKind,
        chat_kind: ChatKind,
        size: i64,
        network: NetworkKind,
    ) -> bool {
        self.preset(network).allows(kind, chat_kind, size)
    }

    /// Parses the stored JSON; anything unreadable gives the defaults.
    pub(crate) fn from_json(json: &str) -> Self {
        if json.is_empty() {
            return Self::default();
        }
        serde_json::from_str(json).unwrap_or_else(|e| {
            log::warn!("Unreadable auto-download policy, using the defaults: {e}");
            Self::default()
        })
    }

    pub(crate) fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The stored policy. Cached; [`Self::save`] refreshes the cache.
    pub(crate) fn load() -> Self {
        CACHE.with_borrow_mut(|cache| {
            cache
                .get_or_insert_with(|| {
                    Self::from_json(&utils::PaperPlaneSettings::default().string(SETTINGS_KEY))
                })
                .clone()
        })
    }

    pub(crate) fn save(&self) {
        CACHE.with_borrow_mut(|cache| *cache = Some(self.clone()));
        if let Err(e) =
            utils::PaperPlaneSettings::default().set_string(SETTINGS_KEY, &self.to_json())
        {
            log::warn!("Failed to store the auto-download policy: {e}");
        }
    }
}

thread_local! {
    static CACHE: RefCell<Option<AutoDownloadPolicy>> = const { RefCell::new(None) };
}

/// Whether a file may be downloaded without the user asking, under the stored
/// policy. Call it from the main thread (the policy cache is thread-local).
pub(crate) fn should_auto_download(
    kind: MediaKind,
    chat_kind: ChatKind,
    size: i64,
    network: NetworkKind,
) -> bool {
    AutoDownloadPolicy::load().allows(kind, chat_kind, size, network)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_per_network() {
        let policy = AutoDownloadPolicy::default();
        assert_eq!(policy.mobile, Preset::metered());
        assert_eq!(policy.wifi, Preset::high());
        assert_eq!(policy.roaming, Preset::low());
        // The Android table.
        assert_eq!(policy.wifi.video_size, 15_728_640);
        assert_eq!(policy.wifi.file_size, 3_145_728);
        assert_eq!(Preset::medium().video_size, 10_485_760);
        assert_eq!(Preset::medium().file_size, 1_048_576);
        assert_eq!(policy.roaming.masks, [1, 1, 1, 1]);
        assert_eq!(policy.wifi.masks, [13, 13, 13, 13]);
    }

    #[test]
    fn a_metered_network_is_mobile() {
        assert_eq!(NetworkKind::for_metered(true), NetworkKind::Mobile);
        assert_eq!(NetworkKind::for_metered(false), NetworkKind::WiFi);
    }

    #[test]
    fn metered_default_is_careful() {
        let policy = AutoDownloadPolicy::default();
        let metered = NetworkKind::for_metered(true);
        let unmetered = NetworkKind::for_metered(false);
        // Photos and voice notes as everywhere.
        for chat_kind in ChatKind::ALL {
            assert!(policy.allows(MediaKind::Photo, chat_kind, 300 * KIB, metered));
            assert!(policy.allows(MediaKind::VoiceNote, chat_kind, 100 * KIB, metered));
            // No documents at all.
            assert!(!policy.allows(MediaKind::File, chat_kind, 100 * KIB, metered));
            assert!(policy.allows(MediaKind::File, chat_kind, 100 * KIB, unmetered));
        }
        // GIFs and video messages: small ones, and not in channels.
        assert!(policy.allows(MediaKind::Video, ChatKind::Contact, 2 * MIB, metered));
        assert!(policy.allows(MediaKind::Video, ChatKind::Group, MIB, metered));
        assert!(!policy.allows(MediaKind::Video, ChatKind::Group, 2 * MIB + 1, metered));
        assert!(!policy.allows(MediaKind::Video, ChatKind::Channel, MIB, metered));
        // The same files are fetched on an unmetered network.
        assert!(policy.allows(MediaKind::Video, ChatKind::Group, 10 * MIB, unmetered));
        assert!(policy.allows(MediaKind::Video, ChatKind::Channel, MIB, unmetered));
        // Never more than Android's own mobile default.
        let medium = Preset::medium();
        assert!(policy.mobile.video_size <= medium.video_size);
        for (mask, medium_mask) in policy.mobile.masks.iter().zip(medium.masks) {
            assert_eq!(mask & !medium_mask, 0);
        }
    }

    #[test]
    fn photos_ignore_the_size() {
        let policy = AutoDownloadPolicy::default();
        for chat_kind in ChatKind::ALL {
            for network in [NetworkKind::Mobile, NetworkKind::WiFi, NetworkKind::Roaming] {
                assert!(policy.allows(MediaKind::Photo, chat_kind, 50 * MIB, network));
                assert!(policy.allows(MediaKind::Photo, chat_kind, 0, network));
            }
        }
    }

    #[test]
    fn videos_and_files_respect_the_limit() {
        let policy = AutoDownloadPolicy::default();
        let wifi = NetworkKind::WiFi;
        assert!(policy.allows(MediaKind::Video, ChatKind::Group, 15 * MIB, wifi));
        assert!(!policy.allows(MediaKind::Video, ChatKind::Group, 15 * MIB + 1, wifi));
        assert!(policy.allows(MediaKind::File, ChatKind::Channel, 3 * MIB, wifi));
        assert!(!policy.allows(MediaKind::File, ChatKind::Channel, 3 * MIB + 1, wifi));
        // An unknown size is never downloaded.
        assert!(!policy.allows(MediaKind::Video, ChatKind::Group, 0, wifi));

        let mobile = NetworkKind::Mobile;
        assert!(policy.allows(MediaKind::Video, ChatKind::Contact, 2 * MIB, mobile));
        assert!(!policy.allows(MediaKind::Video, ChatKind::Contact, 3 * MIB, mobile));
        assert!(!policy.allows(MediaKind::File, ChatKind::Contact, 2 * MIB, mobile));
    }

    #[test]
    fn roaming_downloads_photos_and_voice_only() {
        let policy = AutoDownloadPolicy::default();
        let roaming = NetworkKind::Roaming;
        assert!(policy.allows(MediaKind::Photo, ChatKind::Channel, 100, roaming));
        assert!(!policy.allows(MediaKind::Video, ChatKind::Channel, 100, roaming));
        assert!(!policy.allows(MediaKind::File, ChatKind::Channel, 100, roaming));
        assert!(policy.allows(MediaKind::VoiceNote, ChatKind::Channel, 100, roaming));
    }

    #[test]
    fn voice_notes_ignore_the_mask_but_not_the_size() {
        let mut policy = AutoDownloadPolicy::default();
        policy.wifi.masks = [0; 4];
        let wifi = NetworkKind::WiFi;
        assert!(policy.allows(MediaKind::VoiceNote, ChatKind::Group, 512 * KIB, wifi));
        assert!(!policy.allows(MediaKind::VoiceNote, ChatKind::Group, 512 * KIB + 1, wifi));
        assert!(!policy.allows(MediaKind::VoiceNote, ChatKind::Group, 0, wifi));
        assert!(!policy.allows(MediaKind::Photo, ChatKind::Group, 10, wifi));
    }

    #[test]
    fn a_disabled_preset_downloads_nothing() {
        let mut policy = AutoDownloadPolicy::default();
        policy.wifi.enabled = false;
        for kind in [
            MediaKind::Photo,
            MediaKind::Video,
            MediaKind::File,
            MediaKind::VoiceNote,
        ] {
            assert!(!policy.allows(kind, ChatKind::Contact, 10, NetworkKind::WiFi));
        }
        assert!(policy.allows(MediaKind::Photo, ChatKind::Contact, 10, NetworkKind::Mobile));
    }

    #[test]
    fn masks_are_per_chat_kind() {
        let mut policy = AutoDownloadPolicy::default();
        policy.wifi.set(MediaKind::Video, ChatKind::Channel, false);
        let wifi = NetworkKind::WiFi;
        assert!(!policy.allows(MediaKind::Video, ChatKind::Channel, MIB, wifi));
        assert!(policy.allows(MediaKind::Video, ChatKind::Group, MIB, wifi));
        assert!(policy.allows(MediaKind::Photo, ChatKind::Channel, MIB, wifi));
        policy.wifi.set(MediaKind::Video, ChatKind::Channel, true);
        assert!(policy.allows(MediaKind::Video, ChatKind::Channel, MIB, wifi));
    }

    #[test]
    fn json_round_trip_and_fallback() {
        let mut policy = AutoDownloadPolicy::default();
        policy.mobile.enabled = false;
        policy.roaming.set_size_limit(MediaKind::File, 7 * MIB);
        assert_eq!(AutoDownloadPolicy::from_json(&policy.to_json()), policy);
        assert_eq!(
            AutoDownloadPolicy::from_json(""),
            AutoDownloadPolicy::default()
        );
        assert_eq!(
            AutoDownloadPolicy::from_json("{broken"),
            AutoDownloadPolicy::default()
        );
    }
}

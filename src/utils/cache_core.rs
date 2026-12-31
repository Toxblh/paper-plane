//! The parts of the caches that need no toolkit: how the memory budget is
//! divided, how concurrent loads of one key are joined, and the store of
//! derived results on disk. See `docs/CACHES.md` for what uses them.

use std::collections::HashMap;
use std::fs;
use std::hash::Hash;
use std::io;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use std::time::SystemTime;

pub(crate) const MIB: usize = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Memory budget
// ---------------------------------------------------------------------------

/// The "Memory cache" setting (GSettings `memory-cache-mib`: 0, a size, -1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemorySetting {
    /// A share of the machine's memory.
    Automatic,
    /// This many bytes.
    Fixed(usize),
    /// Nothing is evicted (the system's low-memory warning still empties the
    /// pools: an application that is killed keeps nothing at all).
    Unlimited,
}

impl MemorySetting {
    pub(crate) fn from_mib(mib: i32) -> Self {
        match mib {
            0 => Self::Automatic,
            mib if mib < 0 => Self::Unlimited,
            mib => Self::Fixed(mib as usize * MIB),
        }
    }
}

/// What a pool holds; each has its own LRU so that a burst of one kind (a
/// scroll through the sticker picker) never evicts another (the avatars of
/// the chat list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    Avatars,
    Media,
    Minithumbnails,
    Emoji,
    Stickers,
    CustomEmoji,
    Lottie,
    Wallpaper,
    WallpaperSource,
    /// Full-size pictures of the media viewer.
    Viewer,
    /// Not a memory pool: the derived results on disk (only counted).
    Disk,
}

impl Kind {
    pub(crate) const ALL: [Kind; 11] = [
        Kind::Avatars,
        Kind::Media,
        Kind::Minithumbnails,
        Kind::Emoji,
        Kind::Stickers,
        Kind::CustomEmoji,
        Kind::Lottie,
        Kind::Wallpaper,
        Kind::WallpaperSource,
        Kind::Viewer,
        Kind::Disk,
    ];

    pub(crate) fn index(self) -> usize {
        self as usize
    }

    /// The names of the pool's counters in the `timers` line of the stall
    /// statistics: hits, then misses.
    pub(crate) fn counter_names(self) -> (&'static str, &'static str) {
        match self {
            Kind::Avatars => ("cache.avatars.hit", "cache.avatars.miss"),
            Kind::Media => ("cache.media.hit", "cache.media.miss"),
            Kind::Minithumbnails => ("cache.minithumbnails.hit", "cache.minithumbnails.miss"),
            Kind::Emoji => ("cache.emoji.hit", "cache.emoji.miss"),
            Kind::Stickers => ("cache.stickers.hit", "cache.stickers.miss"),
            Kind::CustomEmoji => ("cache.custom-emoji.hit", "cache.custom-emoji.miss"),
            Kind::Lottie => ("cache.lottie.hit", "cache.lottie.miss"),
            Kind::Wallpaper => ("cache.wallpaper.hit", "cache.wallpaper.miss"),
            Kind::WallpaperSource => (
                "cache.wallpaper-source.hit",
                "cache.wallpaper-source.miss",
            ),
            Kind::Viewer => ("cache.viewer.hit", "cache.viewer.miss"),
            Kind::Disk => ("cache.disk.hit", "cache.disk.miss"),
        }
    }

    /// Per mille of the whole budget, and the least the pool gets (what it
    /// had before there was a setting, so that no choice of "Automatic"
    /// caches less than the application used to).
    fn share(self, total_ram: Option<u64>) -> (usize, usize) {
        // The floors of the two large pools followed the memory before.
        let (media_floor, lottie_floor) = match total_ram {
            Some(ram) if ram < 3 * GIB => (32, 32),
            Some(ram) if ram <= 4 * GIB => (64, 32),
            Some(ram) if ram < 6 * GIB => (64, 96),
            Some(_) => (128, 96),
            None => (64, 96),
        };
        match self {
            Kind::Media => (400, media_floor * MIB),
            Kind::Lottie => (150, lottie_floor * MIB),
            Kind::Stickers => (90, 16 * MIB),
            Kind::Viewer => (80, 0),
            Kind::Avatars => (80, 16 * MIB),
            Kind::Wallpaper => (80, 40 * MIB),
            Kind::CustomEmoji => (50, 8 * MIB),
            Kind::WallpaperSource => (50, 24 * MIB),
            Kind::Minithumbnails => (20, 2 * MIB),
            // Has its own rule, see `pool_budget`.
            Kind::Emoji => (0, 8 * MIB),
            Kind::Disk => (0, 0),
        }
    }
}

/// The decoded size of the whole emoji set, rounded up: 3900 pictures of
/// 72×72 RGBA are 77 MiB.
const EMOJI_KEEP_ALL: usize = 96 * MIB;

/// The whole memory budget, `None` for unlimited.
///
/// Automatic is a twelfth of the machine's memory (about 8 %), at least
/// 192 MiB and at most 1 GiB: 310 MiB on a phone with 4 GB (3.7 GiB usable),
/// 460 MiB with 6 GB, 610 MiB with 8 GB, 1 GiB from 12 GB on; the emoji set
/// comes on top (see [`pool_budget`]). These are what the pools may hold,
/// not what they take at once: a pool grows with what was shown. Textures
/// are counted with their copy on the GPU, so this is what the process
/// really holds for them, and the low-memory warning of the system still
/// shrinks and empties the pools. A machine that does not say how much
/// memory it has is given 512 MiB.
pub(crate) fn total_budget(setting: MemorySetting, total_ram: Option<u64>) -> Option<usize> {
    match setting {
        MemorySetting::Unlimited => None,
        MemorySetting::Fixed(bytes) => Some(bytes),
        MemorySetting::Automatic => Some(match total_ram {
            Some(ram) => ((ram / 12) as usize).clamp(192 * MIB, 1024 * MIB),
            None => 512 * MIB,
        }),
    }
}

/// The budget of one pool; `usize::MAX` for unlimited.
pub(crate) fn pool_budget(kind: Kind, setting: MemorySetting, total_ram: Option<u64>) -> usize {
    let Some(total) = total_budget(setting, total_ram) else {
        return usize::MAX;
    };
    let (per_mille, floor) = kind.share(total_ram);
    match setting {
        // Emoji pictures are small, shared by everything and shown again
        // and again: once decoded they stay, all of them. The share of the
        // memory is for the other pools; the emoji set comes on top, and is
        // only as large as the emoji that were ever shown.
        MemorySetting::Automatic => match kind {
            Kind::Disk => 0,
            Kind::Emoji if total >= 256 * MIB => EMOJI_KEEP_ALL,
            Kind::Emoji => (total / 8).max(floor),
            _ => (total / 1000 * per_mille).max(floor),
        },
        // A size the user chose is kept to: the emoji are inside it, all of
        // them when it is large enough, and nothing is topped up to the
        // former sizes.
        _ => {
            let emoji = if total >= 256 * MIB {
                EMOJI_KEEP_ALL
            } else {
                total / 8
            };
            match kind {
                Kind::Disk => 0,
                Kind::Emoji => emoji,
                _ => (total - emoji) / 1000 * per_mille,
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Joining loads in flight
// ---------------------------------------------------------------------------

/// Who else waits for a load that is running: the first to ask for a key does
/// the work, everybody who asks before it ends is given the same result.
#[derive(Debug)]
pub(crate) struct Joiner<K, V> {
    pending: HashMap<K, Vec<async_channel::Sender<V>>>,
}

impl<K, V> Default for Joiner<K, V> {
    fn default() -> Self {
        Self {
            pending: HashMap::new(),
        }
    }
}

/// What [`Joiner::enter`] says to do.
#[derive(Debug)]
pub(crate) enum Entered<V> {
    /// Nobody loads this key: do it, then call [`Joiner::finish`] (or
    /// [`Joiner::abandon`]).
    Lead,
    /// Somebody does: the result arrives here. A closed channel means the
    /// load was abandoned.
    Wait(async_channel::Receiver<V>),
}

impl<K: Hash + Eq, V: Clone> Joiner<K, V> {
    pub(crate) fn enter(&mut self, key: K) -> Entered<V> {
        match self.pending.get_mut(&key) {
            Some(waiters) => {
                let (sender, receiver) = async_channel::bounded(1);
                waiters.push(sender);
                Entered::Wait(receiver)
            }
            None => {
                self.pending.insert(key, Vec::new());
                Entered::Lead
            }
        }
    }

    /// Hands `value` to everybody who joined; returns how many they were.
    pub(crate) fn finish(&mut self, key: &K, value: V) -> usize {
        let waiters = self.pending.remove(key).unwrap_or_default();
        for waiter in &waiters {
            let _ = waiter.try_send(value.clone());
        }
        waiters.len()
    }

    /// Forgets a load that will not report; those who joined see their
    /// channel close.
    pub(crate) fn abandon(&mut self, key: &K) {
        self.pending.remove(key);
    }

    #[cfg(test)]
    fn in_flight(&self) -> usize {
        self.pending.len()
    }
}

// ---------------------------------------------------------------------------
// Derived results on disk
// ---------------------------------------------------------------------------

const ENTRY_MAGIC: &[u8; 4] = b"SZDC";

/// A directory of derived results (things that cost time to make again from
/// a file that is already on the device: a rendered frame, a scaled
/// picture).
///
/// An entry is one file named after a hash of its key, with the key inside
/// so that two keys of the same hash cannot answer for each other. Entries
/// are written to a temporary file and renamed, so a reader sees a whole
/// entry or none. The format version is part of the path: after a change of
/// format the old directory is simply not looked at, and
/// [`DiskStore::remove_other_versions`] deletes it.
///
/// Everything here blocks: call it from a worker thread.
#[derive(Debug, Clone)]
pub(crate) struct DiskStore {
    root: PathBuf,
    version: u32,
}

/// What a rotation did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rotation {
    pub(crate) removed_files: u64,
    pub(crate) removed_bytes: u64,
    pub(crate) kept_bytes: u64,
}

static TEMPORARY_SERIAL: AtomicU64 = AtomicU64::new(0);

/// FNV-1a: the name of an entry must be the same in every run and every
/// build, which the standard library's hasher does not promise.
fn fnv1a(seed: u64, data: &[u8]) -> u64 {
    let mut hash = seed;
    for byte in data {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl DiskStore {
    pub(crate) fn new(root: impl Into<PathBuf>, version: u32) -> Self {
        Self {
            root: root.into(),
            version,
        }
    }

    fn version_dir(&self) -> PathBuf {
        self.root.join(format!("v{}", self.version))
    }

    fn entry_path(&self, key: &[u8]) -> PathBuf {
        let name = format!(
            "{:016x}{:016x}",
            fnv1a(0xcbf2_9ce4_8422_2325, key),
            fnv1a(0x6c62_272e_07bb_0142, key)
        );
        // 256 directories keep each of them short enough to list quickly.
        self.version_dir().join(&name[..2]).join(name)
    }

    /// The entry of `key`, if there is a whole one. Reading counts as use
    /// for the rotation: the file's modification time is set to now (access
    /// times are not kept on most phones' file systems).
    pub(crate) fn read(&self, key: &[u8]) -> Option<Vec<u8>> {
        let path = self.entry_path(key);
        let mut file = fs::File::open(&path).ok()?;
        let mut data = Vec::new();
        file.read_to_end(&mut data).ok()?;
        let payload = parse_entry(&data, key)?.to_vec();
        let _ = file.set_modified(SystemTime::now());
        Some(payload)
    }

    /// Stores `payload` under `key`, replacing what was there.
    pub(crate) fn write(&self, key: &[u8], payload: &[u8]) -> io::Result<()> {
        let path = self.entry_path(key);
        let directory = path.parent().expect("an entry is inside a directory");
        fs::create_dir_all(directory)?;
        let temporary = directory.join(format!(
            ".tmp-{}-{}",
            std::process::id(),
            TEMPORARY_SERIAL.fetch_add(1, Relaxed)
        ));
        let written = (|| {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(ENTRY_MAGIC)?;
            file.write_all(&(key.len() as u32).to_le_bytes())?;
            file.write_all(key)?;
            file.write_all(payload)?;
            file.flush()?;
            fs::rename(&temporary, &path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written
    }

    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let mut entries = Vec::new();
        let Ok(shards) = fs::read_dir(self.version_dir()) else {
            return entries;
        };
        for shard in shards.flatten() {
            let Ok(files) = fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let Ok(metadata) = file.metadata() else {
                    continue;
                };
                if metadata.is_file() {
                    let used = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    entries.push((file.path(), metadata.len(), used));
                }
            }
        }
        entries
    }

    /// The bytes all entries take.
    pub(crate) fn size(&self) -> u64 {
        self.entries().iter().map(|(_, bytes, _)| bytes).sum()
    }

    /// Removes the entries not used for `max_age`, then the least recently
    /// used ones until the rest fits `max_bytes`. `None` is no limit. Files a
    /// writer left behind (a crash between create and rename) go when they
    /// are over an hour old.
    pub(crate) fn rotate(
        &self,
        max_age: Option<Duration>,
        max_bytes: Option<u64>,
        now: SystemTime,
    ) -> Rotation {
        let mut rotation = Rotation::default();
        let mut kept = Vec::new();
        for (path, bytes, used) in self.entries() {
            let age = now.duration_since(used).unwrap_or_default();
            let is_temporary = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(".tmp-"));
            let expired = if is_temporary {
                age > Duration::from_secs(60 * 60)
            } else {
                max_age.is_some_and(|max_age| age > max_age)
            };
            if expired {
                if fs::remove_file(&path).is_ok() {
                    rotation.removed_files += 1;
                    rotation.removed_bytes += bytes;
                }
            } else {
                rotation.kept_bytes += bytes;
                kept.push((path, bytes, used));
            }
        }
        if let Some(max_bytes) = max_bytes {
            kept.sort_by_key(|(_, _, used)| *used);
            for (path, bytes, _) in kept {
                if rotation.kept_bytes <= max_bytes {
                    break;
                }
                if fs::remove_file(&path).is_ok() {
                    rotation.removed_files += 1;
                    rotation.removed_bytes += bytes;
                    rotation.kept_bytes -= bytes;
                }
            }
        }
        rotation
    }

    /// Deletes the directories of other format versions.
    pub(crate) fn remove_other_versions(&self) {
        let Ok(children) = fs::read_dir(&self.root) else {
            return;
        };
        let current = self.version_dir();
        for child in children.flatten() {
            let path = child.path();
            if path != current && is_version_dir(&path) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }

    /// Deletes every entry of every version. Only directories this store
    /// made are touched, whatever else is under the root.
    pub(crate) fn clear(&self) {
        let Ok(children) = fs::read_dir(&self.root) else {
            return;
        };
        for child in children.flatten() {
            let path = child.path();
            if is_version_dir(&path) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

fn is_version_dir(path: &Path) -> bool {
    path.is_dir()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_prefix('v'))
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// The payload of an entry file, if the file is whole and is `key`'s.
fn parse_entry<'a>(data: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let rest = data.strip_prefix(ENTRY_MAGIC)?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let length = u32::from_le_bytes(*length) as usize;
    if rest.len() < length {
        return None;
    }
    let (stored_key, payload) = rest.split_at(length);
    (stored_key == key).then_some(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE_4GB: Option<u64> = Some(3_900_000_000);
    const PHONE_6GB: Option<u64> = Some(5_800_000_000);
    const PHONE_8GB: Option<u64> = Some(7_700_000_000);
    const DESKTOP: Option<u64> = Some(32 * GIB);

    fn temporary_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "strizh-cache-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_setting_is_read_from_its_number() {
        assert_eq!(MemorySetting::from_mib(0), MemorySetting::Automatic);
        assert_eq!(MemorySetting::from_mib(-1), MemorySetting::Unlimited);
        assert_eq!(MemorySetting::from_mib(256), MemorySetting::Fixed(256 * MIB));
    }

    #[test]
    fn automatic_is_a_share_of_the_memory_within_bounds() {
        let automatic = |ram| total_budget(MemorySetting::Automatic, ram).unwrap() / MIB;
        assert_eq!(automatic(Some(2 * GIB)), 192);
        assert_eq!(automatic(PHONE_4GB), 309);
        assert_eq!(automatic(PHONE_6GB), 460);
        assert_eq!(automatic(PHONE_8GB), 611);
        assert_eq!(automatic(DESKTOP), 1024);
        assert_eq!(automatic(None), 512);
        assert_eq!(total_budget(MemorySetting::Unlimited, PHONE_4GB), None);
        assert_eq!(
            total_budget(MemorySetting::Fixed(128 * MIB), DESKTOP),
            Some(128 * MIB)
        );
    }

    #[test]
    fn automatic_never_gives_a_pool_less_than_it_had() {
        // What each pool was before there was a setting.
        let former = |kind, ram: Option<u64>| -> usize {
            let ram = ram.unwrap();
            MIB * match kind {
                Kind::Avatars => 16,
                Kind::Media if ram < 3 * GIB => 32,
                Kind::Media if ram < 6 * GIB => 64,
                Kind::Media => 128,
                Kind::Minithumbnails => 2,
                Kind::Emoji => 8,
                Kind::Lottie if ram <= 4 * GIB => 32,
                Kind::Lottie => 96,
                Kind::Wallpaper => 40,
                _ => 0,
            }
        };
        for ram in [Some(2 * GIB), PHONE_4GB, PHONE_6GB, PHONE_8GB, DESKTOP] {
            for kind in Kind::ALL {
                let budget = pool_budget(kind, MemorySetting::Automatic, ram);
                assert!(
                    budget >= former(kind, ram),
                    "{kind:?} with {ram:?}: {budget}"
                );
            }
        }
    }

    #[test]
    fn the_pools_fit_the_budget_the_user_chose() {
        for total in [128, 256, 512, 1024] {
            let setting = MemorySetting::Fixed(total * MIB);
            let sum: usize = Kind::ALL
                .iter()
                .map(|kind| pool_budget(*kind, setting, PHONE_4GB))
                .sum();
            assert!(sum <= total * MIB, "{total}: {sum}");
        }
    }

    #[test]
    fn unlimited_evicts_nothing() {
        for kind in Kind::ALL {
            if kind != Kind::Disk {
                assert_eq!(
                    pool_budget(kind, MemorySetting::Unlimited, PHONE_4GB),
                    usize::MAX
                );
            }
        }
    }

    #[test]
    fn every_emoji_picture_is_kept_unless_the_budget_is_small() {
        let emoji = |setting, ram| pool_budget(Kind::Emoji, setting, ram);
        assert_eq!(emoji(MemorySetting::Automatic, PHONE_4GB), EMOJI_KEEP_ALL);
        assert_eq!(emoji(MemorySetting::Automatic, Some(2 * GIB)), 24 * MIB);
        assert_eq!(emoji(MemorySetting::Fixed(128 * MIB), DESKTOP), 16 * MIB);
        assert_eq!(emoji(MemorySetting::Fixed(512 * MIB), DESKTOP), EMOJI_KEEP_ALL);
        assert!(EMOJI_KEEP_ALL >= 3900 * 72 * 72 * 4);
    }

    #[test]
    fn counter_names_are_distinct() {
        let mut names: Vec<&str> = Kind::ALL
            .iter()
            .flat_map(|kind| {
                let (hit, miss) = kind.counter_names();
                [hit, miss]
            })
            .collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count);
        for (index, kind) in Kind::ALL.iter().enumerate() {
            assert_eq!(kind.index(), index);
        }
    }

    #[test]
    fn loads_of_one_key_are_joined() {
        let mut joiner = Joiner::<u32, &str>::default();
        assert!(matches!(joiner.enter(1), Entered::Lead));
        let Entered::Wait(second) = joiner.enter(1) else {
            panic!("the second request must wait for the first");
        };
        let Entered::Wait(third) = joiner.enter(1) else {
            panic!("the third request must wait for the first");
        };
        // Another key is its own load.
        assert!(matches!(joiner.enter(2), Entered::Lead));
        assert_eq!(joiner.in_flight(), 2);

        assert_eq!(joiner.finish(&1, "texture"), 2);
        assert_eq!(second.try_recv(), Ok("texture"));
        assert_eq!(third.try_recv(), Ok("texture"));
        // Done: the next request loads again (the cache answers before that).
        assert!(matches!(joiner.enter(1), Entered::Lead));
    }

    #[test]
    fn an_abandoned_load_releases_those_who_joined() {
        let mut joiner = Joiner::<u32, u8>::default();
        assert!(matches!(joiner.enter(7), Entered::Lead));
        let Entered::Wait(waiter) = joiner.enter(7) else {
            panic!("must wait");
        };
        joiner.abandon(&7);
        assert!(waiter.try_recv().is_err());
        assert!(waiter.is_closed());
        assert_eq!(joiner.in_flight(), 0);
    }

    #[test]
    fn an_entry_is_read_back_and_only_by_its_key() {
        let dir = temporary_dir("roundtrip");
        let store = DiskStore::new(&dir, 1);
        assert_eq!(store.read(b"frame:1"), None);
        store.write(b"frame:1", b"pixels").unwrap();
        assert_eq!(store.read(b"frame:1").as_deref(), Some(&b"pixels"[..]));
        assert_eq!(store.read(b"frame:2"), None);
        store.write(b"frame:1", b"other").unwrap();
        assert_eq!(store.read(b"frame:1").as_deref(), Some(&b"other"[..]));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writing_leaves_no_temporary_file_and_a_cut_entry_is_not_read() {
        let dir = temporary_dir("atomic");
        let store = DiskStore::new(&dir, 1);
        store.write(b"key", b"payload").unwrap();
        let path = store.entry_path(b"key");
        let siblings: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(siblings, vec![path.file_name().unwrap().to_owned()]);

        // What a crash in the middle of a plain write would have left.
        fs::write(&path, &ENTRY_MAGIC[..]).unwrap();
        assert_eq!(store.read(b"key"), None);
        fs::write(&path, b"SZDC\x09\x00\x00\x00ke").unwrap();
        assert_eq!(store.read(b"key"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_entry_of_another_key_with_the_same_name_is_not_returned() {
        let dir = temporary_dir("collision");
        let store = DiskStore::new(&dir, 1);
        store.write(b"mine", b"mine").unwrap();
        // Forge a collision: another key's entry under this key's name.
        let mut forged = Vec::new();
        forged.extend_from_slice(ENTRY_MAGIC);
        forged.extend_from_slice(&6u32.to_le_bytes());
        forged.extend_from_slice(b"theirs");
        forged.extend_from_slice(b"theirs");
        fs::write(store.entry_path(b"mine"), forged).unwrap();
        assert_eq!(store.read(b"mine"), None);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn another_format_version_does_not_see_the_entries() {
        let dir = temporary_dir("version");
        let old = DiskStore::new(&dir, 1);
        old.write(b"key", b"old format").unwrap();
        let new = DiskStore::new(&dir, 2);
        assert_eq!(new.read(b"key"), None);
        new.write(b"key", b"new format").unwrap();
        // Something that is not ours under the same root stays.
        fs::write(dir.join("notes.txt"), b"keep").unwrap();

        new.remove_other_versions();
        assert_eq!(old.read(b"key"), None);
        assert!(!dir.join("v1").exists());
        assert_eq!(new.read(b"key").as_deref(), Some(&b"new format"[..]));
        assert!(dir.join("notes.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    fn set_used(store: &DiskStore, key: &[u8], when: SystemTime) {
        fs::File::options()
            .write(true)
            .open(store.entry_path(key))
            .unwrap()
            .set_modified(when)
            .unwrap();
    }

    #[test]
    fn rotation_removes_what_was_not_used_for_too_long() {
        let dir = temporary_dir("age");
        let store = DiskStore::new(&dir, 1);
        let now = SystemTime::now();
        let day = Duration::from_secs(24 * 60 * 60);
        store.write(b"old", b"0123456789").unwrap();
        store.write(b"recent", b"0123456789").unwrap();
        set_used(&store, b"old", now - 8 * day);
        set_used(&store, b"recent", now - 2 * day);

        let rotation = store.rotate(Some(7 * day), None, now);
        assert_eq!(rotation.removed_files, 1);
        assert_eq!(store.read(b"old"), None);
        assert!(store.read(b"recent").is_some());

        // Without a period nothing goes, however old.
        set_used(&store, b"recent", now - 1000 * day);
        assert_eq!(store.rotate(None, None, now).removed_files, 0);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rotation_removes_the_least_recently_used_down_to_the_size() {
        let dir = temporary_dir("size");
        let store = DiskStore::new(&dir, 1);
        let now = SystemTime::now();
        let hour = Duration::from_secs(60 * 60);
        for (key, age) in [(b"a", 5), (b"b", 4), (b"c", 3), (b"d", 2)] {
            store.write(key, &[0u8; 100]).unwrap();
            set_used(&store, key, now - age * hour);
        }
        let entry = store.size() / 4;

        // Reading is use: the oldest becomes the newest.
        assert!(store.read(b"a").is_some());

        let rotation = store.rotate(None, Some(2 * entry), SystemTime::now());
        assert_eq!(rotation.removed_files, 2);
        assert_eq!(rotation.kept_bytes, 2 * entry);
        assert_eq!(store.size(), 2 * entry);
        assert!(store.read(b"b").is_none());
        assert!(store.read(b"c").is_none());
        assert!(store.read(b"d").is_some());
        assert!(store.read(b"a").is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rotation_sweeps_abandoned_temporary_files() {
        let dir = temporary_dir("temporary");
        let store = DiskStore::new(&dir, 1);
        store.write(b"key", b"payload").unwrap();
        let shard = store.entry_path(b"key").parent().unwrap().to_owned();
        let fresh = shard.join(".tmp-1-1");
        let stale = shard.join(".tmp-1-2");
        fs::write(&fresh, b"being written").unwrap();
        fs::write(&stale, b"left behind").unwrap();
        let now = SystemTime::now();
        fs::File::options()
            .write(true)
            .open(&stale)
            .unwrap()
            .set_modified(now - Duration::from_secs(2 * 60 * 60))
            .unwrap();

        store.rotate(None, None, now);
        assert!(fresh.exists());
        assert!(!stale.exists());
        assert!(store.read(b"key").is_some());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clearing_removes_the_entries_and_nothing_else() {
        let dir = temporary_dir("clear");
        let store = DiskStore::new(&dir, 3);
        store.write(b"key", b"payload").unwrap();
        fs::write(dir.join("notes.txt"), b"keep").unwrap();
        store.clear();
        assert_eq!(store.read(b"key"), None);
        assert_eq!(store.size(), 0);
        assert!(dir.join("notes.txt").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}

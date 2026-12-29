use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::time::Duration;

use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::utils;

/// How long a file nobody wants any more stays queued before its download is
/// cancelled: a row that scrolls out and right back in (or is merely rebound)
/// keeps its place in TDLib's queue.
const CANCEL_GRACE: Duration = Duration::from_millis(300);

/// Counts who wants each file. Pure bookkeeping, keyed by whatever identifies
/// a file (`(client id, file id)` here: file ids are per TDLib client).
#[derive(Debug)]
struct DemandTable<K> {
    holders: HashMap<K, u32>,
}

impl<K: Hash + Eq> DemandTable<K> {
    fn new() -> Self {
        Self {
            holders: HashMap::new(),
        }
    }

    fn acquire(&mut self, key: K) {
        *self.holders.entry(key).or_insert(0) += 1;
    }

    /// Returns `true` when this was the last holder: the file is now unwanted.
    fn release(&mut self, key: &K) -> bool {
        match self.holders.get_mut(key) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            Some(_) => {
                self.holders.remove(key);
                true
            }
            // Releasing what was never held must not cancel anything.
            None => false,
        }
    }

    fn is_held(&self, key: &K) -> bool {
        self.holders.contains_key(key)
    }
}

thread_local! {
    static DEMAND: RefCell<DemandTable<(i32, i32)>> = RefCell::new(DemandTable::new());
}

impl super::ClientStateSession {
    /// Priority of work nobody is looking at yet (TDLib: 1–32, higher first).
    #[allow(dead_code)]
    pub(crate) const PRIORITY_PREFETCH: i32 = 1;
    /// Priority of requests that do not say (stickers, documents, players).
    pub(crate) const PRIORITY_DEFAULT: i32 = 5;
    /// Priority of the media of a row that is on screen.
    pub(crate) const PRIORITY_VISIBLE: i32 = 16;
    /// Priority of small pictures a visible row cannot do without: avatars
    /// and thumbnails. They are a few KiB each and unblock the most pixels.
    pub(crate) const PRIORITY_THUMBNAIL: i32 = 24;

    /// Downloads a file of the specified id. This will only return when the file
    /// downloading has completed or has failed.
    ///
    /// The file counts as wanted for as long as the returned future is alive,
    /// so a row that lets go of the same file (see [`Self::hold_download`])
    /// never cancels this request.
    pub(crate) async fn download_file(
        &self,
        file_id: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        let _hold = self.hold_download(file_id);
        self.download_held_file(file_id, Self::PRIORITY_DEFAULT)
            .await
    }

    /// Declares that something on screen wants `file_id`; the file stays
    /// wanted until the returned guard is dropped. A row takes a guard when it
    /// is mapped and drops it on `unmap` or when it is bound to something
    /// else. Once the last guard of a file is gone its download is cancelled
    /// — only if TDLib has not started it yet (`only_if_pending`), so no
    /// received byte is thrown away — and the queue is left to what is
    /// visible now.
    pub(crate) fn hold_download(&self, file_id: i32) -> utils::Defer {
        let client_id = self.client_().id();
        DEMAND.with(|demand| demand.borrow_mut().acquire((client_id, file_id)));

        let session = self.downgrade();
        utils::Defer::new(move || {
            let unwanted = DEMAND
                .try_with(|demand| demand.borrow_mut().release(&(client_id, file_id)))
                .unwrap_or_default();
            if unwanted {
                glib::timeout_add_local_once(CANCEL_GRACE, move || {
                    if let Some(session) = session.upgrade() {
                        session.cancel_unwanted_download(client_id, file_id);
                    }
                });
            }
        })
    }

    /// The deferred half of dropping the last guard of a file.
    fn cancel_unwanted_download(&self, client_id: i32, file_id: i32) {
        // Wanted again within the grace period, or followed by a progress
        // subscriber (document rows, the media viewer, the video player).
        if DEMAND.with(|demand| demand.borrow().is_held(&(client_id, file_id)))
            || self.imp().downloading_files.borrow().contains_key(&file_id)
        {
            return;
        }
        utils::spawn(async move {
            // An error here means there was nothing to cancel.
            let _ = tdlib::functions::cancel_download_file(file_id, true, client_id).await;
        });
    }

    /// Downloads a file for a caller that holds it through
    /// [`Self::hold_download`] and drops that guard when it stops caring.
    /// Returns when the download has completed, failed, or was cancelled
    /// because nobody held the file any more: check
    /// `local.is_downloading_completed` on success, and expect an error for a
    /// cancelled request.
    pub(crate) async fn download_held_file(
        &self,
        file_id: i32,
        priority: i32,
    ) -> Result<tdlib::types::File, tdlib::types::Error> {
        let client_id = self.client_().id();
        let result =
            tdlib::functions::download_file(file_id, priority.clamp(1, 32), 0, 0, true, client_id)
                .await;

        result.map(|data| {
            let tdlib::enums::File::File(file) = data;
            file
        })
    }

    /// The session-wide audio player (music and voice notes), created on
    /// first use. See [`model::AudioPlayer`].
    pub(crate) fn audio_player(&self) -> model::AudioPlayer {
        self.imp()
            .audio_player
            .get_or_init(|| model::AudioPlayer::new(self))
            .clone()
    }

    /// The download list (`GListModel` of [`model::Download`]) for a downloads
    /// page. The first call seeds it from `searchFileDownloads`; afterwards
    /// it follows TDLib's download updates. See [`model::DownloadList`].
    pub(crate) fn downloads(&self) -> model::DownloadList {
        let list = self.download_list();
        list.ensure_loaded();
        list
    }

    /// The download list without triggering its initial load; the update
    /// handlers use this so that updates alone never start a search.
    fn download_list(&self) -> model::DownloadList {
        self.imp()
            .downloads
            .get_or_init(|| model::DownloadList::new(self))
            .clone()
    }

    /// `updateFileDownloads`: aggregate progress of the active downloads.
    pub(super) fn handle_file_downloads_update(&self, update: tdlib::types::UpdateFileDownloads) {
        self.download_list().handle_totals(update);
    }

    /// `updateFileAddedToDownloads`.
    pub(super) fn handle_file_added_to_downloads(
        &self,
        update: tdlib::types::UpdateFileAddedToDownloads,
    ) {
        self.download_list().handle_added(update);
    }

    /// `updateFileDownload`.
    pub(super) fn handle_file_download_update(&self, update: tdlib::types::UpdateFileDownload) {
        self.download_list().handle_changed(update);
    }

    /// `updateFileRemovedFromDownloads`.
    pub(super) fn handle_file_removed_from_downloads(
        &self,
        update: tdlib::types::UpdateFileRemovedFromDownloads,
    ) {
        self.download_list().handle_removed(update);
    }

    /// Downloads a file of the specified id and calls a closure every time there's an update
    /// about the progress or when the download has completed.
    pub(crate) fn download_file_with_updates<F: Fn(tdlib::types::File) + 'static>(
        &self,
        file_id: i32,
        f: F,
    ) {
        self.download_file_with_priority_updates(file_id, Self::PRIORITY_DEFAULT, f);
    }

    /// Like [`Self::download_file_with_updates`], with an explicit TDLib
    /// priority (1–32; higher downloads first). The request is non-blocking
    /// (`synchronous: false`, whole file from offset 0); `f` receives every
    /// `updateFile` of the file until the download stops (completed,
    /// cancelled or failed). The priority of the first request for a file
    /// wins while that download is in flight; later callers only subscribe.
    pub(crate) fn download_file_with_priority_updates<F: Fn(tdlib::types::File) + 'static>(
        &self,
        file_id: i32,
        priority: i32,
        f: F,
    ) {
        let (sender, receiver) = async_channel::unbounded::<tdlib::types::File>();

        glib::spawn_future_local(async move {
            while let Ok(file) = receiver.recv().await {
                let is_terminal = !file.local.is_downloading_active;
                f(file);

                if is_terminal {
                    break;
                }
            }
        });

        let should_request = {
            let mut downloading_files = self.imp().downloading_files.borrow_mut();
            match downloading_files.entry(file_id) {
                Entry::Occupied(mut entry) => {
                    entry.get_mut().push(sender);
                    false
                }
                Entry::Vacant(entry) => {
                    entry.insert(vec![sender]);
                    true
                }
            }
        };

        if should_request {
            let client_id = self.client_().id();
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    let result = tdlib::functions::download_file(
                        file_id,
                        priority.clamp(1, 32),
                        0,
                        0,
                        false,
                        client_id,
                    )
                    .await;
                    match result {
                        Ok(tdlib::enums::File::File(file)) => {
                            obj.handle_file_update(file);
                        }
                        Err(e) => {
                            obj.imp().downloading_files.borrow_mut().remove(&file_id);
                            log::warn!("Error downloading a file: {e:?}");
                        }
                    }
                }
            ));
        }
    }

    pub(crate) fn cancel_download_file(&self, file_id: i32) {
        let client_id = self.client_().id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::cancel_download_file(file_id, false, client_id).await
            {
                log::warn!("Error canceling a file: {e:?}");
            }
        });
    }

    pub(super) fn handle_file_update(&self, file: tdlib::types::File) {
        // Byte progress of a file in the download list.
        if let Some(downloads) = self.imp().downloads.get() {
            downloads.handle_file(&file);
        }

        let Some(mut senders) = self.imp().downloading_files.borrow_mut().remove(&file.id) else {
            return;
        };

        senders.retain(|sender| sender.try_send(file.clone()).is_ok());

        if file.local.is_downloading_active && !senders.is_empty() {
            self.imp()
                .downloading_files
                .borrow_mut()
                .insert(file.id, senders);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DemandTable;

    #[test]
    fn a_file_is_unwanted_only_after_its_last_holder() {
        let mut table = DemandTable::new();
        table.acquire(7);
        table.acquire(7);
        assert!(table.is_held(&7));
        // The sidebar row lets go, the message row still shows it.
        assert!(!table.release(&7));
        assert!(table.is_held(&7));
        assert!(table.release(&7));
        assert!(!table.is_held(&7));
    }

    #[test]
    fn files_are_counted_separately() {
        let mut table = DemandTable::new();
        table.acquire((1, 7));
        table.acquire((2, 7));
        assert!(table.release(&(1, 7)));
        assert!(table.is_held(&(2, 7)));
        assert!(!table.is_held(&(1, 7)));
    }

    #[test]
    fn releasing_an_unheld_file_cancels_nothing() {
        let mut table = DemandTable::<i32>::new();
        assert!(!table.release(&7));
        table.acquire(7);
        assert!(table.release(&7));
        assert!(!table.release(&7));
    }

    #[test]
    fn a_file_wanted_again_within_the_grace_period_is_kept() {
        let mut table = DemandTable::new();
        table.acquire(7);
        // The row scrolls out: the cancel is scheduled...
        assert!(table.release(&7));
        // ...and back in before it fires: the deferred check sees a holder.
        table.acquire(7);
        assert!(table.is_held(&7));
    }
}

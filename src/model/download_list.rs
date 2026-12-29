//! The session's file-download list (TDLib's "Downloads"): a `GListModel` of
//! [`Download`] items, newest first, kept current from
//! `updateFileAddedToDownloads` / `updateFileDownload` /
//! `updateFileRemovedFromDownloads` / `updateFileDownloads` and from the
//! per-file `updateFile` progress.
//!
//! Obtain it with [`model::ClientStateSession::downloads`]; the first call
//! seeds the list with `searchFileDownloads`. Only files added with
//! `addFileToDownloads` ([`DownloadList::add`]) appear here — plain
//! `downloadFile` requests (thumbnails, inline media) do not.
//!
//! The model is self-contained: a downloads page can bind a list view to it
//! (filter on `is-completed` for the "Downloading" / "Recently downloaded"
//! sections) and call [`DownloadList::toggle_paused`], [`DownloadList::remove`]
//! and [`DownloadList::remove_all`]; it does not need `searchFileDownloads`
//! itself unless it wants a text search.

use std::cell::Cell;
use std::cell::RefCell;

use glib::Properties;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::utils;

/// Page size of the initial `searchFileDownloads` sweep.
const PAGE_SIZE: i32 = 100;

mod download_imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::Download)]
    pub(crate) struct Download {
        #[property(get, set, construct_only)]
        pub(super) file_id: Cell<i32>,
        /// The message the file belongs to; `None` when its chat is not known
        /// to the session.
        #[property(get, set, construct_only, nullable)]
        pub(super) message: RefCell<Option<model::Message>>,
        /// A name to show: the document/audio file name, or a generic one.
        #[property(get, set, construct_only)]
        pub(super) file_name: RefCell<String>,
        /// Unix time the file was added to the downloads.
        #[property(get, set, construct_only)]
        pub(super) add_date: Cell<i32>,
        /// Unix time the download completed; 0 while it has not.
        #[property(get)]
        pub(super) complete_date: Cell<i32>,
        #[property(get)]
        pub(super) is_paused: Cell<bool>,
        #[property(get)]
        pub(super) is_completed: Cell<bool>,
        /// Expected size in bytes (0 when unknown).
        #[property(get)]
        pub(super) size: Cell<i64>,
        #[property(get)]
        pub(super) downloaded_size: Cell<i64>,
        /// `downloaded_size / size` in `0.0..=1.0`.
        #[property(get)]
        pub(super) progress: Cell<f64>,
        /// The local path once the file is complete, else empty.
        #[property(get)]
        pub(super) local_path: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Download {
        const NAME: &'static str = "Download";
        type Type = super::Download;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Download {}
}

glib::wrapper! {
    /// One entry of the downloads list.
    pub(crate) struct Download(ObjectSubclass<download_imp::Download>);
}

impl Download {
    fn new(session: &model::ClientStateSession, download: tdlib::types::FileDownload) -> Self {
        let file = download_file(&download.message.content);
        let file_name = download_name(&download.message.content, download.file_id);
        // The chat is known for every message TDLib hands out; stay defensive
        // because the list is also seeded outside the update stream.
        let message = session
            .try_chat(download.message.chat_id)
            .map(|chat| chat.upsert_message(download.message));

        let obj: Self = glib::Object::builder()
            .property("file-id", download.file_id)
            .property("message", message)
            .property("file-name", file_name)
            .property("add-date", download.add_date)
            .build();
        obj.set_state(download.complete_date, download.is_paused);
        if let Some(file) = file.filter(|file| file.id == download.file_id) {
            obj.update_file(&file);
        }
        obj
    }

    fn set_state(&self, complete_date: i32, is_paused: bool) {
        let imp = self.imp();
        if imp.complete_date.replace(complete_date) != complete_date {
            self.notify_complete_date();
        }
        if imp.is_paused.replace(is_paused) != is_paused {
            self.notify_is_paused();
        }
        let is_completed = complete_date != 0;
        if imp.is_completed.replace(is_completed) != is_completed {
            self.notify_is_completed();
        }
        if is_completed && imp.size.get() > 0 {
            self.set_progress(imp.size.get(), imp.size.get());
        }
    }

    fn update_file(&self, file: &tdlib::types::File) {
        let size = if file.size > 0 {
            file.size
        } else {
            file.expected_size
        };
        self.set_progress(size, file.local.downloaded_size);

        let path = if file.local.is_downloading_completed {
            file.local.path.clone()
        } else {
            String::new()
        };
        if *self.imp().local_path.borrow() != path {
            self.imp().local_path.replace(path);
            self.notify_local_path();
        }
    }

    fn set_progress(&self, size: i64, downloaded_size: i64) {
        let imp = self.imp();
        if imp.size.replace(size) != size {
            self.notify_size();
        }
        if imp.downloaded_size.replace(downloaded_size) != downloaded_size {
            self.notify_downloaded_size();
        }
        let progress = download_progress(downloaded_size, size);
        if (imp.progress.replace(progress) - progress).abs() > f64::EPSILON {
            self.notify_progress();
        }
    }
}

/// `downloaded / size` clamped to `0.0..=1.0`; 0 while the size is unknown.
pub(crate) fn download_progress(downloaded_size: i64, size: i64) -> f64 {
    if size <= 0 {
        return 0.0;
    }
    (downloaded_size as f64 / size as f64).clamp(0.0, 1.0)
}

/// Where a download with `add_date` goes in a list sorted newest first
/// (`dates` are the add dates of the current items): before the first item
/// that is not newer, so equal dates keep their arrival order reversed, the
/// way TDLib lists them.
pub(crate) fn insert_position(dates: &[i32], add_date: i32) -> usize {
    dates
        .iter()
        .position(|date| *date <= add_date)
        .unwrap_or(dates.len())
}

fn download_file(content: &tdlib::enums::MessageContent) -> Option<tdlib::types::File> {
    use tdlib::enums::MessageContent::*;
    Some(match content {
        MessagePhoto(data) => data.photo.sizes.last()?.photo.clone(),
        MessageVideo(data) => data.video.video.clone(),
        MessageAnimation(data) => data.animation.animation.clone(),
        MessageDocument(data) => data.document.document.clone(),
        MessageAudio(data) => data.audio.audio.clone(),
        MessageVoiceNote(data) => data.voice_note.voice.clone(),
        MessageVideoNote(data) => data.video_note.video.clone(),
        _ => return None,
    })
}

fn download_name(content: &tdlib::enums::MessageContent, file_id: i32) -> String {
    use tdlib::enums::MessageContent::*;
    let name = match content {
        MessageVideo(data) => data.video.file_name.clone(),
        MessageAnimation(data) => data.animation.file_name.clone(),
        MessageDocument(data) => data.document.file_name.clone(),
        MessageAudio(data) => {
            if data.audio.file_name.is_empty() {
                data.audio.title.clone()
            } else {
                data.audio.file_name.clone()
            }
        }
        _ => String::new(),
    };
    if name.is_empty() {
        format!("file_{file_id}")
    } else {
        name
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::DownloadList)]
    pub(crate) struct DownloadList {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) list: RefCell<Vec<super::Download>>,
        /// Whether the initial `searchFileDownloads` sweep was started.
        pub(super) load_started: Cell<bool>,
        /// The initial sweep finished (successfully or not).
        #[property(get)]
        pub(super) is_loaded: Cell<bool>,

        // `downloadedFileCounts`, from every list update.
        /// Downloads in progress, paused ones included.
        #[property(get)]
        pub(super) active_count: Cell<i32>,
        #[property(get)]
        pub(super) paused_count: Cell<i32>,
        #[property(get)]
        pub(super) completed_count: Cell<i32>,

        // `updateFileDownloads`: the aggregate state of the active downloads.
        /// Total size in bytes of the files being downloaded.
        #[property(get)]
        pub(super) total_size: Cell<i64>,
        /// Number of files being downloaded.
        #[property(get)]
        pub(super) total_count: Cell<i32>,
        /// Bytes already downloaded of `total-size`.
        #[property(get)]
        pub(super) downloaded_size: Cell<i64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DownloadList {
        const NAME: &'static str = "DownloadList";
        type Type = super::DownloadList;
        type Interfaces = (gio::ListModel,);
    }

    #[glib::derived_properties]
    impl ObjectImpl for DownloadList {}

    impl ListModelImpl for DownloadList {
        fn item_type(&self) -> glib::Type {
            super::Download::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|download| download.clone().upcast())
        }
    }
}

glib::wrapper! {
    /// See the module documentation.
    pub(crate) struct DownloadList(ObjectSubclass<imp::DownloadList>)
        @implements gio::ListModel;
}

// The list is consumed by the downloads page (built by the settings work);
// until that lands only the update handlers below are referenced.
#[allow(dead_code)]
impl DownloadList {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    /// Seeds the list with every download TDLib knows (`searchFileDownloads`,
    /// all pages). Runs once; later calls return immediately.
    pub(crate) fn ensure_loaded(&self) {
        let imp = self.imp();
        if imp.load_started.replace(true) {
            return;
        }
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let mut offset = String::new();
                loop {
                    let found = match tdlib::functions::search_file_downloads(
                        String::new(),
                        false,
                        false,
                        offset,
                        PAGE_SIZE,
                        client_id,
                    )
                    .await
                    {
                        Ok(tdlib::enums::FoundFileDownloads::FoundFileDownloads(found)) => found,
                        Err(e) => {
                            log::warn!("Failed to load the downloads: {}", e.message);
                            break;
                        }
                    };
                    session
                        .ensure_sender_chats(found.files.iter().map(|file| &file.message))
                        .await;
                    obj.set_counts(&found.total_counts);
                    for download in found.files {
                        obj.upsert(download);
                    }
                    if found.next_offset.is_empty() {
                        break;
                    }
                    offset = found.next_offset;
                }
                obj.imp().is_loaded.set(true);
                obj.notify_is_loaded();
            }
        ));
    }

    /// The item of a file, if it is in the list.
    pub(crate) fn get(&self, file_id: i32) -> Option<Download> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|download| download.file_id() == file_id)
            .cloned()
    }

    /// `addFileToDownloads`: starts downloading a message's file through the
    /// download list (so it survives restarts and shows up here). `priority`
    /// is 1–32.
    pub(crate) fn add(&self, file_id: i32, chat_id: i64, message_id: i64, priority: i32) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::add_file_to_downloads(
                file_id, chat_id, message_id, priority, client_id,
            )
            .await
            {
                log::warn!("Failed to add a file to the downloads: {}", e.message);
            }
        });
    }

    /// `toggleDownloadIsPaused` for one file.
    pub(crate) fn toggle_paused(&self, file_id: i32, is_paused: bool) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::toggle_download_is_paused(file_id, is_paused, client_id).await
            {
                log::warn!("Failed to pause/resume a download: {}", e.message);
            }
        });
    }

    /// `toggleAllDownloadsArePaused`.
    pub(crate) fn toggle_all_paused(&self, are_paused: bool) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::toggle_all_downloads_are_paused(are_paused, client_id).await
            {
                log::warn!("Failed to pause/resume the downloads: {}", e.message);
            }
        });
    }

    /// `removeFileFromDownloads`; the item leaves the list when TDLib
    /// confirms with `updateFileRemovedFromDownloads`.
    pub(crate) fn remove(&self, file_id: i32, delete_from_cache: bool) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::remove_file_from_downloads(file_id, delete_from_cache, client_id)
                    .await
            {
                log::warn!("Failed to remove a download: {}", e.message);
            }
        });
    }

    /// `removeAllFilesFromDownloads`.
    pub(crate) fn remove_all(
        &self,
        only_active: bool,
        only_completed: bool,
        delete_from_cache: bool,
    ) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::remove_all_files_from_downloads(
                only_active,
                only_completed,
                delete_from_cache,
                client_id,
            )
            .await
            {
                log::warn!("Failed to clear the downloads: {}", e.message);
            }
        });
    }

    fn client_id(&self) -> Option<i32> {
        self.imp()
            .session
            .upgrade()
            .map(|session| session.client_().id())
    }

    // --- update handlers (called by `ClientStateSession`) -------------------

    /// `updateFileDownloads`.
    pub(crate) fn handle_totals(&self, update: tdlib::types::UpdateFileDownloads) {
        let imp = self.imp();
        if imp.total_size.replace(update.total_size) != update.total_size {
            self.notify_total_size();
        }
        if imp.total_count.replace(update.total_count) != update.total_count {
            self.notify_total_count();
        }
        if imp.downloaded_size.replace(update.downloaded_size) != update.downloaded_size {
            self.notify_downloaded_size();
        }
    }

    /// `updateFileAddedToDownloads`.
    pub(crate) fn handle_added(&self, update: tdlib::types::UpdateFileAddedToDownloads) {
        self.set_counts(&update.counts);
        self.upsert(update.file_download);
    }

    /// `updateFileDownload`: completion or pause state of one file changed.
    pub(crate) fn handle_changed(&self, update: tdlib::types::UpdateFileDownload) {
        self.set_counts(&update.counts);
        if let Some(download) = self.get(update.file_id) {
            download.set_state(update.complete_date, update.is_paused);
        }
    }

    /// `updateFileRemovedFromDownloads`.
    pub(crate) fn handle_removed(&self, update: tdlib::types::UpdateFileRemovedFromDownloads) {
        self.set_counts(&update.counts);
        let position = self
            .imp()
            .list
            .borrow()
            .iter()
            .position(|download| download.file_id() == update.file_id);
        if let Some(position) = position {
            self.imp().list.borrow_mut().remove(position);
            self.items_changed(position as u32, 1, 0);
        }
    }

    /// `updateFile`: byte progress of a file that may be in the list.
    pub(crate) fn handle_file(&self, file: &tdlib::types::File) {
        if self.imp().list.borrow().is_empty() {
            return;
        }
        if let Some(download) = self.get(file.id) {
            download.update_file(file);
        }
    }

    fn upsert(&self, download: tdlib::types::FileDownload) {
        let imp = self.imp();
        if let Some(existing) = self.get(download.file_id) {
            existing.set_state(download.complete_date, download.is_paused);
            return;
        }
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        let add_date = download.add_date;
        let item = Download::new(&session, download);
        let position = {
            let mut list = imp.list.borrow_mut();
            let dates: Vec<i32> = list.iter().map(Download::add_date).collect();
            let position = insert_position(&dates, add_date);
            list.insert(position, item);
            position
        };
        self.items_changed(position as u32, 0, 1);
    }

    fn set_counts(&self, counts: &tdlib::types::DownloadedFileCounts) {
        let imp = self.imp();
        if imp.active_count.replace(counts.active_count) != counts.active_count {
            self.notify_active_count();
        }
        if imp.paused_count.replace(counts.paused_count) != counts.paused_count {
            self.notify_paused_count();
        }
        if imp.completed_count.replace(counts.completed_count) != counts.completed_count {
            self.notify_completed_count();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_clamped_and_safe() {
        assert_eq!(download_progress(0, 0), 0.0);
        assert_eq!(download_progress(50, 200), 0.25);
        assert_eq!(download_progress(300, 200), 1.0);
        assert_eq!(download_progress(-5, 200), 0.0);
        assert_eq!(download_progress(10, -1), 0.0);
    }

    #[test]
    fn new_downloads_sort_newest_first() {
        assert_eq!(insert_position(&[], 10), 0);
        assert_eq!(insert_position(&[30, 20, 10], 40), 0);
        assert_eq!(insert_position(&[30, 20, 10], 25), 1);
        assert_eq!(insert_position(&[30, 20, 10], 5), 3);
        // Same second: the later arrival goes first.
        assert_eq!(insert_position(&[30, 20, 10], 20), 1);
    }
}

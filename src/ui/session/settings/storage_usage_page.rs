use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::FileType;
use tdlib::enums::OptionValue;

use super::DynamicRows;
use super::confirm_destructive;
use super::peer_row;
use super::row_button;
use super::show_error;
use crate::i18n::ngettext_f;
use crate::ui;
use crate::utils;

/// Number of chats TDLib breaks the statistics down by.
const CHAT_LIMIT: i32 = 30;

/// The "keep media" choices of the combo row, in days; 0 keeps forever.
const KEEP_MEDIA_DAYS: [i32; 4] = [3, 7, 30, 0];

/// The groups the file types are shown and cleared in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StorageCategory {
    Photos,
    Videos,
    Files,
    Music,
    VoiceMessages,
    StickersAndGifs,
    Other,
}

impl StorageCategory {
    pub(crate) const ALL: [StorageCategory; 7] = [
        Self::Photos,
        Self::Videos,
        Self::Files,
        Self::Music,
        Self::VoiceMessages,
        Self::StickersAndGifs,
        Self::Other,
    ];

    /// The category a file type is counted in. `None` for types that are never
    /// shown or cleared: secret chat and Telegram Passport files cannot be
    /// downloaded again.
    pub(crate) fn of(file_type: &FileType) -> Option<Self> {
        Some(match file_type {
            FileType::Photo
            | FileType::PhotoStory
            | FileType::ProfilePhoto
            | FileType::SelfDestructingPhoto => Self::Photos,
            FileType::Video
            | FileType::VideoNote
            | FileType::VideoStory
            | FileType::LivePhotoVideo
            | FileType::SelfDestructingVideo
            | FileType::SelfDestructingVideoNote
            | FileType::SelfDestructingLivePhotoVideo => Self::Videos,
            FileType::Document => Self::Files,
            FileType::Audio => Self::Music,
            FileType::VoiceNote | FileType::SelfDestructingVoiceNote => Self::VoiceMessages,
            FileType::Sticker | FileType::Animation => Self::StickersAndGifs,
            FileType::Thumbnail
            | FileType::Wallpaper
            | FileType::NotificationSound
            | FileType::Unknown => Self::Other,
            FileType::None | FileType::Secret | FileType::SecretThumbnail | FileType::Secure => {
                return None;
            }
        })
    }

    /// The file types cleared with this category.
    pub(crate) fn file_types(self) -> Vec<FileType> {
        ALL_FILE_TYPES
            .iter()
            .filter(|file_type| Self::of(file_type) == Some(self))
            .cloned()
            .collect()
    }

    fn title(self) -> String {
        match self {
            Self::Photos => gettext("Photos"),
            Self::Videos => gettext("Videos"),
            Self::Files => gettext("Files"),
            Self::Music => gettext("Music"),
            Self::VoiceMessages => gettext("Voice Messages"),
            Self::StickersAndGifs => gettext("Stickers and GIFs"),
            Self::Other => gettext("Other"),
        }
    }
}

const ALL_FILE_TYPES: [FileType; 25] = [
    FileType::None,
    FileType::Animation,
    FileType::Audio,
    FileType::Document,
    FileType::LivePhotoVideo,
    FileType::NotificationSound,
    FileType::Photo,
    FileType::PhotoStory,
    FileType::ProfilePhoto,
    FileType::Secret,
    FileType::SecretThumbnail,
    FileType::Secure,
    FileType::SelfDestructingLivePhotoVideo,
    FileType::SelfDestructingPhoto,
    FileType::SelfDestructingVideo,
    FileType::SelfDestructingVideoNote,
    FileType::SelfDestructingVoiceNote,
    FileType::Sticker,
    FileType::Thumbnail,
    FileType::Unknown,
    FileType::Video,
    FileType::VideoNote,
    FileType::VideoStory,
    FileType::VoiceNote,
    FileType::Wallpaper,
];

/// Size and file count per category over all chats, in category order.
pub(crate) fn totals_by_category(
    statistics: &tdlib::types::StorageStatistics,
) -> Vec<(StorageCategory, i64, i32)> {
    StorageCategory::ALL
        .into_iter()
        .map(|category| {
            let (size, count) = statistics
                .by_chat
                .iter()
                .flat_map(|chat| &chat.by_file_type)
                .filter(|entry| StorageCategory::of(&entry.file_type) == Some(category))
                .fold((0, 0), |(size, count), entry| {
                    (size + entry.size, count + entry.count)
                });
            (category, size, count)
        })
        .collect()
}

fn size_and_count(size: i64, count: i32) -> String {
    format!(
        "{} · {}",
        glib::format_size(size.max(0) as u64),
        ngettext_f(
            "{n} file",
            "{n} files",
            count.max(0) as u32,
            &[("n", &count.to_string())]
        )
    )
}

settings_page! {
    /// Cached media by type and chat, clearing it and the keep-media period.
    StorageUsagePage,
    "PaplSettingsStorageUsagePage",
    "/io/github/toxblh/strizh/ui/session/settings/storage_usage_page.ui",
    children {
        total_label: gtk::Label,
        keep_media_row: adw::ComboRow,
        types_group: adw::PreferencesGroup,
        clear_row: adw::ButtonRow,
        chats_group: adw::PreferencesGroup,
    }
    state {
        type_rows: RefCell<Vec<(StorageCategory, adw::ActionRow, gtk::CheckButton)>>,
        chat_rows: DynamicRows,
    }
}

impl StorageUsagePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        let mut type_rows = Vec::new();
        for category in StorageCategory::ALL {
            let check = gtk::CheckButton::builder()
                .valign(gtk::Align::Center)
                .build();
            let row = adw::ActionRow::builder()
                .title(category.title())
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            check.connect_active_notify(clone!(
                #[weak]
                obj,
                move |_| obj.update_clear_row()
            ));
            imp.types_group.add(&row);
            type_rows.push((category, row, check));
        }
        imp.type_rows.replace(type_rows);

        let keep_days = utils::PaperPlaneSettings::default().int("keep-media-days");
        obj.fill(|| {
            imp.keep_media_row.set_selected(
                KEEP_MEDIA_DAYS
                    .iter()
                    .position(|days| *days == keep_days)
                    .unwrap_or(KEEP_MEDIA_DAYS.len() - 1) as u32,
            )
        });
        imp.keep_media_row.connect_selected_notify(clone!(
            #[weak]
            obj,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let Some(days) = KEEP_MEDIA_DAYS.get(row.selected() as usize).copied() else {
                    return;
                };
                utils::spawn(async move {
                    obj.set_keep_media(days).await;
                });
            }
        ));
        imp.clear_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.clear_selected().await;
                });
            }
        ));

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load().await;
            }
        ));
        obj
    }

    fn update_clear_row(&self) {
        let imp = self.imp();
        let any = imp
            .type_rows
            .borrow()
            .iter()
            .any(|(_, _, check)| check.is_active());
        imp.clear_row.set_sensitive(any);
    }

    async fn load(&self) {
        match tdlib::functions::get_storage_statistics(CHAT_LIMIT, self.client_id()).await {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(statistics)) => {
                self.show(&statistics).await;
            }
            Err(e) => {
                show_error(self, &gettext("Failed to load the storage usage"), &e);
                self.imp().total_label.set_label("—");
            }
        }
    }

    async fn show(&self, statistics: &tdlib::types::StorageStatistics) {
        let imp = self.imp();

        imp.total_label
            .set_label(&size_and_count(statistics.size, statistics.count));

        let totals = totals_by_category(statistics);
        for (category, row, check) in imp.type_rows.borrow().iter() {
            let (size, count) = totals
                .iter()
                .find(|(other, _, _)| other == category)
                .map(|(_, size, count)| (*size, *count))
                .unwrap_or((0, 0));
            row.set_subtitle(&size_and_count(size, count));
            row.set_sensitive(count > 0);
            if count == 0 {
                check.set_active(false);
            }
        }
        self.update_clear_row();

        let model = self.model();
        imp.chat_rows.clear(&imp.chats_group);
        for chat_statistics in &statistics.by_chat {
            // TDLib reports files that belong to no chat under chat 0.
            if chat_statistics.chat_id == 0 || chat_statistics.size <= 0 {
                continue;
            }
            let Some(chat) = model.chat_or_fetch(chat_statistics.chat_id).await else {
                continue;
            };

            let row = peer_row(
                &chat,
                &chat.title(),
                &size_and_count(chat_statistics.size, chat_statistics.count),
            );
            let chat_id = chat.id();
            let title = chat.title();
            let button = row_button(
                "edit-clear-all-symbolic",
                &gettext("Clear This Chat's Media"),
            );
            button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let title = title.clone();
                    utils::spawn(async move {
                        obj.clear_chat(chat_id, &title).await;
                    });
                }
            ));
            row.add_suffix(&button);
            imp.chat_rows.add(&imp.chats_group, &row);
        }
        imp.chats_group.set_visible(imp.chat_rows.len() > 0);
    }

    async fn optimize(&self, file_types: Vec<FileType>, chat_ids: Vec<i64>) {
        // Zero limits delete everything that matches the filters.
        match tdlib::functions::optimize_storage(
            0,
            0,
            0,
            0,
            file_types,
            chat_ids,
            Vec::new(),
            false,
            CHAT_LIMIT,
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::StorageStatistics::StorageStatistics(statistics)) => {
                utils::show_toast(self, gettext("Cache cleared"));
                self.show(&statistics).await;
            }
            Err(e) => show_error(self, &gettext("Failed to clear the cache"), &e),
        }
    }

    async fn clear_selected(&self) {
        let file_types: Vec<FileType> = self
            .imp()
            .type_rows
            .borrow()
            .iter()
            .filter(|(_, _, check)| check.is_active())
            .flat_map(|(category, _, _)| category.file_types())
            .collect();
        if file_types.is_empty() {
            return;
        }

        if !confirm_destructive(
            self,
            &gettext("Clear the Selected Media?"),
            &gettext("The files are removed from this device. They stay in the Telegram cloud."),
            &gettext("_Clear"),
        )
        .await
        {
            return;
        }

        self.optimize(file_types, Vec::new()).await;
    }

    async fn clear_chat(&self, chat_id: i64, title: &str) {
        if !confirm_destructive(
            self,
            &gettext("Clear This Chat's Media?"),
            &crate::i18n::gettext_f(
                "The cached media of {chat} is removed from this device. It stays in the Telegram cloud.",
                &[("chat", title)],
            ),
            &gettext("_Clear"),
        )
        .await
        {
            return;
        }

        self.optimize(Vec::new(), vec![chat_id]).await;
    }

    /// Tells TDLib's storage optimizer how long unused media may stay.
    async fn set_keep_media(&self, days: i32) {
        let client_id = self.client_id();

        let result = async {
            tdlib::functions::set_option(
                "use_storage_optimizer".to_string(),
                Some(OptionValue::Boolean(tdlib::types::OptionValueBoolean {
                    value: days > 0,
                })),
                client_id,
            )
            .await?;
            if days > 0 {
                tdlib::functions::set_option(
                    "storage_max_time_from_last_access".to_string(),
                    Some(OptionValue::Integer(tdlib::types::OptionValueInteger {
                        value: i64::from(days) * 24 * 60 * 60,
                    })),
                    client_id,
                )
                .await?;
            }
            Ok::<(), tdlib::types::Error>(())
        }
        .await;

        match result {
            Ok(()) => {
                if let Err(e) =
                    utils::PaperPlaneSettings::default().set_int("keep-media-days", days)
                {
                    log::warn!("Failed to store the keep-media period: {e}");
                }
            }
            Err(e) => show_error(self, &gettext("Failed to change the keep-media period"), &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types::StorageStatistics;
    use tdlib::types::StorageStatisticsByChat;
    use tdlib::types::StorageStatisticsByFileType;

    use super::*;

    fn entry(file_type: FileType, size: i64, count: i32) -> StorageStatisticsByFileType {
        StorageStatisticsByFileType {
            file_type,
            size,
            count,
        }
    }

    #[test]
    fn every_file_type_is_listed_once() {
        for (index, file_type) in ALL_FILE_TYPES.iter().enumerate() {
            assert!(
                !ALL_FILE_TYPES[..index].contains(file_type),
                "{file_type:?} is listed twice"
            );
        }
    }

    #[test]
    fn files_that_cannot_be_downloaded_again_are_never_cleared() {
        let cleared: Vec<FileType> = StorageCategory::ALL
            .into_iter()
            .flat_map(StorageCategory::file_types)
            .collect();
        for protected in [
            FileType::Secret,
            FileType::SecretThumbnail,
            FileType::Secure,
            FileType::None,
        ] {
            assert!(!cleared.contains(&protected), "{protected:?}");
        }
        assert_eq!(cleared.len(), ALL_FILE_TYPES.len() - 4);
    }

    #[test]
    fn categories_hold_the_expected_types() {
        assert_eq!(StorageCategory::Files.file_types(), [FileType::Document]);
        assert_eq!(StorageCategory::Music.file_types(), [FileType::Audio]);
        assert!(
            StorageCategory::Videos
                .file_types()
                .contains(&FileType::VideoNote)
        );
        assert!(
            StorageCategory::StickersAndGifs
                .file_types()
                .contains(&FileType::Animation)
        );
    }

    #[test]
    fn totals_sum_over_chats() {
        let statistics = StorageStatistics {
            size: 0,
            count: 0,
            by_chat: vec![
                StorageStatisticsByChat {
                    chat_id: 1,
                    size: 0,
                    count: 0,
                    by_file_type: vec![
                        entry(FileType::Photo, 100, 2),
                        entry(FileType::Video, 1_000, 1),
                        entry(FileType::Secret, 5_000, 9),
                    ],
                },
                StorageStatisticsByChat {
                    chat_id: 2,
                    size: 0,
                    count: 0,
                    by_file_type: vec![
                        entry(FileType::ProfilePhoto, 10, 1),
                        entry(FileType::VideoNote, 500, 3),
                    ],
                },
            ],
        };

        let totals = totals_by_category(&statistics);
        assert_eq!(totals.len(), StorageCategory::ALL.len());
        assert_eq!(totals[0], (StorageCategory::Photos, 110, 3));
        assert_eq!(totals[1], (StorageCategory::Videos, 1_500, 4));
        assert_eq!(totals[2], (StorageCategory::Files, 0, 0));
        // Secret chat files are in no category.
        assert_eq!(totals.iter().map(|(_, size, _)| size).sum::<i64>(), 1_610);
    }
}

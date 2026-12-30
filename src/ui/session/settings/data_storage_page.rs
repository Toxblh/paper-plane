use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::DownloadsPage;
use super::NetworkUsagePage;
use super::StorageUsagePage;
use super::push_page;
use crate::model::auto_download::AutoDownloadPolicy;
use crate::model::auto_download::ChatKind;
use crate::model::auto_download::MediaKind;
use crate::model::auto_download::NetworkKind;
use crate::ui;

const BYTES_PER_MB: f64 = 1024.0 * 1024.0;

/// The networks in the order of the combo row.
const NETWORKS: [NetworkKind; 3] = [NetworkKind::WiFi, NetworkKind::Mobile, NetworkKind::Roaming];

pub(crate) fn bytes_to_mb(bytes: i64) -> f64 {
    bytes as f64 / BYTES_PER_MB
}

pub(crate) fn mb_to_bytes(mb: f64) -> i64 {
    (mb * BYTES_PER_MB).round() as i64
}

settings_page! {
    /// Auto-download policy and the entries to storage, network and downloads.
    DataStoragePage,
    "PaplSettingsDataStoragePage",
    "/io/github/toxblh/strizh/ui/session/settings/data_storage_page.ui",
    children {
        storage_row: adw::ActionRow,
        network_usage_row: adw::ActionRow,
        downloads_row: adw::ActionRow,
        network_row: adw::ComboRow,
        enabled_row: adw::SwitchRow,
        photos_group: adw::PreferencesGroup,
        videos_group: adw::PreferencesGroup,
        video_size_row: adw::SpinRow,
        files_group: adw::PreferencesGroup,
        file_size_row: adw::SpinRow,
        reset_row: adw::ButtonRow,
    }
    state {
        policy: RefCell<AutoDownloadPolicy>,
        media_rows: RefCell<Vec<(MediaKind, ChatKind, adw::SwitchRow)>>,
    }
}

impl DataStoragePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.storage_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| push_page(&obj, &StorageUsagePage::new(obj.session()))
        ));
        imp.network_usage_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| push_page(&obj, &NetworkUsagePage::new(obj.session()))
        ));
        imp.downloads_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| push_page(&obj, &DownloadsPage::new(obj.session()))
        ));

        imp.policy.replace(AutoDownloadPolicy::load());
        obj.build_media_rows();

        imp.network_row.connect_selected_notify(clone!(
            #[weak]
            obj,
            move |_| obj.show_preset()
        ));
        imp.enabled_row.connect_active_notify(clone!(
            #[weak]
            obj,
            move |row| {
                let enabled = row.is_active();
                obj.edit_preset(|preset| preset.enabled = enabled);
            }
        ));
        for (row, kind) in [
            (&*imp.video_size_row, MediaKind::Video),
            (&*imp.file_size_row, MediaKind::File),
        ] {
            row.connect_value_notify(clone!(
                #[weak]
                obj,
                move |row| {
                    let size = mb_to_bytes(row.value());
                    obj.edit_preset(|preset| preset.set_size_limit(kind, size));
                }
            ));
        }
        imp.reset_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                let policy = AutoDownloadPolicy::default();
                policy.save();
                obj.imp().policy.replace(policy);
                obj.show_preset();
            }
        ));

        obj.show_preset();
        obj
    }

    /// One switch per chat kind in each media group, after the size row.
    fn build_media_rows(&self) {
        let imp = self.imp();
        let mut media_rows = Vec::new();

        for (kind, group) in [
            (MediaKind::Photo, &*imp.photos_group),
            (MediaKind::Video, &*imp.videos_group),
            (MediaKind::File, &*imp.files_group),
        ] {
            for chat_kind in ChatKind::ALL {
                let row = adw::SwitchRow::builder()
                    .title(match chat_kind {
                        ChatKind::Contact => gettext("Contacts"),
                        ChatKind::PrivateChat => gettext("Other Private Chats"),
                        ChatKind::Group => gettext("Groups"),
                        ChatKind::Channel => gettext("Channels"),
                    })
                    .build();
                row.connect_active_notify(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |row| {
                        let enabled = row.is_active();
                        obj.edit_preset(|preset| preset.set(kind, chat_kind, enabled));
                    }
                ));
                group.add(&row);
                media_rows.push((kind, chat_kind, row));
            }
        }

        imp.media_rows.replace(media_rows);
    }

    fn network(&self) -> NetworkKind {
        NETWORKS
            .get(self.imp().network_row.selected() as usize)
            .copied()
            .unwrap_or(NetworkKind::WiFi)
    }

    /// Shows the preset of the selected network in the rows.
    fn show_preset(&self) {
        let imp = self.imp();
        let preset = imp.policy.borrow().preset(self.network()).clone();

        self.fill(|| {
            imp.enabled_row.set_active(preset.enabled);
            for (kind, chat_kind, row) in imp.media_rows.borrow().iter() {
                row.set_active(preset.is_set(*kind, *chat_kind));
                row.set_sensitive(preset.enabled);
            }
            imp.video_size_row
                .set_value(bytes_to_mb(preset.size_limit(MediaKind::Video)));
            imp.file_size_row
                .set_value(bytes_to_mb(preset.size_limit(MediaKind::File)));
            imp.video_size_row.set_sensitive(preset.enabled);
            imp.file_size_row.set_sensitive(preset.enabled);
        });
    }

    /// Applies a user change to the preset of the selected network and stores
    /// the policy.
    fn edit_preset(&self, edit: impl FnOnce(&mut crate::model::auto_download::Preset)) {
        if self.is_filling() {
            return;
        }
        let policy = {
            let mut policy = self.imp().policy.borrow_mut();
            edit(policy.preset_mut(self.network()));
            policy.clone()
        };
        policy.save();
        self.show_preset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn megabytes_round_trip() {
        for bytes in [512_000, 1_048_576, 10_485_760, 15_728_640, 3_145_728] {
            let shown = (bytes_to_mb(bytes) * 10.0).round() / 10.0;
            // One decimal is what the row shows; the stored value moves by
            // less than 0.05 MB.
            assert!((mb_to_bytes(shown) - bytes).abs() < 52_429, "{bytes}");
        }
        assert_eq!(mb_to_bytes(1.0), 1_048_576);
        assert_eq!(bytes_to_mb(1_048_576), 1.0);
    }
}

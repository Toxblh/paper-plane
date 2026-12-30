use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::NetworkStatisticsEntry;

use super::DynamicRows;
use super::date_text;
use super::show_error;
use super::storage_usage_page::StorageCategory;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

/// What a line of the statistics counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UsageKind {
    Media(StorageCategory),
    /// Messages, updates and everything else that is not a file.
    Messages,
    Calls,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Usage {
    pub(crate) sent: i64,
    pub(crate) received: i64,
}

/// Sums the entries of all network types per kind. Kinds with no traffic are
/// left out; the order is media categories, messages, calls.
pub(crate) fn usage_by_kind(entries: &[NetworkStatisticsEntry]) -> Vec<(UsageKind, Usage)> {
    let mut kinds: Vec<UsageKind> = StorageCategory::ALL
        .into_iter()
        .map(UsageKind::Media)
        .collect();
    kinds.push(UsageKind::Messages);
    kinds.push(UsageKind::Calls);

    let mut usage = vec![Usage::default(); kinds.len()];
    for entry in entries {
        let (kind, sent, received) = match entry {
            NetworkStatisticsEntry::File(file) => (
                // No file type means the traffic that is not a file transfer;
                // file types outside the categories are counted as "other".
                match &file.file_type {
                    None | Some(tdlib::enums::FileType::None) => UsageKind::Messages,
                    Some(file_type) => UsageKind::Media(
                        StorageCategory::of(file_type).unwrap_or(StorageCategory::Other),
                    ),
                },
                file.sent_bytes,
                file.received_bytes,
            ),
            NetworkStatisticsEntry::Call(call) => {
                (UsageKind::Calls, call.sent_bytes, call.received_bytes)
            }
        };
        if let Some(position) = kinds.iter().position(|other| *other == kind) {
            usage[position].sent += sent;
            usage[position].received += received;
        }
    }

    kinds
        .into_iter()
        .zip(usage)
        .filter(|(_, usage)| usage.sent > 0 || usage.received > 0)
        .collect()
}

fn usage_text(usage: Usage) -> String {
    gettext_f(
        "Sent {sent} · Received {received}",
        &[
            ("sent", &glib::format_size(usage.sent.max(0) as u64)),
            ("received", &glib::format_size(usage.received.max(0) as u64)),
        ],
    )
}

fn kind_title(kind: UsageKind) -> String {
    match kind {
        UsageKind::Media(StorageCategory::Photos) => gettext("Photos"),
        UsageKind::Media(StorageCategory::Videos) => gettext("Videos"),
        UsageKind::Media(StorageCategory::Files) => gettext("Files"),
        UsageKind::Media(StorageCategory::Music) => gettext("Music"),
        UsageKind::Media(StorageCategory::VoiceMessages) => gettext("Voice Messages"),
        UsageKind::Media(StorageCategory::StickersAndGifs) => gettext("Stickers and GIFs"),
        UsageKind::Media(StorageCategory::Other) => gettext("Other"),
        UsageKind::Messages => gettext("Messages and Other Data"),
        UsageKind::Calls => gettext("Calls"),
    }
}

settings_page! {
    /// Traffic used by the client since the statistics were last reset.
    NetworkUsagePage,
    "PaplSettingsNetworkUsagePage",
    "/io/github/toxblh/strizh/ui/session/settings/network_usage_page.ui",
    children {
        usage_group: adw::PreferencesGroup,
        total_row: adw::ActionRow,
        reset_row: adw::ButtonRow,
    }
    state {
        rows: DynamicRows,
    }
}

impl NetworkUsagePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);

        obj.imp().reset_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    match tdlib::functions::reset_network_statistics(obj.client_id()).await {
                        Ok(()) => obj.load().await,
                        Err(e) => show_error(&obj, &gettext("Failed to reset the statistics"), &e),
                    }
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

    async fn load(&self) {
        let imp = self.imp();

        let statistics =
            match tdlib::functions::get_network_statistics(false, self.client_id()).await {
                Ok(tdlib::enums::NetworkStatistics::NetworkStatistics(statistics)) => statistics,
                Err(e) => {
                    show_error(self, &gettext("Failed to load the network usage"), &e);
                    imp.total_row.set_subtitle(&gettext("Could not load"));
                    return;
                }
            };

        let by_kind = usage_by_kind(&statistics.entries);
        let total = by_kind
            .iter()
            .fold(Usage::default(), |total, (_, usage)| Usage {
                sent: total.sent + usage.sent,
                received: total.received + usage.received,
            });

        imp.total_row.set_subtitle(&usage_text(total));
        imp.usage_group.set_description(Some(&gettext_f(
            "Since {date}",
            &[("date", &date_text(statistics.since_date))],
        )));

        imp.rows.clear(&imp.usage_group);
        for (kind, usage) in by_kind {
            let row = adw::ActionRow::builder()
                .title(kind_title(kind))
                .subtitle(usage_text(usage))
                .build();
            imp.rows.add(&imp.usage_group, &row);
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::enums::FileType;
    use tdlib::enums::NetworkType;
    use tdlib::types::NetworkStatisticsEntryCall;
    use tdlib::types::NetworkStatisticsEntryFile;

    use super::*;

    fn file(
        file_type: Option<FileType>,
        network_type: NetworkType,
        sent: i64,
        received: i64,
    ) -> NetworkStatisticsEntry {
        NetworkStatisticsEntry::File(NetworkStatisticsEntryFile {
            file_type,
            network_type,
            sent_bytes: sent,
            received_bytes: received,
        })
    }

    #[test]
    fn entries_are_summed_over_network_types() {
        let entries = [
            file(Some(FileType::Photo), NetworkType::WiFi, 1, 10),
            file(Some(FileType::Photo), NetworkType::Mobile, 2, 20),
            file(Some(FileType::ProfilePhoto), NetworkType::Other, 4, 40),
            file(None, NetworkType::WiFi, 100, 200),
            file(Some(FileType::Secret), NetworkType::WiFi, 7, 8),
            NetworkStatisticsEntry::Call(NetworkStatisticsEntryCall {
                network_type: NetworkType::WiFi,
                sent_bytes: 5,
                received_bytes: 6,
                duration: 3.0,
            }),
        ];

        assert_eq!(
            usage_by_kind(&entries),
            [
                (
                    UsageKind::Media(StorageCategory::Photos),
                    Usage {
                        sent: 7,
                        received: 70
                    }
                ),
                (
                    UsageKind::Media(StorageCategory::Other),
                    Usage {
                        sent: 7,
                        received: 8
                    }
                ),
                (
                    UsageKind::Messages,
                    Usage {
                        sent: 100,
                        received: 200
                    }
                ),
                (
                    UsageKind::Calls,
                    Usage {
                        sent: 5,
                        received: 6
                    }
                ),
            ]
        );
    }

    #[test]
    fn kinds_without_traffic_are_left_out() {
        assert!(usage_by_kind(&[]).is_empty());
        assert!(usage_by_kind(&[file(Some(FileType::Video), NetworkType::WiFi, 0, 0)]).is_empty());
    }
}

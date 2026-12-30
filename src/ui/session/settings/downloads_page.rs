use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::confirm_destructive;
use super::date_text;
use super::row_button;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// Whether a download matches the text typed in the search row (`query` is
/// trimmed and lowercased): by file name or by the title of its chat.
pub(crate) fn matches_query(file_name: &str, chat_title: &str, query: &str) -> bool {
    query.is_empty()
        || file_name.to_lowercase().contains(query)
        || chat_title.to_lowercase().contains(query)
}

/// The percentage shown for a download in progress.
pub(crate) fn progress_percent(progress: f64) -> u32 {
    (progress.clamp(0.0, 1.0) * 100.0).round() as u32
}

fn chat_title(download: &model::Download) -> String {
    download
        .message()
        .and_then(|message| message.chat())
        .map(|chat| chat.title())
        .unwrap_or_default()
}

/// The second line of a row: size, state and the chat the file is from.
fn details(download: &model::Download) -> String {
    let mut details = Vec::new();
    let size = download.size();
    if download.is_completed() {
        if size > 0 {
            details.push(glib::format_size(size as u64).to_string());
        }
        details.push(gettext_f(
            "Downloaded {date}",
            &[("date", &date_text(download.complete_date()))],
        ));
    } else {
        if size > 0 {
            details.push(gettext_f(
                // Translators: e.g. "1.2 MB of 4.0 MB (30%)"
                "{downloaded} of {size} ({percent}%)",
                &[
                    (
                        "downloaded",
                        &glib::format_size(download.downloaded_size().max(0) as u64),
                    ),
                    ("size", &glib::format_size(size as u64)),
                    (
                        "percent",
                        &progress_percent(download.progress()).to_string(),
                    ),
                ],
            ));
        }
        details.push(if download.is_paused() {
            gettext("Paused")
        } else {
            gettext("Downloading")
        });
    }
    let chat = chat_title(download);
    if !chat.is_empty() {
        details.push(chat);
    }
    details.join(" · ")
}

settings_page! {
    /// The download list: pause, resume and remove downloads. It shows the
    /// session's live [`model::DownloadList`], so progress and downloads
    /// started elsewhere appear without reloading.
    DownloadsPage,
    "PaplSettingsDownloadsPage",
    "/io/github/toxblh/strizh/ui/session/settings/downloads_page.ui",
    children {
        search_row: adw::EntryRow,
        downloads_group: adw::PreferencesGroup,
        downloads_list: gtk::ListBox,
        actions_group: adw::PreferencesGroup,
        pause_all_row: adw::ButtonRow,
        resume_all_row: adw::ButtonRow,
        remove_all_row: adw::ButtonRow,
    }
    state {
        /// The session's list and this page's handlers on it, disconnected
        /// when the page is destroyed (the list outlives the page).
        list_handlers: RefCell<Option<(model::DownloadList, Vec<glib::SignalHandlerId>)>>,
        placeholder: RefCell<Option<gtk::Label>>,
    }
}

impl DownloadsPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();
        let list = obj.model().downloads();

        // The search row filters the list as the text changes.
        let filter = gtk::CustomFilter::new(clone!(
            #[weak]
            obj,
            #[upgrade_or]
            true,
            move |item| {
                let Some(download) = item.downcast_ref::<model::Download>() else {
                    return false;
                };
                let query = obj.imp().search_row.text().trim().to_lowercase();
                matches_query(&download.file_name(), &chat_title(download), &query)
            }
        ));
        let filtered = gtk::FilterListModel::new(Some(list.clone()), Some(filter.clone()));
        imp.search_row.connect_changed(clone!(
            #[weak]
            obj,
            move |_| {
                filter.changed(gtk::FilterChange::Different);
                obj.update_state();
            }
        ));

        let placeholder = gtk::Label::builder()
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(12)
            .margin_end(12)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        placeholder.add_css_class("dim-label");
        imp.downloads_list.set_placeholder(Some(&placeholder));
        imp.placeholder.replace(Some(placeholder));

        imp.downloads_list.bind_model(
            Some(&filtered),
            clone!(
                #[strong]
                list,
                move |item| {
                    let download = item
                        .downcast_ref::<model::Download>()
                        .expect("the download list holds downloads");
                    download_row(&list, download).upcast()
                }
            ),
        );

        let mut handlers = vec![list.connect_items_changed(clone!(
            #[weak]
            obj,
            move |_, _, _, _| obj.update_state()
        ))];
        for property in [
            "is-loaded",
            "active-count",
            "paused-count",
            "completed-count",
        ] {
            handlers.push(list.connect_notify_local(
                Some(property),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| obj.update_state()
                ),
            ));
        }
        imp.list_handlers.replace(Some((list.clone(), handlers)));
        obj.connect_destroy(|obj| {
            if let Some((list, handlers)) = obj.imp().list_handlers.take() {
                for handler in handlers {
                    list.disconnect(handler);
                }
            }
        });

        for (row, paused) in [(&*imp.pause_all_row, true), (&*imp.resume_all_row, false)] {
            row.connect_activated(clone!(
                #[weak]
                list,
                move |_| list.toggle_all_paused(paused)
            ));
        }
        imp.remove_all_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.remove_all().await;
                });
            }
        ));

        obj.update_state();
        obj
    }

    /// The counts line, the placeholder text and which actions make sense.
    fn update_state(&self) {
        let imp = self.imp();
        let list = self.model().downloads();

        if let Some(placeholder) = imp.placeholder.borrow().as_ref() {
            placeholder.set_label(&if !list.is_loaded() && list.n_items() == 0 {
                gettext("Loading…")
            } else if list.n_items() == 0 {
                gettext("No downloads yet. Files you download from chats are listed here.")
            } else {
                gettext("No downloads match the search.")
            });
        }

        imp.actions_group.set_visible(list.n_items() > 0);
        // Paused downloads are counted among the active ones.
        let active = list.active_count();
        let paused = list.paused_count();
        imp.pause_all_row.set_sensitive(active > paused);
        imp.resume_all_row.set_sensitive(paused > 0);
        imp.downloads_group.set_description(Some(&gettext_f(
            "{active} active, {paused} paused, {completed} completed",
            &[
                ("active", &active.to_string()),
                ("paused", &paused.to_string()),
                ("completed", &list.completed_count().to_string()),
            ],
        )));
    }

    async fn remove_all(&self) {
        if !confirm_destructive(
            self,
            &gettext("Remove All Downloads from the List?"),
            &gettext("Active downloads are stopped. Downloaded files stay on the disk."),
            &gettext("_Remove All"),
        )
        .await
        {
            return;
        }

        self.model().downloads().remove_all(false, false, false);
    }
}

/// A row that follows its download: progress, pause state and completion.
fn download_row(list: &model::DownloadList, download: &model::Download) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(download.file_name())
        .use_markup(false)
        .build();
    let icon = gtk::Image::new();
    row.add_prefix(&icon);

    let file_id = download.file_id();
    let pause_button = row_button("media-playback-pause-symbolic", &gettext("Pause"));
    pause_button.connect_clicked(clone!(
        #[weak]
        list,
        #[weak]
        download,
        move |_| list.toggle_paused(file_id, !download.is_paused())
    ));
    row.add_suffix(&pause_button);

    let remove_button = row_button("edit-delete-symbolic", &gettext("Remove from the List"));
    remove_button.connect_clicked(clone!(
        #[weak]
        list,
        move |_| list.remove(file_id, false)
    ));
    row.add_suffix(&remove_button);

    let refresh = clone!(
        #[weak]
        row,
        #[weak]
        icon,
        #[weak]
        pause_button,
        move |download: &model::Download| {
            row.set_subtitle(&details(download));
            icon.set_icon_name(Some(if download.is_completed() {
                "object-select-symbolic"
            } else {
                "folder-download-symbolic"
            }));
            pause_button.set_visible(!download.is_completed());
            let (icon_name, tooltip) = if download.is_paused() {
                ("media-playback-start-symbolic", gettext("Resume"))
            } else {
                ("media-playback-pause-symbolic", gettext("Pause"))
            };
            pause_button.set_icon_name(icon_name);
            pause_button.set_tooltip_text(Some(&tooltip));
        }
    );
    refresh(download);

    // The download outlives its row: stop following it with the row.
    let handler = download.connect_notify_local(None, move |download, _| refresh(download));
    let handler = RefCell::new(Some(handler));
    row.connect_destroy(clone!(
        #[weak]
        download,
        move |_| {
            if let Some(handler) = handler.take() {
                download.disconnect(handler);
            }
        }
    ));

    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_file_name_or_chat() {
        assert!(matches_query("Ridge-Loop.gpx", "Weekend Hikers", ""));
        assert!(matches_query("Ridge-Loop.gpx", "Weekend Hikers", "loop"));
        assert!(matches_query("Ridge-Loop.gpx", "Weekend Hikers", "hikers"));
        assert!(!matches_query("Ridge-Loop.gpx", "Weekend Hikers", "invoice"));
    }

    #[test]
    fn percent_is_rounded_and_clamped() {
        assert_eq!(progress_percent(0.0), 0);
        assert_eq!(progress_percent(0.296), 30);
        assert_eq!(progress_percent(1.7), 100);
        assert_eq!(progress_percent(-1.0), 0);
    }
}

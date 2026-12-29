//! Greeting and away messages, and the recipients editor they share with the
//! connected bot.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use tdlib::enums::BusinessAwayMessageSchedule;
use tdlib::types::BusinessRecipients;

use super::Nav;
use super::profile;
use super::run;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;

/// The inactivity periods TDLib accepts for the greeting message, in days.
const INACTIVITY_DAYS: [i32; 4] = [7, 14, 21, 28];

/// One line describing who a set of recipients covers.
pub(crate) fn recipients_summary(recipients: &BusinessRecipients) -> String {
    let mut kinds = Vec::new();
    if recipients.select_existing_chats {
        kinds.push(gettext("existing chats"));
    }
    if recipients.select_new_chats {
        kinds.push(gettext("new chats"));
    }
    if recipients.select_contacts {
        kinds.push(gettext("contacts"));
    }
    if recipients.select_non_contacts {
        kinds.push(gettext("non-contacts"));
    }
    if !recipients.chat_ids.is_empty() {
        kinds.push(ngettext_f(
            "{count} chosen chat",
            "{count} chosen chats",
            recipients.chat_ids.len() as u32,
            &[("count", &recipients.chat_ids.len().to_string())],
        ));
    }
    let list = kinds.join(", ");
    match (recipients.exclude_selected, kinds.is_empty()) {
        (true, true) => gettext("All private chats"),
        (true, false) => gettext_f("All private chats except {list}", &[("list", &list)]),
        (false, true) => gettext("No chats"),
        (false, false) => gettext_f("Only {list}", &[("list", &list)]),
    }
}

/// Rows to choose which private chats a business feature applies to.
///
/// The chat categories and the include/exclude mode are editable. Chats that
/// were picked one by one in another app are kept as they are (their count
/// is shown), since this editor has no chat picker.
pub(super) struct RecipientsEditor {
    mode: adw::ComboRow,
    existing: adw::SwitchRow,
    new: adw::SwitchRow,
    contacts: adw::SwitchRow,
    non_contacts: adw::SwitchRow,
    chat_ids: Vec<i64>,
    excluded_chat_ids: Vec<i64>,
}

impl RecipientsEditor {
    /// Adds the recipients group to `prefs`. Without current settings the
    /// editor starts at "all private chats".
    pub(super) fn new(prefs: &adw::PreferencesPage, current: Option<&BusinessRecipients>) -> Self {
        let all_chats = BusinessRecipients {
            exclude_selected: true,
            ..Default::default()
        };
        let current = current.unwrap_or(&all_chats);

        let group = profile::group(prefs, &gettext("Recipients"));
        let modes = [
            gettext("All private chats except the selected"),
            gettext("Only the selected chats"),
        ];
        let mode = adw::ComboRow::builder()
            .title(gettext("Applies To"))
            .model(&gtk::StringList::new(&modes.each_ref().map(String::as_str)))
            .selected(if current.exclude_selected { 0 } else { 1 })
            .build();
        group.add(&mode);
        let switch = |title: String, active: bool| {
            let row = adw::SwitchRow::builder()
                .title(title)
                .active(active)
                .build();
            group.add(&row);
            row
        };
        let existing = switch(gettext("Existing Chats"), current.select_existing_chats);
        let new = switch(gettext("New Chats"), current.select_new_chats);
        let contacts = switch(gettext("Contacts"), current.select_contacts);
        let non_contacts = switch(gettext("Non-Contacts"), current.select_non_contacts);
        if !current.chat_ids.is_empty() {
            group.add(&profile::property_row(
                &gettext("Individually Chosen Chats"),
                &ngettext_f(
                    "{count} chat (kept as it is)",
                    "{count} chats (kept as they are)",
                    current.chat_ids.len() as u32,
                    &[("count", &current.chat_ids.len().to_string())],
                ),
            ));
        }
        Self {
            mode,
            existing,
            new,
            contacts,
            non_contacts,
            chat_ids: current.chat_ids.clone(),
            excluded_chat_ids: current.excluded_chat_ids.clone(),
        }
    }

    pub(super) fn value(&self) -> BusinessRecipients {
        BusinessRecipients {
            chat_ids: self.chat_ids.clone(),
            excluded_chat_ids: self.excluded_chat_ids.clone(),
            select_existing_chats: self.existing.is_active(),
            select_new_chats: self.new.is_active(),
            select_contacts: self.contacts.is_active(),
            select_non_contacts: self.non_contacts.is_active(),
            exclude_selected: self.mode.selected() == 0,
        }
    }
}

/// A combo row to choose the quick reply shortcut whose messages are sent.
/// `preferred_name` is the shortcut the official apps create for the feature.
struct ShortcutChooser {
    row: adw::ComboRow,
    ids: Vec<i32>,
}

impl ShortcutChooser {
    fn new(
        nav: &Nav,
        group: &adw::PreferencesGroup,
        current_id: Option<i32>,
        preferred_name: &str,
    ) -> Self {
        let shortcuts = nav.session().premium_state().quick_reply_shortcuts();
        let labels: Vec<String> = shortcuts
            .iter()
            .map(|shortcut| format!("/{}", shortcut.name))
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let row = adw::ComboRow::builder()
            .title(gettext("Message"))
            .subtitle(gettext("The quick reply that is sent"))
            .model(&gtk::StringList::new(&labels))
            .build();
        let selected = current_id
            .and_then(|id| shortcuts.iter().position(|shortcut| shortcut.id == id))
            .or_else(|| {
                shortcuts
                    .iter()
                    .position(|shortcut| shortcut.name == preferred_name)
            });
        if let Some(index) = selected {
            row.set_selected(index as u32);
        }
        group.add(&row);
        if shortcuts.is_empty() {
            let notice = adw::ActionRow::builder()
                .title(gettext("No Quick Replies Yet"))
                .subtitle(gettext_f(
                    "Create a quick reply named “{name}” with the text to send, then come back.",
                    &[("name", preferred_name)],
                ))
                .subtitle_lines(0)
                .build();
            notice.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
            group.add(&notice);
        }
        Self {
            row,
            ids: shortcuts.iter().map(|shortcut| shortcut.id).collect(),
        }
    }

    fn selected_id(&self) -> Option<i32> {
        self.ids.get(self.row.selected() as usize).copied()
    }
}

pub(super) fn greeting_page(
    nav: &Nav,
    current: Option<tdlib::types::BusinessGreetingMessageSettings>,
) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Greeting Message"));

    let group = adw::PreferencesGroup::new();
    group.set_description(Some(&gettext(
        "Sent automatically to people who write to you for the first time, or after a long silence.",
    )));
    prefs.add(&group);
    let chooser = ShortcutChooser::new(
        nav,
        &group,
        current.as_ref().map(|current| current.shortcut_id),
        "hello",
    );
    let labels: Vec<String> = INACTIVITY_DAYS
        .iter()
        .map(|days| gettext_f("{count} days", &[("count", &days.to_string())]))
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let inactivity = adw::ComboRow::builder()
        .title(gettext("Period of No Activity"))
        .subtitle(gettext("Greet again after this long without messages"))
        .model(&gtk::StringList::new(&labels))
        .build();
    if let Some(index) = current.as_ref().and_then(|current| {
        INACTIVITY_DAYS
            .iter()
            .position(|days| *days == current.inactivity_days)
    }) {
        inactivity.set_selected(index as u32);
    }
    group.add(&inactivity);

    let recipients =
        RecipientsEditor::new(&prefs, current.as_ref().map(|current| &current.recipients));

    let state = Rc::new((chooser, recipients, inactivity));
    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let (chooser, recipients, inactivity) = &*state;
            let Some(shortcut_id) = chooser.selected_id() else {
                nav.toast(&gettext("Create a quick reply to send first"));
                return;
            };
            let settings = tdlib::types::BusinessGreetingMessageSettings {
                shortcut_id,
                recipients: recipients.value(),
                inactivity_days: INACTIVITY_DAYS
                    .get(inactivity.selected() as usize)
                    .copied()
                    .unwrap_or(INACTIVITY_DAYS[0]),
            };
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_greeting_message_settings(
                        Some(settings),
                        client_id,
                    )
                    .await?;
                    nav.toast(&gettext("Greeting message saved"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    let actions = adw::PreferencesGroup::new();
    let disable = profile::button_row(&gettext("Turn Off the Greeting Message"), true);
    disable.set_visible(current.is_some());
    disable.connect_activated({
        let nav = nav.clone();
        move |_| {
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_greeting_message_settings(None, client_id)
                        .await?;
                    nav.toast(&gettext("Greeting message turned off"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    actions.add(&disable);
    prefs.add(&actions);
    page
}

/// Parses "2026-03-05 18:30" (local time) into a Unix timestamp.
pub(crate) fn parse_local_date_time(text: &str) -> Option<i32> {
    let (date, time) = text.trim().split_once([' ', 'T'])?;
    let mut date_parts = date.split('-').map(|part| part.parse::<i32>().ok());
    let year = date_parts.next()??;
    let month = date_parts.next()??;
    let day = date_parts.next()??;
    if date_parts.next().is_some() {
        return None;
    }
    let (hour, minute) = time.trim().split_once(':')?;
    let hour: i32 = hour.parse().ok()?;
    let minute: i32 = minute.parse().ok()?;
    let date_time = glib::DateTime::from_local(year, month, day, hour, minute, 0.0).ok()?;
    i32::try_from(date_time.to_unix()).ok()
}

/// The inverse of [`parse_local_date_time`].
pub(crate) fn format_local_date_time(timestamp: i32) -> String {
    glib::DateTime::from_unix_local(timestamp.into())
        .and_then(|date| date.format("%Y-%m-%d %H:%M"))
        .map(Into::into)
        .unwrap_or_default()
}

pub(super) fn away_page(
    nav: &Nav,
    current: Option<tdlib::types::BusinessAwayMessageSettings>,
) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Away Message"));

    let group = adw::PreferencesGroup::new();
    group.set_description(Some(&gettext(
        "Sent automatically to people who write while you are away.",
    )));
    prefs.add(&group);
    let chooser = ShortcutChooser::new(
        nav,
        &group,
        current.as_ref().map(|current| current.shortcut_id),
        "away",
    );

    let schedules = [
        gettext("Always"),
        gettext("Outside of opening hours"),
        gettext("In a period I choose"),
    ];
    let schedule = adw::ComboRow::builder()
        .title(gettext("Schedule"))
        .model(&gtk::StringList::new(
            &schedules.each_ref().map(String::as_str),
        ))
        .build();
    group.add(&schedule);
    let start = adw::EntryRow::builder()
        .title(gettext("From (YYYY-MM-DD HH:MM)"))
        .visible(false)
        .build();
    let end = adw::EntryRow::builder()
        .title(gettext("Until (YYYY-MM-DD HH:MM)"))
        .visible(false)
        .build();
    group.add(&start);
    group.add(&end);
    schedule.connect_selected_notify({
        let start = start.downgrade();
        let end = end.downgrade();
        move |schedule| {
            let custom = schedule.selected() == 2;
            if let (Some(start), Some(end)) = (start.upgrade(), end.upgrade()) {
                start.set_visible(custom);
                end.set_visible(custom);
            }
        }
    });
    match current.as_ref().map(|current| &current.schedule) {
        Some(BusinessAwayMessageSchedule::Always) | None => schedule.set_selected(0),
        Some(BusinessAwayMessageSchedule::OutsideOfOpeningHours) => schedule.set_selected(1),
        Some(BusinessAwayMessageSchedule::Custom(custom)) => {
            start.set_text(&format_local_date_time(custom.start_date));
            end.set_text(&format_local_date_time(custom.end_date));
            schedule.set_selected(2);
        }
    }

    let offline_only = adw::SwitchRow::builder()
        .title(gettext("Only When Offline"))
        .subtitle(gettext(
            "Do not send if you were online in the last 10 minutes",
        ))
        .active(current.as_ref().is_some_and(|current| current.offline_only))
        .build();
    group.add(&offline_only);

    let recipients =
        RecipientsEditor::new(&prefs, current.as_ref().map(|current| &current.recipients));

    let state = Rc::new((chooser, recipients));
    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let (chooser, recipients) = &*state;
            let Some(shortcut_id) = chooser.selected_id() else {
                nav.toast(&gettext("Create a quick reply to send first"));
                return;
            };
            let schedule = match schedule.selected() {
                0 => BusinessAwayMessageSchedule::Always,
                1 => BusinessAwayMessageSchedule::OutsideOfOpeningHours,
                _ => {
                    let dates = parse_local_date_time(&start.text())
                        .zip(parse_local_date_time(&end.text()))
                        .filter(|(start, end)| start < end);
                    let Some((start_date, end_date)) = dates else {
                        nav.toast(&gettext(
                            "Write both dates as 2026-03-05 18:30, the start before the end",
                        ));
                        return;
                    };
                    BusinessAwayMessageSchedule::Custom(
                        tdlib::types::BusinessAwayMessageScheduleCustom {
                            start_date,
                            end_date,
                        },
                    )
                }
            };
            let settings = tdlib::types::BusinessAwayMessageSettings {
                shortcut_id,
                recipients: recipients.value(),
                schedule,
                offline_only: offline_only.is_active(),
            };
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_away_message_settings(Some(settings), client_id)
                        .await?;
                    nav.toast(&gettext("Away message saved"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    let actions = adw::PreferencesGroup::new();
    let disable = profile::button_row(&gettext("Turn Off the Away Message"), true);
    disable.set_visible(current.is_some());
    disable.connect_activated({
        let nav = nav.clone();
        move |_| {
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_away_message_settings(None, client_id).await?;
                    nav.toast(&gettext("Away message turned off"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    actions.add(&disable);
    prefs.add(&actions);
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipients() -> BusinessRecipients {
        BusinessRecipients::default()
    }

    #[test]
    fn summaries() {
        let all = BusinessRecipients {
            exclude_selected: true,
            ..recipients()
        };
        assert_eq!(recipients_summary(&all), "All private chats");

        let except = BusinessRecipients {
            exclude_selected: true,
            select_contacts: true,
            chat_ids: vec![1, 2],
            ..recipients()
        };
        assert_eq!(
            recipients_summary(&except),
            "All private chats except contacts, 2 chosen chats"
        );

        let only = BusinessRecipients {
            select_new_chats: true,
            select_non_contacts: true,
            ..recipients()
        };
        assert_eq!(recipients_summary(&only), "Only new chats, non-contacts");
        assert_eq!(recipients_summary(&recipients()), "No chats");
    }

    #[test]
    fn local_dates_round_trip() {
        let timestamp = parse_local_date_time("2026-03-05 18:30").unwrap();
        assert_eq!(format_local_date_time(timestamp), "2026-03-05 18:30");
        assert_eq!(parse_local_date_time("2026-03-05T18:30"), Some(timestamp));
    }

    #[test]
    fn bad_dates_are_rejected() {
        assert_eq!(parse_local_date_time(""), None);
        assert_eq!(parse_local_date_time("2026-03-05"), None);
        assert_eq!(parse_local_date_time("2026-13-05 10:00"), None);
        assert_eq!(parse_local_date_time("2026-03-05 25:00"), None);
        assert_eq!(parse_local_date_time("2026-03-05-01 10:00"), None);
        assert_eq!(parse_local_date_time("tomorrow 10:00"), None);
    }
}

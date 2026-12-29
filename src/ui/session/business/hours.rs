//! Opening hours: the weekly editor and the packing of its days into
//! `businessOpeningHoursInterval`s.
//!
//! TDLib counts minutes of the week from Monday 00:00: an interval starts at
//! `0..7*24*60` and ends at `1..8*24*60` (an interval that starts on Sunday
//! may run into Monday). The editor works per day, with intervals in minutes
//! of that day; an interval that ends after midnight has an end above 1440.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use tdlib::types::BusinessOpeningHours;
use tdlib::types::BusinessOpeningHoursInterval;

use super::Nav;
use super::profile;
use super::report;

/// Minutes in a day.
pub(crate) const DAY: i32 = 24 * 60;
/// Minutes in a week.
pub(crate) const WEEK: i32 = 7 * DAY;

/// The intervals of one day, in minutes from that day's midnight; `None`
/// when the business is closed that day.
pub(crate) type DayHours = Option<Vec<(i32, i32)>>;

/// Why a day's text could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// Not of the form `HH:MM-HH:MM`.
    Syntax,
    /// The intervals of the day overlap.
    Overlap,
}

/// "9:30" → 570. Hours 0–24 (24:00 only as an end), minutes 0–59.
pub(crate) fn parse_time(text: &str) -> Option<i32> {
    let text = text.trim();
    let (hours, minutes) = match text.split_once([':', '.']) {
        Some((hours, minutes)) => (hours, minutes),
        None => (text, "0"),
    };
    if hours.is_empty() || hours.len() > 2 || minutes.len() > 2 || minutes.is_empty() {
        return None;
    }
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    if !(0..=24).contains(&hours) || !(0..60).contains(&minutes) || (hours == 24 && minutes != 0) {
        return None;
    }
    Some(hours * 60 + minutes)
}

/// 570 → "09:30"; minutes past midnight wrap ("26:00" is shown as "02:00").
pub(crate) fn format_time(minutes: i32) -> String {
    let minutes = minutes.rem_euclid(DAY);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Reads a day typed as "09:00-13:00, 14:00-18:00". An empty text means open
/// around the clock. An end at or before its start is taken as past midnight
/// ("22:00-02:00"). The result is sorted.
pub(crate) fn parse_day(text: &str) -> Result<Vec<(i32, i32)>, ParseError> {
    if text.trim().is_empty() {
        return Ok(vec![(0, DAY)]);
    }
    let mut intervals = Vec::new();
    for part in text.split([',', ';']) {
        let (start, end) = part.split_once(['-', '–', '—']).ok_or(ParseError::Syntax)?;
        let start = parse_time(start).ok_or(ParseError::Syntax)?;
        let mut end = parse_time(end).ok_or(ParseError::Syntax)?;
        if start >= DAY {
            return Err(ParseError::Syntax);
        }
        if end <= start {
            end += DAY;
        }
        intervals.push((start, end));
    }
    intervals.sort_unstable();
    if intervals.windows(2).any(|pair| pair[1].0 < pair[0].1) {
        return Err(ParseError::Overlap);
    }
    Ok(intervals)
}

/// The text of a day for the editor; empty for a day open around the clock.
pub(crate) fn format_day(intervals: &[(i32, i32)]) -> String {
    if intervals == [(0, DAY)] {
        return String::new();
    }
    intervals
        .iter()
        .map(|(start, end)| format!("{}-{}", format_time(*start), format_time(*end)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Packs the seven days (Monday first) into week intervals: sorted, with
/// touching and overlapping intervals merged, each within what the schema
/// allows.
pub(crate) fn pack_week(days: &[DayHours; 7]) -> Vec<BusinessOpeningHoursInterval> {
    let mut intervals: Vec<(i32, i32)> = Vec::new();
    for (day, hours) in days.iter().enumerate() {
        let offset = day as i32 * DAY;
        for (start, end) in hours.iter().flatten() {
            let start = (offset + (*start).clamp(0, DAY - 1)).min(WEEK - 1);
            let end = (offset + *end).clamp(start + 1, WEEK + DAY);
            intervals.push((start, end));
        }
    }
    intervals.sort_unstable();
    let mut merged: Vec<(i32, i32)> = Vec::new();
    for (start, end) in intervals {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
        .into_iter()
        .map(|(start_minute, end_minute)| BusinessOpeningHoursInterval {
            start_minute,
            end_minute,
        })
        .collect()
}

/// Splits week intervals back into days. An interval shorter than a day that
/// crosses one midnight stays with the day it starts on ("22:00-02:00");
/// longer ones are cut at each midnight.
pub(crate) fn unpack_week(intervals: &[BusinessOpeningHoursInterval]) -> [DayHours; 7] {
    let mut days: [DayHours; 7] = Default::default();
    let mut push = |day: i32, interval: (i32, i32)| {
        days[day.rem_euclid(7) as usize]
            .get_or_insert_with(Vec::new)
            .push(interval);
    };
    for interval in intervals {
        let mut start = interval.start_minute.max(0);
        let end = interval.end_minute;
        while start < end {
            let day = start / DAY;
            let day_start = day * DAY;
            let day_end = day_start + DAY;
            if end <= day_end {
                push(day, (start - day_start, end - day_start));
                break;
            }
            // Crosses midnight once and is shorter than a day: one interval.
            if end - start < DAY && start > day_start {
                push(day, (start - day_start, end - day_start));
                break;
            }
            push(day, (start - day_start, DAY));
            start = day_end;
        }
    }
    for day in days.iter_mut().flatten() {
        day.sort_unstable();
    }
    days
}

/// The weekday names, Monday first.
fn day_names() -> [String; 7] {
    [
        gettext("Monday"),
        gettext("Tuesday"),
        gettext("Wednesday"),
        gettext("Thursday"),
        gettext("Friday"),
        gettext("Saturday"),
        gettext("Sunday"),
    ]
}

struct DayRow {
    entry: adw::EntryRow,
    open: gtk::Switch,
}

/// The opening hours editor.
pub(super) fn opening_hours_page(
    nav: &Nav,
    current: Option<BusinessOpeningHours>,
) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Opening Hours"));
    let days = current
        .as_ref()
        .map(|hours| unpack_week(&hours.opening_hours))
        .unwrap_or_default();
    let current_time_zone = current
        .as_ref()
        .map(|hours| hours.time_zone_id.clone())
        .unwrap_or_default();

    let group = profile::group(&prefs, &gettext("Week"));
    group.set_description(Some(&gettext(
        "Type the hours of a day as 09:00-13:00, 14:00-18:00. Leave the field empty for a day that is open around the clock, and switch off the days the business is closed.",
    )));
    let rows: Rc<Vec<DayRow>> = Rc::new(
        day_names()
            .iter()
            .zip(&days)
            .map(|(name, hours)| {
                let entry = adw::EntryRow::builder().title(name.as_str()).build();
                let open = gtk::Switch::builder()
                    .valign(gtk::Align::Center)
                    .active(hours.is_some())
                    .tooltip_text(gettext("Open on this day"))
                    .build();
                if let Some(hours) = hours {
                    entry.set_text(&format_day(hours));
                }
                entry.add_suffix(&open);
                entry.connect_changed(|entry| match parse_day(&entry.text()) {
                    Ok(_) => entry.remove_css_class("error"),
                    Err(_) => entry.add_css_class("error"),
                });
                group.add(&entry);
                DayRow { entry, open }
            })
            .collect(),
    );

    // Time zone.
    let zone_group = profile::group(&prefs, &gettext("Time Zone"));
    let zone_row = adw::ComboRow::builder()
        .title(gettext("Time Zone"))
        .enable_search(true)
        .build();
    zone_group.add(&zone_row);
    let zone_ids: Rc<std::cell::RefCell<Vec<String>>> = Default::default();
    let client_id = nav.client_id();
    nav.run({
        let zone_row = zone_row.downgrade();
        let zone_ids = zone_ids.clone();
        async move {
            let tdlib::enums::TimeZones::TimeZones(data) =
                tdlib::functions::get_time_zones(client_id).await?;
            let Some(zone_row) = zone_row.upgrade() else {
                return Ok(());
            };
            let wanted = if current_time_zone.is_empty() {
                gtk::glib::TimeZone::local().identifier().to_string()
            } else {
                current_time_zone
            };
            let labels: Vec<String> = data
                .time_zones
                .iter()
                .map(|zone| format!("{} ({})", zone.name, utc_offset_text(zone.utc_time_offset)))
                .collect();
            let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
            zone_row.set_model(Some(&gtk::StringList::new(&labels)));
            if let Some(index) = data.time_zones.iter().position(|zone| zone.id == wanted) {
                zone_row.set_selected(index as u32);
            }
            zone_ids.replace(data.time_zones.into_iter().map(|zone| zone.id).collect());
            Ok(())
        }
    });

    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        let rows = rows.clone();
        let zone_ids = zone_ids.clone();
        move |_| {
            let mut days: [DayHours; 7] = Default::default();
            for (day, row) in days.iter_mut().zip(rows.iter()) {
                if !row.open.is_active() {
                    continue;
                }
                match parse_day(&row.entry.text()) {
                    Ok(hours) => *day = Some(hours),
                    Err(ParseError::Syntax) => {
                        nav.toast(&gettext("Write the hours as 09:00-18:00"));
                        row.entry.grab_focus();
                        return;
                    }
                    Err(ParseError::Overlap) => {
                        nav.toast(&gettext("The hours of a day must not overlap"));
                        row.entry.grab_focus();
                        return;
                    }
                }
            }
            let opening_hours = pack_week(&days);
            let Some(time_zone_id) = zone_ids.borrow().get(zone_row.selected() as usize).cloned()
            else {
                nav.toast(&gettext("Choose a time zone"));
                return;
            };
            // No open day at all means no opening hours.
            let value = (!opening_hours.is_empty()).then_some(BusinessOpeningHours {
                time_zone_id,
                opening_hours,
            });
            set_opening_hours(&nav, value);
        }
    });

    let actions = adw::PreferencesGroup::new();
    let remove = profile::button_row(&gettext("Remove Opening Hours"), true);
    remove.set_visible(current.is_some());
    remove.connect_activated({
        let nav = nav.clone();
        move |_| set_opening_hours(&nav, None)
    });
    actions.add(&remove);
    prefs.add(&actions);

    page
}

fn set_opening_hours(nav: &Nav, value: Option<BusinessOpeningHours>) {
    let client_id = nav.client_id();
    let nav = nav.clone();
    gtk::glib::spawn_future_local(async move {
        match tdlib::functions::set_business_opening_hours(value, client_id).await {
            Ok(()) => {
                nav.toast(&gettext("Opening hours saved"));
                nav.pop();
            }
            Err(e) => report(&nav, &e),
        }
    });
}

/// "UTC+03:00" for an offset in seconds.
pub(crate) fn utc_offset_text(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.abs() / 60;
    format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval(start_minute: i32, end_minute: i32) -> BusinessOpeningHoursInterval {
        BusinessOpeningHoursInterval {
            start_minute,
            end_minute,
        }
    }

    fn week(days: [&str; 7]) -> [DayHours; 7] {
        days.map(|text| (text != "closed").then(|| parse_day(text).unwrap()))
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("9:30"), Some(570));
        assert_eq!(parse_time("09.05"), Some(545));
        assert_eq!(parse_time(" 18 "), Some(1080));
        assert_eq!(parse_time("24:00"), Some(1440));
        assert_eq!(parse_time("24:01"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("abc"), None);
        assert_eq!(parse_time(""), None);
        assert_eq!(format_time(570), "09:30");
        assert_eq!(format_time(1560), "02:00");
    }

    #[test]
    fn days_are_parsed_and_sorted() {
        assert_eq!(
            parse_day("14:00-18:00, 09:00-13:00"),
            Ok(vec![(540, 780), (840, 1080)])
        );
        assert_eq!(parse_day(""), Ok(vec![(0, DAY)]));
        assert_eq!(parse_day("00:00-24:00"), Ok(vec![(0, DAY)]));
        // Past midnight.
        assert_eq!(parse_day("22:00-02:00"), Ok(vec![(1320, 1560)]));
        assert_eq!(parse_day("9-18"), Ok(vec![(540, 1080)]));
    }

    #[test]
    fn bad_days_are_rejected() {
        assert_eq!(parse_day("09:00"), Err(ParseError::Syntax));
        assert_eq!(parse_day("nine-five"), Err(ParseError::Syntax));
        assert_eq!(parse_day("24:00-25:00"), Err(ParseError::Syntax));
        assert_eq!(
            parse_day("09:00-13:00, 12:00-18:00"),
            Err(ParseError::Overlap)
        );
    }

    #[test]
    fn day_text_round_trips() {
        for text in ["09:00-13:00, 14:00-18:00", "22:00-02:00", ""] {
            assert_eq!(format_day(&parse_day(text).unwrap()), text);
        }
    }

    #[test]
    fn days_are_offset_into_the_week() {
        let packed = pack_week(&week([
            "09:00-18:00",
            "closed",
            "10:00-12:00, 13:00-15:00",
            "closed",
            "closed",
            "closed",
            "closed",
        ]));
        assert_eq!(
            packed,
            [
                interval(540, 1080),
                interval(2 * DAY + 600, 2 * DAY + 720),
                interval(2 * DAY + 780, 2 * DAY + 900),
            ]
        );
    }

    #[test]
    fn touching_days_merge() {
        // Open around the clock on Monday and Tuesday: one two-day interval.
        let packed = pack_week(&week([
            "", "", "closed", "closed", "closed", "closed", "closed",
        ]));
        assert_eq!(packed, [interval(0, 2 * DAY)]);
        // The whole week.
        assert_eq!(pack_week(&week([""; 7])), [interval(0, WEEK)]);
    }

    #[test]
    fn sunday_night_runs_into_monday() {
        let packed = pack_week(&week([
            "closed",
            "closed",
            "closed",
            "closed",
            "closed",
            "closed",
            "22:00-02:00",
        ]));
        assert_eq!(packed, [interval(6 * DAY + 1320, WEEK + 120)]);
        assert!(packed[0].end_minute <= 8 * DAY);
    }

    #[test]
    fn a_closed_week_packs_to_nothing() {
        assert!(pack_week(&week(["closed"; 7])).is_empty());
    }

    #[test]
    fn unpacking_restores_the_days() {
        for days in [
            week([
                "09:00-18:00",
                "closed",
                "10:00-12:00, 13:00-15:00",
                "closed",
                "22:00-02:00",
                "closed",
                "closed",
            ]),
            week(["", "", "closed", "closed", "closed", "closed", "closed"]),
            week([""; 7]),
            week(["closed"; 7]),
            week([
                "closed",
                "closed",
                "closed",
                "closed",
                "closed",
                "closed",
                "22:00-02:00",
            ]),
        ] {
            assert_eq!(unpack_week(&pack_week(&days)), days);
        }
    }

    #[test]
    fn utc_offsets() {
        assert_eq!(utc_offset_text(0), "UTC+00:00");
        assert_eq!(utc_offset_text(3 * 3600), "UTC+03:00");
        assert_eq!(utc_offset_text(-(9 * 3600 + 1800)), "UTC-09:30");
    }
}

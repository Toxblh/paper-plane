//! Date and time picker for scheduled messages.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::form_dialog;
use crate::utils::compose::ScheduleError;
use crate::utils::compose::default_schedule_date;
use crate::utils::compose::validate_schedule_date;

/// Asks for a send date; `on_chosen` receives the Unix time once a valid
/// date in the future (at most a year ahead) is confirmed. `initial` preselects
/// a date (rescheduling); otherwise the picker opens on the next five-minute
/// mark.
pub(crate) fn present(
    parent: &impl IsA<gtk::Widget>,
    initial: Option<i32>,
    on_chosen: impl Fn(i32) + 'static,
) {
    let form = form_dialog(&gettext("Schedule Message"), &gettext("_Schedule"));

    let now = glib::DateTime::now_local().unwrap();
    let start = initial
        .map(i64::from)
        .filter(|date| *date > now.to_unix())
        .unwrap_or_else(|| default_schedule_date(now.to_unix()));
    let start = glib::DateTime::from_unix_local(start).unwrap_or(now);

    let calendar = gtk::Calendar::builder()
        .halign(gtk::Align::Center)
        .css_classes(["card"])
        .build();
    // `set_date` replaces this only from GTK 4.20; the minimum here is 4.16.
    #[allow(deprecated)]
    calendar.select_day(&start);
    let date_group = adw::PreferencesGroup::new();
    date_group.add(&calendar);
    form.page.add(&date_group);

    let time_group = adw::PreferencesGroup::new();
    let hour = adw::SpinRow::with_range(0.0, 23.0, 1.0);
    hour.set_title(&gettext("Hour"));
    hour.set_wrap(true);
    hour.set_value(f64::from(start.hour()));
    let minute = adw::SpinRow::with_range(0.0, 59.0, 1.0);
    minute.set_title(&gettext("Minute"));
    minute.set_wrap(true);
    minute.set_value(f64::from(start.minute()));
    time_group.add(&hour);
    time_group.add(&minute);
    form.page.add(&time_group);

    let dialog = form.dialog.clone();
    let toasts = form.toasts.clone();
    form.accept.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        calendar,
        #[weak]
        hour,
        #[weak]
        minute,
        move |_| {
            let day = calendar.date();
            // Local wall-clock time; GLib resolves the UTC offset in force on
            // that day, so a date across a DST change lands on the right hour.
            let chosen = glib::DateTime::from_local(
                day.year(),
                day.month(),
                day.day_of_month(),
                hour.value() as i32,
                minute.value() as i32,
                0.0,
            )
            .map(|date| date.to_unix());
            let now = glib::DateTime::now_local().unwrap().to_unix();
            match chosen
                .map_err(|_| ScheduleError::InPast)
                .and_then(|date| validate_schedule_date(date, now))
            {
                Ok(date) => {
                    on_chosen(date);
                    dialog.close();
                }
                Err(ScheduleError::InPast) => {
                    toasts.add_toast(adw::Toast::new(&gettext("Choose a time in the future")))
                }
                Err(ScheduleError::TooFar) => toasts.add_toast(adw::Toast::new(&gettext(
                    "Messages can be scheduled up to a year ahead",
                ))),
            }
        }
    ));

    form.dialog.present(Some(parent));
}

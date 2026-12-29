//! Dialogs and popups of the composer (stage 3 of the roadmap, "sending"):
//! poll and checklist creation, location picker, schedule picker, the list
//! of scheduled messages, inline bot results and the voice recorder.
//!
//! These are built in code on top of libadwaita rows rather than from
//! Blueprint templates: each is a short form whose rows depend on the chat
//! (quiz mode, forced anonymity, option limits), which reads more directly
//! as code than as a template plus the same amount of wiring.

pub(crate) mod checklist_dialog;
pub(crate) mod inline_results;
pub(crate) mod location_dialog;
pub(crate) mod poll_dialog;
pub(crate) mod schedule_dialog;
pub(crate) mod scheduled_dialog;
pub(crate) mod voice_recorder;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

/// The shell shared by the composer's form dialogs: a header with Cancel and
/// an accept button over a preferences page.
pub(crate) struct FormDialog {
    pub(crate) dialog: adw::Dialog,
    pub(crate) page: adw::PreferencesPage,
    pub(crate) accept: gtk::Button,
    pub(crate) toasts: adw::ToastOverlay,
}

pub(crate) fn form_dialog(title: &str, accept_label: &str) -> FormDialog {
    let cancel = gtk::Button::with_mnemonic(&gettext("_Cancel"));
    let accept = gtk::Button::builder()
        .label(accept_label)
        .use_underline(true)
        .css_classes(["suggested-action"])
        .build();
    // Loose centring: at 360 px a strictly centred title only gets what is
    // left of twice the wider button ("Schedule Mes…").
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .centering_policy(adw::CenteringPolicy::Loose)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&accept);

    let page = adw::PreferencesPage::new();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&page));

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));

    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(440)
        .child(&view)
        .build();
    cancel.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));

    FormDialog {
        dialog,
        page,
        accept,
        toasts,
    }
}

/// A list of text rows that grows as the last row is filled, up to `max`
/// rows: the answer options of a poll and the tasks of a checklist.
pub(crate) struct GrowingRows {
    group: adw::PreferencesGroup,
    rows: std::rc::Rc<std::cell::RefCell<Vec<adw::EntryRow>>>,
    /// Radio buttons in front of the rows (the correct quiz answer).
    checks: std::rc::Rc<std::cell::RefCell<Vec<gtk::CheckButton>>>,
    row_title: String,
    min: usize,
    max: usize,
    max_length: i32,
}

impl GrowingRows {
    pub(crate) fn new(
        group: &adw::PreferencesGroup,
        row_title: &str,
        min: usize,
        max: usize,
        max_length: i32,
    ) -> std::rc::Rc<Self> {
        let rows = std::rc::Rc::new(Self {
            group: group.clone(),
            rows: Default::default(),
            checks: Default::default(),
            row_title: row_title.to_owned(),
            min,
            max,
            max_length,
        });
        for _ in 0..min {
            Self::add_row(&rows);
        }
        rows
    }

    fn add_row(this: &std::rc::Rc<Self>) {
        if this.rows.borrow().len() >= this.max {
            return;
        }
        let row = adw::EntryRow::builder()
            .title(&this.row_title)
            .max_length(this.max_length)
            .build();

        let check = gtk::CheckButton::builder()
            .valign(gtk::Align::Center)
            .visible(this.checks_visible())
            .tooltip_text(gettext("Correct Answer"))
            .build();
        if let Some(first) = this.checks.borrow().first() {
            check.set_group(Some(first));
        }
        row.add_prefix(&check);

        let remove = gtk::Button::builder()
            .icon_name("big-x-symbolic")
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Remove"))
            .css_classes(["flat", "circular"])
            .build();
        row.add_suffix(&remove);
        remove.connect_clicked(clone!(
            #[weak]
            this,
            #[weak]
            row,
            move |_| this.remove_row(&row)
        ));

        // Typing into the last row opens the next one.
        row.connect_changed(clone!(
            #[weak]
            this,
            move |row| {
                let is_last = this.rows.borrow().last() == Some(row);
                if is_last && !row.text().trim().is_empty() {
                    Self::add_row(&this);
                }
            }
        ));

        this.group.add(&row);
        this.rows.borrow_mut().push(row);
        this.checks.borrow_mut().push(check);
    }

    fn remove_row(&self, row: &adw::EntryRow) {
        let Some(index) = self.rows.borrow().iter().position(|r| r == row) else {
            return;
        };
        if self.rows.borrow().len() <= self.min {
            row.set_text("");
            return;
        }
        self.group.remove(row);
        self.rows.borrow_mut().remove(index);
        self.checks.borrow_mut().remove(index);
    }

    fn checks_visible(&self) -> bool {
        self.checks
            .borrow()
            .first()
            .is_some_and(|check| check.is_visible())
    }

    /// Shows or hides the radio buttons in front of the rows.
    pub(crate) fn set_checks_visible(&self, visible: bool) {
        for check in self.checks.borrow().iter() {
            check.set_visible(visible);
        }
    }

    /// The text of every row, in order, including blank ones.
    pub(crate) fn texts(&self) -> Vec<String> {
        self.rows
            .borrow()
            .iter()
            .map(|row| row.text().to_string())
            .collect()
    }

    /// Index of the row whose radio button is active.
    pub(crate) fn checked(&self) -> Option<usize> {
        self.checks.borrow().iter().position(|c| c.is_active())
    }
}

/// Plain text as `formattedText` without entities.
pub(crate) fn plain(text: &str) -> tdlib::types::FormattedText {
    tdlib::types::FormattedText {
        text: text.to_owned(),
        entities: Vec::new(),
    }
}

//! The in-chat search panel: a paged result list, previous/next navigation
//! with a counter, and filters by message type, sender and date.
//!
//! The entry, the close button and the result list come from the template;
//! everything else is built here so the template stays untouched. Reference
//! behaviour: Android `ChatActivity` search (`MediaDataController.searchMessagesInChat`)
//! and iOS `ChatSearchNavigationContentNode`.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatHistory;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::sidebar::timestamp_text;
use crate::utils;

/// Messages fetched per page.
const PAGE_SIZE: i32 = 50;
/// Members offered by the sender picker per query.
const SENDER_LIMIT: i32 = 30;

/// The message-type filters of the drop-down, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeFilter {
    All,
    Photos,
    Videos,
    Files,
    Links,
    Music,
    Voice,
    Gifs,
    Mentions,
    Pinned,
    Media,
    VideoMessages,
    Polls,
    ChatPhotos,
    FailedToSend,
}

impl TypeFilter {
    const ALL: [TypeFilter; 15] = [
        TypeFilter::All,
        TypeFilter::Photos,
        TypeFilter::Videos,
        TypeFilter::Files,
        TypeFilter::Links,
        TypeFilter::Music,
        TypeFilter::Voice,
        TypeFilter::Gifs,
        TypeFilter::Mentions,
        TypeFilter::Pinned,
        TypeFilter::Media,
        TypeFilter::VideoMessages,
        TypeFilter::Polls,
        TypeFilter::ChatPhotos,
        TypeFilter::FailedToSend,
    ];

    fn label(self) -> String {
        match self {
            TypeFilter::All => gettext("All Messages"),
            TypeFilter::Photos => gettext("Photos"),
            TypeFilter::Videos => gettext("Videos"),
            TypeFilter::Files => gettext("Files"),
            TypeFilter::Links => gettext("Links"),
            TypeFilter::Music => gettext("Music"),
            TypeFilter::Voice => gettext("Voice Messages"),
            TypeFilter::Gifs => gettext("GIFs"),
            TypeFilter::Mentions => gettext("Mentions"),
            TypeFilter::Pinned => gettext("Pinned Messages"),
            TypeFilter::Media => gettext("Photos and Videos"),
            TypeFilter::VideoMessages => gettext("Video Messages"),
            TypeFilter::Polls => gettext("Polls"),
            TypeFilter::ChatPhotos => gettext("Chat Photos"),
            TypeFilter::FailedToSend => gettext("Failed to Send"),
        }
    }

    fn td_filter(self) -> Option<tdlib::enums::SearchMessagesFilter> {
        use tdlib::enums::SearchMessagesFilter;
        match self {
            TypeFilter::All => None,
            TypeFilter::Photos => Some(SearchMessagesFilter::Photo),
            TypeFilter::Videos => Some(SearchMessagesFilter::Video),
            TypeFilter::Files => Some(SearchMessagesFilter::Document),
            TypeFilter::Links => Some(SearchMessagesFilter::Url),
            TypeFilter::Music => Some(SearchMessagesFilter::Audio),
            TypeFilter::Voice => Some(SearchMessagesFilter::VoiceNote),
            TypeFilter::Gifs => Some(SearchMessagesFilter::Animation),
            TypeFilter::Mentions => Some(SearchMessagesFilter::Mention),
            TypeFilter::Pinned => Some(SearchMessagesFilter::Pinned),
            TypeFilter::Media => Some(SearchMessagesFilter::PhotoAndVideo),
            TypeFilter::VideoMessages => Some(SearchMessagesFilter::VideoNote),
            TypeFilter::Polls => Some(SearchMessagesFilter::Poll),
            TypeFilter::ChatPhotos => Some(SearchMessagesFilter::ChatPhoto),
            TypeFilter::FailedToSend => Some(SearchMessagesFilter::FailedToSend),
        }
    }

    /// The filter for `getChatMessageCalendar`, which rejects the unfiltered
    /// search and the mention filter: the calendar then marks the days that
    /// have photos or videos, the usual "media calendar".
    fn calendar_filter(self) -> tdlib::enums::SearchMessagesFilter {
        use tdlib::enums::SearchMessagesFilter;
        match self {
            TypeFilter::All | TypeFilter::Mentions => SearchMessagesFilter::PhotoAndVideo,
            TypeFilter::Photos
            | TypeFilter::Videos
            | TypeFilter::Files
            | TypeFilter::Links
            | TypeFilter::Music
            | TypeFilter::Voice
            | TypeFilter::Gifs
            | TypeFilter::Pinned
            | TypeFilter::Media
            | TypeFilter::VideoMessages
            | TypeFilter::Polls
            | TypeFilter::ChatPhotos
            | TypeFilter::FailedToSend => self
                .td_filter()
                .unwrap_or(SearchMessagesFilter::PhotoAndVideo),
        }
    }
}

/// Where a step from `current` lands in a newest-first result list of `loaded`
/// hits. `older` moves down the list (towards older messages); the first step
/// lands on the newest hit.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    /// Show the hit at this index.
    To(u32),
    /// The next hit is not loaded yet: fetch a page, then show this index.
    LoadThen(u32),
    /// Already at the end.
    Stay,
}

fn step(current: Option<u32>, loaded: u32, has_more: bool, older: bool) -> Step {
    let target = match (current, older) {
        (None, _) => 0,
        (Some(index), true) => index + 1,
        (Some(0), false) => return Step::Stay,
        (Some(index), false) => index - 1,
    };
    if target < loaded {
        Step::To(target)
    } else if has_more {
        Step::LoadThen(target)
    } else {
        Step::Stay
    }
}

/// The days of `year`/`month` (local time) that the calendar days name, for
/// marking in the date picker. `dates` are Unix timestamps of one message of
/// each day, as `getChatMessageCalendar` returns them.
fn days_in_month(dates: &[i32], year: i32, month: i32) -> Vec<u32> {
    let mut days: Vec<u32> = dates
        .iter()
        .filter_map(|date| {
            let local = glib::DateTime::from_unix_local(*date as i64).ok()?;
            (local.year() == year && local.month() == month).then(|| local.day_of_month() as u32)
        })
        .collect();
    days.sort_unstable();
    days.dedup();
    days
}

/// Whether the calendar has to page further back to cover `year`/`month`:
/// true while the oldest known day is still inside or after that month.
fn calendar_needs_older(oldest_date: Option<i32>, year: i32, month: i32) -> bool {
    let Some(oldest) = oldest_date else {
        return false;
    };
    let Ok(month_start) = glib::DateTime::from_local(year, month, 1, 0, 0, 0.0) else {
        return false;
    };
    oldest as i64 >= month_start.to_unix()
}

/// How many `getChatMessageCalendar` pages one month view may ask for.
const CALENDAR_MAX_PAGES: usize = 6;

/// The widgets added to the template's search bar.
#[derive(Debug)]
struct Widgets {
    counter: gtk::Label,
    older_button: gtk::Button,
    newer_button: gtk::Button,
    type_dropdown: gtk::DropDown,
    sender_button: gtk::MenuButton,
    sender_entry: gtk::SearchEntry,
    sender_list: gtk::ListBox,
    list_toggle: gtk::ToggleButton,
    results_scroller: gtk::ScrolledWindow,
    /// The counter with the previous and next buttons: beside the entry on a
    /// wide window, on a row of its own under it on a narrow one, where the
    /// three together left the entry about 60 px.
    nav: gtk::Box,
    /// The filter row (type, sender, date, list toggle): under the entry on
    /// a wide window, inside `filters_popover` on a narrow one.
    tools: gtk::Box,
    /// The one button the filters fold behind on a narrow window.
    filters_button: gtk::MenuButton,
    filters_popover: gtk::Popover,
}

/// State of the in-chat search owned by `ChatHistory`.
#[derive(Debug, Default)]
pub(super) struct SearchState {
    widgets: OnceCell<Widgets>,
    /// The sender the results are restricted to, with its display name.
    sender: RefCell<Option<(tdlib::enums::MessageSender, String)>>,
    /// Senders listed by the picker, aligned with its rows (after the
    /// leading "Anyone" row).
    sender_choices: RefCell<Vec<(tdlib::enums::MessageSender, String)>>,
    /// Invalidates member lookups superseded by a newer picker query.
    sender_generation: Cell<u64>,
    /// Total number of hits TDLib reported for the query.
    total: Cell<i32>,
    /// `from_message_id` of the next page; 0 once everything is loaded.
    next_from_message_id: Cell<i64>,
    loading: Cell<bool>,
    /// Index (in the result store) of the hit currently shown.
    current: Cell<Option<u32>>,
}

impl ChatHistory {
    /// Wires the in-chat search panel: result rows, debounced query, paging,
    /// navigation, filters and the close affordances.
    pub(super) fn setup_search(&self) {
        let imp = self.imp();
        let store = gio::ListStore::new::<model::Message>();
        imp.search_results_view
            .set_model(Some(&gtk::NoSelection::new(Some(store.clone()))));
        imp.search_results_view.set_single_click_activate(true);
        imp.search_store.set(store).unwrap();

        imp.search_factory.connect_setup(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let snippet = gtk::Label::builder()
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .xalign(0.0)
                .build();
            snippet.add_css_class("small-body");
            let sender = gtk::Label::builder()
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            sender.add_css_class("caption");
            sender.add_css_class("accent");
            let date = gtk::Label::builder().build();
            date.add_css_class("caption");
            date.add_css_class("dim-label");
            let head = gtk::Box::builder().spacing(6).build();
            head.append(&sender);
            head.append(&gtk::Separator::new(gtk::Orientation::Vertical));
            head.append(&date);
            let row = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build();
            row.append(&head);
            row.append(&snippet);
            item.set_child(Some(&row));
        });
        imp.search_factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(row) = item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            let Some(message) = item.item().and_downcast::<model::Message>() else {
                return;
            };
            // Row layout: [head=[sender, separator, date], snippet].
            let Some(head) = row.first_child().and_downcast::<gtk::Box>() else {
                return;
            };
            let Some(sender) = head.first_child().and_downcast::<gtk::Label>() else {
                return;
            };
            let Some(date) = head.last_child().and_downcast::<gtk::Label>() else {
                return;
            };
            let Some(snippet) = row.last_child().and_downcast::<gtk::Label>() else {
                return;
            };
            sender.set_label(&strings::message_sender(&message.sender(), true));
            date.set_label(&timestamp_text(message.date() as i64));
            snippet.set_text(&strings::message_content(&message));
        });

        self.build_search_widgets();

        imp.search_entry.connect_search_changed(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.schedule_search()
        ));
        // Enter steps through the hits, newest first.
        imp.search_entry.connect_activate(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.search_step(true)
        ));
        imp.search_close_button.connect_clicked(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| {
                hist.close_search();
            }
        ));
        imp.search_results_view.connect_activate(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_, position| hist.show_search_hit(position, true)
        ));
    }

    /// Builds the navigation and filter controls and inserts them into the
    /// template's search bar.
    fn build_search_widgets(&self) {
        let imp = self.imp();

        // --- Navigation: counter, older, newer (next to the entry) ---
        let counter = gtk::Label::new(None);
        counter.add_css_class("caption");
        counter.add_css_class("dim-label");
        counter.add_css_class("numeric");
        let older_button = gtk::Button::builder()
            .icon_name("go-up-symbolic")
            .tooltip_text(gettext("Previous Result"))
            .sensitive(false)
            .build();
        older_button.add_css_class("flat");
        older_button.connect_clicked(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.search_step(true)
        ));
        let newer_button = gtk::Button::builder()
            .icon_name("go-down-symbolic")
            .tooltip_text(gettext("Next Result"))
            .sensitive(false)
            .build();
        newer_button.add_css_class("flat");
        newer_button.connect_clicked(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.search_step(false)
        ));
        // One group, so that a narrow window can move it to a row of its
        // own (`place_search_tools`).
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        nav.append(&counter);
        nav.append(&older_button);
        nav.append(&newer_button);
        if let Some(entry_row) = imp.search_entry.parent().and_downcast::<gtk::Box>() {
            let entry = imp.search_entry.get();
            entry_row.insert_child_after(&nav, Some(&entry));
        }

        // --- Filters: type, sender, date, and the result-list toggle ---
        let labels: Vec<String> = TypeFilter::ALL.iter().map(|filter| filter.label()).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let type_dropdown = gtk::DropDown::from_strings(&labels);
        type_dropdown.set_tooltip_text(Some(&gettext("Message Type")));
        type_dropdown.connect_selected_notify(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.run_search()
        ));

        let sender_entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Search Members"))
            .build();
        let sender_list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        let sender_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        sender_box.append(&sender_entry);
        sender_box.append(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .min_content_width(260)
                .max_content_height(320)
                .propagate_natural_height(true)
                .child(&sender_list)
                .build(),
        );
        let sender_popover = gtk::Popover::builder().child(&sender_box).build();
        let sender_button = gtk::MenuButton::builder()
            .label(gettext("From…"))
            .tooltip_text(gettext("Filter by Sender"))
            .popover(&sender_popover)
            .build();
        sender_popover.connect_show(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.load_search_senders()
        ));
        sender_entry.connect_search_changed(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.load_search_senders()
        ));
        sender_list.connect_row_activated(clone!(
            #[weak(rename_to = hist)]
            self,
            #[weak]
            sender_popover,
            move |_, row| {
                sender_popover.popdown();
                hist.pick_search_sender(row.index());
            }
        ));

        let calendar = gtk::Calendar::new();
        let jump_button = gtk::Button::with_label(&gettext("Jump to Date"));
        jump_button.add_css_class("suggested-action");
        let date_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        date_box.append(&calendar);
        date_box.append(&jump_button);
        let date_popover = gtk::Popover::builder().child(&date_box).build();
        let date_button = gtk::MenuButton::builder()
            .icon_name("x-office-calendar-symbolic")
            .tooltip_text(gettext("Jump to Date"))
            .popover(&date_popover)
            .build();
        // Mark the days that have messages of the selected type
        // (`getChatMessageCalendar`), for the month on screen.
        date_popover.connect_show(clone!(
            #[weak(rename_to = hist)]
            self,
            #[weak]
            calendar,
            move |_| hist.mark_calendar_days(&calendar)
        ));
        for property in ["month", "year"] {
            calendar.connect_notify_local(
                Some(property),
                clone!(
                    #[weak(rename_to = hist)]
                    self,
                    move |calendar, _| {
                        if calendar.is_mapped() {
                            hist.mark_calendar_days(calendar);
                        }
                    }
                ),
            );
        }
        jump_button.connect_clicked(clone!(
            #[weak(rename_to = hist)]
            self,
            #[weak]
            calendar,
            #[weak]
            date_popover,
            move |_| {
                date_popover.popdown();
                hist.jump_to_date(&calendar.date());
            }
        ));

        let list_toggle = gtk::ToggleButton::builder()
            .icon_name("view-list-symbolic")
            .tooltip_text(gettext("Show Results as a List"))
            .active(true)
            .build();

        let spacer = gtk::Box::builder().hexpand(true).build();
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        tools.append(&type_dropdown);
        tools.append(&sender_button);
        tools.append(&spacer);
        tools.append(&date_button);
        tools.append(&list_toggle);
        let entry_row = imp.search_entry.parent();
        imp.search_bar.insert_child_after(&tools, entry_row.as_ref());

        // On a narrow window the filter row takes 40 px of a chat that the
        // keyboard already halves: it folds behind one button of the entry
        // row instead (`place_search_tools`).
        let filters_popover = gtk::Popover::new();
        let filters_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("Search Filters"))
            .popover(&filters_popover)
            .visible(false)
            .css_classes(["flat"])
            .build();
        if let Some(entry_row) = entry_row.and_downcast_ref::<gtk::Box>() {
            entry_row.insert_child_after(&filters_button, Some(&nav));
        }
        self.connect_notify_local(Some("compact"), |hist, _| hist.place_search_tools());

        // The template wraps the result list in a scrolled window: page on
        // reaching its end, and let the toggle fold it away.
        let results_scroller = imp
            .search_results_view
            .parent()
            .and_downcast::<gtk::ScrolledWindow>()
            .unwrap_or_default();
        results_scroller.connect_edge_reached(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_, position| {
                if position == gtk::PositionType::Bottom {
                    hist.load_search_page(None);
                }
            }
        ));
        list_toggle.connect_toggled(clone!(
            #[weak(rename_to = hist)]
            self,
            move |_| hist.update_search_ui()
        ));

        let widgets = Widgets {
            nav,
            counter,
            older_button,
            newer_button,
            type_dropdown,
            sender_button,
            sender_entry,
            sender_list,
            list_toggle,
            results_scroller,
            tools,
            filters_button,
            filters_popover,
        };
        if imp.search_state.widgets.set(widgets).is_err() {
            log::warn!("The in-chat search was set up twice");
        }
        self.place_search_tools();
    }

    /// Puts the filter row where the window width wants it: under the search
    /// entry, or (compact) inside the popover of the one filters button.
    fn place_search_tools(&self) {
        let imp = self.imp();
        let Some(widgets) = imp.search_state.widgets.get() else {
            return;
        };
        let compact = imp.compact.get();
        let folded = widgets.filters_popover.child().is_some();
        if compact != folded {
            if compact {
                imp.search_bar.remove(&widgets.tools);
                widgets.filters_popover.set_child(Some(&widgets.tools));
            } else {
                widgets.filters_popover.popdown();
                widgets.filters_popover.set_child(gtk::Widget::NONE);
                let entry_row = imp.search_entry.parent();
                imp.search_bar
                    .insert_child_after(&widgets.tools, entry_row.as_ref());
            }
        }
        widgets.filters_button.set_visible(compact);

        let entry_row = imp.search_entry.parent().and_downcast::<gtk::Box>();
        let nav_in_entry_row = widgets.nav.parent().as_ref()
            == entry_row.as_ref().map(|row| row.upcast_ref::<gtk::Widget>());
        if let Some(entry_row) = entry_row
            && compact == nav_in_entry_row
        {
            if compact {
                entry_row.remove(&widgets.nav);
                imp.search_bar
                    .insert_child_after(&widgets.nav, Some(&entry_row));
            } else {
                imp.search_bar.remove(&widgets.nav);
                entry_row.insert_child_after(&widgets.nav, Some(&imp.search_entry.get()));
            }
            // On its own row the counter takes the room before the buttons.
            widgets.counter.set_hexpand(compact);
            widgets.counter.set_xalign(if compact { 0.0 } else { 0.5 });
        }
        self.update_search_ui();
    }

    pub(super) fn open_search(&self) {
        let imp = self.imp();
        // Filtering by sender only makes sense where several people write.
        let multi_sender = self.chat().is_some_and(|chat| match chat.chat_type() {
            model::ChatType::BasicGroup(_) => true,
            model::ChatType::Supergroup(group) => !group.is_channel(),
            model::ChatType::Private(_) | model::ChatType::Secret(_) => false,
        });
        if let Some(widgets) = imp.search_state.widgets.get() {
            widgets.sender_button.set_visible(multi_sender);
        }
        imp.search_bar.set_visible(true);
        self.update_pinned_bar_slot();
        self.update_search_ui();
        imp.search_entry.grab_focus();
    }

    /// Hides the panel and clears its state. Returns whether it was open
    /// (the Escape ladder rung).
    pub(crate) fn close_search(&self) -> bool {
        let imp = self.imp();
        if !imp.search_bar.is_visible() {
            return false;
        }
        imp.search_bar.set_visible(false);
        self.update_pinned_bar_slot();
        if let Some(old) = imp.search_debounce.take() {
            old.remove();
        }

        // Reset the filters without each reset starting a search: bumping
        // the generation afterwards drops whatever they kicked off.
        let state = &imp.search_state;
        state.sender.replace(None);
        if let Some(widgets) = state.widgets.get() {
            widgets.type_dropdown.set_selected(0);
            widgets.sender_button.set_label(&gettext("From…"));
            widgets.sender_entry.set_text("");
            widgets.list_toggle.set_active(true);
        }
        imp.search_entry.set_text("");
        if let Some(old) = imp.search_debounce.take() {
            old.remove();
        }
        self.reset_search_results();
        true
    }

    /// Drops the current results and invalidates requests in flight.
    fn reset_search_results(&self) {
        let imp = self.imp();
        imp.search_generation.set(imp.search_generation.get() + 1);
        let state = &imp.search_state;
        state.total.set(0);
        state.next_from_message_id.set(0);
        state.loading.set(false);
        state.current.set(None);
        if let Some(store) = imp.search_store.get() {
            store.remove_all();
        }
        self.update_search_ui();
    }

    /// Runs the search a moment after the last keystroke.
    fn schedule_search(&self) {
        let imp = self.imp();
        let source = glib::timeout_add_local_once(
            std::time::Duration::from_millis(300),
            clone!(
                #[weak(rename_to = hist)]
                self,
                move || {
                    hist.imp().search_debounce.replace(None);
                    hist.run_search();
                }
            ),
        );
        if let Some(old) = imp.search_debounce.replace(Some(source)) {
            old.remove();
        }
    }

    fn search_type_filter(&self) -> TypeFilter {
        self.imp()
            .search_state
            .widgets
            .get()
            .and_then(|widgets| {
                TypeFilter::ALL
                    .get(widgets.type_dropdown.selected() as usize)
                    .copied()
            })
            .unwrap_or(TypeFilter::All)
    }

    /// Starts a new search from the entry text and the filters.
    fn run_search(&self) {
        let imp = self.imp();
        if !imp.search_bar.is_visible() {
            return;
        }
        self.reset_search_results();

        let query = imp.search_entry.text();
        let has_criteria = !query.trim().is_empty()
            || self.search_type_filter() != TypeFilter::All
            || imp.search_state.sender.borrow().is_some();
        if !has_criteria {
            return;
        }
        // A fresh search shows its hits as a list again.
        if let Some(widgets) = imp.search_state.widgets.get() {
            widgets.list_toggle.set_active(true);
        }
        self.load_search_page(None);
    }

    /// Fetches the next page of hits. `then_show` is the result index to show
    /// once the page is in (navigation past the loaded end).
    fn load_search_page(&self, then_show: Option<u32>) {
        let imp = self.imp();
        let state = &imp.search_state;
        let Some(store) = imp.search_store.get().cloned() else {
            return;
        };
        let Some(chat) = self.chat() else {
            return;
        };
        let first_page = store.n_items() == 0;
        if state.loading.get() || (!first_page && state.next_from_message_id.get() == 0) {
            return;
        }
        let query = imp.search_entry.text().trim().to_string();
        let filter = self.search_type_filter().td_filter();
        let sender = state.sender.borrow().as_ref().map(|(sender, _)| sender.clone());
        if query.is_empty() && filter.is_none() && sender.is_none() {
            return;
        }

        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let topic = self.current_topic_id().map(|forum_topic_id| {
            tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum { forum_topic_id })
        });
        let from_message_id = state.next_from_message_id.get();
        let generation = imp.search_generation.get();
        state.loading.set(true);
        utils::spawn(clone!(
            #[weak(rename_to = hist)]
            self,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    topic,
                    query,
                    sender,
                    from_message_id,
                    0,
                    PAGE_SIZE,
                    filter,
                    client_id,
                )
                .await;
                // A newer query (or another chat) superseded this response.
                let imp = hist.imp();
                if imp.search_generation.get() != generation
                    || hist.chat().is_none_or(|c| c.id() != chat_id)
                {
                    return;
                }
                let state = &imp.search_state;
                state.loading.set(false);
                match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                        chat.session_()
                            .ensure_sender_chats(found.messages.iter())
                            .await;
                        if imp.search_generation.get() != generation {
                            return;
                        }
                        state.total.set(found.total_count);
                        // An empty page ends the paging even if TDLib still
                        // names a next id.
                        state
                            .next_from_message_id
                            .set(if found.messages.is_empty() {
                                0
                            } else {
                                found.next_from_message_id
                            });
                        let messages: Vec<model::Message> = found
                            .messages
                            .into_iter()
                            .map(|td_message| chat.upsert_message(td_message))
                            .collect();
                        store.extend_from_slice(&messages);
                    }
                    Err(e) => {
                        state.next_from_message_id.set(0);
                        utils::show_toast(&hist, e.message);
                    }
                }
                hist.update_search_ui();
                if let Some(position) = then_show
                    && position < store.n_items()
                {
                    hist.show_search_hit(position, false);
                }
            }
        ));
        self.update_search_ui();
    }

    /// Moves to the next older (`older`) or newer hit.
    fn search_step(&self, older: bool) {
        let imp = self.imp();
        let state = &imp.search_state;
        let Some(store) = imp.search_store.get() else {
            return;
        };
        // Enter right after typing: do not wait out the debounce.
        if let Some(pending) = imp.search_debounce.take() {
            pending.remove();
            self.run_search();
            return;
        }
        match step(
            state.current.get(),
            store.n_items(),
            state.next_from_message_id.get() != 0,
            older,
        ) {
            Step::To(position) => self.show_search_hit(position, false),
            Step::LoadThen(position) => self.load_search_page(Some(position)),
            Step::Stay => {}
        }
    }

    /// Reveals the hit at `position` in the history. Picking it from the list
    /// (`fold_list`) folds the list away so the message is not covered; the
    /// arrows keep stepping from there.
    fn show_search_hit(&self, position: u32, fold_list: bool) {
        let imp = self.imp();
        let Some(message) = imp
            .search_store
            .get()
            .and_then(|store| store.item(position))
            .and_downcast::<model::Message>()
        else {
            return;
        };
        imp.search_state.current.set(Some(position));
        if fold_list && let Some(widgets) = imp.search_state.widgets.get() {
            widgets.list_toggle.set_active(false);
        }
        self.update_search_ui();
        self.reveal_message(message.id());
    }

    /// Refreshes the counter, the arrows and the list visibility.
    fn update_search_ui(&self) {
        let imp = self.imp();
        let state = &imp.search_state;
        let Some(widgets) = state.widgets.get() else {
            return;
        };
        let loaded = imp.search_store.get().map_or(0, |store| store.n_items());
        // TDLib's total is approximate; never show less than what is loaded.
        let total = (state.total.get().max(0) as u32).max(loaded);
        let current = state.current.get();
        let has_more = state.next_from_message_id.get() != 0;

        let text = match current {
            _ if state.loading.get() && loaded == 0 => gettext("Searching…"),
            Some(index) => gettext_f(
                "{index} of {total}",
                &[
                    ("index", &(index + 1).to_string()),
                    ("total", &total.to_string()),
                ],
            ),
            None if total > 0 => ngettext_f(
                "{n} result",
                "{n} results",
                total,
                &[("n", &total.to_string())],
            ),
            None => String::new(),
        };
        widgets.counter.set_label(&text);
        widgets.counter.set_visible(!text.is_empty());
        // The row of its own (narrow window) is there only while it has
        // something to count.
        widgets
            .nav
            .set_visible(!imp.compact.get() || !text.is_empty());

        widgets
            .older_button
            .set_sensitive(step(current, loaded, has_more, true) != Step::Stay);
        widgets
            .newer_button
            .set_sensitive(current.is_some() && step(current, loaded, has_more, false) != Step::Stay);
        widgets
            .results_scroller
            .set_visible(widgets.list_toggle.is_active() && loaded > 0);
        // Results arrive after the on-screen keyboard has taken its share of
        // the window, so this is where the list learns how short the view is.
        widgets
            .results_scroller
            .set_max_content_height(results_max_height(
                self.height(),
                imp.compact.get(),
            ));
    }

    // --- Sender filter ---

    /// Fills the sender picker with the members matching its entry.
    fn load_search_senders(&self) {
        let imp = self.imp();
        let state = &imp.search_state;
        let (Some(widgets), Some(chat)) = (state.widgets.get(), self.chat()) else {
            return;
        };
        let query = widgets.sender_entry.text().trim().to_string();
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();
        let generation = state.sender_generation.get() + 1;
        state.sender_generation.set(generation);
        utils::spawn(clone!(
            #[weak(rename_to = hist)]
            self,
            async move {
                let result =
                    tdlib::functions::search_chat_members(chat_id, query, SENDER_LIMIT, None, client_id)
                        .await;
                let state = &hist.imp().search_state;
                if state.sender_generation.get() != generation {
                    return;
                }
                let Some(widgets) = state.widgets.get() else {
                    return;
                };
                let members = match result {
                    Ok(tdlib::enums::ChatMembers::ChatMembers(data)) => data.members,
                    Err(e) => {
                        utils::show_toast(&hist, e.message);
                        Vec::new()
                    }
                };

                let mut choices = Vec::with_capacity(members.len());
                for member in members {
                    let (name, avatar_item): (String, Option<glib::Object>) = match &member.member_id
                    {
                        tdlib::enums::MessageSender::User(data) => {
                            let user = session.user_or_fetch(data.user_id);
                            (strings::user_display_name(&user, true), Some(user.upcast()))
                        }
                        tdlib::enums::MessageSender::Chat(data) => {
                            match session.try_chat(data.chat_id) {
                                Some(chat) => (chat.title(), Some(chat.upcast())),
                                None => continue,
                            }
                        }
                    };
                    choices.push((member.member_id, name, avatar_item));
                }

                widgets.sender_list.remove_all();
                widgets
                    .sender_list
                    .append(&sender_row(&gettext("Anyone"), None));
                for (_, name, avatar_item) in &choices {
                    widgets
                        .sender_list
                        .append(&sender_row(name, avatar_item.clone()));
                }
                state.sender_choices.replace(
                    choices
                        .into_iter()
                        .map(|(sender, name, _)| (sender, name))
                        .collect(),
                );
            }
        ));
    }

    /// Applies the picker row at `index` (0 is "Anyone").
    fn pick_search_sender(&self, index: i32) {
        let state = &self.imp().search_state;
        let choice = usize::try_from(index)
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| state.sender_choices.borrow().get(index).cloned());
        if let Some(widgets) = state.widgets.get() {
            widgets.sender_button.set_label(&match &choice {
                Some((_, name)) => gettext_f("From {name}", &[("name", name)]),
                None => gettext("From…"),
            });
        }
        state.sender.replace(choice);
        self.run_search();
    }

    // --- Jump to date ---

    /// Marks, in the month `calendar` shows, the days on which the chat has
    /// messages of the selected type.
    fn mark_calendar_days(&self, calendar: &gtk::Calendar) {
        calendar.clear_marks();
        let Some(chat) = self.chat() else {
            return;
        };
        // Secret chats and topic windows are not covered by the method.
        if matches!(chat.chat_type(), model::ChatType::Secret(_))
            || self.current_topic_id().is_some()
            || self.is_thread_mode()
        {
            return;
        }
        let shown = calendar.date();
        let (year, month) = (shown.year(), shown.month());
        let filter = self.search_type_filter().calendar_filter();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak]
            calendar,
            async move {
                let mut dates: Vec<i32> = Vec::new();
                let mut from_message_id = 0;
                for _ in 0..CALENDAR_MAX_PAGES {
                    let result = tdlib::functions::get_chat_message_calendar(
                        chat_id,
                        None,
                        filter.clone(),
                        from_message_id,
                        client_id,
                    )
                    .await;
                    let days = match result {
                        Ok(tdlib::enums::MessageCalendar::MessageCalendar(data)) => data.days,
                        Err(e) => {
                            log::debug!("getChatMessageCalendar failed: {e:?}");
                            break;
                        }
                    };
                    let Some(last) = days.last() else {
                        break;
                    };
                    let next_from = last.message.id;
                    dates.extend(days.iter().map(|day| day.message.date));
                    if next_from == from_message_id
                        || !calendar_needs_older(dates.last().copied(), year, month)
                    {
                        break;
                    }
                    from_message_id = next_from;
                }
                // The user may have moved to another month meanwhile.
                let shown = calendar.date();
                if shown.year() != year || shown.month() != month {
                    return;
                }
                for day in days_in_month(&dates, year, month) {
                    calendar.mark_day(day);
                }
            }
        ));
    }

    /// Scrolls the history to the start of the picked day.
    fn jump_to_date(&self, date: &glib::DateTime) {
        let Some(chat) = self.chat() else {
            return;
        };
        let (Ok(day_start), Ok(day_end)) = (
            glib::DateTime::from_local(date.year(), date.month(), date.day_of_month(), 0, 0, 0.0),
            glib::DateTime::from_local(
                date.year(),
                date.month(),
                date.day_of_month(),
                23,
                59,
                59.0,
            ),
        ) else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak(rename_to = hist)]
            self,
            async move {
                // TDLib returns the last message sent no later than the given
                // moment: asking for the day's start lands on the boundary
                // (the day's first message follows right below); a chat with
                // nothing older answers for the day's end instead.
                let mut result = tdlib::functions::get_chat_message_by_date(
                    chat_id,
                    day_start.to_unix() as i32,
                    client_id,
                )
                .await;
                if result.is_err() {
                    result = tdlib::functions::get_chat_message_by_date(
                        chat_id,
                        day_end.to_unix() as i32,
                        client_id,
                    )
                    .await;
                }
                if hist.chat().is_none_or(|chat| chat.id() != chat_id) {
                    return;
                }
                match result {
                    Ok(tdlib::enums::Message::Message(message)) => {
                        hist.reveal_message(message.id)
                    }
                    Err(e) => utils::show_toast(&hist, e.message),
                }
            }
        ));
    }
}

/// A row of the sender picker: avatar (when there is one) and name.
fn sender_row(name: &str, avatar_item: Option<glib::Object>) -> gtk::ListBoxRow {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    content.set_margin_top(4);
    content.set_margin_bottom(4);
    content.set_margin_start(6);
    content.set_margin_end(6);
    if let Some(item) = avatar_item {
        let avatar = ui::Avatar::new();
        avatar.set_size(24);
        avatar.set_item(Some(item));
        content.append(&avatar);
    }
    content.append(
        &gtk::Label::builder()
            .label(name)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .build(),
    );
    gtk::ListBoxRow::builder().child(&content).build()
}

/// The tallest the result list of the in-chat search gets, for a chat view
/// `view_height` high. On the one-pane layout the list leaves room for the
/// header, the two search rows, the composer and a strip of the chat (about
/// 300 px together), so a phone with the keyboard up (a 400 px window) still
/// shows what a result jumps to; a wide window keeps the fixed 340.
pub(super) fn results_max_height(view_height: i32, compact: bool) -> i32 {
    const DESKTOP: i32 = 340;
    if !compact || view_height <= 0 {
        return DESKTOP;
    }
    (view_height - 300).clamp(96, DESKTOP)
}

#[cfg(test)]
mod tests {
    use gtk::glib;

    use super::Step;
    use super::TypeFilter;
    use super::calendar_needs_older;
    use super::days_in_month;
    use super::results_max_height;
    use super::step;

    #[test]
    fn result_list_height_follows_a_short_view() {
        // Desktop: unchanged.
        assert_eq!(results_max_height(400, false), 340);
        assert_eq!(results_max_height(1000, false), 340);
        // Phone with the keyboard up: two rows, the chat stays visible.
        assert_eq!(results_max_height(400, true), 100);
        // Never less than two short rows, never more than on the desktop.
        assert_eq!(results_max_height(200, true), 96);
        assert_eq!(results_max_height(673, true), 340);
        // Not allocated yet.
        assert_eq!(results_max_height(0, true), 340);
    }

    #[test]
    fn every_type_filter_is_listed_once_and_only_all_is_unfiltered() {
        for (index, filter) in TypeFilter::ALL.iter().enumerate() {
            assert!(!TypeFilter::ALL[..index].contains(filter));
            assert_eq!(filter.td_filter().is_none(), *filter == TypeFilter::All);
        }
    }

    #[test]
    fn calendar_never_uses_an_unsupported_filter() {
        use tdlib::enums::SearchMessagesFilter as F;
        for filter in TypeFilter::ALL {
            assert!(!matches!(
                filter.calendar_filter(),
                F::Empty | F::Mention | F::UnreadMention | F::UnreadReaction | F::UnreadPollVote
            ));
        }
        assert_eq!(TypeFilter::All.calendar_filter(), F::PhotoAndVideo);
        assert_eq!(TypeFilter::Polls.calendar_filter(), F::Poll);
    }

    fn local(year: i32, month: i32, day: i32) -> i32 {
        glib::DateTime::from_local(year, month, day, 12, 0, 0.0)
            .unwrap()
            .to_unix() as i32
    }

    #[test]
    fn only_days_of_the_shown_month_are_marked() {
        let dates = [
            local(2024, 3, 9),
            local(2024, 3, 9),
            local(2024, 3, 2),
            local(2024, 2, 28),
        ];
        assert_eq!(days_in_month(&dates, 2024, 3), [2, 9]);
        assert_eq!(days_in_month(&dates, 2024, 2), [28]);
        assert!(days_in_month(&dates, 2023, 3).is_empty());
    }

    #[test]
    fn paging_stops_once_the_month_is_covered() {
        // Oldest known day is still in March: February is not covered yet.
        assert!(calendar_needs_older(Some(local(2024, 3, 2)), 2024, 2));
        assert!(calendar_needs_older(Some(local(2024, 2, 10)), 2024, 2));
        // Already older than the month on screen.
        assert!(!calendar_needs_older(Some(local(2024, 1, 31)), 2024, 2));
        assert!(!calendar_needs_older(None, 2024, 2));
    }

    #[test]
    fn first_step_lands_on_the_newest_hit() {
        assert_eq!(step(None, 5, false, true), Step::To(0));
        assert_eq!(step(None, 5, false, false), Step::To(0));
        assert_eq!(step(None, 0, false, true), Step::Stay);
    }

    #[test]
    fn older_steps_down_and_pages_at_the_loaded_end() {
        assert_eq!(step(Some(0), 5, false, true), Step::To(1));
        assert_eq!(step(Some(4), 5, true, true), Step::LoadThen(5));
        assert_eq!(step(Some(4), 5, false, true), Step::Stay);
    }

    #[test]
    fn newer_steps_up_and_stops_at_the_top() {
        assert_eq!(step(Some(3), 5, true, false), Step::To(2));
        assert_eq!(step(Some(0), 5, true, false), Step::Stay);
    }
}

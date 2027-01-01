mod item_row;
mod message_row;
mod row;
mod section;
mod section_row;
mod slot;
mod snippet;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

pub(crate) use self::item_row::ItemRow;
use self::message_row::MessageRow;
pub(crate) use self::row::Row;
pub(crate) use self::section::Section;
pub(crate) use self::section::SectionType;
pub(crate) use self::section_row::SectionRow;
use self::slot::Slot;
use crate::model;
use crate::ui;
use crate::utils;

/// Messages fetched per page of the message search.
const MESSAGES_PAGE_SIZE: i32 = 30;
/// Hashtag completions offered for a `#query`.
const MAX_HASHTAGS: i32 = 8;
/// Chats and users listed before the message results.
const MAX_KNOWN_CHATS: i32 = 50;

/// A search result that is neither a chat, a user nor a section header; list
/// items hold it inside a `glib::BoxedAnyObject`.
enum Hit {
    /// A found message with the query that found it (for the snippet).
    Message {
        message: model::Message,
        query: String,
    },
    /// A previously used hashtag (without the `#`) completing the typed one.
    Hashtag(String),
    /// The entry that starts a public-post search for the query. Those
    /// searches are rationed by Telegram, so they only run on request.
    PublicPostsPrompt(String),
}

/// The filter chips above the results (Android `SearchViewPager` tabs).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    Chats,
    Media,
    Links,
    Files,
    Music,
    Voice,
}

impl Filter {
    const ALL: [Filter; 6] = [
        Filter::Chats,
        Filter::Media,
        Filter::Links,
        Filter::Files,
        Filter::Music,
        Filter::Voice,
    ];

    fn label(self) -> String {
        match self {
            Filter::Chats => gettext("Chats"),
            Filter::Media => gettext("Media"),
            Filter::Links => gettext("Links"),
            Filter::Files => gettext("Files"),
            Filter::Music => gettext("Music"),
            Filter::Voice => gettext("Voice"),
        }
    }

    /// The TDLib message filter of the chip; `None` searches every message.
    fn messages_filter(self) -> Option<tdlib::enums::SearchMessagesFilter> {
        use tdlib::enums::SearchMessagesFilter;
        match self {
            Filter::Chats => None,
            Filter::Media => Some(SearchMessagesFilter::PhotoAndVideo),
            Filter::Links => Some(SearchMessagesFilter::Url),
            Filter::Files => Some(SearchMessagesFilter::Document),
            Filter::Music => Some(SearchMessagesFilter::Audio),
            Filter::Voice => Some(SearchMessagesFilter::VoiceNote),
        }
    }
}

/// Where the message pages come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// `searchMessages` over the user's chats.
    Account,
    /// `searchPublicPosts` over public channels.
    PublicPosts,
}

/// Paging state of the message results of the current search.
struct Pager {
    generation: u64,
    query: String,
    filter: Option<tdlib::enums::SearchMessagesFilter>,
    source: Source,
    /// TDLib's opaque offset of the next page; empty for the first one.
    offset: String,
    section_added: bool,
    loading: bool,
    done: bool,
    list: gio::ListStore,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/sidebar/search/mod.ui")]
    pub(crate) struct Search {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// Bumped by every new search; responses of older ones are dropped.
        pub(super) generation: Cell<u64>,
        pub(super) filter: Cell<Filter>,
        pub(super) filter_buttons: RefCell<Vec<gtk::ToggleButton>>,
        pub(super) pager: RefCell<Option<Pager>>,
        #[template_child]
        pub(super) toolbar_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub(super) filter_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) selection: TemplateChild<gtk::NoSelection>,
        #[template_child]
        pub(super) results_view: TemplateChild<gtk::ListView>,
        /// What the list shows, for as long as the page lives: places
        /// ([`Slot`]) that a new search gives its results to, so the list
        /// keeps its rows (`ui::kept::Kind::SearchRows`). Not set when that
        /// is switched off: every search then gives the list a new model.
        pub(super) shown: OnceCell<gio::ListStore>,
        /// The search whose results `shown` holds.
        pub(super) shown_generation: Cell<u64>,
        /// The search whose places are being added a few a frame.
        pub(super) filling: Cell<Option<u64>>,
        /// The pending update of `shown`, and the list and search it is for.
        pub(super) show_source: RefCell<Option<glib::SourceId>>,
        pub(super) show_pending: RefCell<Option<(gio::ListStore, u64)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Search {
        const NAME: &'static str = "PaplSidebarSearch";
        type Type = super::Search;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_instance_callbacks();

            klass.set_css_name("sidebarsearch");

            klass.install_action_async(
                "sidebar-search.clear-recent-chats",
                None,
                |widget, _, _| async move {
                    let Some(session) = widget.session() else {
                        return;
                    };
                    if let Err(e) =
                        tdlib::functions::clear_recently_found_chats(session.client_().id()).await
                    {
                        utils::show_toast(&widget, e.message);
                    }

                    // Update search view
                    widget.search().await;
                },
            );
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Search {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("close").build()])
        }

        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<model::ClientStateSession>("session")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "session" => obj.set_session(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "session" => obj.session().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_filters();
            if ui::kept::enabled(ui::kept::Kind::SearchRows) {
                let shown = gio::ListStore::new::<Slot>();
                self.selection.set_model(Some(&shown));
                let _ = self.shown.set(shown);
            }
        }

        fn dispose(&self) {
            if let Some(source) = self.show_source.take() {
                source.remove();
            }
            self.show_pending.replace(None);
            self.dispose_template();
        }
    }

    impl WidgetImpl for Search {
        fn grab_focus(&self) -> bool {
            self.search_entry.grab_focus();
            true
        }
    }
}

glib::wrapper! {
    pub(crate) struct Search(ObjectSubclass<imp::Search>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// No row of the results is lower than this, in pixels: how many places
/// fill a view is counted with it.
const MIN_ROW_HEIGHT: usize = 32;
/// Places the list is given at once whatever its height (it has none
/// before the page is first shown).
const FILL_MIN: usize = 24;

/// Up to this many places are added a few a turn; the list keeps no more
/// rows than that for a view of a phone or a sidebar.
const PLACES_IN_STEPS: usize = 96;

/// Places added in one turn while the list does not fill its view yet.
/// `PAPER_PLANE_SEARCH_FILL_STEP=0`: all of them at once.
fn fill_step() -> usize {
    static STEP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *STEP.get_or_init(|| {
        std::env::var("PAPER_PLANE_SEARCH_FILL_STEP")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(3)
    })
}

/// How many chats each suggestion section of the empty search page shows.
const EMPTY_QUERY_SUGGESTIONS: i32 = 8;

/// The chats of `ids` that no earlier section lists, in order, each once.
pub(crate) fn unlisted_chats(ids: &[i64], listed: &[i64]) -> Vec<i64> {
    let mut result = Vec::with_capacity(ids.len());
    for id in ids {
        if !listed.contains(id) && !result.contains(id) {
            result.push(*id);
        }
    }
    result
}

#[gtk::template_callbacks]
impl Search {
    /// Builds the filter chips: one radio group, "Chats" active.
    fn setup_filters(&self) {
        let imp = self.imp();
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for filter in Filter::ALL {
            let button = gtk::ToggleButton::with_label(&filter.label());
            button.add_css_class("flat");
            match buttons.first() {
                Some(first) => button.set_group(Some(first)),
                None => button.set_active(true),
            }
            button.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |button| {
                    if button.is_active() && obj.imp().filter.get() != filter {
                        obj.imp().filter.set(filter);
                        obj.start_search();
                    }
                }
            ));
            imp.filter_box.append(&button);
            buttons.push(button);
        }
        imp.filter_buttons.replace(buttons);
    }

    pub(crate) fn reset(&self) {
        let imp = self.imp();
        // Back to the "Chats" chip without searching twice.
        imp.filter.set(Filter::default());
        let first = imp.filter_buttons.borrow().first().cloned();
        if let Some(first) = first {
            first.set_active(true);
        }

        if imp.search_entry.text().is_empty() {
            // Update recently found chats
            self.start_search();
        } else {
            // Reset the search entry. This will also start the search
            // for getting the recently found chats.
            imp.search_entry.set_text("");
        }
    }

    pub(crate) fn session(&self) -> Option<model::ClientStateSession> {
        self.imp().session.upgrade()
    }

    pub(crate) fn set_session(&self, session: Option<&model::ClientStateSession>) {
        if self.session().as_ref() == session {
            return;
        }
        self.imp().session.set(session);
        self.notify("session");
    }

    fn start_search(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.search().await;
            }
        ));
    }

    fn is_stale(&self, generation: u64) -> bool {
        self.imp().generation.get() != generation
    }

    /// Starts a fresh result list for a new search and returns it with the
    /// search's generation.
    fn begin_results(&self) -> (gio::ListStore, u64) {
        let imp = self.imp();
        let generation = imp.generation.get() + 1;
        imp.generation.set(generation);
        imp.pager.replace(None);

        let list = gio::ListStore::new::<glib::Object>();
        if imp.shown.get().is_none() {
            imp.selection.set_model(Some(&list));
        }
        list.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |list, _, _, _| {
                if obj.is_stale(generation) {
                    return;
                }
                if list.n_items() > 0 {
                    obj.imp().stack.set_visible_child_name("results");
                    obj.queue_show_results(list, generation);
                } else {
                    obj.show_empty();
                }
            }
        ));
        // Show the results page prematurely, so that we don't show the empty page
        // before even starting the search.
        imp.stack.set_visible_child_name("results");
        (list, generation)
    }

    /// Brings the list on screen up to date with the current search's
    /// `list` once the code that is filling it has let go: a search adds
    /// its sections and chats one after the other, and the list on screen
    /// is to change once, before the next frame.
    fn queue_show_results(&self, list: &gio::ListStore, generation: u64) {
        let imp = self.imp();
        if imp.shown.get().is_none() {
            return;
        }
        // The newest search's list is the one to show, whichever search
        // asked first.
        imp.show_pending.replace(Some((list.clone(), generation)));
        if imp.show_source.borrow().is_some() {
            return;
        }
        let source = glib::idle_add_local_full(
            glib::Priority::HIGH_IDLE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    let imp = obj.imp();
                    imp.show_source.replace(None);
                    if let Some((list, generation)) = imp.show_pending.take()
                        && !obj.is_stale(generation)
                    {
                        obj.show_results(&list, generation);
                    }
                    glib::ControlFlow::Break
                }
            ),
        );
        imp.show_source.replace(Some(source));
    }

    /// Makes the list on screen show what `list` holds: the places it has
    /// get the results to show, and places are added or dropped at the end
    /// (see [`Slot`]). The rows stay; each one whose result is another now
    /// takes it up.
    fn show_results(&self, list: &gio::ListStore, generation: u64) {
        let imp = self.imp();
        let Some(shown) = imp.shown.get() else {
            return;
        };
        let _span = utils::frame_log::span("search.show");
        let new = list.snapshot();
        let had = shown.n_items() as usize;
        let filling = imp.filling.replace(None) == Some(generation);
        if filling {
            // The same search, adding places: counted when it began.
        } else if had > 0 {
            ui::kept::hit(ui::kept::Kind::SearchRows);
        } else {
            ui::kept::miss(ui::kept::Kind::SearchRows);
        }
        for (index, item) in new.iter().enumerate().take(had) {
            if let Some(slot) = shown.item(index as u32).and_downcast::<Slot>() {
                slot.set_content(Some(item.clone()));
            }
        }
        if new.len() > had {
            // A list view that does not fill its view yet makes a row for
            // every item it is given, all in the call that adds them: 205
            // rows for the messages found by one letter. Once its rows
            // reach past the view it makes rows only for what the view
            // shows. So the list gets enough places to fill the view now
            // and the others after it has been laid out.
            let fill = (imp.results_view.height().max(0) as usize / MIN_ROW_HEIGHT + 4).max(FILL_MIN);
            // And those places a few at a time, between frames: each is a
            // row made, 3 ms on the phone. The list keeps rows for what it
            // reckons fills the view and makes them in the call that adds
            // the items: 24 places at once were one frame of 57–78 ms at
            // the first letter, and the rest, two frames later, one of
            // 94 ms (the list reckons with its lowest row).
            let step = fill_step();
            let upto = if step == 0 {
                if had >= fill { new.len() } else { new.len().min(fill) }
            } else if had >= PLACES_IN_STEPS {
                new.len()
            } else if had >= fill {
                new.len().min(had + 2 * step)
            } else {
                new.len().min(had + step)
            };
            let slots: Vec<Slot> = new[had..upto].iter().map(Slot::new).collect();
            shown.extend_from_slice(&slots);
            if upto < new.len() && step > 0 {
                self.show_more_between_frames(list, generation);
            } else if upto < new.len() {
                self.show_rest_after_layout(list, generation);
            }
        } else if new.len() < had {
            shown.splice(new.len() as u32, (had - new.len()) as u32, &[] as &[Slot]);
        }
        if imp.shown_generation.replace(generation) != generation && !new.is_empty() {
            // A new search starts at its first result, as a new model did.
            imp.results_view
                .scroll_to(0, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// Calls [`Self::show_results`] again after the frame that shows the
    /// places the list has now, for the next few.
    fn show_more_between_frames(&self, list: &gio::ListStore, generation: u64) {
        // A tick is in a frame; an idle source started from it runs after
        // that frame's drawing (it is below the frame clock), one turn a
        // frame.
        self.add_tick_callback(clone!(
            #[strong]
            list,
            move |obj, _| {
                glib::idle_add_local_full(
                    glib::Priority::DEFAULT_IDLE,
                    clone!(
                        #[weak]
                        obj,
                        #[strong]
                        list,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            if !obj.is_stale(generation) {
                                obj.imp().filling.set(Some(generation));
                                obj.show_results(&list, generation);
                            }
                            glib::ControlFlow::Break
                        }
                    ),
                );
                glib::ControlFlow::Break
            }
        ));
    }

    /// Calls [`Self::show_results`] again once the list has been laid out
    /// with the places it has: in the frame after the next one (a tick runs
    /// before its frame's layout).
    fn show_rest_after_layout(&self, list: &gio::ListStore, generation: u64) {
        let frames = Cell::new(0u8);
        self.add_tick_callback(clone!(
            #[strong]
            list,
            move |obj, _| {
                frames.set(frames.get() + 1);
                if frames.get() < 2 {
                    return glib::ControlFlow::Continue;
                }
                if !obj.is_stale(generation) {
                    obj.show_results(&list, generation);
                }
                glib::ControlFlow::Break
            }
        ));
    }

    /// Shows the "nothing found" page. The results of an earlier search
    /// leave the list with it: the next search shows the list again before
    /// it has anything.
    fn show_empty(&self) {
        let imp = self.imp();
        imp.stack.set_visible_child_name("empty");
        imp.show_pending.replace(None);
        if let Some(shown) = imp.shown.get() {
            shown.remove_all();
        }
    }

    #[template_callback]
    fn search_changed(&self) {
        self.start_search();
    }

    async fn search(&self) {
        let imp = self.imp();
        let Some(session) = self.session() else {
            return;
        };
        let query = imp.search_entry.text().trim().to_string();
        let filter = imp.filter.get();
        let (list, generation) = self.begin_results();

        if filter == Filter::Chats {
            if !self.search_chats(&session, &list, &query, generation).await {
                return;
            }
            // If the query is empty, we can stop the search here as we just need the
            // recently found chats that the chat search returned.
            if query.is_empty() {
                if list.n_items() == 0 {
                    self.show_empty();
                }
                return;
            }
            if let Some(prefix) = query.strip_prefix('#')
                && !self
                    .search_hashtags(&session, &list, &query, prefix, generation)
                    .await
            {
                return;
            }
        }

        imp.pager.replace(Some(Pager {
            generation,
            query,
            filter: filter.messages_filter(),
            source: Source::Account,
            offset: String::new(),
            section_added: false,
            loading: false,
            done: false,
            list: list.clone(),
        }));
        self.load_more_messages().await;

        if !self.is_stale(generation) && list.n_items() == 0 {
            self.show_empty();
        }
    }

    /// Fills `list` with the chats and users matching `query` (or the recently
    /// found chats for an empty query). Returns `false` when a newer search
    /// took over.
    async fn search_chats(
        &self,
        session: &model::ClientStateSession,
        list: &gio::ListStore,
        query: &str,
        generation: u64,
    ) -> bool {
        let client_id = session.client_().id();
        let mut found_chat_ids: Vec<i64> = vec![];

        if !query.is_empty()
            && gettext("Saved Messages")
                .to_lowercase()
                .contains(&query.to_lowercase())
        {
            let own_user_id = session.me_().id();
            if let Some(own_chat) = session.try_chat(own_user_id) {
                list.append(&Section::new(SectionType::Chats));

                found_chat_ids.push(own_user_id);
                list.append(&own_chat);
            }
        }

        // Search chats locally (or get the recently found chats if the query is empty)
        let result = tdlib::functions::search_chats(query.to_owned(), None, 30, client_id).await;
        if self.is_stale(generation) {
            return false;
        }
        match result {
            Ok(tdlib::enums::Chats::Chats(data)) if !data.chat_ids.is_empty() => {
                let chats: Vec<model::Chat> = data
                    .chat_ids
                    .iter()
                    .filter(|id| !found_chat_ids.contains(id))
                    .filter_map(|id| session.try_chat(*id))
                    .collect();

                if found_chat_ids.is_empty() && !chats.is_empty() {
                    list.append(&Section::new(if query.is_empty() {
                        SectionType::Recent
                    } else {
                        SectionType::Chats
                    }));
                }
                found_chat_ids.extend(chats.iter().map(|chat| chat.id()));
                list.extend_from_slice(&chats);
            }
            Ok(tdlib::enums::Chats::Chats(_)) => {}
            Err(e) => {
                log::warn!("Error searching chats: {e:?}");
            }
        }

        if query.is_empty() {
            // Before anything is typed the page also offers the people
            // written to most often and the chats opened last.
            let suggestions = [
                (
                    SectionType::Frequent,
                    tdlib::functions::get_top_chats(
                        tdlib::enums::TopChatCategory::Users,
                        EMPTY_QUERY_SUGGESTIONS,
                        client_id,
                    )
                    .await,
                ),
                (
                    SectionType::Opened,
                    tdlib::functions::get_recently_opened_chats(
                        EMPTY_QUERY_SUGGESTIONS,
                        client_id,
                    )
                    .await,
                ),
            ];
            if self.is_stale(generation) {
                return false;
            }
            for (section_type, result) in suggestions {
                match result {
                    Ok(tdlib::enums::Chats::Chats(data)) => {
                        let chats = unlisted_chats(&data.chat_ids, &found_chat_ids)
                            .into_iter()
                            .filter_map(|id| session.try_chat(id))
                            .collect::<Vec<_>>();
                        if !chats.is_empty() {
                            list.append(&Section::new(section_type));
                            found_chat_ids.extend(chats.iter().map(|chat| chat.id()));
                            list.extend_from_slice(&chats);
                        }
                    }
                    // Top chats can be turned off by the user ("Suggest
                    // Frequent Contacts"); the section is then left out.
                    Err(e) => log::debug!("No {section_type:?} suggestions: {e:?}"),
                }
            }
            return true;
        }

        // Search known chats on server
        let result = tdlib::functions::search_chats_on_server(
            query.to_owned(),
            None,
            MAX_KNOWN_CHATS - found_chat_ids.len() as i32,
            client_id,
        )
        .await;
        if self.is_stale(generation) {
            return false;
        }
        match result {
            Ok(tdlib::enums::Chats::Chats(data)) => {
                let chats: Vec<model::Chat> = data
                    .chat_ids
                    .into_iter()
                    .filter(|id| !found_chat_ids.contains(id))
                    .filter_map(|id| session.try_chat(id))
                    .collect();

                if found_chat_ids.is_empty() && !chats.is_empty() {
                    list.append(&Section::new(SectionType::Chats));
                }
                found_chat_ids.extend(chats.iter().map(|chat| chat.id()));
                list.extend_from_slice(&chats);
            }
            Err(e) => {
                log::warn!("Error searching chats on server: {e:?}");
            }
        }

        // Search contacts
        if (found_chat_ids.len() as i32) < MAX_KNOWN_CHATS {
            let result = tdlib::functions::search_contacts(
                query.to_owned(),
                MAX_KNOWN_CHATS - found_chat_ids.len() as i32,
                client_id,
            )
            .await;
            if self.is_stale(generation) {
                return false;
            }
            match result {
                Ok(tdlib::enums::Users::Users(data)) => {
                    // The user IDs are the same as their respective private chat IDs,
                    // so we can just check for chat IDs here.
                    let users: Vec<model::User> = data
                        .user_ids
                        .into_iter()
                        .filter(|id| !found_chat_ids.contains(id))
                        .map(|id| session.user_or_fetch(id))
                        .collect();

                    if found_chat_ids.is_empty() && !users.is_empty() {
                        list.append(&Section::new(SectionType::Chats));
                    }
                    found_chat_ids.extend(users.iter().map(|user| user.id()));
                    list.extend_from_slice(&users);
                }
                Err(e) => {
                    log::warn!("Error searching contacts: {e:?}");
                }
            }
        }

        // Search public chats
        let result = tdlib::functions::search_public_chats(query.to_owned(), None, client_id).await;
        if self.is_stale(generation) {
            return false;
        }
        match result {
            Ok(tdlib::enums::Chats::Chats(data)) => {
                let chats: Vec<model::Chat> = data
                    .chat_ids
                    .into_iter()
                    .filter(|id| !found_chat_ids.contains(id))
                    .filter_map(|id| session.try_chat(id))
                    .collect();

                if !chats.is_empty() {
                    list.append(&Section::new(SectionType::Global));
                    list.extend_from_slice(&chats);
                }
            }
            Err(e) => {
                log::warn!("Error searching public chats: {e:?}");
            }
        }

        true
    }

    /// Adds the hashtag completions for `#prefix` and the entry that starts a
    /// public-post search. Returns `false` when a newer search took over.
    async fn search_hashtags(
        &self,
        session: &model::ClientStateSession,
        list: &gio::ListStore,
        query: &str,
        prefix: &str,
        generation: u64,
    ) -> bool {
        let result = tdlib::functions::search_hashtags(
            prefix.to_owned(),
            MAX_HASHTAGS,
            session.client_().id(),
        )
        .await;
        if self.is_stale(generation) {
            return false;
        }
        let tags: Vec<String> = match result {
            Ok(tdlib::enums::Hashtags::Hashtags(data)) => data
                .hashtags
                .into_iter()
                .filter(|tag| !tag.eq_ignore_ascii_case(prefix))
                .collect(),
            Err(e) => {
                log::warn!("Error searching hashtags: {e:?}");
                Vec::new()
            }
        };

        list.append(&Section::new(SectionType::Hashtags));
        for tag in tags {
            list.append(&glib::BoxedAnyObject::new(Hit::Hashtag(tag)));
        }
        if !prefix.is_empty() {
            list.append(&glib::BoxedAnyObject::new(Hit::PublicPostsPrompt(
                query.to_owned(),
            )));
        }
        true
    }

    /// Replaces the results with public channel posts for `query`.
    async fn search_public_posts(&self, query: String) {
        let (list, generation) = self.begin_results();
        self.imp().pager.replace(Some(Pager {
            generation,
            query,
            filter: None,
            source: Source::PublicPosts,
            offset: String::new(),
            section_added: false,
            loading: false,
            done: false,
            list: list.clone(),
        }));
        self.load_more_messages().await;

        if !self.is_stale(generation) && list.n_items() == 0 {
            self.show_empty();
        }
    }

    /// Fetches the next page of message results, if there is one and no page
    /// is on its way already.
    async fn load_more_messages(&self) {
        let imp = self.imp();
        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();

        let (generation, query, filter, source, offset, list) = {
            let mut pager = imp.pager.borrow_mut();
            let Some(pager) = pager.as_mut() else {
                return;
            };
            if pager.loading || pager.done {
                return;
            }
            pager.loading = true;
            (
                pager.generation,
                pager.query.clone(),
                pager.filter.clone(),
                pager.source,
                pager.offset.clone(),
                pager.list.clone(),
            )
        };

        let result = match source {
            Source::Account => tdlib::functions::search_messages(
                None,
                query.clone(),
                offset,
                MESSAGES_PAGE_SIZE,
                filter,
                None,
                0,
                0,
                client_id,
            )
            .await
            .map(|tdlib::enums::FoundMessages::FoundMessages(found)| {
                (found.messages, found.next_offset, false)
            }),
            Source::PublicPosts => tdlib::functions::search_public_posts(
                query.clone(),
                offset,
                MESSAGES_PAGE_SIZE,
                // Only the free daily searches; paying Stars needs the payment
                // flow the client does not have.
                0,
                client_id,
            )
            .await
            .map(|tdlib::enums::FoundPublicPosts::FoundPublicPosts(found)| {
                (found.messages, found.next_offset, found.are_limits_exceeded)
            }),
        };
        if self.is_stale(generation) {
            return;
        }

        let (messages, next_offset) = match result {
            Ok((messages, next_offset, limits_exceeded)) => {
                if limits_exceeded {
                    utils::show_toast(
                        self,
                        gettext("The daily limit of free public post searches is reached"),
                    );
                }
                (messages, next_offset)
            }
            Err(e) => {
                utils::show_toast(self, e.message);
                (Vec::new(), String::new())
            }
        };

        // Results reference chats and senders that may not have reached the
        // model yet; materialise them before building message objects.
        session.ensure_sender_chats(messages.iter()).await;
        let mut hits: Vec<glib::BoxedAnyObject> = Vec::with_capacity(messages.len());
        for message in messages {
            let Some(chat) = session.chat_or_fetch(message.chat_id).await else {
                continue;
            };
            hits.push(glib::BoxedAnyObject::new(Hit::Message {
                message: chat.upsert_message(message),
                query: query.clone(),
            }));
        }
        if self.is_stale(generation) {
            return;
        }

        let add_section = {
            let mut pager = imp.pager.borrow_mut();
            let Some(pager) = pager.as_mut() else {
                return;
            };
            pager.loading = false;
            pager.done = next_offset.is_empty();
            pager.offset = next_offset;
            let add_section = !pager.section_added && !hits.is_empty();
            pager.section_added |= add_section;
            add_section
        };
        if add_section {
            list.append(&Section::new(match source {
                Source::Account => SectionType::Messages,
                Source::PublicPosts => SectionType::PublicPosts,
            }));
        }
        list.extend_from_slice(&hits);
    }

    #[template_callback]
    fn edge_reached(&self, position: gtk::PositionType) {
        if position == gtk::PositionType::Bottom {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    obj.load_more_messages().await;
                }
            ));
        }
    }

    #[template_callback]
    async fn list_activate(&self, position: u32) {
        let Some(item) = self.imp().selection.item(position) else {
            return;
        };
        // The list holds places when it keeps its rows.
        let item = match item.downcast::<Slot>() {
            Ok(slot) => match slot.content() {
                Some(content) => content,
                None => return,
            },
            Err(item) => item,
        };
        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();
        let Some(sidebar) = utils::ancestor::<_, ui::Sidebar>(self) else {
            return;
        };
        let session_view = utils::ancestor::<_, ui::Session>(self);

        if let Some(chat) = item.downcast_ref::<model::Chat>() {
            sidebar.set_selected_chat(Some(chat));
            if let Some(session_view) = &session_view {
                session_view.show_chat_content();
            }

            if let Err(e) = tdlib::functions::add_recently_found_chat(chat.id(), client_id).await {
                log::warn!("Failed to add recently found chat: {e:?}");
            }
            self.emit_by_name::<()>("close", &[]);
        } else if let Some(user) = item.downcast_ref::<model::User>() {
            // A contact without a conversation yet: the private chat has to
            // exist before it can be opened.
            let chat_id = match tdlib::functions::create_private_chat(user.id(), false, client_id)
                .await
            {
                Ok(tdlib::enums::Chat::Chat(chat)) => chat.id,
                Err(e) => {
                    utils::show_toast(self, e.message);
                    return;
                }
            };
            let Some(chat) = session.chat_or_fetch(chat_id).await else {
                utils::show_toast(self, gettext("Failed to open the chat"));
                return;
            };
            sidebar.set_selected_chat(Some(&chat));
            if let Some(session_view) = &session_view {
                session_view.show_chat_content();
            }

            if let Err(e) = tdlib::functions::add_recently_found_chat(chat_id, client_id).await {
                log::warn!("Failed to add recently found chat: {e:?}");
            }
            self.emit_by_name::<()>("close", &[]);
        } else if let Some(hit) = item.downcast_ref::<glib::BoxedAnyObject>() {
            enum Action {
                Reveal(model::Message),
                Complete(String),
                PublicPosts(String),
            }
            let action = match hit.try_borrow::<Hit>().as_deref() {
                Ok(Hit::Message { message, .. }) => Action::Reveal(message.clone()),
                Ok(Hit::Hashtag(tag)) => Action::Complete(format!("#{tag}")),
                Ok(Hit::PublicPostsPrompt(query)) => Action::PublicPosts(query.clone()),
                Err(e) => {
                    log::warn!("Unexpected search item: {e}");
                    return;
                }
            };
            match action {
                // The results stay open, so the next hit is one click away.
                Action::Reveal(message) => {
                    if let Some(session_view) = &session_view {
                        let chat = message.chat_();
                        match message.topic_forum_id().filter(|_| chat.is_forum()) {
                            Some(topic_id) => {
                                session_view.select_chat_open_topic(
                                    chat.id(),
                                    topic_id,
                                    Some(message.id()),
                                );
                                session_view.show_chat_content();
                            }
                            None => session_view.reveal_message_in_chat(chat.id(), message.id()),
                        }
                    }
                }
                Action::Complete(text) => {
                    let entry = &self.imp().search_entry;
                    entry.set_text(&text);
                    entry.set_position(-1);
                }
                Action::PublicPosts(query) => self.search_public_posts(query).await,
            }
        } else {
            log::warn!("Unexpected item type: {item:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_skip_what_is_already_listed() {
        // Recent chats come first; a frequent contact among them is not
        // repeated, and neither is a duplicate within the list.
        assert_eq!(unlisted_chats(&[1, 2, 3, 2, 4], &[2, 9]), [1, 3, 4]);
        assert_eq!(unlisted_chats(&[], &[1]), Vec::<i64>::new());
        assert_eq!(unlisted_chats(&[5, 5], &[]), [5]);
    }
}

mod avatar;
mod banners;
mod canvas_list;
mod chat_folder;
mod chat_list;
mod folder_pager;
mod mini_thumbnail;
mod perf;
mod row;
mod row_pool;
mod search;
mod selection;
mod swipe;
mod topic_list;
mod topic_row;

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use glib::Properties;
use glib::clone;
use glib::closure;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::subclass::prelude::*;

pub(crate) use self::avatar::Avatar;
pub(crate) use self::chat_folder::Bar as ChatFolderBar;
pub(crate) use self::chat_folder::EditWindow as ChatFolderEditWindow;
pub(crate) use self::chat_folder::NEW_FOLDER_ID as NEW_CHAT_FOLDER_ID;
pub(crate) use self::chat_folder::Icon as ChatFolderIcon;
pub(crate) use self::chat_folder::Row as ChatFolderRow;
pub(crate) use self::chat_folder::Selection as ChatFolderSelection;
pub(crate) use self::chat_list::ChatList;
pub(crate) use self::folder_pager::FolderPager;
pub(crate) use self::mini_thumbnail::MiniThumbnail;
pub(crate) use self::row::Row;
pub(crate) use self::row::timestamp_text;
pub(crate) use self::search::ItemRow as SearchItemRow;
pub(crate) use self::search::Row as SearchRow;
pub(crate) use self::search::Search;
pub(crate) use self::search::Section as SearchSection;
pub(crate) use self::search::SectionRow as SearchSectionRow;
pub(crate) use self::search::SectionType as SearchSectionType;
pub(crate) use self::selection::Selection;
pub(crate) use self::topic_list::TopicList as SidebarTopicList;
pub(crate) use self::topic_list::topic_row_factory;
pub(crate) use self::topic_row::TopicRow as SidebarTopicRow;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Sidebar)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/sidebar/mod.ui")]
    pub(crate) struct Sidebar {
        #[property(get, set)]
        pub(super) compact: Cell<bool>,
        #[property(get, set = Self::set_selected_chat, nullable, explicit_notify)]
        pub(super) selected_chat: glib::WeakRef<model::Chat>,
        /// The selected forum's `view-as-topics` watcher, re-targeted whenever
        /// the selection changes (a remote toggle moves the sidebar with it).
        pub(super) is_forum_handler: RefCell<Option<(model::Supergroup, glib::SignalHandlerId)>>,
        #[property(get, set = Self::set_session, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        // Kept alive so the `vertical-folders` change handler stays connected.
        pub(super) settings: OnceCell<utils::PaperPlaneSettings>,
        // The currently displayed chat list and its "loading" notify handler, so the
        // header shimmer can follow whichever list (folder) is on screen.
        pub(super) loading_handler:
            RefCell<Option<(glib::WeakRef<model::ChatList>, glib::SignalHandlerId)>>,
        // The archive chat list and its items-changed handler, disconnected and
        // reconnected whenever the session changes.
        pub(super) archive_handler:
            RefCell<Option<(glib::WeakRef<model::ChatList>, glib::SignalHandlerId)>>,
        // The session's proxy manager and its active-proxy handler, driving the
        // shield's "proxy on" styling across session switches.
        pub(super) proxy_handler:
            RefCell<Option<(glib::WeakRef<model::ProxyManager>, glib::SignalHandlerId)>>,
        // The session whose Star balance the main menu shows, with its handler.
        pub(super) star_handler:
            RefCell<Option<(glib::WeakRef<model::ClientStateSession>, glib::SignalHandlerId)>>,
        /// Holds the bar of the account's running call below the chat list.
        /// Shown on the collapsed layout only: otherwise the chat header's
        /// bar is on screen at the same time.
        pub(super) call_bar: RefCell<Option<adw::Bin>>,
        /// The session's banners above the chat list (new login, suggested
        /// actions); see `banners.rs`.
        pub(super) banners: RefCell<Option<gtk::Box>>,
        /// The session's client and its connection state handler, driving
        /// the row under the header.
        pub(super) connection_handler:
            RefCell<Option<(glib::WeakRef<model::Client>, glib::SignalHandlerId)>>,
        #[template_child]
        pub(super) connection_revealer: TemplateChild<gtk::Revealer>,
        #[template_child]
        pub(super) connection_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) premium_section: TemplateChild<gtk::gio::Menu>,
        #[template_child]
        pub(super) proxy_shield_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) main_view: TemplateChild<adw::ToolbarView>,
        #[template_child]
        pub(super) search: TemplateChild<Search>,
        #[template_child]
        pub(super) title_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) archive_unread_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) snow: TemplateChild<ui::Snow>,
        #[template_child]
        pub(super) folder_bar: TemplateChild<ui::SidebarChatFolderBar>,
        #[template_child]
        pub(super) folder_pager: TemplateChild<FolderPager>,
        #[template_child]
        pub(super) folder_rail: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) topic_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) chat_rail: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) topics_title: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) topic_list: TemplateChild<super::SidebarTopicList>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sidebar {
        const NAME: &'static str = "PaplSidebar";
        type Type = super::Sidebar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            // The template instantiates the stories strip by type name.
            crate::ui::session::stories::StoriesStrip::ensure_type();
            FolderPager::ensure_type();
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action("sidebar.show-sessions", None, move |widget, _, _| {
                widget.show_sessions();
            });

            klass.install_action("sidebar.start-search", None, move |widget, _, _| {
                widget.begin_chats_search();
            });

            klass.install_action("sidebar.show-proxies", None, move |widget, _, _| {
                widget.show_proxies();
            });

            klass.install_action("sidebar.show-archived-chats", None, move |widget, _, _| {
                widget.show_archived_chats();
            });

            klass.install_action("sidebar.forum-new-topic", None, move |widget, _, _| {
                let Some(chat) = widget.selected_chat().filter(|chat| chat.is_forum()) else {
                    return;
                };
                let Some(window) = widget.root().and_downcast::<gtk::Window>() else {
                    return;
                };
                super::super::forum::show_topic_dialog(&window, &chat, None);
            });

            klass.install_action("sidebar.forum-unified", None, move |widget, _, _| {
                // Flip the open forum to the unified (messages) view: show the
                // chat list again right away and persist the preference.
                if let Some(chat) = widget.selected_chat().filter(|chat| chat.is_forum()) {
                    widget.pop_to_chats();
                    // One pane: the topic list was all there was to see.
                    if widget.compact()
                        && let Some(session) = utils::ancestor::<_, ui::Session>(widget)
                    {
                        session.show_chat_content();
                    }
                    let client_id = chat.session_().client_().id();
                    let chat_id = chat.id();
                    utils::spawn(async move {
                        if let Err(e) =
                            tdlib::functions::toggle_chat_view_as_topics(chat_id, false, client_id)
                                .await
                        {
                            log::warn!("Failed to switch the forum to messages view: {e:?}");
                        }
                    });
                }
            });

            klass.install_action("sidebar.topics-back", None, move |widget, _, _| {
                widget.pop_to_chats();
            });

            // What a frame of the chat list costs (`perf.rs`).
            if crate::config::PROFILE == "Devel" {
                klass.install_action(
                    "sidebar.bench",
                    Some(glib::VariantTy::STRING),
                    |widget, _, target| match target.and_then(|t| t.str()).and_then(perf::parse) {
                        Some((pixels, frames)) => perf::run(widget.upcast_ref(), pixels, frames),
                        None => log::warn!("sidebar.bench: expected PIXELS_PER_FRAME:FRAMES"),
                    },
                );
                // The chat list on screen, looked at and driven by name
                // (`canvas_list.rs`): writes `sidebar-list.txt`.
                klass.install_action(
                    "sidebar.dev-list",
                    Some(glib::VariantTy::STRING),
                    |widget, _, target| {
                        let command = target.and_then(|t| t.str()).unwrap_or("state");
                        let mut found: Option<canvas_list::CanvasList> = None;
                        utils::for_each_descendant::<_, canvas_list::CanvasList>(widget, &mut |list| {
                            if list.is_mapped() {
                                found = Some(list.clone());
                            }
                        });
                        let text = match found {
                            Some(list) => {
                                let done = command == "state" || list.dev_command(command);
                                format!("{}: {command}\n{}", if done { "ok" } else { "error" }, list.debug_state())
                            }
                            None => "error: no canvas list on screen\n".to_owned(),
                        };
                        let path = crate::automation::output_dir().join("sidebar-list.txt");
                        if let Err(e) = std::fs::write(&path, text) {
                            log::warn!("sidebar.dev-list: failed to write {}: {e:?}", path.display());
                        }
                    },
                );
            }
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[gtk::template_callbacks]
    impl Sidebar {
        fn set_selected_chat(&self, chat: Option<&model::Chat>) {
            let obj = self.obj();
            // No early return on the same chat: the chat list re-activates the
            // selected row on every click, and that must re-open the topic list.
            if let Some((watched, id)) = self.is_forum_handler.take() {
                watched.disconnect(id);
            }
            // A forum is only recognizable once its supergroup info has
            // arrived; watching `is-forum` lets a late load still open the
            // topic list instead of leaving the chat in plain view.
            if let Some(chat) = chat {
                let chat_type = chat.chat_type();
                if let Some(supergroup) = chat_type.supergroup() {
                    let id = supergroup.connect_is_forum_notify(clone!(
                        #[weak(rename_to = sidebar)]
                        obj,
                        move |_| sidebar.sync_topics_page()
                    ));
                    self.is_forum_handler
                        .replace(Some((supergroup.clone(), id)));
                }
            }
            self.selected_chat.set(chat);
            obj.sync_topics_page();
            obj.notify_selected_chat();
        }

        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = &*self.obj();
            if obj.session().as_ref() == session {
                return;
            }

            if let Some((weak, id)) = self.archive_handler.take()
                && let Some(list) = weak.upgrade()
            {
                list.disconnect(id);
            }

            if let Some((weak, id)) = self.proxy_handler.take()
                && let Some(manager) = weak.upgrade()
            {
                manager.disconnect(id);
            }
            obj.update_shield_styling(false);

            if let Some((weak, id)) = self.star_handler.take()
                && let Some(session) = weak.upgrade()
            {
                session.disconnect(id);
            }
            obj.fill_premium_section(session.map_or(0, |session| session.star_balance()));

            if let Some(bar) = self.call_bar.take() {
                self.main_view.remove(&bar);
            }
            if let Some(banners) = self.banners.take() {
                self.main_view.remove(&banners);
            }
            if let Some((weak, id)) = self.connection_handler.take()
                && let Some(client) = weak.upgrade()
            {
                client.disconnect(id);
            }
            obj.show_connection_state(model::ConnectionState::Ready);

            if let Some(session) = session {
                let banners = banners::new(session);
                self.main_view.add_top_bar(&banners);
                self.banners.replace(Some(banners));

                let client = session.client_();
                let id = client.connect_connection_state_notify(clone!(
                    #[weak]
                    obj,
                    move |client| obj.show_connection_state(client.connection_state())
                ));
                obj.show_connection_state(client.connection_state());
                self.connection_handler
                    .replace(Some((client.downgrade(), id)));

                // The bar hides itself while there is no call (see `CallBar`).
                let bar = adw::Bin::new();
                bar.set_child(Some(&ui::session::calls::CallBar::new(session)));
                obj.bind_property("compact", &bar, "visible")
                    .sync_create()
                    .build();
                self.main_view.add_bottom_bar(&bar);
                self.call_bar.replace(Some(bar));

                let id = session.connect_star_balance_notify(clone!(
                    #[weak]
                    obj,
                    move |session| obj.fill_premium_section(session.star_balance())
                ));
                self.star_handler.replace(Some((session.downgrade(), id)));

                let list = session.archive_chat_list();
                let id = list.connect_items_changed(clone!(
                    #[weak]
                    obj,
                    move |chat_list, _, _, _| {
                        if chat_list.n_items() == 0 {
                            obj.imp().navigation_view.pop_to_tag("chats");
                        }
                    }
                ));
                self.archive_handler.replace(Some((list.downgrade(), id)));

                let manager = session.client_().proxies();
                let id = manager.connect_active_proxy_id_notify(clone!(
                    #[weak]
                    obj,
                    move |manager| obj.update_shield_styling(manager.active_proxy_id() != 0)
                ));
                log::debug!(
                    "sidebar: proxy shield wired, active={}",
                    manager.active_proxy_id()
                );
                obj.update_shield_styling(manager.active_proxy_id() != 0);
                self.proxy_handler.replace(Some((manager.downgrade(), id)));
            }

            self.session.set(session);
            obj.notify_session();
        }

        /// Gives the rail of chats beside the forum topics its model while
        /// it is on screen, and takes it away otherwise.
        ///
        /// The rail is a list view of the selected folder. With the model
        /// always set it made up to 200 avatar rows for every folder
        /// switched to, and took part in every change of that folder's
        /// chats, on a phone too, where it is never shown.
        fn sync_chat_rail(&self) {
            let list = self
                .chat_rail
                .is_mapped()
                .then(|| self.folder_bar.selected_chat_list())
                .flatten();
            let shown = self
                .chat_rail
                .model()
                .and_downcast::<gtk::SingleSelection>()
                .and_then(|selection| selection.model());
            if shown != list.clone().and_upcast::<gtk::gio::ListModel>() {
                self.chat_rail
                    .set_model(list.map(|list| gtk::SingleSelection::new(Some(list))).as_ref());
            }
        }

        #[template_callback]
        fn rail_activate(&self, pos: u32) {
            let Some(item) = self
                .chat_rail
                .model()
                .and_downcast::<gtk::SingleSelection>()
                .and_then(|selection| selection.item(pos))
                .and_downcast::<model::ChatListItem>()
            else {
                return;
            };
            let obj = self.obj();
            obj.set_selected_chat(Some(&item.chat_()));
            if let Some(session) = crate::utils::ancestor::<_, crate::ui::Session>(&*obj) {
                session.show_chat_content();
            }
        }

        #[template_callback]
        fn close_search(&self) {
            self.navigation_view.pop_to_tag("chats");
        }

        fn update_loading_shimmer(&self) {
            // Drop the handler for the previously displayed list.
            if let Some((weak, id)) = self.loading_handler.take()
                && let Some(list) = weak.upgrade()
            {
                list.disconnect(id);
            }

            let title_stack = self.title_stack.get();
            let list = self.folder_bar.selected_chat_list();

            set_header_loading(&title_stack, list.as_ref().is_some_and(|l| l.loading()));

            if let Some(list) = list {
                let id = list.connect_notify_local(
                    Some("loading"),
                    clone!(
                        #[weak]
                        title_stack,
                        move |list: &model::ChatList, _| {
                            set_header_loading(&title_stack, list.loading());
                        }
                    ),
                );
                self.loading_handler.replace(Some((list.downgrade(), id)));
            }
        }
    }

    impl ObjectImpl for Sidebar {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            // Every page (chats, search, sessions, archive) gets the width of
            // the widest one: the sidebar must not jump when a page is pushed.
            self.navigation_view.set_hhomogeneous(true);

            // Until a session says otherwise the header shows its title.
            obj.show_connection_state(model::ConnectionState::Ready);

            // Place the chat-folder bar either along the top (horizontal) or as a rail
            // on the far left (vertical), following the setting live.
            let settings = utils::PaperPlaneSettings::default();
            obj.apply_folder_layout(settings.boolean("vertical-folders"));
            settings.connect_changed(
                Some("vertical-folders"),
                clone!(
                    #[weak]
                    obj,
                    move |settings, _| {
                        obj.apply_folder_layout(settings.boolean("vertical-folders"));
                    }
                ),
            );
            // The theme switcher at the top of the main menu: three radios driven by
            // the `color-scheme` setting, applied as soon as it changes.
            let theme_actions = gtk::gio::SimpleActionGroup::new();
            theme_actions.add_action(&settings.create_action("color-scheme"));
            obj.insert_action_group("theme", Some(&theme_actions));
            settings.connect_changed(Some("color-scheme"), |settings, _| {
                adw::StyleManager::default().set_color_scheme(
                    match settings.string("color-scheme").as_str() {
                        "light" => adw::ColorScheme::ForceLight,
                        "dark" => adw::ColorScheme::ForceDark,
                        _ => adw::ColorScheme::PreferLight,
                    },
                );
            });
            let _ = self.settings.set(settings);

            obj.fill_premium_section(obj.session().map_or(0, |session| session.star_balance()));

            let session_expr = Self::Type::this_expression("session");

            session_expr
                .chain_property::<model::ClientStateSession>("chat-folder-list")
                .chain_property::<model::ChatFolderList>("has-folders")
                .bind(&self.folder_bar.get(), "visible", Some(obj));

            let archive_chat_list_expr =
                session_expr.chain_property::<model::ClientStateSession>("archive-chat-list");

            let archive_chat_list_unread_count_expr =
                archive_chat_list_expr.chain_property::<model::ChatList>("unread-chat-count");

            archive_chat_list_expr
                .chain_property::<model::ChatList>("len")
                .chain_closure::<String>(closure!(|_: Self::Type, len: u32| {
                    if len > 0 {
                        "archive-button"
                    } else {
                        "chats-label"
                    }
                }))
                .bind(&self.title_stack.get(), "visible-child-name", Some(obj));

            archive_chat_list_unread_count_expr.bind(
                &self.archive_unread_label.get(),
                "label",
                Some(obj),
            );
            archive_chat_list_unread_count_expr.bind(
                &self.archive_unread_label.get(),
                "visible",
                Some(obj),
            );

            // Shimmer the header title while the chat list currently on screen is
            // still loading. Re-target whenever the displayed folder changes.
            self.folder_bar.connect_notify_local(
                Some("selected-chat-list"),
                clone!(
                    #[weak]
                    obj,
                    move |_, _| {
                        obj.imp().update_loading_shimmer();
                        obj.imp().sync_chat_rail();
                    }
                ),
            );
            self.update_loading_shimmer();

            self.chat_rail.connect_map(clone!(
                #[weak]
                obj,
                move |_| obj.imp().sync_chat_rail()
            ));
            self.chat_rail.connect_unmap(clone!(
                #[weak]
                obj,
                move |_| obj.imp().sync_chat_rail()
            ));

            // The tab indicator travels with a folder swipe.
            let folder_bar = self.folder_bar.get();
            for property in ["peek-chat-list", "peek-progress"] {
                self.folder_pager.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak]
                        folder_bar,
                        move |pager, _| {
                            folder_bar
                                .set_peek(pager.peek_chat_list().as_ref(), pager.peek_progress());
                        }
                    ),
                );
            }
        }

        fn dispose(&self) {
            if let Some((weak, id)) = self.archive_handler.take()
                && let Some(list) = weak.upgrade()
            {
                list.disconnect(id);
            }
            if let Some((watched, id)) = self.is_forum_handler.take() {
                watched.disconnect(id);
            }
            if let Some((weak, id)) = self.star_handler.take()
                && let Some(session) = weak.upgrade()
            {
                session.disconnect(id);
            }
            if let Some((weak, id)) = self.loading_handler.take()
                && let Some(list) = weak.upgrade()
            {
                list.disconnect(id);
            }
            if let Some((weak, id)) = self.connection_handler.take()
                && let Some(client) = weak.upgrade()
            {
                client.disconnect(id);
            }
            self.dispose_template();
        }
    }

    impl WidgetImpl for Sidebar {
        fn realize(&self) {
            self.parent_realize();
            // The frames of start-up: `PAPER_PLANE_SIDEBAR_BENCH=0:FRAMES`
            // records them from the first one (`perf.rs`).
            if crate::config::PROFILE == "Devel"
                && let Some((pixels, frames)) = std::env::var("PAPER_PLANE_SIDEBAR_BENCH")
                    .ok()
                    .as_deref()
                    .and_then(perf::parse)
            {
                perf::run(self.obj().upcast_ref(), pixels, frames);
            }
        }
    }

    fn set_header_loading(title_stack: &gtk::Stack, loading: bool) {
        if loading {
            title_stack.add_css_class("chatlist-loading");
        } else {
            title_stack.remove_css_class("chatlist-loading");
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sidebar(ObjectSubclass<imp::Sidebar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The text for a connection state; `None` while connected.
pub(crate) fn connection_state_label(state: model::ConnectionState) -> Option<String> {
    use gettextrs::gettext;

    match state {
        model::ConnectionState::WaitingForNetwork => Some(gettext("Waiting for network…")),
        model::ConnectionState::ConnectingToProxy => Some(gettext("Connecting to proxy…")),
        model::ConnectionState::Connecting => Some(gettext("Connecting…")),
        model::ConnectionState::Updating => Some(gettext("Updating…")),
        model::ConnectionState::Ready => None,
    }
}

/// Whether activating a chat row shows the forum's topic list instead of
/// revealing the chat: only on the one-pane layout, only for a forum that is
/// viewed as topics, and only from the main list (the topic list is a page
/// of it; the archive and the search results are other pages).
pub(crate) fn opens_topic_list_first(
    compact: bool,
    is_forum: bool,
    view_as_topics: bool,
    on_main_page: bool,
) -> bool {
    compact && is_forum && view_as_topics && on_main_page
}

impl Sidebar {
    /// On the one-pane layout, shows `chat`'s topic list in place of the
    /// chat list and returns true; the caller then leaves the chat page
    /// alone. Returns false when the chat should be revealed as usual.
    pub(crate) fn show_topics_first(&self, chat: &model::Chat) -> bool {
        let imp = self.imp();
        let on_main_page = imp
            .navigation_view
            .visible_page()
            .and_then(|page| page.tag())
            .is_some_and(|tag| tag == "chats");
        if !opens_topic_list_first(
            self.compact(),
            chat.is_forum(),
            chat.view_as_topics(),
            on_main_page,
        ) {
            return false;
        }
        self.sync_topics_page();
        imp.topic_stack.visible_child_name().as_deref() == Some("topics")
    }

    /// Shows the connection state in a row under the header while TDLib is
    /// not connected.
    fn show_connection_state(&self, state: model::ConnectionState) {
        let imp = self.imp();
        match connection_state_label(state) {
            Some(label) => {
                imp.connection_label.set_label(&label);
                imp.connection_revealer.set_reveal_child(true);
            }
            None => imp.connection_revealer.set_reveal_child(false),
        }
    }

    /// Rebuilds the Premium part of the main menu; the Stars entry carries
    /// the balance once the account owns any.
    fn fill_premium_section(&self, star_balance: i64) {
        use gettextrs::gettext;

        let section = self.imp().premium_section.get();
        section.remove_all();
        section.append(
            Some(&gettext("Telegram Pre_mium")),
            Some("session.show-premium"),
        );
        let stars = if star_balance > 0 {
            crate::i18n::gettext_f(
                "Telegram St_ars ({count})",
                &[("count", &star_balance.to_string())],
            )
        } else {
            gettext("Telegram St_ars")
        };
        section.append(Some(&stars), Some("session.show-stars"));
        section.append(
            Some(&gettext("Telegram _Business")),
            Some("session.business-settings"),
        );
    }

    /// Keeps the topic list in step with the selection: a forum collapses the
    /// chat list to an avatar rail and opens the topic column next to it
    /// (tdesktop) — the header and folder bar never leave; anything else
    /// restores the full chat list.
    pub(crate) fn sync_topics_page(&self) {
        let imp = self.imp();
        let Some(chat) = self.selected_chat().filter(|chat| chat.is_forum()) else {
            imp.topic_stack.set_visible_child_name("chats");
            return;
        };
        imp.topic_list.set_chat(Some(&chat));
        // Re-entering the topic list refreshes the snapshot (unread badges
        // and previews do not ride on updateForumTopic).
        if let Some(list) = chat.try_forum_topic_list() {
            list.refresh();
        }
        // Chat-level mute shows as a bell in the topic list header (tdesktop).
        // shortcut: refreshed on selection, not live on a mute toggle.
        let mut title = chat.title();
        if chat.is_muted() {
            title.push_str(" \u{1f515}");
        }
        imp.topics_title.set_text(&title);
        imp.topic_stack.set_visible_child_name("topics");
    }

    /// Returns the sidebar to its chat list (topic list Escape/back). The
    /// forum stays selected; re-clicking its rail avatar opens topics again.
    pub(crate) fn pop_to_chats(&self) {
        self.imp().topic_stack.set_visible_child_name("chats");
    }

    /// Moves the chat-folder bar between the top toolbar (horizontal) and a rail on the
    /// far left (vertical), matching the `vertical-folders` preference.
    fn apply_folder_layout(&self, vertical: bool) {
        let imp = self.imp();
        let bar = imp.folder_bar.get();
        let rail: &gtk::Widget = imp.folder_rail.upcast_ref();
        let in_rail = bar.parent().as_ref() == Some(rail);

        if vertical && !in_rail {
            if bar.parent().is_some() {
                imp.main_view.remove(&bar);
            }
            bar.set_vertical(true);
            bar.set_vexpand(true);
            imp.folder_rail.append(&bar);
        } else if !vertical && in_rail {
            imp.folder_rail.remove(&bar);
            bar.set_vertical(false);
            bar.set_vexpand(false);
            imp.main_view.add_top_bar(&bar);
        }
    }

    pub(crate) fn show_sessions(&self) {
        self.imp().navigation_view.push_by_tag("sessions");
    }

    pub(crate) fn begin_chats_search(&self) {
        let imp = self.imp();
        imp.search.reset();
        imp.search.grab_focus();
        imp.navigation_view.push_by_tag("search");
    }

    /// Opens the proxy settings for the current session's client.
    fn show_proxies(&self) {
        let Some(client) = utils::ancestor::<_, ui::Session>(self)
            .and_then(|session| session.model())
            .map(|model| model.client_())
        else {
            return;
        };
        let Some(window) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };
        ui::ProxyWindow::new(&window, &client);
    }

    /// Accent-tinted shield while a proxy carries the traffic, theme default
    /// otherwise.
    fn update_shield_styling(&self, proxy_on: bool) {
        let button = self.imp().proxy_shield_button.get();
        if proxy_on {
            button.add_css_class("proxy-shield-on");
        } else {
            button.remove_css_class("proxy-shield-on");
        }
    }

    pub(crate) fn show_archived_chats(&self) {
        self.imp().navigation_view.push_by_tag("archived-chats");
    }
}

#[cfg(test)]
mod tests {
    use super::opens_topic_list_first;

    #[test]
    fn a_forum_shows_its_topics_first_only_on_one_pane() {
        // Phone, forum viewed as topics, tapped in the main list.
        assert!(opens_topic_list_first(true, true, true, true));
        // Two panes show the topics beside the chat.
        assert!(!opens_topic_list_first(false, true, true, true));
        // "View as Messages" and ordinary chats open the chat.
        assert!(!opens_topic_list_first(true, true, false, true));
        assert!(!opens_topic_list_first(true, false, true, true));
        // From the archive page the topic list is not on screen.
        assert!(!opens_topic_list_first(true, true, true, false));
    }
}

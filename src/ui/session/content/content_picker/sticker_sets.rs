//! The sticker sets management dialog opened from the picker's sticker rail:
//! the installed sets (reorder, archive, remove), trending sets, archived sets
//! and a server-side search to add new ones.
//!
//! Every list is a virtualized `GtkListView`; a row only loads its cover while
//! it is mapped (see the virtualized-list rules in `AGENTS.md`).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gettextrs::ngettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::model;
use crate::ui;
use crate::utils;

/// Sets fetched per page of the trending and archived lists.
const PAGE_SIZE: i32 = 50;
const COVER_SIZE: i32 = 40;

/// Which list a row belongs to; decides the buttons it offers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ListKind {
    Installed,
    Trending,
    Archived,
    Search,
}

/// The order of `ids` after moving the element at `from` to `to`, or `None`
/// when the move is out of range or a no-op. This is the list sent to
/// `reorderInstalledStickerSets`.
pub(super) fn moved_order(ids: &[i64], from: usize, to: usize) -> Option<Vec<i64>> {
    if from >= ids.len() || to >= ids.len() || from == to {
        return None;
    }
    let mut order = ids.to_vec();
    let id = order.remove(from);
    order.insert(to, id);
    Some(order)
}

/// The `offset_sticker_set_id` of the next `getArchivedStickerSets` page: the
/// identifier of the last set already shown, 0 for the first page.
pub(super) fn archived_offset(shown_ids: &[i64]) -> i64 {
    shown_ids.last().copied().unwrap_or(0)
}

struct Manager {
    session: glib::WeakRef<model::ClientStateSession>,
    client_id: i32,
    installed: gio::ListStore,
    trending: gio::ListStore,
    archived: gio::ListStore,
    search: gio::ListStore,
    trending_done: Cell<bool>,
    archived_done: Cell<bool>,
    loading_trending: Cell<bool>,
    loading_archived: Cell<bool>,
    search_generation: Cell<u64>,
    /// Whether anything changed, so the picker reloads its sticker page on close.
    changed: Cell<bool>,
    toasts: adw::ToastOverlay,
    scale: i32,
}

/// Presents the management dialog over `parent`; `on_changed` runs after it
/// closes if the installed sets were modified.
pub(super) fn present(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    on_changed: impl Fn() + 'static,
) {
    let manager = Rc::new(Manager {
        session: session.downgrade(),
        client_id: session.client_().id(),
        installed: gio::ListStore::new::<glib::BoxedAnyObject>(),
        trending: gio::ListStore::new::<glib::BoxedAnyObject>(),
        archived: gio::ListStore::new::<glib::BoxedAnyObject>(),
        search: gio::ListStore::new::<glib::BoxedAnyObject>(),
        trending_done: Cell::new(false),
        archived_done: Cell::new(false),
        loading_trending: Cell::new(false),
        loading_archived: Cell::new(false),
        search_generation: Cell::new(0),
        changed: Cell::new(false),
        toasts: adw::ToastOverlay::new(),
        scale: parent.scale_factor().max(1),
    });

    let stack = adw::ViewStack::new();
    let installed_page = list_page(&manager, ListKind::Installed, &manager.installed);
    stack
        .add_titled(&installed_page, Some("installed"), &gettext("Installed"))
        .set_icon_name(Some("emoji-symbols-symbolic"));

    let trending_page = list_page(&manager, ListKind::Trending, &manager.trending);
    trending_page.connect_edge_reached(clone!(
        #[strong]
        manager,
        move |_, position| {
            if position == gtk::PositionType::Bottom {
                load_trending(&manager);
            }
        }
    ));
    stack
        .add_titled(&trending_page, Some("trending"), &gettext("Trending"))
        .set_icon_name(Some("starred-symbolic"));

    let archived_page = list_page(&manager, ListKind::Archived, &manager.archived);
    archived_page.connect_edge_reached(clone!(
        #[strong]
        manager,
        move |_, position| {
            if position == gtk::PositionType::Bottom {
                load_archived(&manager);
            }
        }
    ));
    stack
        .add_titled(&archived_page, Some("archived"), &gettext("Archived"))
        .set_icon_name(Some("folder-symbolic"));

    // Trending and archived sets are only fetched once their page is opened.
    stack.connect_visible_child_name_notify(clone!(
        #[strong]
        manager,
        move |stack| match stack.visible_child_name().as_deref() {
            Some("trending") if manager.trending.n_items() == 0 => load_trending(&manager),
            Some("archived") if manager.archived.n_items() == 0 => load_archived(&manager),
            _ => {}
        }
    ));

    let search_page = list_page(&manager, ListKind::Search, &manager.search);
    let outer = gtk::Stack::new();
    outer.set_vexpand(true);
    outer.add_named(&stack, Some("browse"));
    outer.add_named(&search_page, Some("search"));

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search sticker sets"))
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    search_entry.connect_search_changed(clone!(
        #[strong]
        manager,
        #[weak]
        outer,
        move |entry| {
            let query = entry.text().trim().to_owned();
            let generation = manager.search_generation.get() + 1;
            manager.search_generation.set(generation);
            if query.is_empty() {
                outer.set_visible_child_name("browse");
                manager.search.remove_all();
                return;
            }
            outer.set_visible_child_name("search");
            search_sets(&manager, query, generation);
        }
    ));

    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Wide)
        .build();
    let header = adw::HeaderBar::builder().title_widget(&switcher).build();

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&search_entry);
    content.append(&outer);
    manager.toasts.set_child(Some(&content));

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&manager.toasts));

    let dialog = adw::Dialog::builder()
        .title(gettext("Sticker Sets"))
        .content_width(460)
        .content_height(560)
        .child(&toolbar)
        .build();
    dialog.connect_closed(clone!(
        #[strong]
        manager,
        move |_| {
            if manager.changed.get() {
                on_changed();
            }
        }
    ));
    dialog.present(Some(parent));

    load_installed(&manager);
}

/// A scrolled, virtualized list of sticker set rows of one kind.
fn list_page(manager: &Rc<Manager>, kind: ListKind, store: &gio::ListStore) -> gtk::ScrolledWindow {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_bind(clone!(
        #[strong]
        manager,
        move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(info) = item
                .item()
                .and_downcast::<glib::BoxedAnyObject>()
                .map(|boxed| boxed.borrow::<tdlib::types::StickerSetInfo>().clone())
            else {
                return;
            };
            item.set_activatable(false);
            item.set_child(Some(&set_row(&manager, kind, &info)));
        }
    ));
    factory.connect_unbind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(gtk::Widget::NONE);
    });

    let list = gtk::ListView::new(
        Some(gtk::NoSelection::new(Some(store.clone()))),
        Some(factory),
    );
    list.add_css_class("navigation-sidebar");

    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build()
}

/// One set: cover, title, sticker count and the buttons its list offers.
fn set_row(
    manager: &Rc<Manager>,
    kind: ListKind,
    info: &tdlib::types::StickerSetInfo,
) -> gtk::Widget {
    let picture = gtk::Picture::builder()
        .width_request(COVER_SIZE)
        .height_request(COVER_SIZE)
        .content_fit(gtk::ContentFit::Contain)
        .can_shrink(true)
        .valign(gtk::Align::Center)
        .build();

    let title = gtk::Label::builder()
        .label(&info.title)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let subtitle = gtk::Label::builder()
        .label(
            ngettext("{} sticker", "{} stickers", info.size.max(0) as u32)
                .replace("{}", &info.size.to_string()),
        )
        .xalign(0.0)
        .build();
    subtitle.add_css_class("caption");
    subtitle.add_css_class("dim-label");
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 0);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    texts.append(&title);
    texts.append(&subtitle);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    row.append(&picture);
    row.append(&texts);

    let set_id = info.id;
    match kind {
        ListKind::Installed => {
            let up = icon_button("go-up-symbolic", &gettext("Move Up"));
            up.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| move_installed(&manager, set_id, -1)
            ));
            let down = icon_button("go-down-symbolic", &gettext("Move Down"));
            down.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| move_installed(&manager, set_id, 1)
            ));
            let archive = icon_button("folder-symbolic", &gettext("Archive"));
            archive.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| change_set(&manager, ListKind::Installed, set_id, false, true)
            ));
            let remove = icon_button("user-trash-symbolic", &gettext("Remove"));
            remove.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| change_set(&manager, ListKind::Installed, set_id, false, false)
            ));
            for button in [up, down, archive, remove] {
                row.append(&button);
            }
        }
        ListKind::Archived => {
            let restore = text_button(&gettext("Restore"));
            restore.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| change_set(&manager, ListKind::Archived, set_id, true, false)
            ));
            row.append(&restore);
            let remove = icon_button("user-trash-symbolic", &gettext("Remove"));
            remove.connect_clicked(clone!(
                #[strong]
                manager,
                move |_| change_set(&manager, ListKind::Archived, set_id, false, false)
            ));
            row.append(&remove);
        }
        ListKind::Trending | ListKind::Search => {
            if info.is_installed && !info.is_archived {
                let added = gtk::Image::from_icon_name("object-select-symbolic");
                added.set_tooltip_text(Some(&gettext("Added")));
                added.add_css_class("dim-label");
                row.append(&added);
            } else {
                let add = text_button(&gettext("Add"));
                add.add_css_class("suggested-action");
                add.connect_clicked(clone!(
                    #[strong]
                    manager,
                    move |_| change_set(&manager, kind, set_id, true, false)
                ));
                row.append(&add);
            }
        }
    }

    // The cover is fetched only while the row is on screen; unmapping clears
    // the demand flag, which cancels a queued decode.
    let cover = info.covers.first().cloned();
    let thumbnail = info.thumbnail.as_ref().and_then(|thumbnail| {
        matches!(
            thumbnail.format,
            tdlib::enums::ThumbnailFormat::Jpeg
                | tdlib::enums::ThumbnailFormat::Png
                | tdlib::enums::ThumbnailFormat::Webp
        )
        .then(|| thumbnail.file.clone())
    });
    let demand = Rc::new(Cell::new(false));
    let loaded = Rc::new(Cell::new(false));
    let pixel_size = COVER_SIZE * manager.scale;
    let session = manager.session.clone();
    row.connect_map(clone!(
        #[strong]
        demand,
        #[weak]
        picture,
        move |_| {
            demand.set(true);
            if loaded.get() {
                return;
            }
            let Some(session) = session.upgrade() else {
                return;
            };
            let (cover, thumbnail) = (cover.clone(), thumbnail.clone());
            let (demand, loaded) = (demand.clone(), loaded.clone());
            utils::spawn(async move {
                let result = if let Some(cover) = cover {
                    ui::load_picker_preview(&cover, pixel_size, &session, demand).await
                } else if let Some(thumbnail) = thumbnail {
                    ui::load_picker_file_preview(thumbnail, pixel_size, &session, demand).await
                } else {
                    return;
                };
                if let Ok(texture) = result {
                    loaded.set(true);
                    picture.set_paintable(Some(&texture));
                }
            });
        }
    ));
    row.connect_unmap(move |_| demand.set(false));

    row.upcast()
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.set_tooltip_text(Some(tooltip));
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    button
}

fn text_button(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_valign(gtk::Align::Center);
    button
}

fn store_of(manager: &Manager, kind: ListKind) -> &gio::ListStore {
    match kind {
        ListKind::Installed => &manager.installed,
        ListKind::Trending => &manager.trending,
        ListKind::Archived => &manager.archived,
        ListKind::Search => &manager.search,
    }
}

fn store_ids(store: &gio::ListStore) -> Vec<i64> {
    store
        .iter::<glib::BoxedAnyObject>()
        .flatten()
        .map(|boxed| boxed.borrow::<tdlib::types::StickerSetInfo>().id)
        .collect()
}

fn boxed_sets(sets: Vec<tdlib::types::StickerSetInfo>) -> Vec<glib::BoxedAnyObject> {
    sets.into_iter().map(glib::BoxedAnyObject::new).collect()
}

fn toast(manager: &Manager, text: String) {
    manager.toasts.add_toast(adw::Toast::new(&text));
}

fn load_installed(manager: &Rc<Manager>) {
    let client_id = manager.client_id;
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            match tdlib::functions::get_installed_sticker_sets(
                tdlib::enums::StickerType::Regular,
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::StickerSets::StickerSets(data)) => {
                    let rows = boxed_sets(data.sets);
                    manager
                        .installed
                        .splice(0, manager.installed.n_items(), &rows);
                }
                Err(e) => log::warn!("Failed to load installed sticker sets: {}", e.message),
            }
        }
    ));
}

fn load_trending(manager: &Rc<Manager>) {
    if manager.trending_done.get() || manager.loading_trending.replace(true) {
        return;
    }
    let client_id = manager.client_id;
    let offset = manager.trending.n_items() as i32;
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            let result = tdlib::functions::get_trending_sticker_sets(
                tdlib::enums::StickerType::Regular,
                offset,
                PAGE_SIZE,
                client_id,
            )
            .await;
            manager.loading_trending.set(false);
            match result {
                Ok(tdlib::enums::TrendingStickerSets::TrendingStickerSets(data)) => {
                    let received = data.sets.len() as i32;
                    let rows = boxed_sets(data.sets);
                    manager
                        .trending
                        .splice(manager.trending.n_items(), 0, &rows);
                    if received == 0 || offset + received >= data.total_count {
                        manager.trending_done.set(true);
                    }
                }
                Err(e) => {
                    log::warn!("Failed to load trending sticker sets: {}", e.message);
                    manager.trending_done.set(true);
                }
            }
        }
    ));
}

fn load_archived(manager: &Rc<Manager>) {
    if manager.archived_done.get() || manager.loading_archived.replace(true) {
        return;
    }
    let client_id = manager.client_id;
    let offset = archived_offset(&store_ids(&manager.archived));
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            let result = tdlib::functions::get_archived_sticker_sets(
                tdlib::enums::StickerType::Regular,
                offset,
                PAGE_SIZE,
                client_id,
            )
            .await;
            manager.loading_archived.set(false);
            match result {
                Ok(tdlib::enums::StickerSets::StickerSets(data)) => {
                    if data.sets.is_empty() {
                        manager.archived_done.set(true);
                    }
                    let rows = boxed_sets(data.sets);
                    manager
                        .archived
                        .splice(manager.archived.n_items(), 0, &rows);
                    if manager.archived.n_items() as i32 >= data.total_count {
                        manager.archived_done.set(true);
                    }
                }
                Err(e) => {
                    log::warn!("Failed to load archived sticker sets: {}", e.message);
                    manager.archived_done.set(true);
                }
            }
        }
    ));
}

fn search_sets(manager: &Rc<Manager>, query: String, generation: u64) {
    let client_id = manager.client_id;
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            let result = tdlib::functions::search_sticker_sets(
                tdlib::enums::StickerType::Regular,
                query,
                client_id,
            )
            .await;
            if manager.search_generation.get() != generation {
                return;
            }
            match result {
                Ok(tdlib::enums::StickerSets::StickerSets(data)) => {
                    let rows = boxed_sets(data.sets);
                    manager.search.splice(0, manager.search.n_items(), &rows);
                }
                Err(e) => {
                    log::warn!("Failed to search sticker sets: {}", e.message);
                    manager.search.remove_all();
                }
            }
        }
    ));
}

/// Moves an installed set one place up (`delta` -1) or down (+1): the row
/// moves at once (keeping its object), then the new order is sent to TDLib.
fn move_installed(manager: &Rc<Manager>, set_id: i64, delta: i32) {
    let ids = store_ids(&manager.installed);
    let Some(from) = ids.iter().position(|id| *id == set_id) else {
        return;
    };
    let Some(to) = from.checked_add_signed(delta as isize) else {
        return;
    };
    let Some(order) = moved_order(&ids, from, to) else {
        return;
    };

    if let Some(item) = manager.installed.item(from as u32) {
        manager.installed.remove(from as u32);
        manager.installed.insert(to as u32, &item);
    }
    manager.changed.set(true);

    let client_id = manager.client_id;
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            if let Err(e) = tdlib::functions::reorder_installed_sticker_sets(
                tdlib::enums::StickerType::Regular,
                order,
                client_id,
            )
            .await
            {
                log::warn!("Failed to reorder sticker sets: {}", e.message);
                toast(&manager, gettext("Could not reorder the sticker sets"));
                // Fall back to the server's order.
                load_installed(&manager);
            }
        }
    ));
}

/// Installs, archives or removes a set (`changeStickerSet`) and updates the
/// lists it is shown in.
fn change_set(
    manager: &Rc<Manager>,
    kind: ListKind,
    set_id: i64,
    is_installed: bool,
    is_archived: bool,
) {
    let client_id = manager.client_id;
    utils::spawn(clone!(
        #[strong]
        manager,
        async move {
            if let Err(e) =
                tdlib::functions::change_sticker_set(set_id, is_installed, is_archived, client_id)
                    .await
            {
                log::warn!("Failed to change sticker set {set_id}: {}", e.message);
                toast(&manager, gettext("Could not update the sticker set"));
                return;
            }
            manager.changed.set(true);

            let store = store_of(&manager, kind);
            let position = store_ids(store).iter().position(|id| *id == set_id);
            match (kind, position) {
                // The set leaves the installed / archived list.
                (ListKind::Installed | ListKind::Archived, Some(position)) => {
                    store.remove(position as u32);
                }
                // In the discovery lists the row stays and flips to "Added".
                (ListKind::Trending | ListKind::Search, Some(position)) => {
                    let updated = store
                        .item(position as u32)
                        .and_downcast::<glib::BoxedAnyObject>()
                        .map(|boxed| {
                            let mut info = boxed.borrow::<tdlib::types::StickerSetInfo>().clone();
                            info.is_installed = is_installed;
                            info.is_archived = is_archived;
                            glib::BoxedAnyObject::new(info)
                        });
                    if let Some(updated) = updated {
                        store.splice(position as u32, 1, &[updated]);
                    }
                }
                (_, None) => {}
            }

            if is_installed || kind == ListKind::Archived {
                load_installed(&manager);
            }
            if is_archived {
                // The set joins the archived list; refetch it from the start.
                manager.archived_done.set(false);
                manager.archived.remove_all();
            }
            toast(
                &manager,
                if is_installed {
                    gettext("Sticker set added")
                } else if is_archived {
                    gettext("Sticker set archived")
                } else {
                    gettext("Sticker set removed")
                },
            );
        }
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_reorders_the_ids() {
        let ids = [1, 2, 3, 4];
        assert_eq!(moved_order(&ids, 0, 1), Some(vec![2, 1, 3, 4]));
        assert_eq!(moved_order(&ids, 3, 2), Some(vec![1, 2, 4, 3]));
        assert_eq!(moved_order(&ids, 0, 3), Some(vec![2, 3, 4, 1]));
    }

    #[test]
    fn out_of_range_moves_are_rejected() {
        let ids = [1, 2, 3];
        assert_eq!(moved_order(&ids, 2, 3), None);
        assert_eq!(moved_order(&ids, 5, 0), None);
        assert_eq!(moved_order(&ids, 1, 1), None);
        assert_eq!(moved_order(&[], 0, 0), None);
    }

    #[test]
    fn archived_pages_continue_from_the_last_set() {
        assert_eq!(archived_offset(&[]), 0);
        assert_eq!(archived_offset(&[7, 9, 11]), 11);
    }
}

//! Gifts: the grid of received gifts, gift details and sending a gift.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::MessageSender;
use tdlib::enums::SentGift;

use super::Nav;
use super::currency;
use super::profile;
use super::report_error;
use super::sender_name;
use super::spinner;
use crate::i18n::gettext_f;
use crate::model;
use crate::model::gifts;
use crate::strings;
use crate::ui;
use crate::utils;

/// Gifts requested per page of the grid.
const PAGE_SIZE: i32 = 24;
/// Edge of a gift sticker in the grid.
const CELL_STICKER_SIZE: i32 = 84;

/// A sticker widget showing `sticker`.
fn sticker_widget(
    session: &model::ClientStateSession,
    sticker: &tdlib::types::Sticker,
    size: i32,
    looped: bool,
) -> ui::Sticker {
    let widget: ui::Sticker = glib::Object::new();
    widget.set_longer_side_size(size);
    widget.set_halign(gtk::Align::Center);
    widget.update_sticker(sticker.clone(), looped, session.clone());
    widget
}

/// One cell: sticker and a caption underneath.
fn gift_cell(
    session: &model::ClientStateSession,
    sticker: &tdlib::types::Sticker,
    caption: &str,
    badge: Option<&str>,
) -> gtk::Button {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .build();
    content.append(&sticker_widget(session, sticker, CELL_STICKER_SIZE, false));
    let label = gtk::Label::builder()
        .label(caption)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(12)
        .build();
    label.add_css_class("caption");
    content.append(&label);
    if let Some(badge) = badge {
        let badge = gtk::Label::new(Some(badge));
        badge.add_css_class("caption");
        badge.add_css_class("dim-label");
        content.append(&badge);
    }
    let button = gtk::Button::builder().child(&content).build();
    button.add_css_class("flat");
    button.add_css_class("gift-cell");
    button
}

fn gift_flow_box() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(6)
        .column_spacing(6)
        .row_spacing(6)
        .valign(gtk::Align::Start)
        .build()
}

// --- Received gifts ---

struct GiftGrid {
    session: model::ClientStateSession,
    owner: MessageSender,
    flow_box: gtk::FlowBox,
    more: gtk::Button,
    status: gtk::Label,
    /// Offset of the next page; `None` once everything is loaded.
    next_offset: RefCell<Option<String>>,
    loading: Cell<bool>,
}

/// A grid of the gifts received by `owner` (a user or a channel), for
/// embedding in a profile page. Nothing is requested until the widget is
/// mapped; further pages load on demand.
pub(crate) fn profile_gifts(
    session: &model::ClientStateSession,
    owner: MessageSender,
) -> gtk::Widget {
    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    let status = gtk::Label::builder()
        .wrap(true)
        .visible(false)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    status.add_css_class("dim-label");
    let more = gtk::Button::builder()
        .label(gettext("Show More"))
        .halign(gtk::Align::Center)
        .visible(false)
        .build();
    more.add_css_class("pill");

    let grid = Rc::new(GiftGrid {
        session: session.clone(),
        owner,
        flow_box: gift_flow_box(),
        more: more.clone(),
        status: status.clone(),
        next_offset: RefCell::new(Some(String::new())),
        loading: Cell::new(false),
    });
    container.append(&grid.flow_box);
    container.append(&status);
    container.append(&more);

    more.connect_clicked({
        let grid = Rc::downgrade(&grid);
        move |_| {
            if let Some(grid) = grid.upgrade() {
                grid.load_more();
            }
        }
    });
    // The first page is requested when the grid first shows up; the handler
    // also keeps the state alive for as long as the widget lives.
    container.connect_map(move |_| {
        if grid.flow_box.first_child().is_none() {
            grid.load_more();
        }
    });
    container.upcast()
}

/// Opens the gifts of `owner` in their own dialog.
pub(crate) fn show_profile_gifts(session: &ui::Session, owner: MessageSender) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 520, 680);
    let grid = profile_gifts(&model, owner);
    grid.set_margin_top(12);
    grid.set_margin_bottom(12);
    grid.set_margin_start(12);
    grid.set_margin_end(12);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&grid)
        .build();
    nav.push(&profile::page(&gettext("Gifts"), &scrolled).0);
    dialog.present(Some(session));
}

impl GiftGrid {
    fn is_own(&self) -> bool {
        matches!(&self.owner, MessageSender::User(data) if data.user_id == self.session.me_().id())
    }

    /// Drops the loaded gifts and starts over (after a gift was converted or
    /// its visibility changed).
    fn reload(self: &Rc<Self>) {
        if self.loading.get() {
            return;
        }
        self.flow_box.remove_all();
        self.status.set_visible(false);
        self.next_offset.replace(Some(String::new()));
        self.load_more();
    }

    fn load_more(self: &Rc<Self>) {
        let Some(offset) = self.next_offset.borrow().clone() else {
            return;
        };
        if self.loading.replace(true) {
            return;
        }
        self.more.set_sensitive(false);
        let first_page = offset.is_empty();
        let client_id = self.session.client_().id();
        let owner = self.owner.clone();
        let grid = self.clone();
        utils::spawn(async move {
            let result = tdlib::functions::get_received_gifts(
                owner, 0, false, false, false, false, false, false, false, false, false, offset,
                PAGE_SIZE, client_id,
            )
            .await;
            grid.loading.set(false);
            grid.more.set_sensitive(true);
            match result {
                Ok(tdlib::enums::ReceivedGifts::ReceivedGifts(data)) => {
                    if first_page && data.gifts.is_empty() {
                        grid.status.set_label(&gettext("No gifts yet"));
                        grid.status.set_visible(true);
                    }
                    for gift in data.gifts {
                        grid.append(gift);
                    }
                    let next = (!data.next_offset.is_empty()).then_some(data.next_offset);
                    grid.more.set_visible(next.is_some());
                    grid.next_offset.replace(next);
                }
                Err(e) => {
                    log::warn!("getReceivedGifts failed: {e:?}");
                    grid.status.set_label(&e.message);
                    grid.status.set_visible(true);
                    // Nothing more to ask for after a refusal.
                    grid.next_offset.replace(None);
                    grid.more.set_visible(false);
                }
            }
        });
    }

    fn append(self: &Rc<Self>, gift: tdlib::types::ReceivedGift) {
        let caption = match &gift.gift {
            SentGift::Regular(data) => strings::stars_text(data.gift.star_count),
            SentGift::Upgraded(data) => {
                gifts::upgraded_gift_title(&data.gift.title, data.gift.number)
            }
        };
        let badge = (!gift.is_saved && self.is_own()).then(|| gettext("Hidden"));
        let cell = gift_cell(
            &self.session,
            gifts::gift_sticker(&gift.gift),
            &caption,
            badge.as_deref(),
        );
        let grid = Rc::downgrade(self);
        cell.connect_clicked(move |cell| {
            if let Some(strong) = grid.upgrade() {
                let grid = grid.clone();
                let on_changed: Rc<dyn Fn()> = Rc::new(move || {
                    if let Some(grid) = grid.upgrade() {
                        grid.reload();
                    }
                });
                show_gift_details(cell, &strong.session, &gift, strong.is_own(), on_changed);
            }
        });
        self.flow_box.insert(&cell, -1);
    }
}

// --- Gift details ---

/// Shows the details of a received gift over `parent`. `is_own` enables the
/// owner's actions (convert to Stars, show or hide on the profile);
/// `on_changed` runs after one of them succeeded.
fn show_gift_details(
    parent: &impl IsA<gtk::Widget>,
    session: &model::ClientStateSession,
    gift: &tdlib::types::ReceivedGift,
    is_own: bool,
    on_changed: Rc<dyn Fn()>,
) {
    let prefs = adw::PreferencesPage::new();
    let toasts = adw::ToastOverlay::new();
    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());
    toolbar_view.set_content(Some(&prefs));
    toasts.set_child(Some(&toolbar_view));
    let dialog = adw::Dialog::builder()
        .title(gifts::gift_title(&gift.gift))
        .child(&toasts)
        .content_width(420)
        .content_height(640)
        .build();

    // The gift itself.
    let hero = adw::PreferencesGroup::new();
    let hero_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .build();
    hero_box.append(&sticker_widget(
        session,
        gifts::gift_sticker(&gift.gift),
        128,
        true,
    ));
    let title = gtk::Label::builder()
        .label(gifts::gift_title(&gift.gift))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    title.add_css_class("title-2");
    hero_box.append(&title);
    if !gift.text.text.is_empty() {
        let text = gtk::Label::builder()
            .label(utils::parse_formatted_text(gift.text.clone()))
            .use_markup(true)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        hero_box.append(&text);
    }
    hero.add(&hero_box);
    prefs.add(&hero);

    // Who and when.
    let info = adw::PreferencesGroup::new();
    let from = match &gift.sender_id {
        Some(sender) => {
            let name = sender_name(session, sender);
            if name.is_empty() {
                gettext("Unknown")
            } else {
                name
            }
        }
        None => gettext("Hidden"),
    };
    info.add(&profile::property_row(&gettext("From"), &from));
    info.add(&profile::property_row(
        &gettext("Date"),
        &strings::format_date_time(gift.date),
    ));
    if gift.is_private {
        info.add(&profile::property_row(
            &gettext("Visibility"),
            &gettext("Only you can see the sender and the text"),
        ));
    }
    if gift.was_refunded {
        info.add(&profile::property_row(
            &gettext("Status"),
            &gettext("Refunded"),
        ));
    }
    prefs.add(&info);

    // What kind of gift.
    match &gift.gift {
        SentGift::Regular(data) => {
            let group = adw::PreferencesGroup::builder()
                .title(gettext("Gift"))
                .build();
            group.add(&profile::property_row(
                &gettext("Value"),
                &strings::stars_text(data.gift.star_count),
            ));
            if let Some(limits) = &data.gift.overall_limits {
                group.add(&profile::property_row(
                    &gettext("Availability"),
                    &gettext_f(
                        "{remaining} of {total} left",
                        &[
                            ("remaining", &limits.remaining_count.to_string()),
                            ("total", &limits.total_count.to_string()),
                        ],
                    ),
                ));
            }
            if gift.can_be_upgraded {
                let cost = if gift.prepaid_upgrade_star_count > 0 {
                    gettext("The upgrade is already paid for")
                } else {
                    gettext_f(
                        "Can be upgraded to a collectible for {price}",
                        &[("price", &strings::stars_text(data.gift.upgrade_star_count))],
                    )
                };
                group.add(&profile::property_row(&gettext("Upgrade"), &cost));
            }
            prefs.add(&group);
        }
        SentGift::Upgraded(data) => {
            let upgraded = &data.gift;
            let group = adw::PreferencesGroup::builder()
                .title(gettext("Collectible"))
                .build();
            group.add(&profile::property_row(
                &gettext("Model"),
                &gifts::attribute_text(&upgraded.model.name, &upgraded.model.rarity),
            ));
            group.add(&profile::property_row(
                &gettext("Symbol"),
                &gifts::attribute_text(&upgraded.symbol.name, &upgraded.symbol.rarity),
            ));
            let backdrop = profile::property_row(
                &gettext("Backdrop"),
                &gifts::attribute_text(&upgraded.backdrop.name, &upgraded.backdrop.rarity),
            );
            backdrop.add_suffix(&color_swatch(
                upgraded.backdrop.colors.center_color,
                upgraded.backdrop.colors.edge_color,
            ));
            group.add(&backdrop);
            if upgraded.number > 0 {
                group.add(&profile::property_row(
                    &gettext("Number"),
                    &format!("#{}", upgraded.number),
                ));
            }
            group.add(&profile::property_row(
                &gettext("Quantity"),
                &gifts::issued_text(upgraded.total_upgraded_count, upgraded.max_upgraded_count),
            ));
            if upgraded.value_amount > 0 && !upgraded.value_currency.is_empty() {
                group.add(&profile::property_row(
                    &gettext("Value"),
                    &currency::format_amount(upgraded.value_amount, &upgraded.value_currency),
                ));
            } else if upgraded.value_usd_amount > 0 {
                group.add(&profile::property_row(
                    &gettext("Value"),
                    &currency::format_amount(upgraded.value_usd_amount, "USD"),
                ));
            }
            if !upgraded.owner_name.is_empty() {
                group.add(&profile::property_row(
                    &gettext("Owner"),
                    &upgraded.owner_name,
                ));
            }
            prefs.add(&group);
        }
    }

    // The owner's actions.
    if is_own && !gift.received_gift_id.is_empty() {
        let actions = adw::PreferencesGroup::new();
        let client_id = session.client_().id();

        let toggle = profile::button_row(
            &if gift.is_saved {
                gettext("Hide from My Profile")
            } else {
                gettext("Show on My Profile")
            },
            false,
        );
        toggle.connect_activated({
            let id = gift.received_gift_id.clone();
            let is_saved = gift.is_saved;
            let dialog = dialog.downgrade();
            let toasts = toasts.downgrade();
            let on_changed = on_changed.clone();
            move |row| {
                row.set_sensitive(false);
                let id = id.clone();
                utils::spawn(clone!(
                    #[weak]
                    row,
                    #[strong]
                    dialog,
                    #[strong]
                    toasts,
                    #[strong]
                    on_changed,
                    async move {
                        let result =
                            tdlib::functions::toggle_gift_is_saved(id, !is_saved, client_id).await;
                        row.set_sensitive(true);
                        match result {
                            Ok(()) => {
                                if let Some(dialog) = dialog.upgrade() {
                                    dialog.close();
                                }
                                on_changed();
                            }
                            Err(e) => show_error(&toasts, &e),
                        }
                    }
                ));
            }
        });
        actions.add(&toggle);

        if gift.sell_star_count > 0 {
            let price = strings::stars_text(gift.sell_star_count);
            let sell =
                profile::button_row(&gettext_f("Convert to {price}", &[("price", &price)]), true);
            sell.connect_activated({
                let id = gift.received_gift_id.clone();
                let dialog = dialog.downgrade();
                let toasts = toasts.downgrade();
                let on_changed = on_changed.clone();
                move |row| {
                    let id = id.clone();
                    let price = price.clone();
                    utils::spawn(clone!(
                        #[weak]
                        row,
                        #[strong]
                        dialog,
                        #[strong]
                        toasts,
                        #[strong]
                        on_changed,
                        async move {
                            let confirmation = ui::destructive_confirmation_dialog(
                                &gettext("Convert the Gift?"),
                                &gettext_f(
                                    "The gift will be removed and {price} added to your balance. This cannot be undone.",
                                    &[("price", &price)],
                                ),
                                ("cancel", &gettext("_Cancel")),
                                ("confirm", &gettext("C_onvert")),
                            );
                            if confirmation.choose_future(Some(&row)).await != "confirm" {
                                return;
                            }
                            row.set_sensitive(false);
                            let result = tdlib::functions::sell_gift(id, client_id).await;
                            row.set_sensitive(true);
                            match result {
                                Ok(()) => {
                                    if let Some(dialog) = dialog.upgrade() {
                                        dialog.close();
                                    }
                                    on_changed();
                                }
                                Err(e) => show_error(&toasts, &e),
                            }
                        }
                    ));
                }
            });
            actions.add(&sell);
        }
        prefs.add(&actions);
    }

    dialog.present(Some(parent));
}

fn show_error(toasts: &glib::WeakRef<adw::ToastOverlay>, error: &tdlib::types::Error) {
    log::warn!("Gift request failed: {error:?}");
    if let Some(toasts) = toasts.upgrade() {
        toasts.add_toast(adw::Toast::builder().title(&error.message).use_markup(false).build());
    }
}

/// Splits a `0xRRGGBB` colour into cairo components.
fn rgb(color: i32) -> (f64, f64, f64) {
    let channel = |shift: i32| ((color >> shift) & 0xff) as f64 / 255.0;
    (channel(16), channel(8), channel(0))
}

/// A small round swatch with the radial gradient of a backdrop.
fn color_swatch(center_color: i32, edge_color: i32) -> gtk::Widget {
    let swatch = gtk::DrawingArea::builder()
        .content_width(28)
        .content_height(28)
        .valign(gtk::Align::Center)
        .build();
    swatch.set_tooltip_text(Some(&format!(
        "{} / {}",
        gifts::css_color(center_color),
        gifts::css_color(edge_color)
    )));
    swatch.set_draw_func(move |_, context, width, height| {
        let (cx, cy) = (width as f64 / 2.0, height as f64 / 2.0);
        let radius = cx.min(cy);
        let gradient = gtk::cairo::RadialGradient::new(cx, cy, 0.0, cx, cy, radius);
        let (r, g, b) = rgb(center_color);
        gradient.add_color_stop_rgb(0.0, r, g, b);
        let (r, g, b) = rgb(edge_color);
        gradient.add_color_stop_rgb(1.0, r, g, b);
        context.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        if context.set_source(&gradient).is_ok() {
            let _ = context.fill();
        }
    });
    swatch.upcast()
}

// --- Sending a gift ---

/// Opens the "send a gift" flow for a user: pick a gift, add a text, pay with
/// Stars.
pub(crate) fn send_gift(session: &ui::Session, user_id: i64) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 520, 700);
    nav.push(&gift_picker_page(&nav, user_id));
    dialog.present(Some(session));
}

fn gift_picker_page(nav: &Nav, user_id: i64) -> adw::NavigationPage {
    let recipient = nav
        .session()
        .try_user(user_id)
        .map(|user| strings::user_display_name(&user, false))
        .unwrap_or_default();
    let title = if recipient.is_empty() {
        gettext("Send a Gift")
    } else {
        gettext_f("Gift for {name}", &[("name", &recipient)])
    };

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let hint = gtk::Label::builder()
        .label(gettext(
            "Gifts are paid with Telegram Stars. The receiver can keep a gift on the profile or convert it to Stars.",
        ))
        .wrap(true)
        .xalign(0.0)
        .build();
    hint.add_css_class("dim-label");
    content.append(&hint);
    let loading = spinner();
    content.append(&loading);
    let flow_box = gift_flow_box();
    content.append(&flow_box);
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&content)
        .build();
    let (page, _header) = profile::page(&title, &scrolled);

    let client_id = nav.client_id();
    let nav = nav.clone();
    nav.clone().run(async move {
        let result = tdlib::functions::get_available_gifts(client_id).await;
        content.remove(&loading);
        let tdlib::enums::AvailableGifts::AvailableGifts(data) = result?;
        if data.gifts.is_empty() {
            hint.set_label(&gettext("No gifts are available right now."));
        }
        for available in data.gifts {
            let gift = available.gift;
            let sold_out = gift
                .overall_limits
                .as_ref()
                .is_some_and(|limits| limits.remaining_count <= 0);
            let badge = if sold_out {
                Some(gettext("Sold out"))
            } else if gift.overall_limits.is_some() {
                Some(gettext("Limited"))
            } else {
                None
            };
            let cell = gift_cell(
                nav.session(),
                &gift.sticker,
                &strings::stars_text(gift.star_count),
                badge.as_deref(),
            );
            cell.set_sensitive(!sold_out);
            let nav = nav.clone();
            cell.connect_clicked(move |_| nav.push(&gift_message_page(&nav, user_id, &gift)));
            flow_box.insert(&cell, -1);
        }
        Ok(())
    });
    page
}

/// What a gift costs with or without the prepaid upgrade.
pub(crate) fn gift_cost(star_count: i64, upgrade_star_count: i64, pay_for_upgrade: bool) -> i64 {
    if pay_for_upgrade {
        star_count + upgrade_star_count.max(0)
    } else {
        star_count
    }
}

fn gift_message_page(nav: &Nav, user_id: i64, gift: &tdlib::types::Gift) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Send a Gift"));

    let hero = adw::PreferencesGroup::new();
    hero.add(&sticker_widget(nav.session(), &gift.sticker, 128, true));
    prefs.add(&hero);

    let message_group = profile::group(&prefs, &gettext("Message"));
    let text = adw::EntryRow::builder()
        .title(gettext("Text (optional)"))
        .max_length(255)
        .build();
    message_group.add(&text);
    let private = adw::SwitchRow::builder()
        .title(gettext("Hide My Name"))
        .subtitle(gettext(
            "Only the receiver sees who sent the gift and the text",
        ))
        .build();
    message_group.add(&private);
    let upgrade = adw::SwitchRow::builder()
        .title(gettext("Pay for the Upgrade"))
        .subtitle(gettext_f(
            "Adds {price}, so the receiver can upgrade the gift for free",
            &[("price", &strings::stars_text(gift.upgrade_star_count))],
        ))
        .visible(gift.upgrade_star_count > 0)
        .build();
    message_group.add(&upgrade);

    let cost_group = profile::group(&prefs, &gettext("Payment"));
    let cost_label = gtk::Label::new(None);
    cost_label.add_css_class("numeric");
    let cost_row = adw::ActionRow::builder().title(gettext("Price")).build();
    cost_row.add_suffix(&cost_label);
    cost_group.add(&cost_row);
    cost_group.add(&profile::property_row(
        &gettext("Your Balance"),
        &strings::stars_text(nav.session().star_balance()),
    ));

    let star_count = gift.star_count;
    let upgrade_star_count = gift.upgrade_star_count;
    let update_cost = {
        let cost_label = cost_label.downgrade();
        let upgrade = upgrade.downgrade();
        move || {
            if let (Some(label), Some(upgrade)) = (cost_label.upgrade(), upgrade.upgrade()) {
                label.set_label(&strings::stars_text(gift_cost(
                    star_count,
                    upgrade_star_count,
                    upgrade.is_active(),
                )));
            }
        }
    };
    update_cost();
    upgrade.connect_active_notify(move |_| update_cost());

    let send = profile::header_action_button(&gettext("Send"));
    header.pack_end(&send);
    let gift_id = gift.id;
    let nav = nav.clone();
    send.connect_clicked(move |send| {
        let cost = gift_cost(star_count, upgrade_star_count, upgrade.is_active());
        if nav.session().star_balance() < cost {
            nav.toast(&gettext("Not enough Stars on your balance"));
            return;
        }
        send.set_sensitive(false);
        let message = tdlib::types::FormattedText {
            text: text.text().trim().to_owned(),
            entities: Vec::new(),
        };
        let is_private = private.is_active();
        let pay_for_upgrade = upgrade.is_active();
        let client_id = nav.client_id();
        let nav = nav.clone();
        utils::spawn(clone!(
            #[weak]
            send,
            async move {
                let result = tdlib::functions::send_gift(
                    gift_id,
                    MessageSender::User(tdlib::types::MessageSenderUser { user_id }),
                    message,
                    is_private,
                    pay_for_upgrade,
                    client_id,
                )
                .await;
                send.set_sensitive(true);
                match result {
                    Ok(()) => {
                        let session = nav.ui_session();
                        nav.close();
                        if let Some(session) = session {
                            utils::show_toast(&session, gettext("The gift was sent"));
                        }
                    }
                    Err(e) if e.message.contains("STARGIFT_USAGE_LIMITED") => {
                        nav.toast(&gettext("This gift is sold out"))
                    }
                    Err(e) if e.message.contains("BALANCE_TOO_LOW") => {
                        nav.toast(&gettext("Not enough Stars on your balance"))
                    }
                    Err(e) => report_error(&nav, &e),
                }
            }
        ));
    });

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_upgrade_adds_to_the_price() {
        assert_eq!(gift_cost(100, 25, false), 100);
        assert_eq!(gift_cost(100, 25, true), 125);
        // A gift without an upgrade.
        assert_eq!(gift_cost(100, 0, true), 100);
        assert_eq!(gift_cost(100, -1, true), 100);
    }
}

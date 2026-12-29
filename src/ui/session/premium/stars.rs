//! Telegram Stars: balance, subscriptions and the transaction history.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::Nav;
use super::currency;
use super::date_text;
use super::profile;
use super::report_error;
use super::spinner;
use super::store_notice;
use crate::i18n::gettext_f;
use crate::model::stars;
use crate::strings;
use crate::ui;

/// Transactions requested per page.
const PAGE_SIZE: i32 = 30;

/// Opens the Stars page.
pub(crate) fn show_stars(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 480, 760);
    nav.push(&stars_page(&nav));
    dialog.present(Some(session));
}

pub(super) fn stars_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Telegram Stars"));
    let client_id = nav.client_id();

    // Balance.
    let balance_group = adw::PreferencesGroup::new();
    let balance_label = gtk::Label::new(None);
    balance_label.add_css_class("title-1");
    balance_label.add_css_class("numeric");
    let balance_row = adw::ActionRow::builder()
        .title(gettext("Balance"))
        .subtitle(gettext(
            "Stars pay for digital goods, gifts and paid content",
        ))
        .build();
    balance_row.add_prefix(&gtk::Image::from_icon_name("starred-symbolic"));
    balance_row.add_suffix(&balance_label);
    balance_group.add(&balance_row);
    let update_balance = {
        let label = balance_label.downgrade();
        let session = nav.session().downgrade();
        move || {
            if let (Some(label), Some(session)) = (label.upgrade(), session.upgrade()) {
                label.set_label(&stars::star_amount_text(&session.star_amount()));
            }
        }
    };
    update_balance();
    profile::watch_property(&balance_row, nav.session(), "star-balance", update_balance);

    let buy = profile::link_row(
        &gettext("Buy Stars"),
        &gettext("See the offers and where they are sold"),
        None,
    );
    buy.connect_activated({
        let nav = nav.clone();
        move |_| show_buy_options(&nav)
    });
    balance_group.add(&buy);
    prefs.add(&balance_group);

    // Subscriptions.
    let subscriptions = profile::group(&prefs, &gettext("Subscriptions"));
    subscriptions.set_visible(false);
    nav.run({
        let nav = nav.clone();
        let subscriptions = subscriptions.downgrade();
        async move {
            let tdlib::enums::StarSubscriptions::StarSubscriptions(data) =
                tdlib::functions::get_star_subscriptions(false, String::new(), client_id).await?;
            let Some(subscriptions) = subscriptions.upgrade() else {
                return Ok(());
            };
            subscriptions.set_visible(!data.subscriptions.is_empty());
            if data.required_star_count > 0 {
                subscriptions.set_description(Some(&gettext_f(
                    "{stars} more are needed to renew the expiring subscriptions.",
                    &[("stars", &strings::stars_text(data.required_star_count))],
                )));
            }
            for subscription in &data.subscriptions {
                subscriptions.add(&subscription_row(&nav, subscription));
            }
            Ok(())
        }
    });

    // Transactions.
    let transactions = profile::group(&prefs, &gettext("Transactions"));
    let history = Rc::new(History {
        nav: nav.clone(),
        group: transactions,
        more: profile::button_row(&gettext("Show More"), false),
        loading: spinner(),
        next_offset: RefCell::new(Some(String::new())),
    });
    history.group.add(&history.loading);
    history.more.set_visible(false);
    let more_group = adw::PreferencesGroup::new();
    more_group.add(&history.more);
    prefs.add(&more_group);
    history.more.connect_activated({
        let history = Rc::downgrade(&history);
        move |_| {
            if let Some(history) = history.upgrade() {
                history.load_more();
            }
        }
    });
    history.load_more();
    // The page owns the history state.
    page.connect_destroy(move |_| {
        let _ = &history;
    });

    page
}

/// The paginated transaction list.
struct History {
    nav: Nav,
    group: adw::PreferencesGroup,
    more: adw::ButtonRow,
    loading: adw::Spinner,
    /// Offset of the next page; `None` once everything is loaded.
    next_offset: RefCell<Option<String>>,
}

impl History {
    fn load_more(self: &Rc<Self>) {
        let Some(offset) = self.next_offset.borrow().clone() else {
            return;
        };
        self.more.set_sensitive(false);
        let first_page = offset.is_empty();
        let client_id = self.nav.client_id();
        let owner = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
            user_id: self.nav.session().me_().id(),
        });
        let history = self.clone();
        glib::spawn_future_local(async move {
            let result = tdlib::functions::get_star_transactions(
                owner,
                String::new(),
                None,
                offset,
                PAGE_SIZE,
                client_id,
            )
            .await;
            if first_page {
                history.group.remove(&history.loading);
            }
            history.more.set_sensitive(true);
            match result {
                Ok(tdlib::enums::StarTransactions::StarTransactions(data)) => {
                    if first_page && data.transactions.is_empty() {
                        history.group.add(&profile::property_row(
                            &gettext("No Transactions"),
                            &gettext("Purchases and top-ups will appear here."),
                        ));
                    }
                    for transaction in &data.transactions {
                        history.group.add(&transaction_row(transaction));
                    }
                    let next = (!data.next_offset.is_empty()).then_some(data.next_offset);
                    history.more.set_visible(next.is_some());
                    history.next_offset.replace(next);
                }
                Err(e) => report_error(&history.nav, &e),
            }
        });
    }
}

fn transaction_row(transaction: &tdlib::types::StarTransaction) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(stars::transaction_display_title(transaction))
        .subtitle(strings::format_date_time(transaction.date))
        .use_markup(false)
        .build();
    let amount = gtk::Label::new(Some(&stars::signed_star_amount_text(
        &transaction.star_amount,
    )));
    amount.add_css_class("numeric");
    amount.add_css_class(if stars::star_amount_nanos(&transaction.star_amount) >= 0 {
        "success"
    } else {
        "error"
    });
    row.add_suffix(&amount);
    if !transaction.id.is_empty() {
        row.set_tooltip_text(Some(&transaction.id));
    }
    row
}

fn subscription_row(nav: &Nav, subscription: &tdlib::types::StarSubscription) -> adw::ActionRow {
    use tdlib::enums::StarSubscriptionType;

    let title = match &subscription.r#type {
        StarSubscriptionType::Bot(data) if !data.title.is_empty() => data.title.clone(),
        StarSubscriptionType::Bot(_) | StarSubscriptionType::Channel(_) => nav
            .session()
            .try_chat(subscription.chat_id)
            .map(|chat| chat.title())
            .unwrap_or_else(|| gettext("Subscription")),
    };
    let date = date_text(subscription.expiration_date);
    let state = if subscription.is_canceled {
        gettext_f("Cancelled, ends on {date}", &[("date", &date)])
    } else if subscription.is_expiring {
        gettext_f("Expires on {date}", &[("date", &date)])
    } else {
        gettext_f("Renews on {date}", &[("date", &date)])
    };
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&title))
        .subtitle(state)
        .build();
    let price = gtk::Label::new(Some(&gettext_f(
        "{price} per {period}",
        &[
            (
                "price",
                &strings::stars_text(subscription.pricing.star_count),
            ),
            (
                "period",
                &stars::subscription_period_text(subscription.pricing.period),
            ),
        ],
    )));
    price.add_css_class("numeric");
    price.add_css_class("dim-label");
    row.add_suffix(&price);
    row
}

/// Lists the Star packs Telegram sells and explains where to buy them.
fn show_buy_options(nav: &Nav) {
    let client_id = nav.client_id();
    let nav = nav.clone();
    nav.clone().run(async move {
        let options = match tdlib::functions::get_star_payment_options(client_id).await {
            Ok(tdlib::enums::StarPaymentOptions::StarPaymentOptions(data)) => data.options,
            Err(e) => {
                log::debug!("getStarPaymentOptions failed: {e:?}");
                Vec::new()
            }
        };
        let Some(widget) = nav.widget() else {
            return Ok(());
        };
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Buy Stars"))
            .body(store_notice())
            .build();
        if !options.is_empty() {
            let list = gtk::ListBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .build();
            list.add_css_class("boxed-list");
            for option in options.iter().filter(|option| !option.is_additional) {
                let row = adw::ActionRow::builder()
                    .title(strings::stars_text(option.star_count))
                    .build();
                let price = gtk::Label::new(Some(&currency::format_amount(
                    option.amount,
                    &option.currency,
                )));
                price.add_css_class("numeric");
                row.add_suffix(&price);
                list.append(&row);
            }
            dialog.set_extra_child(Some(&list));
        }
        dialog.add_responses(&[("close", &gettext("_Close"))]);
        dialog.present(Some(&widget));
        Ok(())
    });
}

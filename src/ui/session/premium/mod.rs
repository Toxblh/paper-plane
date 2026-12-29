//! Telegram Premium, Stars, gifts, emoji status and boosts.
//!
//! Entry points (all present a dialog over the session's window):
//! - [`show_premium`]: features, limits and payment options;
//! - [`show_stars`]: balance, transactions and subscriptions;
//! - [`profile_gifts`]: a grid of received gifts to embed in a profile;
//! - [`show_profile_gifts`]: the same grid in its own dialog;
//! - [`send_gift`]: pick a gift, add a text, pay with Stars;
//! - [`pick_emoji_status`]: the emoji status picker;
//! - [`show_chat_boosts`]: boost status of a chat and boosting it;
//! - [`show_giveaway_info`]: the user's standing in a giveaway.
//!
//! Purchases of Premium and Stars with money go through the App Store and
//! Google Play (the schema offers `storeTransactionAppStore` and
//! `storeTransactionGooglePlay` only), which this platform does not have. The
//! pages show the offers and say so; an offer that comes with a payment link
//! is opened through the session's link handler.
//!
//! Reference: Android `PremiumPreviewFragment`, `ui/Stars`, `ui/Gifts`,
//! `SelectAnimatedEmojiDialog`; iOS `TelegramUI/Components/{Stars,Gifts}`.

mod boosts;
mod emoji_status;
mod gifts;
mod stars;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

pub(crate) use self::boosts::chat_boosts_page;
pub(crate) use self::boosts::show_chat_boosts;
pub(crate) use self::boosts::show_giveaway_info;
pub(crate) use self::emoji_status::pick_emoji_status;
// The grid for profile pages (`profile/extras.rs`).
pub(crate) use self::gifts::profile_gifts;
pub(crate) use self::gifts::send_gift;
pub(crate) use self::gifts::show_profile_gifts;
pub(crate) use self::stars::show_stars;
use super::payments::currency;
use super::profile;
use super::profile::Nav;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::premium_state;
use crate::ui;
use crate::utils;

/// The notice shown where a purchase would need an app store.
pub(crate) fn store_notice() -> String {
    gettext(
        "Telegram sells this through the App Store and Google Play only. Neither store is available on this platform, so the purchase has to be made in an official mobile app or through @PremiumBot; it then applies to this account everywhere.",
    )
}

/// Shows `error` as a toast, or — when it says that the feature needs a
/// subscription — as a dialog that explains so.
pub(crate) fn report_error(nav: &Nav, error: &tdlib::types::Error) {
    if premium_state::is_premium_required(error) {
        premium_required(nav, &gettext("This feature requires Telegram Premium."));
    } else {
        nav.error(error);
    }
}

/// Tells the user that a subscription is needed.
pub(crate) fn premium_required(nav: &Nav, body: &str) {
    let Some(widget) = nav.widget() else {
        return;
    };
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Telegram Premium Required"))
        .body(body)
        .build();
    dialog.add_responses(&[("close", &gettext("_Close"))]);
    dialog.present(Some(&widget));
}

/// A centered spinner to show while a page loads.
pub(crate) fn spinner() -> adw::Spinner {
    adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .margin_top(24)
        .margin_bottom(24)
        .build()
}

/// Resolves an internal link to its URL and opens it through the session's
/// link handler, closing the dialog first so the result is visible.
pub(crate) fn open_internal_link(nav: &Nav, link: tdlib::enums::InternalLinkType) {
    let client_id = nav.client_id();
    let nav = nav.clone();
    nav.clone().run(async move {
        let tdlib::enums::HttpUrl::HttpUrl(url) =
            tdlib::functions::get_internal_link(link, true, client_id).await?;
        let session = nav.ui_session();
        nav.close();
        if let Some(session) = session {
            session.open_link(&url.url);
        }
        Ok(())
    });
}

/// Opens the gifts received by the user or channel behind `chat_id`.
pub(crate) fn show_chat_gifts(session: &ui::Session, chat_id: i64) {
    let Some(model) = session.model() else {
        return;
    };
    // A private chat has the identifier of its user.
    let owner = match model.try_chat(chat_id).map(|chat| chat.chat_type()) {
        Some(model::ChatType::Private(user)) => {
            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: user.id(),
            })
        }
        Some(_) => tdlib::enums::MessageSender::Chat(tdlib::types::MessageSenderChat { chat_id }),
        None if chat_id > 0 => {
            tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser { user_id: chat_id })
        }
        None => tdlib::enums::MessageSender::Chat(tdlib::types::MessageSenderChat { chat_id }),
    };
    show_profile_gifts(session, owner);
}

/// "12 months" / "1 month".
fn month_count_text(month_count: i32) -> String {
    ngettext_f(
        "{count} month",
        "{count} months",
        month_count.max(0) as u32,
        &[("count", &month_count.to_string())],
    )
}

/// Opens the Premium page.
pub(crate) fn show_premium(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 480, 760);
    nav.push(&premium_page(&nav));
    dialog.present(Some(session));
}

fn premium_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Telegram Premium"));

    // Status.
    let status_group = adw::PreferencesGroup::new();
    let me = nav.session().me_();
    let status_row = adw::ActionRow::builder()
        .title(if me.is_premium() {
            gettext("You have Telegram Premium")
        } else {
            gettext("Telegram Premium")
        })
        .subtitle_lines(0)
        .build();
    status_row.add_prefix(&gtk::Image::from_icon_name("starred-symbolic"));
    status_group.add(&status_row);
    prefs.add(&status_group);

    // Offers.
    let offers = profile::group(&prefs, &gettext("Subscription"));
    offers.set_description(Some(&store_notice()));
    let offers_placeholder = spinner();
    offers.add(&offers_placeholder);

    // Related pages.
    let related = profile::group(&prefs, &gettext("More"));
    let stars_row = profile::link_row(
        &gettext("Telegram Stars"),
        &gettext("Balance, transactions and subscriptions"),
        Some("starred-symbolic"),
    );
    stars_row.connect_activated({
        let nav = nav.clone();
        move |_| nav.push(&stars::stars_page(&nav))
    });
    related.add(&stars_row);
    let status_picker_row = profile::link_row(
        &gettext("Emoji Status"),
        &gettext("Show an emoji next to your name"),
        Some("face-smile-symbolic"),
    );
    status_picker_row.connect_activated({
        let nav = nav.clone();
        move |_| nav.push(&emoji_status::emoji_status_page(&nav))
    });
    related.add(&status_picker_row);
    let business_row = profile::link_row(
        &gettext("Telegram Business"),
        &gettext("Opening hours, quick replies, greeting and away messages"),
        Some("user-home-symbolic"),
    );
    business_row.connect_activated({
        let nav = nav.clone();
        move |_| nav.push(&super::business::business_page(&nav))
    });
    related.add(&business_row);

    // Features and limits, filled in below.
    let features = profile::group(&prefs, &gettext("What Premium Includes"));
    let features_placeholder = spinner();
    features.add(&features_placeholder);
    let limits = profile::group(&prefs, &gettext("Limits"));
    limits.set_description(Some(&gettext("Without Premium → with Premium")));
    limits.set_visible(false);

    // Subscription state and offers.
    let client_id = nav.client_id();
    nav.run({
        let nav = nav.clone();
        let offers = offers.downgrade();
        let status_row = status_row.downgrade();
        async move {
            let result = tdlib::functions::get_premium_state(client_id).await;
            let Some(offers) = offers.upgrade() else {
                return Ok(());
            };
            offers.remove(&offers_placeholder);
            let tdlib::enums::PremiumState::PremiumState(state) = result?;
            if let Some(status_row) = status_row.upgrade() {
                status_row.set_subtitle(&utils::parse_formatted_text(state.state));
            }
            for option in &state.payment_options {
                offers.add(&payment_option_row(&nav, option));
            }
            if state.payment_options.is_empty() {
                offers.add(&profile::property_row(
                    &gettext("Offers"),
                    &gettext("No subscription offers are available for this account."),
                ));
            }
            Ok(())
        }
    });

    // Features and limits.
    nav.run({
        let features = features.downgrade();
        let limits = limits.downgrade();
        let nav = nav.clone();
        async move {
            let result = tdlib::functions::get_premium_features(
                Some(tdlib::enums::PremiumSource::Settings),
                client_id,
            )
            .await;
            let (Some(features), Some(limits)) = (features.upgrade(), limits.upgrade()) else {
                return Ok(());
            };
            features.remove(&features_placeholder);
            let tdlib::enums::PremiumFeatures::PremiumFeatures(data) = result?;
            for feature in &data.features {
                let (title, description) = premium_state::premium_feature_text(feature);
                let row = adw::ActionRow::builder()
                    .title(title)
                    .subtitle(description)
                    .subtitle_lines(0)
                    .build();
                features.add(&row);
            }
            if let Some(link) = data.payment_link {
                let row = profile::link_row(
                    &gettext("Subscribe"),
                    &gettext("Opens the payment page Telegram offers"),
                    None,
                );
                let nav = nav.clone();
                row.connect_activated(move |_| open_internal_link(&nav, link.clone()));
                features.add(&row);
            }

            // The limits TDLib listed, then the standard ones it left out.
            let mut all_limits = data.limits;
            for limit_type in premium_state::standard_limit_types() {
                if all_limits.iter().any(|limit| limit.r#type == limit_type) {
                    continue;
                }
                if let Ok(tdlib::enums::PremiumLimit::PremiumLimit(limit)) =
                    tdlib::functions::get_premium_limit(limit_type, client_id).await
                {
                    all_limits.push(limit);
                }
            }
            let table = premium_state::limit_table(&all_limits);
            limits.set_visible(!table.is_empty());
            for line in table {
                let row = adw::ActionRow::builder()
                    .title(line.title)
                    .subtitle(premium_state::limit_multiplier_text(
                        line.default_value,
                        line.premium_value,
                    ))
                    .build();
                let values = gtk::Label::new(Some(&format!(
                    "{} → {}",
                    line.default_value, line.premium_value
                )));
                values.add_css_class("numeric");
                row.add_suffix(&values);
                limits.add(&row);
            }
            Ok(())
        }
    });

    page
}

/// One subscription offer.
fn payment_option_row(
    nav: &Nav,
    option: &tdlib::types::PremiumStatePaymentOption,
) -> adw::ActionRow {
    let payment = &option.payment_option;
    let mut details = Vec::new();
    if payment.discount_percentage > 0 {
        details.push(gettext_f(
            "{percent}% off",
            &[("percent", &payment.discount_percentage.to_string())],
        ));
    }
    if option.is_current {
        details.push(gettext("Your current plan"));
    } else if option.is_upgrade {
        details.push(gettext("Upgrade"));
    }
    if payment.payment_link.is_none() {
        details.push(gettext("Store purchase only"));
    }
    let row = adw::ActionRow::builder()
        .title(month_count_text(payment.month_count))
        .subtitle(details.join(" · "))
        .build();
    let price = gtk::Label::new(Some(&currency::format_amount(
        payment.amount,
        &payment.currency,
    )));
    price.add_css_class("numeric");
    row.add_suffix(&price);
    if let Some(link) = payment.payment_link.clone() {
        row.set_activatable(true);
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        let nav = nav.clone();
        row.connect_activated(move |_| open_internal_link(&nav, link.clone()));
    }
    row
}

/// Display name of a message sender (user or chat) for gift and transaction
/// rows; empty when the sender is not known to the session.
pub(crate) fn sender_name(
    session: &model::ClientStateSession,
    sender: &tdlib::enums::MessageSender,
) -> String {
    match sender {
        tdlib::enums::MessageSender::User(data) => session
            .try_user(data.user_id)
            .map(|user| crate::strings::user_display_name(&user, true))
            .unwrap_or_default(),
        tdlib::enums::MessageSender::Chat(data) => session
            .try_chat(data.chat_id)
            .map(|chat| chat.title())
            .unwrap_or_default(),
    }
}

/// Local date of a Unix timestamp, e.g. "March 5, 2026".
pub(crate) fn date_text(timestamp: i32) -> String {
    glib::DateTime::from_unix_local(timestamp.into())
        // Translators: This is a date format with the year, e.g. "March 5, 2026"
        .and_then(|date| date.format(&gettext("%B %-e, %Y")))
        .map(Into::into)
        .unwrap_or_default()
}

/// Seconds since the Unix epoch.
pub(crate) fn unix_now() -> i64 {
    glib::DateTime::now_utc().map_or(0, |now| now.to_unix())
}

//! Payments: the checkout form of an invoice and the receipt of a payment.
//!
//! [`open_invoice`] shows the form TDLib returns for an invoice message, an
//! invoice link or a "Buy" button (`getPaymentForm`) and pays it
//! (`sendPaymentForm`). Invoices in Telegram Stars are paid in full here. For
//! invoices in regular currencies the order details, shipping options, tips
//! and previously saved cards work; entering a *new* card needs an HTTPS
//! request to the payment provider (Stripe, Smart Glocal) to tokenise it, and
//! this build has no HTTP client, so the form says so and offers the
//! provider's page instead.
//!
//! [`open_receipt`] shows `getPaymentReceipt`.
//!
//! Reference: Android `PaymentFormActivity`, iOS `BotPaymentsUI`.

pub(crate) mod currency;
mod form;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::instant_view::media;
use super::profile;
use super::profile::Nav;
use crate::i18n::gettext_f;
use crate::strings;
use crate::ui;
use crate::utils;

/// Opens the checkout form for `invoice` over the session's window.
pub(crate) fn open_invoice(session: &ui::Session, invoice: tdlib::enums::InputInvoice) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 460, 720);
    nav.push(&loading_page(&gettext("Checkout")));
    dialog.present(Some(session));

    let client_id = nav.client_id();
    utils::spawn(async move {
        match tdlib::functions::get_payment_form(invoice.clone(), None, client_id).await {
            Ok(tdlib::enums::PaymentForm::PaymentForm(payment_form)) => {
                replace_root(&nav, &form::form_page(&nav, invoice, payment_form));
            }
            Err(e) => {
                log::warn!("getPaymentForm failed: {e:?}");
                replace_root(&nav, &error_page(&gettext("Checkout"), &e.message));
            }
        }
    });
}

/// Opens the checkout form of an invoice message (its "Pay" button).
pub(crate) fn open_invoice_message(session: &ui::Session, chat_id: i64, message_id: i64) {
    open_invoice(
        session,
        tdlib::enums::InputInvoice::Message(tdlib::types::InputInvoiceMessage {
            chat_id,
            message_id,
        }),
    );
}

/// Opens the checkout form of an invoice link
/// (`internalLinkTypeInvoice.invoice_name`).
pub(crate) fn open_invoice_name(session: &ui::Session, name: String) {
    open_invoice(
        session,
        tdlib::enums::InputInvoice::Name(tdlib::types::InputInvoiceName { name }),
    );
}

/// Opens the receipt of a successful payment. `message_id` is the invoice
/// message (`messageInvoice.receipt_message_id` points at it) or the
/// `messagePaymentSuccessful` service message.
pub(crate) fn open_receipt(session: &ui::Session, chat_id: i64, message_id: i64) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 460, 640);
    nav.push(&loading_page(&gettext("Receipt")));
    dialog.present(Some(session));

    let client_id = nav.client_id();
    utils::spawn(async move {
        match tdlib::functions::get_payment_receipt(chat_id, message_id, client_id).await {
            Ok(tdlib::enums::PaymentReceipt::PaymentReceipt(receipt)) => {
                replace_root(&nav, &receipt_page(&nav, &receipt));
            }
            Err(e) => {
                log::warn!("getPaymentReceipt failed: {e:?}");
                replace_root(&nav, &error_page(&gettext("Receipt"), &e.message));
            }
        }
    });
}

fn loading_page(title: &str) -> adw::NavigationPage {
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    profile::page(title, &spinner).0
}

fn error_page(title: &str, message: &str) -> adw::NavigationPage {
    let status = profile::placeholder("dialog-error-symbolic", &gettext("Request Failed"));
    status.set_description(Some(&glib::markup_escape_text(message)));
    profile::page(title, &status).0
}

/// Makes `page` the only page of the dialog.
fn replace_root(nav: &Nav, page: &adw::NavigationPage) {
    if let Some(view) = nav.widget().and_downcast::<adw::NavigationView>() {
        view.replace(std::slice::from_ref(page));
    }
}

/// Side of the square product thumbnail, in logical pixels.
const PRODUCT_PHOTO_SIZE: i32 = 80;

/// Photo, title, description and seller of the product, as the first group
/// of a form or a receipt.
fn product_group(
    nav: &Nav,
    prefs: &adw::PreferencesPage,
    product: &tdlib::types::ProductInfo,
    seller_bot_user_id: i64,
) {
    let group = adw::PreferencesGroup::new();
    // A thumbnail beside the text, as the official checkout has it: at its
    // natural size the photo filled the dialog and pushed the price and the
    // Pay button below the fold.
    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(12)
        .build();
    if let Some(photo) = &product.photo {
        let picture = media::photo_picture(nav.session(), photo, PRODUCT_PHOTO_SIZE);
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_size_request(PRODUCT_PHOTO_SIZE, PRODUCT_PHOTO_SIZE);
        picture.set_hexpand(false);
        picture.set_halign(gtk::Align::Start);
        picture.set_valign(gtk::Align::Start);
        picture.add_css_class("card");
        picture.set_overflow(gtk::Overflow::Hidden);
        container.append(&picture);
    }
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    container.append(&text);
    let title = gtk::Label::builder()
        .label(product.title.as_str())
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build();
    title.add_css_class("title-3");
    text.append(&title);
    if !product.description.text.is_empty() {
        let description = gtk::Label::builder()
            .label(utils::parse_formatted_text(product.description.clone()))
            .use_markup(true)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        crate::ui::session::content::passive_links::install(&description);
        text.append(&description);
    }
    if let Some(seller) = nav.session().try_user(seller_bot_user_id) {
        let seller = gtk::Label::builder()
            .label(gettext_f(
                "Sold by {name}",
                &[("name", &strings::user_display_name(&seller, true))],
            ))
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .build();
        seller.add_css_class("dim-label");
        seller.add_css_class("caption");
        text.append(&seller);
    }
    group.add(&container);
    prefs.add(&group);
}

/// A row with a label on the left and an amount on the right.
fn amount_row(title: &str, amount: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    let value = gtk::Label::new(Some(amount));
    value.add_css_class("numeric");
    row.add_suffix(&value);
    row
}

fn receipt_page(nav: &Nav, receipt: &tdlib::types::PaymentReceipt) -> adw::NavigationPage {
    use tdlib::enums::PaymentReceiptType;

    let (page, _header, prefs) = profile::prefs_page(&gettext("Receipt"));
    product_group(
        nav,
        &prefs,
        &receipt.product_info,
        receipt.seller_bot_user_id,
    );

    match &receipt.r#type {
        PaymentReceiptType::Stars(data) => {
            let group = profile::group(&prefs, &gettext("Payment"));
            group.add(&amount_row(
                &gettext("Paid"),
                &strings::stars_text(data.star_count),
            ));
            group.add(&profile::property_row(
                &gettext("Date"),
                &strings::format_date_time(receipt.date),
            ));
            if !data.transaction_id.is_empty() {
                let row = profile::property_row(&gettext("Transaction ID"), &data.transaction_id);
                profile::make_copyable(&row, nav, &data.transaction_id);
                group.add(&row);
            }
        }
        PaymentReceiptType::Regular(data) => {
            let invoice = &data.invoice;
            let prices = profile::group(&prefs, &gettext("Price"));
            for part in &invoice.price_parts {
                prices.add(&amount_row(
                    &part.label,
                    &currency::format_amount(part.amount, &invoice.currency),
                ));
            }
            let shipping_parts = data
                .shipping_option
                .as_ref()
                .map(|option| option.price_parts.as_slice())
                .unwrap_or_default();
            for part in shipping_parts {
                prices.add(&amount_row(
                    &part.label,
                    &currency::format_amount(part.amount, &invoice.currency),
                ));
            }
            if data.tip_amount > 0 {
                prices.add(&amount_row(
                    &gettext("Tip"),
                    &currency::format_amount(data.tip_amount, &invoice.currency),
                ));
            }
            let total =
                currency::invoice_total(&invoice.price_parts, shipping_parts, data.tip_amount);
            let total_row = amount_row(
                &gettext("Total"),
                &currency::format_amount(total, &invoice.currency),
            );
            total_row.add_css_class("heading");
            prices.add(&total_row);

            let details = profile::group(&prefs, &gettext("Payment"));
            details.add(&profile::property_row(
                &gettext("Date"),
                &strings::format_date_time(receipt.date),
            ));
            if !data.credentials_title.is_empty() {
                details.add(&profile::property_row(
                    &gettext("Payment Method"),
                    &data.credentials_title,
                ));
            }
            if let Some(provider) = nav.session().try_user(data.payment_provider_user_id) {
                details.add(&profile::property_row(
                    &gettext("Payment Provider"),
                    &strings::user_display_name(&provider, true),
                ));
            }
            if let Some(option) = &data.shipping_option {
                details.add(&profile::property_row(
                    &gettext("Shipping Method"),
                    &option.title,
                ));
            }
            if let Some(info) = &data.order_info {
                let order = profile::group(&prefs, &gettext("Order Details"));
                for (title, value) in order_info_lines(info) {
                    order.add(&profile::property_row(&title, &value));
                }
            }
        }
    }
    page
}

/// The filled-in fields of an order info, as (field name, value).
fn order_info_lines(info: &tdlib::types::OrderInfo) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    let mut push = |title: String, value: &str| {
        if !value.is_empty() {
            lines.push((title, value.to_owned()));
        }
    };
    push(gettext("Name"), &info.name);
    push(gettext("Phone Number"), &info.phone_number);
    push(gettext("Email"), &info.email_address);
    if let Some(address) = &info.shipping_address {
        push(gettext("Shipping Address"), &format_address(address));
    }
    lines
}

/// An address on one line, skipping empty fields.
pub(crate) fn format_address(address: &tdlib::types::Address) -> String {
    [
        address.street_line1.as_str(),
        address.street_line2.as_str(),
        address.city.as_str(),
        address.state.as_str(),
        address.postal_code.as_str(),
        address.country_code.as_str(),
    ]
    .into_iter()
    .filter(|part| !part.trim().is_empty())
    .collect::<Vec<_>>()
    .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_skip_empty_fields() {
        let address = tdlib::types::Address {
            country_code: "DE".into(),
            state: String::new(),
            city: "Berlin".into(),
            street_line1: "Unter den Linden 1".into(),
            street_line2: " ".into(),
            postal_code: "10117".into(),
        };
        assert_eq!(
            format_address(&address),
            "Unter den Linden 1, Berlin, 10117, DE"
        );
    }

    #[test]
    fn order_info_lists_only_what_is_set() {
        let info = tdlib::types::OrderInfo {
            name: "Ann".into(),
            phone_number: String::new(),
            email_address: "ann@example.com".into(),
            shipping_address: None,
        };
        let lines = order_info_lines(&info);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].1, "Ann");
        assert_eq!(lines[1].1, "ann@example.com");
    }
}

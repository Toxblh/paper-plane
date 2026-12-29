//! The checkout form.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use tdlib::enums::InputInvoice;
use tdlib::enums::PaymentFormType;
use tdlib::enums::PaymentProvider;
use tdlib::types::PaymentForm;
use tdlib::types::PaymentFormTypeRegular;

use super::amount_row;
use super::currency;
use super::product_group;
use super::profile;
use super::profile::Nav;
use crate::i18n::gettext_f;
use crate::model::stars;
use crate::strings;
use crate::utils;

pub(super) fn form_page(
    nav: &Nav,
    invoice: InputInvoice,
    form: PaymentForm,
) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Checkout"));
    product_group(nav, &prefs, &form.product_info, form.seller_bot_user_id);

    match &form.r#type {
        PaymentFormType::Stars(data) => {
            stars_groups(nav, &prefs, &invoice, form.id, data.star_count, None)
        }
        PaymentFormType::StarSubscription(data) => stars_groups(
            nav,
            &prefs,
            &invoice,
            form.id,
            data.pricing.star_count,
            Some(data.pricing.period),
        ),
        PaymentFormType::Regular(data) => {
            RegularForm::build(nav, &prefs, invoice, form.id, data.clone())
        }
    }
    page
}

/// Hands `url` to the default browser.
fn launch(nav: &Nav, url: &str) {
    let url = url.to_owned();
    gtk::UriLauncher::new(&url).launch(
        nav.window().as_ref(),
        gio::Cancellable::NONE,
        move |result| {
            if let Err(e) = result {
                log::warn!("Failed to open {url}: {e}");
            }
        },
    );
}

/// Reports the outcome of `sendPaymentForm`.
fn finish(nav: &Nav, result: tdlib::types::PaymentResult) {
    if result.success {
        let session = nav.ui_session();
        nav.close();
        if let Some(session) = session {
            utils::show_toast(&session, gettext("Payment completed"));
        }
    } else if !result.verification_url.is_empty() {
        // 3-D Secure and similar: the provider wants the user on its page.
        launch(nav, &result.verification_url);
        nav.toast(&gettext("Confirm the payment on the page that was opened"));
    } else {
        nav.toast(&gettext("The payment was not completed"));
    }
}

// --- Telegram Stars ---

fn stars_groups(
    nav: &Nav,
    prefs: &adw::PreferencesPage,
    invoice: &InputInvoice,
    form_id: i64,
    star_count: i64,
    subscription_period: Option<i32>,
) {
    let group = profile::group(prefs, &gettext("Payment in Telegram Stars"));
    let price = match subscription_period {
        Some(period) => gettext_f(
            "{price} per {period}",
            &[
                ("price", &strings::stars_text(star_count)),
                ("period", &stars::subscription_period_text(period)),
            ],
        ),
        None => strings::stars_text(star_count),
    };
    group.add(&amount_row(&gettext("Price"), &price));

    let balance = nav.session().star_balance();
    let balance_label = gtk::Label::new(Some(&strings::stars_text(balance)));
    balance_label.add_css_class("numeric");
    let balance_row = adw::ActionRow::builder()
        .title(gettext("Your Balance"))
        .build();
    balance_row.add_suffix(&balance_label);
    group.add(&balance_row);
    // The balance can change while the form is open (a top-up elsewhere).
    profile::watch_property(&balance_row, nav.session(), "star-balance", {
        let label = balance_label.downgrade();
        let session = nav.session().downgrade();
        move || {
            if let (Some(label), Some(session)) = (label.upgrade(), session.upgrade()) {
                label.set_label(&strings::stars_text(session.star_balance()));
            }
        }
    });

    if balance < star_count {
        let notice = adw::ActionRow::builder()
            .title(gettext("Not enough Stars"))
            .subtitle(gettext(
                "Stars are sold through the App Store, Google Play and @PremiumBot. Top up your balance there, then pay here.",
            ))
            .build();
        notice.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        group.add(&notice);
    }

    let actions = adw::PreferencesGroup::new();
    let pay = profile::button_row(
        &gettext_f(
            "Pay {price}",
            &[("price", &strings::stars_text(star_count))],
        ),
        false,
    );
    pay.add_css_class("suggested-action");
    actions.add(&pay);
    prefs.add(&actions);

    let nav = nav.clone();
    let invoice = invoice.clone();
    pay.connect_activated(move |pay| {
        if nav.session().star_balance() < star_count {
            nav.toast(&gettext("Not enough Stars on your balance"));
            return;
        }
        pay.set_sensitive(false);
        let pay = pay.downgrade();
        let invoice = invoice.clone();
        let client_id = nav.client_id();
        let nav = nav.clone();
        utils::spawn(async move {
            // TDLib: credentials are null for a payment in Telegram Stars.
            let result = tdlib::functions::send_payment_form(
                invoice,
                form_id,
                String::new(),
                String::new(),
                None,
                0,
                client_id,
            )
            .await;
            if let Some(pay) = pay.upgrade() {
                pay.set_sensitive(true);
            }
            match result {
                Ok(tdlib::enums::PaymentResult::PaymentResult(result)) => finish(&nav, result),
                Err(e) => nav.error(&e),
            }
        });
    });
}

// --- Regular currencies ---

struct RegularForm {
    nav: Nav,
    invoice: InputInvoice,
    form_id: i64,
    data: PaymentFormTypeRegular,

    name: adw::EntryRow,
    phone_number: adw::EntryRow,
    email_address: adw::EntryRow,
    country_code: adw::EntryRow,
    state: adw::EntryRow,
    city: adw::EntryRow,
    street_line1: adw::EntryRow,
    street_line2: adw::EntryRow,
    postal_code: adw::EntryRow,
    save_info: adw::SwitchRow,
    shipping: adw::ComboRow,
    tip_row: adw::ActionRow,
    total_row: adw::ActionRow,
    total_label: gtk::Label,
    tip_label: gtk::Label,

    /// Set by a successful `validateOrderInfo`; cleared when a field changes.
    order_info_id: RefCell<Option<String>>,
    shipping_options: RefCell<Vec<tdlib::types::ShippingOption>>,
    tip_amount: Cell<i64>,
    saved_credentials_id: RefCell<Option<String>>,
}

impl RegularForm {
    fn needs_order_info(&self) -> bool {
        let invoice = &self.data.invoice;
        invoice.need_name
            || invoice.need_phone_number
            || invoice.need_email_address
            || invoice.need_shipping_address
            || invoice.is_flexible
    }

    fn build(
        nav: &Nav,
        prefs: &adw::PreferencesPage,
        invoice: InputInvoice,
        form_id: i64,
        data: PaymentFormTypeRegular,
    ) {
        let entry = |title: String| adw::EntryRow::builder().title(title).build();
        let total_label = gtk::Label::new(None);
        total_label.add_css_class("numeric");
        total_label.add_css_class("heading");
        let tip_label = gtk::Label::new(None);
        tip_label.add_css_class("numeric");

        let form = Rc::new(Self {
            nav: nav.clone(),
            invoice,
            form_id,
            name: entry(gettext("Full Name")),
            phone_number: entry(gettext("Phone Number")),
            email_address: entry(gettext("Email")),
            country_code: entry(gettext("Country Code (ISO, e.g. DE)")),
            state: entry(gettext("State / Region")),
            city: entry(gettext("City")),
            street_line1: entry(gettext("Address Line 1")),
            street_line2: entry(gettext("Address Line 2")),
            postal_code: entry(gettext("Postal Code")),
            save_info: adw::SwitchRow::builder()
                .title(gettext("Save These Details"))
                .subtitle(gettext("Reuse them for future orders"))
                .build(),
            shipping: adw::ComboRow::builder()
                .title(gettext("Shipping Method"))
                .visible(false)
                .build(),
            tip_row: adw::ActionRow::builder()
                .title(gettext("Tip"))
                .visible(false)
                .build(),
            total_row: adw::ActionRow::builder().title(gettext("Total")).build(),
            total_label,
            tip_label,
            order_info_id: Default::default(),
            shipping_options: Default::default(),
            tip_amount: Cell::new(0),
            saved_credentials_id: Default::default(),
            data,
        });
        let data = &form.data;
        let invoice = &data.invoice;

        if invoice.is_test {
            let banner_group = adw::PreferencesGroup::new();
            let row = adw::ActionRow::builder()
                .title(gettext("Test Invoice"))
                .subtitle(gettext("No real money is charged for this payment."))
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
            banner_group.add(&row);
            prefs.add(&banner_group);
        }

        // Prices.
        let prices = profile::group(prefs, &gettext("Price"));
        for part in &invoice.price_parts {
            prices.add(&amount_row(
                &part.label,
                &currency::format_amount(part.amount, &invoice.currency),
            ));
        }
        prices.add(&form.shipping);
        form.tip_row.add_suffix(&form.tip_label);
        prices.add(&form.tip_row);
        form.total_row.add_suffix(&form.total_label);
        prices.add(&form.total_row);
        if invoice.subscription_period > 0 {
            let row = profile::property_row(
                &gettext("Recurring Payment"),
                &gettext_f(
                    "Charged every {period}",
                    &[(
                        "period",
                        &stars::subscription_period_text(invoice.subscription_period),
                    )],
                ),
            );
            prices.add(&row);
        }

        // Tips.
        if invoice.max_tip_amount > 0 {
            form.build_tips(prefs);
        }

        // Order details.
        if form.needs_order_info() {
            form.build_order_info(prefs);
        }

        // Payment method.
        form.build_payment_method(prefs);

        // Terms.
        let terms_url = if invoice.recurring_payment_terms_of_service_url.is_empty() {
            &invoice.terms_of_service_url
        } else {
            &invoice.recurring_payment_terms_of_service_url
        };
        if !terms_url.is_empty() {
            let group = adw::PreferencesGroup::new();
            let row = profile::link_row(
                &gettext("Terms of Service"),
                &gettext("Paying means accepting the seller's terms"),
                None,
            );
            let nav = nav.clone();
            let url = terms_url.clone();
            row.connect_activated(move |_| launch(&nav, &url));
            group.add(&row);
            prefs.add(&group);
        }

        // Pay.
        let actions = adw::PreferencesGroup::new();
        let pay = profile::button_row(&gettext("Pay"), false);
        pay.add_css_class("suggested-action");
        actions.add(&pay);
        prefs.add(&actions);
        let strong = form.clone();
        pay.connect_activated(move |pay| strong.pay(pay));

        form.shipping.connect_selected_notify({
            let weak = Rc::downgrade(&form);
            move |_| {
                if let Some(form) = weak.upgrade() {
                    form.update_total();
                }
            }
        });
        form.update_total();
    }

    fn build_tips(self: &Rc<Self>, prefs: &adw::PreferencesPage) {
        let invoice = &self.data.invoice;
        self.tip_row.set_visible(true);
        let group = profile::group(prefs, &gettext("Tip"));
        group.set_description(Some(&gettext_f(
            "Optional, up to {amount}",
            &[(
                "amount",
                &currency::format_amount(invoice.max_tip_amount, &invoice.currency),
            )],
        )));
        let entry = adw::EntryRow::builder()
            .title(gettext("Tip Amount"))
            .input_purpose(gtk::InputPurpose::Number)
            .build();

        if !invoice.suggested_tip_amounts.is_empty() {
            // Wraps: four pills in one row asked for 369 px on a 360 px
            // phone.
            let suggestions = adw::WrapBox::builder()
                .child_spacing(6)
                .line_spacing(6)
                .margin_bottom(8)
                .build();
            for amount in &invoice.suggested_tip_amounts {
                let amount = *amount;
                let button =
                    gtk::Button::with_label(&currency::format_amount(amount, &invoice.currency));
                button.add_css_class("pill");
                let entry = entry.downgrade();
                let exponent = currency::currency_exponent(&invoice.currency);
                button.connect_clicked(move |_| {
                    if let Some(entry) = entry.upgrade() {
                        // Without the grouping spaces, so it parses back.
                        let text =
                            currency::format_number(amount, exponent).replace('\u{202f}', "");
                        entry.set_text(&text);
                    }
                });
                suggestions.append(&button);
            }
            group.add(&suggestions);
        }
        group.add(&entry);

        let weak = Rc::downgrade(self);
        entry.connect_changed(move |entry| {
            let Some(form) = weak.upgrade() else {
                return;
            };
            let invoice = &form.data.invoice;
            let text = entry.text();
            let parsed = if text.trim().is_empty() {
                Some(0)
            } else {
                currency::parse_amount(&text, &invoice.currency)
                    .filter(|amount| *amount <= invoice.max_tip_amount)
            };
            match parsed {
                Some(amount) => {
                    entry.remove_css_class("error");
                    form.tip_amount.set(amount);
                }
                None => {
                    entry.add_css_class("error");
                    form.tip_amount.set(0);
                }
            }
            form.update_total();
        });
    }

    fn build_order_info(self: &Rc<Self>, prefs: &adw::PreferencesPage) {
        let invoice = &self.data.invoice;
        let saved = self.data.saved_order_info.clone().unwrap_or_default();
        let group = profile::group(prefs, &gettext("Order Details"));

        let mut rows: Vec<&adw::EntryRow> = Vec::new();
        if invoice.need_name {
            self.name.set_text(&saved.name);
            rows.push(&self.name);
        }
        if invoice.need_phone_number {
            self.phone_number.set_text(&saved.phone_number);
            self.phone_number
                .set_input_purpose(gtk::InputPurpose::Phone);
            rows.push(&self.phone_number);
        }
        if invoice.need_email_address {
            self.email_address.set_text(&saved.email_address);
            self.email_address
                .set_input_purpose(gtk::InputPurpose::Email);
            rows.push(&self.email_address);
        }
        if invoice.need_shipping_address {
            let address = saved.shipping_address.unwrap_or_default();
            self.street_line1.set_text(&address.street_line1);
            self.street_line2.set_text(&address.street_line2);
            self.city.set_text(&address.city);
            self.state.set_text(&address.state);
            self.postal_code.set_text(&address.postal_code);
            self.country_code.set_text(&address.country_code);
            rows.extend([
                &self.street_line1,
                &self.street_line2,
                &self.city,
                &self.state,
                &self.postal_code,
                &self.country_code,
            ]);
        }
        for row in rows {
            group.add(row);
            // Edited details must be validated again.
            let weak = Rc::downgrade(self);
            row.connect_changed(move |_| {
                if let Some(form) = weak.upgrade() {
                    form.invalidate_order_info();
                }
            });
        }
        group.add(&self.save_info);

        let mut notes = Vec::new();
        if invoice.send_phone_number_to_provider {
            notes.push(gettext(
                "The phone number is passed to the payment provider.",
            ));
        }
        if invoice.send_email_address_to_provider {
            notes.push(gettext(
                "The email address is passed to the payment provider.",
            ));
        }
        if !notes.is_empty() {
            group.set_description(Some(&notes.join(" ")));
        }

        let check = profile::button_row(&gettext("Check Details"), false);
        group.add(&check);
        let weak = Rc::downgrade(self);
        check.connect_activated(move |_| {
            if let Some(form) = weak.upgrade() {
                let nav = form.nav.clone();
                nav.run(async move {
                    form.validate().await?;
                    form.nav.toast(&gettext("The details are accepted"));
                    Ok(())
                });
            }
        });
    }

    fn build_payment_method(self: &Rc<Self>, prefs: &adw::PreferencesPage) {
        let data = &self.data;
        let group = profile::group(prefs, &gettext("Payment Method"));

        let mut first_check: Option<gtk::CheckButton> = None;
        for credentials in &data.saved_credentials {
            let check = gtk::CheckButton::builder()
                .valign(gtk::Align::Center)
                .build();
            match &first_check {
                Some(first) => check.set_group(Some(first)),
                None => first_check = Some(check.clone()),
            }
            let row = adw::ActionRow::builder()
                .title(credentials.title.as_str())
                .subtitle(gettext("Saved card"))
                .use_markup(false)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            group.add(&row);
            let weak = Rc::downgrade(self);
            let id = credentials.id.clone();
            check.connect_toggled(move |check| {
                if let Some(form) = weak.upgrade()
                    && check.is_active()
                {
                    form.saved_credentials_id.replace(Some(id.clone()));
                }
            });
        }
        if let Some(first) = &first_check {
            first.set_active(true);
        }

        // A new card would have to be tokenised by the provider over HTTPS;
        // there is no HTTP client in this build.
        let (provider_name, provider_url) = match &data.payment_provider {
            PaymentProvider::Stripe(_) => ("Stripe", None),
            PaymentProvider::SmartGlocal(_) => ("Smart Glocal", None),
            PaymentProvider::Other(provider) => ("", Some(provider.url.clone())),
        };
        let notice = adw::ActionRow::builder()
            .title(gettext("Card payments are not supported in this build"))
            .build();
        notice.set_subtitle(&if provider_name.is_empty() {
            gettext("New cards can only be entered on the payment provider's page.")
        } else {
            gettext_f(
                "Entering a new card needs a secure connection to {provider}, which this build cannot make. Pay with a saved card, or use an official Telegram app.",
                &[("provider", provider_name)],
            )
        });
        notice.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
        group.add(&notice);

        if let Some(url) = provider_url.filter(|url| !url.is_empty()) {
            let row = profile::link_row(
                &gettext("Open Payment Page"),
                &gettext("Opens the provider's page in the browser"),
                None,
            );
            let nav = self.nav.clone();
            row.connect_activated(move |_| launch(&nav, &url));
            group.add(&row);
        }
        for option in &data.additional_payment_options {
            let row = profile::link_row(&option.title, &gettext("Opens in the browser"), None);
            let nav = self.nav.clone();
            let url = option.url.clone();
            row.connect_activated(move |_| launch(&nav, &url));
            group.add(&row);
        }
    }

    fn invalidate_order_info(&self) {
        if self.order_info_id.take().is_some() {
            self.shipping_options.borrow_mut().clear();
            self.shipping.set_visible(false);
            self.update_total();
        }
    }

    fn order_info(&self) -> tdlib::types::OrderInfo {
        let invoice = &self.data.invoice;
        let text = |row: &adw::EntryRow| row.text().trim().to_owned();
        tdlib::types::OrderInfo {
            name: text(&self.name),
            phone_number: text(&self.phone_number),
            email_address: text(&self.email_address),
            shipping_address: invoice
                .need_shipping_address
                .then(|| tdlib::types::Address {
                    country_code: text(&self.country_code).to_ascii_uppercase(),
                    state: text(&self.state),
                    city: text(&self.city),
                    street_line1: text(&self.street_line1),
                    street_line2: text(&self.street_line2),
                    postal_code: text(&self.postal_code),
                }),
        }
    }

    fn selected_shipping_option(&self) -> Option<tdlib::types::ShippingOption> {
        if !self.shipping.is_visible() {
            return None;
        }
        self.shipping_options
            .borrow()
            .get(self.shipping.selected() as usize)
            .cloned()
    }

    fn update_total(&self) {
        let invoice = &self.data.invoice;
        let shipping = self.selected_shipping_option();
        let shipping_parts = shipping
            .as_ref()
            .map(|option| option.price_parts.as_slice())
            .unwrap_or_default();
        let tip = currency::clamp_tip(self.tip_amount.get(), invoice.max_tip_amount);
        self.tip_label
            .set_label(&currency::format_amount(tip, &invoice.currency));
        let total = currency::invoice_total(&invoice.price_parts, shipping_parts, tip);
        self.total_label
            .set_label(&currency::format_amount(total, &invoice.currency));
    }

    /// `validateOrderInfo`: checks the details and fetches shipping options.
    async fn validate(&self) -> Result<(), tdlib::types::Error> {
        let tdlib::enums::ValidatedOrderInfo::ValidatedOrderInfo(validated) =
            tdlib::functions::validate_order_info(
                self.invoice.clone(),
                Some(self.order_info()),
                self.save_info.is_active(),
                self.nav.client_id(),
            )
            .await?;
        self.order_info_id.replace(Some(validated.order_info_id));

        let currency = &self.data.invoice.currency;
        let labels: Vec<String> = validated
            .shipping_options
            .iter()
            .map(|option| {
                format!(
                    "{} — {}",
                    option.title,
                    currency::format_amount(currency::parts_total(&option.price_parts), currency)
                )
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.shipping_options.replace(validated.shipping_options);
        self.shipping
            .set_model(Some(&gtk::StringList::new(&labels)));
        self.shipping.set_visible(!labels.is_empty());
        self.update_total();
        Ok(())
    }

    fn pay(self: &Rc<Self>, pay: &adw::ButtonRow) {
        let Some(credentials_id) = self.saved_credentials_id.borrow().clone() else {
            self.nav.toast(&gettext(
                "Card payments are not supported in this build: there is no saved card to pay with",
            ));
            return;
        };
        pay.set_sensitive(false);
        let pay = pay.downgrade();
        let form = self.clone();
        utils::spawn(async move {
            let result = form.send(credentials_id).await;
            if let Some(pay) = pay.upgrade() {
                pay.set_sensitive(true);
            }
            match result {
                Ok(Some(result)) => finish(&form.nav, result),
                // The user cancelled the password prompt.
                Ok(None) => {}
                Err(e) => form.nav.error(&e),
            }
        });
    }

    async fn send(
        &self,
        credentials_id: String,
    ) -> Result<Option<tdlib::types::PaymentResult>, tdlib::types::Error> {
        let client_id = self.nav.client_id();
        if self.needs_order_info() && self.order_info_id.borrow().is_none() {
            self.validate().await?;
            // New shipping options appeared: let the user choose first.
            if self.shipping_options.borrow().len() > 1 {
                self.nav
                    .toast(&gettext("Choose a shipping method, then pay again"));
                return Ok(None);
            }
        }

        // Saved credentials are unlocked by a temporary password.
        if self.data.need_password {
            let tdlib::enums::TemporaryPasswordState::TemporaryPasswordState(state) =
                tdlib::functions::get_temporary_password_state(client_id).await?;
            if !state.has_password {
                let Some(password) = self.ask_password().await else {
                    return Ok(None);
                };
                tdlib::functions::create_temporary_password(password, 600, client_id).await?;
            }
        }

        let tip = currency::clamp_tip(self.tip_amount.get(), self.data.invoice.max_tip_amount);
        let order_info_id = self.order_info_id.borrow().clone().unwrap_or_default();
        let shipping_option_id = self
            .selected_shipping_option()
            .map(|option| option.id)
            .unwrap_or_default();
        let tdlib::enums::PaymentResult::PaymentResult(result) =
            tdlib::functions::send_payment_form(
                self.invoice.clone(),
                self.form_id,
                order_info_id,
                shipping_option_id,
                Some(tdlib::enums::InputCredentials::Saved(
                    tdlib::types::InputCredentialsSaved {
                        saved_credentials_id: credentials_id,
                    },
                )),
                tip,
                client_id,
            )
            .await?;
        Ok(Some(result))
    }

    /// Asks for the two-step verification password.
    async fn ask_password(&self) -> Option<String> {
        let widget = self.nav.widget()?;
        let entry = gtk::PasswordEntry::builder()
            .show_peek_icon(true)
            .activates_default(true)
            .build();
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Two-Step Verification"))
            .body(gettext(
                "Enter your Telegram password to pay with the saved card.",
            ))
            .extra_child(&entry)
            .default_response("confirm")
            .close_response("cancel")
            .build();
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("confirm", &gettext("_Confirm")),
        ]);
        dialog.set_response_appearance("confirm", adw::ResponseAppearance::Suggested);
        if dialog.choose_future(Some(&widget)).await != "confirm" {
            return None;
        }
        let password = entry.text().to_string();
        (!password.is_empty()).then_some(password)
    }
}

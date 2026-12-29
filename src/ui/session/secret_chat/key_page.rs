//! The "Encryption Key" dialog of a secret chat.

use adw::prelude::*;
use gettextrs::gettext;

use super::identicon;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// Presents the key picture, the hex text and the emoji line of a secret
/// chat over `session`. Explains itself when the chat has no key yet.
pub(crate) fn present_encryption_key(session: &ui::Session, chat: &model::Chat) {
    let model::ChatType::Secret(secret_chat) = chat.chat_type() else {
        utils::show_toast(session, gettext("This is not a secret chat"));
        return;
    };
    let key_hash = secret_chat.key_hash_bytes();
    let partner = secret_chat
        .user()
        .map(|user| user.first_name())
        .unwrap_or_default();

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();

    if identicon::key_grid(&key_hash).is_some() {
        let picture = identicon::KeyPicture::new(&key_hash);
        picture.set_halign(gtk::Align::Center);
        picture.set_size_request(240, 240);
        picture.update_property(&[gtk::accessible::Property::Label(&gettext(
            "Encryption key picture",
        ))]);
        content.append(&picture);

        if let Some(hex) = identicon::key_hex_text(&key_hash) {
            let label = gtk::Label::builder()
                .label(hex)
                .justify(gtk::Justification::Center)
                .selectable(true)
                .build();
            label.add_css_class("monospace");
            content.append(&label);
        }
        if let Some(emojis) = identicon::key_emojis(&key_hash) {
            let label = gtk::Label::builder()
                .label(emojis.join(" "))
                .justify(gtk::Justification::Center)
                .selectable(true)
                .build();
            label.add_css_class("title-1");
            content.append(&label);
        }

        let description = gtk::Label::builder()
            .label(gettext_f(
                "This image and text were derived from the encryption key for this secret chat with {name}.\n\nIf they look the same on {name}'s device, end-to-end encryption is guaranteed.",
                &[("name", &partner)],
            ))
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        description.add_css_class("dim-label");
        content.append(&description);
    } else {
        let status = adw::StatusPage::builder()
            .icon_name("channel-secure-symbolic")
            .title(gettext("No Encryption Key Yet"))
            .description(
                super::state_bar::state_text(
                    secret_chat.state(),
                    secret_chat.is_outbound(),
                    &partner,
                )
                .unwrap_or_else(|| gettext("The key exchange has not finished.")),
            )
            .build();
        content.append(&status);
    }

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&content)
        .build();
    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());
    toolbar_view.set_content(Some(&scrolled));

    let dialog = adw::Dialog::builder()
        .title(gettext("Encryption Key"))
        .content_width(400)
        .child(&toolbar_view)
        .build();
    dialog.present(Some(session));
}

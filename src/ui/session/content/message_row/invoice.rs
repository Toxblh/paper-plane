use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use super::thumb::ThumbLoader;
use super::thumb::ThumbSource;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::content::passive_links;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/invoice.ui")]
    #[properties(wrapper_type = super::MessageInvoice)]
    pub(crate) struct MessageInvoice {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        pub(super) thumb: ThumbLoader,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) description_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) picture_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) price_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) test_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) status_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) pay_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageInvoice {
        const NAME: &'static str = "PaplMessageInvoice";
        type Type = super::MessageInvoice;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageInvoice {
        fn constructed(&self) {
            self.parent_constructed();
            // Its text can have links: a finger must still scroll from it.
            passive_links::install(&self.description_label);
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl WidgetImpl for MessageInvoice {
        fn map(&self) {
            self.parent_map();
            self.thumb.map();
        }

        fn unmap(&self) {
            self.thumb.unmap();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageInvoice {}

    #[gtk::template_callbacks]
    impl MessageInvoice {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        #[template_callback]
        fn on_pay_clicked(&self) {
            if let Some(message) = self.message.upgrade() {
                activate_invoice(&*self.pay_button, &message);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageInvoice(ObjectSubclass<imp::MessageInvoice>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageInvoice {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.message_bubble.update_from_message(message, false);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| obj.update_row(message)
        ));
        imp.handler.set(message, handler_id);
        // The row reads `message` (weak) for its actions, so it is set first.
        imp.message.set(Some(message));
        self.update_row(message);

        self.notify("message");
    }
}

/// The "Pay" button of an invoice message (its own, or the `buy` button of
/// its inline keyboard): opens the checkout, or the receipt once paid.
pub(super) fn activate_invoice(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    let tdlib::enums::MessageContent::MessageInvoice(data) = message.content().0 else {
        return;
    };
    let action = if data.receipt_message_id != 0 {
        "session.show-payment-receipt"
    } else {
        "session.pay-invoice-message"
    };
    let target = (message.chat_().id(), message.id()).to_variant();
    if let Err(e) = widget.activate_action(action, Some(&target)) {
        log::warn!("Failed to activate {action}: {e}");
    }
}

/// Whether the inline keyboard of `message` carries a Buy button, which
/// then is the pay button of the invoice.
fn has_buy_button(message: &model::Message) -> bool {
    let Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::InlineKeyboard(keyboard))) =
        message.reply_markup()
    else {
        return false;
    };
    keyboard
        .rows
        .iter()
        .flatten()
        .any(|button| matches!(button.r#type, tdlib::enums::InlineKeyboardButtonType::Buy))
}

impl MessageInvoice {
    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageInvoice(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();

        imp.title_label.set_label(&data.product_info.title);
        // The description belongs to the card, above the pay button; the
        // bubble's own label stays empty.
        let description = utils::parse_formatted_text(data.product_info.description);
        imp.description_label.set_visible(!description.is_empty());
        imp.description_label.set_markup(&description);
        imp.message_bubble.set_label(String::new());
        // One pay button: the keyboard's Buy button when the message has
        // one (it is drawn right under the card), else the row's own.
        imp.pay_button.set_visible(!has_buy_button(message));

        // The product photo, or the locked preview of media sold by the invoice.
        let source = match (data.product_info.photo.as_ref(), data.paid_media.as_ref()) {
            (Some(photo), _) => ThumbSource::from_photo(photo, 400),
            (None, Some(media)) => super::paid_media::paid_media_source(media),
            (None, None) => ThumbSource::default(),
        };
        imp.picture_overlay.set_visible(!source.is_empty());
        if source.is_empty() {
            imp.thumb.clear();
        } else {
            imp.thumb
                .set(&imp.picture, source, &message.chat_().session_());
        }

        let price = strings::format_price(&data.currency, data.total_amount);
        imp.price_label.set_label(&price);
        imp.test_label.set_visible(data.is_test);

        let is_paid = data.receipt_message_id != 0;
        imp.status_label.set_visible(is_paid);
        if is_paid {
            imp.status_label.set_label(&gettext("Paid"));
            imp.pay_button.set_label(&gettext("View Receipt"));
        } else {
            imp.pay_button
                .set_label(&gettext_f("Pay {price}", &[("price", &price)]));
        }
    }
}

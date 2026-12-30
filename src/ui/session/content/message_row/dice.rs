use std::cell::RefCell;

use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/dice.ui")]
    #[properties(wrapper_type = super::MessageDice)]
    pub(crate) struct MessageDice {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        pub(super) reply: RefCell<Option<ui::MessageReply>>,
        #[template_child]
        pub(super) overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) sticker: TemplateChild<ui::Sticker>,
        #[template_child]
        pub(super) emoji_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) info_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) indicators: TemplateChild<ui::MessageIndicators>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageDice {
        const NAME: &'static str = "PaplMessageDice";
        type Type = super::MessageDice;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("messagedice");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageDice {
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

    impl WidgetImpl for MessageDice {}
    impl ui::MessageBaseImpl for MessageDice {}

    #[gtk::template_callbacks]
    impl MessageDice {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        #[template_callback]
        fn on_released(&self, _n_press: i32, _x: f64, _y: f64) {
            if self.sticker.is_visible() {
                self.sticker.play_animation();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageDice(ObjectSubclass<imp::MessageDice>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageDice {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.indicators.set_message(message.upcast_ref());

        // Rows are recycled by the `ListView`: drop a reply left over from the
        // previously bound message before (maybe) building a new one.
        if let Some(old_reply) = imp.reply.take() {
            old_reply.unparent();
        }
        if message.reply_to().is_some() {
            let reply = ui::MessageReply::new(message);
            reply.set_valign(gtk::Align::Start);
            reply.set_max_char_width(MAX_REPLY_CHAR_WIDTH);
            // The dice and the reply sit at opposite sides, like stickers.
            if message.is_outgoing() {
                reply.insert_before(self, Some(&imp.overlay.get()));
            } else {
                reply.insert_after(self, Some(&imp.overlay.get()));
            }
            imp.reply.replace(Some(reply));
        }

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

const MAX_REPLY_CHAR_WIDTH: i32 = 18;
const DICE_SIZE: i32 = 128;

impl MessageDice {
    fn update_row(&self, message: &model::Message) {
        use tdlib::enums::MessageContent::*;

        let (sticker, emoji, info) = match message.content().0 {
            MessageDice(data) => (
                dice_sticker(data.value, data.initial_state, data.final_state),
                data.emoji,
                None,
            ),
            MessageStakeDice(data) => (
                dice_sticker(data.value, data.initial_state, data.final_state),
                "🎲".to_string(),
                Some(stake_text(data.stake_gram_amount, data.prize_gram_amount)),
            ),
            // An animated emoji TDLib has no sticker for (yet): the big emoji.
            MessageAnimatedEmoji(data) => (data.animated_emoji.sticker, data.emoji, None),
            _ => return,
        };
        let imp = self.imp();

        match sticker {
            Some(sticker) => {
                imp.sticker.set_longer_side_size(DICE_SIZE);
                // Played once: the animation ends on the rolled value.
                imp.sticker
                    .update_sticker(sticker, false, message.chat_().session_());
                imp.sticker.set_visible(true);
                imp.emoji_label.set_visible(false);
            }
            None => {
                imp.sticker.set_visible(false);
                imp.emoji_label.set_label(&emoji);
                imp.emoji_label.set_visible(true);
            }
        }
        self.set_tooltip_text(Some(&emoji));

        imp.info_label
            .set_label(info.as_deref().unwrap_or_default());
        imp.info_label.set_visible(info.is_some());
    }
}

/// The sticker to show for a dice: the final animation once the server rolled
/// a value, the initial (spinning) one before. A slot machine is a five-part
/// composite this client does not assemble; it falls back to the emoji.
fn dice_sticker(
    value: i32,
    initial_state: Option<tdlib::enums::DiceStickers>,
    final_state: Option<tdlib::enums::DiceStickers>,
) -> Option<tdlib::types::Sticker> {
    let state = if value != 0 {
        final_state.or(initial_state)
    } else {
        initial_state
    };
    match state? {
        tdlib::enums::DiceStickers::Regular(data) => Some(data.sticker),
        tdlib::enums::DiceStickers::SlotMachine(_) => None,
    }
}

/// The stake line of a stake dice; the prize is known (>= 0) only after the
/// roll.
fn stake_text(stake_gram_amount: i64, prize_gram_amount: i64) -> String {
    let stake = strings::format_gram(stake_gram_amount);
    if prize_gram_amount < 0 {
        gettext_f("Stake: {stake}", &[("stake", &stake)])
    } else {
        gettext_f(
            "Stake: {stake} · Prize: {prize}",
            &[
                ("stake", &stake),
                ("prize", &strings::format_gram(prize_gram_amount)),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::stake_text;

    #[test]
    fn stake_line_shows_the_prize_after_the_roll() {
        assert_eq!(stake_text(1_000_000_000, -1), "Stake: 1 TON");
        assert_eq!(
            stake_text(1_000_000_000, 2_500_000_000),
            "Stake: 1 TON · Prize: 2.5 TON"
        );
        assert_eq!(stake_text(500_000_000, 0), "Stake: 0.5 TON · Prize: 0 TON");
    }
}

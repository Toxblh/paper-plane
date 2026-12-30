use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use super::thumb::ThumbLoader;
use super::thumb::ThumbSource;
use crate::model;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/game.ui")]
    #[properties(wrapper_type = super::MessageGame)]
    pub(crate) struct MessageGame {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        pub(super) thumb: ThumbLoader,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageGame {
        const NAME: &'static str = "PaplMessageGame";
        type Type = super::MessageGame;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageGame {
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

    impl WidgetImpl for MessageGame {
        fn map(&self) {
            self.parent_map();
            self.thumb.map();
        }

        fn unmap(&self) {
            self.thumb.unmap();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageGame {}

    #[gtk::template_callbacks]
    impl MessageGame {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        #[template_callback]
        fn on_play_clicked(&self) {
            if let Some(message) = self.message.upgrade() {
                play_game(&*self.play_button, &message);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageGame(ObjectSubclass<imp::MessageGame>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageGame {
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

impl MessageGame {
    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageGame(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();
        let game = data.game;

        imp.title_label.set_label(&game.title);
        // The bot's own text (usually a scoreboard) wins over the static
        // description.
        let text = if game.text.text.is_empty() {
            glib::markup_escape_text(&game.description).to_string()
        } else {
            utils::parse_formatted_text(game.text)
        };
        imp.message_bubble.set_label(text);
        imp.thumb.set(
            &imp.picture,
            ThumbSource::from_photo(&game.photo, 400),
            &message.chat_().session_(),
        );
        // Without a game button in the inline keyboard there is nothing to
        // launch: the card stays static.
        imp.play_button.set_visible(has_game_button(message));
    }
}

/// Whether the message carries an inline keyboard with a "play" button
/// (`inlineKeyboardButtonTypeCallbackGame`).
pub(super) fn has_game_button(message: &model::Message) -> bool {
    let Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::InlineKeyboard(keyboard))) =
        message.reply_markup()
    else {
        return false;
    };
    keyboard.rows.iter().flatten().any(|button| {
        matches!(
            button.r#type,
            tdlib::enums::InlineKeyboardButtonType::CallbackGame
        )
    })
}

/// Asks the bot for the game URL of a game message and opens it in the
/// browser. `widget` anchors the toasts.
pub(super) fn play_game(widget: &impl IsA<gtk::Widget>, message: &model::Message) {
    let tdlib::enums::MessageContent::MessageGame(data) = message.content().0 else {
        utils::show_toast(widget, gettext("The game is no longer available"));
        return;
    };
    let payload =
        tdlib::enums::CallbackQueryPayload::Game(tdlib::types::CallbackQueryPayloadGame {
            game_short_name: data.game.short_name,
        });
    let chat_id = message.chat_().id();
    let message_id = message.id();
    let client_id = message.chat_().session_().client_().id();
    let widget = widget.as_ref().downgrade();
    utils::spawn(async move {
        let result =
            tdlib::functions::get_callback_query_answer(chat_id, message_id, payload, client_id)
                .await;
        let Some(widget) = widget.upgrade() else {
            return;
        };
        match result {
            Ok(tdlib::enums::CallbackQueryAnswer::CallbackQueryAnswer(answer)) => {
                if !answer.url.is_empty() {
                    let window = widget.root().and_downcast::<gtk::Window>();
                    gtk::UriLauncher::new(&answer.url).launch(
                        window.as_ref(),
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
                if answer.show_alert && !answer.text.is_empty() {
                    utils::show_toast(&widget, answer.text);
                }
            }
            Err(e) => {
                log::warn!("Game callback query failed: {e:?}");
                utils::show_toast(&widget, gettext("The game is no longer available"));
            }
        }
    });
}

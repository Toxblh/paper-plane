use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/giveaway.ui")]
    #[properties(wrapper_type = super::MessageGiveaway)]
    pub(crate) struct MessageGiveaway {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) emoji_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) prize_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) participants_heading: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) participants_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) date_heading: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) date_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) footer_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageGiveaway {
        const NAME: &'static str = "PaplMessageGiveaway";
        type Type = super::MessageGiveaway;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageGiveaway {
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

    impl WidgetImpl for MessageGiveaway {}
    impl ui::MessageBaseImpl for MessageGiveaway {}

    #[gtk::template_callbacks]
    impl MessageGiveaway {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        /// "Learn More": the state of the giveaway and the user's part in it.
        #[template_callback]
        fn on_info_clicked(&self) {
            let Some(message) = self.message.upgrade() else {
                return;
            };
            let target = (message.chat_().id(), message.id()).to_variant();
            if let Err(e) = self
                .obj()
                .activate_action("session.show-giveaway-info", Some(&target))
            {
                log::warn!("Failed to show the giveaway: {e}");
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageGiveaway(ObjectSubclass<imp::MessageGiveaway>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageGiveaway {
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

/// How many winners are listed by name before "and N more".
const MAX_LISTED_WINNERS: usize = 10;

impl MessageGiveaway {
    fn update_row(&self, message: &model::Message) {
        let imp = self.imp();
        let session = message.chat_().session_();
        let chat_title = |id: i64| session.try_chat(id).map(|chat| chat.title());

        let set_footer = |text: &str| {
            imp.footer_label.set_label(text);
            imp.footer_label.set_visible(!text.is_empty());
        };

        match message.content().0 {
            tdlib::enums::MessageContent::MessageGiveaway(data) => {
                let parameters = data.parameters;
                imp.emoji_label.set_label("🎁");
                imp.title_label.set_label(&gettext("Giveaway Prizes"));
                imp.prize_label.set_label(&prize_text(
                    &strings::giveaway_prize_text(&data.prize, data.winner_count),
                    &parameters.prize_description,
                    data.winner_count,
                ));

                let chats = std::iter::once(parameters.boosted_chat_id)
                    .chain(parameters.additional_chat_ids.iter().copied())
                    .filter_map(chat_title)
                    .collect::<Vec<_>>();
                imp.participants_heading.set_label(&gettext("Participants"));
                imp.participants_label.set_label(&participants_text(
                    parameters.only_new_members,
                    &chats,
                    &parameters.country_codes,
                ));

                imp.date_heading
                    .set_label(&gettext("Winners Selection Date"));
                imp.date_label.set_label(&strings::format_date_time(
                    parameters.winners_selection_date,
                ));
                set_footer(&if parameters.has_public_winners {
                    gettext("The list of winners will be public")
                } else {
                    String::new()
                });
            }
            tdlib::enums::MessageContent::MessageGiveawayWinners(data) => {
                imp.emoji_label.set_label("🎉");
                imp.title_label.set_label(&strings::giveaway_winners_title(
                    data.winner_count,
                    data.was_refunded,
                ));
                imp.prize_label.set_label(&prize_text(
                    &strings::giveaway_prize_text(&data.prize, data.winner_count),
                    &data.prize_description,
                    data.winner_count,
                ));

                let names = data
                    .winner_user_ids
                    .iter()
                    .take(MAX_LISTED_WINNERS)
                    .map(|id| strings::user_display_name(&session.user_or_fetch(*id), true))
                    .collect::<Vec<_>>();
                imp.participants_heading.set_label(&gettext("Winners"));
                imp.participants_label
                    .set_label(&winners_text(&names, data.winner_count));

                imp.date_heading.set_label(&gettext("Winners Selected"));
                imp.date_label.set_label(&strings::format_date_time(
                    data.actual_winners_selection_date,
                ));

                let mut footer = Vec::new();
                if let Some(title) = chat_title(data.boosted_chat_id) {
                    footer.push(gettext_f("Giveaway by {chat}", &[("chat", &title)]));
                }
                if data.unclaimed_prize_count > 0 {
                    footer.push(ngettext_f(
                        "{count} prize was not distributed",
                        "{count} prizes were not distributed",
                        data.unclaimed_prize_count as u32,
                        &[("count", &data.unclaimed_prize_count.to_string())],
                    ));
                }
                set_footer(&footer.join("\n"));
            }
            _ => {}
        }
    }
}

/// The prize line, with the organizer's additional prize ("5 × a T-shirt")
/// when one was announced.
fn prize_text(prize: &str, description: &str, winner_count: i32) -> String {
    if description.is_empty() {
        prize.to_string()
    } else {
        format!("{winner_count} × {description}\n{prize}")
    }
}

fn participants_text(only_new_members: bool, chats: &[String], country_codes: &[String]) -> String {
    let mut text = if only_new_members {
        ngettext_f(
            "All users who join this chat after the giveaway started:",
            "All users who join these chats after the giveaway started:",
            chats.len() as u32,
            &[],
        )
    } else {
        ngettext_f(
            "All subscribers of this chat:",
            "All subscribers of these chats:",
            chats.len() as u32,
            &[],
        )
    };
    for chat in chats {
        text.push('\n');
        text.push_str(chat);
    }
    if !country_codes.is_empty() {
        text.push('\n');
        text.push_str(&gettext_f(
            "from {countries}",
            &[("countries", &country_codes.join(", "))],
        ));
    }
    text
}

/// The listed winners, then how many more there are than names shown.
fn winners_text(names: &[String], winner_count: i32) -> String {
    let more = (winner_count.max(0) as usize).saturating_sub(names.len());
    let mut text = names.join("\n");
    if more > 0 {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&ngettext_f(
            "and {count} more",
            "and {count} more",
            more as u32,
            &[("count", &more.to_string())],
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prize_line_includes_the_additional_prize() {
        assert_eq!(prize_text("5 Stars", "", 3), "5 Stars");
        assert_eq!(prize_text("5 Stars", "T-shirt", 3), "3 × T-shirt\n5 Stars");
    }

    #[test]
    fn participants_list_chats_and_countries() {
        assert_eq!(
            participants_text(false, &["News".into()], &[]),
            "All subscribers of this chat:\nNews"
        );
        assert_eq!(
            participants_text(
                true,
                &["News".into(), "Chat".into()],
                &["DE".into(), "FR".into()]
            ),
            "All users who join these chats after the giveaway started:\nNews\nChat\nfrom DE, FR"
        );
    }

    #[test]
    fn winners_beyond_the_listed_ones_are_counted() {
        assert_eq!(winners_text(&["Ann".into(), "Bob".into()], 2), "Ann\nBob");
        assert_eq!(
            winners_text(&["Ann".into(), "Bob".into()], 5),
            "Ann\nBob\nand 3 more"
        );
        assert_eq!(winners_text(&[], 4), "and 4 more");
    }
}

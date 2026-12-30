use std::cell::RefCell;
use std::collections::HashSet;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::base::MessageHandler;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::ui::session::content::passive_links;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/poll.ui")]
    #[properties(wrapper_type = super::MessagePoll)]
    pub(crate) struct MessagePoll {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) question_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) options_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) votes_label: TemplateChild<gtk::Label>,
        // Options selected but not yet submitted, for multiple-answer polls.
        pub(super) selected: RefCell<HashSet<i32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessagePoll {
        const NAME: &'static str = "PaplMessagePoll";
        type Type = super::MessagePoll;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessagePoll {
        fn constructed(&self) {
            self.parent_constructed();
            // Its text can have links: a finger must still scroll from it.
            passive_links::install(&self.question_label);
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

    impl MessagePoll {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }

    impl WidgetImpl for MessagePoll {}
    impl ui::MessageBaseImpl for MessagePoll {}
}

/// How the options of a poll are drawn and what a click on one does.
#[derive(Clone, Copy)]
struct OptionMode {
    show_results: bool,
    allow_multiple: bool,
    can_get_voters: bool,
}

glib::wrapper! {
    pub(crate) struct MessagePoll(ObjectSubclass<imp::MessagePoll>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessagePoll {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.selected.borrow_mut().clear();

        imp.message_bubble.update_from_message(message, true);

        // Re-render when the poll updates (e.g. someone else votes).
        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_poll(message);
            }
        ));
        imp.handler.set(message, handler_id);

        self.update_poll(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessagePoll {
    fn update_poll(&self, message: &model::Message) {
        let imp = self.imp();

        let tdlib::enums::MessageContent::MessagePoll(data) = message.content().0 else {
            return;
        };
        let can_add_option = data.can_add_option;
        let poll = data.poll;
        // Non-anonymous polls with visible results list who chose what.
        let can_get_voters = poll.can_get_voters;

        // `parse_formatted_text` yields Pango markup (escaped text plus tags).
        imp.question_label
            .set_markup(&utils::parse_formatted_text(poll.question));

        imp.votes_label.set_label(&if poll.total_voter_count == 0 {
            gettext("No votes yet")
        } else {
            ngettext_f(
                "{count} vote",
                "{count} votes",
                poll.total_voter_count as u32,
                &[("count", &poll.total_voter_count.to_string())],
            )
        });

        // Show results once the user has voted or the poll is closed.
        let has_voted = poll.options.iter().any(|option| option.is_chosen);
        let is_closed = poll.is_closed;
        let show_results = is_closed || has_voted;

        // `quiz_correct` is `None` for a regular poll, `Some(correct options)` for a quiz.
        let (allow_multiple, quiz_correct) = match &poll.r#type {
            tdlib::enums::PollType::Regular => (poll.allows_multiple_answers, None),
            tdlib::enums::PollType::Quiz(quiz) => (false, Some(quiz.correct_option_ids.clone())),
        };

        // A stale selection can't apply once results are shown.
        if show_results {
            imp.selected.borrow_mut().clear();
        }

        // Rebuild the option rows.
        while let Some(child) = imp.options_box.first_child() {
            imp.options_box.remove(&child);
        }

        for (index, option) in poll.options.into_iter().enumerate() {
            let row = self.build_option(
                message,
                index as i32,
                &option,
                OptionMode {
                    show_results,
                    allow_multiple,
                    can_get_voters,
                },
                quiz_correct.as_deref(),
            );
            imp.options_box.append(&row);
        }

        // Polls that accept options from voters (`messagePoll.can_add_option`).
        if can_add_option && !is_closed {
            let add_button = gtk::Button::builder()
                .label(gettext("Add an Option"))
                .halign(gtk::Align::Center)
                .build();
            add_button.add_css_class("poll-vote");
            add_button.connect_clicked(clone!(
                #[weak]
                message,
                move |button| {
                    let button = button.clone();
                    utils::spawn(async move {
                        add_poll_option(&button, &message).await;
                    });
                }
            ));
            imp.options_box.append(&add_button);
        }

        // Multiple-answer polls accumulate a selection and submit it with one button.
        if allow_multiple && !show_results {
            let vote_button = gtk::Button::builder()
                .label(gettext("Vote"))
                .halign(gtk::Align::Center)
                .build();
            vote_button.add_css_class("poll-vote");
            vote_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                message,
                move |_| {
                    let selected: Vec<i32> = obj.imp().selected.borrow().iter().copied().collect();
                    if selected.is_empty() {
                        utils::show_toast(&obj, gettext("Select at least one option"));
                        return;
                    }
                    obj.submit_answer(&message, selected);
                }
            ));
            imp.options_box.append(&vote_button);
        }

        // A regular (non-quiz) poll the user has voted on but that isn't closed can be
        // un-voted by submitting an empty answer.
        if quiz_correct.is_none() && !is_closed && has_voted {
            let retract_button = gtk::Button::builder()
                .label(gettext("Retract Vote"))
                .halign(gtk::Align::Center)
                .build();
            retract_button.add_css_class("poll-vote");
            retract_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                message,
                move |_| obj.submit_answer(&message, vec![])
            ));
            imp.options_box.append(&retract_button);
        }
    }

    fn build_option(
        &self,
        message: &model::Message,
        index: i32,
        option: &tdlib::types::PollOption,
        mode: OptionMode,
        quiz_correct: Option<&[i32]>,
    ) -> gtk::Widget {
        let OptionMode {
            show_results,
            allow_multiple,
            can_get_voters,
        } = mode;
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .build();

        let top = gtk::Box::builder().spacing(6).build();
        let text = gtk::Label::builder()
            .label(utils::parse_formatted_text(option.text.clone()))
            .use_markup(true)
            .xalign(0.0)
            .wrap(true)
            .hexpand(true)
            .build();
        passive_links::install(&text);
        top.append(&text);

        if show_results {
            top.append(
                &gtk::Label::builder()
                    .label(format!("{}%", option.vote_percentage))
                    .css_classes(["dim-label", "numeric"])
                    .build(),
            );
        }
        content.append(&top);

        if show_results {
            let bar = gtk::ProgressBar::new();
            bar.set_fraction(option.vote_percentage as f64 / 100.0);
            // In a quiz, mark the correct answer, and a wrong chosen answer; otherwise
            // just highlight the user's own choices.
            if quiz_correct.is_some_and(|correct| correct.contains(&index)) {
                bar.add_css_class("success");
            } else if option.is_chosen && quiz_correct.is_some() {
                bar.add_css_class("error");
            } else if option.is_chosen {
                bar.add_css_class("accent");
            }
            content.append(&bar);
        }

        // Multiple-answer polls toggle a selection; single-answer polls and quizzes
        // submit immediately on click.
        if allow_multiple && !show_results {
            let button = gtk::ToggleButton::builder().child(&content).build();
            button.add_css_class("poll-option");
            button.set_active(self.imp().selected.borrow().contains(&index));
            button.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |button| {
                    let mut selected = obj.imp().selected.borrow_mut();
                    if button.is_active() {
                        selected.insert(index);
                    } else {
                        selected.remove(&index);
                    }
                }
            ));
            return button.upcast();
        }

        let button = gtk::Button::builder()
            .child(&content)
            .has_frame(false)
            .build();
        button.add_css_class("poll-option");

        // With results shown, an option of a non-anonymous poll opens the
        // list of its voters instead of voting.
        if show_results {
            let has_voters = can_get_voters && option.voter_count > 0;
            // Not `set_sensitive(false)`: that greys out the option text
            // and the percentage, which are the results the reader came for
            // (every option of an anonymous poll or a quiz).
            button.set_can_target(has_voters);
            button.set_focusable(has_voters);
            if has_voters {
                button.set_tooltip_text(Some(&gettext("Show who voted")));
                let option_text = option.text.text.clone();
                let voter_count = option.voter_count;
                button.connect_clicked(clone!(
                    #[weak]
                    message,
                    move |button| {
                        present_voters(button, &message, index, &option_text, voter_count)
                    }
                ));
            }
            return button.upcast();
        }

        button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            message,
            move |_| {
                obj.submit_answer(&message, vec![index]);
            }
        ));

        button.upcast()
    }

    fn submit_answer(&self, message: &model::Message, option_ids: Vec<i32>) {
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let message_id = message.id();
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::set_poll_answer(chat_id, message_id, option_ids, client_id).await
            {
                log::warn!("Failed to answer a poll: {e:?}");
            }
        });
    }
}

/// How many voters one `getPollVoters` request asks for (the schema's cap).
const VOTERS_PAGE: i32 = 50;

/// Opens the list of who chose option `option_id` (`getPollVoters`), loaded
/// page by page.
fn present_voters(
    parent: &impl IsA<gtk::Widget>,
    message: &model::Message,
    option_id: i32,
    option_text: &str,
    voter_count: i32,
) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let more_button = gtk::Button::builder()
        .label(gettext("Show More"))
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .visible(false)
        .build();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .width_request(24)
        .height_request(24)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(
        &gtk::Label::builder()
            .label(option_text)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .css_classes(["heading"])
            .build(),
    );
    content.append(&list);
    content.append(&spinner);
    content.append(&more_button);

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&adw::Clamp::builder().child(&content).build())
            .build(),
    ));
    let dialog = adw::Dialog::builder()
        .title(ngettext_f(
            "{count} vote",
            "{count} votes",
            voter_count as u32,
            &[("count", &voter_count.to_string())],
        ))
        .content_width(360)
        .child(&toolbar)
        .build();

    let load_more = {
        let message = message.downgrade();
        let (list, more_button, spinner) = (list.clone(), more_button.clone(), spinner.clone());
        let dialog = dialog.downgrade();
        std::rc::Rc::new(move || {
            let Some(message) = message.upgrade() else {
                return;
            };
            let (list, more_button, spinner) = (list.clone(), more_button.clone(), spinner.clone());
            let dialog = dialog.clone();
            more_button.set_visible(false);
            spinner.set_visible(true);
            utils::spawn(async move {
                let chat = message.chat_();
                let session = chat.session_();
                let offset = list.observe_children().n_items() as i32;
                let result = tdlib::functions::get_poll_voters(
                    chat.id(),
                    message.id(),
                    option_id,
                    offset,
                    VOTERS_PAGE,
                    session.client_().id(),
                )
                .await;
                spinner.set_visible(false);
                match result {
                    Ok(tdlib::enums::PollVoters::PollVoters(voters)) => {
                        let received = voters.voters.len() as i32;
                        for voter in voters.voters {
                            list.append(&voter_row(&session, &voter, dialog.clone()));
                        }
                        more_button
                            .set_visible(received > 0 && offset + received < voters.total_count);
                    }
                    Err(e) => {
                        log::warn!("getPollVoters failed: {e:?}");
                        if let Some(dialog) = dialog.upgrade() {
                            utils::show_toast(&dialog, e.message);
                        }
                    }
                }
            });
        })
    };
    more_button.connect_clicked(clone!(
        #[strong]
        load_more,
        move |_| load_more()
    ));
    load_more();

    dialog.present(Some(parent));
}

fn voter_row(
    session: &model::ClientStateSession,
    voter: &tdlib::types::PollVoter,
    dialog: glib::WeakRef<adw::Dialog>,
) -> adw::ActionRow {
    use tdlib::enums::MessageSender;

    let (name, chat_id, avatar_item): (String, i64, Option<glib::Object>) = match &voter.voter_id {
        MessageSender::User(data) => {
            let user = session.user_or_fetch(data.user_id);
            (
                crate::strings::user_display_name(&user, true),
                data.user_id,
                Some(user.upcast()),
            )
        }
        MessageSender::Chat(data) => match session.try_chat(data.chat_id) {
            Some(chat) => (chat.title(), data.chat_id, Some(chat.upcast())),
            None => (gettext("Unknown chat"), data.chat_id, None),
        },
    };
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&name))
        .activatable(true)
        .build();
    if voter.date > 0 {
        row.set_subtitle(&crate::strings::format_date_time(voter.date));
    }
    let avatar = ui::Avatar::new();
    avatar.set_size(36);
    avatar.set_item(avatar_item);
    row.add_prefix(&avatar);
    row.connect_activated(move |row| {
        if let Some(session) = utils::ancestor::<_, ui::Session>(row) {
            session.select_chat_with_return(chat_id);
        }
        if let Some(dialog) = dialog.upgrade() {
            dialog.close();
        }
    });
    row
}

/// Asks for the text of a new option and adds it (`addPollOption`).
async fn add_poll_option(parent: &gtk::Button, message: &model::Message) {
    let entry = gtk::Entry::builder()
        .placeholder_text(gettext("Option"))
        .max_length(100)
        .activates_default(true)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Add an Option"))
        .extra_child(&entry)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("add", &gettext("_Add"))]);
    dialog.set_default_response(Some("add"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);

    if dialog.choose_future(Some(parent)).await != "add" {
        return;
    }
    let text = entry.text().trim().to_owned();
    if text.is_empty() {
        return;
    }
    let chat = message.chat_();
    let option = tdlib::types::InputPollOption {
        text: tdlib::types::FormattedText {
            text,
            entities: Vec::new(),
        },
        media: None,
    };
    if let Err(e) = tdlib::functions::add_poll_option(
        chat.id(),
        message.id(),
        option,
        chat.session_().client_().id(),
    )
    .await
    {
        log::warn!("addPollOption failed: {e:?}");
        utils::show_toast(parent, e.message);
    }
}

use gettextrs::gettext;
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
use crate::ui::session::content::passive_links;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/checklist.ui")]
    #[properties(wrapper_type = super::MessageChecklist)]
    pub(crate) struct MessageChecklist {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) kind_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) tasks_box: TemplateChild<gtk::Box>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageChecklist {
        const NAME: &'static str = "PaplMessageChecklist";
        type Type = super::MessageChecklist;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageChecklist {
        fn constructed(&self) {
            self.parent_constructed();
            // Its text can have links: a finger must still scroll from it.
            passive_links::install(&self.title_label);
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

    impl WidgetImpl for MessageChecklist {}
    impl ui::MessageBaseImpl for MessageChecklist {}

    #[gtk::template_callbacks]
    impl MessageChecklist {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageChecklist(ObjectSubclass<imp::MessageChecklist>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageChecklist {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.message_bubble.update_from_message(message, false);
        imp.message_bubble.add_message_label_class("caption");
        imp.message_bubble.add_message_label_class("dim-label");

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

impl MessageChecklist {
    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageChecklist(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();
        let list = data.list;
        let session = message.chat_().session_();

        imp.title_label
            .set_markup(&utils::parse_formatted_text(list.title));
        imp.kind_label
            .set_label(&if list.others_can_mark_tasks_as_done {
                gettext("Group Checklist")
            } else {
                gettext("Checklist")
            });

        // Rebuilt on every content update: TDLib reports a toggled task by
        // resending the whole list.
        while let Some(child) = imp.tasks_box.first_child() {
            imp.tasks_box.remove(&child);
        }
        let total = list.tasks.len();
        let mut done = 0;
        for task in list.tasks {
            let is_done = task.completed_by.is_some() || task.completion_date != 0;
            if is_done {
                done += 1;
            }

            let check = gtk::CheckButton::builder()
                .active(is_done)
                .sensitive(list.can_mark_tasks_as_done)
                .valign(gtk::Align::Start)
                .build();
            let label = gtk::Label::builder()
                .label(utils::parse_formatted_text(task.text))
                .use_markup(true)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.0)
                .hexpand(true)
                .build();
            passive_links::install(&label);
            if is_done {
                label.add_css_class("dim-label");
            }
            let text_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
            text_box.set_valign(gtk::Align::Center);
            text_box.append(&label);
            // Group checklists say who ticked a task off.
            if list.others_can_mark_tasks_as_done
                && let Some(completed_by) = task.completed_by.as_ref()
            {
                let name = strings::message_sender(
                    &model::MessageSender::new(&session, completed_by),
                    true,
                );
                let by = gtk::Label::builder()
                    .label(gettext_f("Completed by {name}", &[("name", &name)]))
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["dim-label", "caption"])
                    .build();
                text_box.append(&by);
            }

            // Connected after `active` is set, so building the row never
            // reports a toggle.
            let task_id = task.id;
            check.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |check| obj.mark_task(task_id, check.is_active())
            ));

            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            row.append(&check);
            row.append(&text_box);
            imp.tasks_box.append(&row);
        }

        imp.message_bubble.set_label(progress_text(done, total));
    }

    fn mark_task(&self, task_id: i32, is_done: bool) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let chat_id = message.chat_().id();
        let message_id = message.id();
        let client_id = message.chat_().session_().client_().id();
        let (done, not_done) = if is_done {
            (vec![task_id], Vec::new())
        } else {
            (Vec::new(), vec![task_id])
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = tdlib::functions::mark_checklist_tasks_as_done(
                    chat_id, message_id, done, not_done, client_id,
                )
                .await
                {
                    log::warn!("Failed to mark a checklist task: {e:?}");
                    utils::show_toast(&obj, e.message);
                    // Put the check mark back to what TDLib has.
                    if let Some(current) = obj.imp().message.upgrade()
                        && current.id() == message_id
                    {
                        obj.update_row(&current);
                    }
                }
            }
        ));
    }
}

fn progress_text(done: usize, total: usize) -> String {
    gettext_f(
        "{done} of {total} completed",
        &[("done", &done.to_string()), ("total", &total.to_string())],
    )
}

#[cfg(test)]
mod tests {
    use super::progress_text;

    #[test]
    fn progress_counts_done_tasks() {
        assert_eq!(progress_text(0, 3), "0 of 3 completed");
        assert_eq!(progress_text(3, 3), "3 of 3 completed");
    }
}

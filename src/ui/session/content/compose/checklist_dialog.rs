//! "New Checklist" dialog → `inputMessageChecklist`.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::GrowingRows;
use super::form_dialog;
use super::plain;

/// Most tasks the dialog offers (the default `checklist_task_count_max`).
pub(crate) const CHECKLIST_MAX_TASKS: usize = 30;
const TITLE_MAX_LENGTH: i32 = 255;
const TASK_MAX_LENGTH: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChecklistError {
    NoTitle,
    NoTasks,
}

/// Builds the checklist from the dialog's rows: blank tasks are dropped and
/// the rest numbered from 1 (task identifiers must be positive and unique).
pub(crate) fn build_checklist(
    title: &str,
    tasks: &[String],
    others_can_add_tasks: bool,
    others_can_mark_tasks_as_done: bool,
) -> Result<tdlib::types::InputChecklist, ChecklistError> {
    let title = title.trim();
    if title.is_empty() {
        return Err(ChecklistError::NoTitle);
    }
    let tasks: Vec<tdlib::types::InputChecklistTask> = tasks
        .iter()
        .map(|task| task.trim())
        .filter(|task| !task.is_empty())
        .take(CHECKLIST_MAX_TASKS)
        .enumerate()
        .map(|(index, task)| tdlib::types::InputChecklistTask {
            id: index as i32 + 1,
            text: plain(task),
        })
        .collect();
    if tasks.is_empty() {
        return Err(ChecklistError::NoTasks);
    }
    Ok(tdlib::types::InputChecklist {
        title: plain(title),
        tasks,
        others_can_add_tasks,
        others_can_mark_tasks_as_done,
    })
}

pub(crate) fn present(
    parent: &impl IsA<gtk::Widget>,
    on_send: impl Fn(tdlib::enums::InputMessageContent) + 'static,
) {
    let form = form_dialog(&gettext("New Checklist"), &gettext("_Send"));

    let title_group = adw::PreferencesGroup::new();
    let title = adw::EntryRow::builder()
        .title(gettext("Title"))
        .max_length(TITLE_MAX_LENGTH)
        .build();
    title_group.add(&title);
    form.page.add(&title_group);

    let tasks_group = adw::PreferencesGroup::builder()
        .title(gettext("Tasks"))
        .build();
    let rows = GrowingRows::new(
        &tasks_group,
        &gettext("Task"),
        1,
        CHECKLIST_MAX_TASKS,
        TASK_MAX_LENGTH,
    );
    form.page.add(&tasks_group);

    let settings = adw::PreferencesGroup::new();
    let can_add = adw::SwitchRow::builder()
        .title(gettext("Others Can Add Tasks"))
        .build();
    let can_mark = adw::SwitchRow::builder()
        .title(gettext("Others Can Mark Tasks as Done"))
        .active(true)
        .build();
    settings.add(&can_add);
    settings.add(&can_mark);
    form.page.add(&settings);

    let dialog = form.dialog.clone();
    let toasts = form.toasts.clone();
    form.accept.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        title,
        #[weak]
        can_add,
        #[weak]
        can_mark,
        #[strong]
        rows,
        move |_| {
            match build_checklist(
                &title.text(),
                &rows.texts(),
                can_add.is_active(),
                can_mark.is_active(),
            ) {
                Ok(checklist) => {
                    on_send(tdlib::enums::InputMessageContent::InputMessageChecklist(
                        tdlib::types::InputMessageChecklist { checklist },
                    ));
                    dialog.close();
                }
                Err(ChecklistError::NoTitle) => {
                    toasts.add_toast(adw::Toast::new(&gettext("Enter a title")))
                }
                Err(ChecklistError::NoTasks) => {
                    toasts.add_toast(adw::Toast::new(&gettext("Add at least one task")))
                }
            }
        }
    ));

    form.dialog.present(Some(parent));
    title.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_trimmed_and_numbered_from_one() {
        let tasks = vec![
            String::from(" Milk "),
            String::new(),
            String::from("Bread"),
        ];
        let checklist = build_checklist(" Shopping ", &tasks, true, false).unwrap();
        assert_eq!(checklist.title.text, "Shopping");
        assert_eq!(checklist.tasks.len(), 2);
        assert_eq!(checklist.tasks[0].id, 1);
        assert_eq!(checklist.tasks[0].text.text, "Milk");
        assert_eq!(checklist.tasks[1].id, 2);
        assert_eq!(checklist.tasks[1].text.text, "Bread");
        assert!(checklist.others_can_add_tasks);
        assert!(!checklist.others_can_mark_tasks_as_done);
    }

    #[test]
    fn title_and_one_task_are_required() {
        let tasks = vec![String::from("x")];
        assert_eq!(
            build_checklist("  ", &tasks, false, false),
            Err(ChecklistError::NoTitle)
        );
        assert_eq!(
            build_checklist("t", &[String::from(" ")], false, false),
            Err(ChecklistError::NoTasks)
        );
    }

    #[test]
    fn tasks_are_capped() {
        let tasks: Vec<String> = (0..40).map(|i| i.to_string()).collect();
        let checklist = build_checklist("t", &tasks, false, false).unwrap();
        assert_eq!(checklist.tasks.len(), CHECKLIST_MAX_TASKS);
        assert_eq!(checklist.tasks.last().unwrap().id, 30);
    }
}

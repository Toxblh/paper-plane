use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::DynamicRows;
use super::show_error;
use crate::model;
use crate::ui;
use crate::ui::session::sidebar::ChatFolderEditWindow;
use crate::ui::session::sidebar::NEW_CHAT_FOLDER_ID;
use crate::utils;

settings_page! {
    /// The chat folders: create, edit, add a recommended one.
    FoldersPage,
    "PaplSettingsFoldersPage",
    "/io/github/toxblh/strizh/ui/session/settings/folders_page.ui",
    children {
        create_row: adw::ButtonRow,
        folders_group: adw::PreferencesGroup,
        recommended_group: adw::PreferencesGroup,
    }
    state {
        folder_rows: DynamicRows,
        recommended_rows: DynamicRows,
        /// The folder list and the handler that keeps the rows current.
        list_handler: RefCell<Option<(model::ChatFolderList, glib::SignalHandlerId)>>,
    }
}

impl FoldersPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.create_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| obj.open_editor(NEW_CHAT_FOLDER_ID)
        ));

        // TDLib announces created, edited and removed folders through the
        // session's folder list; follow it while the page exists.
        let folder_list = obj.model().chat_folder_list();
        let handler = folder_list.connect_items_changed(clone!(
            #[weak]
            obj,
            move |_, _, _, _| {
                obj.show_folders();
                utils::spawn(clone!(
                    #[weak]
                    obj,
                    async move {
                        obj.load_recommended().await;
                    }
                ));
            }
        ));
        imp.list_handler.replace(Some((folder_list, handler)));
        obj.connect_destroy(|obj| {
            if let Some((folder_list, handler)) = obj.imp().list_handler.take() {
                folder_list.disconnect(handler);
            }
        });

        obj.show_folders();
        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load_recommended().await;
            }
        ));
        obj
    }

    fn open_editor(&self, chat_folder_id: i32) {
        let window = self.root().and_downcast::<gtk::Window>();
        ChatFolderEditWindow::new(window.as_ref(), self.session(), chat_folder_id).present();
    }

    fn show_folders(&self) {
        let imp = self.imp();
        let folder_list = self.model().chat_folder_list();

        imp.folder_rows.clear(&imp.folders_group);
        for chat_list in folder_list
            .upcast_ref::<gio::ListModel>()
            .iter::<model::ChatList>()
            .filter_map(Result::ok)
        {
            let Some(chat_folder_id) = chat_list.list_type().chat_folder_id() else {
                continue;
            };

            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&chat_list.title()))
                .activatable(true)
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("folder-symbolic"));
            row.add_suffix(&gtk::Image::from_icon_name("document-edit-symbolic"));
            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.open_editor(chat_folder_id)
            ));
            imp.folder_rows.add(&imp.folders_group, &row);
        }
        imp.folders_group.set_visible(imp.folder_rows.len() > 0);
    }

    async fn load_recommended(&self) {
        let imp = self.imp();

        let recommended =
            match tdlib::functions::get_recommended_chat_folders(self.client_id()).await {
                Ok(tdlib::enums::RecommendedChatFolders::RecommendedChatFolders(recommended)) => {
                    recommended.chat_folders
                }
                Err(e) => {
                    show_error(self, &gettext("Failed to load the recommended folders"), &e);
                    return;
                }
            };

        imp.recommended_rows.clear(&imp.recommended_group);
        for recommended_folder in recommended {
            let folder = recommended_folder.folder;

            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&folder.name.text.text))
                .subtitle(glib::markup_escape_text(&recommended_folder.description))
                .build();
            let add_button = gtk::Button::builder()
                .label(gettext("Add"))
                .valign(gtk::Align::Center)
                .build();
            add_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |button| {
                    button.set_sensitive(false);
                    let folder = folder.clone();
                    utils::spawn(async move {
                        // The folder list update refreshes both groups.
                        if let Err(e) =
                            tdlib::functions::create_chat_folder(folder, obj.client_id()).await
                        {
                            show_error(&obj, &gettext("Failed to create the folder"), &e);
                        }
                    });
                }
            ));
            row.add_suffix(&add_button);
            imp.recommended_rows.add(&imp.recommended_group, &row);
        }
        imp.recommended_group
            .set_visible(imp.recommended_rows.len() > 0);
    }
}

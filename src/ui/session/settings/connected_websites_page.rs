use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::DynamicRows;
use super::confirm_destructive;
use super::date_text;
use super::row_button;
use super::show_error;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

settings_page! {
    /// Websites the account is logged in to through Telegram.
    ConnectedWebsitesPage,
    "PaplSettingsConnectedWebsitesPage",
    "/io/github/toxblh/strizh/ui/session/settings/connected_websites_page.ui",
    children {
        websites_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
        disconnect_all_row: adw::ButtonRow,
    }
    state {
        rows: DynamicRows,
    }
}

impl ConnectedWebsitesPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);

        obj.imp().disconnect_all_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.disconnect_all().await;
                });
            }
        ));

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load().await;
            }
        ));
        obj
    }

    async fn load(&self) {
        let imp = self.imp();

        let websites = match tdlib::functions::get_connected_websites(self.client_id()).await {
            Ok(tdlib::enums::ConnectedWebsites::ConnectedWebsites(websites)) => websites.websites,
            Err(e) => {
                show_error(self, &gettext("Failed to load the websites"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the websites"));
                return;
            }
        };

        imp.rows.clear(&imp.websites_group);
        for website in &websites {
            let details: Vec<&str> = [
                website.browser.as_str(),
                website.platform.as_str(),
                website.location.as_str(),
            ]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect();
            let subtitle = format!(
                "{}\n{}",
                details.join(", "),
                gettext_f(
                    "Last active: {date}",
                    &[("date", &date_text(website.last_active_date))]
                )
            );

            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&website.domain_name))
                .subtitle(glib::markup_escape_text(&subtitle))
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("web-browser-symbolic"));

            let website_id = website.id;
            let button = row_button("edit-delete-symbolic", &gettext("Disconnect"));
            button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    utils::spawn(async move {
                        match tdlib::functions::disconnect_website(website_id, obj.client_id())
                            .await
                        {
                            Ok(()) => obj.load().await,
                            Err(e) => {
                                show_error(&obj, &gettext("Failed to disconnect the website"), &e)
                            }
                        }
                    });
                }
            ));
            row.add_suffix(&button);
            imp.rows.add(&imp.websites_group, &row);
        }

        imp.placeholder_row
            .set_title(&gettext("No connected websites"));
        imp.placeholder_row.set_visible(websites.is_empty());
        imp.disconnect_all_row.set_visible(!websites.is_empty());
    }

    async fn disconnect_all(&self) {
        if !confirm_destructive(
            self,
            &gettext("Disconnect All Websites?"),
            &gettext("You will be logged out of every website you opened with Telegram."),
            &gettext("_Disconnect"),
        )
        .await
        {
            return;
        }

        match tdlib::functions::disconnect_all_websites(self.client_id()).await {
            Ok(()) => self.load().await,
            Err(e) => show_error(self, &gettext("Failed to disconnect the websites"), &e),
        }
    }
}

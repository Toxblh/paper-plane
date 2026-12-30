use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::OptionValue;

use super::DynamicRows;
use super::show_error;
use crate::ui;
use crate::utils;

/// The localization target whose language packs are listed. TDLib has no
/// target for third-party desktop clients; the official desktop one has the
/// widest set of packs.
const LOCALIZATION_TARGET: &str = "tdesktop";

/// Official packs first, then by name; a stable order for the list.
pub(crate) fn sort_language_packs(packs: &mut [tdlib::types::LanguagePackInfo]) {
    packs.sort_by(|a, b| {
        b.is_official
            .cmp(&a.is_official)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}

async fn string_option(name: &str, client_id: i32) -> Result<String, tdlib::types::Error> {
    Ok(
        match tdlib::functions::get_option(name.to_string(), client_id).await? {
            OptionValue::String(data) => data.value,
            OptionValue::Empty | OptionValue::Boolean(_) | OptionValue::Integer(_) => String::new(),
        },
    )
}

async fn set_string_option(
    name: &str,
    value: &str,
    client_id: i32,
) -> Result<(), tdlib::types::Error> {
    tdlib::functions::set_option(
        name.to_string(),
        Some(OptionValue::String(tdlib::types::OptionValueString {
            value: value.to_string(),
        })),
        client_id,
    )
    .await
}

settings_page! {
    /// The Telegram language packs; the choice is stored and given to TDLib.
    LanguagePage,
    "PaplSettingsLanguagePage",
    "/io/github/toxblh/strizh/ui/session/settings/language_page.ui",
    children {
        current_row: adw::ActionRow,
        languages_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
    }
    state {
        rows: DynamicRows,
        packs: RefCell<Vec<tdlib::types::LanguagePackInfo>>,
        selected_id: RefCell<String>,
    }
}

impl LanguagePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);

        obj.imp().selected_id.replace(
            utils::PaperPlaneSettings::default()
                .string("language-pack-id")
                .into(),
        );

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load().await;
            }
        ));
        obj
    }

    /// TDLib only lists language packs once it knows the localization target.
    async fn ensure_localization_target(&self) -> Result<(), tdlib::types::Error> {
        let client_id = self.client_id();
        if string_option("localization_target", client_id)
            .await?
            .is_empty()
        {
            set_string_option("localization_target", LOCALIZATION_TARGET, client_id).await?;
        }
        Ok(())
    }

    async fn load(&self) {
        let imp = self.imp();

        let result = async {
            self.ensure_localization_target().await?;
            tdlib::functions::get_localization_target_info(false, self.client_id()).await
        }
        .await;

        let mut packs = match result {
            Ok(tdlib::enums::LocalizationTargetInfo::LocalizationTargetInfo(info)) => {
                info.language_packs
            }
            Err(e) => {
                show_error(self, &gettext("Failed to load the language packs"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the language packs"));
                return;
            }
        };
        sort_language_packs(&mut packs);

        // What TDLib uses wins over what was stored, if it is set.
        if let Ok(current) = string_option("language_pack_id", self.client_id()).await
            && !current.is_empty()
        {
            imp.selected_id.replace(current);
        }

        imp.packs.replace(packs);
        self.show();
    }

    fn show(&self) {
        let imp = self.imp();
        let selected_id = imp.selected_id.borrow().clone();
        let packs = imp.packs.borrow().clone();

        imp.rows.clear(&imp.languages_group);
        let mut current_name = None;
        for pack in &packs {
            let mut notes = vec![pack.name.clone()];
            if pack.is_beta {
                notes.push(gettext("Beta"));
            }
            if !pack.is_official {
                notes.push(gettext("Unofficial"));
            }
            if pack.total_string_count > 0 && pack.translated_string_count < pack.total_string_count
            {
                let percent = i64::from(pack.translated_string_count) * 100
                    / i64::from(pack.total_string_count);
                notes.push(format!("{percent}%"));
            }

            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&pack.native_name))
                .subtitle(glib::markup_escape_text(&notes.join(" · ")))
                .activatable(true)
                .build();
            if pack.id == selected_id {
                row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
                current_name = Some(pack.native_name.clone());
            }

            let pack_id = pack.id.clone();
            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let pack_id = pack_id.clone();
                    utils::spawn(async move {
                        obj.select(pack_id).await;
                    });
                }
            ));
            imp.rows.add(&imp.languages_group, &row);
        }

        imp.placeholder_row
            .set_title(&gettext("No language packs available"));
        imp.placeholder_row.set_visible(packs.is_empty());
        imp.current_row.set_subtitle(
            &current_name
                .or_else(|| (!selected_id.is_empty()).then(|| selected_id.clone()))
                .unwrap_or_else(|| gettext("Default")),
        );
    }

    async fn select(&self, pack_id: String) {
        if let Err(e) = set_string_option("language_pack_id", &pack_id, self.client_id()).await {
            show_error(self, &gettext("Failed to change the language pack"), &e);
            return;
        }

        if let Err(e) =
            utils::PaperPlaneSettings::default().set_string("language-pack-id", &pack_id)
        {
            log::warn!("Failed to store the language pack: {e}");
        }
        self.imp().selected_id.replace(pack_id);
        self.show();
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types::LanguagePackInfo;

    use super::*;

    fn pack(id: &str, name: &str, is_official: bool) -> LanguagePackInfo {
        LanguagePackInfo {
            id: id.to_string(),
            name: name.to_string(),
            is_official,
            ..Default::default()
        }
    }

    #[test]
    fn official_packs_come_first_then_by_name() {
        let mut packs = vec![
            pack("x-custom", "Aardvark", false),
            pack("ru", "Russian", true),
            pack("en", "english", true),
            pack("de", "German", true),
        ];
        sort_language_packs(&mut packs);
        let ids: Vec<&str> = packs.iter().map(|pack| pack.id.as_str()).collect();
        assert_eq!(ids, ["en", "de", "ru", "x-custom"]);
    }
}

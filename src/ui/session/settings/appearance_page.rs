use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use tdlib::enums::OptionValue;
use tdlib::enums::ReactionType;
use unicode_segmentation::UnicodeSegmentation;

use super::BackgroundsPage;
use super::push_page;
use super::show_error;
use crate::model;
use crate::ui;
use crate::ui::activity::PowerSavingMode;
use crate::utils;

/// The power saving modes in the order of the rows of their combo row.
const POWER_SAVING_MODES: [PowerSavingMode; 3] = [
    PowerSavingMode::Auto,
    PowerSavingMode::On,
    PowerSavingMode::Off,
];

/// The single emoji in `text`, if that is all there is: exactly one grapheme
/// cluster that is not plain text.
pub(crate) fn single_emoji(text: &str) -> Option<&str> {
    let text = text.trim();
    let mut graphemes = text.graphemes(true);
    let first = graphemes.next()?;
    if graphemes.next().is_some() || first.chars().all(|c| c.is_ascii() || c.is_alphanumeric()) {
        return None;
    }
    Some(first)
}

async fn bool_option(name: &str, client_id: i32) -> Result<bool, tdlib::types::Error> {
    Ok(
        match tdlib::functions::get_option(name.to_string(), client_id).await? {
            OptionValue::Boolean(data) => data.value,
            // An option that was never set reads as empty.
            OptionValue::Empty | OptionValue::Integer(_) | OptionValue::String(_) => false,
        },
    )
}

async fn set_bool_option(
    name: &str,
    value: bool,
    client_id: i32,
) -> Result<(), tdlib::types::Error> {
    tdlib::functions::set_option(
        name.to_string(),
        Some(OptionValue::Boolean(tdlib::types::OptionValueBoolean {
            value,
        })),
        client_id,
    )
    .await
}

settings_page! {
    /// Theme, message look, sticker behaviour and content options.
    AppearancePage,
    "PaplSettingsAppearancePage",
    "/io/github/toxblh/strizh/ui/session/settings/appearance_page.ui",
    children {
        follow_system_colors_row: adw::SwitchRow,
        dark_theme_row: adw::SwitchRow,
        text_size_row: adw::SpinRow,
        corner_radius_row: adw::SpinRow,
        background_row: adw::ActionRow,
        ctrl_enter_row: adw::SwitchRow,
        animated_emoji_row: adw::SwitchRow,
        loop_stickers_row: adw::SwitchRow,
        telegram_emoji_row: adw::SwitchRow,
        three_lines_row: adw::SwitchRow,
        default_reaction_row: adw::EntryRow,
        power_saving_row: adw::ComboRow,
        battery_threshold_row: adw::SpinRow,
        max_playing_row: adw::SpinRow,
        vertical_folders_row: adw::SwitchRow,
        sensitive_content_row: adw::SwitchRow,
    }
    state {}
}

impl AppearancePage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        obj.setup_color_scheme();
        obj.setup_stored_settings();
        obj.setup_account_settings();
        obj
    }

    fn setup_color_scheme(&self) {
        let imp = self.imp();
        let style_manager = adw::StyleManager::default();

        // Without system support there is nothing to follow.
        if style_manager.system_supports_color_schemes() {
            let follows = utils::PaperPlaneSettings::default().string("color-scheme") == "default";
            imp.follow_system_colors_row.set_active(follows);
        } else {
            imp.follow_system_colors_row.set_sensitive(false);
        }

        imp.follow_system_colors_row.connect_active_notify(|row| {
            let style_manager = adw::StyleManager::default();
            let settings = utils::PaperPlaneSettings::default();
            let (color_scheme, stored) = if row.is_active() {
                (adw::ColorScheme::PreferLight, "default")
            } else {
                (adw::ColorScheme::ForceLight, "light")
            };
            style_manager.set_color_scheme(color_scheme);
            if let Err(e) = settings.set_string("color-scheme", stored) {
                log::warn!("Failed to store the color scheme: {e}");
            }
        });

        let follow_row = &*imp.follow_system_colors_row;
        imp.dark_theme_row.connect_active_notify(clone!(
            #[weak]
            follow_row,
            move |row| {
                if follow_row.is_active() {
                    return;
                }
                let (color_scheme, stored) = if row.is_active() {
                    (adw::ColorScheme::ForceDark, "dark")
                } else {
                    (adw::ColorScheme::ForceLight, "light")
                };
                adw::StyleManager::default().set_color_scheme(color_scheme);
                if let Err(e) =
                    utils::PaperPlaneSettings::default().set_string("color-scheme", stored)
                {
                    log::warn!("Failed to store the color scheme: {e}");
                }
            }
        ));

        imp.follow_system_colors_row
            .bind_property("active", &*imp.dark_theme_row, "sensitive")
            .flags(glib::BindingFlags::SYNC_CREATE | glib::BindingFlags::INVERT_BOOLEAN)
            .build();
        style_manager
            .bind_property("dark", &*imp.dark_theme_row, "active")
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();
    }

    fn setup_stored_settings(&self) {
        let imp = self.imp();
        let settings = utils::PaperPlaneSettings::default();

        settings
            .bind("message-text-size", &*imp.text_size_row, "value")
            .build();
        settings
            .bind("message-corner-radius", &*imp.corner_radius_row, "value")
            .build();
        settings
            .bind("send-with-ctrl-enter", &*imp.ctrl_enter_row, "active")
            .build();
        settings
            .bind("loop-animated-stickers", &*imp.loop_stickers_row, "active")
            .build();
        settings
            .bind("telegram-emoji", &*imp.telegram_emoji_row, "active")
            .build();
        settings
            .bind("chat-list-three-lines", &*imp.three_lines_row, "active")
            .build();
        settings
            .bind("vertical-folders", &*imp.vertical_folders_row, "active")
            .build();
        settings
            .bind(
                "power-saving-battery-threshold",
                &*imp.battery_threshold_row,
                "value",
            )
            // The row's sensitivity follows another row.
            .flags(gio::SettingsBindFlags::DEFAULT | gio::SettingsBindFlags::NO_SENSITIVITY)
            .build();
        settings
            .bind("max-playing-videos", &*imp.max_playing_row, "value")
            .build();
        // The rows of the combo are in the order of `POWER_SAVING_MODES`.
        settings
            .bind("power-saving", &*imp.power_saving_row, "selected")
            .mapping(|value, _| {
                let mode = PowerSavingMode::from_setting(value.str()?);
                let index = POWER_SAVING_MODES.iter().position(|m| *m == mode)?;
                Some((index as u32).to_value())
            })
            .set_mapping(|value, _| {
                let index = value.get::<u32>().ok()? as usize;
                Some(POWER_SAVING_MODES.get(index)?.as_setting().to_variant())
            })
            .build();
        // The battery level only matters in automatic mode.
        imp.power_saving_row
            .bind_property("selected", &*imp.battery_threshold_row, "sensitive")
            .transform_to(|_, selected: u32| Some(selected == 0))
            .flags(glib::BindingFlags::SYNC_CREATE)
            .build();

        imp.background_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &BackgroundsPage::new(obj.session()))
        ));
    }

    fn setup_account_settings(&self) {
        let imp = self.imp();

        if let Some(model::BoxedReactionType(ReactionType::Emoji(reaction))) =
            self.model().default_reaction_type()
        {
            imp.default_reaction_row.set_text(&reaction.emoji);
        }
        imp.default_reaction_row.connect_apply(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                utils::spawn(async move {
                    obj.set_default_reaction().await;
                });
            }
        ));

        imp.animated_emoji_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let animated = row.is_active();
                utils::spawn(async move {
                    if let Err(e) =
                        set_bool_option("disable_animated_emoji", !animated, obj.client_id()).await
                    {
                        show_error(&obj, &gettext("Failed to change the setting"), &e);
                    }
                });
            }
        ));
        imp.sensitive_content_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let show = row.is_active();
                utils::spawn(async move {
                    if let Err(e) = set_bool_option(
                        "ignore_sensitive_content_restrictions",
                        show,
                        obj.client_id(),
                    )
                    .await
                    {
                        show_error(&obj, &gettext("Failed to change the setting"), &e);
                        obj.fill(|| obj.imp().sensitive_content_row.set_active(!show));
                    }
                });
            }
        ));

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.load_options().await;
            }
        ));
    }

    async fn load_options(&self) {
        let imp = self.imp();
        let client_id = self.client_id();

        match bool_option("disable_animated_emoji", client_id).await {
            Ok(disabled) => {
                self.fill(|| imp.animated_emoji_row.set_active(!disabled));
                imp.animated_emoji_row.set_sensitive(true);
            }
            Err(e) => log::warn!("Failed to read disable_animated_emoji: {e:?}"),
        }

        // The server decides whether the account may turn the filter off.
        let can_ignore = bool_option("can_ignore_sensitive_content_restrictions", client_id)
            .await
            .unwrap_or(false);
        match bool_option("ignore_sensitive_content_restrictions", client_id).await {
            Ok(ignored) => {
                self.fill(|| imp.sensitive_content_row.set_active(ignored));
                imp.sensitive_content_row.set_sensitive(can_ignore);
            }
            Err(e) => log::warn!("Failed to read ignore_sensitive_content_restrictions: {e:?}"),
        }
    }

    async fn set_default_reaction(&self) {
        let text = self.imp().default_reaction_row.text();
        let Some(emoji) = single_emoji(&text) else {
            utils::show_toast(self, gettext("Enter exactly one emoji"));
            return;
        };

        let result = tdlib::functions::set_default_reaction_type(
            ReactionType::Emoji(tdlib::types::ReactionTypeEmoji {
                emoji: emoji.to_string(),
            }),
            self.client_id(),
        )
        .await;
        match result {
            Ok(()) => utils::show_toast(self, gettext("The quick reaction was changed")),
            Err(e) => show_error(self, &gettext("Failed to change the quick reaction"), &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::single_emoji;

    #[test]
    fn one_emoji_is_accepted() {
        assert_eq!(single_emoji("👍"), Some("👍"));
        assert_eq!(single_emoji("  ❤️ "), Some("❤️"));
        // Sequences joined into one grapheme are one emoji.
        assert_eq!(single_emoji("👨‍👩‍👧"), Some("👨‍👩‍👧"));
        assert_eq!(single_emoji("👍🏽"), Some("👍🏽"));
    }

    #[test]
    fn text_and_several_emoji_are_rejected() {
        assert_eq!(single_emoji(""), None);
        assert_eq!(single_emoji("a"), None);
        assert_eq!(single_emoji("ж"), None);
        assert_eq!(single_emoji("7"), None);
        assert_eq!(single_emoji("👍👍"), None);
        assert_eq!(single_emoji("👍 ok"), None);
    }
}

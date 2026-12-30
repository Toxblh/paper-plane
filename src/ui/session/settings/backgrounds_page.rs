use std::cell::Cell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::BackgroundFill;
use tdlib::enums::BackgroundType;

use super::DynamicRows;
use super::show_error;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

/// The colors of a fill as RGB triples in 0..=1, in gradient order.
pub(crate) fn fill_colors(fill: &BackgroundFill) -> Vec<(f64, f64, f64)> {
    fn rgb(color: i32) -> (f64, f64, f64) {
        let channel = |shift: i32| f64::from((color >> shift) & 0xff) / 255.0;
        (channel(16), channel(8), channel(0))
    }

    match fill {
        BackgroundFill::Solid(data) => vec![rgb(data.color)],
        BackgroundFill::Gradient(data) => vec![rgb(data.top_color), rgb(data.bottom_color)],
        BackgroundFill::FreeformGradient(data) => data.colors.iter().copied().map(rgb).collect(),
    }
}

/// The fill of a background type, if it has one.
fn type_fill(background_type: &BackgroundType) -> Option<&BackgroundFill> {
    match background_type {
        BackgroundType::Pattern(data) => Some(&data.fill),
        BackgroundType::Fill(data) => Some(&data.fill),
        BackgroundType::Wallpaper(_) | BackgroundType::ChatTheme(_) => None,
    }
}

fn type_title(background_type: &BackgroundType) -> String {
    match background_type {
        BackgroundType::Wallpaper(_) => gettext("Wallpaper"),
        BackgroundType::Pattern(_) => gettext("Pattern"),
        BackgroundType::Fill(data) => match data.fill {
            BackgroundFill::Solid(_) => gettext("Solid Color"),
            BackgroundFill::Gradient(_) | BackgroundFill::FreeformGradient(_) => {
                gettext("Gradient")
            }
        },
        BackgroundType::ChatTheme(data) => {
            gettext_f("Chat Theme {name}", &[("name", &data.theme_name)])
        }
    }
}

/// A small preview of a fill: its colors side by side.
fn swatch(colors: Vec<(f64, f64, f64)>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(32)
        .content_height(32)
        .valign(gtk::Align::Center)
        .build();
    area.set_draw_func(move |_, cr, width, height| {
        if colors.is_empty() {
            return;
        }
        let stripe = f64::from(width) / colors.len() as f64;
        for (index, (red, green, blue)) in colors.iter().enumerate() {
            cr.set_source_rgb(*red, *green, *blue);
            cr.rectangle(index as f64 * stripe, 0.0, stripe, f64::from(height));
            // A failed fill only leaves the preview blank.
            _ = cr.fill();
        }
    });
    area
}

settings_page! {
    /// The installed chat backgrounds; choosing one makes it the default.
    BackgroundsPage,
    "PaplSettingsBackgroundsPage",
    "/io/github/toxblh/strizh/ui/session/settings/backgrounds_page.ui",
    children {
        theme_row: adw::ComboRow,
        reset_row: adw::ButtonRow,
        backgrounds_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
    }
    state {
        rows: DynamicRows,
        /// The background chosen on this page, to mark its row.
        selected_id: Cell<i64>,
    }
}

impl BackgroundsPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.theme_row
            .set_selected(u32::from(adw::StyleManager::default().is_dark()));
        imp.theme_row.connect_selected_notify(clone!(
            #[weak]
            obj,
            move |_| {
                obj.imp().selected_id.set(0);
                utils::spawn(async move {
                    obj.load().await;
                });
            }
        ));
        imp.reset_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.reset().await;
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

    fn for_dark_theme(&self) -> bool {
        self.imp().theme_row.selected() == 1
    }

    async fn load(&self) {
        let imp = self.imp();

        let backgrounds = match tdlib::functions::get_installed_backgrounds(
            self.for_dark_theme(),
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::Backgrounds::Backgrounds(backgrounds)) => backgrounds.backgrounds,
            Err(e) => {
                show_error(self, &gettext("Failed to load the backgrounds"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the backgrounds"));
                return;
            }
        };

        imp.rows.clear(&imp.backgrounds_group);
        for background in backgrounds {
            let mut notes = Vec::new();
            if background.is_default {
                notes.push(gettext("Built-in"));
            }
            if background.is_dark {
                notes.push(gettext("Dark"));
            }

            let row = adw::ActionRow::builder()
                .title(type_title(&background.r#type))
                .subtitle(notes.join(" · "))
                .use_markup(false)
                .activatable(true)
                .build();
            match type_fill(&background.r#type) {
                Some(fill) => row.add_prefix(&swatch(fill_colors(fill))),
                None => row.add_prefix(&gtk::Image::from_icon_name("image-x-generic-symbolic")),
            }
            if background.id == imp.selected_id.get() {
                row.add_suffix(&gtk::Image::from_icon_name("object-select-symbolic"));
            }

            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let background = background.clone();
                    utils::spawn(async move {
                        obj.select(background).await;
                    });
                }
            ));
            imp.rows.add(&imp.backgrounds_group, &row);
        }

        imp.placeholder_row
            .set_title(&gettext("No backgrounds installed"));
        imp.placeholder_row.set_visible(imp.rows.len() == 0);
    }

    async fn select(&self, background: tdlib::types::Background) {
        let result = tdlib::functions::set_default_background(
            Some(tdlib::enums::InputBackground::Remote(
                tdlib::types::InputBackgroundRemote {
                    background_id: background.id,
                },
            )),
            Some(background.r#type),
            self.for_dark_theme(),
            self.client_id(),
        )
        .await;

        match result {
            Ok(tdlib::enums::Background::Background(background)) => {
                self.imp().selected_id.set(background.id);
                utils::show_toast(self, gettext("The chat background was changed"));
                self.load().await;
            }
            Err(e) => show_error(self, &gettext("Failed to set the background"), &e),
        }
    }

    async fn reset(&self) {
        match tdlib::functions::delete_default_background(self.for_dark_theme(), self.client_id())
            .await
        {
            Ok(()) => {
                self.imp().selected_id.set(0);
                utils::show_toast(self, gettext("The default background is used"));
                self.load().await;
            }
            Err(e) => show_error(self, &gettext("Failed to reset the background"), &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types::BackgroundFillFreeformGradient;
    use tdlib::types::BackgroundFillGradient;
    use tdlib::types::BackgroundFillSolid;

    use super::*;

    #[test]
    fn colors_are_split_into_channels() {
        let solid = BackgroundFill::Solid(BackgroundFillSolid { color: 0xff8000 });
        assert_eq!(fill_colors(&solid), [(1.0, 128.0 / 255.0, 0.0)]);

        let gradient = BackgroundFill::Gradient(BackgroundFillGradient {
            top_color: 0x0000ff,
            bottom_color: 0x00ff00,
            rotation_angle: 0,
        });
        assert_eq!(fill_colors(&gradient), [(0.0, 0.0, 1.0), (0.0, 1.0, 0.0)]);

        let freeform = BackgroundFill::FreeformGradient(BackgroundFillFreeformGradient {
            colors: vec![0, 0xffffff, 0xff0000],
        });
        assert_eq!(fill_colors(&freeform).len(), 3);
    }

    #[test]
    fn the_alpha_byte_is_ignored() {
        let solid = BackgroundFill::Solid(BackgroundFillSolid {
            color: 0xff00_00ffu32 as i32,
        });
        assert_eq!(fill_colors(&solid), [(0.0, 0.0, 1.0)]);
    }
}

//! Cached "full info" of users and groups, plus the accent colour tables.
//!
//! TDLib only delivers `updateUserFullInfo` / `updateSupergroupFullInfo` /
//! `updateBasicGroupFullInfo` for objects whose full info was requested at
//! least once, so the profile pages call the `load_full_info` helpers below
//! and then stay current through the `full-info` property.

use gtk::glib;

use crate::model;

#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedUserFullInfo", nullable)]
pub(crate) struct BoxedUserFullInfo(pub(crate) tdlib::types::UserFullInfo);

#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedSupergroupFullInfo", nullable)]
pub(crate) struct BoxedSupergroupFullInfo(pub(crate) tdlib::types::SupergroupFullInfo);

#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedBasicGroupFullInfo", nullable)]
pub(crate) struct BoxedBasicGroupFullInfo(pub(crate) tdlib::types::BasicGroupFullInfo);

impl model::User {
    /// Requests the full info from TDLib and caches it on the user.
    pub(crate) async fn load_full_info(
        &self,
    ) -> Result<tdlib::types::UserFullInfo, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let tdlib::enums::UserFullInfo::UserFullInfo(info) =
            tdlib::functions::get_user_full_info(self.id(), client_id).await?;
        self.set_full_info(info.clone());
        Ok(info)
    }
}

impl model::Supergroup {
    /// Requests the full info from TDLib and caches it on the supergroup.
    pub(crate) async fn load_full_info(
        &self,
        client_id: i32,
    ) -> Result<tdlib::types::SupergroupFullInfo, tdlib::types::Error> {
        let tdlib::enums::SupergroupFullInfo::SupergroupFullInfo(info) =
            tdlib::functions::get_supergroup_full_info(self.id(), client_id).await?;
        self.set_full_info(info.clone());
        Ok(info)
    }
}

impl model::BasicGroup {
    /// Requests the full info from TDLib and caches it on the basic group.
    pub(crate) async fn load_full_info(
        &self,
        client_id: i32,
    ) -> Result<tdlib::types::BasicGroupFullInfo, tdlib::types::Error> {
        let tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info) =
            tdlib::functions::get_basic_group_full_info(self.id(), client_id).await?;
        self.set_full_info(info.clone());
        Ok(info)
    }
}

/// One selectable colour of a picker: its TDLib identifier and the RGB value
/// of the swatch for the current (light or dark) theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColorSwatch {
    pub(crate) id: i32,
    pub(crate) rgb: u32,
}

/// The seven accent colours every client knows without `updateAccentColors`
/// (red, orange, violet, green, cyan, blue, pink — identifiers 0 to 6).
pub(crate) const BUILT_IN_ACCENT_COLORS: [u32; 7] = [
    0xcc5049, 0xd67722, 0x955cdb, 0x40a920, 0x309eba, 0x368ad1, 0xc7508b,
];

/// Accent colour tables as announced by `updateAccentColors` and
/// `updateProfileAccentColors`.
#[derive(Debug, Default)]
pub(crate) struct AccentColorTable {
    accent: Vec<tdlib::types::AccentColor>,
    accent_available: Vec<i32>,
    profile: Vec<tdlib::types::ProfileAccentColor>,
    profile_available: Vec<i32>,
}

impl AccentColorTable {
    pub(crate) fn set_accent_colors(&mut self, update: tdlib::types::UpdateAccentColors) {
        self.accent = update.colors;
        self.accent_available = update.available_accent_color_ids;
    }

    pub(crate) fn set_profile_accent_colors(
        &mut self,
        update: tdlib::types::UpdateProfileAccentColors,
    ) {
        self.profile = update.colors;
        self.profile_available = update.available_accent_color_ids;
    }

    /// The name/reply accent colours a user may choose, in display order.
    /// Falls back to the seven built-in identifiers when TDLib has not sent
    /// the table.
    pub(crate) fn accent_swatches(&self, dark: bool) -> Vec<ColorSwatch> {
        let built_in = |id: i32| {
            BUILT_IN_ACCENT_COLORS
                .get(usize::try_from(id).ok()?)
                .copied()
        };

        if self.accent_available.is_empty() {
            return (0..BUILT_IN_ACCENT_COLORS.len() as i32)
                .filter_map(|id| Some(ColorSwatch { id, rgb: built_in(id)? }))
                .collect();
        }

        self.accent_available
            .iter()
            .filter_map(|&id| {
                let rgb = match self.accent.iter().find(|color| color.id == id) {
                    Some(color) => {
                        let colors = if dark {
                            &color.dark_theme_colors
                        } else {
                            &color.light_theme_colors
                        };
                        colors
                            .first()
                            .map(|rgb| *rgb as u32 & 0x00ff_ffff)
                            .or_else(|| built_in(color.built_in_accent_color_id))?
                    }
                    None => built_in(id)?,
                };
                Some(ColorSwatch { id, rgb })
            })
            .collect()
    }

    /// The profile background colours a user may choose, in display order.
    /// There are no built-in profile colours, so this is empty until TDLib
    /// has sent `updateProfileAccentColors`.
    pub(crate) fn profile_swatches(&self, dark: bool) -> Vec<ColorSwatch> {
        self.profile_available
            .iter()
            .filter_map(|&id| {
                let color = self.profile.iter().find(|color| color.id == id)?;
                let colors = if dark {
                    &color.dark_theme_colors
                } else {
                    &color.light_theme_colors
                };
                let rgb = colors
                    .background_colors
                    .first()
                    .or_else(|| colors.palette_colors.first())?;
                Some(ColorSwatch {
                    id,
                    rgb: *rgb as u32 & 0x00ff_ffff,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_swatches_fall_back_to_built_in() {
        let table = AccentColorTable::default();
        let swatches = table.accent_swatches(false);
        assert_eq!(swatches.len(), 7);
        assert_eq!(swatches[0], ColorSwatch { id: 0, rgb: 0xcc5049 });
        assert_eq!(swatches[6].id, 6);
        assert!(table.profile_swatches(false).is_empty());
    }

    #[test]
    fn accent_swatches_follow_the_announced_order_and_theme() {
        let mut table = AccentColorTable::default();
        table.set_accent_colors(tdlib::types::UpdateAccentColors {
            colors: vec![tdlib::types::AccentColor {
                id: 9,
                built_in_accent_color_id: 1,
                light_theme_colors: vec![0x112233],
                dark_theme_colors: vec![0x445566],
                min_channel_chat_boost_level: 0,
            }],
            available_accent_color_ids: vec![5, 9, 42],
        });

        // 42 is neither built in nor described, so it is skipped.
        assert_eq!(
            table.accent_swatches(false),
            vec![
                ColorSwatch { id: 5, rgb: 0x368ad1 },
                ColorSwatch { id: 9, rgb: 0x112233 },
            ]
        );
        assert_eq!(table.accent_swatches(true)[1].rgb, 0x445566);
    }

    #[test]
    fn profile_swatches_use_the_background_colour() {
        let colors = |background: i32| tdlib::types::ProfileAccentColors {
            palette_colors: vec![0x010101],
            background_colors: vec![background],
            story_colors: vec![],
        };
        let mut table = AccentColorTable::default();
        table.set_profile_accent_colors(tdlib::types::UpdateProfileAccentColors {
            colors: vec![tdlib::types::ProfileAccentColor {
                id: 3,
                light_theme_colors: colors(0xaabbcc),
                dark_theme_colors: colors(0x223344),
                min_supergroup_chat_boost_level: 0,
                min_channel_chat_boost_level: 0,
            }],
            available_accent_color_ids: vec![3],
        });

        assert_eq!(
            table.profile_swatches(false),
            vec![ColorSwatch { id: 3, rgb: 0xaabbcc }]
        );
        assert_eq!(table.profile_swatches(true)[0].rgb, 0x223344);
    }
}

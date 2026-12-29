//! Gifts: pure helpers over TDLib's gift types (regular and upgraded).

use gettextrs::gettext;
use tdlib::enums::SentGift;
use tdlib::enums::UpgradedGiftAttributeRarity;

use crate::i18n::gettext_f;

/// The sticker that represents a gift: the gift's own sticker, or the model
/// of an upgraded ("collectible") gift.
pub(crate) fn gift_sticker(gift: &SentGift) -> &tdlib::types::Sticker {
    match gift {
        SentGift::Regular(data) => &data.gift.sticker,
        SentGift::Upgraded(data) => &data.gift.model.sticker,
    }
}

/// "Plush Pepe #1234" for an upgraded gift, "Gift" for a regular one (regular
/// gifts carry no name in the schema).
pub(crate) fn gift_title(gift: &SentGift) -> String {
    match gift {
        SentGift::Regular(_) => gettext("Gift"),
        SentGift::Upgraded(data) => upgraded_gift_title(&data.gift.title, data.gift.number),
    }
}

/// "Title #number"; just the title when the gift has no number yet.
pub(crate) fn upgraded_gift_title(title: &str, number: i32) -> String {
    if number > 0 {
        format!("{title} #{number}")
    } else {
        title.to_owned()
    }
}

/// "1.5%" for a per-mille rarity, a word for the named classes.
pub(crate) fn rarity_text(rarity: &UpgradedGiftAttributeRarity) -> String {
    match rarity {
        UpgradedGiftAttributeRarity::PerMille(data) => per_mille_text(data.per_mille),
        UpgradedGiftAttributeRarity::Uncommon => gettext("Uncommon"),
        UpgradedGiftAttributeRarity::Rare => gettext("Rare"),
        UpgradedGiftAttributeRarity::Epic => gettext("Epic"),
        UpgradedGiftAttributeRarity::Legendary => gettext("Legendary"),
    }
}

/// 15 → "1.5%", 20 → "2%", 0 → "<0.1%" (TDLib: 0 means rarer than 0.1 %).
pub(crate) fn per_mille_text(per_mille: i32) -> String {
    if per_mille <= 0 {
        return "<0.1%".to_owned();
    }
    if per_mille % 10 == 0 {
        format!("{}%", per_mille / 10)
    } else {
        format!("{}.{}%", per_mille / 10, per_mille % 10)
    }
}

/// "Name (1.5%)": an attribute of an upgraded gift with its rarity.
pub(crate) fn attribute_text(name: &str, rarity: &UpgradedGiftAttributeRarity) -> String {
    format!("{name} ({})", rarity_text(rarity))
}

/// "1234 of 5000 issued" for an upgraded gift.
pub(crate) fn issued_text(total: i32, max: i32) -> String {
    gettext_f(
        "{total} of {max} issued",
        &[("total", &total.to_string()), ("max", &max.to_string())],
    )
}

/// A `0xRRGGBB` TDLib colour as a CSS colour.
pub(crate) fn css_color(rgb: i32) -> String {
    format!("#{:06x}", rgb & 0x00ff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_mille_is_shown_as_percent() {
        assert_eq!(per_mille_text(15), "1.5%");
        assert_eq!(per_mille_text(20), "2%");
        assert_eq!(per_mille_text(1), "0.1%");
        assert_eq!(per_mille_text(1000), "100%");
        assert_eq!(per_mille_text(0), "<0.1%");
    }

    #[test]
    fn upgraded_titles_carry_the_number() {
        assert_eq!(upgraded_gift_title("Plush Pepe", 1234), "Plush Pepe #1234");
        assert_eq!(upgraded_gift_title("Plush Pepe", 0), "Plush Pepe");
    }

    #[test]
    fn named_rarities() {
        assert_eq!(rarity_text(&UpgradedGiftAttributeRarity::Epic), "Epic");
        assert_eq!(
            attribute_text("Gold", &UpgradedGiftAttributeRarity::Legendary),
            "Gold (Legendary)"
        );
    }

    #[test]
    fn colors_are_css_hex() {
        assert_eq!(css_color(0xff8000), "#ff8000");
        assert_eq!(css_color(0), "#000000");
        // The alpha byte, if any, is dropped.
        assert_eq!(css_color(0x7f00_00ffu32 as i32), "#0000ff");
    }
}

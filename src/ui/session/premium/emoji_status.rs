//! The emoji status picker.
//!
//! Lists the recent, default and themed statuses TDLib offers, lets the user
//! choose how long the status stays, and sets it with `setEmojiStatus`.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use tdlib::enums::EmojiStatusType;

use super::Nav;
use super::premium_required;
use super::profile;
use super::spinner;
use super::unix_now;
use crate::model::premium_state;
use crate::ui;

/// Edge of a status emoji in the grid.
const EMOJI_SIZE: i32 = 36;
/// `getCustomEmojiStickers` accepts at most 200 identifiers per call.
const BATCH_SIZE: usize = 200;
/// Statuses shown per section. The grid is not virtualized, so every cell
/// loads its emoji as soon as the page is shown; this bounds that work.
const MAX_PER_SECTION: usize = 120;

/// How long a status stays, as offered by the official apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Duration {
    Forever,
    Hours(i32),
    Days(i32),
}

impl Duration {
    pub(crate) const ALL: [Duration; 5] = [
        Duration::Forever,
        Duration::Hours(1),
        Duration::Hours(2),
        Duration::Hours(8),
        Duration::Days(2),
    ];

    fn label(self) -> String {
        match self {
            Duration::Forever => gettext("Until I change it"),
            Duration::Hours(1) => gettext("For 1 hour"),
            Duration::Hours(hours) => {
                crate::i18n::gettext_f("For {count} hours", &[("count", &hours.to_string())])
            }
            Duration::Days(days) => {
                crate::i18n::gettext_f("For {count} days", &[("count", &days.to_string())])
            }
        }
    }

    /// The `emojiStatus.expiration_date` for a status set at `now`: 0 means
    /// that it never expires.
    pub(crate) fn expiration_date(self, now: i64) -> i32 {
        let seconds = match self {
            Duration::Forever => return 0,
            Duration::Hours(hours) => hours as i64 * 3600,
            Duration::Days(days) => days as i64 * 86400,
        };
        (now + seconds).clamp(0, i32::MAX as i64) as i32
    }
}

/// The custom emoji an emoji status is drawn with.
fn status_emoji_id(status_type: &EmojiStatusType) -> i64 {
    match status_type {
        EmojiStatusType::CustomEmoji(data) => data.custom_emoji_id,
        EmojiStatusType::UpgradedGift(data) => data.model_custom_emoji_id,
    }
}

/// Opens the emoji status picker.
pub(crate) fn pick_emoji_status(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 460, 680);
    nav.push(&emoji_status_page(&nav));
    dialog.present(Some(session));
}

pub(super) fn emoji_status_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Emoji Status"));
    let me = nav.session().me_();

    let settings = adw::PreferencesGroup::new();
    if !me.is_premium() {
        settings.set_description(Some(&gettext("An emoji status requires Telegram Premium.")));
    }
    let labels: Vec<String> = Duration::ALL
        .iter()
        .map(|duration| duration.label())
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let duration_row = adw::ComboRow::builder()
        .title(gettext("Keep the Status"))
        .model(&gtk::StringList::new(&labels))
        .build();
    settings.add(&duration_row);
    let remove = profile::button_row(&gettext("Remove Status"), true);
    remove.set_visible(me.emoji_status_custom_emoji_id() != 0);
    settings.add(&remove);
    prefs.add(&settings);

    let picker = Rc::new(Picker {
        nav: nav.clone(),
        duration_row,
    });
    remove.connect_activated({
        let picker = picker.clone();
        move |_| picker.set_status(None)
    });

    let client_id = nav.client_id();

    // Recent statuses carry their own type (custom emoji or upgraded gift).
    let recent = picker.section(&prefs, &gettext("Recent"));
    nav.run({
        let picker = picker.clone();
        async move {
            let tdlib::enums::EmojiStatuses::EmojiStatuses(data) =
                tdlib::functions::get_recent_emoji_statuses(client_id).await?;
            let types: Vec<EmojiStatusType> = data
                .emoji_statuses
                .into_iter()
                .map(|status| status.r#type)
                .collect();
            picker.fill(&recent, types).await
        }
    });

    for (title, themed) in [(gettext("Popular"), false), (gettext("Themed"), true)] {
        let section = picker.section(&prefs, &title);
        nav.run({
            let picker = picker.clone();
            async move {
                let result = if themed {
                    tdlib::functions::get_themed_emoji_statuses(client_id).await
                } else {
                    tdlib::functions::get_default_emoji_statuses(client_id).await
                };
                let tdlib::enums::EmojiStatusCustomEmojis::EmojiStatusCustomEmojis(data) = result?;
                let types = data
                    .custom_emoji_ids
                    .into_iter()
                    .map(|custom_emoji_id| {
                        EmojiStatusType::CustomEmoji(tdlib::types::EmojiStatusTypeCustomEmoji {
                            custom_emoji_id,
                        })
                    })
                    .collect();
                picker.fill(&section, types).await
            }
        });
    }

    page
}

/// One titled grid of statuses.
struct Section {
    group: adw::PreferencesGroup,
    flow_box: gtk::FlowBox,
    loading: adw::Spinner,
}

struct Picker {
    nav: Nav,
    duration_row: adw::ComboRow,
}

impl Picker {
    fn section(&self, prefs: &adw::PreferencesPage, title: &str) -> Section {
        let group = profile::group(prefs, title);
        let flow_box = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(6)
            .max_children_per_line(10)
            .build();
        let loading = spinner();
        group.add(&loading);
        group.add(&flow_box);
        Section {
            group,
            flow_box,
            loading,
        }
    }

    /// Resolves the custom emoji of `types` and adds a button for each.
    async fn fill(
        self: &Rc<Self>,
        section: &Section,
        mut types: Vec<EmojiStatusType>,
    ) -> Result<(), tdlib::types::Error> {
        types.truncate(MAX_PER_SECTION);
        let session = self.nav.session().clone();
        let client_id = self.nav.client_id();
        let mut failure = None;
        let mut count = 0;
        for batch in types.chunks(BATCH_SIZE) {
            let ids: Vec<i64> = batch.iter().map(status_emoji_id).collect();
            let stickers = match tdlib::functions::get_custom_emoji_stickers(ids, client_id).await {
                Ok(tdlib::enums::Stickers::Stickers(data)) => data.stickers,
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            };
            for sticker in stickers {
                // The stickers come back for the ids TDLib knows, in no
                // promised order: match each to its status by id.
                let Some(status_type) = batch
                    .iter()
                    .find(|status_type| status_emoji_id(status_type) == sticker.id)
                    .cloned()
                else {
                    continue;
                };
                let widget: ui::Sticker = glib::Object::new();
                widget.set_longer_side_size(EMOJI_SIZE);
                widget.update_sticker(sticker, false, session.clone());
                let button = gtk::Button::builder().child(&widget).build();
                button.add_css_class("flat");
                let picker = Rc::downgrade(self);
                button.connect_clicked(move |_| {
                    if let Some(picker) = picker.upgrade() {
                        picker.set_status(Some(status_type.clone()));
                    }
                });
                section.flow_box.insert(&button, -1);
                count += 1;
            }
        }
        section.group.remove(&section.loading);
        section.group.set_visible(count > 0);
        match failure {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn set_status(&self, status_type: Option<EmojiStatusType>) {
        let duration = Duration::ALL
            .get(self.duration_row.selected() as usize)
            .copied()
            .unwrap_or(Duration::Forever);
        let status = status_type.map(|r#type| tdlib::types::EmojiStatus {
            r#type,
            expiration_date: duration.expiration_date(unix_now()),
        });
        let removing = status.is_none();
        let client_id = self.nav.client_id();
        let nav = self.nav.clone();
        glib::spawn_future_local(async move {
            match tdlib::functions::set_emoji_status(status, client_id).await {
                Ok(()) => {
                    nav.toast(&if removing {
                        gettext("Emoji status removed")
                    } else {
                        gettext("Emoji status set")
                    });
                    nav.pop_or_close();
                }
                Err(e) if premium_state::is_premium_required(&e) => premium_required(
                    &nav,
                    &gettext("An emoji status next to your name requires Telegram Premium."),
                ),
                Err(e) => nav.error(&e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiration_dates() {
        assert_eq!(Duration::Forever.expiration_date(1_000), 0);
        assert_eq!(Duration::Hours(1).expiration_date(1_000), 4_600);
        assert_eq!(Duration::Hours(8).expiration_date(0), 28_800);
        assert_eq!(Duration::Days(2).expiration_date(100), 172_900);
        // Never past what the field can hold.
        assert_eq!(Duration::Days(2).expiration_date(i32::MAX as i64), i32::MAX);
    }

    #[test]
    fn every_duration_has_a_label() {
        let labels: Vec<String> = Duration::ALL.iter().map(|d| d.label()).collect();
        for (index, label) in labels.iter().enumerate() {
            assert!(!label.is_empty());
            assert!(!labels[..index].contains(label));
        }
    }
}

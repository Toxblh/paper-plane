//! Which reactions the members of a group or channel may use
//! (`setChatAvailableReactions`): all, a chosen set or none, and how many
//! different reactions one message can carry.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::ChatAvailableReactions;
use tdlib::enums::ReactionType;

use super::Nav;
use crate::model;
use crate::utils;

/// TDLib: "The maximum allowed number of reactions per message; 1-11".
const MAX_REACTION_COUNT: std::ops::RangeInclusive<i32> = 1..=11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    All,
    Some,
    None,
}

/// The editable form of a chat's available reactions.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Form {
    pub(crate) mode: Mode,
    /// The chosen standard emoji, for [`Mode::Some`].
    pub(crate) emojis: Vec<String>,
    /// Chosen reactions the editor has no button for (custom emoji, the
    /// paid reaction); kept as they are while the mode stays "some".
    pub(crate) other: Vec<ReactionType>,
    pub(crate) max_count: i32,
}

impl Form {
    /// Reads TDLib's value. "Some" with nothing chosen is how reactions are
    /// turned off.
    pub(crate) fn from_td(reactions: &ChatAvailableReactions) -> Self {
        match reactions {
            ChatAvailableReactions::All(data) => Self {
                mode: Mode::All,
                emojis: Vec::new(),
                other: Vec::new(),
                max_count: data.max_reaction_count,
            },
            ChatAvailableReactions::Some(data) => {
                let mut emojis = Vec::new();
                let mut other = Vec::new();
                for reaction in &data.reactions {
                    match reaction {
                        ReactionType::Emoji(emoji) => emojis.push(emoji.emoji.clone()),
                        ReactionType::CustomEmoji(_) | ReactionType::Paid => {
                            other.push(reaction.clone())
                        }
                    }
                }
                Self {
                    mode: if data.reactions.is_empty() {
                        Mode::None
                    } else {
                        Mode::Some
                    },
                    emojis,
                    other,
                    max_count: data.max_reaction_count,
                }
            }
        }
    }

    pub(crate) fn to_td(&self) -> ChatAvailableReactions {
        let max_reaction_count = self
            .max_count
            .clamp(*MAX_REACTION_COUNT.start(), *MAX_REACTION_COUNT.end());
        match self.mode {
            Mode::All => ChatAvailableReactions::All(tdlib::types::ChatAvailableReactionsAll {
                max_reaction_count,
            }),
            Mode::Some => ChatAvailableReactions::Some(tdlib::types::ChatAvailableReactionsSome {
                reactions: self
                    .emojis
                    .iter()
                    .map(|emoji| {
                        ReactionType::Emoji(tdlib::types::ReactionTypeEmoji {
                            emoji: emoji.clone(),
                        })
                    })
                    .chain(self.other.iter().cloned())
                    .collect(),
                max_reaction_count,
            }),
            Mode::None => ChatAvailableReactions::Some(tdlib::types::ChatAvailableReactionsSome {
                reactions: Vec::new(),
                max_reaction_count,
            }),
        }
    }

    /// "Some" needs at least one reaction: an empty set would silently turn
    /// reactions off.
    pub(crate) fn is_valid(&self) -> bool {
        self.mode != Mode::Some || !self.emojis.is_empty() || !self.other.is_empty()
    }
}

/// One-line description for the row that opens the editor.
pub(crate) fn summary(reactions: Option<&ChatAvailableReactions>) -> String {
    let Some(reactions) = reactions else {
        return String::new();
    };
    let form = Form::from_td(reactions);
    match form.mode {
        Mode::All => gettext("All"),
        Mode::None => gettext("Off"),
        Mode::Some => (form.emojis.len() + form.other.len()).to_string(),
    }
}

fn mode_row(title: &str, subtitle: &str, group: Option<&gtk::CheckButton>) -> (adw::ActionRow, gtk::CheckButton) {
    let check = gtk::CheckButton::builder().valign(gtk::Align::Center).build();
    check.set_group(group);
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable_widget(&check)
        .build();
    row.add_prefix(&check);
    (row, check)
}

pub(crate) fn reactions_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Reactions"));
    let save = super::header_action_button(&gettext("Save"));
    header.pack_end(&save);

    let initial = chat
        .available_reactions()
        .as_ref()
        .map(Form::from_td)
        .unwrap_or(Form {
            mode: Mode::All,
            emojis: Vec::new(),
            other: Vec::new(),
            max_count: *MAX_REACTION_COUNT.end(),
        });

    // Mode.
    let mode_group = super::group(&prefs, "");
    let (all_row, all_check) = mode_row(
        &gettext("All Reactions"),
        &gettext("Members can use any emoji as a reaction"),
        None,
    );
    let (some_row, some_check) = mode_row(
        &gettext("Some Reactions"),
        &gettext("Only the reactions chosen below"),
        Some(&all_check),
    );
    let (none_row, none_check) = mode_row(
        &gettext("No Reactions"),
        &gettext("Messages can not be reacted to"),
        Some(&all_check),
    );
    mode_group.add(&all_row);
    mode_group.add(&some_row);
    mode_group.add(&none_row);
    match initial.mode {
        Mode::All => all_check.set_active(true),
        Mode::Some => some_check.set_active(true),
        Mode::None => none_check.set_active(true),
    }

    // Count.
    let count_group = super::group(&prefs, "");
    let count_row = adw::SpinRow::with_range(
        f64::from(*MAX_REACTION_COUNT.start()),
        f64::from(*MAX_REACTION_COUNT.end()),
        1.0,
    );
    count_row.set_title(&gettext("Reactions per Message"));
    count_row.set_subtitle(&gettext("How many different reactions one message can have"));
    count_row.set_value(f64::from(initial.max_count.clamp(
        *MAX_REACTION_COUNT.start(),
        *MAX_REACTION_COUNT.end(),
    )));
    count_group.add(&count_row);

    // The emoji to choose from: toggles in a grid that wraps with the width.
    let emoji_group = super::group(&prefs, &gettext("Available Reactions"));
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(5)
        .max_children_per_line(12)
        .row_spacing(4)
        .column_spacing(4)
        .build();
    // Chosen emoji the server no longer lists stay selectable (and chosen).
    let mut emojis = nav.session().active_emoji_reactions();
    for emoji in &initial.emojis {
        if !emojis.contains(emoji) {
            emojis.push(emoji.clone());
        }
    }
    let toggles: Rc<RefCell<Vec<(String, gtk::ToggleButton)>>> = Default::default();
    for emoji in emojis {
        let toggle = gtk::ToggleButton::builder()
            .label(emoji.as_str())
            .active(initial.emojis.contains(&emoji))
            // A finger-sized target.
            .width_request(44)
            .height_request(44)
            .css_classes(["flat", "reaction-choice"])
            .build();
        toggle.update_property(&[gtk::accessible::Property::Label(&emoji)]);
        flow.insert(&toggle, -1);
        toggles.borrow_mut().push((emoji, toggle));
    }
    // The flow box children only hold the toggles.
    let mut child = flow.first_child();
    while let Some(widget) = child {
        widget.set_focusable(false);
        child = widget.next_sibling();
    }
    emoji_group.add(&flow);

    let sync_visibility = clone!(
        #[weak]
        some_check,
        #[weak]
        none_check,
        #[weak]
        emoji_group,
        #[weak]
        count_group,
        move || {
            emoji_group.set_visible(some_check.is_active());
            count_group.set_visible(!none_check.is_active());
        }
    );
    sync_visibility();
    for check in [&all_check, &some_check, &none_check] {
        check.connect_active_notify({
            let sync_visibility = sync_visibility.clone();
            move |_| sync_visibility()
        });
    }

    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        some_check,
        #[weak]
        none_check,
        #[weak]
        count_row,
        move |save| {
            let form = Form {
                mode: if none_check.is_active() {
                    Mode::None
                } else if some_check.is_active() {
                    Mode::Some
                } else {
                    Mode::All
                },
                emojis: toggles
                    .borrow()
                    .iter()
                    .filter(|(_, toggle)| toggle.is_active())
                    .map(|(emoji, _)| emoji.clone())
                    .collect(),
                other: initial.other.clone(),
                max_count: count_row.value().round() as i32,
            };
            if !form.is_valid() {
                nav.toast(&gettext("Choose at least one reaction."));
                return;
            }
            if form == initial {
                nav.pop();
                return;
            }

            let (nav, chat_id) = (nav.clone(), chat.id());
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                save,
                async move {
                    match tdlib::functions::set_chat_available_reactions(
                        chat_id,
                        form.to_td(),
                        nav.client_id(),
                    )
                    .await
                    {
                        Ok(()) => nav.pop(),
                        Err(e) => {
                            nav.error(&e);
                            save.set_sensitive(true);
                        }
                    }
                }
            ));
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use tdlib::types::ChatAvailableReactionsAll;
    use tdlib::types::ChatAvailableReactionsSome;

    use super::*;

    fn emoji(emoji: &str) -> ReactionType {
        ReactionType::Emoji(tdlib::types::ReactionTypeEmoji {
            emoji: emoji.to_owned(),
        })
    }

    fn custom(id: i64) -> ReactionType {
        ReactionType::CustomEmoji(tdlib::types::ReactionTypeCustomEmoji {
            custom_emoji_id: id,
        })
    }

    #[test]
    fn all_reactions_round_trip() {
        let td = ChatAvailableReactions::All(ChatAvailableReactionsAll {
            max_reaction_count: 7,
        });
        let form = Form::from_td(&td);
        assert_eq!(form.mode, Mode::All);
        assert_eq!(form.to_td(), td);
    }

    #[test]
    fn an_empty_set_means_off() {
        let td = ChatAvailableReactions::Some(ChatAvailableReactionsSome {
            reactions: vec![],
            max_reaction_count: 11,
        });
        let form = Form::from_td(&td);
        assert_eq!(form.mode, Mode::None);
        assert_eq!(form.to_td(), td);
        assert_eq!(summary(Some(&td)), "Off");
    }

    #[test]
    fn reactions_without_a_button_are_kept() {
        let td = ChatAvailableReactions::Some(ChatAvailableReactionsSome {
            reactions: vec![emoji("👍"), custom(42), emoji("🔥"), ReactionType::Paid],
            max_reaction_count: 3,
        });
        let mut form = Form::from_td(&td);
        assert_eq!(form.mode, Mode::Some);
        assert_eq!(form.emojis, ["👍", "🔥"]);
        assert_eq!(form.other, [custom(42), ReactionType::Paid]);
        assert_eq!(summary(Some(&td)), "4");

        form.emojis.retain(|emoji| emoji != "🔥");
        assert_eq!(
            form.to_td(),
            ChatAvailableReactions::Some(ChatAvailableReactionsSome {
                reactions: vec![emoji("👍"), custom(42), ReactionType::Paid],
                max_reaction_count: 3,
            })
        );
    }

    #[test]
    fn turning_reactions_off_drops_the_set() {
        let mut form = Form::from_td(&ChatAvailableReactions::Some(
            ChatAvailableReactionsSome {
                reactions: vec![emoji("👍"), custom(42)],
                max_reaction_count: 5,
            },
        ));
        form.mode = Mode::None;
        assert_eq!(
            form.to_td(),
            ChatAvailableReactions::Some(ChatAvailableReactionsSome {
                reactions: vec![],
                max_reaction_count: 5,
            })
        );
    }

    #[test]
    fn the_count_stays_in_range() {
        let mut form = Form::from_td(&ChatAvailableReactions::All(ChatAvailableReactionsAll {
            max_reaction_count: 0,
        }));
        assert_eq!(
            form.to_td(),
            ChatAvailableReactions::All(ChatAvailableReactionsAll {
                max_reaction_count: 1,
            })
        );
        form.max_count = 99;
        assert_eq!(
            form.to_td(),
            ChatAvailableReactions::All(ChatAvailableReactionsAll {
                max_reaction_count: 11,
            })
        );
    }

    #[test]
    fn some_needs_a_choice() {
        let mut form = Form {
            mode: Mode::Some,
            emojis: vec![],
            other: vec![],
            max_count: 11,
        };
        assert!(!form.is_valid());
        form.other.push(custom(1));
        assert!(form.is_valid());
        form.other.clear();
        form.mode = Mode::None;
        assert!(form.is_valid());
    }
}

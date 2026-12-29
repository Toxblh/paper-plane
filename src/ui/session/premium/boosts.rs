//! Chat boosts and giveaway participation.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;
use tdlib::enums::GiveawayInfo;
use tdlib::enums::GiveawayParticipantStatus;
use tdlib::types::ChatBoostSlot;
use tdlib::types::ChatBoostStatus;

use super::Nav;
use super::date_text;
use super::premium_required;
use super::profile;
use super::spinner;
use super::unix_now;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::premium_state;
use crate::strings;
use crate::ui;
use crate::utils;

/// Progress from the current level to the next, in `0.0..=1.0`; `1.0` when
/// there is no next level.
pub(crate) fn level_progress(status: &ChatBoostStatus) -> f64 {
    let span = status.next_level_boost_count - status.current_level_boost_count;
    if status.next_level_boost_count <= 0 || span <= 0 {
        return 1.0;
    }
    let done = status.boost_count - status.current_level_boost_count;
    (done as f64 / span as f64).clamp(0.0, 1.0)
}

/// Boosts still missing for the next level; 0 when there is none.
pub(crate) fn boosts_to_next_level(status: &ChatBoostStatus) -> i32 {
    if status.next_level_boost_count <= 0 {
        0
    } else {
        (status.next_level_boost_count - status.boost_count).max(0)
    }
}

/// Which boost slot to spend on a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotChoice {
    /// A slot that boosts nothing right now.
    Free(i32),
    /// A slot that would be taken away from another chat.
    Reassign { slot_id: i32, from_chat_id: i64 },
    /// Every slot is cooling down; the earliest becomes usable at this time.
    CoolingDown(i32),
    /// The user has no boost slots at all (no Premium).
    NoSlots,
    /// Every slot already boosts this chat.
    AllApplied,
}

/// Picks the slot to boost `chat_id` with: a free one first, then one that
/// can be moved from another chat (its cooldown passed).
pub(crate) fn choose_slot(slots: &[ChatBoostSlot], chat_id: i64, now: i64) -> SlotChoice {
    if slots.is_empty() {
        return SlotChoice::NoSlots;
    }
    let usable = |slot: &&ChatBoostSlot| (slot.cooldown_until_date as i64) <= now;
    if let Some(slot) = slots
        .iter()
        .filter(usable)
        .find(|slot| slot.currently_boosted_chat_id == 0)
    {
        return SlotChoice::Free(slot.slot_id);
    }
    if let Some(slot) = slots
        .iter()
        .filter(usable)
        .find(|slot| slot.currently_boosted_chat_id != chat_id)
    {
        return SlotChoice::Reassign {
            slot_id: slot.slot_id,
            from_chat_id: slot.currently_boosted_chat_id,
        };
    }
    let elsewhere = slots
        .iter()
        .filter(|slot| slot.currently_boosted_chat_id != chat_id);
    match elsewhere.map(|slot| slot.cooldown_until_date).min() {
        Some(date) => SlotChoice::CoolingDown(date),
        None => SlotChoice::AllApplied,
    }
}

/// Opens the boost page of a chat.
pub(crate) fn show_chat_boosts(session: &ui::Session, chat_id: i64) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 440, 600);
    nav.push(&boost_page(&nav, chat_id));
    dialog.present(Some(session));
}

/// The boost page of a chat, for a host that already has a navigation view
/// (the chat profile pushes it instead of opening a second dialog).
pub(crate) fn chat_boosts_page(nav: &Nav, chat_id: i64) -> adw::NavigationPage {
    boost_page(nav, chat_id)
}

fn boost_page(nav: &Nav, chat_id: i64) -> adw::NavigationPage {
    let title = nav
        .session()
        .try_chat(chat_id)
        .map(|chat| chat.title())
        .unwrap_or_default();
    let (page, _header, prefs) = profile::prefs_page(&gettext("Boosts"));
    let group = adw::PreferencesGroup::builder()
        .title(glib::markup_escape_text(&title))
        .build();
    let loading = spinner();
    group.add(&loading);
    prefs.add(&group);

    let client_id = nav.client_id();
    let nav = nav.clone();
    nav.clone().run(async move {
        let result = tdlib::functions::get_chat_boost_status(chat_id, client_id).await;
        group.remove(&loading);
        let tdlib::enums::ChatBoostStatus::ChatBoostStatus(status) = result?;
        fill_boost_page(&nav, &prefs, &group, chat_id, &status);
        Ok(())
    });
    page
}

fn fill_boost_page(
    nav: &Nav,
    prefs: &adw::PreferencesPage,
    group: &adw::PreferencesGroup,
    chat_id: i64,
    status: &ChatBoostStatus,
) {
    // Level and progress.
    let level_row = adw::ActionRow::builder()
        .title(gettext_f(
            "Level {level}",
            &[("level", &status.level.to_string())],
        ))
        .build();
    let missing = boosts_to_next_level(status);
    level_row.set_subtitle(&if status.next_level_boost_count <= 0 {
        gettext("The highest level is reached")
    } else {
        ngettext_f(
            "{count} more boost for the next level",
            "{count} more boosts for the next level",
            missing as u32,
            &[("count", &missing.to_string())],
        )
    });
    let progress = gtk::ProgressBar::builder()
        .fraction(level_progress(status))
        .valign(gtk::Align::Center)
        .width_request(120)
        .build();
    level_row.add_suffix(&progress);
    group.add(&level_row);

    group.add(&profile::property_row(
        &gettext("Boosts"),
        &status.boost_count.to_string(),
    ));
    if status.gift_code_boost_count > 0 {
        group.add(&profile::property_row(
            &gettext("From Gift Codes and Giveaways"),
            &status.gift_code_boost_count.to_string(),
        ));
    }
    if status.premium_member_count > 0 {
        group.add(&profile::property_row(
            &gettext("Premium Subscribers"),
            &format!(
                "{} ({:.1}%)",
                status.premium_member_count, status.premium_member_percentage
            ),
        ));
    }
    if !status.applied_slot_ids.is_empty() {
        let count = status.applied_slot_ids.len();
        group.add(&profile::property_row(
            &gettext("Your Boosts Here"),
            &count.to_string(),
        ));
    }
    if !status.prepaid_giveaways.is_empty() {
        group.add(&profile::property_row(
            &gettext("Prepaid Giveaways"),
            &status.prepaid_giveaways.len().to_string(),
        ));
    }

    // Link.
    if !status.boost_url.is_empty() {
        let link_group = profile::group(prefs, &gettext("Boost Link"));
        let row = profile::property_row(
            &gettext("Share it to ask for boosts"),
            profile::display_link(&status.boost_url),
        );
        profile::make_copyable(&row, nav, &status.boost_url);
        row.add_suffix(&gtk::Image::from_icon_name("edit-copy-symbolic"));
        link_group.add(&row);
    }

    // Boost.
    let actions = adw::PreferencesGroup::new();
    actions.set_description(Some(&gettext(
        "Telegram Premium subscribers get boosts to give to channels and groups.",
    )));
    let boost = profile::button_row(&gettext("Boost"), false);
    boost.add_css_class("suggested-action");
    actions.add(&boost);
    prefs.add(&actions);

    let nav = nav.clone();
    boost.connect_activated(move |row| {
        row.set_sensitive(false);
        let row = row.downgrade();
        let nav = nav.clone();
        utils::spawn(async move {
            let result = boost_chat(&nav, chat_id).await;
            if let Some(row) = row.upgrade() {
                row.set_sensitive(true);
            }
            match result {
                Ok(true) => {
                    nav.toast(&gettext("The chat is boosted"));
                    // Show the new numbers.
                    if let Some(view) = nav.widget().and_downcast::<adw::NavigationView>() {
                        let page = boost_page(&nav, chat_id);
                        if view.navigation_stack().n_items() > 1 {
                            view.pop();
                            view.push(&page);
                        } else {
                            view.replace(std::slice::from_ref(&page));
                        }
                    }
                }
                Ok(false) => {}
                Err(e) if premium_state::is_premium_required(&e) => {
                    premium_required(&nav, &gettext("Boosting chats requires Telegram Premium."))
                }
                Err(e) => nav.error(&e),
            }
        });
    });
}

/// Spends one boost slot on the chat. `Ok(false)` when nothing was done
/// (no slot, or the user declined to move a boost).
async fn boost_chat(nav: &Nav, chat_id: i64) -> Result<bool, tdlib::types::Error> {
    let client_id = nav.client_id();
    let tdlib::enums::ChatBoostSlots::ChatBoostSlots(slots) =
        tdlib::functions::get_available_chat_boost_slots(client_id).await?;

    let slot_id = match choose_slot(&slots.slots, chat_id, unix_now()) {
        SlotChoice::Free(slot_id) => slot_id,
        SlotChoice::Reassign {
            slot_id,
            from_chat_id,
        } => {
            let from = nav
                .session()
                .try_chat(from_chat_id)
                .map(|chat| chat.title())
                .unwrap_or_else(|| gettext("another chat"));
            let confirmed = profile::confirm(
                nav,
                &gettext("Move a Boost?"),
                &gettext_f(
                    "All your boosts are in use. One will be taken from {chat} and given to this chat.",
                    &[("chat", &from)],
                ),
                &gettext("_Move"),
            )
            .await;
            if !confirmed {
                return Ok(false);
            }
            slot_id
        }
        SlotChoice::CoolingDown(date) => {
            nav.toast(&gettext_f(
                "Your boosts can be moved again on {date}",
                &[("date", &strings::format_date_time(date))],
            ));
            return Ok(false);
        }
        SlotChoice::NoSlots => {
            premium_required(
                nav,
                &gettext("Boosts come with a Telegram Premium subscription."),
            );
            return Ok(false);
        }
        SlotChoice::AllApplied => {
            nav.toast(&gettext("All your boosts already go to this chat"));
            return Ok(false);
        }
    };
    tdlib::functions::boost_chat(chat_id, vec![slot_id], client_id).await?;
    Ok(true)
}

// --- Giveaways ---

/// Heading and body describing the current user's standing in a giveaway.
pub(crate) fn giveaway_info_text(
    session: Option<&model::ClientStateSession>,
    info: &GiveawayInfo,
) -> (String, String) {
    match info {
        GiveawayInfo::Ongoing(data) => {
            let heading = if data.is_ended {
                gettext("Giveaway Ended")
            } else {
                gettext("About This Giveaway")
            };
            let mut lines = vec![gettext_f(
                "The giveaway was created on {date}.",
                &[("date", &date_text(data.creation_date))],
            )];
            if data.is_ended {
                lines.push(gettext("The results are being prepared."));
            }
            lines.push(match &data.status {
                GiveawayParticipantStatus::Eligible => gettext(
                    "You are not participating yet. Join the listed channels before the winners are selected to take part.",
                ),
                GiveawayParticipantStatus::Participating => {
                    gettext("You are participating in this giveaway.")
                }
                GiveawayParticipantStatus::AlreadyWasMember(status) => gettext_f(
                    "You cannot take part: the giveaway is for new subscribers, and you joined on {date}.",
                    &[("date", &date_text(status.joined_chat_date))],
                ),
                GiveawayParticipantStatus::Administrator(status) => {
                    let chat = session
                        .and_then(|session| session.try_chat(status.chat_id))
                        .map(|chat| chat.title())
                        .unwrap_or_else(|| gettext("one of the chats"));
                    gettext_f(
                        "You cannot take part: you are an administrator of {chat}, which runs the giveaway.",
                        &[("chat", &chat)],
                    )
                }
                GiveawayParticipantStatus::DisallowedCountry(status) => gettext_f(
                    "You cannot take part: the giveaway is not open to your country ({country}).",
                    &[("country", &status.user_country_code)],
                ),
            });
            (heading, lines.join("\n\n"))
        }
        GiveawayInfo::Completed(data) => {
            let mut lines = Vec::new();
            if data.was_refunded {
                lines.push(gettext(
                    "The giveaway was cancelled and its payment refunded.",
                ));
            } else {
                lines.push(ngettext_f(
                    "{count} winner was selected on {date}.",
                    "{count} winners were selected on {date}.",
                    data.winner_count.max(0) as u32,
                    &[
                        ("count", &data.winner_count.to_string()),
                        ("date", &date_text(data.actual_winners_selection_date)),
                    ],
                ));
                if data.activation_count > 0 {
                    lines.push(ngettext_f(
                        "{count} winner has used the gift link.",
                        "{count} winners have used their gift links.",
                        data.activation_count as u32,
                        &[("count", &data.activation_count.to_string())],
                    ));
                }
            }
            if data.is_winner {
                if data.won_star_count > 0 {
                    lines.push(gettext_f(
                        "You won {stars}.",
                        &[("stars", &strings::stars_text(data.won_star_count))],
                    ));
                } else if !data.gift_code.is_empty() {
                    lines.push(gettext_f(
                        "You won! Your gift code: {code}",
                        &[("code", &data.gift_code)],
                    ));
                } else {
                    lines.push(gettext("You won a prize in this giveaway."));
                }
            } else if !data.was_refunded {
                lines.push(gettext("You did not win a prize in this giveaway."));
            }
            (gettext("Giveaway Finished"), lines.join("\n\n"))
        }
    }
}

/// Shows what `getGiveawayInfo` says about a giveaway message.
pub(crate) fn show_giveaway_info(session: &ui::Session, chat_id: i64, message_id: i64) {
    let Some(model) = session.model() else {
        return;
    };
    let client_id = model.client_().id();
    let session = session.downgrade();
    utils::spawn(async move {
        let result = tdlib::functions::get_giveaway_info(chat_id, message_id, client_id).await;
        let Some(session) = session.upgrade() else {
            return;
        };
        match result {
            Ok(info) => {
                let (heading, body) = giveaway_info_text(Some(&model), &info);
                let dialog = adw::AlertDialog::builder()
                    .heading(heading)
                    .body(body)
                    .build();
                dialog.add_responses(&[("close", &gettext("_Close"))]);
                let gift_code = match &info {
                    GiveawayInfo::Completed(data) if !data.gift_code.is_empty() => {
                        Some(data.gift_code.clone())
                    }
                    GiveawayInfo::Completed(_) | GiveawayInfo::Ongoing(_) => None,
                };
                if gift_code.is_some() {
                    dialog.add_responses(&[("copy", &gettext("Copy _Code"))]);
                }
                if dialog.choose_future(Some(&session)).await == "copy"
                    && let Some(code) = gift_code
                {
                    session.clipboard().set_text(&code);
                    utils::show_toast(&session, gettext("Copied to clipboard"));
                }
            }
            Err(e) => {
                log::warn!("getGiveawayInfo failed: {e:?}");
                utils::show_toast(&session, e.message);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(boost_count: i32, current: i32, next: i32) -> ChatBoostStatus {
        ChatBoostStatus {
            boost_url: String::new(),
            applied_slot_ids: vec![],
            level: 1,
            gift_code_boost_count: 0,
            boost_count,
            current_level_boost_count: current,
            next_level_boost_count: next,
            premium_member_count: 0,
            premium_member_percentage: 0.0,
            prepaid_giveaways: vec![],
        }
    }

    fn slot(slot_id: i32, chat_id: i64, cooldown_until_date: i32) -> ChatBoostSlot {
        ChatBoostSlot {
            slot_id,
            currently_boosted_chat_id: chat_id,
            start_date: 0,
            expiration_date: 0,
            cooldown_until_date,
        }
    }

    #[test]
    fn progress_between_levels() {
        assert_eq!(level_progress(&status(15, 10, 20)), 0.5);
        assert_eq!(level_progress(&status(10, 10, 20)), 0.0);
        assert_eq!(level_progress(&status(25, 10, 20)), 1.0);
        // No next level.
        assert_eq!(level_progress(&status(25, 10, 0)), 1.0);
        assert_eq!(boosts_to_next_level(&status(15, 10, 20)), 5);
        assert_eq!(boosts_to_next_level(&status(25, 10, 0)), 0);
    }

    #[test]
    fn a_free_slot_is_preferred() {
        let slots = [slot(1, 77, 0), slot(2, 0, 0)];
        assert_eq!(choose_slot(&slots, 5, 100), SlotChoice::Free(2));
    }

    #[test]
    fn a_used_slot_is_moved_when_its_cooldown_passed() {
        let slots = [slot(1, 77, 500), slot(2, 88, 50)];
        assert_eq!(
            choose_slot(&slots, 5, 100),
            SlotChoice::Reassign {
                slot_id: 2,
                from_chat_id: 88
            }
        );
    }

    #[test]
    fn cooling_down_reports_the_earliest_date() {
        let slots = [slot(1, 77, 500), slot(2, 88, 300)];
        assert_eq!(choose_slot(&slots, 5, 100), SlotChoice::CoolingDown(300));
    }

    #[test]
    fn nothing_to_do_without_slots_or_when_all_are_here() {
        assert_eq!(choose_slot(&[], 5, 100), SlotChoice::NoSlots);
        let slots = [slot(1, 5, 500), slot(2, 5, 0)];
        assert_eq!(choose_slot(&slots, 5, 100), SlotChoice::AllApplied);
    }

    #[test]
    fn giveaway_texts() {
        let ongoing = GiveawayInfo::Ongoing(tdlib::types::GiveawayInfoOngoing {
            creation_date: 0,
            status: GiveawayParticipantStatus::Participating,
            is_ended: false,
        });
        let (heading, body) = giveaway_info_text(None, &ongoing);
        assert_eq!(heading, "About This Giveaway");
        assert!(body.contains("You are participating"));

        let won = GiveawayInfo::Completed(tdlib::types::GiveawayInfoCompleted {
            creation_date: 0,
            actual_winners_selection_date: 0,
            was_refunded: false,
            is_winner: true,
            winner_count: 3,
            activation_count: 0,
            gift_code: "CODE123".into(),
            won_star_count: 0,
        });
        let (heading, body) = giveaway_info_text(None, &won);
        assert_eq!(heading, "Giveaway Finished");
        assert!(body.contains("CODE123"));

        let refunded = GiveawayInfo::Completed(tdlib::types::GiveawayInfoCompleted {
            creation_date: 0,
            actual_winners_selection_date: 0,
            was_refunded: true,
            is_winner: false,
            winner_count: 0,
            activation_count: 0,
            gift_code: String::new(),
            won_star_count: 0,
        });
        assert!(giveaway_info_text(None, &refunded).1.contains("cancelled"));
    }
}

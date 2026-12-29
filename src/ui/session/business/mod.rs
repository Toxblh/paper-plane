//! Telegram Business account settings.
//!
//! [`show_business_settings`] opens the list of Business features; each is a
//! small page over plain TDLib calls: opening hours, location, greeting and
//! away messages, quick replies, the start page, links to chat, the connected
//! bot and the price of incoming messages. TDLib answers with a
//! premium-required error for accounts without the subscription; [`report`]
//! turns that into an explicit notice.
//!
//! Reference: Android `ui/Business`.

mod hours;
mod messages;
mod quick_replies;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::profile;
use super::profile::Nav;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model::premium_state;
use crate::strings;
use crate::ui;
use crate::utils;

/// Opens the Business settings.
pub(crate) fn show_business_settings(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = profile::host_dialog(&model, session, 480, 720);
    nav.push(&business_page(&nav));
    dialog.present(Some(session));
}

/// Shows `error` as a toast, or as an explicit notice when it says that the
/// feature needs the subscription.
pub(super) fn report(nav: &Nav, error: &tdlib::types::Error) {
    if !premium_state::is_premium_required(error) {
        nav.error(error);
        return;
    }
    let Some(widget) = nav.widget() else {
        return;
    };
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Telegram Business Required"))
        .body(gettext(
            "This feature requires Telegram Business, which is part of Telegram Premium.",
        ))
        .build();
    dialog.add_responses(&[("close", &gettext("_Close"))]);
    dialog.present(Some(&widget));
}

/// Runs a request in the background and reports its error with [`report`].
fn run<F>(nav: &Nav, future: F)
where
    F: std::future::Future<Output = Result<(), tdlib::types::Error>> + 'static,
{
    let nav = nav.clone();
    utils::spawn(async move {
        if let Err(e) = future.await {
            report(&nav, &e);
        }
    });
}

/// The Business part of the current user's full info.
async fn business_info(nav: &Nav) -> Option<tdlib::types::BusinessInfo> {
    let user_id = nav.session().me_().id();
    match tdlib::functions::get_user_full_info(user_id, nav.client_id()).await {
        Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => info.business_info,
        Err(e) => {
            log::warn!("getUserFullInfo failed: {e:?}");
            None
        }
    }
}

pub(super) fn business_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Telegram Business"));

    let intro = adw::PreferencesGroup::new();
    if !nav.session().me_().is_premium() {
        let notice = adw::ActionRow::builder()
            .title(gettext("Requires Telegram Business (Premium)"))
            .subtitle(gettext(
                "These settings take effect only with a Telegram Premium subscription.",
            ))
            .subtitle_lines(0)
            .build();
        notice.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
        intro.add(&notice);
        prefs.add(&intro);
    }

    let group = adw::PreferencesGroup::new();
    prefs.add(&group);

    // Pages that edit a part of the business info fetch it when opened, so
    // they always start from the current values.
    let add_info_row =
        |title: String,
         subtitle: String,
         icon: &str,
         build: fn(&Nav, Option<tdlib::types::BusinessInfo>) -> adw::NavigationPage| {
            let row = profile::link_row(&title, &subtitle, Some(icon));
            let nav = nav.clone();
            row.connect_activated(move |_| {
                let nav = nav.clone();
                utils::spawn(async move {
                    // Greeting and away messages choose among the quick replies,
                    // which TDLib delivers through updates once asked.
                    if let Err(e) =
                        tdlib::functions::load_quick_reply_shortcuts(nav.client_id()).await
                    {
                        log::debug!("loadQuickReplyShortcuts failed: {e:?}");
                    }
                    let info = business_info(&nav).await;
                    nav.push(&build(&nav, info));
                });
            });
            group.add(&row);
        };

    add_info_row(
        gettext("Opening Hours"),
        gettext("Show when you are open for business"),
        "preferences-system-time-symbolic",
        |nav, info| hours::opening_hours_page(nav, info.and_then(|info| info.opening_hours)),
    );
    add_info_row(
        gettext("Location"),
        gettext("Show your address on your profile"),
        "mark-location-symbolic",
        |nav, info| location_page(nav, info.and_then(|info| info.location)),
    );
    add_info_row(
        gettext("Greeting Message"),
        gettext("Greet people who write to you for the first time"),
        "mail-send-symbolic",
        |nav, info| {
            messages::greeting_page(nav, info.and_then(|info| info.greeting_message_settings))
        },
    );
    add_info_row(
        gettext("Away Message"),
        gettext("Reply automatically while you are away"),
        "weather-clear-night-symbolic",
        |nav, info| messages::away_page(nav, info.and_then(|info| info.away_message_settings)),
    );
    add_info_row(
        gettext("Start Page"),
        gettext("What people see before they write to you"),
        "user-info-symbolic",
        |nav, info| start_page_page(nav, info.and_then(|info| info.start_page)),
    );

    let add_row =
        |title: String, subtitle: String, icon: &str, build: fn(&Nav) -> adw::NavigationPage| {
            let row = profile::link_row(&title, &subtitle, Some(icon));
            let nav = nav.clone();
            row.connect_activated(move |_| nav.push(&build(&nav)));
            group.add(&row);
        };
    add_row(
        gettext("Quick Replies"),
        gettext("Shortcuts for messages you send often"),
        "mail-reply-sender-symbolic",
        quick_replies::quick_replies_page,
    );
    add_row(
        gettext("Links to Chat"),
        gettext("Links that open a chat with you with a prepared text"),
        "insert-link-symbolic",
        chat_links_page,
    );
    add_row(
        gettext("Chatbot"),
        gettext("Let a bot answer messages on your behalf"),
        "system-run-symbolic",
        connected_bot_page,
    );
    add_row(
        gettext("Paid Messages"),
        gettext("Charge Stars for messages from people you do not know"),
        "starred-symbolic",
        paid_messages_page,
    );

    page
}

// --- Location ---

/// Parses a latitude/longitude pair typed by the user; both empty is "no
/// coordinates".
pub(crate) fn parse_coordinates(latitude: &str, longitude: &str) -> Result<Option<(f64, f64)>, ()> {
    let (latitude, longitude) = (latitude.trim(), longitude.trim());
    if latitude.is_empty() && longitude.is_empty() {
        return Ok(None);
    }
    let latitude: f64 = latitude.replace(',', ".").parse().map_err(|_| ())?;
    let longitude: f64 = longitude.replace(',', ".").parse().map_err(|_| ())?;
    if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
        return Err(());
    }
    Ok(Some((latitude, longitude)))
}

fn location_page(
    nav: &Nav,
    current: Option<tdlib::types::BusinessLocation>,
) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Location"));
    let group = profile::group(&prefs, &gettext("Address"));
    let address = adw::EntryRow::builder().title(gettext("Address")).build();
    group.add(&address);

    let coordinates = profile::group(&prefs, &gettext("Map Position (optional)"));
    let latitude = adw::EntryRow::builder().title(gettext("Latitude")).build();
    let longitude = adw::EntryRow::builder().title(gettext("Longitude")).build();
    coordinates.add(&latitude);
    coordinates.add(&longitude);

    if let Some(current) = &current {
        address.set_text(&current.address);
        if let Some(location) = &current.location {
            latitude.set_text(&location.latitude.to_string());
            longitude.set_text(&location.longitude.to_string());
        }
    }

    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let text = address.text().trim().to_owned();
            if text.is_empty() {
                nav.toast(&gettext("Enter the address"));
                return;
            }
            let Ok(position) = parse_coordinates(&latitude.text(), &longitude.text()) else {
                nav.toast(&gettext(
                    "Latitude must be within ±90 and longitude within ±180",
                ));
                return;
            };
            let value = tdlib::types::BusinessLocation {
                location: position.map(|(latitude, longitude)| tdlib::types::Location {
                    latitude,
                    longitude,
                    horizontal_accuracy: 0.0,
                }),
                address: text,
            };
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_location(Some(value), client_id).await?;
                    nav.toast(&gettext("Location saved"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    let actions = adw::PreferencesGroup::new();
    let remove = profile::button_row(&gettext("Remove Location"), true);
    remove.set_visible(current.is_some());
    remove.connect_activated({
        let nav = nav.clone();
        move |_| {
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_location(None, client_id).await?;
                    nav.toast(&gettext("Location removed"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    actions.add(&remove);
    prefs.add(&actions);
    page
}

// --- Start page ---

fn start_page_page(
    nav: &Nav,
    current: Option<tdlib::types::BusinessStartPage>,
) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Start Page"));
    let group = profile::group(&prefs, &gettext("Introduction"));
    group.set_description(Some(&gettext(
        "Shown in an empty chat with you, before the first message.",
    )));
    let title = adw::EntryRow::builder().title(gettext("Title")).build();
    let message = adw::EntryRow::builder().title(gettext("Message")).build();
    group.add(&title);
    group.add(&message);
    if let Some(current) = &current {
        title.set_text(&current.title);
        message.set_text(&current.message);
    }

    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let value = tdlib::types::InputBusinessStartPage {
                title: title.text().trim().to_owned(),
                message: message.text().trim().to_owned(),
                // Keeping or changing the sticker is not offered here; `None`
                // lets Telegram choose a greeting sticker.
                sticker: None,
            };
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_start_page(Some(value), client_id).await?;
                    nav.toast(&gettext("Start page saved"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    let actions = adw::PreferencesGroup::new();
    let remove = profile::button_row(&gettext("Reset to Default"), true);
    remove.set_visible(current.is_some());
    remove.connect_activated({
        let nav = nav.clone();
        move |_| {
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_business_start_page(None, client_id).await?;
                    nav.toast(&gettext("Start page reset"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    actions.add(&remove);
    prefs.add(&actions);
    page
}

// --- Links to chat ---

fn chat_links_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Links to Chat"));
    let actions = adw::PreferencesGroup::new();
    let create = profile::button_row(&gettext("Create a Link"), false);
    actions.add(&create);
    prefs.add(&actions);
    create.connect_activated({
        let nav = nav.clone();
        move |_| nav.push(&chat_link_editor(&nav, None))
    });

    let group = profile::group(&prefs, &gettext("Your Links"));
    group.set_description(Some(&gettext(
        "Each link opens a chat with you and puts its text into the message field.",
    )));

    // The list is rebuilt whenever the page is shown again (after an edit).
    let rows: std::rc::Rc<std::cell::RefCell<Vec<adw::ActionRow>>> = Default::default();
    let reload = {
        let nav = nav.clone();
        let group = group.downgrade();
        move || {
            let client_id = nav.client_id();
            let group = group.clone();
            let rows = rows.clone();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    let tdlib::enums::BusinessChatLinks::BusinessChatLinks(data) =
                        tdlib::functions::get_business_chat_links(client_id).await?;
                    let Some(group) = group.upgrade() else {
                        return Ok(());
                    };
                    for row in rows.take() {
                        group.remove(&row);
                    }
                    for link in data.links {
                        let title = if link.title.is_empty() {
                            profile::display_link(&link.link).to_owned()
                        } else {
                            link.title.clone()
                        };
                        let clicks = ngettext_f(
                            "{count} click",
                            "{count} clicks",
                            link.view_count.max(0) as u32,
                            &[("count", &link.view_count.to_string())],
                        );
                        let subtitle = if link.text.text.is_empty() {
                            clicks
                        } else {
                            format!("{clicks} · {}", link.text.text)
                        };
                        let row = profile::link_row(&title, &subtitle, None);
                        row.set_subtitle_lines(2);
                        let nav = nav.clone();
                        row.connect_activated(move |_| {
                            nav.push(&chat_link_editor(&nav, Some(link.clone())))
                        });
                        group.add(&row);
                        rows.borrow_mut().push(row);
                    }
                    Ok(())
                }
            });
        }
    };
    page.connect_showing(move |_| reload());
    page
}

fn chat_link_editor(
    nav: &Nav,
    current: Option<tdlib::types::BusinessChatLink>,
) -> adw::NavigationPage {
    let title_text = if current.is_some() {
        gettext("Edit Link")
    } else {
        gettext("New Link")
    };
    let (page, header, prefs) = profile::prefs_page(&title_text);
    let group = adw::PreferencesGroup::new();
    let title = adw::EntryRow::builder()
        .title(gettext("Name (only you see it)"))
        .build();
    let text = adw::EntryRow::builder()
        .title(gettext("Text for the message field"))
        .build();
    group.add(&title);
    group.add(&text);
    prefs.add(&group);

    if let Some(current) = &current {
        title.set_text(&current.title);
        text.set_text(&current.text.text);

        let link_group = adw::PreferencesGroup::new();
        let link_row =
            profile::property_row(&gettext("Link"), profile::display_link(&current.link));
        profile::make_copyable(&link_row, nav, &current.link);
        link_row.add_suffix(&gtk::Image::from_icon_name("edit-copy-symbolic"));
        link_group.add(&link_row);
        prefs.add(&link_group);
    }

    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    let link = current.as_ref().map(|current| current.link.clone());
    save.connect_clicked({
        let nav = nav.clone();
        let link = link.clone();
        move |_| {
            // Plain text only: entities of an existing link are not kept.
            let info = tdlib::types::InputBusinessChatLink {
                text: tdlib::types::FormattedText {
                    text: text.text().to_string(),
                    entities: Vec::new(),
                },
                title: title.text().trim().to_owned(),
            };
            let client_id = nav.client_id();
            let link = link.clone();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    match link {
                        Some(link) => {
                            tdlib::functions::edit_business_chat_link(link, info, client_id)
                                .await?;
                        }
                        None => {
                            tdlib::functions::create_business_chat_link(info, client_id).await?;
                        }
                    }
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    if let Some(link) = link {
        let actions = adw::PreferencesGroup::new();
        let delete = profile::button_row(&gettext("Delete Link"), true);
        delete.connect_activated({
            let nav = nav.clone();
            move |_| {
                let client_id = nav.client_id();
                let link = link.clone();
                run(&nav, {
                    let nav = nav.clone();
                    async move {
                        let confirmed = profile::confirm(
                            &nav,
                            &gettext("Delete the Link?"),
                            &gettext("People who have the link will no longer be able to use it."),
                            &gettext("_Delete"),
                        )
                        .await;
                        if confirmed {
                            tdlib::functions::delete_business_chat_link(link, client_id).await?;
                            nav.pop();
                        }
                        Ok(())
                    }
                });
            }
        });
        actions.add(&delete);
        prefs.add(&actions);
    }
    page
}

// --- Connected bot ---

fn connected_bot_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Chatbot"));
    let client_id = nav.client_id();

    let current = profile::group(&prefs, &gettext("Connected Bot"));
    let current_row = adw::ActionRow::builder()
        .title(gettext("No bot is connected"))
        .subtitle_lines(0)
        .build();
    current.add(&current_row);
    let disconnect = profile::button_row(&gettext("Disconnect the Bot"), true);
    disconnect.set_visible(false);
    current.add(&disconnect);

    let connect = profile::group(&prefs, &gettext("Connect a Bot"));
    connect.set_description(Some(&gettext(
        "The bot will see your private chats and may answer in them. Only connect bots you trust.",
    )));
    let username = adw::EntryRow::builder()
        .title(gettext("Bot Username"))
        .build();
    connect.add(&username);
    let can_reply = adw::SwitchRow::builder()
        .title(gettext("Let the Bot Reply"))
        .subtitle(gettext("Otherwise it can only read the messages"))
        .active(true)
        .build();
    connect.add(&can_reply);
    let recipients = messages::RecipientsEditor::new(&prefs, None);
    let actions = adw::PreferencesGroup::new();
    let connect_button = profile::button_row(&gettext("Connect"), false);
    connect_button.add_css_class("suggested-action");
    actions.add(&connect_button);
    prefs.add(&actions);

    // The current connection.
    let connected_bot_id = std::rc::Rc::new(std::cell::Cell::new(0i64));
    nav.run({
        let nav = nav.clone();
        let current_row = current_row.downgrade();
        let disconnect = disconnect.downgrade();
        let connected_bot_id = connected_bot_id.clone();
        async move {
            // TDLib answers with an error when no bot is connected.
            let Ok(tdlib::enums::BusinessConnectedBotInfo::BusinessConnectedBotInfo(info)) =
                tdlib::functions::get_business_connected_bot(client_id).await
            else {
                return Ok(());
            };
            let (Some(row), Some(disconnect)) = (current_row.upgrade(), disconnect.upgrade())
            else {
                return Ok(());
            };
            connected_bot_id.set(info.bot.bot_user_id);
            let name = nav
                .session()
                .try_user(info.bot.bot_user_id)
                .map(|user| strings::user_display_name(&user, true))
                .unwrap_or_else(|| info.bot.bot_user_id.to_string());
            row.set_title(&glib::markup_escape_text(&name));
            let mut details = vec![if info.bot.rights.can_reply {
                gettext("Can read and reply")
            } else {
                gettext("Can read messages")
            }];
            details.push(messages::recipients_summary(&info.bot.recipients));
            if info.connection_date > 0 {
                details.push(gettext_f(
                    "Connected on {date}",
                    &[("date", &super::premium::date_text(info.connection_date))],
                ));
            }
            row.set_subtitle(&glib::markup_escape_text(&details.join("\n")));
            disconnect.set_visible(true);
            Ok(())
        }
    });

    disconnect.connect_activated({
        let nav = nav.clone();
        let connected_bot_id = connected_bot_id.clone();
        move |_| {
            let bot_user_id = connected_bot_id.get();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::delete_business_connected_bot(bot_user_id, client_id).await?;
                    nav.toast(&gettext("The bot is disconnected"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    connect_button.connect_activated({
        let nav = nav.clone();
        move |_| {
            let name = username.text().trim().trim_start_matches('@').to_owned();
            if name.is_empty() {
                nav.toast(&gettext("Enter the bot's username"));
                return;
            }
            let rights = tdlib::types::BusinessBotRights {
                can_reply: can_reply.is_active(),
                can_read_messages: true,
                ..Default::default()
            };
            let recipients = recipients.value();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    let tdlib::enums::Chat::Chat(chat) =
                        tdlib::functions::search_public_chat(name, client_id).await?;
                    let tdlib::enums::ChatType::Private(private) = chat.r#type else {
                        nav.toast(&gettext("This username does not belong to a bot"));
                        return Ok(());
                    };
                    tdlib::functions::set_business_connected_bot(
                        tdlib::types::BusinessConnectedBot {
                            bot_user_id: private.user_id,
                            recipients,
                            rights,
                        },
                        client_id,
                    )
                    .await?;
                    nav.toast(&gettext("The bot is connected"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });

    page
}

// --- Paid messages ---

fn paid_messages_page(nav: &Nav) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("Paid Messages"));
    let client_id = nav.client_id();
    let group = adw::PreferencesGroup::new();
    group.set_description(Some(&gettext(
        "People who are not in your contacts pay this many Stars for every message they send you. Charging for messages requires that anyone may start a chat with you.",
    )));
    let allow = adw::SwitchRow::builder()
        .title(gettext("Allow Messages from Everyone"))
        .subtitle(gettext(
            "When off, only contacts and Premium users can start a chat",
        ))
        .active(true)
        .build();
    let price = adw::SpinRow::with_range(0.0, 10_000.0, 1.0);
    price.set_title(&gettext("Stars per Message"));
    group.add(&allow);
    group.add(&price);
    prefs.add(&group);

    nav.run({
        let allow = allow.downgrade();
        let price = price.downgrade();
        async move {
            // The upper bound is a server option.
            if let Ok(tdlib::enums::OptionValue::Integer(max)) =
                tdlib::functions::get_option("paid_message_star_count_max".into(), client_id).await
                && let Some(price) = price.upgrade()
                && max.value > 0
            {
                price.set_range(0.0, max.value as f64);
            }
            let tdlib::enums::NewChatPrivacySettings::NewChatPrivacySettings(settings) =
                tdlib::functions::get_new_chat_privacy_settings(client_id).await?;
            if let (Some(allow), Some(price)) = (allow.upgrade(), price.upgrade()) {
                allow.set_active(settings.allow_new_chats_from_unknown_users);
                price.set_value(settings.incoming_paid_message_star_count as f64);
            }
            Ok(())
        }
    });

    let save = profile::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let star_count = price.value().round() as i64;
            if star_count > 0 && !allow.is_active() {
                nav.toast(&gettext(
                    "Messages from everyone must be allowed to charge for them",
                ));
                return;
            }
            let settings = tdlib::types::NewChatPrivacySettings {
                allow_new_chats_from_unknown_users: allow.is_active(),
                incoming_paid_message_star_count: star_count,
            };
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_new_chat_privacy_settings(settings, client_id).await?;
                    nav.toast(&gettext("Saved"));
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates() {
        assert_eq!(parse_coordinates("", " "), Ok(None));
        assert_eq!(
            parse_coordinates("52.52", "13,405"),
            Ok(Some((52.52, 13.405)))
        );
        assert_eq!(parse_coordinates("-90", "180"), Ok(Some((-90.0, 180.0))));
        // Only one of the two, out of range, or not a number.
        assert_eq!(parse_coordinates("52.52", ""), Err(()));
        assert_eq!(parse_coordinates("91", "0"), Err(()));
        assert_eq!(parse_coordinates("0", "181"), Err(()));
        assert_eq!(parse_coordinates("north", "east"), Err(()));
    }
}

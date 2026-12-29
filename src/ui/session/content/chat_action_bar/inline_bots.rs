//! Inline bots: `@botusername query` typed at the start of the entry asks
//! the bot for results, shown in a popup above the entry.

use std::time::Duration;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::ChatActionBarState;
use super::compose::inline_results::InlineResultsPopup;
use crate::ui;
use crate::utils;

/// Typing pause before the bot is queried.
const DEBOUNCE: Duration = Duration::from_millis(400);

/// The inline query the popup currently belongs to.
#[derive(Debug, Clone, Default)]
pub(super) struct InlineState {
    /// The resolved inline bot, 0 while none is active.
    pub(super) bot_user_id: i64,
    pub(super) query: String,
    /// Identifier of the answered query, needed to send one of its results.
    pub(super) query_id: i64,
    /// Offset of the next page; empty when there is none.
    pub(super) next_offset: String,
    pub(super) loading_more: bool,
    /// The bot's "switch to private chat" button.
    pub(super) switch: Option<tdlib::enums::InlineQueryResultsButtonType>,
}

impl ChatActionBar {
    /// True while the entry holds a query for a resolved inline bot.
    pub(super) fn inline_query_active(&self) -> bool {
        self.imp().inline.borrow().bot_user_id != 0
    }

    fn inline_popup(&self) -> std::rc::Rc<InlineResultsPopup> {
        let imp = self.imp();
        imp.inline_popup
            .get_or_init(|| {
                let popup = InlineResultsPopup::new(&*imp.message_entry);
                popup.connect_selected(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |result_id| obj.send_inline_result(result_id)
                ));
                popup.connect_load_more(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.load_more_inline_results()
                ));
                popup.connect_switch_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.inline_switch_clicked()
                ));
                popup
            })
            .clone()
    }

    pub(super) fn close_inline_results(&self) {
        let imp = self.imp();
        imp.inline_generation
            .set(imp.inline_generation.get().wrapping_add(1));
        if let Some(source) = imp.inline_debounce.take() {
            source.remove();
        }
        imp.inline.replace(InlineState::default());
        imp.inline_result_queries.borrow_mut().clear();
        if let Some(popup) = imp.inline_popup.get() {
            popup.popdown();
        }
    }

    /// Called on every text change.
    pub(super) fn schedule_inline_query(&self) {
        let imp = self.imp();
        let text = imp
            .message_entry
            .formatted_text()
            .map(|text| text.0.text)
            .unwrap_or_default();
        let editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));
        let Some((username, query)) = utils::compose::inline_bot_query(&text)
            .filter(|_| !editing)
            .map(|(username, query)| (username.to_lowercase(), query.to_owned()))
        else {
            if self.inline_query_active()
                || imp.inline_popup.get().is_some_and(|p| p.is_visible())
                || imp.inline_debounce.borrow().is_some()
            {
                self.close_inline_results();
            }
            return;
        };

        imp.inline_generation
            .set(imp.inline_generation.get().wrapping_add(1));
        let generation = imp.inline_generation.get();
        if let Some(source) = imp.inline_debounce.take() {
            source.remove();
        }
        let source = glib::timeout_add_local_once(
            DEBOUNCE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().inline_debounce.replace(None);
                    utils::spawn(clone!(
                        #[weak]
                        obj,
                        async move {
                            obj.run_inline_query(username, query, generation).await;
                        }
                    ));
                }
            ),
        );
        imp.inline_debounce.replace(Some(source));
    }

    /// Resolves `username` to an inline bot, remembering the answer (also a
    /// negative one) for the session of this bar.
    async fn resolve_inline_bot(&self, username: &str, client_id: i32) -> Option<i64> {
        if let Some(known) = self.imp().inline_bots.borrow().get(username) {
            return *known;
        }

        let user_id = match tdlib::functions::search_public_chat(username.to_owned(), client_id)
            .await
        {
            Ok(tdlib::enums::Chat::Chat(chat)) => match chat.r#type {
                tdlib::enums::ChatType::Private(data) => Some(data.user_id),
                _ => None,
            },
            Err(_) => None,
        };
        let bot = match user_id {
            Some(user_id) => match tdlib::functions::get_user(user_id, client_id).await {
                Ok(tdlib::enums::User::User(user)) => match user.r#type {
                    tdlib::enums::UserType::Bot(bot) if bot.is_inline => Some(user_id),
                    _ => None,
                },
                Err(_) => None,
            },
            None => None,
        };
        self.imp()
            .inline_bots
            .borrow_mut()
            .insert(username.to_owned(), bot);
        bot
    }

    async fn run_inline_query(&self, username: String, query: String, generation: u64) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let session = chat.session_();
        let client_id = session.client_().id();

        let bot = self.resolve_inline_bot(&username, client_id).await;
        if imp.inline_generation.get() != generation {
            return;
        }
        let Some(bot_user_id) = bot else {
            // An ordinary mention, not an inline bot.
            imp.inline.replace(InlineState::default());
            if let Some(popup) = imp.inline_popup.get() {
                popup.popdown();
            }
            return;
        };
        // Known to be a bot query from here on, so Enter no longer sends the
        // raw text even while the results are still loading.
        {
            let mut state = imp.inline.borrow_mut();
            state.bot_user_id = bot_user_id;
            state.query = query.clone();
        }

        let result = tdlib::functions::get_inline_query_results(
            bot_user_id,
            chat.id(),
            None,
            query,
            String::new(),
            client_id,
        )
        .await;
        if imp.inline_generation.get() != generation {
            return;
        }
        match result {
            Ok(tdlib::enums::InlineQueryResults::InlineQueryResults(results)) => {
                {
                    let mut state = imp.inline.borrow_mut();
                    state.query_id = results.inline_query_id;
                    state.next_offset = results.next_offset;
                    state.loading_more = false;
                    state.switch = results.button.as_ref().map(|b| b.r#type.clone());
                }
                // Every page has its own query id; remember which one each
                // result must be sent with.
                imp.inline_result_queries.replace(
                    results
                        .results
                        .iter()
                        .map(|r| (result_id(r), results.inline_query_id))
                        .collect(),
                );
                self.inline_popup().show_results(
                    &session,
                    &results.results,
                    results.button.as_ref().map(|b| b.text.as_str()),
                    false,
                );
            }
            Err(e) => {
                log::debug!("Inline query failed: {}", e.message);
                if let Some(popup) = imp.inline_popup.get() {
                    popup.popdown();
                }
            }
        }
    }

    fn load_more_inline_results(&self) {
        let imp = self.imp();
        let (bot_user_id, query, offset) = {
            let mut state = imp.inline.borrow_mut();
            if state.bot_user_id == 0 || state.next_offset.is_empty() || state.loading_more {
                return;
            }
            state.loading_more = true;
            (
                state.bot_user_id,
                state.query.clone(),
                state.next_offset.clone(),
            )
        };
        let Some(chat) = self.chat() else {
            return;
        };
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();
        let generation = imp.inline_generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_inline_query_results(
                    bot_user_id,
                    chat_id,
                    None,
                    query,
                    offset,
                    client_id,
                )
                .await;
                let imp = obj.imp();
                if imp.inline_generation.get() != generation {
                    return;
                }
                match result {
                    Ok(tdlib::enums::InlineQueryResults::InlineQueryResults(results)) => {
                        {
                            let mut state = imp.inline.borrow_mut();
                            state.next_offset = results.next_offset;
                            state.loading_more = false;
                        }
                        imp.inline_result_queries.borrow_mut().extend(
                            results
                                .results
                                .iter()
                                .map(|r| (result_id(r), results.inline_query_id)),
                        );
                        obj.inline_popup()
                            .show_results(&session, &results.results, None, true);
                    }
                    Err(e) => {
                        log::debug!("Inline query paging failed: {}", e.message);
                        let mut state = imp.inline.borrow_mut();
                        state.next_offset.clear();
                        state.loading_more = false;
                    }
                }
            }
        ));
    }

    fn send_inline_result(&self, result_id: String) {
        let imp = self.imp();
        // A result of an earlier page keeps the query id it arrived with.
        let query_id = imp
            .inline_result_queries
            .borrow()
            .get(&result_id)
            .copied()
            .unwrap_or_else(|| imp.inline.borrow().query_id);
        let Some(target) = self.send_target() else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::send_inline_query_result_message(
                    target.chat_id,
                    target.topic,
                    target.reply_to,
                    None,
                    query_id,
                    result_id,
                    false,
                    target.client_id,
                )
                .await;
                match result {
                    Ok(_) => {
                        obj.close_inline_results();
                        obj.reset();
                    }
                    Err(e) => {
                        log::warn!("Error sending an inline result: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }

    /// The button above the results: open the bot's private chat and start
    /// it with the given parameter.
    fn inline_switch_clicked(&self) {
        let imp = self.imp();
        let (bot_user_id, switch) = {
            let state = imp.inline.borrow();
            (state.bot_user_id, state.switch.clone())
        };
        let Some(chat) = self.chat() else {
            return;
        };
        match switch {
            Some(tdlib::enums::InlineQueryResultsButtonType::StartBot(data)) => {
                let client_id = chat.session_().client_().id();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let bot_chat =
                            tdlib::functions::create_private_chat(bot_user_id, false, client_id)
                                .await;
                        let bot_chat_id = match bot_chat {
                            Ok(tdlib::enums::Chat::Chat(chat)) => chat.id,
                            Err(e) => {
                                utils::show_toast(&obj, e.message);
                                return;
                            }
                        };
                        if let Err(e) = tdlib::functions::send_bot_start_message(
                            bot_user_id,
                            bot_chat_id,
                            data.parameter,
                            client_id,
                        )
                        .await
                        {
                            utils::show_toast(&obj, e.message);
                            return;
                        }
                        obj.close_inline_results();
                        obj.reset();
                        if let Some(session) = utils::ancestor::<_, ui::Session>(&obj) {
                            session.select_chat(bot_chat_id);
                        }
                    }
                ));
            }
            Some(tdlib::enums::InlineQueryResultsButtonType::WebApp(_)) => {
                utils::show_toast(self, gettext("Mini apps are not supported yet"));
            }
            None => {}
        }
    }
}

fn result_id(result: &tdlib::enums::InlineQueryResult) -> String {
    super::compose::inline_results::result_view(result).id
}

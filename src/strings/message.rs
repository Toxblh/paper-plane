use std::borrow::Cow;

use gettextrs::gettext;
use gtk::glib;
use unicode_segmentation::UnicodeSegmentation;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings::user_display_name;
use crate::types::MessageId;
use crate::utils;

fn truncate_with_ellipsis(text: &str, len: usize) -> Cow<'_, str> {
    if text.graphemes(true).count() <= len {
        Cow::Borrowed(text)
    } else if len == 0 {
        Cow::Borrowed("")
    } else {
        Cow::Owned(text.graphemes(true).take(len).chain(["…"]).collect())
    }
}

pub(crate) fn message_sender(sender: &model::MessageSender, use_full_name: bool) -> String {
    match sender {
        model::MessageSender::Chat(chat) => chat.title(),
        model::MessageSender::User(user) => user_display_name(user, use_full_name),
    }
}

pub(crate) fn message_content(message: &model::Message) -> String {
    use tdlib::enums::MessageContent::*;

    let sender = message.sender();
    let chat = message.chat_();

    match message.content().0 {
        MessageText(data) => data.text.text,
        MessageRichMessage(data) => {
            let summary = crate::utils::rich_message_summary(&data.message);
            if summary.is_empty() {
                gettext("Unsupported Message")
            } else {
                summary
            }
        }
        MessageLocation(_) => gettext("Location"),
        MessageLiveLocation(_) => gettext("Live Location"),
        MessageAnimation(data) => message_animation(&data.caption.text),
        MessageAudio(data) => {
            message_audio(&data.audio.title, &data.audio.performer, &data.caption.text)
        }
        MessageDocument(data) => message_document(&data.document.file_name, &data.caption.text),
        MessagePhoto(data) => message_photo(&data.caption.text),
        MessageExpiredPhoto => gettext("Photo has expired"),
        MessageSticker(data) => message_sticker(&data.sticker.emoji),
        MessageVideo(data) => message_video(&data.caption.text),
        MessageExpiredVideo => gettext("Video has expired"),
        MessageVideoNote(_) => gettext("Video Message"),
        MessageVoiceNote(data) => message_voice_note(&data.caption.text),
        MessageAnimatedEmoji(data) => data.emoji,
        MessageDice(data) => data.emoji,
        MessageCall(data) => message_call(
            &data.discard_reason,
            data.is_video,
            data.duration,
            message.is_outgoing(),
        ),
        MessageBasicGroupChatCreate(data) => message_basic_group_chat_create(&data.title, &sender),
        MessageSupergroupChatCreate(data) => {
            message_supergroup_chat_create(&data.title, &chat, &sender)
        }
        MessageChatChangeTitle(data) => message_chat_change_title(&data.title, &chat, &sender),
        MessageChatChangePhoto(_) => message_chat_change_photo(&chat, &sender),
        MessageChatDeletePhoto => message_chat_delete_photo(&chat, &sender),
        MessageChatAddMembers(data) => {
            let added_users = data
                .member_user_ids
                .into_iter()
                .map(|id| chat.session_().user_or_fetch(id))
                .collect::<Vec<_>>();
            message_chat_add_members(&sender, &added_users)
        }
        MessageChatJoinByLink => message_chat_join_by_link(&sender),
        MessageChatJoinByRequest => message_chat_join_by_request(&sender),
        MessageChatDeleteMember(data) => {
            let deleted_user = chat.session_().user_or_fetch(data.user_id);
            message_chat_delete_member(&deleted_user, &sender)
        }
        MessagePinMessage(data) => message_pin_message(data.message_id, &chat, &sender),
        MessageScreenshotTaken => gettext_f(
            "{sender} took a screenshot!",
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageGameScore(data) => message_game_score(&data, &chat, &sender),
        MessageContactRegistered => message_contact_registered(&sender),
        MessageForumTopicCreated(_) => gettext_f(
            "{sender} created the topic",
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageForumTopicEdited(data) => {
            let sender_name = message_sender(&sender, true);
            if !data.name.is_empty() && data.edit_icon_custom_emoji_id {
                gettext_f("{sender} edited the topic", &[("sender", &sender_name)])
            } else if !data.name.is_empty() {
                gettext_f("{sender} renamed the topic", &[("sender", &sender_name)])
            } else {
                gettext_f(
                    "{sender} changed the topic icon",
                    &[("sender", &sender_name)],
                )
            }
        }
        MessageForumTopicIsClosedToggled(data) => gettext_f(
            if data.is_closed {
                "{sender} closed the topic"
            } else {
                "{sender} reopened the topic"
            },
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageForumTopicIsHiddenToggled(data) => gettext_f(
            if data.is_hidden {
                "{sender} hid the General topic"
            } else {
                "{sender} showed the General topic"
            },
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageVenue(data) => gettext_f("Location, {venue}", &[("venue", &data.venue.title)]),
        MessageExpiredVideoNote => gettext("Video message has expired"),
        MessageExpiredVoiceNote => gettext("Voice message has expired"),
        MessageContact(data) => gettext_f(
            "Contact, {name}",
            &[(
                "name",
                &contact_name(&data.contact.first_name, &data.contact.last_name),
            )],
        ),
        MessageGame(data) => format!("🎮 {}", data.game.title),
        MessagePoll(data) => format!("📊 {}", data.poll.question.text),
        MessageStakeDice(data) => gettext_f(
            "🎲 Stake of {amount}",
            &[("amount", &format_gram(data.stake_gram_amount))],
        ),
        MessageStory(data) => {
            if data.via_mention {
                gettext_f(
                    "{sender} mentioned you in a story",
                    &[("sender", &message_sender(&sender, true))],
                )
            } else {
                gettext("Story")
            }
        }
        MessageChecklist(data) => {
            gettext_f("Checklist: {title}", &[("title", &data.list.title.text)])
        }
        MessageInvoice(data) => {
            gettext_f("Invoice: {title}", &[("title", &data.product_info.title)])
        }
        MessagePaidMedia(data) => {
            let price = stars_text(data.star_count);
            if data.caption.text.is_empty() {
                gettext_f("Paid media for {price}", &[("price", &price)])
            } else {
                gettext_f(
                    "Paid media for {price}, {caption}",
                    &[("price", &price), ("caption", &data.caption.text)],
                )
            }
        }
        MessageGiveaway(data) => gettext_f(
            "Giveaway: {prize}",
            &[(
                "prize",
                &giveaway_prize_text(&data.prize, data.winner_count),
            )],
        ),
        MessageGiveawayWinners(data) => {
            giveaway_winners_title(data.winner_count, data.was_refunded)
        }
        MessageGroupCall(data) => message_group_call(&data, message.is_outgoing()),
        MessageVideoChatScheduled(data) => {
            let date = format_date_time(data.start_date);
            if is_channel(&chat) {
                gettext_f("Live stream scheduled on {date}", &[("date", &date)])
            } else {
                gettext_f("Video chat scheduled on {date}", &[("date", &date)])
            }
        }
        MessageVideoChatStarted(_) => {
            if is_channel(&chat) {
                gettext("Live stream started")
            } else {
                gettext_f(
                    "{sender} started a video chat",
                    &[("sender", &message_sender(&sender, true))],
                )
            }
        }
        MessageVideoChatEnded(data) => {
            let duration = utils::human_friendly_duration(data.duration);
            if is_channel(&chat) {
                gettext_f(
                    "Live stream finished ({duration})",
                    &[("duration", &duration)],
                )
            } else {
                gettext_f(
                    "{sender} ended the video chat ({duration})",
                    &[
                        ("sender", &message_sender(&sender, true)),
                        ("duration", &duration),
                    ],
                )
            }
        }
        MessageInviteVideoChatParticipants(data) => gettext_f(
            "{sender} invited {users} to the video chat",
            &[
                ("sender", &message_sender(&sender, true)),
                ("users", &user_names(&chat, &data.user_ids)),
            ],
        ),
        MessagePollOptionAdded(data) => gettext_f(
            "{sender} added the option “{option}” to the poll",
            &[
                ("sender", &message_sender(&sender, true)),
                ("option", &data.text.text),
            ],
        ),
        MessagePollOptionDeleted(data) => gettext_f(
            "{sender} removed the option “{option}” from the poll",
            &[
                ("sender", &message_sender(&sender, true)),
                ("option", &data.text.text),
            ],
        ),
        MessageChatOwnerLeft(data) => {
            let sender_name = message_sender(&sender, true);
            if data.new_owner_user_id == 0 {
                gettext_f(
                    "The owner {sender} left the group",
                    &[("sender", &sender_name)],
                )
            } else {
                gettext_f(
                    "The owner {sender} left the group. {user} will become the new owner",
                    &[
                        ("sender", &sender_name),
                        ("user", &user_name(&chat, data.new_owner_user_id)),
                    ],
                )
            }
        }
        MessageChatOwnerChanged(data) => gettext_f(
            "{user} is now the owner of the group",
            &[("user", &user_name(&chat, data.new_owner_user_id))],
        ),
        MessageChatHasProtectedContentToggled(data) => {
            let sender_name = message_sender(&sender, true);
            let text = match (
                data.old_has_protected_content,
                data.new_has_protected_content,
            ) {
                (false, true) => gettext("{sender} restricted saving and forwarding content"),
                (true, false) => gettext("{sender} allowed saving and forwarding content"),
                // The setting did not change: the request to change it was rejected.
                (true, true) => {
                    gettext("{sender} declined the request to allow saving and forwarding content")
                }
                (false, false) => gettext(
                    "{sender} declined the request to restrict saving and forwarding content",
                ),
            };
            utils::freplace(text, &[("sender", &sender_name)])
        }
        MessageChatHasProtectedContentDisableRequested(data) => {
            if data.is_expired {
                gettext("The request to allow saving and forwarding content has expired")
            } else {
                gettext_f(
                    "{sender} requested to allow saving and forwarding content",
                    &[("sender", &message_sender(&sender, true))],
                )
            }
        }
        MessageChatAddedToCommunity(_) => gettext_f(
            "{sender} added the chat to a community",
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageChatRemovedFromCommunity => gettext_f(
            "{sender} removed the chat from the community",
            &[("sender", &message_sender(&sender, true))],
        ),
        MessageChatUpgradeTo(_) | MessageChatUpgradeFrom(_) => {
            gettext("This group was upgraded to a supergroup")
        }
        MessageChatSetBackground(data) => {
            if is_channel(&chat) {
                gettext("Channel set a new wallpaper")
            } else {
                gettext_f(
                    if data.old_background_message_id != 0 {
                        "{sender} set the same wallpaper for this chat"
                    } else {
                        "{sender} set a new wallpaper for this chat"
                    },
                    &[("sender", &message_sender(&sender, true))],
                )
            }
        }
        MessageChatSetTheme(data) => {
            let sender_name = message_sender(&sender, true);
            match data.theme {
                Some(tdlib::enums::ChatTheme::Emoji(theme)) => gettext_f(
                    "{sender} changed the chat theme to {theme}",
                    &[("sender", &sender_name), ("theme", &theme.name)],
                ),
                Some(tdlib::enums::ChatTheme::Gift(_)) => gettext_f(
                    "{sender} changed the chat theme to a gift theme",
                    &[("sender", &sender_name)],
                ),
                None => gettext_f(
                    "{sender} disabled the chat theme",
                    &[("sender", &sender_name)],
                ),
            }
        }
        MessageChatSetMessageAutoDeleteTime(data) => {
            let duration = auto_delete_duration(data.message_auto_delete_time);
            if data.from_user_id != 0 && data.message_auto_delete_time != 0 {
                gettext_f(
                    "{user} uses a self-destruct timer for all chats. New messages in this chat will be automatically deleted after {duration}",
                    &[
                        ("user", &user_name(&chat, data.from_user_id)),
                        ("duration", &duration),
                    ],
                )
            } else if is_channel(&chat) {
                if data.message_auto_delete_time == 0 {
                    gettext("Messages in this channel will no longer be automatically deleted")
                } else {
                    gettext_f(
                        "Messages in this channel will be automatically deleted after {duration}",
                        &[("duration", &duration)],
                    )
                }
            } else if data.message_auto_delete_time == 0 {
                gettext_f(
                    "{sender} disabled the auto-delete timer",
                    &[("sender", &message_sender(&sender, true))],
                )
            } else {
                gettext_f(
                    "{sender} set messages to auto-delete in {duration}",
                    &[
                        ("sender", &message_sender(&sender, true)),
                        ("duration", &duration),
                    ],
                )
            }
        }
        MessageChatBoost(data) => ngettext_f(
            "{sender} boosted the group",
            "{sender} boosted the group {count} times",
            data.boost_count.max(1) as u32,
            &[
                ("sender", &message_sender(&sender, true)),
                ("count", &data.boost_count.to_string()),
            ],
        ),
        MessageSuggestProfilePhoto(_) => {
            if message.is_outgoing() {
                gettext_f(
                    "You suggested {user} to use this photo for their account",
                    &[("user", &chat.title())],
                )
            } else {
                gettext_f(
                    "{sender} suggests you to use this photo for your account",
                    &[("sender", &message_sender(&sender, true))],
                )
            }
        }
        MessageSuggestBirthdate(data) => {
            let date = format_birthdate(&data.birthdate);
            if message.is_outgoing() {
                gettext_f(
                    "You suggested {user} to add the date of birth {date}",
                    &[("user", &chat.title()), ("date", &date)],
                )
            } else {
                gettext_f(
                    "{sender} suggests you to add your date of birth: {date}",
                    &[("sender", &message_sender(&sender, true)), ("date", &date)],
                )
            }
        }
        MessageCustomServiceAction(data) => data.text,
        MessageManagedBotCreated(data) => gettext_f(
            "{sender} created the bot {bot}",
            &[
                ("sender", &message_sender(&sender, true)),
                ("bot", &user_name(&chat, data.bot_user_id)),
            ],
        ),
        MessagePaymentSuccessful(data) => payment_successful_text(
            &format_price(&data.currency, data.total_amount),
            &chat.title(),
            &data.invoice_name,
            data.is_recurring,
            data.is_first_recurring,
            (data.subscription_until_date > 0)
                .then(|| format_date(data.subscription_until_date))
                .as_deref(),
        ),
        MessagePaymentSuccessfulBot(data) => gettext_f(
            "{sender} transferred {amount}",
            &[
                ("sender", &message_sender(&sender, true)),
                ("amount", &format_price(&data.currency, data.total_amount)),
            ],
        ),
        MessagePaymentRefunded(data) => gettext_f(
            "{sender} refunded {amount}",
            &[
                ("sender", &td_sender_name(&chat, &data.owner_id)),
                ("amount", &format_price(&data.currency, data.total_amount)),
            ],
        ),
        MessageGiftedPremium(data) => gifted_text(
            &chat,
            message.is_outgoing(),
            data.gifter_user_id,
            data.receiver_user_id,
            &gettext_f(
                "Telegram Premium for {duration}",
                &[(
                    "duration",
                    &premium_duration(data.month_count, data.day_count),
                )],
            ),
        ),
        MessagePremiumGiftCode(data) => {
            let duration = premium_duration(data.month_count, data.day_count);
            if data.is_unclaimed {
                gettext_f(
                    "Unclaimed giveaway prize: a Telegram Premium gift code for {duration}",
                    &[("duration", &duration)],
                )
            } else if let Some(creator) = data.creator_id.as_ref() {
                gettext_f(
                    if data.is_from_giveaway {
                        "You won a Telegram Premium gift code for {duration} in a giveaway by {sender}"
                    } else {
                        "You received a Telegram Premium gift code for {duration} from {sender}"
                    },
                    &[
                        ("duration", &duration),
                        ("sender", &td_sender_name(&chat, creator)),
                    ],
                )
            } else {
                gettext_f(
                    "You received a Telegram Premium gift code for {duration}",
                    &[("duration", &duration)],
                )
            }
        }
        MessageGiveawayCreated(data) => {
            let chat_title = chat.title();
            if data.star_count > 0 {
                gettext_f(
                    "{chat} just started a giveaway of {stars} to its followers",
                    &[
                        ("chat", &chat_title),
                        ("stars", &stars_text(data.star_count)),
                    ],
                )
            } else {
                gettext_f(
                    "{chat} just started a giveaway of Telegram Premium subscriptions to its followers",
                    &[("chat", &chat_title)],
                )
            }
        }
        MessageGiveawayCompleted(data) => giveaway_completed_text(
            data.winner_count,
            data.unclaimed_prize_count,
            data.is_star_giveaway,
        ),
        MessageGiftedStars(data) => gifted_text(
            &chat,
            message.is_outgoing(),
            data.gifter_user_id,
            data.receiver_user_id,
            &stars_text(data.star_count),
        ),
        MessageGiftedTon(data) => gifted_text(
            &chat,
            message.is_outgoing(),
            data.gifter_user_id,
            data.receiver_user_id,
            &format_gram(data.gram_amount),
        ),
        MessageGiveawayPrizeStars(data) => {
            let stars = stars_text(data.star_count);
            if data.is_unclaimed {
                gettext_f("Unclaimed giveaway prize: {stars}", &[("stars", &stars)])
            } else {
                gettext_f("You won {stars} in a giveaway", &[("stars", &stars)])
            }
        }
        MessageGift(data) => {
            let receiver = td_sender_name(&chat, &data.receiver_id);
            let giver = data
                .sender_id
                .as_ref()
                .map(|sender| td_sender_name(&chat, sender));
            let price = stars_text(data.gift.star_count);
            let args = [
                ("sender", giver.as_deref().unwrap_or_default()),
                ("receiver", receiver.as_str()),
                ("price", price.as_str()),
            ];
            let text = if data.was_refunded {
                gettext("The gift for {receiver} was refunded")
            } else if data.is_prepaid_upgrade {
                if giver.is_some() {
                    gettext("{sender} paid for an upgrade of the gift for {receiver}")
                } else {
                    gettext("An upgrade of the gift for {receiver} was paid")
                }
            } else if data.is_from_auction {
                gettext("{receiver} won a gift on an auction")
            } else if giver.is_some() {
                gettext("{sender} sent {receiver} a gift for {price}")
            } else {
                gettext("{receiver} received a gift for {price}")
            };
            utils::freplace(text, &args)
        }
        MessageUpgradedGift(data) => {
            use tdlib::enums::UpgradedGiftOrigin as Origin;

            let receiver = td_sender_name(&chat, &data.receiver_id);
            let giver = data
                .sender_id
                .as_ref()
                .map(|sender| td_sender_name(&chat, sender))
                .unwrap_or_else(|| gettext("Someone"));
            let gift = upgraded_gift_name(&data.gift.title, data.gift.number);
            let (text, price) = match data.origin {
                Origin::Upgrade(_) => (
                    gettext(
                        "{receiver} turned the gift from {sender} into the unique collectible {gift}",
                    ),
                    String::new(),
                ),
                Origin::Transfer => (
                    gettext("{sender} transferred the gift {gift} to {receiver}"),
                    String::new(),
                ),
                Origin::Resale(resale) => (
                    gettext("{sender} sent the gift {gift} to {receiver} for {price}"),
                    format_resale_price(&resale.price),
                ),
                Origin::Blockchain => (
                    gettext("{receiver} received the gift {gift} from the blockchain"),
                    String::new(),
                ),
                Origin::PrepaidUpgrade => (
                    gettext("{sender} upgraded the gift {gift} for {receiver}"),
                    String::new(),
                ),
                Origin::Offer(offer) => (
                    gettext("{sender} sold the gift {gift} to {receiver} for {price}"),
                    format_resale_price(&offer.price),
                ),
                Origin::Craft => (gettext("{receiver} crafted the gift {gift}"), String::new()),
            };
            utils::freplace(
                text,
                &[
                    ("sender", &giver),
                    ("receiver", &receiver),
                    ("gift", &gift),
                    ("price", &price),
                ],
            )
        }
        MessageRefundedUpgradedGift(data) => gettext_f(
            "The gift from {sender} for {receiver} was refunded",
            &[
                ("sender", &td_sender_name(&chat, &data.sender_id)),
                ("receiver", &td_sender_name(&chat, &data.receiver_id)),
            ],
        ),
        MessageUpgradedGiftPurchaseOffer(data) => {
            use tdlib::enums::GiftPurchaseOfferState as State;

            let text = match data.state {
                State::Pending => gettext("{sender} offered {price} for the gift {gift}"),
                State::Accepted => {
                    gettext("{sender} offered {price} for the gift {gift}. The offer was accepted")
                }
                State::Rejected => {
                    gettext("{sender} offered {price} for the gift {gift}. The offer was rejected")
                }
            };
            utils::freplace(
                text,
                &[
                    ("sender", &message_sender(&sender, true)),
                    ("price", &format_resale_price(&data.price)),
                    (
                        "gift",
                        &upgraded_gift_name(&data.gift.title, data.gift.number),
                    ),
                ],
            )
        }
        MessageUpgradedGiftPurchaseOfferRejected(data) => gettext_f(
            if data.was_expired {
                "The offer of {price} for the gift {gift} has expired"
            } else {
                "{sender} rejected the offer of {price} for the gift {gift}"
            },
            &[
                ("sender", &message_sender(&sender, true)),
                ("price", &format_resale_price(&data.price)),
                (
                    "gift",
                    &upgraded_gift_name(&data.gift.title, data.gift.number),
                ),
            ],
        ),
        MessagePaidMessagesRefunded(data) => ngettext_f(
            "{sender} refunded {stars} for {count} message",
            "{sender} refunded {stars} for {count} messages",
            data.message_count.max(0) as u32,
            &[
                ("sender", &message_sender(&sender, true)),
                ("stars", &stars_text(data.star_count)),
                ("count", &data.message_count.to_string()),
            ],
        ),
        MessagePaidMessagePriceChanged(data) => {
            let sender_name = message_sender(&sender, true);
            if data.paid_message_star_count == 0 {
                gettext_f(
                    "{sender} made messages in this group free",
                    &[("sender", &sender_name)],
                )
            } else {
                gettext_f(
                    "{sender} set the price of {stars} per message in this group",
                    &[
                        ("sender", &sender_name),
                        ("stars", &stars_text(data.paid_message_star_count)),
                    ],
                )
            }
        }
        MessageDirectMessagePriceChanged(data) => {
            direct_message_price_text(data.is_enabled, data.paid_message_star_count)
        }
        MessageChecklistTasksDone(data) => checklist_tasks_done_text(
            &message_sender(&sender, true),
            data.marked_as_done_task_ids.len(),
            data.marked_as_not_done_task_ids.len(),
        ),
        MessageChecklistTasksAdded(data) => {
            let sender_name = message_sender(&sender, true);
            match data.tasks.as_slice() {
                [task] => gettext_f(
                    "{sender} added the task “{task}” to the checklist",
                    &[("sender", &sender_name), ("task", &task.text.text)],
                ),
                tasks => ngettext_f(
                    "{sender} added {count} task to the checklist",
                    "{sender} added {count} tasks to the checklist",
                    tasks.len() as u32,
                    &[
                        ("sender", &sender_name),
                        ("count", &tasks.len().to_string()),
                    ],
                ),
            }
        }
        MessageSuggestedPostApprovalFailed(data) => gettext_f(
            "The suggested post could not be approved: not enough funds to pay {price}",
            &[("price", &format_suggested_post_price(&data.price))],
        ),
        MessageSuggestedPostApproved(data) => {
            let sender_name = message_sender(&sender, true);
            let date = format_date_time(data.send_date);
            match data.price.as_ref() {
                Some(price) => gettext_f(
                    "{sender} approved the suggested post for {price}. It will be published on {date}",
                    &[
                        ("sender", &sender_name),
                        ("price", &format_suggested_post_price(price)),
                        ("date", &date),
                    ],
                ),
                None => gettext_f(
                    "{sender} approved the suggested post. It will be published on {date}",
                    &[("sender", &sender_name), ("date", &date)],
                ),
            }
        }
        MessageSuggestedPostDeclined(data) => {
            let sender_name = message_sender(&sender, true);
            if data.comment.is_empty() {
                gettext_f(
                    "{sender} declined the suggested post",
                    &[("sender", &sender_name)],
                )
            } else {
                gettext_f(
                    "{sender} declined the suggested post: “{comment}”",
                    &[("sender", &sender_name), ("comment", &data.comment)],
                )
            }
        }
        MessageSuggestedPostPaid(data) => {
            let amount = if data.gram_amount > 0 {
                format_gram(data.gram_amount)
            } else {
                stars_text(data.star_amount.star_count)
            };
            gettext_f(
                "The suggested post was published and {amount} was received",
                &[("amount", &amount)],
            )
        }
        MessageSuggestedPostRefunded(data) => match data.reason {
            tdlib::enums::SuggestedPostRefundReason::PostDeleted => {
                gettext("The suggested post was deleted too early, the payment was refunded")
            }
            tdlib::enums::SuggestedPostRefundReason::PaymentRefunded => {
                gettext("The payment for the suggested post was refunded")
            }
        },
        MessageUsersShared(data) => {
            let ids = data
                .users
                .iter()
                .map(|user| user.user_id)
                .collect::<Vec<_>>();
            gettext_f(
                "You shared {users} with {bot}",
                &[("users", &user_names(&chat, &ids)), ("bot", &chat.title())],
            )
        }
        MessageChatShared(data) => {
            let shared = chat
                .session_()
                .try_chat(data.chat.chat_id)
                .map(|chat| chat.title())
                .unwrap_or_else(|| gettext("a chat"));
            gettext_f(
                "You shared {chat} with {bot}",
                &[("chat", &shared), ("bot", &chat.title())],
            )
        }
        MessageBotWriteAccessAllowed(data) => {
            use tdlib::enums::BotWriteAccessAllowReason as Reason;

            match data.reason {
                Reason::ConnectedWebsite(site) => gettext_f(
                    "You allowed this bot to message you when you logged in on {domain}",
                    &[("domain", &site.domain_name)],
                ),
                Reason::AddedToAttachmentMenu => gettext(
                    "You allowed this bot to message you when you added it to your attachment menu",
                ),
                Reason::LaunchedWebApp(app) => gettext_f(
                    "You allowed this bot to message you when you opened the app “{app}”",
                    &[("app", &app.web_app.title)],
                ),
                Reason::AcceptedRequest => gettext("You allowed this bot to message you"),
            }
        }
        MessageWebAppDataSent(data) => gettext_f(
            "Data from the “{button}” button was sent to the bot",
            &[("button", &data.button_text)],
        ),
        MessagePassportDataSent(data) => gettext_f(
            "{bot} received the following documents: {documents}",
            &[
                ("bot", &chat.title()),
                (
                    "documents",
                    &data
                        .types
                        .iter()
                        .map(passport_element_name)
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ],
        ),
        MessageProximityAlertTriggered(data) => {
            let me = chat.session_().me_().id();
            let is_me = |sender: &tdlib::enums::MessageSender| matches!(sender, tdlib::enums::MessageSender::User(user) if user.user_id == me);
            let distance = format_distance(data.distance);
            if is_me(&data.watcher_id) {
                gettext_f(
                    "{user} is now within {distance} from you",
                    &[
                        ("user", &td_sender_name(&chat, &data.traveler_id)),
                        ("distance", &distance),
                    ],
                )
            } else if is_me(&data.traveler_id) {
                gettext_f(
                    "You are now within {distance} from {user}",
                    &[
                        ("user", &td_sender_name(&chat, &data.watcher_id)),
                        ("distance", &distance),
                    ],
                )
            } else {
                gettext_f(
                    "{user} is now within {distance} from {other}",
                    &[
                        ("user", &td_sender_name(&chat, &data.traveler_id)),
                        ("distance", &distance),
                        ("other", &td_sender_name(&chat, &data.watcher_id)),
                    ],
                )
            }
        }
        MessageUnsupported => gettext("Unsupported Message"),
    }
}

fn message_animation(caption: &str) -> String {
    if caption.is_empty() {
        gettext("GIF")
    } else {
        gettext_f("GIF, {caption}", &[("caption", caption)])
    }
}

fn message_audio(title: &str, performer: &str, caption: &str) -> String {
    if caption.is_empty() {
        // Translators: This is an audio with the title and performer
        gettext_f(
            "{title} – {performer}",
            &[("title", title), ("performer", performer)],
        )
    } else {
        // Translators: This is an audio with the caption
        gettext_f(
            "{title} – {performer}, {caption}",
            &[
                ("title", title),
                ("performer", performer),
                ("caption", caption),
            ],
        )
    }
}

fn message_document(file_name: &str, caption: &str) -> String {
    if caption.is_empty() {
        file_name.into()
    } else {
        // Translators: This is a file with the caption
        gettext_f(
            "{file_name}, {caption}",
            &[("file_name", file_name), ("caption", caption)],
        )
    }
}

fn message_photo(caption: &str) -> String {
    if caption.is_empty() {
        gettext("Photo")
    } else {
        gettext_f("Photo, {caption}", &[("caption", caption)])
    }
}

fn message_sticker(emoji: &str) -> String {
    // Translators: This is a sticker with the associated emoji
    gettext_f("{emoji} Sticker", &[("emoji", emoji)])
}

fn message_video(caption: &str) -> String {
    if caption.is_empty() {
        gettext("Video")
    } else {
        gettext_f("Video, {caption}", &[("caption", caption)])
    }
}

fn message_voice_note(caption: &str) -> String {
    if caption.is_empty() {
        gettext("Voice Message")
    } else {
        gettext_f("Voice Message, {caption}", &[("caption", caption)])
    }
}

fn message_call(
    discard_reason: &tdlib::enums::CallDiscardReason,
    is_video: bool,
    duration: i32,
    is_outgoing: bool,
) -> String {
    use tdlib::enums::CallDiscardReason::*;

    match discard_reason {
        Declined => {
            if is_outgoing {
                // Telegram Desktop/Android labels declined outgoing calls just as
                // "Outgoing call" and puts a red arrow in the message bubble. We should be
                // more accurate here.
                if is_video {
                    gettext("Declined outgoing video call")
                } else {
                    gettext("Declined outgoing call")
                }
            // Telegram Android labels declined incoming calls as "Incoming call". Telegram
            // Desktop labels it as "Declined call" and is a bit inconsistent with outgoing
            // calls ^.
            } else if is_video {
                gettext("Declined incoming video call")
            } else {
                gettext("Declined incoming call")
            }
        }
        Disconnected | HungUp | Empty | UpgradeToGroupCall(_) => {
            made_message_call(is_outgoing, is_video, duration)
        }
        Missed => {
            if is_outgoing {
                gettext("Canceled call")
            } else {
                gettext("Missed call")
            }
        }
    }
}

/// This method returns the text for all calls that have actually been made.
/// This means that the called party has accepted the call.
fn made_message_call(is_outgoing: bool, is_video: bool, duration: i32) -> String {
    if is_outgoing {
        if duration > 0 {
            if is_video {
                gettext_f(
                    "Outgoing video call ({duration})",
                    &[("duration", &utils::human_friendly_duration(duration))],
                )
            } else {
                gettext_f(
                    "Outgoing call ({duration})",
                    &[("duration", &utils::human_friendly_duration(duration))],
                )
            }
        } else if is_video {
            gettext("Outgoing video call")
        } else {
            gettext("Outgoing call")
        }
    } else if duration > 0 {
        if is_video {
            gettext_f(
                "Incoming video call ({duration})",
                &[("duration", &utils::human_friendly_duration(duration))],
            )
        } else {
            gettext_f(
                "Incoming call ({duration})",
                &[("duration", &utils::human_friendly_duration(duration))],
            )
        }
    } else if is_video {
        gettext("Incoming video call")
    } else {
        gettext("Incoming call")
    }
}

fn message_basic_group_chat_create(title: &str, sender: &model::MessageSender) -> String {
    let sender = message_sender(sender, true);
    gettext_f(
        "{sender} created the group \"{title}\"",
        &[("sender", &sender), ("title", title)],
    )
}

fn message_supergroup_chat_create(
    title: &str,
    chat: &model::Chat,
    sender: &model::MessageSender,
) -> String {
    match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) if supergroup.is_channel() => {
            gettext("Channel created")
        }
        _ => {
            let sender = message_sender(sender, true);
            gettext_f(
                "{sender} created the group \"{title}\"",
                &[("sender", &sender), ("title", title)],
            )
        }
    }
}

fn message_chat_change_title(
    title: &str,
    chat: &model::Chat,
    sender: &model::MessageSender,
) -> String {
    match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) if supergroup.is_channel() => {
            gettext_f("Channel renamed to \"{title}\"", &[("title", title)])
        }
        _ => {
            let sender = message_sender(sender, true);
            gettext_f(
                "{sender} changed the group name to \"{title}\"",
                &[("sender", &sender), ("title", title)],
            )
        }
    }
}

fn message_chat_change_photo(chat: &model::Chat, sender: &model::MessageSender) -> String {
    match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) if supergroup.is_channel() => {
            gettext("Channel photo changed")
        }
        _ => {
            let sender = message_sender(sender, true);
            gettext_f("{sender} changed the group photo", &[("sender", &sender)])
        }
    }
}

fn message_chat_delete_photo(chat: &model::Chat, sender: &model::MessageSender) -> String {
    match chat.chat_type() {
        model::ChatType::Supergroup(supergroup) if supergroup.is_channel() => {
            gettext("Channel photo removed")
        }
        _ => {
            let sender = message_sender(sender, true);
            gettext_f("{sender} removed the group photo", &[("sender", &sender)])
        }
    }
}

fn message_chat_add_members(sender: &model::MessageSender, added_users: &[model::User]) -> String {
    let sender_string = message_sender(sender, true);
    if sender.as_user().map(model::User::id) == added_users.first().map(model::User::id) {
        gettext_f("{sender} joined the group", &[("sender", &sender_string)])
    } else if added_users.len() == 2 {
        let first_user = user_display_name(added_users.first().unwrap(), true);
        let second_user = user_display_name(added_users.last().unwrap(), true);
        gettext_f(
            "{sender} added {first_user} and {second_user}",
            &[
                ("sender", &sender_string),
                ("first_user", &first_user),
                ("second_user", &second_user),
            ],
        )
    } else {
        let users = added_users
            .iter()
            .map(|u| user_display_name(u, true))
            .collect::<Vec<_>>()
            .join(", ");
        gettext_f(
            "{sender} added {users}",
            &[("sender", &sender_string), ("users", &users)],
        )
    }
}

fn message_chat_join_by_link(sender: &model::MessageSender) -> String {
    let sender = message_sender(sender, true);
    gettext_f(
        "{sender} joined the group via invite link",
        &[("sender", &sender)],
    )
}

fn message_chat_join_by_request(sender: &model::MessageSender) -> String {
    let sender = message_sender(sender, true);
    gettext_f("{sender} joined the group", &[("sender", &sender)])
}

fn message_chat_delete_member(deleted_user: &model::User, sender: &model::MessageSender) -> String {
    let sender_string = message_sender(sender, true);
    match sender {
        model::MessageSender::User(user) if user.id() == deleted_user.id() => {
            gettext_f("{sender} left the group", &[("sender", &sender_string)])
        }
        _ => {
            let deleted_user_name = user_display_name(deleted_user, true);
            gettext_f(
                "{sender} removed {user}",
                &[("sender", &sender_string), ("user", &deleted_user_name)],
            )
        }
    }
}

fn message_game_score(
    game: &tdlib::types::MessageGameScore,
    chat: &model::Chat,
    sender: &model::MessageSender,
) -> String {
    let sender_string = message_sender(sender, true);
    let game_title = match chat
        .message(game.game_message_id)
        .map(|message| message.content().0)
    {
        Some(tdlib::enums::MessageContent::MessageGame(tdlib::types::MessageGame { game })) => {
            Some(game.title)
        }
        // The referenced local message may be missing or (after a cache change) no
        // longer a game; fall back to the game-less phrasing.
        _ => None,
    };

    if let Some(game_title) = game_title {
        gettext_f(
            "{sender} scored {points} in {game}",
            &[
                ("sender", &sender_string),
                ("points", &game.score.to_string()),
                ("game", &game_title),
            ],
        )
    } else {
        gettext_f(
            "{sender} scored {points}",
            &[
                ("sender", &sender_string),
                ("points", &game.score.to_string()),
            ],
        )
    }
}

fn message_pin_message(id: MessageId, chat: &model::Chat, sender: &model::MessageSender) -> String {
    use tdlib::enums::MessageContent::*;

    // TODO: Add a way to retrieve the message and update the string
    // in case we don't have the message stored locally.
    let string = match chat.message(id) {
        Some(message) => match message.content().0 {
            MessageText(data) => {
                const TEXT_LENGTH: usize = 32;
                let text = truncate_with_ellipsis(&data.text.text, TEXT_LENGTH);

                gettext_f("{sender} pinned \"{text}\"", &[("text", &text)])
            }
            MessageAnimation(_) => gettext("{sender} pinned a GIF"),
            MessageAudio(_) => gettext("{sender} pinned an audio file"),
            MessageDocument(_) => gettext("{sender} pinned a file"),
            MessagePhoto(_) | MessageExpiredPhoto => gettext("{sender} pinned a photo"),
            MessageSticker(_) => gettext("{sender} pinned a sticker"),
            MessageVideo(_) | MessageExpiredVideo => gettext("{sender} pinned a video"),
            MessageVideoNote(_) => gettext("{sender} pinned a video message"),
            MessageVoiceNote(_) => gettext("{sender} pinned a voice message"),
            _ => gettext("{sender} pinned a message"),
        },
        None => gettext("{sender} pinned a message"),
    };

    let sender = message_sender(sender, true);
    utils::freplace(string, &[("sender", &sender)])
}

fn message_contact_registered(sender: &model::MessageSender) -> String {
    let sender = message_sender(sender, true);
    gettext_f("{sender} joined Telegram", &[("sender", &sender)])
}

fn is_channel(chat: &model::Chat) -> bool {
    matches!(chat.chat_type(), model::ChatType::Supergroup(supergroup) if supergroup.is_channel())
}

fn user_name(chat: &model::Chat, user_id: i64) -> String {
    user_display_name(&chat.session_().user_or_fetch(user_id), true)
}

fn user_names(chat: &model::Chat, user_ids: &[i64]) -> String {
    user_ids
        .iter()
        .map(|id| user_name(chat, *id))
        .collect::<Vec<_>>()
        .join(", ")
}

fn td_sender_name(chat: &model::Chat, sender: &tdlib::enums::MessageSender) -> String {
    message_sender(&model::MessageSender::new(&chat.session_(), sender), true)
}

/// "First Last" of a shared contact.
pub(crate) fn contact_name(first_name: &str, last_name: &str) -> String {
    format!("{first_name} {last_name}").trim().to_string()
}

/// Local date and time of a Unix timestamp, e.g. "March 5, 18:30".
pub(crate) fn format_date_time(timestamp: i32) -> String {
    glib::DateTime::from_unix_local(timestamp.into())
        // Translators: This is a date and time format, e.g. "March 5, 18:30"
        .and_then(|date| date.format(&gettext("%B %-e, %H:%M")))
        .map(Into::into)
        .unwrap_or_default()
}

/// Local date of a Unix timestamp, e.g. "March 5, 2026".
pub(crate) fn format_date(timestamp: i32) -> String {
    glib::DateTime::from_unix_local(timestamp.into())
        // Translators: This is a date format with the year, e.g. "March 5, 2026"
        .and_then(|date| date.format(&gettext("%B %-e, %Y")))
        .map(Into::into)
        .unwrap_or_default()
}

fn format_birthdate(birthdate: &tdlib::types::Birthdate) -> String {
    if birthdate.year > 0 {
        format!(
            "{:04}-{:02}-{:02}",
            birthdate.year, birthdate.month, birthdate.day
        )
    } else {
        format!("{:02}-{:02}", birthdate.month, birthdate.day)
    }
}

/// Number of digits after the decimal point in the smallest unit of a
/// currency (ISO 4217, as used by the Bot Payments API).
fn currency_exponent(currency: &str) -> u32 {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "VND" | "VUV" | "XAF" | "XOF" | "XPF" | "XTR" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" => 4,
        "TON" => 9,
        _ => 2,
    }
}

fn currency_symbol(currency: &str) -> Option<&'static str> {
    Some(match currency {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" | "CNY" => "¥",
        "RUB" => "₽",
        "UAH" => "₴",
        "INR" => "₹",
        "KRW" => "₩",
        "TRY" => "₺",
        "ILS" => "₪",
        "KZT" => "₸",
        "GEL" => "₾",
        "PLN" => "zł",
        "BRL" => "R$",
        "VND" => "₫",
        _ => return None,
    })
}

/// `amount` smallest units as a decimal number with `exponent` fraction digits.
fn format_minor_units(amount: i64, exponent: u32, trim_zeros: bool) -> String {
    let sign = if amount < 0 { "-" } else { "" };
    let amount = amount.unsigned_abs();
    let divisor = 10u64.pow(exponent);
    let whole = amount / divisor;
    if exponent == 0 {
        return format!("{sign}{whole}");
    }
    let mut fraction = format!("{:0width$}", amount % divisor, width = exponent as usize);
    if trim_zeros {
        fraction.truncate(fraction.trim_end_matches('0').len());
        if fraction.is_empty() {
            return format!("{sign}{whole}");
        }
    }
    format!("{sign}{whole}.{fraction}")
}

/// Human price of `amount` smallest units of `currency`: "$12.50",
/// "1500 ¥", "12.50 CHF", "25 Stars", "1.5 TON".
pub(crate) fn format_price(currency: &str, amount: i64) -> String {
    match currency {
        // Telegram Stars.
        "XTR" => stars_text(amount),
        "TON" => format_gram(amount),
        _ => {
            let number = format_minor_units(amount, currency_exponent(currency), false);
            match currency_symbol(currency) {
                Some(symbol @ ("$" | "€" | "£" | "R$" | "₹")) => {
                    match number.strip_prefix('-') {
                        Some(positive) => format!("-{symbol}{positive}"),
                        None => format!("{symbol}{number}"),
                    }
                }
                Some(symbol) => format!("{number} {symbol}"),
                None => format!("{number} {currency}"),
            }
        }
    }
}

/// A Gram amount given in the smallest units (10⁻⁹), e.g. "1.5 TON".
pub(crate) fn format_gram(amount: i64) -> String {
    format!("{} TON", format_minor_units(amount, 9, true))
}

/// A Gram amount given in hundredths, e.g. "1.5 TON".
fn format_gram_cents(amount: i64) -> String {
    format!("{} TON", format_minor_units(amount, 2, true))
}

pub(crate) fn stars_text(count: i64) -> String {
    ngettext_f(
        "{count} Star",
        "{count} Stars",
        count.clamp(0, u32::MAX as i64) as u32,
        &[("count", &count.to_string())],
    )
}

fn format_resale_price(price: &tdlib::enums::GiftResalePrice) -> String {
    match price {
        tdlib::enums::GiftResalePrice::Star(price) => stars_text(price.star_count),
        tdlib::enums::GiftResalePrice::Gram(price) => format_gram_cents(price.gram_cent_count),
    }
}

fn format_suggested_post_price(price: &tdlib::enums::SuggestedPostPrice) -> String {
    match price {
        tdlib::enums::SuggestedPostPrice::Star(price) => stars_text(price.star_count),
        tdlib::enums::SuggestedPostPrice::Gram(price) => format_gram_cents(price.gram_cent_count),
    }
}

fn upgraded_gift_name(title: &str, number: i32) -> String {
    format!("{title} #{number}")
}

fn count_text(singular: &str, plural: &str, count: i32) -> String {
    ngettext_f(
        singular,
        plural,
        count.max(0) as u32,
        &[("count", &count.to_string())],
    )
}

/// The auto-delete timer value in the largest unit that divides it evenly,
/// like the official apps ("1 day", "1 week", "1 month", "30 seconds").
pub(crate) fn auto_delete_duration(seconds: i32) -> String {
    const MINUTE: i32 = 60;
    const HOUR: i32 = 60 * MINUTE;
    const DAY: i32 = 24 * HOUR;
    const WEEK: i32 = 7 * DAY;
    const MONTH: i32 = 30 * DAY;
    const YEAR: i32 = 365 * DAY;

    if seconds >= YEAR && seconds % YEAR == 0 {
        count_text("{count} year", "{count} years", seconds / YEAR)
    } else if seconds >= MONTH && (seconds % MONTH == 0 || seconds % (MONTH + DAY) == 0) {
        // TDLib reports "1 month" as 31 days.
        let month = if seconds % MONTH == 0 {
            MONTH
        } else {
            MONTH + DAY
        };
        count_text("{count} month", "{count} months", seconds / month)
    } else if seconds >= WEEK && seconds % WEEK == 0 {
        count_text("{count} week", "{count} weeks", seconds / WEEK)
    } else if seconds >= DAY && seconds % DAY == 0 {
        count_text("{count} day", "{count} days", seconds / DAY)
    } else if seconds >= HOUR && seconds % HOUR == 0 {
        count_text("{count} hour", "{count} hours", seconds / HOUR)
    } else if seconds >= MINUTE && seconds % MINUTE == 0 {
        count_text("{count} minute", "{count} minutes", seconds / MINUTE)
    } else {
        count_text("{count} second", "{count} seconds", seconds)
    }
}

/// Length of a Telegram Premium subscription: whole months when TDLib knows
/// them, days otherwise.
pub(crate) fn premium_duration(month_count: i32, day_count: i32) -> String {
    if month_count >= 12 && month_count % 12 == 0 {
        count_text("{count} year", "{count} years", month_count / 12)
    } else if month_count > 0 {
        count_text("{count} month", "{count} months", month_count)
    } else {
        count_text("{count} day", "{count} days", day_count)
    }
}

/// What a giveaway hands out, e.g. "5 Telegram Premium subscriptions for
/// 3 months" or "500 Stars among 5 winners".
pub(crate) fn giveaway_prize_text(
    prize: &tdlib::enums::GiveawayPrize,
    winner_count: i32,
) -> String {
    match prize {
        tdlib::enums::GiveawayPrize::Premium(prize) => ngettext_f(
            "{count} Telegram Premium subscription for {duration}",
            "{count} Telegram Premium subscriptions for {duration}",
            winner_count.max(0) as u32,
            &[
                ("count", &winner_count.to_string()),
                ("duration", &premium_duration(prize.month_count, 0)),
            ],
        ),
        tdlib::enums::GiveawayPrize::Stars(prize) => ngettext_f(
            "{stars} for {count} winner",
            "{stars} among {count} winners",
            winner_count.max(0) as u32,
            &[
                ("stars", &stars_text(prize.star_count)),
                ("count", &winner_count.to_string()),
            ],
        ),
    }
}

pub(crate) fn giveaway_winners_title(winner_count: i32, was_refunded: bool) -> String {
    if was_refunded {
        gettext("The giveaway was canceled and refunded")
    } else {
        ngettext_f(
            "Giveaway finished: {count} winner selected",
            "Giveaway finished: {count} winners selected",
            winner_count.max(0) as u32,
            &[("count", &winner_count.to_string())],
        )
    }
}

fn giveaway_completed_text(winner_count: i32, unclaimed_prize_count: i32, is_star: bool) -> String {
    let mut text = if winner_count == 0 {
        gettext("The giveaway has finished without winners")
    } else {
        giveaway_winners_title(winner_count, false)
    };
    if unclaimed_prize_count > 0 && !is_star {
        text.push_str(". ");
        text.push_str(&ngettext_f(
            "{count} prize was not distributed",
            "{count} prizes were not distributed",
            unclaimed_prize_count as u32,
            &[("count", &unclaimed_prize_count.to_string())],
        ));
    }
    text
}

/// "X gifted you …" / "You gifted … to X" for Premium, Stars and Gram gifts.
/// TDLib zeroes `gifter_user_id` for outgoing and anonymous gifts and
/// `receiver_user_id` for incoming ones.
fn gifted_text(
    chat: &model::Chat,
    is_outgoing: bool,
    gifter_user_id: i64,
    receiver_user_id: i64,
    gift: &str,
) -> String {
    if is_outgoing {
        let receiver = if receiver_user_id != 0 {
            user_name(chat, receiver_user_id)
        } else {
            chat.title()
        };
        gettext_f(
            "You gifted {gift} to {user}",
            &[("gift", gift), ("user", &receiver)],
        )
    } else if gifter_user_id != 0 {
        gettext_f(
            "{user} gifted you {gift}",
            &[("user", &user_name(chat, gifter_user_id)), ("gift", gift)],
        )
    } else {
        gettext_f("You received a gift: {gift}", &[("gift", gift)])
    }
}

fn payment_successful_text(
    amount: &str,
    chat_title: &str,
    invoice_name: &str,
    is_recurring: bool,
    is_first_recurring: bool,
    until: Option<&str>,
) -> String {
    let text = match (invoice_name.is_empty(), until) {
        (false, Some(_)) => {
            gettext("You successfully transferred {amount} to {chat} for {item} until {date}")
        }
        (true, Some(_)) => gettext("You successfully transferred {amount} to {chat} until {date}"),
        (false, None) if is_recurring && is_first_recurring => gettext(
            "You successfully transferred {amount} to {chat} for {item} and allowed future recurring payments",
        ),
        (true, None) if is_recurring && is_first_recurring => gettext(
            "You successfully transferred {amount} to {chat} and allowed future recurring payments",
        ),
        (false, None) => gettext("You successfully transferred {amount} to {chat} for {item}"),
        (true, None) => gettext("You successfully transferred {amount} to {chat}"),
    };
    utils::freplace(
        text,
        &[
            ("amount", amount),
            ("chat", chat_title),
            ("item", invoice_name),
            ("date", until.unwrap_or_default()),
        ],
    )
}

fn direct_message_price_text(is_enabled: bool, star_count: i64) -> String {
    if !is_enabled {
        gettext("Direct messages were disabled in this channel")
    } else if star_count == 0 {
        gettext("Direct messages are now free in this channel")
    } else {
        gettext_f(
            "The price for a direct message in this channel is now {stars}",
            &[("stars", &stars_text(star_count))],
        )
    }
}

fn checklist_tasks_done_text(sender: &str, done: usize, not_done: usize) -> String {
    let done_text = ngettext_f(
        "{sender} marked {count} task as done",
        "{sender} marked {count} tasks as done",
        done as u32,
        &[("sender", sender), ("count", &done.to_string())],
    );
    let not_done_text = ngettext_f(
        "{sender} marked {count} task as not done",
        "{sender} marked {count} tasks as not done",
        not_done as u32,
        &[("sender", sender), ("count", &not_done.to_string())],
    );
    match (done, not_done) {
        (_, 0) => done_text,
        (0, _) => not_done_text,
        _ => format!("{done_text}. {not_done_text}"),
    }
}

fn message_group_call(data: &tdlib::types::MessageGroupCall, is_outgoing: bool) -> String {
    if data.is_active {
        if data.is_video {
            gettext("Ongoing group video call")
        } else {
            gettext("Ongoing group call")
        }
    } else if data.was_missed {
        if is_outgoing {
            gettext("Canceled group call")
        } else {
            gettext("Missed group call")
        }
    } else if data.duration > 0 {
        gettext_f(
            if data.is_video {
                "Group video call ({duration})"
            } else {
                "Group call ({duration})"
            },
            &[("duration", &utils::human_friendly_duration(data.duration))],
        )
    } else if data.is_video {
        gettext("Group video call")
    } else {
        gettext("Group call")
    }
}

/// A distance in meters the way the official apps show proximity alerts.
pub(crate) fn format_distance(meters: i32) -> String {
    if meters >= 1000 {
        let km = format_minor_units((meters as i64 + 50) / 100, 1, true);
        gettext_f("{distance} km", &[("distance", &km)])
    } else {
        gettext_f("{distance} m", &[("distance", &meters.to_string())])
    }
}

fn passport_element_name(element: &tdlib::enums::PassportElementType) -> String {
    use tdlib::enums::PassportElementType::*;

    match element {
        PersonalDetails => gettext("Personal details"),
        Passport => gettext("Passport"),
        DriverLicense => gettext("Driver license"),
        IdentityCard => gettext("Identity card"),
        InternalPassport => gettext("Internal passport"),
        Address => gettext("Address"),
        UtilityBill => gettext("Utility bill"),
        BankStatement => gettext("Bank statement"),
        RentalAgreement => gettext("Rental agreement"),
        PassportRegistration => gettext("Passport registration"),
        TemporaryRegistration => gettext("Temporary registration"),
        PhoneNumber => gettext("Phone number"),
        EmailAddress => gettext("Email address"),
    }
}

/// Notification headline for a forum chat: the topic joins the chat title so
/// the user sees *where* in the forum the message landed.
pub(crate) fn forum_notification_parts(
    chat_title: &str,
    topic_name: Option<&str>,
    body: String,
) -> (String, String) {
    let title = match topic_name {
        Some(topic) => format!("{chat_title} · {topic}"),
        None => chat_title.to_string(),
    };
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forum_notification_title_joins_chat_and_topic() {
        assert_eq!(
            forum_notification_parts("Aurora Developers", Some("Games"), " Denis: hi".into()),
            (
                "Aurora Developers · Games".to_string(),
                " Denis: hi".to_string()
            )
        );
        assert_eq!(
            forum_notification_parts("Aurora Developers", None, "x".into()).0,
            "Aurora Developers"
        );
    }

    #[test]
    fn prices_use_the_currency_exponent_and_symbol() {
        assert_eq!(format_price("USD", 1250), "$12.50");
        assert_eq!(format_price("USD", -5), "-$0.05");
        assert_eq!(format_price("EUR", 100), "€1.00");
        assert_eq!(format_price("RUB", 99900), "999.00 ₽");
        assert_eq!(format_price("JPY", 1500), "1500 ¥");
        assert_eq!(format_price("KWD", 1500), "1.500 KWD");
        assert_eq!(format_price("CHF", 1205), "12.05 CHF");
        assert_eq!(format_price("XTR", 1), "1 Star");
        assert_eq!(format_price("XTR", 25), "25 Stars");
        assert_eq!(format_price("TON", 1_500_000_000), "1.5 TON");
    }

    #[test]
    fn gram_amounts_drop_trailing_zeros() {
        assert_eq!(format_gram(0), "0 TON");
        assert_eq!(format_gram(2_000_000_000), "2 TON");
        assert_eq!(format_gram(1), "0.000000001 TON");
        assert_eq!(format_gram_cents(150), "1.5 TON");
        assert_eq!(format_gram_cents(105), "1.05 TON");
    }

    #[test]
    fn auto_delete_timer_picks_the_largest_even_unit() {
        assert_eq!(auto_delete_duration(30), "30 seconds");
        assert_eq!(auto_delete_duration(60), "1 minute");
        assert_eq!(auto_delete_duration(3600), "1 hour");
        assert_eq!(auto_delete_duration(86400), "1 day");
        assert_eq!(auto_delete_duration(2 * 86400), "2 days");
        assert_eq!(auto_delete_duration(7 * 86400), "1 week");
        assert_eq!(auto_delete_duration(30 * 86400), "1 month");
        assert_eq!(auto_delete_duration(31 * 86400), "1 month");
        assert_eq!(auto_delete_duration(365 * 86400), "1 year");
        assert_eq!(auto_delete_duration(90), "90 seconds");
    }

    #[test]
    fn premium_duration_prefers_years_then_months_then_days() {
        assert_eq!(premium_duration(12, 365), "1 year");
        assert_eq!(premium_duration(3, 90), "3 months");
        assert_eq!(premium_duration(1, 30), "1 month");
        assert_eq!(premium_duration(0, 7), "7 days");
    }

    #[test]
    fn giveaway_texts() {
        let premium = tdlib::enums::GiveawayPrize::Premium(tdlib::types::GiveawayPrizePremium {
            month_count: 3,
        });
        assert_eq!(
            giveaway_prize_text(&premium, 5),
            "5 Telegram Premium subscriptions for 3 months"
        );
        assert_eq!(
            giveaway_prize_text(&premium, 1),
            "1 Telegram Premium subscription for 3 months"
        );
        let stars = tdlib::enums::GiveawayPrize::Stars(tdlib::types::GiveawayPrizeStars {
            star_count: 500,
        });
        assert_eq!(giveaway_prize_text(&stars, 5), "500 Stars among 5 winners");

        assert_eq!(
            giveaway_completed_text(3, 0, false),
            "Giveaway finished: 3 winners selected"
        );
        assert_eq!(
            giveaway_completed_text(1, 2, false),
            "Giveaway finished: 1 winner selected. 2 prizes were not distributed"
        );
        assert_eq!(
            giveaway_completed_text(0, 4, true),
            "The giveaway has finished without winners"
        );
        assert_eq!(
            giveaway_winners_title(2, true),
            "The giveaway was canceled and refunded"
        );
    }

    #[test]
    fn payment_and_service_builders() {
        assert_eq!(
            payment_successful_text("$5.00", "Shop Bot", "Tea", false, false, None),
            "You successfully transferred $5.00 to Shop Bot for Tea"
        );
        assert_eq!(
            payment_successful_text("$5.00", "Shop Bot", "", true, true, None),
            "You successfully transferred $5.00 to Shop Bot and allowed future recurring payments"
        );
        assert_eq!(
            payment_successful_text("$5.00", "Shop Bot", "Pro", true, false, Some("May 1, 2027")),
            "You successfully transferred $5.00 to Shop Bot for Pro until May 1, 2027"
        );
        assert_eq!(
            checklist_tasks_done_text("Ann", 2, 0),
            "Ann marked 2 tasks as done"
        );
        assert_eq!(
            checklist_tasks_done_text("Ann", 1, 1),
            "Ann marked 1 task as done. Ann marked 1 task as not done"
        );
        assert_eq!(
            direct_message_price_text(true, 10),
            "The price for a direct message in this channel is now 10 Stars"
        );
        assert_eq!(format_distance(250), "250 m");
        assert_eq!(format_distance(1000), "1 km");
        assert_eq!(format_distance(1540), "1.5 km");
        assert_eq!(contact_name("Ann", ""), "Ann");
    }

    #[test]
    fn truncates_at_grapheme_boundaries() {
        assert_eq!(truncate_with_ellipsis("🇩🇪🇬🇧🇮🇹", 2), "🇩🇪🇬🇧…");
        assert_eq!(truncate_with_ellipsis("short", 32), "short");
        assert_eq!(truncate_with_ellipsis("text", 0), "");
    }
}

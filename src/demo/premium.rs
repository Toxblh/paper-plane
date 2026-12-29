//! Premium, Stars and gifts.

use super::*;

const LIMITS: &[(&str, i32, i32)] = &[
    ("SupergroupCount", 500, 1000),
    ("PinnedChatCount", 5, 10),
    ("CreatedPublicChatCount", 10, 20),
    ("SavedAnimationCount", 200, 400),
    ("FavoriteStickerCount", 5, 10),
    ("ChatFolderCount", 10, 30),
    ("ChatFolderChosenChatCount", 100, 200),
    ("PinnedArchivedChatCount", 100, 200),
    ("PinnedSavedMessagesTopicCount", 5, 100),
    ("CaptionLength", 1024, 4096),
    ("BioLength", 70, 140),
    ("ChatFolderInviteLinkCount", 3, 100),
    ("ShareableChatFolderCount", 2, 20),
    ("ActiveStoryCount", 3, 100),
    ("WeeklyPostedStoryCount", 7, 70),
    ("MonthlyPostedStoryCount", 30, 300),
    ("StoryCaptionLength", 200, 2048),
    ("SimilarChatCount", 10, 100),
];

const FEATURES: &[&str] = &[
    "IncreasedLimits",
    "UpgradedStories",
    "IncreasedUploadFileSize",
    "ImprovedDownloadSpeed",
    "VoiceRecognition",
    "DisabledAds",
    "UniqueReactions",
    "UniqueStickers",
    "CustomEmoji",
    "AdvancedChatManagement",
    "ProfileBadge",
    "EmojiStatus",
    "AnimatedProfilePhoto",
    "ForumTopicIcon",
    "AppIcons",
    "RealTimeChatTranslation",
    "ChatBoost",
    "AccentColor",
];

pub(super) const STAR_BALANCE: i64 = 765;

fn limit(kind: &str, default: i32, premium: i32) -> Value {
    obj(
        "premiumLimit",
        j!({
            "type": obj(&format!("premiumLimitType{kind}"), j!({})),
            "default_value": default, "premium_value": premium,
        }),
    )
}

fn stars(count: i64) -> Value {
    obj("starAmount", j!({ "star_count": count }))
}

impl World {
    pub(super) fn answer_premium(&mut self, name: &str, request: &Value) -> Option<Reply> {
        Some(match name {
            "getPremiumState" => {
                let options: Vec<Value> = [(1, 499, 0), (12, 3599, 40)]
                    .into_iter()
                    .map(|(months, amount, discount)| {
                        obj(
                            "premiumStatePaymentOption",
                            j!({
                                "payment_option": obj("premiumPaymentOption", j!({
                                    "currency": "EUR", "amount": amount, "discount_percentage": discount,
                                    "month_count": months,
                                    "payment_link": obj("internalLinkTypePremiumFeaturesPage", j!({ "referrer": "demo" })),
                                })),
                            }),
                        )
                    })
                    .collect();
                Reply::new(obj(
                    "premiumState",
                    j!({
                        "state": ftext("Go beyond the limits, get exclusive features and support us by subscribing to Telegram Premium."),
                        "payment_options": options,
                    }),
                ))
            }
            "getPremiumFeatures" => {
                let features: Vec<Value> = FEATURES
                    .iter()
                    .map(|feature| obj(&format!("premiumFeature{feature}"), j!({})))
                    .collect();
                let limits: Vec<Value> = LIMITS.iter().map(|(kind, a, b)| limit(kind, *a, *b)).collect();
                Reply::new(obj("premiumFeatures", j!({ "features": features, "limits": limits })))
            }
            "getPremiumLimit" => {
                let wanted = request["limit_type"]["@type"].as_str().unwrap_or_default();
                let (kind, default, premium) = LIMITS
                    .iter()
                    .find(|(kind, ..)| wanted == format!("premiumLimitType{kind}"))?;
                Reply::new(limit(kind, *default, *premium))
            }
            "getStarTransactions" => {
                let direction = request["direction"]["@type"].as_str().unwrap_or_default();
                let photo = self.photo("invoice", 800, 800, [250, 220, 150], [220, 120, 60]);
                let product = obj(
                    "productInfo",
                    j!({ "title": "Hourly forecast, 30 days", "description": ftext("Weather Bot"), "photo": json(photo) }),
                );
                let transactions: Vec<Value> = vec![
                    (250, 60 * 3, obj("starTransactionTypeFragmentDeposit", j!({}))),
                    (-25, 60 * 17, obj("starTransactionTypeChannelPaidMediaPurchase", j!({
                        "chat_id": CHANNEL_CHAT, "message_id": 6 * ID_STEP,
                    }))),
                    (-40, 60 * 30, obj("starTransactionTypeBotInvoicePurchase", j!({
                        "user_id": BOT, "product_info": product,
                    }))),
                    (100, 60 * 52, obj("starTransactionTypeUserDeposit", j!({ "user_id": ALICE }))),
                    (-15, 60 * 80, obj("starTransactionTypeChannelSubscriptionPurchase", j!({
                        "chat_id": CHANNEL_CHAT, "subscription_period": 2_592_000,
                    }))),
                    (-5, 60 * 100, obj("starTransactionTypeChannelPaidReactionSend", j!({
                        "chat_id": CHANNEL_CHAT, "message_id": 2 * ID_STEP,
                    }))),
                    (500, 60 * 24 * 12, obj("starTransactionTypePremiumBotDeposit", j!({}))),
                ]
                .into_iter()
                .filter(|(amount, ..)| match direction {
                    "transactionDirectionIncoming" => *amount > 0,
                    "transactionDirectionOutgoing" => *amount < 0,
                    _ => true,
                })
                .enumerate()
                .map(|(i, (amount, ago, kind))| {
                    obj(
                        "starTransaction",
                        j!({
                            "id": format!("demo-tx-{i}"), "star_amount": stars(amount),
                            "date": NOW - ago * 60, "type": kind,
                        }),
                    )
                })
                .collect();
                // The list has one page; a second request gets nothing.
                let transactions = if string(request, "offset").is_empty() { transactions } else { Vec::new() };
                Reply::new(obj(
                    "starTransactions",
                    j!({ "star_amount": stars(STAR_BALANCE), "transactions": transactions }),
                ))
            }
            "getStarSubscriptions" => {
                let subscription = obj(
                    "starSubscription",
                    j!({
                        "id": "demo-sub-1", "chat_id": CHANNEL_CHAT, "expiration_date": NOW + 86400 * 19,
                        "pricing": obj("starSubscriptionPricing", j!({ "period": 2_592_000, "star_count": 15 })),
                        "type": obj("starSubscriptionTypeChannel", j!({ "can_reuse": true })),
                    }),
                );
                let subscriptions = if string(request, "offset").is_empty() { vec![subscription] } else { Vec::new() };
                Reply::new(obj(
                    "starSubscriptions",
                    j!({ "star_amount": stars(STAR_BALANCE), "subscriptions": subscriptions }),
                ))
            }
            "getStarPaymentOptions" => {
                let options: Vec<Value> = [(100, 199), (250, 479), (500, 949), (1000, 1899), (2500, 4699)]
                    .into_iter()
                    .map(|(count, amount)| {
                        obj(
                            "starPaymentOption",
                            j!({
                                "currency": "EUR", "amount": amount, "star_count": count,
                                "is_additional": count > 500,
                            }),
                        )
                    })
                    .collect();
                Reply::new(obj("starPaymentOptions", j!({ "options": options })))
            }
            "getAvailableGifts" => {
                let gifts: Vec<Value> = (0..self.stickers.len().min(6))
                    .map(|i| obj("availableGift", j!({ "gift": self.gift(i) })))
                    .collect();
                Reply::new(obj("availableGifts", j!({ "gifts": gifts })))
            }
            "getReceivedGifts" => {
                let owner = request["owner_id"]["user_id"].as_i64().unwrap_or(ME);
                let gifts: Vec<Value> = if owner == ME || owner == ALICE {
                    [(DARIA, 0, "Happy birthday! See you on the ridge.", 6), (BORIS, 3, "Thanks for the lift home", 40)]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (sender, gift, text, days))| {
                            obj(
                                "receivedGift",
                                j!({
                                    "received_gift_id": format!("demo-gift-{owner}-{i}"),
                                    "sender_id": json(user_sender(sender)),
                                    "text": ftext(text),
                                    "is_saved": true,
                                    "date": NOW - 86400 * days,
                                    "gift": obj("sentGiftRegular", j!({ "gift": self.gift(gift) })),
                                    "sell_star_count": 20 + 15 * gift as i64,
                                }),
                            )
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let gifts = if string(request, "offset").is_empty() { gifts } else { Vec::new() };
                Reply::new(obj(
                    "receivedGifts",
                    j!({ "total_count": gifts.len(), "gifts": gifts, "are_notifications_enabled": true }),
                ))
            }
            "getGiveawayInfo" => Reply::new(obj(
                "giveawayInfoOngoing",
                j!({
                    "creation_date": NOW - 86400 * 2,
                    "status": obj("giveawayParticipantStatusEligible", j!({})),
                }),
            )),
            _ => return None,
        })
    }

    /// The i-th gift of the catalogue, drawn with the i-th fixture sticker.
    fn gift(&self, index: usize) -> Value {
        let sticker = &self.stickers[index % self.stickers.len()];
        let limited = index % 3 == 2;
        obj(
            "gift",
            j!({
                "id": int64(7000 + index as i64),
                "sticker": json(sticker),
                "star_count": ([15, 25, 50, 100, 250, 500][index % 6]),
                "default_sell_star_count": ([13, 21, 43, 85, 212, 425][index % 6]),
                "upgrade_star_count": if index % 2 == 0 { 0 } else { 150 },
                "is_for_birthday": index == 0,
                "overall_limits": limited.then(|| obj("giftPurchaseLimits", j!({
                    "total_count": 5000, "remaining_count": 1240,
                }))),
            }),
        )
    }
}

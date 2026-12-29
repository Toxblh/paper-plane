//! Telegram Stars: pure helpers over TDLib's star types.
//!
//! The balance itself lives on `ClientStateSession` (`star-balance`, kept
//! current by `updateOwnedStarCount`); this module names transactions and
//! formats amounts.

use gettextrs::gettext;
use tdlib::enums::StarTransactionType;
use tdlib::types::StarAmount;

/// Nanostars per Star (`starAmount.nanostar_count` is in 1/1000000000).
const NANOS_PER_STAR: i64 = 1_000_000_000;

/// The amount in nanostars; negative for spending.
pub(crate) fn star_amount_nanos(amount: &StarAmount) -> i128 {
    amount.star_count as i128 * NANOS_PER_STAR as i128 + amount.nanostar_count as i128
}

/// "12", "12.5", "-0.25": the amount with up to two fraction digits and no
/// trailing zeros. The fraction is truncated, never rounded up, so a balance
/// is not shown larger than it is.
pub(crate) fn star_amount_text(amount: &StarAmount) -> String {
    let nanos = star_amount_nanos(amount);
    let sign = if nanos < 0 { "-" } else { "" };
    let nanos = nanos.unsigned_abs();
    let whole = nanos / NANOS_PER_STAR as u128;
    let hundredths = (nanos % NANOS_PER_STAR as u128) / 10_000_000;
    if hundredths == 0 {
        format!("{sign}{whole}")
    } else if hundredths % 10 == 0 {
        format!("{sign}{whole}.{}", hundredths / 10)
    } else {
        format!("{sign}{whole}.{hundredths:02}")
    }
}

/// The amount with an explicit sign, the way a transaction list shows it:
/// "+50", "-12.5".
pub(crate) fn signed_star_amount_text(amount: &StarAmount) -> String {
    let text = star_amount_text(amount);
    if star_amount_nanos(amount) > 0 {
        format!("+{text}")
    } else {
        text
    }
}

/// A readable title for a Star transaction. Every schema variant has its own
/// arm, so a TDLib upgrade that adds transaction types fails to compile here.
pub(crate) fn transaction_title(transaction_type: &StarTransactionType) -> String {
    use StarTransactionType::*;
    match transaction_type {
        PremiumBotDeposit => gettext("Top-Up via Premium Bot"),
        AppStoreDeposit => gettext("Top-Up via App Store"),
        GooglePlayDeposit => gettext("Top-Up via Google Play"),
        FragmentDeposit => gettext("Top-Up via Fragment"),
        UserDeposit(_) => gettext("Stars Received as a Gift"),
        GiveawayDeposit(_) => gettext("Giveaway Prize"),
        FragmentWithdrawal(_) => gettext("Withdrawal via Fragment"),
        TelegramAdsWithdrawal => gettext("Withdrawal to Telegram Ads"),
        TelegramApiUsage(_) => gettext("Paid Telegram API Usage"),
        BotPaidMediaPurchase(_) => gettext("Paid Media from a Bot"),
        BotPaidMediaSale(_) => gettext("Paid Media Sold by a Bot"),
        ChannelPaidMediaPurchase(_) => gettext("Paid Media in a Channel"),
        ChannelPaidMediaSale(_) => gettext("Paid Media Sold in a Channel"),
        BotInvoicePurchase(_) => gettext("Purchase from a Bot"),
        BotInvoiceSale(_) => gettext("Sale by a Bot"),
        BotSubscriptionPurchase(_) => gettext("Bot Subscription"),
        BotSubscriptionSale(_) => gettext("Bot Subscription Sold"),
        ChannelSubscriptionPurchase(_) => gettext("Channel Subscription"),
        ChannelSubscriptionSale(_) => gettext("Channel Subscription Sold"),
        GiftAuctionBid(_) => gettext("Gift Auction Bid"),
        GiftPurchase(_) => gettext("Gift Purchase"),
        GiftPurchaseOffer(_) => gettext("Gift Purchase Offer"),
        GiftTransfer(_) => gettext("Gift Transfer"),
        GiftOriginalDetailsDrop(_) => gettext("Gift Original Details Removed"),
        GiftSale(_) => gettext("Gift Converted to Stars"),
        GiftUpgrade(_) => gettext("Gift Upgrade"),
        GiftUpgradePurchase(_) => gettext("Gift Upgrade for Another User"),
        UpgradedGiftPurchase(_) => gettext("Collectible Gift Purchase"),
        UpgradedGiftSale(_) => gettext("Collectible Gift Sale"),
        ChannelPaidReactionSend(_) => gettext("Paid Reaction"),
        ChannelPaidReactionReceive(_) => gettext("Paid Reaction Received"),
        AffiliateProgramCommission(_) => gettext("Affiliate Program Commission"),
        PaidMessageSend(_) => gettext("Paid Messages Sent"),
        PaidMessageReceive(_) => gettext("Paid Messages Received"),
        PaidGroupCallMessageSend(_) => gettext("Paid Message in a Live Stream"),
        PaidGroupCallMessageReceive(_) => gettext("Paid Message Received in a Live Stream"),
        PaidGroupCallReactionSend(_) => gettext("Paid Reaction in a Live Stream"),
        PaidGroupCallReactionReceive(_) => gettext("Paid Reaction Received in a Live Stream"),
        SuggestedPostPaymentSend(_) => gettext("Payment for a Suggested Post"),
        SuggestedPostPaymentReceive(_) => gettext("Suggested Post Payment Received"),
        PremiumPurchase(_) => gettext("Telegram Premium Purchase"),
        BusinessBotTransferSend(_) => gettext("Transfer to a Business Bot"),
        BusinessBotTransferReceive(_) => gettext("Transfer from a Business Account"),
        PublicPostSearch => gettext("Search of Public Posts"),
        Unsupported => gettext("Unsupported Transaction"),
    }
}

/// The transaction title, marked when the transaction is a refund.
pub(crate) fn transaction_display_title(transaction: &tdlib::types::StarTransaction) -> String {
    let title = transaction_title(&transaction.r#type);
    if transaction.is_refund {
        format!("{title} ({})", gettext("Refund"))
    } else {
        title
    }
}

/// How long a subscription period is, in words a price can be followed by:
/// "month", "week", or "N days".
pub(crate) fn subscription_period_text(period_seconds: i32) -> String {
    const DAY: i32 = 86400;
    match period_seconds {
        p if p == 30 * DAY => gettext("month"),
        p if p == 7 * DAY => gettext("week"),
        p if p == 365 * DAY => gettext("year"),
        p if p > 0 && p % DAY == 0 => {
            crate::i18n::gettext_f("{count} days", &[("count", &(p / DAY).to_string())])
        }
        // Test invoices use periods of a few minutes.
        p => crate::i18n::gettext_f(
            "{count} minutes",
            &[("count", &(p / 60).max(1).to_string())],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(star_count: i64, nanostar_count: i32) -> StarAmount {
        StarAmount {
            star_count,
            nanostar_count,
        }
    }

    #[test]
    fn whole_amounts_have_no_fraction() {
        assert_eq!(star_amount_text(&amount(0, 0)), "0");
        assert_eq!(star_amount_text(&amount(1250, 0)), "1250");
        assert_eq!(star_amount_text(&amount(-3, 0)), "-3");
    }

    #[test]
    fn fractions_are_truncated_to_hundredths() {
        assert_eq!(star_amount_text(&amount(12, 500_000_000)), "12.5");
        assert_eq!(star_amount_text(&amount(12, 250_000_000)), "12.25");
        assert_eq!(star_amount_text(&amount(12, 50_000_000)), "12.05");
        assert_eq!(star_amount_text(&amount(12, 999_999_999)), "12.99");
        assert_eq!(star_amount_text(&amount(12, 1)), "12");
    }

    #[test]
    fn negative_fractions_keep_the_sign() {
        // TDLib: the nanostar count has the sign of the amount.
        assert_eq!(star_amount_text(&amount(0, -250_000_000)), "-0.25");
        assert_eq!(star_amount_text(&amount(-1, -500_000_000)), "-1.5");
    }

    #[test]
    fn incoming_amounts_get_a_plus() {
        assert_eq!(signed_star_amount_text(&amount(50, 0)), "+50");
        assert_eq!(signed_star_amount_text(&amount(-12, -500_000_000)), "-12.5");
        assert_eq!(signed_star_amount_text(&amount(0, 0)), "0");
    }

    #[test]
    fn transactions_have_distinct_titles() {
        use StarTransactionType::*;
        let titles = [
            transaction_title(&PremiumBotDeposit),
            transaction_title(&AppStoreDeposit),
            transaction_title(&GooglePlayDeposit),
            transaction_title(&FragmentDeposit),
            transaction_title(&TelegramAdsWithdrawal),
            transaction_title(&PublicPostSearch),
            transaction_title(&Unsupported),
        ];
        for (index, title) in titles.iter().enumerate() {
            assert!(!title.is_empty());
            assert!(!titles[..index].contains(title), "duplicate title {title}");
        }
    }

    #[test]
    fn refunds_are_marked() {
        let transaction = tdlib::types::StarTransaction {
            id: "1".into(),
            star_amount: amount(5, 0),
            is_refund: true,
            date: 0,
            r#type: StarTransactionType::FragmentDeposit,
        };
        assert_eq!(
            transaction_display_title(&transaction),
            "Top-Up via Fragment (Refund)"
        );
    }

    #[test]
    fn subscription_periods() {
        assert_eq!(subscription_period_text(30 * 86400), "month");
        assert_eq!(subscription_period_text(7 * 86400), "week");
        assert_eq!(subscription_period_text(3 * 86400), "3 days");
        assert_eq!(subscription_period_text(300), "5 minutes");
    }
}

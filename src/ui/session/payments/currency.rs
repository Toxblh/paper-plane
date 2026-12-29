//! Formatting of invoice amounts.
//!
//! TDLib gives an amount in the smallest units of a currency plus the ISO
//! 4217 code. How many digits follow the decimal point depends on the
//! currency; the table below is the one the official apps use (Telegram's
//! `currencies.json`), with 2 as the fallback.

use tdlib::types::LabeledPricePart;

use crate::strings;

/// Number of digits after the decimal point for a currency code.
pub(crate) fn currency_exponent(currency: &str) -> u32 {
    match currency.to_ascii_uppercase().as_str() {
        "CLF" => 4,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "BIF" | "BYR" | "CLP" | "CVE" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "MGA"
        | "PYG" | "RWF" | "UGX" | "UYI" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "MRO" => 1,
        _ => 2,
    }
}

/// The symbol of a common currency and whether it goes before the number.
fn currency_symbol(currency: &str) -> Option<(&'static str, bool)> {
    Some(match currency {
        "USD" => ("$", true),
        "EUR" => ("€", true),
        "GBP" => ("£", true),
        "JPY" => ("¥", true),
        "CNY" => ("CN¥", true),
        "INR" => ("₹", true),
        "BRL" => ("R$", true),
        "KRW" => ("₩", true),
        "ILS" => ("₪", true),
        "RUB" => ("₽", false),
        "UAH" => ("₴", false),
        "KZT" => ("₸", false),
        "TRY" => ("₺", false),
        "PLN" => ("zł", false),
        "VND" => ("₫", false),
        _ => return None,
    })
}

/// Groups the digits of a whole number by thousands with narrow no-break
/// spaces: "1 500 000".
fn group_thousands(digits: &str) -> String {
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push('\u{202f}');
        }
        grouped.push(digit);
    }
    grouped
}

/// The bare number of an amount in minor units: "12.50", "1 500", "-0.005".
pub(crate) fn format_number(amount: i64, exponent: u32) -> String {
    let sign = if amount < 0 { "-" } else { "" };
    let amount = amount.unsigned_abs();
    let divider = 10u64.pow(exponent);
    let whole = group_thousands(&(amount / divider).to_string());
    if exponent == 0 {
        format!("{sign}{whole}")
    } else {
        format!(
            "{sign}{whole}.{:0width$}",
            amount % divider,
            width = exponent as usize
        )
    }
}

/// A price for display: "$12.50", "1 500 ₽", "12.500 KWD", "25 Stars".
pub(crate) fn format_amount(amount: i64, currency: &str) -> String {
    let currency = currency.to_ascii_uppercase();
    if currency == "XTR" {
        return strings::stars_text(amount);
    }
    let number = format_number(amount, currency_exponent(&currency));
    match currency_symbol(&currency) {
        Some((symbol, true)) => match number.strip_prefix('-') {
            Some(positive) => format!("-{symbol}{positive}"),
            None => format!("{symbol}{number}"),
        },
        Some((symbol, false)) => format!("{number}\u{a0}{symbol}"),
        None => format!("{number}\u{a0}{currency}"),
    }
}

/// Parses what a user typed as an amount ("12", "12.5", "12,50") into minor
/// units. `None` for anything that is not a non-negative amount of the
/// currency's precision.
pub(crate) fn parse_amount(text: &str, currency: &str) -> Option<i64> {
    let exponent = currency_exponent(currency) as usize;
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{202f}' && *c != '\u{a0}')
        .collect();
    let text = text.replace(',', ".");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if whole.is_empty() && fraction.is_empty() {
        return None;
    }
    if !whole.chars().all(|c| c.is_ascii_digit())
        || !fraction.chars().all(|c| c.is_ascii_digit())
        || fraction.len() > exponent
    {
        return None;
    }
    let whole: i64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let mut minor: i64 = if fraction.is_empty() {
        0
    } else {
        fraction.parse().ok()?
    };
    for _ in fraction.len()..exponent {
        minor = minor.checked_mul(10)?;
    }
    whole
        .checked_mul(10i64.checked_pow(exponent as u32)?)?
        .checked_add(minor)
}

/// Sum of price parts.
pub(crate) fn parts_total(parts: &[LabeledPricePart]) -> i64 {
    parts.iter().map(|part| part.amount).sum()
}

/// What the user pays: the invoice, the chosen shipping option and the tip.
pub(crate) fn invoice_total(
    price_parts: &[LabeledPricePart],
    shipping_parts: &[LabeledPricePart],
    tip_amount: i64,
) -> i64 {
    parts_total(price_parts) + parts_total(shipping_parts) + tip_amount
}

/// A tip clamped to what the invoice allows.
pub(crate) fn clamp_tip(tip_amount: i64, max_tip_amount: i64) -> i64 {
    tip_amount.clamp(0, max_tip_amount.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(amount: i64) -> LabeledPricePart {
        LabeledPricePart {
            label: String::new(),
            amount,
        }
    }

    #[test]
    fn exponents() {
        assert_eq!(currency_exponent("USD"), 2);
        assert_eq!(currency_exponent("jpy"), 0);
        assert_eq!(currency_exponent("KWD"), 3);
        assert_eq!(currency_exponent("CLF"), 4);
        assert_eq!(currency_exponent("MRO"), 1);
        // Unknown codes fall back to two digits.
        assert_eq!(currency_exponent("ZZZ"), 2);
    }

    #[test]
    fn symbols_before_the_number() {
        assert_eq!(format_amount(1250, "USD"), "$12.50");
        assert_eq!(format_amount(5, "EUR"), "€0.05");
        assert_eq!(format_amount(-1250, "USD"), "-$12.50");
        assert_eq!(format_amount(1500, "JPY"), "¥1\u{202f}500");
    }

    #[test]
    fn symbols_after_the_number() {
        assert_eq!(format_amount(150000, "RUB"), "1\u{202f}500.00\u{a0}₽");
        assert_eq!(format_amount(9900, "UAH"), "99.00\u{a0}₴");
    }

    #[test]
    fn unknown_currencies_show_their_code() {
        assert_eq!(format_amount(12500, "KWD"), "12.500\u{a0}KWD");
        assert_eq!(format_amount(1250, "chf"), "12.50\u{a0}CHF");
        assert_eq!(
            format_amount(1234567, "CLP"),
            "1\u{202f}234\u{202f}567\u{a0}CLP"
        );
    }

    #[test]
    fn stars_are_counted_not_priced() {
        assert_eq!(format_amount(25, "XTR"), "25 Stars");
        assert_eq!(format_amount(1, "XTR"), "1 Star");
    }

    #[test]
    fn numbers() {
        assert_eq!(format_number(0, 2), "0.00");
        assert_eq!(format_number(-5, 3), "-0.005");
        assert_eq!(format_number(100000000, 2), "1\u{202f}000\u{202f}000.00");
        assert_eq!(
            format_number(i64::MIN, 2),
            "-92\u{202f}233\u{202f}720\u{202f}368\u{202f}547\u{202f}758.08"
        );
    }

    #[test]
    fn typed_amounts() {
        assert_eq!(parse_amount("12", "USD"), Some(1200));
        assert_eq!(parse_amount("12.5", "USD"), Some(1250));
        assert_eq!(parse_amount("12,50", "USD"), Some(1250));
        assert_eq!(parse_amount(" 1 500 ", "JPY"), Some(1500));
        assert_eq!(parse_amount(".5", "USD"), Some(50));
        assert_eq!(parse_amount("1.005", "KWD"), Some(1005));
        // Too precise, negative, or not a number.
        assert_eq!(parse_amount("1.005", "USD"), None);
        assert_eq!(parse_amount("1.5", "JPY"), None);
        assert_eq!(parse_amount("-1", "USD"), None);
        assert_eq!(parse_amount("abc", "USD"), None);
        assert_eq!(parse_amount("", "USD"), None);
        assert_eq!(parse_amount("99999999999999999999", "USD"), None);
    }

    #[test]
    fn totals() {
        assert_eq!(parts_total(&[part(1000), part(-200)]), 800);
        assert_eq!(invoice_total(&[part(1000)], &[part(300)], 150), 1450);
        assert_eq!(invoice_total(&[], &[], 0), 0);
    }

    #[test]
    fn tips_stay_within_the_limit() {
        assert_eq!(clamp_tip(500, 300), 300);
        assert_eq!(clamp_tip(-5, 300), 0);
        assert_eq!(clamp_tip(100, 300), 100);
        assert_eq!(clamp_tip(100, 0), 0);
    }
}

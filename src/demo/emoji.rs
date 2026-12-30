//! A chat full of standard emoji: in the middle of text, alone, with skin
//! tones, joiner sequences, flags and keycaps, and as reactions. It is what
//! the cost of emoji in a message row is measured on, and where a sequence
//! Telegram has no picture for can be seen next to those it has.

use super::*;

pub(super) const EMOJILAB: i64 = 16;
/// Messages of the chat: enough for several screens of scrolling.
pub(super) const EMOJI_MESSAGES: usize = 300;

impl World {
    pub(super) fn populate_emoji_lab(&mut self) {
        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });

        self.add_user(EMOJILAB, "Emma", "Emoji 🌸", "emma_emoji", false);
        self.add_chat(EMOJILAB, "Emma Emoji 🌸", private(EMOJILAB), 860, false);

        const BODIES: &[&str] = &[
            "Доброе утро ☀️ кофе готов ☕️🥐",
            "😀😃😄😁😆😅😂🤣",
            "On my way 🚗💨 see you at 5️⃣ 👍🏽",
            "🇷🇺 🇩🇪 🇯🇵 🇫🇷 🇺🇸 — which one next? ✈️",
            "Family trip 👨‍👩‍👧‍👦 and the dog 🐕‍🦺, the bear 🐻‍❄️ stays home",
            "No emoji in this one, only words and a number: 42",
            "👋🏻👋🏼👋🏽👋🏾👋🏿 hello from all of us 🫱🏻‍🫲🏿",
            "Сделано ✅ осталось ❌ два ⚠️ пункта, см. п. 1️⃣ и 2️⃣",
            "❤️🧡💛💚💙💜 🏳️‍🌈",
            "Text signs stay text: © ® ™ — and with a selector: ©️ ®️ ™️",
            "Too new for the pack, so the font draws it: 🧑‍🤝‍🧑 and next to it 🎉",
            "🎉",
        ];
        const REACTIONS: &[&[(&str, i32)]] = &[
            &[("👍", 3), ("❤", 2), ("🔥", 1)],
            &[("😂", 5), ("🤔", 1)],
            &[("🎉", 2), ("👏", 4), ("🤯", 1), ("🙏", 2)],
        ];

        let mut previous = 0;
        for n in 0..EMOJI_MESSAGES {
            let ago = (EMOJI_MESSAGES - n) as i32 * 7 + 5;
            let sender = if n % 3 == 2 { ME } else { EMOJILAB };
            let message = self.text(EMOJILAB, sender, ago, BODIES[n % BODIES.len()]);
            // Emoji in a reply header, and in the pinned bar.
            if n % 6 == 5 {
                message.reply_to = Some(enums::MessageReplyTo::Message(types::MessageReplyToMessage {
                    chat_id: EMOJILAB,
                    message_id: previous,
                    ..zero()
                }));
            }
            message.is_pinned = n + 5 == EMOJI_MESSAGES;
            previous = message.id;
            if n % 4 == 1 {
                let info = message.interaction_info.get_or_insert_with(zero);
                let reactions = info.reactions.get_or_insert_with(zero);
                for &(emoji, count) in REACTIONS[n / 4 % REACTIONS.len()] {
                    reactions.reactions.push(reaction(emoji, count, false));
                }
            }
        }
    }
}

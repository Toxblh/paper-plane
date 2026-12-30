//! A chat whose newest messages are walls of text, each much taller than a
//! phone screen: plain, with links, with formatting, with a spoiler and
//! inline code, incoming and outgoing. It is what a finger lands on when it
//! scrolls a long read, so every touch test of the history starts here
//! (docs/dev-touch-rig.md).

use super::*;

pub(super) const LONGREAD: i64 = 13;
/// A chat of everything that carries a link outside plain message text: see
/// `populate_touch_lab`.
pub(super) const TOUCHLAB: i64 = 14;
/// The bio of [`TOUCHLAB`], long enough to wrap, with a link in it.
pub(super) const TOUCHLAB_BIO: &str = "Tests touch screens for a living. The notes are at https://example.org/touch-lab and nowhere else, so do not ask for a copy by mail.";
pub(super) const TOUCHLAB_BIO_LINK: &str = "https://example.org/touch-lab";

const SENTENCES: &[&str] = &[
    "The path leaves the hut by the north door and keeps to the left bank for the first hour.",
    "Nobody had told us that the bridge was gone, so we lost most of the morning looking for a ford.",
    "By noon the cloud had come down to the saddle and the cairns were the only thing to follow.",
    "There is a spring under the second larch, easy to miss when the grass is high.",
    "We ate standing up, because every stone was wet and the wind did not let anyone sit for long.",
    "The warden says the upper route is shorter, but he has not carried a full pack over it since spring.",
    "After the scree the ground turns to peat and the boots get heavy with every step.",
    "From the ridge one can see both lakes at once, which is why people stop there far too long.",
    "The descent is the hard part: four hundred metres of loose rock with nothing to hold on to.",
    "It was dark when we reached the road, and the last bus had left an hour before.",
];

/// About `words` words of prose in paragraphs; `seed` shifts where it starts.
pub(super) fn prose(seed: usize, words: usize) -> String {
    let mut text = String::new();
    let mut count = 0;
    let mut i = seed;
    while count < words {
        let sentence = SENTENCES[i % SENTENCES.len()];
        text.push_str(sentence);
        count += sentence.split(' ').count();
        i += 1;
        text.push_str(if (i - seed).is_multiple_of(5) { "\n\n" } else { " " });
    }
    text.trim_end().to_owned()
}

impl World {
    pub(super) fn populate_walls(&mut self) {
        use enums::TextEntityType as E;
        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });

        self.add_user(LONGREAD, "Ivy", "Longread", "ivy_longread", false);
        self.add_chat(LONGREAD, "Ivy Longread", private(LONGREAD), 890, false);

        // Something ordinary above the walls, so that "the middle of the
        // history" exists too.
        for i in 0..40 {
            let sender = if i % 3 == 0 { ME } else { LONGREAD };
            self.text(LONGREAD, sender, 600 - i, &format!("Short note {} before the long ones", i + 1));
        }

        let post = |world: &mut World, sender: i64, ago: i32, text: types::FormattedText| {
            world.post(
                LONGREAD,
                user_sender(sender),
                ago,
                enums::MessageContent::MessageText(types::MessageText { text, ..zero() }),
            );
        };

        // Plain, incoming.
        post(self, LONGREAD, 300, plain(&prose(0, 700)));
        // Plain, outgoing.
        post(self, ME, 290, plain(&prose(3, 600)));
        // Links all over, incoming.
        let mut linked = String::new();
        for i in 0..14 {
            linked.push_str(&prose(i, 40));
            linked.push_str(&format!(" See https://example.org/longread/part-{i} for the map. "));
        }
        let urls: Vec<String> = (0..14).map(|i| format!("https://example.org/longread/part-{i}")).collect();
        let marks: Vec<(&str, E)> = urls.iter().map(|url| (url.as_str(), E::Url)).collect();
        post(self, LONGREAD, 280, rich(linked.trim_end(), &marks));
        // Formatting, outgoing: bold, italic, underline, a quote.
        let formatted = format!(
            "{}\n\nBold part: the weather decides.\n\n{}\n\nItalic part: nobody decides the weather.\n\n{}\n\nQuoted: clear until three, then showers.\n\n{}\n\nUnderlined part: start before six.\n\n{}",
            prose(1, 120), prose(4, 120), prose(7, 120), prose(2, 120), prose(5, 120),
        );
        post(
            self,
            ME,
            270,
            rich(
                &formatted,
                &[
                    ("Bold part: the weather decides.", E::Bold),
                    ("Italic part: nobody decides the weather.", E::Italic),
                    ("clear until three, then showers.", E::BlockQuote),
                    ("Underlined part: start before six.", E::Underline),
                ],
            ),
        );
        // A spoiler and inline code in the middle of a wall, incoming.
        let hidden = format!(
            "{}\n\nThe gate code is hidden here, tap to see it: 4711 and the key is under the third stone.\n\n{}\n\nRun route.plan(day = 2) before you leave, and check ascent_m in the result.\n\n{}",
            prose(6, 220), prose(9, 220), prose(8, 220),
        );
        post(
            self,
            LONGREAD,
            260,
            rich(
                &hidden,
                &[
                    ("4711 and the key is under the third stone.", E::Spoiler),
                    ("route.plan(day = 2)", E::Code),
                    ("ascent_m", E::Code),
                ],
            ),
        );
        // The newest: plain again, outgoing, so the chat opens on a wall.
        post(self, ME, 250, plain(&prose(5, 650)));
    }

    /// What a finger must be able to drag the history by, and tap: service
    /// lines with the sender's name as a link, a poll and a checklist with
    /// links in their text, and the two messages a tap used to get wrong — a
    /// hidden spoiler, and inline code, below a link in the same text.
    pub(super) fn populate_touch_lab(&mut self) {
        use enums::MessageContent as C;
        use enums::TextEntityType as E;
        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });

        self.add_user(TOUCHLAB, "Tess", "Touchlab", "tess_touchlab", false);
        self.add_chat(TOUCHLAB, "Tess Touchlab", private(TOUCHLAB), 880, false);

        for i in 0..12 {
            let sender = if i % 2 == 0 { TOUCHLAB } else { ME };
            self.text(TOUCHLAB, sender, 200 - i, &format!("Touch note {}", i + 1));
        }
        let service = |world: &mut World, ago: i32, count: usize| {
            for i in 0..count {
                let sender = if i % 2 == 0 { TOUCHLAB } else { ME };
                world.post(TOUCHLAB, user_sender(sender), ago, C::MessageScreenshotTaken);
            }
        };
        let text_url = |url: &str| E::TextUrl(types::TextEntityTypeTextUrl { url: url.to_owned() });

        service(self, 150, 3);
        let options = ["Left bank", "Upper route", "Wait for the bus"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| types::PollOption {
                id: i.to_string(),
                text: plain(name),
                voter_count: [1, 1, 0][i],
                vote_percentage: [50, 50, 0][i],
                ..zero()
            })
            .collect();
        self.post(
            TOUCHLAB,
            user_sender(TOUCHLAB),
            140,
            C::MessagePoll(types::MessagePoll {
                poll: types::Poll {
                    id: 14_001,
                    question: rich(
                        "Which way down, after reading the route notes and the warden's warning about the scree?",
                        &[("route notes", text_url("https://example.org/route-notes"))],
                    ),
                    options,
                    total_voter_count: 2,
                    can_see_results: true,
                    ..zero()
                },
                ..zero()
            }),
        );
        let task = |id: i32, text: types::FormattedText| types::ChecklistTask { id, text, ..zero() };
        self.post(
            TOUCHLAB,
            user_sender(TOUCHLAB),
            130,
            C::MessageChecklist(types::MessageChecklist {
                list: types::Checklist {
                    title: rich(
                        "Before the trip, from the packing list",
                        &[("packing list", text_url("https://example.org/packing"))],
                    ),
                    tasks: vec![
                        task(1, rich("Print the map from https://example.org/map", &[("https://example.org/map", E::Url)])),
                        task(2, plain("Charge the head torch")),
                        task(3, rich("Book the hut at https://example.org/hut", &[("https://example.org/hut", E::Url)])),
                    ],
                    can_mark_tasks_as_done: true,
                    ..zero()
                },
            }),
        );
        service(self, 120, 3);
        let message = |world: &mut World, ago: i32, text: types::FormattedText| {
            world.post(
                TOUCHLAB,
                user_sender(TOUCHLAB),
                ago,
                C::MessageText(types::MessageText { text, ..zero() }),
            );
        };
        // A link above a hidden spoiler, with characters that are longer in
        // markup than on screen in between.
        message(
            self,
            110,
            rich(
                "Gate & fence <map>: https://example.org/gate\nRock & roll, \"quoted\" it's <fine>.\nSpoiler below the link: the code is 4711.",
                &[("https://example.org/gate", E::Url), ("the code is 4711.", E::Spoiler)],
            ),
        );
        // The same with inline code below the link.
        message(
            self,
            100,
            rich(
                "Docs & notes <draft>: https://example.org/docs\nRock & roll, \"quoted\" it's <fine>.\nCode below the link: route.plan(day = 2)",
                &[("https://example.org/docs", E::Url), ("route.plan(day = 2)", E::Code)],
            ),
        );
        // Both below a link with a title, a mention and a hashtag, after
        // text that is longer in UTF-8 than in UTF-16 and the other way round.
        message(
            self,
            95,
            rich(
                "Ёлка 🗺 и карта: the route notes, @tess_touchlab, #gate\nSpoiler: ключ под камнем. Code: ascent_m",
                &[
                    ("the route notes", text_url("https://example.org/route-notes?day=2&night=1")),
                    ("@tess_touchlab", E::Mention),
                    ("#gate", E::Hashtag),
                    ("ключ под камнем.", E::Spoiler),
                    ("ascent_m", E::Code),
                ],
            ),
        );
        service(self, 90, 2);
    }
}

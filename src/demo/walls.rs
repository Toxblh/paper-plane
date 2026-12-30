//! A chat whose newest messages are walls of text, each much taller than a
//! phone screen: plain, with links, with formatting, with a spoiler and
//! inline code, incoming and outgoing. It is what a finger lands on when it
//! scrolls a long read, so every touch test of the history starts here
//! (docs/dev-touch-rig.md).

use super::*;

pub(super) const LONGREAD: i64 = 13;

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
fn prose(seed: usize, words: usize) -> String {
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
}

//! The story viewer's position and auto-advance state machine, free of any
//! widget so it can be tested: which story of which chat is on screen, how
//! far its timer ran, why playback is paused and where "next" leads.

/// One chat of the viewing sequence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ChatEntry {
    pub(crate) chat_id: i64,
    /// Story identifiers in chronological order. Never empty.
    pub(crate) story_ids: Vec<i32>,
    /// The story to show when the viewer arrives at this chat (the first
    /// unread one).
    pub(crate) start: usize,
}

impl ChatEntry {
    pub(crate) fn new(chat_id: i64, story_ids: Vec<i32>, start: usize) -> Option<Self> {
        if story_ids.is_empty() {
            return None;
        }
        let start = start.min(story_ids.len() - 1);
        Some(Self {
            chat_id,
            story_ids,
            start,
        })
    }
}

/// Why playback is held. Reasons are independent: playback runs only when
/// none is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PauseReason {
    /// The user paused (Space or the pause button).
    User = 1,
    /// The pointer is held down on the story.
    Hold = 1 << 1,
    /// The content is still loading.
    Loading = 1 << 2,
    /// The reply field has the focus.
    Typing = 1 << 3,
    /// A menu or dialog covers the story.
    Overlay = 1 << 4,
}

/// What a transition did, so the widget knows how much to reload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The position is unchanged.
    Stay,
    /// Another story (or the same one restarted) of the same chat.
    Story,
    /// Another chat.
    Chat,
    /// The sequence is over: close the viewer.
    Close,
}

#[derive(Clone, Debug)]
pub(crate) struct Playback {
    chats: Vec<ChatEntry>,
    chat: usize,
    story: usize,
    /// Seconds the current story has been shown.
    elapsed: f64,
    /// Seconds the current story is shown for; `None` while unknown (still
    /// loading) or for content that never advances by itself.
    duration: Option<f64>,
    pause: u8,
}

impl Playback {
    /// Starts at chat `chat` (clamped) on that chat's `start` story. `None`
    /// when there is nothing to show.
    pub(crate) fn new(chats: Vec<ChatEntry>, chat: usize) -> Option<Self> {
        if chats.is_empty() {
            return None;
        }
        let chat = chat.min(chats.len() - 1);
        let story = chats[chat].start;
        Some(Self {
            chats,
            chat,
            story,
            elapsed: 0.0,
            duration: None,
            pause: 0,
        })
    }

    pub(crate) fn chat_id(&self) -> i64 {
        self.chats[self.chat].chat_id
    }

    pub(crate) fn story_id(&self) -> i32 {
        self.chats[self.chat].story_ids[self.story]
    }

    pub(crate) fn story_index(&self) -> usize {
        self.story
    }

    /// Number of stories of the current chat.
    pub(crate) fn story_count(&self) -> usize {
        self.chats[self.chat].story_ids.len()
    }

    pub(crate) fn has_previous_chat(&self) -> bool {
        self.chat > 0
    }

    pub(crate) fn has_next_chat(&self) -> bool {
        self.chat + 1 < self.chats.len()
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.pause != 0
    }

    pub(crate) fn is_paused_by(&self, reason: PauseReason) -> bool {
        self.pause & reason as u8 != 0
    }

    pub(crate) fn set_paused(&mut self, reason: PauseReason, paused: bool) {
        if paused {
            self.pause |= reason as u8;
        } else {
            self.pause &= !(reason as u8);
        }
    }

    /// Space / the pause button. Returns the new user-pause state.
    pub(crate) fn toggle_user_pause(&mut self) -> bool {
        let paused = !self.is_paused_by(PauseReason::User);
        self.set_paused(PauseReason::User, paused);
        paused
    }

    /// Sets how long the current story is shown. Does not restart it.
    pub(crate) fn set_duration(&mut self, duration: Option<f64>) {
        self.duration = duration.filter(|duration| *duration > 0.0);
    }

    /// Overrides the elapsed time with the position of a playing video, so
    /// the progress bar follows the real playback rather than a wall clock.
    pub(crate) fn sync_elapsed(&mut self, elapsed: f64) {
        self.elapsed = elapsed.max(0.0);
    }

    /// Progress of the current story, 0.0..=1.0.
    pub(crate) fn fraction(&self) -> f64 {
        match self.duration {
            Some(duration) => (self.elapsed / duration).clamp(0.0, 1.0),
            None => 0.0,
        }
    }

    fn restart(&mut self) {
        self.elapsed = 0.0;
        self.duration = None;
        // A hold or a user pause belongs to the story it was made on.
        self.pause &= !(PauseReason::Hold as u8 | PauseReason::User as u8);
    }

    /// Advances the timer by `dt` seconds; moves on when the story is over.
    pub(crate) fn tick(&mut self, dt: f64) -> Step {
        if self.is_paused() {
            return Step::Stay;
        }
        let Some(duration) = self.duration else {
            return Step::Stay;
        };
        self.elapsed += dt.max(0.0);
        if self.elapsed >= duration {
            self.next()
        } else {
            Step::Stay
        }
    }

    /// The next story; after a chat's last story, the next chat; after the
    /// last chat, the end.
    pub(crate) fn next(&mut self) -> Step {
        if self.story + 1 < self.story_count() {
            self.story += 1;
            self.restart();
            Step::Story
        } else {
            self.next_chat()
        }
    }

    /// The previous story; on a chat's first story, the previous chat; on
    /// the very first story, a restart of it.
    pub(crate) fn previous(&mut self) -> Step {
        if self.story > 0 {
            self.story -= 1;
            self.restart();
            Step::Story
        } else if self.chat > 0 {
            self.previous_chat()
        } else {
            self.restart();
            Step::Story
        }
    }

    pub(crate) fn next_chat(&mut self) -> Step {
        if self.has_next_chat() {
            self.chat += 1;
            self.story = self.chats[self.chat].start;
            self.restart();
            Step::Chat
        } else {
            Step::Close
        }
    }

    pub(crate) fn previous_chat(&mut self) -> Step {
        if self.chat > 0 {
            self.chat -= 1;
            self.story = self.chats[self.chat].start;
            self.restart();
            Step::Chat
        } else {
            Step::Stay
        }
    }

    /// Remembers that the current story was seen, so coming back to this
    /// chat resumes after it instead of at the stale start.
    pub(crate) fn mark_current_seen(&mut self) {
        let entry = &mut self.chats[self.chat];
        entry.start = (self.story + 1).min(entry.story_ids.len() - 1);
    }

    /// Replaces a temporary story id by the final one (a finished post).
    pub(crate) fn replace_story_id(&mut self, chat_id: i64, old_id: i32, new_id: i32) {
        for entry in self.chats.iter_mut().filter(|e| e.chat_id == chat_id) {
            for id in entry.story_ids.iter_mut().filter(|id| **id == old_id) {
                *id = new_id;
            }
        }
    }

    /// Drops a deleted story from the sequence.
    pub(crate) fn remove_story(&mut self, chat_id: i64, story_id: i32) -> Step {
        let Some(chat) = self.chats.iter().position(|e| e.chat_id == chat_id) else {
            return Step::Stay;
        };
        let Some(index) = self.chats[chat]
            .story_ids
            .iter()
            .position(|id| *id == story_id)
        else {
            return Step::Stay;
        };

        let is_current_chat = chat == self.chat;
        let was_current = is_current_chat && index == self.story;
        let entry = &mut self.chats[chat];
        entry.story_ids.remove(index);

        if entry.story_ids.is_empty() {
            // The whole chat goes away.
            self.chats.remove(chat);
            if self.chats.is_empty() {
                return Step::Close;
            }
            if chat < self.chat {
                self.chat -= 1;
                return Step::Stay;
            }
            if !is_current_chat {
                return Step::Stay;
            }
            if self.chat >= self.chats.len() {
                return Step::Close;
            }
            // The following chat slid into the current slot.
            self.story = self.chats[self.chat].start;
            self.restart();
            return Step::Chat;
        }

        if index < entry.start || entry.start >= entry.story_ids.len() {
            entry.start = entry.start.saturating_sub(1);
        }
        if !is_current_chat {
            return Step::Stay;
        }
        if index < self.story {
            self.story -= 1;
            return Step::Stay;
        }
        if !was_current {
            return Step::Stay;
        }
        if self.story >= self.story_count() {
            // The last story of the chat was deleted while on screen.
            return self.next_chat();
        }
        // The following story slid into the current slot.
        self.restart();
        Step::Story
    }
}

/// How full segment `index` of the progress bar is, when story `current` is
/// `fraction` done: earlier segments are full, later ones empty.
pub(crate) fn segment_fill(index: usize, current: usize, fraction: f64) -> f64 {
    match index.cmp(&current) {
        std::cmp::Ordering::Less => 1.0,
        std::cmp::Ordering::Equal => fraction.clamp(0.0, 1.0),
        std::cmp::Ordering::Greater => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(chat_id: i64, ids: &[i32], start: usize) -> ChatEntry {
        ChatEntry::new(chat_id, ids.to_vec(), start).unwrap()
    }

    fn two_chats() -> Playback {
        Playback::new(vec![entry(1, &[10, 11, 12], 0), entry(2, &[20, 21], 1)], 0).unwrap()
    }

    #[test]
    fn empty_sequences_are_rejected() {
        assert!(Playback::new(Vec::new(), 0).is_none());
        assert!(ChatEntry::new(1, Vec::new(), 0).is_none());
        // Out-of-range indices are clamped.
        assert_eq!(ChatEntry::new(1, vec![5, 6], 9).unwrap().start, 1);
        let playback = Playback::new(vec![entry(1, &[10], 0)], 7).unwrap();
        assert_eq!((playback.chat_id(), playback.story_id()), (1, 10));
    }

    #[test]
    fn starts_at_the_chat_start_story() {
        let playback = Playback::new(vec![entry(1, &[10, 11, 12], 2)], 0).unwrap();
        assert_eq!(playback.story_id(), 12);
        assert_eq!(playback.story_index(), 2);
        assert_eq!(playback.story_count(), 3);
    }

    #[test]
    fn auto_advance_after_the_duration() {
        let mut playback = two_chats();
        // No duration yet (loading): the timer does not run.
        assert_eq!(playback.tick(100.0), Step::Stay);
        assert_eq!(playback.fraction(), 0.0);

        playback.set_duration(Some(5.0));
        assert_eq!(playback.tick(2.5), Step::Stay);
        assert!((playback.fraction() - 0.5).abs() < 1e-9);
        assert_eq!(playback.tick(2.4), Step::Stay);
        assert_eq!(playback.tick(0.2), Step::Story);
        assert_eq!(playback.story_id(), 11);
        // The new story starts from zero and waits for its own duration.
        assert_eq!(playback.fraction(), 0.0);
        assert_eq!(playback.tick(100.0), Step::Stay);
    }

    #[test]
    fn wraps_to_the_next_chat_and_closes_at_the_end() {
        let mut playback = two_chats();
        assert_eq!(playback.next(), Step::Story);
        assert_eq!(playback.next(), Step::Story);
        assert_eq!(playback.story_id(), 12);
        // Last story of chat 1: on to chat 2, at its start story.
        assert_eq!(playback.next(), Step::Chat);
        assert_eq!((playback.chat_id(), playback.story_id()), (2, 21));
        assert!(!playback.has_next_chat());
        assert!(playback.has_previous_chat());
        // Last story of the last chat: the viewer closes.
        assert_eq!(playback.next(), Step::Close);
        assert_eq!((playback.chat_id(), playback.story_id()), (2, 21));
    }

    #[test]
    fn auto_advance_wraps_too() {
        let mut playback =
            Playback::new(vec![entry(1, &[10], 0), entry(2, &[20], 0)], 0).unwrap();
        playback.set_duration(Some(1.0));
        assert_eq!(playback.tick(1.0), Step::Chat);
        assert_eq!(playback.chat_id(), 2);
        playback.set_duration(Some(1.0));
        assert_eq!(playback.tick(1.5), Step::Close);
    }

    #[test]
    fn previous_steps_back_then_to_the_previous_chat_then_restarts() {
        let mut playback = two_chats();
        playback.next_chat();
        assert_eq!((playback.chat_id(), playback.story_id()), (2, 21));
        assert_eq!(playback.previous(), Step::Story);
        assert_eq!(playback.story_id(), 20);
        assert_eq!(playback.previous(), Step::Chat);
        assert_eq!((playback.chat_id(), playback.story_id()), (1, 10));

        // The very first story restarts.
        playback.set_duration(Some(5.0));
        playback.tick(3.0);
        assert_eq!(playback.previous(), Step::Story);
        assert_eq!(playback.story_id(), 10);
        assert_eq!(playback.fraction(), 0.0);
        assert_eq!(playback.previous_chat(), Step::Stay);
    }

    #[test]
    fn pause_reasons_are_independent() {
        let mut playback = two_chats();
        playback.set_duration(Some(5.0));
        playback.set_paused(PauseReason::Loading, true);
        playback.set_paused(PauseReason::Typing, true);
        assert_eq!(playback.tick(10.0), Step::Stay);
        assert_eq!(playback.story_id(), 10);

        playback.set_paused(PauseReason::Loading, false);
        assert!(playback.is_paused());
        assert_eq!(playback.tick(10.0), Step::Stay);

        playback.set_paused(PauseReason::Typing, false);
        assert!(!playback.is_paused());
        assert_eq!(playback.tick(10.0), Step::Story);
    }

    #[test]
    fn user_pause_toggles_and_ends_with_the_story() {
        let mut playback = two_chats();
        playback.set_duration(Some(5.0));
        assert!(playback.toggle_user_pause());
        assert_eq!(playback.tick(10.0), Step::Stay);
        assert!(!playback.toggle_user_pause());
        assert!(playback.toggle_user_pause());

        // Typing survives a manual skip, the user pause does not.
        playback.set_paused(PauseReason::Typing, true);
        assert_eq!(playback.next(), Step::Story);
        assert!(!playback.is_paused_by(PauseReason::User));
        assert!(playback.is_paused_by(PauseReason::Typing));
    }

    #[test]
    fn video_position_drives_the_fraction() {
        let mut playback = two_chats();
        playback.set_duration(Some(10.0));
        playback.sync_elapsed(4.0);
        assert!((playback.fraction() - 0.4).abs() < 1e-9);
        playback.sync_elapsed(40.0);
        assert_eq!(playback.fraction(), 1.0);
        // A zero or negative duration means "unknown".
        playback.set_duration(Some(0.0));
        assert_eq!(playback.fraction(), 0.0);
    }

    #[test]
    fn seen_stories_move_the_resume_point() {
        let mut playback = two_chats();
        playback.mark_current_seen();
        playback.next();
        playback.mark_current_seen();
        playback.next_chat();
        assert_eq!(playback.previous_chat(), Step::Chat);
        // Stories 10 and 11 were seen: resume at 12.
        assert_eq!(playback.story_id(), 12);
        // Seeing the last story keeps the index in range.
        playback.mark_current_seen();
        playback.next_chat();
        playback.previous_chat();
        assert_eq!(playback.story_id(), 12);
    }

    #[test]
    fn deleting_the_current_story_shows_the_following_one() {
        let mut playback = two_chats();
        assert_eq!(playback.remove_story(1, 10), Step::Story);
        assert_eq!(playback.story_id(), 11);
        assert_eq!(playback.story_count(), 2);
    }

    #[test]
    fn deleting_an_earlier_story_keeps_the_current_one() {
        let mut playback = two_chats();
        playback.next();
        playback.next();
        assert_eq!(playback.story_id(), 12);
        assert_eq!(playback.remove_story(1, 10), Step::Stay);
        assert_eq!(playback.story_id(), 12);
        assert_eq!(playback.story_index(), 1);
        // A later or foreign story does not matter either.
        assert_eq!(playback.remove_story(2, 20), Step::Stay);
        assert_eq!(playback.remove_story(9, 99), Step::Stay);
        assert_eq!(playback.remove_story(1, 99), Step::Stay);
        assert_eq!(playback.story_id(), 12);
    }

    #[test]
    fn deleting_the_last_current_story_moves_on() {
        let mut playback = two_chats();
        playback.next();
        playback.next();
        assert_eq!(playback.remove_story(1, 12), Step::Chat);
        assert_eq!(playback.chat_id(), 2);

        let mut playback = Playback::new(vec![entry(1, &[10, 11], 1)], 0).unwrap();
        assert_eq!(playback.remove_story(1, 11), Step::Close);
    }

    #[test]
    fn deleting_a_whole_chat() {
        // The current chat's only story: the next chat takes over.
        let mut playback =
            Playback::new(vec![entry(1, &[10], 0), entry(2, &[20, 21], 1)], 0).unwrap();
        assert_eq!(playback.remove_story(1, 10), Step::Chat);
        assert_eq!((playback.chat_id(), playback.story_id()), (2, 21));
        assert!(!playback.has_previous_chat());

        // An earlier chat: the position is unchanged.
        let mut playback =
            Playback::new(vec![entry(1, &[10], 0), entry(2, &[20, 21], 0)], 1).unwrap();
        assert_eq!(playback.remove_story(1, 10), Step::Stay);
        assert_eq!((playback.chat_id(), playback.story_id()), (2, 20));
        assert!(!playback.has_previous_chat());

        // The only chat: nothing is left.
        let mut playback = Playback::new(vec![entry(1, &[10], 0)], 0).unwrap();
        assert_eq!(playback.remove_story(1, 10), Step::Close);

        // The last chat while it is current: nothing follows.
        let mut playback =
            Playback::new(vec![entry(1, &[10], 0), entry(2, &[20], 0)], 1).unwrap();
        assert_eq!(playback.remove_story(2, 20), Step::Close);
    }

    #[test]
    fn posted_story_gets_its_final_id() {
        let mut playback = two_chats();
        playback.replace_story_id(1, 10, 100);
        assert_eq!(playback.story_id(), 100);
        playback.replace_story_id(2, 10, 5);
        assert_eq!(playback.story_id(), 100);
    }

    #[test]
    fn segments() {
        assert_eq!(segment_fill(0, 1, 0.3), 1.0);
        assert_eq!(segment_fill(1, 1, 0.3), 0.3);
        assert_eq!(segment_fill(2, 1, 0.3), 0.0);
        assert_eq!(segment_fill(1, 1, 7.0), 1.0);
    }
}

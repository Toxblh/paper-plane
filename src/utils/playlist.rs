//! Pure helpers of the session audio player: playlist navigation, playback
//! time formatting, seek maths and the voice-note speed ladder.

/// What a playlist is made of. The kind decides the search filter that fills
/// it and the direction "next" moves in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PlaylistKind {
    /// Music files (`searchMessagesFilterAudio`).
    #[default]
    Music,
    /// Voice notes (`searchMessagesFilterVoiceNote`).
    Voice,
}

/// The playlist of one chat: message ids in ascending (chronological) order.
///
/// Voice notes advance towards *newer* messages, like listening to a
/// conversation in order. Music advances towards *older* messages: the official
/// clients build a chat's music queue newest-first (Android
/// `MediaController.playlist`, iOS `SharedMediaPlayer` with the default
/// order), so "next" after the track just received is the one sent before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Playlist {
    kind: PlaylistKind,
    ids: Vec<i64>,
}

impl Playlist {
    pub(crate) fn new(kind: PlaylistKind) -> Self {
        Self {
            kind,
            ids: Vec::new(),
        }
    }

    pub(crate) fn kind(&self) -> PlaylistKind {
        self.kind
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// Merges `ids` (any order, duplicates allowed) into the playlist and
    /// returns how many were new.
    pub(crate) fn merge(&mut self, ids: impl IntoIterator<Item = i64>) -> usize {
        let mut added = 0;
        for id in ids {
            if let Err(position) = self.ids.binary_search(&id) {
                self.ids.insert(position, id);
                added += 1;
            }
        }
        added
    }

    /// The item played after `current`. `current` does not have to be part of
    /// the playlist (it may have been deleted meanwhile): the neighbour by id
    /// is used then.
    pub(crate) fn next(&self, current: i64) -> Option<i64> {
        match self.kind {
            PlaylistKind::Voice => self.newer(current),
            PlaylistKind::Music => self.older(current),
        }
    }

    /// The item played before `current`; the mirror of [`Self::next`].
    pub(crate) fn previous(&self, current: i64) -> Option<i64> {
        match self.kind {
            PlaylistKind::Voice => self.older(current),
            PlaylistKind::Music => self.newer(current),
        }
    }

    fn newer(&self, current: i64) -> Option<i64> {
        let position = match self.ids.binary_search(&current) {
            Ok(position) => position + 1,
            Err(position) => position,
        };
        self.ids.get(position).copied()
    }

    fn older(&self, current: i64) -> Option<i64> {
        let position = match self.ids.binary_search(&current) {
            Ok(position) | Err(position) => position,
        };
        position.checked_sub(1).map(|position| self.ids[position])
    }
}

/// Formats a playback time as `M:SS`, or `H:MM:SS` from one hour on. Negative
/// and non-finite inputs count as zero.
pub(crate) fn format_clock(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds as u64
    } else {
        0
    };
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Formats `elapsed / total`, e.g. `0:12 / 3:45`.
pub(crate) fn format_progress(position: f64, duration: f64) -> String {
    format!("{} / {}", format_clock(position), format_clock(duration))
}

/// The played fraction in `0.0..=1.0`; `0.0` while the duration is unknown.
pub(crate) fn progress_fraction(position: f64, duration: f64) -> f64 {
    if !position.is_finite() || !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    (position / duration).clamp(0.0, 1.0)
}

/// Maps a pointer `x` inside a seek bar of `width` pixels to a fraction in
/// `0.0..=1.0`.
pub(crate) fn seek_fraction(x: f64, width: f64) -> f64 {
    if !x.is_finite() || !width.is_finite() || width <= 0.0 {
        return 0.0;
    }
    (x / width).clamp(0.0, 1.0)
}

/// The playback speeds offered for voice notes, in cycling order.
pub(crate) const VOICE_RATES: [f64; 3] = [1.0, 1.5, 2.0];

/// The speed after `rate` in [`VOICE_RATES`], wrapping around. An unknown rate
/// restarts at the first one.
pub(crate) fn next_rate(rate: f64) -> f64 {
    let position = VOICE_RATES
        .iter()
        .position(|candidate| (candidate - rate).abs() < 0.01);
    match position {
        Some(position) => VOICE_RATES[(position + 1) % VOICE_RATES.len()],
        None => VOICE_RATES[0],
    }
}

/// The label of a speed button: `1×`, `1.5×`, `2×`.
pub(crate) fn format_rate(rate: f64) -> String {
    if (rate - rate.round()).abs() < 0.01 {
        format!("{}×", rate.round() as i64)
    } else {
        format!("{rate:.1}×")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist(kind: PlaylistKind, ids: &[i64]) -> Playlist {
        let mut playlist = Playlist::new(kind);
        playlist.merge(ids.iter().copied());
        playlist
    }

    #[test]
    fn merge_sorts_and_deduplicates() {
        let mut list = Playlist::new(PlaylistKind::Voice);
        assert_eq!(list.merge([30, 10, 20, 10]), 3);
        assert_eq!(list.merge([20, 40]), 1);
        assert_eq!(list.len(), 4);
        assert_eq!(list.next(30), Some(40));
    }

    #[test]
    fn voice_notes_advance_to_newer_messages() {
        let list = playlist(PlaylistKind::Voice, &[10, 20, 30]);
        assert_eq!(list.next(10), Some(20));
        assert_eq!(list.next(20), Some(30));
        assert_eq!(list.next(30), None);
        assert_eq!(list.previous(30), Some(20));
        assert_eq!(list.previous(10), None);
    }

    #[test]
    fn music_advances_to_older_messages() {
        let list = playlist(PlaylistKind::Music, &[10, 20, 30]);
        assert_eq!(list.next(30), Some(20));
        assert_eq!(list.next(20), Some(10));
        assert_eq!(list.next(10), None);
        assert_eq!(list.previous(10), Some(20));
        assert_eq!(list.previous(30), None);
    }

    #[test]
    fn navigation_from_a_missing_item_uses_its_neighbours() {
        let list = playlist(PlaylistKind::Voice, &[10, 30]);
        // 20 was deleted while playing.
        assert_eq!(list.next(20), Some(30));
        assert_eq!(list.previous(20), Some(10));
        assert_eq!(list.next(40), None);
        assert_eq!(list.previous(5), None);
    }

    #[test]
    fn empty_and_single_playlists_have_no_neighbours() {
        let empty = Playlist::new(PlaylistKind::Music);
        assert_eq!(empty.next(1), None);
        assert_eq!(empty.previous(1), None);

        let single = playlist(PlaylistKind::Music, &[7]);
        assert_eq!(single.next(7), None);
        assert_eq!(single.previous(7), None);
    }

    #[test]
    fn clock_formatting() {
        assert_eq!(format_clock(0.0), "0:00");
        assert_eq!(format_clock(9.9), "0:09");
        assert_eq!(format_clock(75.0), "1:15");
        assert_eq!(format_clock(3599.0), "59:59");
        assert_eq!(format_clock(3600.0), "1:00:00");
        assert_eq!(format_clock(3725.0), "1:02:05");
        assert_eq!(format_clock(-4.0), "0:00");
        assert_eq!(format_clock(f64::NAN), "0:00");
        assert_eq!(format_progress(12.0, 225.0), "0:12 / 3:45");
    }

    #[test]
    fn fractions_are_clamped() {
        assert_eq!(progress_fraction(5.0, 10.0), 0.5);
        assert_eq!(progress_fraction(15.0, 10.0), 1.0);
        assert_eq!(progress_fraction(-1.0, 10.0), 0.0);
        assert_eq!(progress_fraction(1.0, 0.0), 0.0);
        assert_eq!(seek_fraction(50.0, 200.0), 0.25);
        assert_eq!(seek_fraction(-3.0, 200.0), 0.0);
        assert_eq!(seek_fraction(500.0, 200.0), 1.0);
        assert_eq!(seek_fraction(10.0, 0.0), 0.0);
    }

    #[test]
    fn rates_cycle() {
        assert_eq!(next_rate(1.0), 1.5);
        assert_eq!(next_rate(1.5), 2.0);
        assert_eq!(next_rate(2.0), 1.0);
        assert_eq!(next_rate(0.7), 1.0);
        assert_eq!(format_rate(1.0), "1×");
        assert_eq!(format_rate(1.5), "1.5×");
        assert_eq!(format_rate(2.0), "2×");
    }
}

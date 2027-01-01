//! The geometry of the windowed history list (`history_list.rs`), without
//! any widget: which rows of the model are realised, how tall each one was
//! measured, and where they are in content coordinates.
//!
//! Content coordinates are stable. One realised row is the anchor, and every
//! change (a row realised or dropped at either end, a row re-measured, a
//! change of the model) keeps the top of the anchor row where it was. What
//! grows or shrinks above it moves the lower bound of the scrollable range
//! (it goes negative), never the scroll value, which a dragging finger or a
//! running fling owns. Only realised rows have a place: there is no
//! estimated height anywhere in here, and the range that can be scrolled is
//! exactly the realised rows.
//!
//! This is the scheme of the owner's WindowedList prototype; what differs is
//! that the window is tracked by model position (a splice is mapped by
//! arithmetic, so an object that occurs twice in the model is two rows by
//! construction) and that rows are realised one at a time, nearest to the
//! viewport first (`next_need`), instead of a page at once.

use std::ops::Range;

/// What the viewport is tied to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Anchor {
    /// Index of the anchor row in the window.
    pub(super) index: usize,
    /// From the top of that row to the top of the viewport.
    pub(super) offset: f64,
    /// The viewport rests on the bottom of the realised rows and follows it:
    /// set when a scroll ended there, dropped when a row is realised below.
    pub(super) stick_bottom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Above,
    Below,
}

/// The next row to realise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Need {
    pub(super) side: Side,
    /// Its position in the model.
    pub(super) position: u32,
    /// The viewport itself is not covered: this row cannot wait for a later
    /// frame, whatever the time budget says.
    pub(super) urgent: bool,
}

/// What a change of the model did to the window. Indices are window indices
/// and apply in this order: remove `dropped`, remove `cut`, then realise
/// `fill`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Splice {
    /// Rows whose items left the model.
    pub(super) dropped: Range<usize>,
    /// Rows given up because too many items were inserted between them and
    /// the anchor to realise at once; indices after `dropped` was removed.
    pub(super) cut: Range<usize>,
    /// `(window index, model position, count)`: new items between realised
    /// rows. The caller realises them and reports their heights with
    /// [`Window::insert`] before anything else.
    pub(super) fill: Option<(usize, u32, u32)>,
}

#[derive(Debug, Default)]
pub(super) struct Window {
    n_items: u32,
    /// Model position of the first realised row.
    start: u32,
    heights: Vec<i32>,
    /// Sum of `heights`.
    total: i64,
    /// Content coordinate of the top of the first realised row.
    top: f64,
    page: f64,
    anchor: Option<Anchor>,
    /// Counts the changes to where rows are: see [`Window::serial`].
    serial: u64,
}

impl Window {
    pub(super) fn n_items(&self) -> u32 {
        self.n_items
    }

    pub(super) fn set_n_items(&mut self, n_items: u32) {
        debug_assert!(self.heights.is_empty());
        self.n_items = n_items;
    }

    pub(super) fn start(&self) -> u32 {
        self.start
    }

    pub(super) fn end(&self) -> u32 {
        self.start + self.heights.len() as u32
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.heights.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.heights.is_empty()
    }

    pub(super) fn height(&self, index: usize) -> i32 {
        self.heights[index]
    }

    /// Changes whenever a row's top or height in content coordinates may
    /// have changed: rows came or went, one got another height, or the
    /// coordinates were shifted.
    pub(super) fn serial(&self) -> u64 {
        self.serial
    }

    pub(super) fn lower(&self) -> f64 {
        self.top
    }

    pub(super) fn upper(&self) -> f64 {
        self.top + self.total as f64
    }

    pub(super) fn page(&self) -> f64 {
        self.page
    }

    pub(super) fn anchor(&self) -> Option<Anchor> {
        self.anchor
    }

    /// Items of the model above the first realised row.
    pub(super) fn unrealised_above(&self) -> u32 {
        if self.is_empty() { 0 } else { self.start }
    }

    /// Items of the model below the last realised row.
    pub(super) fn unrealised_below(&self) -> u32 {
        if self.is_empty() {
            0
        } else {
            self.n_items.saturating_sub(self.end())
        }
    }

    /// The mean height of a realised row (for the estimates the history's
    /// paging decisions use; never for geometry).
    pub(super) fn mean_height(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            self.total as f64 / self.heights.len() as f64
        }
    }

    /// Content coordinate of the top of row `index`.
    pub(super) fn row_top(&self, index: usize) -> f64 {
        self.top + self.heights[..index].iter().map(|h| i64::from(*h)).sum::<i64>() as f64
    }

    /// The window index of a model position, if that item is realised.
    pub(super) fn index_of(&self, position: u32) -> Option<usize> {
        (position >= self.start && position < self.end()).then(|| (position - self.start) as usize)
    }

    /// Where the viewport is: what the scroll value must be.
    pub(super) fn value(&self) -> f64 {
        self.clamp(self.wanted_value())
    }

    /// Where the anchor puts the viewport, whether or not the realised rows
    /// reach that far yet. Rows are realised for this position
    /// ([`Self::next_need`]): once they cover it, `value` is this.
    pub(super) fn wanted_value(&self) -> f64 {
        let Some(anchor) = self.anchor.filter(|_| !self.is_empty()) else {
            return self.top;
        };
        if anchor.stick_bottom {
            self.upper() - self.page
        } else {
            self.row_top(anchor.index) + anchor.offset
        }
    }

    fn clamp(&self, value: f64) -> f64 {
        let max = (self.upper() - self.page).max(self.lower());
        value.clamp(self.lower(), max)
    }

    /// The viewport became `page` high. A view resting on the bottom stays
    /// there (the keyboard came up), any other keeps its top row.
    pub(super) fn set_page(&mut self, page: f64) {
        self.page = page;
    }

    /// The view was scrolled to `value` (by a finger, a fling, the
    /// scrollbar, or code that means to move it): anchor on what is at the
    /// top of the viewport now, or on the last row when the view rests on
    /// the bottom of what is realised.
    pub(super) fn remember(&mut self, value: f64) {
        if self.is_empty() {
            self.anchor = None;
            return;
        }
        let last = self.heights.len() - 1;
        // Rows that do not fill the viewport are all on screen, wherever
        // the value is: such a view stays on the end it was put on.
        let short = self.upper() - self.lower() <= self.page;
        let was_stuck = self.anchor.is_some_and(|anchor| anchor.stick_bottom);
        if (short && was_stuck) || (!short && value + self.page >= self.upper() - 0.5) {
            self.anchor = Some(Anchor {
                index: last,
                offset: value - self.row_top(last),
                stick_bottom: true,
            });
            return;
        }
        let mut top = self.top;
        for (index, height) in self.heights.iter().enumerate() {
            let bottom = top + f64::from(*height);
            if bottom > value || index == last {
                self.anchor = Some(Anchor {
                    index,
                    offset: value - top,
                    stick_bottom: false,
                });
                return;
            }
            top = bottom;
        }
    }

    /// Ties the viewport to row `index`: its top `offset` below the top of
    /// that row (negative: above it).
    pub(super) fn anchor_at(&mut self, index: usize, offset: f64) {
        self.anchor = Some(Anchor {
            index,
            offset,
            stick_bottom: false,
        });
    }

    /// Starts a window with one row: `position` of the model, measured
    /// `height`. `at_bottom` puts its bottom on the bottom of the viewport
    /// (and keeps the view on the bottom of what gets realised below it
    /// until something scrolls), otherwise its top is at the top.
    pub(super) fn seed(&mut self, position: u32, height: i32, at_bottom: bool) {
        self.serial += 1;
        self.start = position;
        self.heights.clear();
        self.heights.push(height);
        self.total = i64::from(height);
        self.top = 0.0;
        self.anchor = Some(Anchor {
            index: 0,
            offset: if at_bottom { f64::from(height) - self.page } else { 0.0 },
            stick_bottom: at_bottom,
        });
    }

    /// Moves the origin of the content coordinates: every row, and so the
    /// value, the lower and the upper bound, is `delta` farther down. Nothing
    /// moves on screen.
    pub(super) fn shift(&mut self, delta: f64) {
        self.serial += 1;
        self.top += delta;
    }

    /// Forgets every row.
    pub(super) fn clear(&mut self) {
        self.serial += 1;
        self.heights.clear();
        self.total = 0;
        self.top = 0.0;
        self.anchor = None;
    }

    /// The row above the first one was realised.
    pub(super) fn push_front(&mut self, height: i32) {
        self.serial += 1;
        debug_assert!(self.start > 0);
        self.start -= 1;
        self.heights.insert(0, height);
        self.total += i64::from(height);
        self.top -= f64::from(height);
        match self.anchor.as_mut() {
            Some(anchor) => anchor.index += 1,
            None => self.anchor_on(0),
        }
    }

    /// The row below the last one was realised.
    pub(super) fn push_back(&mut self, height: i32) {
        self.serial += 1;
        debug_assert!(self.end() < self.n_items);
        // The view keeps showing what it shows; whether it follows the new
        // bottom is for the history to decide.
        self.unstick();
        self.heights.push(height);
        self.total += i64::from(height);
        if self.anchor.is_none() {
            self.anchor_on(0);
        }
    }

    fn anchor_on(&mut self, index: usize) {
        self.anchor = Some(Anchor {
            index,
            offset: 0.0,
            stick_bottom: false,
        });
    }

    /// Turns "resting on the bottom" into the plain offset it stands for.
    fn unstick(&mut self) {
        let value = self.value();
        if let Some(anchor) = self.anchor.as_mut()
            && anchor.stick_bottom
        {
            anchor.stick_bottom = false;
            let top = self.top
                + self.heights[..anchor.index]
                    .iter()
                    .map(|h| i64::from(*h))
                    .sum::<i64>() as f64;
            anchor.offset = value - top;
        }
    }

    /// Drops the first row.
    pub(super) fn pop_front(&mut self) {
        self.serial += 1;
        self.remove(0..1);
        self.start += 1;
    }

    /// Drops the last row.
    pub(super) fn pop_back(&mut self) {
        self.serial += 1;
        let len = self.heights.len();
        self.remove(len - 1..len);
    }

    /// Row `index` was measured again.
    pub(super) fn set_height(&mut self, index: usize, height: i32) {
        self.serial += 1;
        let old = std::mem::replace(&mut self.heights[index], height);
        let delta = i64::from(height) - i64::from(old);
        if delta == 0 {
            return;
        }
        self.total += delta;
        let Some(anchor) = self.anchor.as_mut() else {
            return;
        };
        if index < anchor.index {
            // The anchor stays, what is above it moves.
            self.top -= delta as f64;
        } else if index == anchor.index
            && !anchor.stick_bottom
            && anchor.offset >= 0.0
            && anchor.offset < f64::from(old)
        {
            // The top of the viewport is inside this row. Where in the row
            // the height changed is not known, so one end of it has to stay:
            // the bottom when little of the row is on screen (it ended in
            // the upper half of the viewport), because then the reader looks
            // at the rows below it, and those must not move. That is every
            // row that comes in over the top edge while scrolling towards
            // older messages and gets its final height just then (a cover
            // that loaded, a preview that arrived). Else the top stays: the
            // row itself is what is being read.
            let last = f64::from((height - 1).max(0));
            if anchor.offset > 0.0 && f64::from(old) - anchor.offset < self.page / 2.0 {
                // The row's top moves, in content coordinates too: the
                // scroll value is not this code's to change.
                let offset = (anchor.offset + delta as f64).clamp(0.0, last);
                self.top -= offset - anchor.offset;
                anchor.offset = offset;
            } else {
                anchor.offset = anchor.offset.min(last);
            }
        }
    }

    /// `heights.len()` rows were realised between the rows `index - 1` and
    /// `index` (see [`Splice::fill`]).
    pub(super) fn insert(&mut self, index: usize, heights: &[i32]) {
        self.serial += 1;
        let sum: i64 = heights.iter().map(|h| i64::from(*h)).sum();
        self.heights.splice(index..index, heights.iter().copied());
        self.total += sum;
        match self.anchor.as_mut() {
            Some(anchor) if anchor.index >= index => {
                anchor.index += heights.len();
                self.top -= sum as f64;
            }
            Some(_) => {}
            None => self.anchor_on(0),
        }
    }

    /// Removes the rows `range` and keeps the view where it is: the anchor
    /// row keeps its top, and when the anchor row itself goes, the nearest
    /// row that stays (below first, else above) takes over with the offset
    /// that shows the same content.
    fn remove(&mut self, range: Range<usize>) {
        self.serial += 1;
        if range.is_empty() {
            return;
        }
        let sum: i64 = self.heights[range.clone()].iter().map(|h| i64::from(*h)).sum();
        let count = range.len();
        if let Some(anchor) = self.anchor {
            if anchor.index >= range.end {
                self.top += sum as f64;
                self.anchor.as_mut().unwrap().index -= count;
            } else if anchor.index >= range.start {
                let value = self.value();
                if range.end < self.heights.len() {
                    // The row below takes over; it keeps its top.
                    let top = self.row_top(range.end);
                    self.top += sum as f64;
                    self.anchor = Some(Anchor {
                        index: range.start,
                        offset: value - top,
                        // It is the last row only if the anchor was.
                        stick_bottom: false,
                    });
                } else if range.start > 0 {
                    let index = range.start - 1;
                    self.anchor = Some(Anchor {
                        index,
                        offset: value - self.row_top(index),
                        stick_bottom: anchor.stick_bottom,
                    });
                } else {
                    self.anchor = None;
                }
            }
        }
        self.heights.drain(range);
        self.total -= sum;
        if self.heights.is_empty() {
            self.top = 0.0;
            self.anchor = None;
        }
    }

    /// The model changed: `removed` items at `position` were replaced by
    /// `added`. At most `inline_max` new items between realised rows are
    /// realised on the spot; for more, the rows on the far side of them
    /// from the anchor are given up and come back through `next_need`.
    pub(super) fn splice(
        &mut self,
        position: u32,
        removed: u32,
        added: u32,
        inline_max: u32,
    ) -> Splice {
        self.serial += 1;
        self.n_items = self.n_items - removed + added;
        let mut result = Splice::default();
        if self.is_empty() {
            return result;
        }
        let (start, end) = (self.start, self.end());
        if position >= end {
            return result;
        }
        if position + removed <= start {
            self.start = start - removed + added;
            return result;
        }

        let first = (position.max(start) - start) as usize;
        let last = ((position + removed).min(end) - start) as usize;
        let head = first;
        let tail = self.heights.len() - last;
        result.dropped = first..last;
        self.remove(first..last);
        if head == 0 {
            // What is left starts after the new items.
            self.start = position + added;
        }
        if head > 0 && tail > 0 && added > 0 {
            if added <= inline_max {
                result.fill = Some((first, position, added));
            } else {
                let anchor_in_head = self.anchor.is_some_and(|anchor| anchor.index < first);
                if anchor_in_head {
                    result.cut = first..self.heights.len();
                    self.remove(first..self.heights.len());
                } else {
                    result.cut = 0..first;
                    self.remove(0..first);
                    self.start = position + added;
                }
            }
        }
        result
    }

    /// The row to realise next so that at least `ahead` of realised rows is
    /// on both sides of the viewport at `value`: the side that has less,
    /// i.e. nearest to the viewport first. `None` when both sides have
    /// enough or the model ends there.
    pub(super) fn next_need(&self, value: f64, ahead: f64) -> Option<Need> {
        if self.is_empty() {
            return None;
        }
        let above = value - self.lower();
        let below = self.upper() - (value + self.page);
        let short = self.upper() - self.lower() < self.page;
        let need_above = self.start > 0 && (above < ahead || short);
        let need_below = self.end() < self.n_items && (below < ahead || short);
        let side = match (need_above, need_below) {
            (false, false) => return None,
            (true, false) => Side::Above,
            (false, true) => Side::Below,
            (true, true) => {
                if above < below {
                    Side::Above
                } else {
                    Side::Below
                }
            }
        };
        Some(match side {
            Side::Above => Need {
                side,
                position: self.start - 1,
                urgent: short || above < 0.0,
            },
            Side::Below => Need {
                side,
                position: self.end(),
                urgent: short || below < 0.0,
            },
        })
    }

    /// The end row to drop: one that is wholly more than `keep` away from
    /// the viewport at `value`, the farther end first. Never the anchor.
    pub(super) fn next_trim(&self, value: f64, keep: f64) -> Option<Side> {
        let len = self.heights.len();
        if len < 2 {
            return None;
        }
        let anchor = self.anchor.map(|anchor| anchor.index);
        let first_bottom = self.top + f64::from(self.heights[0]);
        let last_top = self.upper() - f64::from(self.heights[len - 1]);
        let above = (value - first_bottom - keep).max(0.0);
        let below = (last_top - (value + self.page) - keep).max(0.0);
        let can_above = above > 0.0 && anchor != Some(0);
        let can_below = below > 0.0 && anchor != Some(len - 1);
        match (can_above, can_below) {
            (false, false) => None,
            (true, false) => Some(Side::Above),
            (false, true) => Some(Side::Below),
            (true, true) => Some(if above >= below { Side::Above } else { Side::Below }),
        }
    }

    /// Where to put the viewport so that row `index` is on screen with the
    /// least movement from `value`: `None` when it already is.
    pub(super) fn reveal(&self, index: usize, value: f64) -> Option<f64> {
        let top = self.row_top(index);
        let bottom = top + f64::from(self.heights[index]);
        let target = if top < value || bottom - top >= self.page {
            top
        } else if bottom > value + self.page {
            bottom - self.page
        } else {
            return None;
        };
        let target = self.clamp(target);
        (target != value).then_some(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model of row heights and the window over it, with the rows the
    /// widget would hold (their ids), kept in step the way the widget does.
    struct Sim {
        /// `(id, height)` per item.
        model: Vec<(u32, i32)>,
        window: Window,
        rows: Vec<u32>,
        value: f64,
    }

    impl Sim {
        fn new(n: u32, height: i32, page: f64) -> Self {
            let mut window = Window::default();
            window.set_n_items(n);
            window.set_page(page);
            Self {
                model: (0..n).map(|id| (id, height)).collect(),
                window,
                rows: Vec::new(),
                value: 0.0,
            }
        }

        fn seed(&mut self, position: u32, at_bottom: bool) {
            let (id, height) = self.model[position as usize];
            self.window.seed(position, height, at_bottom);
            self.rows = vec![id];
            self.sync();
        }

        /// What `size_allocate` does: take the value the window wants.
        fn sync(&mut self) {
            self.value = self.window.value();
            self.window.remember(self.value);
        }

        fn set_height(&mut self, id: u32, height: i32) {
            let index = self.rows.iter().position(|row| *row == id).unwrap();
            self.model[self.window.start() as usize + index].1 = height;
            self.window.set_height(index, height);
        }

        fn scroll_to(&mut self, value: f64) {
            let max = (self.window.upper() - self.window.page()).max(self.window.lower());
            self.value = value.clamp(self.window.lower(), max);
            self.window.remember(self.value);
        }

        fn realise(&mut self, need: Need) {
            let (id, height) = self.model[need.position as usize];
            match need.side {
                Side::Above => {
                    self.window.push_front(height);
                    self.rows.insert(0, id);
                }
                Side::Below => {
                    self.window.push_back(height);
                    self.rows.push(id);
                }
            }
        }

        /// Realises rows until nothing is needed; returns the order.
        fn fill(&mut self, ahead: f64) -> Vec<Need> {
            let mut order = Vec::new();
            while let Some(need) = self.window.next_need(self.window.wanted_value(), ahead) {
                self.realise(need);
                order.push(need);
            }
            self.sync();
            order
        }

        fn splice(&mut self, position: u32, removed: u32, added: &[(u32, i32)], inline_max: u32) {
            let at = position as usize;
            self.model
                .splice(at..at + removed as usize, added.iter().copied());
            let splice = self
                .window
                .splice(position, removed, added.len() as u32, inline_max);
            self.rows.drain(splice.dropped.clone());
            self.rows.drain(splice.cut.clone());
            if let Some((index, position, count)) = splice.fill {
                let items = &self.model[position as usize..(position + count) as usize];
                let heights: Vec<i32> = items.iter().map(|(_, h)| *h).collect();
                self.window.insert(index, &heights);
                let ids: Vec<u32> = items.iter().map(|(id, _)| *id).collect();
                self.rows.splice(index..index, ids);
            }
            self.check();
        }

        /// The rows are exactly the model's items of the window's range.
        fn check(&self) {
            assert_eq!(self.window.n_items() as usize, self.model.len());
            assert_eq!(self.window.len(), self.rows.len());
            if self.rows.is_empty() {
                return;
            }
            let range = self.window.start() as usize..self.window.end() as usize;
            let ids: Vec<u32> = self.model[range.clone()].iter().map(|(id, _)| *id).collect();
            assert_eq!(ids, self.rows);
            for (index, (_, height)) in self.model[range].iter().enumerate() {
                assert_eq!(self.window.height(index), *height);
            }
        }

        /// The y on screen of the row that shows item `id`.
        fn screen_y(&self, id: u32) -> f64 {
            let index = self.rows.iter().position(|row| *row == id).unwrap();
            self.window.row_top(index) - self.window.value()
        }
    }

    /// 1000 items of 50 px, an 800 px viewport, opened at item 500 with
    /// 1000 px realised on both sides.
    fn middle() -> Sim {
        let mut sim = Sim::new(1000, 50, 800.0);
        sim.seed(500, false);
        sim.fill(1000.0);
        sim.check();
        sim
    }

    #[test]
    fn a_fresh_window_opens_on_the_bottom_and_fills_upwards() {
        let mut sim = Sim::new(100, 50, 800.0);
        sim.seed(99, true);
        // One row cannot cover the viewport: the rest is urgent.
        let need = sim.window.next_need(sim.window.wanted_value(), 1000.0).unwrap();
        assert_eq!((need.side, need.position, need.urgent), (Side::Above, 98, true));
        let order = sim.fill(1000.0);
        assert!(order.iter().all(|need| need.side == Side::Above));
        // 16 rows cover the viewport, 20 more make the 1000 px above it.
        assert_eq!(order.iter().filter(|need| need.urgent).count(), 15);
        assert_eq!(sim.window.len(), 36);
        assert_eq!(sim.window.upper() - sim.window.page(), sim.value);
        assert_eq!(sim.screen_y(99), 750.0);
        assert!(sim.window.anchor().unwrap().stick_bottom);
    }

    #[test]
    fn rows_are_realised_nearest_to_the_viewport_first() {
        let mut sim = Sim::new(1000, 50, 800.0);
        sim.seed(500, false);
        let order = sim.fill(1000.0);
        // First down to cover the viewport (urgent), then alternating.
        let urgent: Vec<_> = order.iter().take_while(|need| need.urgent).collect();
        assert_eq!(urgent.len(), 15);
        assert!(urgent.iter().all(|need| need.side == Side::Below));
        let rest = &order[15..];
        assert!(rest.iter().all(|need| !need.urgent));
        // Nothing is realised on one side while the other has less.
        let mut above = 0.0;
        let mut below = 0.0;
        for need in rest {
            match need.side {
                Side::Above => {
                    assert!(above <= below);
                    above += 50.0;
                }
                Side::Below => {
                    assert!(below <= above);
                    below += 50.0;
                }
            }
        }
        assert_eq!((above, below), (1000.0, 1000.0));
        // The view did not move.
        assert_eq!(sim.screen_y(500), 0.0);
        assert_eq!(sim.window.lower(), -1000.0);
        assert_eq!(sim.window.upper(), 1800.0);
    }

    #[test]
    fn a_frame_budget_of_a_few_rows_never_leaves_a_gap_to_scroll_into() {
        let mut sim = middle();
        // A fling upwards at 120 px per frame while 2 rows fit a frame.
        for _ in 0..200 {
            sim.scroll_to(sim.value - 120.0);
            for _ in 0..2 {
                if let Some(need) = sim.window.next_need(sim.value, 1000.0) {
                    sim.realise(need);
                }
            }
            // Realising above moved the lower bound, not the value...
            assert_eq!(sim.window.value(), sim.value);
            // ...and the viewport is inside what is realised.
            assert!(sim.value >= sim.window.lower());
            assert!(sim.value + 800.0 <= sim.window.upper());
            sim.check();
        }
        // Slower than the fling: the view is held at the realised edge (the
        // two rows of the last frame are above it).
        assert_eq!(sim.value, sim.window.lower() + 100.0);
    }

    #[test]
    fn rows_landing_above_move_the_lower_bound_only() {
        let mut sim = middle();
        let (value, upper, lower) = (sim.value, sim.window.upper(), sim.window.lower());
        for _ in 0..30 {
            let need = Need {
                side: Side::Above,
                position: sim.window.start() - 1,
                urgent: false,
            };
            sim.realise(need);
        }
        assert_eq!(sim.window.value(), value);
        assert_eq!(sim.window.upper(), upper);
        assert_eq!(sim.window.lower(), lower - 1500.0);
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn an_insert_before_the_window_shifts_positions_only() {
        let mut sim = middle();
        let (lower, upper, start) = (sim.window.lower(), sim.window.upper(), sim.window.start());
        sim.splice(10, 0, &[(5000, 70), (5001, 70)], 8);
        assert_eq!(sim.window.start(), start + 2);
        assert_eq!((sim.window.lower(), sim.window.upper()), (lower, upper));
        assert_eq!(sim.screen_y(500), 0.0);
        // Right at the first realised row: still before it.
        sim.splice(sim.window.start(), 0, &[(5002, 70)], 8);
        assert_eq!(sim.window.start(), start + 3);
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn an_insert_after_the_window_changes_nothing() {
        let mut sim = middle();
        let (lower, upper, start) = (sim.window.lower(), sim.window.upper(), sim.window.start());
        sim.splice(sim.window.end(), 0, &[(5000, 70)], 8);
        sim.splice(900, 3, &[], 8);
        assert_eq!(sim.window.start(), start);
        assert_eq!((sim.window.lower(), sim.window.upper()), (lower, upper));
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn an_insert_inside_the_window_above_the_viewport_grows_upwards() {
        let mut sim = middle();
        sim.scroll_to(sim.value + 20.0);
        let (lower, upper) = (sim.window.lower(), sim.window.upper());
        sim.splice(495, 0, &[(5000, 70), (5001, 30)], 8);
        assert_eq!(sim.window.lower(), lower - 100.0);
        assert_eq!(sim.window.upper(), upper);
        assert_eq!(sim.window.value(), sim.value);
        assert_eq!(sim.screen_y(500), -20.0);
        assert_eq!(sim.screen_y(5001), -300.0);
        assert_eq!(sim.screen_y(5000), -370.0);
    }

    #[test]
    fn an_insert_inside_the_window_below_the_anchor_grows_downwards() {
        let mut sim = middle();
        let (lower, upper) = (sim.window.lower(), sim.window.upper());
        sim.splice(505, 0, &[(5000, 70)], 8);
        assert_eq!(sim.window.lower(), lower);
        assert_eq!(sim.window.upper(), upper + 70.0);
        assert_eq!(sim.screen_y(500), 0.0);
        assert_eq!(sim.screen_y(504), 200.0);
        assert_eq!(sim.screen_y(505), 320.0);
    }

    #[test]
    fn removing_the_anchor_row_leaves_the_row_below_where_it_was() {
        let mut sim = middle();
        sim.scroll_to(sim.value + 20.0);
        assert_eq!(sim.window.anchor().unwrap().index, sim.rows.iter().position(|id| *id == 500).unwrap());
        let below = sim.screen_y(501);
        sim.splice(500, 1, &[], 8);
        assert_eq!(sim.screen_y(501), below);
        assert_eq!(sim.window.value(), sim.value);
        // And again with the rows above it gone as well.
        sim.splice(490, 11, &[], 8);
        assert_eq!(sim.screen_y(502), below + 50.0);
        assert_eq!(sim.window.value(), sim.value);
    }

    #[test]
    fn removing_the_anchor_and_everything_below_keeps_the_row_above() {
        let mut sim = middle();
        sim.scroll_to(sim.value + 20.0);
        let above = sim.screen_y(499);
        let end = sim.window.end();
        sim.splice(500, end - 500, &[], 8);
        // The content got shorter than the viewport reaches: the value is
        // clamped, and that is the only movement.
        let moved = sim.value - sim.window.value();
        assert_eq!(sim.screen_y(499), above + moved);
        assert_eq!(sim.window.end(), 500);
    }

    #[test]
    fn removing_everything_empties_the_window() {
        let mut sim = middle();
        sim.splice(0, 1000, &[(1, 10), (2, 10)], 8);
        assert!(sim.window.is_empty());
        assert_eq!(sim.window.n_items(), 2);
        assert_eq!(sim.window.value(), 0.0);
    }

    #[test]
    fn an_object_twice_in_the_model_is_two_rows() {
        let mut sim = middle();
        // Item 502 again at 498 and at 505.
        sim.splice(498, 0, &[(502, 50)], 8);
        sim.splice(506, 0, &[(502, 50)], 8);
        assert_eq!(sim.rows.iter().filter(|id| **id == 502).count(), 3);
        // Removing the middle occurrence leaves the other two.
        sim.splice(503, 1, &[], 8);
        assert_eq!(sim.rows.iter().filter(|id| **id == 502).count(), 2);
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn a_mass_insert_inside_the_window_keeps_the_anchor_side() {
        let mut sim = middle();
        let page: Vec<(u32, i32)> = (0..3000).map(|i| (10_000 + i, 40)).collect();
        // Below the anchor: the rows after the insert are given up.
        sim.splice(505, 0, &page, 8);
        assert_eq!(sim.window.end(), 505);
        assert_eq!(sim.window.wanted_value(), sim.value);
        assert!(sim.window.len() <= 200);
        // They come back from the model, nearest first.
        let order = sim.fill(1000.0);
        assert!(order.iter().all(|need| need.side == Side::Below));
        assert_eq!(order[0].position, 505);
        assert!(order[0].urgent);
        assert_eq!(sim.screen_y(500), 0.0);

        // Above the anchor: the rows before the insert are given up.
        let mut sim = middle();
        sim.splice(495, 0, &page, 8);
        assert_eq!(sim.window.start(), 3495);
        assert_eq!(sim.screen_y(500), 0.0);
        assert_eq!(sim.window.lower(), sim.value - 250.0);
        sim.fill(1000.0);
        assert_eq!(sim.screen_y(500), 0.0);
        assert!(sim.window.len() <= 200);
    }

    #[test]
    fn replacing_a_range_that_straddles_the_window_start() {
        let mut sim = middle();
        let start = sim.window.start();
        // 30 items from 10 before the window are replaced by 5.
        let new: Vec<(u32, i32)> = (0..5).map(|i| (7000 + i, 20)).collect();
        sim.splice(start - 10, 30, &new, 8);
        assert_eq!(sim.window.start(), start - 10 + 5);
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn a_new_width_keeps_the_anchor_row_and_the_offset_into_it() {
        let mut sim = middle();
        sim.scroll_to(sim.value + 20.0);
        // Narrower: every row is 30 px taller.
        for index in 0..sim.window.len() {
            sim.window.set_height(index, 80);
        }
        // Little of the top row was on screen: the rows below it stay where
        // they were and it grows upwards.
        assert_eq!(sim.window.value(), sim.value);
        assert_eq!(sim.screen_y(500), -50.0);
        assert_eq!(sim.screen_y(499), -130.0);
        assert_eq!(sim.screen_y(501), 30.0);
        // The anchor row gets shorter than what was hidden of it: its top
        // comes to the top of the viewport.
        let anchor = sim.window.anchor().unwrap().index;
        sim.window.set_height(anchor, 10);
        assert_eq!(sim.screen_y(500), 0.0);
        assert_eq!(sim.screen_y(501), 10.0);
    }

    #[test]
    fn a_top_row_that_fills_the_screen_keeps_its_top_when_it_grows() {
        let mut sim = middle();
        let anchor = sim.window.anchor().unwrap().index;
        // A wall of text, read from 200 px into it.
        sim.window.set_height(anchor, 2000);
        sim.scroll_to(sim.value + 200.0);
        assert_eq!(sim.screen_y(500), -200.0);
        sim.window.set_height(anchor, 2300);
        assert_eq!(sim.window.value(), sim.value);
        assert_eq!(sim.screen_y(500), -200.0);
        assert_eq!(sim.screen_y(501), 2100.0);
    }

    #[test]
    fn a_row_that_grows_while_it_comes_in_over_the_top_edge_moves_nothing_below() {
        let mut sim = middle();
        // 30 px of row 499 are on screen.
        sim.scroll_to(sim.value - 30.0);
        assert_eq!(sim.screen_y(499), -20.0);
        let index = sim.rows.iter().position(|id| *id == 499).unwrap();
        // Its cover loads: 86 px more.
        sim.window.set_height(index, 136);
        assert_eq!(sim.window.value(), sim.value);
        assert_eq!(sim.screen_y(500), 30.0);
        assert_eq!(sim.screen_y(499), -106.0);
        // And less again.
        sim.window.set_height(index, 50);
        assert_eq!(sim.screen_y(500), 30.0);
        assert_eq!(sim.screen_y(499), -20.0);
    }

    #[test]
    fn a_new_origin_moves_nothing_on_screen() {
        let mut sim = middle();
        sim.scroll_to(sim.value + 20.0);
        let (value, lower, upper) = (sim.window.value(), sim.window.lower(), sim.window.upper());
        let y = sim.screen_y(503);
        sim.window.shift(-value);
        assert_eq!(sim.window.value(), 0.0);
        assert_eq!(sim.window.lower(), lower - value);
        assert_eq!(sim.window.upper(), upper - value);
        assert_eq!(sim.screen_y(503), y);
    }

    #[test]
    fn a_row_that_grows_above_the_viewport_moves_nothing_on_screen() {
        let mut sim = middle();
        let index = sim.rows.iter().position(|id| *id == 490).unwrap();
        let (lower, upper) = (sim.window.lower(), sim.window.upper());
        sim.window.set_height(index, 300);
        assert_eq!(sim.window.value(), sim.value);
        assert_eq!(sim.window.lower(), lower - 250.0);
        assert_eq!(sim.window.upper(), upper);
        assert_eq!(sim.screen_y(500), 0.0);
        // Below the top row: what is under it moves down, as it must.
        let index = sim.rows.iter().position(|id| *id == 503).unwrap();
        sim.window.set_height(index, 300);
        assert_eq!(sim.screen_y(503), 150.0);
        assert_eq!(sim.screen_y(504), 450.0);
        assert_eq!(sim.window.upper(), upper + 250.0);
    }

    #[test]
    fn a_view_on_the_bottom_stays_there() {
        let mut sim = Sim::new(100, 50, 800.0);
        sim.seed(99, true);
        sim.fill(1000.0);
        // A photo in the middle of the screen decodes: the newest message
        // stays on the bottom edge, the rows above move up.
        sim.set_height(95, 250);
        sim.sync();
        assert_eq!(sim.screen_y(99), 750.0);
        assert_eq!(sim.screen_y(95), 350.0);
        // The newest message grows (a reaction row): its bottom stays.
        sim.set_height(99, 90);
        sim.sync();
        assert_eq!(sim.screen_y(99), 710.0);
        // The keyboard comes up: 300 px less.
        sim.window.set_page(500.0);
        sim.sync();
        assert_eq!(sim.screen_y(99), 410.0);
        sim.window.set_page(800.0);
        sim.sync();
        assert_eq!(sim.screen_y(99), 710.0);
        // The newest message is deleted: the one before is on the bottom.
        sim.splice(99, 1, &[], 8);
        sim.sync();
        assert_eq!(sim.screen_y(98), 750.0);
    }

    #[test]
    fn a_new_message_lands_below_the_fold_and_the_view_stays() {
        let mut sim = Sim::new(100, 50, 800.0);
        sim.seed(99, true);
        sim.fill(1000.0);
        let value = sim.value;
        sim.splice(100, 0, &[(100, 60)], 8);
        // Not realised yet: nothing changed.
        assert_eq!(sim.window.value(), value);
        let need = sim.window.next_need(value, 1000.0).unwrap();
        assert_eq!((need.side, need.position), (Side::Below, 100));
        sim.realise(need);
        // The history decides whether to follow (it does when sticky).
        assert_eq!(sim.window.value(), value);
        assert_eq!(sim.window.upper() - 800.0, value + 60.0);
    }

    #[test]
    fn a_view_scrolled_up_keeps_its_top_row_when_the_viewport_shrinks() {
        let mut sim = middle();
        sim.window.set_page(500.0);
        sim.sync();
        assert_eq!(sim.screen_y(500), 0.0);
    }

    #[test]
    fn far_rows_are_trimmed_from_the_farther_end_and_never_the_anchor() {
        let mut sim = middle();
        // Nothing is farther than 1500 px.
        assert_eq!(sim.window.next_trim(sim.value, 1500.0), None);
        // Scroll down 700 px: the top end is now 1700 px away.
        sim.scroll_to(sim.value + 700.0);
        let (upper, value) = (sim.window.upper(), sim.value);
        let mut trimmed = 0;
        while let Some(side) = sim.window.next_trim(sim.value, 1500.0) {
            assert_eq!(side, Side::Above);
            sim.window.pop_front();
            sim.rows.remove(0);
            trimmed += 1;
        }
        // The fourth row reaches into the 1500 px that are kept.
        assert_eq!(trimmed, 3);
        sim.check();
        assert_eq!(sim.window.value(), value);
        assert_eq!(sim.window.upper(), upper);
        assert_eq!(sim.window.lower(), value - 1550.0);

        // A window of one screen: the anchor row is not trimmed even when
        // it is the last row left on its side.
        let mut sim = Sim::new(10, 50, 100.0);
        sim.seed(9, true);
        sim.fill(0.0);
        assert_eq!(sim.window.len(), 2);
        assert_eq!(sim.window.next_trim(sim.value, -1000.0), Some(Side::Above));
        sim.window.pop_front();
        assert_eq!(sim.window.next_trim(sim.value, -1000.0), None);
    }

    #[test]
    fn trimming_the_far_end_while_scrolling_keeps_the_window_bounded() {
        let mut sim = middle();
        let mut most = 0;
        for _ in 0..400 {
            sim.scroll_to(sim.value + 90.0);
            for _ in 0..3 {
                if let Some(need) = sim.window.next_need(sim.value, 1000.0) {
                    sim.realise(need);
                }
            }
            for _ in 0..6 {
                match sim.window.next_trim(sim.value, 1500.0) {
                    Some(Side::Above) => {
                        sim.window.pop_front();
                        sim.rows.remove(0);
                    }
                    Some(Side::Below) => {
                        sim.window.pop_back();
                        sim.rows.pop();
                    }
                    None => break,
                }
            }
            assert_eq!(sim.window.value(), sim.value);
            most = most.max(sim.window.len());
            sim.check();
        }
        // 1500 px kept above, the viewport, 1000 px ahead, in 50 px rows.
        assert!(most <= 68, "{most}");
        assert_eq!(sim.window.end(), 1000);
    }

    #[test]
    fn revealing_a_row_moves_the_least() {
        let sim = middle();
        let index = |id: u32| sim.rows.iter().position(|row| *row == id).unwrap();
        // On screen: nothing to do.
        assert_eq!(sim.window.reveal(index(505), sim.value), None);
        // Below the fold: its bottom on the bottom edge.
        assert_eq!(sim.window.reveal(index(517), sim.value), Some(sim.value + 100.0));
        // Above: its top on the top edge.
        assert_eq!(sim.window.reveal(index(497), sim.value), Some(sim.value - 150.0));
    }

    #[test]
    fn random_splices_keep_rows_and_model_in_step() {
        // A small deterministic generator; no dependency for a test.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = |bound: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % u64::from(bound.max(1))) as u32
        };
        let mut sim = middle();
        let mut id = 100_000;
        for step in 0..2000 {
            let n = sim.model.len() as u32;
            let position = next(n + 1);
            let removed = next(6).min(n - position);
            let added: Vec<(u32, i32)> = (0..next(12))
                .map(|_| {
                    id += 1;
                    (id, 20 + next(80) as i32)
                })
                .collect();
            let anchor = sim
                .window
                .anchor()
                .filter(|anchor| !anchor.stick_bottom)
                .map(|anchor| sim.rows[anchor.index]);
            let before = anchor.map(|id| sim.screen_y(id));
            sim.splice(position, removed, &added, 8);
            // An anchor row that is still there has not moved.
            if let (Some(anchor), Some(before)) = (anchor, before)
                && sim.rows.contains(&anchor)
                && sim.rows.iter().filter(|row| **row == anchor).count() == 1
            {
                let lower = sim.window.lower();
                let max = (sim.window.upper() - 800.0).max(lower);
                // (Unless the content became too short to keep it there.)
                let unclamped = sim.window.row_top(sim.rows.iter().position(|r| *r == anchor).unwrap()) - before;
                if unclamped >= lower && unclamped <= max {
                    assert_eq!(sim.screen_y(anchor), before, "step {step}");
                }
            }
            if sim.window.is_empty() && !sim.model.is_empty() {
                let position = next(sim.model.len() as u32);
                sim.seed(position, false);
            }
            sim.fill(600.0);
            sim.check();
            if step % 7 == 0 {
                sim.scroll_to(sim.value + f64::from(next(400)) - 200.0);
            }
        }
    }
}

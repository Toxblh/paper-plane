//! One row of the emoji page: a line of cells the row draws itself.
//!
//! The page holds Telegram's whole set (some 1900 emoji) and the list makes
//! rows as it scrolls, so a row is one widget, not a button and a picture per
//! emoji: it keeps what to draw, paints the cells in `snapshot` and finds the
//! cell under a tap from its position. A standard emoji is Telegram's picture
//! (decoded on a worker when first drawn, see `utils::telegram_emoji`), or the
//! font's glyph when there is none; a custom emoji of "recently used" is its
//! preview, loaded while the row is on screen.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;
use crate::utils::emoji_history;
use crate::utils::telegram_emoji;

/// The width a cell needs: the list has as many columns as fit
/// (Android `EmojiView`: `width / dp(45)`), and the cells share its width.
pub(super) const CELL_MIN_WIDTH: i32 = 45;
/// The row's padding in the list, both sides together
/// (`.emoji-picker-list > row`).
const LIST_PADDING: i32 = 10;

/// The columns of a list `width` px wide.
pub(super) fn columns_for_width(width: i32) -> i32 {
    (width / CELL_MIN_WIDTH).max(4)
}

/// Side of a standard emoji's picture in its cell (`Emoji.bigImgSize`).
/// Drawn smaller where that would enlarge the 72 px picture
/// (`telegram_emoji::crisp_side`).
pub(super) const PICTURE_SIZE: f32 = 34.0;
/// A custom emoji fills its cell but for 3 px on each side.
const CUSTOM_INSET: f32 = 3.0;
/// The pixels a custom emoji is made of: it is not drawn larger.
const CUSTOM_SOURCE_SIDE: f64 = 100.0;
/// The glyph of an emoji Telegram has no picture for.
const FALLBACK_FONT_PX: i32 = 26;

/// What a cell holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum EmojiItem {
    /// A standard emoji, without its selectors, as Telegram's tables have it.
    Standard(String),
    /// A custom emoji by its identifier.
    Custom(i64),
}

/// What a tap on a cell gives.
#[derive(Debug, Clone)]
pub(super) enum Picked {
    Standard(String),
    Custom(Box<tdlib::types::Sticker>),
}

struct CellState {
    item: EmojiItem,
    /// A standard emoji as it is shown: in the skin tone chosen for it.
    shown: String,
    picture: Option<telegram_emoji::Cell16>,
    /// The font's glyph, for an emoji without a picture.
    glyph: Option<pango::Layout>,
    sticker: Option<tdlib::types::Sticker>,
    texture: Option<gdk::Texture>,
}

type PickedCallback = Box<dyn Fn(Picked)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct EmojiPickerRow {
        pub(super) cells: RefCell<Vec<CellState>>,
        pub(super) columns: Cell<i32>,
        /// A row of "recently used": its emoji keep the tone they were used
        /// in and offer no other.
        pub(super) recent: Cell<bool>,
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) picked: RefCell<Option<PickedCallback>>,
        pub(super) hovered: Cell<Option<usize>>,
        /// Whether the row is on screen: its loads go on only then.
        pub(super) demand: Rc<Cell<bool>>,
        pub(super) tone_popover: RefCell<Option<gtk::Popover>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmojiPickerRow {
        const NAME: &'static str = "PaplEmojiPickerRow";
        type Type = super::EmojiPickerRow;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("emojirow");
        }
    }

    impl ObjectImpl for EmojiPickerRow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let click = gtk::GestureClick::new();
            click.connect_released(clone!(
                #[weak]
                obj,
                move |_, _, x, _| obj.pick_at(x)
            ));
            obj.add_controller(click);

            // The skin tones: a long press, or the secondary button.
            let long_press = gtk::GestureLongPress::new();
            long_press.connect_pressed(clone!(
                #[weak]
                obj,
                move |gesture, x, _| {
                    if obj.show_tones_at(x) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            ));
            obj.add_controller(long_press);
            let secondary = gtk::GestureClick::builder()
                .button(gdk::BUTTON_SECONDARY)
                .build();
            secondary.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, x, _| {
                    obj.show_tones_at(x);
                }
            ));
            obj.add_controller(secondary);

            let motion = gtk::EventControllerMotion::new();
            motion.connect_motion(clone!(
                #[weak]
                obj,
                move |_, x, _| obj.set_hovered(obj.cell_at(x))
            ));
            motion.connect_leave(clone!(
                #[weak]
                obj,
                move |_| obj.set_hovered(None)
            ));
            obj.add_controller(motion);
        }

        fn dispose(&self) {
            self.demand.set(false);
            if let Some(popover) = self.tone_popover.take() {
                popover.unparent();
            }
        }
    }

    impl WidgetImpl for EmojiPickerRow {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let columns = self.columns.get().max(1);
            if orientation == gtk::Orientation::Horizontal {
                // Narrower than its cells it only gets cut by the list: the
                // picker re-chunks its rows to the columns that fit.
                (CELL_MIN_WIDTH, CELL_MIN_WIDTH * columns, -1, -1)
            } else {
                // Square cells.
                let height = if for_size > 0 {
                    (for_size as f32 / columns as f32).round() as i32
                } else {
                    CELL_MIN_WIDTH
                };
                (height, height, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            if let Some(popover) = self.tone_popover.borrow().as_ref() {
                popover.present();
            }
            // The list got another width than its rows were chunked for (a
            // turned phone, a dragged pane): the picker does not always see
            // that itself, a row on screen does.
            if columns_for_width(width + LIST_PADDING) != self.columns.get()
                && let Some(picker) = utils::ancestor::<_, ui::ContentPicker>(&*self.obj())
            {
                picker.reflow_now();
            }
        }

        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            self.obj().load_custom_emoji();
        }

        fn unmap(&self) {
            // Loads in flight stop: a row out of sight does no work.
            self.demand.set(false);
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            let cell_width = width / self.columns.get().max(1) as f32;
            let color = obj.color();

            if let Some(index) = self.hovered.get() {
                let rect = graphene::Rect::new(
                    index as f32 * cell_width + 2.0,
                    2.0,
                    cell_width - 4.0,
                    height - 4.0,
                );
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, 8.0));
                snapshot.append_color(
                    &gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.08),
                    &rect,
                );
                snapshot.pop();
            }

            let scale = telegram_emoji::device_scale(&*obj);
            let mut cells = self.cells.borrow_mut();
            for (index, cell) in cells.iter_mut().enumerate() {
                let x = index as f32 * cell_width;
                match (&cell.item, cell.picture) {
                    (EmojiItem::Standard(_), Some(picture)) => {
                        let bounds = graphene::Rect::new(
                            x + (cell_width - PICTURE_SIZE) / 2.0,
                            (height - PICTURE_SIZE) / 2.0,
                            PICTURE_SIZE,
                            PICTURE_SIZE,
                        );
                        telegram_emoji::snapshot_sized(snapshot, picture, &bounds, &*obj, true);
                    }
                    (EmojiItem::Standard(_), None) => {
                        let layout = cell.glyph.get_or_insert_with(|| {
                            let layout = obj.create_pango_layout(Some(&cell.shown));
                            let attrs = pango::AttrList::new();
                            attrs.insert(pango::AttrSize::new_size_absolute(
                                FALLBACK_FONT_PX * pango::SCALE,
                            ));
                            layout.set_attributes(Some(&attrs));
                            layout
                        });
                        let (glyph_width, glyph_height) = layout.pixel_size();
                        snapshot.save();
                        snapshot.translate(&graphene::Point::new(
                            (x + (cell_width - glyph_width as f32) / 2.0).round(),
                            ((height - glyph_height as f32) / 2.0).round(),
                        ));
                        snapshot.append_layout(layout, &color);
                        snapshot.restore();
                    }
                    (EmojiItem::Custom(_), _) => {
                        // No larger than its pixels on this screen.
                        let side = (cell_width.min(height) - 2.0 * CUSTOM_INSET)
                            .min((CUSTOM_SOURCE_SIDE / scale) as f32);
                        let bounds = graphene::Rect::new(
                            x + (cell_width - side) / 2.0,
                            (height - side) / 2.0,
                            side,
                            side,
                        );
                        match &cell.texture {
                            Some(texture) => utils::render_node::append_texture_fitted(
                                snapshot,
                                texture,
                                gsk::ScalingFilter::Trilinear,
                                &bounds,
                            ),
                            None => {
                                // The dot Telegram's pictures wait behind.
                                let dot = bounds.inset_r(side * 0.1, side * 0.1);
                                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(
                                    dot,
                                    dot.width() / 2.0,
                                ));
                                snapshot.append_color(
                                    &gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.08),
                                    &dot,
                                );
                                snapshot.pop();
                            }
                        }
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct EmojiPickerRow(ObjectSubclass<imp::EmojiPickerRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EmojiPickerRow {
    pub(super) fn new(
        items: &[EmojiItem],
        recent: bool,
        columns: i32,
        session: Option<&model::ClientStateSession>,
        picked: impl Fn(Picked) + 'static,
    ) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.columns.set(columns.max(1));
        imp.recent.set(recent);
        imp.session.set(session);
        imp.picked.replace(Some(Box::new(picked)));
        let pictures = telegram_emoji::enabled();
        let cells = items
            .iter()
            .map(|item| {
                let shown = match item {
                    // "Recently used" keeps the tone an emoji was used in.
                    EmojiItem::Standard(emoji) if recent => emoji.clone(),
                    EmojiItem::Standard(emoji) => emoji_history::toned(emoji),
                    EmojiItem::Custom(_) => String::new(),
                };
                CellState {
                    picture: telegram_emoji::lookup(&shown).filter(|_| pictures),
                    item: item.clone(),
                    shown,
                    glyph: None,
                    sticker: None,
                    texture: None,
                }
            })
            .collect();
        imp.cells.replace(cells);
        // What a screen reader says for the row: its emoji.
        let label: String = imp
            .cells
            .borrow()
            .iter()
            .map(|cell| cell.shown.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        obj.update_property(&[gtk::accessible::Property::Label(&label)]);
        obj
    }

    /// The emoji of the row as they are shown, for the automation bridge
    /// and the tests.
    pub(crate) fn shown(&self) -> Vec<String> {
        self.imp()
            .cells
            .borrow()
            .iter()
            .map(|cell| match &cell.item {
                EmojiItem::Standard(_) => cell.shown.clone(),
                EmojiItem::Custom(id) => format!("animated_{id}"),
            })
            .collect()
    }

    /// Picks the cell at `index` as a tap on it does.
    pub(crate) fn pick(&self, index: usize) {
        let picked = {
            let cells = self.imp().cells.borrow();
            let Some(cell) = cells.get(index) else {
                return;
            };
            match &cell.item {
                EmojiItem::Standard(_) => Picked::Standard(cell.shown.clone()),
                // Not known yet: nothing to insert.
                EmojiItem::Custom(_) => match &cell.sticker {
                    Some(sticker) => Picked::Custom(Box::new(sticker.clone())),
                    None => return,
                },
            }
        };
        if let Some(callback) = self.imp().picked.borrow().as_ref() {
            callback(picked);
        }
    }

    fn cell_width(&self) -> f64 {
        f64::from(self.width()) / f64::from(self.imp().columns.get().max(1))
    }

    fn cell_at(&self, x: f64) -> Option<usize> {
        let cell_width = self.cell_width();
        if cell_width <= 0.0 || x < 0.0 {
            return None;
        }
        let index = (x / cell_width).floor() as usize;
        (index < self.imp().cells.borrow().len()).then_some(index)
    }

    fn pick_at(&self, x: f64) {
        if let Some(index) = self.cell_at(x) {
            self.pick(index);
        }
    }

    fn set_hovered(&self, index: Option<usize>) {
        if self.imp().hovered.replace(index) != index {
            self.queue_draw();
        }
    }

    /// Offers the skin tones of the emoji at `x`, when it takes one.
    fn show_tones_at(&self, x: f64) -> bool {
        match self.cell_at(x) {
            Some(index) => self.show_tones(index),
            None => false,
        }
    }

    /// Opens the skin tone choice of cell `index` (Android
    /// `EmojiColorPickerWindow`): the plain emoji and its five tones. The
    /// one picked is inserted and remembered for that emoji.
    pub(crate) fn show_tones(&self, index: usize) -> bool {
        let imp = self.imp();
        if imp.recent.get() {
            return false;
        }
        let base = {
            let cells = imp.cells.borrow();
            match cells.get(index).map(|cell| &cell.item) {
                Some(EmojiItem::Standard(emoji)) if emoji_history::takes_tone(emoji) => {
                    emoji.clone()
                }
                _ => return false,
            }
        };
        if let Some(old) = imp.tone_popover.take() {
            old.unparent();
        }

        let choices = gtk::Box::builder().spacing(4).build();
        let popover = gtk::Popover::builder()
            .child(&choices)
            .position(gtk::PositionType::Top)
            .build();
        popover.add_css_class("emoji-tone-popover");
        let current = emoji_history::tone(&base);
        let tones = std::iter::once(None).chain(emoji_history::TONES.iter().copied().map(Some));
        let names = [
            gettext("Default skin tone"),
            gettext("Light skin tone"),
            gettext("Medium-light skin tone"),
            gettext("Medium skin tone"),
            gettext("Medium-dark skin tone"),
            gettext("Dark skin tone"),
        ];
        for (tone, name) in tones.zip(names) {
            let emoji = match tone {
                Some(tone) => emoji_history::with_tone(&base, tone),
                None => base.clone(),
            };
            let button = gtk::Button::builder()
                .child(&telegram_emoji::widget(&emoji, PICTURE_SIZE as i32))
                .build();
            button.add_css_class("flat");
            button.add_css_class("emoji-tone-choice");
            if current.as_deref() == tone {
                button.add_css_class("selected");
            }
            button.set_tooltip_text(Some(&name));
            button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                popover,
                #[strong]
                base,
                move |_| {
                    emoji_history::set_tone(&base, tone);
                    popover.popdown();
                    obj.retone(index);
                    obj.pick(index);
                }
            ));
            choices.append(&button);
        }

        let cell_width = self.cell_width();
        popover.set_pointing_to(Some(&gdk::Rectangle::new(
            (index as f64 * cell_width) as i32,
            0,
            cell_width as i32,
            self.height(),
        )));
        popover.set_parent(self);
        popover.popup();
        imp.tone_popover.replace(Some(popover));
        true
    }

    /// Shows cell `index` in the tone now chosen for its emoji.
    fn retone(&self, index: usize) {
        if let Some(cell) = self.imp().cells.borrow_mut().get_mut(index)
            && let EmojiItem::Standard(emoji) = &cell.item
        {
            cell.shown = emoji_history::toned(emoji);
            cell.picture =
                telegram_emoji::lookup(&cell.shown).filter(|_| telegram_emoji::enabled());
            cell.glyph = None;
        }
        self.queue_draw();
    }

    /// Finds and loads the custom emoji of the row while it is on screen.
    fn load_custom_emoji(&self) {
        let imp = self.imp();
        let wanted: Vec<i64> = imp
            .cells
            .borrow()
            .iter()
            .filter(|cell| cell.texture.is_none())
            .filter_map(|cell| match cell.item {
                EmojiItem::Custom(id) => Some(id),
                EmojiItem::Standard(_) => None,
            })
            .collect();
        let Some(session) = imp.session.upgrade().filter(|_| !wanted.is_empty()) else {
            return;
        };
        let demand = imp.demand.clone();
        // Decoded at the size it is drawn at on this screen.
        let scale = telegram_emoji::device_scale(self);
        let side = ((f64::from(CELL_MIN_WIDTH) - 2.0 * f64::from(CUSTOM_INSET)) * scale)
            .min(CUSTOM_SOURCE_SIDE)
            .ceil() as i32;
        let client_id = session.client_().id();
        // The task holds the row weakly: one scrolled away is free to go.
        let weak = self.downgrade();
        utils::spawn(async move {
            let stickers = model::resolve_custom_emoji_stickers(client_id, &wanted).await;
            for (id, sticker) in stickers {
                if !demand.get() {
                    return;
                }
                let texture =
                    ui::load_custom_emoji_preview(&sticker, side, &session, demand.clone())
                        .await
                        .ok();
                let Some(obj) = weak.upgrade() else {
                    return;
                };
                for cell in obj.imp().cells.borrow_mut().iter_mut() {
                    if cell.item == EmojiItem::Custom(id) {
                        cell.sticker = Some(sticker.clone());
                        if texture.is_some() {
                            cell.texture = texture.clone();
                        }
                    }
                }
                obj.queue_draw();
            }
        });
    }
}

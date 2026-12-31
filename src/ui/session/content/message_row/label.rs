use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::ui::session::content::passive_links;
use crate::utils;

/// A trailing space appended to the display label whose glyph is replaced by a shaped
/// box reserving room for the overlaid indicators. A plain space (not U+FFFC) so a
/// select-all + copy of the selectable label yields clean text without a garbage char.
const INDICATOR_GUTTER_CHAR: char = ' ';
const INDICATORS_SPACING: i32 = 6;

/// Pixel size custom-emoji textures are decoded at (drawn at ~1.3 em).
const EMOJI_TEXTURE_SIZE: i32 = 64;
/// Duration of the spoiler reveal animation, in microseconds.
const REVEAL_DURATION: f64 = 350_000.0;
/// How often the dust over a hidden spoiler is redrawn. It drifts slowly, so
/// 20 frames a second look the same as 60 and cost a third.
const SPOILER_TWINKLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

thread_local! {
    /// Messages whose spoilers were revealed this session, so a revealed spoiler stays
    /// revealed when its row is recycled or the chat is reopened. Keyed by
    /// `(chat id, message id)`.
    static REVEALED_SPOILERS: RefCell<HashSet<(i64, i64)>> = RefCell::default();
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/label.ui")]
    pub(crate) struct MessageLabel {
        pub(super) text: RefCell<String>,
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
        pub(super) indicators_size: RefCell<Option<(i32, i32)>>,
        /// Byte index in the display label of the trailing gutter char reserving space for
        /// the overlaid indicators, or `None` when no gutter is reserved.
        pub(super) gutter_index: Cell<Option<u32>>,
        /// Extra rich-text data (spoilers, inline code, custom emoji) when set via
        /// [`MessageLabel::set_rich`]; `None` on the plain markup path.
        pub(super) rich: RefCell<Option<utils::RichInline>>,
        pub(super) session: RefCell<Option<model::ClientStateSession>>,
        /// `(chat id, message id)` for the session-wide revealed-spoilers set.
        pub(super) spoiler_key: Cell<Option<(i64, i64)>>,
        pub(super) spoilers_revealed: Cell<bool>,
        /// A running reveal animation: start frame time (µs) and the click point.
        pub(super) reveal_anim: Cell<Option<(i64, f32, f32)>>,
        /// Frame-clock ticker of the reveal animation (350 ms at full rate).
        pub(super) spoiler_tick: RefCell<Option<gtk::TickCallbackId>>,
        /// The slow redraw timer of the dust over a hidden spoiler.
        pub(super) spoiler_timer: RefCell<Option<glib::SourceId>>,
        /// The toplevel whose `suspended` state pauses the dust while mapped.
        pub(super) suspended_watch:
            RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
        /// The spoiler rectangles for the current text and allocation; laid
        /// out again only after either changes.
        pub(super) spoiler_rects: RefCell<Option<Vec<graphene::Rect>>>,
        pub(super) emoji_textures: RefCell<HashMap<i64, gdk::Texture>>,
        /// The standard emoji of the laid-out text that are drawn with
        /// Telegram's pictures: byte ranges of the label's text.
        pub(super) standard_emoji: RefCell<Vec<(usize, usize, utils::telegram_emoji::Cell16)>>,
        /// Whether the next text may be drawn large when it is only emoji
        /// (see [`super::MessageLabel::allow_big_emoji`]), whether the
        /// current one may, and the scale it got.
        pub(super) big_emoji_next: Cell<bool>,
        pub(super) big_emoji: Cell<bool>,
        pub(super) emoji_scale: Cell<f64>,
        pub(super) emoji_generation: Cell<u64>,
        /// The generation whose custom emoji are being loaded, and the flag
        /// that keeps their decodes wanted; both cleared on unmap.
        pub(super) emoji_loading: Cell<Option<u64>>,
        pub(super) emoji_demand: RefCell<Option<Rc<Cell<bool>>>>,
        /// The click gesture of spoilers and inline code, attached only while
        /// the text has either (see `update_click_gesture`).
        pub(super) click: RefCell<Option<gtk::GestureClick>>,
        /// Shows the hand cursor over what a click acts on; attached and
        /// removed together with `click`.
        pub(super) motion: RefCell<Option<gtk::EventControllerMotion>>,
        #[template_child]
        pub(super) label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageLabel {
        const NAME: &'static str = "PaplMessageLabel";
        type Type = super::MessageLabel;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagelabel");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageLabel {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecString::builder("label")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<ui::MessageIndicators>("indicators")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "label" => obj.set_label(value.get().unwrap()),
                "indicators" => obj.set_indicators(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "label" => obj.label().to_value(),
                "indicators" => obj.indicators().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            // In-app link schemes (mentions, bot commands, tags) emitted by
            // `utils::convert_to_markup`.
            self.label.connect_activate_link(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, uri| obj.handle_link(uri)
            ));
            // While the text is selectable ("Select Text") a finger still
            // scrolls from it, and selects after a hold.
            passive_links::install_touch_selection(&self.label, show_menu_for_selection);
        }

        fn dispose(&self) {
            self.obj().stop_spoiler_work();
            self.label.unparent();
            if let Some(indicators) = self.indicators.take() {
                indicators.unparent();
            }
        }
    }

    impl WidgetImpl for MessageLabel {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let obj = self.obj();
            let _timer = utils::stall_stats::scope("message.label.measure");

            if let Some(indicators) = self.indicators.borrow().as_ref() {
                let (_, indicators_size) = indicators.preferred_size();
                let old = self
                    .indicators_size
                    .replace(Some((indicators_size.width(), indicators_size.height())));

                if let Some(old_indicators_size) = old {
                    if indicators_size.width() != old_indicators_size.0
                        || indicators_size.height() != old_indicators_size.1
                    {
                        obj.update_label_attributes(&indicators_size);
                    }
                } else {
                    obj.update_label_attributes(&indicators_size);
                }

                let (mut minimum, mut natural, minimum_baseline, natural_baseline) =
                    self.label.measure(orientation, for_size);
                let (indicators_min, indicators_nat, _, _) =
                    indicators.measure(orientation, for_size);

                minimum = minimum.max(indicators_min);
                natural = natural.max(indicators_nat);

                if orientation == gtk::Orientation::Vertical && obj.is_opposite_text_direction() {
                    minimum += indicators_min;
                    natural += indicators_nat;
                }

                (minimum, natural, minimum_baseline, natural_baseline)
            } else {
                self.label.measure(orientation, for_size)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.spoiler_rects.take();
            self.label.allocate(width, height, baseline, None);
            if let Some(indicators) = self.indicators.borrow().as_ref() {
                indicators.allocate(width, height, baseline, None);
            }
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.label.request_mode()
        }

        fn direction_changed(&self, _previous_direction: gtk::TextDirection) {
            self.obj().update_label();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            // Without the empty text-sized cairo node GtkLabel adds for each
            // shape attribute (the indicator gutter, custom emoji), which the
            // GPU renderers would upload again in every frame.
            let own = gtk::Snapshot::new();
            self.parent_snapshot(&own);
            if let Some(node) = own.to_node().and_then(utils::render_node::without_empty_cairo_nodes) {
                snapshot.append_node(node);
            }
            self.obj().snapshot_standard_emoji(snapshot);
            self.obj().snapshot_rich(snapshot);
        }

        fn map(&self) {
            self.parent_map();
            self.obj().update_spoiler_ticker();
            self.obj().load_custom_emoji();
        }

        fn unmap(&self) {
            self.parent_unmap();
            self.obj().stop_spoiler_work();
            self.obj().stop_custom_emoji_work();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageLabel(ObjectSubclass<imp::MessageLabel>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MessageLabel {
    fn default() -> Self {
        Self::new()
    }
}

/// The CSS class of a plain `gtk::Label` that holds message text outside a
/// [`MessageLabel`] (a code block, a voice transcription, a contact's phone
/// number): "Select Text" makes these selectable together with the message
/// labels.
pub(crate) const SELECTABLE_TEXT_CLASS: &str = "message-selectable-text";

/// The most `width-chars` a text gets, and how many characters its longest
/// line must have for each of them.
const MINIMUM_WIDTH_CHARS: i32 = 12;
const LINE_CHARS_PER_WIDTH_CHAR: usize = 8;

/// Makes the minimum width of a wrapping label with a long text cheap to
/// find.
///
/// `GtkLabel` finds it by laying the text out at width 0, which breaks after
/// every character that may end a line, and GTK asks for it before every
/// height-for-width measure. That layout costs ten times an ordinary one
/// (1.6 µs a character against 0.16 on the touch rig; 2–3 ms for a caption
/// of 1300 characters, most of what realising its row cost). With
/// `width-chars` set the label lays the text out at that width instead and
/// reports at least that much as its minimum.
///
/// The width is an eighth of the longest line, in characters, so that the
/// line is certainly wider than it: the natural width, which decides how
/// wide the bubble is, stays what it was. It is at most 12 characters (about
/// 100 px), which no window is too narrow for. A text of short lines keeps
/// the exact minimum, which is cheap for it.
pub(crate) fn bound_minimum_width(label: &gtk::Label) {
    let text = label.text();
    let longest = text
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let width_chars = match (longest / LINE_CHARS_PER_WIDTH_CHAR) as i32 {
        0 | 1 => -1,
        chars => chars.min(MINIMUM_WIDTH_CHARS),
    };
    if label.width_chars() != width_chars {
        label.set_width_chars(width_chars);
    }
}

fn set_label_selectable(label: &gtk::Label, selectable: bool) {
    if label.is_selectable() == selectable {
        return;
    }
    if !selectable {
        // Drop the selection first, so the label doesn't keep the primary
        // clipboard for text that can no longer be seen as selected.
        label.select_region(0, 0);
    }
    label.set_selectable(selectable);
    // See `label.blp`: message text takes the pointer only while it is
    // selectable.
    if label.parent().is_some_and(|parent| parent.is::<MessageLabel>()) {
        label.set_can_target(selectable);
    } else if selectable {
        // The plain labels (a code block, a transcription): a finger scrolls
        // from them and selects after a hold, as on a `MessageLabel`.
        passive_links::install_touch_selection(label, show_menu_for_selection);
    }
}

/// The labels under `root` that carry message text: the label of every
/// [`MessageLabel`] and the plain labels marked [`SELECTABLE_TEXT_CLASS`].
fn text_labels(root: &gtk::Widget) -> Vec<gtk::Label> {
    let mut labels = Vec::new();
    utils::for_each_descendant::<_, gtk::Label>(root, &mut |label| {
        let message_text = label
            .parent()
            .is_some_and(|parent| parent.is::<MessageLabel>())
            || label.has_css_class(SELECTABLE_TEXT_CLASS);
        if message_text && label.is_visible() {
            labels.push(label.clone());
        }
    });
    labels
}

/// Turns caret selection of all message text under `root` on or off. With
/// `select_all` the whole text starts selected (touch: there is no pointer to
/// start a selection with), and the first label takes the keyboard focus so
/// that Ctrl+C copies. Returns whether there was a label.
pub(crate) fn set_tree_text_selectable(
    root: &gtk::Widget,
    selectable: bool,
    select_all: bool,
) -> bool {
    let labels = text_labels(root);
    for (index, label) in labels.iter().enumerate() {
        set_label_selectable(label, selectable);
        if selectable {
            if select_all {
                label.select_region(0, -1);
            }
            if index == 0 {
                label.grab_focus();
                if !select_all {
                    // Taking the focus selects everything by default.
                    label.select_region(0, 0);
                }
            }
        }
    }
    !labels.is_empty()
}

/// The text selected in the message labels under `root`, labels joined by a
/// line break, if any is selected.
pub(crate) fn tree_selected_text(root: &gtk::Widget) -> Option<String> {
    let parts: Vec<String> = text_labels(root)
        .iter()
        .filter(|label| label.is_selectable())
        .filter_map(|label| {
            let (start, end) = label.selection_bounds().filter(|(start, end)| start < end)?;
            let text: String = label
                .text()
                .chars()
                .skip(start as usize)
                .take((end - start) as usize)
                .collect();
            let text = text.trim_end_matches(INDICATOR_GUTTER_CHAR).to_owned();
            (!text.is_empty()).then_some(text)
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Whether there is message text under `root` that "Select Text" could make
/// selectable.
pub(crate) fn tree_has_text(root: &gtk::Widget) -> bool {
    text_labels(root)
        .iter()
        .any(|label| !label.text().trim().is_empty())
}

/// What a tap or click on message text does.
#[derive(Debug, PartialEq, Eq)]
enum Tap {
    RevealSpoilers,
    CopyCode(String),
    OpenLink(String),
}

/// What a tap at byte `index` of the laid-out text does. Everything is looked
/// up with that one index in the one text the label lays out: the spoiler
/// and code ranges of `rich` are byte ranges of `rich.plain`, which is that
/// text, and the link is found by counting the same bytes through `markup`
/// (`passive_links::markup_link_at`). A spoiler that is still hidden takes
/// the tap whatever is under it; a selectable label opens its links itself.
fn tap_at(
    markup: &str,
    rich: Option<&utils::RichInline>,
    spoilers_hidden: bool,
    selectable: bool,
    index: usize,
) -> Option<Tap> {
    if let Some(rich) = rich {
        let inside = |ranges: &[(usize, usize)]| {
            ranges.iter().copied().find(|&(start, end)| (start..end).contains(&index))
        };
        if spoilers_hidden && inside(&rich.spoilers).is_some() {
            return Some(Tap::RevealSpoilers);
        }
        if let Some(code) = inside(&rich.codes).and_then(|(start, end)| rich.plain.get(start..end)) {
            return Some(Tap::CopyCode(code.to_owned()));
        }
    }
    if selectable {
        return None;
    }
    passive_links::markup_link_at(markup, index).map(Tap::OpenLink)
}

/// A finger lifted from a selection it made in `label` (message text in
/// "Select Text" mode): the message menu opens, which offers "Quote" and
/// copies the selected part with "Copy Text".
fn show_menu_for_selection(label: &gtk::Label, x: f64, y: f64) {
    let Some(content) = utils::ancestor::<_, ui::MessageBase>(label) else {
        return;
    };
    if let Some(point) = label.compute_point(&content, &graphene::Point::new(x as f32, y as f32)) {
        content.show_message_menu(point.x() as i32, point.y() as i32);
    }
}

impl MessageLabel {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Spoiler reveal, inline-code copy and links need a click gesture (and
    /// a motion controller for the pointer's cursor over them); plain text —
    /// nearly every message — does not, and carries neither.
    ///
    /// Everything happens on release and nothing is claimed before it: a
    /// touch that goes down on a link or a spoiler and then moves is a scroll
    /// and must stay one. A sequence claimed on press is denied to the
    /// scrolled window for good, which is why the label itself is not
    /// targetable either (GtkLabel claims every press on a label that has
    /// links, wherever it lands).
    fn update_click_gesture(&self) {
        let imp = self.imp();
        let needed = imp
            .rich
            .borrow()
            .as_ref()
            .is_some_and(|rich| !rich.spoilers.is_empty() || !rich.codes.is_empty())
            || passive_links::markup_has_links(&imp.text.borrow());
        if needed == imp.click.borrow().is_some() {
            return;
        }
        if !needed {
            if let Some(click) = imp.click.take() {
                self.remove_controller(&click);
            }
            if let Some(motion) = imp.motion.take() {
                self.remove_controller(&motion);
                self.set_cursor(None);
            }
            return;
        }

        let click = gtk::GestureClick::new();
        // Capture phase, so that while the text is selectable ("Select
        // Text") the press on a spoiler gets here before the label's caret
        // handling takes it.
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, _, x, y| {
                // Only in that mode and only for the pointer: the label
                // claims its press there, so a release would never arrive.
                // A touch is not claimed by the label in any mode (it must
                // be able to scroll), and reveals on release like always.
                let touch = gesture
                    .current_event()
                    .is_some_and(|event| passive_links::is_touch_event(&event));
                if !touch
                    && obj.imp().label.is_selectable()
                    && obj.tap_at(x, y) == Some(Tap::RevealSpoilers)
                {
                    obj.reveal_spoilers(x, y);
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
            }
        ));
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, n_press, x, y| {
                if n_press != 1 {
                    return;
                }
                let Some(tap) = obj.tap_at(x, y) else {
                    return;
                };
                gesture.set_state(gtk::EventSequenceState::Claimed);
                match tap {
                    Tap::RevealSpoilers => obj.reveal_spoilers(x, y),
                    Tap::CopyCode(code) => {
                        obj.clipboard().set_text(&code);
                        utils::show_toast(&obj, gettext("Code copied to clipboard"));
                    }
                    // The way the label would: through its `activate-link`
                    // signal, so the in-app schemes and the default handler
                    // both apply.
                    Tap::OpenLink(uri) => {
                        obj.imp().label.emit_by_name::<bool>("activate-link", &[&uri]);
                    }
                }
            }
        ));
        self.add_controller(click.clone());
        imp.click.replace(Some(click));

        // The label is no pointer target, so it shows no hand over its links
        // by itself. Only a pointer sends motion; a finger changes nothing.
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(clone!(
            #[weak(rename_to = obj)]
            self,
            move |motion, x, y| {
                let touch = motion
                    .current_event()
                    .is_some_and(|event| passive_links::is_touch_event(&event));
                // A selectable label is a target and sets its own cursor.
                let over = !touch && !obj.imp().label.is_selectable() && obj.tap_at(x, y).is_some();
                obj.set_cursor_from_name(over.then_some("pointer"));
            }
        ));
        motion.connect_leave(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.set_cursor(None)
        ));
        self.add_controller(motion.clone());
        imp.motion.replace(Some(motion));
    }

    /// What a tap at `(x, y)` (widget coordinates) does, see [`tap_at`].
    fn tap_at(&self, x: f64, y: f64) -> Option<Tap> {
        let imp = self.imp();
        let index = self.index_at(x, y)?;
        tap_at(
            &imp.text.borrow(),
            imp.rich.borrow().as_ref(),
            !imp.spoilers_revealed.get(),
            imp.label.is_selectable(),
            index,
        )
    }

    fn update_label_attributes(&self, indicators_size: &gtk::Requisition) {
        let imp = self.imp();
        let attrs = pango::AttrList::new();

        // Reserved box for the overlaid indicators at the trailing gutter char.
        if let Some(start_index) = imp.gutter_index.get() {
            let width = indicators_size.width() + INDICATORS_SPACING;
            let height = indicators_size.height();
            let logical_rect = pango::Rectangle::new(
                0,
                -(height - (height / 4)) * pango::SCALE,
                width * pango::SCALE,
                height * pango::SCALE,
            );
            let mut shape = pango::AttrShape::new(&logical_rect, &logical_rect);

            shape.set_start_index(start_index);
            shape.set_end_index(start_index + INDICATOR_GUTTER_CHAR.len_utf8() as u32);
            attrs.insert(shape);
        }

        // Reserved squares for inline custom emoji, drawn in `snapshot_rich`.
        if let Some(rich) = imp.rich.borrow().as_ref()
            && !rich.custom_emoji.is_empty()
        {
            let metrics = imp.label.pango_context().metrics(None, None);
            let side = metrics.ascent() + metrics.descent();
            let rect = pango::Rectangle::new(0, -metrics.ascent(), side, side);
            for &(start, end, _) in &rich.custom_emoji {
                let mut shape = pango::AttrShape::new(&rect, &rect);
                shape.set_start_index(start as u32);
                shape.set_end_index(end as u32);
                attrs.insert(shape);
            }
        }

        // The same for standard emoji, drawn in `snapshot_standard_emoji`.
        utils::telegram_emoji::reserve(
            &attrs,
            &imp.label.pango_context(),
            imp.label.text().as_str(),
            &imp.standard_emoji.borrow(),
            imp.emoji_scale.get(),
        );

        imp.label.set_attributes(Some(&attrs));
    }

    /// Finds the standard emoji of the text the label has just been given.
    fn update_standard_emoji(&self) {
        let imp = self.imp();
        let mut emoji = if utils::telegram_emoji::enabled() {
            utils::telegram_emoji::find_in_text(imp.label.text().as_str())
        } else {
            Vec::new()
        };
        // A custom emoji stands on a standard one, and has its own picture.
        if !emoji.is_empty()
            && let Some(rich) = imp.rich.borrow().as_ref()
        {
            emoji.retain(|&(start, end, _)| {
                !rich
                    .custom_emoji
                    .iter()
                    .any(|&(custom_start, custom_end, _)| start < custom_end && custom_start < end)
            });
        }
        // A message of one to three emoji and nothing else shows them large.
        let text = imp.label.text();
        let only_emoji = imp.big_emoji.get()
            && imp
                .rich
                .borrow()
                .as_ref()
                .is_none_or(|rich| rich.custom_emoji.is_empty())
            && emoji
                .iter()
                .map(|&(start, end, _)| end - start)
                .sum::<usize>()
                == text.trim_end().len();
        imp.emoji_scale.set(
            only_emoji
                .then(|| {
                    // No larger than the pictures are on this screen.
                    let line =
                        utils::telegram_emoji::square_side(&imp.label.pango_context());
                    utils::telegram_emoji::lone_emoji_scale_for(emoji.len(), line, self)
                })
                .flatten()
                .unwrap_or(1.0),
        );
        imp.standard_emoji.replace(emoji);
    }

    /// Lets the text set next (and only that one) show its emoji large when
    /// it consists of nothing else: for the text of a text message, not for a
    /// caption or a paragraph among others.
    pub(crate) fn allow_big_emoji(&self) {
        self.imp().big_emoji_next.set(true);
    }

    /// Draws Telegram's pictures into the squares reserved for standard emoji.
    fn snapshot_standard_emoji(&self, snapshot: &gtk::Snapshot) {
        let imp = self.imp();
        let emoji = imp.standard_emoji.borrow();
        if emoji.is_empty() {
            return;
        }
        let label = &imp.label;
        let (off_x, off_y) = label.layout_offsets();
        let origin = label
            .compute_bounds(self)
            .map(|b| (b.x(), b.y()))
            .unwrap_or_default();
        utils::telegram_emoji::snapshot_layout(
            snapshot,
            &label.layout(),
            (origin.0 + off_x as f32, origin.1 + off_y as f32),
            &emoji,
            self,
        );
    }

    fn is_opposite_text_direction(&self) -> bool {
        let text = self.imp().text.borrow();
        let text_direction = pango::find_base_dir(&text);
        let widget_direction = self.direction();

        (text_direction == pango::Direction::Rtl && widget_direction == gtk::TextDirection::Ltr)
            || text_direction == pango::Direction::Ltr
                && widget_direction == gtk::TextDirection::Rtl
    }

    fn update_label(&self) {
        let imp = self.imp();
        imp.spoiler_rects.take();
        let text = imp.text.borrow();
        if let Some(indicators) = imp.indicators.borrow().as_ref() {
            if !self.is_opposite_text_direction() {
                // The gutter char is appended to the label's *markup*, but Pango
                // attribute indices address the *rendered* text. With entities
                // (mentions, links, bold…) the markup is longer than what is laid
                // out, so the markup's own length would place the reserved box past
                // the trailing space and let the overlaid date collide with the text.
                // Read the length back from the label — its parser (which understands
                // `<a>`, unlike `pango::parse_markup`) is exactly what gets laid out.
                imp.label
                    .set_label(&format!("{text}{INDICATOR_GUTTER_CHAR}"));
                let rendered_len = imp.label.text().len();
                imp.gutter_index.set(Some(
                    (rendered_len - INDICATOR_GUTTER_CHAR.len_utf8()) as u32,
                ));
            } else {
                imp.gutter_index.set(None);
                imp.label.set_label(&text);
            }

            self.update_standard_emoji();
            let (_, indicators_size) = indicators.preferred_size();
            self.update_label_attributes(&indicators_size);
        } else {
            imp.gutter_index.set(None);
            imp.label.set_label(&text);
            self.update_standard_emoji();
            self.update_label_attributes(&gtk::Requisition::default());
        }

        bound_minimum_width(&imp.label);

        // Taps and the spoiler cover address the laid-out text with the byte
        // ranges of `rich.plain`: the two must be the same text.
        if let Some(rich) = imp.rich.borrow().as_ref() {
            let rendered = imp.label.text();
            let rendered = match imp.gutter_index.get() {
                Some(gutter) => rendered.get(..gutter as usize).unwrap_or(rendered.as_str()),
                None => rendered.as_str(),
            };
            if rendered != rich.plain {
                log::warn!(
                    "Message label lays out {} bytes for {} bytes of text: spoiler, code and emoji ranges are off",
                    rendered.len(),
                    rich.plain.len()
                );
            }
        }
    }

    pub(crate) fn label(&self) -> String {
        self.imp().text.borrow().clone()
    }

    /// Plain Pango-markup path (captions, unsupported content): clears any rich-text
    /// state a recycled label carries.
    pub(crate) fn set_label(&self, label: String) {
        let imp = self.imp();
        imp.big_emoji.set(imp.big_emoji_next.take());
        imp.rich.replace(None);
        imp.reveal_anim.set(None);
        imp.emoji_generation.set(imp.emoji_generation.get() + 1);
        imp.emoji_textures.borrow_mut().clear();
        self.update_spoiler_ticker();

        let old = imp.text.replace(label);
        self.update_click_gesture();
        if old != *imp.text.borrow() {
            self.update_label();
            self.notify("label");
        } else {
            // The attribute list depends on rich state, which changed even if the
            // markup did not.
            self.update_label();
        }
    }

    /// Rich path: markup plus spoiler / inline-code / custom-emoji ranges.
    /// `spoiler_key` identifies the message in the session-wide revealed-spoilers set.
    pub(crate) fn set_rich(
        &self,
        inline: utils::RichInline,
        session: Option<model::ClientStateSession>,
        spoiler_key: Option<(i64, i64)>,
    ) {
        let imp = self.imp();

        imp.big_emoji.set(imp.big_emoji_next.take());
        imp.session.replace(session);
        imp.spoiler_key.set(spoiler_key);
        imp.spoilers_revealed.set(
            inline.spoilers.is_empty()
                || spoiler_key
                    .is_some_and(|key| REVEALED_SPOILERS.with(|s| s.borrow().contains(&key))),
        );
        imp.reveal_anim.set(None);
        imp.emoji_generation.set(imp.emoji_generation.get() + 1);
        imp.emoji_textures.borrow_mut().clear();

        let markup = inline.markup.clone();
        imp.rich.replace(Some(inline));

        let old = imp.text.replace(markup);
        self.update_click_gesture();
        if old != *imp.text.borrow() {
            self.notify("label");
        }
        self.update_label();
        self.stop_custom_emoji_work();
        self.take_cached_custom_emoji();
        self.load_custom_emoji();
        self.update_spoiler_ticker();
        self.queue_draw();
    }

    /// The number of laid-out visual lines (only meaningful once the label has been
    /// allocated). Used by collapsible block quotes to skip the clamp on short text.
    pub(crate) fn line_count(&self) -> i32 {
        self.imp().label.layout().line_count()
    }

    pub(crate) fn add_label_class(&self, class: &str) {
        self.imp().label.add_css_class(class);
    }

    pub(crate) fn indicators(&self) -> Option<ui::MessageIndicators> {
        self.imp().indicators.borrow().clone()
    }

    pub(crate) fn set_indicators(&self, indicators: Option<ui::MessageIndicators>) {
        let imp = self.imp();
        let old = imp.indicators.replace(indicators);
        if old != *imp.indicators.borrow() {
            if let Some(old) = old {
                old.unparent();
            }

            if let Some(indicators) = imp.indicators.borrow().as_ref() {
                indicators.set_parent(self);
            }

            self.update_label();
            self.notify("indicators");
        }
    }

    // --- Rich text: links ---

    /// Resolves the in-app link schemes emitted by `utils::convert_to_markup`.
    fn handle_link(&self, uri: &str) -> glib::Propagation {
        if let Some(username) = uri.strip_prefix("mention:") {
            let username = username.trim_start_matches('@').to_string();
            if let Some(session) = utils::ancestor::<_, ui::Session>(self) {
                utils::spawn(async move {
                    let client_id = session.model().unwrap().client_().id();
                    match tdlib::functions::search_public_chat(username, client_id).await {
                        Ok(tdlib::enums::Chat::Chat(chat)) => session.show_chat_info(chat.id),
                        Err(e) => utils::show_toast(&session, e.message),
                    }
                });
            }
        } else if let Some(user_id) = uri.strip_prefix("mention-id:") {
            if let (Ok(user_id), Some(session)) = (
                user_id.parse::<i64>(),
                utils::ancestor::<_, ui::Session>(self),
            ) {
                session.show_chat_info(user_id);
            }
        } else if let Some(command) = uri.strip_prefix("command:") {
            self.send_bot_command(command.to_string());
        } else if let Some(tag) = uri.strip_prefix("tag:") {
            self.clipboard().set_text(tag);
            utils::show_toast(self, gettext("Copied to clipboard"));
        } else if let Some(link) = utils::proxy_link::parse_proxy_link(uri) {
            let Some(session) = utils::ancestor::<_, ui::Session>(self).and_then(|s| s.model())
            else {
                return glib::Propagation::Proceed;
            };
            let Some(window) = self.root().and_downcast::<gtk::Window>() else {
                return glib::Propagation::Proceed;
            };
            ui::ProxyEditor::for_link(&window, &session.client_(), &link);
        } else if utils::ancestor::<_, ui::Session>(self).is_some_and(|s| s.open_link(uri)) {
            // Telegram links resolve in-app; web links pass TDLib's
            // external-link check before reaching the browser.
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    }

    /// Sends a clicked bot command (e.g. `/start`) as a message to the current chat.
    fn send_bot_command(&self, command: String) {
        let Some(chat) = utils::ancestor::<_, ui::ChatHistory>(self).and_then(|h| h.chat()) else {
            return;
        };
        utils::spawn(async move {
            let content = tdlib::enums::InputMessageContent::InputMessageText(
                tdlib::types::InputMessageText {
                    text: tdlib::types::FormattedText {
                        text: command,
                        entities: Vec::new(),
                    },
                    link_preview_options: None,
                    clear_draft: false,
                },
            );
            if let Err(e) = tdlib::functions::send_message(
                chat.id(),
                None,
                None,
                None,
                content,
                chat.session_().client_().id(),
            )
            .await
            {
                log::warn!("Failed to send a bot command: {e:?}");
            }
        });
    }

    // --- Rich text: hit testing ---

    /// The label-layout byte index under widget coordinates `(x, y)`, if inside text.
    fn index_at(&self, x: f64, y: f64) -> Option<usize> {
        let label = &*self.imp().label;
        let point = self.compute_point(label, &graphene::Point::new(x as f32, y as f32))?;
        passive_links::index_at(label, point.x() as f64, point.y() as f64)
    }

    /// Reveals the hidden spoilers, opening from `(x, y)`.
    fn reveal_spoilers(&self, x: f64, y: f64) {
        let imp = self.imp();
        if imp.spoilers_revealed.replace(true) {
            return;
        }
        if let Some(key) = imp.spoiler_key.get() {
            REVEALED_SPOILERS.with(|s| s.borrow_mut().insert(key));
        }
        let start = self
            .frame_clock()
            .map(|clock| clock.frame_time())
            .unwrap_or_default();
        imp.reveal_anim.set(Some((start, x as f32, y as f32)));
        self.update_spoiler_ticker();
        self.queue_draw();
    }

    // --- Rich text: custom emoji ---

    /// The custom emoji of the text that have no texture yet.
    fn missing_custom_emoji(&self) -> Vec<i64> {
        let imp = self.imp();
        let rich = imp.rich.borrow();
        let Some(rich) = rich.as_ref() else {
            return Vec::new();
        };
        if rich.custom_emoji.is_empty() {
            return Vec::new();
        }
        let textures = imp.emoji_textures.borrow();
        let mut ids: Vec<i64> = rich
            .custom_emoji
            .iter()
            .map(|&(.., id)| id)
            .filter(|id| !textures.contains_key(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Takes the textures of this text's custom emoji that are already
    /// decoded: memory lookups only, so that a row that is bound again (a
    /// scroll back, a recycled row) paints them in its first frame and asks
    /// nobody for anything.
    fn take_cached_custom_emoji(&self) {
        let imp = self.imp();
        let ids = self.missing_custom_emoji();
        if ids.is_empty() {
            return;
        }
        let Some(client_id) = imp
            .session
            .borrow()
            .as_ref()
            .map(|session| session.client_().id())
        else {
            return;
        };
        let mut textures = imp.emoji_textures.borrow_mut();
        for id in ids {
            if let Some(texture) = model::cached_custom_emoji_sticker(client_id, id)
                .and_then(|sticker| {
                    ui::custom_emoji_preview(&sticker, EMOJI_TEXTURE_SIZE, client_id)
                })
            {
                textures.insert(id, texture);
            }
        }
    }

    /// Resolves and decodes the custom emoji that are still missing. Only
    /// while the label is mapped: a row out of sight asks for nothing, and
    /// what it had asked for is dropped from the decode queue when it goes.
    fn load_custom_emoji(&self) {
        let imp = self.imp();
        if !self.is_mapped() {
            return;
        }
        let ids = self.missing_custom_emoji();
        if ids.is_empty() {
            return;
        }
        let Some(session) = imp.session.borrow().clone() else {
            return;
        };
        let generation = imp.emoji_generation.get();
        // Already loading these for this text.
        if imp.emoji_loading.replace(Some(generation)) == Some(generation) {
            return;
        }
        let demand = Rc::new(Cell::new(true));
        imp.emoji_demand.replace(Some(demand.clone()));

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let client_id = session.client_().id();
                let stickers = model::resolve_custom_emoji_stickers(client_id, &ids).await;
                for (emoji_id, sticker) in stickers {
                    if obj.imp().emoji_generation.get() != generation || !demand.get() {
                        break;
                    }
                    if let Ok(texture) = ui::load_custom_emoji_preview(
                        &sticker,
                        EMOJI_TEXTURE_SIZE,
                        &session,
                        demand.clone(),
                    )
                    .await
                        && obj.imp().emoji_generation.get() == generation
                    {
                        obj.imp()
                            .emoji_textures
                            .borrow_mut()
                            .insert(emoji_id, texture);
                        obj.queue_draw();
                    }
                }
                let imp = obj.imp();
                if imp.emoji_loading.get() == Some(generation) {
                    imp.emoji_loading.set(None);
                }
            }
        ));
    }

    /// Stops waiting for custom emoji decodes: the label went out of sight.
    fn stop_custom_emoji_work(&self) {
        let imp = self.imp();
        if let Some(demand) = imp.emoji_demand.take() {
            demand.set(false);
        }
        imp.emoji_loading.set(None);
    }

    // --- Rich text: drawing ---

    /// The widget-space rectangles covering byte range `start..end` of the label text,
    /// one per intersected layout line.
    fn range_rects(&self, start: usize, end: usize) -> Vec<graphene::Rect> {
        let label = &self.imp().label;
        let layout = label.layout();
        let (off_x, off_y) = label.layout_offsets();
        let origin = label
            .compute_bounds(self)
            .map(|b| (b.x(), b.y()))
            .unwrap_or_default();

        let mut rects = Vec::new();
        for i in 0..layout.line_count() {
            let Some(line) = layout.line(i) else {
                continue;
            };
            let line_start = line.start_index() as usize;
            let line_end = line_start + line.length() as usize;
            let s = start.max(line_start);
            let e = end.min(line_end);
            if s >= e {
                continue;
            }

            let x0 = line.index_to_x(s as i32, false);
            let x1 = if e >= line_end {
                let (_, logical) = line.extents();
                x0.min(logical.x()) + logical.width()
            } else {
                line.index_to_x(e as i32, false)
            };
            let pos = layout.index_to_pos(s as i32);
            let (x0, x1) = (x0.min(x1), x0.max(x1));

            rects.push(graphene::Rect::new(
                origin.0 + off_x as f32 + (x0 / pango::SCALE) as f32,
                origin.1 + off_y as f32 + (pos.y() / pango::SCALE) as f32,
                ((x1 - x0) / pango::SCALE) as f32,
                (pos.height() / pango::SCALE) as f32,
            ));
        }
        rects
    }

    /// Draws custom emoji into their reserved boxes and the animated spoiler overlay.
    fn snapshot_rich(&self, snapshot: &gtk::Snapshot) {
        let imp = self.imp();
        let rich_ref = imp.rich.borrow();
        let Some(rich) = rich_ref.as_ref() else {
            return;
        };

        // Custom emoji textures over their shape-attribute boxes.
        if !rich.custom_emoji.is_empty() {
            let label = &imp.label;
            let layout = label.layout();
            let (off_x, off_y) = label.layout_offsets();
            let origin = label
                .compute_bounds(self)
                .map(|b| (b.x(), b.y()))
                .unwrap_or_default();
            let textures = imp.emoji_textures.borrow();
            for &(start, _, id) in &rich.custom_emoji {
                let Some(texture) = textures.get(&id) else {
                    continue;
                };
                let pos = layout.index_to_pos(start as i32);
                let side = (pos.height() / pango::SCALE) as f32;
                snapshot.append_texture(
                    texture,
                    &graphene::Rect::new(
                        origin.0 + off_x as f32 + (pos.x() / pango::SCALE) as f32,
                        origin.1 + off_y as f32 + (pos.y() / pango::SCALE) as f32,
                        side,
                        side,
                    ),
                );
            }
        }

        // Spoiler overlay: opaque bubble-colored cover with twinkling particles, cut
        // open by an expanding circle while the reveal animation runs.
        if !rich.spoilers.is_empty() {
            let anim = imp.reveal_anim.get();
            if imp.spoilers_revealed.get() && anim.is_none() {
                return;
            }

            let now = self
                .frame_clock()
                .map(|clock| clock.frame_time())
                .unwrap_or_default();
            let (progress, click) = match anim {
                Some((start, x, y)) => {
                    let progress = ((now - start) as f64 / REVEAL_DURATION).clamp(0.0, 1.0);
                    if progress >= 1.0 {
                        imp.reveal_anim.set(None);
                        self.update_spoiler_ticker();
                        return;
                    }
                    (progress as f32, Some((x, y)))
                }
                None => (0.0, None),
            };

            #[allow(deprecated)]
            let style = self.style_context();
            let outgoing = utils::ancestor::<_, ui::MessageBubble>(self)
                .is_some_and(|bubble| bubble.has_css_class("outgoing"));
            #[allow(deprecated)]
            let cover = style
                .lookup_color(if outgoing {
                    "message_bubble_own_bg"
                } else {
                    "message_bubble_bg"
                })
                .unwrap_or_else(|| gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
            #[allow(deprecated)]
            let particle = style.color();

            // Pango is asked only after the text or the allocation changed
            // (both drop the cache), not on every frame.
            if imp.spoiler_rects.borrow().is_none() {
                let rects: Vec<graphene::Rect> = rich
                    .spoilers
                    .iter()
                    .flat_map(|&(s, e)| self.range_rects(s, e))
                    .collect();
                imp.spoiler_rects.replace(Some(rects));
            }
            let rects_ref = imp.spoiler_rects.borrow();
            let rects: &[graphene::Rect] = rects_ref.as_deref().unwrap_or_default();

            // The expanding reveal circle, sized to cover the farthest overlay corner.
            let circle = click.map(|(cx, cy)| {
                let max_dist = rects
                    .iter()
                    .flat_map(|r| {
                        [
                            (r.x(), r.y()),
                            (r.x() + r.width(), r.y()),
                            (r.x(), r.y() + r.height()),
                            (r.x() + r.width(), r.y() + r.height()),
                        ]
                    })
                    .map(|(x, y)| (x - cx).hypot(y - cy))
                    .fold(0.0f32, f32::max);
                (cx, cy, max_dist * progress)
            });

            match circle {
                // At rest (every frame a hidden spoiler is on screen): plain
                // rounded rectangles, which the renderer draws without
                // rasterising a path.
                None => {
                    for rect in rects {
                        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(*rect, 4.0));
                        snapshot.append_color(&cover, rect);
                        snapshot.pop();
                    }
                }
                // The 350 ms reveal: the cover with the circle cut out.
                Some((cx, cy, r)) => {
                    let builder = gsk::PathBuilder::new();
                    for rect in rects {
                        builder.add_rounded_rect(&gsk::RoundedRect::from_rect(*rect, 4.0));
                    }
                    builder.add_circle(&graphene::Point::new(cx, cy), r);
                    snapshot.append_fill(&builder.to_path(), gsk::FillRule::EvenOdd, &cover);
                }
            }

            // Twinkling dust: deterministic pseudo-random drift per rect, skipping
            // particles inside the reveal circle.
            let t = now as f64 / 1_000_000.0;
            for (rect_index, rect) in rects.iter().enumerate() {
                let count = spoiler_particle_count(rect.width(), rect.height());
                for i in 0..count {
                    let seed = (rect_index * 512 + i) as f64;
                    let fx = (seed * 12.9898).sin().abs().fract();
                    let fy = (seed * 78.233).sin().abs().fract();
                    let speed = 0.02 + (seed * std::f64::consts::PI).sin().abs().fract() * 0.05;
                    let x = rect.x() + (((fx + t * speed) % 1.0) * rect.width() as f64) as f32;
                    let y =
                        rect.y() + (((fy + t * speed * 0.7) % 1.0) * rect.height() as f64) as f32;
                    if let Some((cx, cy, r)) = circle
                        && (x - cx).hypot(y - cy) < r
                    {
                        continue;
                    }
                    let alpha = 0.25 + 0.6 * (0.5 + 0.5 * (t * 2.5 + seed).sin()) as f32;
                    snapshot.append_color(
                        &gdk::RGBA::new(
                            particle.red(),
                            particle.green(),
                            particle.blue(),
                            alpha * (1.0 - progress),
                        ),
                        &graphene::Rect::new(x - 0.75, y - 0.75, 1.5, 1.5),
                    );
                }
            }
        }
    }

    /// Whether the toplevel is suspended (covered, minimised, screen off):
    /// nothing drawn then is seen.
    fn window_suspended(&self) -> bool {
        self.root()
            .and_downcast::<gtk::Window>()
            .is_some_and(|window| window.is_suspended())
    }

    /// Follows the toplevel's `suspended` state while a spoiler is on screen.
    fn watch_suspended(&self) {
        let imp = self.imp();
        if imp.suspended_watch.borrow().is_some() {
            return;
        }
        let Some(window) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let handler = window.connect_suspended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.update_spoiler_ticker()
        ));
        imp.suspended_watch
            .replace(Some((window.downgrade(), handler)));
    }

    /// Stops everything a spoiler keeps running; called on unmap and dispose.
    fn stop_spoiler_work(&self) {
        let imp = self.imp();
        if let Some(tick) = imp.spoiler_tick.take() {
            tick.remove();
        }
        if let Some(timer) = imp.spoiler_timer.take() {
            timer.remove();
        }
        if let Some((window, handler)) = imp.suspended_watch.take()
            && let Some(window) = window.upgrade()
        {
            window.disconnect(handler);
        }
    }

    /// Keeps the overlay redrawing exactly while it animates: the reveal plays
    /// on the frame clock, the dust of a hidden spoiler on a slow timer. Both
    /// only while mapped; the dust also stops while the window is suspended.
    fn update_spoiler_ticker(&self) {
        let imp = self.imp();
        let has_spoilers = self.is_mapped()
            && imp
                .rich
                .borrow()
                .as_ref()
                .is_some_and(|rich| !rich.spoilers.is_empty());
        if !has_spoilers {
            self.stop_spoiler_work();
            return;
        }
        self.watch_suspended();

        let (revealing, twinkling) = spoiler_work(
            imp.spoilers_revealed.get(),
            imp.reveal_anim.get().is_some(),
            self.window_suspended(),
        );

        if revealing {
            if imp.spoiler_tick.borrow().is_none() {
                let tick = self.add_tick_callback(|obj, _| {
                    obj.queue_draw();
                    glib::ControlFlow::Continue
                });
                imp.spoiler_tick.replace(Some(tick));
            }
        } else if let Some(tick) = imp.spoiler_tick.take() {
            tick.remove();
        }

        if twinkling {
            if imp.spoiler_timer.borrow().is_none() {
                let timer = glib::timeout_add_local(
                    SPOILER_TWINKLE_INTERVAL,
                    clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[upgrade_or]
                        glib::ControlFlow::Break,
                        move || {
                            if obj.is_mapped() {
                                obj.queue_draw();
                                glib::ControlFlow::Continue
                            } else {
                                // Unmap removes the timer; never outlive it.
                                obj.imp().spoiler_timer.take();
                                glib::ControlFlow::Break
                            }
                        }
                    ),
                );
                imp.spoiler_timer.replace(Some(timer));
                // Resuming: show the current state at once.
                self.queue_draw();
            }
        } else if let Some(timer) = imp.spoiler_timer.take() {
            timer.remove();
        }
    }
}

/// How many dust particles a spoiler rectangle of this size carries.
fn spoiler_particle_count(width: f32, height: f32) -> usize {
    ((width * height) / 28.0).clamp(4.0, 256.0) as usize
}

/// What a mapped label with spoilers has to run: `(reveal animation on the
/// frame clock, dust timer)`. The reveal is short and plays out even in a
/// suspended window (its frame clock is stopped anyway); the dust is endless
/// and must not keep a hidden window awake.
fn spoiler_work(revealed: bool, reveal_running: bool, suspended: bool) -> (bool, bool) {
    let revealing = reveal_running;
    let twinkling = !revealed && !reveal_running && !suspended;
    (revealing, twinkling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_spoiler_twinkles_only_in_a_live_window() {
        assert_eq!(spoiler_work(false, false, false), (false, true));
        assert_eq!(spoiler_work(false, false, true), (false, false));
    }

    #[test]
    fn reveal_runs_on_the_frame_clock_and_then_everything_stops() {
        // Clicking sets `revealed` and starts the animation.
        assert_eq!(spoiler_work(true, true, false), (true, false));
        assert_eq!(spoiler_work(true, true, true), (true, false));
        // Played out: nothing is left running.
        assert_eq!(spoiler_work(true, false, false), (false, false));
    }

    /// A one-paragraph message as `utils::parse_rich_text` hands it to the label.
    fn inline(text: &str, marks: &[(&str, tdlib::enums::TextEntityType)]) -> utils::RichInline {
        let utf16 = |text: &str| text.encode_utf16().count() as i32;
        let entities = marks
            .iter()
            .map(|(needle, kind)| tdlib::types::TextEntity {
                offset: utf16(&text[..text.find(needle).unwrap()]),
                length: utf16(needle),
                r#type: kind.clone(),
            })
            .collect();
        let blocks = utils::parse_rich_text(&tdlib::types::FormattedText {
            text: text.to_owned(),
            entities,
        });
        match blocks.into_iter().next() {
            Some(utils::RichBlock::Paragraph(inline)) => inline,
            other => panic!("one paragraph expected, got {other:?}"),
        }
    }

    #[test]
    fn spoiler_and_code_below_a_link_take_the_tap() {
        use tdlib::enums::TextEntityType as E;
        // Characters that are longer in markup than on screen, and ones that
        // are longer in UTF-8 than in UTF-16, between the link and the rest.
        let text = "Gate & fence <map> 🗺: https://example.org/gate?a=1&b=2\nЁлка \"quoted\" it's <fine>.\nSpoiler: the code is 4711. Code: route.plan(day = 2) end";
        let rich = inline(
            text,
            &[
                ("https://example.org/gate?a=1&b=2", E::Url),
                ("the code is 4711.", E::Spoiler),
                ("route.plan(day = 2)", E::Code),
            ],
        );
        // The label lays out `plain`; a tap is a byte index into it.
        assert_eq!(rich.plain, text);
        let at = |needle: &str| text.find(needle).unwrap();
        let tap = |index, hidden, selectable| tap_at(&rich.markup, Some(&rich), hidden, selectable, index);
        let link = Some(Tap::OpenLink("https://example.org/gate?a=1&b=2".into()));

        let url = at("https://");
        assert_eq!(tap(url, true, false), link);
        assert_eq!(tap(url + 31, true, false), link);
        assert_eq!(tap(url - 1, true, false), None);
        assert_eq!(tap(at("Ёлка"), true, false), None);

        // Every byte of the hidden spoiler reveals it, with one tap.
        let spoiler = at("the code is 4711.");
        for index in spoiler..spoiler + "the code is 4711.".len() {
            assert_eq!(tap(index, true, false), Some(Tap::RevealSpoilers));
        }
        // Revealed, it is plain text.
        assert_eq!(tap(spoiler, false, false), None);
        assert_eq!(tap(spoiler - 1, true, false), None);

        let code = at("route.plan");
        for index in code..code + "route.plan(day = 2)".len() {
            assert_eq!(tap(index, true, false), Some(Tap::CopyCode("route.plan(day = 2)".into())));
        }
        assert_eq!(tap(code - 1, true, false), None);
        assert_eq!(tap(at(" end"), true, false), None);

        // "Select Text": the label opens its links itself.
        assert_eq!(tap(url, true, true), None);
        assert_eq!(tap(spoiler, true, true), Some(Tap::RevealSpoilers));
    }

    #[test]
    fn link_inside_a_hidden_spoiler_is_not_opened_before_the_reveal() {
        use tdlib::enums::TextEntityType as E;
        let text = "Above: https://a.example\nHidden: see https://b.example now";
        let rich = inline(
            text,
            &[
                ("https://a.example", E::Url),
                ("see https://b.example now", E::Spoiler),
                ("https://b.example", E::Url),
            ],
        );
        let inner = text.find("https://b").unwrap();
        assert_eq!(tap_at(&rich.markup, Some(&rich), true, false, inner), Some(Tap::RevealSpoilers));
        assert_eq!(
            tap_at(&rich.markup, Some(&rich), false, false, inner),
            Some(Tap::OpenLink("https://b.example".into()))
        );
        // The plain markup path (captions) has links only.
        assert_eq!(
            tap_at(&rich.markup, None, false, false, text.find("https://a").unwrap()),
            Some(Tap::OpenLink("https://a.example".into()))
        );
    }

    #[test]
    fn particle_count_is_bounded() {
        assert_eq!(spoiler_particle_count(1.0, 1.0), 4);
        assert_eq!(spoiler_particle_count(280.0, 20.0), 200);
        assert_eq!(spoiler_particle_count(2000.0, 2000.0), 256);
    }
}

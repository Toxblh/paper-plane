use std::cell::RefCell;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;

/// Size of a reactor avatar inside a chip.
const CHIP_AVATAR_SIZE: i32 = 18;
/// Free space around the chips (the cell padding of the flow box this widget
/// replaced), in pixels.
const CHIP_INSET: i32 = 3;
/// Gap between two chips, in both directions (two cell paddings and the
/// spacing of that flow box).
const CHIP_GAP: i32 = 8;
/// Gap between the chips and the message indicators trailing them.
const INDICATORS_GAP: i32 = 6;

/// Places boxes of `sizes` left to right, `gap` apart, wrapping to a new line
/// when the next one does not fit into `width` (a box wider than `width` gets a
/// line of its own). Returns the top-left corner of every box and the size of
/// the whole block.
fn flow_layout(sizes: &[(i32, i32)], width: i32, gap: i32) -> (Vec<(i32, i32)>, i32, i32) {
    let mut positions = Vec::with_capacity(sizes.len());
    let (mut x, mut y, mut line_height, mut block_width) = (0, 0, 0, 0);
    for &(item_width, item_height) in sizes {
        if x > 0 && x + item_width > width {
            y += line_height + gap;
            x = 0;
            line_height = 0;
        }
        positions.push((x, y));
        block_width = block_width.max(x + item_width);
        x += item_width + gap;
        line_height = line_height.max(item_height);
    }
    let block_height = if sizes.is_empty() { 0 } else { y + line_height };
    (positions, block_width, block_height)
}

mod chip_imp {
    use super::*;

    /// One reaction under a message. It looks like the button it replaced (the
    /// style sheet's `button.reaction-chip`), but carries no event controller:
    /// the message row routes clicks and long presses to it
    /// ([`MessageReactions::chip_for`]).
    #[derive(Debug, Default)]
    pub(crate) struct ReactionChip {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) reaction: glib::WeakRef<model::MessageReaction>,
        pub(super) reaction_type: RefCell<Option<tdlib::enums::ReactionType>>,
        /// The count label; `None` while the chip shows reactor avatars.
        pub(super) count: RefCell<Option<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ReactionChip {
        const NAME: &'static str = "PaplReactionChip";
        type Type = super::ReactionChip;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("button");
            klass.set_layout_manager_type::<gtk::BoxLayout>();
            klass.set_accessible_role(gtk::AccessibleRole::Button);
        }
    }

    impl ObjectImpl for ReactionChip {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_css_class("reaction-chip");
            if let Some(layout) = obj.layout_manager().and_downcast::<gtk::BoxLayout>() {
                layout.set_spacing(4);
            }
        }

        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ReactionChip {}
}

glib::wrapper! {
    pub(crate) struct ReactionChip(ObjectSubclass<chip_imp::ReactionChip>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ReactionChip {
    fn new(message: &model::Message, reaction: &model::MessageReaction) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.message.set(Some(message));
        imp.reaction.set(Some(reaction));

        let reaction_type = reaction.reaction_type_();
        imp.reaction_type.replace(Some(reaction_type.clone()));

        // The badge: a static Apple-style sticker for standard emoji (or a
        // one-shot animation when the user just added this reaction), the
        // animated sticker for custom emoji, or a star for paid reactions.
        let session = message.chat_().session_();
        let presentation = if reaction.take_should_animate() {
            ReactionPresentation::AnimatedOnce
        } else {
            ReactionPresentation::Static
        };
        reaction_icon_widget(reaction_type, &session, 18, presentation).set_parent(&obj);

        // Where TDLib reports who reacted (private chats, small groups) and
        // everyone fits, the chip shows the reactors' avatars instead of the
        // count, like the official clients.
        let senders = reaction.chip_senders();
        if senders.is_empty() {
            let count = gtk::Label::new(Some(&reaction.total_count().to_string()));
            count.set_parent(&obj);
            imp.count.replace(Some(count));
        } else {
            let avatars = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            avatars.add_css_class("reaction-chip-avatars");
            for sender in &senders {
                let (item, _, _) = crate::ui::session::content::message_menu_people::resolve_sender(
                    &session, sender,
                );
                let avatar = ui::Avatar::new();
                avatar.set_size(CHIP_AVATAR_SIZE);
                avatar.set_item(item);
                avatar.set_can_target(false);
                avatars.append(&avatar);
            }
            avatars.set_parent(&obj);
        }

        obj.update_classes(message, reaction);
        obj
    }

    fn update_classes(&self, message: &model::Message, reaction: &model::MessageReaction) {
        let is_paid = matches!(
            *self.imp().reaction_type.borrow(),
            Some(tdlib::enums::ReactionType::Paid)
        );
        let set = |class: &str, on: bool| {
            if on {
                self.add_css_class(class);
            } else {
                self.remove_css_class(class);
            }
        };
        set("chosen", reaction.is_chosen());
        set("paid", is_paid);
        // In Saved Messages reactions are tags (`messageReactions.are_tags`):
        // they get the tag look.
        set("tag", !is_paid && message.interaction_info().are_tags());
    }

    /// Whether this chip can show `reaction` as it is built: the same badge and
    /// a count on both.
    fn fits(&self, reaction: &model::MessageReaction) -> bool {
        let imp = self.imp();
        imp.count.borrow().is_some()
            && reaction.chip_senders().is_empty()
            && imp.reaction_type.borrow().as_ref().is_some_and(|shown| {
                model::reaction_type_key(shown)
                    == model::reaction_type_key(&reaction.reaction_type_())
            })
    }

    /// Shows `reaction` of `message` on a chip that [`Self::fits`] it. A row
    /// scrolling into view takes its chips over from the row it recycles:
    /// building a chip (its badge, its style) costs far more than a new count.
    fn rebind(&self, message: &model::Message, reaction: &model::MessageReaction) {
        let imp = self.imp();
        imp.message.set(Some(message));
        imp.reaction.set(Some(reaction));
        if let Some(count) = imp.count.borrow().as_ref() {
            count.set_label(&reaction.total_count().to_string());
        }
        self.unset_state_flags(gtk::StateFlags::ACTIVE);
        self.update_classes(message, reaction);
    }

    /// A primary click or tap: toggles the reaction. Paid reactions go through
    /// the star-accumulation API, behind a confirmation because they spend the
    /// user's Stars.
    pub(crate) fn activate_reaction(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let Some(reaction_type) = imp.reaction_type.borrow().clone() else {
            return;
        };
        if matches!(reaction_type, tdlib::enums::ReactionType::Paid) {
            confirm_paid_reaction(self, &message);
        } else {
            // The live type of the reaction object, as the button used to read.
            let reaction_type = imp
                .reaction
                .upgrade()
                .map_or(reaction_type, |reaction| reaction.reaction_type_());
            toggle_reaction(&message, reaction_type);
        }
    }

    /// A secondary click or long press: lists who left this reaction.
    pub(crate) fn show_reactors(&self) {
        let imp = self.imp();
        if let Some(message) = imp.message.upgrade() {
            crate::ui::session::content::message_menu_people::show_reactors(
                self,
                &message,
                imp.reaction_type.borrow().clone(),
            );
        }
    }

    /// Shows the chip as pressed while the pointer or finger is down on it.
    pub(crate) fn set_pressed(&self, pressed: bool) {
        if pressed {
            self.set_state_flags(gtk::StateFlags::ACTIVE, false);
        } else {
            self.unset_state_flags(gtk::StateFlags::ACTIVE);
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/reactions.ui")]
    pub(crate) struct MessageReactions {
        pub(super) message: glib::WeakRef<model::Message>,
        /// The chips, in the order of the message's reaction list.
        pub(super) chips: RefCell<Vec<ReactionChip>>,
        /// The message indicators (timestamp etc.) while they sit in the
        /// bottom trailing corner of the reaction row.
        pub(super) indicators: RefCell<Option<ui::MessageIndicators>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReactions {
        const NAME: &'static str = "PaplMessageReactions";
        type Type = super::MessageReactions;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageReactions {
        fn dispose(&self) {
            for chip in self.chips.take() {
                chip.unparent();
            }
            if let Some(indicators) = self.indicators.take() {
                indicators.unparent();
            }
        }
    }

    impl WidgetImpl for MessageReactions {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let sizes = self.chip_sizes();
            let (indicators_width, indicators_height) = self.indicators_size();
            let reserved = 2 * CHIP_INSET
                + if indicators_width > 0 {
                    INDICATORS_GAP + indicators_width
                } else {
                    0
                };
            let line: i32 = sizes.iter().map(|size| size.0).sum::<i32>()
                + CHIP_GAP * (sizes.len() as i32 - 1).max(0);

            if orientation == gtk::Orientation::Horizontal {
                let widest = sizes.iter().map(|size| size.0).max().unwrap_or(0);
                (widest + reserved, line + reserved, -1, -1)
            } else {
                let width = if for_size < 0 {
                    line
                } else {
                    (for_size - reserved).max(0)
                };
                let (_, _, block_height) = flow_layout(&sizes, width, CHIP_GAP);
                let height = (block_height + 2 * CHIP_INSET).max(indicators_height);
                (height, height, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let obj = self.obj();
            let rtl = obj.direction() == gtk::TextDirection::Rtl;
            let sizes = self.chip_sizes();
            let (indicators_width, indicators_height) = self.indicators_size();
            let reserved = 2 * CHIP_INSET
                + if indicators_width > 0 {
                    INDICATORS_GAP + indicators_width
                } else {
                    0
                };
            let flow_width = (width - reserved).max(0);
            let (positions, _, block_height) = flow_layout(&sizes, flow_width, CHIP_GAP);

            // The chips sit at the bottom of the row, like the indicators.
            let top = (height - block_height - 2 * CHIP_INSET).max(0) + CHIP_INSET;
            for ((chip, &(chip_width, chip_height)), &(x, y)) in
                self.chips.borrow().iter().zip(&sizes).zip(&positions)
            {
                // A chip never gets wider than the row: a long one is cut by
                // its own content instead of overflowing the card.
                let chip_width = chip_width.min(flow_width.max(1));
                let x = if rtl {
                    width - CHIP_INSET - x - chip_width
                } else {
                    CHIP_INSET + x
                };
                chip.size_allocate(
                    &gtk::Allocation::new(x, top + y, chip_width, chip_height),
                    -1,
                );
            }

            if let Some(indicators) = self.indicators.borrow().as_ref() {
                let x = if rtl { 0 } else { width - indicators_width };
                indicators.size_allocate(
                    &gtk::Allocation::new(
                        x,
                        height - indicators_height,
                        indicators_width,
                        indicators_height,
                    ),
                    -1,
                );
            }
        }
    }

    impl MessageReactions {
        /// The natural size of every chip.
        fn chip_sizes(&self) -> Vec<(i32, i32)> {
            self.chips
                .borrow()
                .iter()
                .map(|chip| {
                    let (_, natural) = chip.preferred_size();
                    (natural.width(), natural.height())
                })
                .collect()
        }

        /// The natural size of the hosted indicators, `(0, 0)` without them.
        fn indicators_size(&self) -> (i32, i32) {
            self.indicators
                .borrow()
                .as_ref()
                .map_or((0, 0), |indicators| {
                    let (_, natural) = indicators.preferred_size();
                    (natural.width(), natural.height())
                })
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageReactions(ObjectSubclass<imp::MessageReactions>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MessageReactions {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageReactions {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Shows the reactions of `message` (or none). The widget does not follow
    /// the reaction list itself: its bubble does, and forwards every change to
    /// [`Self::splice`], because the bubble also has to create this widget for
    /// the first reaction of a message.
    pub(crate) fn set_message(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        // A message that is gone reads as `None` here, with its chips still
        // shown (a recycled row whose chat was closed): nothing to do only
        // when there are no chips either.
        if imp.message.upgrade().as_ref() == message
            && (message.is_some() || imp.chips.borrow().is_empty())
        {
            return;
        }
        imp.message.set(message);

        let mut old_chips = imp.chips.take();
        if let Some(message) = message {
            let reactions = message.interaction_info().reactions();
            let mut previous: Option<ReactionChip> = None;
            let chips: Vec<ReactionChip> = (0..reactions.n_items())
                .filter_map(|index| reactions.item(index).and_downcast::<model::MessageReaction>())
                .map(|reaction| {
                    // A reaction that was just added plays its animation,
                    // which only a new chip starts.
                    let reusable = if reaction.should_animate() {
                        None
                    } else {
                        old_chips.iter().position(|chip| chip.fits(&reaction))
                    };
                    let chip = match reusable {
                        Some(index) => {
                            let chip = old_chips.remove(index);
                            chip.rebind(message, &reaction);
                            chip
                        }
                        None => ReactionChip::new(message, &reaction),
                    };
                    // Keeps the child order that of the reaction list.
                    if chip.parent().is_none()
                        || chip.prev_sibling() != previous.clone().and_upcast::<gtk::Widget>()
                    {
                        chip.insert_after(self, previous.as_ref());
                    }
                    previous = Some(chip.clone());
                    chip
                })
                .collect();
            imp.chips.replace(chips);
            self.queue_resize();
        }
        for chip in old_chips {
            chip.unparent();
        }
        self.set_visible(!imp.chips.borrow().is_empty());
    }

    /// Whether the chips shown are those of `message`.
    pub(crate) fn is_bound_to(&self, message: &model::Message) -> bool {
        self.imp().message.upgrade().as_ref() == Some(message)
    }

    /// Applies an `items-changed` of the bound message's reaction list.
    pub(crate) fn splice(&self, position: u32, removed: u32, added: u32) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let reactions = message.interaction_info().reactions();

        let new_chips: Vec<ReactionChip> = (position..position + added)
            .filter_map(|index| reactions.item(index).and_downcast::<model::MessageReaction>())
            .map(|reaction| ReactionChip::new(&message, &reaction))
            .collect();

        let old_chips: Vec<ReactionChip> = {
            let mut chips = imp.chips.borrow_mut();
            let start = (position as usize).min(chips.len());
            let end = (start + removed as usize).min(chips.len());
            chips.splice(start..end, new_chips.iter().cloned()).collect()
        };
        for chip in old_chips {
            chip.unparent();
        }
        for chip in &new_chips {
            chip.set_parent(self);
        }

        self.set_visible(!imp.chips.borrow().is_empty());
        self.queue_resize();
    }

    /// Hosts (or clears) the message indicators in the trailing slot of the reaction
    /// row, so the timestamp lands in the bottom-right corner alongside the reactions.
    pub(crate) fn set_indicators(&self, indicators: Option<&ui::MessageIndicators>) {
        let imp = self.imp();
        if imp.indicators.borrow().as_ref() == indicators {
            return;
        }
        if let Some(old) = imp.indicators.replace(indicators.cloned()) {
            old.unparent();
        }
        if let Some(indicators) = indicators {
            indicators.set_parent(self);
        }
        self.queue_resize();
    }

    /// The chip `target` (a widget picked under the pointer) belongs to.
    pub(crate) fn chip_for(target: &gtk::Widget) -> Option<ReactionChip> {
        target
            .clone()
            .downcast::<ReactionChip>()
            .ok()
            .or_else(|| utils::ancestor::<_, ReactionChip>(target))
    }
}

/// Whether `reaction_type` may be used in `chat`. A chat with unrestricted (`All`) or
/// not-yet-loaded reactions permits everything; a restricted chat permits only its set.
pub(crate) fn reaction_allowed(
    chat: &model::Chat,
    reaction_type: &tdlib::enums::ReactionType,
) -> bool {
    match chat.available_reactions() {
        Some(tdlib::enums::ChatAvailableReactions::Some(some)) => {
            let key = model::reaction_type_key(reaction_type);
            some.reactions
                .iter()
                .any(|allowed| model::reaction_type_key(allowed) == key)
        }
        _ => true,
    }
}

/// How a reaction's emoji is rendered.
#[derive(Clone, Copy)]
pub(crate) enum ReactionPresentation {
    /// The resting badge on a message: a still icon.
    Static,
    /// The reaction picker: a small looping animation, like tdesktop's selector.
    Animated,
    /// A just-added message chip: plays the emoji animation once, then settles to
    /// the still icon.
    AnimatedOnce,
    /// The emoji itself (Telegram's picture, or the font glyph) — for a small control (the hover quick-react button) that
    /// starts hidden, where a lazily-loaded sticker would render blank then soft. Only
    /// takes effect for standard Unicode-emoji reactions; a custom-emoji default still
    /// lazy-loads a sticker on the hover button (there is no font glyph for it).
    Glyph,
}

/// Builds the visual for a single reaction: the standard emoji rendered as an
/// Apple-style sticker (still or looping per `presentation`), the animated sticker
/// for custom emoji, or a star for paid reactions. `size` is the longer-side size of
/// the sticker, in pixels. Shared by the message chips, hover button, and picker bar.
pub(crate) fn reaction_icon_widget(
    reaction_type: tdlib::enums::ReactionType,
    session: &model::ClientStateSession,
    size: i32,
    presentation: ReactionPresentation,
) -> gtk::Widget {
    let custom_emoji_id = match reaction_type {
        tdlib::enums::ReactionType::Emoji(data) => {
            return match presentation {
                ReactionPresentation::Glyph => utils::telegram_emoji::widget(&data.emoji, size),
                _ => emoji_reaction_widget(data.emoji, session, size, presentation),
            };
        }
        tdlib::enums::ReactionType::Paid => {
            return utils::telegram_emoji::widget("⭐", size);
        }
        tdlib::enums::ReactionType::CustomEmoji(data) => data.custom_emoji_id,
    };

    let sticker: ui::Sticker = glib::Object::new();
    sticker.set_longer_side_size(size);

    let client_id = session.client_().id();
    utils::spawn(clone!(
        #[weak]
        sticker,
        #[weak]
        session,
        async move {
            if let Some(custom_emoji) =
                model::resolve_custom_emoji_sticker(client_id, custom_emoji_id).await
            {
                sticker.update_sticker(custom_emoji, true, session);
            }
        }
    ));

    sticker.upcast()
}

/// Builds the visual for a standard-emoji reaction: the emoji glyph as a
/// placeholder (shown instantly, avoiding an empty gap while resolving), swapped
/// for the reaction's Apple-style sticker once `getEmojiReaction` resolves. Per
/// `presentation`: the still `static_icon`, the looping `select_animation` (picker),
/// or a one-shot animation that settles back to the still icon (a just-added chip).
/// Falls back to the glyph if the emoji has no active reaction.
fn emoji_reaction_widget(
    emoji: String,
    session: &model::ClientStateSession,
    size: i32,
    presentation: ReactionPresentation,
) -> gtk::Widget {
    let bin = adw::Bin::builder()
        .child(&utils::telegram_emoji::widget(&emoji, size))
        .build();

    utils::spawn(clone!(
        #[weak]
        bin,
        #[weak]
        session,
        async move {
            let Some(reaction) = session.resolve_emoji_reaction(emoji).await else {
                return;
            };
            let sticker: ui::Sticker = glib::Object::new();
            sticker.set_longer_side_size(size);

            match presentation {
                // `Glyph` is handled before this function (returns a plain label), so it
                // never reaches here; render the still icon if it somehow does.
                ReactionPresentation::Static | ReactionPresentation::Glyph => {
                    sticker.update_sticker(reaction.static_icon.clone(), false, session);
                }
                ReactionPresentation::Animated => {
                    sticker.update_sticker(reaction.select_animation.clone(), true, session);
                }
                ReactionPresentation::AnimatedOnce => {
                    // Play the select animation once, then swap to the still icon so it
                    // doesn't replay when the chip scrolls back into view.
                    let static_icon = reaction.static_icon.clone();
                    sticker.connect_animation_finished(clone!(
                        #[weak]
                        session,
                        move |sticker| {
                            sticker.update_sticker(static_icon.clone(), false, session);
                        }
                    ));
                    sticker.update_sticker(reaction.select_animation.clone(), false, session);
                }
            }
            bin.set_child(Some(&sticker));
        }
    ));

    bin.upcast()
}

/// Toggles the current user's reaction of `reaction_type` on `message`: it is added
/// if not currently chosen, otherwise removed. The local reaction list is updated
/// optimistically so the chip appears/disappears immediately; the authoritative
/// server state replaces it when `updateMessageInteractionInfo` arrives.
pub(crate) fn toggle_reaction(message: &model::Message, reaction_type: tdlib::enums::ReactionType) {
    let now_chosen = message
        .interaction_info()
        .toggle_reaction_optimistic(&reaction_type);

    let chat = message.chat_();
    let client_id = chat.session_().client_().id();
    let chat_id = chat.id();
    let message_id = message.id();

    utils::spawn(async move {
        let result = if now_chosen {
            tdlib::functions::add_message_reaction(
                chat_id,
                message_id,
                reaction_type,
                false,
                true,
                client_id,
            )
            .await
        } else {
            tdlib::functions::remove_message_reaction(chat_id, message_id, reaction_type, client_id)
                .await
        };

        if let Err(e) = result {
            log::warn!("Failed to toggle a message reaction: {e:?}");
        }
    });
}

/// Reacts to `message` with the user's default ("favorite") reaction, as the
/// hover button does. Returns `false` when there is no default reaction or the
/// chat does not allow it, so the caller can fall back to another quick action.
pub(crate) fn react_with_default(message: &model::Message) -> bool {
    let chat = message.chat_();
    let Some(reaction) = chat.session_().default_reaction_type() else {
        return false;
    };
    if !reaction_allowed(&chat, &reaction.0) {
        return false;
    }
    toggle_reaction(message, reaction.0);
    true
}

/// Asks before sending one Star as a paid reaction to `message`, then adds it
/// with `addPendingPaidMessageReaction` and applies it right away with
/// `commitPendingPaidMessageReactions`.
pub(crate) fn confirm_paid_reaction(parent: &impl IsA<gtk::Widget>, message: &model::Message) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Send a Star?"))
        .body(gettext(
            "This reaction costs 1 Star from your balance and supports the author of the post.",
        ))
        .build();
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("send", &gettext("_Send ⭐ 1")),
    ]);
    dialog.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("send"));
    dialog.set_close_response("cancel");

    let parent = parent.clone().upcast::<gtk::Widget>();
    let message = message.clone();
    utils::spawn(async move {
        if dialog.choose_future(Some(&parent)).await != "send" {
            return;
        }
        let chat = message.chat_();
        let client_id = chat.session_().client_().id();
        let (chat_id, message_id) = (chat.id(), message.id());

        // `type: null` keeps the paid-reaction privacy the user chose before.
        let result = match tdlib::functions::add_pending_paid_message_reaction(
            chat_id, message_id, 1, None, client_id,
        )
        .await
        {
            Ok(()) => {
                tdlib::functions::commit_pending_paid_message_reactions(
                    chat_id, message_id, client_id,
                )
                .await
            }
            Err(e) => Err(e),
        };
        if let Err(e) = result {
            log::warn!("Failed to send a paid reaction: {}", e.message);
            utils::show_toast(&parent, gettext("Could not send the Star"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_that_fit_share_one_line() {
        let (positions, width, height) = flow_layout(&[(50, 24), (48, 24), (30, 24)], 300, 8);
        assert_eq!(positions, [(0, 0), (58, 0), (114, 0)]);
        assert_eq!((width, height), (144, 24));
    }

    #[test]
    fn chips_wrap_when_the_line_is_full() {
        // 50 + 8 + 48 = 106 fits into 110, the third chip does not.
        let (positions, width, height) = flow_layout(&[(50, 24), (48, 24), (30, 24)], 110, 8);
        assert_eq!(positions, [(0, 0), (58, 0), (0, 32)]);
        assert_eq!((width, height), (106, 56));
    }

    #[test]
    fn an_exact_fit_does_not_wrap() {
        let (positions, ..) = flow_layout(&[(50, 24), (50, 24)], 108, 8);
        assert_eq!(positions, [(0, 0), (58, 0)]);
    }

    #[test]
    fn a_chip_wider_than_the_row_gets_its_own_line() {
        let (positions, width, height) = flow_layout(&[(40, 24), (200, 24), (40, 24)], 100, 8);
        assert_eq!(positions, [(0, 0), (0, 32), (0, 64)]);
        assert_eq!((width, height), (200, 88));
    }

    #[test]
    fn lines_are_as_tall_as_their_tallest_chip() {
        let (positions, _, height) = flow_layout(&[(60, 24), (60, 30), (60, 24)], 130, 8);
        assert_eq!(positions, [(0, 0), (68, 0), (0, 38)]);
        assert_eq!(height, 62);
    }

    #[test]
    fn no_chips_take_no_space() {
        assert_eq!(flow_layout(&[], 100, 8), (Vec::new(), 0, 0));
    }
}

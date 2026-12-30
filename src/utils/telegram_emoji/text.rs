//! [`EmojiText`]: a `GtkLabel` or `GtkInscription` whose standard emoji are
//! drawn with Telegram's pictures.
//!
//! Both widgets are final and neither lets anything draw into its text, so the
//! text widget is wrapped: the wrapper reserves a square for each emoji with a
//! shape attribute on the child (the characters stay, so the text selects,
//! copies and ellipsizes as before) and draws the pictures over the squares
//! after the child. A text without emoji costs one scan of its bytes when it
//! changes and nothing when it is drawn.

use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::Cell16;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct EmojiText {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) visible_binding: RefCell<Option<glib::Binding>>,
        /// The emoji of the child's text that have a picture.
        pub(super) emoji: RefCell<Vec<(usize, usize, Cell16)>>,
        /// Side of the squares last reserved, in Pango units: the font may
        /// only be known once the widget is in a window.
        pub(super) side: Cell<i32>,
        /// Set while this widget changes the child's attributes itself.
        pub(super) updating: Cell<bool>,
        /// A layout equal to the one a `GtkInscription` keeps to itself, for
        /// the size it was made for.
        pub(super) mirror: RefCell<Option<(pango::Layout, i32, i32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmojiText {
        const NAME: &'static str = "PaplEmojiText";
        type Type = super::EmojiText;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for EmojiText {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("child")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.obj().set_child(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            self.obj().set_child(None);
        }
    }

    impl WidgetImpl for EmojiText {
        fn map(&self) {
            self.parent_map();
            // The squares follow the font, which a style class may have
            // changed since the text was set.
            if !self.emoji.borrow().is_empty()
                && let Some(child) = self.child.borrow().as_ref()
                && super::super::square_side(&child.pango_context()) != self.side.get()
            {
                self.obj().refresh();
            }
        }

        fn compute_expand(&self, hexpand: &mut bool, vexpand: &mut bool) {
            // The wrapper takes the room its text asks for.
            if let Some(child) = self.child.borrow().as_ref() {
                *hexpand = child.compute_expand(gtk::Orientation::Horizontal);
                *vexpand = child.compute_expand(gtk::Orientation::Vertical);
            }
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child
                .borrow()
                .as_ref()
                .map_or(gtk::SizeRequestMode::ConstantSize, |child| {
                    child.request_mode()
                })
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let child = self.child.borrow();
            let Some(child) = child.as_ref() else {
                return;
            };
            let emoji = self.emoji.borrow();
            if emoji.is_empty() {
                obj.snapshot_child(child, snapshot);
                return;
            }

            // Without the empty text-sized cairo node the text widget adds
            // for each shape attribute, which the GPU renderers would upload
            // again in every frame.
            let own = gtk::Snapshot::new();
            obj.snapshot_child(child, &own);
            if let Some(node) = own
                .to_node()
                .and_then(crate::utils::render_node::without_empty_cairo_nodes)
            {
                snapshot.append_node(node);
            }

            let origin = child
                .compute_bounds(&*obj)
                .map(|bounds| (bounds.x(), bounds.y()))
                .unwrap_or_default();
            if let Some(label) = child.downcast_ref::<gtk::Label>() {
                let (x, y) = label.layout_offsets();
                super::super::snapshot_layout(
                    snapshot,
                    &label.layout(),
                    (origin.0 + x as f32, origin.1 + y as f32),
                    &emoji,
                    &*obj,
                );
            } else if let Some(inscription) = child.downcast_ref::<gtk::Inscription>() {
                let (layout, y) = obj.inscription_layout(inscription);
                snapshot.push_clip(&gtk::graphene::Rect::new(
                    origin.0,
                    origin.1,
                    child.width() as f32,
                    child.height() as f32,
                ));
                super::super::snapshot_layout(
                    snapshot,
                    &layout,
                    (origin.0, origin.1 + y),
                    &emoji,
                    &*obj,
                );
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct EmojiText(ObjectSubclass<imp::EmojiText>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EmojiText {
    /// Wraps `child`, a `GtkLabel` or a `GtkInscription`.
    pub(crate) fn new(child: &impl IsA<gtk::Widget>) -> Self {
        glib::Object::builder().property("child", child).build()
    }

    pub(crate) fn set_child(&self, child: Option<gtk::Widget>) {
        let imp = self.imp();
        if *imp.child.borrow() == child {
            return;
        }
        if let Some(old) = imp.child.take() {
            for handler in imp.handlers.take() {
                old.disconnect(handler);
            }
            if let Some(binding) = imp.visible_binding.take() {
                binding.unbind();
            }
            old.unparent();
        }
        imp.emoji.borrow_mut().clear();
        imp.mirror.take();
        if let Some(child) = &child {
            child.set_parent(self);
            // A hidden text must not leave a visible, empty wrapper behind:
            // a box would still give it its spacing.
            imp.visible_binding.replace(Some(
                child
                    .bind_property("visible", self, "visible")
                    .sync_create()
                    .build(),
            ));
            let text_property = if child.is::<gtk::Inscription>() {
                "text"
            } else {
                "label"
            };
            // "attributes": something else replaced the list the squares are in.
            let handlers = [text_property, "attributes"]
                .into_iter()
                .map(|property| {
                    child.connect_notify_local(
                        Some(property),
                        glib::clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |_, _| {
                                if !obj.imp().updating.get() {
                                    obj.refresh();
                                }
                            }
                        ),
                    )
                })
                .collect();
            imp.handlers.replace(handlers);
        }
        imp.child.replace(child);
        self.refresh();
        self.notify("child");
    }

    /// Finds the emoji of the child's text and reserves their squares.
    fn refresh(&self) {
        let imp = self.imp();
        let Some(child) = imp.child.borrow().clone() else {
            return;
        };
        let label = child.downcast_ref::<gtk::Label>();
        let inscription = child.downcast_ref::<gtk::Inscription>();
        let text = match (label, inscription) {
            (Some(label), _) => label.text(),
            (_, Some(inscription)) => inscription.text().unwrap_or_default(),
            _ => return,
        };
        let emoji = if super::enabled() {
            super::find_in_text(&text)
        } else {
            Vec::new()
        };
        // Most texts have no emoji and had none: nothing to change.
        if emoji.is_empty() && imp.emoji.borrow().is_empty() {
            return;
        }

        let attrs = match (label, inscription) {
            (Some(label), _) => label.attributes(),
            (_, Some(inscription)) => inscription.attributes(),
            _ => None,
        };
        // What others set stays; the squares of the previous text go.
        let attrs = attrs.map_or_else(pango::AttrList::new, |attrs| {
            let attrs = attrs.copy().unwrap_or_default();
            let _old_squares = attrs.filter(|attr| attr.type_() == pango::AttrType::Shape);
            attrs
        });
        let context = child.pango_context();
        super::reserve(&attrs, &context, &text, &emoji, 1.0);
        imp.side.set(super::square_side(&context));

        imp.updating.set(true);
        match (label, inscription) {
            (Some(label), _) => label.set_attributes(Some(&attrs)),
            (_, Some(inscription)) => inscription.set_attributes(Some(&attrs)),
            _ => {}
        }
        imp.updating.set(false);

        imp.emoji.replace(emoji);
        imp.mirror.take();
        self.queue_draw();
    }

    /// The layout `inscription` draws, which it does not give out, and where
    /// it puts it vertically: the same text, attributes, wrapping and
    /// ellipsis in the same size (`gtk_inscription_allocate()` and
    /// `gtk_inscription_get_layout_location()`). The text starts at the left
    /// edge whenever the layout has a width, as it has here.
    fn inscription_layout(&self, inscription: &gtk::Inscription) -> (pango::Layout, f32) {
        let imp = self.imp();
        let (width, height) = (inscription.width(), inscription.height());
        let cached = imp
            .mirror
            .borrow()
            .as_ref()
            .filter(|(_, w, h)| (*w, *h) == (width, height))
            .map(|(layout, ..)| layout.clone());
        let layout = cached.unwrap_or_else(|| {
            let layout = inscription.create_pango_layout(inscription.text().as_deref());
            layout.set_attributes(inscription.attributes().as_ref());
            layout.set_wrap(inscription.wrap_mode());
            layout.set_width(width * pango::SCALE);
            let ellipsize = match inscription.text_overflow() {
                gtk::InscriptionOverflow::EllipsizeStart => pango::EllipsizeMode::Start,
                gtk::InscriptionOverflow::EllipsizeMiddle => pango::EllipsizeMode::Middle,
                gtk::InscriptionOverflow::EllipsizeEnd => pango::EllipsizeMode::End,
                _ => pango::EllipsizeMode::None,
            };
            layout.set_ellipsize(ellipsize);
            if ellipsize != pango::EllipsizeMode::None {
                layout.set_height(height * pango::SCALE);
            }
            imp.mirror.replace(Some((layout.clone(), width, height)));
            layout
        });

        let baseline = inscription.baseline();
        let y = if baseline != -1 {
            (baseline - layout.baseline() / pango::SCALE) as f32
        } else if layout.is_ellipsized() {
            0.0
        } else {
            let (_, logical) = layout.pixel_extents();
            ((height - logical.height()) as f32 * inscription.yalign())
                .floor()
                .max(0.0)
        };
        (layout, y)
    }
}

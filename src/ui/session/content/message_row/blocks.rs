//! Builders for block-level message text: code blocks (`Pre`/`PreCode`) and block
//! quotes, rendered as real widgets between the bubble's text paragraphs
//! (tdesktop-style).

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;

/// Total visual lines an expandable quote is capped to while collapsed (tdesktop
/// collapses quotes to three lines).
const COLLAPSED_QUOTE_LINES: i32 = 3;

/// The widget for one parsed [`utils::RichBlock`].
pub(super) fn block_widget(
    block: utils::RichBlock,
    session: &model::ClientStateSession,
    spoiler_key: (i64, i64),
) -> gtk::Widget {
    match block {
        utils::RichBlock::Paragraph(inline) => {
            let label = ui::MessageLabel::new();
            label.set_rich(inline, Some(session.clone()), Some(spoiler_key));
            label.upcast()
        }
        utils::RichBlock::Code { code, language } => code_block(&code, &language),
        utils::RichBlock::Quote { inline, expandable } => {
            quote_block(inline, expandable, session, spoiler_key)
        }
        utils::RichBlock::Photo { photo, caption } => {
            photo_block(*photo, caption, session, spoiler_key)
        }
        utils::RichBlock::Divider => gtk::Separator::builder()
            .css_classes(["rich-divider"])
            .build()
            .upcast(),
    }
}

/// A photo embedded in a rich message. The file download starts only while the
/// widget is mapped (off-screen rows must do zero work) and its result is
/// dropped when unmapped; once decoded, the texture stays.
fn photo_block(
    photo: tdlib::types::Photo,
    caption: utils::RichInline,
    session: &model::ClientStateSession,
    spoiler_key: (i64, i64),
) -> gtk::Widget {
    use std::cell::Cell;
    use std::cell::RefCell;
    use std::rc::Rc;

    use utils::texture_cache;
    use utils::texture_cache::Pool;
    use utils::texture_cache::TextureKey;

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .css_classes(["rich-photo"])
        .build();

    let best = photo
        .sizes
        .iter()
        .max_by_key(|size| i64::from(size.width) * i64::from(size.height));

    if let Some(size) = best {
        // MediaPicture caps its own height and keeps the aspect ratio, so the
        // photo shrinks with a narrow bubble instead of forcing an allocation
        // wider than the row can give it.
        let picture = ui::MediaPicture::new();
        let aspect_ratio = f64::from(size.width.max(1)) / f64::from(size.height.max(1));
        picture.set_aspect_ratio(aspect_ratio);
        picture.set_halign(gtk::Align::Fill);

        let demand = Rc::new(Cell::new(false));
        let loaded = Rc::new(Cell::new(false));
        // Keeps the file wanted while its download is in flight; dropped on
        // unmap, which lets a still-queued download be cancelled.
        let hold = Rc::new(RefCell::new(None::<utils::Defer>));
        let session = session.clone();

        picture.connect_map(clone!(
            #[strong]
            demand,
            #[strong]
            loaded,
            #[strong]
            hold,
            #[strong]
            session,
            move |picture| {
                if loaded.get() {
                    return;
                }
                demand.set(true);

                // The stored size and the decode follow the pixels the cell
                // shows, not the largest size there is.
                let (viewport_width, _) = texture_cache::viewport_size(picture);
                let target = texture_cache::to_pixels(
                    ui::MediaPicture::natural_size(aspect_ratio, f64::from(viewport_width)),
                    texture_cache::pixel_scale(picture),
                );
                let Some(size) = utils::pick_photo_size(&photo.sizes, target) else {
                    return;
                };
                let file_id = size.photo.id;
                let key = TextureKey::new(session.client_().id(), file_id, target);
                if let Some(texture) = texture_cache::cached(Pool::Media, &key) {
                    loaded.set(true);
                    picture.set_paintable(Some(&texture));
                    return;
                }
                if picture.paintable().is_none()
                    && let Some(texture) = photo
                        .minithumbnail
                        .as_ref()
                        .and_then(texture_cache::minithumbnail)
                {
                    picture.set_paintable(Some(&texture));
                }

                hold.replace(Some(session.hold_download(file_id)));
                let picture = picture.clone();
                let session = session.clone();
                let demand = demand.clone();
                let loaded = loaded.clone();
                let hold = hold.clone();
                let (content_chat_id, content_message_id) = spoiler_key;
                utils::spawn(async move {
                    // TDLib only registers the files inside a rich message (and
                    // web page content generally) once the content is opened;
                    // without this the photo download would stall at 0 bytes.
                    let _ = tdlib::functions::open_message_content(
                        content_chat_id,
                        content_message_id,
                        session.client_().id(),
                    )
                    .await;
                    let result = session
                        .download_held_file(file_id, model::ClientStateSession::PRIORITY_VISIBLE)
                        .await;
                    // Unmapped while the bytes were in flight: the row is off
                    // screen again, nothing to paint into (and the request
                    // may have been cancelled on purpose).
                    if !demand.get() {
                        return;
                    }
                    hold.take();
                    let path = match result {
                        Ok(file) if file.local.is_downloading_completed => file.local.path,
                        Ok(_) | Err(_) => {
                            log::warn!("Rich photo {file_id} download failed");
                            return;
                        }
                    };
                    // Decoded on a worker thread, at the size of the cell.
                    let texture = texture_cache::load(Pool::Media, key, path).await;
                    if !demand.get() {
                        return;
                    }
                    if let Some(texture) = texture {
                        loaded.set(true);
                        picture.set_paintable(Some(&texture));
                    }
                });
            }
        ));
        picture.connect_unmap(clone!(
            #[strong]
            demand,
            #[strong]
            hold,
            move |_| {
                demand.set(false);
                hold.take();
            }
        ));
        root.append(&picture);
    }

    if !caption.plain.trim().is_empty() {
        let label = ui::MessageLabel::new();
        label.set_rich(caption, Some(session.clone()), Some(spoiler_key));
        root.append(&label);
    }

    root.upcast()
}

/// A tinted, rounded code block: a header with the language name and a copy
/// button, and the code, syntax-highlighted when the language is known.
fn code_block(code: &str, language: &str) -> gtk::Widget {
    use std::cell::Cell;
    use std::cell::RefCell;
    use std::rc::Rc;

    use utils::syntax_highlight;

    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["code-block"])
        .build();

    let syntax = syntax_highlight::language(language);

    let header = gtk::Box::builder()
        .spacing(6)
        .css_classes(["code-header"])
        .build();
    // The canonical name when known ("C++" for `cpp`), else the tag as sent;
    // a block without a language still names itself, so the header is never
    // an empty band with a lone button.
    let language_name = syntax.map_or(language.trim(), |syntax| syntax.name);
    let language_label = gtk::Label::builder()
        .label(if language_name.is_empty() {
            gettext("Code")
        } else {
            language_name.to_string()
        })
        .xalign(0.0)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .single_line_mode(true)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(["code-language"])
        .build();
    header.append(&language_label);

    let copy_button = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(gettext("Copy code"))
        .valign(gtk::Align::Center)
        .css_classes(["flat", "code-copy"])
        .build();
    let code_owned = code.to_string();
    copy_button.connect_clicked(move |button| {
        button.clipboard().set_text(&code_owned);
        utils::show_toast(button, gettext("Code copied to clipboard"));
    });
    header.append(&copy_button);
    root.append(&header);

    let code_label = gtk::Label::builder()
        .label(code)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        // Selectable only through "Select Text" in the message menu.
        .selectable(false)
        .css_classes(["code-text", super::label::SELECTABLE_TEXT_CLASS])
        .build();
    root.append(&code_label);

    let Some(syntax) = syntax else {
        return root.upcast();
    };
    let tokens = syntax_highlight::tokenize(code, syntax);
    if tokens.is_empty() {
        return root.upcast();
    }

    // The colours depend on the colour scheme. Following it is per-row work:
    // the scheme is watched only while the block is mapped, and re-read on map.
    let tokens = Rc::new(tokens);
    let applied_dark = Rc::new(Cell::new(None::<bool>));
    let apply = {
        let applied_dark = applied_dark.clone();
        move |label: &gtk::Label| {
            let dark = adw::StyleManager::default().is_dark();
            if applied_dark.replace(Some(dark)) != Some(dark) {
                label.set_attributes(Some(&highlight_attributes(&tokens, dark)));
            }
        }
    };
    let handler = Rc::new(RefCell::new(None::<glib::SignalHandlerId>));
    code_label.connect_map(clone!(
        #[strong]
        handler,
        #[strong]
        apply,
        move |label| {
            apply(label);
            let id = adw::StyleManager::default().connect_dark_notify(clone!(
                #[weak]
                label,
                #[strong]
                apply,
                move |_| apply(&label)
            ));
            if let Some(old) = handler.replace(Some(id)) {
                adw::StyleManager::default().disconnect(old);
            }
        }
    ));
    code_label.connect_unmap(move |_| {
        if let Some(id) = handler.take() {
            adw::StyleManager::default().disconnect(id);
        }
    });

    root.upcast()
}

/// Pango foreground attributes for highlighted `tokens` (byte ranges of the
/// label text).
fn highlight_attributes(tokens: &[utils::syntax_highlight::Token], dark: bool) -> pango::AttrList {
    use utils::syntax_highlight::TokenKind;

    let attributes = pango::AttrList::new();
    for token in tokens {
        let color = token.kind.color(dark);
        let channel = |shift: u32| (((color >> shift) & 0xff) * 0x101) as u16;
        let mut attribute = pango::AttrColor::new_foreground(channel(16), channel(8), channel(0));
        attribute.set_start_index(token.range.start as u32);
        attribute.set_end_index(token.range.end as u32);
        attributes.insert(attribute);

        if token.kind == TokenKind::Comment {
            let mut attribute = pango::AttrInt::new_style(pango::Style::Italic);
            attribute.set_start_index(token.range.start as u32);
            attribute.set_end_index(token.range.end as u32);
            attributes.insert(attribute);
        }
    }
    attributes
}

/// An accent-tinted block quote with a leading bar; expandable quotes collapse to
/// [`COLLAPSED_QUOTE_LINES`] total lines behind a [`HeightClamp`] and toggle on click.
fn quote_block(
    inline: utils::RichInline,
    expandable: bool,
    session: &model::ClientStateSession,
    spoiler_key: (i64, i64),
) -> gtk::Widget {
    let root = gtk::Box::builder()
        .spacing(8)
        .css_classes(["quote-block"])
        .build();

    let bar = gtk::Box::builder().css_classes(["quote-bar"]).build();
    root.append(&bar);

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .build();
    let label = ui::MessageLabel::new();
    label.set_rich(inline, Some(session.clone()), Some(spoiler_key));

    if !expandable {
        content.append(&label);
        root.append(&content);
        return root.upcast();
    }

    // The collapsed height: three text lines, from the label's font metrics.
    let metrics = label.pango_context().metrics(None, None);
    let line_height = (metrics.ascent() + metrics.descent()) / pango::SCALE;
    let collapsed_height = line_height * COLLAPSED_QUOTE_LINES;

    let clamp = HeightClamp::new(&label);
    clamp.set_max_height(collapsed_height);
    content.append(&clamp);

    let chevron = gtk::Image::builder()
        .icon_name("go-down-symbolic")
        .pixel_size(12)
        .halign(gtk::Align::End)
        .css_classes(["quote-chevron"])
        .build();
    content.append(&chevron);
    root.append(&content);

    // Short quotes have nothing to expand: drop the clamp and the chevron once the
    // label has a layout to count lines on.
    label.connect_map(clone!(
        #[weak]
        clamp,
        #[weak]
        chevron,
        move |label| {
            let label = label.clone();
            let clamp = clamp.clone();
            let chevron = chevron.clone();
            glib::idle_add_local_once(move || {
                if label.line_count() <= COLLAPSED_QUOTE_LINES {
                    clamp.set_max_height(-1);
                    chevron.set_visible(false);
                }
            });
        }
    ));

    let expanded = std::cell::Cell::new(false);
    let gesture = gtk::GestureClick::new();
    gesture.connect_released(clone!(
        #[weak]
        clamp,
        #[weak]
        chevron,
        move |gesture, _, _, _| {
            if !chevron.is_visible() {
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let now_expanded = !expanded.get();
            expanded.set(now_expanded);
            clamp.set_max_height(if now_expanded { -1 } else { collapsed_height });
            chevron.set_icon_name(Some(if now_expanded {
                "go-up-symbolic"
            } else {
                "go-down-symbolic"
            }));
        }
    ));
    root.add_controller(gesture);

    root.upcast()
}

mod imp_clamp {
    use super::*;

    /// Clamps its single child's height to `max_height` pixels (child overflow is
    /// clipped); `-1` removes the clamp. Used to collapse expandable quotes to a fixed
    /// number of text lines — `gtk::Label`'s own `lines` limit is per paragraph, so it
    /// cannot cap multi-paragraph quotes.
    #[derive(Debug, Default)]
    pub(crate) struct HeightClamp {
        pub(super) child: glib::WeakRef<gtk::Widget>,
        pub(super) max_height: std::cell::Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HeightClamp {
        const NAME: &'static str = "PaplHeightClamp";
        type Type = super::HeightClamp;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for HeightClamp {
        fn dispose(&self) {
            if let Some(child) = self.child.upgrade() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for HeightClamp {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.upgrade() else {
                return (0, 0, -1, -1);
            };
            let (min, nat, min_baseline, nat_baseline) = child.measure(orientation, for_size);
            let max = self.max_height.get();
            if orientation == gtk::Orientation::Vertical && max >= 0 {
                (min.min(max), nat.min(max), -1, -1)
            } else {
                (min, nat, min_baseline, nat_baseline)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.child.upgrade() else {
                return;
            };
            // Give the child its full natural height for this width; anything beyond
            // our own (clamped) height is clipped by `overflow: hidden`.
            let (_, natural, ..) = child.measure(gtk::Orientation::Vertical, width);
            child.allocate(width, natural.max(height), baseline, None);
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }
    }
}

glib::wrapper! {
    pub(crate) struct HeightClamp(ObjectSubclass<imp_clamp::HeightClamp>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl HeightClamp {
    fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let obj: Self = glib::Object::new();
        obj.set_overflow(gtk::Overflow::Hidden);
        child.as_ref().set_parent(&obj);
        obj.imp().child.set(Some(child.as_ref()));
        obj
    }

    fn set_max_height(&self, max_height: i32) {
        self.imp().max_height.set(max_height);
        self.queue_resize();
    }
}

//! Native Instant View reader.
//!
//! [`open`] asks TDLib for the instant view of a URL (`getWebPageInstantView`)
//! and renders its `pageBlock*` tree with plain GTK widgets inside a dialog;
//! there is no web view. Every `PageBlock` variant of the schema has its own
//! arm in [`Page::block`], so a TDLib upgrade that adds block types fails to
//! compile here. Links to other cached pages and related articles are pushed
//! as further pages of the same dialog.
//!
//! Reference: Android `ArticleViewer`, iOS `InstantPageUI` (layout per block).

pub(crate) mod media;
mod rich_text;
mod table;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use tdlib::enums::PageBlock;
use tdlib::enums::RichText;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

thread_local! {
    /// The reader's font choice, kept for the lifetime of the application.
    static SERIF: Cell<bool> = const { Cell::new(false) };
}

/// Opens the Instant View of `url` over the session's window. When TDLib has
/// no instant view for the page, the link is opened in the browser instead.
pub(crate) fn open(session: &ui::Session, url: &str) {
    let Some(model) = session.model() else {
        return;
    };
    let view = adw::NavigationView::new();
    view.add_css_class("instant-view");
    if SERIF.get() {
        view.add_css_class("serif");
    }
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    let dialog = adw::Dialog::builder()
        .child(&toasts)
        .content_width(780)
        // Taller than any window: the dialog takes the full height.
        .content_height(4000)
        .build();

    let host = Rc::new(Host {
        session: model,
        ui_session: session.downgrade(),
        view: view.downgrade(),
        toasts: toasts.downgrade(),
        dialog: dialog.downgrade(),
    });
    host.push(url);
    dialog.present(Some(session));
}

/// What all pages of one reader dialog share.
struct Host {
    session: model::ClientStateSession,
    ui_session: glib::WeakRef<ui::Session>,
    view: glib::WeakRef<adw::NavigationView>,
    toasts: glib::WeakRef<adw::ToastOverlay>,
    dialog: glib::WeakRef<adw::Dialog>,
}

impl Host {
    fn toast(&self, text: &str) {
        if let Some(toasts) = self.toasts.upgrade() {
            toasts.add_toast(adw::Toast::builder().title(text).use_markup(false).timeout(3).build());
        }
    }

    fn close(&self) {
        if let Some(dialog) = self.dialog.upgrade() {
            dialog.close();
        }
    }

    /// Hands `url` to the default browser.
    fn launch(&self, url: &str) {
        let window = self
            .ui_session
            .upgrade()
            .and_then(|session| session.root())
            .and_downcast::<gtk::Window>();
        let url = url.to_owned();
        gtk::UriLauncher::new(&url).launch(
            window.as_ref(),
            gio::Cancellable::NONE,
            move |result| {
                if let Err(e) = result {
                    log::warn!("Failed to open {url}: {e}");
                }
            },
        );
    }

    /// Pushes the reader page of `url` and starts loading it.
    fn push(self: &Rc<Self>, url: &str) {
        let Some(view) = self.view.upgrade() else {
            return;
        };
        let (page, navigation_page) = Page::new(self, url);
        view.push(&navigation_page);
        page.load();
    }
}

/// One article.
struct Page {
    host: Rc<Host>,
    url: String,
    /// The page widget; it owns this struct (see [`Page::new`]).
    navigation_page: glib::WeakRef<adw::NavigationPage>,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    scrolled: gtk::ScrolledWindow,
    content: gtk::Box,
    /// Widgets holding the anchors and references of the page, by name.
    anchors: RefCell<HashMap<String, glib::WeakRef<gtk::Widget>>>,
    /// Plain text of the first author block, for the footer.
    author: RefCell<String>,
    /// Plain text of the page title.
    page_title: RefCell<String>,
}

impl Page {
    fn new(host: &Rc<Host>, url: &str) -> (Rc<Self>, adw::NavigationPage) {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .margin_top(24)
            .margin_bottom(36)
            .margin_start(18)
            .margin_end(18)
            .build();
        let clamp = adw::Clamp::builder()
            .maximum_size(680)
            .tightening_threshold(560)
            .child(&content)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();

        let stack = gtk::Stack::new();
        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .width_request(32)
            .height_request(32)
            .build();
        stack.add_named(&spinner, Some("loading"));
        stack.add_named(&scrolled, Some("page"));

        let title = adw::WindowTitle::new(&gettext("Instant View"), &host_of(url));
        let header = adw::HeaderBar::builder().title_widget(&title).build();

        let menu = gio::Menu::new();
        menu.append(Some(&gettext("Open _Original")), Some("iv.open-original"));
        menu.append(Some(&gettext("_Copy Link")), Some("iv.copy-link"));
        menu.append(Some(&gettext("_Serif Font")), Some("iv.serif"));
        let menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("Page Menu"))
            .menu_model(&menu)
            .build();
        header.pack_end(&menu_button);

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&header);
        toolbar_view.set_content(Some(&stack));
        let navigation_page = adw::NavigationPage::new(&toolbar_view, &gettext("Instant View"));

        let page = Rc::new(Self {
            host: host.clone(),
            url: url.to_owned(),
            navigation_page: navigation_page.downgrade(),
            title,
            stack,
            scrolled,
            content,
            anchors: Default::default(),
            author: Default::default(),
            page_title: Default::default(),
        });
        page.install_actions(&navigation_page);
        // The widget keeps its state alive: this handler owns the `Rc` and is
        // dropped with the page, while everything else holds weak references.
        let keep_alive = page.clone();
        navigation_page.connect_destroy(move |_| {
            let _ = &keep_alive;
        });
        (page, navigation_page)
    }

    fn install_actions(self: &Rc<Self>, navigation_page: &adw::NavigationPage) {
        let group = gio::SimpleActionGroup::new();

        let open_original = gio::SimpleAction::new("open-original", None);
        let weak = Rc::downgrade(self);
        open_original.connect_activate(move |_, _| {
            if let Some(page) = weak.upgrade() {
                page.host.launch(&page.url);
            }
        });
        group.add_action(&open_original);

        let copy_link = gio::SimpleAction::new("copy-link", None);
        let weak = Rc::downgrade(self);
        copy_link.connect_activate(move |_, _| {
            if let Some(page) = weak.upgrade() {
                page.content.clipboard().set_text(&page.url);
                page.host.toast(&gettext("Link copied"));
            }
        });
        group.add_action(&copy_link);

        let serif = gio::SimpleAction::new_stateful("serif", None, &SERIF.get().to_variant());
        let weak = Rc::downgrade(self);
        serif.connect_activate(move |action, _| {
            let enabled = !SERIF.get();
            SERIF.set(enabled);
            action.set_state(&enabled.to_variant());
            if let Some(view) = weak.upgrade().and_then(|page| page.host.view.upgrade()) {
                if enabled {
                    view.add_css_class("serif");
                } else {
                    view.remove_css_class("serif");
                }
            }
        });
        group.add_action(&serif);

        navigation_page.insert_action_group("iv", Some(&group));
    }

    fn load(self: &Rc<Self>) {
        let client_id = self.host.session.client_().id();
        let url = self.url.clone();
        let weak = Rc::downgrade(self);
        utils::spawn(async move {
            let result = tdlib::functions::get_web_page_instant_view(url, false, client_id).await;
            let Some(page) = weak.upgrade() else {
                return;
            };
            match result {
                Ok(tdlib::enums::WebPageInstantView::WebPageInstantView(instant_view)) => {
                    page.show(&instant_view)
                }
                Err(e) => {
                    log::debug!("No instant view for {}: {e:?}", page.url);
                    page.fail();
                }
            }
        });
    }

    /// No instant view: the browser takes over, and a page that would stay
    /// empty leaves the dialog.
    fn fail(&self) {
        self.host.launch(&self.url);
        let Some(view) = self.host.view.upgrade() else {
            return;
        };
        if view.navigation_stack().n_items() > 1 {
            view.pop();
        } else {
            self.host.close();
        }
    }

    fn show(self: &Rc<Self>, instant_view: &tdlib::types::WebPageInstantView) {
        for block in &instant_view.blocks {
            if let Some(widget) = self.block(block) {
                self.content.append(&widget);
            }
        }
        self.content.append(&self.footer(instant_view));

        if instant_view.is_rtl {
            set_direction_recursive(self.content.upcast_ref(), gtk::TextDirection::Rtl);
        }

        let page_title = self.page_title.borrow().clone();
        if !page_title.is_empty() {
            self.title.set_title(&page_title);
            if let Some(navigation_page) = self.navigation_page.upgrade() {
                navigation_page.set_title(&page_title);
            }
        }
        self.stack.set_visible_child_name("page");
    }

    /// The closing line: author, view count and the way back to the site.
    fn footer(self: &Rc<Self>, instant_view: &tdlib::types::WebPageInstantView) -> gtk::Widget {
        let footer = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_top(12)
            .build();
        footer.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

        let mut parts = Vec::new();
        let author = self.author.borrow().clone();
        if !author.is_empty() {
            parts.push(author);
        }
        if instant_view.view_count > 0 {
            parts.push(ngettext_f(
                "{count} view",
                "{count} views",
                instant_view.view_count as u32,
                &[("count", &instant_view.view_count.to_string())],
            ));
        }
        if !instant_view.is_full {
            parts.push(gettext("Partial page"));
        }
        if !parts.is_empty() {
            let label = gtk::Label::builder()
                .label(parts.join(" · "))
                .wrap(true)
                .xalign(0.0)
                .build();
            label.add_css_class("dim-label");
            label.add_css_class("caption");
            footer.append(&label);
        }

        let open = gtk::Button::builder()
            .label(gettext("Open Original"))
            .halign(gtk::Align::Start)
            .action_name("iv.open-original")
            .build();
        open.add_css_class("flat");
        footer.append(&open);
        footer.upcast()
    }

    // --- Text ---

    /// A wrapping label for a rich text; registers the anchors it defines.
    fn label(self: &Rc<Self>, text: &RichText, css_classes: &[&str]) -> gtk::Label {
        let label = self.markup_label(&rich_text::to_markup(text), css_classes);
        self.register_anchors(text, label.upcast_ref());
        label
    }

    fn markup_label(self: &Rc<Self>, markup: &str, css_classes: &[&str]) -> gtk::Label {
        let label = gtk::Label::builder()
            .use_markup(true)
            .label(markup)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .selectable(true)
            .build();
        label.add_css_class("iv-text");
        // A finger drag starting on text with a link must scroll the page.
        crate::ui::session::content::passive_links::install(&label);
        for class in css_classes {
            label.add_css_class(class);
        }
        let weak = Rc::downgrade(self);
        label.connect_activate_link(move |_, uri| {
            if let Some(page) = weak.upgrade() {
                page.activate_link(uri);
            }
            glib::Propagation::Stop
        });
        label
    }

    fn register_anchors(&self, text: &RichText, widget: &gtk::Widget) {
        for name in rich_text::anchors(text) {
            self.anchors.borrow_mut().insert(name, widget.downgrade());
        }
    }

    fn activate_link(self: &Rc<Self>, uri: &str) {
        if let Some(name) = uri
            .strip_prefix(rich_text::ANCHOR_SCHEME)
            .or_else(|| uri.strip_prefix(rich_text::REFERENCE_SCHEME))
        {
            self.scroll_to_anchor(name);
            return;
        }
        if let Some(url) = uri.strip_prefix(rich_text::INSTANT_VIEW_SCHEME) {
            self.host.push(url);
            return;
        }
        let Some(session) = self.host.ui_session.upgrade() else {
            self.host.launch(uri);
            return;
        };
        // A Telegram link leads into the app: the reader gets out of the way.
        let is_telegram_link = utils::tg_link::normalize(uri).is_some();
        if session.open_link(uri) {
            if is_telegram_link {
                self.host.close();
            }
        } else {
            self.host.launch(uri);
        }
    }

    /// Scrolls to the named anchor; an empty name is the top of the page.
    fn scroll_to_anchor(&self, name: &str) {
        let adjustment = self.scrolled.vadjustment();
        if name.is_empty() {
            adjustment.set_value(adjustment.lower());
            return;
        }
        let target = self
            .anchors
            .borrow()
            .get(name)
            .and_then(|widget| widget.upgrade());
        let Some(target) = target else {
            self.host
                .toast(&gettext("The link target is not on this page"));
            return;
        };
        // An anchor inside collapsed details: open them first.
        let mut parent = target.parent();
        while let Some(widget) = parent {
            if let Some(expander) = widget.downcast_ref::<gtk::Expander>() {
                expander.set_expanded(true);
            }
            parent = widget.parent();
        }
        let content = self.content.clone();
        glib::idle_add_local_once(move || {
            if let Some(point) = target.compute_point(&content, &graphene::Point::zero()) {
                let margin = content.margin_top() as f64;
                adjustment.set_value((point.y() as f64 + margin - 12.0).max(adjustment.lower()));
            }
        });
    }

    // --- Blocks ---

    fn blocks_box(self: &Rc<Self>, blocks: &[PageBlock], spacing: i32) -> gtk::Box {
        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(spacing)
            .hexpand(true)
            .build();
        for block in blocks {
            if let Some(widget) = self.block(block) {
                container.append(&widget);
            }
        }
        container
    }

    /// Caption and credit under a media block.
    fn caption(
        self: &Rc<Self>,
        caption: Option<&tdlib::types::PageBlockCaption>,
    ) -> Option<gtk::Widget> {
        let caption = caption?;
        let has_text = !rich_text::is_empty(&caption.text);
        let credit = caption
            .credit
            .as_ref()
            .filter(|credit| !rich_text::is_empty(credit));
        if !has_text && credit.is_none() {
            return None;
        }
        let container = gtk::Box::new(gtk::Orientation::Vertical, 2);
        if has_text {
            container.append(&self.label(&caption.text, &["caption", "dim-label"]));
        }
        if let Some(credit) = credit {
            container.append(&self.label(credit, &["caption", "dim-label", "iv-credit"]));
        }
        Some(container.upcast())
    }

    /// `media` with its caption underneath.
    fn with_caption(
        self: &Rc<Self>,
        media: &impl IsA<gtk::Widget>,
        caption: Option<&tdlib::types::PageBlockCaption>,
    ) -> gtk::Widget {
        let container = gtk::Box::new(gtk::Orientation::Vertical, 6);
        container.append(media);
        if let Some(caption) = self.caption(caption) {
            container.append(&caption);
        }
        container.upcast()
    }

    /// A poster with a button that opens the media file in its player.
    fn playable(
        self: &Rc<Self>,
        poster: Option<gtk::Picture>,
        file: &tdlib::types::File,
        label: &str,
    ) -> gtk::Widget {
        let button = media::open_file_button(
            &self.host.session,
            file,
            label,
            "media-playback-start-symbolic",
        );
        match poster {
            Some(poster) => {
                let overlay = gtk::Overlay::builder().child(&poster).build();
                button.add_css_class("osd");
                overlay.add_overlay(&button);
                overlay.upcast()
            }
            None => button.upcast(),
        }
    }

    /// A row for an audio file or a voice note.
    fn audio_row(
        self: &Rc<Self>,
        title: &str,
        subtitle: &str,
        file: &tdlib::types::File,
    ) -> gtk::Widget {
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(12)
            .build();
        row.add_css_class("card");
        row.add_css_class("iv-card");
        let texts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        let title_label = gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        title_label.add_css_class("heading");
        texts.append(&title_label);
        if !subtitle.is_empty() {
            let subtitle_label = gtk::Label::builder()
                .label(subtitle)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            subtitle_label.add_css_class("dim-label");
            subtitle_label.add_css_class("caption");
            texts.append(&subtitle_label);
        }
        row.append(&texts);
        row.append(&media::open_file_button(
            &self.host.session,
            file,
            &gettext("Play"),
            "media-playback-start-symbolic",
        ));
        row.upcast()
    }

    fn card(&self) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        card.add_css_class("card");
        card.add_css_class("iv-card");
        card
    }

    /// Builds the widget of one block; `None` for blocks that show nothing.
    fn block(self: &Rc<Self>, block: &PageBlock) -> Option<gtk::Widget> {
        let session = &self.host.session;
        let widget: gtk::Widget = match block {
            PageBlock::Title(data) => {
                if self.page_title.borrow().is_empty() {
                    self.page_title.replace(rich_text::to_plain(&data.title));
                }
                self.label(&data.title, &["title-1", "iv-title"]).upcast()
            }
            PageBlock::Subtitle(data) => self
                .label(&data.subtitle, &["title-3", "dim-label", "iv-subtitle"])
                .upcast(),
            PageBlock::AuthorDate(data) => {
                let author = rich_text::to_plain(&data.author);
                if self.author.borrow().is_empty() {
                    self.author.replace(author.clone());
                }
                let mut markup = String::new();
                if !author.trim().is_empty() {
                    markup = gettext_f(
                        "By {author}",
                        &[("author", &rich_text::to_markup(&data.author))],
                    );
                }
                if data.publish_date > 0 {
                    if !markup.is_empty() {
                        markup.push_str(" · ");
                    }
                    markup.push_str(&rich_text::escape(&date_text(data.publish_date)));
                }
                if markup.is_empty() {
                    return None;
                }
                let label = self.markup_label(&markup, &["caption", "dim-label"]);
                self.register_anchors(&data.author, label.upcast_ref());
                label.upcast()
            }
            PageBlock::Header(data) => self.label(&data.header, &["title-2", "iv-header"]).upcast(),
            PageBlock::Subheader(data) => self
                .label(&data.subheader, &["title-3", "iv-header"])
                .upcast(),
            PageBlock::SectionHeading(data) => {
                // `size` runs from 1 (largest) to 6 (smallest).
                let class = match data.size {
                    i32::MIN..=1 => "title-1",
                    2 => "title-2",
                    3 => "title-3",
                    4 => "title-4",
                    5..=i32::MAX => "heading",
                };
                self.label(&data.text, &[class, "iv-header"]).upcast()
            }
            PageBlock::Kicker(data) => self
                .label(&data.kicker, &["caption-heading", "accent", "iv-kicker"])
                .upcast(),
            PageBlock::Paragraph(data) => {
                if rich_text::is_empty(&data.text) && rich_text::anchors(&data.text).is_empty() {
                    return None;
                }
                self.label(&data.text, &["iv-paragraph"]).upcast()
            }
            PageBlock::Preformatted(data) => {
                let label = self.label(&data.text, &["monospace"]);
                label.set_wrap(false);
                let scrolled = gtk::ScrolledWindow::builder()
                    .vscrollbar_policy(gtk::PolicyType::Never)
                    .child(&label)
                    .build();
                let card = self.card();
                if !data.language.is_empty() {
                    let language = gtk::Label::builder()
                        .label(data.language.as_str())
                        .xalign(0.0)
                        .build();
                    language.add_css_class("caption");
                    language.add_css_class("dim-label");
                    card.append(&language);
                }
                card.append(&scrolled);
                card.upcast()
            }
            PageBlock::Footer(data) => self.label(&data.footer, &["caption", "dim-label"]).upcast(),
            PageBlock::Thinking(data) => {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.append(&adw::Spinner::new());
                row.append(&self.label(&data.text, &["dim-label"]));
                row.upcast()
            }
            PageBlock::Divider => {
                // Centred and about half of the text column wide.
                let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                separator.add_css_class("iv-divider");
                separator.set_halign(gtk::Align::Center);
                separator.set_width_request(240);
                separator.upcast()
            }
            PageBlock::MathematicalExpression(data) => {
                // LaTeX source; there is no formula renderer to hand it to.
                let label = gtk::Label::builder()
                    .label(data.expression.as_str())
                    .wrap(true)
                    .selectable(true)
                    .justify(gtk::Justification::Center)
                    .build();
                label.add_css_class("monospace");
                label.upcast()
            }
            PageBlock::Anchor(data) => {
                let marker = gtk::Box::new(gtk::Orientation::Vertical, 0);
                marker.add_css_class("iv-anchor");
                self.anchors.borrow_mut().insert(
                    data.name.clone(),
                    marker.upcast_ref::<gtk::Widget>().downgrade(),
                );
                marker.upcast()
            }
            PageBlock::List(data) => self.list(&data.items),
            PageBlock::BlockQuote(data) => {
                let quote = self.blocks_box(&data.blocks, 8);
                quote.add_css_class("iv-blockquote");
                if let Some(credit) = data
                    .credit
                    .as_ref()
                    .filter(|credit| !rich_text::is_empty(credit))
                {
                    quote.append(&self.label(credit, &["caption", "dim-label", "iv-credit"]));
                }
                quote.upcast()
            }
            PageBlock::PullQuote(data) => {
                let quote = gtk::Box::new(gtk::Orientation::Vertical, 6);
                quote.add_css_class("iv-pullquote");
                let text = self.label(&data.text, &["title-3", "iv-pullquote-text"]);
                text.set_xalign(0.5);
                text.set_justify(gtk::Justification::Center);
                quote.append(&text);
                if let Some(credit) = data
                    .credit
                    .as_ref()
                    .filter(|credit| !rich_text::is_empty(credit))
                {
                    let credit = self.label(credit, &["caption", "dim-label", "iv-credit"]);
                    credit.set_xalign(0.5);
                    quote.append(&credit);
                }
                quote.upcast()
            }
            PageBlock::Animation(data) => {
                let animation = data.animation.as_ref()?;
                let poster = media::file_picture(
                    session,
                    media::still_thumbnail(animation.thumbnail.as_ref()),
                    animation.minithumbnail.as_ref(),
                    animation.width,
                    animation.height,
                    media::CONTENT_WIDTH,
                );
                let player =
                    self.playable(Some(poster), &animation.animation, &gettext("Play GIF"));
                self.with_caption(&player, data.caption.as_ref())
            }
            PageBlock::Audio(data) => {
                let audio = data.audio.as_ref()?;
                let title = if audio.title.is_empty() {
                    if audio.file_name.is_empty() {
                        gettext("Audio")
                    } else {
                        audio.file_name.clone()
                    }
                } else {
                    audio.title.clone()
                };
                let mut subtitle = utils::format_duration(audio.duration);
                if !audio.performer.is_empty() {
                    subtitle = format!("{} · {subtitle}", audio.performer);
                }
                let row = self.audio_row(&title, &subtitle, &audio.audio);
                self.with_caption(&row, data.caption.as_ref())
            }
            PageBlock::Photo(data) => {
                let photo = data.photo.as_ref()?;
                let picture = media::photo_picture(session, photo, media::CONTENT_WIDTH);
                if !data.url.is_empty() {
                    picture.set_cursor_from_name(Some("pointer"));
                    picture.set_tooltip_text(Some(&data.url));
                    let click = gtk::GestureClick::new();
                    let weak = Rc::downgrade(self);
                    let url = data.url.clone();
                    click.connect_released(move |_, _, _, _| {
                        if let Some(page) = weak.upgrade() {
                            page.activate_link(&url);
                        }
                    });
                    picture.add_controller(click);
                }
                self.with_caption(&picture, data.caption.as_ref())
            }
            PageBlock::Video(data) => {
                let video = data.video.as_ref()?;
                let poster = media::file_picture(
                    session,
                    media::still_thumbnail(video.thumbnail.as_ref()),
                    video.minithumbnail.as_ref(),
                    video.width,
                    video.height,
                    media::CONTENT_WIDTH,
                );
                let label = gettext_f(
                    "Play Video ({duration})",
                    &[("duration", &utils::format_duration(video.duration))],
                );
                let player = self.playable(Some(poster), &video.video, &label);
                self.with_caption(&player, data.caption.as_ref())
            }
            PageBlock::VoiceNote(data) => {
                let voice_note = data.voice_note.as_ref()?;
                let row = self.audio_row(
                    &gettext("Voice Message"),
                    &utils::format_duration(voice_note.duration),
                    &voice_note.voice,
                );
                self.with_caption(&row, data.caption.as_ref())
            }
            PageBlock::Cover(data) => {
                let cover = self.block(&data.cover)?;
                cover.add_css_class("iv-cover");
                cover
            }
            PageBlock::Embedded(data) => {
                let card = self.card();
                if let Some(poster) = &data.poster_photo {
                    card.append(&media::photo_picture(
                        session,
                        poster,
                        media::CONTENT_WIDTH - 24,
                    ));
                }
                let title = gtk::Label::builder()
                    .label(gettext("Embedded Content"))
                    .xalign(0.0)
                    .build();
                title.add_css_class("heading");
                card.append(&title);
                if data.url.is_empty() {
                    let notice = gtk::Label::builder()
                        .label(gettext(
                            "This page embeds web content that can only be shown in a browser.",
                        ))
                        .wrap(true)
                        .xalign(0.0)
                        .build();
                    notice.add_css_class("dim-label");
                    card.append(&notice);
                    let open = gtk::Button::builder()
                        .label(gettext("Open Original in Browser"))
                        .halign(gtk::Align::Start)
                        .action_name("iv.open-original")
                        .build();
                    card.append(&open);
                } else {
                    let address = gtk::Label::builder()
                        .label(data.url.as_str())
                        .xalign(0.0)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .build();
                    address.add_css_class("dim-label");
                    address.add_css_class("caption");
                    card.append(&address);
                    let open = gtk::Button::builder()
                        .label(gettext("Open in Browser"))
                        .halign(gtk::Align::Start)
                        .build();
                    let weak = Rc::downgrade(self);
                    let url = data.url.clone();
                    open.connect_clicked(move |_| {
                        if let Some(page) = weak.upgrade() {
                            page.host.launch(&url);
                        }
                    });
                    card.append(&open);
                }
                self.with_caption(&card, data.caption.as_ref())
            }
            PageBlock::EmbeddedPost(data) => {
                let card = self.card();
                let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
                if let Some(photo) = &data.author_photo {
                    let avatar = media::photo_picture(session, photo, 40);
                    avatar.set_hexpand(false);
                    avatar.set_size_request(40, 40);
                    avatar.set_content_fit(gtk::ContentFit::Cover);
                    avatar.add_css_class("iv-author-photo");
                    header.append(&avatar);
                }
                let names = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .valign(gtk::Align::Center)
                    .build();
                let author = gtk::Label::builder()
                    .label(data.author.as_str())
                    .xalign(0.0)
                    .build();
                author.add_css_class("heading");
                names.append(&author);
                if data.date > 0 {
                    let date = gtk::Label::builder()
                        .label(date_text(data.date))
                        .xalign(0.0)
                        .build();
                    date.add_css_class("caption");
                    date.add_css_class("dim-label");
                    names.append(&date);
                }
                header.append(&names);
                card.append(&header);
                card.append(&self.blocks_box(&data.blocks, 8));
                if !data.url.is_empty() {
                    let open = gtk::Button::builder()
                        .label(gettext("Open Post"))
                        .halign(gtk::Align::Start)
                        .build();
                    open.add_css_class("flat");
                    let weak = Rc::downgrade(self);
                    let url = data.url.clone();
                    open.connect_clicked(move |_| {
                        if let Some(page) = weak.upgrade() {
                            page.activate_link(&url);
                        }
                    });
                    card.append(&open);
                }
                self.with_caption(&card, data.caption.as_ref())
            }
            PageBlock::Collage(data) => {
                let grid = gtk::Grid::builder()
                    .column_spacing(4)
                    .row_spacing(4)
                    .column_homogeneous(true)
                    .build();
                let mut index = 0;
                for block in &data.blocks {
                    if let Some(widget) = self.block(block) {
                        grid.attach(&widget, index % 2, index / 2, 1, 1);
                        index += 1;
                    }
                }
                self.with_caption(&grid, data.caption.as_ref())
            }
            PageBlock::Slideshow(data) => {
                let carousel = adw::Carousel::builder().spacing(12).build();
                for block in &data.blocks {
                    if let Some(widget) = self.block(block) {
                        carousel.append(&widget);
                    }
                }
                let dots = adw::CarouselIndicatorDots::builder()
                    .carousel(&carousel)
                    .build();
                let container = gtk::Box::new(gtk::Orientation::Vertical, 0);
                container.append(&carousel);
                container.append(&dots);
                self.with_caption(&container, data.caption.as_ref())
            }
            PageBlock::ChatLink(data) => {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                row.add_css_class("card");
                row.add_css_class("iv-card");
                let avatar = adw::Avatar::new(36, Some(&data.title), true);
                row.append(&avatar);
                let names = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .valign(gtk::Align::Center)
                    .hexpand(true)
                    .build();
                let title = gtk::Label::builder()
                    .label(data.title.as_str())
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build();
                title.add_css_class("heading");
                names.append(&title);
                if !data.username.is_empty() {
                    let username = gtk::Label::builder()
                        .label(format!("@{}", data.username))
                        .xalign(0.0)
                        .build();
                    username.add_css_class("caption");
                    username.add_css_class("dim-label");
                    names.append(&username);
                }
                row.append(&names);
                if !data.username.is_empty() {
                    let open = gtk::Button::builder()
                        .label(gettext("Open"))
                        .valign(gtk::Align::Center)
                        .build();
                    let weak = Rc::downgrade(self);
                    let url = format!("https://t.me/{}", data.username);
                    open.connect_clicked(move |_| {
                        if let Some(page) = weak.upgrade() {
                            page.activate_link(&url);
                        }
                    });
                    row.append(&open);
                }
                row.upcast()
            }
            PageBlock::Table(data) => self.table(data),
            PageBlock::Details(data) => {
                let header = self.label(&data.header, &["heading"]);
                header.set_selectable(false);
                let body = self.blocks_box(&data.blocks, 10);
                body.set_margin_top(8);
                body.set_margin_start(12);
                let expander = gtk::Expander::builder()
                    .label_widget(&header)
                    .child(&body)
                    .expanded(data.is_open)
                    .build();
                expander.add_css_class("iv-details");
                expander.upcast()
            }
            PageBlock::RelatedArticles(data) => self.related_articles(data),
            PageBlock::Map(data) => {
                let card = self.card();
                let location = &data.location;
                let title = gtk::Label::builder()
                    .label(gettext("Map"))
                    .xalign(0.0)
                    .build();
                title.add_css_class("heading");
                card.append(&title);
                let coordinates = gtk::Label::builder()
                    .label(format!(
                        "{:.5}, {:.5}",
                        location.latitude, location.longitude
                    ))
                    .xalign(0.0)
                    .selectable(true)
                    .build();
                coordinates.add_css_class("dim-label");
                card.append(&coordinates);
                let open = gtk::Button::builder()
                    .label(gettext("Open Map"))
                    .halign(gtk::Align::Start)
                    .build();
                let weak = Rc::downgrade(self);
                let url = format!(
                    "https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map={zoom}/{lat}/{lon}",
                    lat = location.latitude,
                    lon = location.longitude,
                    zoom = data.zoom.clamp(1, 19),
                );
                open.connect_clicked(move |_| {
                    if let Some(page) = weak.upgrade() {
                        page.host.launch(&url);
                    }
                });
                card.append(&open);
                self.with_caption(&card, data.caption.as_ref())
            }
        };
        Some(widget)
    }

    fn list(self: &Rc<Self>, items: &[tdlib::types::PageBlockListItem]) -> gtk::Widget {
        let grid = gtk::Grid::builder()
            .column_spacing(10)
            .row_spacing(6)
            .build();
        grid.add_css_class("iv-list");
        for (row, item) in items.iter().enumerate() {
            let marker: gtk::Widget = if item.has_checkbox {
                let check = gtk::CheckButton::builder()
                    .active(item.is_checked)
                    .can_target(false)
                    .focusable(false)
                    .valign(gtk::Align::Start)
                    .build();
                check.upcast()
            } else {
                let text = if !item.label.is_empty() {
                    item.label.clone()
                } else if item.value != 0 || !item.r#type.is_empty() {
                    format!("{}.", rich_text::list_item_number(item.value, &item.r#type))
                } else {
                    "•".to_owned()
                };
                let label = gtk::Label::builder()
                    .label(text)
                    .xalign(1.0)
                    .valign(gtk::Align::Start)
                    .build();
                label.add_css_class("iv-text");
                label.add_css_class("iv-paragraph");
                label.add_css_class("dim-label");
                label.upcast()
            };
            grid.attach(&marker, 0, row as i32, 1, 1);
            grid.attach(&self.blocks_box(&item.blocks, 6), 1, row as i32, 1, 1);
        }
        grid.upcast()
    }

    fn table(self: &Rc<Self>, data: &tdlib::types::PageBlockTable) -> gtk::Widget {
        use tdlib::enums::PageBlockHorizontalAlignment as Horizontal;
        use tdlib::enums::PageBlockVerticalAlignment as Vertical;

        let grid = gtk::Grid::new();
        grid.add_css_class("iv-table");
        if data.is_bordered {
            grid.add_css_class("bordered");
        }
        let spans: Vec<Vec<(i32, i32)>> = data
            .cells
            .iter()
            .map(|row| {
                row.iter()
                    .map(|cell| (cell.colspan, cell.rowspan))
                    .collect()
            })
            .collect();
        let placements = table::place_cells(&spans);
        for (row, placed_row) in data.cells.iter().zip(&placements) {
            for (cell, placement) in row.iter().zip(placed_row) {
                let label = match &cell.text {
                    Some(text) if cell.is_header => {
                        let markup = format!("<b>{}</b>", rich_text::to_markup(text));
                        let label = self.markup_label(&markup, &[]);
                        self.register_anchors(text, label.upcast_ref());
                        label
                    }
                    Some(text) => self.label(text, &[]),
                    None => self.markup_label("", &[]),
                };
                let (xalign, justify) = match cell.align {
                    Horizontal::Left => (0.0, gtk::Justification::Left),
                    Horizontal::Center => (0.5, gtk::Justification::Center),
                    Horizontal::Right => (1.0, gtk::Justification::Right),
                };
                label.set_xalign(xalign);
                label.set_justify(justify);
                label.set_valign(match cell.valign {
                    Vertical::Top => gtk::Align::Start,
                    Vertical::Middle => gtk::Align::Center,
                    Vertical::Bottom => gtk::Align::End,
                });
                label.set_hexpand(true);
                let frame = adw::Bin::builder().child(&label).build();
                frame.add_css_class("iv-cell");
                if cell.is_header {
                    frame.add_css_class("header");
                }
                if data.is_striped && placement.row % 2 == 1 {
                    frame.add_css_class("striped");
                }
                grid.attach(
                    &frame,
                    placement.column,
                    placement.row,
                    placement.width,
                    placement.height,
                );
            }
        }
        // Wide tables scroll sideways instead of squeezing the page.
        let scrolled = gtk::ScrolledWindow::builder()
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&grid)
            .build();
        let container = gtk::Box::new(gtk::Orientation::Vertical, 6);
        if let Some(caption) = data
            .caption
            .as_ref()
            .filter(|caption| !rich_text::is_empty(caption))
        {
            container.append(&self.label(caption, &["heading"]));
        }
        container.append(&scrolled);
        container.upcast()
    }

    fn related_articles(
        self: &Rc<Self>,
        data: &tdlib::types::PageBlockRelatedArticles,
    ) -> gtk::Widget {
        let container = gtk::Box::new(gtk::Orientation::Vertical, 8);
        if !rich_text::is_empty(&data.header) {
            container.append(&self.label(&data.header, &["heading"]));
        }
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        list.add_css_class("boxed-list");
        for article in &data.articles {
            let mut details = Vec::new();
            if !article.author.is_empty() {
                details.push(article.author.clone());
            }
            if article.publish_date > 0 {
                details.push(date_text(article.publish_date));
            }
            let subtitle = if article.description.is_empty() {
                details.join(" · ")
            } else if details.is_empty() {
                article.description.clone()
            } else {
                format!("{}\n{}", article.description, details.join(" · "))
            };
            let title = if article.title.is_empty() {
                &article.url
            } else {
                &article.title
            };
            let row = adw::ActionRow::builder()
                .title(title.as_str())
                .subtitle(subtitle)
                .use_markup(false)
                .title_lines(2)
                .subtitle_lines(3)
                .activatable(true)
                .build();
            if let Some(photo) = &article.photo {
                let picture = media::photo_picture(&self.host.session, photo, 56);
                picture.set_hexpand(false);
                picture.set_size_request(56, 56);
                picture.set_content_fit(gtk::ContentFit::Cover);
                picture.set_valign(gtk::Align::Center);
                picture.add_css_class("iv-thumbnail");
                row.add_suffix(&picture);
            }
            let weak = Rc::downgrade(self);
            let url = article.url.clone();
            row.connect_activated(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.host.push(&url);
                }
            });
            list.append(&row);
        }
        container.append(&list);
        container.upcast()
    }
}

/// Local date of a Unix timestamp, e.g. "March 5, 2026".
fn date_text(timestamp: i32) -> String {
    glib::DateTime::from_unix_local(timestamp.into())
        // Translators: This is a date format with the year, e.g. "March 5, 2026"
        .and_then(|date| date.format(&gettext("%B %-e, %Y")))
        .map(Into::into)
        .unwrap_or_default()
}

/// "example.com" of a URL, for the header subtitle.
fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

fn set_direction_recursive(widget: &gtk::Widget, direction: gtk::TextDirection) {
    widget.set_direction(direction);
    let mut child = widget.first_child();
    while let Some(widget) = child {
        set_direction_recursive(&widget, direction);
        child = widget.next_sibling();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_of_urls() {
        assert_eq!(host_of("https://www.example.com/a/b?c#d"), "example.com");
        assert_eq!(host_of("http://user@example.org"), "example.org");
        assert_eq!(host_of("example.net/path"), "example.net");
        assert_eq!(host_of(""), "");
    }
}

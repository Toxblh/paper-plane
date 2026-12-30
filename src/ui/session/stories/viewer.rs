//! The story viewer: a dialog over the window showing the stories of a
//! sequence of chats, one at a time.
//!
//! Controls: click the left third / the rest (or Left / Right) for the
//! previous / next story, Space or press-and-hold to pause, Up / Down, a
//! swipe or the side buttons to change the chat, Escape to close.
//!
//! Story areas (links, locations, suggested reactions, …) are not drawn.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use super::playback::ChatEntry;
use super::playback::PauseReason;
use super::playback::Playback;
use super::playback::Step;
use super::segments::SegmentBar;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::story::StoryPrivacy;
use crate::ui;
use crate::utils;

/// The standard heart reaction of stories.
const HEART: &str = "❤";

/// How long an unavailable story stays before the viewer moves on.
const UNAVAILABLE_DURATION: f64 = 3.0;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct StoryViewer {
        pub(super) session: OnceCell<model::ClientStateSession>,
        pub(super) playback: RefCell<Option<Playback>>,
        /// The story on screen once it is loaded.
        pub(super) story: RefCell<Option<Rc<tdlib::types::Story>>>,
        /// The story TDLib was told is open (`openStory`), to close it again.
        pub(super) opened: Cell<Option<(i64, i32)>>,
        /// Bumped whenever another story is shown, so late answers for the
        /// previous one are dropped.
        pub(super) generation: Cell<u64>,
        pub(super) media: RefCell<Option<gtk::MediaFile>>,
        pub(super) muted: Cell<bool>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) last_frame: Cell<Option<i64>>,
        pub(super) press: Cell<Option<(f64, f64)>>,
        pub(super) held: Cell<bool>,
        pub(super) store_handlers: RefCell<Vec<glib::SignalHandlerId>>,

        pub(super) toasts: adw::ToastOverlay,
        pub(super) root: gtk::Overlay,
        pub(super) picture: gtk::Picture,
        pub(super) status: adw::StatusPage,
        pub(super) spinner: adw::Spinner,
        pub(super) segments: SegmentBar,
        pub(super) avatar: ui::Avatar,
        pub(super) name: gtk::Label,
        pub(super) time: gtk::Label,
        pub(super) badge: gtk::Box,
        pub(super) badge_icon: gtk::Image,
        pub(super) badge_label: gtk::Label,
        pub(super) pause_button: gtk::Button,
        pub(super) mute_button: gtk::Button,
        pub(super) menu_button: gtk::MenuButton,
        pub(super) caption: gtk::Label,
        pub(super) reply_box: gtk::Box,
        pub(super) reply_entry: gtk::Entry,
        pub(super) heart_button: gtk::Button,
        pub(super) views_button: gtk::Button,
        pub(super) previous_chat: gtk::Button,
        pub(super) next_chat: gtk::Button,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StoryViewer {
        const NAME: &'static str = "PaplStoryViewer";
        type Type = super::StoryViewer;
        type ParentType = adw::Dialog;
    }

    impl ObjectImpl for StoryViewer {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().build();
            // Mapped is not enough: a covered, locked or blanked window still
            // has the viewer mapped. The timer and the video stop with the
            // window (`stop_tick` pauses the pipeline, `on_frame` restarts it).
            ui::activity::bind_animate(&*self.obj(), |obj, animate| {
                if animate {
                    obj.start_tick();
                } else {
                    obj.stop_tick();
                }
            });
        }
    }

    impl WidgetImpl for StoryViewer {
        // The timer only runs while the viewer is on screen, in a window
        // that is looked at (see `constructed`).
        fn map(&self) {
            self.parent_map();
            if ui::activity::should_animate(&*self.obj()) {
                self.obj().start_tick();
            }
        }

        fn unmap(&self) {
            self.obj().stop_tick();
            self.parent_unmap();
        }
    }

    impl AdwDialogImpl for StoryViewer {
        fn closed(&self) {
            self.obj().teardown();
        }
    }
}

glib::wrapper! {
    pub(crate) struct StoryViewer(ObjectSubclass<imp::StoryViewer>)
        @extends adw::Dialog, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

fn osd_button(icon_name: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon_name)
        .tooltip_text(tooltip)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.add_css_class("circular");
    button
}

fn configure_button(button: &gtk::Button, icon_name: &str, tooltip: &str) {
    button.set_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    button.set_valign(gtk::Align::Center);
    button.add_css_class("flat");
    button.add_css_class("circular");
}

impl StoryViewer {
    /// Presents the viewer over the window of `parent`, starting at chat
    /// `chat` of `chats`. Does nothing for an empty sequence.
    pub(crate) fn present_sequence(
        parent: &impl IsA<gtk::Widget>,
        session: &model::ClientStateSession,
        chats: Vec<ChatEntry>,
        chat: usize,
    ) {
        let Some(playback) = Playback::new(chats, chat) else {
            return;
        };
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.session.set(session.clone()).unwrap();
        imp.playback.replace(Some(playback));
        obj.connect_store();
        obj.show_current();
        obj.present(Some(parent));
    }

    fn session(&self) -> &model::ClientStateSession {
        self.imp().session.get().unwrap()
    }

    fn client_id(&self) -> i32 {
        self.session().client_().id()
    }

    fn build(&self) {
        let imp = self.imp();

        self.set_title(&gettext("Stories"));
        self.set_content_width(460);
        self.set_content_height(820);
        self.add_css_class("story-viewer");

        // Content.
        imp.picture.set_content_fit(gtk::ContentFit::Contain);
        imp.picture.set_can_shrink(true);
        imp.picture.set_hexpand(true);
        imp.picture.set_vexpand(true);
        imp.root.set_child(Some(&imp.picture));

        imp.status.set_visible(false);
        imp.status.add_css_class("compact");
        imp.status.set_valign(gtk::Align::Center);
        imp.status.set_can_target(false);
        imp.root.add_overlay(&imp.status);

        imp.spinner.set_halign(gtk::Align::Center);
        imp.spinner.set_valign(gtk::Align::Center);
        imp.spinner.set_size_request(32, 32);
        imp.spinner.set_can_target(false);
        imp.root.add_overlay(&imp.spinner);

        // Top: progress segments and the header.
        let top = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .valign(gtk::Align::Start)
            .build();
        top.add_css_class("story-top");
        top.append(&imp.segments);

        let header = gtk::Box::builder().spacing(10).build();
        imp.avatar.set_size(36);
        header.append(&imp.avatar);

        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        imp.name.set_xalign(0.0);
        imp.name.set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.name.add_css_class("heading");
        titles.append(&imp.name);
        let subtitle = gtk::Box::builder().spacing(8).build();
        imp.time.set_xalign(0.0);
        // Time and privacy badge give way before the header outgrows a
        // 360 px window (it was 377 px, the close button cut by the edge).
        imp.time.set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.badge_label
            .set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.time.add_css_class("caption");
        subtitle.append(&imp.time);
        imp.badge.set_spacing(4);
        imp.badge.add_css_class("story-privacy-badge");
        imp.badge_icon.set_pixel_size(12);
        imp.badge_label.add_css_class("caption");
        imp.badge.append(&imp.badge_icon);
        imp.badge.append(&imp.badge_label);
        imp.badge.set_visible(false);
        subtitle.append(&imp.badge);
        titles.append(&subtitle);
        header.append(&titles);

        configure_button(
            &imp.pause_button,
            "media-playback-pause-symbolic",
            &gettext("Pause"),
        );
        imp.pause_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_pause()
        ));
        header.append(&imp.pause_button);

        configure_button(
            &imp.mute_button,
            "audio-volume-high-symbolic",
            &gettext("Mute"),
        );
        imp.mute_button.set_visible(false);
        imp.mute_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_mute()
        ));
        header.append(&imp.mute_button);

        imp.menu_button.set_icon_name("view-more-symbolic");
        imp.menu_button.set_tooltip_text(Some(&gettext("Story Menu")));
        imp.menu_button.set_valign(gtk::Align::Center);
        imp.menu_button.add_css_class("flat");
        imp.menu_button.add_css_class("circular");
        imp.menu_button.set_visible(false);
        imp.menu_button.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| obj.set_paused(PauseReason::Overlay, button.is_active())
        ));
        header.append(&imp.menu_button);

        let close = osd_button("window-close-symbolic", &gettext("Close"));
        close.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.close();
            }
        ));
        header.append(&close);
        top.append(&header);
        imp.root.add_overlay(&top);

        // Bottom: caption, then the reply row or the views button.
        let bottom = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .valign(gtk::Align::End)
            .build();
        bottom.add_css_class("story-bottom");

        crate::ui::session::content::passive_links::install(&imp.caption);
        imp.caption.set_wrap(true);
        imp.caption.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        imp.caption.set_xalign(0.0);
        imp.caption.set_lines(6);
        imp.caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
        imp.caption.set_use_markup(true);
        imp.caption.set_visible(false);
        bottom.append(&imp.caption);

        imp.reply_box.set_spacing(6);
        imp.reply_entry.set_hexpand(true);
        imp.reply_entry
            .set_placeholder_text(Some(&gettext("Reply privately…")));
        imp.reply_entry
            .set_secondary_icon_name(Some("document-send-symbolic"));
        imp.reply_entry
            .set_secondary_icon_tooltip_text(Some(&gettext("Send")));
        imp.reply_entry.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.send_reply()
        ));
        imp.reply_entry.connect_icon_release(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _| obj.send_reply()
        ));
        let focus = gtk::EventControllerFocus::new();
        focus.connect_enter(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.set_paused(PauseReason::Typing, true)
        ));
        focus.connect_leave(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.set_paused(PauseReason::Typing, false)
        ));
        imp.reply_entry.add_controller(focus);
        imp.reply_box.append(&imp.reply_entry);

        configure_button(&imp.heart_button, "emote-love-symbolic", &gettext("Like"));
        imp.heart_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.toggle_reaction()
        ));
        imp.reply_box.append(&imp.heart_button);
        imp.reply_box.set_visible(false);
        bottom.append(&imp.reply_box);

        imp.views_button.set_halign(gtk::Align::Start);
        imp.views_button.add_css_class("flat");
        imp.views_button.set_visible(false);
        imp.views_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.show_viewers()
        ));
        bottom.append(&imp.views_button);
        imp.root.add_overlay(&bottom);

        // Side buttons between chats.
        configure_button(
            &imp.previous_chat,
            "go-previous-symbolic",
            &gettext("Previous Chat"),
        );
        imp.previous_chat.set_halign(gtk::Align::Start);
        imp.previous_chat.add_css_class("osd");
        imp.previous_chat.set_margin_start(6);
        imp.previous_chat.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.step(|playback| playback.previous_chat())
        ));
        imp.root.add_overlay(&imp.previous_chat);

        configure_button(&imp.next_chat, "go-next-symbolic", &gettext("Next Chat"));
        imp.next_chat.set_halign(gtk::Align::End);
        imp.next_chat.add_css_class("osd");
        imp.next_chat.set_margin_end(6);
        imp.next_chat.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.step(|playback| playback.next_chat())
        ));
        imp.root.add_overlay(&imp.next_chat);

        self.setup_gestures();
        self.setup_actions();

        imp.toasts.set_child(Some(&imp.root));
        self.set_child(Some(&imp.toasts));
        // The story itself takes the focus: with it on the reply entry the
        // viewer would start paused, and on a button Space would click it.
        imp.root.set_focusable(true);
        self.set_focus(Some(&imp.root));
    }

    fn setup_gestures(&self) {
        let imp = self.imp();

        // Clicks on buttons and the entry are claimed by them and never get
        // here; everything else on the story navigates.
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, x, y| obj.imp().press.set(Some((x, y)))
        ));
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, x, y| {
                let imp = obj.imp();
                let press = imp.press.take();
                if imp.held.replace(false) {
                    // The end of a press-and-hold: resume, do not navigate.
                    obj.set_paused(PauseReason::Hold, false);
                    return;
                }
                let Some((press_x, press_y)) = press else {
                    return;
                };
                // A drag is a swipe, not a tap.
                if (x - press_x).abs() > 16.0 || (y - press_y).abs() > 16.0 {
                    return;
                }
                let width = f64::from(imp.root.width().max(1));
                if x < width / 3.0 {
                    obj.step(|playback| playback.previous());
                } else {
                    obj.step(|playback| playback.next());
                }
            }
        ));
        click.connect_cancel(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _| {
                let imp = obj.imp();
                imp.press.take();
                if imp.held.replace(false) {
                    obj.set_paused(PauseReason::Hold, false);
                }
            }
        ));
        imp.root.add_controller(click);

        let long_press = gtk::GestureLongPress::new();
        long_press.connect_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| {
                obj.imp().held.set(true);
                obj.set_paused(PauseReason::Hold, true);
            }
        ));
        imp.root.add_controller(long_press);

        let swipe = gtk::GestureSwipe::new();
        swipe.connect_swipe(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, velocity_x, velocity_y| {
                let (ax, ay) = (velocity_x.abs(), velocity_y.abs());
                if ax.max(ay) < 500.0 {
                    return;
                }
                // Towards the left or upwards: the next chat.
                let forward = if ax > ay {
                    velocity_x < 0.0
                } else {
                    velocity_y < 0.0
                };
                if forward {
                    obj.step(|playback| playback.next_chat());
                } else {
                    obj.step(|playback| playback.previous_chat());
                }
            }
        ));
        imp.root.add_controller(swipe);

        // The reply entry handles its own keys first; what bubbles up here
        // is navigation.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| {
                if modifiers.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                ) {
                    return glib::Propagation::Proceed;
                }
                match key {
                    gdk::Key::Left | gdk::Key::KP_Left => {
                        obj.step(|playback| playback.previous())
                    }
                    gdk::Key::Right | gdk::Key::KP_Right => obj.step(|playback| playback.next()),
                    gdk::Key::Up | gdk::Key::KP_Up => {
                        obj.step(|playback| playback.previous_chat())
                    }
                    gdk::Key::Down | gdk::Key::KP_Down => {
                        obj.step(|playback| playback.next_chat())
                    }
                    gdk::Key::space | gdk::Key::KP_Space => obj.toggle_pause(),
                    _ => return glib::Propagation::Proceed,
                }
                glib::Propagation::Stop
            }
        ));
        self.add_controller(keys);
    }

    fn setup_actions(&self) {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, f: fn(&Self)| {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _| f(&obj)
            ));
            group.add_action(&action);
        };
        add("edit-caption", Self::edit_caption);
        add("edit-privacy", Self::edit_privacy);
        add("toggle-profile", Self::toggle_posted_to_profile);
        add("delete", Self::delete_story);
        add("open-chat", Self::open_chat);
        add("share", Self::share_story);
        self.insert_action_group("story", Some(&group));
    }

    fn connect_store(&self) {
        let store = self.session().story_store();
        let mut handlers = self.imp().store_handlers.borrow_mut();
        handlers.push(store.connect_story_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |store, chat_id, story_id| {
                if obj.current_key() == Some((chat_id, story_id))
                    && obj.imp().story.borrow().is_some()
                    && let Some(story) = store.story(chat_id, story_id)
                {
                    // Same story, new details: refresh the labels without
                    // restarting the media.
                    obj.imp().story.replace(Some(story.clone()));
                    obj.apply_details(&story);
                }
            }
        )));
        handlers.push(store.connect_story_deleted(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, chat_id, story_id| {
                obj.step(|playback| playback.remove_story(chat_id, story_id));
                obj.update_position_widgets();
            }
        )));
        handlers.push(store.connect_story_post_succeeded(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, chat_id, old_id, new_id| {
                let imp = obj.imp();
                let was_current = obj.current_key() == Some((chat_id, old_id));
                if let Some(playback) = imp.playback.borrow_mut().as_mut() {
                    playback.replace_story_id(chat_id, old_id, new_id);
                }
                if was_current && imp.opened.get() == Some((chat_id, old_id)) {
                    imp.opened.set(Some((chat_id, new_id)));
                }
            }
        )));
    }

    fn current_key(&self) -> Option<(i64, i32)> {
        self.imp()
            .playback
            .borrow()
            .as_ref()
            .map(|playback| (playback.chat_id(), playback.story_id()))
    }

    // ---- Playback ---------------------------------------------------

    fn start_tick(&self) {
        let imp = self.imp();
        if imp.tick.borrow().is_some() {
            return;
        }
        imp.last_frame.set(None);
        let id = self.add_tick_callback(|obj, clock| {
            obj.on_frame(clock.frame_time());
            glib::ControlFlow::Continue
        });
        imp.tick.replace(Some(id));
    }

    fn stop_tick(&self) {
        if let Some(id) = self.imp().tick.take() {
            id.remove();
        }
        if let Some(media) = self.imp().media.borrow().as_ref() {
            media.pause();
        }
    }

    fn on_frame(&self, frame_time: i64) {
        let imp = self.imp();
        let dt = imp
            .last_frame
            .replace(Some(frame_time))
            .map(|last| (frame_time - last) as f64 / 1_000_000.0)
            // A stalled main loop must not skip stories.
            .map_or(0.0, |dt| dt.clamp(0.0, 0.25));

        let media = imp.media.borrow().clone();
        if let Some(error) = media.as_ref().and_then(|media| media.error()) {
            // Typically a codec the system cannot decode. Do not leave the
            // viewer stuck on a video that will never end.
            log::warn!("Story video playback failed: {error}");
            self.drop_media();
            self.show_unavailable(
                "video-x-generic-symbolic",
                &gettext("This video cannot be played"),
                Some(UNAVAILABLE_DURATION),
            );
            return;
        }
        let step = {
            let mut playback = imp.playback.borrow_mut();
            let Some(playback) = playback.as_mut() else {
                return;
            };
            match &media {
                Some(media) => {
                    // The video is the clock: follow its position.
                    let should_play = !playback.is_paused();
                    if media.is_playing() != should_play && !media.is_ended() {
                        if should_play {
                            media.play();
                        } else {
                            media.pause();
                        }
                    }
                    let duration = media.duration();
                    if duration > 0 {
                        playback.set_duration(Some(duration as f64 / 1_000_000.0));
                    }
                    let timestamp = media.timestamp();
                    playback.sync_elapsed(timestamp as f64 / 1_000_000.0);
                    // Some pipelines stop at the end without reporting it.
                    if media.is_ended() || (duration > 0 && timestamp >= duration) {
                        playback.next()
                    } else {
                        Step::Stay
                    }
                }
                None => playback.tick(dt),
            }
        };

        self.after_step(step);
        if step == Step::Stay
            && let Some(playback) = imp.playback.borrow().as_ref()
        {
            imp.segments.set_state(
                playback.story_count(),
                playback.story_index(),
                playback.fraction(),
            );
        }
    }

    /// Runs a transition and shows its result.
    fn step(&self, transition: impl FnOnce(&mut Playback) -> Step) {
        let step = {
            let mut playback = self.imp().playback.borrow_mut();
            match playback.as_mut() {
                Some(playback) => transition(playback),
                None => return,
            }
        };
        self.after_step(step);
    }

    fn after_step(&self, step: Step) {
        match step {
            Step::Stay => {}
            Step::Story | Step::Chat => self.show_current(),
            Step::Close => {
                self.close();
            }
        }
    }

    fn set_paused(&self, reason: PauseReason, paused: bool) {
        if let Some(playback) = self.imp().playback.borrow_mut().as_mut() {
            playback.set_paused(reason, paused);
        }
        self.update_pause_button();
    }

    fn toggle_pause(&self) {
        if let Some(playback) = self.imp().playback.borrow_mut().as_mut() {
            playback.toggle_user_pause();
        }
        self.update_pause_button();
    }

    fn update_pause_button(&self) {
        let imp = self.imp();
        let paused = imp
            .playback
            .borrow()
            .as_ref()
            .is_some_and(|playback| playback.is_paused_by(PauseReason::User));
        if paused {
            imp.pause_button
                .set_icon_name("media-playback-start-symbolic");
            imp.pause_button.set_tooltip_text(Some(&gettext("Play")));
        } else {
            imp.pause_button
                .set_icon_name("media-playback-pause-symbolic");
            imp.pause_button.set_tooltip_text(Some(&gettext("Pause")));
        }
    }

    fn toggle_mute(&self) {
        let imp = self.imp();
        let muted = !imp.muted.get();
        imp.muted.set(muted);
        if let Some(media) = imp.media.borrow().as_ref() {
            media.set_muted(muted);
        }
        self.update_mute_button();
    }

    fn update_mute_button(&self) {
        let imp = self.imp();
        if imp.muted.get() {
            imp.mute_button.set_icon_name("audio-volume-muted-symbolic");
            imp.mute_button.set_tooltip_text(Some(&gettext("Unmute")));
        } else {
            imp.mute_button.set_icon_name("audio-volume-high-symbolic");
            imp.mute_button.set_tooltip_text(Some(&gettext("Mute")));
        }
    }

    // ---- Showing a story --------------------------------------------

    fn drop_media(&self) {
        let imp = self.imp();
        if let Some(media) = imp.media.take() {
            imp.picture.set_paintable(gdk::Paintable::NONE);
            utils::retire_media(&media);
        }
    }

    /// Tells TDLib the story on screen is no longer viewed.
    fn close_opened(&self) {
        if let Some((chat_id, story_id)) = self.imp().opened.take() {
            let client_id = self.client_id();
            utils::spawn(async move {
                if let Err(e) = tdlib::functions::close_story(chat_id, story_id, client_id).await {
                    log::debug!("closeStory failed: {e:?}");
                }
            });
        }
    }

    fn teardown(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        self.stop_tick();
        self.close_opened();
        self.drop_media();
        let store = self.session().story_store();
        for handler in imp.store_handlers.take() {
            store.disconnect(handler);
        }
        imp.playback.take();
        imp.story.take();
    }

    fn update_position_widgets(&self) {
        let imp = self.imp();
        let playback = imp.playback.borrow();
        let Some(playback) = playback.as_ref() else {
            return;
        };
        imp.segments.set_state(
            playback.story_count(),
            playback.story_index(),
            playback.fraction(),
        );
        imp.previous_chat.set_visible(playback.has_previous_chat());
        imp.next_chat.set_visible(playback.has_next_chat());
    }

    /// Shows the story the playback points at: header first, then the
    /// content once it is fetched.
    fn show_current(&self) {
        let imp = self.imp();
        let Some((chat_id, story_id)) = self.current_key() else {
            return;
        };
        let generation = imp.generation.get() + 1;
        imp.generation.set(generation);

        self.close_opened();
        self.drop_media();
        imp.story.take();
        imp.picture.set_paintable(gdk::Paintable::NONE);
        imp.status.set_visible(false);
        imp.spinner.set_visible(true);
        imp.caption.set_visible(false);
        imp.reply_box.set_visible(false);
        imp.views_button.set_visible(false);
        imp.menu_button.set_visible(false);
        imp.mute_button.set_visible(false);
        imp.badge.set_visible(false);
        imp.time.set_label("");
        imp.reply_entry.set_text("");

        self.set_paused(PauseReason::Loading, true);
        self.update_position_widgets();
        self.update_pause_button();

        let session = self.session().clone();
        match session.try_chat(chat_id) {
            Some(chat) => {
                imp.name.set_label(&if chat.is_own_chat() {
                    gettext("My Story")
                } else {
                    chat.title()
                });
                imp.avatar.set_item(Some(chat.upcast()));
            }
            None => {
                imp.name.set_label("");
                imp.avatar.set_item(None);
            }
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = session.story_store().fetch_story(chat_id, story_id).await;
                if obj.imp().generation.get() != generation {
                    return;
                }
                match result {
                    Ok(story) => obj.show_story(story, generation).await,
                    Err(e) => {
                        // TDLib answers an expired or deleted story with an
                        // error.
                        log::debug!("Story {chat_id}/{story_id} is unavailable: {e:?}");
                        obj.show_unavailable(
                            "image-missing-symbolic",
                            &gettext("This story is no longer available"),
                            Some(UNAVAILABLE_DURATION),
                        );
                    }
                }
            }
        ));
    }

    /// Replaces the content by a notice. `duration` lets the viewer move on
    /// by itself; `None` waits for the user.
    fn show_unavailable(&self, icon_name: &str, title: &str, duration: Option<f64>) {
        let imp = self.imp();
        imp.spinner.set_visible(false);
        imp.status.set_icon_name(Some(icon_name));
        imp.status.set_title(title);
        imp.status.set_visible(true);
        if let Some(playback) = imp.playback.borrow_mut().as_mut() {
            playback.set_duration(duration);
        }
        self.set_paused(PauseReason::Loading, false);
    }

    /// The story is on screen: start its timer and tell TDLib.
    fn content_ready(&self, story: &tdlib::types::Story, duration: Option<f64>) {
        let imp = self.imp();
        imp.spinner.set_visible(false);
        if let Some(playback) = imp.playback.borrow_mut().as_mut() {
            playback.set_duration(duration);
            playback.mark_current_seen();
        }
        self.set_paused(PauseReason::Loading, false);

        let key = (story.poster_chat_id, story.id);
        imp.opened.set(Some(key));
        let client_id = self.client_id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::open_story(key.0, key.1, client_id).await {
                log::debug!("openStory failed: {e:?}");
            }
        });
    }

    async fn show_story(&self, story: Rc<tdlib::types::Story>, generation: u64) {
        use tdlib::enums::StoryContent;

        let imp = self.imp();
        let session = self.session().clone();
        imp.story.replace(Some(story.clone()));
        self.apply_details(&story);
        let is_current = || self.imp().generation.get() == generation;

        match &story.content {
            StoryContent::Photo(data) => {
                if let Some(minithumbnail) = &data.photo.minithumbnail
                    && let Some(texture) =
                        ui::session::profile::minithumbnail_texture(minithumbnail)
                {
                    imp.picture.set_paintable(Some(&texture));
                }
                let Some(size) = data.photo.sizes.last() else {
                    self.show_unavailable(
                        "image-missing-symbolic",
                        &gettext("This story has no photo"),
                        Some(UNAVAILABLE_DURATION),
                    );
                    return;
                };
                let texture =
                    ui::session::profile::load_texture(&session, &size.photo, Some(2160)).await;
                if !is_current() {
                    return;
                }
                match texture {
                    Some(texture) => {
                        imp.picture.set_paintable(Some(&texture));
                        self.content_ready(&story, model::story::story_duration(&story.content));
                    }
                    None => self.show_unavailable(
                        "image-missing-symbolic",
                        &gettext("The photo could not be loaded"),
                        Some(UNAVAILABLE_DURATION),
                    ),
                }
            }
            StoryContent::Video(data) => {
                if let Some(minithumbnail) = &data.video.minithumbnail
                    && let Some(texture) =
                        ui::session::profile::minithumbnail_texture(minithumbnail)
                {
                    imp.picture.set_paintable(Some(&texture));
                }
                // The main file is H.265, which many systems cannot decode;
                // the H.264 alternative plays everywhere when TDLib has one.
                let video = data.alternative_video.as_ref().unwrap_or(&data.video);
                let file = &video.video;
                let path = if file.local.is_downloading_completed {
                    Some(file.local.path.clone())
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => Some(file.local.path),
                        Err(e) => {
                            log::warn!("Failed to download a story video: {e:?}");
                            None
                        }
                    }
                };
                if !is_current() {
                    return;
                }
                let Some(path) = path.filter(|path| !path.is_empty()) else {
                    self.show_unavailable(
                        "image-missing-symbolic",
                        &gettext("The video could not be loaded"),
                        Some(UNAVAILABLE_DURATION),
                    );
                    return;
                };
                let media = gtk::MediaFile::for_filename(&path);
                // A silent video ("animation") has nothing to mute.
                media.set_muted(imp.muted.get() || data.video.is_animation);
                imp.mute_button.set_visible(!data.video.is_animation);
                self.update_mute_button();
                imp.picture.set_paintable(Some(&media));
                imp.media.replace(Some(media.clone()));
                self.content_ready(&story, model::story::story_duration(&story.content));
                // `on_frame` starts and pauses the pipeline from here on.
                let paused = imp
                    .playback
                    .borrow()
                    .as_ref()
                    .is_none_or(|playback| playback.is_paused());
                if !paused && ui::activity::should_animate(self) {
                    media.play();
                }
            }
            StoryContent::Live(_) => {
                self.show_unavailable(
                    "camera-video-symbolic",
                    &gettext("Live stories are not supported yet"),
                    None,
                );
            }
            StoryContent::Unsupported => {
                self.show_unavailable(
                    "dialog-information-symbolic",
                    &gettext("This story is not supported by this version of Paper Plane"),
                    None,
                );
            }
        }
    }

    /// Everything around the content: time, privacy badge, caption, reply
    /// row, views, menu. Safe to call again when the story changes.
    fn apply_details(&self, story: &tdlib::types::Story) {
        let imp = self.imp();

        let mut time = super::relative_time(story.date);
        if story.is_edited {
            time = format!("{time} · {}", gettext("edited"));
        }
        if story.is_being_posted {
            time = gettext("Posting…");
        }
        imp.time.set_label(&time);

        match StoryPrivacy::from_td(&story.privacy_settings).kind.badge() {
            Some((icon_name, label)) => {
                imp.badge_icon.set_icon_name(Some(icon_name));
                imp.badge_label.set_label(&label);
                imp.badge.set_visible(true);
            }
            None => imp.badge.set_visible(false),
        }

        if story.caption.text.is_empty() {
            imp.caption.set_visible(false);
        } else {
            imp.caption
                .set_markup(&utils::parse_formatted_text(story.caption.clone()));
            imp.caption.set_visible(true);
        }

        let is_live = matches!(story.content, tdlib::enums::StoryContent::Live(_));
        // Reactions are for other people's stories; own ones show the views.
        let is_own = self
            .session()
            .try_chat(story.poster_chat_id)
            .is_some_and(|chat| chat.is_own_chat());
        let can_react = !is_live && !is_own;
        imp.reply_box.set_visible(story.can_be_replied || can_react);
        imp.reply_entry.set_visible(story.can_be_replied);
        imp.heart_button.set_visible(can_react);
        if story.chosen_reaction_type.is_some() {
            imp.heart_button.add_css_class("story-reacted");
            imp.heart_button
                .set_tooltip_text(Some(&gettext("Remove Reaction")));
        } else {
            imp.heart_button.remove_css_class("story-reacted");
            imp.heart_button.set_tooltip_text(Some(&gettext("Like")));
        }

        if story.can_get_interactions {
            let views = story
                .interaction_info
                .as_ref()
                .map_or(0, |info| info.view_count);
            let reactions = story
                .interaction_info
                .as_ref()
                .map_or(0, |info| info.reaction_count);
            let mut label = if views == 0 {
                gettext("No views yet")
            } else {
                ngettext_f(
                    "{num} view",
                    "{num} views",
                    views as u32,
                    &[("num", &views.to_string())],
                )
            };
            if reactions > 0 {
                label = format!("{label} · {HEART} {reactions}");
            }
            imp.views_button.set_label(&label);
            imp.views_button.set_visible(true);
        } else {
            imp.views_button.set_visible(false);
        }

        let menu = gio::Menu::new();
        let section = gio::Menu::new();
        if story.can_be_edited {
            section.append(Some(&gettext("Edit Caption")), Some("story.edit-caption"));
        }
        if story.can_set_privacy_settings {
            section.append(Some(&gettext("Who Can See")), Some("story.edit-privacy"));
        }
        if story.can_toggle_is_posted_to_chat_page {
            let label = if story.is_posted_to_chat_page {
                gettext("Remove from Profile")
            } else {
                gettext("Post to Profile")
            };
            section.append(Some(&label), Some("story.toggle-profile"));
        }
        menu.append_section(None, &section);
        let section = gio::Menu::new();
        if story.can_be_forwarded {
            section.append(Some(&gettext("Share…")), Some("story.share"));
        }
        section.append(Some(&gettext("Open Chat")), Some("story.open-chat"));
        if story.can_be_deleted {
            section.append(Some(&gettext("Delete Story")), Some("story.delete"));
        }
        menu.append_section(None, &section);
        imp.menu_button.set_menu_model(Some(&menu));
        imp.menu_button.set_visible(true);
    }

    fn toast(&self, text: &str) {
        self.imp().toasts.add_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }

    fn current_story(&self) -> Option<Rc<tdlib::types::Story>> {
        self.imp().story.borrow().clone()
    }

    // ---- Actions on the story ---------------------------------------

    fn send_reply(&self) {
        let imp = self.imp();
        let Some(story) = self.current_story() else {
            return;
        };
        let text = imp.reply_entry.text().trim().to_owned();
        if text.is_empty() || !story.can_be_replied {
            return;
        }
        imp.reply_entry.set_text("");
        // Give the focus back to the story so the timer resumes.
        imp.root.grab_focus();
        self.set_paused(PauseReason::Typing, false);

        let client_id = self.client_id();
        let (chat_id, story_id) = (story.poster_chat_id, story.id);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let content = tdlib::enums::InputMessageContent::InputMessageText(
                    tdlib::types::InputMessageText {
                        text: tdlib::types::FormattedText {
                            text,
                            entities: Vec::new(),
                        },
                        link_preview_options: None,
                        clear_draft: false,
                    },
                );
                let reply_to = tdlib::enums::InputMessageReplyTo::Story(
                    tdlib::types::InputMessageReplyToStory {
                        story_poster_chat_id: chat_id,
                        story_id,
                    },
                );
                // A reply to a story goes to the chat with its poster.
                match tdlib::functions::send_message(
                    chat_id,
                    None,
                    Some(reply_to),
                    None,
                    content,
                    client_id,
                )
                .await
                {
                    Ok(_) => obj.toast(&gettext("Reply sent")),
                    Err(e) => {
                        log::warn!("Failed to reply to a story: {e:?}");
                        obj.toast(&e.message);
                    }
                }
            }
        ));
    }

    fn toggle_reaction(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let reaction = if story.chosen_reaction_type.is_some() {
            None
        } else {
            Some(tdlib::enums::ReactionType::Emoji(
                tdlib::types::ReactionTypeEmoji {
                    emoji: HEART.to_owned(),
                },
            ))
        };

        // Show the result right away; `updateStory` confirms it.
        let mut optimistic = (*story).clone();
        optimistic.chosen_reaction_type = reaction.clone();
        let optimistic = self.session().story_store().cache_story(optimistic);
        self.imp().story.replace(Some(optimistic.clone()));
        self.apply_details(&optimistic);

        let client_id = self.client_id();
        let (chat_id, story_id) = (story.poster_chat_id, story.id);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = tdlib::functions::set_story_reaction(
                    chat_id, story_id, reaction, true, client_id,
                )
                .await
                {
                    log::warn!("Failed to set a story reaction: {e:?}");
                    obj.toast(&e.message);
                    // Roll back if that story is still on screen.
                    if obj.current_key() == Some((chat_id, story_id)) {
                        let story = obj.session().story_store().cache_story((*story).clone());
                        obj.imp().story.replace(Some(story.clone()));
                        obj.apply_details(&story);
                    }
                }
            }
        ));
    }

    /// Runs `future` with the story paused behind a covering dialog.
    fn with_overlay<F: std::future::Future<Output = ()> + 'static>(&self, future: F) {
        self.set_paused(PauseReason::Overlay, true);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                future.await;
                obj.set_paused(PauseReason::Overlay, false);
            }
        ));
    }

    fn show_viewers(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let dialog = super::viewers::viewers_dialog(self.session(), &story);
        self.set_paused(PauseReason::Overlay, true);
        dialog.connect_closed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.set_paused(PauseReason::Overlay, false)
        ));
        dialog.present(Some(self));
    }

    fn edit_caption(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let obj = self.clone();
        self.with_overlay(async move {
            if let Err(e) = super::post::edit_caption(&obj, obj.session(), &story).await {
                obj.toast(&e.message);
            }
        });
    }

    fn edit_privacy(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let dialog = super::post::privacy_dialog(self.session(), &story);
        self.set_paused(PauseReason::Overlay, true);
        dialog.connect_closed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.set_paused(PauseReason::Overlay, false)
        ));
        dialog.present(Some(self));
    }

    fn toggle_posted_to_profile(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let client_id = self.client_id();
        let posted = !story.is_posted_to_chat_page;
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::toggle_story_is_posted_to_chat_page(
                    story.poster_chat_id,
                    story.id,
                    posted,
                    client_id,
                )
                .await
                {
                    Ok(()) => obj.toast(&if posted {
                        gettext("The story stays on the profile after it expires")
                    } else {
                        gettext("The story was removed from the profile")
                    }),
                    Err(e) => obj.toast(&e.message),
                }
            }
        ));
    }

    fn delete_story(&self) {
        let Some(story) = self.current_story() else {
            return;
        };
        let obj = self.clone();
        self.with_overlay(async move {
            let dialog = ui::destructive_confirmation_dialog(
                &gettext("Delete Story?"),
                &gettext("The story will be deleted for everyone."),
                ("cancel", &gettext("_Cancel")),
                ("confirm", &gettext("_Delete")),
            );
            if dialog.choose_future(Some(&obj)).await != "confirm" {
                return;
            }
            // The viewer moves on when `updateStoryDeleted` arrives.
            if let Err(e) =
                tdlib::functions::delete_story(story.poster_chat_id, story.id, obj.client_id())
                    .await
            {
                obj.toast(&e.message);
            }
        });
    }

    /// Shares the story into a chat (`inputMessageStory`). The chat picker
    /// belongs to the main window, so the viewer makes way for it.
    fn share_story(&self) {
        let Some(story) = self.current_story().filter(|story| story.can_be_forwarded) else {
            return;
        };
        let Some(session) = super::ui_session_for(self, self.session()) else {
            return;
        };
        self.close();
        let parent = session.root().and_downcast::<gtk::Window>();
        ui::ForwardWindow::new_for_story(
            parent.as_ref(),
            &session,
            story.poster_chat_id,
            story.id,
        )
        .present();
    }

    fn open_chat(&self) {
        let Some((chat_id, _)) = self.current_key() else {
            return;
        };
        let session = super::ui_session_for(self, self.session());
        self.close();
        if let Some(session) = session {
            session.select_chat(chat_id);
        }
    }
}

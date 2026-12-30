//! The compact bar of the session audio player: previous / play-pause / next,
//! the title of the loaded item (a click shows its message in the chat), the
//! elapsed time, the voice-note speed button and close.
//!
//! The bar is hidden while nothing is loaded. To use it, place
//! `$PaplAudioPlayerBar { session: … }` (or call [`AudioPlayerBar::set_session`])
//! under a chat header; it needs nothing else from its host.

use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;
use crate::utils::playlist;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/components/audio_player_bar.ui")]
    #[properties(wrapper_type = super::AudioPlayerBar)]
    pub(crate) struct AudioPlayerBar {
        /// The session whose audio player the bar controls.
        #[property(get, set = Self::set_session, explicit_notify, nullable)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) watch: model::AudioPlayerWatch,
        /// The message whose title the labels currently show.
        pub(super) shown: RefCell<Option<model::Message>>,
        #[template_child]
        pub(super) previous_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) next_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) subtitle_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) time_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) rate_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) progress_bar: TemplateChild<gtk::ProgressBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AudioPlayerBar {
        const NAME: &'static str = "PaplAudioPlayerBar";
        type Type = super::AudioPlayerBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("audioplayerbar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for AudioPlayerBar {
        fn dispose(&self) {
            self.watch.disconnect();
            let mut child = self.obj().first_child();
            while let Some(child_) = child {
                child = child_.next_sibling();
                child_.unparent();
            }
        }
    }

    impl WidgetImpl for AudioPlayerBar {}

    #[gtk::template_callbacks]
    impl AudioPlayerBar {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = self.obj();
            if self.session.upgrade().as_ref() == session {
                return;
            }
            self.session.set(session);
            match session {
                Some(session) => {
                    let player = session.audio_player();
                    self.watch.connect(
                        &player,
                        clone!(
                            #[weak]
                            obj,
                            move |player| obj.sync(Some(player))
                        ),
                    );
                    obj.sync(Some(&player));
                }
                None => {
                    self.watch.disconnect();
                    obj.sync(None);
                }
            }
            obj.notify_session();
        }

        #[template_callback]
        fn on_previous_clicked(&self) {
            if let Some(player) = self.watch.player() {
                player.previous();
            }
        }

        #[template_callback]
        fn on_play_clicked(&self) {
            if let Some(player) = self.watch.player() {
                player.toggle();
            }
        }

        #[template_callback]
        fn on_next_clicked(&self) {
            if let Some(player) = self.watch.player() {
                player.next();
            }
        }

        #[template_callback]
        fn on_rate_clicked(&self) {
            if let Some(player) = self.watch.player() {
                player.cycle_rate();
            }
        }

        #[template_callback]
        fn on_close_clicked(&self) {
            if let Some(player) = self.watch.player() {
                player.close();
            }
        }

        /// Shows the message of the loaded item in its chat.
        #[template_callback]
        fn on_title_clicked(&self) {
            let Some(message) = self.watch.player().and_then(|player| player.message()) else {
                return;
            };
            if let Some(session) = utils::ancestor::<_, ui::Session>(&*self.obj()) {
                session.select_chat_and_reveal(message.chat_().id(), message.id());
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct AudioPlayerBar(ObjectSubclass<imp::AudioPlayerBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl AudioPlayerBar {
    /// Mirrors the player into the bar; `None` (or a closed player) hides it.
    fn sync(&self, player: Option<&model::AudioPlayer>) {
        let imp = self.imp();
        let message = player.and_then(|player| player.message());
        self.set_visible(message.is_some());

        let Some((player, message)) = player.zip(message) else {
            imp.shown.replace(None);
            return;
        };

        // Labels and the speed button change only with the loaded item.
        if imp.shown.borrow().as_ref() != Some(&message) {
            imp.shown.replace(Some(message));
            imp.title_label.set_label(&player.title());
            let subtitle = player.subtitle();
            imp.subtitle_label.set_label(&subtitle);
            imp.subtitle_label.set_visible(!subtitle.is_empty());
            imp.rate_button
                .set_visible(player.is_voice() && model::AUDIO_RATE_SUPPORTED);
        }

        let (icon, tooltip) = if player.playing() {
            ("media-playback-pause-symbolic", gettext("Pause"))
        } else {
            ("media-playback-start-symbolic", gettext("Play"))
        };
        if imp.play_button.icon_name().as_deref() != Some(icon) {
            imp.play_button.set_icon_name(icon);
            imp.play_button.set_tooltip_text(Some(&tooltip));
        }
        imp.previous_button
            .set_sensitive(player.has_previous() || player.position() > 3.0);
        imp.next_button.set_sensitive(player.has_next());

        let rate = playlist::format_rate(player.rate());
        if imp.rate_button.label().as_deref() != Some(rate.as_str()) {
            imp.rate_button.set_label(&rate);
        }

        // Position ticks arrive many times a second: repaint only on screen
        // and only when the text actually changes.
        if self.is_mapped() {
            let (position, duration) = (player.position(), player.duration());
            let text = playlist::format_progress(position, duration);
            if imp.time_label.label() != text {
                imp.time_label.set_label(&text);
            }
            imp.progress_bar
                .set_fraction(playlist::progress_fraction(position, duration));
        }
    }
}

//! Account-level state pushed by the server: options, service notifications,
//! terms of service, unconfirmed sessions, suggested actions, the speech
//! recognition trial and the emoji chat themes.
//!
//! Each piece is stored on the session and announced through a signal, so a
//! consumer created after the update (the session widget is built after the
//! queued updates are replayed) still finds the current value.

use glib::prelude::*;
use glib::subclass::prelude::*;
use gtk::glib;

use super::ClientStateSession;

/// What a service notification asks of the user, from its `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ServiceNotificationKind {
    /// A message to read and dismiss.
    Info,
    /// The server is dropping the authorization key: "Cancel" and "Log out"
    /// must be offered, and logging out destroys all local data.
    AuthKeyDrop,
}

impl ServiceNotificationKind {
    /// TDLib: "If type begins with "AUTH_KEY_DROP_", then two buttons
    /// "Cancel" and "Log out" must be shown under notification".
    pub(crate) fn from_type(notification_type: &str) -> Self {
        if notification_type.starts_with("AUTH_KEY_DROP_") {
            Self::AuthKeyDrop
        } else {
            Self::Info
        }
    }
}

/// A service notification waiting to be shown.
#[derive(Clone, Debug)]
pub(crate) struct ServiceNotification {
    pub(crate) kind: ServiceNotificationKind,
    pub(crate) content: tdlib::enums::MessageContent,
}

/// Terms of service the user has not accepted yet.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingTermsOfService {
    pub(crate) id: String,
    pub(crate) terms: tdlib::types::TermsOfService,
}

/// Applies an `updateSuggestedActions` to the current list, keeping the
/// order in which the actions were suggested. Returns whether it changed.
pub(crate) fn apply_suggested_actions(
    current: &mut Vec<tdlib::enums::SuggestedAction>,
    added: Vec<tdlib::enums::SuggestedAction>,
    removed: &[tdlib::enums::SuggestedAction],
) -> bool {
    let before = current.len();
    current.retain(|action| !removed.contains(action));
    let mut changed = current.len() != before;
    for action in added {
        if !current.contains(&action) {
            current.push(action);
            changed = true;
        }
    }
    changed
}

impl ClientStateSession {
    /// The integer value of a TDLib option (`message_text_length_max`,
    /// `pinned_chat_count_max`, …), `None` while TDLib has not announced it.
    pub(crate) fn option_i64(&self, name: &str) -> Option<i64> {
        self.imp().options.borrow().i64(name)
    }

    /// The string value of a TDLib option.
    // allow(dead_code): part of the option interface, for `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn option_string(&self, name: &str) -> Option<String> {
        self.imp().options.borrow().string(name)
    }

    /// The boolean value of a TDLib option.
    // allow(dead_code): part of the option interface, for `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn option_bool(&self, name: &str) -> Option<bool> {
        self.imp().options.borrow().bool(name)
    }

    /// Calls `f` with the option's name whenever a TDLib option changes its
    /// value (the `option-changed` signal).
    // allow(dead_code): part of the option interface, for `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn connect_option_changed<F: Fn(&Self, &str) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("option-changed", false, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let name = values[1].get::<String>().unwrap();
            f(&obj, &name);
            None
        })
    }

    pub(super) fn handle_option_update(&self, update: tdlib::types::UpdateOption) {
        let changed = self
            .imp()
            .options
            .borrow_mut()
            .apply(&update.name, update.value);
        if changed {
            self.emit_by_name::<()>("option-changed", &[&update.name]);
        }
    }

    /// Connects to one of the argument-less state signals of this file.
    fn connect_state_signal<F: Fn(&Self) + 'static>(
        &self,
        signal: &str,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local(signal, false, move |values| {
            f(&values[0].get::<Self>().unwrap());
            None
        })
    }

    // Service notifications ------------------------------------------------

    pub(super) fn handle_service_notification(
        &self,
        update: tdlib::types::UpdateServiceNotification,
    ) {
        self.imp()
            .service_notifications
            .borrow_mut()
            .push_back(ServiceNotification {
                kind: ServiceNotificationKind::from_type(&update.r#type),
                content: update.content,
            });
        self.emit_by_name::<()>("service-notification", &[]);
    }

    /// Takes the oldest service notification not shown yet. TDLib requires a
    /// popup for each; they queue here until a window can show them.
    pub(crate) fn take_service_notification(&self) -> Option<ServiceNotification> {
        self.imp().service_notifications.borrow_mut().pop_front()
    }

    /// Emitted when a service notification was queued.
    pub(crate) fn connect_service_notification<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("service-notification", f)
    }

    // Terms of service -----------------------------------------------------

    pub(super) fn handle_terms_of_service(&self, update: tdlib::types::UpdateTermsOfService) {
        let pending = PendingTermsOfService {
            id: update.terms_of_service_id,
            terms: update.terms_of_service,
        };
        if self.imp().terms_of_service.borrow().as_ref() == Some(&pending) {
            return;
        }
        self.imp().terms_of_service.replace(Some(pending));
        self.emit_by_name::<()>("terms-of-service-changed", &[]);
    }

    /// The terms of service waiting for the user's decision, if any.
    pub(crate) fn pending_terms_of_service(&self) -> Option<PendingTermsOfService> {
        self.imp().terms_of_service.borrow().clone()
    }

    /// Forgets the pending terms once they were accepted.
    pub(crate) fn clear_terms_of_service(&self, id: &str) {
        let is_current = self
            .imp()
            .terms_of_service
            .borrow()
            .as_ref()
            .is_some_and(|pending| pending.id == id);
        if is_current {
            self.imp().terms_of_service.replace(None);
            self.emit_by_name::<()>("terms-of-service-changed", &[]);
        }
    }

    pub(crate) fn connect_terms_of_service_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("terms-of-service-changed", f)
    }

    // Unconfirmed session --------------------------------------------------

    pub(super) fn handle_unconfirmed_session(
        &self,
        update: tdlib::types::UpdateUnconfirmedSession,
    ) {
        if *self.imp().unconfirmed_session.borrow() == update.session {
            return;
        }
        self.imp().unconfirmed_session.replace(update.session);
        self.emit_by_name::<()>("unconfirmed-session-changed", &[]);
    }

    /// The first session waiting for an "Is it you?" answer, if any.
    pub(crate) fn unconfirmed_session(&self) -> Option<tdlib::types::UnconfirmedSession> {
        self.imp().unconfirmed_session.borrow().clone()
    }

    pub(crate) fn connect_unconfirmed_session_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("unconfirmed-session-changed", f)
    }

    // Suggested actions ----------------------------------------------------

    pub(super) fn handle_suggested_actions(&self, update: tdlib::types::UpdateSuggestedActions) {
        let changed = apply_suggested_actions(
            &mut self.imp().suggested_actions.borrow_mut(),
            update.added_actions,
            &update.removed_actions,
        );
        if changed {
            self.emit_by_name::<()>("suggested-actions-changed", &[]);
        }
    }

    /// The actions the server currently suggests, oldest first.
    pub(crate) fn suggested_actions(&self) -> Vec<tdlib::enums::SuggestedAction> {
        self.imp().suggested_actions.borrow().clone()
    }

    pub(crate) fn connect_suggested_actions_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("suggested-actions-changed", f)
    }

    // Speech recognition trial ---------------------------------------------

    pub(super) fn handle_speech_recognition_trial(
        &self,
        update: tdlib::types::UpdateSpeechRecognitionTrial,
    ) {
        if self.imp().speech_recognition_trial.borrow().as_ref() == Some(&update) {
            return;
        }
        self.imp().speech_recognition_trial.replace(Some(update));
        self.emit_by_name::<()>("speech-recognition-trial-changed", &[]);
    }

    /// The free speech recognition allowance of a non-Premium account, as
    /// last announced by `updateSpeechRecognitionTrial`.
    // allow(dead_code): read by the voice message rows in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn speech_recognition_trial(
        &self,
    ) -> Option<tdlib::types::UpdateSpeechRecognitionTrial> {
        self.imp().speech_recognition_trial.borrow().clone()
    }

    // allow(dead_code): for the voice message rows in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn connect_speech_recognition_trial_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("speech-recognition-trial-changed", f)
    }

    // Emoji chat themes ----------------------------------------------------

    pub(super) fn handle_emoji_chat_themes(&self, update: tdlib::types::UpdateEmojiChatThemes) {
        self.imp().emoji_chat_themes.replace(update.chat_themes);
        self.emit_by_name::<()>("emoji-chat-themes-changed", &[]);
    }

    /// The emoji chat theme with the given name (the emoji itself), from
    /// `updateEmojiChatThemes`.
    // allow(dead_code): read by the chat theme code in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn emoji_chat_theme(&self, name: &str) -> Option<tdlib::types::EmojiChatTheme> {
        self.imp()
            .emoji_chat_themes
            .borrow()
            .iter()
            .find(|theme| theme.name == name)
            .cloned()
    }

    /// All emoji chat themes, in the server's order.
    // allow(dead_code): for a chat theme picker in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn emoji_chat_themes(&self) -> Vec<tdlib::types::EmojiChatTheme> {
        self.imp().emoji_chat_themes.borrow().clone()
    }

    // allow(dead_code): for the chat theme code in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn connect_emoji_chat_themes_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_state_signal("emoji-chat-themes-changed", f)
    }
}

impl ClientStateSession {
    /// The emoji that can currently be used as reactions, in the server's
    /// order (`updateActiveEmojiReactions`).
    pub(crate) fn active_emoji_reactions(&self) -> Vec<String> {
        self.imp().active_emoji_reactions.borrow().clone()
    }

    pub(super) fn handle_active_emoji_reactions(
        &self,
        update: tdlib::types::UpdateActiveEmojiReactions,
    ) {
        self.imp().active_emoji_reactions.replace(update.emojis);
    }
}

/// The signals declared by this file, for `ObjectImpl::signals`.
pub(super) fn signals() -> Vec<glib::subclass::Signal> {
    use glib::subclass::Signal;

    vec![
        Signal::builder("option-changed")
            .param_types([String::static_type()])
            .build(),
        Signal::builder("service-notification").build(),
        Signal::builder("terms-of-service-changed").build(),
        Signal::builder("unconfirmed-session-changed").build(),
        Signal::builder("suggested-actions-changed").build(),
        Signal::builder("speech-recognition-trial-changed").build(),
        Signal::builder("emoji-chat-themes-changed").build(),
    ]
}

#[cfg(test)]
mod tests {
    use tdlib::enums::SuggestedAction;

    use super::*;

    #[test]
    fn auth_key_drop_types_require_log_out() {
        assert_eq!(
            ServiceNotificationKind::from_type("AUTH_KEY_DROP_DUPLICATE"),
            ServiceNotificationKind::AuthKeyDrop
        );
        assert_eq!(
            ServiceNotificationKind::from_type("AUTH_KEY_DROP_"),
            ServiceNotificationKind::AuthKeyDrop
        );
    }

    #[test]
    fn other_types_are_plain_notifications() {
        for notification_type in ["", "update_app", "AUTH_KEY_DROP", "X_AUTH_KEY_DROP_Y"] {
            assert_eq!(
                ServiceNotificationKind::from_type(notification_type),
                ServiceNotificationKind::Info,
                "{notification_type}"
            );
        }
    }

    #[test]
    fn suggested_actions_add_and_remove() {
        let mut actions = Vec::new();
        assert!(apply_suggested_actions(
            &mut actions,
            vec![SuggestedAction::CheckPassword, SuggestedAction::SetBirthdate],
            &[],
        ));
        assert_eq!(
            actions,
            [SuggestedAction::CheckPassword, SuggestedAction::SetBirthdate]
        );

        // Re-adding a known action and removing an unknown one change nothing.
        assert!(!apply_suggested_actions(
            &mut actions,
            vec![SuggestedAction::CheckPassword],
            &[SuggestedAction::CheckPhoneNumber],
        ));

        assert!(apply_suggested_actions(
            &mut actions,
            vec![SuggestedAction::CheckPhoneNumber],
            &[SuggestedAction::CheckPassword],
        ));
        assert_eq!(
            actions,
            [SuggestedAction::SetBirthdate, SuggestedAction::CheckPhoneNumber]
        );
    }
}

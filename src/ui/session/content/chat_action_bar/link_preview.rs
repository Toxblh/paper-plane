//! The link preview shown above the entry while a message with a link is
//! being typed, and the `linkPreviewOptions` the message is sent with.

use std::time::Duration;

use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::sending::effective_permissions;
use crate::model;
use crate::utils;

/// How long typing must pause before the server is asked for a preview.
const DEBOUNCE: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum PreviewMedia {
    /// Leave the size to the server.
    #[default]
    Auto,
    Small,
    Large,
}

/// The user's link preview choices for the message being written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct LinkPreviewState {
    /// URL of the preview currently shown, as the server resolved it.
    pub(super) url: Option<String>,
    /// The link (as typed) whose preview the user closed.
    pub(super) dismissed: Option<String>,
    pub(super) above_text: bool,
    pub(super) media: PreviewMedia,
}

impl LinkPreviewState {
    /// The options to send with a message whose first link (as typed) is
    /// `typed_link`: disabled when the user closed the preview of that link,
    /// the chosen placement and size while a preview is shown, and the
    /// server default (`None`) otherwise.
    pub(super) fn options(&self, typed_link: Option<&str>) -> Option<tdlib::types::LinkPreviewOptions> {
        let typed_link = typed_link?;
        if self.dismissed.as_deref() == Some(typed_link) {
            return Some(tdlib::types::LinkPreviewOptions {
                is_disabled: true,
                ..Default::default()
            });
        }
        let url = self.url.clone()?;
        Some(tdlib::types::LinkPreviewOptions {
            is_disabled: false,
            url,
            force_small_media: self.media == PreviewMedia::Small,
            force_large_media: self.media == PreviewMedia::Large,
            show_above_text: self.above_text,
        })
    }
}

impl ChatActionBar {
    fn entry_text(&self) -> String {
        self.imp()
            .message_entry
            .formatted_text()
            .map(|text| text.0.text)
            .unwrap_or_default()
    }

    pub(super) fn link_preview_options(&self) -> Option<tdlib::types::LinkPreviewOptions> {
        let text = self.entry_text();
        self.imp()
            .link_preview
            .borrow()
            .options(utils::compose::first_url(&text))
    }

    /// Whether previews may be requested here at all. Secret chats are left
    /// out: asking for a preview would hand the link to the server.
    fn link_previews_allowed(&self) -> bool {
        self.chat().is_some_and(|chat| {
            !matches!(chat.chat_type(), model::ChatType::Secret(_))
                && effective_permissions(&chat).can_add_link_previews
        })
    }

    /// Called on every text change: restarts the debounce for the first link
    /// in the text, or hides the bar when there is none.
    pub(super) fn schedule_link_preview(&self) {
        let imp = self.imp();
        imp.link_preview_generation
            .set(imp.link_preview_generation.get().wrapping_add(1));
        if let Some(source) = imp.link_preview_debounce.take() {
            source.remove();
        }

        let text = self.entry_text();
        let link = utils::compose::first_url(&text);
        let dismissed = imp.link_preview.borrow().dismissed.clone();
        match link {
            None => {
                // The link is gone; forget the choices made for it.
                imp.link_preview.replace(LinkPreviewState::default());
                self.hide_link_preview();
                return;
            }
            Some(link) if dismissed.as_deref() == Some(link) => {
                self.hide_link_preview();
                return;
            }
            Some(_) => {
                if dismissed.is_some() {
                    imp.link_preview.borrow_mut().dismissed = None;
                }
            }
        }
        if !self.link_previews_allowed() {
            self.hide_link_preview();
            return;
        }

        let generation = imp.link_preview_generation.get();
        let source = glib::timeout_add_local_once(
            DEBOUNCE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().link_preview_debounce.replace(None);
                    obj.fetch_link_preview(text, generation);
                }
            ),
        );
        imp.link_preview_debounce.replace(Some(source));
    }

    fn fetch_link_preview(&self, text: String, generation: u64) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let text = tdlib::types::FormattedText {
                    text,
                    entities: Vec::new(),
                };
                let result = tdlib::functions::get_link_preview(text, None, client_id).await;
                let imp = obj.imp();
                if imp.link_preview_generation.get() != generation {
                    // The text changed meanwhile; that request owns the bar.
                    return;
                }
                match result {
                    Ok(tdlib::enums::LinkPreview::LinkPreview(preview)) => {
                        let title = if preview.site_name.is_empty() {
                            preview.display_url.clone()
                        } else {
                            preview.site_name.clone()
                        };
                        let description = if preview.title.is_empty() {
                            preview.description.text.clone()
                        } else {
                            preview.title.clone()
                        };
                        imp.link_preview.borrow_mut().url = Some(preview.url);
                        imp.link_preview_title_label.set_text(Some(&title));
                        imp.link_preview_description_label
                            .set_text(Some(&description));
                        imp.link_preview_revealer.set_reveal_child(true);
                    }
                    // No preview for this text (a 404), or the request failed.
                    Err(_) => obj.hide_link_preview(),
                }
            }
        ));
    }

    fn hide_link_preview(&self) {
        let imp = self.imp();
        imp.link_preview.borrow_mut().url = None;
        imp.link_preview_revealer.set_reveal_child(false);
    }

    /// The close button of the preview bar: no preview for this link.
    pub(super) fn dismiss_link_preview(&self) {
        let text = self.entry_text();
        let link = utils::compose::first_url(&text).map(str::to_owned);
        self.imp().link_preview.borrow_mut().dismissed = link;
        self.hide_link_preview();
    }

    pub(super) fn toggle_link_preview_above(&self) {
        let mut state = self.imp().link_preview.borrow_mut();
        state.above_text = !state.above_text;
    }

    pub(super) fn set_link_preview_media(&self, media: &str) {
        self.imp().link_preview.borrow_mut().media = match media {
            "small" => PreviewMedia::Small,
            "large" => PreviewMedia::Large,
            _ => PreviewMedia::Auto,
        };
    }

    /// Drops the preview state with the text it belonged to (chat switch,
    /// message sent).
    pub(super) fn reset_link_preview(&self) {
        let imp = self.imp();
        if let Some(source) = imp.link_preview_debounce.take() {
            source.remove();
        }
        imp.link_preview_generation
            .set(imp.link_preview_generation.get().wrapping_add(1));
        imp.link_preview.replace(LinkPreviewState::default());
        imp.link_preview_revealer.set_reveal_child(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_link_means_default_options() {
        let state = LinkPreviewState {
            url: Some(String::from("https://example.org/")),
            ..Default::default()
        };
        assert_eq!(state.options(None), None);
        assert_eq!(LinkPreviewState::default().options(Some("example.org")), None);
    }

    #[test]
    fn dismissed_link_disables_the_preview() {
        let state = LinkPreviewState {
            url: None,
            dismissed: Some(String::from("example.org")),
            ..Default::default()
        };
        let options = state.options(Some("example.org")).unwrap();
        assert!(options.is_disabled);
        // Another link typed later is not affected by the old dismissal.
        assert_eq!(state.options(Some("gnome.org")), None);
    }

    #[test]
    fn shown_preview_carries_url_placement_and_size() {
        let state = LinkPreviewState {
            url: Some(String::from("https://example.org/")),
            dismissed: None,
            above_text: true,
            media: PreviewMedia::Large,
        };
        let options = state.options(Some("example.org")).unwrap();
        assert!(!options.is_disabled);
        assert_eq!(options.url, "https://example.org/");
        assert!(options.show_above_text);
        assert!(options.force_large_media);
        assert!(!options.force_small_media);

        let small = LinkPreviewState {
            media: PreviewMedia::Small,
            ..state
        };
        let options = small.options(Some("example.org")).unwrap();
        assert!(options.force_small_media && !options.force_large_media);
    }
}

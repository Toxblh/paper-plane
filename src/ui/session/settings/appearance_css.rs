//! Applies the stored message text size and bubble corner radius.
//!
//! The values become a small stylesheet on top of the application one. At the
//! defaults nothing is added, so the application stylesheet (which may round
//! the corners of grouped bubbles differently) stays in charge.

use std::cell::OnceCell;

use gtk::gdk;
use gtk::gio;
use gtk::prelude::*;

use crate::utils;

const TEXT_SIZE_KEY: &str = "message-text-size";
const CORNER_RADIUS_KEY: &str = "message-corner-radius";

const DEFAULT_TEXT_SIZE: i32 = 100;
const DEFAULT_CORNER_RADIUS: i32 = 12;

thread_local! {
    /// The settings object and provider, kept for the life of the application
    /// so that the `changed` handlers stay connected.
    static STATE: OnceCell<(gio::Settings, gtk::CssProvider)> = const { OnceCell::new() };
}

/// The override stylesheet for a text size (percent) and a corner radius
/// (pixels). Empty at the defaults.
pub(crate) fn css_for(text_size: i32, corner_radius: i32) -> String {
    let mut css = String::new();
    if text_size != DEFAULT_TEXT_SIZE {
        let text_size = text_size.clamp(50, 300);
        css.push_str(&format!(
            "messagebubble messagelabel {{ font-size: {text_size}%; }}\n"
        ));
    }
    if corner_radius != DEFAULT_CORNER_RADIUS {
        let corner_radius = corner_radius.clamp(0, 30);
        css.push_str(&format!(
            "messagebubble {{ border-radius: {corner_radius}px; }}\n"
        ));
    }
    css
}

/// Installs the override stylesheet and keeps it in sync with the settings.
/// Call once, after GTK is initialised.
pub(crate) fn setup() {
    let Some(display) = gdk::Display::default() else {
        return;
    };

    STATE.with(|state| {
        if state.get().is_some() {
            return;
        }

        let settings: gio::Settings = (*utils::PaperPlaneSettings::default()).clone();
        let provider = gtk::CssProvider::new();
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );

        let apply = {
            let provider = provider.clone();
            move |settings: &gio::Settings| {
                provider.load_from_string(&css_for(
                    settings.int(TEXT_SIZE_KEY),
                    settings.int(CORNER_RADIUS_KEY),
                ));
            }
        };
        apply(&settings);
        for key in [TEXT_SIZE_KEY, CORNER_RADIUS_KEY] {
            let apply = apply.clone();
            settings.connect_changed(Some(key), move |settings, _| apply(settings));
        }

        _ = state.set((settings, provider));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_add_nothing() {
        assert_eq!(css_for(DEFAULT_TEXT_SIZE, DEFAULT_CORNER_RADIUS), "");
    }

    #[test]
    fn changed_values_become_rules() {
        let css = css_for(125, 4);
        assert!(css.contains("messagebubble messagelabel { font-size: 125%; }"));
        assert!(css.contains("messagebubble { border-radius: 4px; }"));

        assert!(!css_for(125, DEFAULT_CORNER_RADIUS).contains("border-radius"));
        assert!(!css_for(DEFAULT_TEXT_SIZE, 0).contains("font-size"));
        assert!(css_for(DEFAULT_TEXT_SIZE, 0).contains("border-radius: 0px"));
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        assert!(css_for(100_000, -5).contains("font-size: 300%"));
        assert!(css_for(100_000, -5).contains("border-radius: 0px"));
        assert!(css_for(1, 500).contains("font-size: 50%"));
        assert!(css_for(1, 500).contains("border-radius: 30px"));
    }
}

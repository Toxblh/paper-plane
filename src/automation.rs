//! Development-only UI automation bridge.
//!
//! This module registers a set of `GAction`s on the [`Application`] that let an
//! external driver observe and drive the running client without a mouse — the
//! foundation for a screenshot-and-verify development loop. It is **gated at
//! runtime** on `config::PROFILE == "Devel"`: on release builds
//! [`Application::setup_automation`] is a no-op and no actions are registered.
//!
//! Because `GApplication` automatically exports its action group on the session
//! bus via the `org.gtk.Actions` interface, these actions are invokable with
//! `gdbus` at the object path derived from the application id
//! (`/io/github/toxblh/Strizh/Devel`). For example:
//!
//! ```sh
//! # Take a screenshot of the current window.
//! gdbus call --session --dest io.github.toxblh.Strizh.Devel \
//!   --object-path /io/github/toxblh/Strizh/Devel \
//!   --method org.gtk.Actions.Activate auto-screenshot '[]' '{}'
//!
//! # Log in on the test data center, then submit the code.
//! gdbus call ... --method org.gtk.Actions.Activate auto-new-test-client '[]' '{}'
//! gdbus call ... --method org.gtk.Actions.Activate auto-submit-phone "[<'9996612345'>]" '{}'
//! gdbus call ... --method org.gtk.Actions.Activate auto-submit-code  "[<'11111'>]" '{}'
//!
//! # Open a chat, send a message, react to one.
//! gdbus call ... --method org.gtk.Actions.Activate auto-open-chat "[<int64 123>]" '{}'
//! gdbus call ... --method org.gtk.Actions.Activate auto-send-text "[<(int64 123, 'hi')>]" '{}'
//! gdbus call ... --method org.gtk.Actions.Activate auto-react "[<(int64 123, int64 456, '👍')>]" '{}'
//! ```
//!
//! Results that must be read back (screenshots, message dumps, the chat list)
//! are written under [`output_dir`], which lives in the user cache dir. Inside
//! the flatpak sandbox that maps, on the host, to
//! `~/.var/app/io.github.toxblh.Strizh.Devel/cache/automation/`.

use adw::prelude::*;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::application::Application;
use crate::config;
use crate::model;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

/// Directory where automation artifacts (screenshots, dumps) are written.
///
/// Created on demand; on the host this resolves to
/// `~/.var/app/io.github.toxblh.Strizh.Devel/cache/automation/`.
pub(crate) fn output_dir() -> std::path::PathBuf {
    let dir = glib::user_cache_dir().join("automation");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!(
            "Could not create automation output dir {}: {e:?}",
            dir.display()
        );
    }
    dir
}

thread_local! {
    /// The proxy editor last opened through `auto-proxy-editor`. An
    /// `Adw.Dialog` is not a `Gtk::Window`, so it never appears in
    /// `list_toplevels()`; the automation remembers it here to drive the
    /// check button. Weak so a closed editor is not kept alive.
    static LAST_PROXY_EDITOR: std::cell::RefCell<glib::WeakRef<ui::ProxyEditor>> =
        std::cell::RefCell::new(glib::WeakRef::new());
}

thread_local! {
    /// The logical size `auto-resize` asked for. While set, every window
    /// that opens is given the same size, as a phone shell maximises them all.
    static PHONE_SIZE: std::cell::Cell<Option<(i32, i32)>> =
        const { std::cell::Cell::new(None) };
    /// The scale `auto-shot-scale` asked for (0 = the plain 1× picture).
    static SHOT_SCALE: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Whether the top-level list is already watched for new windows.
    static PHONE_HOOKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The smallest side a touch target may have, in logical pixels.
const MIN_TOUCH_TARGET: i32 = 44;

impl Application {
    /// Registers the development-only automation actions. No-op on non-`Devel`
    /// builds.
    pub(crate) fn setup_automation(&self) {
        if config::PROFILE != "Devel" {
            return;
        }

        log::info!(
            "Development automation bridge enabled; artifacts written to {}",
            output_dir().display()
        );

        // Observation.
        self.add_auto_action("auto-screenshot", None, |app, _| app.auto_screenshot());
        self.add_auto_action("auto-inspect-history", None, |app, _| {
            app.auto_inspect_history();
        });
        self.add_auto_action("auto-inspect-user-info", None, |app, _| {
            app.auto_inspect_user_info();
        });
        // Generic: run any parameterless widget action of the session
        // ("session.show-preferences", "session.edit-profile", ...), so new
        // screens are reachable without a dedicated bridge action each.
        self.add_auto_action(
            "auto-session-action",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(name) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-session-action: missing action name");
                    return;
                };
                let window = app.main_window();
                match utils::descendant::<_, ui::Session>(&window) {
                    Some(session) => {
                        if let Err(e) = session.activate_action(&name, None) {
                            log::warn!("auto-session-action: {name}: {e}");
                        }
                    }
                    None => log::warn!("auto-session-action: no active session view"),
                }
            },
        );
        self.add_auto_action("auto-scroll-by", Some(glib::VariantTy::DOUBLE), |app, p| {
            let Some(delta) = p.and_then(glib::Variant::get::<f64>) else {
                log::warn!("auto-scroll-by: missing distance");
                return;
            };
            let window = app.main_window();
            let adjustment = utils::descendant::<_, ui::ChatHistory>(&window)
                .and_then(|history| utils::descendant::<_, gtk::ScrolledWindow>(&history))
                .map(|scrolled| scrolled.vadjustment());
            match adjustment {
                Some(adjustment) => adjustment.set_value(adjustment.value() + delta),
                None => log::warn!("auto-scroll-by: no open chat"),
            }
        });
        self.add_auto_action("auto-scroll-latest", None, |app, _| {
            app.auto_scroll_latest();
        });
        // From now on a line `pp-act t=… us=… before_draw_us=…` on stderr
        // for every frame of the main window that takes over 4 ms: what
        // an action (opening a chat, a search, a panel) costs its frames.
        self.add_auto_action("auto-watch-frames", None, |app, _| {
            let Some(clock) = app.main_window().frame_clock() else {
                log::warn!("auto-watch-frames: the window has no frame clock");
                return;
            };
            let began = std::rc::Rc::new(std::cell::Cell::new(None::<(std::time::Instant, i64)>));
            let before_draw = std::rc::Rc::new(std::cell::Cell::new(0.0f64));
            clock.connect_before_paint({
                let began = began.clone();
                move |_| began.set(Some((std::time::Instant::now(), glib::monotonic_time())))
            });
            clock.connect_layout({
                let (began, before_draw) = (began.clone(), before_draw.clone());
                move |_| {
                    if let Some((began, _)) = began.get() {
                        before_draw.set(began.elapsed().as_secs_f64() * 1e6);
                    }
                }
            });
            clock.connect_after_paint(move |_| {
                if let Some((start, at)) = began.take() {
                    let us = start.elapsed().as_secs_f64() * 1e6;
                    if us > utils::frame_stats::BUDGET_MS * 1000.0 {
                        eprintln!("pp-act t={at} us={us:.0} before_draw_us={:.0}", before_draw.get());
                    }
                }
            });
        });
        self.add_auto_action("auto-load-older", None, |app, _| {
            app.auto_load_older();
        });
        self.add_auto_action("auto-chat-back", None, |app, _| {
            app.auto_chat_back();
        });
        self.add_auto_action("auto-list-chats", None, |app, _| app.auto_list_chats());
        self.add_auto_action(
            "auto-list-messages",
            Some(glib::VariantTy::INT64),
            |app, p| {
                let Some(chat_id) = p.and_then(glib::Variant::get::<i64>) else {
                    log::warn!("auto-list-messages: missing or invalid parameters");
                    return;
                };
                app.auto_list_messages(chat_id);
            },
        );
        self.add_auto_action(
            "auto-describe-message",
            Some(glib::VariantTy::new("(xx)").unwrap()),
            |app, p| {
                let Some((chat_id, message_id)) = p.and_then(glib::Variant::get::<(i64, i64)>)
                else {
                    log::warn!("auto-describe-message: missing or invalid parameters");
                    return;
                };
                app.auto_describe_message(chat_id, message_id);
            },
        );

        // Login (test data center).
        self.add_auto_action("auto-new-test-client", None, |app, _| {
            app.main_window().client_manager_view().add_new_client(true);
        });
        self.add_auto_action(
            "auto-submit-phone",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(phone) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-submit-phone: missing or invalid parameters");
                    return;
                };
                app.auto_submit_phone(phone);
            },
        );
        self.add_auto_action(
            "auto-submit-code",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(code) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-submit-code: missing or invalid parameters");
                    return;
                };
                app.auto_submit_code(code);
            },
        );
        self.add_auto_action(
            "auto-submit-password",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(password) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-submit-password: missing or invalid parameters");
                    return;
                };
                app.auto_submit_password(password);
            },
        );

        self.add_auto_action("auto-open-chat", Some(glib::VariantTy::INT64), |app, p| {
            let Some(chat_id) = p.and_then(glib::Variant::get::<i64>) else {
                log::warn!("auto-open-chat: missing or invalid parameters");
                return;
            };
            app.auto_open_chat(chat_id);
        });
        self.add_auto_action(
            "auto-open-topic",
            Some(glib::VariantTy::new("(xi)").unwrap()),
            |app, p| {
                let Some((chat_id, forum_topic_id)) = p.and_then(glib::Variant::get::<(i64, i32)>)
                else {
                    log::warn!("auto-open-topic: missing or invalid parameters");
                    return;
                };
                app.auto_open_topic(chat_id, forum_topic_id);
            },
        );
        self.add_auto_action(
            "auto-dump-topics",
            Some(glib::VariantTy::INT64),
            |app, p| {
                let Some(chat_id) = p.and_then(glib::Variant::get::<i64>) else {
                    log::warn!("auto-dump-topics: missing or invalid parameters");
                    return;
                };
                app.auto_dump_topics(chat_id);
            },
        );
        self.add_auto_action("auto-user-info", Some(glib::VariantTy::INT64), |app, p| {
            let Some(chat_id) = p.and_then(glib::Variant::get::<i64>) else {
                log::warn!("auto-user-info: missing or invalid parameters");
                return;
            };
            app.auto_user_info(chat_id);
        });
        self.add_auto_action(
            "auto-chat-with-return",
            Some(glib::VariantTy::INT64),
            |app, p| {
                let Some(chat_id) = p.and_then(glib::Variant::get::<i64>) else {
                    log::warn!("auto-chat-with-return: missing or invalid parameters");
                    return;
                };
                app.auto_chat_with_return(chat_id);
            },
        );
        self.add_auto_action(
            "auto-send-text",
            Some(glib::VariantTy::new("(xs)").unwrap()),
            |app, p| {
                let Some((chat_id, text)) = p.and_then(glib::Variant::get::<(i64, String)>) else {
                    log::warn!("auto-send-text: missing or invalid parameters");
                    return;
                };
                app.auto_send_text(chat_id, text);
            },
        );
        self.add_auto_action(
            "auto-react",
            Some(glib::VariantTy::new("(xxs)").unwrap()),
            |app, p| {
                let Some((chat_id, message_id, emoji)) =
                    p.and_then(glib::Variant::get::<(i64, i64, String)>)
                else {
                    log::warn!("auto-react: missing or invalid parameters");
                    return;
                };
                app.auto_react(chat_id, message_id, emoji);
            },
        );
        self.add_auto_action("auto-show-proxies", None, |app, _| app.auto_show_proxies());
        self.add_auto_action("auto-proxy-editor", None, |app, _| {
            app.auto_proxy_editor();
        });
        self.add_auto_action("auto-proxy-check", None, |app, _| {
            app.auto_proxy_check();
        });
        self.add_auto_action(
            "auto-mention-type",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(text) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-mention-type: missing or invalid parameters");
                    return;
                };
                app.auto_mention_type(text);
            },
        );
        self.add_auto_action("auto-mention-inspect", None, |app, _| {
            app.auto_mention_inspect();
        });
        self.add_auto_action("auto-mention-select", None, |app, _| {
            app.auto_mention_select();
        });
        self.add_auto_action("auto-close-send-window", None, |app, _| {
            app.auto_close_send_window();
        });
        self.add_auto_action(
            "auto-type-caption",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(text) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-type-caption: missing or invalid parameters");
                    return;
                };
                app.auto_type_caption(text);
            },
        );
        self.add_auto_action("auto-send-open-window", None, |app, _| {
            app.auto_send_open_window();
        });
        self.add_auto_action(
            "auto-media-window",
            Some(glib::VariantTy::new("(xas)").unwrap()),
            |app, p| {
                let Some((chat_id, paths)) = p.and_then(glib::Variant::get::<(i64, Vec<String>)>)
                else {
                    log::warn!("auto-media-window: missing or invalid parameters");
                    return;
                };
                app.auto_media_window(chat_id, paths);
            },
        );
        self.add_auto_action("auto-composer-send", None, |app, _| {
            app.auto_composer_send();
        });
        self.add_auto_action(
            "auto-delete-message",
            Some(glib::VariantTy::new("(xx)").unwrap()),
            |app, p| {
                let Some((chat_id, message_id)) = p.and_then(glib::Variant::get::<(i64, i64)>)
                else {
                    log::warn!("auto-delete-message: missing or invalid parameters");
                    return;
                };
                app.auto_delete_message(chat_id, message_id);
            },
        );
        self.add_auto_action(
            "auto-send-album",
            Some(glib::VariantTy::new("(xas)").unwrap()),
            |app, p| {
                let Some((chat_id, paths)) = p.and_then(glib::Variant::get::<(i64, Vec<String>)>)
                else {
                    log::warn!("auto-send-album: missing or invalid parameters");
                    return;
                };
                app.auto_send_album(chat_id, paths, false);
            },
        );
        self.add_auto_action(
            "auto-send-album-as-file",
            Some(glib::VariantTy::new("(xas)").unwrap()),
            |app, p| {
                let Some((chat_id, paths)) = p.and_then(glib::Variant::get::<(i64, Vec<String>)>)
                else {
                    log::warn!("auto-send-album-as-file: missing or invalid parameters");
                    return;
                };
                app.auto_send_album(chat_id, paths, true);
            },
        );
        self.add_auto_action("auto-about", None, |app, _| {
            app.activate_action("about", None);
        });

        // Generic navigation: enough to reach and leave any screen without a
        // dedicated bridge action each.
        self.add_auto_action(
            "auto-action",
            Some(glib::VariantTy::new("(ss)").unwrap()),
            |app, p| {
                let Some((name, parameter)) = p.and_then(glib::Variant::get::<(String, String)>)
                else {
                    log::warn!("auto-action: missing or invalid parameters");
                    return;
                };
                app.auto_action(&name, &parameter);
            },
        );
        self.add_auto_action("auto-click", Some(glib::VariantTy::STRING), |app, p| {
            let Some(target) = p.and_then(glib::Variant::get::<String>) else {
                log::warn!("auto-click: missing target");
                return;
            };
            app.auto_click(&target);
        });
        self.add_auto_action("auto-type", Some(glib::VariantTy::STRING), |app, p| {
            let Some(text) = p.and_then(glib::Variant::get::<String>) else {
                log::warn!("auto-type: missing text");
                return;
            };
            app.auto_type(&text);
        });
        self.add_auto_action("auto-dump-ui", None, |app, _| app.auto_dump_ui());
        // `focus.txt`: the focused widget of the topmost window, with the
        // widgets above it up to the window.
        self.add_auto_action("auto-focus", None, |app, _| {
            let window = app.top_window();
            let mut text = match gtk::prelude::RootExt::focus(&window) {
                Some(focus) => {
                    let mut text = format!("focus: {}\n", describe(&focus));
                    let mut parent = focus.parent();
                    while let Some(widget) = parent {
                        text.push_str(&format!("  in {}\n", describe(&widget)));
                        parent = widget.parent();
                    }
                    text
                }
                None => "focus: none\n".to_owned(),
            };
            text.push_str(&format!("window: {}\n", describe(window.upcast_ref())));
            app.write_artifact("focus.txt", &text);
        });
        self.add_auto_action("auto-close-dialogs", None, |app, _| {
            app.auto_close_dialogs();
        });
        self.add_auto_action("auto-back", None, |app, _| app.auto_back());
        self.add_auto_action(
            "auto-scroll-top",
            Some(glib::VariantTy::DOUBLE),
            |app, p| {
                let Some(delta) = p.and_then(glib::Variant::get::<f64>) else {
                    log::warn!("auto-scroll-top: missing distance");
                    return;
                };
                app.auto_scroll_top(delta);
            },
        );
        self.add_auto_action(
            "auto-message-menu",
            Some(glib::VariantTy::INT64),
            |app, p| {
                let Some(message_id) = p.and_then(glib::Variant::get::<i64>) else {
                    log::warn!("auto-message-menu: missing message id");
                    return;
                };
                app.auto_message_menu(message_id);
            },
        );
        self.add_auto_action("auto-screenshot-popover", None, |app, _| {
            app.auto_screenshot_popover();
        });

        // Phone-size checks: resize every window, list what does not fit,
        // and replay a touch long press.
        self.add_auto_action(
            "auto-resize",
            Some(glib::VariantTy::new("(ii)").unwrap()),
            |app, p| {
                let Some((width, height)) = p.and_then(glib::Variant::get::<(i32, i32)>) else {
                    log::warn!("auto-resize: missing or invalid parameters");
                    return;
                };
                app.auto_resize(width, height);
            },
        );
        self.add_auto_action("auto-measure", None, |app, _| app.auto_measure());
        // Screenshots as a screen of another density shows the window: the
        // picture is rendered `scale` times as large (0 or 1 ends it).
        self.add_auto_action(
            "auto-shot-scale",
            Some(glib::VariantTy::DOUBLE),
            |app, p| {
                let scale = p.and_then(glib::Variant::get::<f64>).unwrap_or(0.0);
                let scale = if scale > 0.0 && scale != 1.0 { scale } else { 0.0 };
                SHOT_SCALE.set(scale);
                // Telegram's emoji pictures size themselves for the screen.
                utils::telegram_emoji::set_scale_override(scale);
                for window in app.windows() {
                    utils::for_each_descendant(
                        window.upcast_ref::<gtk::Widget>(),
                        &mut |widget: &gtk::Widget| widget.queue_draw(),
                    );
                }
            },
        );
        self.add_auto_action(
            "auto-double-click",
            Some(glib::VariantTy::STRING),
            |app, p| match p.and_then(|p| p.str().map(str::to_owned)) {
                Some(target) => app.auto_double_click(&target),
                None => log::warn!("auto-double-click: missing target"),
            },
        );
        self.add_auto_action(
            "auto-secondary-click",
            Some(glib::VariantTy::STRING),
            |app, p| match p.and_then(|p| p.str().map(str::to_owned)) {
                Some(target) => app.auto_message_click(&target, gtk::gdk::BUTTON_SECONDARY, 1, "secondaryclick.txt"),
                None => log::warn!("auto-secondary-click: missing target"),
            },
        );
        self.add_auto_action(
            "auto-bench",
            Some(glib::VariantTy::new("(dd)").unwrap()),
            |app, p| match p.and_then(glib::Variant::get::<(f64, f64)>) {
                Some((speed, seconds)) => app.auto_bench(speed, seconds, 0.0, false),
                None => log::warn!("auto-bench: missing or invalid parameters"),
            },
        );
        self.add_auto_action(
            "auto-bench-seen",
            Some(glib::VariantTy::new("(ddd)").unwrap()),
            |app, p| match p.and_then(glib::Variant::get::<(f64, f64, f64)>) {
                Some((speed, seconds, span)) => app.auto_bench(speed, seconds, span.abs(), false),
                None => log::warn!("auto-bench-seen: missing or invalid parameters"),
            },
        );
        self.add_auto_action(
            "auto-bench-list",
            Some(glib::VariantTy::new("(dd)").unwrap()),
            |app, p| match p.and_then(glib::Variant::get::<(f64, f64)>) {
                Some((speed, seconds)) => app.auto_bench(speed, seconds, 0.0, true),
                None => log::warn!("auto-bench-list: missing or invalid parameters"),
            },
        );
        self.add_auto_action(
            "auto-window",
            Some(glib::VariantTy::STRING),
            |app, p| match p.and_then(|p| p.str().map(str::to_owned)) {
                Some(verb) => app.auto_window(&verb),
                None => log::warn!("auto-window: missing verb"),
            },
        );
        self.watch_first_frame();
        self.add_auto_action(
            "auto-long-press",
            Some(glib::VariantTy::STRING),
            |app, p| {
                let Some(target) = p.and_then(glib::Variant::get::<String>) else {
                    log::warn!("auto-long-press: missing target");
                    return;
                };
                app.auto_long_press(&target);
            },
        );
    }

    /// Adds a `SimpleAction` that forwards to `handler`, receiving the
    /// application and the (optional) action target.
    fn add_auto_action(
        &self,
        name: &str,
        parameter_type: Option<&glib::VariantTy>,
        handler: impl Fn(&Application, Option<&glib::Variant>) + 'static,
    ) {
        let action = gio::SimpleAction::new(name, parameter_type);
        action.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, param| handler(&app, param)
        ));
        self.add_action(&action);
    }

    /// The id of the currently active client, if any.
    fn active_client_id(&self) -> Option<ClientId> {
        self.main_window()
            .client_manager_view()
            .active_client()
            .map(|client| client.id())
    }

    /// The currently active logged-in session, if any.
    fn active_session(&self) -> Option<model::ClientStateSession> {
        self.main_window()
            .client_manager_view()
            .active_client()?
            .state()
            .and_downcast::<model::ClientStateSession>()
    }

    /// Renders the current window to `<output_dir>/screenshot.png`. A dialog
    /// top-level (chat info, about, …) takes priority over the main window,
    /// whose snapshot cannot see separate windows anyway.
    fn auto_screenshot(&self) {
        let window = self.top_window();
        self.save_widget_png(window.upcast_ref(), "screenshot.png");
    }

    /// Snapshots one widget through its own native's renderer and writes the
    /// PNG to `<output_dir>/<file_name>`. Works for widgets on separate
    /// surfaces (popovers), which the window snapshot cannot see.
    ///
    /// The picture is taken right after the next frame was painted. A
    /// `GtkWidgetPaintable` draws the widget's cached render node, and there
    /// is none between a `queue_draw` and the following frame; with anything
    /// animating (the snow in the header redraws every 40 ms) and a slow
    /// frame clock (macOS: 5 Hz while the display sleeps) that is most of the
    /// time, and the screenshot came out empty.
    fn save_widget_png(&self, widget: &gtk::Widget, file_name: &str) {
        use std::cell::Cell;
        use std::rc::Rc;

        let Some(clock) = widget.frame_clock() else {
            self.save_widget_png_now(widget, file_name);
            return;
        };
        let done = Rc::new(Cell::new(false));
        let handler = Rc::new(Cell::new(None::<glib::SignalHandlerId>));
        let id = clock.connect_after_paint({
            let (app, widget, file_name) = (self.clone(), widget.clone(), file_name.to_owned());
            let (done, handler) = (done.clone(), handler.clone());
            move |clock| {
                if let Some(id) = handler.take() {
                    clock.disconnect(id);
                }
                if !done.replace(true) {
                    app.save_widget_png_now(&widget, &file_name);
                }
            }
        });
        handler.set(Some(id));
        widget.queue_draw();
        // No frame comes for a window nobody can see: take what there is.
        let (app, widget, file_name) = (self.clone(), widget.clone(), file_name.to_owned());
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(id) = handler.take() {
                clock.disconnect(id);
            }
            if !done.replace(true) {
                app.save_widget_png_now(&widget, &file_name);
            }
        });
    }

    fn save_widget_png_now(&self, widget: &gtk::Widget, file_name: &str) {
        let width = widget.width();
        let height = widget.height();
        if width <= 0 || height <= 0 {
            log::warn!("auto-screenshot: widget not realized yet ({width}x{height})");
            return;
        }

        let Some(renderer) = widget.native().and_then(|native| native.renderer()) else {
            log::warn!("auto-screenshot: no renderer available");
            return;
        };

        let paintable = gtk::WidgetPaintable::new(Some(widget));
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, width as f64, height as f64);
        let Some(node) = snapshot.to_node() else {
            log::warn!("auto-screenshot: nothing to render");
            return;
        };

        // As a denser screen shows it: the same nodes, more pixels each.
        let scale = SHOT_SCALE.get();
        let node = if scale > 0.0 {
            let scaled = gtk::Snapshot::new();
            scaled.scale(scale as f32, scale as f32);
            scaled.append_node(&node);
            scaled.to_node().unwrap_or(node)
        } else {
            node
        };
        let texture = renderer.render_texture(&node, None);
        let bytes = texture.save_to_png_bytes();

        let path = output_dir().join(file_name);
        match std::fs::write(&path, bytes.as_ref()) {
            Ok(()) => log::info!("auto-screenshot: wrote {}", path.display()),
            Err(e) => log::warn!("auto-screenshot: failed to write {}: {e:?}", path.display()),
        }
    }

    /// Dumps the open chat's message-list state (model counts, list view
    /// allocation, scroll adjustment, realised rows) to
    /// `<output_dir>/history.txt`.
    fn auto_inspect_history(&self) {
        let window = self.main_window();
        let Some(history) = utils::descendant::<_, ui::ChatHistory>(&window) else {
            log::warn!("auto-inspect-history: no chat history widget");
            return;
        };
        let path = output_dir().join("history.txt");
        if let Err(e) = std::fs::write(&path, history.debug_state()) {
            log::warn!(
                "auto-inspect-history: failed to write {}: {e:?}",
                path.display()
            );
        }
    }

    /// Dumps the currently open chat info window's rows to
    /// `<output_dir>/user_info.txt`, or reports that none is open.
    fn auto_inspect_user_info(&self) {
        // The info window is a plain top-level (not app-registered), so walk
        // GTK's global toplevel list instead of `Application::windows`.
        let found = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|window| ui::ChatInfoWindow::find_open(&window))
            .map(|info| info.debug_state());
        let path = output_dir().join("user_info.txt");
        let text = found.unwrap_or_else(|| "no chat info window open\n".to_string());
        if let Err(e) = std::fs::write(&path, text) {
            log::warn!(
                "auto-inspect-user-info: failed to write {}: {e:?}",
                path.display()
            );
        }
    }

    /// Writes the loaded main chat list (`<id>\t<title>` per line) to
    /// `<output_dir>/chats.txt`.
    fn auto_list_chats(&self) {
        let Some(session) = self.active_session() else {
            log::warn!("auto-list-chats: no active session");
            return;
        };

        let list = session.main_chat_list();
        let mut out = String::new();
        for i in 0..list.n_items() {
            if let Some(item) = list.item(i).and_downcast::<model::ChatListItem>() {
                let chat = item.chat_();
                out.push_str(&format!(
                    "{}\t{}\t(unread {})\n",
                    chat.id(),
                    chat.title(),
                    chat.unread_count()
                ));
            }
        }

        let path = output_dir().join("chats.txt");
        if let Err(e) = std::fs::write(&path, out) {
            log::warn!("auto-list-chats: failed to write {}: {e:?}", path.display());
        }
    }

    /// Writes the newest messages of a chat (`<id>\t<content-preview>` per line,
    /// newest first) to `<output_dir>/messages.txt`, so a driver can pick a
    /// message id to act on.
    fn auto_list_messages(&self, chat_id: ChatId) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-list-messages: no active client");
            return;
        };

        utils::spawn(async move {
            let out = match tdlib::functions::get_chat_history(chat_id, 0, 0, 30, false, client_id)
                .await
            {
                Ok(tdlib::enums::Messages::Messages(data)) => data
                    .messages
                    .into_iter()
                    .flatten()
                    .map(|m| {
                        // By characters: a byte cut can land inside an emoji.
                        let preview: String =
                            format!("{:?}", m.content).chars().take(80).collect();
                        format!("{}\t{}", m.id, preview)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                Err(e) => format!("get_chat_history({chat_id}) failed: {e:?}"),
            };
            let path = output_dir().join("messages.txt");
            if let Err(e) = std::fs::write(&path, out) {
                log::warn!(
                    "auto-list-messages: failed to write {}: {e:?}",
                    path.display()
                );
            }
        });
    }

    /// Dumps everything the client knows about a message (its full `get_message`
    /// result, `Debug`-formatted) to `<output_dir>/message.txt`.
    fn auto_describe_message(&self, chat_id: ChatId, message_id: MessageId) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-describe-message: no active client");
            return;
        };

        utils::spawn(async move {
            let text = match tdlib::functions::get_message(chat_id, message_id, client_id).await {
                Ok(tdlib::enums::Message::Message(message)) => format!("{message:#?}"),
                Err(e) => format!("get_message({chat_id}, {message_id}) failed: {e:?}"),
            };
            let path = output_dir().join("message.txt");
            if let Err(e) = std::fs::write(&path, text) {
                log::warn!(
                    "auto-describe-message: failed to write {}: {e:?}",
                    path.display()
                );
            }
        });
    }

    fn auto_submit_phone(&self, phone_number: String) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-submit-phone: no active client");
            return;
        };
        utils::spawn(async move {
            let settings = tdlib::types::PhoneNumberAuthenticationSettings {
                allow_flash_call: true,
                allow_missed_call: true,
                ..Default::default()
            };
            if let Err(e) = tdlib::functions::set_authentication_phone_number(
                phone_number,
                Some(settings),
                client_id,
            )
            .await
            {
                log::warn!("auto-submit-phone failed: {e:?}");
            }
        });
    }

    fn auto_submit_code(&self, code: String) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-submit-code: no active client");
            return;
        };
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::check_authentication_code(code, client_id).await {
                log::warn!("auto-submit-code failed: {e:?}");
            }
        });
    }

    fn auto_submit_password(&self, password: String) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-submit-password: no active client");
            return;
        };
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::check_authentication_password(password, client_id).await
            {
                log::warn!("auto-submit-password failed: {e:?}");
            }
        });
    }

    fn auto_open_chat(&self, chat_id: ChatId) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-open-chat: no active client");
            return;
        };
        let window = self.main_window();
        window.select_chat(client_id, chat_id);
        // As a tap on the chat row does: on the collapsed (phone) layout the
        // chat list covers the chat until the content page is revealed.
        if let Some(session) = utils::descendant::<_, ui::Session>(&window) {
            session.show_chat_content();
        }
    }

    /// Opens a forum topic window in the active session, mirroring what a
    /// sidebar topic row will do: select the chat (the content binding sets it
    /// synchronously), then swap in the topic window.
    fn auto_open_topic(&self, chat_id: ChatId, forum_topic_id: i32) {
        let window = self.main_window();
        let Some(session) = utils::descendant::<_, ui::Session>(&window) else {
            log::warn!("auto-open-topic: no active session view");
            return;
        };
        session.select_chat(chat_id);
        let Some(history) = utils::descendant::<_, ui::ChatHistory>(&window) else {
            log::warn!("auto-open-topic: no chat history view");
            return;
        };
        match history.chat() {
            Some(chat) => history.open_topic(&chat, forum_topic_id, None),
            None => log::warn!("auto-open-topic: chat {chat_id} did not open"),
        }
    }

    /// Logs the forum topics of `chat_id` (ids, names, colors) — the Devel-side
    /// way to pick a topic id for `auto-open-topic`.
    fn auto_dump_topics(&self, chat_id: ChatId) {
        let client_id = self
            .active_session()
            .map(|s| s.client_().id())
            .expect("no session");
        utils::spawn(async move {
            match tdlib::functions::get_forum_topics(
                chat_id,
                String::new(),
                0,
                0,
                0,
                100,
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::ForumTopics::ForumTopics(data)) => {
                    for topic in &data.topics {
                        log::warn!(
                            "TOPIC id={} name={} color={:06X} order={} closed={} general={} msg={} muted={}",
                            topic.info.forum_topic_id,
                            topic.info.name,
                            topic.info.icon.color,
                            topic.order,
                            topic.info.is_closed,
                            topic.info.is_general,
                            topic.last_message.as_ref().map(|m| m.id).unwrap_or(0),
                            !topic.notification_settings.use_default_mute_for
                                && topic.notification_settings.mute_for > 0,
                        );
                    }
                }
                Err(e) => log::warn!("auto-dump-topics failed: {e:?}"),
            }
        });
    }

    /// Opens the send-media window with the given files but does not send, so
    /// the preview and window state can be screenshotted.
    fn auto_media_window(&self, chat_id: ChatId, paths: Vec<String>) {
        let window = self.main_window();
        let Some(session) =
            utils::descendant::<_, ui::Session>(&window).and_then(|session| session.model())
        else {
            log::warn!("auto-media-window: no active session");
            return;
        };
        let chat = session.chat(chat_id);
        ui::SendMediaWindow::new(window.upcast_ref::<gtk::Window>(), &chat, paths, 0, None)
            .present();
    }

    /// Types text into the open send-media window's caption entry, so the
    /// mention popup behaviour there can be exercised headlessly.
    fn auto_type_caption(&self, text: String) {
        let found = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<ui::SendMediaWindow>().ok());
        match found {
            Some(w) => w.focus_caption_and_type(&text),
            None => log::warn!("auto-type-caption: no send window open"),
        }
    }

    /// Closes an open send-media window, mirroring the title-bar X button.
    fn auto_close_send_window(&self) {
        let found = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<ui::SendMediaWindow>().ok());
        match found {
            Some(w) => w.close(),
            None => log::warn!("auto-close-send-window: no send window open"),
        }
    }

    /// Presses Send on the open send-media window, mirroring the button.
    fn auto_send_open_window(&self) {
        let found = gtk::Window::list_toplevels()
            .into_iter()
            .find_map(|w| w.downcast::<ui::SendMediaWindow>().ok());
        match found {
            Some(w) => {
                w.activate_action("send-media-window.send-message", None)
                    .unwrap();
            }
            None => log::warn!("auto-send-open-window: no send window open"),
        }
    }

    /// Deletes one message through TDLib, driving the same
    /// updateDeleteMessages -> model.remove path the context menu uses (an
    /// album member must collapse its album item without panicking).
    fn auto_delete_message(&self, chat_id: ChatId, message_id: i64) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-delete-message: no active client");
            return;
        };
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::delete_messages(chat_id, vec![message_id], false, client_id).await
            {
                log::warn!("auto-delete-message failed: {e:?}");
            }
        });
    }

    /// Opens the send-media window with the given files and presses Send (or
    /// Send-as-file), so the multi-file album path (picker -> sendMessageAlbum)
    /// runs headlessly.
    fn auto_send_album(&self, chat_id: ChatId, paths: Vec<String>, as_file: bool) {
        let window = self.main_window();
        let Some(session) = utils::descendant::<_, ui::Session>(&window) else {
            log::warn!("auto-send-album: no active session view");
            return;
        };
        if paths.is_empty() {
            log::warn!("auto-send-album: no files given");
            return;
        }
        let Some(model) = session.model() else {
            log::warn!("auto-send-album: session has no model yet");
            return;
        };
        let chat = model.chat(chat_id);
        let send_window =
            ui::SendMediaWindow::new(window.upcast_ref::<gtk::Window>(), &chat, paths, 0, None);
        let action = if as_file {
            "send-media-window.send-as-file"
        } else {
            "send-media-window.send-message"
        };
        send_window.activate_action(action, None).unwrap();
    }

    /// Mirrors re-activating the already-open chat in the sidebar: drops the
    /// history view to its newest message through the same session path.
    fn auto_scroll_latest(&self) {
        let window = self.main_window();
        let Some(session) = utils::descendant::<_, ui::Session>(&window) else {
            log::warn!("auto-scroll-latest: no active session view");
            return;
        };
        session.scroll_content_to_latest();
    }

    /// Loads one more page of older messages into the open chat's model,
    /// exercising the append/prepend album-boundary paths on demand.
    fn auto_load_older(&self) {
        let window = self.main_window();
        let Some(history) = utils::descendant::<_, ui::ChatHistory>(&window) else {
            log::warn!("auto-load-older: no chat history widget");
            return;
        };
        let Some(model) = history.history_model() else {
            log::warn!("auto-load-older: no model yet");
            return;
        };
        utils::spawn(async move {
            if let Err(e) = model.load_older_messages(30).await {
                log::warn!("auto-load-older failed: {e}");
            }
        });
    }

    /// Presses the chat header's back arrow (same handler as the button) to
    /// return to the chat this one was opened from.
    fn auto_chat_back(&self) {
        let window = self.main_window();
        let Some(history) = utils::descendant::<_, ui::ChatHistory>(&window) else {
            log::warn!("auto-chat-back: no chat history widget");
            return;
        };
        history.go_back();
    }

    /// Opens a chat's info window, exactly as clicking an @mention link does
    /// (via `Session::show_chat_info`), so the row and its chevron can be
    /// screenshotted headlessly.
    fn auto_user_info(&self, chat_id: ChatId) {
        let window = self.main_window();
        let Some(session) = utils::descendant::<_, ui::Session>(&window) else {
            log::warn!("auto-user-info: no active session view");
            return;
        };
        session.show_chat_info(chat_id);
    }

    /// Performs the same switch the info window's "Chat with user" row does:
    /// opens `chat_id` and arms the header back arrow from the current chat.
    fn auto_chat_with_return(&self, chat_id: ChatId) {
        let window = self.main_window();
        let Some(session) = utils::descendant::<_, ui::Session>(&window) else {
            log::warn!("auto-chat-with-return: no active session view");
            return;
        };
        session.select_chat_with_return(chat_id);
    }

    /// Opens the active client's proxy window, mirroring the sidebar shield.
    fn auto_show_proxies(&self) {
        let window = self.main_window();
        let Some(client) = window.client_manager_view().active_client() else {
            log::warn!("auto-show-proxies: no active client");
            return;
        };
        ui::ProxyWindow::new(window.upcast_ref::<gtk::Window>(), &client);
    }

    /// Opens the proxy editor like the list's add/edit controls do (editing the
    /// first proxy when one exists, else adding), so the check button can be
    /// exercised headlessly. The editor is an `Adw.Dialog` (not a `Gtk::Window`),
    /// so it is remembered here for `auto-proxy-check` to find.
    fn auto_proxy_editor(&self) {
        let window = self.main_window();
        let Some(client) = window.client_manager_view().active_client() else {
            log::warn!("auto-proxy-editor: no active client");
            return;
        };
        let parent = window.upcast_ref::<gtk::Window>();
        let editor = match client.proxies().item(0).and_downcast::<model::ProxyItem>() {
            Some(item) => ui::ProxyEditor::for_edit(parent, &client, &item),
            None => ui::ProxyEditor::for_add(parent, &client),
        };
        LAST_PROXY_EDITOR.with(|slot| slot.borrow_mut().set(Some(&editor)));
    }

    /// Presses the open proxy editor's "Check Connection" button (same
    /// handler), so its result can be screenshotted.
    fn auto_proxy_check(&self) {
        let editor = LAST_PROXY_EDITOR.with(|slot| slot.borrow().upgrade());
        match editor {
            Some(editor) => editor.check_connection(),
            None => log::warn!("auto-proxy-check: no proxy editor window"),
        }
    }

    /// The composer of the currently open chat, used by the mention actions.
    fn message_entry(&self) -> Option<ui::MessageEntry> {
        let window = self.main_window();
        let entry = utils::descendant::<_, ui::MessageEntry>(&window);
        if entry.is_none() {
            log::warn!("mention actions: no message entry widget (no writable chat?)");
        }
        entry
    }

    /// Types `text` into the open chat's composer through the same buffer
    /// path as the keyboard, so the mention popup triggers naturally.
    fn auto_mention_type(&self, text: String) {
        let Some(entry) = self.message_entry() else {
            return;
        };
        entry.grab_focus();
        entry.insert_at_cursor(&text);
    }

    /// Dumps the composer's mention state (popup, candidates, anchors,
    /// entities) to `<output_dir>/mention.txt`, plus a PNG of the popup when
    /// it is open (a popover lives on its own surface, invisible to the
    /// window snapshot).
    fn auto_mention_inspect(&self) {
        let Some(entry) = self.message_entry() else {
            return;
        };
        let path = output_dir().join("mention.txt");
        if let Err(e) = std::fs::write(&path, entry.debug_mention_state()) {
            log::warn!(
                "auto-mention-inspect: failed to write {}: {e:?}",
                path.display()
            );
        }
        if let Some(popup) = entry.mention_popup().filter(|p| p.is_visible()) {
            self.save_widget_png(popup.upcast_ref(), "mention_popup.png");
        }
    }

    /// Picks the highlighted mention candidate, exactly as Enter in the popup
    /// does.
    fn auto_mention_select(&self) {
        let Some(entry) = self.message_entry() else {
            return;
        };
        entry.mention_activate_selected();
    }

    /// Presses the composer's send button (same action), so a message built
    /// through the widget — mentions included — goes out over the real path.
    fn auto_composer_send(&self) {
        let window = self.main_window();
        let Some(bar) = utils::descendant::<_, ui::ChatActionBar>(&window) else {
            log::warn!("auto-composer-send: no chat action bar");
            return;
        };
        bar.activate_action("chat-action-bar.send-message", None)
            .unwrap();
    }

    fn auto_send_text(&self, chat_id: ChatId, text: String) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-send-text: no active client");
            return;
        };
        utils::spawn(async move {
            let content = tdlib::enums::InputMessageContent::InputMessageText(
                tdlib::types::InputMessageText {
                    text: tdlib::types::FormattedText {
                        text,
                        entities: vec![],
                    },
                    link_preview_options: None,
                    clear_draft: false,
                },
            );
            if let Err(e) =
                tdlib::functions::send_message(chat_id, None, None, None, content, client_id).await
            {
                log::warn!("auto-send-text failed: {e:?}");
            }
        });
    }

    fn auto_react(&self, chat_id: ChatId, message_id: MessageId, emoji: String) {
        let Some(client_id) = self.active_client_id() else {
            log::warn!("auto-react: no active client");
            return;
        };
        utils::spawn(async move {
            let reaction_type =
                tdlib::enums::ReactionType::Emoji(tdlib::types::ReactionTypeEmoji { emoji });
            if let Err(e) = tdlib::functions::add_message_reaction(
                chat_id,
                message_id,
                reaction_type,
                false,
                true,
                client_id,
            )
            .await
            {
                log::warn!("auto-react failed: {e:?}");
            }
        });
    }

    // ---- generic navigation ------------------------------------------------

    /// The window the user would be looking at: a secondary top-level
    /// (preferences, chat info, contacts, …) when one is open, else the main
    /// window. Among several, the active one wins, then the newest.
    fn top_window(&self) -> gtk::Window {
        let others: Vec<gtk::Window> = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .filter(|w| !w.is::<ui::Window>() && w.is_visible() && w.is_mapped())
            .collect();
        others
            .iter()
            .find(|w| w.is_active())
            .or(others.last())
            .cloned()
            .unwrap_or_else(|| self.main_window().upcast())
    }

    /// What a click would land on first: an open popover, else the topmost
    /// `AdwDialog` of the top window, else that window.
    fn top_root(&self) -> gtk::Widget {
        let window = self.top_window();
        let mut popover = None;
        utils::for_each_descendant::<_, gtk::Popover>(&window, &mut |p| {
            if p.is_mapped() {
                popover = Some(p.clone().upcast::<gtk::Widget>());
            }
        });
        let mut dialog = None;
        utils::for_each_descendant::<_, adw::Dialog>(&window, &mut |d| {
            if d.is_mapped() {
                dialog = Some(d.clone().upcast::<gtk::Widget>());
            }
        });
        popover.or(dialog).unwrap_or_else(|| window.upcast())
    }

    fn write_artifact(&self, file_name: &str, text: &str) {
        let path = output_dir().join(file_name);
        if let Err(e) = std::fs::write(&path, text) {
            log::warn!("automation: failed to write {}: {e:?}", path.display());
        }
    }

    /// Activates the widget action `name` ("session.show-calls",
    /// "chat-history.view-info", "preferences.open-page", …). `parameter` is
    /// the target in GVariant text form ("int64 5", "'privacy'",
    /// "(int64 1, int64 2)") or empty for none. The action is looked for from
    /// the topmost dialog down, then in the main window, and the first widget
    /// that knows it runs it. The outcome goes to `action.txt`.
    fn auto_action(&self, name: &str, parameter: &str) {
        let parameter = if parameter.trim().is_empty() {
            None
        } else {
            match glib::Variant::parse(None, parameter) {
                Ok(variant) => Some(variant),
                Err(e) => {
                    self.write_artifact("action.txt", &format!("error: bad parameter: {e}\n"));
                    return;
                }
            }
        };
        let mut roots = vec![self.top_root(), self.top_window().upcast()];
        roots.push(self.main_window().upcast());
        for root in roots {
            for widget in mapped_widgets(&root) {
                if widget.activate_action(name, parameter.as_ref()).is_ok() {
                    self.write_artifact("action.txt", &format!("ok: {}\n", describe(&widget)));
                    return;
                }
            }
        }
        log::warn!("auto-action: no widget knows {name}");
        self.write_artifact("action.txt", &format!("error: no widget knows {name}\n"));
    }

    /// Activates the widget in the topmost dialog/window whose visible label,
    /// title, tooltip or Blueprint id is `target` (exact match first, then
    /// "contains"; case-insensitive). `target` may end in `#N` to take the
    /// N-th match (1-based). The match itself need not be clickable: its
    /// nearest button, list row or switch is activated. The outcome goes to
    /// `click.txt`.
    fn auto_click(&self, target: &str) {
        // "where:LABEL" presses nothing: it answers with the place of the
        // match in its window ("ok: X Y W H", logical pixels), for input
        // that comes from outside, through the compositor.
        let (target, only_place) = match target.strip_prefix("where:") {
            Some(rest) => (rest, true),
            None => (target, false),
        };
        let (needle, index) = match target.rsplit_once('#') {
            Some((needle, n)) if n.parse::<usize>().is_ok_and(|n| n > 0) => {
                (needle, n.parse::<usize>().unwrap() - 1)
            }
            _ => (target, 0),
        };
        let root = self.top_root();
        // "message:ID" opens a message of the open chat as a click on its
        // content does (the media viewer for a photo or a video).
        if let Some(id) = target.strip_prefix("message:") {
            let id = id.trim().parse::<MessageId>().ok();
            let mut row = None;
            utils::for_each_descendant::<_, ui::MessageRow>(&root, &mut |r| {
                let row_id = r.message().downcast_ref::<model::Message>().map(|m| m.id());
                if r.is_mapped() && id.is_some() && row_id == id {
                    row = Some(r.clone());
                }
            });
            let message = row.and_then(|row| row.message().downcast::<model::Message>().ok());
            let outcome = match message {
                Some(message) => {
                    self.main_window().open_media_viewer(&message);
                    "ok: media viewer\n".to_owned()
                }
                None => format!("error: no mapped row for {target:?}\n"),
            };
            self.write_artifact("click.txt", &outcome);
            return;
        }
        // "emoji:X" taps the cell of the emoji picker that shows X: a row
        // of the picker draws its cells itself.
        if let Some(emoji) = target.strip_prefix("emoji:") {
            self.write_artifact("click.txt", &self.emoji_cell(&root, emoji, false));
            return;
        }
        let widgets = mapped_widgets(&root);
        let found = pick_match(
            widgets.iter().map(|w| (w, widget_strings(w))),
            needle,
            index,
        );
        let Some(found) = found else {
            let mut seen: Vec<String> = widgets.iter().flat_map(widget_strings).collect();
            seen.dedup();
            self.write_artifact(
                "click.txt",
                &format!("error: nothing matches {needle:?} in {}\nvisible: {}\n", describe(&root), seen.join(" | ")),
            );
            return;
        };
        if only_place {
            let place = found.compute_bounds(&root).map_or_else(
                || "error: no bounds\n".to_owned(),
                |b| format!("ok: {:.0} {:.0} {:.0} {:.0}\n", b.x(), b.y(), b.width(), b.height()),
            );
            self.write_artifact("click.txt", &place);
            return;
        }
        let target = clickable_ancestor(found, &root);
        let activated = press(&target);
        self.write_artifact(
            "click.txt",
            &format!(
                "{}: {} (matched {})\n",
                if activated { "ok" } else { "error: could not activate" },
                describe(&target),
                describe(found)
            ),
        );
    }

    /// Taps a cell of the emoji picker on screen, or opens its skin tones.
    fn emoji_cell(&self, root: &gtk::Widget, emoji: &str, tones: bool) -> String {
        let mut done = false;
        utils::for_each_descendant::<_, ui::ContentPicker>(root, &mut |picker: &ui::ContentPicker| {
            if !done && picker.is_mapped() {
                done = picker.activate_emoji_cell(emoji, tones);
            }
        });
        match done {
            true => format!("ok: emoji {emoji}\n"),
            false => format!("error: no emoji cell on screen shows {emoji:?}; scrolled to it if the page has it, try again\n"),
        }
    }

    /// Types into the focused text field of the topmost dialog/window, or its
    /// first visible one (search bars, entry rows). Replaces the content.
    fn auto_type(&self, text: &str) {
        let root = self.top_root();
        let widgets = mapped_widgets(&root);
        let focused = gtk::prelude::RootExt::focus(&self.top_window());
        let is_text = |w: &gtk::Widget| w.is::<gtk::Editable>() || w.is::<gtk::TextView>();
        let target = focused
            .and_then(|f| {
                // The focus sits on the inner GtkText; its entry is an ancestor.
                std::iter::successors(Some(f), |w| w.parent())
                    .take(4)
                    .find(|w| is_text(w) && !w.is::<gtk::Text>())
            })
            .filter(|w| w.is_ancestor(&root) || *w == root)
            .or_else(|| widgets.iter().find(|w| is_text(w) && !w.is::<gtk::Text>()).cloned())
            .or_else(|| widgets.iter().find(|w| is_text(w)).cloned());
        match target {
            Some(widget) => {
                if let Some(editable) = widget.downcast_ref::<gtk::Editable>() {
                    editable.set_text(text);
                    editable.set_position(-1);
                } else if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
                    view.buffer().set_text(text);
                }
                self.write_artifact("type.txt", &format!("ok: {}\n", describe(&widget)));
            }
            None => self.write_artifact("type.txt", "error: no text field\n"),
        }
    }

    /// Writes the visible widget tree of the topmost dialog/window (types,
    /// Blueprint ids, labels, titles, tooltips) to `ui.txt`: the text a
    /// screenshot shows, and the names `auto-click` accepts.
    fn auto_dump_ui(&self) {
        let root = self.top_root();
        let mut out = format!("root: {}\n", describe(&root));
        let windows: Vec<String> = gtk::Window::list_toplevels()
            .iter()
            .filter(|w| w.is_visible())
            .map(describe)
            .collect();
        out.push_str(&format!("windows: {}\n", windows.join(", ")));
        dump_tree(&root, 0, &mut out);
        self.write_artifact("ui.txt", &out);
    }

    /// Closes every popover, `AdwDialog` and secondary window, so the next
    /// screen starts from the bare main window.
    fn auto_close_dialogs(&self) {
        for toplevel in gtk::Window::list_toplevels() {
            let mut popovers = Vec::new();
            utils::for_each_descendant::<_, gtk::Popover>(&toplevel, &mut |p| {
                if p.is_visible() {
                    popovers.push(p.clone());
                }
            });
            popovers.iter().for_each(|p| p.popdown());
            let mut dialogs = Vec::new();
            utils::for_each_descendant::<_, adw::Dialog>(&toplevel, &mut |d| {
                dialogs.push(d.clone());
            });
            // Topmost first, as a user would.
            dialogs.iter().rev().for_each(|d| d.force_close());
        }
        for toplevel in gtk::Window::list_toplevels() {
            if let Ok(window) = toplevel.downcast::<gtk::Window>()
                && !window.is::<ui::Window>()
                && window.is_visible()
            {
                window.close();
            }
        }
    }

    /// Goes one page back in the topmost navigation view (settings and
    /// profile sub-pages).
    fn auto_back(&self) {
        let root = self.top_root();
        let mut view = None;
        utils::for_each_descendant::<_, adw::NavigationView>(&root, &mut |v| {
            if v.is_mapped() {
                view = Some(v.clone());
            }
        });
        match view {
            Some(view) => {
                view.pop();
            }
            None => log::warn!("auto-back: no navigation view in {}", describe(&root)),
        }
    }

    /// Scrolls the largest scrollable area of the topmost dialog/window (its
    /// page content, not the chat history: that is `auto-scroll-by`).
    fn auto_scroll_top(&self, delta: f64) {
        let root = self.top_root();
        let mut best: Option<gtk::ScrolledWindow> = None;
        utils::for_each_descendant::<_, gtk::ScrolledWindow>(&root, &mut |s| {
            let scrollable = s.vadjustment().upper() > s.vadjustment().page_size();
            let area = |w: &gtk::ScrolledWindow| w.width() * w.height();
            if s.is_mapped() && scrollable && best.as_ref().is_none_or(|b| area(s) > area(b)) {
                best = Some(s.clone());
            }
        });
        match best {
            Some(scrolled) => {
                let adjustment = scrolled.vadjustment();
                adjustment.set_value(adjustment.value() + delta);
            }
            None => log::warn!("auto-scroll-top: nothing scrollable in {}", describe(&root)),
        }
    }

    /// Opens the context menu of a message of the open chat, as a right click
    /// on its bubble does. The row must be on screen. A popover lives on its
    /// own surface: capture it with `auto-screenshot-popover`.
    fn auto_message_menu(&self, message_id: MessageId) {
        let window = self.main_window();
        let Some(history) = utils::descendant::<_, ui::ChatHistory>(&window) else {
            log::warn!("auto-message-menu: no open chat");
            return;
        };
        let mut found = None;
        utils::for_each_descendant::<_, ui::MessageRow>(&history, &mut |row| {
            let id = row.message().downcast_ref::<model::Message>().map(|m| m.id());
            if row.is_mapped() && id == Some(message_id) {
                found = Some(row.clone());
            }
        });
        let Some(row) = found else {
            log::warn!("auto-message-menu: message {message_id} is not on screen");
            return;
        };
        // As `MessageBase::show_message_menu` does it. The menu must hang off
        // the content widget, which gives it back in its `dispose`; parented
        // to the row it outlived the row and the next `rebind` crashed in
        // `gtk_widget_show` (a freed parent).
        let Some(base) = utils::descendant::<_, ui::MessageBase>(&row) else {
            log::warn!("auto-message-menu: message {message_id} has no content widget");
            return;
        };
        let menu = history.message_menu();
        row.set_menu_member(None);
        menu.rebind(&row);
        let pointing = gtk::gdk::Rectangle::new(0, 0, base.width(), base.height().min(200));
        menu.present_for(&base, &pointing);
        history.highlight_message_for_menu(&row);
    }

    // ---- phone-size checks -------------------------------------------------

    /// Gives every window `width`x`height` logical pixels, now and for the
    /// windows opened later (0x0 stops that). `resize.txt` says, after the
    /// resize has settled, what each window got and its minimum size; for a
    /// window that stayed wider, the chain of widgets that force the width.
    fn auto_resize(&self, width: i32, height: i32) {
        if width <= 0 || height <= 0 {
            PHONE_SIZE.set(None);
            self.write_artifact("resize.txt", "ok: new windows keep their own size\n");
            return;
        }
        PHONE_SIZE.set(Some((width, height)));
        // A phone shell draws no close/minimise/maximise buttons; without
        // this the header bars would be measured with room taken by them.
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_decoration_layout(Some(""));
            // Linux phones render text at 96 dpi; macOS defaults to 72,
            // which shrinks every label and moves the `sp` breakpoints.
            settings.set_gtk_xft_dpi(96 * 1024);
        }
        if !PHONE_HOOKED.replace(true) {
            gtk::Window::toplevels().connect_items_changed(|model, position, _, added| {
                for index in position..position + added {
                    if let Some(window) = model.item(index).and_downcast::<gtk::Window>() {
                        // A template sets its own default size after the
                        // window has joined the list: apply ours later.
                        window.connect_map(apply_phone_size);
                        glib::idle_add_local_once(clone!(
                            #[weak]
                            window,
                            move || apply_phone_size(&window)
                        ));
                    }
                }
            });
            // macOS keeps room for its own window buttons whatever the
            // layout setting says, and header bars appear with every new
            // page: keep switching their button areas off.
            glib::timeout_add_local(std::time::Duration::from_millis(200), || {
                if PHONE_SIZE.get().is_some() {
                    for window in visible_windows() {
                        utils::for_each_descendant::<_, adw::HeaderBar>(&window, &mut |bar| {
                            // A dialog's header bar holds its close button.
                            let in_dialog = bar.ancestor(adw::Dialog::static_type()).is_some();
                            if !in_dialog
                                && (bar.shows_start_title_buttons() || bar.shows_end_title_buttons())
                            {
                                bar.set_show_start_title_buttons(false);
                                bar.set_show_end_title_buttons(false);
                            }
                        });
                    }
                }
                glib::ControlFlow::Continue
            });
        }
        visible_windows().iter().for_each(apply_phone_size);
        glib::timeout_add_local_once(
            std::time::Duration::from_millis(600),
            clone!(
                #[weak(rename_to = app)]
                self,
                move || {
                    let mut out = String::new();
                    for window in visible_windows() {
                        let widget = window.upcast_ref::<gtk::Widget>();
                        let (min_width, ..) = widget.measure(gtk::Orientation::Horizontal, -1);
                        let (min_height, ..) =
                            widget.measure(gtk::Orientation::Vertical, width.max(min_width));
                        let fits = window.width() == width && window.height() == height;
                        out.push_str(&format!(
                            "{}: {} asked {width}x{height} got {}x{} min {min_width}x{min_height}\n",
                            if fits { "ok" } else { "error: other size" },
                            describe(widget),
                            window.width(),
                            window.height(),
                        ));
                        if min_width > width {
                            min_width_chain(widget, width, 1, &mut out);
                        }
                    }
                    app.write_artifact("resize.txt", &out);
                }
            ),
        );
    }

    /// Writes to `measure.txt` what does not fit a phone in the topmost
    /// popover, dialog or window: widgets allocated past its edge, widgets
    /// whose minimum width is above the window width, areas that scroll
    /// sideways, touch targets under 44x44 and cut-off labels.
    fn auto_measure(&self) {
        let window = self.top_window();
        let root = self.top_root();
        let window_widget = window.upcast_ref::<gtk::Widget>();
        let (min_width, ..) = window_widget.measure(gtk::Orientation::Horizontal, -1);
        let mut out = format!(
            "window: {} {}x{} min-width {min_width}\nroot: {} {}x{}\n",
            describe(window_widget),
            window.width(),
            window.height(),
            describe(&root),
            root.width(),
            root.height(),
        );
        if root.is::<gtk::Popover>()
            && (root.width() > window.width() || root.height() > window.height())
        {
            out.push_str(&format!(
                "[popover-larger-than-window] {}x{} in {}x{}\n",
                root.width(),
                root.height(),
                window.width(),
                window.height()
            ));
        }
        let mut findings = Findings::default();
        let limit = root.width().min(window.width());
        measure_walk(&root, &root, limit, false, false, &mut findings);
        out.push_str(&findings.report());
        self.write_artifact("measure.txt", &out);
    }

    /// Replays a touch long press on the widget `target` names (as
    /// `auto-click` does; `message:ID` names an on-screen message of the
    /// open chat). The long-press gesture is looked for on the widget, inside
    /// it, then on its ancestors. `longpress.txt` has the outcome; when no
    /// such gesture exists it lists the right-click gestures found instead.
    fn auto_long_press(&self, target: &str) {
        let root = self.top_root();
        if let Some(emoji) = target.strip_prefix("emoji:") {
            self.write_artifact("longpress.txt", &self.emoji_cell(&root, emoji, true));
            return;
        }
        let found = if let Some(id) = target.strip_prefix("message:") {
            let id = id.trim().parse::<MessageId>().ok();
            let mut row = None;
            utils::for_each_descendant::<_, ui::MessageRow>(&root, &mut |r| {
                let row_id = r.message().downcast_ref::<model::Message>().map(|m| m.id());
                if r.is_mapped() && id.is_some() && row_id == id {
                    row = Some(r.clone().upcast::<gtk::Widget>());
                }
            });
            row
        } else {
            let widgets = mapped_widgets(&root);
            pick_match(widgets.iter().map(|w| (w, widget_strings(w))), target, 0).cloned()
        };
        let Some(found) = found else {
            self.write_artifact("longpress.txt", &format!("error: nothing matches {target:?}\n"));
            return;
        };
        let long_press = |w: &gtk::Widget| controller::<gtk::GestureLongPress>(w).map(|g| (w.clone(), g));
        let ancestors = || std::iter::successors(Some(found.clone()), |w| w.parent());
        let hit = long_press(&found)
            .or_else(|| mapped_widgets(&found).iter().find_map(long_press))
            .or_else(|| ancestors().find_map(|w| long_press(&w)));
        match hit {
            Some((widget, gesture)) => {
                // A message is pressed in the middle of its bubble: a short
                // bubble does not reach the middle of the row, and a press
                // beside it opens nothing.
                let bubble = utils::descendant::<_, ui::MessageBase>(&widget)
                    .and_then(|base| base.compute_bounds(&widget))
                    .map(|b| ((b.x() + b.width() / 2.0) as f64, (b.y() + b.height() / 2.0) as f64));
                let (x, y) = bubble.unwrap_or((widget.width() as f64 / 2.0, widget.height() as f64 / 2.0));
                gesture.emit_by_name::<()>("pressed", &[&x, &y]);
                self.write_artifact(
                    "longpress.txt",
                    &format!("ok: {} (matched {})\n", describe(&widget), describe(&found)),
                );
            }
            None => {
                let secondary: Vec<String> = ancestors()
                    .chain(mapped_widgets(&found))
                    .filter(|w| {
                        controller::<gtk::GestureClick>(w)
                            .is_some_and(|g| g.button() == gtk::gdk::BUTTON_SECONDARY)
                    })
                    .map(|w| describe(&w))
                    .collect();
                self.write_artifact(
                    "longpress.txt",
                    &format!(
                        "error: no long-press gesture at {}; right-click only: {}\n",
                        describe(&found),
                        if secondary.is_empty() { "none".to_string() } else { secondary.join(", ") }
                    ),
                );
            }
        }
    }

    /// Replays a double click on a message of the open chat (`message:ID`):
    /// "released" with a press count of two on the row's primary click
    /// gestures. The outcome goes to `doubleclick.txt`.
    fn auto_double_click(&self, target: &str) {
        self.auto_message_click(target, gtk::gdk::BUTTON_PRIMARY, 2, "doubleclick.txt");
    }

    /// Replays a click of `button` with a press count of `n_press` on the
    /// click gestures of a message row (`message:ID`), at the middle of its
    /// content. With the secondary button this is the right click that
    /// opens the message menu, through the row's own handler.
    fn auto_message_click(&self, target: &str, button: u32, n_press: i32, artifact: &str) {
        let id = target
            .strip_prefix("message:")
            .unwrap_or(target)
            .trim()
            .parse::<MessageId>()
            .ok();
        let root = self.top_root();
        let mut row = None;
        utils::for_each_descendant::<_, ui::MessageRow>(&root, &mut |r| {
            let row_id = r.message().downcast_ref::<model::Message>().map(|m| m.id());
            if r.is_mapped() && id.is_some() && row_id == id {
                row = Some(r.clone().upcast::<gtk::Widget>());
            }
        });
        let Some(row) = row else {
            self.write_artifact(artifact, &format!("error: no mapped row for {target:?}\n"));
            return;
        };
        let primary = |w: &gtk::Widget| {
            let controllers = w.observe_controllers();
            (0..controllers.n_items())
                .filter_map(|index| controllers.item(index).and_downcast::<gtk::GestureClick>())
                .filter(|gesture| {
                    gesture.button() == button || (button == gtk::gdk::BUTTON_PRIMARY && gesture.button() == 0)
                })
                .collect::<Vec<_>>()
        };
        let mut gestures = primary(&row);
        let mut owner = describe(&row);
        if gestures.is_empty() {
            for widget in mapped_widgets(&row) {
                gestures = primary(&widget);
                if !gestures.is_empty() {
                    owner = describe(&widget);
                    break;
                }
            }
        }
        if gestures.is_empty() {
            self.write_artifact(artifact, &format!("error: no click gesture in {}\n", describe(&row)));
            return;
        }
        // The middle of the bubble, in the row's coordinates.
        let content = row
            .first_child()
            .and_then(|child| child.compute_bounds(&row))
            .map(|b| ((b.x() + b.width() / 2.0) as f64, (b.y() + b.height() / 2.0) as f64));
        let (x, y) = content.unwrap_or((row.width() as f64 / 2.0, row.height() as f64 / 2.0));
        for gesture in &gestures {
            gesture.emit_by_name::<()>("pressed", &[&n_press, &x, &y]);
            gesture.emit_by_name::<()>("released", &[&n_press, &x, &y]);
        }
        self.write_artifact(artifact, &format!("ok: {owner}\n"));
    }

    /// Frame statistics of the main window for `seconds`, to `bench.txt`.
    ///
    /// With a `speed` (logical px per second, negative = towards older
    /// messages) the open chat is scrolled from a tick callback, turning
    /// round at either end; the intervals between ticks then show how long
    /// the main thread needs per frame (layout and snapshot, not the GPU).
    /// With speed 0 nothing is driven and the frames the window paints on its
    /// own are counted, which is the idle redraw rate.
    ///
    /// With `chat_list` the chat list on screen is scrolled instead of the
    /// open chat (`auto-bench-list`).
    ///
    /// With a `span` (logical px, `auto-bench-seen`) the scroll turns round
    /// after that distance instead of at the ends, so after the first pass
    /// it goes back and forth over content that was shown before: what a
    /// finger does most. The first pass there and back is left out of the
    /// statistics.
    ///
    /// `work_ms` is the main thread's time inside each frame, from the frame
    /// clock's `before-paint` to its `after-paint`, as in the frame
    /// statistics; `cpu_ms_per_frame` is all the CPU time the main thread
    /// used during the run, between frames too, over the frames painted.
    fn auto_bench(&self, speed: f64, seconds: f64, span: f64, chat_list: bool) {
        use std::cell::Cell;
        use std::cell::RefCell;
        use std::rc::Rc;

        #[derive(Default)]
        struct Run {
            start: Option<i64>,
            last: Option<i64>,
            intervals: Vec<f64>,
            direction: f64,
            turns: u32,
            travelled: f64,
            /// Distance from where the run started, in the first direction.
            offset: f64,
            layouts: Rc<Cell<u32>>,
            work: Rc<RefCell<Vec<f64>>>,
            /// Frames over the budget by the phase that took most of them.
            over_phase: Rc<Cell<[u32; 2]>>,
            cpu_start_ns: u64,
        }
        fn report(run: &Run, speed: f64, seconds: f64, tail: &str) -> String {
            let mut sorted = run.intervals.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let at = |q: f64| sorted.get(((sorted.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or(0.0);
            let total: f64 = sorted.iter().sum();
            let mean = if sorted.is_empty() { 0.0 } else { total / sorted.len() as f64 };
            let mut work = run.work.borrow().clone();
            let over = work.iter().filter(|ms| **ms > 16.7).count();
            let over_budget = work.iter().filter(|ms| **ms > utils::frame_stats::BUDGET_MS).count();
            // The longest few, so that one frame a suspend fell into can be
            // told from the rest.
            let mut top = work.clone();
            top.sort_by(|a, b| b.total_cmp(a));
            let top = top.iter().take(5).map(|ms| format!("{ms:.1}")).collect::<Vec<_>>().join(" ");
            let work = utils::frame_stats::Summary::of(&mut work);
            let cpu_ms = utils::stall_stats::thread_cpu_ns().saturating_sub(run.cpu_start_ns) as f64 / 1e6;
            let tail = format!(
                "work_ms mean {:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2} frames {}\nwork_over_16_7ms: {} longest: {top}\nwork_over_4ms: {over_budget} (before-draw:{} draw:{})\ncpu_ms_per_frame: {:.2}\n{tail}",
                work.mean,
                work.p50,
                work.p95,
                work.p99,
                work.max,
                work.count,
                over,
                run.over_phase.get()[0],
                run.over_phase.get()[1],
                if work.count > 0 { cpu_ms / work.count as f64 } else { 0.0 },
            );
            format!(
                "speed_px_s: {speed}\nseconds: {seconds}\nframes: {}\nfps: {:.1}\ninterval_ms mean {:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}\nover_20ms: {}\nover_34ms: {}\nover_100ms: {}\ntravelled_px: {:.0}\nturns: {}\nlayout_passes: {}\n{tail}",
                sorted.len() + usize::from(run.start.is_some()),
                if total > 0.0 { sorted.len() as f64 * 1000.0 / total } else { 0.0 },
                mean,
                at(0.5),
                at(0.95),
                at(0.99),
                sorted.last().copied().unwrap_or(0.0),
                sorted.iter().filter(|v| **v > 20.0).count(),
                sorted.iter().filter(|v| **v > 34.0).count(),
                sorted.iter().filter(|v| **v > 100.0).count(),
                run.travelled,
                run.turns,
                run.layouts.get(),
            )
        }

        let window = self.main_window();
        let history = utils::descendant::<_, ui::ChatHistory>(&window);
        let adjustment = if chat_list {
            // One list per folder page is kept, and the neighbours of the
            // one on screen are mapped too: take the longest of the mapped.
            let mut found: Option<gtk::Adjustment> = None;
            let range = |adjustment: &gtk::Adjustment| adjustment.upper() - adjustment.page_size() - adjustment.lower();
            utils::for_each_descendant::<_, ui::SidebarChatList>(&window, &mut |list| {
                let adjustment = utils::descendant::<_, gtk::ScrolledWindow>(list)
                    .filter(|_| list.is_mapped())
                    .map(|scrolled| scrolled.vadjustment());
                if let Some(adjustment) = adjustment
                    && found.as_ref().is_none_or(|best| range(&adjustment) > range(best))
                {
                    found = Some(adjustment);
                }
            });
            found
        } else {
            history
                .as_ref()
                .and_then(utils::descendant::<_, gtk::ScrolledWindow>)
                .map(|scrolled| scrolled.vadjustment())
        };
        let run = Rc::new(RefCell::new(Run {
            direction: if speed < 0.0 { -1.0 } else { 1.0 },
            cpu_start_ns: utils::stall_stats::thread_cpu_ns(),
            ..Default::default()
        }));
        // Layout passes of the frame clock: more than one per frame, or any
        // at all while nothing moves, is a widget that keeps asking for a resize.
        let layout_watch = window.frame_clock().map(|clock| {
            let layouts = run.borrow().layouts.clone();
            let work = run.borrow().work.clone();
            let over_phase = run.borrow().over_phase.clone();
            let began = Rc::new(Cell::new(None::<std::time::Instant>));
            let began_at = Rc::new(Cell::new(0i64));
            let log_frames = std::env::var_os("PAPER_PLANE_HISTORY_FRAME_LOG").is_some_and(|value| value != "0");
            // Where the frame was after its update and after its layout.
            let marks = Rc::new(Cell::new((0.0f64, 0.0f64)));
            let since = |began: &Cell<Option<std::time::Instant>>| {
                began.get().map_or(0.0, |began| began.elapsed().as_secs_f64() * 1000.0)
            };
            let handlers = vec![
                clock.connect_update({
                    let (began, marks) = (began.clone(), marks.clone());
                    move |_| marks.set((since(&began), since(&began)))
                }),
                clock.connect_layout({
                    let (began, marks) = (began.clone(), marks.clone());
                    move |_| {
                        layouts.set(layouts.get() + 1);
                        marks.set((marks.get().0, since(&began)));
                    }
                }),
                clock.connect_before_paint({
                    let (began, began_at) = (began.clone(), began_at.clone());
                    move |_| {
                        began.set(Some(std::time::Instant::now()));
                        began_at.set(glib::monotonic_time());
                    }
                }),
                clock.connect_after_paint(move |_| {
                    if let Some(began) = began.take() {
                        let ms = began.elapsed().as_secs_f64() * 1000.0;
                        work.borrow_mut().push(ms);
                        if ms > utils::frame_stats::BUDGET_MS {
                            // Before the drawing, or the drawing.
                            let before = marks.get().1;
                            // `PAPER_PLANE_HISTORY_FRAME_LOG=1`: when the
                            // frame began (monotonic, µs), for a profile
                            // of the frames over the budget alone.
                            if log_frames {
                                eprintln!(
                                    "pp-work t={} us={:.0} update_us={:.0} layout_us={:.0}",
                                    began_at.get(),
                                    ms * 1000.0,
                                    marks.get().0 * 1000.0,
                                    before * 1000.0
                                );
                            }
                            let mut counts = over_phase.get();
                            counts[usize::from(ms - before > before)] += 1;
                            over_phase.set(counts);
                        }
                    }
                }),
            ];
            (clock, handlers)
        });
        let layout_watch = Rc::new(RefCell::new(layout_watch));
        let finish = {
            let (app, run, history) = (self.clone(), run.clone(), history.clone());
            move || {
                if let Some((clock, handlers)) = layout_watch.borrow_mut().take() {
                    for handler in handlers {
                        clock.disconnect(handler);
                    }
                }
                let tail = history.as_ref().map(|h| h.debug_state()).unwrap_or_default();
                let tail: String = tail.lines().take(12).collect::<Vec<_>>().join("\n");
                app.write_artifact("bench.txt", &report(&run.borrow(), speed, seconds, &tail));
            }
        };

        if speed == 0.0 {
            let Some(clock) = window.frame_clock() else {
                self.write_artifact("bench.txt", "error: the main window has no frame clock (hidden?)\n");
                return;
            };
            let handler = clock.connect_after_paint({
                let run = run.clone();
                move |clock| {
                    let now = clock.frame_time();
                    let mut run = run.borrow_mut();
                    run.start.get_or_insert(now);
                    if let Some(last) = run.last.replace(now) {
                        run.intervals.push((now - last) as f64 / 1000.0);
                    }
                }
            });
            glib::timeout_add_local_once(std::time::Duration::from_secs_f64(seconds), move || {
                clock.disconnect(handler);
                finish();
            });
            return;
        }

        let first_direction = if speed < 0.0 { -1.0 } else { 1.0 };
        window.add_tick_callback(move |_, clock| {
            let now = clock.frame_time();
            let mut state = run.borrow_mut();
            let start = *state.start.get_or_insert(now);
            if let Some(last) = state.last.replace(now) {
                let dt = (now - last) as f64 / 1000.0;
                state.intervals.push(dt);
                if let Some(adjustment) = &adjustment {
                    let (lower, upper) = (adjustment.lower(), adjustment.upper() - adjustment.page_size());
                    let step = speed.abs() * state.direction * dt / 1000.0;
                    let value = (adjustment.value() + step).clamp(lower, upper.max(lower));
                    let moved = value - adjustment.value();
                    state.offset += moved * first_direction;
                    let turn = if span > 0.0 {
                        // Out to `span`, back to where it started, and again.
                        let out = state.direction == first_direction;
                        (out && (state.offset >= span || moved == 0.0)) || (!out && (state.offset <= 0.0 || moved == 0.0))
                    } else {
                        (value <= lower && state.direction < 0.0) || (value >= upper && state.direction > 0.0)
                    };
                    if turn {
                        state.direction = -state.direction;
                        state.turns += 1;
                        if span > 0.0 && state.turns == 2 {
                            // Everything from here on was shown before.
                            state.intervals.clear();
                            state.work.borrow_mut().clear();
                            state.over_phase.set([0; 2]);
                            state.cpu_start_ns = utils::stall_stats::thread_cpu_ns();
                        }
                    }
                    state.travelled += moved.abs();
                    drop(state);
                    adjustment.set_value(value);
                }
            }
            if (now - start) as f64 / 1_000_000.0 >= seconds {
                finish();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// `close`, `hide`, `minimize` or `present` on the main window, to check
    /// what the application does without one. Says what is left in `window.txt`.
    fn auto_window(&self, verb: &str) {
        let window = self.main_window();
        match verb {
            "close" => window.close(),
            "hide" => window.set_visible(false),
            "minimize" => window.minimize(),
            "present" => {
                window.set_visible(true);
                window.present();
            }
            other => {
                self.write_artifact("window.txt", &format!("error: unknown verb {other:?}\n"));
                return;
            }
        }
        let app = self.clone();
        let verb = verb.to_owned();
        glib::timeout_add_local_once(std::time::Duration::from_millis(400), move || {
            let windows: Vec<String> = gtk::Window::list_toplevels()
                .into_iter()
                .filter_map(|w| w.downcast::<gtk::Window>().ok())
                .map(|w| format!("{} visible={} mapped={}", w.type_().name(), w.is_visible(), w.is_mapped()))
                .collect();
            app.write_artifact("window.txt", &format!("ok: {verb}\n{}\n", windows.join("\n")));
        });
    }

    /// Writes `startup.txt` when the main window has painted its first frame:
    /// milliseconds since the bridge was set up (application start-up), and
    /// again when the first chat row is on screen.
    fn watch_first_frame(&self) {
        let started = std::time::Instant::now();
        let app = self.clone();
        let mut first_frame: Option<u128> = None;
        glib::timeout_add_local(std::time::Duration::from_millis(4), move || {
            let window = gtk::Window::list_toplevels()
                .into_iter()
                .find_map(|w| w.downcast::<ui::Window>().ok());
            let Some(window) = window.filter(|w| w.is_mapped()) else {
                return if started.elapsed().as_secs() > 60 {
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                };
            };
            let painted = window
                .frame_clock()
                .is_some_and(|clock| clock.frame_counter() > 0);
            if !painted {
                return glib::ControlFlow::Continue;
            }
            let now = started.elapsed().as_millis();
            let first = *first_frame.get_or_insert(now);
            let mut rows = 0;
            utils::for_each_descendant::<_, ui::SidebarRow>(&window, &mut |_| rows += 1);
            if rows == 0 && started.elapsed().as_secs() < 30 {
                app.write_artifact("startup.txt", &format!("first_frame_ms: {first}\n"));
                return glib::ControlFlow::Continue;
            }
            app.write_artifact(
                "startup.txt",
                &format!("first_frame_ms: {first}\nfirst_chat_row_ms: {now}\n"),
            );
            glib::ControlFlow::Break
        });
    }

    /// Renders the open popover (context menu, picker) to `popover.png`.
    fn auto_screenshot_popover(&self) {
        let root = self.top_root();
        if root.is::<gtk::Popover>() {
            self.save_widget_png(&root, "popover.png");
        } else {
            log::warn!("auto-screenshot-popover: no popover is open");
        }
    }
}

/// Every visible window, the main one included.
fn visible_windows() -> Vec<gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .filter(|w| w.is_visible())
        .collect()
}

fn apply_phone_size(window: &gtk::Window) {
    if let Some((width, height)) = PHONE_SIZE.get() {
        if window.is_maximized() {
            window.unmaximize();
        }
        window.set_default_size(width, height);
    }
}

/// The first event controller of type `T` on `widget`.
fn controller<T: IsA<glib::Object>>(widget: &gtk::Widget) -> Option<T> {
    let controllers = widget.observe_controllers();
    (0..controllers.n_items())
        .find_map(|index| controllers.item(index).and_then(|c| c.downcast::<T>().ok()))
}

/// Follows the widest-minimum child down from `widget` while it is above
/// `limit`: the last line names the widget that forces the width.
fn min_width_chain(widget: &gtk::Widget, limit: i32, depth: usize, out: &mut String) {
    let (min, ..) = widget.measure(gtk::Orientation::Horizontal, -1);
    if min <= limit {
        return;
    }
    out.push_str(&format!("{}min {min}: {}\n", "  ".repeat(depth), describe(widget)));
    let mut widest: Option<(i32, gtk::Widget)> = None;
    let mut child = widget.first_child();
    while let Some(current) = child {
        if current.is_mapped() {
            let (child_min, ..) = current.measure(gtk::Orientation::Horizontal, -1);
            if widest.as_ref().is_none_or(|(w, _)| child_min > *w) {
                widest = Some((child_min, current.clone()));
            }
        }
        child = current.next_sibling();
    }
    if let Some((_, widest)) = widest {
        min_width_chain(&widest, limit, depth + 1, out);
    }
}

/// Whether `widget` is something a finger aims at: a button, switch or
/// row, or another widget with a click gesture. Message bubbles, text and
/// containers take clicks too (selection, links, dragging) but nobody aims
/// at their outline, and a list item is as tall as its content.
fn is_touch_target(widget: &gtk::Widget) -> bool {
    let name = widget.type_().name();
    // A row of the history: of the list view, or of the windowed list.
    if name == "GtkListItemWidget" || name == "PaplHistoryListItem" {
        return false;
    }
    if is_clickable(widget) {
        return true;
    }
    const NOT_AIMED_AT: &[&str] = &[
        "Message", "Label", "Text", "Scrolled", "EventRow", "FlowBox", "Box", "WindowHandle",
        "Range", "Scale", "Overlay", "ListView", "GridView", "History", "Sheet", "Dialog",
    ];
    controller::<gtk::GestureClick>(widget).is_some()
        && !NOT_AIMED_AT.iter().any(|part| name.contains(part))
}

/// Whether a `width`x`height` widget is too small to hit with a finger.
fn too_small_to_touch(width: i32, height: i32) -> bool {
    width > 0 && height > 0 && (width < MIN_TOUCH_TARGET || height < MIN_TOUCH_TARGET)
}

/// The findings of `auto-measure`: equal lines are counted, not repeated.
#[derive(Default)]
struct Findings {
    lines: Vec<(String, usize)>,
}

impl Findings {
    fn add(&mut self, line: String) {
        match self.lines.iter_mut().find(|(known, _)| *known == line) {
            Some((_, count)) => *count += 1,
            None => self.lines.push((line, 1)),
        }
    }

    /// Lines grouped by their `[kind]` prefix, in order of first appearance.
    fn report(&self) -> String {
        let kind = |line: &str| line.split(']').next().unwrap_or_default().to_string();
        let mut kinds: Vec<String> = Vec::new();
        for (line, _) in &self.lines {
            if !kinds.contains(&kind(line)) {
                kinds.push(kind(line));
            }
        }
        let mut out = String::new();
        for wanted in kinds {
            for (line, count) in self.lines.iter().filter(|(line, _)| kind(line) == wanted) {
                out.push_str(line);
                if *count > 1 {
                    out.push_str(&format!("  (x{count})"));
                }
                out.push('\n');
            }
        }
        out
    }
}

/// `describe`, cut short, plus the named or application-defined ancestors
/// (nearest last) that tell where the widget lives.
fn locate(widget: &gtk::Widget, root: &gtk::Widget) -> String {
    let mut parts = Vec::new();
    let mut current = widget.parent();
    while let Some(ancestor) = current {
        if ancestor == *root || parts.len() == 4 {
            break;
        }
        let name = ancestor.type_().name();
        let id = ancestor
            .buildable_id()
            .filter(|id| !id.starts_with("___") && !LIBRARY_IDS.contains(&id.as_str()));
        match id {
            Some(id) => parts.push(format!("{name}#{id}")),
            None if !name.starts_with("Gtk") && !name.starts_with("Adw") => {
                parts.push(name.to_string());
            }
            None => {}
        }
        current = ancestor.parent();
    }
    parts.reverse();
    let mut own: String = describe(widget).replace('\n', " ").chars().take(70).collect();
    if !parts.is_empty() {
        own.push_str(&format!("  in {}", parts.join(" > ")));
    }
    own
}

/// Collects the phone-size findings of `widget` and its mapped descendants.
/// `clipped` is set under a widget already reported as past the edge, and
/// `sideways` under one that scrolls or pages sideways by design.
fn measure_walk(
    widget: &gtk::Widget,
    root: &gtk::Widget,
    limit: i32,
    mut clipped: bool,
    mut sideways: bool,
    findings: &mut Findings,
) {
    if !widget.is_mapped() {
        return;
    }
    let width = widget.width();
    if let Some(scrolled) = widget.downcast_ref::<gtk::ScrolledWindow>() {
        let adjustment = scrolled.hadjustment();
        if adjustment.upper() > adjustment.page_size() + 1.0 {
            findings.add(format!(
                "[scrolls-sideways] content {} in {}: {}",
                adjustment.upper(),
                adjustment.page_size(),
                locate(widget, root)
            ));
            sideways = true;
        }
    }
    if widget.type_().name() == "AdwCarousel" {
        sideways = true;
    }
    if !sideways {
        if !clipped && let Some(bounds) = widget.compute_bounds(root) {
            let (left, right) = (bounds.x(), bounds.x() + bounds.width());
            if width > 0 && (left < -1.0 || right > root.width() as f32 + 1.0) {
                findings.add(format!(
                    "[past-edge] x {left:.0}..{right:.0} of {}: {}",
                    root.width(),
                    locate(widget, root)
                ));
                clipped = true;
            }
        }
        let (min, ..) = widget.measure(gtk::Orientation::Horizontal, -1);
        if min > limit {
            let mut child = widget.first_child();
            let mut child_forces = false;
            while let Some(current) = child {
                child_forces |= current.is_mapped()
                    && current.measure(gtk::Orientation::Horizontal, -1).0 > limit;
                child = current.next_sibling();
            }
            if !child_forces {
                findings.add(format!("[min-width] {min} > {limit}: {}", locate(widget, root)));
            }
        }
    }
    let reacts = is_touch_target(widget);
    // `width()` is the content box; a finger hits the border box, which
    // adds the CSS padding and border.
    if reacts
        && widget.is_sensitive()
        && let Some(bounds) = widget.compute_bounds(widget)
    {
        let (width, height) = (bounds.width().round() as i32, bounds.height().round() as i32);
        if too_small_to_touch(width, height) {
            findings.add(format!("[small-target] {width}x{height}: {}", locate(widget, root)));
        }
    }
    if let Some(label) = widget.downcast_ref::<gtk::Label>()
        && label.layout().is_ellipsized()
    {
        findings.add(format!("[ellipsized] {}", locate(widget, root)));
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        measure_walk(&current, root, limit, clipped, sideways, findings);
        child = current.next_sibling();
    }
}

/// `widget` and its mapped descendants, depth-first.
fn mapped_widgets(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    fn walk(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
        if !widget.is_mapped() {
            return;
        }
        out.push(widget.clone());
        let mut child = widget.first_child();
        while let Some(current) = child {
            walk(&current, out);
            child = current.next_sibling();
        }
    }
    let mut out = Vec::new();
    walk(widget, &mut out);
    out
}

/// The texts a widget is known by: Blueprint id, label, title, tooltip.
fn widget_strings(widget: &gtk::Widget) -> Vec<String> {
    let mut strings = Vec::new();
    let mut add = |text: Option<glib::GString>| {
        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
            strings.push(text.to_string());
        }
    };
    // Blueprint names anonymous objects "___object_N___"; that is not an id.
    add(widget.buildable_id().filter(|id| !id.starts_with("___")));
    // A widget made in code can be named too (`set_widget_name`); one that
    // was not has its type's name.
    let name = widget.widget_name();
    if name != widget.type_().name() {
        add(Some(name));
    }
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        add(Some(label.text()));
    }
    if let Some(button) = widget.downcast_ref::<gtk::Button>() {
        add(button.label());
    }
    if let Some(row) = widget.downcast_ref::<adw::PreferencesRow>() {
        add(Some(row.title()));
    }
    if let Some(content) = widget.downcast_ref::<adw::ButtonContent>() {
        add(Some(content.label()));
    }
    if let Some(page) = widget.downcast_ref::<adw::NavigationPage>() {
        add(Some(page.title()));
    }
    if let Some(title) = widget.downcast_ref::<adw::WindowTitle>() {
        add(Some(title.title()));
    }
    add(widget.tooltip_text());
    // A button that is only an icon, with no tooltip, still has to be
    // reachable: "icon:pan-down-symbolic".
    if let Some(button) = widget.downcast_ref::<gtk::Button>()
        && let Some(icon) = button.icon_name()
    {
        strings.push(format!("icon:{icon}"));
    }
    strings
}

fn describe(widget: &gtk::Widget) -> String {
    let strings = widget_strings(widget);
    if strings.is_empty() {
        widget.type_().name().to_string()
    } else {
        format!("{} {:?}", widget.type_().name(), strings.join(" / "))
    }
}

/// Ids of template children inside GTK and libadwaita's own widgets; they
/// name no screen element and would bury the dump.
const LIBRARY_IDS: &[&str] = &[
    "box", "header", "header_box", "prefixes", "suffixes", "title", "title_box", "subtitle", "label",
    "listbox", "listbox_box", "scrolled_window", "description", "image", "icon", "arrow", "widget",
    "contents", "button", "stack", "revealer", "clamp", "toast_overlay", "action_row", "empty_title",
    "editable_area", "text", "entry", "popover", "list", "bin", "child_bin", "main_box", "indicator",
];

/// What a text field holds, for the dump.
fn widget_value(widget: &gtk::Widget) -> Option<String> {
    if widget.is::<gtk::Text>() {
        return None;
    }
    if let Some(editable) = widget.downcast_ref::<gtk::Editable>() {
        return Some(editable.text().to_string());
    }
    if let Some(switch) = widget.downcast_ref::<gtk::Switch>() {
        return Some(if switch.is_active() { "on" } else { "off" }.to_string());
    }
    None
}

/// One line per widget that says something; `depth` counts printed
/// ancestors only, so the indentation shows nesting without the plumbing.
fn dump_tree(widget: &gtk::Widget, depth: usize, out: &mut String) {
    if !widget.is_mapped() {
        return;
    }
    let mut strings = widget_strings(widget);
    let own_id = widget.buildable_id().is_some_and(|id| strings.first() == Some(&id.to_string()));
    if own_id && strings.len() == 1 && !is_clickable(widget) && widget_value(widget).is_none() {
        // A bare container id.
        strings.clear();
    }
    if own_id && strings.first().is_some_and(|id| LIBRARY_IDS.contains(&id.as_str())) {
        strings.remove(0);
    }
    let value = widget_value(widget);
    let printed = !strings.is_empty() || value.is_some();
    if printed {
        let state = if widget.is_sensitive() { "" } else { " (insensitive)" };
        let value = value.map(|v| format!(" = {v:?}")).unwrap_or_default();
        out.push_str(&format!(
            "{}{} {}{value}{state}\n",
            "  ".repeat(depth),
            widget.type_().name(),
            strings
                .iter()
                .map(|s| format!("{:?}", s.replace('\n', " ")))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    let mut child = widget.first_child();
    while let Some(current) = child {
        dump_tree(&current, depth + printed as usize, out);
        child = current.next_sibling();
    }
}

/// Picks the `index`-th candidate one of whose strings equals `needle`
/// (ignoring case); when nothing equals it, the `index`-th that contains it.
fn pick_match<T>(
    candidates: impl Iterator<Item = (T, Vec<String>)>,
    needle: &str,
    index: usize,
) -> Option<T> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    let mut exact = Vec::new();
    let mut partial = Vec::new();
    for (candidate, strings) in candidates {
        let strings: Vec<String> = strings.iter().map(|s| s.trim().to_lowercase()).collect();
        if strings.contains(&needle) {
            exact.push(candidate);
        } else if strings.iter().any(|s| s.contains(&needle)) {
            partial.push(candidate);
        }
    }
    let mut matches = if exact.is_empty() { partial } else { exact };
    (index < matches.len()).then(|| matches.swap_remove(index))
}

fn is_clickable(widget: &gtk::Widget) -> bool {
    widget.is::<gtk::Button>()
        || widget.is::<gtk::ListBoxRow>()
        || widget.is::<gtk::FlowBoxChild>()
        || widget.is::<gtk::Switch>()
        || widget.is::<gtk::CheckButton>()
        || widget.is::<gtk::MenuButton>()
        || matches!(
            widget.type_().name(),
            "GtkListItemWidget" | "GtkModelButton" | "AdwTabButton" | "GtkColumnViewRowWidget" | "PaplSidebarChatCell"
        )
}

/// The nearest thing that reacts to a click, from `widget` up to `root`.
fn clickable_ancestor(widget: &gtk::Widget, root: &gtk::Widget) -> gtk::Widget {
    let mut current = Some(widget.clone());
    while let Some(candidate) = current {
        if is_clickable(&candidate) {
            return candidate;
        }
        if candidate == *root {
            break;
        }
        current = candidate.parent();
    }
    widget.clone()
}

/// Activates a widget the way a click or Enter would.
fn press(widget: &gtk::Widget) -> bool {
    if !widget.is_sensitive() {
        return false;
    }
    if let Some(button) = widget.downcast_ref::<gtk::MenuButton>() {
        button.popup();
        return true;
    }
    if let Some(button) = widget.downcast_ref::<gtk::Button>() {
        button.emit_clicked();
        return true;
    }
    if let Some(row) = widget.downcast_ref::<adw::ActionRow>()
        && let Some(activatable) = row.activatable_widget()
    {
        return press(&activatable);
    }
    if let Some(check) = widget.downcast_ref::<gtk::CheckButton>() {
        check.set_active(!check.is_active());
        return true;
    }
    if let Some(switch) = widget.downcast_ref::<gtk::Switch>() {
        switch.set_active(!switch.is_active());
        return true;
    }
    widget.activate() || press_gesture(widget)
}

/// Last resort for a widget that reacts to a raw click only: replays
/// "pressed" and "released" on its click gestures. Handlers that read the
/// gesture's current event see none.
fn press_gesture(widget: &gtk::Widget) -> bool {
    let controllers = widget.observe_controllers();
    let mut pressed = false;
    for index in 0..controllers.n_items() {
        if let Some(gesture) = controllers.item(index).and_downcast::<gtk::GestureClick>() {
            gesture.emit_by_name::<()>("pressed", &[&1i32, &0f64, &0f64]);
            gesture.emit_by_name::<()>("released", &[&1i32, &0f64, &0f64]);
            pressed = true;
        }
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::Findings;
    use super::pick_match;
    use super::too_small_to_touch;

    #[test]
    fn touch_target_needs_44_on_both_sides() {
        assert!(too_small_to_touch(34, 34));
        assert!(too_small_to_touch(360, 43));
        assert!(too_small_to_touch(24, 60));
        assert!(!too_small_to_touch(44, 44));
        // Not allocated yet: nothing to hit, nothing to report.
        assert!(!too_small_to_touch(0, 0));
    }

    #[test]
    fn findings_count_repeats_and_group_by_kind() {
        let mut findings = Findings::default();
        findings.add("[small-target] 34x34: a".into());
        findings.add("[min-width] 412 > 360: b".into());
        findings.add("[small-target] 34x34: a".into());
        findings.add("[small-target] 20x20: c".into());
        assert_eq!(
            findings.report(),
            "[small-target] 34x34: a  (x2)\n[small-target] 20x20: c\n[min-width] 412 > 360: b\n"
        );
    }

    fn candidates() -> Vec<(&'static str, Vec<String>)> {
        vec![
            ("privacy", vec!["Privacy and Security".into()]),
            ("data", vec!["data_row".into(), "Data and Storage".into()]),
            ("storage", vec!["Storage Usage".into()]),
            ("data2", vec!["Data and Storage".into()]),
        ]
    }

    #[test]
    fn exact_match_wins_over_contains() {
        assert_eq!(pick_match(candidates().into_iter(), "storage usage", 0), Some("storage"));
        assert_eq!(pick_match(candidates().into_iter(), "Storage", 0), Some("data"));
        assert_eq!(pick_match(candidates().into_iter(), "data_row", 0), Some("data"));
    }

    #[test]
    fn index_picks_among_equal_matches() {
        assert_eq!(pick_match(candidates().into_iter(), "Data and Storage", 1), Some("data2"));
        assert_eq!(pick_match(candidates().into_iter(), "Data and Storage", 2), None);
        assert_eq!(pick_match(candidates().into_iter(), "nothing", 0), None);
        assert_eq!(pick_match(candidates().into_iter(), "  ", 0), None);
    }
}

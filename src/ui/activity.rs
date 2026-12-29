//! The activity gate: one place that knows whether anybody can see the app.
//!
//! Widgets are gated on `map`/`unmap` (see `AGENTS.md`), but a mapped widget
//! stays mapped when its window is covered by another one, when the screen is
//! locked and when it is blanked. Everything that costs CPU without a frame
//! being shown has to stop then: video decoders (they run on GStreamer's own
//! threads, the frame clock does not throttle them), animation ticks, timers.
//!
//! # For widget code
//!
//! ```ignore
//! // In `constructed`: called with `true` when the widget is mapped in a
//! // window somebody looks at, with `false` when either stops being so.
//! ui::activity::bind_animate(&*obj, |obj, animate| {
//!     if animate { obj.start_work() } else { obj.stop_work() }
//! });
//!
//! // In a tick callback or a timer: stop when there is nobody to show it to.
//! if !ui::activity::should_animate(widget) {
//!     return glib::ControlFlow::Break; // `bind_animate` restarts it
//! }
//! ```
//!
//! - [`is_active`]: some window of the app is on screen and looked at.
//! - [`is_window_active`]: the same for one window.
//! - [`should_animate`]: the widget is mapped and its window is active.
//! - [`bind_animate`]: follows `should_animate` for a widget; the callback
//!   runs only on changes. It listens only while the widget is mapped.
//! - [`connect_changed`]: called after anything here changed (activity of a
//!   window, power saving, the settings read below); the handler is removed
//!   when the returned [`Subscription`] is dropped.
//! - [`power_saving`]: "reduce animations": lower frame rates, no autoplay,
//!   no decorative effects (snow, particles). See [`power_saving_for`].
//! - [`autoplay_media`]: whether GIFs and video notes may start by
//!   themselves; [`loop_stickers`]: whether stickers and emoji loop;
//!   [`max_playing_videos`]: how many video decoders may run at once (used
//!   by [`crate::ui::playback`], which is what media widgets should use).
//!
//! Everything here is for the main thread. Before [`init`] ran (unit tests)
//! the gate reports "active" and "no power saving".
//!
//! # What "active" means
//!
//! A window is active when it is visible, mapped, not `suspended`, focused
//! (`is-active`, or it lost the focus less than [`FOCUS_GRACE`] ago) and the
//! login session is neither idle, locked nor switched away.
//!
//! `GtkWindow:suspended` (GTK 4.12) is the xdg-shell `suspended` state
//! (xdg_wm_base version 6). What the compositors of the target devices do,
//! read from the phoc sources (0.59, `src/view.c`, `src/desktop.c`):
//!
//! - phoc sends it since 0.45 (February 2025), 3 seconds after the window
//!   became "certainly not visible": a layer surface of the overlay layer
//!   covers the output (the Phosh lock screen is one), a maximized window is
//!   above it (on a phone every window is, so a window in the background is
//!   suspended), or it is on another workspace.
//! - It is not sent for a screen that is blanked without being locked, nor
//!   while the Phosh overview is open (the window is drawn there as a
//!   thumbnail), nor by phoc older than 0.45.
//!
//! The focus rule covers part of that: the lock screen and an unfolded top
//! panel take the keyboard focus. For a blanked, unlocked screen the login
//! session is asked: logind's `IdleHint` (gnome-session sets it when the
//! session goes idle, which is when the screen blanks), `LockedHint` (Phosh
//! sets it, `src/screen-saver-manager.c`) and `Active`. logind is on the
//! system bus: inside Flatpak this needs
//! `--system-talk-name=org.freedesktop.login1`, without it the session is
//! taken as active. Phosh also implements `org.gnome.Mutter.IdleMonitor`
//! (`src/idle-manager.c`); it is not used here because logind gives the same
//! answer on every desktop.
//!
//! Set `PAPER_PLANE_ALWAYS_ACTIVE=1` to switch the gate off (screenshots of an
//! unfocused window from the automation bridge).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::utils;

/// How long a window that lost the keyboard focus still counts as looked at.
/// Short, so that a menu of the shell or a notification does not stop
/// everything, and so that a quick switch between windows is not visible.
pub(crate) const FOCUS_GRACE: Duration = Duration::from_secs(3);

/// Battery states of UPower's `State` property that mean "running on battery".
const UPOWER_STATE_DISCHARGING: u32 = 2;
const UPOWER_STATE_PENDING_DISCHARGE: u32 = 6;

const MIB: usize = 1024 * 1024;
const GIB: u64 = 1024 * 1024 * 1024;

/// What the gate needs to know about one toplevel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WindowState {
    pub(crate) visible: bool,
    pub(crate) mapped: bool,
    pub(crate) suspended: bool,
    /// `is-active`, or the focus was lost less than [`FOCUS_GRACE`] ago.
    pub(crate) focused: bool,
}

/// The login session as logind reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SessionState {
    /// Whether logind answered; nothing else is meaningful otherwise.
    pub(crate) known: bool,
    pub(crate) active: bool,
    pub(crate) idle: bool,
    pub(crate) locked: bool,
}

impl SessionState {
    /// Whether somebody can be looking at this session's screen.
    pub(crate) fn is_looked_at(self) -> bool {
        !self.known || (self.active && !self.idle && !self.locked)
    }
}

/// Whether a window is on screen and looked at.
pub(crate) fn window_is_active(window: WindowState, session: SessionState) -> bool {
    window.visible
        && window.mapped
        && !window.suspended
        && window.focused
        && session.is_looked_at()
}

/// Whether the account shown in a window is "online" for Telegram: the
/// window has the focus right now (no grace: the other side sees this) and
/// is neither suspended nor on a locked or idle session.
pub(crate) fn online_for(is_active: bool, suspended: bool, session: SessionState) -> bool {
    is_active && !suspended && session.is_looked_at()
}

/// The `power-saving` setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PowerSavingMode {
    /// On when the system asks for it; see [`power_saving_for`].
    #[default]
    Auto,
    On,
    Off,
}

impl PowerSavingMode {
    pub(crate) fn from_setting(value: &str) -> Self {
        match value {
            "on" => Self::On,
            "off" => Self::Off,
            _ => Self::Auto,
        }
    }

    pub(crate) fn as_setting(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

/// What decides about power saving.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PowerInputs {
    pub(crate) mode: PowerSavingMode,
    /// The system's `gtk-enable-animations` ("reduce motion" turns it off).
    pub(crate) animations_enabled: bool,
    /// The system's power profile is "power saver".
    pub(crate) power_saver_profile: bool,
    pub(crate) on_battery: bool,
    /// Battery charge in percent, when UPower is reachable.
    pub(crate) battery_percent: Option<f64>,
    /// Charge at or below which power saving starts on battery; 0 disables it.
    pub(crate) battery_threshold: i32,
}

/// Whether power saving applies. In automatic mode it follows the system:
/// animations switched off, the power saver profile, or a battery at or
/// below the threshold while discharging.
pub(crate) fn power_saving_for(inputs: PowerInputs) -> bool {
    match inputs.mode {
        PowerSavingMode::On => true,
        PowerSavingMode::Off => false,
        PowerSavingMode::Auto => {
            let battery_low = inputs.on_battery
                && inputs.battery_threshold > 0
                && inputs
                    .battery_percent
                    .is_some_and(|percent| percent <= f64::from(inputs.battery_threshold));
            !inputs.animations_enabled || inputs.power_saver_profile || battery_low
        }
    }
}

/// The byte budget of the shared Lottie frame cache for a machine with
/// `total_ram` bytes of memory: 32 MiB up to 4 GiB (the phones), else the
/// 96 MiB the cache was written for. Unknown memory is taken as a desktop.
pub(crate) fn frame_cache_budget_for(total_ram: Option<u64>) -> usize {
    match total_ram {
        Some(ram) if ram <= 4 * GIB => 32 * MIB,
        _ => 96 * MIB,
    }
}

/// How many video decoders (GIFs, video notes, video stickers) may run at
/// once. `setting` is the `max-playing-videos` key: a positive value is used
/// as it is, 0 chooses by the machine: 2 for a phone-class device (up to
/// 4 GiB of memory or up to 4 cores: RK3399 decodes 320p H.264 in software
/// at 5 to 10 % of a big core each), 3 up to 8 GiB, else 6.
pub(crate) fn max_playing_for(setting: i32, cores: usize, total_ram: Option<u64>) -> usize {
    if setting > 0 {
        return setting as usize;
    }
    let ram = total_ram.unwrap_or(u64::MAX);
    if cores <= 4 || ram <= 4 * GIB {
        2
    } else if ram <= 8 * GIB {
        3
    } else {
        6
    }
}

/// The frame rate cap of vector animations: 30 normally (half the work for
/// stickers authored at 60), 15 when saving power.
pub(crate) fn max_fps_for(power_saving: bool) -> f64 {
    if power_saving { 15.0 } else { 30.0 }
}

/// `MemTotal` of `/proc/meminfo`, in bytes.
pub(crate) fn parse_mem_total(meminfo: &str) -> Option<u64> {
    meminfo.lines().find_map(|line| {
        let rest = line.strip_prefix("MemTotal:")?;
        let kib = rest.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()?;
        Some(kib * 1024)
    })
}

/// The machine's memory in bytes; `None` where there is no `/proc/meminfo`.
pub(crate) fn total_ram() -> Option<u64> {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .as_deref()
        .and_then(parse_mem_total)
}

fn core_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// One toplevel the gate follows.
struct Tracked {
    window: glib::WeakRef<gtk::Window>,
    handlers: RefCell<Vec<glib::SignalHandlerId>>,
    /// Monotonic time (µs) at which the window was first seen without focus.
    focus_lost_at: Cell<Option<i64>>,
    active: Cell<bool>,
}

impl Tracked {
    fn disconnect(&self) {
        let handlers = self.handlers.take();
        if let Some(window) = self.window.upgrade() {
            for handler in handlers {
                window.disconnect(handler);
            }
        }
    }
}

type Listener = Rc<dyn Fn()>;

struct State {
    initialized: Cell<bool>,
    always_active: Cell<bool>,
    windows: RefCell<Vec<Rc<Tracked>>>,
    /// Some window is active.
    active: Cell<bool>,
    session: Cell<SessionState>,
    session_proxy: RefCell<Option<gio::DBusProxy>>,
    battery_proxy: RefCell<Option<gio::DBusProxy>>,
    on_battery: Cell<bool>,
    battery_percent: Cell<Option<f64>>,
    settings: RefCell<Option<utils::PaperPlaneSettings>>,
    power_profile: RefCell<Option<gio::PowerProfileMonitor>>,
    power_saving: Cell<bool>,
    loop_stickers: Cell<bool>,
    max_playing_setting: Cell<i32>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next_listener: Cell<u64>,
    /// Re-evaluates when the focus grace of some window ends.
    grace_timer: RefCell<Option<glib::SourceId>>,
}

thread_local! {
    static STATE: State = State {
        initialized: Cell::new(false),
        always_active: Cell::new(false),
        windows: RefCell::default(),
        active: Cell::new(false),
        session: Cell::default(),
        session_proxy: RefCell::default(),
        battery_proxy: RefCell::default(),
        on_battery: Cell::new(false),
        battery_percent: Cell::new(None),
        settings: RefCell::default(),
        power_profile: RefCell::default(),
        power_saving: Cell::new(false),
        loop_stickers: Cell::new(true),
        max_playing_setting: Cell::new(0),
        listeners: RefCell::default(),
        next_listener: Cell::new(0),
        grace_timer: RefCell::default(),
    };
}

/// Removes its handler from the gate when dropped.
#[derive(Debug)]
#[must_use = "the handler is removed when the subscription is dropped"]
pub(crate) struct Subscription(u64);

impl Drop for Subscription {
    fn drop(&mut self) {
        // The thread-local may be gone when a widget is dropped at exit.
        let _ = STATE.try_with(|state| {
            state.listeners.borrow_mut().retain(|(id, _)| *id != self.0);
        });
    }
}

/// Calls `f` after anything the gate reports has changed. Read the getters
/// inside; the handler stays until the returned value is dropped.
pub(crate) fn connect_changed(f: impl Fn() + 'static) -> Subscription {
    STATE.with(|state| {
        let id = state.next_listener.get();
        state.next_listener.set(id + 1);
        state.listeners.borrow_mut().push((id, Rc::new(f)));
        Subscription(id)
    })
}

/// Whether some window of the app is on screen and looked at.
pub(crate) fn is_active() -> bool {
    STATE.with(|state| !state.initialized.get() || state.active.get())
}

/// Whether `window` is on screen and looked at.
pub(crate) fn is_window_active(window: &impl IsA<gtk::Window>) -> bool {
    let window = window.as_ref();
    STATE.with(|state| {
        if !state.initialized.get() || state.always_active.get() {
            return true;
        }
        let tracked = state
            .windows
            .borrow()
            .iter()
            .find(|tracked| tracked.window.upgrade().as_ref() == Some(window))
            .map(|tracked| tracked.active.get());
        // A window the gate has not seen yet: judge it without the grace.
        tracked.unwrap_or_else(|| {
            window_is_active(
                WindowState {
                    visible: window.is_visible(),
                    mapped: window.is_mapped(),
                    suspended: window.is_suspended(),
                    focused: window.is_active(),
                },
                state.session.get(),
            )
        })
    })
}

/// Whether `widget` should animate, decode or run timers: it is mapped and
/// its window is active.
pub(crate) fn should_animate(widget: &impl IsA<gtk::Widget>) -> bool {
    let widget = widget.as_ref();
    if !widget.is_mapped() {
        return false;
    }
    match widget.root().and_downcast::<gtk::Window>() {
        Some(window) => is_window_active(&window),
        None => is_active(),
    }
}

/// Calls `f(widget, animate)` whenever [`should_animate`] changes for
/// `widget`, starting with `true` on the first map in an active window (or
/// now, when it is mapped already). The gate is listened to only while the
/// widget is mapped, so an unmapped or leaked row costs nothing. `f` holds
/// no reference to the widget.
pub(crate) fn bind_animate<W: IsA<gtk::Widget>>(widget: &W, f: impl Fn(&W, bool) + 'static) {
    struct Binding<F> {
        last: Cell<bool>,
        subscription: RefCell<Option<Subscription>>,
        f: F,
    }

    fn update<W: IsA<gtk::Widget>, F: Fn(&W, bool)>(binding: &Binding<F>, widget: &W) {
        let animate = should_animate(widget);
        if binding.last.replace(animate) != animate {
            (binding.f)(widget, animate);
        }
    }

    fn subscribe<W: IsA<gtk::Widget>, F: Fn(&W, bool) + 'static>(
        binding: &Rc<Binding<F>>,
        widget: &W,
    ) {
        let weak = widget.downgrade();
        let subscription = connect_changed({
            let binding = Rc::downgrade(binding);
            move || {
                if let (Some(binding), Some(widget)) = (binding.upgrade(), weak.upgrade()) {
                    update(&binding, &widget);
                }
            }
        });
        binding.subscription.replace(Some(subscription));
    }

    let binding = Rc::new(Binding {
        last: Cell::new(false),
        subscription: RefCell::new(None),
        f,
    });

    widget.connect_map({
        let binding = binding.clone();
        move |widget| {
            subscribe(&binding, widget);
            update(&binding, widget);
        }
    });
    widget.connect_unmap({
        let binding = binding.clone();
        move |widget| {
            binding.subscription.take();
            update(&binding, widget);
        }
    });
    if widget.is_mapped() {
        subscribe(&binding, widget);
        update(&binding, widget);
    }
}

/// Whether animations should be reduced to save power: lower frame rates,
/// nothing plays by itself, no decorative effects.
pub(crate) fn power_saving() -> bool {
    STATE.with(|state| state.power_saving.get())
}

/// Whether GIFs, video notes and video stickers may start by themselves.
pub(crate) fn autoplay_media() -> bool {
    !power_saving()
}

/// Whether animated stickers and emoji keep looping: the
/// `loop-animated-stickers` setting, and not while saving power.
pub(crate) fn loop_stickers() -> bool {
    STATE.with(|state| state.loop_stickers.get() && !state.power_saving.get())
}

/// How many video decoders may run at once; see [`max_playing_for`].
pub(crate) fn max_playing_videos() -> usize {
    let setting = STATE.with(|state| state.max_playing_setting.get());
    max_playing_for(setting, core_count(), total_ram())
}

/// The login session's state, for [`online_for`].
pub(crate) fn session_state() -> SessionState {
    STATE.with(|state| state.session.get())
}

/// Whether the account shown in `window` should be "online" for Telegram.
pub(crate) fn window_online(window: &impl IsA<gtk::Window>) -> bool {
    let window = window.as_ref();
    online_for(window.is_active(), window.is_suspended(), session_state())
}

/// Starts the gate. Call once at application start-up, after GTK is
/// initialized. Also applies the Lottie frame cache budget and frame rate cap.
pub(crate) fn init() {
    let already = STATE.with(|state| state.initialized.replace(true));
    if already {
        return;
    }

    STATE.with(|state| {
        state
            .always_active
            .set(std::env::var_os("PAPER_PLANE_ALWAYS_ACTIVE").is_some_and(|v| v != "0"));

        let settings = utils::PaperPlaneSettings::default();
        settings.connect_changed(None, |_, key| {
            if matches!(
                key,
                "power-saving"
                    | "power-saving-battery-threshold"
                    | "loop-animated-stickers"
                    | "max-playing-videos"
            ) {
                reevaluate(true);
            }
        });
        state.settings.replace(Some(settings));

        let power_profile = gio::PowerProfileMonitor::get_default();
        power_profile.connect_power_saver_enabled_notify(|_| reevaluate(false));
        state.power_profile.replace(Some(power_profile));
    });

    if let Some(settings) = gtk::Settings::default() {
        settings.connect_gtk_enable_animations_notify(|_| reevaluate(false));
    }

    let toplevels = gtk::Window::toplevels();
    toplevels.connect_items_changed(|_, _, _, _| {
        sync_windows();
        reevaluate(false);
    });
    // The list model lives as long as GTK does; keep the handler with it.
    std::mem::forget(toplevels);

    rlt::set_frame_cache_budget(frame_cache_budget_for(total_ram()));

    sync_windows();
    reevaluate(true);

    utils::spawn(watch_session());
    utils::spawn(watch_battery());
}

/// Brings the list of followed windows in line with GTK's toplevels.
fn sync_windows() {
    let toplevels: Vec<gtk::Window> = gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .collect();

    STATE.with(|state| {
        let mut windows = state.windows.borrow_mut();
        windows.retain(|tracked| {
            let keep = tracked
                .window
                .upgrade()
                .is_some_and(|window| toplevels.contains(&window));
            if !keep {
                tracked.disconnect();
            }
            keep
        });

        for window in toplevels {
            if windows
                .iter()
                .any(|tracked| tracked.window.upgrade().as_ref() == Some(&window))
            {
                continue;
            }
            let handlers = vec![
                window.connect_suspended_notify(|_| reevaluate(false)),
                window.connect_is_active_notify(|_| reevaluate(false)),
                window.connect_visible_notify(|_| reevaluate(false)),
                window.connect_map(|_| reevaluate(false)),
                window.connect_unmap(|_| reevaluate(false)),
            ];
            windows.push(Rc::new(Tracked {
                window: window.downgrade(),
                handlers: RefCell::new(handlers),
                focus_lost_at: Cell::new(None),
                active: Cell::new(false),
            }));
        }
    });
}

/// Recomputes everything and tells the listeners when something changed (or
/// when `force` is set: a setting the getters read has changed).
fn reevaluate(force: bool) {
    let changed = STATE.with(|state| {
        let mut changed = force;
        let now = glib::monotonic_time();
        let grace = FOCUS_GRACE.as_micros() as i64;
        let session = state.session.get();
        let always_active = state.always_active.get();
        let mut any_active = false;
        let mut next_deadline: Option<i64> = None;

        for tracked in state.windows.borrow().iter() {
            let Some(window) = tracked.window.upgrade() else {
                continue;
            };
            let focused = if window.is_active() {
                tracked.focus_lost_at.set(None);
                true
            } else {
                let lost_at = tracked.focus_lost_at.get().unwrap_or(now);
                tracked.focus_lost_at.set(Some(lost_at));
                let deadline = lost_at + grace;
                if now < deadline {
                    next_deadline = Some(next_deadline.map_or(deadline, |d| d.min(deadline)));
                    true
                } else {
                    false
                }
            };
            let window_state = WindowState {
                visible: window.is_visible(),
                mapped: window.is_mapped(),
                suspended: window.is_suspended(),
                focused,
            };
            let active =
                (always_active && window_state.mapped) || window_is_active(window_state, session);
            changed |= tracked.active.replace(active) != active;
            any_active |= active;
        }
        changed |= state.active.replace(any_active) != any_active;

        // One timer for the nearest end of a focus grace.
        if let Some(source) = state.grace_timer.take() {
            source.remove();
        }
        if let Some(deadline) = next_deadline {
            let delay = Duration::from_micros((deadline - now).max(0) as u64 + 1_000);
            let source = glib::timeout_add_local_once(delay, || {
                STATE.with(|state| state.grace_timer.take());
                reevaluate(false);
            });
            state.grace_timer.replace(Some(source));
        }

        if let Some(settings) = state.settings.borrow().as_ref() {
            state
                .loop_stickers
                .set(settings.boolean("loop-animated-stickers"));
            state
                .max_playing_setting
                .set(settings.int("max-playing-videos"));
            let power_saving = power_saving_for(PowerInputs {
                mode: PowerSavingMode::from_setting(&settings.string("power-saving")),
                animations_enabled: gtk::Settings::default()
                    .is_none_or(|settings| settings.is_gtk_enable_animations()),
                power_saver_profile: state
                    .power_profile
                    .borrow()
                    .as_ref()
                    .is_some_and(|monitor| monitor.is_power_saver_enabled()),
                on_battery: state.on_battery.get(),
                battery_percent: state.battery_percent.get(),
                battery_threshold: settings.int("power-saving-battery-threshold"),
            });
            changed |= state.power_saving.replace(power_saving) != power_saving;
            let max_fps = max_fps_for(power_saving);
            if rlt::default_max_fps() != max_fps {
                rlt::set_default_max_fps(max_fps);
            }
        }

        changed
    });

    if changed {
        // Handlers may connect or disconnect others: call a copy of the list.
        let listeners: Vec<Listener> = STATE.with(|state| {
            state
                .listeners
                .borrow()
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect()
        });
        for listener in listeners {
            listener();
        }
    }
}

fn bool_property(proxy: &gio::DBusProxy, name: &str) -> Option<bool> {
    proxy.cached_property(name).and_then(|value| value.get())
}

/// Follows the login session on logind. Without logind (or without access to
/// the system bus, as in a Flatpak that does not ask for it) the session
/// stays "unknown", which the gate takes as active.
async fn watch_session() {
    const LOGIND: &str = "org.freedesktop.login1";
    const SESSION: &str = "org.freedesktop.login1.Session";
    let flags = gio::DBusProxyFlags::DO_NOT_AUTO_START;

    // `session/auto` is the caller's session, but logind signals changes on
    // the session's real path only: look that one up.
    let auto = match gio::DBusProxy::for_bus_future(
        gio::BusType::System,
        flags,
        None,
        LOGIND,
        "/org/freedesktop/login1/session/auto",
        SESSION,
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(e) => {
            log::debug!("No logind session to follow: {e}");
            return;
        }
    };
    let Some(id) = auto
        .cached_property("Id")
        .and_then(|value| value.get::<String>())
    else {
        log::debug!("logind does not know this session");
        return;
    };
    let path = match auto
        .connection()
        .call_future(
            Some(LOGIND),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            "GetSession",
            Some(&(id,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await
    {
        Ok(reply) => reply.try_child_value(0).and_then(|path| path.str().map(String::from)),
        Err(e) => {
            log::debug!("Failed to look up the logind session: {e}");
            return;
        }
    };
    let Some(path) = path else {
        return;
    };
    let proxy = match gio::DBusProxy::for_bus_future(
        gio::BusType::System,
        flags,
        None,
        LOGIND,
        &path,
        SESSION,
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(e) => {
            log::debug!("Failed to follow the logind session: {e}");
            return;
        }
    };

    fn read(proxy: &gio::DBusProxy) {
        let session = match bool_property(proxy, "Active") {
            Some(active) => SessionState {
                known: true,
                active,
                idle: bool_property(proxy, "IdleHint").unwrap_or(false),
                locked: bool_property(proxy, "LockedHint").unwrap_or(false),
            },
            None => SessionState::default(),
        };
        let changed = STATE.with(|state| state.session.replace(session) != session);
        if changed {
            log::debug!("Login session: {session:?}");
            reevaluate(false);
        }
    }

    // Signals of a proxy arrive in the main context it was created in.
    proxy.connect_g_properties_changed(|proxy, _, _| read(proxy));
    read(&proxy);
    STATE.with(|state| state.session_proxy.replace(Some(proxy)));
}

/// Follows the battery on UPower (the composite "display device"). Optional:
/// without UPower only the system's power profile and the animation setting
/// switch power saving on.
async fn watch_battery() {
    let proxy = match gio::DBusProxy::for_bus_future(
        gio::BusType::System,
        gio::DBusProxyFlags::DO_NOT_AUTO_START,
        None,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(e) => {
            log::debug!("No UPower to follow: {e}");
            return;
        }
    };

    fn read(proxy: &gio::DBusProxy) {
        let present = bool_property(proxy, "IsPresent").unwrap_or(false);
        let battery_state = proxy
            .cached_property("State")
            .and_then(|value| value.get::<u32>());
        let on_battery = present
            && matches!(
                battery_state,
                Some(UPOWER_STATE_DISCHARGING | UPOWER_STATE_PENDING_DISCHARGE)
            );
        let percent = proxy
            .cached_property("Percentage")
            .and_then(|value| value.get::<f64>())
            .filter(|_| present);
        STATE.with(|state| {
            state.on_battery.set(on_battery);
            state.battery_percent.set(percent);
        });
        reevaluate(false);
    }

    proxy.connect_g_properties_changed(|proxy, _, _| read(proxy));
    read(&proxy);
    STATE.with(|state| state.battery_proxy.replace(Some(proxy)));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: WindowState = WindowState {
        visible: true,
        mapped: true,
        suspended: false,
        focused: true,
    };

    const SESSION_OK: SessionState = SessionState {
        known: true,
        active: true,
        idle: false,
        locked: false,
    };

    #[test]
    fn a_shown_focused_window_is_active() {
        assert!(window_is_active(SHOWN, SessionState::default()));
        assert!(window_is_active(SHOWN, SESSION_OK));
    }

    #[test]
    fn every_window_condition_is_needed() {
        let session = SessionState::default();
        for window in [
            WindowState {
                visible: false,
                ..SHOWN
            },
            WindowState {
                mapped: false,
                ..SHOWN
            },
            WindowState {
                suspended: true,
                ..SHOWN
            },
            WindowState {
                focused: false,
                ..SHOWN
            },
        ] {
            assert!(!window_is_active(window, session), "{window:?}");
        }
    }

    #[test]
    fn a_known_session_must_be_looked_at() {
        for session in [
            SessionState {
                active: false,
                ..SESSION_OK
            },
            SessionState {
                idle: true,
                ..SESSION_OK
            },
            SessionState {
                locked: true,
                ..SESSION_OK
            },
        ] {
            assert!(!window_is_active(SHOWN, session), "{session:?}");
        }
        // Without logind the hints mean nothing.
        let unknown = SessionState {
            known: false,
            active: false,
            idle: true,
            locked: true,
        };
        assert!(window_is_active(SHOWN, unknown));
    }

    #[test]
    fn online_needs_focus_and_no_suspension() {
        let session = SessionState::default();
        assert!(online_for(true, false, session));
        assert!(!online_for(false, false, session));
        assert!(!online_for(true, true, session));
        assert!(!online_for(
            true,
            false,
            SessionState {
                locked: true,
                ..SESSION_OK
            }
        ));
    }

    fn inputs() -> PowerInputs {
        PowerInputs {
            mode: PowerSavingMode::Auto,
            animations_enabled: true,
            power_saver_profile: false,
            on_battery: false,
            battery_percent: None,
            battery_threshold: 20,
        }
    }

    #[test]
    fn automatic_power_saving_follows_the_system() {
        assert!(!power_saving_for(inputs()));
        assert!(power_saving_for(PowerInputs {
            animations_enabled: false,
            ..inputs()
        }));
        assert!(power_saving_for(PowerInputs {
            power_saver_profile: true,
            ..inputs()
        }));
    }

    #[test]
    fn automatic_power_saving_on_a_low_battery() {
        let low = PowerInputs {
            on_battery: true,
            battery_percent: Some(20.0),
            ..inputs()
        };
        assert!(power_saving_for(low));
        assert!(!power_saving_for(PowerInputs {
            battery_percent: Some(20.5),
            ..low
        }));
        // Charging, an unknown charge and a threshold of 0 never trigger it.
        assert!(!power_saving_for(PowerInputs {
            on_battery: false,
            ..low
        }));
        assert!(!power_saving_for(PowerInputs {
            battery_percent: None,
            ..low
        }));
        assert!(!power_saving_for(PowerInputs {
            battery_threshold: 0,
            battery_percent: Some(0.0),
            ..low
        }));
    }

    #[test]
    fn the_setting_overrides_the_system() {
        let saving = PowerInputs {
            animations_enabled: false,
            power_saver_profile: true,
            ..inputs()
        };
        assert!(!power_saving_for(PowerInputs {
            mode: PowerSavingMode::Off,
            ..saving
        }));
        assert!(power_saving_for(PowerInputs {
            mode: PowerSavingMode::On,
            ..inputs()
        }));
    }

    #[test]
    fn power_saving_mode_round_trips() {
        for mode in [
            PowerSavingMode::Auto,
            PowerSavingMode::On,
            PowerSavingMode::Off,
        ] {
            assert_eq!(PowerSavingMode::from_setting(mode.as_setting()), mode);
        }
        assert_eq!(PowerSavingMode::from_setting("?"), PowerSavingMode::Auto);
    }

    #[test]
    fn frame_cache_budget_follows_the_memory() {
        // A PinePhone Pro reports a little less than its 4 GiB.
        assert_eq!(frame_cache_budget_for(Some(3_900_000_000)), 32 * MIB);
        assert_eq!(frame_cache_budget_for(Some(4 * GIB)), 32 * MIB);
        assert_eq!(frame_cache_budget_for(Some(6 * GIB)), 96 * MIB);
        assert_eq!(frame_cache_budget_for(None), 96 * MIB);
    }

    #[test]
    fn pipeline_cap_follows_the_machine() {
        // PinePhone Pro: 6 cores, 4 GiB.
        assert_eq!(max_playing_for(0, 6, Some(3_900_000_000)), 2);
        // OnePlus 6T: 8 cores, 6 or 8 GiB (reported a little lower).
        assert_eq!(max_playing_for(0, 8, Some(5_700_000_000)), 3);
        assert_eq!(max_playing_for(0, 8, Some(7_600_000_000)), 3);
        // A small board with a lot of memory is still slow.
        assert_eq!(max_playing_for(0, 4, Some(16 * GIB)), 2);
        assert_eq!(max_playing_for(0, 16, Some(32 * GIB)), 6);
        assert_eq!(max_playing_for(0, 8, None), 6);
    }

    #[test]
    fn pipeline_cap_setting_wins() {
        assert_eq!(max_playing_for(1, 16, Some(32 * GIB)), 1);
        assert_eq!(max_playing_for(8, 4, Some(2 * GIB)), 8);
        assert_eq!(max_playing_for(-3, 4, Some(2 * GIB)), 2);
    }

    #[test]
    fn frame_rate_cap() {
        assert_eq!(max_fps_for(false), 30.0);
        assert_eq!(max_fps_for(true), 15.0);
    }

    #[test]
    fn mem_total_is_parsed() {
        let meminfo = "MemTotal:        3884968 kB\nMemFree:          123456 kB\n";
        assert_eq!(parse_mem_total(meminfo), Some(3_884_968 * 1024));
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
        assert_eq!(parse_mem_total("MemTotal: lots kB\n"), None);
    }
}

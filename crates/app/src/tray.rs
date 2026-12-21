//! Keeping keefast running in the Tray (ADR 0013): what closing the window does, whether the
//! desktop has a Tray to keep it in, and the Tray icon with its menu while Close to tray is on.
//!
//! The Companion extension only gets Entries from a running keefast (ADR 0001), so with Close to
//! tray on, closing the window hides it instead of quitting. Where the desktop has no Tray
//! (GNOME without an AppIndicator extension), closing minimizes instead, so keefast can always be
//! found again.
//!
//! The Tray shows how keefast stands without opening the window: whether a Vault is unlocked (its
//! icon in colour, or greyed while every Vault is locked), and how many requests wait for the
//! user, in its tooltip and in a line atop its menu, as Linux shows no tooltip. Neither names a
//! Vault, an Entry or a site: lock state and counts only. Its menu offers Lock all Vaults only
//! while one is unlocked, and Clear clipboard only while keefast still has a copy to clear.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use keefast_workspace::Workspace;
use tauri::image::Image;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window, WindowEvent, Wry};

use crate::app::{self, MAIN_WINDOW};
use crate::core::AppCore;
use crate::window_state::{self, TrayClick, WindowTracker};

/// The id of keefast's one Tray icon.
const TRAY_ID: &str = "keefast";

const STATUS: &str = "status";
const SHOW: &str = "show";
const LOCK_ALL: &str = "lockAll";
const CLEAR_CLIPBOARD: &str = "clearClipboard";
const QUIT: &str = "quit";

/// How keefast stands, as the Tray shows it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrayStatus {
    /// Vaults unlocked, those waiting to lock among them.
    pub unlocked: usize,
    pub locked: usize,
    /// Requests waiting for the user's answer: a browser's, an Agent's, or unsaved changes.
    pub requests: usize,
    /// Whether keefast still has a copy on the clipboard to clear.
    pub clipboard: bool,
}

/// Which of the Tray's two icons shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconKind {
    /// keefast's icon: a Vault is unlocked.
    Unlocked,
    /// keefast's icon greyed: no Vault is unlocked.
    Locked,
}

impl TrayStatus {
    /// The status line: what is unlocked, and what waits for the user.
    pub fn summary(&self) -> String {
        let vaults = |count: usize| match count {
            1 => "1 Vault".to_owned(),
            count => format!("{count} Vaults"),
        };
        let mut summary = match (self.unlocked, self.locked) {
            (0, 0) => "No Vault open".to_owned(),
            (0, locked) => format!("{} locked", vaults(locked)),
            (unlocked, 0) => format!("{} unlocked", vaults(unlocked)),
            (unlocked, locked) => format!("{} unlocked, {locked} locked", vaults(unlocked)),
        };
        match self.requests {
            0 => {}
            1 => summary.push_str(" · 1 request waiting"),
            requests => summary.push_str(&format!(" · {requests} requests waiting")),
        }
        summary
    }

    /// The tooltip, where the platform shows one (not Linux).
    pub fn tooltip(&self) -> String {
        format!("keefast: {}", self.summary())
    }

    pub fn can_lock_all(&self) -> bool {
        self.unlocked > 0
    }

    pub fn icon(&self) -> TrayIconKind {
        if self.unlocked > 0 {
            TrayIconKind::Unlocked
        } else {
            TrayIconKind::Locked
        }
    }

    /// How keefast stands now. Reads the Workspace, then the Agent hosts, never both at once.
    pub fn of(core: &AppCore) -> Self {
        let mut status = core.read(|workspace| Self {
            unlocked: workspace.vaults().count(),
            locked: workspace.locked_vaults().count(),
            requests: usize::from(workspace.pending_pairing().is_some())
                + usize::from(workspace.pending_access().is_some())
                + usize::from(workspace.pending_login().is_some())
                + usize::from(workspace.pending_lock().is_some())
                + usize::from(!workspace.pending_quit().is_empty()),
            clipboard: workspace.clipboard_clears_in().is_some(),
        });
        let hosts = core.agent_hosts();
        status.requests +=
            hosts.waiting() + hosts.consents_waiting() + hosts.pairing_requests_waiting();
        status
    }
}

/// keefast's icon greyed, for the Tray while no Vault is unlocked: each pixel's luminance, at
/// two thirds of its opacity.
pub fn greyed(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let [r, g, b, a] = pixel.map(u32::from);
            let grey = ((r * 299 + g * 587 + b * 114) / 1000) as u8;
            [grey, grey, grey, (a * 2 / 3) as u8]
        })
        .collect()
}

/// The Tray's menu, kept to change as keefast's status does.
struct TrayMenu {
    menu: Menu<Wry>,
    status_line: MenuItem<Wry>,
    lock_all: MenuItem<Wry>,
    clear_clipboard: MenuItem<Wry>,
    /// What the Tray shows now; `None` until first shown.
    shown: Option<TrayStatus>,
}

/// The Tray's menu while the Tray exists.
static MENU: Mutex<Option<TrayMenu>> = Mutex::new(None);

fn menu_state() -> std::sync::MutexGuard<'static, Option<TrayMenu>> {
    MENU.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What closing keefast's window does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// keefast quits, clearing what it copied.
    Quit,
    /// The window hides; keefast keeps running in the Tray.
    Hide,
    /// The window minimizes: the user asked to keep keefast running, but there is no Tray to
    /// find a hidden window in again.
    Minimize,
}

/// What closing the window does, with Close to tray on or off, and with or without a Tray on
/// the desktop.
pub fn close_action(close_to_tray: bool, tray_available: bool) -> CloseAction {
    match (close_to_tray, tray_available) {
        (false, _) => CloseAction::Quit,
        (true, true) => CloseAction::Hide,
        (true, false) => CloseAction::Minimize,
    }
}

/// Closing the window, as far as keefast is concerned: with Close to tray off it asks to quit,
/// which asks first about anything unsaved, the Entry editor's draft too; otherwise keefast
/// keeps running, the draft with it. What happens to the window is the caller's.
pub(crate) fn close_window(core: &Arc<AppCore>, tray_available: bool) -> CloseAction {
    let action = close_action(core.read(Workspace::close_to_tray), tray_available);
    if action == CloseAction::Quit {
        core.request_quit();
    }
    action
}

/// Whether the desktop had a Tray when last checked: [`TRAY_UNKNOWN`] until then.
static TRAY_AVAILABLE: AtomicU8 = AtomicU8::new(TRAY_UNKNOWN);
const TRAY_UNKNOWN: u8 = 0;
const TRAY_YES: u8 = 1;
const TRAY_NO: u8 = 2;

/// Whether the desktop has a Tray, as last checked: at startup, or when Close to tray was last
/// turned on. Checks now the first time.
pub fn tray_available() -> bool {
    match TRAY_AVAILABLE.load(Ordering::SeqCst) {
        TRAY_UNKNOWN => check_tray(),
        state => state == TRAY_YES,
    }
}

/// Checks again whether the desktop has a Tray, and remembers the answer.
pub fn check_tray() -> bool {
    let available = platform::has_tray();
    let state = if available { TRAY_YES } else { TRAY_NO };
    TRAY_AVAILABLE.store(state, Ordering::SeqCst);
    available
}

/// Shows the Tray icon while Close to tray is on and the desktop has a Tray, and removes it
/// otherwise. Run at startup and whenever the setting changes: no restart is needed.
pub fn sync(app: &AppHandle, close_to_tray: bool) {
    let wanted = close_to_tray && tray_available();
    let present = app.tray_by_id(TRAY_ID).is_some();
    if wanted && !present {
        if let Err(error) = build(app) {
            eprintln!("keefast: can't show the tray icon: {error}");
        }
    } else if !wanted && present {
        let _ = app.remove_tray_by_id(TRAY_ID);
        *menu_state() = None;
    }
    if wanted {
        // On the main thread, as the Tray's menu changes there: called from elsewhere, waiting
        // on the menu could wait on a refresh already waiting there.
        refresh_later(app);
    }
}

/// Shows keefast's status in the Tray, if there is one, later on the main thread: called
/// whenever the Workspace or the Agent hosts' prompts change, from any thread, with whatever
/// held.
pub fn refresh_later(app: &AppHandle) {
    if menu_state().is_none() {
        return;
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || refresh(&handle));
}

/// Shows keefast's status in the Tray now: its icon, tooltip and menu, where they changed.
fn refresh(app: &AppHandle) {
    let (Some(core), Some(tray)) = (app.try_state::<Arc<AppCore>>(), app.tray_by_id(TRAY_ID))
    else {
        return;
    };
    let status = TrayStatus::of(&core);
    let mut state = menu_state();
    let Some(menu) = state.as_mut() else {
        return;
    };
    let before = menu.shown.replace(status);
    if before == Some(status) {
        return;
    }
    let _ = tray.set_tooltip(Some(status.tooltip()));
    let _ = menu.status_line.set_text(status.summary());
    let _ = menu.lock_all.set_enabled(status.can_lock_all());
    if before.map(|before| before.icon()) != Some(status.icon()) {
        let _ = tray.set_icon(tray_icon(app, status.icon()));
    }
    let had_clipboard = before.is_some_and(|before| before.clipboard);
    if status.clipboard && !had_clipboard {
        // Under Lock all Vaults: the status line, a separator, Show and Lock all come first.
        let _ = menu.menu.insert(&menu.clear_clipboard, 4);
    } else if !status.clipboard && had_clipboard {
        let _ = menu.menu.remove(&menu.clear_clipboard);
    }
}

/// The Tray's icon of that kind, made once.
fn tray_icon(app: &AppHandle, kind: TrayIconKind) -> Option<Image<'static>> {
    static GREYED: OnceLock<Option<Image<'static>>> = OnceLock::new();
    let icon = app.default_window_icon()?;
    match kind {
        TrayIconKind::Unlocked => Some(icon.clone().to_owned()),
        TrayIconKind::Locked => GREYED
            .get_or_init(|| {
                Some(Image::new_owned(
                    greyed(icon.rgba()),
                    icon.width(),
                    icon.height(),
                ))
            })
            .clone(),
    }
}

/// The Tray icon, with its menu: how keefast stands, Show keefast, Lock all Vaults, Clear
/// clipboard while there is a copy to clear, and Quit.
fn build(app: &AppHandle) -> tauri::Result<TrayIcon> {
    let status_line = MenuItem::with_id(app, STATUS, "keefast", false, None::<&str>)?;
    let lock_all = MenuItem::with_id(app, LOCK_ALL, "Lock all Vaults", false, None::<&str>)?;
    let clear_clipboard =
        MenuItem::with_id(app, CLEAR_CLIPBOARD, "Clear clipboard", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status_line,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, SHOW, "Show keefast", true, None::<&str>)?,
            &lock_all,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, "Quit", true, None::<&str>)?,
        ],
    )?;
    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("keefast")
        .menu(&menu)
        // A left click shows or hides the window, where the platform tells keefast of clicks
        // (not on Linux, whose AppIndicator opens the menu on any click).
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = tray_icon(app, TrayIconKind::Locked) {
        tray = tray.icon(icon);
    }
    let tray = tray.build(app)?;
    *menu_state() = Some(TrayMenu {
        menu,
        status_line,
        lock_all,
        clear_clipboard,
        shown: None,
    });
    Ok(tray)
}

/// A left click on the Tray icon: hides the window the user is in, and shows it otherwise.
fn toggle_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let lost_focus = app
        .try_state::<WindowTracker>()
        .and_then(|tracker| tracker.lost_focus_at())
        .map(|at| at.elapsed());
    let click = window_state::tray_click(
        window.is_visible().unwrap_or(false),
        window.is_minimized().unwrap_or(false),
        window.is_focused().unwrap_or(false),
        lost_focus,
    );
    match click {
        TrayClick::Hide => hide_to_tray(app),
        TrayClick::Show => app::show_main_window(app),
    }
}

/// Hides the window to the Tray, keeping where it was. Hiding is not locking (ADR 0013).
pub(crate) fn hide_to_tray(app: &AppHandle) {
    window_state::save(app);
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.hide();
    }
}

/// Locks every Vault, from the Tray or a Global shortcut. Says whether the window must show: a
/// Vault with unsaved changes asks there whether to save them first.
pub(crate) fn lock_all(core: &Arc<AppCore>) -> bool {
    core.lock_with(|workspace, clipboard| workspace.lock_all(clipboard));
    core.read(Workspace::pending_lock).is_some()
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        SHOW => app::show_main_window(app),
        CLEAR_CLIPBOARD => {
            if let Some(core) = app.try_state::<Arc<AppCore>>() {
                core.clear_clipboard_now();
            }
        }
        LOCK_ALL => {
            if let Some(core) = app.try_state::<Arc<AppCore>>()
                && lock_all(&core)
            {
                app::show_main_window(app);
            }
        }
        QUIT => match app.try_state::<Arc<AppCore>>() {
            Some(core) => core.request_quit(),
            // Nothing is open before the core is: there is nothing to ask about.
            None => app.exit(0),
        },
        _ => {}
    }
}

/// Closing the window: quits, hides it or minimizes it, as [`close_action`] says. Quitting
/// keeps the window until keefast exits, for the question about unsaved changes.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::CloseRequested { api, .. } = event else {
        return;
    };
    if window.label() != MAIN_WINDOW {
        return;
    }
    let Some(core) = window.try_state::<Arc<AppCore>>() else {
        return;
    };
    match close_window(&core, tray_available()) {
        CloseAction::Quit => api.prevent_close(),
        CloseAction::Hide => {
            api.prevent_close();
            hide_to_tray(window.app_handle());
        }
        CloseAction::Minimize => {
            api.prevent_close();
            let _ = window.minimize();
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use zbus::blocking::Connection;
    use zbus::blocking::fdo::DBusProxy;
    use zbus::names::BusName;

    /// The desktop's Tray, as KDE, the AppIndicator extensions for GNOME, and most others serve
    /// it.
    const STATUS_NOTIFIER_WATCHER: &str = "org.kde.StatusNotifierWatcher";

    /// Whether a Tray is serving on the session bus, and the library Tauri draws Tray icons with
    /// (libayatana-appindicator, loaded when the first icon is made) is installed: without it,
    /// making the icon would abort keefast.
    pub fn has_tray() -> bool {
        watcher_running() && appindicator_installed()
    }

    fn watcher_running() -> bool {
        let running = || -> zbus::Result<bool> {
            let connection = Connection::session()?;
            let name = BusName::try_from(STATUS_NOTIFIER_WATCHER)?;
            Ok(DBusProxy::new(&connection)?.name_has_owner(name)?)
        };
        running().unwrap_or(false)
    }

    fn appindicator_installed() -> bool {
        ["libayatana-appindicator3.so.1", "libappindicator3.so.1"]
            .iter()
            // SAFETY: the library is the one Tauri loads for the Tray icon anyway; loading it
            // runs nothing but its initialisers.
            .any(|name| unsafe { libloading::Library::new(name) }.is_ok())
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    /// Windows always has a notification area.
    pub fn has_tray() -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_quits_unless_close_to_tray_is_on() {
        assert_eq!(close_action(false, true), CloseAction::Quit);
        assert_eq!(close_action(false, false), CloseAction::Quit);
    }

    #[test]
    fn closing_to_the_tray_hides_the_window() {
        assert_eq!(close_action(true, true), CloseAction::Hide);
    }

    #[test]
    fn without_a_tray_closing_minimizes_instead() {
        assert_eq!(close_action(true, false), CloseAction::Minimize);
    }

    fn status(unlocked: usize, locked: usize, requests: usize) -> TrayStatus {
        TrayStatus {
            unlocked,
            locked,
            requests,
            clipboard: false,
        }
    }

    #[test]
    fn the_tray_says_what_is_unlocked_and_what_waits_for_the_user() {
        assert_eq!(status(0, 0, 0).tooltip(), "keefast: No Vault open");
        assert_eq!(status(1, 0, 0).tooltip(), "keefast: 1 Vault unlocked");
        assert_eq!(status(0, 2, 0).tooltip(), "keefast: 2 Vaults locked");
        assert_eq!(
            status(2, 1, 1).tooltip(),
            "keefast: 2 Vaults unlocked, 1 locked · 1 request waiting"
        );
        assert_eq!(
            status(0, 1, 3).summary(),
            "1 Vault locked · 3 requests waiting"
        );
    }

    #[test]
    fn the_tray_icon_is_greyed_while_no_vault_is_unlocked() {
        assert_eq!(status(0, 0, 0).icon(), TrayIconKind::Locked);
        assert_eq!(status(0, 2, 1).icon(), TrayIconKind::Locked);
        assert_eq!(status(1, 2, 0).icon(), TrayIconKind::Unlocked);
    }

    #[test]
    fn lock_all_vaults_is_offered_only_while_a_vault_is_unlocked() {
        assert!(!status(0, 0, 0).can_lock_all());
        assert!(!status(0, 3, 0).can_lock_all());
        assert!(status(1, 0, 0).can_lock_all());
    }

    #[test]
    fn the_greyed_icon_keeps_the_shape_and_drops_the_colour() {
        let red = [255, 0, 0, 255];
        let clear = [0, 0, 0, 0];
        let greyed = greyed(&[red, clear].concat());
        assert_eq!(greyed, [76, 76, 76, 170, 0, 0, 0, 0]);
    }

    #[test]
    fn the_tray_counts_requests_and_sees_the_clipboard_and_the_vaults() {
        let h = crate::core::tests::copying();
        assert_eq!(TrayStatus::of(&h.core), TrayStatus::default());

        h.core
            .update_with_clipboard(|workspace, clipboard| {
                workspace.copy_text(clipboard, "a secret", true)
            })
            .unwrap();
        assert!(TrayStatus::of(&h.core).clipboard);

        h.core.clear_clipboard_now();
        assert!(!TrayStatus::of(&h.core).clipboard);
    }
}

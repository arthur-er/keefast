//! Global shortcuts (#212): keys that work in any app, even with keefast's window hidden in the
//! Tray. "Show / hide keefast" brings the window to the front, or hides it when the user is in
//! it; "Lock all Vaults" locks every Vault. Both are off until the user sets them in General
//! Settings, and neither ever unlocks a Vault: showing the window shows whatever it shows, a
//! locked Vault's card among them (ADR 0013).
//!
//! They are not keefast's own shortcuts (`shortcuts.rs`, `useShortcut` in the UI), which work
//! only in its window: a key can't be both, so each kind refuses the other's keys.
//!
//! How keys are registered depends on the desktop, as the Tray does (`tray.rs`):
//! - Windows, macOS and X11 register them with the OS through `tauri-plugin-global-shortcut`.
//! - Wayland gives no app other apps' keys. Where the compositor serves the desktop portal's
//!   GlobalShortcuts (KDE, GNOME 48, Hyprland…), keefast asks it over D-Bus, and the desktop
//!   decides the keys, keefast's only suggested: the settings show the keys it gave.
//! - Elsewhere (Wayland without the portal), the settings say why there are none, and how to get
//!   the window from anywhere all the same: a key that runs keefast, which brings the running
//!   one to the front.
//!
//! Registering goes through [`Registrar`], so what keefast registers, and what a press does, is
//! tested without the OS.

use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
#[cfg(target_os = "linux")]
use std::thread;
#[cfg(target_os = "linux")]
use std::time::Duration;

use keefast_plugins::Combo;
use keefast_plugins::shortcut::TEXT_KEYS;
use keefast_workspace::{GlobalShortcut, GlobalShortcuts, Workspace};
use tauri::{AppHandle, Manager};

use crate::app::MAIN_WINDOW;
use crate::core::AppCore;
use crate::error::ApiError;
use crate::window_state::{self, TrayClick};
use crate::{shortcuts, tray};

/// The keys a Global shortcut is offered with when the user turns it on. Neither is a common
/// desktop shortcut: Ctrl Alt L locks the screen on some desktops, Ctrl Alt T opens a terminal.
pub fn suggested_keys(shortcut: GlobalShortcut) -> &'static str {
    match shortcut {
        GlobalShortcut::ShowHide => "Ctrl Alt K",
        GlobalShortcut::LockAll => "Ctrl Alt Shift L",
    }
}

/// The Global shortcut's name to the desktop portal.
#[cfg(target_os = "linux")]
pub fn id(shortcut: GlobalShortcut) -> &'static str {
    match shortcut {
        GlobalShortcut::ShowHide => "showHide",
        GlobalShortcut::LockAll => "lockAll",
    }
}

/// What the Global shortcut does, as the desktop shows it.
pub fn title(shortcut: GlobalShortcut) -> &'static str {
    match shortcut {
        GlobalShortcut::ShowHide => "Show / hide keefast",
        GlobalShortcut::LockAll => "Lock all Vaults",
    }
}

#[cfg(target_os = "linux")]
fn by_id(id: &str) -> Option<GlobalShortcut> {
    GlobalShortcut::ALL
        .into_iter()
        .find(|&shortcut| self::id(shortcut) == id)
}

/// The keys a Global shortcut may have, as a combo's key (`Combo::key`), the OS hotkey's
/// (`tauri-plugin-global-shortcut`'s accelerators) and the desktop portal's (an XKB keysym).
/// Letters, digits and function keys come on top.
const NAMED_KEYS: &[(&str, &str, &str)] = &[
    ("space", "Space", "space"),
    ("home", "Home", "Home"),
    ("end", "End", "End"),
    ("insert", "Insert", "Insert"),
    ("delete", "Delete", "Delete"),
    ("pageup", "PageUp", "Page_Up"),
    ("pagedown", "PageDown", "Page_Down"),
    ("arrowup", "ArrowUp", "Up"),
    ("arrowdown", "ArrowDown", "Down"),
    ("arrowleft", "ArrowLeft", "Left"),
    ("arrowright", "ArrowRight", "Right"),
];

/// The combo's key as the OS hotkey's and the portal's, if a Global shortcut may have it.
fn key_names(key: &str) -> Option<(String, String)> {
    let mut chars = key.chars();
    if let (Some(char), None) = (chars.next(), chars.next())
        && (char.is_ascii_lowercase() || char.is_ascii_digit())
    {
        return Some((char.to_ascii_uppercase().to_string(), char.to_string()));
    }
    if let Some(number) = key.strip_prefix('f')
        && let Ok(number) = number.parse::<u8>()
        && (1..=24).contains(&number)
    {
        return Some((format!("F{number}"), format!("F{number}")));
    }
    NAMED_KEYS
        .iter()
        .find(|(name, _, _)| *name == key)
        .map(|(_, os, keysym)| ((*os).to_owned(), (*keysym).to_owned()))
}

/// The combo as `tauri-plugin-global-shortcut` reads it: "Ctrl+Alt+K".
pub fn accelerator(combo: &Combo) -> Option<String> {
    let (key, _) = key_names(&combo.key)?;
    let mut parts = Vec::new();
    for (on, name) in [
        (combo.ctrl, "Ctrl"),
        (combo.alt, "Alt"),
        (combo.shift, "Shift"),
        (combo.meta, "Super"),
    ] {
        if on {
            parts.push(name.to_owned());
        }
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Whether keefast runs on a Mac, where the Super key is Cmd, and Cmd C copies.
const MAC: bool = cfg!(target_os = "macos");

/// The Super key's name: Cmd on a Mac.
fn meta_name(mac: bool) -> &'static str {
    if mac { "Cmd" } else { "Super" }
}

/// What text fields have on a Mac, with Cmd as Ctrl elsewhere (`TEXT_KEYS`): select all, copy,
/// paste, cut, undo, redo.
const MAC_TEXT_KEYS: &[&str] = &["Cmd A", "Cmd C", "Cmd V", "Cmd X", "Cmd Z", "Cmd Shift Z"];

/// The combo as the settings write it: "Ctrl Alt K", "Ctrl Alt F5", "Super PageUp", or on a Mac
/// "Cmd PageUp".
pub fn shown(combo: &Combo) -> String {
    shown_on(combo, MAC)
}

fn shown_on(combo: &Combo, mac: bool) -> String {
    accelerator(combo).map_or_else(
        || combo.to_string(),
        |keys| {
            keys.split('+')
                .map(|part| {
                    if part == "Super" {
                        meta_name(mac)
                    } else {
                        part
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        },
    )
}

/// The combo as the desktop portal's preferred trigger (the XDG shortcuts specification):
/// "CTRL+ALT+k".
#[cfg(target_os = "linux")]
pub fn portal_trigger(combo: &Combo) -> Option<String> {
    let (_, key) = key_names(&combo.key)?;
    let mut parts = Vec::new();
    for (on, name) in [
        (combo.ctrl, "CTRL"),
        (combo.alt, "ALT"),
        (combo.shift, "SHIFT"),
        (combo.meta, "LOGO"),
    ] {
        if on {
            parts.push(name.to_owned());
        }
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Why a Global shortcut can't have the keys the user pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlobalRefusal {
    /// Not keys at all, or a key the OS can't take for a Global shortcut.
    Invalid(String),
    /// Without Ctrl, Alt or Super (`meta`, Cmd on a Mac), the keys would be taken from typing in
    /// every app.
    NeedsModifier { keys: String, meta: &'static str },
    /// Every app's text fields have it: copy, paste, undo…
    TextKey(String),
    /// One of keefast's own shortcuts has it.
    Keefast(String),
    /// A running Plugin's command has it.
    Plugin { shortcut: String, plugin: String },
    /// keefast's other Global shortcut has it.
    OtherGlobal { keys: String, other: GlobalShortcut },
}

impl From<GlobalRefusal> for ApiError {
    fn from(refusal: GlobalRefusal) -> Self {
        Self::invalid(match refusal {
            GlobalRefusal::Invalid(keys) => format!("{keys} can't be a global shortcut."),
            GlobalRefusal::NeedsModifier { keys, meta } => format!(
                "{keys} would stop that key working in every other app: add Ctrl, Alt or {meta}."
            ),
            GlobalRefusal::TextKey(keys) => {
                format!("{keys} is taken by text fields in every app (copy, paste, undo…).")
            }
            GlobalRefusal::Keefast(keys) => {
                format!("{keys} is one of keefast's own shortcuts, in its window.")
            }
            GlobalRefusal::Plugin { shortcut, plugin } => {
                format!("{shortcut} is taken by the {plugin} Plugin.")
            }
            GlobalRefusal::OtherGlobal { keys, other } => {
                format!("{keys} is taken by {}.", title(other))
            }
        })
    }
}

/// Checks that Global shortcut `shortcut` can have `keys` ("Ctrl Alt K"): keys the OS can take
/// for one, with a modifier, which neither text fields, keefast's own shortcuts (`changed`, the
/// keys the user gave them), a running Plugin's command (`plugin_holder`) nor the other Global
/// shortcut have. The keys as they are to be kept.
pub fn check(
    shortcut: GlobalShortcut,
    keys: &str,
    global: &GlobalShortcuts,
    changed: &BTreeMap<String, Vec<String>>,
    plugin_holder: impl Fn(&Combo) -> Option<String>,
) -> Result<String, GlobalRefusal> {
    check_on(MAC, shortcut, keys, global, changed, plugin_holder)
}

/// [`check`] on a Mac (`mac`) or elsewhere.
fn check_on(
    mac: bool,
    shortcut: GlobalShortcut,
    keys: &str,
    global: &GlobalShortcuts,
    changed: &BTreeMap<String, Vec<String>>,
    plugin_holder: impl Fn(&Combo) -> Option<String>,
) -> Result<String, GlobalRefusal> {
    let keys = keys.trim();
    let combo = Combo::parse(keys)
        .filter(|combo| accelerator(combo).is_some())
        .ok_or_else(|| GlobalRefusal::Invalid(keys.to_owned()))?;
    let shown = shown_on(&combo, mac);
    if !(combo.ctrl || combo.alt || combo.meta) {
        return Err(GlobalRefusal::NeedsModifier {
            keys: shown,
            meta: meta_name(mac),
        });
    }
    let same = |text: &str| Combo::parse(text).as_ref() == Some(&combo);
    let mac_text_keys = if mac { MAC_TEXT_KEYS } else { &[] };
    if TEXT_KEYS.iter().chain(mac_text_keys).any(|text| same(text)) {
        return Err(GlobalRefusal::TextKey(shown));
    }
    let own = shortcuts::effective(changed);
    if own.values().flatten().any(|keys| same(keys)) {
        return Err(GlobalRefusal::Keefast(shown));
    }
    if let Some(plugin) = plugin_holder(&combo) {
        return Err(GlobalRefusal::Plugin {
            shortcut: shown,
            plugin,
        });
    }
    if let Some((other, _)) = global
        .on()
        .find(|&(other, keys)| other != shortcut && same(keys))
    {
        return Err(GlobalRefusal::OtherGlobal { keys: shown, other });
    }
    Ok(keys.to_owned())
}

/// The Global shortcut that has `combo`, if one does: keefast's own shortcuts can't have its
/// keys.
pub fn holder(combo: &Combo, global: &GlobalShortcuts) -> Option<GlobalShortcut> {
    global
        .on()
        .find(|(_, keys)| Combo::parse(keys).as_ref() == Some(combo))
        .map(|(shortcut, _)| shortcut)
}

/// How this desktop lets keefast have Global shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    /// keefast registers the keys with the OS: Windows, macOS, X11.
    Native,
    /// The desktop portal registers them, and the desktop decides the keys: Wayland. Whether
    /// the desktop has the portal is asked after startup, which never waits on it.
    Portal,
    /// There is nothing to register them with: Wayland without the portal.
    Unsupported,
}

/// What keefast knows of the desktop it runs on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Desktop {
    /// A Wayland session: X11's grabs then only see keys pressed in X11 windows.
    pub wayland: bool,
    /// Whether the OS lets an app register keys for itself: Windows, macOS, an X11 display.
    pub registers_keys: bool,
}

/// How a desktop lets keefast have Global shortcuts: on every OS, so each one's `detect` says
/// only what it knows of its desktop. On Wayland that is the portal, if the desktop has it.
pub fn support(desktop: Desktop) -> Support {
    if desktop.wayland {
        Support::Portal
    } else if desktop.registers_keys {
        Support::Native
    } else {
        Support::Unsupported
    }
}

/// Why there are no Global shortcuts here, and how to get keefast's window from anywhere anyway.
pub const UNSUPPORTED_NOTE: &str = "Your desktop doesn't let apps have global shortcuts (Wayland \
     without the desktop portal's GlobalShortcuts). To show keefast from anywhere, bind keys to \
     run keefast in your desktop's keyboard settings: the running keefast comes to the front.";

/// While keefast asks the desktop portal whether it has Global shortcuts, just after startup.
#[cfg(target_os = "linux")]
const ASKING_NOTE: &str = "keefast is asking your desktop's portal for global shortcuts…";

/// The desktop portal didn't answer in time: keefast takes its answer if it comes later.
#[cfg(target_os = "linux")]
const SILENT_NOTE: &str = "Your desktop's portal didn't answer whether it has global shortcuts \
     (Wayland). To show keefast from anywhere, bind keys to run keefast in your desktop's \
     keyboard settings: the running keefast comes to the front.";

/// How long the desktop portal has to answer before the settings say it didn't. keefast's
/// startup doesn't wait on it at all.
#[cfg(target_os = "linux")]
const PORTAL_PATIENCE: Duration = Duration::from_secs(2);

/// What the desktop portal answered when asked whether it has Global shortcuts.
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalAnswer {
    Has,
    HasNot,
    /// No answer within `PORTAL_PATIENCE`: a stuck or slow portal. It may answer later.
    Silent,
}

/// Asks whether the desktop portal has Global shortcuts (`probe`, which may block for as long
/// as D-Bus lets it) off the calling thread, which never waits on it: `answered` gets
/// [`PortalAnswer::Silent`] after `patience` without an answer, and the answer whenever it comes.
#[cfg(target_os = "linux")]
pub fn ask_portal(
    probe: impl FnOnce() -> bool + Send + 'static,
    patience: Duration,
    answered: impl Fn(PortalAnswer) + Send + 'static,
) {
    let answer = |has: bool| {
        if has {
            PortalAnswer::Has
        } else {
            PortalAnswer::HasNot
        }
    };
    let (sender, answers) = mpsc::channel();
    let asked = thread::Builder::new()
        .name("portal-probe".into())
        .spawn(move || {
            let _ = sender.send(probe());
        });
    if asked.is_err() {
        return answered(PortalAnswer::HasNot);
    }
    let _ = thread::Builder::new()
        .name("portal-answer".into())
        .spawn(move || match answers.recv_timeout(patience) {
            Ok(has) => answered(answer(has)),
            Err(RecvTimeoutError::Timeout) => {
                answered(PortalAnswer::Silent);
                if let Ok(has) = answers.recv() {
                    answered(answer(has));
                }
            }
            Err(RecvTimeoutError::Disconnected) => answered(PortalAnswer::HasNot),
        });
}

/// Where a Global shortcut stands with the OS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Registration {
    /// Pressing the keys anywhere runs it.
    Active,
    /// The desktop portal is asked; the user may be choosing keys in the desktop's dialog.
    #[cfg(target_os = "linux")]
    Pending,
    /// The desktop gave it these keys, as it describes them ("Ctrl+Alt+K"), through the portal.
    #[cfg(target_os = "linux")]
    ByDesktop(String),
    /// It couldn't be registered: why, for the user.
    Failed(String),
}

/// Registers Global shortcuts with the OS, or with a fake in tests.
pub trait Registrar: Send {
    /// Registers `combo` so pressing it anywhere runs `shortcut`; `Err` says why the OS refused,
    /// for the user.
    fn register(&mut self, shortcut: GlobalShortcut, combo: &Combo)
    -> Result<Registration, String>;

    fn unregister(&mut self, shortcut: GlobalShortcut, combo: &Combo);

    /// Called after a round of changes: the portal binds them all at once. `Err` says why
    /// nothing could be, for the user.
    fn commit(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// A Global shortcut keefast has registered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Registered {
    combo: Combo,
    registration: Registration,
}

/// The Global shortcuts keefast registered, kept in step with the app config: managed by the
/// Tauri app.
pub struct GlobalShortcutKeys {
    state: Mutex<Keys>,
}

struct Keys {
    support: Support,
    /// Why there are no Global shortcuts here, for the settings: `None` where there are.
    note: Option<&'static str>,
    registrar: Option<Box<dyn Registrar>>,
    registered: BTreeMap<GlobalShortcut, Registered>,
}

/// Ends a round of changes: when `registrar` can't commit them, every Global shortcut says why.
fn commit(registrar: &mut dyn Registrar, registered: &mut BTreeMap<GlobalShortcut, Registered>) {
    if let Err(why) = registrar.commit() {
        for registered in registered.values_mut() {
            registered.registration = Registration::Failed(why.clone());
        }
    }
}

/// How one Global shortcut stands, for the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub shortcut: GlobalShortcut,
    /// Its keys, `None` while off.
    pub keys: Option<String>,
    /// `None` while off, or where Global shortcuts can't be had.
    pub registration: Option<Registration>,
}

impl GlobalShortcutKeys {
    /// Global shortcuts registered with `registrar`; `None` where the desktop has nothing to
    /// register them with.
    pub fn new(support: Support, registrar: Option<Box<dyn Registrar>>) -> Self {
        let note = (support == Support::Unsupported).then_some(UNSUPPORTED_NOTE);
        Self::with(support, note, registrar)
    }

    fn with(
        support: Support,
        note: Option<&'static str>,
        registrar: Option<Box<dyn Registrar>>,
    ) -> Self {
        Self {
            state: Mutex::new(Keys {
                support,
                note,
                registrar,
                registered: BTreeMap::new(),
            }),
        }
    }

    /// On Wayland while the desktop portal is asked whether it has Global shortcuts: none yet.
    #[cfg(target_os = "linux")]
    pub fn asking_portal() -> Self {
        Self::with(Support::Unsupported, Some(ASKING_NOTE), None)
    }

    pub fn support(&self) -> Support {
        self.state().support
    }

    /// Why there are no Global shortcuts here, for the settings: `None` where there are.
    pub fn note(&self) -> Option<&'static str> {
        self.state().note
    }

    /// The desktop portal answered whether it has Global shortcuts. Where it has, they register
    /// with `registrar`, the app config's (`global`) at once. A late answer still counts.
    #[cfg(target_os = "linux")]
    pub fn portal_answered(
        &self,
        answer: PortalAnswer,
        registrar: impl FnOnce() -> Box<dyn Registrar>,
        global: &GlobalShortcuts,
    ) {
        {
            let mut state = self.state();
            if state.support == Support::Portal {
                return;
            }
            match answer {
                PortalAnswer::Has => {
                    state.support = Support::Portal;
                    state.note = None;
                    state.registrar = Some(registrar());
                }
                PortalAnswer::HasNot => state.note = Some(UNSUPPORTED_NOTE),
                PortalAnswer::Silent => {
                    state.note = Some(SILENT_NOTE);
                    return;
                }
            }
        }
        self.apply(global);
    }

    fn state(&self) -> MutexGuard<'_, Keys> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the Global shortcuts the app config has on, as at startup. One the OS refuses
    /// says why in the settings.
    pub fn apply(&self, global: &GlobalShortcuts) {
        let mut state = self.state();
        let Keys {
            registrar,
            registered,
            ..
        } = &mut *state;
        let Some(registrar) = registrar else {
            return;
        };
        for shortcut in GlobalShortcut::ALL {
            let wanted = global.get(shortcut).and_then(Combo::parse);
            if registered.get(&shortcut).map(|r| &r.combo) == wanted.as_ref() {
                continue;
            }
            if let Some(old) = registered.remove(&shortcut) {
                registrar.unregister(shortcut, &old.combo);
            }
            if let Some(combo) = wanted {
                let registration = registrar
                    .register(shortcut, &combo)
                    .unwrap_or_else(Registration::Failed);
                registered.insert(
                    shortcut,
                    Registered {
                        combo,
                        registration,
                    },
                );
            }
        }
        commit(registrar.as_mut(), registered);
    }

    /// Gives Global shortcut `shortcut` the keys `keys`, or turns it off with `None`, at once:
    /// the keys it had are unregistered first. When the OS refuses the new keys, the old ones
    /// are registered again and the error says why.
    pub fn change(&self, shortcut: GlobalShortcut, keys: Option<&str>) -> Result<(), ApiError> {
        let mut state = self.state();
        let Keys {
            note,
            registrar,
            registered,
            ..
        } = &mut *state;
        let wanted = keys.and_then(Combo::parse);
        let Some(registrar) = registrar else {
            return match wanted {
                Some(_) => Err(ApiError::invalid(note.unwrap_or(UNSUPPORTED_NOTE))),
                None => Ok(()),
            };
        };
        let old = registered.remove(&shortcut);
        if let Some(old) = &old {
            registrar.unregister(shortcut, &old.combo);
        }
        let Some(combo) = wanted else {
            commit(registrar.as_mut(), registered);
            return Ok(());
        };
        match registrar.register(shortcut, &combo) {
            Ok(registration) => {
                registered.insert(
                    shortcut,
                    Registered {
                        combo,
                        registration,
                    },
                );
                commit(registrar.as_mut(), registered);
                Ok(())
            }
            Err(why) => {
                if let Some(old) = old {
                    let registration = registrar
                        .register(shortcut, &old.combo)
                        .unwrap_or_else(Registration::Failed);
                    registered.insert(
                        shortcut,
                        Registered {
                            registration,
                            ..old
                        },
                    );
                }
                commit(registrar.as_mut(), registered);
                Err(ApiError::invalid(why))
            }
        }
    }

    /// The desktop portal answered for `shortcut`: what it gave it, or why not.
    #[cfg(target_os = "linux")]
    pub fn bound(&self, shortcut: GlobalShortcut, registration: Registration) {
        if let Some(registered) = self.state().registered.get_mut(&shortcut) {
            registered.registration = registration;
        }
    }

    /// How each Global shortcut stands, with its keys as the app config has them.
    pub fn status(&self, global: &GlobalShortcuts) -> Vec<Status> {
        let state = self.state();
        GlobalShortcut::ALL
            .into_iter()
            .map(|shortcut| {
                let keys = global.get(shortcut).map(str::to_owned);
                let registration = keys.as_ref().and_then(|_| {
                    let registered = state.registered.get(&shortcut)?;
                    Some(registered.registration.clone())
                });
                Status {
                    shortcut,
                    keys,
                    registration,
                }
            })
            .collect()
    }
}

/// What the window looks like when a Global shortcut is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowSeen {
    pub visible: bool,
    pub minimized: bool,
    pub focused: bool,
}

/// What pressing a Global shortcut does. There is nothing that unlocks: ADR 0013.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Shows the window and focuses it, as it is: a locked Vault stays locked.
    Show,
    /// Hides the window to the Tray.
    Hide,
    /// Minimizes the window, where there is no Tray icon to find it in again.
    Minimize,
    /// Locks every Vault, as the Tray's Lock all Vaults does.
    LockAll,
}

/// What pressing `shortcut` does, with the window as it is and with or without a Tray icon.
pub fn press(shortcut: GlobalShortcut, window: WindowSeen, tray_icon: bool) -> Press {
    match shortcut {
        GlobalShortcut::LockAll => Press::LockAll,
        // As a click on the Tray icon, though pressing keys takes no focus from the window.
        GlobalShortcut::ShowHide => {
            match window_state::tray_click(window.visible, window.minimized, window.focused, None) {
                TrayClick::Show => Press::Show,
                TrayClick::Hide if tray_icon => Press::Hide,
                TrayClick::Hide => Press::Minimize,
            }
        }
    }
}

/// What a press does to keefast's window, so [`run`] is tested without one.
pub trait ShortcutWindow {
    fn seen(&self) -> WindowSeen;
    /// Shows the window and brings it to the front: on Wayland with `activation`, the token
    /// the desktop gave with the press, as focus stealing prevention keeps it back without one.
    fn show(&self, activation: Option<&str>);
    fn hide(&self);
    fn minimize(&self);
}

impl ShortcutWindow for AppHandle {
    fn seen(&self) -> WindowSeen {
        let Some(window) = self.get_webview_window(MAIN_WINDOW) else {
            return WindowSeen::default();
        };
        WindowSeen {
            visible: window.is_visible().unwrap_or(false),
            minimized: window.is_minimized().unwrap_or(false),
            focused: window.is_focused().unwrap_or(false),
        }
    }

    fn show(&self, activation: Option<&str>) {
        platform::show(self, activation);
    }

    fn hide(&self) {
        tray::hide_to_tray(self);
    }

    fn minimize(&self) {
        if let Some(window) = self.get_webview_window(MAIN_WINDOW) {
            let _ = window.minimize();
        }
    }
}

/// Runs Global shortcut `shortcut`, pressed, with the token to bring the window to the front
/// the desktop gave with the press, if any. Locking with unsaved changes asks in the window
/// whether to save them first, so it shows.
pub fn run(
    core: &Arc<AppCore>,
    shortcut: GlobalShortcut,
    window: &impl ShortcutWindow,
    activation: Option<&str>,
) {
    let tray_icon = core.read(Workspace::close_to_tray) && tray::tray_available();
    match press(shortcut, window.seen(), tray_icon) {
        Press::Show => window.show(activation),
        Press::Hide => window.hide(),
        Press::Minimize => window.minimize(),
        Press::LockAll => {
            if tray::lock_all(core) {
                window.show(activation);
            }
        }
    }
}

/// A Global shortcut was pressed, in any app.
fn pressed(app: &AppHandle, shortcut: GlobalShortcut, activation: Option<&str>) {
    if let Some(core) = app.try_state::<Arc<AppCore>>() {
        run(&core, shortcut, app, activation);
    }
}

/// How this desktop lets keefast have Global shortcuts, asked once at startup without waiting
/// on anything: on Wayland, whether the desktop has the portal is asked by [`start`].
pub fn detect() -> Support {
    platform::detect()
}

/// Adds what registers Global shortcuts with the OS to the app, where keefast does that itself.
pub fn plugin(support: Support) -> Option<tauri::plugin::TauriPlugin<tauri::Wry>> {
    (support == Support::Native).then(|| tauri_plugin_global_shortcut::Builder::new().build())
}

/// Registers the Global shortcuts the app config has on, with whatever the desktop has to
/// register them with, and manages them for the settings. On Wayland, they register once the
/// desktop portal says it has them: startup doesn't wait on it.
pub fn start(app: &AppHandle, core: &Arc<AppCore>, support: Support) {
    let keys = match support {
        Support::Native => GlobalShortcutKeys::new(
            support,
            Some(Box::new(PluginRegistrar { app: app.clone() })),
        ),
        Support::Portal => platform::asking_portal(),
        Support::Unsupported => GlobalShortcutKeys::new(support, None),
    };
    keys.apply(&core.read(|workspace| workspace.global_shortcuts().clone()));
    app.manage(keys);
    if support == Support::Portal {
        platform::ask_portal(app, core);
    }
}

/// Registers Global shortcuts with the OS: Windows, macOS, X11.
struct PluginRegistrar {
    app: AppHandle,
}

impl Registrar for PluginRegistrar {
    fn register(
        &mut self,
        shortcut: GlobalShortcut,
        combo: &Combo,
    ) -> Result<Registration, String> {
        use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

        let shown = shown(combo);
        let refused = || format!("{shown} can't be a global shortcut.");
        let keys = accelerator(combo).ok_or_else(refused)?;
        let keys: tauri_plugin_global_shortcut::Shortcut = keys.parse().map_err(|_| refused())?;
        self.app
            .global_shortcut()
            .on_shortcut(keys, move |app, _, event| {
                if event.state == ShortcutState::Pressed {
                    pressed(app, shortcut, None);
                }
            })
            .map(|()| Registration::Active)
            .map_err(|error| {
                // Another app has the keys, or the desktop: X11's BadAccess, Windows'
                // ERROR_HOTKEY_ALREADY_REGISTERED.
                let error = error.to_string();
                if error.contains("already registered") {
                    format!("{shown} is taken by another app or by your desktop.")
                } else {
                    format!("{shown} couldn't be set as a global shortcut: {error}")
                }
            })
    }

    fn unregister(&mut self, _: GlobalShortcut, combo: &Combo) {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        if let Some(keys) = accelerator(combo)
            && let Ok(keys) = keys.parse::<tauri_plugin_global_shortcut::Shortcut>()
        {
            let _ = self.app.global_shortcut().unregister(keys);
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::sync::Arc;

    use gtk::prelude::GtkWindowExt;
    use tauri::{AppHandle, Manager};

    use super::portal::{self, PortalEvent};
    use super::{Desktop, GlobalShortcutKeys, PORTAL_PATIENCE, Registrar, Support};
    use crate::app::{self, MAIN_WINDOW};
    use crate::core::AppCore;

    pub fn detect() -> Support {
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        super::support(Desktop {
            wayland: set("WAYLAND_DISPLAY")
                || std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland"),
            registers_keys: set("DISPLAY"),
        })
    }

    pub fn asking_portal() -> GlobalShortcutKeys {
        GlobalShortcutKeys::asking_portal()
    }

    /// Asks the desktop portal, off the main thread, whether it has Global shortcuts; the
    /// settings follow its answer.
    pub fn ask_portal(app: &AppHandle, core: &Arc<AppCore>) {
        let app = app.clone();
        let core = Arc::clone(core);
        super::ask_portal(portal::available, PORTAL_PATIENCE, move |answer| {
            let Some(keys) = app.try_state::<GlobalShortcutKeys>() else {
                return;
            };
            let global = core.read(|workspace| workspace.global_shortcuts().clone());
            keys.portal_answered(answer, || portal(&app, &core), &global);
            core.settings_changed();
        });
    }

    /// Global shortcuts through the desktop portal, which tells what it bound and what was
    /// pressed from a thread of its own.
    fn portal(app: &AppHandle, core: &Arc<AppCore>) -> Box<dyn Registrar> {
        let app = app.clone();
        let core = Arc::clone(core);
        Box::new(portal::PortalRegistrar::new(move |event| match event {
            PortalEvent::Bound(bound) => {
                if let Some(keys) = app.try_state::<GlobalShortcutKeys>() {
                    for (shortcut, registration) in bound {
                        keys.bound(shortcut, registration);
                    }
                }
                core.settings_changed();
            }
            PortalEvent::Pressed {
                shortcut,
                activation,
            } => super::pressed(&app, shortcut, activation.as_deref()),
        }))
    }

    /// Shows keefast's window. With an activation token, on GTK's thread: there the window is
    /// shown at once, so the token, handed to the compositor through xdg-activation, brings the
    /// shown window to the front.
    pub fn show(app: &AppHandle, activation: Option<&str>) {
        let Some(token) = activation.map(str::to_owned) else {
            return app::show_main_window(app);
        };
        let on_main = app.clone();
        let shown = app.run_on_main_thread(move || {
            app::show_main_window(&on_main);
            if let Some(window) = on_main.get_webview_window(MAIN_WINDOW)
                && let Ok(window) = window.gtk_window()
            {
                window.set_startup_id(&token);
            }
        });
        if shown.is_err() {
            app::show_main_window(app);
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use std::sync::Arc;

    use tauri::AppHandle;

    use super::{Desktop, GlobalShortcutKeys, Support};
    use crate::core::AppCore;

    /// Windows and macOS always let apps register Global shortcuts.
    pub fn detect() -> Support {
        super::support(Desktop {
            registers_keys: true,
            ..Desktop::default()
        })
    }

    /// No portal here: never asked.
    pub fn asking_portal() -> GlobalShortcutKeys {
        GlobalShortcutKeys::new(Support::Unsupported, None)
    }

    pub fn ask_portal(_: &AppHandle, _: &Arc<AppCore>) {}

    /// Windows and macOS let the window come to the front as it is.
    pub fn show(app: &AppHandle, _: Option<&str>) {
        crate::app::show_main_window(app);
    }
}

#[cfg(target_os = "linux")]
mod portal;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use keefast_workspace::{UnlockSecrets, VaultLocation};

    use super::*;

    fn none(_: &Combo) -> Option<String> {
        None
    }

    fn combo(keys: &str) -> Combo {
        Combo::parse(keys).unwrap()
    }

    fn off() -> GlobalShortcuts {
        GlobalShortcuts::default()
    }

    fn with(shortcut: GlobalShortcut, keys: &str) -> GlobalShortcuts {
        let mut global = GlobalShortcuts::default();
        global.set(shortcut, Some(keys.to_owned()));
        global
    }

    #[test]
    fn keys_are_written_as_the_os_reads_them() {
        assert_eq!(
            accelerator(&combo("Ctrl Alt K")).as_deref(),
            Some("Ctrl+Alt+K")
        );
        assert_eq!(
            accelerator(&combo("Super Shift F7")).as_deref(),
            Some("Shift+Super+F7")
        );
        assert_eq!(
            accelerator(&combo("Ctrl Alt ArrowUp")).as_deref(),
            Some("Ctrl+Alt+ArrowUp")
        );
        // Not keys a Global shortcut can have.
        assert_eq!(accelerator(&combo("Ctrl Alt Escape")), None);
        assert_eq!(accelerator(&combo("Ctrl Alt ,")), None);
        assert_eq!(accelerator(&combo("Ctrl F25")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn keys_are_suggested_to_the_portal_as_it_reads_them() {
        assert_eq!(
            portal_trigger(&combo("Ctrl Alt K")).as_deref(),
            Some("CTRL+ALT+k")
        );
        assert_eq!(
            portal_trigger(&combo("Meta PageDown")).as_deref(),
            Some("LOGO+Page_Down")
        );
        assert_eq!(
            portal_trigger(&combo("Ctrl Alt 1")).as_deref(),
            Some("CTRL+ALT+1")
        );
        assert_eq!(portal_trigger(&combo("Ctrl Alt Escape")), None);
    }

    #[test]
    fn every_accelerator_parses_as_the_plugin_reads_it() {
        for keys in [
            "Ctrl Alt K",
            "Ctrl Alt Shift L",
            "Super 5",
            "Ctrl Alt F12",
            "Alt Space",
            "Ctrl Alt PageUp",
            "Ctrl Alt ArrowLeft",
            "Ctrl Alt Delete",
        ] {
            let accelerator = accelerator(&combo(keys)).unwrap();
            assert!(
                accelerator
                    .parse::<tauri_plugin_global_shortcut::Shortcut>()
                    .is_ok(),
                "{accelerator}"
            );
        }
    }

    #[test]
    fn free_keys_with_a_modifier_are_given() {
        assert_eq!(
            check(
                GlobalShortcut::ShowHide,
                " Ctrl Alt K ",
                &off(),
                &BTreeMap::new(),
                none
            ),
            Ok("Ctrl Alt K".to_owned())
        );
        assert_eq!(
            check(
                GlobalShortcut::LockAll,
                suggested_keys(GlobalShortcut::LockAll),
                &off(),
                &BTreeMap::new(),
                none
            ),
            Ok("Ctrl Alt Shift L".to_owned())
        );
        // Its own keys again.
        let mine = with(GlobalShortcut::ShowHide, "Ctrl Alt K");
        assert!(
            check(
                GlobalShortcut::ShowHide,
                "Ctrl Alt K",
                &mine,
                &BTreeMap::new(),
                none
            )
            .is_ok()
        );
    }

    #[test]
    fn keys_that_would_take_typing_from_every_app_are_refused() {
        let refused = |keys: &str| {
            check(
                GlobalShortcut::ShowHide,
                keys,
                &off(),
                &BTreeMap::new(),
                none,
            )
        };
        let needs_modifier = |keys: &str| GlobalRefusal::NeedsModifier {
            keys: keys.to_owned(),
            meta: "Super",
        };
        assert_eq!(refused("K"), Err(needs_modifier("K")));
        assert_eq!(refused("Shift F5"), Err(needs_modifier("Shift F5")));
        assert_eq!(
            refused("Ctrl V"),
            Err(GlobalRefusal::TextKey("Ctrl V".to_owned()))
        );
        assert_eq!(
            refused("Ctrl Alt"),
            Err(GlobalRefusal::Invalid("Ctrl Alt".to_owned()))
        );
        assert_eq!(
            refused("Ctrl Alt Escape"),
            Err(GlobalRefusal::Invalid("Ctrl Alt Escape".to_owned()))
        );
        assert_eq!(refused(""), Err(GlobalRefusal::Invalid(String::new())));
        // Super C is no copy off a Mac.
        assert!(refused("Super C").is_ok());
    }

    #[test]
    fn on_a_mac_cmd_is_the_super_key_and_copies() {
        let on_mac = |keys: &str| {
            check_on(
                true,
                GlobalShortcut::ShowHide,
                keys,
                &off(),
                &BTreeMap::new(),
                none,
            )
        };
        for keys in ["Cmd A", "Meta C", "Cmd V", "Cmd X", "Cmd Z", "Cmd Shift Z"] {
            assert!(
                matches!(on_mac(keys), Err(GlobalRefusal::TextKey(_))),
                "{keys}"
            );
        }
        assert_eq!(
            on_mac("Super Shift Z"),
            Err(GlobalRefusal::TextKey("Shift Cmd Z".to_owned()))
        );
        assert_eq!(on_mac("Cmd Alt K"), Ok("Cmd Alt K".to_owned()));
        let refused = on_mac("F5").unwrap_err();
        assert_eq!(
            ApiError::from(refused).message,
            "F5 would stop that key working in every other app: add Ctrl, Alt or Cmd."
        );
        assert_eq!(shown_on(&combo("Super PageUp"), true), "Cmd PageUp");
        assert_eq!(shown_on(&combo("Meta Ctrl K"), false), "Ctrl Super K");
    }

    #[test]
    fn keys_keefast_has_already_are_refused() {
        let refused = |keys: &str, global: &GlobalShortcuts, changed: &BTreeMap<_, _>| {
            check(GlobalShortcut::ShowHide, keys, global, changed, |combo| {
                (combo.to_string() == "Ctrl Shift C").then(|| "Card".to_owned())
            })
        };
        // One of keefast's own shortcuts, by default or as the user moved it.
        assert_eq!(
            refused("Ctrl L", &off(), &BTreeMap::new()),
            Err(GlobalRefusal::Keefast("Ctrl L".to_owned()))
        );
        let moved = BTreeMap::from([("search".to_owned(), vec!["Ctrl Alt J".to_owned()])]);
        assert_eq!(
            refused("Ctrl Alt J", &off(), &moved),
            Err(GlobalRefusal::Keefast("Ctrl Alt J".to_owned()))
        );
        assert_eq!(
            refused("Ctrl Shift C", &off(), &BTreeMap::new()),
            Err(GlobalRefusal::Plugin {
                shortcut: "Ctrl Shift C".to_owned(),
                plugin: "Card".to_owned()
            })
        );
        // The other Global shortcut's.
        let other = with(GlobalShortcut::LockAll, "Ctrl Alt K");
        assert_eq!(
            refused("ctrl+alt+k", &other, &BTreeMap::new()),
            Err(GlobalRefusal::OtherGlobal {
                keys: "Ctrl Alt K".to_owned(),
                other: GlobalShortcut::LockAll
            })
        );
        assert_eq!(
            ApiError::from(refused("Ctrl Alt K", &other, &BTreeMap::new()).unwrap_err()).message,
            "Ctrl Alt K is taken by Lock all Vaults."
        );
    }

    #[test]
    fn keefasts_own_shortcuts_cant_have_a_global_shortcuts_keys() {
        let global = with(GlobalShortcut::LockAll, "Ctrl Alt Shift L");
        assert_eq!(
            holder(&combo("ctrl+shift+alt+l"), &global),
            Some(GlobalShortcut::LockAll)
        );
        assert_eq!(holder(&combo("Ctrl Shift L"), &global), None);
        assert_eq!(holder(&combo("Ctrl Alt Shift L"), &off()), None);
    }

    #[test]
    fn global_shortcuts_need_an_os_that_registers_keys_or_wayland_s_portal() {
        let desktop = |wayland, registers_keys| Desktop {
            wayland,
            registers_keys,
        };
        assert_eq!(support(desktop(false, true)), Support::Native);
        // XWayland's grabs see only keys pressed in X11 windows: on Wayland, only the portal.
        assert_eq!(support(desktop(true, true)), Support::Portal);
        assert_eq!(support(desktop(true, false)), Support::Portal);
        assert_eq!(support(desktop(false, false)), Support::Unsupported);
    }

    /// The OS, as far as Global shortcuts go: what is registered, and keys other apps have.
    #[derive(Clone, Default)]
    struct FakeRegistrar {
        registered: Arc<Mutex<BTreeMap<GlobalShortcut, String>>>,
        taken: BTreeSet<String>,
        commits: Arc<Mutex<u32>>,
        /// Why committing fails, as when the desktop portal can't be reached.
        unreachable: Option<String>,
    }

    impl FakeRegistrar {
        fn taking(keys: &str) -> Self {
            Self {
                taken: BTreeSet::from([keys.to_owned()]),
                ..Self::default()
            }
        }

        fn registered(&self) -> BTreeMap<GlobalShortcut, String> {
            self.registered.lock().unwrap().clone()
        }
    }

    impl Registrar for FakeRegistrar {
        fn register(
            &mut self,
            shortcut: GlobalShortcut,
            combo: &Combo,
        ) -> Result<Registration, String> {
            let keys = combo.to_string();
            if self.taken.contains(&keys) {
                return Err(format!(
                    "{keys} is taken by another app or by your desktop."
                ));
            }
            let mut registered = self.registered.lock().unwrap();
            assert!(
                registered.values().all(|other| *other != keys),
                "{keys} registered twice"
            );
            assert!(
                registered.insert(shortcut, keys).is_none(),
                "registered over another"
            );
            Ok(Registration::Active)
        }

        fn unregister(&mut self, shortcut: GlobalShortcut, combo: &Combo) {
            let removed = self.registered.lock().unwrap().remove(&shortcut);
            assert_eq!(removed, Some(combo.to_string()));
        }

        fn commit(&mut self) -> Result<(), String> {
            *self.commits.lock().unwrap() += 1;
            self.unreachable.clone().map_or(Ok(()), Err)
        }
    }

    fn keys_with(registrar: &FakeRegistrar) -> GlobalShortcutKeys {
        GlobalShortcutKeys::new(Support::Native, Some(Box::new(registrar.clone())))
    }

    #[test]
    fn nothing_is_registered_until_the_user_sets_a_global_shortcut() {
        let os = FakeRegistrar::default();
        let keys = keys_with(&os);

        keys.apply(&off());

        assert!(os.registered().is_empty());
        assert!(
            keys.status(&off())
                .iter()
                .all(|status| status.keys.is_none() && status.registration.is_none())
        );
    }

    #[test]
    fn the_global_shortcuts_set_are_registered_at_startup() {
        let os = FakeRegistrar::default();
        let keys = keys_with(&os);
        let mut global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");
        global.set(GlobalShortcut::LockAll, Some("Ctrl Alt Shift L".to_owned()));

        keys.apply(&global);

        assert_eq!(
            os.registered(),
            BTreeMap::from([
                (GlobalShortcut::ShowHide, "Ctrl Alt K".to_owned()),
                (GlobalShortcut::LockAll, "Ctrl Alt Shift L".to_owned()),
            ])
        );
        assert_eq!(*os.commits.lock().unwrap(), 1);
        let status = keys.status(&global);
        assert_eq!(status[0].registration, Some(Registration::Active));
        assert_eq!(status[1].keys.as_deref(), Some("Ctrl Alt Shift L"));
    }

    #[test]
    fn keys_another_app_has_at_startup_say_so_in_the_settings() {
        let os = FakeRegistrar::taking("Ctrl Alt K");
        let keys = keys_with(&os);
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");

        keys.apply(&global);

        assert!(os.registered().is_empty());
        assert_eq!(
            keys.status(&global)[0].registration,
            Some(Registration::Failed(
                "Ctrl Alt K is taken by another app or by your desktop.".to_owned()
            ))
        );
    }

    #[test]
    fn changing_a_global_shortcut_unregisters_its_old_keys_at_once() {
        let os = FakeRegistrar::default();
        let keys = keys_with(&os);
        keys.apply(&with(GlobalShortcut::ShowHide, "Ctrl Alt K"));

        keys.change(GlobalShortcut::ShowHide, Some("Ctrl Alt J"))
            .unwrap();
        assert_eq!(
            os.registered(),
            BTreeMap::from([(GlobalShortcut::ShowHide, "Ctrl Alt J".to_owned())])
        );

        keys.change(GlobalShortcut::ShowHide, None).unwrap();
        assert!(os.registered().is_empty());
        assert!(keys.status(&off())[0].registration.is_none());
    }

    #[test]
    fn keys_another_app_has_are_refused_and_the_old_ones_kept() {
        let os = FakeRegistrar::taking("Ctrl Alt T");
        let keys = keys_with(&os);
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");
        keys.apply(&global);

        let refused = keys
            .change(GlobalShortcut::ShowHide, Some("Ctrl Alt T"))
            .unwrap_err();

        assert_eq!(
            refused.message,
            "Ctrl Alt T is taken by another app or by your desktop."
        );
        assert_eq!(
            os.registered(),
            BTreeMap::from([(GlobalShortcut::ShowHide, "Ctrl Alt K".to_owned())])
        );
        assert_eq!(
            keys.status(&global)[0].registration,
            Some(Registration::Active)
        );
    }

    #[test]
    fn where_the_desktop_has_no_global_shortcuts_setting_one_says_why() {
        let keys = GlobalShortcutKeys::new(Support::Unsupported, None);
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");

        keys.apply(&global);

        let refused = keys
            .change(GlobalShortcut::LockAll, Some("Ctrl Alt L"))
            .unwrap_err();
        assert_eq!(refused.message, UNSUPPORTED_NOTE);
        // Turning one off works anywhere.
        assert!(keys.change(GlobalShortcut::ShowHide, None).is_ok());
        assert_eq!(keys.status(&global)[0].registration, None);
    }

    #[test]
    fn where_the_desktop_portal_cant_be_reached_the_settings_say_why() {
        let os = FakeRegistrar {
            unreachable: Some("keefast couldn't reach your desktop's portal".to_owned()),
            ..FakeRegistrar::default()
        };
        let keys = keys_with(&os);
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");

        keys.apply(&global);

        assert_eq!(
            keys.status(&global)[0].registration,
            Some(Registration::Failed(
                "keefast couldn't reach your desktop's portal".to_owned()
            ))
        );
    }

    /// A probe of the desktop portal that answers `has` once `answer` is sent, or never.
    #[cfg(target_os = "linux")]
    fn probe(has: bool) -> (mpsc::Sender<()>, impl FnOnce() -> bool + Send + 'static) {
        let (answer, asked) = mpsc::channel::<()>();
        (answer, move || {
            let _ = asked.recv();
            has
        })
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn startup_never_waits_on_a_portal_that_doesnt_answer() {
        let keys = Arc::new(GlobalShortcutKeys::asking_portal());
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");
        keys.apply(&global);
        assert_eq!(keys.support(), Support::Unsupported);
        assert_eq!(keys.note(), Some(ASKING_NOTE));
        let (_never, stuck) = probe(true);
        let (answers, answered) = mpsc::channel();
        let asked = Arc::clone(&keys);

        let started = std::time::Instant::now();
        ask_portal(stuck, Duration::from_millis(500), move |answer| {
            asked.portal_answered(answer, || unreachable!("no portal"), &off());
            let _ = answers.send(answer);
        });
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "startup waited on the portal"
        );

        assert_eq!(
            answered.recv_timeout(Duration::from_secs(10)),
            Ok(PortalAnswer::Silent)
        );
        assert_eq!(keys.support(), Support::Unsupported);
        assert_eq!(keys.note(), Some(SILENT_NOTE));
        assert_eq!(
            keys.change(GlobalShortcut::LockAll, Some("Ctrl Alt L"))
                .unwrap_err()
                .message,
            SILENT_NOTE
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_portal_that_answers_late_still_gives_global_shortcuts() {
        let keys = Arc::new(GlobalShortcutKeys::asking_portal());
        let global = with(GlobalShortcut::ShowHide, "Ctrl Alt K");
        let os = FakeRegistrar::default();
        let (answer, slow) = probe(true);
        let (answers, answered) = mpsc::channel();
        let asked = Arc::clone(&keys);
        let registrar = os.clone();
        let config = global.clone();

        ask_portal(slow, Duration::from_millis(50), move |answer| {
            let registrar = registrar.clone();
            asked.portal_answered(answer, move || Box::new(registrar), &config);
            let _ = answers.send(answer);
        });
        let timeout = Duration::from_secs(10);
        assert_eq!(answered.recv_timeout(timeout), Ok(PortalAnswer::Silent));
        answer.send(()).unwrap();
        assert_eq!(answered.recv_timeout(timeout), Ok(PortalAnswer::Has));

        assert_eq!(keys.support(), Support::Portal);
        assert_eq!(keys.note(), None);
        // The Global shortcuts the app config has on register then.
        assert_eq!(
            os.registered(),
            BTreeMap::from([(GlobalShortcut::ShowHide, "Ctrl Alt K".to_owned())])
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_desktop_without_the_portal_says_so() {
        let keys = GlobalShortcutKeys::asking_portal();

        keys.portal_answered(PortalAnswer::HasNot, || unreachable!("no portal"), &off());

        assert_eq!(keys.support(), Support::Unsupported);
        assert_eq!(keys.note(), Some(UNSUPPORTED_NOTE));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_portal_says_later_which_keys_the_desktop_gave() {
        let os = FakeRegistrar::default();
        let keys = keys_with(&os);
        let global = with(GlobalShortcut::LockAll, "Ctrl Alt Shift L");
        keys.apply(&global);

        keys.bound(
            GlobalShortcut::LockAll,
            Registration::ByDesktop("Ctrl+Alt+Shift+L".to_owned()),
        );

        assert_eq!(
            keys.status(&global)[1].registration,
            Some(Registration::ByDesktop("Ctrl+Alt+Shift+L".to_owned()))
        );
    }

    fn seen(visible: bool, minimized: bool, focused: bool) -> WindowSeen {
        WindowSeen {
            visible,
            minimized,
            focused,
        }
    }

    #[test]
    fn show_hide_shows_the_window_unless_the_user_is_in_it() {
        let show_hide = GlobalShortcut::ShowHide;
        // Hidden in the Tray, minimized, or behind other windows.
        assert_eq!(
            press(show_hide, seen(false, false, false), true),
            Press::Show
        );
        assert_eq!(press(show_hide, seen(true, true, false), true), Press::Show);
        assert_eq!(
            press(show_hide, seen(true, false, false), true),
            Press::Show
        );
        // In front: to the Tray, or minimized where there is no Tray icon to come back from.
        assert_eq!(press(show_hide, seen(true, false, true), true), Press::Hide);
        assert_eq!(
            press(show_hide, seen(true, false, true), false),
            Press::Minimize
        );
    }

    #[test]
    fn lock_all_locks_however_the_window_is() {
        for window in [seen(false, false, false), seen(true, false, true)] {
            assert_eq!(press(GlobalShortcut::LockAll, window, true), Press::LockAll);
        }
    }

    /// keefast's window, as far as a Global shortcut sees it.
    #[derive(Default)]
    struct FakeWindow {
        seen: WindowSeen,
        did: Mutex<Vec<&'static str>>,
        /// The activation token each show had.
        activations: Mutex<Vec<Option<String>>>,
    }

    impl ShortcutWindow for FakeWindow {
        fn seen(&self) -> WindowSeen {
            self.seen
        }

        fn show(&self, activation: Option<&str>) {
            self.did.lock().unwrap().push("show");
            self.activations
                .lock()
                .unwrap()
                .push(activation.map(str::to_owned));
        }

        fn hide(&self) {
            self.did.lock().unwrap().push("hide");
        }

        fn minimize(&self) {
            self.did.lock().unwrap().push("minimize");
        }
    }

    /// The fixture Vault, unlocked in a new core.
    fn unlocked() -> (Arc<AppCore>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        let (core, _) = crate::core::tests::core();
        core.update(|workspace| {
            workspace
                .open_vault(
                    &VaultLocation::Local(path),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap()
        });
        (core, dir)
    }

    #[test]
    fn lock_all_vaults_locks_every_vault_without_showing_the_window() {
        let (core, _dir) = unlocked();
        let window = FakeWindow::default();

        run(&core, GlobalShortcut::LockAll, &window, None);

        assert_eq!(core.read(|workspace| workspace.vaults().count()), 0);
        assert_eq!(core.read(|workspace| workspace.locked_vaults().count()), 1);
        assert!(window.did.lock().unwrap().is_empty());
    }

    #[test]
    fn showing_keefast_never_unlocks_a_vault() {
        let (core, _dir) = unlocked();
        run(&core, GlobalShortcut::LockAll, &FakeWindow::default(), None);
        let window = FakeWindow::default();

        run(&core, GlobalShortcut::ShowHide, &window, None);
        run(&core, GlobalShortcut::ShowHide, &window, None);

        assert_eq!(*window.did.lock().unwrap(), ["show", "show"]);
        assert_eq!(core.read(|workspace| workspace.vaults().count()), 0);
        assert_eq!(core.read(|workspace| workspace.locked_vaults().count()), 1);
    }

    #[test]
    fn show_hide_hides_the_window_the_user_is_in() {
        let (core, _) = crate::core::tests::core();
        let window = FakeWindow {
            seen: seen(true, false, true),
            ..FakeWindow::default()
        };

        run(&core, GlobalShortcut::ShowHide, &window, None);

        // Close to tray is off: there is no Tray icon to find a hidden window in again.
        assert_eq!(*window.did.lock().unwrap(), ["minimize"]);
    }

    #[test]
    fn the_window_comes_to_the_front_with_the_token_the_desktop_gave_with_the_press() {
        let (core, _) = crate::core::tests::core();
        let window = FakeWindow::default();

        run(
            &core,
            GlobalShortcut::ShowHide,
            &window,
            Some("token-from-the-compositor"),
        );

        assert_eq!(*window.did.lock().unwrap(), ["show"]);
        assert_eq!(
            *window.activations.lock().unwrap(),
            [Some("token-from-the-compositor".to_owned())]
        );
    }
}

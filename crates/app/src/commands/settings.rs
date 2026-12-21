//! The app settings: machine-local preferences kept in the app config (ADR 0005).

use std::collections::BTreeMap;
use std::io;
use std::sync::PoisonError;
use std::time::Duration;

use keefast_core::{EntryOrder, EntrySort};
use keefast_plugins::Combo;
use keefast_workspace::{
    Browser, EntryListOrder, GlobalShortcut, PaneWidths, ThemeSetting, Workspace,
};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager};

use super::Core;
use super::entries::SortOrder;
use super::generator::GeneratorOptions;
use crate::core::AppCore;
use crate::dto::GroupId;
use crate::error::{ApiError, ApiResult, ErrorKind};
use crate::global_shortcuts::{self, GlobalShortcutKeys, Registration, Support};
use crate::{autostart, browser, shortcuts, tray};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_settings,
            set_theme,
            set_idle_lock_after,
            set_lock_on_os_lock,
            set_clipboard_clear_after,
            set_autosave,
            set_browser_integration,
            set_download_favicons,
            set_close_to_tray,
            set_remember_key_files,
            set_pane_widths,
            set_entry_list_order,
            set_group_collapsed,
            set_shortcut,
            set_global_shortcut,
            get_start_on_boot,
            set_start_on_boot,
            set_check_for_updates,
        ] $($chain)*)
    };
}
pub(crate) use commands;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    /// Follow the OS light/dark setting.
    System,
    Dark,
    Light,
}

impl From<ThemeSetting> for Theme {
    fn from(theme: ThemeSetting) -> Self {
        match theme {
            ThemeSetting::System => Self::System,
            ThemeSetting::Dark => Self::Dark,
            ThemeSetting::Light => Self::Light,
        }
    }
}

impl From<Theme> for ThemeSetting {
    fn from(theme: Theme) -> Self {
        match theme {
            Theme::System => Self::System,
            Theme::Dark => Self::Dark,
            Theme::Light => Self::Light,
        }
    }
}

/// How wide the Vault browser's sidebar and Entry list are, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PaneWidthsView {
    pub sidebar: u32,
    pub entry_list: u32,
}

/// How the user last sorted the Entry list, kept for the next start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryListOrderView {
    pub sort: SortOrder,
    /// Z to A, oldest first.
    pub reversed: bool,
    /// Under Group headings rather than one flat list.
    pub grouped: bool,
}

impl From<EntryListOrder> for EntryListOrderView {
    fn from(list: EntryListOrder) -> Self {
        Self {
            sort: match list.order.by {
                EntrySort::Title => SortOrder::Title,
                EntrySort::Username => SortOrder::Username,
                EntrySort::Url => SortOrder::Url,
                EntrySort::Created => SortOrder::Created,
                EntrySort::Modified => SortOrder::Modified,
            },
            reversed: list.order.reversed,
            grouped: list.grouped,
        }
    }
}

impl From<EntryListOrderView> for EntryListOrder {
    fn from(view: EntryListOrderView) -> Self {
        Self {
            order: EntryOrder {
                by: view.sort.into(),
                reversed: view.reversed,
            },
            grouped: view.grouped,
        }
    }
}

/// Where browser integration stands.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStatus {
    pub enabled: bool,
    /// Which browsers the native host is registered with, or what failed; `None` while off.
    pub message: Option<String>,
    /// Whether something failed.
    pub error: bool,
    pub browsers: Vec<String>,
}

/// One of keefast's Global shortcuts: keys that work in any app (#212).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GlobalShortcutName {
    /// Shows keefast's window, or hides it when the user is in it.
    ShowHide,
    /// Locks every Vault.
    LockAll,
}

impl From<GlobalShortcutName> for GlobalShortcut {
    fn from(name: GlobalShortcutName) -> Self {
        match name {
            GlobalShortcutName::ShowHide => Self::ShowHide,
            GlobalShortcutName::LockAll => Self::LockAll,
        }
    }
}

impl From<GlobalShortcut> for GlobalShortcutName {
    fn from(shortcut: GlobalShortcut) -> Self {
        match shortcut {
            GlobalShortcut::ShowHide => Self::ShowHide,
            GlobalShortcut::LockAll => Self::LockAll,
        }
    }
}

/// How this desktop lets keefast have Global shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GlobalShortcutSupport {
    /// keefast registers the keys with the OS: Windows, macOS, X11.
    Native,
    /// The desktop portal registers them, and the desktop decides the keys: Wayland.
    Portal,
    /// Nothing to register them with: Wayland without the portal.
    Unsupported,
}

/// Where a Global shortcut stands with the OS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GlobalShortcutState {
    /// Off: the user hasn't set it.
    Off,
    /// Pressing its keys anywhere runs it.
    Active,
    /// The desktop is asked, and may be asking the user.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(
            dead_code,
            reason = "only Wayland's portal answers later; the UI still knows it"
        )
    )]
    Pending,
    /// It couldn't be registered: `error` says why.
    Failed,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GlobalShortcutStatus {
    pub name: GlobalShortcutName,
    /// The keys the user set ("Ctrl Alt K"), or suggested to the desktop; `None` while off.
    pub keys: Option<String>,
    /// The keys it is offered with when turned on.
    pub suggested: String,
    pub state: GlobalShortcutState,
    /// Why it couldn't be registered.
    pub error: Option<String>,
    /// The keys the desktop gave it through the portal, as the desktop writes them.
    pub trigger: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GlobalShortcutsStatus {
    pub support: GlobalShortcutSupport,
    /// Why there are none here, and what to do instead, where unsupported.
    pub note: Option<String>,
    /// Show / hide keefast, then Lock all Vaults.
    pub shortcuts: Vec<GlobalShortcutStatus>,
}

fn global_shortcuts_status(
    keys: &GlobalShortcutKeys,
    workspace: &Workspace,
) -> GlobalShortcutsStatus {
    let support = match keys.support() {
        Support::Native => GlobalShortcutSupport::Native,
        Support::Portal => GlobalShortcutSupport::Portal,
        Support::Unsupported => GlobalShortcutSupport::Unsupported,
    };
    let shortcuts = keys
        .status(workspace.global_shortcuts())
        .into_iter()
        .map(|status| {
            let (state, error, trigger) = match (&status.keys, status.registration) {
                (None, _) => (GlobalShortcutState::Off, None, None),
                (Some(_), None) => (
                    GlobalShortcutState::Failed,
                    Some(global_shortcuts::UNSUPPORTED_NOTE.to_owned()),
                    None,
                ),
                (Some(_), Some(Registration::Active)) => (GlobalShortcutState::Active, None, None),
                #[cfg(target_os = "linux")]
                (Some(_), Some(Registration::Pending)) => {
                    (GlobalShortcutState::Pending, None, None)
                }
                #[cfg(target_os = "linux")]
                (Some(_), Some(Registration::ByDesktop(trigger))) => {
                    (GlobalShortcutState::Active, None, Some(trigger))
                }
                (Some(_), Some(Registration::Failed(why))) => {
                    (GlobalShortcutState::Failed, Some(why), None)
                }
            };
            GlobalShortcutStatus {
                name: status.shortcut.into(),
                keys: status.keys,
                suggested: global_shortcuts::suggested_keys(status.shortcut).to_owned(),
                state,
                error,
                trigger,
            }
        })
        .collect();
    GlobalShortcutsStatus {
        support,
        note: (support == GlobalShortcutSupport::Unsupported)
            .then(|| global_shortcuts::UNSUPPORTED_NOTE.to_owned()),
        shortcuts,
    }
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: Theme,
    /// Seconds without the user's input before every Vault locks; `None` never.
    pub idle_lock_seconds: Option<u32>,
    pub lock_on_os_lock: bool,
    /// Seconds copied secrets stay on the clipboard; `None` keeps them.
    pub clipboard_clear_seconds: Option<u32>,
    pub autosave: bool,
    pub browser: BrowserStatus,
    /// Whether the favicons of Entries' sites are downloaded. Off unless the user turns it on.
    pub download_favicons: bool,
    pub generator: GeneratorOptions,
    pub pane_widths: PaneWidthsView,
    /// The Groups the user collapsed in the sidebar, on this machine.
    pub collapsed_groups: Vec<GroupId>,
    pub entry_list: EntryListOrderView,
    /// The keys the user gave keefast's shortcuts, by name (`shortcuts.json`'s), in place of
    /// their defaults. Only those the user changed.
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// Whether closing the window keeps keefast running in the Tray (ADR 0013).
    pub close_to_tray: bool,
    /// Whether the desktop has a Tray, as last checked: without one, closing minimizes instead.
    pub tray_available: bool,
    /// Whether keefast checks for updates on its own; `None` until the user is asked.
    pub check_for_updates: Option<bool>,
    /// Whether the Key file that last unlocked each recent Vault file is offered again.
    pub remember_key_files: bool,
    /// Keys that work in any app, off until the user sets them, and whether this desktop has
    /// them.
    pub global_shortcuts: GlobalShortcutsStatus,
    /// Why the app config couldn't be read or saved, if it couldn't.
    pub config_error: Option<String>,
}

fn seconds(wait: Option<Duration>) -> Option<u32> {
    wait.map(|wait| u32::try_from(wait.as_secs()).unwrap_or(u32::MAX))
}

fn wait(seconds: Option<u32>) -> Option<Duration> {
    seconds
        .filter(|&seconds| seconds > 0)
        .map(|seconds| Duration::from_secs(u64::from(seconds)))
}

/// What to tell the user about browser integration, if it is on: which browsers the native host
/// is registered with, or what failed.
fn browser_status(core: &AppCore, workspace: &Workspace) -> BrowserStatus {
    let enabled = workspace.browser_integration();
    let off = BrowserStatus {
        enabled,
        message: None,
        error: false,
        browsers: Vec::new(),
    };
    if !enabled {
        return off;
    }
    let serve_failed = core
        .browser
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .serve_error()
        .map(|error| match error.kind() {
            io::ErrorKind::AddrInUse => {
                "Another keefast is already serving the browser.".to_owned()
            }
            _ => format!("keefast can't serve the browser: {error}"),
        });
    if let Some(message) = serve_failed {
        return BrowserStatus {
            message: Some(message),
            error: true,
            ..off
        };
    }
    match workspace.browser_hosts_status() {
        None => off,
        Some(Err(error)) => BrowserStatus {
            message: Some(format!("Browser integration could not be set up: {error}")),
            error: true,
            ..off
        },
        Some(Ok(browsers)) if browsers.is_empty() => {
            let supported: Vec<&str> = Browser::ALL.iter().map(|b| b.name()).collect();
            BrowserStatus {
                message: Some(format!(
                    "No supported browser found ({}).",
                    supported.join(", ")
                )),
                ..off
            }
        }
        Some(Ok(browsers)) => {
            let names: Vec<String> = browsers.iter().map(|b| b.name().to_owned()).collect();
            BrowserStatus {
                message: Some(format!("Set up for {}", names.join(", "))),
                browsers: names,
                ..off
            }
        }
    }
}

#[tauri::command]
#[specta::specta]
pub async fn get_settings(
    core: Core<'_>,
    global: tauri::State<'_, GlobalShortcutKeys>,
) -> ApiResult<AppSettings> {
    Ok(core.read(|workspace| {
        let widths = workspace.pane_widths();
        AppSettings {
            theme: workspace.theme().into(),
            idle_lock_seconds: seconds(workspace.idle_lock_after()),
            lock_on_os_lock: workspace.lock_on_os_lock(),
            clipboard_clear_seconds: seconds(workspace.clipboard_clear_after()),
            autosave: workspace.autosave(),
            browser: browser_status(&core, workspace),
            download_favicons: workspace.downloads_favicons(),
            generator: workspace.generator_settings().into(),
            pane_widths: PaneWidthsView {
                sidebar: widths.sidebar,
                entry_list: widths.entry_list,
            },
            collapsed_groups: workspace
                .collapsed_groups()
                .iter()
                .map(|hex| GroupId(hex.clone()))
                .collect(),
            entry_list: workspace.entry_list_order().into(),
            shortcuts: workspace.shortcuts().clone(),
            close_to_tray: workspace.close_to_tray(),
            tray_available: tray::tray_available(),
            check_for_updates: workspace.check_for_updates(),
            remember_key_files: workspace.remember_key_files(),
            global_shortcuts: global_shortcuts_status(&global, workspace),
            config_error: workspace.config_error().map(ToString::to_string),
        }
    }))
}

/// Gives the window's own frame the theme, where the OS draws it.
pub fn apply_window_theme(app: &AppHandle, theme: ThemeSetting) {
    if let Some(window) = app.get_webview_window(crate::app::MAIN_WINDOW) {
        let theme = match theme {
            ThemeSetting::System => None,
            ThemeSetting::Dark => Some(tauri::Theme::Dark),
            ThemeSetting::Light => Some(tauri::Theme::Light),
        };
        let _ = window.set_theme(theme);
    }
}

#[tauri::command]
#[specta::specta]
pub async fn set_theme(app: AppHandle, core: Core<'_>, theme: Theme) -> ApiResult<()> {
    core.update(|workspace| workspace.set_theme(theme.into()));
    apply_window_theme(&app, theme.into());
    Ok(())
}

/// Changes how long the Vaults wait for the user's input before they lock; `None` (or 0) never.
#[tauri::command]
#[specta::specta]
pub async fn set_idle_lock_after(core: Core<'_>, seconds: Option<u32>) -> ApiResult<()> {
    core.update(|workspace| workspace.set_idle_lock_after(wait(seconds)));
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn set_lock_on_os_lock(core: Core<'_>, enabled: bool) -> ApiResult<()> {
    core.update(|workspace| workspace.set_lock_on_os_lock(enabled));
    Ok(())
}

/// Changes how long secrets copied from now on stay on the clipboard; `None` (or 0) keeps them.
#[tauri::command]
#[specta::specta]
pub async fn set_clipboard_clear_after(core: Core<'_>, seconds: Option<u32>) -> ApiResult<()> {
    core.update(|workspace| workspace.set_clipboard_clear_after(wait(seconds)));
    Ok(())
}

/// Turns saving after every change on or off. Turned on, Vaults with unsaved changes are saved.
#[tauri::command]
#[specta::specta]
pub async fn set_autosave(core: Core<'_>, enabled: bool) -> ApiResult<()> {
    core.update(|workspace| workspace.set_autosave(enabled));
    core.autosave();
    Ok(())
}

/// Turns browser integration on or off: registers or unregisters the native host with the
/// browsers, and serves them.
#[tauri::command]
#[specta::specta]
pub async fn set_browser_integration(core: Core<'_>, enabled: bool) -> ApiResult<()> {
    browser::set_enabled(core.inner(), enabled);
    Ok(())
}

/// Turns Close to tray on or off, adding or removing the Tray icon at once. Turned on, keefast
/// checks again whether the desktop has a Tray, which it may have gained since keefast started.
#[tauri::command]
#[specta::specta]
pub async fn set_close_to_tray(app: AppHandle, core: Core<'_>, enabled: bool) -> ApiResult<()> {
    if enabled {
        tray::check_tray();
    }
    core.update(|workspace| workspace.set_close_to_tray(enabled));
    tray::sync(&app, enabled);
    Ok(())
}

/// Turns remembering the Key file that last unlocked each recent Vault file on or off. Turned
/// off, every Key file remembered so far is forgotten.
#[tauri::command]
#[specta::specta]
pub async fn set_remember_key_files(core: Core<'_>, enabled: bool) -> ApiResult<()> {
    core.update(|workspace| workspace.set_remember_key_files(enabled));
    Ok(())
}

/// Turns checking for updates once a day on or off; turned on, keefast checks soon.
#[tauri::command]
#[specta::specta]
pub async fn set_check_for_updates(
    core: Core<'_>,
    updates: tauri::State<'_, std::sync::Arc<crate::updates::Updates>>,
    enabled: bool,
) -> ApiResult<()> {
    core.update(|workspace| workspace.set_check_for_updates(enabled));
    updates.wake();
    Ok(())
}

/// Turns favicon download on or off. Turned off, the favicons downloaded are forgotten.
#[tauri::command]
#[specta::specta]
pub async fn set_download_favicons(core: Core<'_>, enabled: bool) -> ApiResult<()> {
    core.update(|workspace| workspace.set_download_favicons(enabled));
    Ok(())
}

/// Remembers how wide the panes are. Changes nothing else, so the UI isn't told.
#[tauri::command]
#[specta::specta]
pub async fn set_pane_widths(core: Core<'_>, widths: PaneWidthsView) -> ApiResult<()> {
    core.update_quietly(|workspace| {
        workspace.set_pane_widths(PaneWidths {
            sidebar: widths.sidebar,
            entry_list: widths.entry_list,
        })
    });
    Ok(())
}

/// Remembers how the Entry list is sorted, for the next start. Changes nothing else, so the UI
/// isn't told.
#[tauri::command]
#[specta::specta]
pub async fn set_entry_list_order(core: Core<'_>, order: EntryListOrderView) -> ApiResult<()> {
    core.update_quietly(|workspace| workspace.set_entry_list_order(order.into()));
    Ok(())
}

/// Collapses or expands a Group in the sidebar, remembered on this machine rather than in the
/// Vault file, so it is no edit to save. Changes nothing else, so the UI isn't told.
#[tauri::command]
#[specta::specta]
pub async fn set_group_collapsed(core: Core<'_>, group: GroupId, collapsed: bool) -> ApiResult<()> {
    let group = group.resolve()?;
    core.update_quietly(|workspace| workspace.set_group_collapsed(group, collapsed));
    Ok(())
}

/// Gives keefast's shortcut `name` these keys ("Ctrl J"), or its default keys back with `None`.
/// Keys another of keefast's shortcuts, a running Plugin's command or text fields have are
/// refused. Plugins loaded from now on can't have them either.
#[tauri::command]
#[specta::specta]
pub async fn set_shortcut(core: Core<'_>, name: String, keys: Option<String>) -> ApiResult<()> {
    let Some(keys) = keys else {
        core.update(|workspace| workspace.set_shortcut(&name, None));
        return Ok(());
    };
    let (changed, global) = core.read(|workspace| {
        (
            workspace.shortcuts().clone(),
            workspace.global_shortcuts().clone(),
        )
    });
    // A Global shortcut's keys never reach keefast's window: the OS keeps them.
    if let Some(combo) = Combo::parse(&keys)
        && let Some(holder) = global_shortcuts::holder(&combo, &global)
    {
        return Err(ApiError::invalid(format!(
            "{} is taken by the global shortcut {}.",
            global_shortcuts::shown(&combo),
            global_shortcuts::title(holder)
        )));
    }
    let keys = {
        let plugins = core.plugins();
        shortcuts::check(&name, &keys, &changed, |combo| {
            plugins.shortcut_holder(combo).map(str::to_owned)
        })?
    };
    core.change_plugins(|_, host| host.reserve_shortcuts(&[&keys]));
    core.update(|workspace| workspace.set_shortcut(&name, Some(vec![keys])));
    Ok(())
}

/// Gives Global shortcut `name` these keys ("Ctrl Alt K"), or turns it off with `None`, at once:
/// its old keys are unregistered, with no restart. Keys that can't be a Global shortcut, that
/// keefast has already, or that the OS refuses (another app has them) are refused, and the
/// shortcut keeps the keys it had. Through the desktop portal, the desktop decides the keys: these
/// are only suggested.
#[tauri::command]
#[specta::specta]
pub async fn set_global_shortcut(
    core: Core<'_>,
    global: tauri::State<'_, GlobalShortcutKeys>,
    name: GlobalShortcutName,
    keys: Option<String>,
) -> ApiResult<()> {
    let shortcut = GlobalShortcut::from(name);
    let keys = match keys {
        None => None,
        Some(keys) => {
            let (changed, set) = core.read(|workspace| {
                (
                    workspace.shortcuts().clone(),
                    workspace.global_shortcuts().clone(),
                )
            });
            let plugins = core.plugins();
            Some(global_shortcuts::check(
                shortcut,
                &keys,
                &set,
                &changed,
                |combo| plugins.shortcut_holder(combo).map(str::to_owned),
            )?)
        }
    };
    global.change(shortcut, keys.as_deref())?;
    core.update(|workspace| workspace.set_global_shortcut(shortcut, keys));
    Ok(())
}

/// Whether keefast starts when the user logs in, as the OS has it registered now: there is no
/// setting for it, so an entry removed by hand reads as off.
#[tauri::command]
#[specta::specta]
pub async fn get_start_on_boot(app: AppHandle) -> ApiResult<bool> {
    autostart::is_enabled(&app).map_err(|error| {
        ApiError::new(
            ErrorKind::Io,
            "keefast couldn't tell whether it starts on boot.",
        )
        .with_detail(error.to_string())
    })
}

/// Registers keefast to start, hidden, when the user logs in, or removes its registration.
#[tauri::command]
#[specta::specta]
pub async fn set_start_on_boot(app: AppHandle, enabled: bool) -> ApiResult<()> {
    autostart::set_enabled(&app, enabled).map_err(|error| {
        let message = if enabled {
            "keefast couldn't set itself to start on boot."
        } else {
            "keefast couldn't stop starting on boot."
        };
        ApiError::new(ErrorKind::Io, message).with_detail(error.to_string())
    })
}

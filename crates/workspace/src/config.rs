//! The app config: machine-local preferences, kept as TOML in the OS config directory. It never
//! holds secrets (ADR 0005).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use keefast_core::{CharacterRecipe, EntryOrder, EntrySort, PassphraseRecipe};

use crate::atomic_file;
use crate::generator::{GeneratorMode, GeneratorSettings};
use crate::storage::VaultLocation;
use crate::window_geometry::WindowGeometry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppConfig {
    /// Vault files opened lately, most recent first.
    pub recent_vaults: Vec<VaultLocation>,
    pub autosave: bool,
    /// Whether browser extensions may reach keefast through its native-messaging host.
    pub browser_integration: bool,
    pub generator: GeneratorSettings,
    /// The Vault file the user last saved a captured login to, offered first next time.
    pub last_login_vault: Option<VaultLocation>,
    /// How long copied usernames and passwords stay on the clipboard; `None` keeps them.
    pub clipboard_clear_after: Option<Duration>,
    /// How long without the user's input before every Vault locks; `None` never locks them.
    pub idle_lock_after: Option<Duration>,
    /// Whether every Vault locks when the OS screen locks or the machine suspends.
    pub lock_on_os_lock: bool,
    /// The Dropbox app keefast connects as, overriding the one it was built with. Not a secret:
    /// keefast connects with PKCE, which needs no client secret.
    pub dropbox_app_key: Option<String>,
    pub theme: ThemeSetting,
    /// Whether the favicons of Entry URLs' sites are downloaded. Off unless the user turns it
    /// on, as keefast makes no network requests they haven't agreed to.
    pub download_favicons: bool,
    pub pane_widths: PaneWidths,
    /// The keys the user gave keefast's shortcuts in Settings, by the shortcut's name in the UI's
    /// `shortcuts.json` ("search"), in place of its default keys.
    pub shortcuts: BTreeMap<String, Vec<String>>,
    /// Whether closing the window hides keefast to the Tray instead of quitting, so the
    /// Companion extension keeps working. Off unless the user turns it on (ADR 0013).
    pub close_to_tray: bool,
    /// Whether keefast checks for updates on its own: `None` until the user is asked, as keefast
    /// makes no network requests they haven't agreed to (ADR 0014).
    pub check_for_updates: Option<bool>,
    /// The Groups the user collapsed in the sidebar, by UUID in hex. A UI preference of this
    /// machine, not the Vault file's `IsExpanded`, so collapsing one isn't an edit to save and
    /// Merge (ADR 0002).
    pub collapsed_groups: BTreeSet<String>,
    /// How the user last sorted the Entry list, kept for the next start.
    pub entry_list: EntryListOrder,
    /// Where the window was and how big, as the user last left it; `None` until then, when it
    /// opens at its default size in the middle of the screen.
    pub window: Option<WindowGeometry>,
    /// Whether the Key file that last unlocked each recent Vault file is remembered, to be
    /// offered again when it is unlocked next. On unless the user turns it off (ADR 0004).
    pub remember_key_files: bool,
    /// The Key file that last unlocked each recent Vault file: where it is, never what it holds.
    /// Kept in the config file with the recent Vault file, and forgotten with it.
    pub key_files: HashMap<VaultLocation, PathBuf>,
    /// The keys of keefast's Global shortcuts, which work in any app. Off until the user sets
    /// them (#212).
    pub global_shortcuts: GlobalShortcuts,
}

/// One of keefast's Global shortcuts: keys that work in any app, even with keefast's window
/// hidden. Neither unlocks a Vault (ADR 0013).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GlobalShortcut {
    /// Shows keefast's window, or hides it when the user is in it.
    ShowHide,
    /// Locks every Vault.
    LockAll,
}

impl GlobalShortcut {
    pub const ALL: [GlobalShortcut; 2] = [Self::ShowHide, Self::LockAll];
}

/// The keys of each Global shortcut ("Ctrl Alt K"), `None` while it is off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalShortcuts {
    pub show_hide: Option<String>,
    pub lock_all: Option<String>,
}

impl GlobalShortcuts {
    pub fn get(&self, shortcut: GlobalShortcut) -> Option<&str> {
        match shortcut {
            GlobalShortcut::ShowHide => self.show_hide.as_deref(),
            GlobalShortcut::LockAll => self.lock_all.as_deref(),
        }
    }

    /// Gives `shortcut` these keys, or turns it off with `None`. Blank keys turn it off.
    pub fn set(&mut self, shortcut: GlobalShortcut, keys: Option<String>) {
        let keys = keys.filter(|keys| !keys.trim().is_empty());
        match shortcut {
            GlobalShortcut::ShowHide => self.show_hide = keys,
            GlobalShortcut::LockAll => self.lock_all = keys,
        }
    }

    /// The Global shortcuts that are on, with their keys.
    pub fn on(&self) -> impl Iterator<Item = (GlobalShortcut, &str)> {
        GlobalShortcut::ALL
            .into_iter()
            .filter_map(|shortcut| Some((shortcut, self.get(shortcut)?)))
    }
}

/// How the Entry list is sorted, and whether it lists a Vault's Entries under Group headings
/// or in one flat list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryListOrder {
    pub order: EntryOrder,
    pub grouped: bool,
}

impl Default for EntryListOrder {
    fn default() -> Self {
        Self {
            order: EntryOrder::default(),
            grouped: true,
        }
    }
}

/// How wide the Vault browser's sidebar and Entry list are, in logical pixels, as the user
/// last dragged them. The Entry detail takes the rest of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneWidths {
    pub sidebar: u32,
    pub entry_list: u32,
}

impl Default for PaneWidths {
    fn default() -> Self {
        Self {
            sidebar: 232,
            entry_list: 360,
        }
    }
}

/// Which colours the app is drawn in: dark, light, or the OS's light/dark setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeSetting {
    /// Follow the OS light/dark setting.
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeSetting {
    pub const ALL: [ThemeSetting; 3] = [Self::System, Self::Dark, Self::Light];

    /// The name the config file keeps it by.
    fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    /// The theme a config file names, KeeWeb's themes from earlier versions read as the nearest
    /// of dark and light. A name this version doesn't know follows the OS.
    fn from_key(key: &str) -> Self {
        match key {
            "dark" | "solarized-dark" | "dark-blue" | "dark-brown" | "terminal"
            | "dark-contrast" => Self::Dark,
            "light" | "solarized-light" | "light-blue" | "light-brown" | "terminal-light"
            | "high-contrast" => Self::Light,
            _ => Self::System,
        }
    }
}

impl AppConfig {
    pub const DEFAULT_CLIPBOARD_CLEAR_AFTER: Duration = Duration::from_secs(30);
    pub const DEFAULT_IDLE_LOCK_AFTER: Duration = Duration::from_secs(15 * 60);
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_vaults: Vec::new(),
            autosave: false,
            browser_integration: false,
            generator: GeneratorSettings::default(),
            last_login_vault: None,
            clipboard_clear_after: Some(Self::DEFAULT_CLIPBOARD_CLEAR_AFTER),
            idle_lock_after: Some(Self::DEFAULT_IDLE_LOCK_AFTER),
            lock_on_os_lock: true,
            dropbox_app_key: None,
            theme: ThemeSetting::System,
            download_favicons: false,
            pane_widths: PaneWidths::default(),
            shortcuts: BTreeMap::new(),
            close_to_tray: false,
            check_for_updates: None,
            collapsed_groups: BTreeSet::new(),
            entry_list: EntryListOrder::default(),
            window: None,
            remember_key_files: true,
            key_files: HashMap::new(),
            global_shortcuts: GlobalShortcuts::default(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("could not access the app config: {0}")]
    Io(#[from] io::Error),
    #[error("the app config is damaged: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("could not write the app config: {0}")]
    Serialize(#[from] toml::ser::Error),
}

/// Loads and saves the app config. Injected into the Workspace.
pub trait ConfigStore: Send + Sync {
    /// The saved config, or the defaults when none has been saved yet.
    fn load(&self) -> Result<AppConfig, ConfigError>;

    fn save(&self, config: &AppConfig) -> Result<(), ConfigError>;
}

/// The app config as a TOML file.
pub struct FileConfigStore {
    path: PathBuf,
}

impl FileConfigStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// `keefast/config.toml` in the OS config directory (`~/.config` on Linux, `%APPDATA%` on
    /// Windows), if the OS has one.
    pub fn in_os_config_dir() -> Option<Self> {
        let dir = dirs::config_dir()?;
        Some(Self::new(dir.join("keefast").join("config.toml")))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ConfigStore for FileConfigStore {
    fn load(&self) -> Result<AppConfig, ConfigError> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(AppConfig::default());
            }
            Err(error) => return Err(error.into()),
        };
        Ok(toml::from_str::<ConfigFile>(&text)?.into())
    }

    fn save(&self, config: &AppConfig) -> Result<(), ConfigError> {
        let text = toml::to_string(&ConfigFile::from(config))?;
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        atomic_file::replace(&self.path, text.as_bytes())?;
        Ok(())
    }
}

/// The config file's layout, kept apart from [`AppConfig`] so the file format stays stable.
/// Recent Vault files are read one by one, so one this version doesn't understand (a Storage
/// provider from a newer version, say) is skipped rather than failing the whole file. Generator
/// settings this version doesn't understand (a new mode, say) don't fail the file either: the
/// generator goes back to its defaults, and a theme it doesn't know follows the OS.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct ConfigFile {
    autosave: bool,
    browser_integration: bool,
    /// 0 keeps copied secrets on the clipboard.
    clipboard_clear_seconds: u64,
    /// 0 never locks the Vaults for inactivity.
    idle_lock_seconds: u64,
    lock_on_os_lock: bool,
    /// `system`, `light` or `dark`.
    theme: String,
    download_favicons: bool,
    /// 0 is the default width.
    sidebar_width: u32,
    entry_list_width: u32,
    recent_vaults: Vec<toml::Value>,
    generator: Option<toml::Value>,
    last_login_vault: Option<toml::Value>,
    dropbox_app_key: Option<String>,
    /// `[shortcuts]`, `search = ["Ctrl J"]`: only those the user changed.
    shortcuts: BTreeMap<String, Vec<String>>,
    close_to_tray: bool,
    /// Left out until the user is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    check_for_updates: Option<bool>,
    /// The UUIDs, in hex, of the Groups collapsed in the sidebar.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    collapsed_groups: BTreeSet<String>,
    /// `title`, `username`, `url`, `created` or `modified`; one this version doesn't know sorts
    /// by title.
    entry_sort: String,
    /// Z to A, oldest first.
    entry_sort_reversed: bool,
    /// Under Group headings, or one flat list.
    entry_list_grouped: bool,
    remember_key_files: bool,
    /// `[window]`, left out until the window has been placed by the user. Read leniently: a
    /// table this version doesn't understand opens the window at its default place.
    #[serde(skip_serializing_if = "Option::is_none")]
    window: Option<toml::Value>,
    /// `[global_shortcuts]`, `show_hide = "Ctrl Alt K"`: left out while every one is off.
    #[serde(skip_serializing_if = "GlobalShortcutsFile::is_empty")]
    global_shortcuts: GlobalShortcutsFile,
}

/// The Global shortcuts' keys: `[global_shortcuts]` with `show_hide` and `lock_all`, each left
/// out while off.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct GlobalShortcutsFile {
    #[serde(skip_serializing_if = "Option::is_none")]
    show_hide: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lock_all: Option<String>,
}

impl GlobalShortcutsFile {
    fn is_empty(&self) -> bool {
        self.show_hide.is_none() && self.lock_all.is_none()
    }
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self::from(&AppConfig::default())
    }
}

/// A Vault file's location, tagged with its Storage provider:
/// `{ provider = "local", path = "/home/me/personal.kdbx" }` or
/// `{ provider = "dropbox", path = "/Vaults/Personal.kdbx" }`. A recent Vault file may also
/// have `key_file = "/media/usb/personal.keyx"`, the Key file that last unlocked it, which
/// versions before it ignore.
#[derive(Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
enum StoredLocation {
    Local { path: String },
    Dropbox { path: String },
}

/// The window's place: `[window]` with `x`, `y`, `width`, `height` and `maximized`.
#[derive(Serialize, Deserialize)]
struct WindowFile {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    #[serde(default)]
    maximized: bool,
}

impl From<ConfigFile> for AppConfig {
    fn from(file: ConfigFile) -> Self {
        let key_files = file
            .recent_vaults
            .iter()
            .filter_map(|recent| {
                let path = recent
                    .get("key_file")?
                    .as_str()
                    .filter(|path| !path.is_empty())?;
                Some((read_location(recent.clone())?, PathBuf::from(path)))
            })
            .collect();
        let mut global_shortcuts = GlobalShortcuts::default();
        global_shortcuts.set(GlobalShortcut::ShowHide, file.global_shortcuts.show_hide);
        global_shortcuts.set(GlobalShortcut::LockAll, file.global_shortcuts.lock_all);
        Self {
            key_files,
            global_shortcuts,
            remember_key_files: file.remember_key_files,
            window: file
                .window
                .and_then(|window| window.try_into::<WindowFile>().ok())
                .filter(|window| window.width > 0 && window.height > 0)
                .map(|window| WindowGeometry {
                    x: window.x,
                    y: window.y,
                    width: window.width,
                    height: window.height,
                    maximized: window.maximized,
                }),
            recent_vaults: file
                .recent_vaults
                .into_iter()
                .filter_map(read_location)
                .collect(),
            autosave: file.autosave,
            browser_integration: file.browser_integration,
            generator: file
                .generator
                .and_then(|generator| generator.try_into::<GeneratorFile>().ok())
                .map(GeneratorSettings::from)
                .unwrap_or_default(),
            last_login_vault: file.last_login_vault.and_then(read_location),
            clipboard_clear_after: wait_from_seconds(file.clipboard_clear_seconds),
            idle_lock_after: wait_from_seconds(file.idle_lock_seconds),
            lock_on_os_lock: file.lock_on_os_lock,
            dropbox_app_key: file.dropbox_app_key.filter(|key| !key.is_empty()),
            theme: ThemeSetting::from_key(&file.theme),
            download_favicons: file.download_favicons,
            pane_widths: PaneWidths {
                sidebar: read_width(file.sidebar_width, PaneWidths::default().sidebar),
                entry_list: read_width(file.entry_list_width, PaneWidths::default().entry_list),
            },
            shortcuts: file.shortcuts,
            close_to_tray: file.close_to_tray,
            check_for_updates: file.check_for_updates,
            collapsed_groups: file.collapsed_groups,
            entry_list: EntryListOrder {
                order: EntryOrder {
                    by: sort_from_key(&file.entry_sort),
                    reversed: file.entry_sort_reversed,
                },
                grouped: file.entry_list_grouped,
            },
        }
    }
}

impl From<&AppConfig> for ConfigFile {
    fn from(config: &AppConfig) -> Self {
        Self {
            autosave: config.autosave,
            browser_integration: config.browser_integration,
            clipboard_clear_seconds: wait_to_seconds(config.clipboard_clear_after),
            idle_lock_seconds: wait_to_seconds(config.idle_lock_after),
            lock_on_os_lock: config.lock_on_os_lock,
            theme: config.theme.key().to_owned(),
            download_favicons: config.download_favicons,
            sidebar_width: config.pane_widths.sidebar,
            entry_list_width: config.pane_widths.entry_list,
            recent_vaults: config
                .recent_vaults
                .iter()
                .filter_map(|location| {
                    let mut recent = write_location(location)?;
                    let key_file = config
                        .key_files
                        .get(location)
                        .and_then(|path| path.to_str());
                    if let (Some(table), Some(key_file)) = (recent.as_table_mut(), key_file) {
                        table.insert("key_file".to_owned(), key_file.into());
                    }
                    Some(recent)
                })
                .collect(),
            generator: toml::Value::try_from(GeneratorFile::from(&config.generator)).ok(),
            last_login_vault: config.last_login_vault.as_ref().and_then(write_location),
            dropbox_app_key: config.dropbox_app_key.clone(),
            shortcuts: config.shortcuts.clone(),
            close_to_tray: config.close_to_tray,
            check_for_updates: config.check_for_updates,
            collapsed_groups: config.collapsed_groups.clone(),
            entry_sort: sort_key(config.entry_list.order.by).to_owned(),
            entry_sort_reversed: config.entry_list.order.reversed,
            entry_list_grouped: config.entry_list.grouped,
            remember_key_files: config.remember_key_files,
            global_shortcuts: GlobalShortcutsFile {
                show_hide: config.global_shortcuts.show_hide.clone(),
                lock_all: config.global_shortcuts.lock_all.clone(),
            },
            window: config.window.and_then(|window| {
                toml::Value::try_from(WindowFile {
                    x: window.x,
                    y: window.y,
                    width: window.width,
                    height: window.height,
                    maximized: window.maximized,
                })
                .ok()
            }),
        }
    }
}

/// The generator settings: `[generator]` with `mode = "characters"` or `"passphrase"` and the
/// settings of both modes. A setting left out is the default.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct GeneratorFile {
    mode: GeneratorModeFile,
    length: u32,
    lowercase: bool,
    uppercase: bool,
    digits: bool,
    symbols: bool,
    exclude_lookalikes: bool,
    /// More characters to leave out, such as symbols sites refuse.
    exclude: String,
    words: u32,
    separator: String,
    capitalize: bool,
    digit: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum GeneratorModeFile {
    Characters,
    Passphrase,
}

impl Default for GeneratorFile {
    fn default() -> Self {
        Self::from(&GeneratorSettings::default())
    }
}

impl From<GeneratorFile> for GeneratorSettings {
    fn from(file: GeneratorFile) -> Self {
        Self {
            mode: match file.mode {
                GeneratorModeFile::Characters => GeneratorMode::Characters,
                GeneratorModeFile::Passphrase => GeneratorMode::Passphrase,
            },
            characters: CharacterRecipe {
                length: file.length,
                lowercase: file.lowercase,
                uppercase: file.uppercase,
                digits: file.digits,
                symbols: file.symbols,
                exclude_lookalikes: file.exclude_lookalikes,
                exclude: file.exclude,
            },
            passphrase: PassphraseRecipe {
                words: file.words,
                separator: file.separator,
                capitalize: file.capitalize,
                digit: file.digit,
            },
        }
    }
}

impl From<&GeneratorSettings> for GeneratorFile {
    fn from(settings: &GeneratorSettings) -> Self {
        let CharacterRecipe {
            length,
            lowercase,
            uppercase,
            digits,
            symbols,
            exclude_lookalikes,
            ref exclude,
        } = settings.characters;
        Self {
            mode: match settings.mode {
                GeneratorMode::Characters => GeneratorModeFile::Characters,
                GeneratorMode::Passphrase => GeneratorModeFile::Passphrase,
            },
            length,
            lowercase,
            uppercase,
            digits,
            symbols,
            exclude_lookalikes,
            exclude: exclude.clone(),
            words: settings.passphrase.words,
            separator: settings.passphrase.separator.clone(),
            capitalize: settings.passphrase.capitalize,
            digit: settings.passphrase.digit,
        }
    }
}

/// A wait in whole seconds, where 0 is never.
fn wait_from_seconds(seconds: u64) -> Option<Duration> {
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// A wait as whole seconds, where 0 is never, so a wait under a second is kept as one.
fn wait_to_seconds(wait: Option<Duration>) -> u64 {
    wait.map_or(0, |wait| wait.as_secs().max(1))
}

/// The name the config file keeps an Entry list sort by.
fn sort_key(sort: EntrySort) -> &'static str {
    match sort {
        EntrySort::Title => "title",
        EntrySort::Username => "username",
        EntrySort::Url => "url",
        EntrySort::Created => "created",
        EntrySort::Modified => "modified",
    }
}

fn sort_from_key(key: &str) -> EntrySort {
    match key {
        "username" => EntrySort::Username,
        "url" => EntrySort::Url,
        "created" => EntrySort::Created,
        "modified" => EntrySort::Modified,
        _ => EntrySort::Title,
    }
}

/// A pane width from the file, where 0 is the default.
fn read_width(width: u32, default: u32) -> u32 {
    if width > 0 { width } else { default }
}

fn read_location(value: toml::Value) -> Option<VaultLocation> {
    match value.try_into().ok()? {
        StoredLocation::Local { path } => Some(VaultLocation::Local(path.into())),
        StoredLocation::Dropbox { path } => Some(VaultLocation::Dropbox(path)),
    }
}

/// TOML only holds Unicode, so a path that isn't valid Unicode is not remembered.
fn write_location(location: &VaultLocation) -> Option<toml::Value> {
    let recent = match location {
        VaultLocation::Local(path) => StoredLocation::Local {
            path: path.to_str()?.to_owned(),
        },
        VaultLocation::Dropbox(path) => StoredLocation::Dropbox { path: path.clone() },
    };
    toml::Value::try_from(recent).ok()
}

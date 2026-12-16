//! Registering keefast's native-messaging host with Chromium-family and Firefox-family browsers,
//! so the Companion extension can start it.
//!
//! keefast registers under the KeePassXC-Browser extension's host name, so both keefast's own
//! Companion extension and the stock KeePassXC-Browser extension talk to keefast (ADR 0003).
//! That takes the place of a KeePassXC host registered for the same browsers. On Linux, a
//! Firefox-family browser installed as a Snap or a Flatpak is registered too, as it starts the
//! host outside its sandbox through a desktop service; a Chromium-family one is not, as it can
//! only start the host inside its sandbox, where the host can't reach keefast
//! (docs/browser-integration.md).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::atomic_file;

/// The native-messaging host name the KeePassXC-Browser extension connects to.
pub const HOST_NAME: &str = "org.keepassxc.keepassxc_browser";

/// The Chromium extensions that may start the host: the Companion extension, whose ID comes from
/// the `key` in `extension/wxt.config.ts`, and the KeePassXC-Browser extension, from the Chrome
/// Web Store and from Microsoft Edge Add-ons.
pub const ALLOWED_ORIGINS: [&str; 3] = [
    "chrome-extension://bkiokobpjgbpobldhnlmkdcncioighof/",
    "chrome-extension://oboonakemofpalcgghocfoadofidjkkk/",
    "chrome-extension://pdffhmdngciaglkoonimfcmckehcpafo/",
];

/// The Firefox extensions that may start the host: the Companion extension, whose ID is the
/// `gecko.id` in `extension/wxt.config.ts`, and the KeePassXC-Browser extension from Firefox
/// Add-ons.
pub const ALLOWED_EXTENSIONS: [&str; 2] = [
    "keefast-companion@arthur-er.github.io",
    "keepassxc-browser@keepassxc.org",
];

/// The native host's executable name, without the platform's extension.
pub const HOST_BINARY: &str = "keefast-native-host";

/// Registers and unregisters keefast's native host. Injected into the Workspace.
pub trait BrowserHosts: Send + Sync {
    /// Registers the host with every supported browser that is installed, and says which.
    fn install(&self) -> io::Result<Vec<Browser>>;

    /// Removes keefast's registrations, leaving any other program's alone.
    fn uninstall(&self) -> io::Result<()>;
}

/// The two kinds of native-messaging manifest: Chromium-family browsers allow extensions by
/// origin (`allowed_origins`), Firefox-family browsers by ID (`allowed_extensions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestFormat {
    Chromium,
    Firefox,
}

impl ManifestFormat {
    /// The manifest's file name in keefast's data directory on Windows, where both kinds sit side
    /// by side. On Linux every manifest is `<HOST_NAME>.json`, in each browser's own directory.
    pub fn windows_file_name(self) -> String {
        match self {
            ManifestFormat::Chromium => format!("{HOST_NAME}.json"),
            ManifestFormat::Firefox => format!("{HOST_NAME}_firefox.json"),
        }
    }
}

/// One way a browser may be installed on Linux: the directory it makes when it first runs, and
/// the manifest it then reads keefast's host from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxInstall {
    pub dir: PathBuf,
    pub manifest: PathBuf,
}

/// The browsers keefast integrates with. Ungoogled Chromium keeps Chromium's directory and
/// registry key, so it is registered, and named, as Chromium.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Chrome,
    Chromium,
    Brave,
    Edge,
    Vivaldi,
    Opera,
    Firefox,
    LibreWolf,
    Floorp,
    Zen,
}

impl Browser {
    pub const ALL: [Browser; 10] = [
        Browser::Chrome,
        Browser::Chromium,
        Browser::Brave,
        Browser::Edge,
        Browser::Vivaldi,
        Browser::Opera,
        Browser::Firefox,
        Browser::LibreWolf,
        Browser::Floorp,
        Browser::Zen,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Browser::Chrome => "Chrome",
            Browser::Chromium => "Chromium",
            Browser::Brave => "Brave",
            Browser::Edge => "Edge",
            Browser::Vivaldi => "Vivaldi",
            Browser::Opera => "Opera",
            Browser::Firefox => "Firefox",
            Browser::LibreWolf => "LibreWolf",
            Browser::Floorp => "Floorp",
            Browser::Zen => "Zen",
        }
    }

    /// The kind of manifest the browser reads.
    pub fn manifest_format(self) -> ManifestFormat {
        match self {
            Browser::Chrome
            | Browser::Chromium
            | Browser::Brave
            | Browser::Edge
            | Browser::Vivaldi
            | Browser::Opera => ManifestFormat::Chromium,
            Browser::Firefox | Browser::LibreWolf | Browser::Floorp | Browser::Zen => {
                ManifestFormat::Firefox
            }
        }
    }

    /// The ways the browser may be installed on Linux, given the user's config directory
    /// (`XDG_CONFIG_HOME`) and home directory. Firefox-family browsers keep theirs under the home
    /// directory, so without one there are none.
    pub fn linux_installs(self, config: &Path, home: Option<&Path>) -> Vec<LinuxInstall> {
        let file = format!("{HOST_NAME}.json");
        let chromium = |dir: &str| config.join(dir).join("NativeMessagingHosts").join(&file);
        let own = |dir: &str| LinuxInstall {
            dir: config.join(dir),
            manifest: chromium(dir),
        };
        match self {
            Browser::Chrome => return vec![own("google-chrome")],
            Browser::Chromium => return vec![own("chromium")],
            Browser::Brave => return vec![own("BraveSoftware/Brave-Browser")],
            Browser::Edge => return vec![own("microsoft-edge")],
            Browser::Vivaldi => return vec![own("vivaldi")],
            // Opera reads Chrome's manifests rather than keeping its own.
            Browser::Opera => {
                return vec![LinuxInstall {
                    dir: config.join("opera"),
                    manifest: chromium("google-chrome"),
                }];
            }
            Browser::Firefox | Browser::LibreWolf | Browser::Floorp | Browser::Zen => {}
        }
        let Some(home) = home else {
            return Vec::new();
        };
        // Firefox reads the user's manifests from `~/.mozilla`, even once its profiles are in
        // `XDG_CONFIG_HOME`, and so do Floorp and Zen. LibreWolf reads its own directory first.
        let mozilla = home.join(".mozilla/native-messaging-hosts").join(&file);
        let librewolf = home.join(".librewolf/native-messaging-hosts").join(&file);
        let (dirs, manifest, flatpak) = match self {
            // The Snap is Ubuntu's, which starts the host through its desktop portal, outside the
            // sandbox, from the manifests in `~/.mozilla`.
            Browser::Firefox => (
                vec![
                    home.join(".mozilla/firefox"),
                    config.join("mozilla/firefox"),
                    home.join("snap/firefox"),
                ],
                &mozilla,
                "org.mozilla.firefox",
            ),
            Browser::LibreWolf => (
                vec![home.join(".librewolf"), config.join("librewolf")],
                &librewolf,
                "io.gitlab.librewolf-community",
            ),
            Browser::Floorp => (vec![home.join(".floorp")], &mozilla, "one.ablaze.floorp"),
            Browser::Zen => (vec![home.join(".zen")], &mozilla, "app.zen_browser.zen"),
            _ => return Vec::new(),
        };
        let mut installs: Vec<LinuxInstall> = dirs
            .into_iter()
            .map(|dir| LinuxInstall {
                dir,
                manifest: manifest.clone(),
            })
            .collect();
        // A Flatpak asks Flatpak's native-messaging proxy to start the host outside the sandbox,
        // and the proxy reads only Mozilla's directory.
        installs.push(LinuxInstall {
            dir: home.join(".var/app").join(flatpak),
            manifest: mozilla.clone(),
        });
        installs
    }

    /// The registry keys, under `HKEY_CURRENT_USER` or `HKEY_LOCAL_MACHINE`, that the browser or
    /// its installer makes on Windows, so that one of them exists once it is installed.
    pub fn windows_registry_keys(self) -> &'static [&'static str] {
        match self {
            Browser::Chrome => &[r"Software\Google\Chrome"],
            Browser::Chromium => &[r"Software\Chromium"],
            Browser::Brave => &[r"Software\BraveSoftware\Brave-Browser"],
            Browser::Edge => &[r"Software\Microsoft\Edge"],
            Browser::Vivaldi => &[r"Software\Vivaldi"],
            Browser::Opera => &[r"Software\Opera Software"],
            // Firefox's installer, then Firefox itself as it starts.
            Browser::Firefox => &[
                r"Software\Mozilla\Mozilla Firefox",
                r"Software\Mozilla\Firefox",
            ],
            Browser::LibreWolf => &[r"Software\Clients\StartMenuInternet\LibreWolf"],
            // Their installers are Firefox's, under their own names.
            Browser::Floorp => &[r"Software\Mozilla\Ablaze Floorp"],
            Browser::Zen => &[r"Software\Mozilla\Zen Browser"],
        }
    }

    /// The registry keys, under `HKEY_CURRENT_USER`, the browser may look up native hosts in on
    /// Windows. Brave and Vivaldi have read Chrome's, so keefast registers in both, as KeePassXC
    /// registers them in Chrome's; Opera reads only Chrome's. Every Firefox-family browser reads
    /// Mozilla's.
    pub fn windows_host_keys(self) -> Vec<String> {
        const CHROME: &str = r"Software\Google\Chrome\NativeMessagingHosts";
        match self {
            Browser::Chrome | Browser::Opera => vec![CHROME.to_owned()],
            Browser::Chromium => vec![r"Software\Chromium\NativeMessagingHosts".to_owned()],
            Browser::Edge => vec![r"Software\Microsoft\Edge\NativeMessagingHosts".to_owned()],
            Browser::Brave | Browser::Vivaldi => vec![
                format!(r"{}\NativeMessagingHosts", self.windows_registry_keys()[0]),
                CHROME.to_owned(),
            ],
            Browser::Firefox | Browser::LibreWolf | Browser::Floorp | Browser::Zen => {
                vec![r"Software\Mozilla\NativeMessagingHosts".to_owned()]
            }
        }
    }
}

/// Whether a browser's directory, or registry key, holding `entries` shows the browser has run:
/// it does unless all it holds is native-messaging manifests, which keefast may have put there for
/// another browser, as it registers Opera in Chrome's (and on Windows, Brave and Vivaldi too).
pub fn shows_a_browser_ran(entries: impl IntoIterator<Item = String>) -> bool {
    let mut empty = true;
    for entry in entries {
        let manifests = entry.eq_ignore_ascii_case("NativeMessagingHosts")
            || entry.eq_ignore_ascii_case("native-messaging-hosts");
        if !manifests {
            return true;
        }
        empty = false;
    }
    empty
}

/// Native-messaging host manifests as the browsers look for them: in each browser's directory on
/// Linux; in keefast's own directory, pointed to from each browser's registry key, on Windows.
pub struct NativeMessagingHosts {
    host_binary: PathBuf,
    /// Where the host is shipped, when that place doesn't last: it is copied to `host_binary`
    /// whenever the host is registered. Only AppImages need it.
    #[cfg_attr(windows, allow(dead_code))]
    host_source: Option<PathBuf>,
    /// The user's config directory on Linux; keefast's data directory on Windows.
    dir: PathBuf,
    /// The user's home directory on Linux, where Firefox-family browsers, Snaps and Flatpaks keep
    /// theirs.
    #[cfg_attr(windows, allow(dead_code))]
    home: Option<PathBuf>,
}

impl NativeMessagingHosts {
    pub fn new(host_binary: PathBuf, dir: PathBuf) -> Self {
        Self {
            host_binary,
            host_source: None,
            dir,
            home: None,
        }
    }

    /// Registers with the browsers kept in `home` on Linux as well: Firefox-family browsers, and
    /// those installed as a Snap or a Flatpak.
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// Copies the host from `source` to where the manifests point each time it is registered,
    /// for a host shipped somewhere the browsers can't rely on.
    pub fn copying_host_from(mut self, source: PathBuf) -> Self {
        self.host_source = Some(source);
        self
    }

    /// For the current user, with the native host installed next to the running app.
    pub fn for_current_user() -> Option<Self> {
        let app = std::env::current_exe().ok()?;
        let host = app
            .with_file_name(HOST_BINARY)
            .with_extension(std::env::consts::EXE_EXTENSION);
        #[cfg(windows)]
        let hosts = Self::new(host, dirs::data_dir()?.join("keefast"));
        #[cfg(not(windows))]
        let hosts = Self::for_linux_user(&app, host)?;
        Some(hosts)
    }

    #[cfg(not(windows))]
    fn for_linux_user(app: &Path, host: PathBuf) -> Option<Self> {
        let (config, home) = (dirs::config_dir()?, dirs::home_dir()?);
        // An AppImage is mounted somewhere new each run, so the browsers start a copy of its
        // host kept in keefast's data directory, refreshed whenever keefast registers it.
        if let Some(mount) = std::env::var_os("APPDIR")
            && app.starts_with(mount)
        {
            let copy = dirs::data_dir()?.join("keefast").join(HOST_BINARY);
            let hosts = Self::new(copy, config).copying_host_from(host);
            return Some(hosts.with_home(home));
        }
        Some(Self::new(host, config).with_home(home))
    }

    /// Puts the host where the manifests point, if it is shipped somewhere else.
    #[cfg(not(windows))]
    fn copy_host(&self) -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        let Some(source) = &self.host_source else {
            return Ok(());
        };
        fs::create_dir_all(
            self.host_binary
                .parent()
                .expect("the host is in a directory"),
        )?;
        atomic_file::replace(&self.host_binary, &fs::read(source)?)?;
        fs::set_permissions(&self.host_binary, fs::Permissions::from_mode(0o755))
    }

    /// The manifest that tells a browser how to start keefast's native host, in the browser's
    /// `format`.
    pub fn manifest(&self, format: ManifestFormat) -> String {
        let mut manifest = json!({
            "name": HOST_NAME,
            "description": "keefast browser integration",
            "path": self.host_binary,
            "type": "stdio",
        });
        match format {
            ManifestFormat::Chromium => manifest["allowed_origins"] = json!(ALLOWED_ORIGINS),
            ManifestFormat::Firefox => manifest["allowed_extensions"] = json!(ALLOWED_EXTENSIONS),
        }
        serde_json::to_string_pretty(&manifest).expect("JSON values serialise")
    }

    /// Where the manifest in `format` is kept on Windows, for the registry to point to.
    pub fn windows_manifest_path(&self, format: ManifestFormat) -> PathBuf {
        self.dir.join(format.windows_file_name())
    }

    /// Every way each browser may be installed on Linux.
    #[cfg(not(windows))]
    fn linux_installs(&self) -> impl Iterator<Item = (Browser, LinuxInstall)> + '_ {
        Browser::ALL.into_iter().flat_map(|browser| {
            browser
                .linux_installs(&self.dir, self.home.as_deref())
                .into_iter()
                .map(move |install| (browser, install))
        })
    }
}

/// Whether the manifest at `path` starts keefast's native host, wherever it is installed.
fn is_keefast_manifest(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    manifest["path"]
        .as_str()
        .and_then(|host| Path::new(host).file_stem())
        .is_some_and(|stem| stem == HOST_BINARY)
}

/// Whether a browser that makes `dir` when it first runs has run.
#[cfg(not(windows))]
fn has_run(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    shows_a_browser_ran(
        entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned()),
    )
}

#[cfg(not(windows))]
impl BrowserHosts for NativeMessagingHosts {
    /// Writes the manifest for every browser that has run, once into each directory it reads.
    fn install(&self) -> io::Result<Vec<Browser>> {
        self.copy_host()?;
        let mut installed = Vec::new();
        let mut written = BTreeSet::new();
        for (browser, install) in self.linux_installs() {
            if !has_run(&install.dir) {
                continue;
            }
            if written.insert(install.manifest.clone()) {
                let path = &install.manifest;
                fs::create_dir_all(path.parent().expect("manifests are in a directory"))?;
                let manifest = self.manifest(browser.manifest_format());
                atomic_file::replace(path, manifest.as_bytes())?;
            }
            if !installed.contains(&browser) {
                installed.push(browser);
            }
        }
        Ok(installed)
    }

    fn uninstall(&self) -> io::Result<()> {
        let manifests: BTreeSet<PathBuf> = self
            .linux_installs()
            .map(|(_, install)| install.manifest)
            .collect();
        for path in manifests {
            if is_keefast_manifest(&path) {
                fs::remove_file(&path)?;
            }
        }
        if self.host_source.is_some() {
            match fs::remove_file(&self.host_binary) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
impl BrowserHosts for NativeMessagingHosts {
    /// Writes each kind of manifest once and points the registry keys of every browser that is
    /// installed to it.
    fn install(&self) -> io::Result<Vec<Browser>> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

        let user = RegKey::predef(HKEY_CURRENT_USER);
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        let has_run = |key: &str| {
            [&user, &machine].into_iter().any(|hive| {
                hive.open_subkey(key).is_ok_and(|key| {
                    let values = key.enum_values().flatten().map(|(name, _)| name);
                    shows_a_browser_ran(key.enum_keys().flatten().chain(values))
                })
            })
        };
        let installed: Vec<Browser> = Browser::ALL
            .into_iter()
            .filter(|browser| {
                browser
                    .windows_registry_keys()
                    .iter()
                    .any(|&key| has_run(key))
            })
            .collect();
        let mut written = BTreeSet::new();
        for browser in &installed {
            let format = browser.manifest_format();
            let path = self.windows_manifest_path(format);
            if written.insert(format.windows_file_name()) {
                fs::create_dir_all(&self.dir)?;
                atomic_file::replace(&path, self.manifest(format).as_bytes())?;
            }
            for key in browser.windows_host_keys() {
                let (key, _) = user.create_subkey(format!(r"{key}\{HOST_NAME}"))?;
                key.set_value("", &path.as_os_str())?;
            }
        }
        Ok(installed)
    }

    fn uninstall(&self) -> io::Result<()> {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;

        let user = RegKey::predef(HKEY_CURRENT_USER);
        let keys: BTreeSet<String> = Browser::ALL
            .iter()
            .flat_map(|browser| browser.windows_host_keys())
            .collect();
        for key in keys {
            let key = format!(r"{key}\{HOST_NAME}");
            let Ok(registered) = user.open_subkey(&key) else {
                continue;
            };
            let manifest: String = registered.get_value("").unwrap_or_default();
            if is_keefast_manifest(Path::new(&manifest)) {
                user.delete_subkey_all(&key)?;
            }
        }
        for format in [ManifestFormat::Chromium, ManifestFormat::Firefox] {
            match fs::remove_file(self.windows_manifest_path(format)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }
}

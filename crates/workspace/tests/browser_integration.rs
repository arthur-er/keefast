//! Turning browser integration on and off: the native host's registration with the browsers,
//! and the setting remembered in the app config.

mod support;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use keefast_workspace::{
    ALLOWED_EXTENSIONS, ALLOWED_ORIGINS, AppConfig, Browser, ConfigStore, HOST_NAME,
    ManifestFormat, NativeMessagingHosts, Workspace, shows_a_browser_ran,
};
use serde_json::{Value, json};
use support::{FakeBrowserHosts, FakeConfigStore, FakeStorage};

fn workspace(config: Arc<FakeConfigStore>, hosts: Arc<FakeBrowserHosts>) -> Workspace {
    Workspace::new(Arc::new(FakeStorage::default()))
        .with_config(config)
        .with_browser_hosts(hosts)
}

#[test]
fn browser_integration_is_off_until_turned_on() {
    let hosts = Arc::new(FakeBrowserHosts::default());
    let workspace = workspace(Arc::default(), hosts.clone());

    assert!(!workspace.browser_integration());
    assert_eq!(hosts.installs(), 0);
    assert!(workspace.browser_hosts_status().is_none());
}

#[test]
fn turning_it_on_registers_the_host_and_is_remembered() {
    let config = Arc::new(FakeConfigStore::default());
    let hosts = Arc::new(FakeBrowserHosts::default());
    let mut workspace = workspace(config.clone(), hosts.clone());

    workspace.set_browser_integration(true);

    assert!(workspace.browser_integration());
    assert_eq!(hosts.installs(), 1);
    let browsers = workspace.browser_hosts_status().unwrap().as_ref().unwrap();
    assert_eq!(browsers, &[Browser::Chromium, Browser::Brave]);
    assert!(config.saved().unwrap().browser_integration);
}

#[test]
fn turning_it_off_unregisters_the_host() {
    let config = Arc::new(FakeConfigStore::default());
    let hosts = Arc::new(FakeBrowserHosts::default());
    let mut workspace = workspace(config.clone(), hosts.clone());
    workspace.set_browser_integration(true);

    workspace.set_browser_integration(false);

    assert!(!workspace.browser_integration());
    assert_eq!(hosts.uninstalls(), 1);
    assert!(!config.saved().unwrap().browser_integration);
}

#[test]
fn when_on_the_host_is_registered_again_at_startup() {
    let config = Arc::new(FakeConfigStore::holding(AppConfig {
        browser_integration: true,
        ..AppConfig::default()
    }));
    let hosts = Arc::new(FakeBrowserHosts::default());

    let workspace = workspace(config, hosts.clone());

    assert!(workspace.browser_integration());
    assert_eq!(hosts.installs(), 1);
}

#[test]
fn a_failed_registration_is_reported() {
    let hosts = Arc::new(FakeBrowserHosts::default());
    hosts.fail(true);
    let mut workspace = workspace(Arc::default(), hosts);

    workspace.set_browser_integration(true);

    assert!(workspace.browser_hosts_status().unwrap().is_err());
    assert!(workspace.browser_integration());
}

#[test]
fn the_setting_survives_in_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = keefast_workspace::FileConfigStore::new(dir.path().join("config.toml"));
    store
        .save(&AppConfig {
            browser_integration: true,
            ..AppConfig::default()
        })
        .unwrap();

    assert!(store.load().unwrap().browser_integration);
    let text = fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert!(text.contains("browser_integration = true"));
}

#[test]
fn on_windows_brave_and_vivaldi_are_also_registered_where_chrome_looks() {
    assert_eq!(
        Browser::Brave.windows_host_keys(),
        [
            r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
            r"Software\Google\Chrome\NativeMessagingHosts",
        ]
    );
    assert_eq!(
        Browser::Edge.windows_host_keys(),
        [r"Software\Microsoft\Edge\NativeMessagingHosts"]
    );
}

#[test]
fn on_windows_opera_is_registered_where_chrome_looks() {
    assert_eq!(
        Browser::Opera.windows_host_keys(),
        [r"Software\Google\Chrome\NativeMessagingHosts"]
    );
    assert_eq!(
        Browser::Opera.windows_registry_keys(),
        [r"Software\Opera Software"]
    );
}

#[test]
fn on_windows_every_firefox_family_browser_is_registered_where_mozilla_looks() {
    for browser in [
        Browser::Firefox,
        Browser::LibreWolf,
        Browser::Floorp,
        Browser::Zen,
    ] {
        assert_eq!(
            browser.windows_host_keys(),
            [r"Software\Mozilla\NativeMessagingHosts"],
            "{browser:?}"
        );
        assert_eq!(browser.manifest_format(), ManifestFormat::Firefox);
    }
}

#[test]
fn on_windows_firefox_family_browsers_are_found_by_their_installers_keys() {
    assert_eq!(
        Browser::Firefox.windows_registry_keys(),
        [
            r"Software\Mozilla\Mozilla Firefox",
            r"Software\Mozilla\Firefox"
        ]
    );
    assert_eq!(
        Browser::LibreWolf.windows_registry_keys(),
        [r"Software\Clients\StartMenuInternet\LibreWolf"]
    );
    assert_eq!(
        Browser::Floorp.windows_registry_keys(),
        [r"Software\Mozilla\Ablaze Floorp"]
    );
    assert_eq!(
        Browser::Zen.windows_registry_keys(),
        [r"Software\Mozilla\Zen Browser"]
    );
}

#[test]
fn on_windows_each_kind_of_manifest_has_a_file_of_its_own() {
    let hosts = NativeMessagingHosts::new(
        r"C:\keefast\keefast-native-host.exe".into(),
        "keefast-data".into(),
    );

    assert_eq!(
        hosts.windows_manifest_path(ManifestFormat::Chromium),
        Path::new("keefast-data/org.keepassxc.keepassxc_browser.json")
    );
    assert_eq!(
        hosts.windows_manifest_path(ManifestFormat::Firefox),
        Path::new("keefast-data/org.keepassxc.keepassxc_browser_firefox.json")
    );
}

#[test]
fn a_browsers_key_or_directory_holding_only_native_hosts_shows_no_browser() {
    let names = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.to_string())
            .collect::<Vec<_>>()
    };

    // Brave registered in Chrome's key, or Opera in Chrome's directory, made them.
    assert!(!shows_a_browser_ran(names(&["NativeMessagingHosts"])));
    assert!(!shows_a_browser_ran(names(&["native-messaging-hosts"])));
    assert!(shows_a_browser_ran(names(&[
        "NativeMessagingHosts",
        "BLBeacon"
    ])));
    assert!(shows_a_browser_ran(names(&[
        "Local State",
        "NativeMessagingHosts"
    ])));
}

#[test]
fn firefox_family_browsers_allow_the_companion_extension_by_its_id() {
    let hosts = NativeMessagingHosts::new("/opt/keefast/keefast-native-host".into(), "".into());

    let firefox: Value = serde_json::from_str(&hosts.manifest(ManifestFormat::Firefox)).unwrap();
    let chromium: Value = serde_json::from_str(&hosts.manifest(ManifestFormat::Chromium)).unwrap();

    assert_eq!(firefox["name"], HOST_NAME);
    assert_eq!(firefox["path"], "/opt/keefast/keefast-native-host");
    assert_eq!(firefox["type"], "stdio");
    assert_eq!(firefox["allowed_extensions"], json!(ALLOWED_EXTENSIONS));
    assert!(firefox.get("allowed_origins").is_none());
    assert_eq!(chromium["allowed_origins"], json!(ALLOWED_ORIGINS));
    assert!(chromium.get("allowed_extensions").is_none());
    assert!(ALLOWED_EXTENSIONS.contains(&"keepassxc-browser@keepassxc.org"));
}

#[cfg(not(windows))]
mod linux {
    use std::path::PathBuf;

    use keefast_workspace::BrowserHosts;

    use super::*;

    const HOST: &str = "/opt/keefast/bin/keefast-native-host";

    fn manifest_at(config: &Path, browser_dir: &str) -> PathBuf {
        config
            .join(browser_dir)
            .join("NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json"))
    }

    #[test]
    fn manifests_are_written_for_the_browsers_that_are_installed() {
        let config = tempfile::tempdir().unwrap();
        fs::create_dir_all(config.path().join("chromium")).unwrap();
        fs::create_dir_all(config.path().join("BraveSoftware/Brave-Browser")).unwrap();
        let hosts = NativeMessagingHosts::new(HOST.into(), config.path().into());

        let installed = hosts.install().unwrap();

        assert_eq!(installed, [Browser::Chromium, Browser::Brave]);
        let text = fs::read_to_string(manifest_at(config.path(), "chromium")).unwrap();
        let manifest: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(manifest["name"], "org.keepassxc.keepassxc_browser");
        assert_eq!(manifest["path"], HOST);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(
            manifest["allowed_origins"],
            serde_json::json!(ALLOWED_ORIGINS)
        );
        assert!(manifest_at(config.path(), "BraveSoftware/Brave-Browser").exists());
        assert!(!config.path().join("google-chrome").exists());
    }

    #[test]
    fn every_supported_browser_is_found_where_it_keeps_its_profile() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        for browser in Browser::ALL {
            let install = &browser.linux_installs(&config, Some(home.path()))[0];
            fs::create_dir_all(&install.dir).unwrap();
        }
        let hosts =
            NativeMessagingHosts::new(HOST.into(), config.clone()).with_home(home.path().into());

        assert_eq!(hosts.install().unwrap(), Browser::ALL);
        for dir in [
            "google-chrome",
            "chromium",
            "BraveSoftware/Brave-Browser",
            "microsoft-edge",
            "vivaldi",
        ] {
            assert!(manifest_at(&config, dir).exists(), "{dir}");
        }
        assert!(mozilla_manifest(home.path()).exists());
        assert!(
            home.path()
                .join(".librewolf/native-messaging-hosts")
                .join(format!("{HOST_NAME}.json"))
                .exists()
        );
    }

    #[test]
    fn uninstalling_removes_keefasts_manifests_only() {
        let config = tempfile::tempdir().unwrap();
        fs::create_dir_all(config.path().join("chromium")).unwrap();
        fs::create_dir_all(config.path().join("vivaldi")).unwrap();
        // keefast was installed somewhere else before.
        let old = NativeMessagingHosts::new(
            "/nix/store/old/bin/keefast-native-host".into(),
            config.path().into(),
        );
        old.install().unwrap();
        // Then KeePassXC registered its own host for Vivaldi.
        let keepassxc = manifest_at(config.path(), "vivaldi");
        fs::write(
            &keepassxc,
            r#"{"name": "org.keepassxc.keepassxc_browser", "path": "/usr/bin/keepassxc-proxy"}"#,
        )
        .unwrap();
        let hosts = NativeMessagingHosts::new(HOST.into(), config.path().into());

        hosts.uninstall().unwrap();

        assert!(!manifest_at(config.path(), "chromium").exists());
        assert!(keepassxc.exists());
    }

    #[test]
    fn a_host_in_a_transient_place_is_copied_where_the_manifests_point() {
        use std::os::unix::fs::PermissionsExt;

        let config = tempfile::tempdir().unwrap();
        fs::create_dir_all(config.path().join("chromium")).unwrap();
        // The host inside an AppImage, mounted somewhere new each run.
        let mount = tempfile::tempdir().unwrap();
        let bundled = mount.path().join("keefast-native-host");
        fs::write(&bundled, "the host").unwrap();
        let data = tempfile::tempdir().unwrap();
        let staged = data.path().join("keefast/keefast-native-host");
        let hosts = NativeMessagingHosts::new(staged.clone(), config.path().into())
            .copying_host_from(bundled.clone());

        hosts.install().unwrap();

        assert_eq!(fs::read_to_string(&staged).unwrap(), "the host");
        let mode = fs::metadata(&staged).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the copy is executable");
        let text = fs::read_to_string(manifest_at(config.path(), "chromium")).unwrap();
        let manifest: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(manifest["path"], staged.to_str().unwrap());

        // A newer AppImage replaces the copy when it registers again.
        fs::write(&bundled, "the newer host").unwrap();
        hosts.install().unwrap();
        assert_eq!(fs::read_to_string(&staged).unwrap(), "the newer host");

        hosts.uninstall().unwrap();

        assert!(!staged.exists());
        assert!(!manifest_at(config.path(), "chromium").exists());
    }

    #[test]
    fn an_installed_host_is_left_alone_on_uninstall() {
        let config = tempfile::tempdir().unwrap();
        fs::create_dir_all(config.path().join("chromium")).unwrap();
        let bin = tempfile::tempdir().unwrap();
        let host = bin.path().join("keefast-native-host");
        fs::write(&host, "the host").unwrap();
        let hosts = NativeMessagingHosts::new(host.clone(), config.path().into());

        hosts.install().unwrap();
        hosts.uninstall().unwrap();

        assert!(host.exists());
    }

    fn mozilla_manifest(home: &Path) -> PathBuf {
        home.join(".mozilla/native-messaging-hosts")
            .join(format!("{HOST_NAME}.json"))
    }

    /// A home directory, with its config directory in it, and keefast's native host for it.
    fn home() -> (tempfile::TempDir, PathBuf, NativeMessagingHosts) {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".config");
        fs::create_dir_all(&config).unwrap();
        let hosts =
            NativeMessagingHosts::new(HOST.into(), config.clone()).with_home(home.path().into());
        (home, config, hosts)
    }

    fn read_manifest(path: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn firefox_reads_a_manifest_that_allows_extensions_by_id() {
        let (home, _config, hosts) = home();
        fs::create_dir_all(home.path().join(".mozilla/firefox")).unwrap();

        let installed = hosts.install().unwrap();

        assert_eq!(installed, [Browser::Firefox]);
        let manifest = read_manifest(&mozilla_manifest(home.path()));
        assert_eq!(manifest["name"], HOST_NAME);
        assert_eq!(manifest["path"], HOST);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(manifest["allowed_extensions"], json!(ALLOWED_EXTENSIONS));
        assert!(manifest.get("allowed_origins").is_none());
    }

    #[test]
    fn firefox_with_its_profiles_in_the_config_directory_still_reads_mozillas() {
        let (home, config, hosts) = home();
        fs::create_dir_all(config.join("mozilla/firefox")).unwrap();

        assert_eq!(hosts.install().unwrap(), [Browser::Firefox]);
        assert!(mozilla_manifest(home.path()).exists());
    }

    #[test]
    fn firefox_from_a_snap_or_a_flatpak_reads_the_manifest_outside_its_sandbox() {
        for sandbox in ["snap/firefox", ".var/app/org.mozilla.firefox"] {
            let (home, _config, hosts) = home();
            fs::create_dir_all(home.path().join(sandbox)).unwrap();

            assert_eq!(hosts.install().unwrap(), [Browser::Firefox], "{sandbox}");
            assert!(mozilla_manifest(home.path()).exists(), "{sandbox}");
            let inside: Vec<_> = fs::read_dir(home.path().join(sandbox)).unwrap().collect();
            assert!(inside.is_empty(), "nothing is written in {sandbox}");
        }
    }

    #[test]
    fn librewolf_floorp_and_zen_are_registered_where_they_read() {
        let (home, _config, hosts) = home();
        fs::create_dir_all(home.path().join(".librewolf")).unwrap();
        fs::create_dir_all(home.path().join(".floorp")).unwrap();
        fs::create_dir_all(home.path().join(".var/app/app.zen_browser.zen")).unwrap();

        let installed = hosts.install().unwrap();

        assert_eq!(
            installed,
            [Browser::LibreWolf, Browser::Floorp, Browser::Zen]
        );
        let librewolf = home
            .path()
            .join(".librewolf/native-messaging-hosts")
            .join(format!("{HOST_NAME}.json"));
        assert_eq!(
            read_manifest(&librewolf)["allowed_extensions"],
            json!(ALLOWED_EXTENSIONS)
        );
        assert_eq!(
            read_manifest(&mozilla_manifest(home.path()))["allowed_extensions"],
            json!(ALLOWED_EXTENSIONS)
        );
    }

    #[test]
    fn librewolf_from_a_flatpak_reads_mozillas_manifest() {
        let (home, _config, hosts) = home();
        fs::create_dir_all(home.path().join(".var/app/io.gitlab.librewolf-community")).unwrap();

        assert_eq!(hosts.install().unwrap(), [Browser::LibreWolf]);
        assert!(mozilla_manifest(home.path()).exists());
        // The sandbox can't see LibreWolf's own directory, so nothing is written there.
        assert!(!home.path().join(".librewolf").exists());
    }

    #[test]
    fn chromium_family_browsers_in_a_flatpak_or_a_snap_are_left_alone() {
        let (home, config, hosts) = home();
        let sandboxes = [
            ".var/app/com.google.Chrome/config/google-chrome",
            ".var/app/org.chromium.Chromium/config/chromium",
            ".var/app/com.brave.Browser/config/BraveSoftware/Brave-Browser",
            "snap/chromium/common/chromium",
        ];
        for sandbox in sandboxes {
            fs::create_dir_all(home.path().join(sandbox)).unwrap();
        }

        assert_eq!(hosts.install().unwrap(), []);
        for sandbox in sandboxes {
            let inside: Vec<_> = fs::read_dir(home.path().join(sandbox)).unwrap().collect();
            assert!(inside.is_empty(), "nothing is written in {sandbox}");
        }
        assert!(!config.join("google-chrome").exists());
    }

    #[test]
    fn opera_reads_chromes_manifest_without_chrome_being_found() {
        let (_home, config, hosts) = home();
        fs::create_dir_all(config.join("opera")).unwrap();

        assert_eq!(hosts.install().unwrap(), [Browser::Opera]);
        let manifest = read_manifest(&manifest_at(&config, "google-chrome"));
        assert_eq!(manifest["allowed_origins"], json!(ALLOWED_ORIGINS));

        // Chrome's directory holds only the manifest Opera reads, so Chrome isn't there.
        assert_eq!(hosts.install().unwrap(), [Browser::Opera]);
    }

    #[test]
    fn without_a_home_directory_only_chromium_family_browsers_are_registered() {
        let (home, config, _hosts) = home();
        fs::create_dir_all(config.join("chromium")).unwrap();
        fs::create_dir_all(home.path().join(".mozilla/firefox")).unwrap();
        let hosts = NativeMessagingHosts::new(HOST.into(), config);

        assert_eq!(hosts.install().unwrap(), [Browser::Chromium]);
        assert!(!mozilla_manifest(home.path()).exists());
    }

    #[test]
    fn uninstalling_removes_keefasts_firefox_manifests_only() {
        let (home, config, hosts) = home();
        fs::create_dir_all(home.path().join(".mozilla/firefox")).unwrap();
        fs::create_dir_all(home.path().join(".librewolf")).unwrap();
        fs::create_dir_all(config.join("chromium")).unwrap();
        hosts.install().unwrap();
        // Then KeePassXC registered its own host for LibreWolf.
        let keepassxc = home
            .path()
            .join(".librewolf/native-messaging-hosts")
            .join(format!("{HOST_NAME}.json"));
        fs::write(
            &keepassxc,
            r#"{"name": "org.keepassxc.keepassxc_browser", "path": "/usr/bin/keepassxc-proxy"}"#,
        )
        .unwrap();

        hosts.uninstall().unwrap();

        assert!(!mozilla_manifest(home.path()).exists());
        assert!(!manifest_at(&config, "chromium").exists());
        assert!(keepassxc.exists());
    }
}

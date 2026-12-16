//! Remembering the Key file that last unlocked each recent Vault file, so the user doesn't look
//! for it again after every lock: only where it is, kept with the recent Vault file in the app
//! config, forgotten with it, and replaced once a new master key is saved (ADR 0004, ADR 0006).

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use keefast_workspace::{
    AppConfig, ConfigStore, FileConfigStore, UnlockSecrets, VaultLocation, Workspace,
};
use secrecy::SecretString;
use support::{FakeClipboard, FakeConfigStore, FakeStorage, PASSWORD};

fn key_files() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/key-files")
}

fn vault() -> VaultLocation {
    VaultLocation::Local(PathBuf::from("/vaults/keyed.kdbx"))
}

fn keyed() -> PathBuf {
    key_files().join("xml-v2.keyx")
}

fn with_key_file(path: &Path) -> UnlockSecrets {
    UnlockSecrets::new(SecretString::from(PASSWORD), Some(path.to_path_buf()))
}

struct Harness {
    storage: Arc<FakeStorage>,
    store: Arc<FakeConfigStore>,
    workspace: Workspace,
}

fn harness_with(config: AppConfig) -> Harness {
    let bytes = std::fs::read(key_files().join("keepassxc-xml-v2.kdbx")).unwrap();
    let storage = Arc::new(FakeStorage::default().with_file(&vault(), &bytes));
    let store = Arc::new(FakeConfigStore::holding(config));
    let workspace = Workspace::new(storage.clone()).with_config(store.clone());
    Harness {
        storage,
        store,
        workspace,
    }
}

fn harness() -> Harness {
    harness_with(AppConfig::default())
}

impl Harness {
    /// Runs the app again with the config this run left.
    fn restart(self) -> Self {
        let workspace = Workspace::new(self.storage.clone()).with_config(self.store.clone());
        Self { workspace, ..self }
    }
}

#[test]
fn the_key_file_that_unlocked_a_vault_file_is_offered_again_after_a_restart() {
    let mut h = harness();
    assert_eq!(h.workspace.remembered_key_file(&vault()), None);

    h.workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();

    let h = h.restart();
    assert_eq!(
        h.workspace.remembered_key_file(&vault()),
        Some(keyed().as_path())
    );
}

#[test]
fn a_locked_vault_offers_the_key_file_that_unlocked_it() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();

    h.workspace.lock_vault(id, &mut FakeClipboard::default());

    assert!(h.workspace.locked_vault(id).is_some());
    let location = h.workspace.locked_vault(id).unwrap().location().clone();
    assert_eq!(
        h.workspace.remembered_key_file(&location),
        Some(keyed().as_path())
    );
}

#[test]
fn only_where_the_key_file_is_reaches_the_config_file_never_what_it_holds() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileConfigStore::new(dir.path().join("config.toml"));
    let mut config = AppConfig {
        recent_vaults: vec![vault()],
        ..AppConfig::default()
    };
    config.key_files.insert(vault(), keyed());

    store.save(&config).unwrap();

    let text = std::fs::read_to_string(store.path()).unwrap();
    // Read as TOML, not matched as text: a Windows path is written between other quotes.
    let file = toml::from_str::<toml::Value>(&text).unwrap();
    assert_eq!(
        file["recent_vaults"][0]["key_file"].as_str(),
        keyed().to_str(),
        "{text}"
    );
    let contents = std::fs::read_to_string(keyed()).unwrap();
    let data = contents
        .split("<Data")
        .nth(1)
        .unwrap()
        .split('>')
        .nth(1)
        .unwrap();
    let data = data
        .split('<')
        .next()
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    assert!(
        !text.contains(data),
        "the Key file's key reached the config file"
    );
    assert_eq!(store.load().unwrap(), config);
}

#[test]
fn a_config_from_before_reads_unchanged_with_no_key_files_and_remembering_on() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "autosave = true\n\n[[recent_vaults]]\nprovider = \"local\"\npath = \"/vaults/keyed.kdbx\"\n",
    )
    .unwrap();

    let config = FileConfigStore::new(path).load().unwrap();

    assert_eq!(config.recent_vaults, [vault()]);
    assert!(config.key_files.is_empty());
    assert!(config.remember_key_files);
    assert!(config.autosave);
}

#[test]
fn unlocking_without_a_key_file_forgets_the_one_remembered() {
    let mut config = AppConfig {
        recent_vaults: vec![vault()],
        ..AppConfig::default()
    };
    config.key_files.insert(vault(), keyed());
    let mut h = harness_with(config);
    // The Vault file's key is now its master password alone.
    h.storage
        .change_elsewhere(&vault(), support::KEEPASSXC_KDBX4);

    h.workspace
        .open_vault(&vault(), &UnlockSecrets::password(PASSWORD))
        .unwrap();

    assert_eq!(h.workspace.remembered_key_file(&vault()), None);
    assert!(h.store.saved().unwrap().key_files.is_empty());
}

#[test]
fn forgetting_a_recent_vault_file_forgets_its_key_file() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();
    h.workspace.close_vault(id, &mut FakeClipboard::default());

    h.workspace.forget_recent(&vault());

    assert_eq!(h.workspace.remembered_key_file(&vault()), None);
    assert!(h.store.saved().unwrap().key_files.is_empty());
}

#[test]
fn turning_remembering_off_forgets_every_key_file_and_remembers_no_more() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();

    h.workspace.set_remember_key_files(false);
    assert_eq!(h.workspace.remembered_key_file(&vault()), None);
    assert!(h.store.saved().unwrap().key_files.is_empty());
    assert!(!h.store.saved().unwrap().remember_key_files);

    h.workspace.lock_vault(id, &mut FakeClipboard::default());
    h.workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();
    assert_eq!(h.workspace.remembered_key_file(&vault()), None);
}

#[test]
fn a_new_master_keys_key_file_is_remembered_once_the_vault_file_has_it() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();
    let raw = key_files().join("raw-32.key");

    h.workspace
        .change_master_key(id, &with_key_file(&raw))
        .unwrap();
    // Until saved, the Vault file still opens with the old Key file only.
    assert_eq!(
        h.workspace.remembered_key_file(&vault()),
        Some(keyed().as_path())
    );

    h.workspace.save_vault(id).unwrap();
    assert_eq!(
        h.workspace.remembered_key_file(&vault()),
        Some(raw.as_path())
    );
}

#[test]
fn a_new_master_key_without_a_key_file_forgets_the_old_key_file_once_saved() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();

    h.workspace
        .change_master_key(id, &UnlockSecrets::password("a new password"))
        .unwrap();
    h.workspace.save_vault(id).unwrap();

    assert_eq!(h.workspace.remembered_key_file(&vault()), None);
}

#[test]
fn a_key_file_given_by_its_contents_leaves_the_remembered_path_alone() {
    let mut h = harness();
    let id = h
        .workspace
        .open_vault(&vault(), &with_key_file(&keyed()))
        .unwrap();
    h.workspace.lock_vault(id, &mut FakeClipboard::default());

    let contents = zeroize::Zeroizing::new(std::fs::read(keyed()).unwrap());
    let secrets = UnlockSecrets::with_key_file_contents(SecretString::from(PASSWORD), contents);
    h.workspace.open_vault(&vault(), &secrets).unwrap();

    assert_eq!(
        h.workspace.remembered_key_file(&vault()),
        Some(keyed().as_path())
    );
}

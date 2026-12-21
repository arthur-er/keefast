//! Copies of an open Vault written to a file the user picks: an encrypted copy of the Vault or
//! of one Group, with the Vault's Master key, and the unencrypted CSV and emergency sheet. Each
//! is the Vault as it is in memory; the open Vault keeps its own Vault file and unsaved changes.
//! An open Vault's file is refused as the target, and a Vault that locks meanwhile writes
//! nothing.

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use keefast_core::{CompositeKey, EntryFields, Group, GroupId, Vault};
use keefast_workspace::{
    BackupError, ExportFormat, UnlockSecrets, VaultId, VaultLocation, Workspace,
};
use secrecy::SecretString;
use support::{
    FakeClipboard, FakeClock, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault, work_vault,
};

const START: u64 = 1_800_000_000;

fn target() -> PathBuf {
    PathBuf::from("/backups/personal-copy.kdbx")
}

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    vault: VaultId,
}

fn harness() -> Harness {
    let storage = Arc::new(
        FakeStorage::default()
            .with_file(&personal_vault(), KEEPASSXC_KDBX4)
            .with_file(&work_vault(), KEEPASSXC_KDBX4),
    );
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(storage.clone(), clock);
    let vault = workspace
        .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
        .expect("fixture opens");
    Harness {
        storage,
        workspace,
        vault,
    }
}

impl Harness {
    fn written(&self, path: PathBuf) -> Option<Vec<u8>> {
        self.storage.file(&VaultLocation::Local(path))
    }

    fn vault(&self) -> &Vault {
        self.workspace.vault(self.vault).unwrap().vault()
    }

    fn group_named(&self, name: &str) -> GroupId {
        fn search(group: &Group, name: &str) -> Option<GroupId> {
            if group.name() == name {
                return Some(group.id());
            }
            group.groups().iter().find_map(|child| search(child, name))
        }
        search(self.vault().root(), name).unwrap()
    }

    fn add_unsaved_entry(&mut self, title: &str) {
        let root = self.vault().root().id();
        let fields = EntryFields {
            title: title.into(),
            password: SecretString::from("not saved yet"),
            ..EntryFields::default()
        };
        self.workspace
            .create_entry(self.vault, root, &fields)
            .unwrap();
    }
}

fn titles(vault: &Vault) -> Vec<String> {
    let mut titles: Vec<String> = vault
        .root()
        .all_entries()
        .map(|entry| entry.title().to_owned())
        .collect();
    titles.sort();
    titles
}

#[test]
fn an_encrypted_copy_reopens_with_the_vaults_master_key_and_holds_the_same_entries() {
    let mut h = harness();
    h.add_unsaved_entry("Not saved yet");
    let own_file = h.storage.file(&personal_vault()).unwrap();

    h.workspace.backup_vault(h.vault, target(), None).unwrap();

    let copy = Vault::open(
        &h.written(target()).expect("the copy is written"),
        &CompositeKey::password(PASSWORD),
    )
    .unwrap();
    assert_eq!(titles(&copy), titles(h.vault()));
    assert!(titles(&copy).contains(&"Not saved yet".to_owned()));
    // The open Vault keeps its own Vault file, untouched, and its unsaved change.
    let open = h.workspace.vault(h.vault).unwrap();
    assert_eq!(open.location(), &personal_vault());
    assert!(open.has_unsaved_changes());
    assert_eq!(h.storage.file(&personal_vault()).unwrap(), own_file);
}

#[test]
fn an_encrypted_copy_has_the_master_key_the_vault_has_now() {
    let mut h = harness();
    h.workspace
        .change_master_key(h.vault, &UnlockSecrets::password("a new master password"))
        .unwrap();

    h.workspace.backup_vault(h.vault, target(), None).unwrap();

    let written = h.written(target()).unwrap();
    assert!(Vault::open(&written, &CompositeKey::password(PASSWORD)).is_err());
    assert!(Vault::open(&written, &CompositeKey::password("a new master password")).is_ok());
}

#[test]
fn a_group_copy_holds_that_group_and_nothing_else() {
    let mut h = harness();
    h.add_unsaved_entry("In the root Group");
    let work = h.group_named("Work");

    h.workspace
        .backup_vault(h.vault, target(), Some(work))
        .unwrap();

    let copy = Vault::open(
        &h.written(target()).unwrap(),
        &CompositeKey::password(PASSWORD),
    )
    .unwrap();
    assert_eq!(titles(&copy), ["GitHub", "Prod DB"]);
    assert_eq!(copy.root().groups().len(), 1);
    assert_eq!(copy.root().groups()[0].id(), work);
}

#[test]
fn an_open_vaults_own_file_is_never_the_target() {
    let mut h = harness();
    let VaultLocation::Local(own) = personal_vault() else {
        unreachable!()
    };
    let VaultLocation::Local(work) = work_vault() else {
        unreachable!()
    };
    h.workspace
        .open_vault(&work_vault(), &UnlockSecrets::password(PASSWORD))
        .unwrap();
    let writes = h.storage.writes();

    let refused = [
        h.workspace.backup_vault(h.vault, own.clone(), None),
        h.workspace.backup_vault(h.vault, work.clone(), None),
        h.workspace
            .export_vault(h.vault, own, ExportFormat::BitwardenCsv),
        h.workspace
            .export_vault(h.vault, work, ExportFormat::EmergencySheet),
    ];

    assert!(matches!(refused[0], Err(BackupError::OwnVaultFile)));
    assert!(matches!(refused[1], Err(BackupError::OpenVaultFile)));
    assert!(matches!(refused[2], Err(BackupError::OwnVaultFile)));
    assert!(matches!(refused[3], Err(BackupError::OpenVaultFile)));
    assert_eq!(h.storage.writes(), writes);
}

#[test]
fn a_vault_that_begins_to_lock_while_its_copy_is_encrypted_writes_nothing() {
    let mut h = harness();
    let encrypted = h
        .workspace
        .begin_backup_vault(h.vault, target(), None)
        .unwrap()
        .encrypt()
        .unwrap();
    // Unsaved, so the lock waits for the user's answer, and the Vault stays open meanwhile.
    h.add_unsaved_entry("Unsaved");
    assert!(
        h.workspace
            .lock_all(&mut FakeClipboard::default())
            .is_empty()
    );

    let finished = h.workspace.finish_backup_vault(encrypted);

    assert!(matches!(finished, Err(BackupError::VaultNotOpen)));
    assert_eq!(h.written(target()), None);
}

#[test]
fn a_copy_begun_before_the_vault_locked_and_unlocked_again_writes_nothing() {
    let mut h = harness();
    let encrypted = h
        .workspace
        .begin_backup_vault(h.vault, target(), None)
        .unwrap()
        .encrypt()
        .unwrap();
    h.workspace.lock_all(&mut FakeClipboard::default());
    h.workspace
        .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
        .unwrap();

    let finished = h.workspace.finish_backup_vault(encrypted);

    assert!(matches!(finished, Err(BackupError::VaultNotOpen)));
    assert_eq!(h.written(target()), None);
}

#[test]
fn a_locked_vault_exports_nothing() {
    let mut h = harness();
    h.workspace.lock_all(&mut FakeClipboard::default());
    let csv = PathBuf::from("/backups/personal.csv");

    let refused = h
        .workspace
        .export_vault(h.vault, csv.clone(), ExportFormat::BitwardenCsv);

    assert!(matches!(refused, Err(BackupError::VaultNotOpen)));
    assert_eq!(h.written(csv), None);
}

#[test]
fn the_csv_and_the_emergency_sheet_are_written_where_the_user_picked() {
    let mut h = harness();
    h.add_unsaved_entry("Not saved yet");
    let csv = PathBuf::from("/backups/personal.csv");
    let sheet = PathBuf::from("/backups/personal.html");

    h.workspace
        .export_vault(h.vault, csv.clone(), ExportFormat::BitwardenCsv)
        .unwrap();
    h.workspace
        .export_vault(h.vault, sheet.clone(), ExportFormat::EmergencySheet)
        .unwrap();

    let csv = String::from_utf8(h.written(csv).unwrap()).unwrap();
    assert!(csv.starts_with("folder,favorite,type,name,notes,fields,reprompt,login_uri,"));
    assert!(csv.contains(",login,Not saved yet,"));
    assert!(csv.contains("gh-secret"));
    let sheet = String::from_utf8(h.written(sheet).unwrap()).unwrap();
    assert!(sheet.starts_with("<!DOCTYPE html>"));
    assert!(sheet.contains("gh-secret") && sheet.contains("Not saved yet"));
    assert!(h.workspace.vault(h.vault).unwrap().has_unsaved_changes());
}

#[test]
fn every_copy_is_written_as_only_its_owner_may_read_it() {
    let h = harness();
    let csv = PathBuf::from("/backups/personal.csv");
    let sheet = PathBuf::from("/backups/personal.html");

    h.workspace.backup_vault(h.vault, target(), None).unwrap();
    h.workspace
        .export_vault(h.vault, csv.clone(), ExportFormat::BitwardenCsv)
        .unwrap();
    h.workspace
        .export_vault(h.vault, sheet.clone(), ExportFormat::EmergencySheet)
        .unwrap();

    for path in [target(), csv, sheet] {
        assert!(h.storage.is_private(&VaultLocation::Local(path)));
    }
}

#[cfg(unix)]
#[test]
fn on_disk_a_copy_has_mode_0600_even_over_a_file_others_could_read() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use keefast_workspace::LocalStorage;

    let dir = tempfile::tempdir().unwrap();
    let own = dir.path().join("personal.kdbx");
    fs::write(&own, KEEPASSXC_KDBX4).unwrap();
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(Arc::new(LocalStorage), clock);
    let vault = workspace
        .open_vault(
            &VaultLocation::Local(own),
            &UnlockSecrets::password(PASSWORD),
        )
        .unwrap();
    let copy = dir.path().join("copy.kdbx");
    let csv = dir.path().join("personal.csv");
    let sheet = dir.path().join("personal.html");
    // A file already there that anyone may read.
    fs::write(&csv, "old").unwrap();
    fs::set_permissions(&csv, fs::Permissions::from_mode(0o644)).unwrap();

    workspace.backup_vault(vault, copy.clone(), None).unwrap();
    workspace
        .export_vault(vault, csv.clone(), ExportFormat::BitwardenCsv)
        .unwrap();
    workspace
        .export_vault(vault, sheet.clone(), ExportFormat::EmergencySheet)
        .unwrap();

    for path in [&copy, &csv, &sheet] {
        let mode = fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", path.display());
    }
    assert!(fs::read_to_string(&csv).unwrap().starts_with("folder,"));
    // No temporary file is left behind.
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
}

#[test]
fn a_vault_opened_at_the_target_while_the_copy_is_encrypted_is_not_overwritten() {
    let mut h = harness();
    let encrypted = h
        .workspace
        .begin_backup_vault(h.vault, target(), None)
        .unwrap()
        .encrypt()
        .unwrap();
    let elsewhere = VaultLocation::Local(target());
    h.storage.change_elsewhere(&elsewhere, KEEPASSXC_KDBX4);
    h.workspace
        .open_vault(&elsewhere, &UnlockSecrets::password(PASSWORD))
        .unwrap();

    let finished = h.workspace.finish_backup_vault(encrypted);

    assert!(matches!(finished, Err(BackupError::OpenVaultFile)));
    assert_eq!(h.written(target()).unwrap(), KEEPASSXC_KDBX4);
}

#[test]
fn a_locked_vaults_file_is_never_the_target_either() {
    let mut h = harness();
    let work = h
        .workspace
        .open_vault(&work_vault(), &UnlockSecrets::password(PASSWORD))
        .unwrap();
    h.workspace.lock_vault(work, &mut FakeClipboard::default());
    let VaultLocation::Local(path) = work_vault() else {
        unreachable!()
    };

    let refused = h.workspace.backup_vault(h.vault, path, None);

    assert!(matches!(refused, Err(BackupError::OpenVaultFile)));
}

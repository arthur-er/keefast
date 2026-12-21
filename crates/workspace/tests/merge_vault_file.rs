//! Merging another Vault file into an open Vault by hand: the other file is read and decrypted
//! with the open Vault's Master key or one the user gives, Merged as a sync Merges (ADR 0002),
//! and left as it was. The Merge is an unsaved change to the open Vault. A wrong key, the
//! Vault's own file, and a file that isn't a Vault are refused.

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use keefast_core::{
    Argon2, Cipher, CompositeKey, Encryption, EntryFields, Kdf, OpenError, Timestamp, Vault,
};
use keefast_workspace::{
    EntryScope, MergeFileError, OpenVaultError, UnlockSecrets, VaultId, VaultLocation, View,
    Workspace,
};
use secrecy::SecretString;
use support::{FakeClipboard, FakeClock, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault};

const START: u64 = 1_800_000_000;
const OTHER_PASSWORD: &str = "the other file's own master password";

fn quick() -> Encryption {
    Encryption {
        cipher: Cipher::ChaCha20,
        kdf: Kdf::Argon2id(Argon2 {
            memory: 1024 * 1024,
            iterations: 2,
            parallelism: 2,
        }),
    }
}

fn other_file() -> PathBuf {
    PathBuf::from("/backups/old-laptop.kdbx")
}

fn later() -> Timestamp {
    Timestamp::from_unix_seconds(START as i64 + 600)
}

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    vault: VaultId,
}

fn harness() -> Harness {
    let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), KEEPASSXC_KDBX4));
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
    /// Puts a Vault file at `other_file()`: a copy of the open Vault's file with an Entry added,
    /// saved with `key`.
    fn put_other_file(&self, key: Option<&CompositeKey>, title: &str) -> Vec<u8> {
        let mut theirs = Vault::open(KEEPASSXC_KDBX4, &CompositeKey::password(PASSWORD)).unwrap();
        if let Some(key) = key {
            theirs.change_key(key, later());
            theirs.set_encryption(&quick()).unwrap();
        }
        let root = theirs.root().id();
        let fields = EntryFields {
            title: title.into(),
            password: SecretString::from("from the other file"),
            ..Default::default()
        };
        theirs.create_entry(root, &fields, later()).unwrap();
        let bytes = theirs.save().unwrap();
        self.put(&bytes);
        bytes
    }

    fn put(&self, bytes: &[u8]) {
        self.storage
            .change_elsewhere(&VaultLocation::Local(other_file()), bytes);
    }

    fn other_file_bytes(&self) -> Vec<u8> {
        self.storage
            .file(&VaultLocation::Local(other_file()))
            .unwrap()
    }

    fn has_entry_titled(&self, title: &str) -> bool {
        let open = self.workspace.vault(self.vault).unwrap();
        open.vault()
            .root()
            .all_entries()
            .any(|entry| entry.title() == title)
    }

    fn unsaved(&self) -> bool {
        self.workspace
            .vault(self.vault)
            .unwrap()
            .has_unsaved_changes()
    }
}

#[test]
fn a_vault_file_with_the_open_vaults_key_merges_in_as_an_unsaved_change() {
    let mut h = harness();
    let written = h.put_other_file(None, "Only in the backup");
    let saved = h.storage.file(&personal_vault()).unwrap();

    let summary = h
        .workspace
        .merge_vault_file(h.vault, other_file(), None)
        .unwrap();

    assert_eq!(summary.entries_added, 1);
    assert!(summary.changed());
    assert!(h.has_entry_titled("Only in the backup"));
    assert!(h.unsaved(), "the Merge waits to be saved like any edit");
    assert_eq!(h.storage.file(&personal_vault()).unwrap(), saved);
    assert_eq!(h.other_file_bytes(), written, "the other file is only read");
}

#[test]
fn a_vault_file_with_another_master_key_merges_in_with_that_key() {
    let mut h = harness();
    let other_key = CompositeKey::password(OTHER_PASSWORD);
    let written = h.put_other_file(Some(&other_key), "Only in the backup");

    let summary = h
        .workspace
        .merge_vault_file(
            h.vault,
            other_file(),
            Some(UnlockSecrets::password(OTHER_PASSWORD)),
        )
        .unwrap();

    assert_eq!(summary.entries_added, 1);
    assert!(h.has_entry_titled("Only in the backup"));
    assert!(h.unsaved());
    assert_eq!(h.other_file_bytes(), written);

    // The open Vault keeps its own Master key: its file still opens with it once saved.
    h.workspace.save_vault(h.vault).unwrap();
    let saved = h.storage.file(&personal_vault()).unwrap();
    assert!(Vault::open(&saved, &CompositeKey::password(PASSWORD)).is_ok());
}

#[test]
fn a_wrong_key_is_refused_as_unlocking_refuses_one_and_merges_nothing() {
    let mut h = harness();
    h.put_other_file(
        Some(&CompositeKey::password(OTHER_PASSWORD)),
        "Only in the backup",
    );

    // Without a key, the open Vault's is tried, and it isn't this file's.
    let without = h.workspace.merge_vault_file(h.vault, other_file(), None);
    assert!(matches!(
        without,
        Err(MergeFileError::Open(OpenVaultError::Vault(
            OpenError::WrongKey
        )))
    ));
    let wrong = h.workspace.merge_vault_file(
        h.vault,
        other_file(),
        Some(UnlockSecrets::password("not it")),
    );
    assert!(matches!(
        wrong,
        Err(MergeFileError::Open(OpenVaultError::Vault(
            OpenError::WrongKey
        )))
    ));

    assert!(!h.has_entry_titled("Only in the backup"));
    assert!(!h.unsaved());
}

#[test]
fn the_vaults_own_file_is_refused_before_any_key_derivation() {
    let h = harness();
    let VaultLocation::Local(own) = personal_vault() else {
        unreachable!()
    };

    let result = h.workspace.begin_merge_vault_file(h.vault, own, None);

    assert!(matches!(result, Err(MergeFileError::OwnVaultFile)));
    assert!(!h.unsaved());
}

#[test]
fn a_file_that_isnt_a_vault_is_refused() {
    let mut h = harness();
    h.put(b"just some notes, not a Vault file");

    let result = h.workspace.merge_vault_file(h.vault, other_file(), None);

    assert!(matches!(
        result,
        Err(MergeFileError::Open(OpenVaultError::Vault(
            OpenError::Corrupt(_) | OpenError::Unsupported(_)
        )))
    ));
    assert!(!h.unsaved());
}

#[test]
fn a_merge_finished_while_the_vault_waits_to_lock_adds_nothing_to_it() {
    let mut h = harness();
    h.put_other_file(None, "Only in the backup");
    let opened = h
        .workspace
        .begin_merge_vault_file(h.vault, other_file(), None)
        .unwrap()
        .open()
        .unwrap();
    // Unsaved, so the lock waits for the user's answer, and the Vault stays open meanwhile.
    h.workspace.rename_vault(h.vault, "Renamed").unwrap();
    assert!(
        h.workspace
            .lock_all(&mut FakeClipboard::default())
            .is_empty()
    );
    assert!(h.workspace.vault(h.vault).unwrap().is_locking());

    let finished = h.workspace.finish_merge_vault_file(opened);

    assert!(matches!(finished, Err(MergeFileError::VaultNotOpen)));
    assert!(!h.has_entry_titled("Only in the backup"));
}

#[test]
fn a_merge_begun_before_the_vault_locked_and_unlocked_again_is_dropped() {
    let mut h = harness();
    h.put_other_file(None, "Only in the backup");
    let opened = h
        .workspace
        .begin_merge_vault_file(h.vault, other_file(), None)
        .unwrap()
        .open()
        .unwrap();
    assert!(
        h.workspace
            .lock_all(&mut FakeClipboard::default())
            .is_empty()
    );
    let unlocked = h
        .workspace
        .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
        .unwrap();
    assert_eq!(
        unlocked, h.vault,
        "the Vault keeps its id when unlocked again"
    );

    let finished = h.workspace.finish_merge_vault_file(opened);

    assert!(matches!(finished, Err(MergeFileError::VaultNotOpen)));
    assert!(!h.has_entry_titled("Only in the backup"));
    assert!(!h.unsaved());
}

#[test]
fn a_merge_that_takes_the_group_shown_away_moves_the_view_to_what_is_left() {
    let mut h = harness();
    // The other file deleted a Group the user is in.
    let mut theirs = Vault::open(KEEPASSXC_KDBX4, &CompositeKey::password(PASSWORD)).unwrap();
    let group = theirs.root().groups()[0].id();
    // Into the Recycle Bin, then out of it for good.
    theirs.delete_group(group, later()).unwrap();
    theirs.delete_group(group, later()).unwrap();
    h.put(&theirs.save().unwrap());
    h.workspace
        .show(View::from(EntryScope::Group(h.vault, group)));

    h.workspace
        .merge_vault_file(h.vault, other_file(), None)
        .unwrap();

    assert_eq!(h.workspace.view().scope, EntryScope::Vault(h.vault));
}

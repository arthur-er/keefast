//! Importing credentials another password manager or a browser exported into a Group of an open
//! Vault: the file on this machine is read, and its Entries added as one unsaved edit, saved as
//! any other. An import finished after the Vault locked, or began to, adds nothing.

mod support;

use std::path::PathBuf;
use std::sync::Arc;

use keefast_core::{ImportError, ImportFormat};
use keefast_workspace::{ImportFileError, ImportInto, UnlockSecrets, VaultId, Workspace};
use secrecy::ExposeSecret;
use support::{FakeClipboard, FakeClock, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault};

const CHROME_CSV: &str = "name,url,username,password,note\n\
                          From Chrome site,https://chrome-import.example,octocat,gh-pass,\n\
                          Broken,\"https://broken.example\n";

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    vault: VaultId,
    _dir: tempfile::TempDir,
    export: PathBuf,
}

fn harness() -> Harness {
    let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), KEEPASSXC_KDBX4));
    let clock = Arc::new(FakeClock::at_unix_seconds(1_800_000_000));
    let mut workspace = Workspace::with_clock(storage.clone(), clock);
    let vault = workspace
        .open_vault(&personal_vault(), &UnlockSecrets::password(PASSWORD))
        .expect("fixture opens");
    let dir = tempfile::tempdir().unwrap();
    let export = dir.path().join("Chrome Passwords.csv");
    std::fs::write(&export, CHROME_CSV).unwrap();
    Harness {
        storage,
        workspace,
        vault,
        _dir: dir,
        export,
    }
}

impl Harness {
    fn top(&self) -> ImportInto {
        let open = self.workspace.vault(self.vault).unwrap();
        ImportInto::Group(open.vault().root().id())
    }

    fn titles(&self) -> Vec<String> {
        let open = self.workspace.vault(self.vault).unwrap();
        open.vault()
            .root()
            .all_entries()
            .map(|entry| entry.title().to_owned())
            .collect()
    }

    fn unsaved(&self) -> bool {
        self.workspace
            .vault(self.vault)
            .unwrap()
            .has_unsaved_changes()
    }
}

#[test]
fn an_import_is_an_unsaved_edit_saved_as_any_other() {
    let mut h = harness();
    let into = h.top();

    let done = h
        .workspace
        .import_credentials(h.vault, h.export.clone(), ImportFormat::BrowserCsv, &into)
        .unwrap();

    assert_eq!(done.imported.entries.len(), 1);
    assert_eq!(done.skipped, 1, "the row with a quote never closed");
    assert!(h.titles().contains(&"From Chrome site".to_owned()));
    assert!(h.unsaved());

    h.workspace.save_vault(h.vault).unwrap();
    assert!(!h.unsaved());
    let saved = h.storage.file(&personal_vault()).unwrap();
    let reopened =
        keefast_core::Vault::open(&saved, &keefast_core::CompositeKey::password(PASSWORD)).unwrap();
    let imported = reopened
        .root()
        .all_entries()
        .find(|entry| entry.title() == "From Chrome site")
        .expect("saved to the Vault file");
    assert_eq!(imported.password().expose_secret(), "gh-pass");
}

#[test]
fn an_import_into_a_new_group_makes_it_in_the_group_chosen() {
    let mut h = harness();
    let ImportInto::Group(top) = h.top() else {
        unreachable!()
    };
    let into = ImportInto::NewGroup {
        parent: top,
        name: "From Chrome".into(),
    };

    let done = h
        .workspace
        .import_credentials(h.vault, h.export.clone(), ImportFormat::BrowserCsv, &into)
        .unwrap();

    let open = h.workspace.vault(h.vault).unwrap();
    let [made] = done.imported.groups[..] else {
        panic!("one new Group")
    };
    let group = open.vault().group(made).unwrap();
    assert_eq!(group.name(), "From Chrome");
    assert!(open.vault().root().groups().iter().any(|g| g.id() == made));
    let titles: Vec<&str> = group.entries().iter().map(|e| e.title()).collect();
    assert_eq!(titles, ["From Chrome site"]);
}

#[test]
fn a_file_that_isnt_the_chosen_format_changes_nothing() {
    let mut h = harness();
    let into = h.top();

    let refused =
        h.workspace
            .import_credentials(h.vault, h.export.clone(), ImportFormat::KeePassXml, &into);

    assert!(matches!(
        refused,
        Err(ImportFileError::Import(ImportError::WrongFormat(_)))
    ));
    assert!(!h.unsaved());
}

#[test]
fn a_missing_file_is_refused() {
    let mut h = harness();
    let into = h.top();
    let gone = h.export.with_file_name("gone.csv");

    let refused = h
        .workspace
        .import_credentials(h.vault, gone, ImportFormat::BrowserCsv, &into);

    assert!(matches!(refused, Err(ImportFileError::Read(_))));
}

#[test]
fn an_import_finished_while_the_vault_waits_to_lock_adds_nothing_to_it() {
    let mut h = harness();
    let into = h.top();
    let read = h
        .workspace
        .begin_import(h.vault, h.export.clone(), ImportFormat::BrowserCsv)
        .unwrap()
        .read()
        .unwrap();
    // Unsaved, so the lock waits for the user's answer, and the Vault stays open meanwhile.
    h.workspace.rename_vault(h.vault, "Renamed").unwrap();
    assert!(
        h.workspace
            .lock_all(&mut FakeClipboard::default())
            .is_empty()
    );
    assert!(h.workspace.vault(h.vault).unwrap().is_locking());

    let finished = h.workspace.finish_import(read, &into);

    assert!(matches!(finished, Err(ImportFileError::VaultNotOpen)));
    assert!(!h.titles().contains(&"From Chrome site".to_owned()));
}

#[test]
fn an_import_begun_before_the_vault_locked_and_unlocked_again_is_dropped() {
    let mut h = harness();
    let into = h.top();
    let read = h
        .workspace
        .begin_import(h.vault, h.export.clone(), ImportFormat::BrowserCsv)
        .unwrap()
        .read()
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
    assert_eq!(unlocked, h.vault);

    let finished = h.workspace.finish_import(read, &into);

    assert!(matches!(finished, Err(ImportFileError::VaultNotOpen)));
    assert!(!h.titles().contains(&"From Chrome site".to_owned()));
    assert!(!h.unsaved());
}

#[test]
fn a_locked_vault_cant_begin_an_import() {
    let mut h = harness();
    h.workspace.lock_all(&mut FakeClipboard::default());

    let refused = h
        .workspace
        .begin_import(h.vault, h.export.clone(), ImportFormat::BrowserCsv);

    assert!(matches!(refused, Err(ImportFileError::VaultNotOpen)));
}

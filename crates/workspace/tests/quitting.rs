//! Quitting keefast: with unsaved changes the user is asked to save or discard them, or not to
//! quit, and keefast never quits while a Vault is being saved. Storage is faked; the saves the
//! app runs on threads of their own are run here in turn.

mod support;

use std::sync::Arc;

use keefast_core::{CompositeKey, EntryFields, Vault};
use keefast_workspace::{
    AppConfig, EntryScope, PendingSave, UnlockSecrets, UnsavedQuit, VaultId, Workspace,
};
use support::{
    FakeConfigStore, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault, work_vault,
};

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    personal: VaultId,
    work: VaultId,
}

fn harness_with(config: AppConfig) -> Harness {
    let storage = Arc::new(
        FakeStorage::default()
            .with_file(&personal_vault(), KEEPASSXC_KDBX4)
            .with_file(&work_vault(), KEEPASSXC_KDBX4),
    );
    let mut workspace =
        Workspace::new(storage.clone()).with_config(Arc::new(FakeConfigStore::holding(config)));
    let key = UnlockSecrets::password(PASSWORD);
    let personal = workspace.open_vault(&personal_vault(), &key).unwrap();
    let work = workspace.open_vault(&work_vault(), &key).unwrap();
    Harness {
        storage,
        workspace,
        personal,
        work,
    }
}

fn harness() -> Harness {
    harness_with(AppConfig::default())
}

/// Runs saves to the end, as the app does off the UI thread.
fn run(workspace: &mut Workspace, saves: Vec<PendingSave>) {
    for save in saves {
        let _ = workspace.finish_save(save.run());
    }
}

impl Harness {
    /// Retitles a Vault's GitHub Entry, leaving the Vault with unsaved changes.
    fn edit(&mut self, vault: VaultId) {
        let github = self
            .workspace
            .visible_entries(EntryScope::Vault(vault))
            .into_iter()
            .find(|listed| listed.entry.title() == "GitHub")
            .unwrap()
            .entry
            .id();
        let fields = EntryFields {
            title: "GitHub (edited)".into(),
            ..EntryFields::default()
        };
        self.workspace.update_entry(vault, github, &fields).unwrap();
    }

    fn quit(&mut self) {
        let saves = self.workspace.request_quit();
        run(&mut self.workspace, saves);
    }

    fn answer(&mut self, answer: UnsavedQuit) {
        let saves = self.workspace.answer_quit(answer);
        run(&mut self.workspace, saves);
    }

    fn personal_file_titles(&self) -> Vec<String> {
        let bytes = self.storage.file(&personal_vault()).unwrap();
        let vault = Vault::open(&bytes, &CompositeKey::password(PASSWORD)).unwrap();
        vault
            .root()
            .all_entries()
            .map(|entry| entry.title().to_owned())
            .collect()
    }
}

#[test]
fn quitting_with_nothing_unsaved_quits_at_once() {
    let mut h = harness();

    h.quit();

    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
    assert!(h.workspace.is_quitting());
}

#[test]
fn nothing_quits_until_the_user_asks() {
    let mut h = harness();

    assert!(!h.workspace.begin_quit());
    assert!(!h.workspace.is_quit_requested());
    assert!(!h.workspace.is_quitting());
}

#[test]
fn quitting_with_unsaved_changes_asks_before_it_quits() {
    let mut h = harness();
    h.edit(h.personal);
    h.edit(h.work);

    h.quit();

    assert_eq!(h.workspace.pending_quit(), [h.personal, h.work]);
    assert!(!h.workspace.begin_quit());
    assert!(h.workspace.is_quit_requested());
    assert_eq!(h.storage.writes(), 0);
}

#[test]
fn saving_before_quitting_writes_every_vault_file_then_quits() {
    let mut h = harness();
    h.edit(h.personal);
    h.edit(h.work);
    h.quit();

    h.answer(UnsavedQuit::Save);

    assert!(
        h.personal_file_titles()
            .contains(&"GitHub (edited)".to_owned())
    );
    assert_eq!(h.storage.writes(), 2);
    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
}

#[test]
fn a_failed_save_before_quitting_asks_again_and_does_not_quit() {
    let mut h = harness();
    h.edit(h.personal);
    h.quit();
    h.storage.fail_writes(true);

    h.answer(UnsavedQuit::Save);

    assert_eq!(h.workspace.pending_quit(), [h.personal]);
    assert!(!h.workspace.begin_quit());
    assert!(!h.workspace.is_quitting());
}

#[test]
fn discarding_quits_without_writing_the_changes() {
    let mut h = harness();
    h.edit(h.personal);
    h.quit();

    h.answer(UnsavedQuit::Discard);

    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
    assert_eq!(h.storage.writes(), 0);
    assert!(
        !h.personal_file_titles()
            .contains(&"GitHub (edited)".to_owned())
    );
}

#[test]
fn cancelling_keeps_keefast_running_with_the_changes_unsaved() {
    let mut h = harness();
    h.edit(h.personal);
    h.quit();

    h.answer(UnsavedQuit::Cancel);

    assert!(h.workspace.pending_quit().is_empty());
    assert!(!h.workspace.is_quit_requested());
    assert!(!h.workspace.begin_quit());
    assert!(h.workspace.vault(h.personal).unwrap().has_unsaved_changes());
    // A later quit asks again.
    h.quit();
    assert_eq!(h.workspace.pending_quit(), [h.personal]);
}

#[test]
fn quitting_waits_for_a_save_in_flight() {
    let mut h = harness();
    h.edit(h.personal);
    let save = h.workspace.begin_save(h.personal).unwrap();

    h.quit();

    // Nothing to ask: the changes are being saved. But keefast waits for the write.
    assert!(h.workspace.pending_quit().is_empty());
    assert!(!h.workspace.begin_quit());
    h.workspace.finish_save(save.run()).unwrap();
    assert!(h.workspace.begin_quit());
}

#[test]
fn discarding_still_waits_for_a_save_in_flight() {
    let mut h = harness();
    h.edit(h.personal);
    h.edit(h.work);
    let save = h.workspace.begin_save(h.work).unwrap();
    h.quit();
    assert_eq!(h.workspace.pending_quit(), [h.personal]);

    h.answer(UnsavedQuit::Discard);

    assert!(!h.workspace.begin_quit());
    h.workspace.finish_save(save.run()).unwrap();
    assert!(h.workspace.begin_quit());
}

#[test]
fn with_autosave_on_quitting_saves_first_and_asks_nothing() {
    let mut h = harness_with(AppConfig {
        autosave: true,
        ..AppConfig::default()
    });
    h.edit(h.personal);

    let saves = h.workspace.request_quit();
    assert_eq!(saves.len(), 1);
    assert!(h.workspace.pending_quit().is_empty());
    assert!(!h.workspace.begin_quit());
    run(&mut h.workspace, saves);

    assert!(
        h.personal_file_titles()
            .contains(&"GitHub (edited)".to_owned())
    );
    assert!(h.workspace.begin_quit());
}

#[test]
fn with_autosave_on_a_failed_save_asks_before_quitting() {
    let mut h = harness_with(AppConfig {
        autosave: true,
        ..AppConfig::default()
    });
    h.edit(h.personal);
    h.storage.fail_writes(true);

    h.quit();

    assert_eq!(h.workspace.pending_quit(), [h.personal]);
    assert!(!h.workspace.begin_quit());
}

#[test]
fn keefast_quits_only_once() {
    let mut h = harness();
    h.quit();

    assert!(h.workspace.begin_quit());
    assert!(!h.workspace.begin_quit());
    // Asking to quit while quitting changes nothing.
    h.quit();
    assert!(h.workspace.is_quitting());
    assert!(!h.workspace.begin_quit());
}

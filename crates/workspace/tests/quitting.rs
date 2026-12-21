//! Quitting keefast: with unsaved changes, in a Vault or in the Entry editor's draft, the user is
//! asked once to save or discard them, or not to quit, and keefast never quits while a Vault is
//! being saved. Storage is faked; the saves the app runs on threads of their own are run here in
//! turn.

mod support;

use std::sync::Arc;

use keefast_core::{CompositeKey, EntryFields, Vault};
use keefast_workspace::{
    AppConfig, EntryScope, PendingSave, UnlockSecrets, UnsavedQuit, VaultId, Workspace,
};
use support::{
    FakeClipboard, FakeConfigStore, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault,
    work_vault,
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

    assert_eq!(h.workspace.pending_quit().vaults, [h.personal, h.work]);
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

    assert_eq!(h.workspace.pending_quit().vaults, [h.personal]);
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
    assert_eq!(h.workspace.pending_quit().vaults, [h.personal]);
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
    assert_eq!(h.workspace.pending_quit().vaults, [h.personal]);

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

    assert_eq!(h.workspace.pending_quit().vaults, [h.personal]);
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

#[test]
fn quitting_with_a_dirty_entry_editor_draft_asks_before_it_quits() {
    let mut h = harness();
    h.workspace.set_editor_draft(Some("GitHub".into()));

    h.quit();

    let question = h.workspace.pending_quit();
    assert_eq!(question.draft.as_deref(), Some("GitHub"));
    assert!(question.vaults.is_empty());
    assert!(!h.workspace.begin_quit());
}

#[test]
fn discarding_the_draft_quits() {
    let mut h = harness();
    h.workspace.set_editor_draft(Some(String::new()));
    h.quit();

    h.answer(UnsavedQuit::Discard);

    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
}

#[test]
fn cancelling_keeps_the_draft_and_a_later_quit_asks_again() {
    let mut h = harness();
    h.workspace.set_editor_draft(Some("GitHub".into()));
    h.quit();

    h.answer(UnsavedQuit::Cancel);

    assert!(!h.workspace.is_quit_requested());
    h.quit();
    assert_eq!(h.workspace.pending_quit().draft.as_deref(), Some("GitHub"));
    assert!(!h.workspace.begin_quit());
}

#[test]
fn a_draft_closed_before_quitting_asks_nothing() {
    let mut h = harness();
    h.workspace.set_editor_draft(Some("GitHub".into()));
    h.workspace.set_editor_draft(None);

    h.quit();

    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
}

#[test]
fn a_draft_and_unsaved_vaults_are_asked_about_in_one_question() {
    let mut h = harness();
    h.edit(h.personal);
    h.workspace.set_editor_draft(Some("GitHub".into()));

    h.quit();

    let question = h.workspace.pending_quit();
    assert_eq!(question.vaults, [h.personal]);
    assert_eq!(question.draft.as_deref(), Some("GitHub"));
}

#[test]
fn saving_with_a_draft_saves_the_vaults_and_quits_without_the_draft() {
    let mut h = harness();
    h.edit(h.personal);
    h.workspace.set_editor_draft(Some("GitHub".into()));
    h.quit();

    h.answer(UnsavedQuit::Save);

    assert_eq!(h.storage.writes(), 1);
    assert!(h.workspace.pending_quit().is_empty());
    assert!(h.workspace.begin_quit());
}

#[test]
fn a_failed_save_asks_again_about_the_vault_but_not_the_draft_given_up() {
    let mut h = harness();
    h.edit(h.personal);
    h.workspace.set_editor_draft(Some("GitHub".into()));
    h.quit();
    h.storage.fail_writes(true);

    h.answer(UnsavedQuit::Save);

    let question = h.workspace.pending_quit();
    assert_eq!(question.vaults, [h.personal]);
    assert_eq!(question.draft, None);
    assert!(!h.workspace.begin_quit());
}

#[test]
fn with_autosave_on_a_draft_is_still_asked_about() {
    let mut h = harness_with(AppConfig {
        autosave: true,
        ..AppConfig::default()
    });
    h.edit(h.personal);
    h.workspace.set_editor_draft(Some("GitHub".into()));

    let saves = h.workspace.request_quit();

    // The Vault is being saved: only the draft is asked about.
    let question = h.workspace.pending_quit();
    assert!(question.vaults.is_empty());
    assert_eq!(question.draft.as_deref(), Some("GitHub"));
    run(&mut h.workspace, saves);
    assert!(!h.workspace.begin_quit());
}

#[test]
fn discarding_only_the_draft_still_asks_when_an_autosave_fails() {
    let mut h = harness_with(AppConfig {
        autosave: true,
        ..AppConfig::default()
    });
    h.edit(h.personal);
    h.workspace.set_editor_draft(Some("GitHub".into()));
    h.storage.fail_writes(true);
    let saves = h.workspace.request_quit();

    // Answered while the save runs, about the draft alone.
    h.answer(UnsavedQuit::Discard);
    run(&mut h.workspace, saves);

    // The Vault's changes weren't part of that answer: the failed save is asked about.
    assert_eq!(h.workspace.pending_quit().vaults, [h.personal]);
    assert!(!h.workspace.begin_quit());
}

#[test]
fn locking_never_waits_on_the_draft() {
    let mut h = harness();
    h.workspace.set_editor_draft(Some("GitHub".into()));

    let saves = h.workspace.lock_all(&mut FakeClipboard::default());

    assert!(saves.is_empty());
    assert!(h.workspace.pending_lock().is_none());
    assert_eq!(h.workspace.vaults().count(), 0);
}

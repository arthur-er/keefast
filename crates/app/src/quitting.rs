//! Quitting keefast (ADR 0013) without losing what the user hasn't saved. Every way out goes
//! through [`AppCore::request_quit`]: closing the window with Close to tray off, the Tray's
//! Quit, the `quit` command (Ctrl Q, and "Quit keefast" in the command palette), and any exit
//! Tauri is asked for (`RunEvent::ExitRequested`).
//!
//! The Entry editor's draft lives in the UI, which tells the core when it has one
//! ([`AppCore::set_editor_draft`]). So Rust, which decides every way out, asks about the draft
//! in the same question as unsaved Vaults: one question, even for the ways out the UI never
//! sees (the Tray, the window's close button, the OS), and with no round trip to a window that
//! may be hidden.
//!
//! The Workspace decides as it does for locking a Vault with unsaved changes (ADR 0004): with
//! autosave on they are saved first, and otherwise, or when a save fails, the user is asked to
//! save or discard them, or not to quit (`pendingQuit` in the snapshot, answered with
//! `answer_quit`); the window comes to the front for it, out of the Tray too. keefast then exits
//! only once no save is running, counting the save threads as well, since a Vault that locked
//! while its save ran no longer says it is being saved. Nothing blocks while it waits: the last
//! save to finish, or the answer, is what exits keefast.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use keefast_workspace::{UnsavedQuit, Workspace};

use crate::core::{AppCore, Failures};

/// What quitting waits for, kept by the app beside the Workspace.
#[derive(Debug, Default)]
pub struct QuitWatch {
    /// The saves running on threads of their own.
    saves_in_flight: AtomicUsize,
    /// Whether the user has been brought to the window to answer about unsaved changes, so it
    /// comes to the front once per question rather than on every change.
    asked: AtomicBool,
}

impl QuitWatch {
    /// A save thread is about to start.
    pub fn save_started(&self) {
        self.saves_in_flight.fetch_add(1, Ordering::SeqCst);
    }

    /// A save thread is done, its outcome recorded.
    pub fn save_finished(&self) {
        self.saves_in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    fn saves_in_flight(&self) -> bool {
        self.saves_in_flight.load(Ordering::SeqCst) > 0
    }
}

impl AppCore {
    /// The user, the Tray or the OS asks keefast to quit. It quits at once if nothing is
    /// unsaved or being saved; otherwise it saves first (autosave on), asks in the window, or
    /// waits for the saves running, and quits when they are done.
    pub fn request_quit(self: &Arc<Self>) {
        let saves = self.update(Workspace::request_quit);
        self.run_saves(saves, Failures::Announce);
    }

    /// The user's answer to quitting with unsaved changes. A failed save asks again.
    pub fn answer_quit(self: &Arc<Self>, answer: UnsavedQuit) {
        let saves = self.update(|workspace| workspace.answer_quit(answer));
        self.run_saves(saves, Failures::Announce);
    }

    /// The Entry editor says whether it holds a draft. Nobody is told unless quitting waits for
    /// an answer, which now asks about the draft, or not, or may go ahead: the editor's every
    /// change of heart needn't reload the UI's snapshot.
    pub fn set_editor_draft(&self, draft: Option<String>) {
        let quitting = self.update_quietly(|workspace| {
            workspace.set_editor_draft(draft);
            workspace.is_quit_requested()
        });
        if quitting {
            self.update(|_| ());
        }
    }

    /// Called after every change and every save: brings the window to the front when quitting
    /// now waits for the user's answer, and exits keefast once quitting waits for nothing.
    pub(crate) fn quit_if_ready(&self) {
        let idle = !self.quitting.saves_in_flight();
        let (quit, ask) = self.update_quietly(|workspace| {
            if !workspace.is_quit_requested() {
                return (false, false);
            }
            let ask = !workspace.pending_quit().is_empty();
            (idle && workspace.begin_quit(), ask)
        });
        let asked_before = self.quitting.asked.swap(ask, Ordering::SeqCst);
        if ask && !asked_before {
            self.notifier.bring_to_front();
        }
        if quit {
            self.notifier.quit();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use keefast_core::EntryFields;
    use keefast_workspace::{
        EntryScope, LocalStorage, Revision, StorageError, StorageProvider, StoredFile,
        UnlockSecrets, VaultId, VaultLocation,
    };

    use super::*;
    use crate::core::Launch;
    use crate::core::tests::Recorder;
    use crate::events::AppEvent;

    const FIXTURE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/keepassxc-kdbx4.kdbx"
    );

    /// How long a test waits for a save thread: far longer than a save of the fixture takes.
    const PATIENCE: Duration = Duration::from_secs(5);

    /// Vault files on disk, whose reads and writes can be held until the test lets them go,
    /// so a save stays in flight for as long as a test needs.
    struct HeldStorage {
        disk: LocalStorage,
        gate: Mutex<Option<Receiver<()>>>,
    }

    impl HeldStorage {
        fn new() -> Self {
            Self {
                disk: LocalStorage,
                gate: Mutex::new(None),
            }
        }

        /// Holds the next read or write until the returned sender sends.
        fn hold(&self) -> Sender<()> {
            let (release, gate) = mpsc::channel();
            *self.gate.lock().unwrap() = Some(gate);
            release
        }

        fn wait(&self) {
            if let Some(gate) = self.gate.lock().unwrap().take() {
                let _ = gate.recv();
            }
        }
    }

    impl StorageProvider for HeldStorage {
        fn read(&self, location: &VaultLocation) -> Result<StoredFile, StorageError> {
            self.wait();
            self.disk.read(location)
        }

        fn revision(&self, location: &VaultLocation) -> Result<Revision, StorageError> {
            self.wait();
            self.disk.revision(location)
        }

        fn write(
            &self,
            location: &VaultLocation,
            bytes: &[u8],
            expected: Option<&Revision>,
        ) -> Result<Revision, StorageError> {
            self.wait();
            self.disk.write(location, bytes, expected)
        }

        fn create(&self, location: &VaultLocation, bytes: &[u8]) -> Result<Revision, StorageError> {
            self.disk.create(location, bytes)
        }
    }

    struct Harness {
        core: Arc<AppCore>,
        recorder: Arc<Recorder>,
        storage: Arc<HeldStorage>,
        dir: tempfile::TempDir,
        vault: VaultId,
    }

    /// keefast with the fixture's Vault unlocked from a Vault file of its own.
    fn harness() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let path: PathBuf = dir.path().join("personal.kdbx");
        std::fs::copy(FIXTURE, &path).unwrap();
        let storage = Arc::new(HeldStorage::new());
        let recorder = Arc::new(Recorder::default());
        let workspace = Workspace::new(storage.clone());
        let core = AppCore::new(workspace, Box::new(recorder.clone()), Launch::default());
        let vault = core
            .update(|workspace| {
                workspace.open_vault(
                    &VaultLocation::Local(path),
                    &UnlockSecrets::password("fixture-password"),
                )
            })
            .unwrap();
        Harness {
            core,
            recorder,
            storage,
            dir,
            vault,
        }
    }

    impl Harness {
        /// Retitles an Entry, leaving the Vault with unsaved changes.
        fn edit(&self) {
            let vault = self.vault;
            self.core.update(|workspace| {
                let entry = workspace.visible_entries(EntryScope::Vault(vault))[0]
                    .entry
                    .id();
                let fields = EntryFields {
                    title: "Edited".into(),
                    ..EntryFields::default()
                };
                workspace.update_entry(vault, entry, &fields).unwrap();
            });
        }

        fn quits(&self) -> u32 {
            *self.recorder.quits.lock().unwrap()
        }

        fn fronts(&self) -> u32 {
            *self.recorder.fronts.lock().unwrap()
        }

        fn unsaved(&self) -> bool {
            self.core.read(|workspace| {
                workspace
                    .vault(self.vault)
                    .is_some_and(|open| open.has_unsaved_changes())
            })
        }

        /// Waits for the save threads to be done.
        fn settle(&self) {
            let start = Instant::now();
            while self.core.quitting.saves_in_flight() {
                assert!(start.elapsed() < PATIENCE, "a save never finished");
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn save_failures(&self) -> usize {
            let events = self.recorder.events.lock().unwrap();
            events
                .iter()
                .filter(|event| matches!(event, AppEvent::SaveFailed(_)))
                .count()
        }
    }

    #[test]
    fn quitting_with_nothing_unsaved_exits_at_once() {
        let h = harness();

        h.core.request_quit();

        assert_eq!(h.quits(), 1);
        assert_eq!(h.fronts(), 0);
    }

    #[test]
    fn quitting_with_unsaved_changes_asks_in_the_window_before_it_exits() {
        let h = harness();
        h.edit();

        h.core.request_quit();
        // Asking again, as a second Ctrl Q does, brings nothing more to the front.
        h.core.request_quit();

        assert_eq!(h.quits(), 0);
        // The window comes to the front for the question, out of the Tray if it was hidden.
        assert_eq!(h.fronts(), 1);
        assert_eq!(h.core.read(Workspace::pending_quit).vaults, [h.vault]);
    }

    #[test]
    fn saving_before_quitting_exits_once_the_vault_file_is_written() {
        let h = harness();
        h.edit();
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Save);
        h.settle();

        assert!(!h.unsaved());
        assert_eq!(h.quits(), 1);
    }

    #[test]
    fn a_failed_save_does_not_quit_and_asks_again() {
        let h = harness();
        h.edit();
        h.core.request_quit();
        // The Vault file's folder is gone, so the save fails.
        std::fs::remove_dir_all(h.dir.path()).unwrap();

        h.core.answer_quit(UnsavedQuit::Save);
        h.settle();

        assert_eq!(h.quits(), 0);
        assert_eq!(h.save_failures(), 1);
        assert!(h.unsaved());
        assert_eq!(h.core.read(Workspace::pending_quit).vaults, [h.vault]);
    }

    #[test]
    fn discarding_exits_without_saving() {
        let h = harness();
        h.edit();
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Discard);

        assert_eq!(h.quits(), 1);
        assert!(h.unsaved());
    }

    #[test]
    fn cancelling_keeps_keefast_running_and_a_later_quit_asks_again() {
        let h = harness();
        h.edit();
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Cancel);
        h.edit();

        assert_eq!(h.quits(), 0);
        assert!(h.core.read(Workspace::pending_quit).is_empty());
        h.core.request_quit();
        assert_eq!(h.fronts(), 2);
        assert_eq!(h.quits(), 0);
    }

    #[test]
    fn quitting_waits_for_a_save_in_flight_then_exits() {
        let h = harness();
        h.edit();
        let release = h.storage.hold();
        let save = h
            .core
            .update(|workspace| workspace.begin_save(h.vault).unwrap());
        h.core.run_saves(vec![save], Failures::Quiet);

        h.core.request_quit();
        assert_eq!(h.quits(), 0);
        // The changes are being saved: nothing to ask.
        assert_eq!(h.fronts(), 0);

        release.send(()).unwrap();
        h.settle();
        assert_eq!(h.quits(), 1);
        assert!(!h.unsaved());
    }

    #[test]
    fn quitting_waits_for_the_save_of_a_vault_that_locked_while_it_ran() {
        let h = harness();
        // A check of the Vault file for changes made elsewhere, held mid-read.
        h.core
            .update(|workspace| workspace.vault_file_changed(h.vault));
        let release = h.storage.hold();
        h.core.autosave();
        // Nothing is unsaved, so the Vault locks at once, and stops saying it is being saved.
        h.core
            .lock_with(|workspace, clipboard| workspace.lock_vault(h.vault, clipboard));
        assert!(h.core.read(|workspace| workspace.vault(h.vault).is_none()));

        h.core.request_quit();
        assert_eq!(h.quits(), 0);

        release.send(()).unwrap();
        h.settle();
        assert_eq!(h.quits(), 1);
    }

    /// What the question about quitting asks of the Entry editor's draft, if anything.
    fn asked_draft(h: &Harness) -> Option<String> {
        h.core.read(Workspace::pending_quit).draft
    }

    fn changes_told(h: &Harness) -> usize {
        let events = h.recorder.events.lock().unwrap();
        events
            .iter()
            .filter(|event| matches!(event, AppEvent::WorkspaceChanged(_)))
            .count()
    }

    // Ctrl Q and "Quit keefast" (the `quit` command), the Tray's Quit and any exit Tauri is asked
    // for each call `request_quit`; closing the window goes through `tray::close_window`.

    #[test]
    fn quitting_with_a_dirty_entry_editor_draft_asks_in_the_window_first() {
        let h = harness();
        h.core.set_editor_draft(Some("GitHub".into()));

        h.core.request_quit();

        assert_eq!(h.quits(), 0);
        assert_eq!(h.fronts(), 1);
        assert_eq!(asked_draft(&h).as_deref(), Some("GitHub"));
    }

    #[test]
    fn closing_the_window_with_close_to_tray_off_asks_about_the_draft() {
        let h = harness();
        h.core
            .update(|workspace| workspace.set_close_to_tray(false));
        h.core.set_editor_draft(Some(String::new()));

        let action = crate::tray::close_window(&h.core, true);

        assert_eq!(action, crate::tray::CloseAction::Quit);
        assert_eq!(h.quits(), 0);
        assert_eq!(h.fronts(), 1);
        assert_eq!(asked_draft(&h).as_deref(), Some(""));
    }

    #[test]
    fn closing_the_window_to_the_tray_keeps_the_draft_and_asks_nothing() {
        let h = harness();
        h.core.update(|workspace| workspace.set_close_to_tray(true));
        h.core.set_editor_draft(Some("GitHub".into()));

        let action = crate::tray::close_window(&h.core, true);

        assert_eq!(action, crate::tray::CloseAction::Hide);
        assert!(!h.core.read(Workspace::is_quit_requested));
        assert_eq!(h.quits(), 0);
        assert_eq!(h.fronts(), 0);
    }

    #[test]
    fn with_a_draft_and_unsaved_changes_quitting_asks_once() {
        let h = harness();
        h.edit();
        h.core.set_editor_draft(Some("GitHub".into()));

        h.core.request_quit();

        assert_eq!(h.fronts(), 1);
        let question = h.core.read(Workspace::pending_quit);
        assert_eq!(question.vaults, [h.vault]);
        assert_eq!(question.draft.as_deref(), Some("GitHub"));
        // Discarding answers for both.
        h.core.answer_quit(UnsavedQuit::Discard);
        assert_eq!(h.quits(), 1);
    }

    #[test]
    fn cancelling_keeps_keefast_running_with_the_draft() {
        let h = harness();
        h.core.set_editor_draft(Some("GitHub".into()));
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Cancel);

        assert_eq!(h.quits(), 0);
        assert_eq!(asked_draft(&h), None);
        // The draft is still there: the next quit asks about it again.
        h.core.request_quit();
        assert_eq!(asked_draft(&h).as_deref(), Some("GitHub"));
        assert_eq!(h.fronts(), 2);
    }

    #[test]
    fn discarding_the_draft_exits() {
        let h = harness();
        h.core.set_editor_draft(Some("GitHub".into()));
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Discard);

        assert_eq!(h.quits(), 1);
    }

    #[test]
    fn saving_with_a_draft_saves_the_vault_and_exits_without_the_draft() {
        let h = harness();
        h.edit();
        h.core.set_editor_draft(Some("GitHub".into()));
        h.core.request_quit();

        h.core.answer_quit(UnsavedQuit::Save);
        h.settle();

        assert!(!h.unsaved());
        assert_eq!(h.quits(), 1);
    }

    #[test]
    fn a_closed_editor_lets_keefast_quit_at_once() {
        let h = harness();
        h.core.set_editor_draft(Some("GitHub".into()));
        h.core.set_editor_draft(None);

        h.core.request_quit();

        assert_eq!(h.quits(), 1);
        assert_eq!(h.fronts(), 0);
    }

    #[test]
    fn the_draft_reaches_the_ui_only_while_quitting_waits() {
        let h = harness();
        let before = changes_told(&h);

        h.core.set_editor_draft(Some("GitHub".into()));
        assert_eq!(changes_told(&h), before);

        // A draft that appears while quitting waits for a save is asked about.
        h.edit();
        let release = h.storage.hold();
        let save = h
            .core
            .update(|workspace| workspace.begin_save(h.vault).unwrap());
        h.core.run_saves(vec![save], Failures::Quiet);
        h.core.set_editor_draft(None);
        h.core.request_quit();
        assert_eq!(h.fronts(), 0);
        let told = changes_told(&h);
        h.core.set_editor_draft(Some("GitHub".into()));
        assert_eq!(changes_told(&h), told + 1);
        assert_eq!(h.fronts(), 1);

        release.send(()).unwrap();
        h.settle();
        assert_eq!(h.quits(), 0);
    }

    #[test]
    fn locking_never_waits_on_the_draft() {
        let h = harness();
        h.core.set_editor_draft(Some("GitHub".into()));

        h.core
            .lock_with(|workspace, clipboard| workspace.lock_all(clipboard));

        assert!(h.core.read(|workspace| workspace.vault(h.vault).is_none()));
        assert_eq!(h.fronts(), 0);
    }
}

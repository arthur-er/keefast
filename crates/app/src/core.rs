//! The app's state: the Workspace behind a mutex, and everything that must happen after it
//! changes. Every change goes through [`AppCore::update`], which, once the Workspace is let go
//! of, sends the browsers what the Workspace has for them, starts favicon downloads, tells the UI
//! about Merges and browser requests, and emits `WorkspaceChanged` with a new revision. Saves and
//! other slow work run on threads of their own, never holding the Workspace while they wait.
//!
//! A Merge can bring in a Default agent policy of always allow from a copy of the Vault an older
//! keefast saved, so each Merged Vault is migrated to Standing approvals at once (ADR 0016), and
//! the migration autosaved with the Merge.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};
use std::thread;
use std::time::Duration;

use keefast_agent::AgentSettingsExt;
use keefast_plugins::{PluginHost, PluginStore};
use keefast_workspace::{
    Clipboard, FormFill, Outgoing, PendingFavicon, PendingSave, UnlockedVault, UnsavedLock,
    VaultId, VaultLocation, Workspace,
};

use crate::agent_hosts::AgentHosts;
use crate::browser::BrowserBridge;
use crate::clipboard::SystemClipboard;
use crate::clipboard_timer::ClipboardTimer;
use crate::error::{ApiError, ApiResult};
use crate::events::{
    AppEvent, BrowserRequest, BrowserRequestKind, ClipboardCleared, Launched, MergeNotice,
    Notifier, SaveFailed, WorkspaceChanged,
};
use crate::in_app_agents::InAppAgents;
use crate::merge_notice;
use crate::quitting::QuitWatch;

/// What the command line asked to open first.
#[derive(Debug, Clone, Default)]
pub struct Launch {
    pub vault_file: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
}

/// Whether a failed save is announced with a `SaveFailed` event, or only shows in the save
/// status: background syncs and autosaves fail quietly, or an offline Dropbox would announce
/// itself every few minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failures {
    Announce,
    Quiet,
}

pub struct AppCore {
    workspace: Mutex<Workspace>,
    /// The system clipboard, or a fake one in tests.
    clipboard: Mutex<Box<dyn Clipboard + Send>>,
    revision: AtomicU32,
    pub(crate) notifier: Box<dyn Notifier>,
    /// Where favicon downloads are queued for the download threads, once they run.
    favicons: Mutex<Option<std::sync::mpsc::Sender<PendingFavicon>>>,
    pub(crate) browser: Mutex<BrowserBridge>,
    /// The browser requests the UI was last told about.
    shown_requests: Mutex<Requests>,
    /// Clears what keefast copied once its wait is over.
    clipboard_timer: ClipboardTimer,
    /// What the command line asked to open first: keefast's own, or a later launch's.
    launch: Mutex<Launch>,
    /// Counts the later launches that asked for a Vault file, so the UI can tell them apart.
    launches: AtomicU32,
    /// The Plugins keefast runs: the enabled ones of `plugin_store`.
    plugins: RwLock<PluginHost>,
    /// The installed Plugins, and what the user agreed to for each. Locked before `plugins`.
    plugin_store: Mutex<PluginStore>,
    /// The Headless hosts this desktop is an Approver for, and their prompts. Never locked
    /// while waiting for the Workspace, nor the other way round.
    agent_hosts: Mutex<AgentHosts>,
    /// Agents on this computer, served from the unlocked Vaults (`keefast-agent mcp`).
    in_app_agents: InAppAgents,
    /// The saves keefast waits for before it quits, and whether it asked about unsaved changes.
    pub(crate) quitting: QuitWatch,
}

/// The browser requests waiting for the user, by number: the one put to the user now of each
/// kind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Requests {
    pairing: Option<u64>,
    access: Option<u64>,
    login: Option<u64>,
}

impl Requests {
    fn of(workspace: &Workspace) -> Self {
        Self {
            pairing: workspace
                .pending_pairing()
                .map(|pending| pending.id.as_u64()),
            access: workspace
                .pending_access()
                .map(|pending| pending.id.as_u64()),
            login: workspace.pending_login().map(|pending| pending.id.as_u64()),
        }
    }

    /// The request put to the user now: a Pairing request over an Access request over a
    /// captured login, as the GPUI app asked them.
    fn front(self) -> Option<(BrowserRequestKind, u64)> {
        let kinds = [
            (BrowserRequestKind::Pairing, self.pairing),
            (BrowserRequestKind::Access, self.access),
            (BrowserRequestKind::Login, self.login),
        ];
        kinds
            .into_iter()
            .find_map(|(kind, id)| id.map(|id| (kind, id)))
    }

    /// The kind of request to put to the user now, if it isn't the one put to them `before`.
    fn news_since(self, before: Self) -> Option<BrowserRequestKind> {
        let front = self.front()?;
        (Some(front) != before.front()).then_some(front.0)
    }
}

/// What an update leaves to do once the Workspace is let go of.
struct Aftermath {
    messages: Vec<Outgoing>,
    favicons: Vec<PendingFavicon>,
    merges: Vec<MergeNotice>,
    requests: Requests,
    clipboard_cleared: bool,
}

/// keefast's own Plugins alone, until [`AppCore::use_plugin_store`] runs the installed ones too.
/// Every host keeps keefast's shortcuts (`shortcuts.json`) from the Plugins it loads.
/// Every host keeps the keys the user gave keefast's shortcuts from them too.
fn bundled_plugin_host(user_shortcuts: &[String]) -> PluginHost {
    let reserved: Vec<&str> = user_shortcuts.iter().map(String::as_str).collect();
    let host = PluginHost::bundled_reserving(&reserved);
    say_refused_shortcuts(&host);
    host
}

/// The keys the user gave keefast's shortcuts in Settings.
fn user_shortcuts(workspace: &Workspace) -> Vec<String> {
    workspace.shortcuts().values().flatten().cloned().collect()
}

/// Says on stderr which shortcuts Plugins couldn't have, and why. Settings → Plugins shows it on
/// the Plugin's row too; the commands are still in the command palette, without keys.
fn say_refused_shortcuts(host: &PluginHost) {
    for refused in host.refused_shortcuts() {
        eprintln!("keefast: {refused}");
    }
}

/// What the Companion extension may fill into forms other than logins: the facets of the running
/// Plugins granted browser fill, as the Workspace's browser protocol reads them.
fn form_fills(host: &PluginHost) -> Vec<FormFill> {
    host.browser_fills()
        .into_iter()
        .map(|fill| FormFill {
            form: fill.form.as_str().to_owned(),
            detect: fill.detect,
            fields: fill
                .fields
                .into_iter()
                .map(|(name, token)| (name, token.as_str().to_owned()))
                .collect(),
        })
        .collect()
}

impl AppCore {
    pub fn new(workspace: Workspace, notifier: Box<dyn Notifier>, launch: Launch) -> Arc<Self> {
        Self::with_clipboard(
            workspace,
            Box::new(SystemClipboard::default()),
            notifier,
            launch,
        )
    }

    /// [`Self::new`] with another clipboard than the system's, as tests need.
    pub(crate) fn with_clipboard(
        mut workspace: Workspace,
        clipboard: Box<dyn Clipboard + Send>,
        notifier: Box<dyn Notifier>,
        launch: Launch,
    ) -> Arc<Self> {
        let plugins = bundled_plugin_host(&user_shortcuts(&workspace));
        workspace.set_form_fills(form_fills(&plugins));
        Arc::new(Self {
            workspace: Mutex::new(workspace),
            clipboard: Mutex::new(clipboard),
            revision: AtomicU32::new(0),
            notifier,
            favicons: Mutex::new(None),
            browser: Mutex::new(BrowserBridge::default()),
            shown_requests: Mutex::new(Requests::default()),
            clipboard_timer: ClipboardTimer::default(),
            launch: Mutex::new(launch),
            launches: AtomicU32::new(0),
            plugins: RwLock::new(plugins),
            plugin_store: Mutex::new(PluginStore::bundled_only()),
            agent_hosts: Mutex::new(AgentHosts::empty()),
            in_app_agents: InAppAgents::new(keefast_agent::ApproverHub::new()),
            quitting: QuitWatch::default(),
        })
    }

    /// Runs the Plugins installed in `store` from now on, in place of keefast's own alone.
    pub fn use_plugin_store(&self, mut store: PluginStore) {
        let reserved = self.read(user_shortcuts);
        let mut host = PluginHost::new();
        host.reserve_shortcuts(&reserved.iter().map(String::as_str).collect::<Vec<_>>());
        store.load(&mut host);
        say_refused_shortcuts(&host);
        let fills = form_fills(&host);
        {
            let mut current = self.plugin_store();
            *current = store;
            *self.plugins.write().unwrap_or_else(PoisonError::into_inner) = host;
        }
        // After letting the Plugins go, so no lock is held while waiting for the Workspace.
        self.workspace().set_form_fills(fills);
    }

    fn plugin_store(&self) -> MutexGuard<'_, PluginStore> {
        // Changes to the store are made whole or not at all: go on after a panic.
        self.plugin_store
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// What the command line asked to open first, and which launch asked: 0 for keefast's own,
    /// then one more for each later launch that asked for a Vault file.
    pub fn launch(&self) -> (Launch, u32) {
        let launch = self.launch.lock().unwrap_or_else(PoisonError::into_inner);
        (launch.clone(), self.launches.load(Ordering::SeqCst))
    }

    /// keefast was launched again, and that launch handed over its command line, as keefast runs
    /// once (ADR 0013). The window comes to the front; a Vault file it names is offered to
    /// unlock, unless it is unlocked already.
    pub fn launched_again(&self, launch: Launch) {
        self.notifier.bring_to_front();
        let Some(vault_file) = launch.vault_file.clone() else {
            return;
        };
        let location = VaultLocation::Local(vault_file);
        if self.read(|workspace| workspace.open_vault_at(&location).is_some()) {
            return;
        }
        *self.launch.lock().unwrap_or_else(PoisonError::into_inner) = launch;
        self.launches.fetch_add(1, Ordering::SeqCst);
        self.notifier.emit(AppEvent::Launched(Launched {}));
    }

    pub fn plugins(&self) -> RwLockReadGuard<'_, PluginHost> {
        self.plugins.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the installed Plugins.
    pub fn read_plugins<R>(&self, read: impl FnOnce(&PluginStore, &PluginHost) -> R) -> R {
        let store = self.plugin_store();
        read(&store, &self.plugins())
    }

    /// Installs, enables, disables or removes Plugins, then tells the UI, whose Entries may now
    /// have facets they hadn't, or lack ones they had.
    pub fn change_plugins<R>(
        &self,
        change: impl FnOnce(&mut PluginStore, &mut PluginHost) -> R,
    ) -> R {
        let (result, fills) = {
            let mut store = self.plugin_store();
            let mut host = self.plugins.write().unwrap_or_else(PoisonError::into_inner);
            let result = change(&mut store, &mut host);
            (result, form_fills(&host))
        };
        self.update(|workspace| workspace.set_form_fills(fills));
        result
    }

    pub(crate) fn agent_hosts(&self) -> MutexGuard<'_, AgentHosts> {
        // Changes to the hosts are made whole or not at all: go on after a panic.
        self.agent_hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn in_app_agents(&self) -> &InAppAgents {
        &self.in_app_agents
    }

    /// Tells the UI the Agent hosts or their prompts changed, and brings keefast to the front
    /// for a prompt it hasn't put to the user yet.
    pub(crate) fn agent_hosts_changed(&self, new_prompt: bool) {
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.notifier
            .emit(AppEvent::WorkspaceChanged(WorkspaceChanged { revision }));
        if new_prompt {
            self.notifier.bring_to_front();
        }
    }

    /// Brings keefast's window to the front, from the Tray if it is hidden there, as the Companion
    /// extension's Open keefast asks (`keefast-focus-app`).
    pub fn bring_to_front(&self) {
        self.notifier.bring_to_front();
    }

    /// The revision the UI was last told about.
    pub fn revision(&self) -> u32 {
        self.revision.load(Ordering::SeqCst)
    }

    fn workspace(&self) -> MutexGuard<'_, Workspace> {
        // A panic while holding it leaves the Workspace as consistent as it was: go on.
        self.workspace
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the Workspace. Changes nothing, so tells the UI nothing.
    pub fn read<R>(&self, read: impl FnOnce(&Workspace) -> R) -> R {
        read(&self.workspace())
    }

    /// Changes the Workspace in a way nothing outside it sees, such as noting the user's
    /// activity or remembering pane widths: the UI and the browsers aren't told.
    pub fn update_quietly<R>(&self, change: impl FnOnce(&mut Workspace) -> R) -> R {
        change(&mut self.workspace())
    }

    /// Changes the Workspace, then tells the browsers and the UI what changed.
    pub fn update<R>(&self, change: impl FnOnce(&mut Workspace) -> R) -> R {
        self.update_with_clipboard(|workspace, _| change(workspace))
    }

    /// [`Self::update`] for changes that copy to or clear the clipboard.
    pub fn update_with_clipboard<R>(
        &self,
        change: impl FnOnce(&mut Workspace, &mut dyn Clipboard) -> R,
    ) -> R {
        let (result, after) = {
            let mut workspace = self.workspace();
            let had_copy = workspace.clipboard_clears_in().is_some();
            let result = {
                let mut clipboard = self
                    .clipboard
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                change(&mut workspace, clipboard.as_mut())
            };
            (result, Self::aftermath(&mut workspace, had_copy))
        };
        self.dispatch(after);
        result
    }

    fn aftermath(workspace: &mut Workspace, had_copy: bool) -> Aftermath {
        let merges = workspace.take_merges();
        for merge in &merges {
            migrate_always_allow(workspace, merge.vault);
        }
        let merges = merges
            .into_iter()
            .map(|merge| {
                // The Vault may have locked since it was Merged.
                let name = vault_name(workspace, merge.vault);
                MergeNotice {
                    vault: merge.vault.into(),
                    message: merge_notice::describe(&name, &merge.summary),
                    vault_name: name,
                }
            })
            .collect();
        Aftermath {
            messages: workspace.take_browser_messages(),
            favicons: workspace.begin_favicon_downloads(),
            merges,
            requests: Requests::of(workspace),
            clipboard_cleared: had_copy && workspace.clipboard_clears_in().is_none(),
        }
    }

    fn dispatch(&self, after: Aftermath) {
        self.browser
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(after.messages);
        if !after.favicons.is_empty()
            && let Some(queue) = &*self.favicons.lock().unwrap_or_else(PoisonError::into_inner)
        {
            for download in after.favicons {
                let _ = queue.send(download);
            }
        }
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        self.notifier
            .emit(AppEvent::WorkspaceChanged(WorkspaceChanged { revision }));
        for merge in after.merges {
            self.notifier.emit(AppEvent::MergeNotice(merge));
        }
        let news = {
            let mut shown = self
                .shown_requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let news = after.requests.news_since(*shown);
            *shown = after.requests;
            news
        };
        if let Some(kind) = news {
            self.notifier
                .emit(AppEvent::BrowserRequest(BrowserRequest { kind }));
            self.notifier.bring_to_front();
        }
        if after.clipboard_cleared {
            // Nothing is left to clear: the timer can sleep until the next copy.
            self.clipboard_timer.wake();
            self.notifier
                .emit(AppEvent::ClipboardCleared(ClipboardCleared {}));
        }
        self.quit_if_ready();
    }

    /// Hands favicon downloads to the download threads from now on.
    pub(crate) fn queue_favicons_to(&self, queue: std::sync::mpsc::Sender<PendingFavicon>) {
        *self.favicons.lock().unwrap_or_else(PoisonError::into_inner) = Some(queue);
    }

    /// Adds a Vault just unlocked or created, as [`Workspace::add_unlocked`] does, and migrates
    /// a Default agent policy of always allow it holds before any Agent can use it, autosaving
    /// the change. A Vault file keefast can't watch for changes made elsewhere is logged.
    pub fn add_unlocked(self: &Arc<Self>, unlocked: UnlockedVault) -> Option<VaultId> {
        let (added, migrated, unwatched) = self.update(|workspace| {
            let added = workspace.add_unlocked(unlocked);
            let migrated = added.is_some_and(|vault| migrate_always_allow(workspace, vault));
            let unwatched = added.and_then(|vault| workspace.vault(vault)?.watch_error());
            (added, migrated, unwatched)
        });
        if let Some(error) = unwatched {
            // Its own words, never the OS's, which may hold the Vault file's path.
            self.notifier.log(&format!(
                "can't watch a Vault file for changes made elsewhere: {error}"
            ));
        }
        if migrated {
            self.autosave();
        }
        added
    }

    /// Answers whether to save the Vault's unsaved changes before it locks, and runs the save if
    /// asked to. A Vault kept open by Cancel had no migration after a Merge made while it waited
    /// to lock, since it was shut to Agents and edits then: it is migrated now.
    pub fn answer_lock(self: &Arc<Self>, vault: VaultId, answer: UnsavedLock) {
        let (save, migrated) = self.update(|workspace| {
            let save = workspace.answer_lock(vault, answer);
            let migrated = answer == UnsavedLock::Cancel && migrate_always_allow(workspace, vault);
            (save, migrated)
        });
        self.run_saves(save.into_iter().collect(), Failures::Announce);
        if migrated {
            self.autosave();
        }
    }

    /// Runs an edit, then autosaves if it went through.
    pub fn edit<T, E>(
        self: &Arc<Self>,
        edit: impl FnOnce(&mut Workspace) -> Result<T, E>,
    ) -> ApiResult<T>
    where
        ApiError: From<E>,
    {
        let result = self.update(edit);
        if result.is_ok() {
            self.autosave();
        }
        result.map_err(ApiError::from)
    }

    /// With autosave on, saves every Vault with unsaved changes, and Merges in changes made to
    /// Vault files elsewhere. Call it after edits.
    pub fn autosave(self: &Arc<Self>) {
        let saves = self.update(Workspace::begin_autosaves);
        self.run_saves(saves, Failures::Quiet);
    }

    /// Encrypts and writes off the caller's thread, each save on a thread of its own; edits
    /// made meanwhile are autosaved afterwards.
    pub fn run_saves(self: &Arc<Self>, saves: Vec<PendingSave>, failures: Failures) {
        for save in saves {
            let core = Arc::clone(self);
            self.quitting.save_started();
            thread::spawn(move || {
                let vault = save.vault_id();
                let finished = save.run();
                // A failure shows in the save status; the Vault stays unsaved.
                let failed = core.update(|workspace| {
                    let result = workspace.finish_save(finished);
                    result
                        .err()
                        .map(|error| (vault_name(workspace, vault), ApiError::from(error)))
                });
                if let (Some((vault_name, error)), Failures::Announce) = (failed, failures) {
                    core.notifier.emit(AppEvent::SaveFailed(SaveFailed {
                        vault: vault.into(),
                        vault_name,
                        message: error.message,
                    }));
                }
                core.autosave();
                // After the autosave, so keefast quitting waits for the saves it started too.
                core.quitting.save_finished();
                core.quit_if_ready();
            });
        }
    }

    /// Locks with `lock`, then runs the saves of the Vaults to save before they lock.
    pub fn lock_with(
        self: &Arc<Self>,
        lock: impl FnOnce(&mut Workspace, &mut dyn Clipboard) -> Vec<PendingSave>,
    ) {
        let saves = self.update_with_clipboard(lock);
        self.run_saves(saves, Failures::Quiet);
    }

    /// Has the clipboard timer clear what was just copied once its time comes, rather than
    /// what was copied before it.
    pub fn clear_clipboard_when_due(self: &Arc<Self>) {
        self.clipboard_timer.start_or_wake(self);
    }

    /// Clears what keefast copied if its wait is over, and says how long until the clipboard is
    /// due next, if it will be. The clipboard timer calls it each time it wakes.
    pub(crate) fn clear_clipboard_if_due(&self) -> Option<Duration> {
        if self.read(Workspace::clipboard_clears_in) == Some(Duration::ZERO) {
            self.update_with_clipboard(|workspace, clipboard| {
                workspace.clear_clipboard_if_due(clipboard);
            });
        }
        self.read(Workspace::clipboard_clears_in)
    }

    /// Clears what keefast copied without waiting, unless something else was copied since: when
    /// the user asks to, and when quitting, so nothing copied outlives the app.
    pub fn clear_clipboard_now(&self) {
        self.update_with_clipboard(|workspace, clipboard| workspace.clear_clipboard_now(clipboard));
    }

    /// Ends the clipboard timer as keefast exits, so it clears nothing afterwards.
    pub fn stop_clipboard_timer(&self) {
        self.clipboard_timer.stop();
    }
}

/// Migrates the Vault's Default agent policy of always allow, which an older keefast stored, to
/// Standing approvals, if it has one: when the Vault is unlocked, after each Merge, and when a
/// lock it waited on is cancelled. Whether it
/// changed the Vault, which autosave then saves. Until it is saved, the Vault in memory decides
/// uses by the migrated settings, and always allow never allows by itself anyway.
fn migrate_always_allow(workspace: &mut Workspace, vault: VaultId) -> bool {
    // A Vault locked since, or never unlocked, has nothing to migrate until it is.
    workspace.migrate_always_allow(vault).unwrap_or(false)
}

/// What a Vault is called, unlocked or locked; empty once it is gone.
pub fn vault_name(workspace: &Workspace, vault: VaultId) -> String {
    workspace
        .vault(vault)
        .map(|open| open.display_name())
        .or_else(|| {
            workspace
                .locked_vault(vault)
                .map(|locked| locked.display_name())
        })
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    use keefast_core::{Argon2, Cipher, Encryption, Kdf};
    use keefast_workspace::{
        Clock, LocalStorage, NewVault, Revision, StorageError, StorageProvider, StoredFile,
        UnlockSecrets, Watch, WatchError,
    };

    use super::*;

    /// Records what the core emits.
    #[derive(Default)]
    pub struct Recorder {
        pub events: Mutex<Vec<AppEvent>>,
        pub fronts: Mutex<u32>,
        pub quits: Mutex<u32>,
        pub logs: Mutex<Vec<String>>,
    }

    impl Notifier for Arc<Recorder> {
        fn emit(&self, event: AppEvent) {
            self.events.lock().unwrap().push(event);
        }

        fn bring_to_front(&self) {
            *self.fronts.lock().unwrap() += 1;
        }

        fn quit(&self) {
            *self.quits.lock().unwrap() += 1;
        }

        fn log(&self, line: &str) {
            self.logs.lock().unwrap().push(line.to_owned());
        }
    }

    pub fn core() -> (Arc<AppCore>, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let workspace = Workspace::new(Arc::new(keefast_workspace::LocalStorage));
        let core = AppCore::new(workspace, Box::new(recorder.clone()), Launch::default());
        (core, recorder)
    }

    #[test]
    fn the_card_gets_every_shortcut_it_asks_for() {
        assert!(bundled_plugin_host(&[]).refused_shortcuts().is_empty());
    }

    #[test]
    fn keys_the_user_gave_keefasts_shortcuts_are_kept_from_plugins() {
        let host = bundled_plugin_host(&["Ctrl Shift C".to_owned()]);
        assert_eq!(
            host.refused_shortcuts()[0].reason.to_string(),
            "Ctrl Shift C is one of keefast's own shortcuts"
        );
    }

    #[test]
    fn every_update_tells_the_ui_with_a_higher_revision() {
        let (core, recorder) = core();

        core.update(|workspace| workspace.note_activity());
        core.update(|workspace| workspace.note_activity());

        let revisions: Vec<u32> = recorder
            .events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                AppEvent::WorkspaceChanged(changed) => Some(changed.revision),
                _ => None,
            })
            .collect();
        assert_eq!(revisions, [1, 2]);
        assert_eq!(core.revision(), 2);
    }

    #[test]
    fn a_later_launch_comes_to_the_front_and_offers_its_vault_file() {
        let (core, recorder) = core();

        core.launched_again(Launch::default());
        assert_eq!(*recorder.fronts.lock().unwrap(), 1);
        assert!(recorder.events.lock().unwrap().is_empty());
        assert_eq!(core.launch().1, 0);

        core.launched_again(Launch {
            vault_file: Some(PathBuf::from("/vaults/work.kdbx")),
            key_file: None,
        });
        assert_eq!(*recorder.fronts.lock().unwrap(), 2);
        assert!(matches!(
            recorder.events.lock().unwrap().as_slice(),
            [AppEvent::Launched(_)]
        ));
        let (launch, number) = core.launch();
        assert_eq!(launch.vault_file, Some(PathBuf::from("/vaults/work.kdbx")));
        assert_eq!(number, 1);
    }

    /// Local Vault files, none of which the OS can watch, as on some network mounts.
    struct Unwatchable;

    impl StorageProvider for Unwatchable {
        fn read(&self, location: &VaultLocation) -> Result<StoredFile, StorageError> {
            LocalStorage.read(location)
        }

        fn write(
            &self,
            location: &VaultLocation,
            bytes: &[u8],
            expected: Option<&Revision>,
        ) -> Result<Revision, StorageError> {
            LocalStorage.write(location, bytes, expected)
        }

        fn create(&self, location: &VaultLocation, bytes: &[u8]) -> Result<Revision, StorageError> {
            LocalStorage.create(location, bytes)
        }

        fn watch(
            &self,
            _location: &VaultLocation,
            _on_change: Arc<dyn Fn() + Send + Sync>,
        ) -> Result<Option<Watch>, WatchError> {
            Err(WatchError::Unsupported)
        }
    }

    /// A core over [`Unwatchable`] Vault files, watching them as the app does.
    fn unwatchable_core() -> (Arc<AppCore>, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let mut workspace = Workspace::new(Arc::new(Unwatchable));
        workspace.watch_vault_files(|_| {});
        let core = AppCore::new(workspace, Box::new(recorder.clone()), Launch::default());
        (core, recorder)
    }

    const UNWATCHED_LOG: &str = "can't watch a Vault file for changes made elsewhere: \
                                 the OS can't watch the Vault file's folder";

    #[test]
    fn a_vault_file_that_cant_be_watched_is_logged_when_its_vault_is_unlocked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        let (core, recorder) = unwatchable_core();

        let pending = core
            .read(|workspace| {
                workspace.begin_open(
                    VaultLocation::Local(path.clone()),
                    UnlockSecrets::password("fixture-password"),
                )
            })
            .unwrap();
        core.add_unlocked(pending.unlock().unwrap()).unwrap();

        assert_eq!(*recorder.logs.lock().unwrap(), [UNWATCHED_LOG]);
    }

    #[test]
    fn a_vault_file_that_cant_be_watched_is_logged_when_its_vault_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.kdbx");
        let (core, recorder) = unwatchable_core();

        let new = NewVault {
            name: "New".into(),
            secrets: UnlockSecrets::password("new-password"),
            // Cheap to derive, so the test stays fast in debug.
            encryption: Encryption {
                cipher: Cipher::ChaCha20,
                kdf: Kdf::Argon2id(Argon2 {
                    memory: 1024 * 1024,
                    iterations: 2,
                    parallelism: 2,
                }),
            },
        };
        let pending = core
            .read(|workspace| workspace.begin_create(VaultLocation::Local(path.clone()), new))
            .unwrap();
        core.add_unlocked(pending.create().unwrap()).unwrap();

        let logs = recorder.logs.lock().unwrap();
        assert_eq!(*logs, [UNWATCHED_LOG]);
        assert!(!logs[0].contains(&*dir.path().to_string_lossy()));
    }

    #[test]
    fn reading_tells_the_ui_nothing() {
        let (core, recorder) = core();

        core.read(|workspace| workspace.vaults().count());

        assert!(recorder.events.lock().unwrap().is_empty());
    }

    #[test]
    fn a_new_pairing_request_comes_first_and_is_announced_once() {
        let none = Requests::default();
        let access = Requests {
            access: Some(0),
            ..none
        };
        let both = Requests {
            pairing: Some(3),
            ..access
        };

        assert_eq!(access.news_since(none), Some(BrowserRequestKind::Access));
        assert_eq!(access.news_since(access), None);
        assert_eq!(both.news_since(access), Some(BrowserRequestKind::Pairing));
        assert_eq!(access.news_since(both), Some(BrowserRequestKind::Access));
        assert_eq!(none.news_since(both), None);
    }

    /// A clock the test moves by hand.
    pub struct FakeClock(Mutex<SystemTime>);

    impl FakeClock {
        pub fn advance(&self, by: Duration) {
            *self.0.lock().unwrap() += by;
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> SystemTime {
            *self.0.lock().unwrap()
        }
    }

    /// A clipboard in memory, shared with the test, recording what keefast did to it.
    #[derive(Clone, Default)]
    pub struct FakeClipboard(Arc<Mutex<Copied>>);

    #[derive(Default)]
    struct Copied {
        text: Option<String>,
        /// The `sensitive` flag of every write.
        writes: Vec<bool>,
        clears: usize,
    }

    impl FakeClipboard {
        pub fn text(&self) -> Option<String> {
            self.0.lock().unwrap().text.clone()
        }

        /// Whether the last write asked to be kept out of clipboard history.
        pub fn last_sensitive(&self) -> Option<bool> {
            self.0.lock().unwrap().writes.last().copied()
        }

        pub fn clears(&self) -> usize {
            self.0.lock().unwrap().clears
        }

        /// Something else puts `text` on the clipboard, as when the user copies elsewhere.
        pub fn copy_elsewhere(&self, text: &str) {
            self.0.lock().unwrap().text = Some(text.to_owned());
        }
    }

    impl Clipboard for FakeClipboard {
        fn read_text(&self) -> Option<String> {
            self.text()
        }

        fn write_text(&mut self, text: &str, sensitive: bool) {
            let mut copied = self.0.lock().unwrap();
            copied.text = Some(text.to_owned());
            copied.writes.push(sensitive);
        }

        fn clear(&mut self) {
            let mut copied = self.0.lock().unwrap();
            copied.text = None;
            copied.clears += 1;
        }
    }

    pub struct Copying {
        pub core: Arc<AppCore>,
        pub clock: Arc<FakeClock>,
        pub clipboard: FakeClipboard,
        pub recorder: Arc<Recorder>,
    }

    /// A core with a fake clock and clipboard, clearing copies after 30 seconds.
    pub fn copying() -> Copying {
        let clock = Arc::new(FakeClock(Mutex::new(
            UNIX_EPOCH + Duration::from_secs(1_800_000_000),
        )));
        let clipboard = FakeClipboard::default();
        let recorder = Arc::new(Recorder::default());
        let workspace = Workspace::with_clock(Arc::new(LocalStorage), clock.clone());
        let core = AppCore::with_clipboard(
            workspace,
            Box::new(clipboard.clone()),
            Box::new(recorder.clone()),
            Launch::default(),
        );
        Copying {
            core,
            clock,
            clipboard,
            recorder,
        }
    }

    impl Copying {
        /// Copies `text` as the copy commands do, starting the clipboard timer.
        fn copy(&self, text: &str) {
            self.core
                .update_with_clipboard(|workspace, clipboard| {
                    workspace.copy_text(clipboard, text, true)
                })
                .unwrap();
            self.core.clear_clipboard_when_due();
            self.core.clipboard_timer.wake_and_settle();
        }

        /// Moves the clock on, and lets the clipboard timer see it.
        fn wait(&self, seconds: u64) {
            self.clock.advance(Duration::from_secs(seconds));
            self.core.clipboard_timer.wake_and_settle();
        }

        fn cleared_events(&self) -> usize {
            self.recorder
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|event| matches!(event, AppEvent::ClipboardCleared(_)))
                .count()
        }
    }

    #[test]
    fn one_timer_thread_clears_a_copy_once_its_wait_is_over() {
        let h = copying();
        h.copy("first secret");
        let timer = h.core.clipboard_timer.thread_id();
        h.copy("second secret");
        assert_eq!(h.core.clipboard_timer.thread_id(), timer);

        h.wait(29);
        assert_eq!(h.clipboard.text().as_deref(), Some("second secret"));

        h.wait(1);
        assert_eq!(h.clipboard.text(), None);
        assert_eq!(h.clipboard.clears(), 1);
        assert_eq!(h.cleared_events(), 1);
        assert_eq!(h.core.read(Workspace::clipboard_clears_in), None);
    }

    #[test]
    fn a_newer_copy_is_kept_for_its_own_wait() {
        let h = copying();
        h.copy("first secret");
        h.wait(20);
        h.copy("second secret");

        h.wait(10);
        assert_eq!(h.clipboard.text().as_deref(), Some("second secret"));
        assert_eq!(h.cleared_events(), 0);

        h.wait(20);
        assert_eq!(h.clipboard.text(), None);
        assert_eq!(h.cleared_events(), 1);
    }

    #[test]
    fn clearing_now_clears_at_once_and_the_timer_does_nothing_more() {
        let h = copying();
        h.copy("a secret");

        h.core.clear_clipboard_now();
        assert_eq!(h.clipboard.text(), None);
        assert_eq!(h.cleared_events(), 1);

        h.clipboard.copy_elsewhere("a secret");
        h.wait(30);
        assert_eq!(h.clipboard.text().as_deref(), Some("a secret"));
        assert_eq!(h.clipboard.clears(), 1);
        assert_eq!(h.cleared_events(), 1);
    }

    #[test]
    fn locking_clears_at_once_and_the_timer_does_nothing_more() {
        let h = copying();
        h.copy("a secret");

        h.core
            .lock_with(|workspace, clipboard| workspace.lock_all(clipboard));
        assert_eq!(h.clipboard.text(), None);
        assert_eq!(h.cleared_events(), 1);

        h.wait(30);
        assert_eq!(h.clipboard.clears(), 1);
        assert_eq!(h.cleared_events(), 1);
    }

    #[test]
    fn a_stopped_timer_ends_its_thread_and_clears_nothing_after() {
        let h = copying();
        h.copy("a secret");

        h.core.stop_clipboard_timer();
        assert_eq!(h.core.clipboard_timer.thread_id(), None);
        h.core.clear_clipboard_when_due();
        assert_eq!(h.core.clipboard_timer.thread_id(), None);

        h.clock.advance(Duration::from_secs(60));
        h.core.clipboard_timer.wake_and_settle();
        assert_eq!(h.clipboard.text().as_deref(), Some("a secret"));
        assert_eq!(h.cleared_events(), 0);
    }
}

//! A Vault file changed elsewhere, by another device through a sync tool: the change is
//! noticed, Merged into the open Vault, the Merge saved and reported, and nothing is lost.

mod support;

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use keefast_core::{CompositeKey, EntryFields, EntryId, GroupId, Timestamp, Vault};
use keefast_workspace::{
    EntryScope, LocalStorage, MergeReport, SaveStatus, SaveVaultError, StorageError,
    StorageProvider, UnlockSecrets, VaultId, VaultLocation, View, WatchError, Workspace,
};
use secrecy::{ExposeSecret, SecretString};
use support::{FakeClock, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault, work_vault};

const START: u64 = 1_800_000_000;

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    vault: VaultId,
    clock: Arc<FakeClock>,
    /// The Vaults whose Vault files the Workspace was told changed.
    changed: Arc<Mutex<Vec<VaultId>>>,
}

fn harness() -> Harness {
    let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), KEEPASSXC_KDBX4));
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(storage.clone(), clock.clone());
    let vault = workspace
        .open_vault(&personal_vault(), &secrets())
        .expect("fixture opens");
    let changed = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&changed);
    workspace.watch_vault_files(move |vault| sink.lock().unwrap().push(vault));
    Harness {
        storage,
        workspace,
        vault,
        clock,
        changed,
    }
}

fn key() -> CompositeKey {
    CompositeKey::password(PASSWORD)
}

fn secrets() -> UnlockSecrets {
    UnlockSecrets::password(PASSWORD)
}

fn fields(title: &str, password: &str) -> EntryFields {
    EntryFields {
        title: title.into(),
        password: SecretString::from(password),
        ..Default::default()
    }
}

/// After everything the Workspace's clock records, as another device's clock might be.
fn elsewhere_later() -> Timestamp {
    Timestamp::from_unix_seconds(START as i64 + 600)
}

impl Harness {
    /// What another device has: the Vault file as the Storage provider holds it now.
    fn other_device(&self) -> Vault {
        Vault::open(&self.storage.file(&personal_vault()).unwrap(), &key()).unwrap()
    }

    /// Another device edits the Vault and its sync tool replaces the Vault file.
    fn edit_elsewhere(&self, edit: impl FnOnce(&mut Vault)) {
        let mut theirs = self.other_device();
        edit(&mut theirs);
        self.storage
            .change_elsewhere(&personal_vault(), &theirs.save().unwrap());
    }

    fn github(&self) -> EntryId {
        self.entry_titled("GitHub")
    }

    fn entry_titled(&self, title: &str) -> EntryId {
        let open = self.workspace.vault(self.vault).unwrap();
        open.vault()
            .root()
            .all_entries()
            .find(|entry| entry.title() == title)
            .unwrap_or_else(|| panic!("no Entry {title}"))
            .id()
    }

    fn has_entry_titled(&self, vault: &Vault, title: &str) -> bool {
        vault
            .root()
            .all_entries()
            .any(|entry| entry.title() == title)
    }

    /// Runs what the Workspace starts after a change notice, as the app does.
    fn handle_changes(&mut self) -> Vec<Result<(), SaveVaultError>> {
        for vault in self.changed.lock().unwrap().drain(..) {
            self.workspace.vault_file_changed(vault);
        }
        let saves = self.workspace.begin_autosaves();
        saves
            .into_iter()
            .map(|save| self.workspace.finish_save(save.run()))
            .collect()
    }

    fn password(&self, entry: EntryId) -> String {
        let entry = self.workspace.entry(self.vault, entry).unwrap();
        entry.password().expose_secret().to_owned()
    }
}

fn set_password(vault: &mut Vault, title: &str, password: &str, now: Timestamp) {
    let entry = vault
        .root()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap();
    let id = entry.id();
    let mut fields = EntryFields::from(entry);
    fields.password = SecretString::from(password);
    vault.update_entry(id, &fields, now).unwrap();
}

#[test]
fn a_change_elsewhere_is_noticed_merged_and_reported() {
    let mut h = harness();
    let github = h.github();

    h.edit_elsewhere(|theirs| {
        set_password(theirs, "GitHub", "changed-elsewhere", elsewhere_later())
    });

    assert_eq!(*h.changed.lock().unwrap(), [h.vault]);
    let results = h.handle_changes();
    assert_eq!(results.len(), 1);
    assert!(results[0].is_ok());
    assert_eq!(h.password(github), "changed-elsewhere");
    let merges = h.workspace.take_merges();
    assert!(matches!(
        merges.as_slice(),
        [MergeReport { vault, summary }] if *vault == h.vault && summary.entries_updated == 1
    ));
    assert!(h.workspace.take_merges().is_empty(), "reported once");
    assert_eq!(
        h.storage.writes(),
        0,
        "the Vault file had everything already"
    );
    assert_eq!(h.workspace.save_status(), SaveStatus::Saved);
}

#[test]
fn with_autosave_a_change_elsewhere_is_merged_with_unsaved_edits_and_the_merge_saved() {
    let mut h = harness();
    h.workspace.set_autosave(true);
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();

    h.edit_elsewhere(|theirs| {
        set_password(theirs, "GitHub", "changed-elsewhere", elsewhere_later())
    });
    h.handle_changes();

    let saved = h.other_device();
    assert!(
        h.has_entry_titled(&saved, "Bank"),
        "the edit made here is saved"
    );
    let github = h.github();
    assert_eq!(
        saved.entry(github).unwrap().password().expose_secret(),
        "changed-elsewhere"
    );
    assert_eq!(h.password(github), "changed-elsewhere");
    assert_eq!(h.workspace.save_status(), SaveStatus::Saved);
}

#[test]
fn without_autosave_unsaved_edits_wait_for_a_save_after_a_change_elsewhere() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();

    h.edit_elsewhere(|theirs| {
        set_password(theirs, "GitHub", "changed-elsewhere", elsewhere_later())
    });
    let writes = h.storage.writes();
    h.handle_changes();

    let github = h.github();
    assert_eq!(h.password(github), "changed-elsewhere", "Merged in");
    assert_eq!(h.storage.writes(), writes, "but nothing saved unasked");
    assert_eq!(h.workspace.save_status(), SaveStatus::Unsaved);

    h.workspace.save_vault(h.vault).unwrap();
    let saved = h.other_device();
    assert!(h.has_entry_titled(&saved, "Bank"));
    assert_eq!(
        saved.entry(github).unwrap().password().expose_secret(),
        "changed-elsewhere"
    );
    assert_eq!(h.workspace.save_status(), SaveStatus::Saved);
}

#[test]
fn a_vault_file_missing_saved_changes_gets_them_back_after_the_merge() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();
    h.workspace.save_vault(h.vault).unwrap();

    // A sync tool puts back an older copy of the Vault file.
    h.storage
        .change_elsewhere(&personal_vault(), KEEPASSXC_KDBX4);
    h.handle_changes();

    assert!(h.has_entry_titled(&h.other_device(), "Bank"));
    assert_eq!(h.workspace.save_status(), SaveStatus::Saved);
}

#[test]
fn the_vaults_own_saves_are_not_taken_for_changes_elsewhere() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();
    h.workspace.save_vault(h.vault).unwrap();
    let writes = h.storage.writes();

    // A file watcher sees keefast's own write too.
    h.workspace.vault_file_changed(h.vault);
    let results = h.handle_changes();

    assert_eq!(results.len(), 1, "the Vault file is checked");
    assert_eq!(h.storage.writes(), writes, "and left alone");
    assert!(h.workspace.take_merges().is_empty());
}

#[test]
fn a_save_never_overwrites_a_change_made_elsewhere_meanwhile() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();
    let mut theirs = h.other_device();
    set_password(
        &mut theirs,
        "GitHub",
        "changed-elsewhere",
        elsewhere_later(),
    );
    h.storage
        .change_before_next_write(&personal_vault(), &theirs.save().unwrap());

    h.workspace.save_vault(h.vault).unwrap();

    let saved = h.other_device();
    assert!(h.has_entry_titled(&saved, "Bank"));
    let github = h.github();
    assert_eq!(
        saved.entry(github).unwrap().password().expose_secret(),
        "changed-elsewhere"
    );
    assert_eq!(h.password(github), "changed-elsewhere");
    assert_eq!(h.workspace.take_merges().len(), 1);
}

#[test]
fn a_change_noticed_during_a_save_is_checked_after_it() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();
    let save = h.workspace.begin_save(h.vault).unwrap();
    let finished = save.run();

    h.edit_elsewhere(|theirs| {
        set_password(theirs, "GitHub", "changed-elsewhere", elsewhere_later())
    });
    for vault in h.changed.lock().unwrap().drain(..) {
        h.workspace.vault_file_changed(vault);
    }
    h.workspace.finish_save(finished).unwrap();
    let results = h.handle_changes();

    assert_eq!(results.len(), 1);
    assert_eq!(h.password(h.github()), "changed-elsewhere");
}

#[test]
fn a_vault_file_that_cant_be_merged_is_not_overwritten() {
    let mut h = harness();
    let root = h.workspace.vault(h.vault).unwrap().vault().root().id();
    h.workspace
        .create_entry(h.vault, root, &fields("Bank", "made-here"))
        .unwrap();
    h.storage
        .change_elsewhere(&personal_vault(), b"half-written by a sync tool");

    let results = h.handle_changes();
    let save = h.workspace.save_vault(h.vault);

    assert!(matches!(
        results.as_slice(),
        [Err(SaveVaultError::Merge(_))]
    ));
    assert!(matches!(save, Err(SaveVaultError::Merge(_))));
    assert_eq!(
        h.storage.file(&personal_vault()).unwrap(),
        b"half-written by a sync tool"
    );
    assert_eq!(h.workspace.save_status(), SaveStatus::Failed);

    // Once the sync tool is done, the Merge goes through, and saving does too.
    h.storage
        .change_elsewhere(&personal_vault(), KEEPASSXC_KDBX4);
    let results = h.handle_changes();
    assert!(matches!(results.as_slice(), [Ok(())]));
    h.workspace.save_vault(h.vault).unwrap();
    assert!(h.has_entry_titled(&h.other_device(), "Bank"));
    assert_eq!(h.workspace.save_status(), SaveStatus::Saved);
}

/// Deletes a Group for good, as another device does by emptying its Recycle Bin.
fn delete_group_for_good(vault: &mut Vault, group: GroupId, now: Timestamp) {
    while vault.group(group).is_some() {
        vault.delete_group(group, now).unwrap();
    }
}

impl Harness {
    /// Makes a Group in `parent` (the root Group when `None`) and saves it to the Vault file.
    fn saved_group(&mut self, parent: Option<GroupId>, name: &str) -> GroupId {
        let root = self
            .workspace
            .vault(self.vault)
            .unwrap()
            .vault()
            .root()
            .id();
        let group = self
            .workspace
            .create_group(self.vault, parent.unwrap_or(root), name)
            .unwrap();
        self.workspace.save_vault(self.vault).unwrap();
        group
    }

    fn shows(&mut self, scope: EntryScope, entry: Option<EntryId>) {
        self.workspace.show(View {
            scope,
            entry: entry.map(|entry| (self.vault, entry)),
        });
    }
}

#[test]
fn a_merge_removing_the_group_shown_moves_the_view_to_its_nearest_surviving_parent() {
    let mut h = harness();
    let servers = h.saved_group(None, "Servers");
    let staging = h.saved_group(Some(servers), "Staging");
    let old = h.saved_group(Some(staging), "Old");
    h.shows(EntryScope::Group(h.vault, old), None);

    h.edit_elsewhere(|theirs| {
        delete_group_for_good(theirs, staging, elsewhere_later());
    });
    h.handle_changes();

    assert!(h.workspace.group(h.vault, staging).is_none(), "Merged in");
    assert_eq!(
        h.workspace.view(),
        View::from(EntryScope::Group(h.vault, servers)),
        "the Group shown and its parent are gone: their parent is shown"
    );
}

#[test]
fn a_merge_removing_the_group_shown_and_every_parent_shows_the_vault_root() {
    let mut h = harness();
    let servers = h.saved_group(None, "Servers");
    let staging = h.saved_group(Some(servers), "Staging");
    let github = h.github();
    h.shows(EntryScope::Group(h.vault, staging), Some(github));

    h.edit_elsewhere(|theirs| delete_group_for_good(theirs, servers, elsewhere_later()));
    h.handle_changes();

    assert_eq!(
        h.workspace.view(),
        View {
            scope: EntryScope::Vault(h.vault),
            entry: Some((h.vault, github)),
        },
        "the Entry selected is still there, so it stays selected"
    );
}

#[test]
fn a_merge_removing_the_entry_selected_leaves_no_entry_selected() {
    let mut h = harness();
    let github = h.github();
    h.shows(EntryScope::Vault(h.vault), Some(github));

    h.edit_elsewhere(|theirs| {
        while theirs.entry(github).is_some() {
            theirs.delete_entry(github, elsewhere_later()).unwrap();
        }
    });
    h.handle_changes();

    assert!(h.workspace.entry(h.vault, github).is_none(), "Merged in");
    assert_eq!(h.workspace.view(), View::from(EntryScope::Vault(h.vault)));
}

#[test]
fn a_merge_that_keeps_the_group_shown_leaves_the_view_alone() {
    let mut h = harness();
    let servers = h.saved_group(None, "Servers");
    let staging = h.saved_group(Some(servers), "Staging");
    let github = h.github();
    let shown = View {
        scope: EntryScope::Group(h.vault, staging),
        entry: Some((h.vault, github)),
    };
    h.workspace.show(shown.clone());

    h.edit_elsewhere(|theirs| {
        set_password(theirs, "GitHub", "changed-elsewhere", elsewhere_later());
        let root = theirs.root().id();
        theirs.move_group(staging, root, elsewhere_later()).unwrap();
    });
    h.handle_changes();

    assert_eq!(h.password(github), "changed-elsewhere", "Merged in");
    assert_eq!(h.workspace.view(), shown);
}

#[test]
fn open_vaults_and_those_opened_later_are_watched() {
    let storage = Arc::new(
        FakeStorage::default()
            .with_file(&personal_vault(), KEEPASSXC_KDBX4)
            .with_file(&work_vault(), KEEPASSXC_KDBX4),
    );
    let mut workspace = Workspace::new(storage.clone());
    workspace.open_vault(&personal_vault(), &secrets()).unwrap();
    let changed = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&changed);
    workspace.watch_vault_files(move |vault| sink.lock().unwrap().push(vault));

    let work = workspace.open_vault(&work_vault(), &secrets()).unwrap();
    storage.change_elsewhere(&work_vault(), KEEPASSXC_KDBX4);

    assert_eq!(storage.watching(&personal_vault()), 1);
    assert_eq!(*changed.lock().unwrap(), [work]);
}

#[test]
fn the_local_storage_provider_refuses_to_overwrite_a_vault_file_changed_meanwhile() {
    let dir = tempfile::tempdir().unwrap();
    let location = VaultLocation::Local(dir.path().join("personal.kdbx"));
    let VaultLocation::Local(path) = &location else {
        unreachable!()
    };
    std::fs::write(path, b"first").unwrap();
    let seen = LocalStorage.read(&location).unwrap().revision;
    std::fs::write(path, b"changed elsewhere").unwrap();

    let result = LocalStorage.write(&location, b"ours", Some(&seen));

    assert!(matches!(result, Err(StorageError::Conflict)));
    assert_eq!(std::fs::read(path).unwrap(), b"changed elsewhere");
    let current = LocalStorage.read(&location).unwrap().revision;
    let written = LocalStorage
        .write(&location, b"ours", Some(&current))
        .unwrap();
    assert_eq!(LocalStorage.read(&location).unwrap().revision, written);
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["personal.kdbx"], "no temporary file is left");
}

#[test]
fn the_local_storage_provider_sees_a_vault_file_replaced_elsewhere_but_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let location = VaultLocation::Local(dir.path().join("personal.kdbx"));
    let VaultLocation::Local(path) = &location else {
        unreachable!()
    };
    std::fs::write(path, b"first").unwrap();
    std::fs::write(dir.path().join("unrelated.txt"), b"x").unwrap();
    let (sender, changes) = mpsc::channel();
    let sender = Mutex::new(sender);
    let _watch = LocalStorage
        .watch(
            &location,
            Arc::new(move || {
                let _ = sender.lock().unwrap().send(());
            }),
        )
        .expect("local Vault files can be watched");

    LocalStorage.read(&location).unwrap();
    std::fs::write(dir.path().join("unrelated.txt"), b"y").unwrap();
    assert!(
        changes.recv_timeout(Duration::from_millis(300)).is_err(),
        "reading the Vault file or changing another file is no change"
    );

    // As sync tools save: a temporary file renamed over the Vault file.
    let temp = dir.path().join(".personal.kdbx.syncthing.tmp");
    std::fs::write(&temp, b"second").unwrap();
    std::fs::rename(&temp, path).unwrap();
    assert!(changes.recv_timeout(Duration::from_secs(5)).is_ok());
}

#[test]
fn a_vault_file_that_cant_be_watched_says_why_and_is_checked_when_asked() {
    let storage = Arc::new(FakeStorage::default().with_file(&personal_vault(), KEEPASSXC_KDBX4));
    storage.refuse_watches(WatchError::Unsupported);
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(storage.clone(), clock);
    workspace.watch_vault_files(|_| {});
    let vault = workspace
        .open_vault(&personal_vault(), &secrets())
        .expect("fixture opens");
    assert_eq!(
        workspace.vault(vault).unwrap().watch_error(),
        Some(WatchError::Unsupported)
    );

    // Another device's change, which no watch tells of.
    let mut theirs = Vault::open(&storage.file(&personal_vault()).unwrap(), &key()).unwrap();
    let root = theirs.root().id();
    theirs
        .create_entry(root, &fields("Made elsewhere", "pw"), elsewhere_later())
        .unwrap();
    storage.change_elsewhere(&personal_vault(), &theirs.save().unwrap());
    assert!(workspace.begin_autosaves().is_empty(), "nothing tells it");

    let check = workspace
        .check_vault_file(vault)
        .unwrap()
        .expect("a check starts");
    workspace.finish_save(check.run()).unwrap();

    let merged = workspace.vault(vault).unwrap().vault();
    assert!(
        merged
            .root()
            .all_entries()
            .any(|entry| entry.title() == "Made elsewhere")
    );
    assert_eq!(
        storage.writes(),
        0,
        "a check of a saved Vault writes nothing"
    );
}

/// A setting kept in the Vault's custom data, as the Agents' are.
const SETTING: &str = "keefast_SETTING";

impl Harness {
    fn setting_in(vault: &Vault) -> Option<String> {
        vault
            .custom_data()
            .find(|(key, _)| key == SETTING)
            .map(|(_, value)| value)
    }

    fn setting(&self) -> Option<String> {
        Self::setting_in(self.workspace.vault(self.vault).unwrap().vault())
    }

    fn set_setting(&mut self, value: &str) {
        self.workspace
            .set_vault_custom_data(self.vault, &[(SETTING.to_owned(), value.to_owned())])
            .unwrap();
        self.workspace.save_vault(self.vault).unwrap();
    }

    /// Sets the setting with the clock 8 minutes ahead, then changes it to `to` once the clock
    /// is corrected, 2 minutes after the first change, while another device holds the first
    /// value. That device puts its copy back in the Vault file and both Merge.
    fn change_setting_with_the_clock_set_back(&mut self, to: &str) -> Vault {
        self.clock.advance(Duration::from_secs(8 * 60));
        self.set_setting("granted");
        let host = self.other_device();
        self.clock.set_back(Duration::from_secs(6 * 60));
        self.set_setting(to);
        assert_eq!(Self::setting_in(&self.other_device()).as_deref(), Some(to));

        let mut host_merged = host.clone();
        host_merged.merge(&self.other_device());
        self.storage
            .change_elsewhere(&personal_vault(), &host.save().unwrap());
        self.handle_changes();
        host_merged
    }
}

#[test]
fn a_vault_setting_changed_with_the_clock_set_back_wins_the_merge_with_the_value_it_replaced() {
    let mut h = harness();

    let host = h.change_setting_with_the_clock_set_back("revoked");

    assert_eq!(h.setting().as_deref(), Some("revoked"));
    assert_eq!(
        Harness::setting_in(&h.other_device()).as_deref(),
        Some("revoked")
    );
    assert_eq!(Harness::setting_in(&host).as_deref(), Some("revoked"));
}

#[test]
fn a_vault_setting_emptied_with_the_clock_set_back_stays_empty_after_the_merge() {
    let mut h = harness();

    let host = h.change_setting_with_the_clock_set_back("");

    assert_eq!(h.setting().as_deref(), Some(""));
    assert_eq!(Harness::setting_in(&h.other_device()).as_deref(), Some(""));
    assert_eq!(Harness::setting_in(&host).as_deref(), Some(""));
}

impl Harness {
    fn recycle_bin(&self) -> Option<GroupId> {
        self.workspace
            .vault(self.vault)
            .unwrap()
            .vault()
            .recycle_bin()
    }

    fn delete_entry_titled(&mut self, title: &str) -> EntryId {
        let entry = self.entry_titled(title);
        self.workspace.delete_entry(self.vault, entry).unwrap();
        entry
    }
}

/// The Groups named "Recycle Bin", anywhere in the Vault.
fn groups_named_recycle_bin(vault: &Vault) -> Vec<GroupId> {
    fn walk(group: &keefast_core::Group, found: &mut Vec<GroupId>) {
        if group.name() == "Recycle Bin" {
            found.push(group.id());
        }
        for child in group.groups() {
            walk(child, found);
        }
    }
    let mut found = Vec::new();
    walk(vault.root(), &mut found);
    found
}

fn in_group(vault: &Vault, group: GroupId, entry: EntryId) -> bool {
    vault
        .group(group)
        .is_some_and(|group| group.entries().iter().any(|e| e.id() == entry))
}

#[test]
fn copies_that_each_made_a_recycle_bin_merge_into_one_holding_both_copies_deletions() {
    let mut h = harness();
    // The Vault starts with no Recycle Bin, as the fixture has none.
    assert_eq!(h.recycle_bin(), None);
    let mut theirs = h.other_device();

    let deleted_here = h.delete_entry_titled("GitHub");
    h.workspace.save_vault(h.vault).unwrap();
    let ours_before = h.other_device();
    // Another device deletes an Entry later, making its own Recycle Bin, and its sync tool
    // replaces the Vault file.
    let deleted_there = h.entry_titled("Email");
    theirs
        .delete_entry(deleted_there, elsewhere_later())
        .unwrap();
    let bin = theirs.recycle_bin().unwrap();
    assert_ne!(Some(bin), h.recycle_bin());
    h.storage
        .change_elsewhere(&personal_vault(), &theirs.save().unwrap());
    h.handle_changes();

    let ours = h.workspace.vault(h.vault).unwrap().vault().clone();
    let saved = h.other_device();
    // The other device Merges this one's copy as it was before, the other way round.
    let mut other_way = theirs.clone();
    other_way.merge(&ours_before);
    for vault in [&ours, &saved, &other_way] {
        assert_eq!(vault.recycle_bin(), Some(bin));
        assert_eq!(groups_named_recycle_bin(vault), [bin]);
        assert!(in_group(vault, bin, deleted_here));
        assert!(in_group(vault, bin, deleted_there));
    }
    // A further Merge, either way, changes nothing.
    assert!(!other_way.clone().merge(&saved).changed());
    let mut saved = saved;
    assert!(!saved.merge(&other_way).changed());
}

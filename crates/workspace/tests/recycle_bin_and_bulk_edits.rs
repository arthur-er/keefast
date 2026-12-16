//! Restoring Entries from the Recycle Bin, emptying it, duplicating Entries, and changing
//! several Entries at once through the Workspace: each is one edit of each Vault it touches,
//! saved as one, and a change to several says which Entries it skipped.

mod support;

use std::sync::Arc;

use keefast_core::{CompositeKey, EntryColor, EntryId, GroupId, Vault};
use keefast_workspace::{
    EditVaultError, EntriesChanged, EntryEdit, EntryScope, TagsEdit, UnlockSecrets, VaultId,
    Workspace,
};
use support::{FakeClock, FakeStorage, KEEPASSXC_KDBX4, PASSWORD, personal_vault, work_vault};

const START: u64 = 1_800_000_000;

struct Harness {
    storage: Arc<FakeStorage>,
    workspace: Workspace,
    personal: VaultId,
    work: VaultId,
}

fn harness() -> Harness {
    let storage = Arc::new(
        FakeStorage::default()
            .with_file(&personal_vault(), KEEPASSXC_KDBX4)
            .with_file(&work_vault(), KEEPASSXC_KDBX4),
    );
    let clock = Arc::new(FakeClock::at_unix_seconds(START));
    let mut workspace = Workspace::with_clock(storage.clone(), clock);
    let key = UnlockSecrets::password(PASSWORD);
    let personal = workspace.open_vault(&personal_vault(), &key).unwrap();
    let work = workspace.open_vault(&work_vault(), &key).unwrap();
    workspace.set_autosave(true);
    Harness {
        storage,
        workspace,
        personal,
        work,
    }
}

impl Harness {
    fn entry(&self, vault: VaultId, title: &str) -> EntryId {
        self.workspace
            .visible_entries(EntryScope::Vault(vault))
            .into_iter()
            .find(|listed| listed.entry.title() == title)
            .unwrap_or_else(|| panic!("no Entry {title}"))
            .entry
            .id()
    }

    fn group(&self, vault: VaultId, name: &str) -> GroupId {
        let open = self.workspace.vault(vault).unwrap();
        let mut groups = vec![open.vault().root()];
        while let Some(group) = groups.pop() {
            if group.name() == name {
                return group.id();
            }
            groups.extend(group.groups());
        }
        panic!("no Group {name}");
    }

    fn group_of(&self, vault: VaultId, entry: EntryId) -> GroupId {
        let open = self.workspace.vault(vault).unwrap();
        let mut groups = vec![open.vault().root()];
        while let Some(group) = groups.pop() {
            if group.entries().iter().any(|e| e.id() == entry) {
                return group.id();
            }
            groups.extend(group.groups());
        }
        panic!("the Entry is not in the Vault");
    }

    /// Runs the autosaves due now, and says how many Vault files they wrote.
    fn autosave(&mut self) -> usize {
        let saves = self.workspace.begin_autosaves();
        let count = saves.len();
        for save in saves {
            self.workspace.finish_save(save.run()).unwrap();
        }
        count
    }

    fn reopen(&self, location: &keefast_workspace::VaultLocation) -> Vault {
        let bytes = self.storage.file(location).unwrap();
        Vault::open(&bytes, &CompositeKey::password(PASSWORD)).unwrap()
    }

    fn unsaved(&self, vault: VaultId) -> bool {
        self.workspace.vault(vault).unwrap().has_unsaved_changes()
    }
}

#[test]
fn a_restored_entry_is_back_in_its_group_after_saving() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let work_group = h.group(h.personal, "Work");
    h.workspace.delete_entry(h.personal, github).unwrap();
    h.autosave();

    let to = h.workspace.restore_entry(h.personal, github).unwrap();

    assert_eq!(to, work_group);
    assert!(h.unsaved(h.personal));
    assert_eq!(h.autosave(), 1);
    let reopened = h.reopen(&personal_vault());
    assert!(
        reopened
            .group(work_group)
            .unwrap()
            .entries()
            .iter()
            .any(|e| e.id() == github)
    );
}

#[test]
fn an_entry_outside_the_recycle_bin_is_not_restored_and_nothing_is_left_to_save() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");

    assert!(matches!(
        h.workspace.restore_entry(h.personal, github),
        Err(EditVaultError::Edit(
            keefast_core::EditError::NotInRecycleBin
        ))
    ));
    assert!(!h.unsaved(h.personal));
}

#[test]
fn undoing_a_delete_of_several_entries_restores_each_to_where_it_was() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let email = h.entry(h.personal, "Email");
    let (work_group, personal_group) =
        (h.group(h.personal, "Work"), h.group(h.personal, "Personal"));
    let deleted = h
        .workspace
        .delete_entries(&[(h.personal, github), (h.personal, email)]);
    assert!(deleted.skipped.is_empty());

    let restored = h.workspace.restore_entries(&deleted.done);

    assert_eq!(restored.done, deleted.done);
    assert_eq!(h.group_of(h.personal, github), work_group);
    assert_eq!(h.group_of(h.personal, email), personal_group);
}

#[test]
fn emptying_the_recycle_bin_saves_its_entries_deleted_for_good() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let email = h.entry(h.personal, "Email");
    h.workspace
        .delete_entries(&[(h.personal, github), (h.personal, email)]);
    h.autosave();

    let emptied = h.workspace.empty_recycle_bin(h.personal).unwrap();

    assert_eq!(emptied.entries, 2);
    assert_eq!(h.autosave(), 1);
    let reopened = h.reopen(&personal_vault());
    assert!(reopened.entry(github).is_none() && reopened.entry(email).is_none());
    let bin = reopened.group(reopened.recycle_bin().unwrap()).unwrap();
    assert!(bin.entries().is_empty());
}

#[test]
fn emptying_an_empty_recycle_bin_leaves_nothing_to_save() {
    let mut h = harness();

    let emptied = h.workspace.empty_recycle_bin(h.personal).unwrap();

    assert_eq!(emptied.entries, 0);
    assert!(!h.unsaved(h.personal));
}

#[test]
fn a_duplicated_entry_is_saved_beside_the_original() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");

    let copy = h.workspace.duplicate_entry(h.personal, github).unwrap();

    assert_eq!(h.autosave(), 1);
    let reopened = h.reopen(&personal_vault());
    assert_eq!(reopened.entry(copy).unwrap().title(), "GitHub - Copy");
    assert_eq!(h.group_of(h.personal, copy), h.group_of(h.personal, github));
}

#[test]
fn moving_several_entries_is_one_save_and_skips_those_of_another_vault_or_there_already() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let email = h.entry(h.personal, "Email");
    let prod = h.entry(h.personal, "Prod DB");
    let elsewhere = h.entry(h.work, "GitHub");
    let personal_group = h.group(h.personal, "Personal");

    let moved = h
        .workspace
        .move_entries(
            h.personal,
            &[
                (h.personal, github),
                (h.work, elsewhere),
                (h.personal, email),
                (h.personal, prod),
            ],
            personal_group,
        )
        .unwrap();

    assert_eq!(
        moved,
        EntriesChanged {
            done: vec![(h.personal, github), (h.personal, prod)],
            skipped: vec![(h.work, elsewhere), (h.personal, email)],
        }
    );
    assert!(!h.unsaved(h.work));
    assert_eq!(h.autosave(), 1, "one Vault file written, once");
    let reopened = h.reopen(&personal_vault());
    let titles: Vec<&str> = reopened
        .group(personal_group)
        .unwrap()
        .entries()
        .iter()
        .map(|entry| entry.title())
        .collect();
    assert_eq!(titles, ["Email", "GitHub", "Prod DB"]);
}

#[test]
fn deleting_several_entries_across_vaults_skips_those_already_gone() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let other = h.entry(h.work, "Email");
    let gone = h.entry(h.work, "GitHub");
    h.workspace.delete_entry(h.work, gone).unwrap();
    h.workspace.delete_entry(h.work, gone).unwrap();
    h.autosave();
    assert_eq!(
        h.workspace
            .entries_deleted_for_good(&[(h.personal, github), (h.work, other)]),
        0
    );

    let deleted =
        h.workspace
            .delete_entries(&[(h.personal, github), (h.work, gone), (h.work, other)]);

    assert_eq!(deleted.done, [(h.personal, github), (h.work, other)]);
    assert_eq!(deleted.skipped, [(h.work, gone)]);
    assert_eq!(h.autosave(), 2, "each Vault saved once");
    assert_eq!(
        h.workspace
            .entries_deleted_for_good(&[(h.personal, github), (h.work, other)]),
        2,
        "now in the Recycle Bin, deleting them again is for good"
    );
}

#[test]
fn tagging_and_colouring_several_entries_changes_each_and_keeps_their_history() {
    let mut h = harness();
    let github = h.entry(h.personal, "GitHub");
    let email = h.entry(h.personal, "Email");
    let other = h.entry(h.work, "Email");
    let all = [(h.personal, github), (h.personal, email), (h.work, other)];

    let tagged = h.workspace.edit_entries(
        &all,
        &EntryEdit {
            tags: Some(TagsEdit::Add("shared".into())),
            color: Some(Some(EntryColor::Blue)),
            ..EntryEdit::default()
        },
    );

    assert_eq!(tagged.done, all);
    assert_eq!(h.autosave(), 2);
    for (location, id) in [
        (personal_vault(), github),
        (personal_vault(), email),
        (work_vault(), other),
    ] {
        let reopened = h.reopen(&location);
        let entry = reopened.entry(id).unwrap();
        assert!(entry.tags().iter().any(|tag| tag == "shared"));
        assert_eq!(entry.color(), Some(EntryColor::Blue));
        assert!(!entry.history().is_empty());
    }

    // Asking again for what they have changes nothing, and leaves nothing to save.
    let again = h.workspace.edit_entries(
        &all,
        &EntryEdit {
            tags: Some(TagsEdit::Add("shared".into())),
            ..EntryEdit::default()
        },
    );
    assert_eq!(again.done, all);
    assert!(!h.unsaved(h.personal) && !h.unsaved(h.work));
}

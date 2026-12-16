//! Changing several Entries at once, as the Entry list does with the Entries the user selected:
//! moving, deleting, restoring, tagging and colouring them, and restoring or emptying the Recycle
//! Bin.
//!
//! A change to several Entries is one edit of each Vault it touches, so it saves and autosaves
//! once, not once per Entry. An Entry it can't change (gone since the user selected it, in a Vault
//! that locked, already where it should be moved) is skipped and named in the outcome, and the
//! rest are still changed, so the user is told which were skipped rather than nothing happening.

use keefast_core::{EditError, EmptiedRecycleBin, EntryId, GroupId, Timestamp, Vault};

use crate::{EditVaultError, EntryEdit, VaultId, Workspace};

/// An Entry of an open Vault.
pub type EntryRef = (VaultId, EntryId);

/// What a change to several Entries did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntriesChanged {
    /// The Entries it was made to, in the order given, including those it left as they were
    /// because they already were as asked.
    pub done: Vec<EntryRef>,
    /// The Entries it couldn't be made to, in the order given.
    pub skipped: Vec<EntryRef>,
}

impl Workspace {
    /// Moves an Entry out of the Recycle Bin, back to the Group it was deleted from if the Vault
    /// file says which and that Group is still outside the Recycle Bin, or else to the Vault's
    /// top Group. Returns where it went.
    pub fn restore_entry(
        &mut self,
        vault: VaultId,
        entry: EntryId,
    ) -> Result<GroupId, EditVaultError> {
        self.edit(vault, |vault, now| vault.restore_entry(entry, now))
    }

    /// Restores several Entries from the Recycle Bin, as [`Self::restore_entry`] does, as one
    /// edit per Vault. Entries outside the Recycle Bin are skipped.
    pub fn restore_entries(&mut self, entries: &[EntryRef]) -> EntriesChanged {
        self.edit_each(entries, |vault, entry, now| {
            vault.restore_entry(entry, now).map(|_| true)
        })
    }

    /// Makes a copy of an Entry beside it, and returns it ([`Vault::duplicate_entry`] says
    /// what the copy carries).
    pub fn duplicate_entry(
        &mut self,
        vault: VaultId,
        entry: EntryId,
    ) -> Result<EntryId, EditVaultError> {
        self.edit(vault, |vault, now| vault.duplicate_entry(entry, now))
    }

    /// Deletes everything in the Vault's Recycle Bin for good, recording each deletion so a
    /// Merge doesn't bring it back. An empty Recycle Bin is no edit.
    pub fn empty_recycle_bin(
        &mut self,
        vault: VaultId,
    ) -> Result<EmptiedRecycleBin, EditVaultError> {
        if self.readable_vault(vault).is_none() {
            return Err(EditVaultError::VaultNotOpen);
        }
        let mut emptied = EmptiedRecycleBin::default();
        self.edit_if_changed(vault, |vault, now| {
            emptied = vault.empty_recycle_bin(now)?;
            Ok(emptied.changed())
        })?;
        Ok(emptied)
    }

    /// Moves several Entries into a Group of `vault`, as one edit. Entries of other Vaults, and
    /// Entries in the Group already, are skipped.
    pub fn move_entries(
        &mut self,
        vault: VaultId,
        entries: &[EntryRef],
        to: GroupId,
    ) -> Result<EntriesChanged, EditVaultError> {
        let group = self
            .group(vault, to)
            .ok_or(EditVaultError::Edit(EditError::GroupNotFound))?;
        let already: Vec<EntryId> = group.entries().iter().map(|entry| entry.id()).collect();
        let (here, elsewhere): (Vec<EntryRef>, Vec<EntryRef>) = entries
            .iter()
            .partition(|(of, entry)| *of == vault && !already.contains(entry));
        let mut changed = self.edit_each(&here, |vault, entry, now| {
            vault.move_entry(entry, to, now).map(|()| true)
        });
        changed.skipped.extend(elsewhere);
        Ok(changed.in_order_of(entries))
    }

    /// Deletes several Entries, as [`Self::delete_entry`] does each: to the Recycle Bin, or for
    /// good when they are in it already or their Vault has it turned off. One edit per Vault.
    pub fn delete_entries(&mut self, entries: &[EntryRef]) -> EntriesChanged {
        self.edit_each(entries, |vault, entry, now| {
            vault.delete_entry(entry, now).map(|()| true)
        })
    }

    /// How many of `entries` [`Self::delete_entries`] would delete for good, so the user can be
    /// asked first.
    pub fn entries_deleted_for_good(&self, entries: &[EntryRef]) -> usize {
        entries
            .iter()
            .filter(|(vault, entry)| {
                self.readable_vault(*vault)
                    .is_some_and(|open| open.vault.deletes_entry_for_good(*entry) == Ok(true))
            })
            .count()
    }

    /// Applies one partial change, such as adding a tag or setting a colour, to several
    /// Entries, keeping the version each replaces in its history. One edit per Vault; Entries it
    /// leaves as they were record no history.
    pub fn edit_entries(&mut self, entries: &[EntryRef], edit: &EntryEdit) -> EntriesChanged {
        self.edit_each(entries, |vault, entry, now| {
            let current = vault.entry(entry).ok_or(EditError::EntryNotFound)?;
            let fields = edit
                .apply(Some(current))
                .map_err(|_| EditError::EntryNotFound)?;
            vault.update_entry(entry, &fields, now)
        })
    }

    /// Runs `edit` on each Entry, as one edit of each Vault that it changed. An Entry it fails
    /// on is skipped; a failed edit leaves the Vault as it was ([`EditError`]).
    fn edit_each(
        &mut self,
        entries: &[EntryRef],
        mut edit: impl FnMut(&mut Vault, EntryId, Timestamp) -> Result<bool, EditError>,
    ) -> EntriesChanged {
        let now = self.now();
        let mut outcome = EntriesChanged::default();
        let mut vaults: Vec<VaultId> = Vec::new();
        for (vault, _) in entries {
            if !vaults.contains(vault) {
                vaults.push(*vault);
            }
        }
        for id in vaults {
            let of_vault = entries.iter().filter(|(vault, _)| *vault == id);
            let readable = self.readable_vault(id).is_some();
            let Some(open) = self.vault_mut(id).filter(|_| readable) else {
                outcome.skipped.extend(of_vault);
                continue;
            };
            let mut changed = false;
            for &(vault, entry) in of_vault {
                match edit(&mut open.vault, entry, now) {
                    Ok(did) => {
                        changed |= did;
                        outcome.done.push((vault, entry));
                    }
                    Err(_) => outcome.skipped.push((vault, entry)),
                }
            }
            if changed {
                open.edits += 1;
            }
        }
        outcome.in_order_of(entries)
    }
}

impl EntriesChanged {
    /// Both lists in the order of `entries`.
    fn in_order_of(mut self, entries: &[EntryRef]) -> Self {
        let position = |item: &EntryRef| entries.iter().position(|e| e == item);
        self.done.sort_by_key(position);
        self.skipped.sort_by_key(position);
        self
    }
}

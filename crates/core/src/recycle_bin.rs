//! Getting Entries back out of the Recycle Bin, and emptying it.
//!
//! An Entry moved to the Recycle Bin records the Group it came from in `PreviousParentGroup`, as
//! KeePass does from KDBX 4.1, so Restore can put it back there. Emptying the Recycle Bin deletes
//! what is in it for good and lists it in `DeletedObjects`, as deleting for good does, so a Merge
//! with another copy of the Vault file doesn't bring it back (ADR 0002).

use crate::edit::{Kind, NO_UUID};
use crate::vault::decode_uuid;
use crate::xml::{Element, Node};
use crate::{EditError, EntryId, GroupId, Timestamp, Vault};

impl Vault {
    /// Whether the Entry is in the Recycle Bin, right in it or in a Group inside it.
    pub fn is_entry_in_recycle_bin(&self, entry: EntryId) -> Result<bool, EditError> {
        let path = self.path_to(Kind::Entry, entry.0)?;
        Ok(self.in_recycle_bin(&path))
    }

    /// Where [`Self::restore_entry`] puts the Entry: the Group it was moved to the Recycle Bin
    /// from, when the Vault file records it and that Group is still there and outside the Recycle
    /// Bin, or else the Vault's top Group. An Entry in a deleted Group inside the Recycle Bin
    /// goes to the top Group too: the Group it was in is the deleted one.
    pub fn restore_target(&self, entry: EntryId) -> Result<GroupId, EditError> {
        let path = self.path_to(Kind::Entry, entry.0)?;
        if !self.in_recycle_bin(&path) {
            return Err(EditError::NotInRecycleBin);
        }
        let top = self.root().id();
        let right_in_bin = self
            .recycle_bin_path()
            .is_some_and(|bin| path.len() == bin.len() + 1);
        if !right_in_bin {
            return Ok(top);
        }
        let previous = self
            .at(&path)
            .child("PreviousParentGroup")
            .and_then(|uuid| decode_uuid(&uuid.text()))
            .filter(|uuid| *uuid != NO_UUID)
            .map(GroupId);
        Ok(previous
            .filter(|group| self.is_group_in_recycle_bin(*group) == Ok(false))
            .unwrap_or(top))
    }

    /// Moves an Entry out of the Recycle Bin, to [`Self::restore_target`], and says where.
    pub fn restore_entry(&mut self, entry: EntryId, now: Timestamp) -> Result<GroupId, EditError> {
        let to = self.restore_target(entry)?;
        self.move_entry(entry, to, now)?;
        Ok(to)
    }

    /// Deletes everything in the Recycle Bin for good, Entries and Groups, keeping the Recycle
    /// Bin itself, and records each in `DeletedObjects`. Answers how many Entries went, those
    /// in Groups inside it included; a Vault without a Recycle Bin, or an empty one, is left as
    /// it is.
    pub fn empty_recycle_bin(&mut self, now: Timestamp) -> Result<EmptiedRecycleBin, EditError> {
        let Some(path) = self.recycle_bin_path() else {
            return Ok(EmptiedRecycleBin::default());
        };
        let bin = self.at_mut(&path);
        let mut taken: Vec<Element> = Vec::new();
        bin.children.retain(|node| match node {
            Node::Element(child) if child.name == "Entry" || child.name == "Group" => {
                taken.push(child.clone());
                false
            }
            _ => true,
        });
        if taken.is_empty() {
            return Ok(EmptiedRecycleBin::default());
        }
        let mut emptied = EmptiedRecycleBin::default();
        for element in &taken {
            emptied.entries += count_entries(element);
            emptied.groups += count_groups(element);
            self.record_deletion(element, now);
        }
        self.drop_unused_attachments();
        self.refresh();
        Ok(emptied)
    }
}

/// What [`Vault::empty_recycle_bin`] deleted for good.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmptiedRecycleBin {
    /// Entries, those in Groups inside the Recycle Bin included.
    pub entries: usize,
    /// Groups, those inside other Groups included.
    pub groups: usize,
}

impl EmptiedRecycleBin {
    /// Whether anything was deleted.
    pub fn changed(&self) -> bool {
        self.entries > 0 || self.groups > 0
    }
}

fn count_entries(element: &Element) -> usize {
    match element.name.as_str() {
        "Entry" => 1,
        "Group" => element.elements().map(count_entries).sum(),
        _ => 0,
    }
}

fn count_groups(element: &Element) -> usize {
    match element.name.as_str() {
        "Group" => 1 + element.elements().map(count_groups).sum::<usize>(),
        _ => 0,
    }
}

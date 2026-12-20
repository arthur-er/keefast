//! Changing several Entries at once, the ones the user selected in the Entry list: moving,
//! deleting, restoring, tagging and colouring them. Each is one edit of each Vault it touches,
//! so one save and one autosave, and says which Entries it skipped.

use keefast_workspace::{self as ws, EntryEdit, TagsEdit, Workspace};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::Core;
use crate::dto::{Color, EntryKey, GroupId, VaultId};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            move_entries,
            delete_entries,
            entries_deleted_for_good,
            restore_entries,
            edit_entries,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// What a change to several Entries did.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntriesChanged {
    /// The Entries it was made to, in the order given.
    pub done: Vec<EntryKey>,
    /// Those it couldn't be made to: gone since they were selected, in a Vault that locked, in
    /// another Vault than the Group they were to move to, or already there.
    pub skipped: Vec<EntryKey>,
}

/// A change to make to several Entries.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EntriesEdit {
    /// Adds tags, split on commas and semicolons as KeePass does, to those that haven't them.
    AddTags { text: String },
    /// Marks them with a colour, or with `null` takes it off.
    SetColor { color: Option<Color> },
}

/// The Workspace's Entries for `entries`, those of Vaults no longer open left out.
fn resolve(workspace: &Workspace, entries: &[EntryKey]) -> ApiResult<Vec<ws::EntryRef>> {
    entries
        .iter()
        .filter_map(|key| {
            let vault = key.vault.resolve_open(workspace).ok()?;
            Some(key.entry.resolve().map(|entry| (vault, entry)))
        })
        .collect()
}

/// The outcome for the UI: Entries `resolve` left out count as skipped.
fn view(asked: &[EntryKey], changed: &ws::EntriesChanged) -> EntriesChanged {
    let done: Vec<EntryKey> = changed
        .done
        .iter()
        .map(|(vault, entry)| EntryKey {
            vault: (*vault).into(),
            entry: (*entry).into(),
        })
        .collect();
    let skipped = asked
        .iter()
        .filter(|key| !done.contains(key))
        .cloned()
        .collect();
    EntriesChanged { done, skipped }
}

/// Moves several Entries into a Group of `vault`. Entries of other Vaults stay where they are,
/// and are skipped.
#[tauri::command]
#[specta::specta]
pub async fn move_entries(
    core: Core<'_>,
    vault: VaultId,
    entries: Vec<EntryKey>,
    to: GroupId,
) -> ApiResult<EntriesChanged> {
    let to = to.resolve()?;
    core.edit(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        let refs = resolve(workspace, &entries)?;
        let changed = workspace.move_entries(vault, &refs, to)?;
        Ok::<_, ApiError>(view(&entries, &changed))
    })
}

/// Deletes several Entries: each to the Recycle Bin, or for good when it is in the Recycle Bin
/// already or its Vault has none. Ask first when `entriesDeletedForGood` is more than 0.
#[tauri::command]
#[specta::specta]
pub async fn delete_entries(core: Core<'_>, entries: Vec<EntryKey>) -> ApiResult<EntriesChanged> {
    core.edit(|workspace| {
        let refs = resolve(workspace, &entries)?;
        Ok::<_, ApiError>(view(&entries, &workspace.delete_entries(&refs)))
    })
}

/// How many of the Entries deleting would delete for good, rather than move to the Recycle Bin.
#[tauri::command]
#[specta::specta]
pub async fn entries_deleted_for_good(core: Core<'_>, entries: Vec<EntryKey>) -> ApiResult<u32> {
    core.read(|workspace| {
        let refs = resolve(workspace, &entries)?;
        Ok(workspace.entries_deleted_for_good(&refs) as u32)
    })
}

/// Moves several Entries out of the Recycle Bin, each back to the Group it was deleted from when
/// the Vault file says which and that Group is still outside the Recycle Bin, or else to its
/// Vault's top Group. This is how a delete is undone. Entries outside the Recycle Bin are
/// skipped.
#[tauri::command]
#[specta::specta]
pub async fn restore_entries(core: Core<'_>, entries: Vec<EntryKey>) -> ApiResult<EntriesChanged> {
    core.edit(|workspace| {
        let refs = resolve(workspace, &entries)?;
        Ok::<_, ApiError>(view(&entries, &workspace.restore_entries(&refs)))
    })
}

/// Tags or colours several Entries, keeping the version each replaces in its history.
#[tauri::command]
#[specta::specta]
pub async fn edit_entries(
    core: Core<'_>,
    entries: Vec<EntryKey>,
    edit: EntriesEdit,
) -> ApiResult<EntriesChanged> {
    let edit = match edit {
        EntriesEdit::AddTags { text } => EntryEdit {
            tags: Some(TagsEdit::Add(text)),
            ..EntryEdit::default()
        },
        EntriesEdit::SetColor { color } => EntryEdit {
            color: Some(color.map(Into::into)),
            ..EntryEdit::default()
        },
    };
    core.edit(|workspace| {
        let refs = resolve(workspace, &entries)?;
        Ok::<_, ApiError>(view(&entries, &workspace.edit_entries(&refs, &edit)))
    })
}

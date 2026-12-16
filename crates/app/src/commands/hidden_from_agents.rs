//! Hidden from Agents (ADR 0016), as the app sets it: a mark on a Group, from its right-click
//! menu in the sidebar, or on an Entry, from the Entry editor's Agents section, that keeps it
//! and everything in it out of every pairing's reach, whatever its Pairing scope says. It lives
//! in the Vault's custom data, not in the Group or the Entry, so setting it makes no Entry
//! history, and it reaches every host serving the Vault through the Vault file.

use keefast_agent::{AgentSettings, AgentSettingsExt, in_hidden_group};
use serde::Serialize;
use specta::Type;

use super::Core;
use crate::dto::{EntryId, GroupId, VaultId};
use crate::error::{ApiError, ApiResult};

/// Whether an Entry is Hidden from Agents.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryHiddenFromAgents {
    /// Whether the Entry itself is marked.
    pub marked: bool,
    /// Whether it is in a Group marked Hidden from Agents, at any depth: hidden whatever its own
    /// mark says.
    pub by_group: bool,
}

#[tauri::command]
#[specta::specta]
pub async fn get_entry_hidden_from_agents(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<EntryHiddenFromAgents> {
    let entry = entry.resolve()?;
    core.read(|workspace| {
        let id = vault.resolve_open(workspace)?;
        let open = workspace
            .readable_vault(id)
            .ok_or_else(ApiError::vault_not_found)?
            .vault();
        let settings = AgentSettings::of(open);
        Ok(EntryHiddenFromAgents {
            marked: settings.entry_marked_hidden(entry),
            by_group: in_hidden_group(open, &settings, entry),
        })
    })
}

/// Marks the Entry Hidden from Agents, or clears the mark.
#[tauri::command]
#[specta::specta]
pub async fn set_entry_hidden_from_agents(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    hidden: bool,
) -> ApiResult<()> {
    let entry = entry.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        workspace
            .set_entry_hidden_from_agents(vault, entry, hidden)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

/// Marks the Group Hidden from Agents, with its subgroups and their Entries, or clears the mark.
/// Which Groups are marked is in [`super::agents::AgentSettingsView`].
#[tauri::command]
#[specta::specta]
pub async fn set_group_hidden_from_agents(
    core: Core<'_>,
    vault: VaultId,
    group: GroupId,
    hidden: bool,
) -> ApiResult<()> {
    let group = group.resolve()?;
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.update(|workspace| {
        workspace
            .set_group_hidden_from_agents(vault, group, hidden)
            .map_err(ApiError::from)
    })?;
    core.autosave();
    Ok(())
}

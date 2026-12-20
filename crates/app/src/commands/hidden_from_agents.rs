//! Hidden from Agents (ADR 0016), as the app sets it: a mark on a Group, from its right-click
//! menu in the sidebar, or on an Entry, from the Entry editor's Agents section, that keeps it
//! and everything in it out of every pairing's reach, whatever its Pairing scope says. It lives
//! in the Vault's custom data, not in the Group or the Entry, so setting it makes no Entry
//! history, and it reaches every host serving the Vault through the Vault file.

use std::sync::Arc;

use keefast_agent::{AgentSettings, AgentSettingsExt, in_hidden_group};
use serde::Serialize;
use specta::Type;

use super::Core;
use crate::core::AppCore;
use crate::dto::{EntryId, GroupId, VaultId};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_entry_hidden_from_agents,
            set_entry_hidden_from_agents,
            set_group_hidden_from_agents,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// Whether an Entry is Hidden from Agents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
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
    entry_hidden_from_agents(&core, vault, &entry)
}

fn entry_hidden_from_agents(
    core: &AppCore,
    vault: VaultId,
    entry: &EntryId,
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
    set_entry_hidden(&core, vault, &entry, hidden)
}

fn set_entry_hidden(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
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
    set_group_hidden(&core, vault, &group, hidden)
}

fn set_group_hidden(
    core: &Arc<AppCore>,
    vault: VaultId,
    group: &GroupId,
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

#[cfg(test)]
mod tests {
    use keefast_core::EntryFields;
    use keefast_workspace::{UnlockSecrets, VaultLocation};

    use super::*;
    use crate::core::tests::core;

    /// A copy of the KeePassXC fixture opened in an app, with a Group `Private`, its subgroup
    /// `Mail`, and an Entry in each of the root Group and `Mail`.
    struct Opened {
        core: Arc<AppCore>,
        vault: VaultId,
        private: GroupId,
        loose: EntryId,
        in_mail: EntryId,
        _dir: tempfile::TempDir,
    }

    fn opened() -> Opened {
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
        let (core, _) = core();
        let (vault, private, loose, in_mail) = core.update(|workspace| {
            workspace.set_autosave(false);
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path.clone()),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            let private = workspace.create_group(vault, root, "Private").unwrap();
            let mail = workspace.create_group(vault, private, "Mail").unwrap();
            let fields = EntryFields::default();
            let loose = workspace.create_entry(vault, root, &fields).unwrap();
            let in_mail = workspace.create_entry(vault, mail, &fields).unwrap();
            (vault, private, loose, in_mail)
        });
        Opened {
            core,
            vault: vault.into(),
            private: private.into(),
            loose: loose.into(),
            in_mail: in_mail.into(),
            _dir: dir,
        }
    }

    fn hidden(marked: bool, by_group: bool) -> EntryHiddenFromAgents {
        EntryHiddenFromAgents { marked, by_group }
    }

    #[test]
    fn an_entry_is_marked_hidden_from_agents_and_cleared_again() {
        let app = opened();
        let state = || entry_hidden_from_agents(&app.core, app.vault, &app.loose).unwrap();
        assert_eq!(state(), hidden(false, false));

        set_entry_hidden(&app.core, app.vault, &app.loose, true).unwrap();
        assert_eq!(state(), hidden(true, false));
        set_entry_hidden(&app.core, app.vault, &app.loose, false).unwrap();
        assert_eq!(state(), hidden(false, false));
    }

    #[test]
    fn an_entry_below_a_group_marked_hidden_from_agents_is_hidden_by_its_group() {
        let app = opened();
        let state = || entry_hidden_from_agents(&app.core, app.vault, &app.in_mail).unwrap();

        set_group_hidden(&app.core, app.vault, &app.private, true).unwrap();
        assert_eq!(state(), hidden(false, true));
        let marked = app.core.read(|workspace| {
            let id = app.vault.resolve(workspace).unwrap();
            workspace
                .agent_settings(id)
                .unwrap()
                .group_marked_hidden(app.private.resolve().unwrap())
        });
        assert!(marked);
        set_group_hidden(&app.core, app.vault, &app.private, false).unwrap();
        assert_eq!(state(), hidden(false, false));
    }
}
